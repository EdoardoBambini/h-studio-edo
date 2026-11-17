//! Image generation between completed text inference steps, using the same
//! provider owner, cancellation channel and private chat artifact store.
use super::*;

impl AgentManager {
    pub(super) fn image_skill_status(&self, session: &AgentSession) -> &'static str {
        let Ok(config) = crate::image_skill::get(self.data_dir()) else {
            return "Image generation configuration cannot be read. Ask the user to review Extensions > Skills > Image generation. Do not search for replacement plugins.";
        };
        if !config.is_configured() {
            return "Image generation is not configured; generate_image is unavailable. Ask the user to open Extensions > Skills > Image generation, choose Local and an image model or Remote and an endpoint, then Save changes. Do not search for replacement plugins.";
        }
        if config.source == crate::image_skill::ImageGenerationSource::Remote
            && !session.config.internet
        {
            return "Image generation is configured for a remote endpoint, but Internet is disabled; generate_image is unavailable. Ask the user to enable Internet in Settings > hChat > Tools. Do not search for replacement plugins.";
        }
        "Image generation is configured and generate_image is available. Use that tool rather than searching for another image integration."
    }

    pub(crate) fn set_image_executor(
        &self,
        executor: crate::image_tasks::ImageExecutor,
    ) -> Result<(), String> {
        *self
            .image_executor
            .lock()
            .map_err(|_| "Image provider state unavailable")? = Some(executor);
        Ok(())
    }

    pub(super) async fn generate_image_tool(
        &self,
        app: Option<&AppHandle>,
        id: &str,
        run: &str,
        session: &AgentSession,
        arguments: &Value,
        cancel: &mut watch::Receiver<bool>,
    ) -> Result<String, String> {
        cancelled(cancel)?;
        let prompt = arg_string(arguments, "prompt")?;
        crate::image_generation::validate_prompt(prompt)?;
        let size = match (arguments.get("width"), arguments.get("height")) {
            (None, None) => None,
            (Some(width), Some(height)) => {
                let dimension = |value: &Value| {
                    value
                        .as_u64()
                        .and_then(|value| u32::try_from(value).ok())
                        .ok_or("Image dimensions must be positive integers.")
                };
                let size = crate::image_tasks::ImageSize {
                    width: dimension(width)?,
                    height: dimension(height)?,
                };
                size.validate()?;
                Some(size)
            }
            _ => {
                return Err(
                    "Set both width and height, or omit both to use the configured default size."
                        .into(),
                )
            }
        };
        let (approved, target) = crate::image_skill::snapshot(self.data_dir())?;
        if approved.source == crate::image_skill::ImageGenerationSource::Remote {
            if !session.config.internet {
                return Err(
                    "Enable Internet in hChat settings to use a remote image endpoint.".into(),
                );
            }
            if session.config.permission_mode == AgentPermissionMode::Ask {
                let mut review = arguments.clone();
                review["endpoint"] = json!(approved.remote_url);
                review["model"] = json!(approved.remote_model);
                self.approval(app, id, run, "generate_image", &review, cancel)
                    .await?;
                let current = crate::image_skill::get(self.data_dir())?;
                if current != approved {
                    return Err("Image generation settings changed while approval was pending. Review the new endpoint and try again.".into());
                }
            }
        }
        cancelled(cancel)?;
        let dimensions = size.unwrap_or(crate::image_tasks::ImageSize {
            width: 512,
            height: 512,
        });
        let result: Result<(Vec<u8>, String), String> = async {
            match target {
                crate::image_skill::ImageGenerationTarget::Local {profile_id} => {
                    let executor = self.image_executor.lock().map_err(|_| "Image provider state unavailable")?.clone()
                        .ok_or("The local image provider is unavailable. Start the provider and try again.")?;
                    let owner = executor.clone();
                    let (profile, model) = tokio::task::spawn_blocking(move || {
                        let settings = owner.settings()?;
                        let profile = settings.image_profiles.iter().find(|profile| profile.id == profile_id).cloned()
                            .ok_or("The selected image model configuration is unavailable. Choose another model in the Image generation skill.")?;
                        let model = crate::downloads::images::library_resolve(&settings, &profile.image_model_id)?;
                        Ok::<_, String>((profile, model))
                    }).await.map_err(|_| "Could not prepare the image model.")??;
                    let dimensions = size.or(profile.image_size).unwrap_or(crate::image_tasks::ImageSize {width:model.width, height:model.height});
                    self.begin_tool_image_progress(id, run, app, dimensions)?;
                    let bytes = crate::image_tasks::generate_with_stages(&executor, &profile.api_alias, model, prompt.to_owned(), None,
                        Some(dimensions), false, Some(profile.id), cancel, |step, total, preview| {
                            if total == 0 { return; }
                            let percent = (step.saturating_mul(100) / total).min(100);
                            let changed = self.image_progress.lock().ok().and_then(|mut images| images.get_mut(id).map(|progress| {
                                let changed = percent > progress.percent || preview.is_some();
                                progress.percent = progress.percent.max(percent);
                                if preview.is_some() { progress.preview_png = preview; }
                                changed
                            })).unwrap_or(false);
                            if changed { emit(app, id, run, "image_progress", None, None); }
                        }, |stage| self.image_stage(app, id, run, stage)).await?;
                    Ok((bytes, "png".to_owned()))
                }
                crate::image_skill::ImageGenerationTarget::Remote(target) => {
                    self.begin_tool_image_progress(id, run, app, dimensions)?;
                    let image = crate::image_skill::remote_generate(&target, prompt, size.map(|size|(size.width,size.height)), cancel).await?;
                    if crate::agent_images::mime_type(&image.bytes) != image.mime_type {
                        return Err("The image provider returned mismatched image metadata.".into());
                    }
                    Ok((image.bytes, image.extension))
                }
            }
        }.await;
        if let Ok(mut images) = self.image_progress.lock() {
            images.remove(id);
        }
        emit(app, id, run, "image_progress", None, None);
        let (bytes, extension): (Vec<u8>, String) = result?;
        cancelled(cancel)?;
        let artifact = crate::agent_images::store_artifact(
            self.data_dir(),
            id,
            &format!("generated-image.{extension}"),
            &bytes,
        )?;
        Ok(crate::agent_attachments::attachment_result(artifact, false))
    }

    fn begin_tool_image_progress(
        &self,
        id: &str,
        run: &str,
        app: Option<&AppHandle>,
        size: crate::image_tasks::ImageSize,
    ) -> Result<(), String> {
        self.image_progress
            .lock()
            .map_err(|_| "Image progress state unavailable")?
            .insert(
                id.into(),
                ImageGenerationProgress {
                    width: size.width,
                    height: size.height,
                    percent: 0,
                    stage: None,
                    stage_percent: None,
                    loading_part: None,
                    preview_png: None,
                },
            );
        emit(app, id, run, "image_progress", None, None);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::{routing::post, Json, Router};
    struct Temp(PathBuf);
    impl Temp {
        fn new() -> Self {
            let path = std::env::temp_dir().join(format!("hstudio-image-tool-{}", Uuid::new_v4()));
            std::fs::create_dir_all(&path).unwrap();
            Self(path)
        }
    }
    impl Drop for Temp {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
    fn input(
        source: crate::image_skill::ImageGenerationSource,
        profile: &str,
        url: &str,
    ) -> crate::image_skill::ImageGenerationSkillInput {
        crate::image_skill::ImageGenerationSkillInput {
            source,
            local_profile_id: profile.into(),
            remote_url: url.into(),
            remote_model: String::new(),
            api_key: None,
            remove_api_key: false,
        }
    }
    fn schema(manager: &AgentManager, session: &AgentSession) -> bool {
        manager
            .tools_for_session(session)
            .iter()
            .any(|tool| tool["function"]["name"] == "generate_image")
    }
    #[tokio::test]
    async fn reusing_a_chat_artifact_obeys_ownership_preview_permission_and_cancellation_guards() {
        let root=Temp::new();
        let manager=AgentManager::new(&root.0).unwrap();
        let chat=manager.create(String::new(),"text".into()).unwrap();
        let other=manager.create(String::new(),"text".into()).unwrap();
        let file=crate::agent_images::store_artifact(&root.0,&chat.id,"generated.png",b"shared result").unwrap();
        let url=format!("hstudio-artifact:{}",file.id);
        let (cancel_tx,mut cancel)=watch::channel(false);
        let call=|path:String| ("attach_file",json!({"path":path}));
        let result:Value=serde_json::from_str(&manager.execute(None,&chat.id,"test",&chat,call(url.clone()),&mut cancel).await.unwrap()).unwrap();
        assert_eq!(result["artifactId"],file.id);
        assert_eq!(result["attached"],true);
        assert_eq!(result["alreadyAttached"],true);
        assert!(manager.pending_approval(&chat.id).unwrap().is_none(),"Already shared bytes need no new approval");
        assert_eq!(std::fs::read_dir(root.0.join("agent/artifacts")).unwrap().count(),2);
        assert!(manager.execute(None,&other.id,"test",&other,call(url.clone()),&mut cancel).await.is_err());
        let snapshot=crate::agent_images::store_reference_artifact(&root.0,&chat.id,&root.0.join("private-preview.txt"),"preview.txt",b"host-only").unwrap();
        assert!(manager.execute(None,&chat.id,"test",&chat,call(format!("hstudio-artifact:{}",snapshot.id)),&mut cancel).await.is_err());
        for invalid in ["hstudio-artifact:../settings.json".to_owned(),"hstudio-artifact:missing".into(),format!("hstudio-artifact:{}",Uuid::new_v4()),format!("{url}?other=1")] {
            assert!(manager.execute(None,&chat.id,"test",&chat,call(invalid),&mut cancel).await.is_err());
        }
        let mut disabled=chat.clone();disabled.config.project_files=false;
        assert!(manager.execute(None,&chat.id,"test",&disabled,call(url.clone()),&mut cancel).await.is_err());
        cancel_tx.send(true).unwrap();
        assert_eq!(manager.execute(None,&chat.id,"test",&chat,call(url.clone()),&mut cancel).await.unwrap_err(),"Cancelled");
        cancel_tx.send(false).unwrap();
        crate::agent_images::remove_artifact(&root.0,&chat.id,&file.id).unwrap();
        assert!(manager.execute(None,&chat.id,"test",&chat,call(url),&mut cancel).await.is_err());
    }
    #[test]
    fn image_skill_tool_tracks_configuration_permissions_and_enablement_without_loading_models() {
        let root = Temp::new();
        let manager = AgentManager::new(&root.0).unwrap();
        let mut session = AgentSession::draft();
        assert!(!schema(&manager, &session));
        crate::image_skill::save(
            &root.0,
            input(
                crate::image_skill::ImageGenerationSource::Local,
                "image-config",
                "",
            ),
        )
        .unwrap();
        session.config.internet = false;
        assert!(schema(&manager, &session));
        session.config.skills = false;
        assert!(!schema(&manager, &session));
        session.config.skills = true;
        crate::integration_skills::set_enabled(&manager, "builtin:image-generation", false)
            .unwrap();
        assert!(!schema(&manager, &session));
        crate::integration_skills::set_enabled(&manager, "builtin:image-generation", true).unwrap();
        crate::image_skill::save(
            &root.0,
            input(
                crate::image_skill::ImageGenerationSource::Remote,
                "",
                "http://127.0.0.1:12345/images/generations",
            ),
        )
        .unwrap();
        assert!(!schema(&manager, &session));
        session.config.internet = true;
        assert!(schema(&manager, &session));
        assert!(manager.image_executor.lock().unwrap().is_none());
    }

    #[tokio::test]
    async fn text_tool_generates_then_reuses_its_attachment_without_duplicates_or_resending_image_bytes() {
        use base64::{engine::general_purpose::STANDARD, Engine};
        let png=STANDARD.decode("iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mP8/x8AAwMCAO+j4i8AAAAASUVORK5CYII=").unwrap();
        let requests = Arc::new(Mutex::new(Vec::<Value>::new()));
        let captured = requests.clone();
        let images = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let calls = images.clone();
        let router=Router::new().route("/images/generations",post(move|Json(value):Json<Value>|{let calls=calls.clone();let png=png.clone();async move{
            assert_eq!(value["prompt"],"A square test image");assert_eq!(value["size"],"256x256");assert!(value.get("model").is_none());calls.fetch_add(1,Ordering::SeqCst);
            Json(json!({"data":[{"b64_json":STANDARD.encode(png)}]}))
        }})).route("/v1/chat/completions",post(move|Json(request):Json<Value>|{let captured=captured.clone();async move{
            let results:Vec<_>=request["messages"].as_array().unwrap().iter().filter(|m|m["role"]=="tool").collect();
            let event=if results.len()>1 {json!({"choices":[{"delta":{"content":"Here is your image."},"finish_reason":"stop"}]})}
                else if let Some(result)=results.first() {
                    let artifact:Value=serde_json::from_str(result["content"].as_str().unwrap()).unwrap();
                    assert_eq!(artifact["attached"],true);
                    json!({"choices":[{"delta":{"tool_calls":[{"index":0,"id":"reattach-call","function":{"name":"attach_file","arguments":json!({"path":artifact["url"]}).to_string()}}]},"finish_reason":"tool_calls"}]})
                }
                else {json!({"choices":[{"delta":{"tool_calls":[{"index":0,"id":"image-call","function":{"name":"generate_image","arguments":"{\"prompt\":\"A square test image\",\"width\":256,\"height\":256}"}}]},"finish_reason":"tool_calls"}]})};
            captured.lock().unwrap().push(request);
            ([("content-type","text/event-stream")],format!("data: {event}\n\ndata: [DONE]\n\n"))
        }}));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let endpoint = format!("http://{}", listener.local_addr().unwrap());
        let server = tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
        let root = Temp::new();
        let manager = Arc::new(AgentManager::new(&root.0).unwrap());
        crate::image_skill::save(
            &root.0,
            input(
                crate::image_skill::ImageGenerationSource::Remote,
                "",
                &format!("{endpoint}/images/generations"),
            ),
        )
        .unwrap();
        let session = manager.create(String::new(), "text".into()).unwrap();
        let mut config = session.config;
        config.permission_mode = AgentPermissionMode::FullAccess;
        manager
            .configure(&session.id, "text".into(), config)
            .unwrap();
        manager
            .update(&session.id, |s| {
                s.messages
                    .push(AgentMessage::text("user", "Generate a test image".into()))
            })
            .unwrap();
        let (_tx, rx) = watch::channel(false);
        manager
            .run(
                None,
                &session.id,
                "test",
                AgentTarget::internal(endpoint, "text".into(), 32768),
                rx,
            )
            .await
            .unwrap();
        let saved = manager.get(&session.id).unwrap();
        let result = saved
            .messages
            .iter()
            .find(|message| message.tool_name.as_deref() == Some("generate_image"))
            .unwrap();
        let artifact: Value = serde_json::from_str(&result.content).unwrap();
        let (meta, bytes) = crate::agent_images::read_artifact_bytes(
            &root.0,
            artifact["artifactId"].as_str().unwrap(),
            Some(&session.id),
        )
        .unwrap();
        assert_eq!(meta.mime_type, "image/png");
        assert!(!bytes.is_empty());
        let reattached:Value=serde_json::from_str(&saved.messages.iter().find(|message| message.tool_name.as_deref()==Some("attach_file")).unwrap().content).unwrap();
        assert_eq!(reattached["artifactId"],artifact["artifactId"]);
        assert_eq!(reattached["alreadyAttached"],true);
        assert_eq!(std::fs::read_dir(root.0.join("agent/artifacts")).unwrap().count(),2,"one artifact file and its metadata");
        assert_eq!(images.load(Ordering::SeqCst), 1);
        assert_eq!(
            saved.messages.last().unwrap().content,
            "Here is your image."
        );
        assert!(saved.image_generation.is_none());
        let requests = requests.lock().unwrap();
        assert_eq!(requests.len(), 3);
        assert!(!requests[1].to_string().contains("data:image"));
        assert!(!requests[2].to_string().contains("data:image"));
        assert!(requests[1].to_string().contains("hstudio-artifact:"));
        server.abort();
    }

    #[tokio::test]
    async fn image_tool_rejects_partial_dimensions_and_preserves_cancellation() {
        let root = Temp::new();
        let manager = AgentManager::new(&root.0).unwrap();
        let session = manager.create(String::new(), "text".into()).unwrap();
        crate::image_skill::save(
            &root.0,
            input(
                crate::image_skill::ImageGenerationSource::Local,
                "configuration",
                "",
            ),
        )
        .unwrap();
        let (tx, mut cancel) = watch::channel(false);
        let error = manager
            .execute(
                None,
                &session.id,
                "run",
                &session,
                ("generate_image", json!({"prompt":"test","width":256})),
                &mut cancel,
            )
            .await
            .unwrap_err();
        assert!(error.contains("both width"));
        tx.send(true).unwrap();
        assert_eq!(
            manager
                .execute(
                    None,
                    &session.id,
                    "run",
                    &session,
                    ("generate_image", json!({"prompt":"test"})),
                    &mut cancel
                )
                .await
                .unwrap_err(),
            "Cancelled"
        );
        assert!(manager.image_progress.lock().unwrap().is_empty());
    }
    #[cfg(unix)]
    #[tokio::test]
    async fn local_image_tool_saves_result_and_text_turn_resumes_with_private_configuration() {
        let root = Temp::new();
        let resources = root.0.join("resources");
        let (weights, hash)=crate::image_generation::fake_engine(&resources,
            "#!/bin/sh\nset -eu\nwhile [ \"$#\" -gt 0 ]; do if [ \"$1\" = '--output' ]; then out=$2; break; fi; shift; done\ncp \"$(dirname \"$0\")/fixture.png\" \"$out\"\n");
        image::RgbImage::new(512,384).save(resources.join("image-runtime")
            .join(if cfg!(target_os="macos") {"metal"} else {"cpu"}).join("fixture.png")).unwrap();
        let model_root = root.0.join("models");
        let model_id =
            crate::downloads::images::test_image_install(&model_root, &weights.weights).await;
        let mut core = crate::CoreState::new(root.0.join("data"), resources).unwrap();
        core.image_runtime_test_hash = Some(hash);
        let mut settings = core.settings_snapshot().unwrap();
        settings.api_port = std::net::TcpListener::bind("127.0.0.1:0")
            .unwrap()
            .local_addr()
            .unwrap()
            .port();
        settings.device = "none".into();
        settings.memory_protection_mode = crate::settings::MemoryProtectionMode::Off;
        settings.model_directories = vec![model_root.to_string_lossy().into_owned()];
        settings.download_directory = model_root.to_string_lossy().into_owned();
        settings.image_profiles.push(crate::settings::ImageProfile {
            id: "private-image".into(),
            is_default: true,
            api_alias: "private-image".into(),
            name: "Private image".into(),
            image_model_id: model_id,
            enabled: false,
            image_size: Some(crate::settings::ImageSize {width:512,height:384}),
        });
        core.persist_settings(settings).unwrap();
        core.start_runner().unwrap();
        let manager = Arc::new(AgentManager::new(&core.data_dir).unwrap());
        manager
            .set_image_executor(crate::image_tasks::ImageExecutor::from_core(&core))
            .unwrap();
        crate::image_skill::save(
            &core.data_dir,
            input(
                crate::image_skill::ImageGenerationSource::Local,
                "private-image",
                "",
            ),
        )
        .unwrap();
        let requests = Arc::new(Mutex::new(Vec::<Value>::new()));
        let captured = requests.clone();
        let router=Router::new().route("/v1/chat/completions",post(move|Json(request):Json<Value>|{let captured=captured.clone();async move{
            let finished=request["messages"].as_array().unwrap().iter().any(|m|m["role"]=="tool");captured.lock().unwrap().push(request);
            let event=if finished {json!({"choices":[{"delta":{"content":"Generated locally; continuing the same task."},"finish_reason":"stop"}]})}
            else {json!({"choices":[{"delta":{"tool_calls":[{"index":0,"id":"local-image-call","function":{"name":"generate_image","arguments":"{\"prompt\":\"A local square image\"}"}}]},"finish_reason":"tool_calls"}]})};
            ([("content-type","text/event-stream")],format!("data: {event}\n\ndata: [DONE]\n\n"))
        }}));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let endpoint = format!("http://{}", listener.local_addr().unwrap());
        let server = tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
        let session = manager.create(String::new(), "text".into()).unwrap();
        manager
            .update(&session.id, |s| {
                s.messages.push(AgentMessage::text(
                    "user",
                    "Draw a local image, then continue.".into(),
                ))
            })
            .unwrap();
        let (_tx, rx) = watch::channel(false);
        // A verified external hStudio can refer to the same host provider too.
        let mut target = AgentTarget::internal(endpoint.clone(), "text".into(), 32768);
        target.endpoint = format!("{endpoint}/v1");
        target.external_model_id = Some("verified-hstudio".into());
        manager
            .run(None, &session.id, "local", target, rx)
            .await
            .unwrap();
        let session = manager.get(&session.id).unwrap();
        let tool = session
            .messages
            .iter()
            .find(|m| m.tool_name.as_deref() == Some("generate_image"))
            .unwrap();
        let result: Value = serde_json::from_str(&tool.content).unwrap();
        assert!(result.get("error").is_none(), "{}", tool.content);
        let (file, bytes) = crate::agent_images::read_artifact_bytes(
            &core.data_dir,
            result["artifactId"].as_str().unwrap(),
            Some(&session.id),
        )
        .unwrap();
        assert_eq!(file.mime_type, "image/png");
        assert!(!bytes.is_empty());
        let image=image::load_from_memory(&bytes).unwrap();
        assert_eq!((image.width(),image.height()),(512,384),"The image skill inherits the saved profile's output size");
        assert_eq!(requests.lock().unwrap().len(), 2);
        assert!(session
            .messages
            .last()
            .unwrap()
            .content
            .contains("continuing the same task"));
        assert!(core.is_runner_running());
        assert!(!core.image_active.load(Ordering::Acquire));
        assert!(session.image_generation.is_none());
        core.stop_runner().unwrap();
        server.abort();
    }

    #[tokio::test]
    async fn remote_image_approval_denial_cancellation_and_endpoint_changes_never_send_a_request() {
        for case in ["denied", "cancelled", "changed"] {
            let root = Temp::new();
            let manager = Arc::new(AgentManager::new(&root.0).unwrap());
            crate::image_skill::save(
                &root.0,
                input(
                    crate::image_skill::ImageGenerationSource::Remote,
                    "",
                    "http://127.0.0.1:9/images/generations",
                ),
            )
            .unwrap();
            let session = manager.create(String::new(), "text".into()).unwrap();
            let (tx, mut cancel) = watch::channel(false);
            manager.active.lock().unwrap().insert(
                session.id.clone(),
                ActiveRun {
                    id: "approval-test".into(),
                    cancel: tx.clone(),
                    approval: None,
                },
            );
            let worker = manager.clone();
            let worker_session = session.clone();
            let task = tokio::spawn(async move {
                worker
                    .execute(
                        None,
                        &worker_session.id,
                        "approval-test",
                        &worker_session,
                        ("generate_image", json!({"prompt":"Private prompt"})),
                        &mut cancel,
                    )
                    .await
            });
            let approval = tokio::time::timeout(Duration::from_secs(5), async {
                loop {
                    if let Some(approval) = manager.pending_approval(&session.id).unwrap() {
                        break approval;
                    }
                    tokio::time::sleep(Duration::from_millis(10)).await;
                }
            })
            .await
            .unwrap();
            assert_eq!(approval.tool_name, "generate_image");
            assert!(!approval.arguments.to_string().contains("apiKey"));
            match case {
                "denied" => manager.approve(&session.id, &approval.id, false).unwrap(),
                "cancelled" => {
                    tx.send(true).unwrap();
                }
                _ => {
                    crate::image_skill::save(
                        &root.0,
                        input(
                            crate::image_skill::ImageGenerationSource::Remote,
                            "",
                            "http://127.0.0.1:9/changed/images/generations",
                        ),
                    )
                    .unwrap();
                    manager.approve(&session.id, &approval.id, true).unwrap();
                }
            }
            let error = tokio::time::timeout(Duration::from_secs(2), task)
                .await
                .unwrap()
                .unwrap()
                .unwrap_err();
            assert!(
                match case {
                    "denied" => error.contains("declined"),
                    "cancelled" => error == "Cancelled",
                    _ => error.contains("settings changed"),
                },
                "{case}: {error}"
            );
            assert!(manager.image_progress.lock().unwrap().is_empty());
            assert!(manager.pending_approval(&session.id).unwrap().is_none());
        }
    }
    #[tokio::test]
    async fn image_skill_reports_live_setup_state_in_index_search_and_loaded_instructions_without_secrets(
    ) {
        let root = Temp::new();
        let manager = AgentManager::new(&root.0).unwrap();
        let mut session = AgentSession::draft();
        let index = manager.skill_index_for(&session);
        assert!(index.contains("Image generation is not configured"));
        assert!(index.contains("Save changes"));
        let body = manager
            .load_skill(&session, "builtin:image-generation", None)
            .unwrap();
        assert!(body.starts_with("Current availability: Image generation is not configured"));
        assert!(body.contains("Do not search for replacement plugins"));
        let (_tx, mut cancel) = watch::channel(false);
        let search = manager
            .execute(
                None,
                "draft",
                "run",
                &session,
                ("search_skills", json!({"query":"image-generation"})),
                &mut cancel,
            )
            .await
            .unwrap();
        assert!(search.contains("not configured"));
        assert!(!schema(&manager, &session));
        let mut remote = input(
            crate::image_skill::ImageGenerationSource::Remote,
            "",
            "https://private-image-endpoint.example/custom",
        );
        remote.api_key = Some("never-send-this-secret".into());
        crate::image_skill::save(&root.0, remote).unwrap();
        let body = manager
            .load_skill(&session, "image-generation", None)
            .unwrap();
        assert!(body.contains("configured and generate_image is available"));
        assert!(schema(&manager, &session));
        assert!(!body.contains("private-image-endpoint"));
        assert!(!body.contains("never-send-this-secret"));
        session.config.internet = false;
        assert!(manager
            .skill_index_for(&session)
            .contains("Internet is disabled"));
        assert!(manager
            .load_skill(&session, "image-generation", None)
            .unwrap()
            .contains("Settings > hChat > Tools"));
        assert!(!schema(&manager, &session));
        std::fs::write(root.0.join("agent/image-generation.json"), "invalid").unwrap();
        assert!(manager
            .skill_index_for(&session)
            .contains("configuration cannot be read"));
        assert!(manager
            .load_skill(&session, "image-generation", None)
            .unwrap()
            .contains("configuration cannot be read"));
        assert!(!schema(&manager, &session));
        session.config.skills = false;
        assert!(manager.skill_index_for(&session).is_empty());
    }
}
