//! Conservative, execution-free extraction from Jinja code, never model names.
//! Only an explicit rejecting membership guard establishes an effort domain.
use crate::gguf::ModelCapabilities;
fn literal(token: &str) -> Option<String> {
    let q = token.as_bytes().first()?;
    if token.len() >= 2 && (*q == b'\'' || *q == b'"') && token.as_bytes().last() == Some(q) {
        Some(token[1..token.len() - 1].to_owned())
    } else {
        None
    }
}
fn effort_label(token: &str) -> Option<String> {
    literal(token).filter(|value| {
        !value.is_empty()
            && value.len() <= 32
            && value
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || c == b'_' || c == b'-')
    })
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
        let statement = rest.starts_with("{%");
        let tokens = lex(rest[2..end].trim_matches(|c| c == '-' || c == '+' || c == ' '));
        if statement && tokens.first().is_some_and(|t| t == "endraw") {
            raw = false;
        } else if statement && tokens.first().is_some_and(|t| t == "raw") {
            raw = true;
        } else if !comment && !raw {
            out.push(tokens);
        }
        rest = &rest[end + 2..];
    }
    out
}
#[derive(Clone, Default, PartialEq, Eq)]
struct EffortBinding {
    rewrites: Vec<(String, String)>,
    defaults: Vec<String>,
}
impl EffortBinding {
    fn resolve(&self, value: &str) -> String {
        self.rewrites
            .iter()
            .fold(value.to_owned(), |value, (from, to)| {
                if &value == from {
                    to.clone()
                } else {
                    value
                }
            })
    }
}
type Bindings = std::collections::BTreeMap<String, EffortBinding>;
enum FlowFrame {
    Conditional {
        entry: Bindings,
        branches: Vec<Bindings>,
        has_else: bool,
    },
    Local(Bindings),
}
fn scalar_assignment(tokens: &[String]) -> Option<(String, String)> {
    if tokens.len() == 4 && tokens[0] == "set" && tokens[2] == "=" {
        Some((tokens[1].clone(), effort_label(&tokens[3])?))
    } else {
        None
    }
}
fn literal_normalization(
    code: &[Vec<String>],
    index: usize,
    bindings: &Bindings,
) -> Option<(String, String, String)> {
    let tokens = code.get(index)?;
    if tokens.len() != 5
        || tokens[0] != "if"
        || tokens[2..4] != ["=", "="]
        || code.get(index + 2)? != &["endif"]
    {
        return None;
    }
    let (name, from) = if bindings.contains_key(&tokens[1]) {
        (tokens[1].clone(), effort_label(&tokens[4])?)
    } else {
        (tokens[4].clone(), effort_label(&tokens[1])?)
    };
    if !bindings.contains_key(&name) {
        return None;
    }
    let (assigned, to) = scalar_assignment(code.get(index + 1)?)?;
    (assigned == name).then_some((name, from, to))
}
fn missing_default(
    code: &[Vec<String>],
    index: usize,
    bindings: &Bindings,
) -> Option<(String, String)> {
    let tokens = code.get(index)?;
    if tokens.len() != 5
        || tokens[0] != "if"
        || tokens[2..] != ["is", "not", "defined"]
        || !bindings.contains_key(&tokens[1])
        || code.get(index + 2)? != &["endif"]
    {
        return None;
    }
    let (name, value) = scalar_assignment(code.get(index + 1)?)?;
    (name == tokens[1]).then_some((name, value))
}
fn rejecting_domain(code: &[Vec<String>], index: usize) -> Option<Vec<String>> {
    let tokens = code.get(index)?;
    if tokens.len() < 7
        || tokens[0] != "if"
        || tokens[2..4] != ["not", "in"]
        || !["(", "["].contains(&tokens[4].as_str())
    {
        return None;
    }
    let closing = if tokens[4] == "(" { ")" } else { "]" };
    if tokens.last().map(String::as_str) != Some(closing)
        || code.get(index + 1)?.first().map(String::as_str) != Some("raise_exception")
        || code.get(index + 2)? != &["endif"]
    {
        return None;
    }
    let mut values = Vec::new();
    let mut want_value = true;
    for token in &tokens[5..tokens.len() - 1] {
        if want_value {
            let value = effort_label(token)?;
            if values.len() >= 16 {
                return None;
            }
            values.push(value);
        } else if token != "," {
            return None;
        }
        want_value = !want_value;
    }
    if values.is_empty() {
        return None;
    }
    values.sort();
    values.dedup();
    Some(values)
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
    // Track request provenance at each statement, never retroactively.
    let mut bindings = std::collections::BTreeMap::from([(
        "reasoning_effort".to_owned(),
        EffortBinding::default(),
    )]);
    let mut frames = Vec::new();
    let mut defaults = Vec::new();
    let mut domains = Vec::new();
    let mut index = 0;
    let mut work = 0usize;
    while let Some(tokens) = code.get(index) {
        // Templates are untrusted input. Bound provenance cloning and repeated
        // normalization work; exceeding the budget leaves effort metadata
        // unknown, without discarding independently detected boolean flags.
        let provenance_size: usize = bindings
            .values()
            .map(|binding| 1 + binding.rewrites.len() + binding.defaults.len())
            .sum();
        work = work.saturating_add(1 + provenance_size + frames.len());
        if frames.len() > 128
            || bindings.len() > 256
            || provenance_size > 4096
            || defaults.len() > 256
            || domains.len() > 256
            || work > 65_536
        {
            return result;
        }
        if let Some((name, from, to)) = literal_normalization(&code, index, &bindings) {
            let binding = bindings.get_mut(&name).unwrap();
            binding.rewrites.push((from.clone(), to.clone()));
            for value in &mut binding.defaults {
                if value == &from {
                    *value = to.clone();
                }
            }
            index += 3;
            continue;
        }
        if let Some((name, value)) = missing_default(&code, index, &bindings) {
            bindings.get_mut(&name).unwrap().defaults.push(value);
            index += 3;
            continue;
        }
        if let Some(values) = rejecting_domain(&code, index) {
            if let Some(binding) = bindings.get(&tokens[1]) {
                // Report canonical choices only when every choice survives
                // normalization and the rejecting guard. Input aliases do not
                // invent extra displayed levels.
                if values
                    .iter()
                    .all(|value| values.contains(&binding.resolve(value)))
                {
                    domains.push(values);
                    defaults.extend(binding.defaults.iter().cloned());
                }
            }
        }
        match tokens.first().map(String::as_str) {
            Some("if") => frames.push(FlowFrame::Conditional {
                entry: bindings.clone(),
                branches: Vec::new(),
                has_else: false,
            }),
            Some("elif" | "else") => {
                if let Some(FlowFrame::Conditional {
                    entry,
                    branches,
                    has_else,
                }) = frames.last_mut()
                {
                    defaults.extend(
                        bindings
                            .values()
                            .flat_map(|binding| binding.defaults.iter().cloned()),
                    );
                    branches.push(bindings.clone());
                    bindings = entry.clone();
                    *has_else |= tokens[0] == "else";
                }
            }
            Some("endif") => {
                if let Some(FlowFrame::Conditional {
                    entry,
                    mut branches,
                    has_else,
                }) = frames.pop()
                {
                    defaults.extend(
                        bindings
                            .values()
                            .flat_map(|binding| binding.defaults.iter().cloned()),
                    );
                    branches.push(bindings);
                    if !has_else {
                        branches.push(entry.clone());
                    }
                    bindings = branches[0].clone();
                    bindings.retain(|name, binding| {
                        branches
                            .iter()
                            .all(|branch| branch.get(name) == Some(binding))
                    });
                }
            }
            Some("for" | "macro" | "call" | "block" | "with") => {
                frames.push(FlowFrame::Local(bindings.clone()));
                let local_names: &[String] = if tokens[0] == "for" {
                    &tokens[1..tokens.iter().position(|t| t == "in").unwrap_or(1)]
                } else if tokens[0] == "macro" && tokens.len() > 2 {
                    &tokens[2..]
                } else {
                    &[]
                };
                bindings.retain(|name, _| !local_names.contains(name));
            }
            Some("endfor" | "endmacro" | "endcall" | "endblock" | "endwith") => {
                if let Some(FlowFrame::Local(entry)) = frames.pop() {
                    bindings = entry;
                }
            }
            Some("set") if tokens.len() >= 4 && tokens[2] == "=" => {
                let direct = tokens.len() == 4;
                let default =
                    tokens.len() == 9 && tokens[4..7] == ["|", "default", "("] && tokens[8] == ")";
                let source = (direct || default)
                    .then(|| bindings.get(&tokens[3]).cloned())
                    .flatten();
                if let Some(mut binding) = source {
                    if default {
                        if let Some(value) = effort_label(&tokens[7]) {
                            binding.defaults.push(value);
                        }
                    }
                    bindings.insert(tokens[1].clone(), binding);
                } else {
                    bindings.remove(&tokens[1]);
                }
            }
            _ => {}
        }
        index += 1;
    }
    defaults.extend(
        bindings
            .values()
            .flat_map(|binding| binding.defaults.iter().cloned()),
    );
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
    fn domain(name: &str, values: &str) -> String {
        format!("{{% if {name} not in [{values}] %}}{{{{ raise_exception('unsupported') }}}}{{% endif %}}")
    }
    #[test]
    fn literal_normalization_preserves_canonical_choices_and_default() {
        let template = format!(
            r#"
{{% if enable_thinking is undefined or enable_thinking is true %}}
  {{% set selected = reasoning_effort|default('high') %}}
  {{% if selected == 'high' %}}{{% set selected = 'xhigh' %}}{{% endif %}}
  {}
{{% endif %}}
{{% if selected == 'low' %}}{{% set instructions = 'Keep thinking brief.' %}}{{% endif %}}
"#,
            domain("selected", "'xhigh', 'medium', 'low'")
        );
        let result = capabilities(&template);
        assert_eq!(
            result.reasoning_effort_levels.unwrap(),
            ["low", "medium", "xhigh"]
        );
        assert_eq!(result.reasoning_effort_default.as_deref(), Some("xhigh"));
    }
    #[test]
    fn aliases_are_resolved_at_the_guard_not_before_or_after() {
        assert!(capabilities(&format!(
            "{}{{% set choice = reasoning_effort %}}",
            domain("choice", "'low','high'")
        ))
        .reasoning_effort_levels
        .is_none());
        assert!(capabilities(&format!(
            "{{% set choice = reasoning_effort %}}{{% set choice = 'low' %}}{}",
            domain("choice", "'low','high'")
        ))
        .reasoning_effort_levels
        .is_none());
        assert_eq!(
            capabilities(&format!(
                "{{% set choice = reasoning_effort %}}{}{{% set choice = 'done' %}}",
                domain("choice", "'low','high'")
            ))
            .reasoning_effort_levels
            .unwrap(),
            ["low", "high"]
        );
    }
    #[test]
    fn unknown_conditional_rewrites_do_not_prove_supported_input_choices() {
        for assignment in ["'low'", "other_value", "reasoning_effort|lower"] {
            let template = format!("{{% set choice = reasoning_effort %}}{{% if unrelated %}}{{% set choice = {assignment} %}}{{% endif %}}{}", domain("choice", "'low','high'"));
            assert!(
                capabilities(&template).reasoning_effort_levels.is_none(),
                "{assignment}"
            );
        }
    }
    #[test]
    fn normalization_cannot_make_a_displayed_choice_fail_the_guard() {
        let template = format!("{{% set choice = reasoning_effort %}}{{% if choice == 'low' %}}{{% set choice = 'unsupported' %}}{{% endif %}}{}", domain("choice", "'low','high'"));
        assert!(capabilities(&template).reasoning_effort_levels.is_none());
    }
    #[test]
    fn copied_and_chained_normalizations_are_not_model_specific() {
        let template = format!("{{% set selected = reasoning_effort|default('basic') %}}{{% if 'basic' == selected %}}{{% set selected = 'intermediate' %}}{{% endif %}}{{% if selected == 'intermediate' %}}{{% set selected = 'medium' %}}{{% endif %}}{{% set copied = selected %}}{}", domain("copied", "'medium','max'"));
        let result = capabilities(&template);
        assert_eq!(result.reasoning_effort_levels.unwrap(), ["medium", "max"]);
        assert_eq!(result.reasoning_effort_default.as_deref(), Some("medium"));
    }
    #[test]
    fn branches_only_export_equivalent_request_provenance() {
        let guard = domain("choice", "'minimal','high'");
        let equivalent = format!("{{% if option %}}{{% set choice = reasoning_effort %}}{{% else %}}{{% set choice = reasoning_effort %}}{{% endif %}}{guard}");
        assert_eq!(
            capabilities(&equivalent).reasoning_effort_levels.unwrap(),
            ["minimal", "high"]
        );
        let missing =
            format!("{{% if option %}}{{% set choice = reasoning_effort %}}{{% endif %}}{guard}");
        assert!(capabilities(&missing).reasoning_effort_levels.is_none());
    }
    #[test]
    fn local_aliases_and_shadowed_request_names_do_not_leak() {
        for (open, close) in [
            ("macro example()", "endmacro"),
            ("for item in messages", "endfor"),
            ("with", "endwith"),
        ] {
            let template = format!(
                "{{% {open} %}}{{% set choice = reasoning_effort %}}{{% {close} %}}{}",
                domain("choice", "'low','high'")
            );
            assert!(capabilities(&template).reasoning_effort_levels.is_none());
        }
        let template = format!(
            "{{% macro example(reasoning_effort) %}}{}{{% endmacro %}}",
            domain("reasoning_effort", "'low','high'")
        );
        assert!(capabilities(&template).reasoning_effort_levels.is_none());
    }
    #[test]
    fn missing_value_defaults_stay_supported_without_guessing_a_domain() {
        let template = format!("{{% if reasoning_effort is not defined %}}{{% set reasoning_effort = 'low' %}}{{% endif %}}{}", domain("reasoning_effort", "'low','high'"));
        let result = capabilities(&template);
        assert_eq!(result.reasoning_effort_default.as_deref(), Some("low"));
        assert_eq!(result.reasoning_effort_levels.unwrap(), ["low", "high"]);
        let result = capabilities("{% if enable_thinking %}{% set selected = reasoning_effort|default('medium') %}{% endif %}");
        assert_eq!(result.reasoning_effort_default.as_deref(), Some("medium"));
        assert!(result.reasoning_effort_levels.is_none());
    }
    #[test]
    fn conflicting_guard_domains_stay_unknown_and_other_capabilities_survive() {
        let template = format!("{}{}{{% if enable_thinking %}}{{% for t in tools %}}{{% for c in message.tool_calls %}}{{% endfor %}}{{% endfor %}}{{% endif %}}", domain("reasoning_effort", "'low','high'"), domain("reasoning_effort", "'minimal','max'"));
        let result = capabilities(&template);
        assert!(result.reasoning_effort_levels.is_none());
        assert_eq!(result.reasoning, Some(true));
        assert_eq!(result.thinking_toggle, Some(true));
        assert_eq!(result.tool_calls, Some(true));
    }
    #[test]
    fn malformed_code_never_panics_or_creates_a_domain() {
        for template in [
            "{% macro %}",
            "{% for %}",
            "{% set x = ' %}",
            "{% if reasoning_effort not in ['low',,] %}{{ raise_exception('x') }}{% endif %}",
        ] {
            assert!(capabilities(template).reasoning_effort_levels.is_none());
        }
    }
    #[test]
    fn branch_default_candidates_must_agree() {
        for order in [("low", "high"), ("high", "low")] {
            let template = format!("{{% if enable_thinking %}}{{% set selected = reasoning_effort|default('{}') %}}{{% else %}}{{% set selected = reasoning_effort|default('{}') %}}{{% endif %}}", order.0,order.1);
            assert!(capabilities(&template).reasoning_effort_default.is_none());
        }
    }
    #[test]
    fn comments_and_print_expressions_cannot_open_or_close_raw_blocks() {
        let fake = domain("reasoning_effort", "'fake'");
        for marker in ["{# endraw #}", "{{ endraw }}"] {
            let result = capabilities(&format!("{{% raw %}}{marker}{fake}{{% endraw %}}"));
            assert!(result.reasoning_effort_levels.is_none());
            assert!(result.reasoning_effort.is_none());
        }
        for marker in ["{# raw #}", "{{ raw }}"] {
            let result = capabilities(&format!(
                "{marker}{}",
                domain("reasoning_effort", "'low','high'")
            ));
            assert_eq!(result.reasoning_effort_levels.unwrap(), ["low", "high"]);
        }
    }
    #[test]
    fn pathological_effort_analysis_stays_bounded_and_preserves_other_flags() {
        let guard = domain("reasoning_effort", "'low','high'");
        let flags = "{% if enable_thinking %}{% for t in tools %}{% for c in message.tool_calls %}{% endfor %}{% endfor %}{% endif %}";
        let nesting = format!(
            "{}{}{}{flags}",
            "{% if condition %}".repeat(130),
            guard,
            "{% endif %}".repeat(130)
        );
        let aliases = format!(
            "{}{}{flags}",
            (0..258)
                .map(|i| format!("{{% set alias_{i} = reasoning_effort %}}"))
                .collect::<String>(),
            guard
        );
        let rewrites = format!(
            "{}{}{guard}{flags}",
            "{% set selected = reasoning_effort %}",
            "{% if selected == 'legacy' %}{% set selected = 'high' %}{% endif %}".repeat(600)
        );
        for template in [nesting, aliases, rewrites] {
            let result = capabilities(&template);
            assert!(result.reasoning_effort_levels.is_none());
            assert!(result.reasoning_effort_default.is_none());
            assert_eq!(result.reasoning_effort, Some(true));
            assert_eq!(result.thinking_toggle, Some(true));
            assert_eq!(result.tool_calls, Some(true));
        }
    }
    #[test]
    fn default_and_normalization_labels_use_the_domain_label_rules() {
        for label in ["lo\\w".to_owned(), "médium".into(), "x".repeat(65_536)] {
            let template = format!(
                "{{% set selected = reasoning_effort|default('{label}') %}}{}",
                domain("selected", "'low','high'")
            );
            let result = capabilities(&template);
            assert!(result.reasoning_effort_default.is_none());
            assert_eq!(result.reasoning_effort_levels.unwrap(), ["low", "high"]);
            let template = format!("{{% set selected = reasoning_effort %}}{{% if selected == 'legacy' %}}{{% set selected = '{label}' %}}{{% endif %}}{}",domain("selected", "'low','high'"));
            assert!(capabilities(&template).reasoning_effort_levels.is_none());
        }
    }
    #[test]
    fn oversized_effort_domains_are_not_truncated_into_invented_choices() {
        let values = (0..17)
            .map(|i| format!("'level_{i}'"))
            .collect::<Vec<_>>()
            .join(",");
        assert!(capabilities(&domain("reasoning_effort", &values))
            .reasoning_effort_levels
            .is_none());
    }
}
