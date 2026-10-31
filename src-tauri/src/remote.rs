//! Authenticated LAN HTTP inference gateway. Administration stays on loopback.
//! Legacy TLS data is retained; public HTTPS listeners are no longer started.
use crate::{settings::RemoteAccessSettings, CoreState};
use axum::{
    body::{to_bytes, Body},
    extract::{ConnectInfo, State},
    http::{header, Method, Request, Response, StatusCode},
    routing::any,
    Router,
};
use base64::Engine;
use rcgen::{
    BasicConstraints, CertificateParams, DnType, ExtendedKeyUsagePurpose, IsCa, Issuer, KeyPair,
    KeyUsagePurpose,
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    fs,
    io::Write,
    net::{IpAddr, SocketAddr},
    path::{Path, PathBuf},
    sync::{Arc, OnceLock},
    time::Duration,
};
use subtle::ConstantTimeEq;
use tokio::sync::{Mutex, RwLock};

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RemoteStatus {
    pub running: bool,
    pub error: Option<String>,
    pub url: Option<String>,
    pub certificate_fingerprint: Option<String>,
    pub ca_certificate: Option<String>,
    pub configured: bool,
    #[serde(default)]
    pub covered_addresses: Vec<String>,
    #[serde(default)]
    pub bind_address: Option<String>,
    #[serde(default)]
    pub port: Option<u16>,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LanStatus {
    pub running: bool,
    pub error: Option<String>,
    pub url: Option<String>,
    pub configured: bool,
    pub addresses: Vec<String>,
    #[serde(default)]
    pub preferred_address: Option<String>,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RemoteHealthCheck {
    pub checked_at: String,
    pub transport: String,
    pub listener_ready: bool,
    pub tls_trusted: Option<bool>,
    pub authentication_valid: bool,
    pub upstream_ready: bool,
    pub advertised_host_matches: Option<bool>,
    pub external_reachability: String,
    pub error: Option<String>,
}

#[derive(Clone)]
struct Gateway {
    scope: Option<crate::api_keys::ApiKeyScope>,
    backend: String,
    data_dir: PathBuf,
    token: Arc<RwLock<String>>,
    client: reqwest::Client,
}
struct Running {
    signature: String,
    handle: axum_server::Handle<SocketAddr>,
    task: tokio::task::JoinHandle<()>,
    token: Arc<RwLock<String>>,
    certificate_fingerprint: Option<String>,
    ca_certificate: Option<String>,
    // Public trust captured from the exact PEM snapshot loaded by this listener.
    // Custom chains remain runtime-only: they are not the managed/exportable CA.
    probe_trust: Vec<reqwest::Certificate>,
    covered_addresses: Vec<String>,
    url: Option<String>,
    bind_address: String,
    port: u16,
}
static GATEWAY: OnceLock<Mutex<Option<Running>>> = OnceLock::new();
static SSH_GATEWAY: OnceLock<Mutex<Option<Running>>> = OnceLock::new();
static LAN_GATEWAY: OnceLock<Mutex<Option<Running>>> = OnceLock::new();
static LAN_ERROR: std::sync::Mutex<Option<String>> = std::sync::Mutex::new(None);
fn lan_gateway() -> &'static Mutex<Option<Running>> {
    LAN_GATEWAY.get_or_init(|| Mutex::new(None))
}
static LAST_ERROR: std::sync::Mutex<Option<String>> = std::sync::Mutex::new(None);
static CREDENTIALS: std::sync::Mutex<()> = std::sync::Mutex::new(());
// Unit fixtures share the process-wide gateway slots. IPC tests that apply
// settings must not shut down another fixture's live TLS listener.
#[cfg(test)]
pub(crate) static TEST_GATEWAY_LOCK: Mutex<()> = Mutex::const_new(());
fn gateway() -> &'static Mutex<Option<Running>> {
    GATEWAY.get_or_init(|| Mutex::new(None))
}
fn error_message(value: Option<String>) {
    if let Ok(mut stored) = LAST_ERROR.lock() {
        *stored = value;
    }
}
fn remote_dir(data: &Path) -> PathBuf {
    data.join("remote-access")
}

pub(crate) fn secure_write(path: &Path, bytes: &[u8]) -> Result<(), String> {
    let temporary = path.with_extension(format!("{}.tmp", uuid::Uuid::new_v4()));
    let mut options = fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let result = (|| {
        let mut file = options.open(&temporary).map_err(|e| e.to_string())?;
        file.write_all(bytes)
            .and_then(|_| file.sync_all())
            .map_err(|e| e.to_string())?;
        fs::rename(&temporary, path).map_err(|e| e.to_string())
    })();
    if result.is_err() {
        let _ = fs::remove_file(temporary);
    }
    result
}

fn secret(data: &Path, replace: bool) -> Result<String, String> {
    let _guard = CREDENTIALS
        .lock()
        .map_err(|_| "Credential storage unavailable")?;
    let directory = remote_dir(data);
    fs::create_dir_all(&directory).map_err(|e| e.to_string())?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&directory, fs::Permissions::from_mode(0o700))
            .map_err(|e| e.to_string())?;
    }
    crate::api_keys::list(data)?;
    let path = directory.join("self-check-key");
    if path.exists() && !replace {
        let value = fs::read_to_string(&path).map_err(|e| e.to_string())?;
        if value.len() != 67
            || !(value.starts_with("hs_") || value.starts_with("ld_"))
            || !value[3..].bytes().all(|b| b.is_ascii_hexdigit())
        {
            return Err("Stored network API key is invalid; rotate it in Connect".into());
        }
        return Ok(value);
    }
    let mut bytes = [0u8; 32];
    getrandom::fill(&mut bytes).map_err(|e| e.to_string())?;
    let value = format!(
        "hs_{}",
        bytes.iter().map(|b| format!("{b:02x}")).collect::<String>()
    );
    secure_write(&path, value.as_bytes())?;
    Ok(value)
}

fn leaf_der(pem: &str) -> Option<Vec<u8>> {
    let encoded = pem
        .lines()
        .skip_while(|line| *line != "-----BEGIN CERTIFICATE-----")
        .skip(1)
        .take_while(|line| *line != "-----END CERTIFICATE-----")
        .filter(|line| !line.starts_with("---"))
        .collect::<String>();
    base64::engine::general_purpose::STANDARD
        .decode(encoded)
        .ok()
}

fn pem_fingerprint(pem: &str) -> Option<String> {
    let der = leaf_der(pem)?;
    Some(
        Sha256::digest(der)
            .iter()
            .map(|b| format!("{b:02X}"))
            .collect::<Vec<_>>()
            .join(":"),
    )
}

#[derive(Serialize, Deserialize)]
struct Identity {
    host: String,
    #[serde(default)]
    hosts: Vec<String>,
    expires_at: i64,
}
struct Certificates {
    certificate: PathBuf,
    private_key: PathBuf,
    ca: Option<String>,
}

#[cfg(test)]
fn certificates(data: &Path, settings: &RemoteAccessSettings) -> Result<Certificates, String> {
    certificates_with_addresses(data, settings, &network_addresses())
}

fn certificate_names(settings: &RemoteAccessSettings, addresses: &[String]) -> Vec<String> {
    let mut names = vec![
        settings.advertised_host.clone(),
        "localhost".into(),
        "127.0.0.1".into(),
    ];
    names.extend(addresses.iter().cloned());
    names.retain(|name| !name.is_empty());
    names.sort();
    names.dedup();
    names
}

fn certificates_with_addresses(
    data: &Path,
    settings: &RemoteAccessSettings,
    addresses: &[String],
) -> Result<Certificates, String> {
    let _guard = CREDENTIALS
        .lock()
        .map_err(|_| "Credential storage unavailable")?;
    let directory = remote_dir(data);
    fs::create_dir_all(&directory).map_err(|e| e.to_string())?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&directory, fs::Permissions::from_mode(0o700))
            .map_err(|e| e.to_string())?;
    }
    if !settings.certificate_path.is_empty() || !settings.private_key_path.is_empty() {
        if settings.certificate_path.is_empty() || settings.private_key_path.is_empty() {
            return Err("A custom TLS certificate and its private key are both required".into());
        }
        let certificate = PathBuf::from(&settings.certificate_path);
        let private_key = PathBuf::from(&settings.private_key_path);
        return Ok(Certificates {
            certificate,
            private_key,
            ca: None,
        });
    }
    if settings.advertised_host.trim().is_empty() {
        return Err(
            "Set the hostname or public IP that remote clients will use before enabling HTTPS"
                .into(),
        );
    }
    let ca_path = directory.join("ca.pem");
    let ca_key_path = directory.join("ca-key.pem");
    if !ca_path.exists() || !ca_key_path.exists() {
        // Never silently replace a partially lost trust anchor.
        if ca_path.exists() || ca_key_path.exists() {
            return Err(
                "The local certificate authority is incomplete; restore its saved CA and key"
                    .into(),
            );
        }
        let mut parameters =
            CertificateParams::new(Vec::<String>::new()).map_err(|e| e.to_string())?;
        parameters
            .distinguished_name
            .push(DnType::CommonName, "H Studio local certificate authority");
        parameters.is_ca = IsCa::Ca(BasicConstraints::Unconstrained);
        parameters.key_usages = vec![KeyUsagePurpose::KeyCertSign, KeyUsagePurpose::CrlSign];
        parameters.not_before = time::OffsetDateTime::now_utc() - time::Duration::days(1);
        parameters.not_after = time::OffsetDateTime::now_utc() + time::Duration::days(3650);
        let key = KeyPair::generate().map_err(|e| e.to_string())?;
        let certificate = parameters.self_signed(&key).map_err(|e| e.to_string())?;
        secure_write(&ca_key_path, key.serialize_pem().as_bytes())?;
        secure_write(&ca_path, certificate.pem().as_bytes())?;
    }
    let ca = fs::read_to_string(&ca_path).map_err(|e| e.to_string())?;
    let certificate = directory.join("server.pem");
    let private_key = directory.join("server-key.pem");
    let identity_path = directory.join("identity.json");
    let names = certificate_names(settings, addresses);
    let now = time::OffsetDateTime::now_utc().unix_timestamp();
    let reusable = fs::read(&identity_path)
        .ok()
        .and_then(|v| serde_json::from_slice::<Identity>(&v).ok())
        .is_some_and(|identity| {
            identity.host == settings.advertised_host
                && identity.hosts == names
                && identity.expires_at > now + 86400 * 30
        })
        && certificate.exists()
        && private_key.exists();
    if !reusable {
        let ca_key =
            KeyPair::from_pem(&fs::read_to_string(ca_key_path).map_err(|e| e.to_string())?)
                .map_err(|e| e.to_string())?;
        let issuer = Issuer::from_ca_cert_pem(&ca, ca_key).map_err(|e| e.to_string())?;
        let mut parameters = CertificateParams::new(names.clone()).map_err(|e| e.to_string())?;
        parameters
            .distinguished_name
            .push(DnType::CommonName, "H Studio inference API");
        parameters.extended_key_usages = vec![ExtendedKeyUsagePurpose::ServerAuth];
        parameters.key_usages = vec![KeyUsagePurpose::DigitalSignature];
        parameters.not_before = time::OffsetDateTime::now_utc() - time::Duration::days(1);
        parameters.not_after = time::OffsetDateTime::now_utc() + time::Duration::days(365);
        let expires_at = parameters.not_after.unix_timestamp();
        let key = KeyPair::generate().map_err(|e| e.to_string())?;
        let leaf = parameters
            .signed_by(&key, &issuer)
            .map_err(|e| e.to_string())?;
        secure_write(&private_key, key.serialize_pem().as_bytes())?;
        secure_write(&certificate, leaf.pem().as_bytes())?;
        secure_write(
            &identity_path,
            &serde_json::to_vec(&Identity {
                host: settings.advertised_host.clone(),
                hosts: names,
                expires_at,
            })
            .map_err(|e| e.to_string())?,
        )?;
    }
    Ok(Certificates {
        certificate,
        private_key,
        ca: Some(ca),
    })
}

fn url(settings: &RemoteAccessSettings) -> Option<String> {
    if settings.advertised_host.is_empty() {
        return None;
    }
    let host = if settings.advertised_host.contains(':') {
        format!("[{}]", settings.advertised_host)
    } else {
        settings.advertised_host.clone()
    };
    Some(format!("https://{host}:{}/v1", settings.port))
}

pub async fn status(state: &CoreState) -> RemoteStatus {
    let settings = match state.settings_snapshot() {
        Ok(s) => s,
        Err(error) => {
            return RemoteStatus {
                running: false,
                error: Some(error),
                url: None,
                certificate_fingerprint: None,
                ca_certificate: None,
                configured: false,
                covered_addresses: vec![],
                bind_address: None,
                port: None,
            }
        }
    };
    let active = gateway()
        .lock()
        .await
        .as_ref()
        .filter(|r| !r.task.is_finished())
        .map(|r| {
            (
                r.certificate_fingerprint.clone(),
                r.ca_certificate.clone(),
                r.covered_addresses.clone(),
                r.url.clone(),
                r.bind_address.clone(),
                r.port,
            )
        });
    if let Some((
        certificate_fingerprint,
        ca_certificate,
        covered_addresses,
        active_url,
        bind_address,
        port,
    )) = active
    {
        return RemoteStatus {
            running: true,
            error: LAST_ERROR.lock().ok().and_then(|v| v.clone()),
            url: active_url,
            certificate_fingerprint,
            ca_certificate,
            configured: false,
            covered_addresses,
            bind_address: Some(bind_address),
            port: Some(port),
        };
    }
    let directory = remote_dir(&state.data_dir);
    let custom = !settings.remote_access.certificate_path.is_empty();
    let certificate_path = if custom {
        PathBuf::from(&settings.remote_access.certificate_path)
    } else {
        directory.join("server.pem")
    };
    let (certificate, ca) = tokio::task::spawn_blocking(move || {
        (
            fs::read_to_string(certificate_path).ok(),
            if custom {
                None
            } else {
                fs::read_to_string(directory.join("ca.pem")).ok()
            },
        )
    })
    .await
    .unwrap_or_default();
    RemoteStatus {
        running: false,
        error: LAST_ERROR.lock().ok().and_then(|v| v.clone()),
        url: url(&settings.remote_access),
        certificate_fingerprint: certificate.as_deref().and_then(pem_fingerprint),
        ca_certificate: ca,
        configured: false,
        covered_addresses: vec![],
        bind_address: None,
        port: None,
    }
}

fn private_peer(address: IpAddr) -> bool {
    match address {
        IpAddr::V4(ip) => ip.is_private() || ip.is_loopback() || ip.is_link_local(),
        IpAddr::V6(ip) => ip
            .to_ipv4_mapped()
            .map(|v| private_peer(IpAddr::V4(v)))
            .unwrap_or_else(|| {
                ip.is_loopback() || ip.is_unique_local() || ip.is_unicast_link_local()
            }),
    }
}
fn network_addresses() -> Vec<String> {
    let networks = sysinfo::Networks::new_with_refreshed_list();
    let mut addresses: Vec<_> = networks
        .values()
        .flat_map(|network| network.ip_networks())
        .map(|network| network.addr)
        .filter(|address| !address.is_loopback() && discovered_address(*address))
        .filter(|address| matches!(address, IpAddr::V4(_)))
        .map(|address| address.to_string())
        .collect();
    addresses.sort();
    addresses.dedup();
    addresses
}
fn discovered_address(address: IpAddr) -> bool {
    private_peer(address)
        || matches!(address, IpAddr::V4(ip) if ip.octets()[0] == 100 && (64..=127).contains(&ip.octets()[1]))
}

pub(crate) fn route_address() -> Option<IpAddr> {
    // UDP connect asks the OS to select a local route and address. No datagram,
    // DNS query or application data is sent to this numeric route target.
    let socket = std::net::UdpSocket::bind("0.0.0.0:0").ok()?;
    socket.connect("1.1.1.1:53").ok()?;
    socket.local_addr().ok().map(|address| address.ip())
}

pub(crate) fn preferred_network_address(
    addresses: &[String],
    route: Option<IpAddr>,
) -> Option<String> {
    let mut candidates = addresses
        .iter()
        .filter_map(|value| {
            let address = value.parse::<std::net::Ipv4Addr>().ok()?;
            (!address.is_loopback() && discovered_address(IpAddr::V4(address))).then_some(address)
        })
        .collect::<Vec<_>>();
    candidates.sort();
    candidates.dedup();
    // A full-tunnel VPN can own the default route. Prefer a discovered RFC1918
    // LAN address to a 100.64/10 overlay address when both are available.
    let lan = candidates
        .iter()
        .copied()
        .filter(std::net::Ipv4Addr::is_private)
        .collect::<Vec<_>>();
    let route = route.and_then(|value| {
        if let IpAddr::V4(address) = value {
            Some(address)
        } else {
            None
        }
    });
    route
        .filter(|address| lan.contains(address))
        .or_else(|| lan.first().copied())
        .or_else(|| route.filter(|address| candidates.contains(address)))
        .or_else(|| candidates.first().copied())
        .map(|address| address.to_string())
}
/// LAN HTTP serves inference on a private interface with the same API key.
pub async fn lan_status(state: &CoreState) -> LanStatus {
    let (addresses, preferred_address) = tokio::task::spawn_blocking(|| {
        let addresses = network_addresses();
        let preferred = preferred_network_address(&addresses, route_address());
        (addresses, preferred)
    })
    .await
    .unwrap_or_default();
    let current = lan_gateway().lock().await;
    let live = current.as_ref().filter(|r| !r.task.is_finished());
    LanStatus {
        running: live.is_some(),
        error: LAN_ERROR.lock().ok().and_then(|error| error.clone()),
        url: live.and_then(|r| r.url.clone()),
        configured: state
            .settings_snapshot()
            .map(|s| s.lan_access.enabled)
            .unwrap_or(false),
        addresses,
        preferred_address,
    }
}
pub async fn sync(state: &CoreState) -> Result<RemoteStatus, String> {
    let lan = sync_lan(state).await;
    if let Ok(mut error) = LAN_ERROR.lock() {
        *error = lan.as_ref().err().cloned();
    }
    let ssh = sync_http(state, true).await;
    let https = sync_https(state).await;
    lan?;
    ssh?;
    https
}
async fn lan_proxy(
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    state: State<Gateway>,
    request: Request<Body>,
) -> Response<Body> {
    if !private_peer(peer.ip()) {
        return response(
            StatusCode::FORBIDDEN,
            r#"{"error":{"message":"LAN clients only"}}"#,
        );
    }
    proxy(state, request).await
}
async fn sync_lan(state: &CoreState) -> Result<(), String> {
    sync_http(state, false).await
}
async fn ssh_proxy(
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    state: State<Gateway>,
    request: Request<Body>,
) -> Response<Body> {
    if !peer.ip().is_loopback() {
        return response(
            StatusCode::FORBIDDEN,
            r#"{"error":{"message":"SSH tunnel clients only"}}"#,
        );
    }
    proxy(state, request).await
}
async fn sync_http(state: &CoreState, ssh: bool) -> Result<(), String> {
    let settings = state.settings_snapshot()?;
    let endpoint = state.endpoint().ok();
    let addresses = if ssh { Vec::new() } else {
        tokio::task::spawn_blocking(network_addresses).await.unwrap_or_default()
    };
    if !ssh
        && settings.lan_access.enabled
        && endpoint.is_some()
        && !settings.lan_access.advertised_host.is_empty()
        && !addresses.contains(&settings.lan_access.advertised_host)
    {
        return Err("The LAN address must belong to this computer".into());
    }
    let bind = if ssh {
        "127.0.0.1".to_string()
    } else if !settings.lan_access.advertised_host.is_empty() {
        settings.lan_access.advertised_host.clone()
    } else if settings.lan_access.bind_address == "0.0.0.0" {
        preferred_network_address(&addresses, route_address()).unwrap_or_default()
    } else {
        settings.lan_access.bind_address.clone()
    };
    let enabled = if ssh {
        settings.ssh_access.enabled
    } else {
        settings.lan_access.enabled
    };
    let port = if ssh {
        settings.ssh_access.port
    } else {
        settings.lan_access.port
    };
    let signature = serde_json::to_string(&(enabled, port, &endpoint, &bind, &state.data_dir))
        .map_err(|e| e.to_string())?;
    let desired = enabled && endpoint.is_some();
    let mut current = if ssh {
        SSH_GATEWAY.get_or_init(|| Mutex::new(None)).lock().await
    } else {
        lan_gateway().lock().await
    };
    if desired
        && current
            .as_ref()
            .is_some_and(|r| r.signature == signature && !r.task.is_finished())
    {
        return Ok(());
    }
    if let Some(previous) = current.take() {
        previous.handle.shutdown();
        let mut task = previous.task;
        if tokio::time::timeout(Duration::from_secs(3), &mut task)
            .await
            .is_err()
        {
            task.abort();
        }
    }
    if !desired {
        return Ok(());
    }
    let ip: std::net::Ipv4Addr = bind
        .parse()
        .map_err(|_| "No private LAN interface is available")?;
    if !private_peer(IpAddr::V4(ip)) {
        return Err("LAN HTTP requires a private interface".into());
    }
    let address = SocketAddr::new(IpAddr::V4(ip), port);
    let listener = std::net::TcpListener::bind(address).map_err(|e| {
        format!(
            "Cannot bind {} inference endpoint: {e}",
            if ssh { "SSH" } else { "LAN" }
        )
    })?;
    listener.set_nonblocking(true).map_err(|e| e.to_string())?;
    let directory = state.data_dir.clone();
    let key = tokio::task::spawn_blocking(move || {
        if ssh {
            Ok(String::new())
        } else {
            secret(&directory, false)
        }
    })
    .await
    .map_err(|e| e.to_string())??;
    let token = Arc::new(RwLock::new(key));
    let app = Router::new()
        .fallback(if ssh { any(ssh_proxy) } else { any(lan_proxy) })
        .with_state(Gateway {
            scope: if ssh { None } else { Some(crate::api_keys::ApiKeyScope::Lan) },
            data_dir: state.data_dir.clone(),
            backend: endpoint.unwrap(),
            token: token.clone(),
            client: reqwest::Client::builder()
                .no_proxy()
                .connect_timeout(Duration::from_secs(5))
                .redirect(reqwest::redirect::Policy::none())
                .build()
                .map_err(|e| e.to_string())?,
        });
    let handle = axum_server::Handle::new();
    let server_handle = handle.clone();
    let server = axum_server::from_tcp(listener).map_err(|e| e.to_string())?;
    let task = tokio::spawn(async move {
        if let Err(error) = server
            .handle(server_handle)
            .serve(app.into_make_service_with_connect_info::<SocketAddr>())
            .await
        {
            if !ssh {
                if let Ok(mut stored) = LAN_ERROR.lock() {
                    *stored = Some(error.to_string());
                }
            }
        }
    });
    *current = Some(Running {
        signature,
        handle,
        task,
        token,
        certificate_fingerprint: None,
        ca_certificate: None,
        probe_trust: vec![],
        covered_addresses: vec![],
        url: Some(format!("http://{address}")),
        bind_address: bind,
        port,
    });
    Ok(())
}

fn certificate_matches(der: &[u8], host: &str) -> bool {
    let certificate = rustls::pki_types::CertificateDer::from(der);
    let Ok(parsed) = rustls::server::ParsedCertificate::try_from(&certificate) else {
        return false;
    };
    let Ok(name) = rustls::pki_types::ServerName::try_from(host.to_owned()) else {
        return false;
    };
    rustls::client::verify_server_name(&parsed, &name).is_ok()
}

fn covered_addresses(pem: &[u8], candidates: &[String]) -> Vec<String> {
    let Some(der) = std::str::from_utf8(pem).ok().and_then(leaf_der) else {
        return vec![];
    };
    candidates
        .iter()
        .filter(|host| certificate_matches(&der, host))
        .cloned()
        .collect()
}

pub async fn check(state: &CoreState, transport: &str) -> Result<RemoteHealthCheck, String> {
    if transport != "https" {
        return Err(
            "Only HTTPS network connections are supported. Use https for the connection check"
                .into(),
        );
    }
    let settings = state.settings_snapshot()?;
    let https = transport == "https";
    let mut result = RemoteHealthCheck {
        checked_at: chrono::Utc::now().to_rfc3339(),
        transport: transport.into(),
        listener_ready: false,
        tls_trusted: if https { Some(false) } else { None },
        authentication_valid: false,
        upstream_ready: false,
        advertised_host_matches: None,
        external_reachability: "not-tested".into(),
        error: None,
    };
    let status = status(state).await;
    let (probe_trust, custom_probe) = gateway()
        .lock()
        .await
        .as_ref()
        .filter(|listener| !listener.task.is_finished())
        .map(|listener| {
            (
                listener.probe_trust.clone(),
                listener.ca_certificate.is_none(),
            )
        })
        .unwrap_or_default();
    let (running, bind, port, advertised_host) = (
        status.running,
        status
            .bind_address
            .unwrap_or(settings.remote_access.bind_address),
        status.port.unwrap_or(settings.remote_access.port),
        if settings.remote_access.advertised_host.is_empty() {
            status
                .url
                .as_ref()
                .and_then(|url| url::Url::parse(url).ok())
                .and_then(|url| url.host_str().map(String::from))
                .unwrap_or_default()
        } else {
            settings.remote_access.advertised_host
        },
    );
    if !running {
        result.error = Some(
            "The app's listener is not running. Start its provider and enable this transport first"
                .into(),
        );
        return Ok(result);
    }
    let bind_ip: IpAddr = bind.parse().map_err(|_| "Invalid listener address")?;
    let local_ip = match bind_ip {
        IpAddr::V4(ip) if ip.is_unspecified() => IpAddr::V4(std::net::Ipv4Addr::LOCALHOST),
        IpAddr::V6(ip) if ip.is_unspecified() => IpAddr::V6(std::net::Ipv6Addr::LOCALHOST),
        other => other,
    };
    let address = SocketAddr::new(local_ip, port);
    let work = async {
        tokio::time::timeout(
            Duration::from_secs(2),
            tokio::net::TcpStream::connect(address),
        )
        .await
        .map_err(|_| "Local listener connection timed out".to_owned())?
        .map_err(|error| format!("Local listener unavailable: {error}"))?;
        result.listener_ready = true;
        let mut builder = reqwest::Client::builder()
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none())
            .connect_timeout(Duration::from_secs(2))
            .timeout(Duration::from_secs(3));
        if https {
            for certificate in probe_trust {
                builder = builder.add_root_certificate(certificate);
            }
            // Self-probe connects only to our local bind address. The chain is
            // verified by reqwest; the real advertised name is verified below
            // against the actual peer certificate before transmitting a key.
            builder = builder.danger_accept_invalid_hostnames(true).tls_info(true);
        }
        let client = builder.build().map_err(|error| error.to_string())?;
        let scheme = if https { "https" } else { "http" };
        let target = format!("{scheme}://{address}/v1/models");
        let unauthenticated = client
            .get(&target)
            .send()
            .await
            .map_err(|error| if custom_probe {
                format!("Cannot verify the running custom TLS identity. If it uses a private CA, include issuer certificates in the configured certificate PEM chain. Client trust is checked separately. Details: {error}")
            } else { format!("Local {scheme} check failed: {error}") })?;
        if https {
            let peer = unauthenticated
                .extensions()
                .get::<reqwest::tls::TlsInfo>()
                .and_then(|info| info.peer_certificate());
            let matches = peer.is_some_and(|der| {
                !advertised_host.is_empty() && certificate_matches(der, &advertised_host)
            });
            result.advertised_host_matches = Some(matches);
            result.tls_trusted = Some(matches);
            if !matches {
                return Err(
                    "The peer certificate does not cover the configured advertised host".into(),
                );
            }
        }
        if unauthenticated.status() != StatusCode::UNAUTHORIZED {
            return Err(
                "The listener did not reject an unauthenticated request as expected".into(),
            );
        }
        let key = reveal_key(state).await?;
        let authenticated = client
            .get(&target)
            .bearer_auth(key)
            .send()
            .await
            .map_err(|error| format!("Authenticated self-check failed: {error}"))?;
        result.authentication_valid = authenticated.status() != StatusCode::UNAUTHORIZED
            && authenticated.status() != StatusCode::FORBIDDEN;
        if !result.authentication_valid {
            return Err("The app's API key was rejected by its listener".into());
        }
        if !authenticated.status().is_success() {
            return Err(format!(
                "The listener accepted the key but its upstream returned HTTP {}",
                authenticated.status()
            ));
        }
        let catalog: serde_json::Value = authenticated
            .json()
            .await
            .map_err(|error| format!("Invalid model catalog: {error}"))?;
        if !catalog["data"].is_array() {
            return Err("The upstream did not return an OpenAI-compatible model catalog".into());
        }
        let endpoint = state.endpoint()?;
        let health = client
            .get(format!("{endpoint}/health"))
            .send()
            .await
            .map_err(|error| format!("Private provider health check failed: {error}"))?;
        result.upstream_ready = health.status().is_success();
        if !result.upstream_ready {
            return Err(format!(
                "Private provider health returned HTTP {}",
                health.status()
            ));
        }
        Ok::<_, String>(())
    };
    match tokio::time::timeout(Duration::from_secs(12), work).await {
        Ok(Ok(())) => {}
        Ok(Err(error)) => result.error = Some(error),
        Err(_) => result.error = Some("Local connection check timed out after 12 seconds".into()),
    }
    Ok(result)
}

async fn sync_https(state: &CoreState) -> Result<RemoteStatus, String> {
    let mut settings = state.settings_snapshot()?;
    settings.remote_access.enabled = false;
    sync_https_with_settings(state, settings).await
}

async fn sync_https_with_settings(
    state: &CoreState,
    mut settings: crate::settings::Settings,
) -> Result<RemoteStatus, String> {
    if settings.remote_access.enabled
        && settings.remote_access.advertised_host.is_empty()
        && state.endpoint().is_ok()
    {
        settings.remote_access.advertised_host = crate::connection_setup::public_ip().await?;
    }
    let endpoint = state.endpoint().ok();
    let addresses = tokio::task::spawn_blocking(network_addresses)
        .await
        .unwrap_or_default();
    let managed_addresses = if settings.remote_access.certificate_path.is_empty() {
        addresses.clone()
    } else {
        vec![]
    };
    let signature = serde_json::to_string(&(
        &settings.remote_access,
        settings.api_port,
        &state.data_dir,
        managed_addresses,
    ))
    .map_err(|e| e.to_string())?;
    let mut current = gateway().lock().await;
    let desired = settings.remote_access.enabled && endpoint.is_some();
    if current
        .as_ref()
        .is_some_and(|r| r.signature == signature && !r.task.is_finished())
        && desired
    {
        drop(current);
        return Ok(status(state).await);
    }
    if let Some(previous) = current.take() {
        previous.handle.shutdown();
        let mut task = previous.task;
        if tokio::time::timeout(Duration::from_secs(3), &mut task)
            .await
            .is_err()
        {
            task.abort();
        }
    }
    if !desired {
        error_message(None);
        drop(current);
        return Ok(status(state).await);
    }
    let data = state.data_dir.clone();
    let configuration = settings.remote_access.clone();
    let candidates = certificate_names(&configuration, &addresses);
    let prepared = tokio::task::spawn_blocking(move || {
        let key = secret(&data, false)?;
        let identity = certificates_with_addresses(&data, &configuration, &addresses)?;
        // Read once, then use the same bytes for TLS and its local trust probe.
        // A file replacement while serving must not change the checked identity.
        let certificate_pem = fs::read(&identity.certificate)
            .map_err(|error| format!("Cannot read TLS certificate: {error}"))?;
        let private_key_pem = fs::read(&identity.private_key)
            .map_err(|error| format!("Cannot read TLS private key: {error}"))?;
        let fingerprint = std::str::from_utf8(&certificate_pem)
            .ok()
            .and_then(pem_fingerprint);
        let covered = covered_addresses(&certificate_pem, &candidates);
        let trust_pem = identity
            .ca
            .as_ref()
            .map(|ca| ca.as_bytes())
            .unwrap_or(&certificate_pem);
        let probe_trust = reqwest::Certificate::from_pem_bundle(trust_pem)
            .map_err(|error| format!("Cannot read TLS trust certificates: {error}"))?;
        Ok::<_, String>((
            key,
            identity,
            certificate_pem,
            private_key_pem,
            fingerprint,
            probe_trust,
            covered,
        ))
    })
    .await
    .map_err(|e| e.to_string())?;
    let (key, identity, certificate_pem, private_key_pem, fingerprint, probe_trust, covered) =
        match prepared {
            Ok(value) => value,
            Err(error) => {
                error_message(Some(error.clone()));
                return Err(error);
            }
        };
    let _ = rustls::crypto::ring::default_provider().install_default();
    let tls = axum_server::tls_rustls::RustlsConfig::from_pem(certificate_pem, private_key_pem)
        .await
        .map_err(|e| {
            let message = format!("Invalid TLS identity: {e}");
            error_message(Some(message.clone()));
            message
        })?;
    let address: SocketAddr = format!(
        "{}:{}",
        if settings.remote_access.bind_address.contains(':') {
            format!("[{}]", settings.remote_access.bind_address)
        } else {
            settings.remote_access.bind_address.clone()
        },
        settings.remote_access.port
    )
    .parse()
    .map_err(|_| "Remote bind address must be an IPv4 or IPv6 address")?;
    // Bind before returning success so an occupied port cannot appear enabled.
    let listener = std::net::TcpListener::bind(address).map_err(|e| {
        let message = format!("Cannot bind HTTPS listener: {e}");
        error_message(Some(message.clone()));
        message
    })?;
    listener.set_nonblocking(true).map_err(|e| e.to_string())?;
    let token = Arc::new(RwLock::new(key));
    let data = Gateway {
        scope: Some(crate::api_keys::ApiKeyScope::Https),
        data_dir: state.data_dir.clone(),
        backend: endpoint.unwrap(),
        token: token.clone(),
        client: reqwest::Client::builder()
            .no_proxy()
            .connect_timeout(Duration::from_secs(5))
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .map_err(|e| e.to_string())?,
    };
    let app = Router::new().fallback(any(proxy)).with_state(data);
    let handle = axum_server::Handle::new();
    let task_handle = handle.clone();
    let server = axum_server::from_tcp_rustls(listener, tls).map_err(|e| e.to_string())?;
    let task = tokio::spawn(async move {
        if let Err(error) = server
            .handle(task_handle)
            .serve(app.into_make_service())
            .await
        {
            error_message(Some(format!("HTTPS gateway stopped: {error}")));
        }
    });
    *current = Some(Running {
        signature,
        handle,
        task,
        token,
        certificate_fingerprint: fingerprint,
        ca_certificate: identity.ca,
        probe_trust,
        covered_addresses: covered,
        url: url(&settings.remote_access),
        bind_address: settings.remote_access.bind_address.clone(),
        port: settings.remote_access.port,
    });
    error_message(None);
    drop(current);
    Ok(status(state).await)
}

pub async fn reveal_key(state: &CoreState) -> Result<String, String> {
    let directory = state.data_dir.clone();
    tokio::task::spawn_blocking(move || secret(&directory, false))
        .await
        .map_err(|e| e.to_string())?
}
pub async fn rotate_key(state: &CoreState) -> Result<String, String> {
    let directory = state.data_dir.clone();
    let key = tokio::task::spawn_blocking(move || secret(&directory, true))
        .await
        .map_err(|e| e.to_string())??;
    if let Some(current) = gateway().lock().await.as_ref() {
        *current.token.write().await = key.clone();
    }
    if let Some(current) = lan_gateway().lock().await.as_ref() {
        *current.token.write().await = key.clone();
    }
    Ok(key)
}

fn response(status: StatusCode, text: &'static str) -> Response<Body> {
    Response::builder()
        .status(status)
        .header(header::CONTENT_TYPE, "application/json")
        .header(header::CACHE_CONTROL, "no-store")
        .body(Body::from(text))
        .unwrap()
}
fn allowed(method: &Method, path: &str) -> bool {
    (method == Method::GET && path == "/v1/models")
        || (method == Method::POST
            && [
                "/v1/chat/completions",
                "/v1/completions",
                "/v1/embeddings",
                "/v1/rerank",
            ]
            .contains(&path))
}
async fn proxy(State(state): State<Gateway>, request: Request<Body>) -> Response<Body> {
    // No browser origins are granted access to administration or inference.
    // Native harnesses use direct HTTP requests and do not send Origin.
    if request.headers().contains_key(header::ORIGIN) {
        return response(
            StatusCode::FORBIDDEN,
            r#"{"error":{"message":"Browser origins are not allowed","type":"access_denied"}}"#,
        );
    }
    // Only the loopback-only SSH handler uses this unauthenticated inference
    // gateway. SSH authenticates the OS account; LAN retains its API keys.
    if let Some(scope) = state.scope {
        let supplied = request
            .headers()
            .get(header::AUTHORIZATION)
            .and_then(|v| v.to_str().ok())
            .and_then(|v| v.strip_prefix("Bearer "))
            .unwrap_or("");
        let supplied_hash = Sha256::digest(supplied.as_bytes());
        let expected_hash = Sha256::digest(state.token.read().await.as_bytes());
        let supplied_owned = supplied.to_string();
        let data = state.data_dir.clone();
        let registered = tokio::task::spawn_blocking(move || {
            crate::api_keys::accepts(&data, &supplied_owned, scope)
        })
        .await
        .ok()
        .and_then(Result::ok)
        .unwrap_or(false);
        let legacy = bool::from(supplied_hash.ct_eq(&expected_hash));
        if !legacy && !registered {
            return response(
                StatusCode::UNAUTHORIZED,
                r#"{"error":{"message":"Valid Bearer API key required","type":"authentication_error"}}"#,
            );
        }
    }
    if !allowed(request.method(), request.uri().path()) {
        return response(
            StatusCode::NOT_FOUND,
            r#"{"error":{"message":"Inference route not available","type":"not_found"}}"#,
        );
    }
    let target = format!(
        "{}{}",
        state.backend,
        request
            .uri()
            .path_and_query()
            .map(|p| p.as_str())
            .unwrap_or("/")
    );
    let method = request.method().clone();
    let content_type = request.headers().get(header::CONTENT_TYPE).cloned();
    let body = match tokio::time::timeout(
        Duration::from_secs(30),
        to_bytes(request.into_body(), 16 * 1024 * 1024),
    )
    .await
    {
        Ok(Ok(value)) => value,
        Ok(Err(_)) => {
            return response(
                StatusCode::PAYLOAD_TOO_LARGE,
                r#"{"error":{"message":"Request exceeds 16 MiB","type":"invalid_request_error"}}"#,
            )
        }
        Err(_) => {
            return response(
                StatusCode::REQUEST_TIMEOUT,
                r#"{"error":{"message":"Request body timed out","type":"invalid_request_error"}}"#,
            )
        }
    };
    let mut upstream = state.client.request(method, target).body(body);
    if let Some(value) = content_type {
        upstream = upstream.header(header::CONTENT_TYPE, value);
    }
    match upstream.send().await {
        Ok(upstream) => {
            let mut output = Response::builder()
                .status(upstream.status())
                .header(header::CACHE_CONTROL, "no-store");
            if let Some(value) = upstream.headers().get(header::CONTENT_TYPE) {
                output = output.header(header::CONTENT_TYPE, value);
            }
            output
                .body(Body::from_stream(upstream.bytes_stream()))
                .unwrap()
        }
        Err(_) => response(
            StatusCode::BAD_GATEWAY,
            r#"{"error":{"message":"Local runner unavailable","type":"server_error"}}"#,
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use futures_util::StreamExt;
    #[test]
    fn inference_allowlist_excludes_administration_and_encoded_routes() {
        assert!(allowed(&Method::POST, "/v1/chat/completions"));
        for path in [
            "/models/load",
            "/models/unload",
            "/props",
            "/slots",
            "/metrics",
            "/v1/../models/load",
            "/v1/%2e%2e/models/load",
        ] {
            assert!(!allowed(&Method::POST, path));
        }
        for address in [
            "127.0.0.1",
            "192.168.1.2",
            "10.0.0.2",
            "172.16.1.2",
            "::1",
            "fd00::1",
            "::ffff:192.168.1.2",
        ] {
            assert!(private_peer(address.parse().unwrap()), "{address}");
        }
        for address in ["8.8.8.8", "172.32.0.1", "192.0.2.1", "2606:4700::1111"] {
            assert!(!private_peer(address.parse().unwrap()), "{address}");
        }
    }
    #[tokio::test]
    async fn remote_tunnel_is_loopback_only_without_api_keys_and_switchable() {
        let _isolation = TEST_GATEWAY_LOCK.lock().await;
        let root = std::env::temp_dir().join(format!("ld-ssh-live-{}", uuid::Uuid::new_v4()));
        let state = CoreState::new(root.join("data"), root.join("resources")).unwrap();
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let backend = listener.local_addr().unwrap();
        let backend_task = tokio::spawn(async move {
            axum::serve(
                listener,
                Router::new().fallback(any(|request: Request<Body>| async move {
                    assert!(!request.headers().contains_key(header::AUTHORIZATION));
                    if request.uri().path() == "/v1/chat/completions" {
                        let stream = futures_util::stream::once(async {
                            Ok::<_, std::convert::Infallible>("data: first\n\n")
                        }).chain(futures_util::stream::pending());
                        return Response::new(Body::from_stream(stream));
                    }
                    Response::new(Body::from(r#"{"data":[]}"#))
                })),
            )
            .await
            .unwrap();
        });
        let port = std::net::TcpListener::bind("127.0.0.1:0")
            .unwrap()
            .local_addr()
            .unwrap()
            .port();
        let mut command = std::process::Command::new(std::env::current_exe().unwrap());
        command
            .args([
                "--exact",
                "remote::tests::owned_probe_child_keeps_lifetime_for_tls_check",
                "--nocapture",
            ])
            .env("H_STUDIO_REMOTE_PROBE_CHILD", "owned-tls-probe")
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null());
        #[cfg(unix)]
        {
            use std::os::unix::process::CommandExt;
            command.process_group(0);
        }
        {
            let mut runner = state.runner.lock().unwrap();
            runner.child = Some(command.spawn().unwrap());
            runner.endpoint = Some(format!("http://{backend}"));
        }
        state.settings.lock().unwrap().ssh_access.port = port;
        sync_http(&state, true).await.unwrap();
        assert!(std::net::TcpListener::bind(("127.0.0.1", port)).is_ok());
        state.settings.lock().unwrap().ssh_access.enabled = true;
        sync_http(&state, true).await.unwrap();
        assert_eq!(
            SSH_GATEWAY
                .get()
                .unwrap()
                .lock()
                .await
                .as_ref()
                .unwrap()
                .bind_address,
            "127.0.0.1"
        );
        let client = reqwest::Client::builder().no_proxy().build().unwrap();
        let url = format!("http://127.0.0.1:{port}");
        // A normal OpenAI-compatible client may omit Authorization or send
        // a dummy key. Neither is forwarded to the private inference engine.
        for key in [None, Some("local")] {
            let mut request = client.get(format!("{url}/v1/models"));
            if let Some(key) = key { request = request.bearer_auth(key); }
            assert_eq!(request.send().await.unwrap().status(), StatusCode::OK);
        }
        assert_eq!(client.post(format!("{url}/admin")).send().await.unwrap().status(), StatusCode::NOT_FOUND);
        assert_eq!(client.get(format!("{url}/v1/models")).header("Origin", "http://example.com").send().await.unwrap().status(), StatusCode::FORBIDDEN);
        let mut stream = client.post(format!("{url}/v1/chat/completions"))
            .send().await.unwrap().bytes_stream();
        assert!(stream.next().await.unwrap().is_ok());
        state.settings.lock().unwrap().ssh_access.enabled = false;
        sync_http(&state, true).await.unwrap();
        let stopped = tokio::time::timeout(Duration::from_secs(2), stream.next()).await.unwrap();
        assert!(stopped.is_none() || stopped.unwrap().is_err());
        assert!(std::net::TcpListener::bind(("127.0.0.1", port)).is_ok());
        state.settings.lock().unwrap().ssh_access.enabled = true;
        sync_http(&state, true).await.unwrap();
        state.stop_runner().unwrap();
        sync_http(&state, true).await.unwrap();
        assert!(std::net::TcpListener::bind(("127.0.0.1", port)).is_ok());
        backend_task.abort();
        drop(state);
        std::fs::remove_dir_all(root).unwrap();
    }
    #[tokio::test]
    async fn lan_http_authenticates_streams_rotates_and_stops_with_runner() {
        let _isolation = TEST_GATEWAY_LOCK.lock().await;
        assert!(!private_peer("8.8.8.8".parse().unwrap()));
        let root = std::env::temp_dir().join(format!("ld-lan-live-{}", uuid::Uuid::new_v4()));
        let state = CoreState::new(root.join("data"), root.join("resources")).unwrap();
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let backend = listener.local_addr().unwrap();
        let backend_task = tokio::spawn(async move {
            let app = Router::new().fallback(any(|request: Request<Body>| async move {
                assert!(!request.headers().contains_key(header::AUTHORIZATION));
                if request.uri().path() == "/v1/models" {
                    Response::new(Body::from(r#"{"data":[{"id":"test"}]}"#))
                } else {
                    Response::builder()
                        .header(header::CONTENT_TYPE, "text/event-stream")
                        .body(Body::from("data: {\"choices\":[]}\n\ndata: [DONE]\n\n"))
                        .unwrap()
                }
            }));
            axum::serve(listener, app).await.unwrap();
        });
        let port = std::net::TcpListener::bind("127.0.0.1:0")
            .unwrap()
            .local_addr()
            .unwrap()
            .port();
        {
            let mut settings = state.settings.lock().unwrap();
            settings.lan_access.enabled = true;
            settings.lan_access.bind_address = "127.0.0.1".into();
            settings.lan_access.port = port;
        }
        let mut command = std::process::Command::new(std::env::current_exe().unwrap());
        command
            .args([
                "--exact",
                "remote::tests::owned_probe_child_keeps_lifetime_for_tls_check",
                "--nocapture",
            ])
            .env("H_STUDIO_REMOTE_PROBE_CHILD", "owned-tls-probe")
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null());
        #[cfg(unix)]
        {
            use std::os::unix::process::CommandExt;
            command.process_group(0);
        }
        let child = command.spawn().unwrap();
        {
            let mut runner = state.runner.lock().unwrap();
            runner.child = Some(child);
            runner.endpoint = Some(format!("http://{backend}"));
        }
        sync(&state).await.unwrap();
        assert!(lan_status(&state).await.running);
        let client = reqwest::Client::builder().no_proxy().build().unwrap();
        let url = format!("http://127.0.0.1:{port}");
        let key = reveal_key(&state).await.unwrap();
        let https_only = crate::api_keys::issue(
            &state.data_dir,
            crate::api_keys::ApiKeyScope::Https,
            "Remote harness".into(),
            None,
        )
        .unwrap();
        assert_eq!(
            client
                .get(format!("{url}/v1/models"))
                .bearer_auth(&https_only.secret)
                .send()
                .await
                .unwrap()
                .status(),
            StatusCode::UNAUTHORIZED
        );
        let issued = crate::api_keys::issue(
            &state.data_dir,
            crate::api_keys::ApiKeyScope::Lan,
            "Harness".into(),
            None,
        )
        .unwrap();
        assert_eq!(
            client
                .get(format!("{url}/v1/models"))
                .bearer_auth(&issued.secret)
                .send()
                .await
                .unwrap()
                .status(),
            StatusCode::OK
        );
        let rotated = crate::api_keys::issue(
            &state.data_dir,
            crate::api_keys::ApiKeyScope::Lan,
            "Harness".into(),
            Some(issued.key.id.clone()),
        )
        .unwrap();
        assert_eq!(
            client
                .get(format!("{url}/v1/models"))
                .bearer_auth(&issued.secret)
                .send()
                .await
                .unwrap()
                .status(),
            StatusCode::UNAUTHORIZED
        );
        assert_eq!(
            client
                .get(format!("{url}/v1/models"))
                .bearer_auth(&rotated.secret)
                .send()
                .await
                .unwrap()
                .status(),
            StatusCode::OK
        );
        crate::api_keys::revoke(
            &state.data_dir,
            crate::api_keys::ApiKeyScope::Lan,
            &rotated.key.id,
        )
        .unwrap();
        assert_eq!(
            client
                .get(format!("{url}/v1/models"))
                .bearer_auth(&rotated.secret)
                .send()
                .await
                .unwrap()
                .status(),
            StatusCode::UNAUTHORIZED
        );
        assert_eq!(
            client
                .get(format!("{url}/v1/models"))
                .send()
                .await
                .unwrap()
                .status(),
            StatusCode::UNAUTHORIZED
        );
        assert_eq!(
            client
                .get(format!("{url}/v1/models"))
                .bearer_auth(&key)
                .send()
                .await
                .unwrap()
                .status(),
            StatusCode::OK
        );
        assert_eq!(
            client
                .get(format!("{url}/slots"))
                .bearer_auth(&key)
                .send()
                .await
                .unwrap()
                .status(),
            StatusCode::NOT_FOUND
        );
        assert_eq!(
            client
                .get(format!("{url}/v1/models"))
                .bearer_auth(&key)
                .header(header::ORIGIN, "https://example.org")
                .send()
                .await
                .unwrap()
                .status(),
            StatusCode::FORBIDDEN
        );
        let streamed = client
            .post(format!("{url}/v1/chat/completions"))
            .bearer_auth(&key)
            .body("{}")
            .send()
            .await
            .unwrap();
        assert_eq!(
            streamed.headers()[header::CONTENT_TYPE],
            "text/event-stream"
        );
        assert!(streamed.text().await.unwrap().contains("[DONE]"));
        let next = rotate_key(&state).await.unwrap();
        assert_ne!(key, next);
        assert_eq!(
            client
                .get(format!("{url}/v1/models"))
                .bearer_auth(&key)
                .send()
                .await
                .unwrap()
                .status(),
            StatusCode::UNAUTHORIZED
        );
        assert_eq!(
            client
                .get(format!("{url}/v1/models"))
                .bearer_auth(&next)
                .send()
                .await
                .unwrap()
                .status(),
            StatusCode::OK
        );
        state.settings.lock().unwrap().lan_access.enabled = false;
        sync(&state).await.unwrap();
        assert!(!lan_status(&state).await.running);
        state.settings.lock().unwrap().lan_access.enabled = true;
        sync(&state).await.unwrap();
        assert!(lan_status(&state).await.running);
        state.stop_runner().unwrap();
        sync(&state).await.unwrap();
        assert!(!lan_status(&state).await.running);
        backend_task.abort();
        drop(state);
        fs::remove_dir_all(root).unwrap();
    }

    #[tokio::test]
    async fn lan_listener_stays_closed_without_a_runner() {
        let _isolation = TEST_GATEWAY_LOCK.lock().await;
        let directory = std::env::temp_dir().join(format!("ld-no-http-{}", uuid::Uuid::new_v4()));
        let state = CoreState::new(directory.clone(), directory.join("resources")).unwrap();
        // Simulate stale in-memory settings that bypass the on-disk migration.
        let port = std::net::TcpListener::bind("127.0.0.1:0")
            .unwrap()
            .local_addr()
            .unwrap()
            .port();
        {
            let mut settings = state.settings.lock().unwrap();
            settings.lan_access.enabled = true;
            settings.lan_access.bind_address = "127.0.0.1".into();
            settings.lan_access.port = port;
        }
        sync(&state).await.unwrap();
        let status = lan_status(&state).await;
        assert!(!status.running && status.configured);
        assert!(status.url.is_none());
        assert!(check(&state, "lan")
            .await
            .unwrap_err()
            .contains("Only HTTPS"));
        let proof =
            std::net::TcpListener::bind(("127.0.0.1", port)).expect("legacy HTTP port was opened");
        drop(proof);
        drop(state);
        fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn preferred_network_address_uses_the_route_but_keeps_lan_ahead_of_overlay_vpn() {
        let addresses = vec![
            "100.64.12.5".into(),
            "192.168.1.42".into(),
            "10.0.0.9".into(),
        ];
        assert_eq!(
            preferred_network_address(&addresses, Some("192.168.1.42".parse().unwrap())).as_deref(),
            Some("192.168.1.42")
        );
        assert_eq!(
            preferred_network_address(&addresses, Some("100.64.12.5".parse().unwrap())).as_deref(),
            Some("10.0.0.9")
        );
        assert_eq!(
            preferred_network_address(&addresses, None).as_deref(),
            Some("10.0.0.9")
        );
        assert_eq!(
            preferred_network_address(&addresses, Some("192.168.50.1".parse().unwrap())).as_deref(),
            Some("10.0.0.9"),
            "An unlisted route source is never advertised"
        );
        assert_eq!(
            preferred_network_address(
                &["100.64.12.5".into()],
                Some("100.64.12.5".parse().unwrap())
            )
            .as_deref(),
            Some("100.64.12.5")
        );
        assert_eq!(
            preferred_network_address(&[], Some("192.168.1.42".parse().unwrap())),
            None
        );
        assert_eq!(
            preferred_network_address(&["8.8.8.8".into(), "127.0.0.1".into(), "bad".into()], None),
            None
        );
    }

    #[test]
    fn managed_leaf_covers_discovered_network_names_and_renews_without_replacing_ca() {
        let directory =
            std::env::temp_dir().join(format!("ld-network-cert-{}", uuid::Uuid::new_v4()));
        let configuration = RemoteAccessSettings {
            advertised_host: "models.example.invalid".into(),
            ..Default::default()
        };
        let first_addresses = vec!["192.168.1.42".into(), "100.64.12.5".into()];
        let first =
            certificates_with_addresses(&directory, &configuration, &first_addresses).unwrap();
        let ca = first.ca.clone().unwrap();
        let pem = fs::read(&first.certificate).unwrap();
        let candidates = certificate_names(&configuration, &first_addresses);
        assert_eq!(covered_addresses(&pem, &candidates), candidates);
        assert!(!certificate_matches(
            &leaf_der(std::str::from_utf8(&pem).unwrap()).unwrap(),
            "192.168.1.18"
        ));
        let reused =
            certificates_with_addresses(&directory, &configuration, &first_addresses).unwrap();
        assert_eq!(pem, fs::read(&reused.certificate).unwrap());
        let next_addresses = vec!["192.168.1.18".into(), "100.64.12.5".into()];
        let next =
            certificates_with_addresses(&directory, &configuration, &next_addresses).unwrap();
        assert_eq!(next.ca.as_deref(), Some(ca.as_str()));
        let next_pem = fs::read(&next.certificate).unwrap();
        assert_ne!(pem, next_pem);
        let next_der = leaf_der(std::str::from_utf8(&next_pem).unwrap()).unwrap();
        assert!(certificate_matches(&next_der, "192.168.1.18"));
        assert!(!certificate_matches(&next_der, "192.168.1.42"));
        assert!(discovered_address("100.64.12.5".parse().unwrap()));
        assert!(
            !private_peer("100.64.12.5".parse().unwrap()),
            "Discovery must not relax plaintext/private peer policy"
        );
        assert!(!discovered_address("8.8.8.8".parse().unwrap()));
        fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn local_ca_survives_host_changes_and_keys_are_not_in_status() {
        let directory =
            std::env::temp_dir().join(format!("h-studio-remote-{}", uuid::Uuid::new_v4()));
        let mut configuration = RemoteAccessSettings {
            advertised_host: "localhost".into(),
            ..Default::default()
        };
        let first = certificates(&directory, &configuration).unwrap();
        let ca = fs::read(remote_dir(&directory).join("ca.pem")).unwrap();
        let fingerprint = pem_fingerprint(&fs::read_to_string(first.certificate).unwrap());
        let key = secret(&directory, false).unwrap();
        assert_eq!(key, secret(&directory, false).unwrap());
        assert_ne!(key, secret(&directory, true).unwrap());
        configuration.advertised_host = "192.0.2.42".into();
        let second = certificates(&directory, &configuration).unwrap();
        assert_eq!(ca, fs::read(remote_dir(&directory).join("ca.pem")).unwrap());
        assert_ne!(
            fingerprint,
            pem_fingerprint(&fs::read_to_string(second.certificate).unwrap())
        );
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(
                fs::metadata(remote_dir(&directory).join("self-check-key"))
                    .unwrap()
                    .permissions()
                    .mode()
                    & 0o777,
                0o600
            );
        }
        fs::remove_dir_all(directory).unwrap();
    }

    // A portable child owned exclusively by the test runner. Normal test runs
    // return immediately; a spawned fixture blocks on its private stdin pipe.
    #[test]
    fn owned_probe_child_keeps_lifetime_for_tls_check() {
        if std::env::var_os("H_STUDIO_REMOTE_PROBE_CHILD").as_deref()
            != Some(std::ffi::OsStr::new("owned-tls-probe"))
        {
            return;
        }
        use std::io::Read;
        let _ = std::io::stdin().read_to_end(&mut vec![]);
    }

    #[tokio::test]
    async fn custom_tls_self_check_uses_the_served_public_identity_without_exporting_it_as_a_ca() {
        let _isolation = TEST_GATEWAY_LOCK.lock().await;
        let _ = rustls::crypto::ring::default_provider().install_default();
        for (include_issuer, expired) in [
            (None, false),
            (Some(true), false),
            (Some(false), false),
            (None, true),
        ] {
            let root =
                std::env::temp_dir().join(format!("ld-custom-probe-{}", uuid::Uuid::new_v4()));
            fs::create_dir_all(&root).unwrap();
            let key = KeyPair::generate().unwrap();
            let mut parameters =
                CertificateParams::new(vec!["models.custom.invalid".into()]).unwrap();
            parameters.extended_key_usages = vec![ExtendedKeyUsagePurpose::ServerAuth];
            parameters.key_usages = vec![KeyUsagePurpose::DigitalSignature];
            if expired {
                parameters.not_before = time::OffsetDateTime::now_utc() - time::Duration::days(3);
                parameters.not_after = time::OffsetDateTime::now_utc() - time::Duration::days(1);
            }
            let pem = if let Some(include) = include_issuer {
                let ca_key = KeyPair::generate().unwrap();
                let mut ca_parameters = CertificateParams::new(vec![]).unwrap();
                ca_parameters
                    .distinguished_name
                    .push(DnType::CommonName, "Private test CA");
                ca_parameters.is_ca = IsCa::Ca(BasicConstraints::Unconstrained);
                ca_parameters.key_usages =
                    vec![KeyUsagePurpose::KeyCertSign, KeyUsagePurpose::CrlSign];
                let ca = ca_parameters.self_signed(&ca_key).unwrap();
                let ca_pem = ca.pem();
                let issuer = Issuer::from_ca_cert_pem(&ca_pem, ca_key).unwrap();
                let leaf = parameters.signed_by(&key, &issuer).unwrap();
                if include {
                    leaf.pem() + &ca_pem
                } else {
                    leaf.pem()
                }
            } else {
                parameters.self_signed(&key).unwrap().pem()
            };
            let certificate = root.join("custom.pem");
            let private_key = root.join("private.pem");
            fs::write(&certificate, &pem).unwrap();
            fs::write(&private_key, key.serialize_pem()).unwrap();
            let backend = Router::new().fallback(any(|request: Request<Body>| async move {
                assert!(!request.headers().contains_key(header::AUTHORIZATION));
                Response::new(Body::from(if request.uri().path() == "/v1/models" {
                    r#"{"data":[{"id":"custom"}]}"#
                } else {
                    r#"{"status":"ok"}"#
                }))
            }));
            let backend_listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            let backend_address = backend_listener.local_addr().unwrap();
            let backend_task =
                tokio::spawn(async move { axum::serve(backend_listener, backend).await.unwrap() });
            let state = CoreState::new(root.join("data"), root.join("resources")).unwrap();
            let port = std::net::TcpListener::bind("127.0.0.1:0")
                .unwrap()
                .local_addr()
                .unwrap()
                .port();
            {
                let mut settings = state.settings.lock().unwrap();
                settings.remote_access = RemoteAccessSettings {
                    enabled: true,
                    bind_address: "127.0.0.1".into(),
                    port,
                    advertised_host: "models.custom.invalid".into(),
                    certificate_path: certificate.to_string_lossy().into_owned(),
                    private_key_path: private_key.to_string_lossy().into_owned(),
                };
            }
            {
                let mut command = std::process::Command::new(std::env::current_exe().unwrap());
                command
                    .args([
                        "--exact",
                        "remote::tests::owned_probe_child_keeps_lifetime_for_tls_check",
                        "--nocapture",
                    ])
                    .env("H_STUDIO_REMOTE_PROBE_CHILD", "owned-tls-probe")
                    .stdin(std::process::Stdio::piped())
                    .stdout(std::process::Stdio::null())
                    .stderr(std::process::Stdio::null());
                #[cfg(unix)]
                {
                    use std::os::unix::process::CommandExt;
                    command.process_group(0);
                }
                #[cfg(windows)]
                {
                    use std::os::windows::process::CommandExt;
                    command.creation_flags(0x08000000);
                }
                let child = command.spawn().unwrap();
                let mut runner = state.runner.lock().unwrap();
                runner.child = Some(child);
                runner.endpoint = Some(format!("http://{backend_address}"));
            }
            let live = sync_https_with_settings(&state, state.settings_snapshot().unwrap())
                .await
                .unwrap();
            assert!(live.running && live.ca_certificate.is_none());
            assert_eq!(
                live.covered_addresses,
                vec!["models.custom.invalid".to_owned()]
            );
            assert_eq!(live.bind_address.as_deref(), Some("127.0.0.1"));
            assert_eq!(live.port, Some(port));
            let initial = check(&state, "https").await.unwrap();
            if expired || include_issuer == Some(false) {
                assert!(
                    initial.error.is_some()
                        && !initial.authentication_valid
                        && !initial.upstream_ready,
                    "Invalid or incomplete trust must never pass: {initial:?}"
                );
                if !expired {
                    assert!(initial
                        .error
                        .as_ref()
                        .unwrap()
                        .contains("include issuer certificates"));
                }
                state.stop_runner().unwrap();
                sync_https_with_settings(&state, state.settings_snapshot().unwrap())
                    .await
                    .unwrap();
                backend_task.abort();
                drop(state);
                fs::remove_dir_all(root).unwrap();
                continue;
            }
            assert!(initial.error.is_none() && initial.listener_ready && initial.tls_trusted == Some(true)
                && initial.advertised_host_matches == Some(true) && initial.authentication_valid && initial.upstream_ready,
                "Custom identity (issuer included: {include_issuer:?}) failed its own valid TLS check: {initial:?}");
            assert_eq!(initial.external_reachability, "not-tested");
            // Clients do not gain trust merely because the server's own probe
            // trusts its configured identity.
            assert!(reqwest::Client::builder()
                .no_proxy()
                .resolve(
                    "models.custom.invalid",
                    SocketAddr::from(([127, 0, 0, 1], port))
                )
                .build()
                .unwrap()
                .get(format!("https://models.custom.invalid:{port}/v1/models"))
                .send()
                .await
                .is_err());
            // Replacing files without restarting must not alter probe trust or
            // the served fingerprint, and must not expose a private key.
            fs::write(&certificate, "a replacement pending restart").unwrap();
            fs::write(&private_key, "a private replacement pending restart").unwrap();
            let repeated = check(&state, "https").await.unwrap();
            assert!(
                repeated.error.is_none() && repeated.authentication_valid,
                "{repeated:?}"
            );
            let current = status(&state).await;
            assert_eq!(
                current.certificate_fingerprint,
                live.certificate_fingerprint
            );
            assert!(current.ca_certificate.is_none());
            assert_eq!(current.covered_addresses, live.covered_addresses);
            assert_eq!(current.url, live.url);
            assert!(!serde_json::to_string(&current)
                .unwrap()
                .contains("PRIVATE KEY"));
            state.settings.lock().unwrap().remote_access.advertised_host = "wrong.invalid".into();
            assert_eq!(
                status(&state).await.url,
                live.url,
                "Status must retain the loaded listener URL until restart"
            );
            assert_eq!(
                status(&state).await.covered_addresses,
                live.covered_addresses
            );
            let wrong = check(&state, "https").await.unwrap();
            assert_eq!(wrong.advertised_host_matches, Some(false));
            assert!(!wrong.authentication_valid && wrong.error.is_some());
            // Normal runtime synchronization retires even an already running
            // legacy listener while preserving its credential/certificate files.
            let retired = sync(&state).await.unwrap();
            assert!(!retired.running && !retired.configured);
            assert!(std::net::TcpListener::bind(("127.0.0.1", port)).is_ok());
            assert_eq!(
                fs::read_to_string(&certificate).unwrap(),
                "a replacement pending restart"
            );
            assert_eq!(
                fs::read_to_string(&private_key).unwrap(),
                "a private replacement pending restart"
            );
            state.stop_runner().unwrap();
            sync_https_with_settings(&state, state.settings_snapshot().unwrap())
                .await
                .unwrap();
            backend_task.abort();
            drop(state);
            fs::remove_dir_all(root).unwrap();
        }
    }

    #[tokio::test]
    async fn real_https_requires_trust_and_key_streams_and_rotates_credentials() {
        let _isolation = TEST_GATEWAY_LOCK.lock().await;
        let _ = rustls::crypto::ring::default_provider().install_default();
        let directory =
            std::env::temp_dir().join(format!("h-studio-tls-{}", uuid::Uuid::new_v4()));
        let configuration = RemoteAccessSettings {
            advertised_host: "localhost".into(),
            ..Default::default()
        };
        let identity = certificates(&directory, &configuration).unwrap();
        let identity_fingerprint =
            pem_fingerprint(&fs::read_to_string(&identity.certificate).unwrap());
        let key = secret(&directory, false).unwrap();
        let tail = Arc::new(tokio::sync::Notify::new());
        let tail_handler = tail.clone();
        let backend = Router::new().fallback(any(move |request: Request<Body>| {
            let tail = tail_handler.clone();
            async move {
                assert!(
                    !request.headers().contains_key(header::AUTHORIZATION),
                    "Remote credential leaked to inference engine"
                );
                if request.uri().path() == "/v1/models" {
                    return Response::new(Body::from(
                        r#"{"data":[{"id":"first"},{"id":"second"}]}"#,
                    ));
                }
                let first = futures_util::stream::once(async {
                    Ok::<_, std::io::Error>("data: first\n\n")
                });
                let last = futures_util::stream::once(async move {
                    tail.notified().await;
                    Ok::<_, std::io::Error>("data: [DONE]\n\n")
                });
                Response::builder()
                    .header(header::CONTENT_TYPE, "text/event-stream")
                    .body(Body::from_stream(first.chain(last)))
                    .unwrap()
            }
        }));
        let backend_listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let backend_address = backend_listener.local_addr().unwrap();
        let backend_task =
            tokio::spawn(async move { axum::serve(backend_listener, backend).await.unwrap() });
        let token = Arc::new(RwLock::new(key.clone()));
        let data = Gateway {
            scope: Some(crate::api_keys::ApiKeyScope::Https),
            data_dir: directory.clone(),
            backend: format!("http://{backend_address}"),
            token: token.clone(),
            client: reqwest::Client::new(),
        };
        let app = Router::new().fallback(any(proxy)).with_state(data);
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let address = listener.local_addr().unwrap();
        let tls = axum_server::tls_rustls::RustlsConfig::from_pem_file(
            &identity.certificate,
            &identity.private_key,
        )
        .await
        .unwrap();
        let handle = axum_server::Handle::new();
        let task_handle = handle.clone();
        let task = tokio::spawn(async move {
            axum_server::from_tcp_rustls(listener, tls)
                .unwrap()
                .handle(task_handle)
                .serve(app.into_make_service())
                .await
                .unwrap();
        });
        *gateway().lock().await = Some(Running {
            signature: "test".into(),
            handle,
            task,
            token,
            certificate_fingerprint: identity_fingerprint.clone(),
            probe_trust: reqwest::Certificate::from_pem_bundle(
                identity.ca.as_ref().unwrap().as_bytes(),
            )
            .unwrap(),
            ca_certificate: identity.ca,
            covered_addresses: vec!["localhost".into(), "127.0.0.1".into()],
            url: Some(format!("https://localhost:{}/v1", address.port())),
            bind_address: address.ip().to_string(),
            port: address.port(),
        });
        let ca = fs::read(remote_dir(&directory).join("ca.pem")).unwrap();
        let client = reqwest::Client::builder()
            .add_root_certificate(reqwest::Certificate::from_pem(&ca).unwrap())
            .timeout(Duration::from_secs(10))
            .build()
            .unwrap();
        let base = format!("https://localhost:{}", address.port());
        let lan_only = crate::api_keys::issue(
            &directory,
            crate::api_keys::ApiKeyScope::Lan,
            "LAN harness".into(),
            None,
        )
        .unwrap();
        let https_only = crate::api_keys::issue(
            &directory,
            crate::api_keys::ApiKeyScope::Https,
            "Remote harness".into(),
            None,
        )
        .unwrap();
        assert_eq!(
            client
                .get(format!("{base}/v1/models"))
                .bearer_auth(&lan_only.secret)
                .send()
                .await
                .unwrap()
                .status(),
            StatusCode::UNAUTHORIZED
        );
        assert_eq!(
            client
                .get(format!("{base}/v1/models"))
                .bearer_auth(&https_only.secret)
                .send()
                .await
                .unwrap()
                .status(),
            StatusCode::OK
        );
        assert!(
            reqwest::Client::new()
                .get(format!("{base}/v1/models"))
                .send()
                .await
                .is_err(),
            "Untrusted local CA accepted"
        );
        assert_eq!(
            client
                .get(format!("{base}/v1/models"))
                .send()
                .await
                .unwrap()
                .status(),
            StatusCode::UNAUTHORIZED
        );
        assert_eq!(
            client
                .get(format!("{base}/v1/models"))
                .bearer_auth("invalid")
                .send()
                .await
                .unwrap()
                .status(),
            StatusCode::UNAUTHORIZED
        );
        assert_eq!(
            client
                .post(format!("{base}/models/load"))
                .bearer_auth(&key)
                .send()
                .await
                .unwrap()
                .status(),
            StatusCode::NOT_FOUND
        );
        let catalog: serde_json::Value = client
            .get(format!("{base}/v1/models"))
            .bearer_auth(&key)
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(catalog["data"].as_array().unwrap().len(), 2);
        let output = client
            .post(format!("{base}/v1/chat/completions"))
            .bearer_auth(&key)
            .json(&serde_json::json!({"stream":true}))
            .send()
            .await
            .unwrap();
        assert_eq!(
            output.headers().get(header::CONTENT_TYPE).unwrap(),
            "text/event-stream"
        );
        let mut stream = output.bytes_stream();
        let first = tokio::time::timeout(Duration::from_secs(5), stream.next())
            .await
            .unwrap()
            .unwrap()
            .unwrap();
        assert_eq!(
            &first[..],
            b"data: first\n\n",
            "Gateway buffered an unfinished response"
        );
        tail.notify_one();
        assert_eq!(
            &stream.next().await.unwrap().unwrap()[..],
            b"data: [DONE]\n\n"
        );
        let state = CoreState::new(directory.clone(), directory.join("resources")).unwrap();
        let rotated = rotate_key(&state).await.unwrap();
        assert_ne!(rotated, key);
        assert_eq!(
            client
                .get(format!("{base}/v1/models"))
                .bearer_auth(&key)
                .send()
                .await
                .unwrap()
                .status(),
            StatusCode::UNAUTHORIZED
        );
        assert_eq!(
            client
                .get(format!("{base}/v1/models"))
                .bearer_auth(&rotated)
                .send()
                .await
                .unwrap()
                .status(),
            StatusCode::OK
        );
        let status_json = serde_json::to_string(&status(&state).await).unwrap();
        assert!(!status_json.contains(&key) && !status_json.contains(&rotated));
        fs::write(
            &identity.certificate,
            "replaced certificate pending restart",
        )
        .unwrap();
        assert_eq!(
            status(&state).await.certificate_fingerprint,
            identity_fingerprint,
            "Status must report the certificate actually served, not a replacement on disk"
        );
        if let Some(running) = gateway().lock().await.take() {
            running.handle.shutdown();
            running.task.await.unwrap();
        }
        backend_task.abort();
        drop(state);
        fs::remove_dir_all(directory).unwrap();
    }
}
