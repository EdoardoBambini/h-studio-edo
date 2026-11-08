use super::*;
use axum::{body::Body, response::IntoResponse, routing::post, Json, Router};

struct Temp(PathBuf);
impl Temp {
    fn new() -> Self {
        let path = std::env::temp_dir().join(format!("h-studio-compaction-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&path).unwrap();
        Self(path)
    }
}
impl Drop for Temp {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

struct Server {
    endpoint: String,
    task: tokio::task::JoinHandle<()>,
}

#[tokio::test]
async fn truncated_summary_retries_once_with_same_budget_without_replaying_task_or_tools() {
    for always_truncated in [false,true] {
        let captured=Arc::new(Mutex::new(Vec::<Value>::new()));let calls=captured.clone();
        let router=Router::new().route("/v1/chat/completions",post(move|Json(request):Json<Value>|{
            let calls=calls.clone();async move {
                assert_tools_free_summary(&request);
                let attempt={let mut calls=calls.lock().unwrap();calls.push(request);calls.len()};
                if attempt==1 || always_truncated {summary_response("An unfinished checkpoint","length")} else {summary_response("Preserve TASK_SHORT_CHECKPOINT and continue.","stop")}
            }
        }));
        let server=serve(router,500).await;let data=Temp::new();let manager=AgentManager::new(&data.0).unwrap();
        let session=start(&manager,"TASK_SHORT_CHECKPOINT");manager.update(&session.id,|s|s.context_summary="Prior confirmed checkpoint".into()).unwrap();
        let (_tx,mut cancel)=watch::channel(false);
        let result=manager.compact_conversation(&session.id,&target(&server),&reqwest::Client::new(),None,"run",&mut cancel).await;
        let requests=captured.lock().unwrap();assert_eq!(requests.len(),2);
        assert_eq!(requests[0]["max_tokens"],1024);assert_eq!(requests[1]["max_tokens"],1024);
        assert!(requests[0]["messages"][0]["content"].as_str().unwrap().contains("341 words"));
        assert!(requests[1]["messages"][0]["content"].as_str().unwrap().contains("204 words"));
        let saved=manager.get(&session.id).unwrap();assert_eq!(saved.usage.requests,2);assert_eq!(saved.usage.reported_requests,2);
        assert_eq!(saved.messages[0].content,"TASK_SHORT_CHECKPOINT");
        if always_truncated {
            assert!(result.unwrap_err().contains("after a shorter retry"));assert_eq!(saved.context_summary,"Prior confirmed checkpoint");assert_eq!(saved.context_start,0);assert_eq!(saved.messages.last().unwrap().compaction_status.as_deref(),Some("failed"));
        } else {assert!(result.is_ok());assert!(saved.context_summary.contains("TASK_SHORT_CHECKPOINT"));assert_eq!(saved.messages.last().unwrap().compaction_status.as_deref(),Some("completed"));}
    }
}
impl Drop for Server {
    fn drop(&mut self) {
        self.task.abort();
    }
}
async fn serve(router: Router, initial_count: u64) -> Server {
    serve_with_continuation_count(router, initial_count, 1800).await
}
async fn serve_with_continuation_count(
    router: Router,
    initial_count: u64,
    continuation_count: u64,
) -> Server {
    let router = router.route(
        "/v1/chat/completions/input_tokens",
        post(move |Json(request): Json<Value>| async move {
            let count = if is_summary(&request) {
                500
            } else if is_continuation(&request) {
                continuation_count
            } else {
                initial_count
            };
            Json(json!({"input_tokens":count}))
        }),
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let endpoint = format!("http://{}", listener.local_addr().unwrap());
    Server {
        endpoint,
        task: tokio::spawn(async move { axum::serve(listener, router).await.unwrap() }),
    }
}

#[tokio::test]
async fn checkpoint_that_cannot_leave_room_to_continue_is_never_committed() {
    let captured = Arc::new(Mutex::new(Vec::<Value>::new()));
    let requests = captured.clone();
    let router = Router::new().route(
        "/v1/chat/completions",
        post(move |Json(request): Json<Value>| {
            let requests = requests.clone();
            async move {
                requests.lock().unwrap().push(request.clone());
                if is_summary(&request) {
                    summary_response("Continue TASK_REJECT_CHECKPOINT.", "stop")
                } else {
                    assert!(!is_continuation(&request));
                    sse(vec![
                        json!({"choices":[{"delta":{"reasoning_content":long_reasoning()}}]}),
                    ])
                }
            }
        }),
    );
    let server = serve_with_continuation_count(router, 1322, 7000).await;
    let data = Temp::new();
    let manager = Arc::new(AgentManager::new(&data.0).unwrap());
    let session = start(&manager, "TASK_REJECT_CHECKPOINT");
    manager
        .update(&session.id, |session| {
            session.context_summary = "Prior confirmed checkpoint".into();
        })
        .unwrap();
    let (_tx, rx) = watch::channel(false);
    let error = manager
        .run(None, &session.id, "run", target(&server), rx)
        .await
        .unwrap_err();
    assert!(
        error.contains("Automatic compaction did not free enough context"),
        "{error}"
    );
    let saved = manager.get(&session.id).unwrap();
    assert_eq!(saved.context_summary, "Prior confirmed checkpoint");
    assert_eq!(saved.context_start, 0);
    assert_eq!(saved.messages[0].content, "TASK_REJECT_CHECKPOINT");
    assert_eq!(saved.messages[1].reasoning, long_reasoning());
    assert_eq!(
        saved.messages.last().unwrap().compaction_status.as_deref(),
        Some("failed")
    );
    let requests = captured.lock().unwrap();
    assert_eq!(
        requests.len(),
        2,
        "candidate rejection must not dispatch a continuation"
    );
    assert_tools_free_summary(&requests[1]);
}

#[tokio::test]
async fn remote_hstudio_compaction_checks_advertised_tokenizer_before_committing() {
    for verified in [true, false] {
        let router = Router::new().route(
            "/v1/chat/completions",
            post(|Json(request): Json<Value>| async move {
                assert!(is_summary(&request));
                summary_response("Continue TASK_REMOTE_CHECKPOINT.", "stop")
            }),
        );
        // The candidate looks small by bytes but is too large according to the
        // selected model's exact tokenizer. Only advertised hStudio features
        // may trigger this provider-specific request.
        let server = serve_with_continuation_count(router, 1322, 7000).await;
        let data = Temp::new();
        let manager = AgentManager::new(&data.0).unwrap();
        let session = start(&manager, "TASK_REMOTE_CHECKPOINT");
        manager
            .update(&session.id, |session| {
                session.context_summary = "Prior confirmed checkpoint".into();
            })
            .unwrap();
        let mut model = target(&server);
        model.endpoint = format!("{}/v1", server.endpoint);
        model.external_model_id = Some(Uuid::new_v4().to_string());
        if !verified {
            model.provider = Some(crate::model_api::ProviderIdentity {
                id: "openai-compatible".into(),
                protocol_version: 0,
                features: vec!["input-tokens".into()],
            });
        }
        let client = reqwest::Client::builder().no_proxy().build().unwrap();
        let (_tx, mut cancel) = watch::channel(false);
        let result = manager
            .compact_conversation(&session.id, &model, &client, None, "run", &mut cancel)
            .await;
        let saved = manager.get(&session.id).unwrap();
        if verified {
            let error = result.unwrap_err();
            assert!(
                error.contains("Automatic compaction did not free enough context"),
                "{error}"
            );
            assert_eq!(saved.context_summary, "Prior confirmed checkpoint");
            assert_eq!(saved.context_start, 0);
            assert_eq!(
                saved.messages.last().unwrap().compaction_status.as_deref(),
                Some("failed")
            );
        } else {
            assert!(
                result.is_ok(),
                "An unverified provider must use the ordinary estimate"
            );
            assert!(saved.context_summary.contains("h-studio-checkpoint-v1"));
            assert_eq!(
                saved.messages.last().unwrap().compaction_status.as_deref(),
                Some("completed")
            );
            assert!(saved.usage.current_context_estimated);
        }
    }
}

#[tokio::test]
async fn remote_hstudio_compaction_sizes_preserved_tasks_with_exact_tokens() {
    let task = "x".repeat(24_000);
    let router = Router::new().route(
        "/v1/chat/completions",
        post(|Json(request): Json<Value>| async move {
            assert!(is_summary(&request));
            let payload: Value =
                serde_json::from_str(request["messages"][1]["content"].as_str().unwrap()).unwrap();
            assert_eq!(
                payload["latestUserTask"]["content"].as_str().unwrap().len(),
                24_000
            );
            summary_response("Continue the original long task.", "stop")
        }),
    );
    let server = serve(router, 1322).await;
    let data = Temp::new();
    let manager = AgentManager::new(&data.0).unwrap();
    let session = start(&manager, &task);
    let mut model = target(&server);
    model.endpoint = format!("{}/v1", server.endpoint);
    model.external_model_id = Some(Uuid::new_v4().to_string());
    let client = reqwest::Client::builder().no_proxy().build().unwrap();
    let (_tx, mut cancel) = watch::channel(false);
    let saved = manager
        .compact_conversation(&session.id, &model, &client, None, "run", &mut cancel)
        .await
        .unwrap();
    let checkpoint: Value = serde_json::from_str(&saved.context_summary).unwrap();
    assert_eq!(checkpoint["latestUserTask"]["content"], task);
    assert_eq!(saved.usage.current_context_tokens, Some(1800));
    assert!(!saved.usage.current_context_estimated);
}

fn is_summary(request: &Value) -> bool {
    request["messages"][0]["content"]
        .as_str()
        .is_some_and(|content| content.starts_with(compaction::SUMMARY_SYSTEM_PROMPT))
}
fn is_continuation(request: &Value) -> bool {
    request["messages"].as_array().is_some_and(|messages| {
        messages.iter().any(|message| {
            message["content"]
                .as_str()
                .is_some_and(|content| content.contains("h-studio-checkpoint-v1"))
        })
    })
}
fn json_response(content: &str, finish: &str) -> axum::response::Response {
    Json(json!({
        "choices":[{"message":{"role":"assistant","content":content},"finish_reason":finish}],
        "usage":{"prompt_tokens":500,"completion_tokens":50}
    }))
    .into_response()
}
fn summary_response(objective: &str, finish: &str) -> axum::response::Response {
    json_response(
        &format!("## Objective and requirements\n{objective}\n\n## Decisions and progress\nOnly recorded results are confirmed.\n\n## Tool and execution state\nUnfinished tool calls were not executed.\n\n## Next actions\nContinue the original task from confirmed state."),
        finish,
    )
}
fn sse(events: Vec<Value>) -> axum::response::Response {
    let body = events
        .into_iter()
        .map(|event| format!("data: {event}\n\n"))
        .chain(std::iter::once("data: [DONE]\n\n".to_owned()))
        .collect::<String>();
    ([("content-type", "text/event-stream")], body).into_response()
}
fn long_reasoning() -> String {
    "Review constraints. ".repeat(900)
}
fn start(manager: &AgentManager, task: &str) -> AgentSession {
    let session = manager.create(String::new(), "test".into()).unwrap();
    manager
        .update(&session.id, |session| {
            session.messages.push(AgentMessage::start_turn(task.into()));
            session.status = "running".into();
        })
        .unwrap()
}
fn target(server: &Server) -> AgentTarget {
    AgentTarget::internal(server.endpoint.clone(), "test".into(), 8192)
}
fn assert_tools_free_summary(request: &Value) {
    assert!(is_summary(request));
    for field in ["tools", "tool_choice", "parallel_tool_calls"] {
        assert!(
            request.get(field).is_none(),
            "unexpected summary field {field}"
        );
    }
    assert_eq!(request["chat_template_kwargs"]["enable_thinking"], false);
}

#[tokio::test]
async fn midstream_compaction_resumes_same_task_without_executing_partial_tool_calls() {
    let captured = Arc::new(Mutex::new(Vec::<Value>::new()));
    let requests = captured.clone();
    let router = Router::new().route(
        "/v1/chat/completions",
        post(move |Json(request): Json<Value>| {
            let requests = requests.clone();
            async move {
                requests.lock().unwrap().push(request.clone());
                if is_summary(&request) {
                    summary_response("Preserve TASK_CONTINUE. Inspect unfinished operations, then finish.", "stop")
                } else if is_continuation(&request) {
                    json_response("Done", "stop")
                } else {
                    sse(vec![
                        json!({"choices":[{"delta":{"reasoning_content":long_reasoning(),"tool_calls":[{"index":0,"id":"never-write","function":{"name":"write_file","arguments":"{\"path\":\"must-not-exist.txt\",\"content\":\"unfinished"}}]}}]}),
                        json!({"choices":[{"delta":{"tool_calls":[{"index":0,"function":{"arguments":"\",\"expectedContent\":\"\"}"}}]},"finish_reason":"tool_calls"}]}),
                    ])
                }
            }
        }),
    );
    let server = serve(router, 1322).await;
    let data = Temp::new();
    let project = Temp::new();
    let manager = Arc::new(AgentManager::new(&data.0).unwrap());
    let session = start(
        &manager,
        "TASK_CONTINUE: finish the original task without another message",
    );
    manager
        .update(&session.id, |session| {
            session.project_directory = project.0.to_string_lossy().into_owned();
            session.config.permission_mode = AgentPermissionMode::FullAccess;
        })
        .unwrap();
    let (_tx, rx) = watch::channel(false);
    manager
        .run(None, &session.id, "run", target(&server), rx)
        .await
        .unwrap();

    let saved = manager.get(&session.id).unwrap();
    assert_eq!(
        saved
            .messages
            .iter()
            .filter(|message| message.role == "user")
            .count(),
        1
    );
    assert_eq!(saved.messages[0].content, session.messages[0].content);
    assert_eq!(saved.messages[1].reasoning, long_reasoning());
    assert_eq!(saved.messages[1].tool_calls[0].id, "never-write");
    assert!(saved.messages.iter().any(|message| message.role == "tool"
        && message
            .content
            .contains("Not executed: generation paused for automatic compaction")));
    assert!(!project.0.join("must-not-exist.txt").exists());
    assert_eq!(saved.messages.last().unwrap().content, "Done");
    assert!(saved.context_summary.contains("TASK_CONTINUE"));
    assert!(saved
        .messages
        .iter()
        .any(|message| message.compaction_status.as_deref() == Some("completed")));
    let requests = captured.lock().unwrap();
    assert_eq!(
        requests.len(),
        3,
        "generation, summary, automatic continuation"
    );
    assert_tools_free_summary(&requests[1]);
    let payload: Value =
        serde_json::from_str(requests[1]["messages"][1]["content"].as_str().unwrap()).unwrap();
    assert_eq!(payload["toolState"][0]["state"], "not_executed");
    assert!(payload["toolState"][0].get("input").is_none());
    assert!(is_continuation(&requests[2]));
    for message in requests[2]["messages"].as_array().unwrap() {
        assert_ne!(message["role"], "tool");
        assert!(message.get("tool_calls").is_none());
    }
}

#[tokio::test]
async fn oversized_input_is_summarized_before_the_task_continues() {
    let captured = Arc::new(Mutex::new(Vec::<Value>::new()));
    let requests = captured.clone();
    let router = Router::new().route(
        "/v1/chat/completions",
        post(move |Json(request): Json<Value>| {
            let requests = requests.clone();
            async move {
                requests.lock().unwrap().push(request.clone());
                if is_summary(&request) {
                    summary_response(
                        "The old work is complete; continue TASK_AFTER_HISTORY.",
                        "stop",
                    )
                } else {
                    assert!(is_continuation(&request));
                    json_response("Completed the current task", "stop")
                }
            }
        }),
    );
    let server = serve(router, 9000).await;
    let data = Temp::new();
    let manager = Arc::new(AgentManager::new(&data.0).unwrap());
    let session = start(&manager, "older task");
    let old_content = "confirmed old result ".repeat(700);
    manager
        .update(&session.id, |session| {
            session
                .messages
                .push(AgentMessage::text("assistant", old_content.clone()));
            session
                .messages
                .push(AgentMessage::start_turn("TASK_AFTER_HISTORY".into()));
        })
        .unwrap();
    let (_tx, rx) = watch::channel(false);
    manager
        .run(None, &session.id, "run", target(&server), rx)
        .await
        .unwrap();
    let saved = manager.get(&session.id).unwrap();
    assert_eq!(saved.messages[1].content, old_content);
    assert_eq!(saved.messages[2].content, "TASK_AFTER_HISTORY");
    assert_eq!(
        saved
            .messages
            .iter()
            .filter(|message| message.role == "user")
            .count(),
        2
    );
    assert_eq!(
        saved.messages.last().unwrap().content,
        "Completed the current task"
    );
    let requests = captured.lock().unwrap();
    assert_eq!(requests.len(), 2);
    assert_tools_free_summary(&requests[0]);
    assert!(is_continuation(&requests[1]));
}

#[tokio::test]
async fn http_and_stream_context_overflow_recovery_is_bounded() {
    for stream_error in [false, true] {
        let captured = Arc::new(Mutex::new(Vec::<Value>::new()));
        let requests = captured.clone();
        let router = Router::new().route(
            "/v1/chat/completions",
            post(move |Json(request): Json<Value>| {
                let requests = requests.clone();
                async move {
                    requests.lock().unwrap().push(request.clone());
                    if is_summary(&request) {
                        summary_response("Continue TASK_OVERFLOW with the known state.", "stop")
                    } else if stream_error {
                        sse(vec![json!({"error":{"code":"context_length_exceeded","message":"maximum context length"}})])
                    } else {
                        (axum::http::StatusCode::BAD_REQUEST, Json(json!({"error":{"code":"context_length_exceeded","message":"maximum context length"}}))).into_response()
                    }
                }
            }),
        );
        let server = serve(router, 1322).await;
        let data = Temp::new();
        let manager = Arc::new(AgentManager::new(&data.0).unwrap());
        let session = start(&manager, "TASK_OVERFLOW");
        let (_tx, rx) = watch::channel(false);
        let error = manager
            .run(None, &session.id, "run", target(&server), rx)
            .await
            .unwrap_err();
        assert!(error.contains("context_length_exceeded"), "{error}");
        let saved = manager.get(&session.id).unwrap();
        assert_eq!(saved.messages[0].content, "TASK_OVERFLOW");
        assert!(saved.context_summary.contains("TASK_OVERFLOW"));
        let requests = captured.lock().unwrap();
        assert_eq!(
            requests.len(),
            3,
            "one recovery, then return the repeated overflow"
        );
        assert_tools_free_summary(&requests[1]);
        assert!(is_continuation(&requests[2]));
    }
}

#[tokio::test]
async fn failed_truncated_and_cancelled_summaries_keep_prior_checkpoint_and_raw_transcript() {
    for failure in ["http", "length", "cancel", "event"] {
        let router = Router::new().route(
            "/v1/chat/completions",
            post(move |Json(request): Json<Value>| async move {
                if !is_summary(&request) {
                    return sse(vec![
                        json!({"choices":[{"delta":{"reasoning_content":long_reasoning()}}]}),
                    ]);
                }
                match failure {
                    "http" => (
                        axum::http::StatusCode::INTERNAL_SERVER_ERROR,
                        "summary failed",
                    )
                        .into_response(),
                    "length" => summary_response("An incomplete summary", "length"),
                    "event" => sse(vec![json!({"choices":[{"delta":{"content":"x".repeat(8_000_001)},"finish_reason":"stop"}]})]),
                    _ => {
                        let chunk = format!(
                            "data: {}\n\n",
                            json!({"choices":[{"delta":{"content":"An unfinished checkpoint"}}],"usage":{"prompt_tokens":500,"completion_tokens":3}})
                        );
                        let stream =
                            futures_util::stream::once(
                                async move { Ok::<_, std::io::Error>(chunk) },
                            )
                            .chain(futures_util::stream::pending());
                        axum::response::Response::builder()
                            .header("content-type", "text/event-stream")
                            .body(Body::from_stream(stream))
                            .unwrap()
                    }
                }
            }),
        );
        let server = serve(router, 1322).await;
        let data = Temp::new();
        let manager = Arc::new(AgentManager::new(&data.0).unwrap());
        let session = start(&manager, "TASK_KEEP_CHECKPOINT");
        manager
            .update(&session.id, |session| {
                session.context_summary = "Prior confirmed checkpoint".into()
            })
            .unwrap();
        let (tx, rx) = watch::channel(false);
        let worker = manager.clone();
        let id = session.id.clone();
        let model = target(&server);
        let run = tokio::spawn(async move { worker.run(None, &id, "run", model, rx).await });
        if failure == "cancel" {
            tokio::time::timeout(Duration::from_secs(3), async {
                loop {
                    let saved = manager.get(&session.id).unwrap();
                    if saved.messages.iter().any(|message| {
                        message.role == "compaction"
                            && message.content == "An unfinished checkpoint"
                    }) {
                        break;
                    }
                    tokio::time::sleep(Duration::from_millis(5)).await;
                }
            })
            .await
            .unwrap();
            tx.send(true).unwrap();
        }
        let error = run.await.unwrap().unwrap_err();
        if failure == "cancel" {
            assert_eq!(error, "Cancelled");
        } else if failure == "event" {
            assert!(error.contains("Provider stream") && error.contains("8 MB") && error.contains("limit"), "{error}");
        }
        let saved = manager.get(&session.id).unwrap();
        if failure == "cancel" {
            assert_eq!(saved.usage.requests, 2);
            assert_eq!(saved.usage.prompt_tokens, 500);
            assert_eq!(saved.usage.completion_tokens, 3);
            assert!(!saved.usage.last_request_completed);
            assert!(!saved.usage.last_usage_reported);
        }
        assert_eq!(saved.context_summary, "Prior confirmed checkpoint");
        assert_eq!(saved.context_start, 0);
        assert_eq!(saved.messages[0].content, "TASK_KEEP_CHECKPOINT");
        assert_eq!(saved.messages[1].reasoning, long_reasoning());
        let marker = saved
            .messages
            .iter()
            .find(|message| message.role == "compaction")
            .unwrap();
        assert_eq!(
            marker.compaction_status.as_deref(),
            Some(if failure == "cancel" {
                "cancelled"
            } else {
                "failed"
            })
        );
    }
}
