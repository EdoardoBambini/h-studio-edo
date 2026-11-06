//! Host-resolved UI identity snapshots. These fields never enter model requests.
use super::*;
const MAX_ICON_SNAPSHOTS: usize = 512 * 1024;

fn safe_label(value: &str) -> Option<String> {
    let label: String = value
        .chars()
        .filter(|c| !c.is_control())
        .take(120)
        .collect();
    (!label.trim().is_empty()).then(|| label.trim().to_owned())
}
impl AgentManager {
    fn presentation_for_call(
        &self,
        session: &AgentSession,
        call: &ToolCall,
    ) -> Option<(ToolPresentation, Option<String>)> {
        let args: Value = serde_json::from_str(&call.arguments).ok()?;
        let (name, icon, icon_name) = match call.name.as_str() {
            "load_skill" => {
                let requested = args["name"].as_str()?;
                let skills = self.all_skills_for_session(session);
                let mut found = skills
                    .iter()
                    .filter(|skill| skill.id == requested || skill.name == requested);
                let skill = found.next()?;
                if found.next().is_some() {
                    return None;
                }
                let metadata = crate::integration_skills::skill_presentation(skill);
                let icon_name = match skill.name.as_str() {
                    "create-skill" => "compose",
                    "create-plugin" => "blocks",
                    "install-skill" => "download",
                    "review-agent" => "check",
                    "hstudio-docs" => "help",
                    "image-generation" => "image",
                    _ => "file",
                };
                (
                    metadata["displayName"]
                        .as_str()
                        .unwrap_or(&skill.name)
                        .to_owned(),
                    metadata["icon"].as_str().map(str::to_owned),
                    icon_name,
                )
            }
            "call_integration_tool" | "list_integration_tools" | "request_integration_setup" => {
                let id = args["integrationId"].as_str()?;
                if let Ok(integration) = self.integrations.get(id) {
                    (integration.name, integration.icon, "plug")
                } else if call.name == "request_integration_setup" {
                    let metadata = self.integrations.catalog_entry(id).ok()?;
                    let icon = metadata["icon"].as_str().map(str::to_owned).or_else(|| {
                        let target = metadata.get("marketplace")?;
                        crate::marketplaces::reviewed_plugin(
                            self.data_dir(),
                            target["sourceId"].as_str()?,
                            target["entryId"].as_str()?,
                            target["revision"].as_str()?,
                        )
                        .ok()?
                        .icon
                    });
                    (metadata["name"].as_str()?.to_owned(), icon, "plug")
                } else {
                    return None;
                }
            }
            "install_skill" => {
                let entry = crate::marketplaces::detail(
                    self,
                    args["sourceId"].as_str()?,
                    args["entryId"].as_str()?,
                )
                .ok()?;
                (entry.name, entry.icon, "download")
            }
            "generate_image" => ("Image generation".into(), None, "image"),
            _ => return None,
        };
        let icon = icon.and_then(|icon| crate::integration_icons::validate(&icon).ok());
        Some((
            ToolPresentation {
                display_name: safe_label(&name)?,
                icon_name: Some(icon_name.into()),
                icon_key: None,
            },
            icon,
        ))
    }
    pub(super) fn annotate_tool_call(
        &self,
        id: &str,
        session: &AgentSession,
        call: &mut ToolCall,
    ) -> Result<(), String> {
        let Some((mut snapshot, icon)) = self.presentation_for_call(session, call) else {
            return Ok(());
        };
        self.update(id, |stored| {
            if let Some(icon) = icon {
                let key = format!("{:x}", Sha256::digest(icon.as_bytes()));
                let bytes: usize = stored.tool_icons.values().map(String::len).sum();
                let session_bytes = serde_json::to_vec(stored)
                    .map_or(MAX_SESSION_BYTES as usize, |data| data.len());
                if stored.tool_icons.contains_key(&key)
                    || (bytes.saturating_add(icon.len()) <= MAX_ICON_SNAPSHOTS
                        && session_bytes
                            .saturating_add(icon.len())
                            .saturating_add(4096)
                            < MAX_SESSION_BYTES as usize)
                {
                    stored.tool_icons.entry(key.clone()).or_insert(icon);
                    snapshot.icon_key = Some(key);
                }
            }
            call.presentation = Some(snapshot);
            for message in &mut stored.messages {
                if let Some(saved) = message
                    .tool_calls
                    .iter_mut()
                    .find(|saved| saved.id == call.id)
                {
                    saved.presentation = call.presentation.clone();
                    break;
                }
            }
        })?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use base64::{engine::general_purpose::STANDARD, Engine};
    struct Temp(PathBuf);
    impl Temp {
        fn new() -> Self {
            let path = std::env::temp_dir().join(format!("hstudio-workflow-{}", Uuid::new_v4()));
            std::fs::create_dir_all(&path).unwrap();
            Self(path)
        }
    }
    impl Drop for Temp {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
    fn append_call(manager: &AgentManager, id: &str, call: &ToolCall) {
        manager
            .update(id, |chat| {
                let mut message = AgentMessage::text("assistant", String::new());
                message.tool_calls.push(call.clone());
                chat.messages.push(message);
            })
            .unwrap();
    }
    #[test]
    fn skill_workflow_uses_metadata_once_and_retains_identity_without_model_tokens() {
        let root = Temp::new();
        let manager = AgentManager::new(&root.0).unwrap();
        let package = root.0.join("agent/skills/design-helper");
        std::fs::create_dir_all(package.join("agents")).unwrap();
        std::fs::create_dir_all(package.join("assets")).unwrap();
        std::fs::write(package.join("SKILL.md"),"---\nname: design-helper\ndescription: Work with design files\n---\nOnly load these instructions when needed.").unwrap();
        std::fs::write(package.join("agents/openai.yaml"),"interface:\n  display_name: Figma\n  short_description: Work with designs\n  icon_small: ./assets/icon.png\n").unwrap();
        std::fs::write(package.join("assets/icon.png"), b"\x89PNG\r\n\x1a\n").unwrap();
        let chat = manager.create(String::new(), "fixture".into()).unwrap();
        let skill = manager
            .all_skills_for_session(&chat)
            .into_iter()
            .find(|skill| skill.name == "design-helper")
            .unwrap();
        let mut first = ToolCall {
            id: "first".into(),
            name: "load_skill".into(),
            arguments: json!({"name":skill.id}).to_string(),
            presentation: None,
        };
        append_call(&manager, &chat.id, &first);
        let before = manager.get(&chat.id).unwrap();
        let wire = manager.request_messages(&before);
        let estimate = manager.estimate_session(&before).unwrap();
        manager
            .annotate_tool_call(&chat.id, &chat, &mut first)
            .unwrap();
        let saved = manager.get(&chat.id).unwrap();
        assert_eq!(first.presentation.as_ref().unwrap().display_name, "Figma");
        assert!(first.presentation.as_ref().unwrap().icon_key.is_some());
        assert_eq!(saved.tool_icons.len(), 1);
        assert_eq!(manager.request_messages(&saved), wire);
        assert_eq!(
            manager
                .estimate_session(&saved)
                .unwrap()
                .conversation_tokens,
            estimate.conversation_tokens
        );
        let mut second = ToolCall {
            id: "second".into(),
            ..first.clone()
        };
        second.presentation = None;
        append_call(&manager, &chat.id, &second);
        manager
            .annotate_tool_call(&chat.id, &chat, &mut second)
            .unwrap();
        let saved = manager.get(&chat.id).unwrap();
        assert_eq!(saved.tool_icons.len(), 1);
        assert_eq!(
            first.presentation.as_ref().unwrap().icon_key,
            second.presentation.as_ref().unwrap().icon_key
        );
        assert!(saved.summary().tool_icons.is_empty());
        std::fs::remove_dir_all(package).unwrap();
        let reopened = AgentManager::new(&root.0).unwrap().get(&chat.id).unwrap();
        assert_eq!(
            reopened.messages[0].tool_calls[0]
                .presentation
                .as_ref()
                .unwrap()
                .display_name,
            "Figma"
        );
        assert_eq!(reopened.tool_icons.len(), 1);
        let wire = serde_json::to_string(&manager.request_messages(&reopened)).unwrap();
        assert!(!wire.contains("presentation"));
        assert!(!wire.contains("toolIcons"));
        assert!(!wire.contains("data:image"));
    }
    #[tokio::test]
    async fn pending_approval_keeps_the_same_host_resolved_tool_identity() {
        let root = Temp::new();
        let manager = Arc::new(AgentManager::new(&root.0).unwrap());
        let chat = manager.create(String::new(), "fixture".into()).unwrap();
        let plugin = manager.integrations.save(serde_json::from_value(json!({"name":"Design service","transport":"http","url":"http://127.0.0.1:9/mcp","enabled":true})).unwrap()).unwrap();
        let arguments = json!({"integrationId":plugin.id,"toolName":"write_document","arguments":{"text":"draft"}});
        let mut call = ToolCall {
            id: "pending".into(),
            name: "call_integration_tool".into(),
            arguments: arguments.to_string(),
            presentation: None,
        };
        append_call(&manager, &chat.id, &call);
        manager
            .annotate_tool_call(&chat.id, &chat, &mut call)
            .unwrap();
        let (tx, mut cancel) = watch::channel(false);
        manager.active.lock().unwrap().insert(
            chat.id.clone(),
            ActiveRun {
                id: "run".into(),
                cancel: tx,
                approval: None,
            },
        );
        let worker = manager.clone();
        let id = chat.id.clone();
        let task = tokio::spawn(async move {
            worker
                .approval(
                    None,
                    &id,
                    "run",
                    "call_integration_tool",
                    &arguments,
                    &mut cancel,
                )
                .await
        });
        let approval = tokio::time::timeout(Duration::from_secs(5), async {
            loop {
                if let Some(approval) = manager.pending_approval(&chat.id).unwrap() {
                    break approval;
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .unwrap();
        assert_eq!(
            approval.presentation.as_ref().unwrap().display_name,
            "Design service"
        );
        assert_eq!(
            approval.presentation.as_ref().unwrap().icon_name.as_deref(),
            Some("plug")
        );
        manager.approve(&chat.id, &approval.id, false).unwrap();
        assert_eq!(
            task.await.unwrap().unwrap_err(),
            "The user declined this action"
        );
    }
    #[test]
    fn plugin_icon_snapshots_are_bounded_and_connection_names_survive_removal() {
        let root = Temp::new();
        let manager = AgentManager::new(&root.0).unwrap();
        let chat = manager.create(String::new(), "fixture".into()).unwrap();
        for (index, name) in ["Design service", "Other service"].iter().enumerate() {
            let mut bytes = b"\x89PNG\r\n\x1a\n".to_vec();
            bytes.extend(vec![b'a' + index as u8; 256 * 1024 - bytes.len()]);
            let icon = format!("data:image/png;base64,{}", STANDARD.encode(bytes));
            let plugin=manager.integrations.save(serde_json::from_value(json!({"name":name,"transport":"http","url":"http://127.0.0.1:9/mcp","enabled":true,"icon":icon})).unwrap()).unwrap();
            let mut call = ToolCall {
                id: format!("call-{index}"),
                name: "call_integration_tool".into(),
                arguments:
                    json!({"integrationId":plugin.id,"toolName":"read_document","arguments":{}})
                        .to_string(),
                presentation: None,
            };
            append_call(&manager, &chat.id, &call);
            manager
                .annotate_tool_call(&chat.id, &chat, &mut call)
                .unwrap();
            assert_eq!(call.presentation.as_ref().unwrap().display_name, *name);
            if index == 0 {
                assert!(call.presentation.as_ref().unwrap().icon_key.is_some());
            } else {
                assert!(call.presentation.as_ref().unwrap().icon_key.is_none());
            }
            manager.integrations.delete(&plugin.id).unwrap();
        }
        let saved = manager.get(&chat.id).unwrap();
        assert!(saved.tool_icons.values().map(String::len).sum::<usize>() <= MAX_ICON_SNAPSHOTS);
        assert_eq!(
            saved.messages[0].tool_calls[0]
                .presentation
                .as_ref()
                .unwrap()
                .display_name,
            "Design service"
        );
    }
}
