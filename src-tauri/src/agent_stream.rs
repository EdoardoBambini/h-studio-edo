//! OpenAI-compatible stream assembly. Text never becomes executable tools here:
//! only structured tool_calls returned by the API are eligible for execution.
use super::{truncate, ToolCall};
use serde_json::Value;
use std::collections::{BTreeMap, HashSet};

#[derive(Default)]
pub(super) struct ResponseAccumulator {
    pub content: String,
    pub reasoning: String,
    pub tools: BTreeMap<u64, ToolCall>,
    pub prompt_tokens: u64,
    pub completion_tokens: u64,
    pub reasoning_tokens: u64,
    pub cached_prompt_tokens: u64,
    pub prompt_reported: bool,
    pub completion_reported: bool,
    completion_snapshot_bytes: usize,
    pub finished: bool,
    pub finish_reason: Option<String>,
}

impl ResponseAccumulator {
    pub fn usage_reported(&self) -> bool {
        self.prompt_reported && self.completion_reported
    }
    fn generated_bytes(&self) -> usize {
        self.tools.values().fold(
            self.content.len().saturating_add(self.reasoning.len()),
            |bytes, call| {
                bytes
                    .saturating_add(call.name.len())
                    .saturating_add(call.arguments.len())
            },
        )
    }
    /// Current generated occupancy and whether any part is estimated. Usage
    /// snapshots cover output assembled in that event; later output is added
    /// as an estimate until another completion count arrives.
    pub fn current_generated_tokens(&self) -> (u64, bool) {
        let bytes = self.generated_bytes();
        if self.completion_reported {
            let unreported_bytes = bytes.saturating_sub(self.completion_snapshot_bytes);
            (
                self.completion_tokens
                    .saturating_add((unreported_bytes as u64).div_ceil(3)),
                unreported_bytes > 0,
            )
        } else {
            ((bytes as u64).div_ceil(3), true)
        }
    }
    fn usage(&mut self, data: &Value) {
        let Some(usage) = data.get("usage").filter(|v| v.is_object()) else {
            return;
        };
        // Streaming usage is a cumulative snapshot for this request, not a
        // delta. Some providers repeat it on every chunk and again at the end.
        if let Some(value) = usage["prompt_tokens"].as_u64() {
            self.prompt_tokens = self.prompt_tokens.max(value);
            self.prompt_reported = true;
        }
        if let Some(value) = usage["completion_tokens"].as_u64() {
            self.completion_tokens = self.completion_tokens.max(value);
            self.completion_reported = true;
            self.completion_snapshot_bytes = self.generated_bytes();
        }
        if let Some(value) = usage["completion_tokens_details"]["reasoning_tokens"].as_u64() {
            self.reasoning_tokens = self.reasoning_tokens.max(value);
        }
        if let Some(value) = usage["prompt_tokens_details"]["cached_tokens"].as_u64() {
            self.cached_prompt_tokens = self.cached_prompt_tokens.max(value);
        }
    }
    fn check_error(data: &Value) -> Result<(), String> {
        if let Some(error) = data.get("error").filter(|v| !v.is_null()) {
            return Err(format!(
                "Model generation failed: {}",
                truncate(&error.to_string(), 2048)
            ));
        }
        Ok(())
    }
    fn finish(&mut self, choice: &Value) {
        if let Some(reason) = choice["finish_reason"].as_str() {
            self.finished = true;
            self.finish_reason = Some(reason.to_owned());
        }
    }
    pub fn consume(&mut self, data: &Value) -> Result<(String, String), String> {
        let result = self.consume_delta(data);
        // Measure a snapshot after appending its output, including when the
        // event fails validation, so reported tokens are never counted twice.
        self.usage(data);
        result
    }
    fn consume_delta(&mut self, data: &Value) -> Result<(String, String), String> {
        Self::check_error(data)?;
        let choices = data["choices"].as_array();
        let Some(choice) = choices.and_then(|values| values.first()) else {
            if data.get("usage").is_some() {
                return Ok((String::new(), String::new()));
            }
            return Err("The provider returned an unsupported chat stream event".into());
        };
        if choices.is_some_and(|values| values.len() != 1) {
            return Err("The provider returned multiple choices for one agent request".into());
        }
        self.finish(choice);
        let delta = &choice["delta"];
        if delta["role"]
            .as_str()
            .is_some_and(|role| role != "assistant")
        {
            return Err("The provider returned a non-assistant generation role".into());
        }
        let text = delta["content"]
            .as_str()
            .or_else(|| delta["refusal"].as_str())
            .unwrap_or("")
            .to_owned();
        let reasoning = delta["reasoning_content"]
            .as_str()
            .or_else(|| delta["reasoning"].as_str())
            .unwrap_or("")
            .to_owned();
        self.content.push_str(&text);
        self.reasoning.push_str(&reasoning);
        if let Some(calls) = delta["tool_calls"].as_array() {
            for call in calls {
                let index = call["index"]
                    .as_u64()
                    .ok_or("Tool-call stream has no index")?;
                if index > 15 {
                    return Err("Too many streamed tool calls".into());
                }
                if call["type"].as_str().is_some_and(|kind| kind != "function") {
                    return Err("The provider returned an unsupported tool-call type".into());
                }
                let entry = self.tools.entry(index).or_insert_with(|| ToolCall {
                    presentation: None,
                    id: String::new(),
                    name: String::new(),
                    arguments: String::new(),
                });
                if let Some(id) = call["id"].as_str() {
                    if entry.id.is_empty() {
                        entry.id = id.to_owned();
                    } else if !id.is_empty() && entry.id != id {
                        return Err("The provider changed a streamed tool-call id".into());
                    }
                }
                if let Some(name) = call["function"]["name"].as_str() {
                    entry.name.push_str(name);
                }
                if let Some(arguments) = call["function"]["arguments"].as_str() {
                    entry.arguments.push_str(arguments);
                }
            }
        }
        // Legacy function_call responses have no stable tool_call_id and cannot
        // be acknowledged with modern tool-result messages. Fail explicitly.
        if !delta["function_call"].is_null() {
            return Err("This provider returned legacy function_call data. Use an OpenAI-compatible provider with tool_calls support.".into());
        }
        Ok((text, reasoning))
    }
    pub fn consume_full(&mut self, data: &Value) -> Result<(), String> {
        let result = self.consume_message(data);
        self.usage(data);
        result
    }
    fn consume_message(&mut self, data: &Value) -> Result<(), String> {
        Self::check_error(data)?;
        if data["choices"]
            .as_array()
            .is_some_and(|choices| choices.len() > 1)
        {
            return Err("The provider returned multiple choices for one agent request".into());
        }
        let choice = &data["choices"][0];
        let message = &choice["message"];
        if message.is_null() {
            return Err("The provider returned no assistant message".into());
        }
        if message["role"]
            .as_str()
            .is_some_and(|role| role != "assistant")
        {
            return Err("The provider returned a non-assistant generation role".into());
        }
        self.finish(choice);
        self.content = message["content"]
            .as_str()
            .or_else(|| message["refusal"].as_str())
            .unwrap_or("")
            .into();
        self.reasoning = message["reasoning_content"]
            .as_str()
            .or_else(|| message["reasoning"].as_str())
            .unwrap_or("")
            .into();
        if let Some(calls) = message["tool_calls"].as_array() {
            if calls.len() > 16 {
                return Err("The model requested too many tools in one response".into());
            }
            for (index, call) in calls.iter().enumerate() {
                if call["type"].as_str().is_some_and(|kind| kind != "function") {
                    return Err("The provider returned an unsupported tool-call type".into());
                }
                self.tools.insert(
                    index as u64,
                    ToolCall {
                        presentation: None,
                        id: call["id"].as_str().unwrap_or("").into(),
                        name: call["function"]["name"].as_str().unwrap_or("").into(),
                        arguments: call["function"]["arguments"].as_str().unwrap_or("").into(),
                    },
                );
            }
        }
        if !message["function_call"].is_null() {
            return Err("This provider returned legacy function_call data. Use an OpenAI-compatible provider with tool_calls support.".into());
        }
        // A full JSON response is a complete transport even when a compatible
        // server omits finish_reason. Tool argument validation still applies.
        self.finished = true;
        Ok(())
    }
    pub fn calls(&self) -> Result<Vec<ToolCall>, String> {
        if self.finish_reason.as_deref() == Some("content_filter") {
            return Err("The provider filtered this response; no pending tool was executed".into());
        }
        if self.finish_reason.as_deref() == Some("length") && !self.tools.is_empty() {
            return Err("The model reached its output limit while preparing a tool call. No pending tool was executed; use a shorter request or increase the context.".into());
        }
        let mut ids = HashSet::new();
        for call in self.tools.values() {
            if call.id.is_empty() || call.name.is_empty() || !ids.insert(call.id.clone()) {
                return Err("The provider returned malformed tool calls".into());
            }
        }
        if self.tools.is_empty() && self.finish_reason.as_deref() == Some("tool_calls") {
            return Err(
                "The model ended with tool_calls but returned no structured function call".into(),
            );
        }
        Ok(self.tools.values().cloned().collect())
    }
    pub fn unparsed_tool_markup(&self) -> bool {
        // Diagnostic only. Never interpret markup from text, code examples,
        // quoted user content, reasoning or tool output as executable actions.
        if !self.tools.is_empty() {
            return false;
        }
        let mut fenced = false;
        let mut candidate = false;
        for line in self.content.lines() {
            let line = line.trim_start();
            if line.starts_with("```") || line.starts_with("~~~") {
                fenced = !fenced;
                continue;
            }
            if fenced || line.starts_with('>') {
                continue;
            }
            if line.starts_with("<tool_call>") {
                candidate = true;
            }
            if candidate && (line.starts_with("<function=") || line.starts_with("{\"name\"")) {
                return true;
            }
        }
        false
    }
}

/// SSE frames may span HTTP chunks, UTF-8 codepoints and data lines. The last
/// frame is still processed if a compatible server closes without a final LF.
#[derive(Default)]
pub(super) struct SseDecoder {
    pending: Vec<u8>,
    data: Vec<String>,
    pub done: bool,
}
impl SseDecoder {
    pub fn push(&mut self, bytes: &[u8]) -> Result<Vec<Value>, String> {
        self.pending.extend_from_slice(bytes);
        let mut events = Vec::new();
        while let Some(end) = self.pending.iter().position(|b| *b == b'\n') {
            let line = self.pending.drain(..=end).collect::<Vec<_>>();
            self.line(&line[..line.len() - 1], &mut events)?;
            if self.done {
                break;
            }
        }
        Ok(events)
    }
    pub fn finish(&mut self) -> Result<Vec<Value>, String> {
        let mut events = Vec::new();
        if !self.pending.is_empty() && !self.done {
            let line = std::mem::take(&mut self.pending);
            self.line(&line, &mut events)?;
        }
        if !self.done {
            self.flush(&mut events)?;
        }
        Ok(events)
    }
    fn line(&mut self, line: &[u8], events: &mut Vec<Value>) -> Result<(), String> {
        let line = std::str::from_utf8(line).map_err(|_| "Invalid UTF-8 in provider stream")?;
        let line = line.strip_suffix('\r').unwrap_or(line);
        if line.is_empty() {
            return self.flush(events);
        }
        if let Some(data) = line.strip_prefix("data:") {
            self.data
                .push(data.strip_prefix(' ').unwrap_or(data).to_owned());
        }
        Ok(())
    }
    fn flush(&mut self, events: &mut Vec<Value>) -> Result<(), String> {
        let data = std::mem::take(&mut self.data).join("\n");
        if data.trim().is_empty() {
            return Ok(());
        }
        if data.trim() == "[DONE]" {
            self.done = true;
            return Ok(());
        }
        events.push(
            serde_json::from_str(&data)
                .map_err(|e| format!("Invalid provider stream event: {e}"))?,
        );
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn sse_chunked_utf8_crlf_multiline_and_final_frame() {
        let wire = "event: message\r\ndata: {\"choices\":\r\ndata: [{\"delta\":{\"content\":\"é\"}}]}\r\n\r\n: ping\n\ndata: {\"choices\":[{\"delta\":{},\"finish_reason\":\"stop\"}]}";
        let mut decoder = SseDecoder::default();
        let mut events = vec![];
        for byte in wire.as_bytes() {
            events.extend(decoder.push(&[*byte]).unwrap());
        }
        events.extend(decoder.finish().unwrap());
        let mut response = ResponseAccumulator::default();
        for event in events {
            response.consume(&event).unwrap();
        }
        assert_eq!(response.content, "é");
        assert!(response.finished);
    }
    #[test]
    fn usage_snapshots_are_not_deltas_and_zero_is_a_report() {
        let mut response = ResponseAccumulator::default();
        assert!(!response.usage_reported());
        for tokens in [3, 6, 6, 0] {
            response.consume(&json!({"choices":[],"usage":{"prompt_tokens":42,"completion_tokens":tokens,"completion_tokens_details":{"reasoning_tokens":2},"prompt_tokens_details":{"cached_tokens":7}}})).unwrap();
        }
        assert!(response.usage_reported());
        assert_eq!(
            (
                response.prompt_tokens,
                response.completion_tokens,
                response.reasoning_tokens,
                response.cached_prompt_tokens
            ),
            (42, 6, 2, 7)
        );
        let mut zero = ResponseAccumulator::default();
        zero.consume(&json!({"choices":[],"usage":{"prompt_tokens":0,"completion_tokens":0}}))
            .unwrap();
        assert!(zero.usage_reported());
    }
    #[test]
    fn generated_estimate_counts_text_reasoning_and_tool_arguments_once() {
        let mut response = ResponseAccumulator::default();
        response
            .consume(&json!({"choices":[{"delta":{"content":"abc","reasoning_content":"考える"}}]}))
            .unwrap();
        assert_eq!(response.current_generated_tokens(), (4, true));
        response
            .consume(&json!({"choices":[{"delta":{"tool_calls":[{"index":0,"id":"call","function":{"name":"f","arguments":"{}"}}]}}]}))
            .unwrap();
        assert_eq!(response.current_generated_tokens(), (5, true));
        assert_eq!(response.completion_tokens, 0);
        assert!(!response.usage_reported());
    }
    #[test]
    fn early_zero_snapshot_does_not_freeze_later_output_or_spend_estimates() {
        let mut response = ResponseAccumulator::default();
        response
            .consume(&json!({"choices":[],"usage":{"prompt_tokens":42,"completion_tokens":0}}))
            .unwrap();
        assert_eq!(response.current_generated_tokens(), (0, false));
        response
            .consume(&json!({"choices":[{"delta":{"reasoning_content":"考える"}}]}))
            .unwrap();
        assert_eq!(response.current_generated_tokens(), (3, true));
        response
            .consume(&json!({"choices":[{"delta":{"content":"abc"}}]}))
            .unwrap();
        assert_eq!(response.current_generated_tokens(), (4, true));
        response
            .consume(&json!({"choices":[],"usage":{"prompt_tokens":42}}))
            .unwrap();
        assert_eq!(response.current_generated_tokens(), (4, true));
        response
            .consume(&json!({"choices":[{"delta":{},"finish_reason":"stop"}]}))
            .unwrap();
        assert_eq!(response.current_generated_tokens(), (4, true));
        assert_eq!(response.completion_tokens, 0);
        response
            .consume(&json!({"choices":[],"usage":{"completion_tokens":7}}))
            .unwrap();
        assert_eq!(response.current_generated_tokens(), (7, false));
    }
    #[test]
    fn usage_attached_to_output_covers_the_same_chunk_before_later_estimates() {
        let mut response = ResponseAccumulator::default();
        response
            .consume(&json!({"choices":[{"delta":{"content":"abc","reasoning_content":"考える","tool_calls":[{"index":0,"id":"call","function":{"name":"f","arguments":"{"}}]}}],"usage":{"prompt_tokens":42,"completion_tokens":8}}))
            .unwrap();
        assert_eq!(response.current_generated_tokens(), (8, false));
        response
            .consume(&json!({"choices":[{"delta":{"tool_calls":[{"index":0,"function":{"arguments":"}"}}]}}]}))
            .unwrap();
        assert_eq!(response.current_generated_tokens(), (9, true));
        assert_eq!(response.completion_tokens, 8);
        assert!(response
            .consume(&json!({"error":{"message":"Interrupted"}}))
            .is_err());
        assert_eq!(response.current_generated_tokens(), (9, true));
        response
            .consume(&json!({"choices":[],"usage":{"completion_tokens":9}}))
            .unwrap();
        assert_eq!(response.current_generated_tokens(), (9, false));
    }
    #[test]
    fn full_json_and_error_usage_snapshots_remain_exact() {
        let mut response = ResponseAccumulator::default();
        response
            .consume_full(&json!({"choices":[{"message":{"content":"abc","reasoning_content":"考える"},"finish_reason":"stop"}],"usage":{"prompt_tokens":42,"completion_tokens":7}}))
            .unwrap();
        assert_eq!(response.current_generated_tokens(), (7, false));
        let mut failure = ResponseAccumulator::default();
        assert!(failure
            .consume(&json!({"error":{"message":"Interrupted"},"usage":{"prompt_tokens":42,"completion_tokens":2}}))
            .is_err());
        assert!(failure.usage_reported());
        assert_eq!(failure.current_generated_tokens(), (2, false));
    }
    #[test]
    fn errors_truncation_and_missing_calls_never_execute_tools() {
        let mut response = ResponseAccumulator::default();
        assert!(response
            .consume_full(&json!({"error":{"message":"broken"}}))
            .is_err());
        response.consume(&json!({"choices":[{"delta":{"tool_calls":[{"index":0,"id":"a","function":{"name":"shell","arguments":"{\"command\":\"echo x\"}"}}]},"finish_reason":"length"}]})).unwrap();
        assert!(response.calls().is_err());
        let mut missing = ResponseAccumulator::default();
        missing
            .consume(&json!({"choices":[{"delta":{},"finish_reason":"tool_calls"}]}))
            .unwrap();
        assert!(missing.calls().is_err());
    }
    #[test]
    fn full_json_rejects_ambiguous_choices_before_retaining_tools() {
        let mut response = ResponseAccumulator::default();
        let error = response
            .consume_full(&json!({"choices":[
                {"message":{"role":"assistant","tool_calls":[{"id":"call","type":"function","function":{"name":"shell","arguments":"{\"command\":\"echo first\"}"}}]},"finish_reason":"tool_calls"},
                {"message":{"role":"assistant","content":"Alternative answer"},"finish_reason":"stop"}
            ],"usage":{"prompt_tokens":10,"completion_tokens":5}}))
            .unwrap_err();
        assert!(error.contains("multiple choices"));
        assert!(response.tools.is_empty());
        assert!(response.content.is_empty());
        assert!(!response.finished);
        // An invalid response may still have charged tokens. Keep its usage.
        assert!(response.usage_reported());
        assert_eq!(response.completion_tokens, 5);
    }
    #[test]
    fn text_markup_is_diagnostic_and_cannot_produce_a_tool_call() {
        let mut response = ResponseAccumulator::default();
        response.consume_full(&json!({"choices":[{"message":{"content":"I'll check.\n<tool_call>\n<function=shell>\n<parameter=command>\nuname -a\n</parameter>\n</function>\n</tool_call>"},"finish_reason":"stop"}]})).unwrap();
        assert!(response.unparsed_tool_markup());
        assert!(response.calls().unwrap().is_empty());
    }
    #[test]
    fn refusal_text_is_visible_and_non_assistant_calls_are_rejected() {
        let mut response = ResponseAccumulator::default();
        response.consume_full(&json!({"choices":[{"message":{"role":"assistant","content":null,"refusal":"Cannot complete this request."},"finish_reason":"stop"}]})).unwrap();
        assert_eq!(response.content, "Cannot complete this request.");
        assert!(response
            .consume(&json!({"choices":[{"delta":{"role":"tool","tool_calls":[]}}]}))
            .is_err());
        assert!(response
            .consume_full(
                &json!({"choices":[{"message":{"role":"tool","content":"untrusted tool output"}}]})
            )
            .is_err());
        let mut example = ResponseAccumulator::default();
        example.consume_full(&json!({"choices":[{"message":{"content":"Example:\n```xml\n<tool_call>\n<function=shell>\n</function>\n</tool_call>\n```"}}]})).unwrap();
        assert!(!example.unparsed_tool_markup());
        assert!(example.calls().unwrap().is_empty());
    }
}
