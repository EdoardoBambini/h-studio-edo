//! Shared metadata parsing for local skills and untrusted marketplace packages.
use serde::{de::DeserializeOwned, Deserialize};

const MAX_METADATA_BYTES: usize = 64 * 1024;

#[derive(Debug, Deserialize, PartialEq)]
pub(crate) struct SkillMetadata {
    pub name: String,
    pub description: String,
}

/// Package metadata never needs aliases, merge keys, includes or interpolation.
/// Bounds also cover ignored fields, so nested metadata cannot bypass them.
pub(crate) fn parse_yaml<T: DeserializeOwned>(text: &str) -> Result<T, String> {
    if text.len() > MAX_METADATA_BYTES {
        return Err("Skill metadata must be no larger than 64 KiB".into());
    }
    let options = serde_saphyr::options! {
        budget: serde_saphyr::budget! {
            max_events: 8192,
            max_nodes: 4096,
            max_depth: 16,
            flow_nesting_limit: 16,
            max_total_scalar_bytes: MAX_METADATA_BYTES,
            max_aliases: 0,
            max_anchors: 0,
            max_inclusion_depth: 0,
            max_documents: 1,
        },
        merge_keys: serde_saphyr::MergeKeyPolicy::Error,
        reject_unsupported_tags: true,
        reject_tagged_field_names: true,
        with_snippet: false,
    };
    serde_saphyr::from_str_with_options(text, options)
        .map_err(|_| "Skill metadata must contain valid YAML with unambiguous fields".into())
}

/// The separator must occupy a complete line. A Markdown horizontal rule or a
/// YAML scalar containing `---` must not truncate the instructions.
pub(crate) fn split_frontmatter(body: &str) -> Option<(&str, &str)> {
    let body = body.strip_prefix('\u{feff}').unwrap_or(body);
    let rest = body
        .strip_prefix("---\n")
        .or_else(|| body.strip_prefix("---\r\n"))?;
    let mut offset = 0;
    for line in rest.split_inclusive('\n') {
        if line.trim_end_matches(['\r', '\n']) == "---" {
            return Some((&rest[..offset], &rest[offset + line.len()..]));
        }
        offset += line.len();
    }
    None
}

pub(crate) fn parse(body: &str) -> Result<SkillMetadata, String> {
    let (frontmatter, _) =
        split_frontmatter(body).ok_or("SKILL.md needs Agent Skills frontmatter")?;
    let mut metadata: SkillMetadata = parse_yaml(frontmatter)?;
    metadata.name = metadata.name.trim().to_owned();
    metadata.description = metadata.description.trim().to_owned();
    if metadata.description.is_empty() {
        return Err("SKILL.md needs a description for automatic discovery".into());
    }
    Ok(metadata)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn standard_yaml_scalars_keep_their_meaning_for_skill_discovery() {
        for (description, expected) in [
            (
                ">-\n  Review changes and\n  explain regressions",
                "Review changes and explain regressions",
            ),
            (
                "|-\n  Review changes.\n  Explain regressions.",
                "Review changes.\nExplain regressions.",
            ),
            (
                "'Review: don''t modify files' # routing",
                "Review: don't modify files",
            ),
            (
                "\"Review \\\"quoted\\\" changes\" # routing",
                "Review \"quoted\" changes",
            ),
            (
                "\n  Review changes and\n  explain regressions",
                "Review changes and explain regressions",
            ),
        ] {
            let body = format!("---\nname: review\ndescription: {description}\nmetadata:\n  author: example\n---\n# Instructions\n");
            assert_eq!(parse(&body).unwrap().description, expected);
        }
    }

    #[test]
    fn delimiters_preserve_crlf_and_do_not_match_longer_lines() {
        let body = "---\r\nname: test\r\ndescription: |-\r\n  A --- marker\r\n---\r\n# Body\r\n---more\r\n";
        assert_eq!(parse(body).unwrap().description, "A --- marker");
        assert_eq!(split_frontmatter(body).unwrap().1, "# Body\r\n---more\r\n");
        assert!(split_frontmatter("---\nname: test\n---more\nBody").is_none());
    }

    #[test]
    fn untrusted_metadata_rejects_ambiguous_and_unbounded_yaml() {
        let nested = format!("metadata: {}0{}", "[".repeat(32), "]".repeat(32));
        for extra in [
            "description: duplicate".to_owned(),
            "metadata: &a [x]\nother: *a".to_owned(),
            "metadata: !include /etc/passwd".to_owned(),
            "metadata: !custom value".to_owned(),
            "metadata: {<<: {a: b}}".to_owned(),
            nested,
            format!("metadata: {}", "x".repeat(MAX_METADATA_BYTES)),
        ] {
            let body =
                format!("---\nname: test\ndescription: A safe skill\n{extra}\n---\nInstructions");
            assert!(
                parse(&body).is_err(),
                "unbounded or ambiguous metadata accepted"
            );
        }
        assert!(parse("---\nname: test\ndescription: |-\n---\nBody").is_err());
        assert!(parse("---\nname: test\ndescription: [not, text]\n---\nBody").is_err());
    }
}
