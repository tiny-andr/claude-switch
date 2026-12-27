//! Static-manifest self-upgrade: `latest.json` -> user-confirmed download -> size + SHA-256 ->
//! verified Windows installer EXE -> silent installer upgrade that replaces the installed
//! copy and starts the new version.
//!
//! The manifest is fetched from GitHub's fixed `releases/latest/download/latest.json` URL (an
//! ordinary file download, not the rate-limited REST API). Production accepts only HTTPS
//! endpoints, including every redirect and asset URL; HTTP for loopback is compiled into
//! unit tests only. No credentials are ever attached. Installer bytes are
//! streamed to disk with a bounded buffer and are never executed until both the declared size
//! and SHA-256 match. The installer itself is the same per-user EXE published with each
//! release; there is no separate portable update payload or replacement helper mode.

use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use crate::proxy::{self, ProxyConfig, ProxyRoute};

// Release identity comes from the repository's single machine-readable source
// (`release-identity.json`) via build.rs, shared with installer/build.ps1 and the Inno script.
pub const PRODUCT_NAME: &str = env!("CLAUDE_SWITCH_PRODUCT_NAME");
pub const PUBLISHER: &str = env!("CLAUDE_SWITCH_PUBLISHER");
pub const PROJECT_URL: &str = env!("CLAUDE_SWITCH_PROJECT_URL");
pub const EXECUTABLE_NAME: &str = env!("CLAUDE_SWITCH_EXECUTABLE_NAME");
pub const WINDOWS_PLATFORM_TAG: &str = env!("CLAUDE_SWITCH_WINDOWS_PLATFORM");
pub const WINDOWS_ARCH_TAG: &str = env!("CLAUDE_SWITCH_WINDOWS_ARCH");
pub const LINUX_PLATFORM_TAG: &str = env!("CLAUDE_SWITCH_LINUX_PLATFORM");
pub const LINUX_ARCH_TAG: &str = env!("CLAUDE_SWITCH_LINUX_ARCH");
/// Real distribution wrapper of the Linux CLI executable: a gzip-compressed tar archive, not an
/// executable image suffix. The file inside is the statically linked x86_64 Linux ELF `ClaudeSwitch`.
pub const LINUX_ARCHIVE_EXTENSION: &str = env!("CLAUDE_SWITCH_LINUX_ARCHIVE_EXTENSION");
pub const MANIFEST_URL: &str = concat!(env!("CLAUDE_SWITCH_PROJECT_URL"), "/releases/latest/download/latest.json");
/// Platform identifier stored in the update manifest (the filename uses the `win-x64` tags).
pub const PLATFORM: &str = env!("CLAUDE_SWITCH_MANIFEST_PLATFORM");
/// Platform identifier of the Linux CLI archive in the release manifest. The Windows self-updater
/// only ever selects [`PLATFORM`]; it never downloads or executes this archive.
pub const LINUX_MANIFEST_PLATFORM: &str = env!("CLAUDE_SWITCH_LINUX_MANIFEST_PLATFORM");
pub const MAX_MANIFEST_BYTES: usize = 256 * 1024;
pub const MAX_PACKAGE_BYTES: u64 = 256 * 1024 * 1024;
pub const MAX_NOTES_BYTES: usize = 16 * 1024;
const MAX_REDIRECTS: usize = 5;
const CHECK_TIMEOUT: Duration = Duration::from_secs(15);
const DOWNLOAD_TIMEOUT: Duration = Duration::from_secs(30 * 60);
const READ_CHUNK: usize = 64 * 1024;

/// Canonical Windows installer artifact name:
/// `<product_name>-v<major>.<minor>.<patch>-<platform>-<arch>.exe`.
/// The leading `v` is filename syntax only; version metadata stays numeric without it.
pub fn installer_file_name(version: &str) -> String {
    format!("{PRODUCT_NAME}-v{version}-{WINDOWS_PLATFORM_TAG}-{WINDOWS_ARCH_TAG}.exe")
}

/// Expected GitHub release download URL for the canonical installer of `version`.
pub fn release_asset_url(version: &str) -> String {
    format!("{PROJECT_URL}/releases/download/v{version}/{}", installer_file_name(version))
}

/// Canonical Linux CLI distribution archive name:
/// `<product_name>-v<version>-<platform>-<arch>.<archive extension>` (currently
/// `ClaudeSwitch-v<version>-linux-x64.tar.gz`). The extension names the real wrapper format:
/// a gzip-compressed tar archive holding the executable `ClaudeSwitch` with mode 0755.
pub fn linux_archive_file_name(version: &str) -> String {
    format!("{PRODUCT_NAME}-v{version}-{LINUX_PLATFORM_TAG}-{LINUX_ARCH_TAG}.{LINUX_ARCHIVE_EXTENSION}")
}

/// Expected GitHub release download URL for the canonical Linux CLI archive of `version`.
pub fn linux_release_asset_url(version: &str) -> String {
    format!("{PROJECT_URL}/releases/download/v{version}/{}", linux_archive_file_name(version))
}

fn user_agent() -> String {
    format!("{PRODUCT_NAME}/{} upgrade", env!("CARGO_PKG_VERSION"))
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Asset {
    pub platform: String,
    pub name: String,
    pub size: u64,
    pub sha256: String,
    pub url: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReleaseInfo {
    pub version: String,
    pub notes: String,
    pub asset: Asset,
}

impl ReleaseInfo {
    /// Total download size in MiB with one decimal, for the confirmation UI.
    pub fn size_mb(&self) -> String {
        format!("{:.1}", self.asset.size as f64 / (1024.0 * 1024.0))
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum UpgradeStatus {
    Available(ReleaseInfo),
    /// A newer manifest version exists, but auto-download is refused (missing/invalid digest,
    /// size, URL, platform entry or unsafe compose fields).
    NotInstallable { latest: String, reason: &'static str },
    UpToDate { latest: String },
    Cancelled,
    Timeout,
    Network,
    ProxyAuth,
    ProxyInvalid,
    Http(u16),
    TooLarge,
    InvalidManifest(&'static str),
    InvalidInput,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CheckResult {
    pub status: UpgradeStatus,
    pub current_version: &'static str,
    pub elapsed_ms: u64,
}

impl CheckResult {
    pub fn available(&self) -> Option<&ReleaseInfo> {
        match &self.status { UpgradeStatus::Available(info) => Some(info), _ => None }
    }
}

fn elapsed_ms(started: Instant) -> u64 {
    started.elapsed().as_millis().min(u64::MAX as u128) as u64
}

fn failure(status: UpgradeStatus, started: Instant) -> CheckResult {
    CheckResult { status, current_version: env!("CARGO_PKG_VERSION"), elapsed_ms: elapsed_ms(started) }
}

#[derive(Debug)]
enum FetchError {
    Cancelled,
    Timeout,
    Network,
    ProxyAuth,
    Http(u16),
    TooLarge,
    BadRedirect,
}

/// Public check entry point. Production always uses the fixed [`MANIFEST_URL`].
pub fn check_with_proxy(config: &ProxyConfig, cancel: &AtomicBool, timeout: Duration) -> CheckResult {
    check_at_with_proxy(MANIFEST_URL, config, cancel, timeout)
}

/// Check an explicit endpoint. Production code only accepts HTTPS URLs here.
pub fn check_at_with_proxy(endpoint: &str, config: &ProxyConfig, cancel: &AtomicBool, timeout: Duration) -> CheckResult {
    check_at_with_url_policy(endpoint, config, cancel, timeout, UrlPolicy::HttpsOnly)
}

fn check_at_with_url_policy(endpoint: &str, config: &ProxyConfig, cancel: &AtomicBool, timeout: Duration, policy: UrlPolicy) -> CheckResult {
    let started = Instant::now();
    if cancel.load(Ordering::SeqCst) { return failure(UpgradeStatus::Cancelled, started); }
    if validate_url_with_policy(endpoint, false, policy).is_none() { return failure(UpgradeStatus::InvalidInput, started); }
    let route = match ProxyRoute::from_config(config) {
        Ok(route) => route,
        Err(_) => return failure(UpgradeStatus::ProxyInvalid, started),
    };
    let agent = match proxy::configure_agent(ureq::AgentBuilder::new(), Some(&route), false, &user_agent(), timeout.min(CHECK_TIMEOUT)) {
        Ok(builder) => builder.build(),
        Err(()) => return failure(UpgradeStatus::Network, started),
    };
    let body = match fetch_small(&agent, endpoint, Some(&route), MAX_MANIFEST_BYTES, cancel, started, timeout, policy) {
        Ok(body) => body,
        Err(err) => return failure(map_fetch_error(err), started),
    };
    match evaluate_manifest_with_url_policy(env!("CARGO_PKG_VERSION"), &body, policy) {
        Ok(status) => CheckResult { status, current_version: env!("CARGO_PKG_VERSION"), elapsed_ms: elapsed_ms(started) },
        Err(reason) => failure(UpgradeStatus::InvalidManifest(reason), started),
    }
}

/// Loopback HTTP is available only to this crate's unit tests; release builds contain
/// `UrlPolicy::HttpsOnly` and no way to construct this policy.
#[cfg(test)]
fn check_loopback_at_for_tests(endpoint: &str, config: &ProxyConfig, cancel: &AtomicBool, timeout: Duration) -> CheckResult {
    check_at_with_url_policy(endpoint, config, cancel, timeout, UrlPolicy::LoopbackHttpForTests)
}

fn map_fetch_error(err: FetchError) -> UpgradeStatus {
    match err {
        FetchError::Cancelled => UpgradeStatus::Cancelled,
        FetchError::Timeout => UpgradeStatus::Timeout,
        FetchError::Network | FetchError::BadRedirect => UpgradeStatus::Network,
        FetchError::ProxyAuth => UpgradeStatus::ProxyAuth,
        FetchError::Http(code) => UpgradeStatus::Http(code),
        FetchError::TooLarge => UpgradeStatus::TooLarge,
    }
}

/// Production URL policy: absolute HTTPS only. HTTP for loopback is compiled into unit tests
/// only so the real application and integration-linked library cannot be pointed at insecure
/// or private-network mirrors through a manifest.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum UrlPolicy {
    HttpsOnly,
    #[cfg(test)]
    LoopbackHttpForTests,
}

impl UrlPolicy {
    #[cfg(test)]
    fn allows_loopback_http(self) -> bool {
        self == Self::LoopbackHttpForTests
    }

    #[cfg(not(test))]
    fn allows_loopback_http(self) -> bool {
        let _ = self;
        false
    }
}

/// Release versions are exactly three canonical ASCII numeric components, with no `v` prefix,
/// whitespace, prerelease or build suffix. This is stricter than the general SemVer comparator
/// used elsewhere; a manifest cannot smuggle a prerelease tag into installer selection.
pub fn valid_numeric_release(version: &str) -> bool {
    let mut parts = version.split('.');
    let valid_part = |part: &str| {
        !part.is_empty()
            && part.bytes().all(|b| b.is_ascii_digit())
            && (part == "0" || !part.starts_with('0'))
            && part.parse::<u64>().is_ok()
    };
    parts.next().is_some_and(valid_part)
        && parts.next().is_some_and(valid_part)
        && parts.next().is_some_and(valid_part)
        && parts.next().is_none()
}

/// Parse and validate a manifest body against the current version. The `windows-x64` asset
/// must be the release's Windows installer EXE. Portable ZIPs are intentionally refused so
/// an old manifest can never start the removed helper-based update path.
pub fn evaluate_manifest(current: &str, body: &[u8]) -> Result<UpgradeStatus, &'static str> {
    evaluate_manifest_with_url_policy(current, body, UrlPolicy::HttpsOnly)
}

fn evaluate_manifest_with_url_policy(current: &str, body: &[u8], policy: UrlPolicy) -> Result<UpgradeStatus, &'static str> {
    let value: serde_json::Value = serde_json::from_slice(body).map_err(|_| "json")?;
    let object = value.as_object().ok_or("shape")?;
    if object.get("schema").and_then(|v| v.as_u64()) != Some(1) {
        return Err("schema");
    }
    let version = object.get("version").and_then(|v| v.as_str()).ok_or("version")?;
    if version.len() > 128 || !valid_numeric_release(version) {
        return Err("version");
    }
    let notes = object.get("notes").and_then(|v| v.as_str()).ok_or("notes")?;
    if notes.len() > MAX_NOTES_BYTES || notes.chars().any(|c| c == '\0') {
        return Err("notes");
    }
    let assets = object.get("assets").and_then(|v| v.as_array()).ok_or("assets")?;
    let ordering = crate::update::compare_semver(version, current).ok_or("version")?;
    if ordering != std::cmp::Ordering::Greater {
        return Ok(UpgradeStatus::UpToDate { latest: version.to_string() });
    }
    let mut matching = assets.iter().filter(|value| {
        value.as_object().and_then(|asset| asset.get("platform")).and_then(|v| v.as_str()) == Some(PLATFORM)
    });
    let Some(first) = matching.next() else {
        return Ok(UpgradeStatus::NotInstallable { latest: version.to_string(), reason: "missing_platform" });
    };
    if matching.next().is_some() {
        return Ok(UpgradeStatus::NotInstallable { latest: version.to_string(), reason: "ambiguous_platform" });
    }
    let Some(raw) = first.as_object() else {
        return Ok(UpgradeStatus::NotInstallable { latest: version.to_string(), reason: "missing_platform" });
    };
    let Some(name) = raw.get("name").and_then(|v| v.as_str()) else {
        return Ok(UpgradeStatus::NotInstallable { latest: version.to_string(), reason: "missing_name" });
    };
    if !valid_asset_name(version, name) {
        return Ok(UpgradeStatus::NotInstallable { latest: version.to_string(), reason: "invalid_name" });
    }
    let Some(size) = raw.get("size").and_then(|v| v.as_u64()) else {
        return Ok(UpgradeStatus::NotInstallable { latest: version.to_string(), reason: "missing_size" });
    };
    if size == 0 || size > MAX_PACKAGE_BYTES {
        return Ok(UpgradeStatus::NotInstallable { latest: version.to_string(), reason: "invalid_size" });
    }
    let Some(sha) = raw.get("sha256").and_then(|v| v.as_str()) else {
        return Ok(UpgradeStatus::NotInstallable { latest: version.to_string(), reason: "missing_sha256" });
    };
    if sha.len() != 64 || !sha.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Ok(UpgradeStatus::NotInstallable { latest: version.to_string(), reason: "invalid_sha256" });
    }
    let Some(url) = raw.get("url").and_then(|v| v.as_str()) else {
        return Ok(UpgradeStatus::NotInstallable { latest: version.to_string(), reason: "missing_url" });
    };
    let Some(url) = validate_url_with_policy(url, false, policy) else {
        return Ok(UpgradeStatus::NotInstallable { latest: version.to_string(), reason: "invalid_url" });
    };
    Ok(UpgradeStatus::Available(ReleaseInfo {
        version: version.to_string(),
        notes: notes.to_string(),
        asset: Asset { platform: PLATFORM.to_string(), name: name.to_string(), size, sha256: sha.to_ascii_lowercase(), url },
    }))
}

/// The Windows asset must be exactly this release's canonical installer file name derived from
/// the shared release identity and the manifest's numeric version. This rejects path syntax,
/// whitespace and legacy or merely similar names such as `ClaudeSwitch-Setup-<ver>.exe`,
/// names without the `v` prefix, wrong platform/architecture tags or another version's file.
fn valid_asset_name(version: &str, name: &str) -> bool {
    valid_numeric_release(version) && name == installer_file_name(version)
}

#[cfg(test)]
fn validate_url(raw: &str, reject_downgrade_from_https: bool) -> Option<String> {
    validate_url_with_policy(raw, reject_downgrade_from_https, UrlPolicy::HttpsOnly)
}

/// Accept absolute HTTPS URLs with no credentials, whitespace, control characters or
/// backslashes. Only the unit-test policy may additionally accept plain HTTP to `127.0.0.1`
/// or `[::1]`; private-network and ULA hosts are never allowed.
fn validate_url_with_policy(raw: &str, reject_downgrade_from_https: bool, policy: UrlPolicy) -> Option<String> {
    let url = raw;
    if url.is_empty() || url.len() > 2048 || url.chars().any(|c| c.is_whitespace() || c.is_control() || c == '\\') {
        return None;
    }
    let lower = url.to_ascii_lowercase();
    let (scheme, rest) = if lower.starts_with("https://") {
        ("https", &url[8..])
    } else if lower.starts_with("http://") {
        if reject_downgrade_from_https || !policy.allows_loopback_http() { return None; }
        ("http", &url[7..])
    } else {
        return None;
    };
    let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
    if authority.is_empty() || authority.contains('@') { return None; }
    let host = if let Some(stripped) = authority.strip_prefix('[') {
        let end = stripped.find(']')?;
        let after_bracket = &stripped[end + 1..];
        if !after_bracket.is_empty() && !after_bracket.starts_with(':') { return None; }
        &stripped[..end]
    } else {
        let host = authority.split(':').next().unwrap_or("");
        if host.contains('[') || host.contains(']') { return None; }
        host
    };
    if host.is_empty() { return None; }
    if scheme == "http" && !matches!(host.to_ascii_lowercase().as_str(), "127.0.0.1" | "::1") { return None; }
    Some(url.to_string())
}

#[cfg(test)]
fn resolve_redirect(current: &str, location: &str) -> Option<String> {
    resolve_redirect_with_policy(current, location, UrlPolicy::HttpsOnly)
}

fn resolve_redirect_with_policy(current: &str, location: &str, policy: UrlPolicy) -> Option<String> {
    let location = location.trim();
    if location.is_empty() { return None; }
    let lower = location.to_ascii_lowercase();
    let joined = if location.starts_with('/') {
        let scheme_end = current.find("://")?;
        let after = &current[scheme_end + 3..];
        let authority = after.split(['/', '?', '#']).next().unwrap_or("");
        format!("{}://{}{}", &current[..scheme_end], authority, location)
    } else if lower.starts_with("https://") || lower.starts_with("http://") {
        location.to_string()
    } else {
        return None;
    };
    let was_https = current.to_ascii_lowercase().starts_with("https://");
    validate_url_with_policy(&joined, was_https, policy)
}

fn transport_error(err: &ureq::Transport) -> FetchError {
    use ureq::ErrorKind;
    if matches!(err.kind(), ErrorKind::ProxyUnauthorized) { return FetchError::ProxyAuth; }
    let text = err.to_string().to_ascii_lowercase();
    if text.contains("timed out") || text.contains("timeout") { return FetchError::Timeout; }
    let mut source: Option<&(dyn std::error::Error + 'static)> = std::error::Error::source(err);
    while let Some(current) = source {
        if let Some(io) = current.downcast_ref::<io::Error>() {
            if matches!(io.kind(), io::ErrorKind::TimedOut | io::ErrorKind::WouldBlock) { return FetchError::Timeout; }
        }
        let lower = current.to_string().to_ascii_lowercase();
        if lower.contains("timed out") || lower.contains("timeout") { return FetchError::Timeout; }
        source = current.source();
    }
    FetchError::Network
}

fn request_headers(agent: &ureq::Agent, url: &str, accept: Option<&str>, route: Option<&ProxyRoute>) -> ureq::Request {
    let mut req = agent.get(url);
    if let Some(accept) = accept { req = req.set("Accept", accept); }
    let plain_target = url.to_ascii_lowercase().starts_with("http://");
    if let Some(auth) = proxy::plain_http_proxy_authorization(route, !plain_target) {
        req = req.set("Proxy-Authorization", &auth);
    }
    req
}

fn open_following(agent: &ureq::Agent, start: &str, accept: Option<&str>, route: Option<&ProxyRoute>, policy: UrlPolicy) -> Result<ureq::Response, FetchError> {
    let mut url = start.to_string();
    for _hop in 0..=MAX_REDIRECTS {
        let response = match request_headers(agent, &url, accept, route).call() {
            Ok(response) => response,
            Err(ureq::Error::Status(code, response)) if (300..400).contains(&code) => {
                let location = response.header("location").ok_or(FetchError::BadRedirect)?;
                url = resolve_redirect_with_policy(&url, location, policy).ok_or(FetchError::BadRedirect)?;
                continue;
            }
            Err(ureq::Error::Status(407, _)) => return Err(FetchError::ProxyAuth),
            Err(ureq::Error::Status(code, _)) => return Err(FetchError::Http(code)),
            Err(ureq::Error::Transport(err)) => return Err(transport_error(&err)),
        };
        let code = response.status();
        if (300..400).contains(&code) {
            let location = response.header("location").ok_or(FetchError::BadRedirect)?;
            url = resolve_redirect_with_policy(&url, location, policy).ok_or(FetchError::BadRedirect)?;
            continue;
        }
        if code == 407 { return Err(FetchError::ProxyAuth); }
        if code != 200 { return Err(FetchError::Http(code)); }
        return Ok(response);
    }
    Err(FetchError::BadRedirect)
}

fn fetch_small(agent: &ureq::Agent, url: &str, route: Option<&ProxyRoute>, limit: usize, cancel: &AtomicBool, started: Instant, timeout: Duration, policy: UrlPolicy) -> Result<Vec<u8>, FetchError> {
    let response = open_following(agent, url, Some("application/json"), route, policy)?;
    let mut reader = response.into_reader().take(limit as u64 + 1);
    let mut out = Vec::new();
    let mut buf = [0u8; READ_CHUNK];
    loop {
        if cancel.load(Ordering::SeqCst) { return Err(FetchError::Cancelled); }
        if started.elapsed() >= timeout { return Err(FetchError::Timeout); }
        match reader.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => {
                if out.len() + n > limit { return Err(FetchError::TooLarge); }
                out.extend_from_slice(&buf[..n]);
            }
            Err(err) if matches!(err.kind(), io::ErrorKind::TimedOut | io::ErrorKind::WouldBlock) => return Err(FetchError::Timeout),
            Err(_) => return Err(FetchError::Network),
        }
    }
    Ok(out)
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum UpgradeError {
    Cancelled,
    ProxyInvalid,
    ProxyAuth,
    Timeout,
    Network,
    Http(u16),
    InvalidAsset(&'static str),
    TooLarge,
    SizeMismatch,
    HashMismatch,
    Io,
}

/// A verified installer EXE waiting in the per-user update cache. It is not executed until
/// the controller launches it and starts a graceful exit of this process.
#[derive(Clone, Debug)]
pub struct StagedInstaller {
    pub version: String,
    pub staging_dir: PathBuf,
    pub installer_path: PathBuf,
}

fn upgrade_error(err: FetchError) -> UpgradeError {
    match err {
        FetchError::Cancelled => UpgradeError::Cancelled,
        FetchError::Timeout => UpgradeError::Timeout,
        FetchError::Network | FetchError::BadRedirect => UpgradeError::Network,
        FetchError::ProxyAuth => UpgradeError::ProxyAuth,
        FetchError::Http(code) => UpgradeError::Http(code),
        FetchError::TooLarge => UpgradeError::TooLarge,
    }
}

pub fn default_updates_dir() -> PathBuf {
    #[cfg(windows)]
    {
        if let Some(base) = std::env::var_os("LOCALAPPDATA").filter(|v| !v.is_empty()) {
            return PathBuf::from(base).join(PRODUCT_NAME).join("updates");
        }
    }
    std::env::temp_dir().join("claude-switch-updates")
}

/// Download an installer into the update cache and verify its exact size and SHA-256.
/// `progress(done, total)` is called as bytes arrive. A failed or cancelled download removes
/// the whole staging directory; no unverified bytes are left behind or ever launched.
pub fn download_and_stage(
    info: &ReleaseInfo,
    config: &ProxyConfig,
    cancel: &AtomicBool,
    progress: &dyn Fn(u64, u64),
) -> Result<StagedInstaller, UpgradeError> {
    download_and_stage_at(info, config, &default_updates_dir(), cancel, progress)
}

pub fn download_and_stage_at(
    info: &ReleaseInfo,
    config: &ProxyConfig,
    updates_root: &Path,
    cancel: &AtomicBool,
    progress: &dyn Fn(u64, u64),
) -> Result<StagedInstaller, UpgradeError> {
    download_and_stage_at_with_policy(info, config, updates_root, cancel, progress, UrlPolicy::HttpsOnly)
}

#[cfg(test)]
fn download_and_stage_loopback_for_tests(
    info: &ReleaseInfo,
    config: &ProxyConfig,
    updates_root: &Path,
    cancel: &AtomicBool,
    progress: &dyn Fn(u64, u64),
) -> Result<StagedInstaller, UpgradeError> {
    download_and_stage_at_with_policy(info, config, updates_root, cancel, progress, UrlPolicy::LoopbackHttpForTests)
}

fn download_and_stage_at_with_policy(
    info: &ReleaseInfo,
    config: &ProxyConfig,
    updates_root: &Path,
    cancel: &AtomicBool,
    progress: &dyn Fn(u64, u64),
    policy: UrlPolicy,
) -> Result<StagedInstaller, UpgradeError> {
    if cancel.load(Ordering::SeqCst) { return Err(UpgradeError::Cancelled); }
    let asset = &info.asset;
    if asset.platform != PLATFORM || !valid_asset_name(&info.version, &asset.name)
        || asset.sha256.len() != 64 || !asset.sha256.bytes().all(|b| b.is_ascii_hexdigit())
        || asset.size == 0 || asset.size > MAX_PACKAGE_BYTES
    {
        return Err(UpgradeError::InvalidAsset("asset"));
    }
    let url = validate_url_with_policy(&asset.url, false, policy).ok_or(UpgradeError::InvalidAsset("url"))?;
    let route = ProxyRoute::from_config(config).map_err(|_| UpgradeError::ProxyInvalid)?;
    let agent = proxy::configure_agent(ureq::AgentBuilder::new(), Some(&route), false, &user_agent(), DOWNLOAD_TIMEOUT)
        .map_err(|_| UpgradeError::Network)?
        .build();
    fs::create_dir_all(updates_root).map_err(|_| UpgradeError::Io)?;
    let staging = updates_root.join(format!("v{}", info.version));
    if staging.exists() { let _ = fs::remove_dir_all(&staging); }
    fs::create_dir_all(&staging).map_err(|_| UpgradeError::Io)?;
    let installer = staging.join(&asset.name);
    let part = staging.join(format!("{}.part", asset.name));
    let result = (|| -> Result<(), UpgradeError> {
        let response = open_following(&agent, &url, Some("application/octet-stream"), Some(&route), policy).map_err(upgrade_error)?;
        let mut reader = response.into_reader();
        let mut file = File::create(&part).map_err(|_| UpgradeError::Io)?;
        let mut hash = Sha256::new();
        let mut done = 0u64;
        let mut buf = [0u8; READ_CHUNK];
        loop {
            if cancel.load(Ordering::SeqCst) { return Err(UpgradeError::Cancelled); }
            let n = match reader.read(&mut buf) {
                Ok(0) => break,
                Ok(n) => n,
                Err(err) if matches!(err.kind(), io::ErrorKind::TimedOut | io::ErrorKind::WouldBlock) => return Err(UpgradeError::Timeout),
                Err(_) => return Err(UpgradeError::Network),
            };
            done = done.checked_add(n as u64).ok_or(UpgradeError::TooLarge)?;
            if done > asset.size || done > MAX_PACKAGE_BYTES { return Err(UpgradeError::TooLarge); }
            file.write_all(&buf[..n]).map_err(|_| UpgradeError::Io)?;
            hash.update(&buf[..n]);
            progress(done, asset.size);
        }
        file.flush().map_err(|_| UpgradeError::Io)?;
        file.sync_all().map_err(|_| UpgradeError::Io)?;
        drop(file);
        if done != asset.size { return Err(UpgradeError::SizeMismatch); }
        let digest = hash.finish_hex();
        if !digest.eq_ignore_ascii_case(&asset.sha256) { return Err(UpgradeError::HashMismatch); }
        fs::rename(&part, &installer).map_err(|_| UpgradeError::Io)?;
        Ok(())
    })();
    if let Err(err) = result {
        let _ = fs::remove_file(&part);
        let _ = fs::remove_dir_all(&staging);
        return Err(err);
    }
    if cancel.load(Ordering::SeqCst) {
        let _ = fs::remove_dir_all(&staging);
        return Err(UpgradeError::Cancelled);
    }
    Ok(StagedInstaller {
        version: info.version.clone(),
        staging_dir: staging,
        installer_path: installer,
    })
}

// ---------------------------------------------------------------------------
// SHA-256 (FIPS 180-4), dependency-free and streaming.
// ---------------------------------------------------------------------------
pub struct Sha256 {
    state: [u32; 8],
    buffer: [u8; 64],
    used: usize,
    length: u64,
}

impl Sha256 {
    pub fn new() -> Self {
        Self {
            state: [
                0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a,
                0x510e527f, 0x9b05688c, 0x1f83d9ab, 0x5be0cd19,
            ],
            buffer: [0u8; 64],
            used: 0,
            length: 0,
        }
    }

    pub fn update(&mut self, mut data: &[u8]) {
        self.length = self.length.wrapping_add(data.len() as u64);
        if self.used > 0 {
            let take = (64 - self.used).min(data.len());
            self.buffer[self.used..self.used + take].copy_from_slice(&data[..take]);
            self.used += take;
            data = &data[take..];
            if self.used == 64 {
                let block = self.buffer;
                self.compress(&block);
                self.used = 0;
            }
        }
        while data.len() >= 64 {
            let mut block = [0u8; 64];
            block.copy_from_slice(&data[..64]);
            self.compress(&block);
            data = &data[64..];
        }
        if !data.is_empty() {
            self.buffer[..data.len()].copy_from_slice(data);
            self.used = data.len();
        }
    }

    fn compress(&mut self, block: &[u8; 64]) {
        const K: [u32; 64] = [
            0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4, 0xab1c5ed5,
            0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe, 0x9bdc06a7, 0xc19bf174,
            0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f, 0x4a7484aa, 0x5cb0a9dc, 0x76f988da,
            0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7, 0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967,
            0x27b70a85, 0x2e1b2138, 0x4d2c6dfc, 0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85,
            0xa2bfe8a1, 0xa81a664b, 0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070,
            0x19a4c116, 0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
            0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7, 0xc67178f2,
        ];
        let mut w = [0u32; 64];
        for (i, chunk) in block.chunks_exact(4).enumerate() {
            w[i] = u32::from_be_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]);
        }
        for i in 16..64 {
            let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
            let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16].wrapping_add(s0).wrapping_add(w[i - 7]).wrapping_add(s1);
        }
        let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut h] = self.state;
        for i in 0..64 {
            let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let ch = (e & f) ^ (!e & g);
            let t1 = h.wrapping_add(s1).wrapping_add(ch).wrapping_add(K[i]).wrapping_add(w[i]);
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let maj = (a & b) ^ (a & c) ^ (b & c);
            let t2 = s0.wrapping_add(maj);
            h = g; g = f; f = e; e = d.wrapping_add(t1);
            d = c; c = b; b = a; a = t1.wrapping_add(t2);
        }
        for (slot, value) in self.state.iter_mut().zip([a, b, c, d, e, f, g, h]) {
            *slot = slot.wrapping_add(value);
        }
    }

    pub fn finish_hex(mut self) -> String {
        let bit_len = self.length.wrapping_mul(8);
        let used = self.used;
        self.buffer[used] = 0x80;
        if used >= 56 {
            for byte in &mut self.buffer[used + 1..] { *byte = 0; }
            let block = self.buffer;
            self.compress(&block);
            self.buffer = [0u8; 64];
        } else {
            for byte in &mut self.buffer[used + 1..56] { *byte = 0; }
        }
        self.buffer[56..64].copy_from_slice(&bit_len.to_be_bytes());
        let mut full = self.buffer;
        full[56..].copy_from_slice(&bit_len.to_be_bytes());
        self.compress(&full);
        self.state.iter().map(|word| format!("{word:08x}")).collect()
    }
}

pub fn sha256_hex(data: &[u8]) -> String { let mut h = Sha256::new(); h.update(data); h.finish_hex() }

// ---------------------------------------------------------------------------
// Installing the verified EXE: the Inno Setup installer is the single update vehicle.
// ---------------------------------------------------------------------------

/// Arguments for the downloaded installer. `/WAITPID` lets its PrepareToInstall step wait
/// until this process has closed every handle and released the single-instance mutex;
/// `/RELAUNCH=1` asks the post-install step to start the updated ClaudeSwitch even though
/// `/SILENT` suppresses the normal finish-page checkbox. Restart Manager and its WM_CLOSE
/// based closing are deliberately not used: closing our main window normally only hides it.
pub fn installer_arguments(wait_pid: u32) -> Vec<String> {
    vec![
        "/SILENT".to_string(),
        "/NORESTART".to_string(),
        format!("/WAITPID={wait_pid}"),
        "/RELAUNCH=1".to_string(),
    ]
}

/// Start the already verified installer. The caller must then request a graceful exit of
/// this process; the installer waits for that PID before replacing any installed file.
pub fn launch_staged_installer(staged: &StagedInstaller) -> Result<(), UpgradeError> {
    if !staged.installer_path.is_file() {
        return Err(UpgradeError::InvalidAsset("installer"));
    }
    std::process::Command::new(&staged.installer_path)
        .args(installer_arguments(std::process::id()))
        .spawn()
        .map_err(|_| UpgradeError::Io)?;
    Ok(())
}

/// Delete leftover staging directories from prior upgrades. Safe at normal GUI startup.
/// A just-finished installer may still be mapped briefly; its directory simply stays until
/// a later launch. Normal failures and cancellations already remove their staging directory.
pub fn cleanup_stale_updates() {
    let root = default_updates_dir();
    let Ok(entries) = fs::read_dir(&root) else { return; };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            let _ = fs::remove_dir_all(&path);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::TcpListener;
    use std::sync::{Arc, Mutex};
    use std::thread::JoinHandle;

    fn direct() -> ProxyConfig {
        let mut config = ProxyConfig::default();
        config.enabled = false;
        config
    }

    fn manifest(version: &str, asset_url: &str, size: u64, sha: &str) -> Vec<u8> {
        serde_json::json!({
            "schema": 1,
            "version": version,
            "notes": "Installer build notes\nSecond line",
            "assets": [{"platform": PLATFORM, "name": installer_file_name(version), "size": size, "sha256": sha, "url": asset_url}]
        }).to_string().into_bytes()
    }

    #[derive(Clone)]
    struct Reply {
        status: u16,
        location: Option<String>,
        body: Vec<u8>,
    }

    impl Reply {
        fn ok(body: Vec<u8>) -> Self { Self { status: 200, location: None, body } }
        fn redirect(location: &str) -> Self { Self { status: 302, location: Some(location.to_string()), body: Vec::new() } }
    }

    /// Tiny loopback HTTP/1.1 responder. Each route is consumed once in order; requests are
    /// logged so tests can assert redirect targets and that no Authorization/Cookie header leaked.
    fn serve_on(listener: TcpListener, routes: Vec<(&'static str, Reply)>) -> (Arc<Mutex<Vec<String>>>, JoinHandle<()>) {
        listener.set_nonblocking(true).unwrap();
        let log = Arc::new(Mutex::new(Vec::new()));
        let log2 = log.clone();
        let handle = std::thread::spawn(move || {
            let deadline = Instant::now() + Duration::from_secs(10);
            let mut index = 0;
            while index < routes.len() && Instant::now() < deadline {
                let Ok((mut stream, _)) = listener.accept() else { std::thread::sleep(Duration::from_millis(5)); continue; };
                stream.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
                let mut request = Vec::new();
                let mut buf = [0u8; 1024];
                while !request.windows(4).any(|w| w == b"\r\n\r\n") && request.len() < 16 * 1024 {
                    match stream.read(&mut buf) { Ok(0) | Err(_) => break, Ok(n) => request.extend_from_slice(&buf[..n]) }
                }
                let text = String::from_utf8_lossy(&request).to_string();
                let path = text.lines().next().and_then(|line| line.split_whitespace().nth(1)).unwrap_or("").to_string();
                log2.lock().unwrap().push(text);
                let (expected, reply) = &routes[index];
                let matched = path == *expected;
                index += 1;
                if !matched {
                    let _ = stream.write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
                    continue;
                }
                let reason = match reply.status { 200 => "OK", 302 => "Found", _ => "Error" };
                let mut head = format!("HTTP/1.1 {} {}\r\nContent-Length: {}\r\nConnection: close\r\n", reply.status, reason, reply.body.len());
                if let Some(location) = &reply.location { head.push_str(&format!("Location: {location}\r\n")); }
                head.push_str("\r\n");
                let _ = stream.write_all(head.as_bytes());
                let _ = stream.write_all(&reply.body);
                let _ = stream.flush();
            }
        });
        (log, handle)
    }

    fn bound() -> (TcpListener, String) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        (listener, base)
    }

    #[test]
    fn sha256_matches_fips_vectors_and_incremental_chunks() {
        assert_eq!(sha256_hex(b""), "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855");
        assert_eq!(sha256_hex(b"abc"), "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
        assert_eq!(sha256_hex(b"abcdbcdecdefdefgefghfghighijhijkijkljklmklmnlmnomnopnopq"), "248d6a61d20638b8e5c026930c3e6039a33ce45964ff2167f6ecedd419db06c1");
        let mut hasher = Sha256::new();
        let chunk = vec![b'a'; 1000];
        for _ in 0..1000 { hasher.update(&chunk); }
        assert_eq!(hasher.finish_hex(), "cdc76e5c9914fb9281a1c7e284d73e67f1809a48a497200e046d39ccc7112cd0");
        let mut odd = Sha256::new();
        for part in [&b"a"[..], b"b", "c".as_bytes()] { odd.update(part); }
        assert_eq!(odd.finish_hex(), "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
    }

    #[test]
    fn manifest_validation_requires_an_installer_exe_and_refuses_unsafe_or_incomplete_inputs() {
        let sha = "a".repeat(64);
        let url = "https://github.com/tiny-andr/claude-switch/releases/download/v9.9.9/ClaudeSwitch-v9.9.9-win-x64.exe";
        // The production constants and canonical name come from release-identity.json, not
        // from literals repeated in each layer; this asserts the externally required result.
        assert_eq!(PRODUCT_NAME, "ClaudeSwitch");
        assert_eq!((WINDOWS_PLATFORM_TAG, WINDOWS_ARCH_TAG), ("win", "x64"));
        assert_eq!(installer_file_name("9.9.9"), "ClaudeSwitch-v9.9.9-win-x64.exe");
        assert_eq!(release_asset_url("9.9.9"), url);
        assert_eq!(MANIFEST_URL, "https://github.com/tiny-andr/claude-switch/releases/latest/download/latest.json");
        // The Linux CLI artifact is a real .tar.gz archive with the same product/version tags;
        // its platform/architecture/extension also come from release-identity.json via build.rs.
        assert_eq!((LINUX_PLATFORM_TAG, LINUX_ARCH_TAG, LINUX_ARCHIVE_EXTENSION), ("linux", "x64", "tar.gz"));
        assert_eq!(LINUX_MANIFEST_PLATFORM, "linux-x64");
        assert_eq!(linux_archive_file_name("9.9.9"), "ClaudeSwitch-v9.9.9-linux-x64.tar.gz");
        assert_eq!(
            linux_release_asset_url("9.9.9"),
            "https://github.com/tiny-andr/claude-switch/releases/download/v9.9.9/ClaudeSwitch-v9.9.9-linux-x64.tar.gz"
        );
        assert_eq!(linux_archive_file_name("1.2.3"), "ClaudeSwitch-v1.2.3-linux-x64.tar.gz");
        let available = evaluate_manifest("1.1.1", &manifest("9.9.9", url, 1234, &sha)).unwrap();
        let UpgradeStatus::Available(info) = available else { panic!("expected available") };
        assert_eq!(info.version, "9.9.9");
        assert_eq!(info.asset.name, installer_file_name("9.9.9"));
        assert_eq!(info.asset.name, "ClaudeSwitch-v9.9.9-win-x64.exe");
        assert_eq!(info.asset.size, 1234);
        assert!(info.notes.contains("Second line"));
        assert_eq!(info.size_mb(), "0.0");
        assert!(matches!(evaluate_manifest("9.9.9", &manifest("9.9.9", url, 1234, &sha)).unwrap(), UpgradeStatus::UpToDate { .. }));
        assert!(matches!(evaluate_manifest("10.0.0", &manifest("9.9.9", url, 1234, &sha)).unwrap(), UpgradeStatus::UpToDate { .. }));
        // A newer version with a missing/invalid digest is visible as an update but not installable.
        for (sha_value, reason) in [("".to_string(), "invalid_sha256"), ("abc".to_string(), "invalid_sha256"), ("z".repeat(64), "invalid_sha256")] {
            let status = evaluate_manifest("1.1.1", &manifest("9.9.9", url, 1234, &sha_value)).unwrap();
            assert_eq!(status, UpgradeStatus::NotInstallable { latest: "9.9.9".into(), reason }, "{reason}");
        }
        let value: serde_json::Value = serde_json::from_slice(&manifest("9.9.9", url, 1234, &sha)).unwrap();
        let mut no_hash = value.clone(); no_hash["assets"][0].as_object_mut().unwrap().remove("sha256");
        assert_eq!(evaluate_manifest("1.1.1", no_hash.to_string().as_bytes()).unwrap(), UpgradeStatus::NotInstallable { latest: "9.9.9".into(), reason: "missing_sha256" });
        let mut zero = value.clone(); zero["assets"][0]["size"] = 0.into();
        assert_eq!(evaluate_manifest("1.1.1", zero.to_string().as_bytes()).unwrap(), UpgradeStatus::NotInstallable { latest: "9.9.9".into(), reason: "invalid_size" });
        let mut huge = value.clone(); huge["assets"][0]["size"] = (MAX_PACKAGE_BYTES + 1).into();
        assert_eq!(evaluate_manifest("1.1.1", huge.to_string().as_bytes()).unwrap(), UpgradeStatus::NotInstallable { latest: "9.9.9".into(), reason: "invalid_size" });
        let mut no_platform = value.clone(); no_platform["assets"][0]["platform"] = "linux-x64".into();
        assert_eq!(evaluate_manifest("1.1.1", no_platform.to_string().as_bytes()).unwrap(), UpgradeStatus::NotInstallable { latest: "9.9.9".into(), reason: "missing_platform" });
        for bad_name in [
            "../ClaudeSwitch.exe", "sub/ClaudeSwitch.exe", "C:ClaudeSwitch.exe", "ClaudeSwitch.zip",
            "ClaudeSwitch.exe.msi", "ClaudeSwitch.v9.exe.bak", "a b.exe", "",
            // Merely ending in .exe is not enough: the full identity/version/platform/arch
            // pattern is part of the update trust boundary.
            "ClaudeSwitch-Setup-9.9.9-win-x64.exe", "Windows-SMSBridge-Client-Setup-9.9.9-win-x64.exe",
            "ClaudeSwitch-9.9.9-win-x64.exe", "claude-switch-v9.9.9-win-x64.exe",
            "ClaudeSwitch-v9.9.9-win64.exe", "ClaudeSwitch-v9.9.9-win-x86.exe",
            "ClaudeSwitch-v9.9.9-windows-x64.exe", "ClaudeSwitch-v9.9.9-win-x86_64.exe",
            "ClaudeSwitch-v9.9.9-WIN-X64.exe", "ClaudeSwitch-v9.9.9-win-x64.EXE",
            "ClaudeSwitch-v9.9.9-win-x64.exe.bak", "ClaudeSwitch-v9.9.9-extra-win-x64.exe",
            "ClaudeSwitch-v9.9.8-win-x64.exe", "ClaudeSwitch-v9.9.10-win-x64.exe",
            "ClaudeSwitch-vv9.9.9-win-x64.exe", "ClaudeSwitch-v9.9.9-win-x64.zip",
            "ClaudeSwitch-v9.9.9-linux-x64", "ClaudeSwitch-v9.9.9-linux-x64.exe",
            "ClaudeSwitch-v9.9.9-linux-x64.tar.gz", "ClaudeSwitch-v9.9.9-linux-x64.AppImage",
        ] {
            let mut named = value.clone(); named["assets"][0]["name"] = bad_name.into();
            let status = evaluate_manifest("1.1.1", named.to_string().as_bytes()).unwrap();
            assert_eq!(status, UpgradeStatus::NotInstallable { latest: "9.9.9".into(), reason: "invalid_name" }, "{bad_name}");
        }
        // Production accepts only HTTPS asset URLs: plain HTTP, credentials, whitespace/control
        // characters, loopback, private LAN and ULA targets are all refused.
        for bad_url in [
            "http://github.com/a.exe",
            "http://127.0.0.1:8080/a.exe",
            "http://[::1]:8080/a.exe",
            "http://192.168.1.10/a.exe",
            "http://10.0.0.8/a.exe",
            "http://[fd00::1]/a.exe",
            "file:///C:/a.exe",
            "https://user:pass@github.com/a.exe",
            "https://github.com/a b.exe",
            "https://github.com/a\tb.exe",
            "javascript:alert(1)",
        ] {
            let mut u = value.clone(); u["assets"][0]["url"] = bad_url.into();
            assert_eq!(evaluate_manifest("1.1.1", u.to_string().as_bytes()).unwrap(), UpgradeStatus::NotInstallable { latest: "9.9.9".into(), reason: "invalid_url" }, "{bad_url}");
        }
        // Only canonical numeric dot versions are accepted; no v prefix, prerelease, build
        // metadata, whitespace, signs or missing/extra components.
        for bad_version in ["v9.9.9", "V9.9.9", "9.9.9-beta", "9.9.9+build", "09.9.9", "9.09.9", "9.9.09", "9.9", "9.9.9.0", "9..9", "9.9.x", " 9.9.9", "9.9.9 ", "9.9.9\n", "../9.9.9", "99999999999999999999.9.9"] {
            assert_eq!(evaluate_manifest("1.1.1", &manifest(bad_version, url, 1234, &sha)), Err("version"), "{bad_version:?}");
        }
        // Duplicate entries for our platform are ambiguous and must never be picked by order.
        let mut duplicate = value.clone();
        duplicate["assets"].as_array_mut().unwrap().push(value["assets"][0].clone());
        assert_eq!(evaluate_manifest("1.1.1", duplicate.to_string().as_bytes()).unwrap(), UpgradeStatus::NotInstallable { latest: "9.9.9".into(), reason: "ambiguous_platform" });
        let mut other_entries = value.clone();
        let linux_name = linux_archive_file_name("9.9.9");
        let linux_copy = format!("{PRODUCT_NAME}-v9.9.9-{LINUX_PLATFORM_TAG}-{LINUX_ARCH_TAG}-copy.{LINUX_ARCHIVE_EXTENSION}");
        other_entries["assets"].as_array_mut().unwrap().push(serde_json::json!({"platform": LINUX_MANIFEST_PLATFORM, "name": linux_name, "size": 1, "sha256": sha, "url": url}));
        other_entries["assets"].as_array_mut().unwrap().push(serde_json::json!({"platform": LINUX_MANIFEST_PLATFORM, "name": linux_copy, "size": 1, "sha256": sha, "url": url}));
        assert!(matches!(evaluate_manifest("1.1.1", other_entries.to_string().as_bytes()).unwrap(), UpgradeStatus::Available(_)), "duplicates of another platform do not make the Windows asset ambiguous");
        assert_eq!(evaluate_manifest("1.1.1", b"not json"), Err("json"));
        assert_eq!(evaluate_manifest("1.1.1", br#"{"schema":2,"version":"9.9.9","notes":"","assets":[]}"#), Err("schema"));
        assert_eq!(evaluate_manifest("1.1.1", br#"{"schema":1,"version":"../9.9.9","notes":"","assets":[]}"#), Err("version"));
        let mut bad_notes = value.clone(); bad_notes["notes"] = "x".repeat(MAX_NOTES_BYTES + 1).into();
        assert_eq!(evaluate_manifest("1.1.1", bad_notes.to_string().as_bytes()), Err("notes"));
        // Production URL validation is HTTPS-only. Loopback HTTP exists only behind the
        // test-only policy; even there private networks, downgrade redirects and other hosts fail.
        assert!(validate_url("http://127.0.0.1:8080/a", false).is_none());
        assert!(validate_url("http://127.0.0.1:8080/a", true).is_none());
        assert!(validate_url("http://example.com/a", false).is_none());
        assert!(validate_url("https://github.com/a", false).is_some());
        assert!(validate_url_with_policy("http://127.0.0.1:8080/a", false, UrlPolicy::LoopbackHttpForTests).is_some());
        assert!(validate_url_with_policy("http://[::1]:8080/a", false, UrlPolicy::LoopbackHttpForTests).is_some());
        assert!(validate_url_with_policy("http://127.0.0.1:8080/a", true, UrlPolicy::LoopbackHttpForTests).is_none());
        for rejected in ["http://localhost/a", "http://192.168.1.2/a", "http://10.0.0.1/a", "http://[fd00::1]/a", "http://[::ffff:127.0.0.1]/a", "http://example.com/a", "http://2130706433/a"] {
            assert!(validate_url_with_policy(rejected, false, UrlPolicy::LoopbackHttpForTests).is_none(), "{rejected}");
        }
        assert_eq!(resolve_redirect("https://github.com/a", "/b/c").as_deref(), Some("https://github.com/b/c"));
        assert_eq!(resolve_redirect("https://github.com/a", "https://release-assets.githubusercontent.com/x"), Some("https://release-assets.githubusercontent.com/x".into()));
        assert_eq!(resolve_redirect("https://github.com/a", "http://127.0.0.1/x"), None);
        assert_eq!(resolve_redirect_with_policy("https://github.com/a", "http://127.0.0.1/x", UrlPolicy::LoopbackHttpForTests), None, "HTTPS must never downgrade even in test downloads");
        assert_eq!(resolve_redirect_with_policy("http://127.0.0.1:9/a", "/b", UrlPolicy::LoopbackHttpForTests).as_deref(), Some("http://127.0.0.1:9/b"));
        assert_eq!(resolve_redirect_with_policy("http://127.0.0.1:9/a", "http://192.168.1.2/b", UrlPolicy::LoopbackHttpForTests), None);
    }

    #[test]
    fn numeric_release_version_accepts_only_canonical_ascii_triples() {
        for good in ["0.0.0", "1.2.3", "10.20.30", "18446744073709551615.0.1"] {
            assert!(valid_numeric_release(good), "{good}");
        }
        for bad in ["", "1", "1.2", "1.2.3.4", "1.2.-3", "v1.2.3", "1.2.3-beta", "1.2.3+meta", "01.2.3", "1.02.3", "1.2.03", " 1.2.3", "1.2.3 ", "１.２.３"] {
            assert!(!valid_numeric_release(bad), "{bad:?}");
        }
    }

    #[test]
    fn installer_arguments_are_silent_wait_for_the_exiting_pid_and_relaunch() {
        let args = installer_arguments(4242);
        assert_eq!(args, vec!["/SILENT", "/NORESTART", "/WAITPID=4242", "/RELAUNCH=1"]);
        assert!(!args.iter().any(|a| a.contains("CLOSEAPPLICATIONS")), "Restart Manager would send WM_CLOSE, which normally hides to tray");
        // A missing staging file is rejected before any process is created.
        let missing = StagedInstaller {
            version: "9.9.9".into(),
            staging_dir: std::env::temp_dir().join("claude-switch-no-such-staging"),
            installer_path: std::env::temp_dir().join("claude-switch-no-such-installer.exe"),
        };
        assert_eq!(launch_staged_installer(&missing).unwrap_err(), UpgradeError::InvalidAsset("installer"));
    }

    #[test]
    fn check_and_verified_download_follow_redirects_without_credentials() {
        let (listener, base) = bound();
        let installer = b"MZ fake new signed installer payload".to_vec();
        let digest = sha256_hex(&installer);
        let manifest_body = manifest("9.9.9", &format!("{base}/redirect"), installer.len() as u64, &digest);
        let (log, server) = serve_on(listener, vec![
            ("/latest.json", Reply::ok(manifest_body)),
            ("/redirect", Reply::redirect("/asset.exe")),
            ("/asset.exe", Reply::ok(installer.clone())),
        ]);
        let cancel = AtomicBool::new(false);
        let checked = check_loopback_at_for_tests(&format!("{base}/latest.json"), &direct(), &cancel, Duration::from_secs(5));
        let info = checked.available().expect("available manifest").clone();
        assert_eq!(info.version, "9.9.9");
        assert_eq!(info.asset.size, installer.len() as u64);
        let root = std::env::temp_dir().join(format!("claude-switch-upgrade-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let progress = Mutex::new(Vec::new());
        let staged = download_and_stage_loopback_for_tests(&info, &direct(), &root, &cancel, &|done, total| progress.lock().unwrap().push((done, total))).unwrap();
        let expected = root.join("v9.9.9").join(installer_file_name("9.9.9"));
        assert_eq!(staged.version, "9.9.9");
        assert_eq!(staged.installer_path, expected);
        assert_eq!(staged.staging_dir, root.join("v9.9.9"));
        assert_eq!(fs::read(&staged.installer_path).unwrap(), installer);
        assert!(!staged.staging_dir.join(format!("{}.part", installer_file_name("9.9.9"))).exists());
        assert_eq!(fs::read_dir(&staged.staging_dir).unwrap().count(), 1, "only the verified installer is kept");
        let samples = progress.into_inner().unwrap();
        assert!(!samples.is_empty());
        assert_eq!(samples.last().copied(), Some((installer.len() as u64, installer.len() as u64)));
        assert!(samples.iter().all(|(done, total)| *total == installer.len() as u64 && *done <= *total));
        server.join().unwrap();
        let requests = log.lock().unwrap();
        assert_eq!(requests.len(), 3);
        for request in requests.iter() {
            let lower = request.to_ascii_lowercase();
            assert!(lower.starts_with("get "));
            assert!(!lower.contains("authorization") && !lower.contains("cookie") && !lower.contains("proxy-authorization"), "credentials must never be attached: {lower}");
        }
        drop(requests);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn corrupt_digest_is_discarded_and_never_launched() {
        let (listener, base) = bound();
        let installer = b"MZ tampered installer".to_vec();
        let info = ReleaseInfo {
            version: "9.9.9".into(), notes: "notes".into(),
            asset: Asset { platform: PLATFORM.into(), name: installer_file_name("9.9.9"), size: installer.len() as u64, sha256: "0".repeat(64), url: format!("{base}/asset.exe") },
        };
        let (log, server) = serve_on(listener, vec![("/asset.exe", Reply::ok(installer.clone()))]);
        let root = std::env::temp_dir().join(format!("claude-switch-upgrade-corrupt-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let cancel = AtomicBool::new(false);
        assert_eq!(download_and_stage_loopback_for_tests(&info, &direct(), &root, &cancel, &|_, _| {}).unwrap_err(), UpgradeError::HashMismatch);
        assert!(!root.join("v9.9.9").exists(), "failed verification removes the staging directory and the unverified EXE with it");
        server.join().unwrap();
        assert_eq!(log.lock().unwrap().len(), 1);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn size_mismatch_cancel_and_invalid_asset_leave_nothing_staged() {
        let (listener, base) = bound();
        let body = b"MZ fake short installer".to_vec();
        let (log, server) = serve_on(listener, vec![("/asset.exe", Reply::ok(body.clone()))]);
        let info = ReleaseInfo {
            version: "9.9.9".into(), notes: "notes".into(),
            asset: Asset { platform: PLATFORM.into(), name: installer_file_name("9.9.9"), size: body.len() as u64 + 3, sha256: sha256_hex(&body), url: format!("{base}/asset.exe") },
        };
        let root = std::env::temp_dir().join(format!("claude-switch-upgrade-size-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let cancel = AtomicBool::new(false);
        assert_eq!(download_and_stage_loopback_for_tests(&info, &direct(), &root, &cancel, &|_, _| {}).unwrap_err(), UpgradeError::SizeMismatch);
        assert!(!root.join("v9.9.9").exists());
        server.join().unwrap();
        assert_eq!(log.lock().unwrap().len(), 1);
        cancel.store(true, Ordering::SeqCst);
        assert_eq!(download_and_stage_loopback_for_tests(&info, &direct(), &root, &cancel, &|_, _| {}).unwrap_err(), UpgradeError::Cancelled);
        assert!(matches!(check_loopback_at_for_tests(&format!("{base}/never"), &direct(), &cancel, Duration::from_secs(1)).status, UpgradeStatus::Cancelled));

        // An asset that claims to be a folder or a non-installer is rejected before any request.
        let live = AtomicBool::new(false);
        let canonical = installer_file_name("9.9.9");
        for (name, platform) in [
            ("nested/Setup.exe", PLATFORM), ("ClaudeSwitch.zip", PLATFORM), ("ClaudeSwitch.exe", PLATFORM),
            ("ClaudeSwitch-Setup-9.9.9-win-x64.exe", PLATFORM), ("ClaudeSwitch-9.9.9-win-x64.exe", PLATFORM),
            ("ClaudeSwitch-v9.9.9-windows-x64.exe", PLATFORM), ("ClaudeSwitch-v9.9.9-win-x86.exe", PLATFORM),
            ("claude-switch-v9.9.9-win-x64.exe", PLATFORM), ("ClaudeSwitch-v9.9.8-win-x64.exe", PLATFORM),
            ("ClaudeSwitch-v9.9.9-linux-x64.tar.gz", PLATFORM), ("ClaudeSwitch-v9.9.9-linux-x64.AppImage", PLATFORM),
            (canonical.as_str(), LINUX_MANIFEST_PLATFORM), (canonical.as_str(), "win-x64"),
        ] {
            let bad = ReleaseInfo {
                version: "9.9.9".into(), notes: String::new(),
                asset: Asset { platform: platform.into(), name: name.into(), size: body.len() as u64, sha256: sha256_hex(&body), url: format!("{base}/never") },
            };
            assert_eq!(download_and_stage_loopback_for_tests(&bad, &direct(), &root, &live, &|_, _| {}).unwrap_err(), UpgradeError::InvalidAsset("asset"), "{name} / {platform}");
        }
        let mut invalid_version = ReleaseInfo {
            version: "v9.9.9".into(), notes: String::new(),
            asset: Asset { platform: PLATFORM.into(), name: canonical.clone(), size: body.len() as u64, sha256: sha256_hex(&body), url: format!("{base}/never") },
        };
        assert_eq!(download_and_stage_loopback_for_tests(&invalid_version, &direct(), &root, &live, &|_, _| {}).unwrap_err(), UpgradeError::InvalidAsset("asset"));
        invalid_version.version = "9.9.9".into();
        invalid_version.asset.name = installer_file_name("9.9.10");
        assert_eq!(download_and_stage_loopback_for_tests(&invalid_version, &direct(), &root, &live, &|_, _| {}).unwrap_err(), UpgradeError::InvalidAsset("asset"), "a different version's otherwise-valid artifact name must be rejected");
        let invalid = ProxyConfig { enabled: true, host: String::new(), ..ProxyConfig::default() };
        assert!(matches!(check_loopback_at_for_tests(&format!("{base}/never"), &invalid, &live, Duration::from_secs(1)).status, UpgradeStatus::ProxyInvalid));
        let _ = fs::remove_dir_all(&root);
    }
}