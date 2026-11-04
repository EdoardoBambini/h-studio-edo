//! Bounded MCP client transport. The SDK owns protocol negotiation, lifecycle,
//! cancellation and JSON-RPC correlation; this layer owns OS/network boundaries.
use futures_util::{stream::BoxStream, StreamExt};
use process_wrap::tokio::{CommandWrap, KillOnDrop};
use reqwest_mcp::{
    header::{HeaderName, HeaderValue},
    Method, StatusCode,
};
use rmcp::{
    model::{
        CallToolRequestParams, ClientCapabilities, ClientConfig, ClientJsonRpcMessage,
        Implementation, PaginatedRequestParams, ServerJsonRpcMessage,
    },
    service::{RoleClient, RunningService, RxJsonRpcMessage, TxJsonRpcMessage},
    transport::{
        streamable_http_client::{
            AuthRequiredError, StreamableHttpClient, StreamableHttpClientTransportConfig,
            StreamableHttpError, StreamableHttpPostResponse,
        },
        StreamableHttpClientTransport, TokioChildProcess, Transport,
    },
    ServiceExt,
};
use serde_json::Value;
use std::{
    collections::{BTreeMap, HashMap, HashSet},
    path::PathBuf,
    process::Stdio,
    sync::Arc,
    time::Duration,
};
use tokio::sync::watch;
use url::Url;

const MAX_MESSAGE_BYTES: usize = 4 * 1024 * 1024;
const MAX_TOOL_COUNT: usize = 512;
const MAX_TOOL_PAGES: usize = 32;
const START_TIMEOUT: Duration = Duration::from_secs(30);
const CALL_TIMEOUT: Duration = Duration::from_secs(120);

pub(crate) fn ensure_tls_provider() {
    // reqwest 0.13's no-provider mode requires explicit initialization. Reuse
    // the ring backend already used by the app rather than adding AWS-LC.
    let _ = rustls::crypto::ring::default_provider().install_default();
}

pub(crate) struct TransportConfig {
    pub transport: String,
    pub command: String,
    pub args: Vec<String>,
    pub env: BTreeMap<String, String>,
    pub cwd: Option<PathBuf>,
    pub url: String,
    pub headers: BTreeMap<String, String>,
}

pub(crate) struct Client {
    service: RunningService<RoleClient, ClientConfig>,
}

pub(crate) async fn connect(
    config: &TransportConfig,
    cancel: &mut watch::Receiver<bool>,
) -> Result<Client, String> {
    if *cancel.borrow() {
        return Err("Integration operation cancelled".into());
    }
    let info = ClientConfig::new(
        ClientCapabilities::default(),
        Implementation::new("hStudio", env!("CARGO_PKG_VERSION")),
    );
    let service = match config.transport.as_str() {
        "stdio" => {
            if config.command.trim().is_empty() {
                return Err("Enter the integration's executable".into());
            }
            let mut command = tokio::process::Command::new(&config.command);
            command.env_clear();
            for key in [
                "HOME",
                "USERPROFILE",
                "APPDATA",
                "LOCALAPPDATA",
                "XDG_CONFIG_HOME",
                "XDG_DATA_HOME",
                "XDG_CACHE_HOME",
                "XDG_STATE_HOME",
                "XDG_RUNTIME_DIR",
                "PATH",
                "SystemRoot",
                "WINDIR",
                "COMSPEC",
                "TEMP",
                "TMP",
                "TMPDIR",
                "LANG",
                "LC_ALL",
                "USER",
                "LOGNAME",
                "SHELL",
                "DISPLAY",
                "WAYLAND_DISPLAY",
                "DBUS_SESSION_BUS_ADDRESS",
            ] {
                if let Some(value) = std::env::var_os(key) {
                    command.env(key, value);
                }
            }
            command.args(&config.args).envs(&config.env);
            if let Some(cwd) = &config.cwd {
                command.current_dir(cwd);
            }
            let mut wrapped = CommandWrap::from(command);
            wrapped.wrap(KillOnDrop);
            #[cfg(unix)]
            wrapped.wrap(process_wrap::tokio::ProcessGroup::leader());
            #[cfg(windows)]
            {
                wrapped.wrap(process_wrap::tokio::JobObject);
                wrapped.wrap(process_wrap::tokio::CreationFlags(
                    windows::Win32::System::Threading::CREATE_NO_WINDOW,
                ));
            }
            // Server stderr can contain credentials and is never application log data.
            let (transport, _) = TokioChildProcess::builder(wrapped)
                .stderr(Stdio::null())
                .spawn()
                .map_err(|_| {
                    "Cannot start the integration. Check its executable and prerequisites."
                        .to_string()
                })?;
            let transport = OwnedStdio {
                #[cfg(unix)]
                group: transport.id(),
                inner: transport,
            };
            bounded(info.serve(transport), cancel, START_TIMEOUT)
                .await?
                .map_err(|error| safe_error(&error.to_string()))?
        }
        "http" | "streamableHttp" => {
            validate_url(&config.url)?;
            ensure_tls_provider();
            let mut headers = HashMap::new();
            for (name, value) in &config.headers {
                let name = HeaderName::from_bytes(name.as_bytes())
                    .map_err(|_| "Invalid integration header name")?;
                if [
                    "host",
                    "content-length",
                    "content-type",
                    "accept",
                    "connection",
                    "transfer-encoding",
                    "mcp-session-id",
                    "mcp-protocol-version",
                ]
                .contains(&name.as_str())
                {
                    return Err("Integration headers cannot override transport headers".into());
                }
                let mut value =
                    HeaderValue::from_str(value).map_err(|_| "Invalid integration header value")?;
                value.set_sensitive(true);
                headers.insert(name, value);
            }
            let http = reqwest_mcp::Client::builder()
                .redirect(reqwest_mcp::redirect::Policy::none())
                .connect_timeout(Duration::from_secs(10))
                .read_timeout(Duration::from_secs(125))
                .no_proxy()
                .build()
                .map_err(|_| "Cannot initialize the integration's HTTPS client")?;
            let mut options = StreamableHttpClientTransportConfig::with_uri(config.url.clone());
            options.custom_headers = headers;
            options.max_sse_event_size = MAX_MESSAGE_BYTES;
            options.channel_buffer_capacity = 8;
            options.max_concurrent_requests = 1;
            // Never replay a possibly completed action after an expired session.
            options.reinit_on_expired_session = false;
            let transport = StreamableHttpClientTransport::with_client(BoundedHttp(http), options);
            bounded(info.serve(transport), cancel, START_TIMEOUT)
                .await?
                .map_err(|error| safe_error(&error.to_string()))?
        }
        _ => return Err("Choose a supported MCP transport".into()),
    };
    Ok(Client { service })
}

// The SDK owns/reaps the process. Retain group ownership as well: a well-behaved
// server may exit on stdin EOF while leaving a spawned engine behind.
struct OwnedStdio {
    inner: TokioChildProcess,
    #[cfg(unix)]
    group: Option<u32>,
}
impl OwnedStdio {
    fn terminate_group(&mut self) {
        #[cfg(unix)]
        if let Some(group) = self.group.take().filter(|id| *id > 1) {
            // Only the fresh process group created for this transport is targeted.
            unsafe {
                libc::kill(-(group as i32), libc::SIGKILL);
            }
        }
    }
}
impl Drop for OwnedStdio {
    fn drop(&mut self) {
        self.terminate_group();
    }
}
impl Transport<RoleClient> for OwnedStdio {
    type Error = std::io::Error;
    fn send(
        &mut self,
        item: TxJsonRpcMessage<RoleClient>,
    ) -> impl std::future::Future<Output = Result<(), Self::Error>> + Send + 'static {
        self.inner.send(item)
    }
    fn receive(
        &mut self,
    ) -> impl std::future::Future<Output = Option<RxJsonRpcMessage<RoleClient>>> + Send {
        self.inner.receive()
    }
    async fn close(&mut self) -> Result<(), Self::Error> {
        self.terminate_group();
        self.inner.close().await
    }
}

impl Client {
    pub(crate) async fn ping(&mut self, cancel: &mut watch::Receiver<bool>) -> Result<(), String> {
        let request = serde_json::from_value(serde_json::json!({"method":"ping"}))
            .map_err(|_| "Cannot create an MCP health request")?;
        match bounded(self.service.send_request(request), cancel, Duration::from_secs(5)).await? {
            Ok(_) => Ok(()),
            // Older servers can omit ping. A valid method-not-found response
            // still proves that this authenticated connection is reachable.
            Err(rmcp::service::ServiceError::McpError(error)) if error.code == rmcp::model::ErrorCode::METHOD_NOT_FOUND => Ok(()),
            Err(error) => Err(safe_error(&error.to_string())),
        }
    }
    pub(crate) fn server_name(&self) -> Option<String> {
        self.service.peer_info().and_then(|info| {
            info.server_info
                .as_ref()
                .map(|server| server.name.chars().take(160).collect())
        })
    }
    pub(crate) async fn tools(
        &mut self,
        cancel: &mut watch::Receiver<bool>,
    ) -> Result<Vec<Value>, String> {
        let mut tools = Vec::new();
        let mut cursor = None;
        let mut cursors = HashSet::new();
        let mut bytes = 0;
        for _ in 0..MAX_TOOL_PAGES {
            let params = cursor
                .take()
                .map(|cursor| PaginatedRequestParams::default().with_cursor(Some(cursor)));
            let page = bounded(self.service.list_tools(params), cancel, START_TIMEOUT)
                .await?
                .map_err(|error| safe_error(&error.to_string()))?;
            for tool in page.tools {
                let value =
                    serde_json::to_value(tool).map_err(|_| "Invalid integration tool metadata")?;
                bytes += serde_json::to_vec(&value)
                    .map_err(|_| "Invalid integration tool metadata")?
                    .len();
                if bytes > MAX_MESSAGE_BYTES || tools.len() >= MAX_TOOL_COUNT {
                    return Err(
                        "The integration exposes too many or oversized tool definitions".into(),
                    );
                }
                tools.push(value);
            }
            match page.next_cursor {
                None => return Ok(tools),
                Some(next) if next.len() <= 4096 && cursors.insert(next.clone()) => {
                    cursor = Some(next)
                }
                _ => return Err("The integration returned invalid tool pagination".into()),
            }
        }
        Err("The integration exceeded the tool pagination limit".into())
    }
    pub(crate) async fn call(
        &mut self,
        name: &str,
        arguments: Value,
        cancel: &mut watch::Receiver<bool>,
    ) -> Result<Value, String> {
        if name.is_empty() || name.len() > 256 {
            return Err("Invalid integration tool name".into());
        }
        let arguments = arguments
            .as_object()
            .cloned()
            .ok_or("Integration tool arguments must be an object")?;
        if serde_json::to_vec(&arguments)
            .map_err(|_| "Invalid integration arguments")?
            .len()
            > MAX_MESSAGE_BYTES
        {
            return Err("Integration tool arguments exceed the size limit".into());
        }
        let result = bounded(
            self.service
                .call_tool(CallToolRequestParams::new(name.to_owned()).with_arguments(arguments)),
            cancel,
            CALL_TIMEOUT,
        )
        .await?
        .map_err(|error| safe_error(&error.to_string()))?;
        let value = serde_json::to_value(result).map_err(|_| "Invalid integration tool result")?;
        if serde_json::to_vec(&value)
            .map_err(|_| "Invalid integration result")?
            .len()
            > MAX_MESSAGE_BYTES
        {
            return Err("Integration result exceeds the size limit".into());
        }
        Ok(value)
    }
}

async fn bounded<T>(
    future: impl std::future::Future<Output = T>,
    cancel: &mut watch::Receiver<bool>,
    timeout: Duration,
) -> Result<T, String> {
    if *cancel.borrow() {
        return Err("Integration operation cancelled".into());
    }
    tokio::select! {
        result = tokio::time::timeout(timeout, future) => result.map_err(|_| "The integration timed out. Its last action may have completed; check before retrying.".into()),
        _ = async { loop { if cancel.changed().await.is_err() || *cancel.borrow() { break; } } } => Err("Integration operation cancelled. Its last action may have completed.".into()),
    }
}

fn safe_error(value: &str) -> String {
    let lower = value.to_ascii_lowercase();
    if lower.contains("auth required")
        || lower.contains("authorization required")
        || lower.contains("401")
        || lower.contains("insufficient scope")
    {
        "Authentication required. Connect this integration in Extensions.".into()
    } else {
        // Remote bodies, headers and process paths do not belong in diagnostics.
        "The MCP connection failed. Check the integration's address, setup and permissions.".into()
    }
}

fn validate_url(value: &str) -> Result<(), String> {
    let url = Url::parse(value).map_err(|_| "Enter a complete integration URL")?;
    if !url.username().is_empty()
        || url.password().is_some()
        || url.fragment().is_some()
        || url.port() == Some(0)
    {
        return Err("Use an integration URL without credentials or fragments".into());
    }
    if url.query_pairs().any(|(key, _)| {
        [
            "token",
            "api_key",
            "apikey",
            "key",
            "secret",
            "password",
            "authorization",
            "access_token",
        ]
        .contains(&key.to_lowercase().as_str())
    }) {
        return Err("Keep credentials in the secret fields, not the URL".into());
    }
    let loopback = match url.host() {
        Some(url::Host::Ipv4(ip)) => ip.is_loopback(),
        Some(url::Host::Ipv6(ip)) => ip.is_loopback(),
        Some(url::Host::Domain(name)) => name.eq_ignore_ascii_case("localhost"),
        _ => false,
    };
    if url.scheme() != "https" && !(url.scheme() == "http" && loopback) {
        return Err(
            "Use HTTPS for remote integrations. HTTP is available only on localhost.".into(),
        );
    }
    Ok(())
}

/// The SDK's protocol transport is reused, but raw JSON/SSE response bytes are
/// capped before deserialization, including servers which omit Content-Length.
#[derive(Clone)]
struct BoundedHttp(reqwest_mcp::Client);
type HttpError = StreamableHttpError<std::io::Error>;
fn io_error() -> HttpError {
    HttpError::Io(std::io::Error::other("MCP HTTP request failed"))
}
impl BoundedHttp {
    async fn send(
        &self,
        method: Method,
        uri: Arc<str>,
        session: Option<Arc<str>>,
        auth: Option<String>,
        headers: HashMap<HeaderName, HeaderValue>,
        body: Option<&ClientJsonRpcMessage>,
    ) -> Result<reqwest_mcp::Response, HttpError> {
        let mut request = self
            .0
            .request(method, uri.as_ref())
            .header("accept", "application/json, text/event-stream")
            .headers(headers.into_iter().collect());
        if let Some(session) = session {
            request = request.header("mcp-session-id", session.as_ref());
        }
        if let Some(auth) = auth {
            request = request.bearer_auth(auth);
        }
        if let Some(body) = body {
            request = request.json(body);
        }
        let response = request.send().await.map_err(|_| io_error())?;
        if response.status() == StatusCode::UNAUTHORIZED
            || response.status() == StatusCode::FORBIDDEN
        {
            return Err(HttpError::AuthRequired(AuthRequiredError::new(
                String::new(),
            )));
        }
        if response.status().is_redirection() {
            return Err(HttpError::UnexpectedServerResponse(
                "MCP redirects are not followed".into(),
            ));
        }
        if response
            .content_length()
            .is_some_and(|size| size > MAX_MESSAGE_BYTES as u64)
        {
            return Err(HttpError::UnexpectedServerResponse(
                "MCP response exceeds its size limit".into(),
            ));
        }
        Ok(response)
    }
    async fn bytes(response: reqwest_mcp::Response) -> Result<Vec<u8>, HttpError> {
        let mut bytes = Vec::new();
        let mut stream = response.bytes_stream();
        while let Some(chunk) = stream.next().await {
            let chunk = chunk.map_err(|_| io_error())?;
            if bytes.len() + chunk.len() > MAX_MESSAGE_BYTES {
                return Err(HttpError::UnexpectedServerResponse(
                    "MCP response exceeds its size limit".into(),
                ));
            }
            bytes.extend_from_slice(&chunk);
        }
        Ok(bytes)
    }
    fn sse(
        response: reqwest_mcp::Response,
    ) -> BoxStream<'static, Result<sse_stream::Sse, sse_stream::Error>> {
        let bytes = futures_util::stream::unfold(
            (response.bytes_stream(), 0usize, false),
            |(mut stream, count, done)| async move {
                if done {
                    return None;
                }
                let chunk = stream.next().await?;
                match chunk {
                    Ok(chunk) if count + chunk.len() <= MAX_MESSAGE_BYTES => {
                        let next = count + chunk.len();
                        Some((Ok(chunk), (stream, next, false)))
                    }
                    _ => Some((
                        Err(std::io::Error::other(
                            "MCP stream failed or exceeded its size limit",
                        )),
                        (stream, count, true),
                    )),
                }
            },
        );
        sse_stream::SseStream::from_bytes_stream(bytes).boxed()
    }
}
impl StreamableHttpClient for BoundedHttp {
    type Error = std::io::Error;
    async fn post_message(
        &self,
        uri: Arc<str>,
        message: ClientJsonRpcMessage,
        session_id: Option<Arc<str>>,
        auth_header: Option<String>,
        custom_headers: HashMap<HeaderName, HeaderValue>,
    ) -> Result<StreamableHttpPostResponse, HttpError> {
        let response = self
            .send(
                Method::POST,
                uri,
                session_id.clone(),
                auth_header,
                custom_headers,
                Some(&message),
            )
            .await?;
        let status = response.status();
        if status == StatusCode::NOT_FOUND && session_id.is_some() {
            return Err(HttpError::SessionExpired);
        }
        if !status.is_success() {
            // Stateless discovery intentionally falls back for legacy servers.
            let request = serde_json::to_value(&message)?;
            if status.is_client_error()
                && session_id.is_none()
                && request["method"] == "server/discover"
            {
                let error = serde_json::json!({"jsonrpc":"2.0","id":request["id"],"error":{"code":-32601,"message":"Discovery is not supported"}});
                return Ok(StreamableHttpPostResponse::Json(
                    serde_json::from_value(error)?,
                    None,
                ));
            }
            return Err(HttpError::UnexpectedServerResponse(
                format!("MCP HTTP status {}", status.as_u16()).into(),
            ));
        }
        if status == StatusCode::ACCEPTED || status == StatusCode::NO_CONTENT {
            return Ok(StreamableHttpPostResponse::Accepted);
        }
        let session = response
            .headers()
            .get("mcp-session-id")
            .and_then(|v| v.to_str().ok())
            .filter(|s| s.len() <= 1024 && s.bytes().all(|b| (0x21..=0x7e).contains(&b)))
            .map(str::to_owned);
        let content_type = response
            .headers()
            .get("content-type")
            .and_then(|v| v.to_str().ok())
            .unwrap_or("");
        if content_type.starts_with("text/event-stream") {
            return Ok(StreamableHttpPostResponse::Sse(
                Self::sse(response),
                session,
            ));
        }
        if !content_type.starts_with("application/json") {
            return Err(HttpError::UnexpectedContentType(None));
        }
        let bytes = Self::bytes(response).await?;
        if bytes.is_empty() {
            return Ok(StreamableHttpPostResponse::Accepted);
        }
        let parsed: ServerJsonRpcMessage = serde_json::from_slice(&bytes)?;
        Ok(StreamableHttpPostResponse::Json(parsed, session))
    }
    async fn delete_session(
        &self,
        uri: Arc<str>,
        session_id: Arc<str>,
        auth_header: Option<String>,
        custom_headers: HashMap<HeaderName, HeaderValue>,
    ) -> Result<(), HttpError> {
        let response = self
            .send(
                Method::DELETE,
                uri,
                Some(session_id),
                auth_header,
                custom_headers,
                None,
            )
            .await?;
        if response.status() == StatusCode::METHOD_NOT_ALLOWED {
            return Err(HttpError::ServerDoesNotSupportDeleteSession);
        }
        if !response.status().is_success() && response.status() != StatusCode::NOT_FOUND {
            return Err(io_error());
        }
        Ok(())
    }
    async fn get_stream(
        &self,
        uri: Arc<str>,
        session_id: Option<Arc<str>>,
        last_event_id: Option<String>,
        auth_header: Option<String>,
        mut custom_headers: HashMap<HeaderName, HeaderValue>,
    ) -> Result<BoxStream<'static, Result<sse_stream::Sse, sse_stream::Error>>, HttpError> {
        if let Some(id) = last_event_id {
            let value = HeaderValue::from_str(&id).map_err(|_| io_error())?;
            custom_headers.insert(HeaderName::from_static("last-event-id"), value);
        }
        let response = self
            .send(
                Method::GET,
                uri,
                session_id.clone(),
                auth_header,
                custom_headers,
                None,
            )
            .await?;
        if response.status() == StatusCode::METHOD_NOT_ALLOWED {
            return Err(HttpError::ServerDoesNotSupportSse);
        }
        if response.status() == StatusCode::NOT_FOUND && session_id.is_some() {
            return Err(HttpError::SessionExpired);
        }
        if !response.status().is_success() {
            return Err(io_error());
        }
        if !response
            .headers()
            .get("content-type")
            .and_then(|v| v.to_str().ok())
            .is_some_and(|v| v.starts_with("text/event-stream"))
        {
            return Err(HttpError::UnexpectedContentType(None));
        }
        Ok(Self::sse(response))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn urls_do_not_accept_public_plaintext_or_embedded_credentials() {
        for url in [
            "http://example.com/mcp",
            "http://192.168.1.2/mcp",
            "https://user:secret@example.com/mcp",
            "https://example.com/mcp?token=secret",
            "file:///tmp/mcp",
        ] {
            assert!(validate_url(url).is_err(), "{url}");
        }
        for url in [
            "https://example.com/mcp",
            "https://example.com/mcp?workspace=example",
            "http://127.0.0.1:8080/mcp",
            "http://[::1]:8080/mcp",
            "http://localhost:8080/mcp",
        ] {
            assert!(validate_url(url).is_ok());
        }
    }

    #[cfg(unix)]
    fn stdio_fixture() -> TransportConfig {
        let script = r#"import sys,json
for line in sys.stdin:
 r=json.loads(line);m=r.get('method','');i=r.get('id')
 if i is None: continue
 if m=='initialize': result={'protocolVersion':'2025-06-18','capabilities':{'tools':{}},'serverInfo':{'name':'fixture','version':'1'}}
 elif m=='tools/list':
  cursor=r.get('params',{}).get('cursor')
  result={'tools':[{'name':'second' if cursor else 'first','inputSchema':{'type':'object'}}]}
  if not cursor: result['nextCursor']='page2'
 elif m=='tools/call': result={'content':[{'type':'text','text':'fixture result'}]}
 else:
  print(json.dumps({'jsonrpc':'2.0','id':i,'error':{'code':-32601,'message':'unsupported'}}),flush=True);continue
 print(json.dumps({'jsonrpc':'2.0','id':i,'result':result}),flush=True)
"#;
        TransportConfig {
            transport: "stdio".into(),
            command: "/usr/bin/python3".into(),
            args: vec!["-u".into(), "-c".into(), script.into()],
            env: BTreeMap::new(),
            cwd: None,
            url: String::new(),
            headers: BTreeMap::new(),
        }
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn stdio_negotiates_legacy_protocol_pages_tools_and_calls() {
        let (_tx, mut cancel) = watch::channel(false);
        let mut client = connect(&stdio_fixture(), &mut cancel).await.unwrap();
        assert_eq!(client.server_name().as_deref(), Some("fixture"));
        let tools = client.tools(&mut cancel).await.unwrap();
        assert_eq!(tools.len(), 2);
        assert_eq!(tools[0]["name"], "first");
        assert_eq!(tools[1]["name"], "second");
        let result = client
            .call("first", serde_json::json!({}), &mut cancel)
            .await
            .unwrap();
        assert_eq!(result["content"][0]["text"], "fixture result");
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn cancelled_stdio_handshake_is_bounded() {
        let mut config = stdio_fixture();
        config.args = vec!["-c".into(), "import time; time.sleep(30)".into()];
        let (tx, mut cancel) = watch::channel(false);
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(80)).await;
            let _ = tx.send(true);
        });
        let start = std::time::Instant::now();
        assert!(connect(&config, &mut cancel)
            .await
            .err()
            .unwrap()
            .contains("cancelled"));
        assert!(start.elapsed() < Duration::from_secs(3));
    }

    #[tokio::test]
    async fn http_negotiates_legacy_and_decodes_sse_tool_results() {
        use axum::{response::IntoResponse, routing::post, Json, Router};
        let app=Router::new().route("/mcp",post(|Json(request):Json<Value>| async move {
            let id=request["id"].clone();
            let method=request["method"].as_str().unwrap_or("");
            if method=="notifications/initialized" { return StatusCode::ACCEPTED.into_response(); }
            if method=="server/discover" { return StatusCode::NOT_FOUND.into_response(); }
            let result=match method {
                "initialize"=>serde_json::json!({"protocolVersion":"2025-06-18","capabilities":{"tools":{}},"serverInfo":{"name":"http-fixture","version":"1"}}),
                "tools/list"=>serde_json::json!({"tools":[{"name":"read","inputSchema":{"type":"object"}}]}),
                _=>serde_json::json!({"content":[{"type":"text","text":"streamed result"}]}),
            };
            let response=serde_json::json!({"jsonrpc":"2.0","id":id,"result":result});
            if method=="tools/call" { return ([("content-type","text/event-stream")],format!("data: {response}\n\n")).into_response(); }
            Json(response).into_response()
        }));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        let config = TransportConfig {
            transport: "http".into(),
            command: String::new(),
            args: vec![],
            env: BTreeMap::new(),
            cwd: None,
            url: format!("http://{addr}/mcp"),
            headers: BTreeMap::new(),
        };
        let (_tx, mut cancel) = watch::channel(false);
        let mut client = connect(&config, &mut cancel).await.unwrap();
        assert_eq!(client.server_name().as_deref(), Some("http-fixture"));
        assert_eq!(client.tools(&mut cancel).await.unwrap()[0]["name"], "read");
        assert_eq!(
            client
                .call("read", serde_json::json!({}), &mut cancel)
                .await
                .unwrap()["content"][0]["text"],
            "streamed result"
        );
        drop(client);
        server.abort();
    }

    #[tokio::test]
    async fn http_authentication_errors_are_distinct_without_server_body_leaks() {
        use axum::{routing::post, Router};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let app = Router::new().route(
            "/mcp",
            post(|| async { (StatusCode::UNAUTHORIZED, "private-provider-token") }),
        );
        let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        let config = TransportConfig {
            transport: "http".into(),
            command: String::new(),
            args: vec![],
            env: BTreeMap::new(),
            cwd: None,
            url: format!("http://{addr}/mcp"),
            headers: BTreeMap::new(),
        };
        let (_tx, mut cancel) = watch::channel(false);
        let error = connect(&config, &mut cancel).await.err().unwrap();
        assert!(error.contains("Authentication required"), "{error}");
        assert!(!error.contains("private-provider-token"));
        server.abort();
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn dropping_client_terminates_the_owned_process_tree() {
        let mut config = stdio_fixture();
        let path = std::env::temp_dir().join(format!(
            "hstudio-mcp-child-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let prefix = "import sys,json\n";
        let replacement=format!("import sys,json,subprocess\nchild=subprocess.Popen(['/bin/sleep','30'])\nopen({},'w').write(str(child.pid))\n",serde_json::to_string(&path.to_string_lossy()).unwrap());
        config.args[2] = config.args[2].replace(prefix, &replacement);
        let (_tx, mut cancel) = watch::channel(false);
        let client = connect(&config, &mut cancel).await.unwrap();
        let pid = std::fs::read_to_string(&path)
            .unwrap()
            .parse::<i32>()
            .unwrap();
        assert_eq!(unsafe { libc::kill(pid, 0) }, 0);
        drop(client);
        let mut exited = false;
        for _ in 0..120 {
            if unsafe { libc::kill(pid, 0) } != 0 {
                exited = true;
                break;
            }
            // A zombie is no longer executing and may briefly await init reaping.
            let status = std::process::Command::new("/bin/ps")
                .args(["-p", &pid.to_string(), "-o", "stat="])
                .output()
                .unwrap();
            if status.stdout.starts_with(b"Z") {
                exited = true;
                break;
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
        let _ = std::fs::remove_file(path);
        assert!(exited, "The integration left a descendant running");
    }

    #[tokio::test]
    async fn redirects_are_not_followed_and_chunked_json_is_bounded() {
        use axum::{body::Body, response::IntoResponse, routing::post, Router};
        let app = Router::new()
            .route(
                "/redirect",
                post(|| async {
                    (
                        StatusCode::TEMPORARY_REDIRECT,
                        [("location", "http://127.0.0.1:1/never")],
                    )
                        .into_response()
                }),
            )
            .route(
                "/large",
                post(|| async {
                    let chunk = vec![b'x'; MAX_MESSAGE_BYTES / 2 + 1];
                    let chunks = futures_util::stream::iter(vec![
                        Ok::<_, std::io::Error>(chunk.clone()),
                        Ok(chunk),
                    ]);
                    (
                        [("content-type", "application/json")],
                        Body::from_stream(chunks),
                    )
                }),
            );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        ensure_tls_provider();
        let http = BoundedHttp(
            reqwest_mcp::Client::builder()
                .redirect(reqwest_mcp::redirect::Policy::none())
                .no_proxy()
                .build()
                .unwrap(),
        );
        let message: ClientJsonRpcMessage =
            serde_json::from_value(serde_json::json!({"jsonrpc":"2.0","id":1,"method":"ping"}))
                .unwrap();
        let error = http
            .post_message(
                format!("http://{addr}/redirect").into(),
                message.clone(),
                None,
                None,
                HashMap::new(),
            )
            .await
            .err()
            .unwrap();
        assert!(error.to_string().contains("redirects are not followed"));
        let error = http
            .post_message(
                format!("http://{addr}/large").into(),
                message,
                None,
                None,
                HashMap::new(),
            )
            .await
            .err()
            .unwrap();
        assert!(error.to_string().contains("size limit"));
        server.abort();
    }
}
