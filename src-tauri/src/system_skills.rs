//! Version-matched, offline Agent Skills. Bodies and references are loaded only on demand.
use serde_json::{json, Value};

pub struct SystemSkill {
    pub name: &'static str,
    pub description: &'static str,
    pub body: &'static str,
}

pub const SKILLS: &[SystemSkill] = &[
    SystemSkill {
        name: "create-skill",
        description: "Create or improve a reusable Agent Skills package.",
        body: include_str!("../system-skills/create-skill/SKILL.md"),
    },
    SystemSkill {
        name: "install-skill",
        description: "Find, review and install skills from a marketplace or local folder.",
        body: include_str!("../system-skills/install-skill/SKILL.md"),
    },
    SystemSkill {
        name: "review-agent",
        description:
            "Review work for concrete defects and verification gaps using the current model.",
        body: include_str!("../system-skills/review-agent/SKILL.md"),
    },
    SystemSkill {
        name: "create-plugin",
        description: "Create or improve a portable hStudio plugin with skills and MCP connections.",
        body: include_str!("../system-skills/create-plugin/SKILL.md"),
    },
    SystemSkill {
        name: "hstudio-docs",
        description:
            "Answer hStudio questions using the offline documentation for this app version.",
        body: include_str!("../system-skills/hstudio-docs/SKILL.md"),
    },
    SystemSkill {
        name: "image-generation",
        description: "Generate images using the image provider configured in hStudio.",
        body: include_str!("../system-skills/image-generation/SKILL.md"),
    },
];

pub fn resource(name: &str, resource: &str) -> Result<String, String> {
    let skill = SKILLS
        .iter()
        .find(|skill| skill.name == name)
        .ok_or("Unknown system skill")?;
    if resource == "SKILL.md" {
        return Ok(skill.body.into());
    }
    let body = match (name, resource) {
        ("create-skill", "references/package-format.md") => {
            include_str!("../system-skills/create-skill/references/package-format.md")
        }
        ("create-plugin", "references/package-format.md") => {
            include_str!("../system-skills/create-plugin/references/package-format.md")
        }
        ("create-plugin", "references/marketplaces.md") => include_str!("../../docs/MARKETPLACES.md"),
        ("create-plugin", "references/integrations.md") => include_str!("../../docs/INTEGRATIONS.md"),
        ("hstudio-docs", "references/user-manual.md") => include_str!("../../docs/USER_MANUAL.md"),
        ("hstudio-docs", "references/agent.md") => include_str!("../../docs/AGENT.md"),
        ("hstudio-docs", "references/integrations.md") => {
            include_str!("../../docs/INTEGRATIONS.md")
        }
        ("hstudio-docs", "references/profiles.md") => include_str!("../../docs/PROFILES.md"),
        ("hstudio-docs", "references/connections.md") => include_str!("../../docs/CONNECTIONS.md"),
        ("hstudio-docs", "references/marketplaces.md") => {
            include_str!("../../docs/MARKETPLACES.md")
        }
        ("hstudio-docs", "references/chat-remote.md") => include_str!("../../docs/CHAT_REMOTE.md"),
        ("hstudio-docs", "references/services.md") => include_str!("../../docs/SERVICES.md"),
        ("hstudio-docs", "references/startup-access.md") => {
            include_str!("../../docs/STARTUP_ACCESS.md")
        }
        _ => return Err("This system skill has no supporting resource at that path".into()),
    };
    Ok(format!(
        "hStudio {} — bundled documentation\n\n{body}",
        env!("CARGO_PKG_VERSION")
    ))
}

pub fn metadata(name: &str, image_ready: bool) -> Value {
    if name == "image-generation" && !image_ready {
        json!({"builtin":true,"availability":"requiresSetup","requirement":"Configure an image-generation provider in Skills."})
    } else {
        json!({"builtin":true,"availability":"ready"})
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn packages_have_real_frontmatter_and_resources_are_explicit_and_version_matched() {
        assert_eq!(SKILLS.len(), 6);
        for skill in SKILLS {
            assert!(skill.body.starts_with("---\n"));
            assert!(skill.body.contains(&format!("name: {}\n", skill.name)));
            assert!(skill.body.contains("description:"));
            assert_eq!(resource(skill.name, "SKILL.md").unwrap(), skill.body);
        }
        let docs = resource("hstudio-docs", "references/user-manual.md").unwrap();
        assert!(docs.starts_with(&format!("hStudio {}", env!("CARGO_PKG_VERSION"))));
        assert!(docs.contains("# hStudio"));
        assert!(resource("hstudio-docs", "../../settings.json").is_err());
        assert!(resource("image-generation", "references/user-manual.md").is_err());
        assert!(resource("review-agent", "SKILL.md")
            .unwrap()
            .contains("current model"));
    }
}
