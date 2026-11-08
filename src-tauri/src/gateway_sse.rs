//! Keep incomplete SSE data off the wire so model teardown can be reported as
//! a valid event, even if the native socket ends halfway through a JSON token.
//! Metadata/comment lines may pass immediately: they do not dispatch data, and
//! moving them ahead of buffered data lines within the same event is equivalent
//! in SSE. No JSON parsing, normalization or cumulative reply limit is applied.
use axum::body::Bytes;
use futures_util::{Stream, StreamExt};
use std::{collections::VecDeque, io};

use crate::agent::MAX_STREAM_EVENT_BYTES;
const MAX_LINE_BYTES: usize = MAX_STREAM_EVENT_BYTES + b"data: ".len();

#[derive(Default)]
struct EventFrames {
    line: Vec<u8>,
    data: Vec<u8>,
    data_bytes: usize,
    has_data: bool,
    skip_lf: bool,
    buffered_cr: bool,
    failed: bool,
}
impl EventFrames {
    fn push<'a>(
        &'a mut self,
        mut bytes: &'a [u8],
    ) -> impl Iterator<Item = Result<Bytes, String>> + 'a {
        std::iter::from_fn(move || {
            if self.failed {
                return None;
            }
            match self.next(&mut bytes) {
                Ok(Some(frame)) => Some(Ok(frame)),
                Ok(None) => None,
                Err(error) => {
                    self.failed = true;
                    self.discard_pending();
                    Some(Err(error))
                }
            }
        })
    }
    fn next(&mut self, bytes: &mut &[u8]) -> Result<Option<Bytes>, String> {
        while !bytes.is_empty() {
            if self.skip_lf {
                self.skip_lf = false;
                if bytes[0] == b'\n' {
                    *bytes = &bytes[1..];
                    if self.buffered_cr {
                        self.data.push(b'\n');
                    } else {
                        return Ok(Some(Bytes::from_static(b"\n")));
                    }
                    continue;
                }
            }
            let end = bytes.iter().position(|b| matches!(b, b'\r' | b'\n'));
            let segment = &bytes[..end.unwrap_or(bytes.len())];
            if self.line.len().saturating_add(segment.len()) > MAX_LINE_BYTES {
                return Err("Provider stream line exceeded the 8 MB buffer limit".into());
            }
            self.line.extend_from_slice(segment);
            let Some(end) = end else {
                *bytes = &[];
                break;
            };
            let delimiter = bytes[end];
            self.line.push(delimiter);
            self.skip_lf = delimiter == b'\r';
            *bytes = &bytes[end + 1..];
            let line = std::mem::take(&mut self.line);
            if let Some(frame) = self.complete_line(line, true)? {
                return Ok(Some(frame));
            }
        }
        Ok(None)
    }
    fn complete_line(&mut self, raw: Vec<u8>, terminated: bool) -> Result<Option<Bytes>, String> {
        let line = if terminated {
            &raw[..raw.len() - 1]
        } else {
            raw.as_slice()
        };
        self.buffered_cr = false;
        if line.is_empty() {
            if self.has_data {
                self.data.extend_from_slice(&raw);
                self.data_bytes = 0;
                self.has_data = false;
                return Ok(Some(Bytes::from(std::mem::take(&mut self.data))));
            }
            return Ok(Some(Bytes::from(raw)));
        }
        // SSE permits a field without a colon; `data` then means an empty
        // data line, which still contributes a joined payload newline.
        let payload = if line == b"data" {
            Some(b"".as_slice())
        } else {
            line.strip_prefix(b"data:")
        };
        if let Some(payload) = payload {
            let payload = payload.strip_prefix(b" ").unwrap_or(payload);
            let size = self
                .data_bytes
                .saturating_add(usize::from(self.has_data))
                .saturating_add(payload.len());
            if size > MAX_STREAM_EVENT_BYTES {
                return Err("Provider stream event exceeded the 8 MB per-event limit".into());
            }
            self.data_bytes = size;
            self.has_data = true;
            self.buffered_cr = terminated && raw.last() == Some(&b'\r');
            self.data.extend_from_slice(&raw);
            return Ok(None);
        }
        Ok(Some(Bytes::from(raw)))
    }
    fn finish(&mut self) -> Result<Vec<Bytes>, String> {
        if self.failed {
            return Ok(Vec::new());
        }
        let mut frames = Vec::new();
        if !self.line.is_empty() {
            let line = std::mem::take(&mut self.line);
            if line.starts_with(b"data:") || line == b"data" {
                self.complete_line(line, false)?;
            } else {
                // Unlike a complete metadata line, an unterminated metadata
                // tail cannot move ahead of data: it would consume that data
                // as part of its own field/comment. Preserve ordinary EOF order.
                self.data.extend_from_slice(&line);
            }
        }
        // Preserve compatible providers which terminate their final data event
        // at ordinary EOF rather than with an empty line. An interrupted socket
        // instead drops this buffer before it can become a malformed event.
        if !self.data.is_empty() {
            frames.push(Bytes::from(std::mem::take(&mut self.data)));
        }
        self.data_bytes = 0;
        self.has_data = false;
        Ok(frames)
    }
    fn discard_pending(&mut self) {
        self.line.clear();
        self.data.clear();
        self.data_bytes = 0;
        self.has_data = false;
    }
}

/// Apply only to upstream SSE. The caller may then replace a terminating chunk
/// with a memory-pressure event; no partial native data has reached its client.
pub(super) fn complete_events<S, E>(stream: S) -> impl Stream<Item = Result<Bytes, io::Error>>
where
    S: Stream<Item = Result<Bytes, E>> + Send + 'static,
    E: std::error::Error + Send + Sync + 'static,
{
    futures_util::stream::unfold(
        (
            Box::pin(stream),
            EventFrames::default(),
            VecDeque::<Result<Bytes, io::Error>>::new(),
            false,
        ),
        |(mut stream, mut frames, mut ready, mut ended)| async move {
            loop {
                if let Some(item) = ready.pop_front() {
                    if item.is_err() {
                        ended = true;
                        frames.discard_pending();
                    }
                    return Some((item, (stream, frames, ready, ended)));
                }
                if ended {
                    return None;
                }
                match stream.next().await {
                    Some(Ok(chunk)) => {
                        ready.extend(frames.push(&chunk).map(|r| r.map_err(io::Error::other)))
                    }
                    Some(Err(error)) => {
                        frames.discard_pending();
                        ended = true;
                        ready.push_back(Err(io::Error::other(error)));
                    }
                    None => {
                        ended = true;
                        match frames.finish() {
                            Ok(tail) => ready.extend(tail.into_iter().map(Ok)),
                            Err(error) => ready.push_back(Err(io::Error::other(error))),
                        }
                    }
                }
            }
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    fn collect(frames: &mut EventFrames, bytes: &[u8]) -> Vec<Bytes> {
        frames.push(bytes).collect::<Result<Vec<_>, _>>().unwrap()
    }
    fn joined(frames: Vec<Bytes>) -> Vec<u8> {
        frames.into_iter().flat_map(|b| b.to_vec()).collect()
    }
    #[test]
    fn fragmented_utf8_and_json_do_not_leave_partial_data_on_wire() {
        for ending in ["\n", "\r\n", "\r"] {
            let wire = format!("data: {{\"text\":\"é\"}}{ending}{ending}");
            let mut frames = EventFrames::default();
            let mut emitted = Vec::new();
            for byte in wire.bytes() {
                emitted.extend(collect(&mut frames, &[byte]));
            }
            emitted.extend(frames.finish().unwrap());
            assert_eq!(joined(emitted), wire.as_bytes());
        }
        let mut frames = EventFrames::default();
        assert!(collect(&mut frames, b"data: {\"text\":\"").is_empty());
        assert!(collect(&mut frames, "é".as_bytes()).is_empty());
        assert_eq!(
            joined(collect(&mut frames, b"\"}\n\n")),
            "data: {\"text\":\"é\"}\n\n".as_bytes()
        );
    }
    #[test]
    fn interruption_discards_only_incomplete_data_before_valid_error() {
        let mut frames = EventFrames::default();
        let mut output = joined(collect(
            &mut frames,
            b"data: {\"text\":\"kept\"}\n\ndata: {\"text\":\"unfinished",
        ));
        frames.discard_pending();
        output.extend_from_slice(b"data: {\"error\":{\"type\":\"memory_pressure\"}}\n\n");
        assert_eq!(
            String::from_utf8(output).unwrap(),
            "data: {\"text\":\"kept\"}\n\ndata: {\"error\":{\"type\":\"memory_pressure\"}}\n\n"
        );
    }
    #[test]
    fn ordinary_eof_preserves_compatible_unterminated_final_events() {
        for wire in [
            b"data: {\"text\":\"final\"}".as_slice(),
            b"data: {\ndata: \"text\":\"final\"}\n",
            b": keepalive\n",
            b"data: {}\n: unfinished comment",
            b"data: {}\nid: unfinished id",
        ] {
            let mut frames = EventFrames::default();
            let mut output = collect(&mut frames, wire);
            output.extend(frames.finish().unwrap());
            assert_eq!(joined(output), wire);
        }
    }
    #[test]
    fn metadata_can_stream_without_accumulating_or_dispatching_buffered_data() {
        let mut frames = EventFrames::default();
        assert!(collect(&mut frames, b"data: {\n").is_empty());
        for _ in 0..10 {
            let comment = format!(": {}\n", "x".repeat(1_000_000));
            assert_eq!(
                joined(collect(&mut frames, comment.as_bytes())),
                comment.as_bytes()
            );
            assert_eq!(frames.data, b"data: {\n");
        }
        let metadata = b"event: result\nid: 4\nretry: 1000\n";
        assert_eq!(joined(collect(&mut frames, metadata)), metadata);
        assert_eq!(
            joined(collect(&mut frames, b"data: \"text\":\"ok\"}\n\n")),
            b"data: {\ndata: \"text\":\"ok\"}\n\n"
        );
    }
    #[test]
    fn colonless_data_is_buffered_in_order_and_counts_a_payload_newline() {
        let wire = b"data: {\ndata\ndata: \"value\":1}\n\n";
        let mut frames = EventFrames::default();
        assert_eq!(joined(collect(&mut frames, wire)), wire);
        for extra in [0, 1] {
            let wire = format!(
                "data: {}\ndata\n\n",
                " ".repeat(MAX_STREAM_EVENT_BYTES - 1 + extra)
            );
            let mut frames = EventFrames::default();
            let output = frames.push(wire.as_bytes()).collect::<Result<Vec<_>, _>>();
            if extra == 0 {
                assert_eq!(joined(output.unwrap()), wire.as_bytes());
            } else {
                assert!(output.unwrap_err().contains("per-event limit"));
            }
        }
    }

    #[test]
    fn event_limit_is_shared_with_agent_and_never_counts_total_reply_or_prefixes() {
        let data = format!("data: {}\n\n", " ".repeat(MAX_STREAM_EVENT_BYTES));
        let mut frames = EventFrames::default();
        for _ in 0..2 {
            assert_eq!(
                joined(collect(&mut frames, data.as_bytes())),
                data.as_bytes()
            );
        }
        let bad = format!("data: {}\n\n", " ".repeat(MAX_STREAM_EVENT_BYTES + 1));
        assert!(frames
            .push(bad.as_bytes())
            .collect::<Result<Vec<_>, _>>()
            .unwrap_err()
            .contains("8 MB"));
        assert!(frames.data.is_empty() && frames.line.is_empty());
    }
    #[test]
    fn multiple_frames_before_a_bad_one_are_emitted_before_error() {
        let wire = format!(
            "data: {{}}\n\ndata: {{}}\n\ndata: {}",
            "x".repeat(MAX_LINE_BYTES)
        );
        let mut frames = EventFrames::default();
        let mut output = frames.push(wire.as_bytes());
        assert_eq!(output.next().unwrap().unwrap(), "data: {}\n\n");
        assert_eq!(output.next().unwrap().unwrap(), "data: {}\n\n");
        assert!(output.next().unwrap().is_err());
        assert!(output.next().is_none());
    }
    #[tokio::test]
    async fn stream_adapter_flushes_normal_eof_and_drops_transport_error_partial() {
        for fails in [false, true] {
            let mut chunks = vec![Ok(Bytes::from_static(b"data: {}\n\ndata: {\"partial\":"))];
            if fails {
                chunks.push(Err(io::Error::other("native socket closed")));
            }
            let output: Vec<_> = complete_events(futures_util::stream::iter(chunks))
                .collect()
                .await;
            assert_eq!(output[0].as_ref().unwrap(), "data: {}\n\n");
            if fails {
                assert!(output[1].is_err());
            } else {
                assert_eq!(output[1].as_ref().unwrap(), "data: {\"partial\":");
            }
        }
    }
}
