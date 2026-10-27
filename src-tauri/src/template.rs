//! Conservative, execution-free extraction from Jinja code, never model names.
//! Only an explicit rejecting membership guard establishes an effort domain.
use crate::gguf::ModelCapabilities;
fn literal(token: &str) -> Option<String> {
    let q = token.as_bytes().first()?;
    if (*q == b'\'' || *q == b'"') && token.as_bytes().last() == Some(q) {
        Some(token[1..token.len() - 1].to_owned())
    } else {
        None
    }
}
fn lex(code: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut chars = code.char_indices().peekable();
    while let Some((start, ch)) = chars.next() {
        if ch.is_whitespace() {
            continue;
        }
        if ch == '\'' || ch == '"' {
            let mut end = start + ch.len_utf8();
            while let Some((i, c)) = chars.next() {
                end = i + c.len_utf8();
                if c == '\\' {
                    if let Some((i, c)) = chars.next() {
                        end = i + c.len_utf8();
                    }
                } else if c == ch {
                    break;
                }
            }
            out.push(code[start..end].to_owned());
        } else if ch.is_ascii_alphanumeric() || ch == '_' {
            let mut end = start + 1;
            while let Some((i, c)) = chars.peek() {
                if !c.is_ascii_alphanumeric() && *c != '_' {
                    break;
                }
                end = *i + 1;
                chars.next();
            }
            out.push(code[start..end].to_owned());
        } else {
            out.push(ch.to_string());
        }
    }
    out
}
fn end_of_tag(text: &str, close: &str, comment: bool) -> Option<usize> {
    let mut quote = None;
    let mut escaped = false;
    for (i, ch) in text.char_indices() {
        if !comment {
            if escaped {
                escaped = false;
                continue;
            }
            if let Some(q) = quote {
                if ch == '\\' {
                    escaped = true;
                } else if ch == q {
                    quote = None;
                }
                continue;
            }
            if ch == '\'' || ch == '"' {
                quote = Some(ch);
                continue;
            }
        }
        if text[i..].starts_with(close) {
            return Some(i);
        }
    }
    None
}
fn segments(template: &str) -> Vec<Vec<String>> {
    let mut rest = template;
    let mut out = Vec::new();
    let mut raw = false;
    while let Some(start) = rest.find('{') {
        rest = &rest[start..];
        let (close, comment) = if rest.starts_with("{#") {
            ("#}", true)
        } else if rest.starts_with("{%") {
            ("%}", false)
        } else if rest.starts_with("{{") {
            ("}}", false)
        } else {
            rest = &rest[1..];
            continue;
        };
        let Some(end) = end_of_tag(&rest[2..], close, comment).map(|n| n + 2) else {
            break;
        };
        let tokens = lex(rest[2..end].trim_matches(|c| c == '-' || c == '+' || c == ' '));
        if tokens.first().is_some_and(|t| t == "endraw") {
            raw = false;
        } else if tokens.first().is_some_and(|t| t == "raw") {
            raw = true;
        } else if !comment && !raw {
            out.push(tokens);
        }
        rest = &rest[end + 2..];
    }
    out
}
pub fn capabilities(template: &str) -> ModelCapabilities {
    let code = segments(template);
    let has = |name: &str| code.iter().flatten().any(|t| t == name);
    let mut result = ModelCapabilities {
        source: "gguf-chat-template".into(),
        ..Default::default()
    };
    if has("enable_thinking")
        || has("reasoning_effort")
        || has("reasoning_content")
        || code
            .iter()
            .flatten()
            .any(|t| literal(t).is_some_and(|s| s.contains("<think>")))
    {
        result.reasoning = Some(true);
    }
    if has("enable_thinking") {
        result.thinking_toggle = Some(true);
    }
    if has("tools") && has("tool_calls") {
        result.tool_calls = Some(true);
    }
    if !has("reasoning_effort") {
        return result;
    }
    result.reasoning_effort = Some(true);
    let mut defaults = Vec::new();
    let mut names = vec!["reasoning_effort".to_owned()];
    for (index, tokens) in code.iter().enumerate() {
        if tokens.len() >= 4 && tokens[0] == "set" && tokens[2] == "=" {
            let direct = tokens.len() == 4 && names.contains(&tokens[3]);
            let default = tokens.len() == 9
                && names.contains(&tokens[3])
                && tokens[4..7] == ["|", "default", "("]
                && tokens[8] == ")";
            if direct || default {
                if !names.contains(&tokens[1]) {
                    names.push(tokens[1].clone());
                }
                if default {
                    if let Some(v) = literal(&tokens[7]) {
                        defaults.push(v);
                    }
                }
            } else if names.contains(&tokens[1]) {
                // Conditional missing-value defaults are safe; arbitrary rewritten
                // aliases are not evidence about the request's effort domain.
                let conditional_default = tokens.len() == 4
                    && code
                        .get(index.wrapping_sub(1))
                        .is_some_and(|t| t == &["if", tokens[1].as_str(), "is", "not", "defined"]);
                if conditional_default {
                    if let Some(v) = literal(&tokens[3]) {
                        defaults.push(v);
                    }
                } else {
                    names.retain(|n| n != &tokens[1]);
                }
            }
        }
    }
    let mut domains = Vec::new();
    for (index, tokens) in code.iter().enumerate() {
        // A negative domain followed immediately by raise_exception and endif:
        // no nested conditions, unrelated literals or example prose are accepted.
        if tokens.len() < 7
            || tokens[0] != "if"
            || !names.contains(&tokens[1])
            || tokens[2..4] != ["not", "in"]
            || !["(", "["].contains(&tokens[4].as_str())
        {
            continue;
        }
        let closing = if tokens[4] == "(" { ")" } else { "]" };
        if tokens.last().map(String::as_str) != Some(closing) {
            continue;
        }
        let Some(raise) = code.get(index + 1) else {
            continue;
        };
        if raise.first().map(String::as_str) != Some("raise_exception")
            || code
                .get(index + 2)
                .and_then(|t| t.first())
                .map(String::as_str)
                != Some("endif")
        {
            continue;
        }
        let mut values = Vec::new();
        let mut valid = true;
        let mut want_value = true;
        for t in &tokens[5..tokens.len() - 1] {
            if want_value {
                if let Some(v) = literal(t).filter(|v| {
                    !v.is_empty()
                        && v.len() <= 32
                        && v.bytes()
                            .all(|c| c.is_ascii_alphanumeric() || c == b'_' || c == b'-')
                }) {
                    values.push(v);
                } else {
                    valid = false;
                    break;
                }
            } else if t != "," {
                valid = false;
                break;
            }
            want_value = !want_value;
        }
        if valid && !values.is_empty() {
            values.sort();
            values.dedup();
            domains.push(values);
        }
    }
    if let Some(first) = domains.first() {
        if domains.iter().all(|d| d == first) {
            let mut levels = first.clone();
            const ORDER: &[&str] = &["none", "minimal", "low", "medium", "high", "xhigh", "max"];
            levels.sort_by_key(|v| {
                ORDER
                    .iter()
                    .position(|known| *known == v)
                    .unwrap_or(ORDER.len())
            });
            result.reasoning_effort_levels = Some(levels);
        }
    }
    defaults.sort();
    defaults.dedup();
    if defaults.len() == 1 {
        result.reasoning_effort_default = defaults.pop();
    }
    if result.reasoning_effort_default.as_ref().is_some_and(|v| {
        result
            .reasoning_effort_levels
            .as_ref()
            .is_some_and(|d| !d.contains(v))
    }) {
        result.reasoning_effort_default = None;
    }
    result
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn quoted_delimiters_are_not_code_and_ambiguous_defaults_stay_unknown() {
        let example = r#"{{ "}} {% if reasoning_effort not in ['low'] %}{{ raise_exception('x') }}{% endif %}" }}"#;
        assert!(capabilities(example).reasoning_effort_levels.is_none());
        let c = capabilities("{% set a = reasoning_effort|default('low') %}{% set b = reasoning_effort|default('high') %}{% if reasoning_effort not in ['low','high'] %}{{ raise_exception('x') }}{% endif %}");
        assert!(c.reasoning_effort_default.is_none());
        assert!(c.reasoning_effort_levels.is_some());
    }
    #[test]
    fn explicit_qwen_domain_and_default_are_extracted_without_exec() {
        let t = "{% set resolved_reasoning_effort = reasoning_effort|default('xhigh') %}{% if resolved_reasoning_effort not in ('xhigh', 'medium', 'low') %}{{ raise_exception('unsupported') }}{% endif %}{% if enable_thinking %}{{ '<think>' }}{% endif %}{% for tool in tools %}{% for call in message.tool_calls %}{% endfor %}{% endfor %}";
        let c = capabilities(t);
        assert_eq!(
            c.reasoning_effort_levels.unwrap(),
            ["low", "medium", "xhigh"]
        );
        assert_eq!(c.reasoning_effort_default.as_deref(), Some("xhigh"));
        assert_eq!(c.tool_calls, Some(true));
    }
    #[test]
    fn comments_examples_branches_and_nested_guards_do_not_invent_a_domain() {
        for t in ["{# reasoning_effort low high #}", "{% raw %}{% if reasoning_effort not in ['low'] %}{{ raise_exception('x') }}{% endif %}{% endraw %}", "{{ \"reasoning_effort not in ['low','high']\" }}", "{% if reasoning_effort == 'low' %}low{% endif %}", "{% if reasoning_effort not in ['low'] %}{% if foo %}{{ raise_exception('x') }}{% endif %}{% endif %}"] { assert!(capabilities(t).reasoning_effort_levels.is_none()); }
    }
}
