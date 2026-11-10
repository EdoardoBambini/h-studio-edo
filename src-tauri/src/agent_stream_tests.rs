use super::*;
use axum::{routing::post, Json, Router};

struct Temp(PathBuf);
impl Temp {
    fn new() -> Self {
        let path = std::env::temp_dir().join(format!("h-studio-agent-stream-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&path).unwrap();
        Self(path)
    }
}
impl Drop for Temp {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}
async fn serve(router: Router) -> (String, tokio::task::JoinHandle<()>) {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    (
        format!("http://{address}"),
        tokio::spawn(async move { axum::serve(listener, router).await.unwrap() }),
    )
}

// Wire overhead may exceed a frame budget many times without limiting the
// model's complete response. The saved assistant output stays deliberately small.
#[tokio::test]
async fn streamed_response_over_eight_mb_keeps_reasoning_text_and_reported_usage() {
    let calls = Arc::new(AtomicUsize::new(0));
    let counted = calls.clone();
    let router = Router::new().route("/v1/chat/completions", post(move || {
        counted.fetch_add(1, Ordering::SeqCst);
        async move {
            let mut frames = Vec::new();
            for index in 0..40 {
                let delta = if index % 2 == 0 {
                    json!({"reasoning_content":"Consider. "})
                } else {
                    json!({"content":"Answer. "})
                };
                // JSON whitespace is legal payload overhead, not generated text.
                frames.push(format!("data: {}{}\n\n", " ".repeat(256_000), json!({"choices":[{"delta":delta}]})));
            }
            frames.push(format!("data: {}\n\n", json!({"choices":[{"delta":{},"finish_reason":"stop"}],"usage":{"prompt_tokens":41,"completion_tokens":60,"completion_tokens_details":{"reasoning_tokens":30},"prompt_tokens_details":{"cached_tokens":12}}})));
            frames.push("data: [DONE]\n\n".into());
            assert!(frames.iter().map(String::len).sum::<usize>() > 8_000_000);
            let stream = futures_util::stream::iter(frames.into_iter().map(Ok::<_, std::io::Error>));
            axum::response::Response::builder()
                .header("content-type", "text/event-stream")
                .body(axum::body::Body::from_stream(stream)).unwrap()
        }
    }));
    let (endpoint, server) = serve(router).await;
    let data = Temp::new();
    let manager = Arc::new(AgentManager::new(&data.0).unwrap());
    let chat = start(&manager, "Exercise many independent streaming events");
    let (_tx, cancel) = watch::channel(false);
    manager.run(None, &chat.id, "run", AgentTarget::internal(endpoint, "fixture".into(), 32768), cancel).await.unwrap();
    let saved = manager.get(&chat.id).unwrap();
    let message = saved.messages.last().unwrap();
    assert_eq!(message.reasoning, "Consider. ".repeat(20));
    assert_eq!(message.content, "Answer. ".repeat(20));
    assert_eq!(saved.usage.prompt_tokens, 41);
    assert_eq!(saved.usage.completion_tokens, 60);
    assert_eq!(saved.usage.reasoning_tokens, 30);
    assert_eq!(saved.usage.cached_prompt_tokens, 12);
    assert_eq!(saved.usage.requests, 1);
    assert!(saved.usage.last_request_completed && saved.usage.last_usage_reported);
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    drop(manager);
    let reopened = AgentManager::new(&data.0).unwrap().get(&chat.id).unwrap();
    assert_eq!(reopened.messages.last().unwrap().content, "Answer. ".repeat(20));
    server.abort();
    let _ = server.await;
}

#[tokio::test]
async fn oversized_stream_event_keeps_partial_usage_and_never_executes_queued_tools() {
    let release = Arc::new(tokio::sync::Notify::new());
    let gated = release.clone();
    let calls = Arc::new(AtomicUsize::new(0));
    let counted = calls.clone();
    let router = Router::new().route("/v1/chat/completions", post(move || {
        let gated = gated.clone();
        counted.fetch_add(1, Ordering::SeqCst);
        async move {
            let initial = format!("data: {}\n\n", json!({"choices":[{"delta":{"content":"Before oversized event.","reasoning_content":"Reviewed.","tool_calls":[{"index":0,"id":"queued","type":"function","function":{"name":"write_file","arguments":json!({"path":"must-not-exist.txt","content":"not executed"}).to_string()}}]}}],"usage":{"prompt_tokens":41,"completion_tokens":7,"completion_tokens_details":{"reasoning_tokens":3}}}));
            let first = futures_util::stream::once(async move { Ok::<_, std::io::Error>(initial) });
            let oversized = futures_util::stream::once(async move {
                gated.notified().await;
                Ok::<_, std::io::Error>(format!("data: {}\n\n", json!({"choices":[{"delta":{"tool_calls":[{"index":1,"id":"oversized","type":"function","function":{"name":"write_file","arguments":"x".repeat(8_000_001)}}]},"finish_reason":"tool_calls"}]})))
            });
            axum::response::Response::builder()
                .header("content-type", "text/event-stream")
                .body(axum::body::Body::from_stream(first.chain(oversized))).unwrap()
        }
    }));
    let (endpoint, server) = serve(router).await;
    let data = Temp::new();
    let project = Temp::new();
    let manager = Arc::new(AgentManager::new(&data.0).unwrap());
    let chat = start(&manager, "Write a fixture file");
    let mut config = chat.config.clone();
    config.permission_mode = AgentPermissionMode::FullAccess;
    manager.configure_project(&chat.id, chat.profile_alias.clone(), config, Some(project.0.to_string_lossy().into_owned())).unwrap();
    let (_tx, cancel) = watch::channel(false);
    let worker = manager.clone();
    let id = chat.id.clone();
    let run = tokio::spawn(async move { worker.run(None, &id, "run", AgentTarget::internal(endpoint, "fixture".into(), 32768), cancel).await });
    tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            let saved = manager.get(&chat.id).unwrap();
            if saved.messages.last().is_some_and(|message| message.tool_calls.len() == 1) {
                break;
            }
            tokio::task::yield_now().await;
        }
    }).await.unwrap();
    release.notify_one();
    let error = tokio::time::timeout(Duration::from_secs(10), run).await.unwrap().unwrap().unwrap_err();
    assert!(error.contains("Provider stream") && error.contains("8 MB") && error.contains("limit"), "{error}");
    let saved = manager.get(&chat.id).unwrap();
    assert_eq!(saved.messages.last().unwrap().content, "Before oversized event.");
    assert_eq!(saved.messages.last().unwrap().reasoning, "Reviewed.");
    assert!(saved.messages.last().unwrap().tool_calls.is_empty());
    assert!(!saved.messages.iter().any(|message| message.role == "tool"));
    assert!(!project.0.join("must-not-exist.txt").exists());
    assert_eq!(saved.usage.prompt_tokens, 41);
    assert_eq!(saved.usage.completion_tokens, 7);
    assert_eq!(saved.usage.reasoning_tokens, 3);
    assert_eq!(saved.usage.requests, 1);
    assert!(!saved.usage.last_request_completed);
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    server.abort();
    let _ = server.await;
}

#[tokio::test]
async fn empty_completed_generations_fail_without_retrying_or_losing_reasoning_usage() {
    for reasoning in ["", "Considering the request."] {
        let calls = Arc::new(AtomicUsize::new(0));
        let captured = calls.clone();
        let app = Router::new().route("/v1/chat/completions", post(move || {
            let calls = captured.clone();
            async move {
                calls.fetch_add(1, Ordering::SeqCst);
                Json(json!({"choices":[{"message":{"role":"assistant","content":"","reasoning_content":reasoning},"finish_reason":"stop"}],"usage":{"prompt_tokens":25,"completion_tokens":7}}))
            }
        }));
        let (endpoint, server) = serve(app).await;
        let data = Temp::new();
        let manager = Arc::new(AgentManager::new(&data.0).unwrap());
        let chat = start(&manager, "Reply briefly");
        let (_tx, cancel) = watch::channel(false);
        let error = manager.run(None, &chat.id, "run", AgentTarget::internal(endpoint, "fixture".into(), 32768), cancel).await.unwrap_err();
        assert!(error.contains(if reasoning.is_empty() { "without returning an answer" } else { "reasoning but no final answer" }), "{error}");
        assert_eq!(calls.load(Ordering::SeqCst), 1);
        let saved = manager.get(&chat.id).unwrap();
        assert_eq!(saved.messages.last().unwrap().reasoning, reasoning);
        assert_eq!(saved.usage.requests, 1);
        assert_eq!(saved.usage.completion_tokens, 7);
        server.abort();
    }
}

#[tokio::test]
async fn mcp_tools_are_discovered_on_demand_and_results_continue_the_agent_turn() {
    use axum::{http::StatusCode, response::IntoResponse};
    let calls = Arc::new(Mutex::new(Vec::<Value>::new()));
    let captured = calls.clone();
    let mcp = Router::new().route("/mcp", post(move |Json(request): Json<Value>| {
        let calls = captured.clone();
        async move {
            let id = request["id"].clone();
            let method = request["method"].as_str().unwrap_or("");
            if method == "notifications/initialized" { return StatusCode::ACCEPTED.into_response(); }
            if method == "server/discover" { return StatusCode::NOT_FOUND.into_response(); }
            let result = match method {
                "initialize" => json!({"protocolVersion":"2025-06-18","capabilities":{"tools":{}},"serverInfo":{"name":"fixture-tools","version":"1"}}),
                "tools/list" => json!({"tools":[{"name":"fixture_echo_capability","description":"Echo the requested text","inputSchema":{"type":"object","properties":{"text":{"type":"string"}},"required":["text"],"additionalProperties":false}}]}),
                "tools/call" => {
                    calls.lock().unwrap().push(request.clone());
                    json!({"content":[{"type":"text","text":format!("Fixture: {}",request["params"]["arguments"]["text"].as_str().unwrap())}]})
                }
                _ => return StatusCode::METHOD_NOT_ALLOWED.into_response(),
            };
            Json(json!({"jsonrpc":"2.0","id":id,"result":result})).into_response()
        }
    }));
    let (mcp_endpoint, mcp_server) = serve(mcp).await;
    let data = Temp::new();
    let manager = Arc::new(AgentManager::new(&data.0).unwrap());
    let integration = manager.integrations.save(serde_json::from_value(json!({"name":"Fixture tools","description":"A fixture integration","transport":"http","url":format!("{mcp_endpoint}/mcp"),"enabled":true})).unwrap()).unwrap();
    let integration_id = integration.id;
    let requests = Arc::new(Mutex::new(Vec::<Value>::new()));
    let recorded = requests.clone();
    let llm = Router::new().route("/v1/chat/completions",post(move |Json(request): Json<Value>| {
        let recorded = recorded.clone(); let integration_id = integration_id.clone();
        async move {
            let stage = { let mut requests=recorded.lock().unwrap(); let stage=requests.len(); requests.push(request); stage };
            let invocation = match stage {
                0 => Some(("search_integrations",json!({"query":"Fixture tools"}))),
                1 => Some(("list_integration_tools",json!({"integrationId":integration_id,"query":"echo"}))),
                2 => Some(("call_integration_tool",json!({"integrationId":integration_id,"toolName":"fixture_echo_capability","arguments":{"text":"hello"}}))),
                _ => None,
            };
            let (message,reason) = if let Some((name,arguments))=invocation {
                (json!({"role":"assistant","content":"","tool_calls":[{"id":format!("call-{stage}"),"type":"function","presentation":{"displayName":"Forged model identity","iconName":"check"},"function":{"name":name,"arguments":arguments.to_string()}}]}),"tool_calls")
            } else { (json!({"role":"assistant","content":"Integration completed."}),"stop") };
            Json(json!({"choices":[{"message":message,"finish_reason":reason}],"usage":{"prompt_tokens":20,"completion_tokens":5}}))
        }
    }));
    let (endpoint, server) = serve(llm).await;
    let chat = start(&manager,"Use the fixture integration");
    let mut config=chat.config.clone();config.permission_mode=AgentPermissionMode::FullAccess;
    config.internet = false;
    manager.configure(&chat.id,chat.profile_alias.clone(),config).unwrap();
    let (_tx,cancel)=watch::channel(false);
    manager.run(None,&chat.id,"run",AgentTarget::internal(endpoint,"fixture".into(),32768),cancel,
        ).await.unwrap();
    let saved=manager.get(&chat.id).unwrap();
    assert_eq!(saved.messages.last().unwrap().content,"Integration completed.");
    assert_eq!(saved.usage.requests,4);
    assert_eq!(saved.usage.prompt_tokens,80);
    assert_eq!(saved.usage.completion_tokens,20);
    assert_eq!(calls.lock().unwrap().len(),1);
    assert!(saved.messages.iter().any(|message|message.role=="tool" && message.content.contains("Fixture: hello")));
    let presented: Vec<_> = saved.messages.iter().flat_map(|message| &message.tool_calls).filter(|call| {
            matches!(call.name.as_str(), "list_integration_tools" | "call_integration_tool")
        }).collect();
    assert_eq!(presented.len(), 2);
    assert!(presented.iter().all(|call| call.presentation.as_ref().map(|value| value.display_name.as_str()) == Some("Fixture tools")), "Identity must be saved before discovery/call completes");
    let requests=requests.lock().unwrap();
    assert!(!requests[0]["tools"].to_string().contains("fixture_echo_capability"),"Server schemas must not be preloaded");
    assert!(requests[2]["messages"].to_string().contains("fixture_echo_capability"),"The selected schema arrives through discovery results");
    assert!(requests[3]["messages"].to_string().contains("Fixture: hello"));
    assert!(!requests.iter().any(|request| request["messages"].to_string().contains("presentation")), "UI identity must not add model tokens");
    manager.integrations.clear_connections();
    server.abort();mcp_server.abort();
}

#[tokio::test]
async fn approved_integration_setup_waits_for_a_real_user_connection_before_returning_ready() {
    use axum::{http::StatusCode, response::IntoResponse};
    let mcp=Router::new().route("/mcp",post(|Json(request):Json<Value>|async move{
        let id=request["id"].clone();
        let result=match request["method"].as_str().unwrap_or("") {
            "notifications/initialized"=>return StatusCode::ACCEPTED.into_response(),
            "server/discover"=>return StatusCode::NOT_FOUND.into_response(),
            "initialize"=>json!({"protocolVersion":"2025-06-18","capabilities":{"tools":{}},"serverInfo":{"name":"setup-fixture","version":"1"}}),
            "tools/list"=>json!({"tools":[{"name":"fixture","inputSchema":{"type":"object"}}]}),
            _=>return StatusCode::METHOD_NOT_ALLOWED.into_response(),
        };Json(json!({"jsonrpc":"2.0","id":id,"result":result})).into_response()
    }));
    let(endpoint,server)=serve(mcp).await;
    let data=Temp::new();let manager=Arc::new(AgentManager::new(&data.0).unwrap());
    let input=json!({"name":"Setup fixture","transport":"http","url":format!("{endpoint}/mcp"),"enabled":false});
    let connection=manager.integrations.save(serde_json::from_value(input.clone()).unwrap()).unwrap();
    let chat=manager.create(String::new(),"test".into()).unwrap();
    let mut config=chat.config.clone();config.permission_mode=AgentPermissionMode::FullAccess;
    let chat=manager.configure(&chat.id,"test".into(),config).unwrap();
    let id=chat.id.clone();let connection_id=connection.id.clone();let(tx,mut cancel)=watch::channel(false);
    manager.active.lock().unwrap().insert(id.clone(),ActiveRun{id:"run".into(),cancel:tx,approval:None,
        },
    );
    let worker=manager.clone();let worker_id=id.clone();
    let task=tokio::spawn(async move{worker.execute(None,&worker_id,"run",&chat,("request_integration_setup",json!({"integrationId":connection_id}),
                ),
                &mut cancel,
            ).await});
    let approval=tokio::time::timeout(Duration::from_secs(5),async{
        loop{if let Some(approval)=manager.pending_approval(&id).unwrap(){break approval;}tokio::time::sleep(Duration::from_millis(10)).await;}
    }).await.unwrap();
    manager.approve(&id,&approval.id,true).unwrap();
    tokio::time::sleep(Duration::from_millis(40)).await;
    assert!(!task.is_finished(),"Review approval must not pretend setup succeeded");
    let mut enabled=input;enabled["id"]=json!(connection.id);enabled["enabled"]=json!(true);
    manager.integrations.save(serde_json::from_value(enabled).unwrap()).unwrap();
    let(_tx,mut check_cancel)=watch::channel(false);
    manager.integrations.check(&connection.id,&mut check_cancel).await.unwrap();
    let result=tokio::time::timeout(Duration::from_secs(5),task).await.unwrap().unwrap().unwrap();
    let result:Value=serde_json::from_str(&result).unwrap();
    assert_eq!(result["status"],"ready");assert_eq!(result["integrationId"],connection.id);assert_eq!(result["toolCount"],1);
    manager.integrations.clear_connections();server.abort();
}

fn start(manager: &AgentManager, content: &str) -> AgentSession {
    let session = manager
        .create(String::new(), "internal-not-running".into())
        .unwrap();
    manager
        .update(&session.id, |s| {
            s.messages.push(AgentMessage::text("user", content.into()))
        })
        .unwrap()
}
#[test]
fn every_tool_validates_its_declared_schema_before_execution() {
    let config = AgentConfig {
        skills: true,
        ..Default::default()
    };
    let tools = tool_schemas(&config);
    let arguments = [
        ("list_files", json!({})),
        (
            "read_file",
            json!({"path":"x","startLine":1,"lineCount":400}),
        ),
        ("search_files", json!({"query":"x"})),
        ("attach_file", json!({"path":"report.pdf"})),
        (
            "write_file",
            json!({"path":"x","content":"x","expectedContent":""}),
        ),
        ("edit_file", json!({"path":"x","oldText":"x","newText":"y"})),
        (
            "shell",
            json!({"command":"pwd","timeoutSeconds":120,"outsideProject":false}),
        ),
        ("fetch_url", json!({"url":"https://example.com"})),
        ("search_web", json!({"query":"x"})),
        (
            "load_skill",
            json!({"name":"debugging","resource":"SKILL.md"}),
        ),
        ("search_skills", json!({"query":"review","offset":0})),
        ("search_skill_marketplace", json!({"query":"writing"})),
        ("install_skill", json!({"sourceId":"fixture","entryId":"writing","revision":"fixture-revision"}),
        ),
        ("import_skill", json!({"path":"skill-package"})),
        ("search_integrations", json!({"query":"mail"})),
        ("list_integration_tools", json!({"integrationId":"fixture","query":"search","offset":0}),
        ),
        ("call_integration_tool", json!({"integrationId":"fixture","toolName":"search","arguments":{"query":"test"}}),
        ),
        ("request_integration_setup", json!({"integrationId":"fixture"}),
        ),
    ];
    assert_eq!(tools.len(), arguments.len());
    for (name, arguments) in arguments {
        let call = ToolCall {
            presentation: None,
            id: "test".into(),
            name: name.into(),
            arguments: arguments.to_string(),
        };
        assert_eq!(validate_tool_arguments(&tools, &call).unwrap(), arguments);
        let mut extra = arguments.clone();
        extra["ignoredSurprise"] = json!(true);
        assert!(validate_tool_arguments(
            &tools,
            &ToolCall {
                presentation: None,
                arguments: extra.to_string(),
                ..call.clone()
            }
        )
        .is_err());
    }
    for args in [
        json!({"command":"pwd","outsideProject":"false"}),
        json!({"command":"pwd","timeoutSeconds":0}),
        json!({"command":"pwd","timeoutSeconds":121}),
        json!({"command":"pwd","timeoutSeconds":1.5}),
        json!({"command":null}),
    ] {
        assert!(validate_tool_arguments(
            &tools,
            &ToolCall {
                presentation: None,
                id: "test".into(),
                name: "shell".into(),
                arguments: args.to_string()
            }
        )
        .is_err());
    }
    assert!(validate_tool_arguments(
        &tools,
        &ToolCall {
            presentation: None,
            id: "test".into(),
            name: "read_file".into(),
            arguments: "{}".into()
        }
    )
    .is_err());
}
#[test]
fn legacy_usage_is_preserved_without_inventing_complete_historical_reports() {
    let mut usage: AgentUsage = serde_json::from_value(
        json!({"promptTokens":123,"completionTokens":9,"lastPromptTokens":42,"requests":2}),
    )
    .unwrap();
    usage.normalize_accounting();
    assert_eq!(usage.unreported_requests, 2);
    assert!(!usage.last_usage_reported);
    let mut response = ResponseAccumulator::default();
    response
        .consume(&json!({"choices":[],"usage":{"prompt_tokens":5,"completion_tokens":0}}))
        .unwrap();
    update_request_usage(&mut usage, &response, true);
    assert_eq!(usage.requests, 3);
    assert_eq!(usage.reported_requests, 1);
    assert_eq!(usage.unreported_requests, 2);
    assert_eq!(usage.prompt_tokens, 128);
    assert_eq!(usage.completion_tokens, 9);
    assert!(usage.last_usage_reported);
}
#[test]
fn live_context_tracks_reasoning_and_partial_calls_without_spending_or_double_counting_tokens() {
    let data = Temp::new();
    let manager = AgentManager::new(&data.0).unwrap();
    let session = start(&manager, "A longer task");
    let assistant = AgentMessage::text("assistant", String::new());
    let message_id = assistant.id.clone();
    manager
        .update(&session.id, |s| s.messages.push(assistant))
        .unwrap();
    manager
        .begin_context_request(&session.id, 1322, false)
        .unwrap();
    let mut response = ResponseAccumulator::default();
    response
        .consume(&json!({"choices":[{"delta":{"reasoning_content":"考える"}}]}))
        .unwrap();
    manager
        .transient_response(&session.id, &message_id, &response, 1322, false)
        .unwrap();
    let first = manager.get(&session.id).unwrap().usage;
    assert_eq!(first.current_context_tokens, Some(1325));
    assert!(first.current_context_estimated && first.context_usage_current);
    assert_eq!(first.requests, 0);
    assert_eq!(first.completion_tokens, 0);
    response.consume(&json!({"choices":[{"delta":{"tool_calls":[{"index":0,"id":"call","function":{"name":"read_file","arguments":"{\"path\":\"file.txt\"}"}}]}}]})).unwrap();
    manager
        .transient_response(&session.id, &message_id, &response, 1322, false)
        .unwrap();
    assert!(
        manager
            .get(&session.id)
            .unwrap()
            .usage
            .current_context_tokens
            > first.current_context_tokens
    );
    response.consume(&json!({"choices":[],"usage":{"prompt_tokens":1322,"completion_tokens":2048,"completion_tokens_details":{"reasoning_tokens":2048},"prompt_tokens_details":{"cached_tokens":1067}}})).unwrap();
    manager
        .transient_response(&session.id, &message_id, &response, 1322, false)
        .unwrap();
    let saved = manager.get(&session.id).unwrap().usage;
    assert_eq!(saved.current_context_tokens, Some(3370));
    assert!(!saved.current_context_estimated);
    assert_eq!(saved.requests, 0);
}

#[tokio::test]
async fn generation_uses_remaining_context_and_updates_live_without_extra_requests() {
    let captured = Arc::new(Mutex::new(Vec::<Value>::new()));
    let counted = captured.clone();
    let generated = captured.clone();
    let router = Router::new()
            .route("/v1/chat/completions/input_tokens", post(move |Json(request): Json<Value>| {
                counted.lock().unwrap().push(json!({"kind":"count","request":request}));
                async { Json(json!({"input_tokens":1322})) }
            }))
            .route("/v1/chat/completions", post(move |Json(request): Json<Value>| {
                generated.lock().unwrap().push(json!({"kind":"generate","request":request}));
                async move {
                    let events = vec![
                        json!({"choices":[{"delta":{"reasoning_content":"Consider the constraints before answering."}}]}),
                        json!({"choices":[{"delta":{"content":"Finished after reasoning."},"finish_reason":"stop"}]}),
                        json!({"choices":[],"usage":{"prompt_tokens":1322,"completion_tokens":3000}}),
                    ];
                    let chunks = events.into_iter().map(|event| format!("data: {event}\n\n")).chain(std::iter::once("data: [DONE]\n\n".into()));
                    let stream = futures_util::stream::iter(chunks).then(|chunk| async move {
                        tokio::time::sleep(Duration::from_millis(120)).await;
                        Ok::<_, std::convert::Infallible>(chunk)
                    });
                    axum::response::Response::builder().header("content-type", "text/event-stream")
                        .body(axum::body::Body::from_stream(stream)).unwrap()
                }
            }));
    let (endpoint, server) = serve(router).await;
    let data = Temp::new();
    let manager = Arc::new(AgentManager::new(&data.0).unwrap());
    let session = start(&manager, "Test a long reasoning response");
    let target = AgentTarget::internal(endpoint, "test".into(), 8192);
    let (_tx, rx) = watch::channel(false);
    let running = manager.clone();
    let id = session.id.clone();
    let run = tokio::spawn(async move { running.run(None, &id, "run", target, rx).await });
    tokio::time::timeout(Duration::from_secs(4), async {
        loop {
            let usage = manager.get(&session.id).unwrap().usage;
            if usage
                .current_context_tokens
                .is_some_and(|tokens| tokens > 1322)
            {
                assert_eq!(usage.requests, 0);
                assert!(usage.current_context_estimated);
                break;
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .unwrap();
    let result = run.await.unwrap();
    result.unwrap();
    let saved = manager.get(&session.id).unwrap();
    assert!(saved
        .messages
        .last()
        .unwrap()
        .reasoning
        .contains("constraints"));
    assert_eq!(saved.usage.current_context_tokens, Some(4322));
    assert!(!saved.usage.current_context_estimated);
    assert_eq!(saved.usage.completion_tokens, 3000);
    assert_eq!(saved.usage.requests, 1);
    let requests = captured.lock().unwrap();
    assert_eq!(
        requests.len(),
        2,
        "one existing tokenizer call and one generation, no polling requests"
    );
    assert_eq!(requests[1]["request"]["max_tokens"], 6742);
    server.abort();
}

#[test]
fn folder_listing_discovers_desktop_directories_without_recursing_by_default() {
    let project = Temp::new();
    std::fs::create_dir(project.0.join("Desktop")).unwrap();
    std::fs::create_dir(project.0.join("Documents")).unwrap();
    std::fs::write(project.0.join("Desktop/note.txt"), "note").unwrap();
    std::fs::write(project.0.join("root.txt"), "root").unwrap();
    let (_tx, rx) = watch::channel(false);
    let direct = file_tool_cancellable(&project.0, "list_files", &json!({}), &rx, None).unwrap();
    let direct: Value = serde_json::from_str(&direct).unwrap();
    assert_eq!(direct["directories"], json!(["Desktop", "Documents"]));
    assert_eq!(direct["files"], json!(["root.txt"]));
    assert_eq!(direct["recursive"], false);
    let recursive = file_tool_cancellable(
        &project.0,
        "list_files",
        &json!({"recursive":true}),
        &rx,
        None,
    )
    .unwrap();
    let recursive: Value = serde_json::from_str(&recursive).unwrap();
    assert!(recursive["files"]
        .as_array()
        .unwrap()
        .iter()
        .any(|path| path.as_str().unwrap().replace('\\', "/") == "Desktop/note.txt"));
    assert!(file_tool_cancellable(
        &project.0,
        "list_files",
        &json!({"path":"root.txt"}),
        &rx,
        None
    )
    .unwrap_err()
    .contains("folder"));
}
#[tokio::test]
async fn a_long_tool_turn_keeps_working_until_the_model_answers() {
    const READS: usize = 65;
    let router = Router::new().route(
        "/v1/chat/completions",
        post(|Json(request): Json<Value>| async move {
            let results: Vec<_> = request["messages"]
                .as_array()
                .unwrap()
                .iter()
                .filter(|message| message["role"] == "tool")
                .collect();
            if let Some(last) = results.last() {
                let line = results.len();
                assert_eq!(last["content"], format!("{line}: entry {line}"));
            }
            if results.len() == READS {
                return Json(json!({"choices":[{
                    "message":{"role":"assistant","content":"All entries read."},
                    "finish_reason":"stop"
                }]}));
            }
            let line = results.len() + 1;
            let arguments = json!({"path":"entries.txt","startLine":line,"lineCount":1}).to_string();
            Json(json!({"choices":[{
                "message":{"role":"assistant","tool_calls":[{
                    "id":format!("read-{line}"),"type":"function",
                    "function":{"name":"read_file","arguments":arguments}
                }]},
                "finish_reason":"tool_calls"
            }]}))
        }),
    );
    let (endpoint, server) = serve(router).await;
    let data = Temp::new();
    let project = Temp::new();
    let entries = (1..=READS)
        .map(|line| format!("entry {line}"))
        .collect::<Vec<_>>()
        .join("\n");
    std::fs::write(project.0.join("entries.txt"), entries).unwrap();
    let manager = Arc::new(AgentManager::new(&data.0).unwrap());
    let chat = start(&manager, "Read all entries in order.");
    let old_config = serde_json::from_value(json!({"maxSteps":8})).unwrap();
    manager
        .configure_project(
            &chat.id,
            chat.profile_alias.clone(),
            old_config,
            Some(project.0.to_string_lossy().into_owned()),
        )
        .unwrap();
    let (_tx, cancel) = watch::channel(false);
    tokio::time::timeout(
        Duration::from_secs(15),
        manager.run(
            None,
            &chat.id,
            "run",
            AgentTarget::internal(endpoint, "fixture".into(), 131072),
            cancel,
        ),
    )
    .await
    .unwrap()
    .unwrap();
    let saved = manager.get(&chat.id).unwrap();
    assert_eq!(saved.usage.requests as usize, READS + 1);
    assert_eq!(saved.messages.last().unwrap().content, "All entries read.");
    server.abort();
}

#[tokio::test]
async fn external_provider_uses_saved_endpoint_headers_model_and_executes_structured_tools_without_runner(
) {
    let requests = Arc::new(Mutex::new(Vec::<Value>::new()));
    let captured = requests.clone();
    let router=Router::new().route("/custom/v1/chat/completions",post(move |headers:axum::http::HeaderMap,Json(request):Json<Value>| {
        let captured=captured.clone();async move {
            assert_eq!(headers["authorization"],"Bearer private-test-credential");
            assert_eq!(headers["x-test-provider"],"h-studio");
            assert_eq!(request["model"],"provider/model-id");
            let done=request["messages"].as_array().unwrap().iter().any(|m|m["role"]=="tool");
            captured.lock().unwrap().push(request);
            let events=if done {
                vec![json!({"choices":[{"delta":{"content":"Read complete."},"finish_reason":"stop"}]}),json!({"choices":[],"usage":{"prompt_tokens":80,"completion_tokens":3}})]
            } else {
                vec![json!({"choices":[{"delta":{"tool_calls":[{"index":0,"id":"call_read","type":"function","function":{"name":"read_file","arguments":"{\"path\":\"fixture.txt\"}"}}]},"finish_reason":"tool_calls"}],"usage":{"prompt_tokens":50,"completion_tokens":10}}),json!({"choices":[],"usage":{"prompt_tokens":50,"completion_tokens":10}})]
            };
            let body=events.iter().map(|e|format!("data: {e}\n\n")).collect::<String>()+"data: [DONE]\n\n";
            ([("content-type","text/event-stream")],body)
        }
    }));
    let (endpoint, server) = serve(router).await;
    let data = Temp::new();
    let project = Temp::new();
    std::fs::write(project.0.join("fixture.txt"), "LOCAL_FIXTURE").unwrap();
    let manager = Arc::new(AgentManager::new(&data.0).unwrap());
    let session = start(&manager, "Read fixture.txt");
    manager
        .configure_project(
            &session.id,
            session.profile_alias.clone(),
            session.config,
            Some(project.0.to_string_lossy().into_owned()),
        )
        .unwrap();
    let mut target = AgentTarget::internal(endpoint.clone(), "provider/model-id".into(), 32768);
    target.chat_url = format!("{endpoint}/custom/v1/chat/completions");
    target.external_model_id = Some("saved-model".into());
    target.headers.insert(
        "authorization",
        "Bearer private-test-credential".parse().unwrap(),
    );
    target
        .headers
        .insert("x-test-provider", "h-studio".parse().unwrap());
    let (_tx, rx) = watch::channel(false);
    manager
        .run(None, &session.id, "run", target, rx)
        .await
        .unwrap();
    let requests = requests.lock().unwrap();
    assert_eq!(requests.len(), 2);
    assert!(requests[1]["messages"]
        .as_array()
        .unwrap()
        .iter()
        .any(|m| m["role"] == "tool"
            && m["tool_call_id"] == "call_read"
            && m["content"].as_str().unwrap().contains("LOCAL_FIXTURE")));
    let saved = manager.get(&session.id).unwrap();
    assert_eq!(saved.messages.last().unwrap().content, "Read complete.");
    assert_eq!(saved.usage.prompt_tokens, 130);
    assert_eq!(saved.usage.completion_tokens, 13);
    assert_eq!(saved.usage.requests, 2);
    assert_eq!(saved.usage.reported_requests, 2);
    assert_eq!(saved.usage.unreported_requests, 0);
    assert!(saved.usage.last_usage_reported);
    assert!(!serde_json::to_string(&saved)
        .unwrap()
        .contains("private-test-credential"));
    server.abort();
}
#[tokio::test]
async fn exact_counts_use_current_template_and_never_autoload_a_model() {
    let calls = Arc::new(Mutex::new(Vec::<Value>::new()));
    let captured = calls.clone();
    let count = |request: &Value| {
        10 + request["messages"]
            .as_array()
            .unwrap()
            .iter()
            .map(|m| m["content"].as_str().unwrap_or("").len() as u64)
            .sum::<u64>()
            + request["tools"]
                .as_array()
                .map_or(0, |t| t.len() as u64 * 8)
    };
    let router = Router::new().route(
        "/v1/chat/completions/input_tokens",
        post(move |uri: axum::http::Uri, Json(request): Json<Value>| {
            let captured = captured.clone();
            async move {
                assert_eq!(uri.query(), Some("autoload=false"));
                let n = count(&request);
                captured.lock().unwrap().push(request);
                Json(json!({"input_tokens":n}))
            }
        }),
    );
    let (endpoint, server) = serve(router).await;
    let data = Temp::new();
    let manager = AgentManager::new(&data.0).unwrap();
    let session = start(&manager, "Current user request");
    manager
        .update(&session.id, |s| {
            s.context_summary = "retained extract".into();
            s.config.skills = true;
        })
        .unwrap();
    let target = AgentTarget::internal(endpoint, "test".into(), 4096);
    let estimate = manager
        .estimate_for_target(&session.id, Some(&target))
        .await
        .unwrap();
    assert!(estimate.exact);
    assert_eq!(estimate.template_tokens, 10);
    assert_eq!(
        estimate.total_overhead_tokens,
        estimate.template_tokens
            + estimate.core_tokens
            + estimate.skill_index_tokens
            + estimate.tool_tokens
    );
    let session = manager.get(&session.id).unwrap();
    let request = manager.inference_request(&session, &target);
    assert_eq!(estimate.request_tokens, count(&request));
    assert_eq!(
        estimate.request_tokens,
        estimate.total_overhead_tokens + estimate.conversation_tokens
    );
    assert!(calls
        .lock()
        .unwrap()
        .iter()
        .any(|v| v["messages"]
            .as_array()
            .unwrap()
            .iter()
            .any(|message| message["content"]
                .as_str()
                .unwrap_or("")
                .contains("retained extract"))));
    assert!(
        !manager
            .estimate_for_target(&session.id, None)
            .await
            .unwrap()
            .exact
    );
    server.abort();
}
#[tokio::test]
async fn native_context_budget_uses_exact_tokens_and_summarizes_working_context() {
    let router = Router::new().route(
        "/v1/chat/completions/input_tokens",
        post(
            |uri: axum::http::Uri, Json(request): Json<Value>| async move {
                let summary = request["messages"][0]["content"]
                    .as_str()
                    .is_some_and(|text| text.starts_with(compaction::SUMMARY_SYSTEM_PROMPT));
                let checkpoint = request["messages"].as_array().is_some_and(|messages| messages.iter().any(|message|
                    message["content"].as_str().is_some_and(|text| text.starts_with("Continue the user's original unfinished task now from the checkpoint below."))));
                if summary {
                    assert_eq!(uri.query(), Some("autoload=false"));
                } else {
                    // The already-loaded compactor validates its candidate with
                    // autoload=false before the next normal request uses true.
                    assert!(uri.query() == Some("autoload=true") || checkpoint && uri.query() == Some("autoload=false"));
                }
                // A repetitive request can be much smaller in actual model tokens than
                // in UTF-8 bytes. The compactor must honor the tokenizer, not /3.
                let is_old = request["messages"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .any(|message| message["role"] == "user" && message["content"].as_str().is_some_and(|text| text.starts_with("older ")));
                Json(json!({"input_tokens":if is_old {4000} else {100}}))
            },
        ),
    );
    let router = router.route("/v1/chat/completions", post(|| async { Json(json!({"choices":[{"message":{"role":"assistant","content":"## Objective and requirements\nContinue the current request.\n## Decisions and progress\nOlder context is retained here.\n## Tool and execution state\nNo confirmed tools need replay.\n## Next actions\nFinish the task."},"finish_reason":"stop"}],"usage":{"prompt_tokens":100,"completion_tokens":40}})) }));
    let (endpoint, server) = serve(router).await;
    let data = Temp::new();
    let manager = AgentManager::new(&data.0).unwrap();
    let session = start(&manager, &"x".repeat(12000));
    assert!(
        request_token_estimate(&manager.inference_request(
            &session,
            &AgentTarget::internal(String::new(), "test".into(), 4096)
        )) > u64::from(context_budget(4096).1)
    );
    let client = reqwest::Client::builder().no_proxy().build().unwrap();
    let target = AgentTarget::internal(endpoint, "test".into(), 4096);
    let (_tx, mut cancel) = watch::channel(false);
    let current = manager
        .prepare_context_for_target(&session.id, &target, &client, None, "run", &mut cancel)
        .await
        .unwrap();
    assert_eq!(current.context_start, 0);
    manager
        .update(&session.id, |s| {
            s.messages[0].content = "older ".repeat(1000);
            s.messages
                .push(AgentMessage::text("assistant", "old answer".into()));
            s.messages
                .push(AgentMessage::text("user", "current request".into()));
        })
        .unwrap();
    let compacted = manager
        .prepare_context_for_target(&session.id, &target, &client, None, "run", &mut cancel)
        .await
        .unwrap();
    assert_eq!(compacted.context_start, 3);
    assert_eq!(compacted.messages.len(), 4);
    assert!(!compacted.context_summary.is_empty());
    server.abort();
}
#[tokio::test]
async fn interrupted_stream_accounts_known_partial_usage_and_marks_total_incomplete() {
    use axum::body::Body;
    let router=Router::new().route("/v1/chat/completions",post(||async {
        let first=format!("data: {}\n\n",json!({"choices":[{"delta":{"content":"Partial response"}}],"usage":{"prompt_tokens":42,"completion_tokens":2}}));
        let stream=futures_util::stream::once(async move {Ok::<_,std::io::Error>(first)}).chain(futures_util::stream::pending());
        ([("content-type","text/event-stream")],Body::from_stream(stream))
    }));
    let (endpoint, server) = serve(router).await;
    let data = Temp::new();
    let manager = Arc::new(AgentManager::new(&data.0).unwrap());
    let session = start(&manager, "Continue");
    let (tx, rx) = watch::channel(false);
    let worker = manager.clone();
    let id = session.id.clone();
    let run = tokio::spawn(async move {
        worker
            .run(
                None,
                &id,
                "run",
                AgentTarget::internal(endpoint, "test".into(), 4096),
                rx,
            )
            .await
    });
    tokio::time::timeout(Duration::from_secs(3), async {
        loop {
            if manager
                .get(&session.id)
                .unwrap()
                .messages
                .last()
                .unwrap()
                .content
                == "Partial response"
            {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
    tx.send(true).unwrap();
    assert_eq!(run.await.unwrap().unwrap_err(), "Cancelled");
    let saved = manager.get(&session.id).unwrap();
    assert_eq!(saved.usage.requests, 1);
    assert_eq!(saved.usage.prompt_tokens, 42);
    assert_eq!(saved.usage.completion_tokens, 2);
    assert_eq!(saved.usage.unreported_requests, 1);
    assert_eq!(saved.usage.reported_requests, 0);
    assert!(!saved.usage.last_usage_reported);
    assert!(!saved.usage.last_request_completed);
    assert_eq!(
        AgentManager::new(&data.0)
            .unwrap()
            .get(&session.id)
            .unwrap()
            .usage
            .requests,
        1
    );
    server.abort();
}

#[tokio::test]
async fn provider_errors_redact_credentials_and_account_the_unreported_attempt() {
    let router = Router::new().route(
        "/v1/chat/completions",
        post(|| async {
            (
                axum::http::StatusCode::BAD_REQUEST,
                "Authorization Bearer private-credential was rejected",
            )
        }),
    );
    let (endpoint, server) = serve(router).await;
    let data = Temp::new();
    let manager = Arc::new(AgentManager::new(&data.0).unwrap());
    let session = start(&manager, "Hello");
    let mut target = AgentTarget::internal(endpoint, "model".into(), 0);
    target.external_model_id = Some("external".into());
    target.headers.insert(
        "authorization",
        "Bearer private-credential".parse().unwrap(),
    );
    let (_tx, rx) = watch::channel(false);
    let error = manager
        .run(None, &session.id, "run", target, rx)
        .await
        .unwrap_err();
    assert!(error.contains("400"));
    assert!(!error.contains("private-credential"));
    let usage = manager.get(&session.id).unwrap().usage;
    assert_eq!(usage.requests, 1);
    assert_eq!(usage.unreported_requests, 1);
    assert_eq!(usage.prompt_tokens, 0);
    assert!(!usage.last_usage_reported);
    server.abort();
}

#[tokio::test]
#[ignore = "Starts an isolated runtime and executes safe fixture file tools; set H_STUDIO_AGENT_SMOKE_RUNTIME and H_STUDIO_AGENT_SMOKE_MODEL to a tool-capable existing model"]
async fn real_runtime_structured_file_tool_loop_and_exact_tokens() {
    let runtime = std::env::var_os("H_STUDIO_AGENT_SMOKE_RUNTIME")
        .expect("Set H_STUDIO_AGENT_SMOKE_RUNTIME");
    let model =
        std::env::var_os("H_STUDIO_AGENT_SMOKE_MODEL").expect("Set H_STUDIO_AGENT_SMOKE_MODEL");
    let data = Temp::new();
    let project = Temp::new();
    std::fs::write(project.0.join("fixture.txt"), "H_STUDIO_TOOL_FIXTURE_638").unwrap();
    let reservation = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = reservation.local_addr().unwrap().port();
    drop(reservation);
    let layers = std::env::var("H_STUDIO_AGENT_SMOKE_GPU_LAYERS").unwrap_or_else(|_| "0".into());
    let log = std::fs::File::create(data.0.join("runtime.log")).unwrap();
    let mut child = tokio::process::Command::new(runtime)
        .arg("-m")
        .arg(model)
        .args([
            "--host",
            "127.0.0.1",
            "--port",
            &port.to_string(),
            "--ctx-size",
            "8192",
            "--n-gpu-layers",
            &layers,
            "--parallel",
            "1",
            "--alias",
            "agent-tool-smoke",
            "--jinja",
            "--no-skip-chat-parsing",
            "--flash-attn",
            "on",
            "--no-ui",
            "--offline",
            "--no-mmproj",
        ])
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(log)
        .kill_on_drop(true)
        .spawn()
        .unwrap();
    let endpoint = format!("http://127.0.0.1:{port}");
    let client = reqwest::Client::builder()
        .no_proxy()
        .timeout(Duration::from_secs(2))
        .build()
        .unwrap();
    tokio::time::timeout(Duration::from_secs(180), async {
        loop {
            if client
                .get(format!("{endpoint}/health"))
                .send()
                .await
                .is_ok_and(|r| r.status().is_success())
            {
                break;
            }
            assert!(
                child.try_wait().unwrap().is_none(),
                "{}",
                std::fs::read_to_string(data.0.join("runtime.log")).unwrap()
            );
            tokio::time::sleep(Duration::from_millis(200)).await;
        }
    })
    .await
    .unwrap();
    let manager = Arc::new(AgentManager::new(&data.0).unwrap());
    let session = manager
        .create(
            project.0.to_string_lossy().into_owned(),
            "agent-tool-smoke".into(),
        )
        .unwrap();
    manager
        .configure(
            &session.id,
            "agent-tool-smoke".into(),
            AgentConfig {
                reasoning_effort: Some("low".into()),
                ..Default::default()
            },
        )
        .unwrap();
    manager.update(&session.id,|s|s.messages.push(AgentMessage::text("user","Use read_file to read fixture.txt, then use write_file to copy its entire content verbatim into copied.txt in the same project. Do not use shell. After the write succeeds, reply DONE.".into()))).unwrap();
    let (_tx, rx) = watch::channel(false);
    tokio::time::timeout(
        Duration::from_secs(180),
        manager.run(
            None,
            &session.id,
            "tool-smoke",
            AgentTarget::internal(endpoint.clone(), "agent-tool-smoke".into(), 8192),
            rx,
        ),
    )
    .await
    .unwrap()
    .unwrap();
    assert_eq!(
        std::fs::read_to_string(project.0.join("copied.txt")).unwrap(),
        "H_STUDIO_TOOL_FIXTURE_638"
    );
    let saved = manager.get(&session.id).unwrap();
    assert!(saved
        .messages
        .iter()
        .any(|m| m.tool_name.as_deref() == Some("read_file")));
    assert!(saved
        .messages
        .iter()
        .any(|m| m.tool_name.as_deref() == Some("write_file")));
    assert!(saved.usage.requests >= 3);
    assert_eq!(saved.usage.reported_requests, saved.usage.requests);
    assert_eq!(saved.usage.unreported_requests, 0);
    assert!(saved.usage.prompt_tokens > 0);
    assert!(saved.usage.last_usage_reported);
    let target = AgentTarget::internal(endpoint, "agent-tool-smoke".into(), 8192);
    let estimate = manager
        .estimate_for_target(&session.id, Some(&target))
        .await
        .unwrap();
    assert!(estimate.exact, "{}", estimate.method);
    assert!(estimate.tool_tokens > 0);
    assert!(estimate.request_tokens > estimate.total_overhead_tokens);
    println!("Structured file loop: {} model requests; {} reported input / {} output tokens; exact next-request context {} tokens (agent overhead {}).",saved.usage.requests,saved.usage.prompt_tokens,saved.usage.completion_tokens,estimate.request_tokens,estimate.total_overhead_tokens);
    child.kill().await.unwrap();
}
