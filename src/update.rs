//! update：GitHub Release 更新检查后端（仅供 GUI 在用户主动点击时调用）。
//!
//! 本模块只读公开的 `releases/latest` 接口，不写日志、不读写文件或配置、不下载或安装更新，
//! 也不在导入或启动时自动发起请求。请求只带 User-Agent / Accept / GitHub API 版本头，
//! 不发送任何 Key、Token、Cookie 或本机供应商信息。
//!
//! 实现要点：
//! - 传输与 `netcheck` 共用代理策略：无代理参数的旧接口 Windows 走 WinHTTP（系统代理自动发现，
//!   回环与局域网私有地址直连），其他平台走 ureq 环境代理。`*_with_proxy` 在启用时显式走所选
//!   SOCKS5 或 HTTP 代理（含 CONNECT），关闭时直连；不关闭 TLS 校验，不跟随重定向。
//! - 阻塞的传输调用放在工作线程里；调用线程以 ≤250ms 的粒度轮询取消标志与总 deadline。
//! - 响应体最多读取 1 MiB（超出返回 `TooLarge`），非 200 响应不读取正文。
//! - 结果只包含结构化的机器可读状态与固定数据，不携带响应原文、请求头或任何秘密；
//!   面向用户的文案由 GUI 按 `UpdateStatus` 与 i18n 表生成。
//!
//! 版本比较按 SemVer 2.0.0 的优先级：`MAJOR.MINOR.PATCH` 逐段按数值比较，忽略 build
//! metadata（`+...`）；预发布版本低于同核心的正式版本，预发布标识符按“数字 < 字母”与
//! 数值 / ASCII 字典序比较。`tag_name` 允许带一个小写或大写 `v` 前缀。

use std::cmp::Ordering as CmpOrdering;
#[cfg(windows)]
use std::ffi::c_void;
use std::io::Read as _;
#[cfg(windows)]
use std::ptr;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, mpsc};
use std::time::{Duration, Instant};

use crate::proxy::{self, ProxyConfig, ProxyRoute};

/// 默认总超时预算：15 秒。
pub const DEFAULT_TIMEOUT: Duration = Duration::from_secs(15);
/// 响应体上限：1 MiB。
pub const MAX_RESPONSE_BYTES: usize = 1024 * 1024;
/// 固定仓库 tiny-andr/claude-switch 的 GitHub 最新 Release API 地址。
pub const GITHUB_LATEST_RELEASE_URL: &str =
    "https://api.github.com/repos/tiny-andr/claude-switch/releases/latest";

/// 版本号（含可选前缀 `v`、预发布与 build 元数据）的最大字节数。
const MAX_VERSION_TAG_BYTES: usize = 128;
/// Release 页面地址的最大字节数。
const MAX_RELEASE_URL_BYTES: usize = 2048;
/// 只允许打开本仓库在 GitHub 上的 HTTPS Release 页面。
const RELEASE_URL_PREFIX: &str = "https://github.com/tiny-andr/claude-switch/releases/";
/// 等待响应时，调用线程检查 cancel / deadline 的最长间隔。
const POLL_SLICE: Duration = Duration::from_millis(250);
/// 每次读取的最大分片，避免按服务端宣称的大小一次性分配。
const READ_CHUNK: usize = 64 * 1024;
/// 公开 GitHub API 要求的 User-Agent；不含任何秘密。
const USER_AGENT: &str = concat!("ClaudeSwitch/", env!("CARGO_PKG_VERSION"), " update-check");
/// GitHub REST API 推荐的媒体类型。
const GITHUB_ACCEPT: &str = "application/vnd.github+json";
/// 固定 GitHub REST API 版本头，避免响应形状随默认版本漂移。
const GITHUB_API_VERSION: &str = "2022-11-28";

/// 更新检查的机器可读状态。
///
/// 成功类：`UpdateAvailable` / `UpToDate` / `NoReleases`；
/// 失败类：`Cancelled` / `Timeout` / `Network` / `ProxyAuth` / `ProxyInvalid` /
/// `Http(code)` / `RateLimited` / `InvalidResponse` / `TooLarge` / `InvalidInput`。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum UpdateStatus {
    /// 远端最新正式/预发布版本高于当前版本。`latest` 已去掉前缀 `v`、忽略 build 元数据；
    /// `url` 是已验证的本仓库 GitHub HTTPS Release 页面。
    UpdateAvailable { latest: String, url: String },
    /// 当前版本已不低于远端最新版本（相同、更新或本地为更新的预发布）。
    UpToDate,
    /// GitHub 返回 404：该仓库没有已发布的 Release（也可能是仓库不可见，按无 Release 处理）。
    NoReleases,
    /// 调用方通过 `cancel` 取消了检查。
    Cancelled,
    /// 超过调用方给定的总超时预算（或底层传输超时）。
    Timeout,
    /// 无法连接、DNS/代理/TLS 失败或线程启动失败；不包含底层错误原文。
    Network,
    /// 配置的代理拒绝了凭据（HTTP 407 或 SOCKS5 认证失败）。
    ProxyAuth,
    /// 启用了代理，但代理地址、端口或认证字段未通过校验。
    ProxyInvalid,
    /// 收到了非 200 的 HTTP 响应（404/429/限流 403 除外），携带状态码。
    Http(u16),
    /// GitHub 限流：HTTP 429，或 HTTP 403 且 `x-ratelimit-remaining: 0` / 带 `Retry-After`。
    RateLimited,
    /// 200 响应不是合法 JSON，或缺少/含有类型错误的 `tag_name` / `html_url` 等字段。
    InvalidResponse,
    /// 响应体超过 [`MAX_RESPONSE_BYTES`] 上限，已停止读取。
    TooLarge,
    /// 注入的端点格式无效，或当前版本号无法解析（正常构建不会出现）。
    InvalidInput,
}

/// 一次更新检查的完整结构化结果；字段只含固定数据，不含响应原文或秘密。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UpdateCheckResult {
    /// 机器可读状态；GUI 据此选择 i18n 文案。
    pub status: UpdateStatus,
    /// 当前编译版本（`CARGO_PKG_VERSION`）。
    pub current_version: &'static str,
    /// 解析成功且非 draft 的远端版本（已去 `v` 前缀、规范化）；错误 / 无 Release 时为 `None`。
    pub latest_version: Option<String>,
    /// 解析成功且非 draft 的 Release 页面地址；错误 / 无 Release 时为 `None`。
    pub release_url: Option<String>,
    /// 远端 Release 是否被 GitHub 标记为 `prerelease`（仅成功解析到 Release 时可能为 `true`）。
    pub is_prerelease: bool,
    /// 收到 HTTP 状态行时为 `Some(code)`；网络失败 / 超时 / 取消时为 `None`。
    pub http_status: Option<u16>,
    /// 本次检查耗时（毫秒）。
    pub elapsed_ms: u64,
}

impl UpdateCheckResult {
    /// 是否应提示用户有新版本。
    pub fn is_update_available(&self) -> bool {
        matches!(self.status, UpdateStatus::UpdateAvailable { .. })
    }
}

/// 检查固定仓库的最新 GitHub Release，默认 15 秒预算。
///
/// 这是阻塞调用：GUI 应在用户点击“检查更新”后把它放到工作线程执行，并通过 `cancel`
/// 在窗口关闭或用户离开时取消。本函数不会自动触发，也不写任何文件或日志。
pub fn check_latest(cancel: &AtomicBool, timeout: Duration) -> UpdateCheckResult {
    check_latest_at(GITHUB_LATEST_RELEASE_URL, cancel, timeout)
}

/// GUI entry point: enabled uses only the configured SOCKS5 / HTTP(S) proxy; disabled uses
/// a direct connection. Legacy [`check_latest`] keeps its system-proxy behavior.
pub fn check_latest_with_proxy(
    config: &ProxyConfig,
    cancel: &AtomicBool,
    timeout: Duration,
) -> UpdateCheckResult {
    let started = Instant::now();
    let current = env!("CARGO_PKG_VERSION");
    let route = match ProxyRoute::from_config(config) {
        Ok(route) => route,
        Err(_) => return simple_result(UpdateStatus::ProxyInvalid, current, started, None),
    };
    check_latest_at_with_route(GITHUB_LATEST_RELEASE_URL, cancel, timeout, Some(route))
}

/// 与 [`check_latest`] 相同，但允许注入端点和总超时（供回环 mock 测试使用）。
///
/// `endpoint` 必须是绝对的 `http://` 或 `https://` URL；生产路径只应传入
/// [`GITHUB_LATEST_RELEASE_URL`]。版本仍与当前编译版本 `CARGO_PKG_VERSION` 比较。
pub fn check_latest_at(
    endpoint: &str,
    cancel: &AtomicBool,
    timeout: Duration,
) -> UpdateCheckResult {
    check_latest_at_with_route(endpoint, cancel, timeout, None)
}

/// Loopback-testable variant of [`check_latest_with_proxy`] with an explicit endpoint.
/// Production uses only [`GITHUB_LATEST_RELEASE_URL`].
pub fn check_latest_at_with_proxy(
    endpoint: &str,
    config: &ProxyConfig,
    cancel: &AtomicBool,
    timeout: Duration,
) -> UpdateCheckResult {
    let started = Instant::now();
    let current = env!("CARGO_PKG_VERSION");
    let route = match ProxyRoute::from_config(config) {
        Ok(route) => route,
        Err(_) => return simple_result(UpdateStatus::ProxyInvalid, current, started, None),
    };
    check_latest_at_with_route(endpoint, cancel, timeout, Some(route))
}

fn check_latest_at_with_route(
    endpoint: &str,
    cancel: &AtomicBool,
    timeout: Duration,
    route: Option<ProxyRoute>,
) -> UpdateCheckResult {
    let started = Instant::now();
    let current = env!("CARGO_PKG_VERSION");

    if cancel.load(Ordering::SeqCst) {
        return simple_result(UpdateStatus::Cancelled, current, started, None);
    }
    if parse_version(current).is_none() {
        return simple_result(UpdateStatus::InvalidInput, current, started, None);
    }
    let Some(prepared) = prepare_request(endpoint) else {
        return simple_result(UpdateStatus::InvalidInput, current, started, None);
    };
    if timeout.is_zero() {
        return simple_result(UpdateStatus::Timeout, current, started, None);
    }

    // 阻塞的 WinHTTP / ureq 调用留在工作线程；调用线程只负责取消与总 deadline。
    let shared_cancel = Arc::new(AtomicBool::new(false));
    let worker_cancel = Arc::clone(&shared_cancel);
    let (tx, rx) = mpsc::sync_channel::<TransportOutcome>(1);
    let spawned = std::thread::Builder::new()
        .name("update-check-http".to_string())
        .spawn(move || {
            let outcome = run_transport(prepared, timeout, &worker_cancel, route.as_ref());
            let _ = tx.send(outcome);
        });
    if spawned.is_err() {
        return simple_result(UpdateStatus::Network, current, started, None);
    }

    loop {
        if cancel.load(Ordering::SeqCst) {
            shared_cancel.store(true, Ordering::SeqCst);
            return simple_result(UpdateStatus::Cancelled, current, started, None);
        }
        let elapsed = started.elapsed();
        if elapsed >= timeout {
            shared_cancel.store(true, Ordering::SeqCst);
            return simple_result(UpdateStatus::Timeout, current, started, None);
        }
        let slice = (timeout - elapsed).min(POLL_SLICE);
        match rx.recv_timeout(slice) {
            Ok(outcome) => return finish_outcome(outcome, current, started),
            Err(mpsc::RecvTimeoutError::Timeout) => continue,
            Err(mpsc::RecvTimeoutError::Disconnected) => {
                return simple_result(UpdateStatus::Network, current, started, None);
            }
        }
    }
}

fn elapsed_ms(started: Instant) -> u64 {
    let ms = started.elapsed().as_millis();
    if ms > u64::MAX as u128 {
        u64::MAX
    } else {
        ms as u64
    }
}

fn simple_result(
    status: UpdateStatus,
    current: &'static str,
    started: Instant,
    http_status: Option<u16>,
) -> UpdateCheckResult {
    UpdateCheckResult {
        status,
        current_version: current,
        latest_version: None,
        release_url: None,
        is_prerelease: false,
        http_status,
        elapsed_ms: elapsed_ms(started),
    }
}

// ---------------------------------------------------------------------------
// 结果映射与 JSON 解析
// ---------------------------------------------------------------------------

enum TransportOutcome {
    Response {
        status: u16,
        body: Vec<u8>,
        rate_limited: bool,
    },
    Timeout,
    Cancelled,
    Network,
    ProxyAuth,
    TooLarge,
}

fn finish_outcome(
    outcome: TransportOutcome,
    current: &'static str,
    started: Instant,
) -> UpdateCheckResult {
    match outcome {
        TransportOutcome::Timeout => simple_result(UpdateStatus::Timeout, current, started, None),
        TransportOutcome::Cancelled => {
            simple_result(UpdateStatus::Cancelled, current, started, None)
        }
        TransportOutcome::ProxyAuth => {
            simple_result(UpdateStatus::ProxyAuth, current, started, None)
        }
        TransportOutcome::Network => simple_result(UpdateStatus::Network, current, started, None),
        // 只有状态 200 之后才会读取正文，因此超限时状态行已知。
        TransportOutcome::TooLarge => {
            simple_result(UpdateStatus::TooLarge, current, started, Some(200))
        }
        TransportOutcome::Response {
            status,
            body,
            rate_limited,
        } => finish_response(status, body, rate_limited, current, started),
    }
}

fn finish_response(
    status: u16,
    body: Vec<u8>,
    rate_limited: bool,
    current: &'static str,
    started: Instant,
) -> UpdateCheckResult {
    if status == 404 {
        // `releases/latest` 在仓库尚无已发布 Release 时返回 404。
        return simple_result(UpdateStatus::NoReleases, current, started, Some(404));
    }
    if rate_limited || status == 429 {
        return simple_result(UpdateStatus::RateLimited, current, started, Some(status));
    }
    if status != 200 {
        return simple_result(UpdateStatus::Http(status), current, started, Some(status));
    }

    match evaluate_release(current, &body) {
        Ok(evaluation) => UpdateCheckResult {
            status: evaluation.status,
            current_version: current,
            latest_version: evaluation.latest_version,
            release_url: evaluation.release_url,
            is_prerelease: evaluation.is_prerelease,
            http_status: Some(200),
            elapsed_ms: elapsed_ms(started),
        },
        Err(()) => simple_result(UpdateStatus::InvalidResponse, current, started, Some(200)),
    }
}

struct Evaluation {
    status: UpdateStatus,
    latest_version: Option<String>,
    release_url: Option<String>,
    is_prerelease: bool,
}

struct Release {
    version: Version,
    url: String,
    prerelease: bool,
    draft: bool,
}

/// 解析并评估 200 响应正文。错误不携带服务端原文。
fn evaluate_release(current: &str, body: &[u8]) -> Result<Evaluation, ()> {
    let current_version = parse_version(current).ok_or(())?;
    let release = parse_release_body(body)?;
    if release.draft {
        // draft 不应从 latest 端点返回；即使返回也不提示更新，视为没有已发布 Release。
        return Ok(Evaluation {
            status: UpdateStatus::NoReleases,
            latest_version: None,
            release_url: None,
            is_prerelease: false,
        });
    }

    let normalized = release.version.to_string();
    let status = match compare_versions(&release.version, &current_version) {
        CmpOrdering::Greater => UpdateStatus::UpdateAvailable {
            latest: normalized.clone(),
            url: release.url.clone(),
        },
        _ => UpdateStatus::UpToDate,
    };
    Ok(Evaluation {
        status,
        latest_version: Some(normalized),
        release_url: Some(release.url),
        is_prerelease: release.prerelease,
    })
}

fn parse_release_body(body: &[u8]) -> Result<Release, ()> {
    let value: serde_json::Value = serde_json::from_slice(body).map_err(|_| ())?;
    let object = value.as_object().ok_or(())?;
    let tag = object.get("tag_name").and_then(|v| v.as_str()).ok_or(())?;
    let html_url = object.get("html_url").and_then(|v| v.as_str()).ok_or(())?;
    let prerelease = optional_bool(object, "prerelease")?;
    let draft = optional_bool(object, "draft")?;
    let version = parse_version(tag).ok_or(())?;
    let url = validate_release_url(html_url).ok_or(())?;
    Ok(Release {
        version,
        url,
        prerelease,
        draft,
    })
}

fn optional_bool(
    object: &serde_json::Map<String, serde_json::Value>,
    key: &str,
) -> Result<bool, ()> {
    match object.get(key) {
        None => Ok(false),
        Some(value) => value.as_bool().ok_or(()),
    }
}

/// 只接受本仓库 GitHub 上的 HTTPS Release 页面，拒绝 `javascript:`、明文 HTTP、
/// 带凭据或其他站点的地址，避免把不可信内容交给系统浏览器打开。
fn validate_release_url(raw: &str) -> Option<String> {
    let url = raw.trim();
    if url.is_empty() || url.len() > MAX_RELEASE_URL_BYTES {
        return None;
    }
    if url
        .chars()
        .any(|c| c.is_whitespace() || c.is_control() || c == '\\')
    {
        return None;
    }
    let rest = url.strip_prefix(RELEASE_URL_PREFIX)?;
    if rest.is_empty() || rest.starts_with('/') || rest.contains("..") {
        return None;
    }
    Some(url.to_string())
}

// ---------------------------------------------------------------------------
// SemVer 解析与比较（无第三方依赖）
// ---------------------------------------------------------------------------

#[derive(Clone, Debug, PartialEq, Eq)]
struct Version {
    major: u64,
    minor: u64,
    patch: u64,
    prerelease: Vec<PrereleaseId>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum PrereleaseId {
    Numeric(u64),
    Alpha(String),
}

impl std::fmt::Display for Version {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}.{}.{}", self.major, self.minor, self.patch)?;
        if !self.prerelease.is_empty() {
            write!(f, "-")?;
            for (index, id) in self.prerelease.iter().enumerate() {
                if index > 0 {
                    write!(f, ".")?;
                }
                match id {
                    PrereleaseId::Numeric(number) => write!(f, "{number}")?,
                    PrereleaseId::Alpha(text) => write!(f, "{text}")?,
                }
            }
        }
        Ok(())
    }
}

/// 比较两个 SemVer 文本，供其他版本检查复用同一套比较规则（不改变本模块的更新语义）。
pub fn compare_semver(left: &str, right: &str) -> Option<CmpOrdering> {
    Some(compare_versions(&parse_version(left)?, &parse_version(right)?))
}

/// 解析 `[v|V]MAJOR.MINOR.PATCH[-PRERELEASE][+BUILD]`。不接受前后空白、控制字符或非 ASCII。
fn parse_version(input: &str) -> Option<Version> {
    if input.is_empty() || input.len() > MAX_VERSION_TAG_BYTES || !input.is_ascii() {
        return None;
    }
    let input = input
        .strip_prefix('v')
        .or_else(|| input.strip_prefix('V'))
        .unwrap_or(input);
    if input.is_empty() {
        return None;
    }

    let (without_build, build) = match input.split_once('+') {
        Some((left, right)) => (left, Some(right)),
        None => (input, None),
    };
    if let Some(build) = build {
        if !valid_dot_identifiers(build) {
            return None;
        }
    }

    let (core, prerelease_text) = match without_build.split_once('-') {
        Some((left, right)) => (left, Some(right)),
        None => (without_build, None),
    };
    let mut parts = core.split('.');
    let major = parse_numeric_component(parts.next()?)?;
    let minor = parse_numeric_component(parts.next()?)?;
    let patch = parse_numeric_component(parts.next()?)?;
    if parts.next().is_some() {
        return None;
    }

    let prerelease = match prerelease_text {
        None => Vec::new(),
        Some(text) => parse_prerelease(text)?,
    };
    Some(Version {
        major,
        minor,
        patch,
        prerelease,
    })
}

fn parse_numeric_component(text: &str) -> Option<u64> {
    if text.is_empty() || !text.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    if text.len() > 1 && text.starts_with('0') {
        return None;
    }
    text.parse::<u64>().ok()
}

fn valid_dot_identifiers(text: &str) -> bool {
    !text.is_empty()
        && text
            .split('.')
            .all(|id| !id.is_empty() && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-'))
}

fn parse_prerelease(text: &str) -> Option<Vec<PrereleaseId>> {
    if text.is_empty() {
        return None;
    }
    let mut identifiers = Vec::new();
    for id in text.split('.') {
        if id.is_empty() || !id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-') {
            return None;
        }
        if id.bytes().all(|b| b.is_ascii_digit()) {
            if id.len() > 1 && id.starts_with('0') {
                return None;
            }
            identifiers.push(PrereleaseId::Numeric(id.parse::<u64>().ok()?));
        } else {
            identifiers.push(PrereleaseId::Alpha(id.to_string()));
        }
    }
    Some(identifiers)
}

fn compare_versions(left: &Version, right: &Version) -> CmpOrdering {
    left.major
        .cmp(&right.major)
        .then_with(|| left.minor.cmp(&right.minor))
        .then_with(|| left.patch.cmp(&right.patch))
        .then_with(|| compare_prerelease(&left.prerelease, &right.prerelease))
}

fn compare_prerelease(left: &[PrereleaseId], right: &[PrereleaseId]) -> CmpOrdering {
    match (left.is_empty(), right.is_empty()) {
        (true, true) => CmpOrdering::Equal,
        // 正式版本优先于同核心的预发布版本。
        (true, false) => CmpOrdering::Greater,
        (false, true) => CmpOrdering::Less,
        (false, false) => {
            for (a, b) in left.iter().zip(right.iter()) {
                let ordering = match (a, b) {
                    (PrereleaseId::Numeric(x), PrereleaseId::Numeric(y)) => x.cmp(y),
                    // 数字标识符优先级低于字母数字标识符。
                    (PrereleaseId::Numeric(_), PrereleaseId::Alpha(_)) => CmpOrdering::Less,
                    (PrereleaseId::Alpha(_), PrereleaseId::Numeric(_)) => CmpOrdering::Greater,
                    (PrereleaseId::Alpha(x), PrereleaseId::Alpha(y)) => x.cmp(y),
                };
                if ordering != CmpOrdering::Equal {
                    return ordering;
                }
            }
            // 前缀相同时，标识符更少者优先级更低。
            left.len().cmp(&right.len())
        }
    }
}

// ---------------------------------------------------------------------------
// 请求构造与端点解析
// ---------------------------------------------------------------------------

/// 平台无关的已校验 GET 请求；不含任何秘密请求头。
struct PreparedRequest {
    https: bool,
    direct: bool,
    host: String,
    path: String,
    port: u16,
}

fn prepare_request(endpoint: &str) -> Option<PreparedRequest> {
    let url = endpoint.trim();
    if url.is_empty() || url.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return None;
    }
    let (https, rest) = if let Some(rest) = url.strip_prefix("https://") {
        (true, rest)
    } else if let Some(rest) = url.strip_prefix("http://") {
        (false, rest)
    } else {
        return None;
    };
    let (authority, tail) = match rest.find('/') {
        Some(index) => (&rest[..index], &rest[index..]),
        None => (rest, ""),
    };
    if authority.is_empty() || authority.contains('@') {
        return None;
    }
    let default_port = if https { 443 } else { 80 };

    let (host, port) = if let Some(bracketed) = authority.strip_prefix('[') {
        let close = bracketed.find(']')?;
        let host = &bracketed[..close];
        let after = &bracketed[close + 1..];
        let port = if after.is_empty() {
            default_port
        } else {
            after.strip_prefix(':')?.parse::<u16>().ok()?
        };
        (host, port)
    } else if let Some((host, port)) = authority.rsplit_once(':') {
        (host, port.parse::<u16>().ok()?)
    } else {
        (authority, default_port)
    };
    if host.is_empty() || port == 0 {
        return None;
    }
    Some(PreparedRequest {
        https,
        direct: is_direct_host(host),
        host: host.to_string(),
        port,
        path: if tail.is_empty() {
            "/".to_string()
        } else {
            tail.to_string()
        },
    })
}

/// 回环、局域网私有地址与链路本地地址直连，避免本机代理干扰本地 mock 或让局域网地址经过代理。
fn is_direct_host(host: &str) -> bool {
    let host = host
        .trim_matches(|c| c == '[' || c == ']')
        .to_ascii_lowercase();
    if host == "localhost" || host.ends_with(".localhost") {
        return true;
    }
    match host.parse::<std::net::IpAddr>() {
        Ok(std::net::IpAddr::V4(ip)) => {
            ip.is_loopback() || ip.is_private() || ip.is_link_local() || ip.is_unspecified()
        }
        Ok(std::net::IpAddr::V6(ip)) => {
            if ip.is_loopback() || ip.is_unspecified() {
                return true;
            }
            let first = ip.segments()[0];
            (first & 0xfe00) == 0xfc00 || (first & 0xffc0) == 0xfe80
        }
        Err(_) => false,
    }
}

fn push_chunk(body: &mut Vec<u8>, chunk: &[u8]) -> Result<(), ()> {
    if body.len().saturating_add(chunk.len()) > MAX_RESPONSE_BYTES {
        return Err(());
    }
    body.extend_from_slice(chunk);
    Ok(())
}

/// HTTP 429，或 GitHub 常见的 403 限流（`x-ratelimit-remaining: 0` / 带 `Retry-After`）。
fn is_rate_limited(status: u16, remaining: Option<&str>, retry_after: Option<&str>) -> bool {
    if status == 429 {
        return true;
    }
    if status != 403 {
        return false;
    }
    let remaining_zero = remaining.is_some_and(|value| value.trim() == "0");
    let has_retry_after = retry_after.is_some_and(|value| !value.trim().is_empty());
    remaining_zero || has_retry_after
}

// ---------------------------------------------------------------------------
// 传输：Windows WinHTTP；非 Windows ureq + rustls（正常证书校验）
// ---------------------------------------------------------------------------

#[cfg(windows)]
fn to_wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(std::iter::once(0)).collect()
}

#[cfg(windows)]
/// RAII 包装 WinHTTP 句柄，Drop 时 WinHttpCloseHandle。
struct WinHttpHandle(*mut c_void);

#[cfg(windows)]
impl Drop for WinHttpHandle {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe {
                windows_sys::Win32::Networking::WinHttp::WinHttpCloseHandle(self.0);
            }
        }
    }
}

#[cfg(windows)]
fn clamp_timeout_ms(timeout: Duration) -> i32 {
    let ms = timeout.as_millis();
    if ms == 0 {
        1
    } else if ms > i32::MAX as u128 {
        i32::MAX
    } else {
        ms as i32
    }
}

#[cfg(windows)]
fn classify_winhttp_error(code: u32) -> TransportOutcome {
    use windows_sys::Win32::Networking::WinHttp::{
        ERROR_WINHTTP_OPERATION_CANCELLED, ERROR_WINHTTP_TIMEOUT,
    };
    if code == ERROR_WINHTTP_TIMEOUT {
        TransportOutcome::Timeout
    } else if code == ERROR_WINHTTP_OPERATION_CANCELLED {
        TransportOutcome::Cancelled
    } else {
        TransportOutcome::Network
    }
}

/// 读取一个响应头的值（最多 512 字节 UTF-16）；不存在或过长返回 None。
#[cfg(windows)]
fn query_response_header(request: *mut c_void, name: &str) -> Option<String> {
    use windows_sys::Win32::Networking::WinHttp::{WINHTTP_QUERY_CUSTOM, WinHttpQueryHeaders};
    let name_wide = to_wide(name);
    let mut buffer = vec![0u16; 256];
    let mut buffer_bytes = (buffer.len() * std::mem::size_of::<u16>()) as u32;
    let ok = unsafe {
        WinHttpQueryHeaders(
            request,
            WINHTTP_QUERY_CUSTOM,
            name_wide.as_ptr(),
            buffer.as_mut_ptr().cast(),
            &mut buffer_bytes,
            ptr::null_mut(),
        )
    };
    if ok == 0 {
        return None;
    }
    let end = buffer
        .iter()
        .position(|&unit| unit == 0)
        .unwrap_or(buffer.len());
    String::from_utf16(&buffer[..end]).ok()
}

#[cfg(windows)]
fn run_transport_winhttp(
    prepared: PreparedRequest,
    timeout: Duration,
    cancel: &AtomicBool,
) -> TransportOutcome {
    use windows_sys::Win32::Networking::WinHttp::{
        WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, WINHTTP_ACCESS_TYPE_DEFAULT_PROXY,
        WINHTTP_ACCESS_TYPE_NO_PROXY, WINHTTP_FLAG_SECURE, WINHTTP_OPTION_CONNECT_RETRIES,
        WINHTTP_OPTION_REDIRECT_POLICY, WINHTTP_OPTION_REDIRECT_POLICY_NEVER,
        WINHTTP_QUERY_FLAG_NUMBER, WINHTTP_QUERY_STATUS_CODE, WinHttpConnect, WinHttpOpen,
        WinHttpOpenRequest, WinHttpQueryDataAvailable, WinHttpQueryHeaders, WinHttpReadData,
        WinHttpReceiveResponse, WinHttpSendRequest, WinHttpSetOption, WinHttpSetTimeouts,
    };

    if cancel.load(Ordering::SeqCst) {
        return TransportOutcome::Cancelled;
    }
    let started = Instant::now();

    unsafe {
        let agent_wide = to_wide(USER_AGENT);
        let access = if prepared.direct {
            WINHTTP_ACCESS_TYPE_NO_PROXY
        } else {
            WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY
        };
        let mut session = WinHttpOpen(agent_wide.as_ptr(), access, ptr::null(), ptr::null(), 0);
        if session.is_null() && !prepared.direct {
            // WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY 需要 Windows 8.1+；失败时退回系统默认代理配置。
            session = WinHttpOpen(
                agent_wide.as_ptr(),
                WINHTTP_ACCESS_TYPE_DEFAULT_PROXY,
                ptr::null(),
                ptr::null(),
                0,
            );
        }
        if session.is_null() {
            return classify_winhttp_error(windows_sys::Win32::Foundation::GetLastError());
        }
        let session = WinHttpHandle(session);

        let t = clamp_timeout_ms(timeout);
        WinHttpSetTimeouts(session.0, t, t, t, t);

        let retries: u32 = 1;
        WinHttpSetOption(
            session.0,
            WINHTTP_OPTION_CONNECT_RETRIES,
            (&retries as *const u32).cast(),
            4,
        );

        let host_wide = to_wide(&prepared.host);
        let connect = WinHttpConnect(session.0, host_wide.as_ptr(), prepared.port, 0);
        if connect.is_null() {
            return classify_winhttp_error(windows_sys::Win32::Foundation::GetLastError());
        }
        let connect = WinHttpHandle(connect);

        let flags = if prepared.https {
            WINHTTP_FLAG_SECURE
        } else {
            0
        };
        let method_wide = to_wide("GET");
        let path_wide = to_wide(&prepared.path);
        let request = WinHttpOpenRequest(
            connect.0,
            method_wide.as_ptr(),
            path_wide.as_ptr(),
            ptr::null(),
            ptr::null(),
            ptr::null(),
            flags,
        );
        if request.is_null() {
            return classify_winhttp_error(windows_sys::Win32::Foundation::GetLastError());
        }
        let request = WinHttpHandle(request);

        // 不跟随重定向：避免被 3xx 带到其他地址；3xx 状态按普通非 200 响应返回。
        let redirect_policy: u32 = WINHTTP_OPTION_REDIRECT_POLICY_NEVER;
        WinHttpSetOption(
            request.0,
            WINHTTP_OPTION_REDIRECT_POLICY,
            (&redirect_policy as *const u32).cast(),
            4,
        );

        // 只发送静态公开请求头；User-Agent 由 WinHttpOpen 的 agent 提供，不含任何凭据。
        let mut header_text = String::new();
        header_text.push_str("Accept: ");
        header_text.push_str(GITHUB_ACCEPT);
        header_text.push_str("\r\nX-GitHub-Api-Version: ");
        header_text.push_str(GITHUB_API_VERSION);
        header_text.push_str("\r\n");
        let headers_wide = to_wide(&header_text);

        let sent = WinHttpSendRequest(
            request.0,
            headers_wide.as_ptr(),
            headers_wide.len().saturating_sub(1) as u32,
            ptr::null(),
            0,
            0,
            0,
        );
        if sent == 0 {
            return classify_winhttp_error(windows_sys::Win32::Foundation::GetLastError());
        }
        if cancel.load(Ordering::SeqCst) {
            return TransportOutcome::Cancelled;
        }

        if WinHttpReceiveResponse(request.0, ptr::null_mut()) == 0 {
            return classify_winhttp_error(windows_sys::Win32::Foundation::GetLastError());
        }

        let mut status: u32 = 0;
        let mut status_len = std::mem::size_of::<u32>() as u32;
        let queried = WinHttpQueryHeaders(
            request.0,
            WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
            ptr::null(),
            (&mut status as *mut u32).cast(),
            &mut status_len,
            ptr::null_mut(),
        );
        if queried == 0 {
            return classify_winhttp_error(windows_sys::Win32::Foundation::GetLastError());
        }
        if status > u16::MAX as u32 {
            return TransportOutcome::Network;
        }
        let status = status as u16;

        let rate_limited = if status == 403 {
            let remaining = query_response_header(request.0, "x-ratelimit-remaining");
            let retry_after = query_response_header(request.0, "retry-after");
            is_rate_limited(status, remaining.as_deref(), retry_after.as_deref())
        } else {
            status == 429
        };

        // 非 200 的响应不需要正文：直接按状态码分类，不去读可能巨大的错误页。
        if status != 200 {
            return TransportOutcome::Response {
                status,
                body: Vec::new(),
                rate_limited,
            };
        }

        let mut body: Vec<u8> = Vec::new();
        loop {
            if cancel.load(Ordering::SeqCst) {
                return TransportOutcome::Cancelled;
            }
            if started.elapsed() >= timeout {
                return TransportOutcome::Timeout;
            }
            let mut available: u32 = 0;
            if WinHttpQueryDataAvailable(request.0, &mut available) == 0 {
                return classify_winhttp_error(windows_sys::Win32::Foundation::GetLastError());
            }
            if available == 0 {
                break;
            }
            // 即便服务端宣称可用数据量巨大，也按 64 KiB 分片读取并在超限时停止。
            let want = (available as usize).min(READ_CHUNK);
            let mut chunk = vec![0u8; want];
            let mut got: u32 = 0;
            if WinHttpReadData(request.0, chunk.as_mut_ptr().cast(), want as u32, &mut got) == 0 {
                return classify_winhttp_error(windows_sys::Win32::Foundation::GetLastError());
            }
            if got == 0 {
                break;
            }
            if push_chunk(&mut body, &chunk[..got as usize]).is_err() {
                return TransportOutcome::TooLarge;
            }
        }
        TransportOutcome::Response {
            status,
            body,
            rate_limited: false,
        }
    }
}

/// 把底层 I/O 错误归类为超时或一般网络错误（不携带任何服务端/请求内容）。
fn classify_io_error(err: &std::io::Error) -> TransportOutcome {
    if matches!(
        err.kind(),
        std::io::ErrorKind::TimedOut | std::io::ErrorKind::WouldBlock
    ) {
        return TransportOutcome::Timeout;
    }
    let text = err.to_string().to_ascii_lowercase();
    if text.contains("timed out") || text.contains("timeout") {
        return TransportOutcome::Timeout;
    }
    TransportOutcome::Network
}

fn classify_transport_error(err: &ureq::Transport) -> TransportOutcome {
    use crate::proxy::ProxyTestStatus;
    match proxy::classify_transport(err) {
        ProxyTestStatus::AuthFailed => TransportOutcome::ProxyAuth,
        ProxyTestStatus::Timeout => TransportOutcome::Timeout,
        ProxyTestStatus::Cancelled => TransportOutcome::Cancelled,
        _ => TransportOutcome::Network,
    }
}

/// ureq + rustls transport used on Unix and for explicit proxies on Windows. Legacy routes
/// keep the loopback/private environment-proxy bypass; explicit routes pinned by the caller
/// send every destination (including localhost test endpoints) through the configured proxy.
fn run_transport_ureq(
    prepared: PreparedRequest,
    timeout: Duration,
    cancel: &AtomicBool,
    route: Option<&ProxyRoute>,
) -> TransportOutcome {
    if cancel.load(Ordering::SeqCst) {
        return TransportOutcome::Cancelled;
    }
    let started = Instant::now();

    // 不跟随重定向；只带静态公开请求头，不携带任何 API 凭据。
    let agent = match proxy::configure_agent(
        ureq::AgentBuilder::new(),
        route,
        !prepared.direct,
        USER_AGENT,
        timeout,
    ) {
        Ok(builder) => builder.build(),
        Err(()) => return TransportOutcome::Network,
    };

    let host = if prepared.host.contains(':') && !prepared.host.starts_with('[') {
        format!("[{}]", prepared.host)
    } else {
        prepared.host.clone()
    };
    let url = format!(
        "{}://{}:{}{}",
        if prepared.https { "https" } else { "http" },
        host,
        prepared.port,
        prepared.path
    );

    let mut request = agent
        .get(&url)
        .set("Accept", GITHUB_ACCEPT)
        .set("X-GitHub-Api-Version", GITHUB_API_VERSION);
    if let Some(auth) = proxy::plain_http_proxy_authorization(route, prepared.https) {
        request = request.set("Proxy-Authorization", &auth);
    }
    let response = request.call();

    let response = match response {
        Ok(response) => response,
        Err(ureq::Error::Status(status, response)) => {
            if status == 407 {
                return TransportOutcome::ProxyAuth;
            }
            // 非 200 不读取正文，与 Windows 路径一致。
            let rate_limited = if status == 403 || status == 429 {
                is_rate_limited(
                    status,
                    response.header("x-ratelimit-remaining"),
                    response.header("retry-after"),
                )
            } else {
                false
            };
            return TransportOutcome::Response {
                status,
                body: Vec::new(),
                rate_limited,
            };
        }
        Err(ureq::Error::Transport(transport)) => {
            return classify_transport_error(&transport);
        }
    };

    let status = response.status();
    if status == 407 {
        return TransportOutcome::ProxyAuth;
    }
    if status != 200 {
        let rate_limited = if status == 403 || status == 429 {
            is_rate_limited(
                status,
                response.header("x-ratelimit-remaining"),
                response.header("retry-after"),
            )
        } else {
            false
        };
        return TransportOutcome::Response {
            status,
            body: Vec::new(),
            rate_limited,
        };
    }

    let mut body: Vec<u8> = Vec::new();
    let mut reader = response.into_reader().take((MAX_RESPONSE_BYTES + 1) as u64);
    let mut chunk = [0u8; READ_CHUNK];
    loop {
        if cancel.load(Ordering::SeqCst) {
            return TransportOutcome::Cancelled;
        }
        if started.elapsed() >= timeout {
            return TransportOutcome::Timeout;
        }
        match reader.read(&mut chunk) {
            Ok(0) => break,
            Ok(got) => {
                if push_chunk(&mut body, &chunk[..got]).is_err() {
                    return TransportOutcome::TooLarge;
                }
            }
            Err(err) => return classify_io_error(&err),
        }
    }
    TransportOutcome::Response {
        status,
        body,
        rate_limited: false,
    }
}

fn run_transport(
    prepared: PreparedRequest,
    timeout: Duration,
    cancel: &AtomicBool,
    route: Option<&ProxyRoute>,
) -> TransportOutcome {
    #[cfg(windows)]
    {
        // Preserve WinHTTP for legacy/system and user-selected direct mode. Explicit proxies
        // use the shared ureq + rustls stack because WinHTTP has no SOCKS5 client.
        if !matches!(route, Some(ProxyRoute::Explicit(_))) {
            let mut prepared = prepared;
            if matches!(route, Some(ProxyRoute::Direct)) {
                prepared.direct = true;
            }
            return run_transport_winhttp(prepared, timeout, cancel);
        }
    }
    run_transport_ureq(prepared, timeout, cancel, route)
}

// ---------------------------------------------------------------------------
// 测试：只用本地回环 TcpListener 的假 HTTP 服务，不访问外网、不读写真实配置。
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};
    use std::net::{TcpListener, TcpStream};
    use std::sync::mpsc::{self, Receiver};
    use std::thread;

    const TEST_PATH: &str = "/repos/tiny-andr/claude-switch/releases/latest";
    const VALID_RELEASE_URL: &str =
        "https://github.com/tiny-andr/claude-switch/releases/tag/v9.9.9";

    #[derive(Clone)]
    struct Captured {
        method: String,
        path: String,
        headers: Vec<(String, String)>,
        body: Vec<u8>,
    }

    impl Captured {
        fn header(&self, name: &str) -> Option<&str> {
            self.headers
                .iter()
                .find(|(key, _)| key == name)
                .map(|(_, value)| value.as_str())
        }

        fn header_count(&self, name: &str) -> usize {
            self.headers.iter().filter(|(key, _)| key == name).count()
        }
    }

    fn find_sub(haystack: &[u8], needle: &[u8]) -> Option<usize> {
        haystack.windows(needle.len()).position(|w| w == needle)
    }

    /// 读完整 HTTP 请求（头部 + Content-Length 正文）再返回，供测试断言。
    fn read_request(stream: &mut TcpStream) -> Option<Captured> {
        stream.set_read_timeout(Some(Duration::from_secs(5))).ok()?;
        let mut buf = Vec::new();
        let mut tmp = [0u8; 4096];
        let header_end = loop {
            if let Some(pos) = find_sub(&buf, b"\r\n\r\n") {
                break pos;
            }
            match stream.read(&mut tmp) {
                Ok(0) => return None,
                Ok(n) => {
                    buf.extend_from_slice(&tmp[..n]);
                    if buf.len() > 64 * 1024 {
                        return None;
                    }
                }
                Err(_) => return None,
            }
        };
        let head = String::from_utf8_lossy(&buf[..header_end]).to_string();
        let mut lines = head.split("\r\n");
        let mut request_line = lines.next()?.split_whitespace();
        let method = request_line.next()?.to_string();
        let path = request_line.next()?.to_string();
        let mut headers = Vec::new();
        let mut content_length = 0usize;
        for line in lines {
            if let Some((name, value)) = line.split_once(':') {
                let name = name.trim().to_ascii_lowercase();
                let value = value.trim().to_string();
                if name == "content-length" {
                    content_length = value.parse().unwrap_or(0);
                }
                headers.push((name, value));
            }
        }
        let mut body = buf[header_end + 4..].to_vec();
        while body.len() < content_length {
            let n = stream.read(&mut tmp).ok()?;
            if n == 0 {
                break;
            }
            body.extend_from_slice(&tmp[..n]);
        }
        body.truncate(content_length);
        Some(Captured {
            method,
            path,
            headers,
            body,
        })
    }

    fn response_with_headers(status: u16, extra_headers: &[(&str, &str)], body: &[u8]) -> Vec<u8> {
        let reason = match status {
            200 => "OK",
            301 => "Moved Permanently",
            302 => "Found",
            403 => "Forbidden",
            404 => "Not Found",
            429 => "Too Many Requests",
            500 => "Internal Server Error",
            503 => "Service Unavailable",
            _ => "Status",
        };
        let mut out = format!(
            "HTTP/1.1 {status} {reason}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n",
            body.len()
        )
        .into_bytes();
        for (name, value) in extra_headers {
            out.extend_from_slice(format!("{name}: {value}\r\n").as_bytes());
        }
        out.extend_from_slice(b"\r\n");
        out.extend_from_slice(body);
        out
    }

    fn response_bytes(status: u16, body: &[u8]) -> Vec<u8> {
        response_with_headers(status, &[], body)
    }

    /// 起一个只接受一次连接的本地 mock：读完整请求 → 回调决定响应字节。
    /// 回调返回 None 表示不回响应（用于超时/取消）。
    fn start_server<F>(handler: F) -> (String, Receiver<Captured>, thread::JoinHandle<()>)
    where
        F: FnOnce(&Captured) -> Option<Vec<u8>> + Send + 'static,
    {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind 127.0.0.1:0");
        let addr = listener.local_addr().unwrap();
        let (tx, rx) = mpsc::channel();
        let handle = thread::spawn(move || {
            if let Ok((mut stream, _)) = listener.accept() {
                let captured = match read_request(&mut stream) {
                    Some(captured) => captured,
                    None => return,
                };
                let _ = tx.send(captured.clone());
                if let Some(response) = handler(&captured) {
                    let _ = stream.write_all(&response);
                    let _ = stream.flush();
                }
            }
        });
        (format!("http://127.0.0.1:{}", addr.port()), rx, handle)
    }

    fn call_response(
        status: u16,
        headers: &[(&str, &str)],
        body: &[u8],
    ) -> (UpdateCheckResult, Captured) {
        let response = response_with_headers(status, headers, body);
        let (base, rx, handle) = start_server(move |_| Some(response));
        let endpoint = format!("{base}{TEST_PATH}");
        let result = check_latest_at(&endpoint, &AtomicBool::new(false), Duration::from_secs(5));
        let captured = rx
            .recv_timeout(Duration::from_secs(2))
            .expect("captured request");
        handle.join().unwrap();
        assert_eq!(captured.method, "GET");
        assert_eq!(captured.path, TEST_PATH);
        (result, captured)
    }

    fn call_once(status: u16, body: &[u8]) -> (UpdateCheckResult, Captured) {
        call_response(status, &[], body)
    }

    fn release_json(tag: &str, url: &str) -> Vec<u8> {
        serde_json::json!({
            "tag_name": tag,
            "html_url": url,
            "prerelease": false,
            "draft": false,
            "name": "ignored display name",
            "body": "ignored release notes",
        })
        .to_string()
        .into_bytes()
    }

    fn current_parts() -> Version {
        parse_version(env!("CARGO_PKG_VERSION")).expect("valid cargo package version")
    }

    fn newer_tag() -> String {
        let current = current_parts();
        format!("v{}.{}.{}", current.major + 1, current.minor, current.patch)
    }

    fn newer_version() -> String {
        let current = current_parts();
        format!("{}.{}.{}", current.major + 1, current.minor, current.patch)
    }

    fn older_tag() -> String {
        let current = current_parts();
        if current.major > 0 {
            "v0.0.1".to_string()
        } else if current.minor > 0 || current.patch > 0 {
            "v0.0.0".to_string()
        } else {
            // 当前版本为 0.0.0 时，预发布版本严格更旧。
            "v0.0.0-0".to_string()
        }
    }

    fn assert_no_extra_fields(result: &UpdateCheckResult) {
        assert!(result.latest_version.is_none());
        assert!(result.release_url.is_none());
        assert!(!result.is_prerelease);
        assert!(!result.is_update_available());
    }

    #[test]
    fn newer_release_with_v_prefix_returns_update_available_and_sends_only_public_headers() {
        let tag = newer_tag();
        let expected_latest = newer_version();
        let (result, captured) = call_once(200, &release_json(&tag, VALID_RELEASE_URL));

        assert_eq!(
            result.status,
            UpdateStatus::UpdateAvailable {
                latest: expected_latest.clone(),
                url: VALID_RELEASE_URL.to_string(),
            }
        );
        assert!(result.is_update_available());
        assert_eq!(result.current_version, env!("CARGO_PKG_VERSION"));
        assert_eq!(
            result.latest_version.as_deref(),
            Some(expected_latest.as_str())
        );
        assert_eq!(result.release_url.as_deref(), Some(VALID_RELEASE_URL));
        assert!(!result.is_prerelease);
        assert_eq!(result.http_status, Some(200));

        assert_eq!(captured.method, "GET");
        assert_eq!(captured.path, TEST_PATH);
        assert_eq!(captured.header("user-agent"), Some(USER_AGENT));
        assert!(
            captured
                .header("user-agent")
                .is_some_and(|value| value.starts_with("ClaudeSwitch/"))
        );
        assert_eq!(
            captured.header("accept"),
            Some("application/vnd.github+json")
        );
        assert_eq!(captured.header("x-github-api-version"), Some("2022-11-28"));
        for forbidden in [
            "authorization",
            "proxy-authorization",
            "cookie",
            "x-api-key",
            "x-github-token",
            "anthropic-auth-token",
        ] {
            assert_eq!(captured.header_count(forbidden), 0, "不得发送 {forbidden}");
        }
        assert!(captured.body.is_empty(), "GET 不应携带请求体");
    }

    #[test]
    fn release_without_v_prefix_is_recognized_as_newer() {
        let expected_latest = newer_version();
        let (result, _) = call_once(200, &release_json(&expected_latest, VALID_RELEASE_URL));
        assert_eq!(
            result.status,
            UpdateStatus::UpdateAvailable {
                latest: expected_latest.clone(),
                url: VALID_RELEASE_URL.to_string(),
            }
        );
        assert_eq!(
            result.latest_version.as_deref(),
            Some(expected_latest.as_str())
        );
        assert_eq!(result.release_url.as_deref(), Some(VALID_RELEASE_URL));
    }

    #[test]
    fn same_version_is_up_to_date() {
        let same_tag = format!("v{}", env!("CARGO_PKG_VERSION"));
        let (result, _) = call_once(200, &release_json(&same_tag, VALID_RELEASE_URL));
        assert_eq!(result.status, UpdateStatus::UpToDate);
        assert!(!result.is_update_available());
        assert_eq!(
            result.latest_version.as_deref(),
            Some(env!("CARGO_PKG_VERSION"))
        );
        assert_eq!(result.release_url.as_deref(), Some(VALID_RELEASE_URL));
        assert_eq!(result.http_status, Some(200));
        assert!(!result.is_prerelease);
    }

    #[test]
    fn older_version_is_up_to_date_and_keeps_latest_release_data() {
        let tag = older_tag();
        let expected_latest = tag.trim_start_matches('v').to_string();
        let (result, _) = call_once(200, &release_json(&tag, VALID_RELEASE_URL));
        assert_eq!(result.status, UpdateStatus::UpToDate);
        assert_eq!(result.current_version, env!("CARGO_PKG_VERSION"));
        assert_eq!(
            result.latest_version.as_deref(),
            Some(expected_latest.as_str())
        );
        assert_eq!(result.release_url.as_deref(), Some(VALID_RELEASE_URL));
        assert_eq!(result.http_status, Some(200));
    }

    #[test]
    fn malformed_or_unexpected_200_body_is_invalid_response() {
        let (result, _) = call_once(200, b"not json at all");
        assert_eq!(result.status, UpdateStatus::InvalidResponse);
        assert_eq!(result.http_status, Some(200));
        assert_eq!(result.current_version, env!("CARGO_PKG_VERSION"));
        assert_no_extra_fields(&result);

        let cases: Vec<Vec<u8>> = vec![
            Vec::new(),
            b"[]".to_vec(),
            b"null".to_vec(),
            b"\"text\"".to_vec(),
            b"{}".to_vec(),
            br#"{"tag_name":"v9.9.9"}"#.to_vec(),
            br#"{"html_url":"https://github.com/tiny-andr/claude-switch/releases/tag/v9.9.9"}"#.to_vec(),
            br#"{"tag_name":123,"html_url":"https://github.com/tiny-andr/claude-switch/releases/tag/v9.9.9"}"#.to_vec(),
            br#"{"tag_name":"v9.9.9","html_url":123}"#.to_vec(),
            br#"{"tag_name":"","html_url":"https://github.com/tiny-andr/claude-switch/releases/tag/v9.9.9"}"#.to_vec(),
            br#"{"tag_name":"latest","html_url":"https://github.com/tiny-andr/claude-switch/releases/tag/v9.9.9"}"#.to_vec(),
            br#"{"tag_name":"v9.9","html_url":"https://github.com/tiny-andr/claude-switch/releases/tag/v9.9"}"#.to_vec(),
            br#"{"tag_name":"v9.9.9","html_url":"javascript:alert(1)"}"#.to_vec(),
            br#"{"tag_name":"v9.9.9","html_url":"http://github.com/tiny-andr/claude-switch/releases/tag/v9.9.9"}"#.to_vec(),
            br#"{"tag_name":"v9.9.9","html_url":"https://evil.example/tiny-andr/claude-switch/releases/tag/v9.9.9"}"#.to_vec(),
            br#"{"tag_name":"v9.9.9","html_url":"https://github.com/other/repo/releases/tag/v9.9.9"}"#.to_vec(),
            br#"{"tag_name":"v9.9.9","html_url":"https://github.com/tiny-andr/claude-switch/releases/"}"#.to_vec(),
            br#"{"tag_name":"v9.9.9","html_url":"https://github.com/tiny-andr/claude-switch/releases/tag/v9.9.9","prerelease":"yes"}"#.to_vec(),
            br#"{"tag_name":"v9.9.9","html_url":"https://github.com/tiny-andr/claude-switch/releases/tag/v9.9.9","draft":1}"#.to_vec(),
            br#"{"tag_name":"v9.9.9","html_url":"https://github.com/tiny-andr/claude-switch/releases/tag/v9.9.9""#.to_vec(),
        ];
        for body in cases {
            let evaluated = evaluate_release("1.0.0", &body);
            assert!(
                evaluated.is_err(),
                "body should be rejected: {}",
                String::from_utf8_lossy(&body)
            );
        }
    }

    #[test]
    fn optional_prerelease_and_draft_fields_are_parsed() {
        // 缺少 prerelease / draft 字段时按 false 处理。
        let minimal = br#"{"tag_name":"v2.0.0","html_url":"https://github.com/tiny-andr/claude-switch/releases/tag/v2.0.0"}"#;
        let evaluation = evaluate_release("1.0.0", minimal).unwrap();
        assert_eq!(
            evaluation.status,
            UpdateStatus::UpdateAvailable {
                latest: "2.0.0".to_string(),
                url: "https://github.com/tiny-andr/claude-switch/releases/tag/v2.0.0".to_string(),
            }
        );
        assert!(!evaluation.is_prerelease);

        let prerelease_body = serde_json::json!({
            "tag_name": "v1.2.0-beta.3",
            "html_url": VALID_RELEASE_URL,
            "prerelease": true,
            "draft": false,
        })
        .to_string();
        // 当前是更旧的预发布：提示更新，并带 is_prerelease 标记。
        let evaluation = evaluate_release("1.2.0-beta.2", prerelease_body.as_bytes()).unwrap();
        assert_eq!(
            evaluation.status,
            UpdateStatus::UpdateAvailable {
                latest: "1.2.0-beta.3".to_string(),
                url: VALID_RELEASE_URL.to_string(),
            }
        );
        assert!(evaluation.is_prerelease);

        // 当前已是同核心正式版：预发布不算更新。
        let evaluation = evaluate_release("1.2.0", prerelease_body.as_bytes()).unwrap();
        assert_eq!(evaluation.status, UpdateStatus::UpToDate);
        assert_eq!(evaluation.latest_version.as_deref(), Some("1.2.0-beta.3"));
        assert!(evaluation.is_prerelease);

        // 当前是预发布、远端是正式版：提示更新。
        let stable_body = release_json("v1.2.0", VALID_RELEASE_URL);
        let evaluation = evaluate_release("1.2.0-beta.3", &stable_body).unwrap();
        assert_eq!(
            evaluation.status,
            UpdateStatus::UpdateAvailable {
                latest: "1.2.0".to_string(),
                url: VALID_RELEASE_URL.to_string(),
            }
        );
        assert!(!evaluation.is_prerelease);

        // draft 不提示更新，视为没有已发布 Release。
        let draft_body = serde_json::json!({
            "tag_name": "v3.0.0",
            "html_url": VALID_RELEASE_URL,
            "prerelease": false,
            "draft": true,
        })
        .to_string();
        let evaluation = evaluate_release("1.0.0", draft_body.as_bytes()).unwrap();
        assert_eq!(evaluation.status, UpdateStatus::NoReleases);
        assert!(evaluation.latest_version.is_none());
        assert!(evaluation.release_url.is_none());
        assert!(!evaluation.is_prerelease);
    }

    #[test]
    fn semver_comparison_follows_numeric_and_prerelease_precedence() {
        let compare = |left: &str, right: &str| {
            compare_versions(
                &parse_version(left).unwrap_or_else(|| panic!("invalid left {left}")),
                &parse_version(right).unwrap_or_else(|| panic!("invalid right {right}")),
            )
        };
        use CmpOrdering::{Equal, Greater, Less};
        let cases = [
            ("1.10.0", "1.9.9", Greater),
            ("2.0.0", "1.99.99", Greater),
            ("1.0.1", "1.0.0", Greater),
            ("v1.2.3", "1.2.3", Equal),
            ("V1.2.3", "1.2.3", Equal),
            ("1.2.3+build.5", "1.2.3+build.9", Equal),
            ("1.2.3-rc.1", "1.2.3", Less),
            ("1.2.3-alpha", "1.2.3-alpha.1", Less),
            ("1.2.3-alpha.1", "1.2.3-alpha.beta", Less),
            ("1.2.3-alpha.beta", "1.2.3-beta", Less),
            ("1.2.3-beta", "1.2.3-beta.2", Less),
            ("1.2.3-beta.2", "1.2.3-beta.11", Less),
            ("1.2.3-beta.11", "1.2.3-rc.1", Less),
            ("1.2.3-1", "1.2.3-alpha", Less),
            ("1.2.3-alpha", "1.2.3-1", Greater),
            ("1.2.3-alpha.1", "1.2.3-alpha.1", Equal),
            ("1.2.3-alpha-1", "1.2.3-alpha.1", Greater),
        ];
        for (left, right, expected) in cases {
            assert_eq!(compare(left, right), expected, "{left} vs {right}");
            assert_eq!(
                compare(right, left),
                expected.reverse(),
                "{right} vs {left}"
            );
        }

        for invalid in [
            "",
            "v",
            "V",
            "1",
            "1.2",
            "1.2.3.4",
            "1.2.x",
            "01.2.3",
            "1.02.3",
            "1.2.03",
            "1.2.3-",
            "1.2.3-01",
            "1.2.3-alpha..1",
            "1.2.3-alpha.",
            "1.2.3+",
            "1.2.3+build..1",
            "1.2.3 beta",
            " 1.2.3",
            "1.2.3 ",
            "1.2.3\n",
            "v1.2.3_4",
            "1.2.3-α",
            "18446744073709551616.0.0",
        ] {
            assert!(
                parse_version(invalid).is_none(),
                "{invalid:?} should be invalid"
            );
        }
        // 规范化会去掉 v 前缀与 build 元数据。
        assert_eq!(
            parse_version("v1.2.3-beta.2+build.7").unwrap().to_string(),
            "1.2.3-beta.2"
        );
    }

    #[test]
    fn http_errors_rate_limits_and_missing_releases_are_classified() {
        let (result, _) = call_response(500, &[], b"{\"message\":\"server secret text\"}");
        assert_eq!(result.status, UpdateStatus::Http(500));
        assert_eq!(result.http_status, Some(500));
        assert_eq!(result.current_version, env!("CARGO_PKG_VERSION"));
        assert_no_extra_fields(&result);

        let (result, _) = call_response(503, &[], b"upstream body that must not be surfaced");
        assert_eq!(result.status, UpdateStatus::Http(503));
        assert_eq!(result.http_status, Some(503));
        assert_no_extra_fields(&result);

        let (result, _) = call_response(404, &[], b"{\"message\":\"Not Found\"}");
        assert_eq!(result.status, UpdateStatus::NoReleases);
        assert_eq!(result.http_status, Some(404));
        assert_no_extra_fields(&result);

        // 429 一律限流。
        let (result, _) = call_response(
            429,
            &[("Retry-After", "60")],
            b"{\"message\":\"slow down\"}",
        );
        assert_eq!(result.status, UpdateStatus::RateLimited);
        assert_eq!(result.http_status, Some(429));
        assert_no_extra_fields(&result);

        // 403 且剩余配额为 0：GitHub 的常见限流形状。
        let (result, _) = call_response(
            403,
            &[("X-RateLimit-Remaining", "0")],
            b"{\"message\":\"API rate limit exceeded\"}",
        );
        assert_eq!(result.status, UpdateStatus::RateLimited);
        assert_eq!(result.http_status, Some(403));
        assert_no_extra_fields(&result);

        // 403 且带 Retry-After（次级限流）。
        let (result, _) = call_response(
            403,
            &[("Retry-After", "30")],
            b"{\"message\":\"secondary rate limit\"}",
        );
        assert_eq!(result.status, UpdateStatus::RateLimited);
        assert_eq!(result.http_status, Some(403));

        // 403 但没有限流指示：按普通 HTTP 错误处理。
        let (result, _) = call_response(
            403,
            &[("X-RateLimit-Remaining", "42")],
            b"{\"message\":\"forbidden\"}",
        );
        assert_eq!(result.status, UpdateStatus::Http(403));
        assert_eq!(result.http_status, Some(403));
        assert_no_extra_fields(&result);
    }

    #[test]
    fn redirect_response_is_not_followed() {
        let target_listener = TcpListener::bind("127.0.0.1:0").unwrap();
        target_listener.set_nonblocking(true).unwrap();
        let target = format!(
            "http://127.0.0.1:{}/second-hop",
            target_listener.local_addr().unwrap().port()
        );
        let response = response_with_headers(302, &[("Location", target.as_str())], b"");
        let (base, rx, handle) = start_server(move |_| Some(response));
        let endpoint = format!("{base}{TEST_PATH}");
        let result = check_latest_at(&endpoint, &AtomicBool::new(false), Duration::from_secs(5));
        let captured = rx
            .recv_timeout(Duration::from_secs(2))
            .expect("first request");
        handle.join().unwrap();

        assert_eq!(captured.path, TEST_PATH);
        assert_eq!(result.status, UpdateStatus::Http(302));
        assert_eq!(result.http_status, Some(302));
        assert_no_extra_fields(&result);

        // 给潜在的跟随请求留出时间；第二个监听端口不应收到任何连接。
        thread::sleep(Duration::from_millis(120));
        match target_listener.accept() {
            Err(err) if err.kind() == std::io::ErrorKind::WouldBlock => {}
            other => panic!("redirect must not be followed, got {other:?}"),
        }
    }

    #[test]
    fn oversized_response_returns_too_large_without_reading_unbounded() {
        let mut big = Vec::with_capacity(MAX_RESPONSE_BYTES + 1024);
        big.extend_from_slice(br#"{"tag_name":"v9.9.9","html_url":"https://github.com/tiny-andr/claude-switch/releases/tag/v9.9.9","padding":""#);
        big.resize(MAX_RESPONSE_BYTES + 1024, b'a');
        big.extend_from_slice(br#""}"#);
        assert!(big.len() > MAX_RESPONSE_BYTES);

        let response = response_bytes(200, &big);
        let (base, _rx, handle) = start_server(move |_| Some(response));
        let endpoint = format!("{base}{TEST_PATH}");
        let result = check_latest_at(&endpoint, &AtomicBool::new(false), Duration::from_secs(10));
        assert_eq!(result.status, UpdateStatus::TooLarge);
        assert_eq!(result.http_status, Some(200));
        assert_no_extra_fields(&result);
        let _ = handle.join();
    }

    #[test]
    fn slow_response_times_out_within_short_timeout() {
        let body = release_json(&newer_tag(), VALID_RELEASE_URL);
        let (base, _rx, handle) = start_server(move |_| {
            thread::sleep(Duration::from_millis(600));
            Some(response_bytes(200, &body))
        });
        let endpoint = format!("{base}{TEST_PATH}");
        let before = Instant::now();
        let result = check_latest_at(
            &endpoint,
            &AtomicBool::new(false),
            Duration::from_millis(200),
        );
        let wall = before.elapsed();
        assert_eq!(result.status, UpdateStatus::Timeout);
        assert_eq!(result.http_status, None);
        assert_eq!(result.current_version, env!("CARGO_PKG_VERSION"));
        assert_no_extra_fields(&result);
        assert!(wall < Duration::from_millis(1500), "实际等待 {wall:?}");
        let _ = handle.join();
    }

    #[test]
    fn cancel_flag_returns_quickly_while_waiting() {
        let body = release_json(&newer_tag(), VALID_RELEASE_URL);
        let (base, rx, handle) = start_server(move |_| {
            thread::sleep(Duration::from_millis(600));
            Some(response_bytes(200, &body))
        });
        let endpoint = format!("{base}{TEST_PATH}");
        let cancel = Arc::new(AtomicBool::new(false));
        let cancel_thread = Arc::clone(&cancel);
        let checker = thread::spawn(move || {
            check_latest_at(&endpoint, &cancel_thread, Duration::from_secs(5))
        });

        let _captured = rx
            .recv_timeout(Duration::from_secs(2))
            .expect("request arrived");
        thread::sleep(Duration::from_millis(30));
        let before = Instant::now();
        cancel.store(true, Ordering::SeqCst);
        let result = checker.join().unwrap();
        let reaction = before.elapsed();
        assert_eq!(result.status, UpdateStatus::Cancelled);
        assert_eq!(result.http_status, None);
        assert_no_extra_fields(&result);
        assert!(
            reaction < Duration::from_millis(750),
            "取消响应耗时 {reaction:?}"
        );
        let _ = handle.join();
    }

    #[test]
    fn cancel_already_set_and_zero_timeout_return_immediately() {
        let endpoint = format!("http://127.0.0.1:1{TEST_PATH}");
        let before = Instant::now();
        let result = check_latest_at(&endpoint, &AtomicBool::new(true), Duration::from_secs(5));
        assert_eq!(result.status, UpdateStatus::Cancelled);
        assert_eq!(result.http_status, None);
        assert_no_extra_fields(&result);
        assert!(before.elapsed() < Duration::from_millis(100));

        let before = Instant::now();
        let result = check_latest_at(&endpoint, &AtomicBool::new(false), Duration::ZERO);
        assert_eq!(result.status, UpdateStatus::Timeout);
        assert_eq!(result.http_status, None);
        assert_no_extra_fields(&result);
        assert!(before.elapsed() < Duration::from_millis(100));
    }

    #[test]
    fn connection_failure_is_network_error() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        drop(listener); // 关掉：该端口没有监听者
        let endpoint = format!("http://127.0.0.1:{port}{TEST_PATH}");
        let result = check_latest_at(&endpoint, &AtomicBool::new(false), Duration::from_secs(3));
        assert_eq!(result.status, UpdateStatus::Network);
        assert_eq!(result.http_status, None);
        assert_eq!(result.current_version, env!("CARGO_PKG_VERSION"));
        assert_no_extra_fields(&result);
    }

    #[test]
    fn invalid_endpoint_is_rejected_before_any_network_call() {
        for endpoint in [
            "",
            "   ",
            "not a url",
            "ftp://example.com/releases/latest",
            "http://",
            "https://",
            "https://user:pass@example.com/releases/latest",
            "http://127.0.0.1:0/latest",
            "http://127.0.0.1:notaport/latest",
            "https://example.com/bad path",
        ] {
            let before = Instant::now();
            let result = check_latest_at(endpoint, &AtomicBool::new(false), Duration::from_secs(1));
            assert_eq!(
                result.status,
                UpdateStatus::InvalidInput,
                "endpoint={endpoint:?}"
            );
            assert_eq!(result.http_status, None);
            assert_no_extra_fields(&result);
            assert!(before.elapsed() < Duration::from_millis(100));
        }

        // 生产端点也应是合法的固定 HTTPS 地址，并且走代理而非直连。
        let prepared = prepare_request(GITHUB_LATEST_RELEASE_URL).unwrap();
        assert!(prepared.https);
        assert!(!prepared.direct);
        assert_eq!(prepared.host, "api.github.com");
        assert_eq!(prepared.port, 443);
        assert_eq!(prepared.path, TEST_PATH);

        assert_eq!(DEFAULT_TIMEOUT, Duration::from_secs(15));
        assert_eq!(MAX_RESPONSE_BYTES, 1024 * 1024);
    }
}
