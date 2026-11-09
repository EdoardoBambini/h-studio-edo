use super::*;

#[test]
fn native_token_progress_and_output_budgets_require_verified_capabilities() {
    let data = std::env::temp_dir().join(format!("hstudio-output-policy-{}", Uuid::new_v4()));
    let manager = AgentManager::new(&data).unwrap();
    let chat = manager.create(String::new(), "test".into()).unwrap();
    let mut target = AgentTarget::internal("http://127.0.0.1:8082".into(), "test".into(), 105_728);
    target.external_model_id = Some("remote".into());
    let native = manager.inference_request(&chat, &target);
    assert_eq!(native["timings_per_token"], true);
    assert!(native["max_tokens"].as_u64().unwrap() > 8192);
    target.context_tokens = 0;
    assert!(manager.inference_request(&chat, &target).get("max_tokens").is_none());
    target.provider = None;
    let unknown = manager.inference_request(&chat, &target);
    assert_eq!(unknown["max_tokens"], 4096);
    assert!(unknown.get("timings_per_token").is_none());
    target.context_tokens = 105_728;
    assert_eq!(manager.inference_request(&chat, &target)["max_tokens"], 8192);
    target.provider = Some(crate::model_api::ProviderIdentity {
        id: "unverified".into(), protocol_version: 1, features: vec!["token-progress".into(), "model-load-status".into()],
    });
    let unverified = manager.inference_request(&chat, &target);
    assert!(unverified.get("timings_per_token").is_none());
    assert_eq!(unverified["max_tokens"], 8192);
    drop(manager);
    let _ = std::fs::remove_dir_all(data);
}
use axum::{
    body::Body,
    routing::{get, post},
    Json, Router,
};

struct Temp(PathBuf);
impl Temp {
    fn new() -> Self {
        let path = std::env::temp_dir().join(format!("hstudio-output-budget-{}", Uuid::new_v4()));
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
impl Drop for Server {
    fn drop(&mut self) {
        self.task.abort();
    }
}
async fn serve(router: Router, input: u64) -> Server {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let endpoint = format!("http://{}", listener.local_addr().unwrap());
    let router = router.route(
        "/v1/chat/completions/input_tokens",
        post(move || async move { Json(json!({"input_tokens":input})) }),
    );
    let task = tokio::spawn(async move {
        axum::serve(listener, router).await.unwrap();
    });
    Server { endpoint, task }
}
fn sse(events: Vec<Value>) -> axum::response::Response {
    let mut body = events
        .into_iter()
        .map(|value| format!("data: {value}\n\n"))
        .collect::<String>();
    body.push_str("data: [DONE]\n\n");
    axum::response::Response::builder()
        .header("content-type", "text/event-stream")
        .body(Body::from(body))
        .unwrap()
}
fn answer(content: &str) -> axum::response::Response {
    sse(vec![
        json!({"choices":[{"delta":{"content":content},"finish_reason":"stop"}]}),
    ])
}
fn is_summary(request: &Value) -> bool {
    request["messages"][0]["content"]
        .as_str()
        .is_some_and(|content| content.starts_with(compaction::SUMMARY_SYSTEM_PROMPT))
}
fn start(manager: &AgentManager) -> AgentSession {
    let session = manager.create(String::new(), "test".into()).unwrap();
    manager
        .update(&session.id, |session| {
            session.config.skills = false;
            session.config.integrations = false;
            session.messages.push(AgentMessage::text(
                "user",
                "Complete the current task.".into(),
            ));
        })
        .unwrap()
}

#[test]
fn output_continuation_preserves_only_current_turn_reasoning_once_and_keeps_the_real_user_boundary()
{
    let directory = Temp::new();
    let manager = AgentManager::new(&directory.0).unwrap();
    let session = manager.create(String::new(), "test".into()).unwrap();
    let partial = |text: &str| {
        let mut message = AgentMessage::text("assistant", String::new());
        message.reasoning = text.into();
        message.generation_finish_reason = Some("length".into());
        message
    };
    manager
        .update(&session.id, |session| {
            session.messages.push(AgentMessage::text(
                "user",
                "An older completed task.".into(),
            ));
            session
                .messages
                .push(partial("OLDER_REASONING_MUST_NOT_RETURN"));
            session.messages.push(AgentMessage::text(
                "user",
                "CURRENT_TASK_MUST_REMAIN_THE_USER_TURN".into(),
            ));
            session.messages.push(partial("CURRENT_REASONING_FIRST"));
            session.messages.push(partial("CURRENT_REASONING_SECOND"));
        })
        .unwrap();
    let saved = manager.get(&session.id).unwrap();
    let request = manager.inference_request(
        &saved,
        &AgentTarget::internal(String::new(), "test".into(), 105_728),
    );
    let serialized = request.to_string();
    assert!(!serialized.contains("OLDER_REASONING_MUST_NOT_RETURN"));
    assert_eq!(serialized.matches("CURRENT_REASONING_FIRST").count(), 1);
    assert_eq!(serialized.matches("CURRENT_REASONING_SECOND").count(), 1);
    assert_eq!(
        serialized
            .matches("CURRENT_TASK_MUST_REMAIN_THE_USER_TURN")
            .count(),
        1
    );
    assert!(
        !serialized.contains("reasoning_content"),
        "the template-safe reference must not duplicate hidden reasoning"
    );
    assert!(!serialized.contains("generationFinishReason"));
    assert!(
        request["messages"].as_array().unwrap().last().unwrap()["content"]
            .as_str()
            .unwrap()
            .contains(OUTPUT_LIMIT_CONTINUATION)
    );
    assert_eq!(
        saved
            .messages
            .iter()
            .filter(|message| message.role == "user")
            .count(),
        2
    );

    for finish in ["stop", "tool_calls"] {
        let mut normal = AgentMessage::text("assistant", "A completed step.".into());
        normal.generation_finish_reason = Some(finish.into());
        let mut next = saved.clone();
        next.messages.push(normal);
        let wire = manager.request_messages(&next);
        assert!(
            !serde_json::to_string(&wire)
                .unwrap()
                .contains(OUTPUT_LIMIT_CONTINUATION),
            "an earlier length must not reactivate continuation after {finish}"
        );
    }
    let mut next = saved.clone();
    next.messages
        .push(AgentMessage::text("user", "A new real user turn.".into()));
    let serialized = serde_json::to_string(&manager.request_messages(&next)).unwrap();
    assert!(!serialized.contains(OUTPUT_LIMIT_CONTINUATION));
    assert!(!serialized.contains("CURRENT_REASONING_FIRST"));
    assert!(!serialized.contains("CURRENT_REASONING_SECOND"));

    let mut after_checkpoint = saved;
    after_checkpoint.context_start = after_checkpoint.messages.len();
    assert!(
        !serde_json::to_string(&manager.request_messages(&after_checkpoint))
            .unwrap()
            .contains(OUTPUT_LIMIT_CONTINUATION)
    );
}

#[tokio::test]
async fn exact_prompt_progress_prevents_a_false_stream_compaction_without_fabricating_billing() {
    let requests = Arc::new(AtomicUsize::new(0));
    let count = requests.clone();
    let router = Router::new().route("/v1/chat/completions", post(move |Json(request): Json<Value>| {
        let count = count.clone();
        async move {
            assert_eq!(count.fetch_add(1, Ordering::SeqCst), 0, "accurate prompt telemetry must avoid a summary request");
            assert!(!is_summary(&request));
            sse(vec![
                json!({"choices":[],"prompt_progress":{"total":100,"cache":50,"processed":100}}),
                json!({"choices":[{"delta":{"content":"x".repeat(600)}}],"timings":{"predicted_n":2_300}}),
                json!({"choices":[{"delta":{"content":" Complete."},"finish_reason":"stop"}]}),
            ])
        }
    }));
    // The pre-request count plus 2300 output tokens would exceed the allocated
    // context. The runtime's prompt telemetry supplies the true 100.
    let server = serve(router, 5_900).await;
    let directory = Temp::new();
    let manager = Arc::new(AgentManager::new(&directory.0).unwrap());
    let session = start(&manager);
    let (_tx, cancel) = watch::channel(false);
    manager
        .run(
            None,
            &session.id,
            "exact-small",
            AgentTarget::internal(server.endpoint.clone(), "test".into(), 8_192),
            cancel,
        )
        .await
        .unwrap();
    let saved = manager.get(&session.id).unwrap();
    assert_eq!(requests.load(Ordering::SeqCst), 1);
    assert!(saved.context_summary.is_empty());
    assert!(!saved
        .messages
        .iter()
        .any(|message| message.role == "compaction"));
    assert!(saved
        .messages
        .last()
        .unwrap()
        .content
        .ends_with(" Complete."));
    assert_eq!(saved.usage.prompt_tokens, 0);
    assert_eq!(saved.usage.completion_tokens, 0);
    assert_eq!(saved.usage.reported_requests, 0);
    assert_eq!(saved.usage.unreported_requests, 1);
    assert_eq!(saved.usage.requests, 1);
    assert_eq!(saved.usage.current_context_tokens, Some(2_404));
    assert!(!saved.usage.last_usage_reported);
}

#[tokio::test]
async fn exact_prompt_progress_can_trigger_stream_compaction_without_becoming_reported_usage() {
    let requests = Arc::new(AtomicUsize::new(0));
    let count = requests.clone();
    let router = Router::new().route("/v1/chat/completions", post(move |Json(request): Json<Value>| {
        let count = count.clone();
        async move {
            let attempt = count.fetch_add(1, Ordering::SeqCst);
            match attempt {
                0 => sse(vec![
                    json!({"choices":[],"prompt_progress":{"total":6_000,"cache":5_000,"processed":6_000}}),
                    json!({"choices":[{"delta":{"reasoning_content":"x".repeat(60)}}],"timings":{"predicted_n":2_192}}),
                    json!({"choices":[{"delta":{"content":"SHOULD_NOT_BE_CONSUMED"},"finish_reason":"stop"}]}),
                ]),
                1 => {
                    assert!(is_summary(&request));
                    answer("## Objective and requirements\nComplete the current task.\n## Decisions and progress\nA partial generation was saved.\n## Tool and execution state\nNo operation was executed.\n## Next actions\nFinish the response.")
                }
                2 => {
                    assert!(!is_summary(&request));
                    answer("Recovered after freeing context.")
                }
                _ => panic!("unexpected extra generation"),
            }
        }
    }));
    let server = serve(router, 500).await;
    let directory = Temp::new();
    let manager = Arc::new(AgentManager::new(&directory.0).unwrap());
    let session = start(&manager);
    let (_tx, cancel) = watch::channel(false);
    manager
        .run(
            None,
            &session.id,
            "exact-large",
            AgentTarget::internal(server.endpoint.clone(), "test".into(), 8_192),
            cancel,
        )
        .await
        .unwrap();
    let saved = manager.get(&session.id).unwrap();
    assert_eq!(requests.load(Ordering::SeqCst), 3);
    let marker = saved
        .messages
        .iter()
        .find(|message| message.role == "compaction")
        .unwrap();
    let trigger = marker.compaction_trigger.as_ref().unwrap();
    assert_eq!(trigger.reason, "output_threshold");
    assert_eq!(trigger.input_tokens, 6_000);
    assert_eq!(trigger.output_tokens, 2_192);
    assert_eq!(trigger.context_tokens, 8_192);
    assert_eq!(trigger.threshold_tokens, 8_192);
    assert!(!trigger.estimated, "native prompt and generation telemetry are exact");
    assert_eq!(
        saved.messages.last().unwrap().content,
        "Recovered after freeing context."
    );
    assert!(!saved
        .messages
        .iter()
        .any(|message| message.content.contains("SHOULD_NOT_BE_CONSUMED")));
    assert_eq!(saved.usage.prompt_tokens, 0);
    assert_eq!(saved.usage.completion_tokens, 0);
    assert_eq!(saved.usage.reported_requests, 0);
    assert_eq!(saved.usage.unreported_requests, 3);
    assert_eq!(saved.usage.requests, 3);
    assert!(!saved.usage.last_usage_reported);
}

#[tokio::test]
async fn a_successful_generation_without_allocation_metadata_fails_safely_on_the_real_user_turn() {
    let loaded = Arc::new(AtomicBool::new(false));
    let catalog = loaded.clone();
    let generation = loaded.clone();
    let requests = Arc::new(AtomicUsize::new(0));
    let count = requests.clone();
    let project = Temp::new();
    let forbidden_path = project.0.join("must-not-be-created.txt");
    let tool_path = forbidden_path.to_string_lossy().into_owned();
    let router = Router::new()
        .route("/v1/models", get(move || {
            let state = if catalog.load(Ordering::Acquire) { "loaded" } else { "unloaded" };
            async move { Json(json!({"data":[{"id":"test","h_studio":{"schema_version":1,
                "runtime":{"state":state},"model":{"contextTokens":0}}}]})) }
        }))
        .route("/v1/chat/completions", post(move |Json(request): Json<Value>| {
            let count = count.clone();
            let generation = generation.clone();
            let tool_path = tool_path.clone();
            async move {
                assert!(request.get("max_tokens").is_none());
                assert_eq!(count.fetch_add(1, Ordering::SeqCst), 0);
                generation.store(true, Ordering::Release);
                sse(vec![json!({"choices":[{"delta":{"tool_calls":[{"index":0,"id":"never-run","type":"function",
                    "function":{"name":"write_file","arguments":json!({"path":tool_path,"content":"forbidden"}).to_string()}}]},"finish_reason":"tool_calls"}],
                    "usage":{"prompt_tokens":100,"completion_tokens":20}})])
            }
        }));
    let server = serve(router, 100).await;
    let directory = Temp::new();
    let manager = Arc::new(AgentManager::new(&directory.0).unwrap());
    let session = manager.create(String::new(), "test".into()).unwrap();
    manager
        .update(&session.id, |session| {
            session.project_directory = project.0.to_string_lossy().into_owned();
            session.config.permission_mode = AgentPermissionMode::FullAccess;
            session.config.skills = false;
            session.config.integrations = false;
        })
        .unwrap();
    manager
        .send(
            None,
            session.id.clone(),
            "REAL_USER_REQUEST".into(),
            AgentTarget::internal(server.endpoint.clone(), "test".into(), 0),
        )
        .unwrap();
    let saved = tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            let saved = manager.get(&session.id).unwrap();
            if saved.status != "running" {
                break saved;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
    assert_eq!(saved.status, "error");
    assert!(saved
        .last_error
        .as_ref()
        .unwrap()
        .contains("allocated context could not be read"));
    let user = saved
        .messages
        .iter()
        .find(|message| message.role == "user")
        .unwrap();
    assert_eq!(user.content, "REAL_USER_REQUEST");
    assert_eq!(user.turn_status.as_deref(), Some("error"));
    assert!(user
        .turn_error
        .as_ref()
        .unwrap()
        .contains("allocated context could not be read"));
    assert_eq!(requests.load(Ordering::SeqCst), 1);
    assert_eq!(saved.usage.requests, 1);
    assert_eq!(saved.usage.reported_requests, 0);
    assert_eq!(saved.usage.unreported_requests, 1);
    assert_eq!(saved.usage.prompt_tokens, 0);
    assert_eq!(saved.usage.completion_tokens, 0);
    assert!(saved
        .messages
        .iter()
        .all(|message| message.tool_calls.is_empty() && message.role != "tool"));
    assert!(!forbidden_path.exists());
}
