//! Outbound proxy preferences shared by ClaudeSwitch's own online actions (GUI key checks,
//! model lists, update checks, Tools `latest` release metadata checks and the explicit
//! connectivity test; CLI `models` / `check` / `tools status`). The official Claude Code
//! installer runs as Anthropic's own PowerShell process and keeps its own network settings.
//! These preferences do not configure Claude Code or its environment.
//!
//! Two explicit proxy schemes are supported: SOCKS5 (RFC 1928, optionally RFC 1929
//! username/password) and HTTP proxies (plain HTTP forwarding or HTTPS within a CONNECT
//! tunnel, optionally Basic authentication). WinHTTP has no SOCKS5 client, so explicit routes
//! share ureq + rustls on every platform. An enabled configuration is always explicit: it
//! never falls back to environment or system proxy settings. Disabling the switch means a
//! direct connection.
//!
//! The password only ever lives in memory and in the CurrentUser DPAPI-protected
//! `proxy.dat` beside `state.dat` on Windows (0600 plaintext JSON on Unix, matching vault).
//! It is never logged, returned by a test result, or placed in prefs.json.

use std::fmt;
use std::fs::{self, File};
use std::io::Read as _;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use base64::engine::general_purpose::STANDARD;
use base64::Engine as _;
use serde::{Deserialize, Serialize};
use zeroize::Zeroizing;

/// Small HTTPS endpoint requested only by the explicit "Test proxy" action. Any HTTP response
/// proves the proxy handshake, authentication and TLS tunnel worked.
pub const TEST_URL: &str = "https://api.github.com/zen";
pub const TEST_TIMEOUT: Duration = Duration::from_secs(15);
pub const PROXY_FILE_NAME: &str = "proxy.dat";

const MAX_HOST_BYTES: usize = 253;
const MAX_CREDENTIAL_BYTES: usize = 255;
const MAX_PROXY_PLAINTEXT_BYTES: usize = 16 * 1024;
const MAX_PROXY_FILE_BYTES: usize = 128 * 1024;

#[cfg(windows)]
const PROXY_MAGIC: &[u8; 8] = b"CLSWPRX1";
#[cfg(windows)]
const PROXY_VERSION: u32 = 1;
#[cfg(windows)]
const PROXY_HEADER_LEN: usize = 12;
#[cfg(windows)]
const PROXY_DPAPI_ENTROPY: &[u8] = b"claude-switch.proxy.dpapi.v1";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ProxyScheme {
    Socks5,
    Http,
}

impl ProxyScheme {
    pub fn url_scheme(self) -> &'static str {
        match self {
            Self::Socks5 => "socks5",
            Self::Http => "http",
        }
    }
}

impl Default for ProxyScheme {
    fn default() -> Self {
        // HTTP/HTTPS is accepted by nearly every local mixed proxy, including Clash/Mihomo.
        Self::Http
    }
}

#[derive(Clone, PartialEq, Eq)]
pub struct ProxyConfig {
    pub enabled: bool,
    pub scheme: ProxyScheme,
    pub host: String,
    pub port: u16,
    /// Both username and password must be non-empty for authentication to be enabled.
    pub username: String,
    pub password: String,
}

impl Default for ProxyConfig {
    fn default() -> Self {
        Self {
            // Opt-in only, with no endpoint baked in: a fresh install connects directly and
            // the user supplies scheme, address and port when they turn the proxy on.
            enabled: false,
            scheme: ProxyScheme::default(),
            host: String::new(),
            port: 0,
            username: String::new(),
            password: String::new(),
        }
    }
}

impl fmt::Debug for ProxyConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ProxyConfig")
            .field("enabled", &self.enabled)
            .field("scheme", &self.scheme)
            .field("host", &self.host)
            .field("port", &self.port)
            .field("username", &self.username)
            .field("password", &if self.password.is_empty() { "<empty>" } else { "<redacted>" })
            .finish()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProxyConfigError {
    HostEmpty,
    HostInvalid,
    PortInvalid,
    CredentialsPartial,
    CredentialsInvalid,
    CredentialsTooLong,
}

impl fmt::Display for ProxyConfigError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let text = match self {
            Self::HostEmpty => "代理地址不能为空",
            Self::HostInvalid => "代理地址格式无效：请填写主机名或 IPv4 地址（不含协议和端口）",
            Self::PortInvalid => "代理端口无效：必须在 1 到 65535 之间",
            Self::CredentialsPartial => "代理用户名和密码必须同时填写，或同时留空",
            Self::CredentialsInvalid => "代理用户名或密码包含不支持的字符",
            Self::CredentialsTooLong => "代理用户名和密码各不能超过 255 字节",
        };
        f.write_str(text)
    }
}

/// Fully validated, normalized proxy endpoint. Only constructed by [`ProxyConfig::validate`].
#[derive(Clone, PartialEq, Eq)]
pub struct ValidatedProxy {
    scheme: ProxyScheme,
    host: String,
    port: u16,
    username: Option<String>,
    password: Option<String>,
}

impl fmt::Debug for ValidatedProxy {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ValidatedProxy")
            .field("scheme", &self.scheme)
            .field("host", &self.host)
            .field("port", &self.port)
            .field("authenticated", &self.username.is_some())
            .finish()
    }
}

impl ValidatedProxy {
    pub fn scheme(&self) -> ProxyScheme {
        self.scheme
    }

    pub fn host(&self) -> &str {
        &self.host
    }

    pub fn port(&self) -> u16 {
        self.port
    }

    pub fn has_credentials(&self) -> bool {
        self.username.is_some()
    }

    /// ureq 2.x accepts credentials inline. The configuration validation above guarantees the
    /// separator characters that its small proxy-string parser cannot escape are absent.
    fn to_ureq(&self) -> Result<ureq::Proxy, ()> {
        let mut raw = String::new();
        raw.push_str(self.scheme.url_scheme());
        raw.push_str("://");
        if let (Some(user), Some(password)) = (self.username.as_ref(), self.password.as_ref()) {
            raw.push_str(user);
            raw.push(':');
            raw.push_str(password);
            raw.push('@');
        }
        raw.push_str(&self.host);
        raw.push(':');
        raw.push_str(&self.port.to_string());
        let result = ureq::Proxy::new(&raw).map_err(|_| ());
        // `raw` contains the password when authentication is enabled.
        use zeroize::Zeroize as _;
        raw.zeroize();
        result
    }
}

impl ProxyConfig {
    /// Validate the fields used when proxying is enabled. A disabled switch means direct.
    pub fn validate(&self) -> Result<ValidatedProxy, ProxyConfigError> {
        let host = normalize_host(&self.host)?;
        if self.port == 0 {
            return Err(ProxyConfigError::PortInvalid);
        }
        let (username, password) = validate_credentials(&self.username, &self.password)?;
        Ok(ValidatedProxy {
            scheme: self.scheme,
            host,
            port: self.port,
            username,
            password,
        })
    }
}

fn normalize_host(raw: &str) -> Result<String, ProxyConfigError> {
    let host = raw.trim();
    if host.is_empty() {
        return Err(ProxyConfigError::HostEmpty);
    }
    if host.len() > MAX_HOST_BYTES {
        return Err(ProxyConfigError::HostInvalid);
    }
    if host.parse::<std::net::Ipv4Addr>().is_ok() {
        return Ok(host.to_string());
    }
    // Hostnames (including `localhost`). ":" is deliberately rejected too: the pinned ureq
    // 2.x proxy-string parser cannot carry a literal IPv6 endpoint, and silently accepting it
    // would produce a confusing network error later.
    let bytes = host.as_bytes();
    let valid_chars = bytes
        .iter()
        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.' | b'_'));
    let valid_labels = !host.starts_with('.')
        && !host.ends_with('.')
        && !host.contains("..")
        && host
            .split('.')
            .all(|label| !label.is_empty() && !label.starts_with('-') && !label.ends_with('-'));
    if !valid_chars || !valid_labels || !host.bytes().any(|b| b.is_ascii_alphabetic()) {
        return Err(ProxyConfigError::HostInvalid);
    }
    Ok(host.to_string())
}

fn validate_credentials(
    username: &str,
    password: &str,
) -> Result<(Option<String>, Option<String>), ProxyConfigError> {
    if username.is_empty() && password.is_empty() {
        return Ok((None, None));
    }
    if username.is_empty() || password.is_empty() {
        return Err(ProxyConfigError::CredentialsPartial);
    }
    if username.len() > MAX_CREDENTIAL_BYTES || password.len() > MAX_CREDENTIAL_BYTES {
        return Err(ProxyConfigError::CredentialsTooLong);
    }
    if username.chars().any(char::is_control) || password.chars().any(char::is_control) {
        return Err(ProxyConfigError::CredentialsInvalid);
    }
    // RFC 7617 forbids a colon in the Basic user-id. ureq's proxy parser also splits on the
    // last '@', so a username containing '@' would be misread. Passwords may contain both.
    if username.contains(':') || username.contains('@') || username.contains('/') {
        return Err(ProxyConfigError::CredentialsInvalid);
    }
    Ok((Some(username.to_string()), Some(password.to_string())))
}

/// How an outbound request reaches its destination.
#[derive(Clone)]
pub enum ProxyRoute {
    /// Legacy behavior: WinHTTP automatic proxy, or ureq environment proxy on Unix.
    System,
    /// Bypass every proxy.
    Direct,
    /// User-configured proxy with no system/environment fallback.
    Explicit(ValidatedProxy),
}

impl ProxyRoute {
    /// Resolve saved preferences. Disabled means direct and deliberately ignores stale fields.
    pub fn from_config(config: &ProxyConfig) -> Result<Self, ProxyConfigError> {
        if !config.enabled {
            return Ok(Self::Direct);
        }
        Ok(Self::Explicit(config.validate()?))
    }
}

/// `Some("Basic ...")` only for a plain-HTTP request sent in absolute form to an HTTP proxy.
/// CONNECT tunnels receive their credentials from ureq's CONNECT request instead, and SOCKS5
/// uses its own handshake, so origin requests never receive proxy credentials.
pub(crate) fn plain_http_proxy_authorization(
    route: Option<&ProxyRoute>,
    target_https: bool,
) -> Option<String> {
    let Some(ProxyRoute::Explicit(proxy)) = route else {
        return None;
    };
    if proxy.scheme != ProxyScheme::Http || target_https {
        return None;
    }
    let (Some(user), Some(password)) = (proxy.username.as_ref(), proxy.password.as_ref()) else {
        return None;
    };
    let mut pair = Zeroizing::new(format!("{user}:{password}"));
    let encoded = STANDARD.encode(pair.as_bytes());
    use zeroize::Zeroize as _;
    pair.zeroize();
    Some(format!("Basic {encoded}"))
}

/// Shared ureq agent configuration. Explicit routes pin `.proxy(...)`, which disables
/// environment lookup; direct disables both; System keeps the callers' legacy bypass rule.
pub(crate) fn configure_agent(
    mut builder: ureq::AgentBuilder,
    route: Option<&ProxyRoute>,
    allow_environment: bool,
    user_agent: &str,
    timeout: Duration,
) -> Result<ureq::AgentBuilder, ()> {
    builder = builder
        .user_agent(user_agent)
        .redirects(0)
        .timeout_connect(timeout)
        .timeout(timeout);
    match route {
        None | Some(ProxyRoute::System) => Ok(builder.try_proxy_from_env(allow_environment)),
        Some(ProxyRoute::Direct) => Ok(builder.try_proxy_from_env(false)),
        Some(ProxyRoute::Explicit(proxy)) => Ok(builder.proxy(proxy.to_ureq()?)),
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ProxyTestStatus {
    /// A complete response was received through the proxy. Any status code counts.
    Reachable { http_status: u16 },
    AuthFailed,
    Timeout,
    Unreachable,
    Failed,
    Cancelled,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProxyTestResult {
    pub status: ProxyTestStatus,
    pub elapsed_ms: u64,
}

fn elapsed_ms(started: Instant) -> u64 {
    let ms = started.elapsed().as_millis();
    if ms > u64::MAX as u128 { u64::MAX } else { ms as u64 }
}

pub(crate) fn classify_transport(err: &ureq::Transport) -> ProxyTestStatus {
    use std::error::Error as _;
    let mut timed_out = false;
    let mut auth_failed = false;
    let mut source: Option<&(dyn std::error::Error + 'static)> = err.source();
    let own = err.to_string().to_ascii_lowercase();
    if own.contains("timed out") || own.contains("timeout") {
        timed_out = true;
    }
    while let Some(current) = source {
        if let Some(io) = current.downcast_ref::<std::io::Error>() {
            if matches!(io.kind(), std::io::ErrorKind::TimedOut | std::io::ErrorKind::WouldBlock) {
                timed_out = true;
            }
            if io.kind() == std::io::ErrorKind::PermissionDenied {
                auth_failed = true;
            }
        }
        let lower = current.to_string().to_ascii_lowercase();
        if lower.contains("timed out") || lower.contains("timeout") {
            timed_out = true;
        }
        if lower.contains("authentication failed")
            || lower.contains("no acceptable auth")
            || lower.contains("proxy credentials")
        {
            auth_failed = true;
        }
        source = current.source();
    }
    use ureq::ErrorKind;
    match err.kind() {
        ErrorKind::ProxyUnauthorized => ProxyTestStatus::AuthFailed,
        ErrorKind::ProxyConnect | ErrorKind::ConnectionFailed | ErrorKind::Dns if auth_failed => {
            ProxyTestStatus::AuthFailed
        }
        ErrorKind::ProxyConnect | ErrorKind::ConnectionFailed | ErrorKind::Dns if timed_out => {
            ProxyTestStatus::Timeout
        }
        ErrorKind::ProxyConnect | ErrorKind::ConnectionFailed | ErrorKind::Dns => {
            ProxyTestStatus::Unreachable
        }
        ErrorKind::Io if auth_failed => ProxyTestStatus::AuthFailed,
        ErrorKind::Io if timed_out => ProxyTestStatus::Timeout,
        _ => ProxyTestStatus::Failed,
    }
}

/// Blocking connectivity check against the fixed public HTTPS endpoint.
pub fn test_proxy(config: &ProxyConfig, cancel: &AtomicBool, timeout: Duration) -> ProxyTestResult {
    test_proxy_at(config, TEST_URL, cancel, timeout)
}

/// Same check with an injectable endpoint for loopback tests. Production always calls
/// [`test_proxy`]; only absolute http(s) URLs are accepted.
pub fn test_proxy_at(
    config: &ProxyConfig,
    endpoint: &str,
    cancel: &AtomicBool,
    timeout: Duration,
) -> ProxyTestResult {
    let started = Instant::now();
    let endpoint = endpoint.trim();
    if !(endpoint.starts_with("https://") || endpoint.starts_with("http://"))
        || endpoint.chars().any(|c| c.is_whitespace() || c.is_control())
    {
        return ProxyTestResult { status: ProxyTestStatus::Failed, elapsed_ms: elapsed_ms(started) };
    }
    if cancel.load(Ordering::SeqCst) {
        return ProxyTestResult { status: ProxyTestStatus::Cancelled, elapsed_ms: elapsed_ms(started) };
    }
    let Ok(validated) = config.validate() else {
        return ProxyTestResult { status: ProxyTestStatus::Failed, elapsed_ms: elapsed_ms(started) };
    };
    if timeout.is_zero() {
        return ProxyTestResult { status: ProxyTestStatus::Timeout, elapsed_ms: elapsed_ms(started) };
    }
    let route = ProxyRoute::Explicit(validated);
    let agent = match configure_agent(
        ureq::AgentBuilder::new(),
        Some(&route),
        false,
        concat!("ClaudeSwitch/", env!("CARGO_PKG_VERSION"), " proxy-test"),
        timeout,
    ) {
        Ok(builder) => builder.build(),
        Err(()) => {
            return ProxyTestResult { status: ProxyTestStatus::Failed, elapsed_ms: elapsed_ms(started) };
        }
    };
    let mut request = agent
        .get(endpoint)
        .set("Accept", "application/json")
        .set("User-Agent", concat!("ClaudeSwitch/", env!("CARGO_PKG_VERSION"), " proxy-test"));
    // ureq only attaches proxy credentials to CONNECT by itself. Plain-HTTP forward requests
    // (used by tests and any http:// endpoint) need the proxy header explicitly; HTTPS tunnels
    // and SOCKS5 handle their own authentication and never put these credentials on the request.
    if let Some(auth) = plain_http_proxy_authorization(Some(&route), endpoint.starts_with("https://")) {
        request = request.set("Proxy-Authorization", &auth);
    }
    let status = match request.call() {
        Ok(response) => ProxyTestStatus::Reachable { http_status: response.status() },
        Err(ureq::Error::Status(407, _)) => ProxyTestStatus::AuthFailed,
        Err(ureq::Error::Status(code, _)) => ProxyTestStatus::Reachable { http_status: code },
        Err(ureq::Error::Transport(transport)) => classify_transport(&transport),
    };
    let status = if cancel.load(Ordering::SeqCst) { ProxyTestStatus::Cancelled } else { status };
    ProxyTestResult { status, elapsed_ms: elapsed_ms(started) }
}

// ---------------------------------------------------------------------------
// Protected persistence: proxy.dat beside state.dat / prefs.json
// ---------------------------------------------------------------------------

#[derive(Serialize, Deserialize)]
struct StoredProxy {
    version: u32,
    enabled: bool,
    scheme: ProxyScheme,
    host: String,
    port: u16,
    #[serde(default)]
    username: String,
    #[serde(default)]
    password: String,
}

pub fn proxy_path_for_vault(vault_path: &Path) -> PathBuf {
    vault_path
        .parent()
        .map(|parent| parent.join(PROXY_FILE_NAME))
        .unwrap_or_else(|| PathBuf::from(PROXY_FILE_NAME))
}

fn read_proxy_file(path: &Path) -> Result<Option<Vec<u8>>, String> {
    let file = match File::open(path) {
        Ok(file) => file,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(_) => return Err("无法读取代理设置文件".to_string()),
    };
    let metadata = file.metadata().map_err(|_| "无法读取代理设置文件信息".to_string())?;
    if !metadata.is_file() || metadata.len() > MAX_PROXY_FILE_BYTES as u64 {
        return Err("代理设置文件格式无效".to_string());
    }
    let mut bytes = Vec::with_capacity(metadata.len() as usize);
    file.take(MAX_PROXY_FILE_BYTES as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| "无法读取代理设置文件".to_string())?;
    if bytes.len() > MAX_PROXY_FILE_BYTES {
        return Err("代理设置文件格式无效".to_string());
    }
    Ok(Some(bytes))
}

#[cfg(windows)]
fn encode_proxy(plaintext: &[u8]) -> Result<Vec<u8>, String> {
    let ciphertext = crate::vault::dpapi_protect_with(plaintext, PROXY_DPAPI_ENTROPY)?;
    let mut envelope = Vec::with_capacity(PROXY_HEADER_LEN + ciphertext.len());
    envelope.extend_from_slice(PROXY_MAGIC);
    envelope.extend_from_slice(&PROXY_VERSION.to_le_bytes());
    envelope.extend_from_slice(&ciphertext);
    Ok(envelope)
}

#[cfg(not(windows))]
fn encode_proxy(plaintext: &[u8]) -> Result<Vec<u8>, String> {
    Ok(plaintext.to_vec())
}

#[cfg(windows)]
fn decode_proxy(bytes: &[u8]) -> Result<Zeroizing<Vec<u8>>, String> {
    if bytes.len() <= PROXY_HEADER_LEN || &bytes[..PROXY_MAGIC.len()] != PROXY_MAGIC.as_slice() {
        return Err("代理设置文件已损坏或格式无效".to_string());
    }
    let version = u32::from_le_bytes([bytes[8], bytes[9], bytes[10], bytes[11]]);
    if version != PROXY_VERSION {
        return Err("代理设置文件版本不受支持".to_string());
    }
    let plaintext = crate::vault::dpapi_unprotect_with(&bytes[PROXY_HEADER_LEN..], PROXY_DPAPI_ENTROPY)?;
    if plaintext.len() > MAX_PROXY_PLAINTEXT_BYTES {
        return Err("代理设置文件格式无效".to_string());
    }
    Ok(Zeroizing::new(plaintext))
}

#[cfg(not(windows))]
fn decode_proxy(bytes: &[u8]) -> Result<Zeroizing<Vec<u8>>, String> {
    if bytes.is_empty() || bytes.len() > MAX_PROXY_PLAINTEXT_BYTES {
        return Err("代理设置文件格式无效".to_string());
    }
    Ok(Zeroizing::new(bytes.to_vec()))
}

/// Load saved proxy preferences. `Ok(None)` means the file does not exist yet; callers in the
/// GUI use `ProxyConfig::default()` (proxy disabled, direct connection) in that case.
pub fn load_proxy(path: &Path) -> Result<Option<ProxyConfig>, String> {
    let Some(bytes) = read_proxy_file(path)? else {
        return Ok(None);
    };
    let plaintext = decode_proxy(&bytes)?;
    let stored: StoredProxy = serde_json::from_slice(&plaintext)
        .map_err(|_| "代理设置文件已损坏或格式无效".to_string())?;
    // Port 0 is the persisted "not configured yet" draft; an enabled configuration with a
    // zero port is still rejected by `validate` before any request.
    if stored.version != 1 || stored.host.len() > MAX_HOST_BYTES {
        return Err("代理设置文件格式无效".to_string());
    }
    if stored.username.len() > MAX_CREDENTIAL_BYTES || stored.password.len() > MAX_CREDENTIAL_BYTES {
        return Err("代理设置文件格式无效".to_string());
    }
    Ok(Some(ProxyConfig {
        enabled: stored.enabled,
        scheme: stored.scheme,
        host: stored.host,
        port: stored.port,
        username: stored.username,
        password: stored.password,
    }))
}

/// Atomically persist proxy preferences, protecting the whole payload (especially the
/// optional password) with CurrentUser DPAPI on Windows.
pub fn save_proxy(path: &Path, config: &ProxyConfig) -> Result<(), String> {
    if config.host.len() > MAX_HOST_BYTES
        || config.username.len() > MAX_CREDENTIAL_BYTES
        || config.password.len() > MAX_CREDENTIAL_BYTES
    {
        return Err("代理设置字段过长，无法保存".to_string());
    }
    let stored = StoredProxy {
        version: 1,
        enabled: config.enabled,
        scheme: config.scheme,
        host: config.host.clone(),
        port: config.port,
        username: config.username.clone(),
        password: config.password.clone(),
    };
    let plaintext = Zeroizing::new(
        serde_json::to_vec(&stored).map_err(|_| "代理设置序列化失败".to_string())?,
    );
    if plaintext.len() > MAX_PROXY_PLAINTEXT_BYTES {
        return Err("代理设置数据过大，无法保存".to_string());
    }
    let payload = Zeroizing::new(encode_proxy(&plaintext)?);
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent).map_err(|_| "无法创建代理设置目录".to_string())?;
        }
    }
    crate::vault::write_atomic(path, &payload)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicU64;

    fn temp_dir(tag: &str) -> PathBuf {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let dir = std::env::temp_dir().join(format!(
            "claude-switch-proxy-{tag}-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn fake_auth_config() -> ProxyConfig {
        ProxyConfig {
            enabled: true,
            scheme: ProxyScheme::Socks5,
            host: "proxy.example.test".into(),
            port: 10808,
            username: "fake-user".into(),
            password: "fake-password-not-real".into(),
        }
    }

    #[test]
    fn defaults_to_disabled_http_proxy_without_any_endpoint_or_credentials() {
        let c = ProxyConfig::default();
        assert!(!c.enabled, "a fresh install connects directly instead of assuming a local proxy");
        assert!(matches!(ProxyRoute::from_config(&c).unwrap(), ProxyRoute::Direct));
        assert_eq!(c.scheme, ProxyScheme::Http, "enabling the switch starts on HTTP without assuming an address");
        assert!(c.host.is_empty() && c.port == 0, "no address or port is configured by default");
        assert!(c.username.is_empty() && c.password.is_empty());
        assert_eq!(c.validate().unwrap_err(), ProxyConfigError::HostEmpty);
    }

    #[test]
    fn default_disabled_config_with_empty_endpoint_round_trips_and_stays_direct() {
        let dir = temp_dir("default-roundtrip");
        let path = dir.join(PROXY_FILE_NAME);
        let c = ProxyConfig::default();
        save_proxy(&path, &c).unwrap();
        let loaded = load_proxy(&path).unwrap().expect("default proxy.dat loads");
        assert_eq!(loaded, c);
        assert!(matches!(ProxyRoute::from_config(&loaded).unwrap(), ProxyRoute::Direct));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn validation_accepts_ipv4_and_hostnames_and_rejects_unsafe_forms() {
        for host in ["127.0.0.1", "localhost", "proxy.example.test", "proxy-1.internal", "10.0.0.2"] {
            let c = ProxyConfig { enabled: true, host: host.into(), port: 7897, ..Default::default() };
            assert!(c.validate().is_ok(), "{host}");
        }
        for host in ["", "   ", "http://127.0.0.1", "127.0.0.1:7897", "proxy/path", "user@proxy", "[::1]", "::1", "bad host", "256.256.256.256"] {
            let c = ProxyConfig { enabled: true, host: host.into(), port: 7897, ..Default::default() };
            assert!(c.validate().is_err(), "{host}");
        }
        let c = ProxyConfig { enabled: true, host: "127.0.0.1".into(), port: 0, ..Default::default() };
        assert_eq!(c.validate().unwrap_err(), ProxyConfigError::PortInvalid);
    }

    #[test]
    fn credentials_are_optional_but_never_partially_applied() {
        let mut c = ProxyConfig { enabled: true, host: "127.0.0.1".into(), port: 7897, ..ProxyConfig::default() };
        c.username = "fake-user".into();
        assert_eq!(c.validate().unwrap_err(), ProxyConfigError::CredentialsPartial);
        c.username.clear();
        c.password = "fake-pass".into();
        assert_eq!(c.validate().unwrap_err(), ProxyConfigError::CredentialsPartial);
        c.username = "fake-user".into();
        let v = c.validate().unwrap();
        assert!(v.has_credentials());
        c.username = "bad:user".into();
        assert_eq!(c.validate().unwrap_err(), ProxyConfigError::CredentialsInvalid);
        c.username = "bad@user".into();
        assert_eq!(c.validate().unwrap_err(), ProxyConfigError::CredentialsInvalid);
        c.username = "fake-user".into();
        c.password = "p@ss:word".into();
        assert!(c.validate().is_ok(), "passwords may contain @ and :");
        c.password = "x".repeat(256);
        assert_eq!(c.validate().unwrap_err(), ProxyConfigError::CredentialsTooLong);
        c.password = "bad\r\nheader".into();
        assert_eq!(c.validate().unwrap_err(), ProxyConfigError::CredentialsInvalid);
    }

    #[test]
    fn debug_output_and_plain_http_header_rules_never_expose_password_otherwise() {
        let c = fake_auth_config();
        let debug = format!("{c:?}");
        assert!(!debug.contains("fake-password-not-real"));
        let v = c.validate().unwrap();
        assert!(!format!("{v:?}").contains("fake-password-not-real"));
        let http = ProxyRoute::Explicit(ValidatedProxy { scheme: ProxyScheme::Http, ..v.clone() });
        assert!(plain_http_proxy_authorization(Some(&http), false).unwrap().starts_with("Basic "));
        assert!(plain_http_proxy_authorization(Some(&http), true).is_none(), "CONNECT auth is left to ureq");
        let socks = ProxyRoute::Explicit(v);
        assert!(plain_http_proxy_authorization(Some(&socks), false).is_none());
        assert!(plain_http_proxy_authorization(Some(&ProxyRoute::Direct), false).is_none());
        let decoded = STANDARD.decode(plain_http_proxy_authorization(Some(&http), false).unwrap().strip_prefix("Basic ").unwrap()).unwrap();
        assert_eq!(decoded, b"fake-user:fake-password-not-real");
    }

    #[test]
    fn disabled_route_is_direct_and_does_not_validate_stale_fields() {
        let c = ProxyConfig { enabled: false, host: String::new(), port: 0, ..Default::default() };
        assert!(matches!(ProxyRoute::from_config(&c).unwrap(), ProxyRoute::Direct));
    }

    #[test]
    fn proxy_file_round_trips_and_is_protected_at_rest() {
        let dir = temp_dir("roundtrip");
        let path = dir.join(PROXY_FILE_NAME);
        assert_eq!(load_proxy(&path).unwrap(), None);
        let c = fake_auth_config();
        save_proxy(&path, &c).unwrap();
        let disk = fs::read(&path).unwrap();
        #[cfg(windows)]
        {
            assert!(disk.starts_with(PROXY_MAGIC));
            let plain_user = b"fake-user";
            let plain_password = b"fake-password-not-real";
            assert!(!disk.windows(plain_user.len()).any(|w| w == plain_user));
            assert!(!disk.windows(plain_password.len()).any(|w| w == plain_password));
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o600);
        }
        assert_eq!(load_proxy(&path).unwrap(), Some(c));
        let leftovers: Vec<_> = fs::read_dir(&dir).unwrap().filter_map(|e| e.ok()).filter(|e| e.file_name() != PROXY_FILE_NAME).collect();
        assert!(leftovers.is_empty(), "no temporary proxy file may remain");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn corrupt_truncated_or_wrong_magic_proxy_files_are_rejected() {
        let dir = temp_dir("corrupt");
        let path = dir.join(PROXY_FILE_NAME);
        for bytes in [&b""[..], b"not a proxy file", b"CLSWPRX1"] {
            fs::write(&path, bytes).unwrap();
            assert!(load_proxy(&path).is_err());
        }
        save_proxy(&path, &fake_auth_config()).unwrap();
        let mut disk = fs::read(&path).unwrap();
        let last = disk.last_mut().unwrap();
        *last ^= 0x5A;
        fs::write(&path, disk).unwrap();
        assert!(load_proxy(&path).is_err());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn already_cancelled_or_zero_budget_proxy_test_returns_without_network() {
        let c = ProxyConfig { enabled: true, host: "127.0.0.1".into(), port: 7897, ..ProxyConfig::default() };
        let r = test_proxy(&c, &AtomicBool::new(true), TEST_TIMEOUT);
        assert_eq!(r.status, ProxyTestStatus::Cancelled);
        let r = test_proxy(&c, &AtomicBool::new(false), Duration::ZERO);
        assert_eq!(r.status, ProxyTestStatus::Timeout);
        let bad = ProxyConfig { host: String::new(), ..c };
        assert_eq!(test_proxy(&bad, &AtomicBool::new(false), TEST_TIMEOUT).status, ProxyTestStatus::Failed);
    }
}