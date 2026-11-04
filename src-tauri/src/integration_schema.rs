//! Bounded checks for the common MCP input-schema vocabulary. This is not a
//! replacement for the server's JSON Schema validator: unsupported constraints
//! remain the server's responsibility, and external references are never fetched.
use serde_json::Value;

pub fn validate(schema: &Value, arguments: &Value) -> Result<(), String> {
    if !arguments.is_object() {
        return Err("Integration tool arguments must be a JSON object".into());
    }
    check(schema, arguments, schema, "$", 0, &mut 8192)
}

fn failure(path: &str, reason: &str) -> String {
    format!("Invalid integration argument at {path}: {reason}")
}

fn check(
    schema: &Value,
    value: &Value,
    root: &Value,
    path: &str,
    depth: usize,
    work: &mut usize,
) -> Result<(), String> {
    if depth > 32 || *work == 0 {
        return Err("Integration tool arguments or schema are too deeply nested".into());
    }
    *work -= 1;
    if let Some(allowed) = schema.as_bool() {
        return if allowed {
            Ok(())
        } else {
            Err(failure(path, "this value is not allowed"))
        };
    }
    if !schema.is_object() {
        return Err("The integration advertised an invalid input schema".into());
    }
    if let Some(reference) = schema["$ref"].as_str() {
        let resolved = if reference == "#" {
            Some(root)
        } else if let Some(pointer) = reference.strip_prefix('#') {
            root.pointer(pointer)
        } else {
            None
        };
        if reference.starts_with('#') {
            let referenced = resolved
                .ok_or("The integration advertised an unresolved local schema reference")?;
            check(referenced, value, root, path, depth + 1, work)?;
        }
    }
    let matches_type = |kind: &str| match kind {
        "object" => value.is_object(),
        "array" => value.is_array(),
        "string" => value.is_string(),
        "boolean" => value.is_boolean(),
        "null" => value.is_null(),
        "number" => value.is_number(),
        "integer" => value.as_f64().is_some_and(|number| number.fract() == 0.0),
        _ => true,
    };
    let type_valid = match &schema["type"] {
        Value::String(kind) => matches_type(kind),
        Value::Array(kinds) => kinds.iter().filter_map(Value::as_str).any(matches_type),
        _ => true,
    };
    if !type_valid {
        return Err(failure(path, "value has the wrong type"));
    }
    if let Some(options) = schema["enum"].as_array() {
        if !options.contains(value) {
            return Err(failure(path, "value is not in the allowed choices"));
        }
    }
    if schema
        .get("const")
        .is_some_and(|expected| value != expected)
    {
        return Err(failure(path, "value does not match the required constant"));
    }
    if let Some(all) = schema["allOf"].as_array() {
        for item in all {
            check(item, value, root, path, depth + 1, work)?;
        }
    }
    if let Some(object) = value.as_object() {
        if let Some(required) = schema["required"].as_array() {
            for key in required.iter().filter_map(Value::as_str) {
                if !object.contains_key(key) {
                    return Err(failure(path, "a required property is missing"));
                }
            }
        }
        length_bounds(schema, object.len(), "minProperties", "maxProperties", path)?;
        for (key, item) in object {
            let child = format!("{path}.{}", key.chars().take(80).collect::<String>());
            if let Some(property) = schema["properties"].get(key) {
                check(property, item, root, &child, depth + 1, work)?;
            } else if schema["patternProperties"]
                .as_object()
                .is_none_or(|patterns| patterns.is_empty())
            {
                // Pattern matching is left to the server; do not reject a key
                // that could satisfy a patternProperties rule we did not evaluate.
                if let Some(additional) = schema.get("additionalProperties") {
                    check(additional, item, root, &child, depth + 1, work)?;
                }
            }
        }
    }
    if let Some(items) = value.as_array() {
        length_bounds(schema, items.len(), "minItems", "maxItems", path)?;
        if schema["uniqueItems"] == true {
            let mut seen = std::collections::HashSet::new();
            for item in items {
                if !seen.insert(item.to_string()) {
                    return Err(failure(path, "array items must be unique"));
                }
            }
        }
        let prefix = schema["prefixItems"]
            .as_array()
            .or_else(|| schema["items"].as_array());
        for (index, item) in items.iter().enumerate() {
            let rule = prefix.and_then(|rules| rules.get(index)).or_else(|| {
                if schema["items"].is_object() || schema["items"].is_boolean() {
                    schema.get("items")
                } else {
                    None
                }
            });
            if let Some(rule) = rule {
                check(
                    rule,
                    item,
                    root,
                    &format!("{path}[{index}]"),
                    depth + 1,
                    work,
                )?;
            }
        }
    }
    if let Some(text) = value.as_str() {
        length_bounds(schema, text.chars().count(), "minLength", "maxLength", path)?;
    }
    if let Some(number) = value.as_f64() {
        if schema["minimum"].as_f64().is_some_and(|min| number < min)
            || schema["maximum"].as_f64().is_some_and(|max| number > max)
            || schema["exclusiveMinimum"]
                .as_f64()
                .is_some_and(|min| number <= min)
            || schema["exclusiveMaximum"]
                .as_f64()
                .is_some_and(|max| number >= max)
        {
            return Err(failure(path, "number is outside its allowed range"));
        }
    }
    Ok(())
}

fn length_bounds(
    schema: &Value,
    length: usize,
    minimum: &str,
    maximum: &str,
    path: &str,
) -> Result<(), String> {
    if schema[minimum]
        .as_u64()
        .is_some_and(|min| (length as u64) < min)
        || schema[maximum]
            .as_u64()
            .is_some_and(|max| (length as u64) > max)
    {
        Err(failure(path, "value is outside its allowed size"))
    } else {
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn rejects_invalid_required_types_choices_and_unadvertised_arguments() {
        let schema = json!({"type":"object","properties":{"query":{"type":"string","minLength":1},"limit":{"type":"integer","minimum":1,"maximum":10},"mode":{"enum":["short","full"]}},"required":["query"],"additionalProperties":false});
        assert!(validate(&schema, &json!({"query":"test","limit":3,"mode":"short"})).is_ok());
        for arguments in [
            json!({}),
            json!({"query":3}),
            json!({"query":""}),
            json!({"query":"test","limit":1.5}),
            json!({"query":"test","limit":11}),
            json!({"query":"test","mode":"invented"}),
            json!({"query":"test","extra":true}),
        ] {
            assert!(validate(&schema, &arguments).is_err(), "{arguments}");
        }
    }
    #[test]
    fn supports_local_definitions_nullable_types_and_nested_arrays() {
        let schema = json!({"type":"object","properties":{"items":{"type":"array","minItems":1,"items":{"$ref":"#/$defs/item"}}},"$defs":{"item":{"type":"object","properties":{"value":{"type":["string","null"]}},"required":["value"],"additionalProperties":false}}});
        assert!(validate(&schema, &json!({"items":[{"value":null},{"value":"é"}]})).is_ok());
        assert!(validate(&schema, &json!({"items":[{"value":3}]})).is_err());
        assert!(validate(&schema, &json!({"items":[]})).is_err());
    }
    #[test]
    fn references_never_fetch_network_and_cycles_are_bounded_without_echoing_values() {
        let external = json!({"$ref":"https://example.invalid/schema"});
        assert!(validate(&external, &json!({"secret":"must-not-appear"})).is_ok());
        assert!(validate(&json!({"$ref":"#"}), &json!({}))
            .unwrap_err()
            .contains("nested"));
        let error = validate(
            &json!({"properties":{"secret":{"const":"expected"}}}),
            &json!({"secret":"must-not-appear"}),
        )
        .unwrap_err();
        assert!(!error.contains("must-not-appear"));
    }
}
