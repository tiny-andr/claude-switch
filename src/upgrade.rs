//! Static-manifest self-upgrade: `latest.json` -> user-confirmed download -> size + SHA-256 ->
//! staged portable ZIP -> helper mode that replaces the two executables and relaunches.
//!
//! The manifest is fetched from GitHub's fixed `releases/latest/download/latest.json` URL (an
//! ordinary file download, not the rate-limited REST API). Only HTTPS endpoints are accepted;
//! loopback HTTP is allowed for tests. No credentials are ever attached. Package bytes are
//! streamed to disk with a bounded buffer and verified before anything is extracted or started.

use std::collections::BTreeMap;
use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use crate::model::is_local_or_private_host;
use crate::proxy::{self, ProxyConfig, ProxyRoute};

pub const MANIFEST_URL: &str =
    "https://github.com/tiny-andr/claude-switch/releases/latest/download/latest.json";
pub const PLATFORM: &str = "windows-x64";
pub const MAX_MANIFEST_BYTES: usize = 256 * 1024;
pub const MAX_PACKAGE_BYTES: u64 = 256 * 1024 * 1024;
pub const MAX_NOTES_BYTES: usize = 16 * 1024;
const MAX_REDIRECTS: usize = 5;
const CHECK_TIMEOUT: Duration = Duration::from_secs(15);
const DOWNLOAD_TIMEOUT: Duration = Duration::from_secs(30 * 60);
const READ_CHUNK: usize = 64 * 1024;
const MAX_SINGLE_EXE_BYTES: u64 = 128 * 1024 * 1024;
const EXE_GUI: &str = "ClaudeSwitch.exe";
const EXE_CLI: &str = "ClaudeSwitchCli.exe";
const README: &str = "README.md";

fn user_agent() -> String {
    format!("ClaudeSwitch/{} upgrade", env!("CARGO_PKG_VERSION"))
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

pub fn check_at_with_proxy(endpoint: &str, config: &ProxyConfig, cancel: &AtomicBool, timeout: Duration) -> CheckResult {
    let started = Instant::now();
    if cancel.load(Ordering::SeqCst) { return failure(UpgradeStatus::Cancelled, started); }
    if validate_url(endpoint, false).is_none() { return failure(UpgradeStatus::InvalidInput, started); }
    let route = match ProxyRoute::from_config(config) {
        Ok(route) => route,
        Err(_) => return failure(UpgradeStatus::ProxyInvalid, started),
    };
    let agent = match proxy::configure_agent(ureq::AgentBuilder::new(), Some(&route), false, &user_agent(), timeout.min(CHECK_TIMEOUT)) {
        Ok(builder) => builder.build(),
        Err(()) => return failure(UpgradeStatus::Network, started),
    };
    let body = match fetch_small(&agent, endpoint, Some(&route), MAX_MANIFEST_BYTES, cancel, started, timeout) {
        Ok(body) => body,
        Err(err) => return failure(map_fetch_error(err), started),
    };
    match evaluate_manifest(env!("CARGO_PKG_VERSION"), &body) {
        Ok(status) => CheckResult { status, current_version: env!("CARGO_PKG_VERSION"), elapsed_ms: elapsed_ms(started) },
        Err(reason) => failure(UpgradeStatus::InvalidManifest(reason), started),
    }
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

/// Parse and validate a manifest body against the current version.
pub fn evaluate_manifest(current: &str, body: &[u8]) -> Result<UpgradeStatus, &'static str> {
    let value: serde_json::Value = serde_json::from_slice(body).map_err(|_| "json")?;
    let object = value.as_object().ok_or("shape")?;
    if object.get("schema").and_then(|v| v.as_u64()) != Some(1) {
        return Err("schema");
    }
    let raw_version = object.get("version").and_then(|v| v.as_str()).ok_or("version")?.trim();
    let version = raw_version.strip_prefix('v').unwrap_or(raw_version);
    if version.is_empty() || version.len() > 128 || !version.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'+')) {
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
    let Some(raw) = assets.iter().filter_map(|v| v.as_object()).find(|a| a.get("platform").and_then(|v| v.as_str()) == Some(PLATFORM)) else {
        return Ok(UpgradeStatus::NotInstallable { latest: version.to_string(), reason: "missing_platform" });
    };
    let Some(name) = raw.get("name").and_then(|v| v.as_str()) else {
        return Ok(UpgradeStatus::NotInstallable { latest: version.to_string(), reason: "missing_name" });
    };
    if !valid_asset_name(name) {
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
    let Some(url) = validate_url(url, false) else {
        return Ok(UpgradeStatus::NotInstallable { latest: version.to_string(), reason: "invalid_url" });
    };
    Ok(UpgradeStatus::Available(ReleaseInfo {
        version: version.to_string(),
        notes: notes.to_string(),
        asset: Asset { platform: PLATFORM.to_string(), name: name.to_string(), size, sha256: sha.to_ascii_lowercase(), url },
    }))
}

fn valid_asset_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 200
        && name.ends_with(".zip")
        && !name.contains(['/', '\\', ':'])
        && name != "."
        && name != ".."
        && !name.chars().any(|c| c.is_control() || c.is_whitespace())
}

/// Accept absolute HTTPS URLs. Plain HTTP is only for loopback/private test or LAN mirrors.
fn validate_url(raw: &str, reject_downgrade_from_https: bool) -> Option<String> {
    let url = raw.trim();
    if url.is_empty() || url.len() > 2048 || url.chars().any(|c| c.is_whitespace() || c.is_control() || c == '\\') {
        return None;
    }
    let lower = url.to_ascii_lowercase();
    let (scheme, rest) = if let Some(rest) = lower.strip_prefix("https://") {
        let _ = rest;
        ("https", &url[8..])
    } else if let Some(rest) = lower.strip_prefix("http://") {
        let _ = rest;
        if reject_downgrade_from_https { return None; }
        ("http", &url[7..])
    } else {
        return None;
    };
    let authority = rest.split(['/', '#']).next().unwrap_or("");
    if authority.is_empty() || authority.contains('@') { return None; }
    let host = if let Some(stripped) = authority.strip_prefix('[') {
        stripped.split(']').next()?
    } else {
        authority.split(':').next().unwrap_or("")
    };
    if host.is_empty() { return None; }
    if scheme == "http" && !is_local_or_private_host(host) { return None; }
    Some(url.to_string())
}

fn resolve_redirect(current: &str, location: &str) -> Option<String> {
    let location = location.trim();
    if location.is_empty() { return None; }
    let joined = if location.starts_with('/') {
        let scheme_end = current.find("://")?;
        let after = &current[scheme_end + 3..];
        let authority = after.split('/').next().unwrap_or("");
        format!("{}://{}{}", &current[..scheme_end], authority, location)
    } else if location.starts_with("https://") || location.starts_with("http://") {
        location.to_string()
    } else {
        return None;
    };
    let was_https = current.to_ascii_lowercase().starts_with("https://");
    validate_url(&joined, was_https)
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

fn open_following(agent: &ureq::Agent, start: &str, accept: Option<&str>, route: Option<&ProxyRoute>) -> Result<ureq::Response, FetchError> {
    let mut url = start.to_string();
    for _hop in 0..=MAX_REDIRECTS {
        let response = match request_headers(agent, &url, accept, route).call() {
            Ok(response) => response,
            Err(ureq::Error::Status(code, response)) if (300..400).contains(&code) => {
                let location = response.header("location").ok_or(FetchError::BadRedirect)?;
                url = resolve_redirect(&url, location).ok_or(FetchError::BadRedirect)?;
                continue;
            }
            Err(ureq::Error::Status(407, _)) => return Err(FetchError::ProxyAuth),
            Err(ureq::Error::Status(code, _)) => return Err(FetchError::Http(code)),
            Err(ureq::Error::Transport(err)) => return Err(transport_error(&err)),
        };
        let code = response.status();
        if (300..400).contains(&code) {
            let location = response.header("location").ok_or(FetchError::BadRedirect)?;
            url = resolve_redirect(&url, location).ok_or(FetchError::BadRedirect)?;
            continue;
        }
        if code == 407 { return Err(FetchError::ProxyAuth); }
        if code != 200 { return Err(FetchError::Http(code)); }
        return Ok(response);
    }
    Err(FetchError::BadRedirect)
}

fn fetch_small(agent: &ureq::Agent, url: &str, route: Option<&ProxyRoute>, limit: usize, cancel: &AtomicBool, started: Instant, timeout: Duration) -> Result<Vec<u8>, FetchError> {
    let response = open_following(agent, url, Some("application/json"), route)?;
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
    Archive(&'static str),
    Io,
}

#[derive(Clone, Debug)]
pub struct StagedUpdate {
    pub version: String,
    pub staging_dir: PathBuf,
    pub payload_dir: PathBuf,
    pub gui_exe: PathBuf,
    pub cli_exe: PathBuf,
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
            return PathBuf::from(base).join("ClaudeSwitch").join("updates");
        }
    }
    std::env::temp_dir().join("claude-switch-updates")
}

/// Download, verify and extract a release into the upgrade cache. `progress(done, total)` is
/// called as bytes arrive. Nothing is extracted before both size and SHA-256 match.
pub fn download_and_stage(
    info: &ReleaseInfo,
    config: &ProxyConfig,
    cancel: &AtomicBool,
    progress: &dyn Fn(u64, u64),
) -> Result<StagedUpdate, UpgradeError> {
    download_and_stage_at(info, config, &default_updates_dir(), cancel, progress)
}

pub fn download_and_stage_at(
    info: &ReleaseInfo,
    config: &ProxyConfig,
    updates_root: &Path,
    cancel: &AtomicBool,
    progress: &dyn Fn(u64, u64),
) -> Result<StagedUpdate, UpgradeError> {
    if cancel.load(Ordering::SeqCst) { return Err(UpgradeError::Cancelled); }
    let asset = &info.asset;
    if !valid_asset_name(&asset.name) || asset.sha256.len() != 64 || !asset.sha256.bytes().all(|b| b.is_ascii_hexdigit())
        || asset.size == 0 || asset.size > MAX_PACKAGE_BYTES
    {
        return Err(UpgradeError::InvalidAsset("asset"));
    }
    let url = validate_url(&asset.url, false).ok_or(UpgradeError::InvalidAsset("url"))?;
    let route = ProxyRoute::from_config(config).map_err(|_| UpgradeError::ProxyInvalid)?;
    let agent = proxy::configure_agent(ureq::AgentBuilder::new(), Some(&route), false, &user_agent(), DOWNLOAD_TIMEOUT)
        .map_err(|_| UpgradeError::Network)?
        .build();
    fs::create_dir_all(updates_root).map_err(|_| UpgradeError::Io)?;
    let staging = updates_root.join(format!("v{}", info.version));
    if staging.exists() { let _ = fs::remove_dir_all(&staging); }
    let payload = staging.join("payload");
    fs::create_dir_all(&payload).map_err(|_| UpgradeError::Io)?;
    let part = staging.join("package.zip.part");
    let package = staging.join("package.zip");
    let result = (|| -> Result<(), UpgradeError> {
        let response = open_following(&agent, &url, Some("application/octet-stream"), Some(&route)).map_err(upgrade_error)?;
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
        fs::rename(&part, &package).map_err(|_| UpgradeError::Io)?;
        extract_portable(&package, &payload)?;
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
    Ok(StagedUpdate {
        version: info.version.clone(),
        staging_dir: staging,
        gui_exe: payload.join(EXE_GUI),
        cli_exe: payload.join(EXE_CLI),
        payload_dir: payload,
    })
}

fn extract_portable(package: &Path, payload: &Path) -> Result<(), UpgradeError> {
    let file = File::open(package).map_err(|_| UpgradeError::Io)?;
    let mut archive = zip::ZipArchive::new(file).map_err(|_| UpgradeError::Archive("zip"))?;
    if archive.len() == 0 || archive.len() > 16 { return Err(UpgradeError::Archive("entries")); }
    let mut seen = BTreeMap::new();
    let mut total = 0u64;
    for index in 0..archive.len() {
        let mut entry = archive.by_index(index).map_err(|_| UpgradeError::Archive("entry"))?;
        if entry.is_dir() || entry.encrypted() { return Err(UpgradeError::Archive("entry")); }
        if entry.unix_mode().is_some_and(|mode| mode & 0o170000 == 0o120000) {
            return Err(UpgradeError::Archive("symlink"));
        }
        let name = entry.name().to_string();
        if name != EXE_GUI && name != EXE_CLI && name != README { return Err(UpgradeError::Archive("unexpected_entry")); }
        if seen.insert(name.clone(), true).is_some() { return Err(UpgradeError::Archive("duplicate_entry")); }
        let size = entry.size();
        if size > MAX_SINGLE_EXE_BYTES { return Err(UpgradeError::Archive("entry_too_large")); }
        total = total.checked_add(size).ok_or(UpgradeError::Archive("too_large"))?;
        if total > MAX_PACKAGE_BYTES { return Err(UpgradeError::Archive("too_large")); }
        if name == README { continue; }
        let destination = payload.join(&name);
        let mut out = File::create(&destination).map_err(|_| UpgradeError::Io)?;
        let mut limited = (&mut entry).take(size.saturating_add(1));
        let copied = io::copy(&mut limited, &mut out).map_err(|_| UpgradeError::Archive("extract"))?;
        if copied != size { return Err(UpgradeError::Archive("extract")); }
        out.flush().map_err(|_| UpgradeError::Io)?;
    }
    if !payload.join(EXE_GUI).is_file() || !payload.join(EXE_CLI).is_file() {
        return Err(UpgradeError::Archive("missing_executable"));
    }
    Ok(())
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
        Self { state: [0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab, 0x5be0cd19], buffer: [0; 64], used: 0, length: 0 }
    }
    pub fn update(&mut self, mut data: &[u8]) {
        self.length = self.length.wrapping_add(data.len() as u64);
        if self.used > 0 {
            let take = (64 - self.used).min(data.len());
            self.buffer[self.used..self.used + take].copy_from_slice(&data[..take]);
            self.used += take; data = &data[take..];
            if self.used == 64 { let block = self.buffer; self.compress(&block); self.used = 0; }
            // A partial tail is now buffered; keep `used` instead of falling through to the
            // empty-tail assignment below (which would reset it to zero).
            if data.is_empty() { return; }
        }
        while data.len() >= 64 {
            let mut block = [0u8; 64]; block.copy_from_slice(&data[..64]); self.compress(&block); data = &data[64..];
        }
        self.buffer[..data.len()].copy_from_slice(data); self.used = data.len();
    }
    fn compress(&mut self, block: &[u8; 64]) {
        const K: [u32; 64] = [
            0x428a2f98,0x71374491,0xb5c0fbcf,0xe9b5dba5,0x3956c25b,0x59f111f1,0x923f82a4,0xab1c5ed5,0xd807aa98,0x12835b01,0x243185be,0x550c7dc3,0x72be5d74,0x80deb1fe,0x9bdc06a7,0xc19bf174,
            0xe49b69c1,0xefbe4786,0x0fc19dc6,0x240ca1cc,0x2de92c6f,0x4a7484aa,0x5cb0a9dc,0x76f988da,0x983e5152,0xa831c66d,0xb00327c8,0xbf597fc7,0xc6e00bf3,0xd5a79147,0x06ca6351,0x14292967,
            0x27b70a85,0x2e1b2138,0x4d2c6dfc,0x53380d13,0x650a7354,0x766a0abb,0x81c2c92e,0x92722c85,0xa2bfe8a1,0xa81a664b,0xc24b8b70,0xc76c51a3,0xd192e819,0xd6990624,0xf40e3585,0x106aa070,
            0x19a4c116,0x1e376c08,0x2748774c,0x34b0bcb5,0x391c0cb3,0x4ed8aa4a,0x5b9cca4f,0x682e6ff3,0x748f82ee,0x78a5636f,0x84c87814,0x8cc70208,0x90befffa,0xa4506ceb,0xbef9a3f7,0xc67178f2];
        let mut w = [0u32; 64];
        for i in 0..16 { w[i] = u32::from_be_bytes([block[i*4], block[i*4+1], block[i*4+2], block[i*4+3]]); }
        for i in 16..64 {
            let s0 = w[i-15].rotate_right(7) ^ w[i-15].rotate_right(18) ^ (w[i-15] >> 3);
            let s1 = w[i-2].rotate_right(17) ^ w[i-2].rotate_right(19) ^ (w[i-2] >> 10);
            w[i] = w[i-16].wrapping_add(s0).wrapping_add(w[i-7]).wrapping_add(s1);
        }
        let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut h] = self.state;
        for i in 0..64 {
            let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let ch = (e & f) ^ (!e & g);
            let t1 = h.wrapping_add(s1).wrapping_add(ch).wrapping_add(K[i]).wrapping_add(w[i]);
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let maj = (a & b) ^ (a & c) ^ (b & c);
            let t2 = s0.wrapping_add(maj);
            h = g; g = f; f = e; e = d.wrapping_add(t1); d = c; c = b; b = a; a = t1.wrapping_add(t2);
        }
        for (slot, value) in self.state.iter_mut().zip([a,b,c,d,e,f,g,h]) { *slot = slot.wrapping_add(value); }
    }
    pub fn finish_hex(mut self) -> String {
        let bit_len = self.length.wrapping_mul(8);
        self.update(&[0x80]);
        if self.used > 56 { while self.used != 0 { self.update(&[0]); } }
        while self.used < 56 { self.update(&[0]); }
        let mut full = self.buffer; full[56..].copy_from_slice(&bit_len.to_be_bytes()); self.compress(&full);
        self.state.iter().map(|word| format!("{word:08x}")).collect()
    }
}

pub fn sha256_hex(data: &[u8]) -> String { let mut h = Sha256::new(); h.update(data); h.finish_hex() }

// ---------------------------------------------------------------------------
// Windows helper mode: staged new GUI waits for old pid, swaps the two exes, relaunches.
// ---------------------------------------------------------------------------
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HelperArgs {
    pub wait_pid: u32,
    pub payload_dir: PathBuf,
    pub target_dir: PathBuf,
}

/// Parse the hidden maintenance mode. Called before single-instance locking in main().
pub fn parse_helper_args<I: IntoIterator<Item = String>>(args: I) -> Option<HelperArgs> {
    let args: Vec<String> = args.into_iter().collect();
    if args.first().map(String::as_str) != Some("--apply-update") { return None; }
    let mut wait_pid = None;
    let mut payload = None;
    let mut target = None;
    let mut i = 1;
    while i + 1 < args.len() {
        match args[i].as_str() {
            "--wait-pid" => wait_pid = args[i + 1].parse::<u32>().ok(),
            "--payload-dir" => payload = Some(PathBuf::from(&args[i + 1])),
            "--target-dir" => target = Some(PathBuf::from(&args[i + 1])),
            _ => {}
        }
        i += 2;
    }
    Some(HelperArgs { wait_pid: wait_pid?, payload_dir: payload?, target_dir: target? })
}

/// Spawn the verified staged GUI in helper mode. The caller must exit immediately afterwards.
pub fn launch_staged_installer(staged: &StagedUpdate) -> Result<(), UpgradeError> {
    let target_dir = std::env::current_exe().map_err(|_| UpgradeError::Io)?.parent().map(Path::to_path_buf).ok_or(UpgradeError::Io)?;
    let mut command = std::process::Command::new(&staged.gui_exe);
    command.arg("--apply-update")
        .arg("--wait-pid").arg(std::process::id().to_string())
        .arg("--payload-dir").arg(&staged.payload_dir)
        .arg("--target-dir").arg(&target_dir);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    command.spawn().map_err(|_| UpgradeError::Io)?;
    Ok(())
}

#[cfg(windows)]
fn wait_for_process(pid: u32) -> bool {
    use windows_sys::Win32::Foundation::{CloseHandle, WAIT_OBJECT_0};
    use windows_sys::Win32::System::Threading::{OpenProcess, WaitForSingleObject};
    const SYNCHRONIZE: u32 = 0x0010_0000;
    unsafe {
        let handle = OpenProcess(SYNCHRONIZE, 0, pid);
        if handle.is_null() { return true; }
        let result = WaitForSingleObject(handle, 30_000);
        CloseHandle(handle);
        // A live but wedged old process still owns the executable; refuse to swap rather than
        // overwrite files underneath it. WAIT_TIMEOUT is not permission to proceed.
        result == WAIT_OBJECT_0
    }
}

#[cfg(not(windows))]
fn wait_for_process(_pid: u32) -> bool { true }

/// Move the verified executables into place, rolling back on failure. Never touches config,
/// vault, prefs, proxy or registry data. `replace_self` keeps the helper's staged exe alive.
pub fn apply_staged_payload(payload_dir: &Path, target_dir: &Path, wait_pid: u32) -> Result<(), &'static str> {
    if !wait_for_process(wait_pid) { return Err("old process did not exit before the update deadline"); }
    let mut moved_old: Vec<(PathBuf, PathBuf)> = Vec::new();
    let mut copied_new: Vec<PathBuf> = Vec::new();
    let result = (|| -> Result<(), &'static str> {
        for name in [EXE_GUI, EXE_CLI] {
            let source = payload_dir.join(name);
            let target = target_dir.join(name);
            if !source.is_file() { return Err("staged payload missing executable"); }
            let backup = target_dir.join(format!("{name}.upgrade-old"));
            let had_old = target.exists();
            if had_old {
                let _ = fs::remove_file(&backup);
                fs::rename(&target, &backup).map_err(|_| "cannot replace running or read-only executable")?;
                moved_old.push((target.clone(), backup));
            }
            // Track the destination before copying so a partial file from a failed copy is removed
    // during rollback too.
            copied_new.push(target.clone());
            fs::copy(&source, &target).map_err(|_| "cannot write new executable")?;
        }
        Ok(())
    })();
    if result.is_err() {
        for path in copied_new { let _ = fs::remove_file(path); }
        for (target, backup) in moved_old.into_iter().rev() {
            let _ = fs::rename(backup, target);
        }
        return result;
    }
    for name in [EXE_GUI, EXE_CLI] {
        let _ = fs::remove_file(target_dir.join(format!("{name}.upgrade-old")));
    }
    // Best effort: the helper executable itself is still mapped, so its staging directory may
    // only disappear partly now; the next normal GUI launch removes the remainder.
    if let Ok(exe) = std::env::current_exe() {
        if let Some(staging) = exe.parent().and_then(Path::parent) {
            if staging.file_name().is_some_and(|n| n.to_string_lossy().starts_with('v')) {
                let _ = fs::remove_dir_all(staging);
            }
        }
    }
    Ok(())
}

#[cfg(windows)]
fn helper_alert(message_key: &'static str) {
    use windows_sys::Win32::UI::WindowsAndMessaging::{MessageBoxW, MB_ICONERROR, MB_OK};
    // The helper is the newly staged GUI in maintenance mode: initialize only the language
    // preference (read-only), never the vault/service or single-instance lock.
    let _ = crate::i18n::init_default_language();
    let text = crate::i18n::t(message_key);
    let body: Vec<u16> = text.encode_utf16().chain(std::iter::once(0)).collect();
    let caption: Vec<u16> = "ClaudeSwitch".encode_utf16().chain(std::iter::once(0)).collect();
    unsafe { MessageBoxW(std::ptr::null_mut(), body.as_ptr(), caption.as_ptr(), MB_OK | MB_ICONERROR); }
}

/// Run hidden helper mode from main(). Returns `None` for normal launches.
pub fn run_update_helper_if_requested() -> Option<i32> {
    let args = parse_helper_args(std::env::args().skip(1))?;
    match apply_staged_payload(&args.payload_dir, &args.target_dir, args.wait_pid) {
        Ok(()) => {
            let relaunched = std::process::Command::new(args.target_dir.join(EXE_GUI)).spawn().is_ok();
            if !relaunched {
                #[cfg(windows)]
                helper_alert("settings.update.restart_failed");
                return Some(1);
            }
            Some(0)
        }
        Err(_) => {
            // The rollback restored whichever executables were moved. Tell the user why the
            // update stopped instead of silently returning them to an unexplained old UI.
            #[cfg(windows)]
            helper_alert("settings.update.helper_failed");
            let _ = std::process::Command::new(args.target_dir.join(EXE_GUI)).spawn();
            Some(1)
        }
    }
}

/// Delete leftover staging directories from prior upgrades. Safe at normal GUI startup.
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
            "notes": "Portable build notes\nSecond line",
            "assets": [{"platform": PLATFORM, "name": format!("ClaudeSwitch-v{version}-win-x64.zip"), "size": size, "sha256": sha, "url": asset_url}]
        }).to_string().into_bytes()
    }

    fn portable_zip(entries: &[(&str, &[u8])]) -> Vec<u8> {
        let mut cursor = io::Cursor::new(Vec::new());
        {
            let mut writer = zip::ZipWriter::new(&mut cursor);
            let options = zip::write::SimpleFileOptions::default();
            for (name, bytes) in entries {
                writer.start_file(*name, options).unwrap();
                writer.write_all(bytes).unwrap();
            }
            writer.finish().unwrap();
        }
        cursor.into_inner()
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
        for part in [&b"a"[..], b"b", b"c"] { odd.update(part); }
        assert_eq!(odd.finish_hex(), "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
    }

    #[test]
    fn manifest_validation_compares_versions_and_refuses_unsafe_or_incomplete_inputs() {
        let sha = "a".repeat(64);
        let url = "https://github.com/tiny-andr/claude-switch/releases/download/v9.9.9/ClaudeSwitch-v9.9.9-win-x64.zip";
        let available = evaluate_manifest("1.1.1", &manifest("9.9.9", url, 1234, &sha)).unwrap();
        let UpgradeStatus::Available(info) = available else { panic!("expected available") };
        assert_eq!(info.version, "9.9.9");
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
        for bad_name in ["../ClaudeSwitch.zip", "sub/ClaudeSwitch.zip", "ClaudeSwitch.exe", "a b.zip", ""] {
            let mut named = value.clone(); named["assets"][0]["name"] = bad_name.into();
            let status = evaluate_manifest("1.1.1", named.to_string().as_bytes()).unwrap();
            assert!(matches!(status, UpgradeStatus::NotInstallable { .. }), "{bad_name}");
        }
        for bad_url in ["http://github.com/a.zip", "file:///C:/a.zip", "https://user:pass@github.com/a.zip", "https://github.com/a b.zip", "javascript:alert(1)"] {
            let mut u = value.clone(); u["assets"][0]["url"] = bad_url.into();
            assert_eq!(evaluate_manifest("1.1.1", u.to_string().as_bytes()).unwrap(), UpgradeStatus::NotInstallable { latest: "9.9.9".into(), reason: "invalid_url" }, "{bad_url}");
        }
        assert_eq!(evaluate_manifest("1.1.1", b"not json"), Err("json"));
        assert_eq!(evaluate_manifest("1.1.1", br#"{"schema":2,"version":"9.9.9","notes":"","assets":[]}"#), Err("schema"));
        assert_eq!(evaluate_manifest("1.1.1", br#"{"schema":1,"version":"../9.9.9","notes":"","assets":[]}"#), Err("version"));
        let mut bad_notes = value.clone(); bad_notes["notes"] = "x".repeat(MAX_NOTES_BYTES + 1).into();
        assert_eq!(evaluate_manifest("1.1.1", bad_notes.to_string().as_bytes()), Err("notes"));
        // HTTP is confined to loopback/private hosts (test and LAN mirrors); HTTPS redirects may not downgrade.
        assert!(validate_url("http://127.0.0.1:8080/a", false).is_some());
        assert!(validate_url("http://127.0.0.1:8080/a", true).is_none());
        assert!(validate_url("http://example.com/a", false).is_none());
        assert_eq!(resolve_redirect("https://github.com/a", "/b/c").as_deref(), Some("https://github.com/b/c"));
        assert_eq!(resolve_redirect("https://github.com/a", "https://release-assets.githubusercontent.com/x"), Some("https://release-assets.githubusercontent.com/x".into()));
        assert_eq!(resolve_redirect("https://github.com/a", "http://127.0.0.1/x"), None);
        assert_eq!(resolve_redirect("http://127.0.0.1:9/a", "/b").as_deref(), Some("http://127.0.0.1:9/b"));
    }

    #[test]
    fn helper_arguments_are_strict_and_paths_survive() {
        assert_eq!(parse_helper_args(["hello".to_string()]), None);
        assert_eq!(parse_helper_args(["--apply-update".to_string(), "--wait-pid".to_string(), "x".to_string()]), None);
        let parsed = parse_helper_args([
            "--apply-update", "--wait-pid", "42", "--payload-dir", r"C:\tmp dir\payload", "--target-dir", r"D:\Apps\Claude Switch",
        ].into_iter().map(String::from)).unwrap();
        assert_eq!(parsed.wait_pid, 42);
        assert_eq!(parsed.payload_dir, PathBuf::from(r"C:\tmp dir\payload"));
        assert_eq!(parsed.target_dir, PathBuf::from(r"D:\Apps\Claude Switch"));
    }

    #[test]
    fn check_and_verified_download_follow_redirects_without_credentials() {
        let (listener, base) = bound();
        let zip = portable_zip(&[
            (EXE_GUI, b"MZ fake new gui payload"),
            (EXE_CLI, b"MZ fake new cli payload"),
            (README, b"readme"),
        ]);
        let digest = sha256_hex(&zip);
        let manifest_body = manifest("9.9.9", &format!("{base}/redirect"), zip.len() as u64, &digest);
        let (log, server) = serve_on(listener, vec![
            ("/latest.json", Reply::ok(manifest_body)),
            ("/redirect", Reply::redirect("/asset.zip")),
            ("/asset.zip", Reply::ok(zip.clone())),
        ]);
        let cancel = AtomicBool::new(false);
        let checked = check_at_with_proxy(&format!("{base}/latest.json"), &direct(), &cancel, Duration::from_secs(5));
        let info = checked.available().expect("available manifest").clone();
        assert_eq!(info.version, "9.9.9");
        assert_eq!(info.asset.size, zip.len() as u64);
        let root = std::env::temp_dir().join(format!("claude-switch-upgrade-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let progress = Mutex::new(Vec::new());
        let staged = download_and_stage_at(&info, &direct(), &root, &cancel, &|done, total| progress.lock().unwrap().push((done, total))).unwrap();
        assert_eq!(fs::read(&staged.gui_exe).unwrap(), b"MZ fake new gui payload");
        assert_eq!(fs::read(&staged.cli_exe).unwrap(), b"MZ fake new cli payload");
        assert!(!staged.payload_dir.join(README).exists(), "README is allowed in the zip but never extracted");
        assert!(!staged.staging_dir.join("package.zip.part").exists());
        assert!(staged.staging_dir.join("package.zip").is_file());
        let samples = progress.into_inner().unwrap();
        assert!(!samples.is_empty());
        assert_eq!(samples.last().copied(), Some((zip.len() as u64, zip.len() as u64)));
        assert!(samples.iter().all(|(done, total)| *total == zip.len() as u64 && *done <= *total));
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
    fn corrupt_digest_is_discarded_and_never_extracted() {
        let (listener, base) = bound();
        let zip = portable_zip(&[(EXE_GUI, b"MZ new gui"), (EXE_CLI, b"MZ new cli")]);
        let info = ReleaseInfo {
            version: "9.9.9".into(), notes: "notes".into(),
            asset: Asset { platform: PLATFORM.into(), name: "ClaudeSwitch-v9.9.9-win-x64.zip".into(), size: zip.len() as u64, sha256: "0".repeat(64), url: format!("{base}/asset.zip") },
        };
        let (log, server) = serve_on(listener, vec![("/asset.zip", Reply::ok(zip.clone()))]);
        let root = std::env::temp_dir().join(format!("claude-switch-upgrade-corrupt-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let cancel = AtomicBool::new(false);
        assert_eq!(download_and_stage_at(&info, &direct(), &root, &cancel, &|_, _| {}).unwrap_err(), UpgradeError::HashMismatch);
        assert!(!root.join("v9.9.9").exists(), "failed verification removes the staging directory");
        server.join().unwrap();
        assert_eq!(log.lock().unwrap().len(), 1);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn size_mismatch_and_cancelled_checks_leave_nothing_staged() {
        let (listener, base) = bound();
        let body = b"PK fake short body".to_vec();
        let (log, server) = serve_on(listener, vec![("/asset.zip", Reply::ok(body.clone()))]);
        let info = ReleaseInfo {
            version: "9.9.9".into(), notes: "notes".into(),
            asset: Asset { platform: PLATFORM.into(), name: "ClaudeSwitch-v9.9.9-win-x64.zip".into(), size: body.len() as u64 + 3, sha256: sha256_hex(&body), url: format!("{base}/asset.zip") },
        };
        let root = std::env::temp_dir().join(format!("claude-switch-upgrade-size-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let cancel = AtomicBool::new(false);
        assert_eq!(download_and_stage_at(&info, &direct(), &root, &cancel, &|_, _| {}).unwrap_err(), UpgradeError::SizeMismatch);
        assert!(!root.join("v9.9.9").exists());
        server.join().unwrap();
        assert_eq!(log.lock().unwrap().len(), 1);
        cancel.store(true, Ordering::SeqCst);
        assert_eq!(download_and_stage_at(&info, &direct(), &root, &cancel, &|_, _| {}).unwrap_err(), UpgradeError::Cancelled);
        assert!(matches!(check_at_with_proxy(&format!("{base}/never"), &direct(), &cancel, Duration::from_secs(1)).status, UpgradeStatus::Cancelled));
        let invalid = ProxyConfig { enabled: true, host: String::new(), ..ProxyConfig::default() };
        let live = AtomicBool::new(false);
        assert!(matches!(check_at_with_proxy(&format!("{base}/never"), &invalid, &live, Duration::from_secs(1)).status, UpgradeStatus::ProxyInvalid));
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn archive_rejects_unexpected_executables_and_traversal_names() {
        let (listener, base) = bound();
        let zip = portable_zip(&[(EXE_GUI, b"gui"), (EXE_CLI, b"cli"), ("../evil.exe", b"evil")]);
        let (_, server) = serve_on(listener, vec![("/asset.zip", Reply::ok(zip.clone()))]);
        let info = ReleaseInfo {
            version: "9.9.9".into(), notes: String::new(),
            asset: Asset { platform: PLATFORM.into(), name: "ClaudeSwitch-v9.9.9-win-x64.zip".into(), size: zip.len() as u64, sha256: sha256_hex(&zip), url: format!("{base}/asset.zip") },
        };
        let root = std::env::temp_dir().join(format!("claude-switch-upgrade-zip-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let cancel = AtomicBool::new(false);
        assert_eq!(download_and_stage_at(&info, &direct(), &root, &cancel, &|_, _| {}).unwrap_err(), UpgradeError::Archive("unexpected_entry"));
        assert!(!root.join("v9.9.9").exists());
        assert!(!root.join("evil.exe").exists());
        server.join().unwrap();
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn staged_swap_succeeds_and_failed_copy_rolls_back_both_executables() {
        let root = std::env::temp_dir().join(format!("claude-switch-upgrade-swap-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let payload = root.join("payload");
        let target = root.join("installed");
        fs::create_dir_all(&payload).unwrap();
        fs::create_dir_all(&target).unwrap();
        fs::write(target.join(EXE_GUI), b"old gui").unwrap();
        fs::write(target.join(EXE_CLI), b"old cli").unwrap();
        // Missing CLI in payload makes the second step fail after GUI was replaced.
        fs::write(payload.join(EXE_GUI), b"new gui").unwrap();
        assert_eq!(apply_staged_payload(&payload, &target, 0), Err("staged payload missing executable"));
        assert_eq!(fs::read(target.join(EXE_GUI)).unwrap(), b"old gui");
        assert_eq!(fs::read(target.join(EXE_CLI)).unwrap(), b"old cli");
        assert!(!target.join(format!("{EXE_GUI}.upgrade-old")).exists());
        assert!(!target.join(format!("{EXE_CLI}.upgrade-old")).exists());

        fs::write(payload.join(EXE_CLI), b"new cli").unwrap();
        apply_staged_payload(&payload, &target, 0).unwrap();
        assert_eq!(fs::read(target.join(EXE_GUI)).unwrap(), b"new gui");
        assert_eq!(fs::read(target.join(EXE_CLI)).unwrap(), b"new cli");
        assert!(!target.join(format!("{EXE_GUI}.upgrade-old")).exists());
        assert!(!target.join(format!("{EXE_CLI}.upgrade-old")).exists());
        let _ = fs::remove_dir_all(&root);
    }
}
