//! tools：Claude Code 本机安装检测、默认通道更新提示与官方原生安装。
//!
//! 本模块不依赖 GUI，也从不读取登录凭据或启动交互式 Claude 会话。检测只查看已知安装
//! 位置和 PATH 中的启动器，并对真实可执行文件运行带超时的 `--version`。更新检查只读取
//! Anthropic 官方分发服务器的 `latest` 纯文本版本；安装仅委托官方原生安装脚本，完成后
//! 重新检测并只在必要时把 `%USERPROFILE%\.local\bin` 追加到当前用户 PATH。
//!
//! 已有健康安装时安装入口是幂等 no-op，绝不覆盖、迁移或更新它。登录由用户自行在终端运行
//! `claude` 完成，不属于本工具。

use std::cmp::Ordering as CmpOrdering;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, mpsc};
use std::time::{Duration, Instant};

use crate::proxy::{ProxyConfig, ProxyRoute};

/// 唯一安装通道：官方默认 latest。
pub const CHANNEL: &str = "latest";
/// 官方安装脚本（原生安装文档的 PowerShell 路径）。
pub const OFFICIAL_INSTALL_URL: &str = "https://claude.ai/install.ps1";
/// 官方分发服务器的默认通道版本号（纯文本）。
pub const RELEASE_LATEST_URL: &str = "https://downloads.claude.ai/claude-code-releases/latest";
/// 更新检查的默认总预算。
pub const RELEASE_TIMEOUT: Duration = Duration::from_secs(15);
/// 版本查询的进程超时。
pub const PROBE_TIMEOUT: Duration = Duration::from_secs(8);
const MAX_RELEASE_BYTES: usize = 128;
const POLL_SLICE: Duration = Duration::from_millis(100);

/// 发现的 Claude Code 安装来源。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InstallSource {
    /// 官方原生安装（固定的每用户位置）。
    Native,
    /// npm 全局包装：PATH 命中 npm 启动器，二进制在其 node_modules 内。
    Npm,
    /// PATH 里其他来源的 Claude 可执行文件。
    Other,
}

impl InstallSource {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Native => "native",
            Self::Npm => "npm",
            Self::Other => "other",
        }
    }
}

/// `--version` 探测失败的结构化原因，不携带原始输出或路径。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProbeIssue {
    NotFound,
    SpawnFailed,
    TimedOut,
    Exit(i32),
    InvalidOutput,
}

impl ProbeIssue {
    pub fn code(self) -> &'static str {
        match self {
            Self::NotFound => "not_found",
            Self::SpawnFailed => "spawn_failed",
            Self::TimedOut => "timed_out",
            Self::Exit(_) => "nonzero_exit",
            Self::InvalidOutput => "invalid_output",
        }
    }
}

/// 一份被发现的安装。`binary_path` 是实际被执行的 exe，而不是 npm 的 cmd/ps1 外壳。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ClaudeInstallation {
    pub source: InstallSource,
    pub version: Option<String>,
    pub binary_path: PathBuf,
    pub launcher_path: Option<PathBuf>,
    pub on_path: bool,
    pub issue: Option<ProbeIssue>,
}

impl ClaudeInstallation {
    pub fn healthy(&self) -> bool {
        self.version.is_some() && self.issue.is_none()
    }
}

/// 本机检测结果。`installations` 按实际 PATH 命中顺序排列，未进入 PATH 的原生安装追加在后。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ClaudeStatus {
    pub supported: bool,
    pub installations: Vec<ClaudeInstallation>,
    /// 当前 PATH 首个命中项的索引（即使它已经损坏）；PATH 中没有命中时为 None。
    pub active: Option<usize>,
}

impl ClaudeStatus {
    pub fn installed(&self) -> bool {
        self.installations.iter().any(ClaudeInstallation::healthy)
    }

    /// 面板主项：优先真实 PATH 命中；否则用第一份健康安装（例如原生已装但不在 PATH）。
    pub fn primary_index(&self) -> Option<usize> {
        self.active
            .or_else(|| self.installations.iter().position(ClaudeInstallation::healthy))
            .or_else(|| (!self.installations.is_empty()).then_some(0))
    }

    pub fn primary(&self) -> Option<&ClaudeInstallation> {
        self.primary_index().and_then(|i| self.installations.get(i))
    }

    /// 已健康安装且可作为更新比较基准的版本（优先真实生效的那一份）。
    pub fn current_version(&self) -> Option<&str> {
        let primary = self.primary().filter(|i| i.healthy()).and_then(|i| i.version.as_deref());
        primary.or_else(|| {
            self.installations
                .iter()
                .find(|i| i.healthy())
                .and_then(|i| i.version.as_deref())
        })
    }

    pub fn healthy_installation(&self) -> Option<&ClaudeInstallation> {
        self.primary()
            .filter(|i| i.healthy())
            .or_else(|| self.installations.iter().find(|i| i.healthy()))
    }
}

/// 可注入的检测环境：用户目录和“新终端会看到的”PATH 目录顺序。
#[derive(Clone, Debug)]
pub struct ToolEnvironment {
    pub user_profile: PathBuf,
    pub path_entries: Vec<PathBuf>,
    pub probe_timeout: Duration,
}

impl ToolEnvironment {
    pub fn native_binary(&self) -> PathBuf {
        self.user_profile.join(".local").join("bin").join("claude.exe")
    }

    pub fn native_bin_dir(&self) -> PathBuf {
        self.user_profile.join(".local").join("bin")
    }

    #[cfg(windows)]
    fn current() -> Self {
        let user_profile = std::env::var_os("USERPROFILE")
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
            .unwrap_or_default();
        let mut path_entries: Vec<PathBuf> = std::env::var_os("PATH")
            .map(|p| std::env::split_paths(&p).collect())
            .unwrap_or_default();
        // GUI 安装后本进程环境仍是旧的；合并注册表里当前的用户 PATH，检测才等于新终端。
        for dir in registered_user_path_entries() {
            if !path_entries.iter().any(|p| path_key(p) == path_key(&dir)) {
                path_entries.push(dir);
            }
        }
        Self { user_profile, path_entries, probe_timeout: PROBE_TIMEOUT }
    }
}

fn path_key(path: &Path) -> String {
    let mut text = path.to_string_lossy().replace('/', "\\").to_ascii_lowercase();
    while text.len() > 3 && text.ends_with('\\') {
        text.pop();
    }
    text
}

fn classify_direct_binary(path: &Path, native: &Path) -> InstallSource {
    let key = path_key(path);
    if key == path_key(native) {
        InstallSource::Native
    } else if key.contains("\\node_modules\\@anthropic-ai\\claude-code\\bin\\claude.exe") {
        InstallSource::Npm
    } else {
        InstallSource::Other
    }
}

/// 纯文件布局检测；`probe` 只对候选真实二进制调用。测试用闭包替代真实进程。
pub fn detect_with(
    env: &ToolEnvironment,
    probe: &mut dyn FnMut(&Path) -> Result<String, ProbeIssue>,
) -> ClaudeStatus {
    if !cfg!(windows) || env.user_profile.as_os_str().is_empty() {
        return ClaudeStatus { supported: cfg!(windows), installations: Vec::new(), active: None };
    }
    let native = env.native_binary();
    let mut installations: Vec<ClaudeInstallation> = Vec::new();
    let mut seen_bins: Vec<String> = Vec::new();
    let mut seen_dirs: Vec<String> = Vec::new();

    for dir in &env.path_entries {
        if !dir.is_absolute() {
            continue;
        }
        let dkey = path_key(dir);
        if seen_dirs.iter().any(|d| d == &dkey) {
            continue;
        }
        seen_dirs.push(dkey);
        let direct = dir.join("claude.exe");
        let mut picked: Option<(InstallSource, PathBuf, Option<PathBuf>)> = None;
        if direct.is_file() {
            picked = Some((classify_direct_binary(&direct, &native), direct, None));
        } else {
            let shims = ["claude.cmd", "claude.ps1", "claude"];
            let launcher = shims.iter().map(|name| dir.join(name)).find(|p| p.is_file());
            if let Some(launcher) = launcher {
                let bundled = dir
                    .join("node_modules")
                    .join("@anthropic-ai")
                    .join("claude-code")
                    .join("bin")
                    .join("claude.exe");
                picked = Some((InstallSource::Npm, bundled, Some(launcher)));
            }
        }
        let Some((source, binary, launcher)) = picked else { continue };
        let bkey = path_key(&binary);
        if seen_bins.iter().any(|b| b == &bkey) {
            continue;
        }
        seen_bins.push(bkey);
        let (version, issue) = if binary.is_file() {
            match probe(&binary) {
                Ok(v) => (Some(v), None),
                Err(e) => (None, Some(e)),
            }
        } else {
            (None, Some(ProbeIssue::NotFound))
        };
        installations.push(ClaudeInstallation {
            source,
            version,
            binary_path: binary,
            launcher_path: launcher,
            on_path: true,
            issue,
        });
    }

    // 原生目录存在但不在 PATH：仍是一份已安装的 Claude Code，必须报告它，并标明未进 PATH。
    let native_key = path_key(&native);
    if native.is_file() && !seen_bins.iter().any(|b| b == &native_key) {
        let (version, issue) = match probe(&native) {
            Ok(v) => (Some(v), None),
            Err(e) => (None, Some(e)),
        };
        installations.push(ClaudeInstallation {
            source: InstallSource::Native,
            version,
            binary_path: native,
            launcher_path: None,
            on_path: false,
            issue,
        });
    }

    let active = installations.iter().position(|i| i.on_path);
    ClaudeStatus { supported: true, installations, active }
}

/// 生产检测：真实文件系统 + 真实 `claude.exe --version`。
pub fn inspect_claude() -> ClaudeStatus {
    #[cfg(windows)]
    {
        let env = ToolEnvironment::current();
        let mut probe = |path: &Path| probe_binary(path, env.probe_timeout);
        detect_with(&env, &mut probe)
    }
    #[cfg(not(windows))]
    {
        ClaudeStatus { supported: false, installations: Vec::new(), active: None }
    }
}

/// 解析 `claude --version`：首个非空行应为 `<semver> (Claude Code)`。
pub fn parse_claude_version(output: &str) -> Option<String> {
    let line = output.lines().map(str::trim).find(|l| !l.is_empty())?;
    let mut words = line.split_whitespace();
    let token = words.next()?;
    let normalized = token.strip_prefix('v').or_else(|| token.strip_prefix('V')).unwrap_or(token);
    crate::update::compare_semver(normalized, normalized)?;
    let rest = words.collect::<Vec<_>>().join(" ");
    if !rest.contains("(Claude Code)") {
        return None;
    }
    Some(normalized.to_string())
}

#[cfg(windows)]
pub fn probe_binary(path: &Path, timeout: Duration) -> Result<String, ProbeIssue> {
    use std::io::Read as _;
    use std::os::windows::process::CommandExt;
    use std::process::{Command, Stdio};
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;

    if !path.is_file() {
        return Err(ProbeIssue::NotFound);
    }
    let mut child = Command::new(path)
        .arg("--version")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .creation_flags(CREATE_NO_WINDOW)
        .spawn()
        .map_err(|_| ProbeIssue::SpawnFailed)?;
    let started = Instant::now();
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if started.elapsed() >= timeout => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(ProbeIssue::TimedOut);
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(12)),
            Err(_) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(ProbeIssue::SpawnFailed);
            }
        }
    };
    if !status.success() {
        return Err(ProbeIssue::Exit(status.code().unwrap_or(-1)));
    }
    let mut bytes = Vec::new();
    if let Some(stdout) = child.stdout.take() {
        let _ = stdout.take(4097).read_to_end(&mut bytes);
    }
    if bytes.len() > 4096 {
        return Err(ProbeIssue::InvalidOutput);
    }
    let text = String::from_utf8_lossy(&bytes);
    parse_claude_version(&text).ok_or(ProbeIssue::InvalidOutput)
}

// ---------------------------------------------------------------------------
// 官方 latest 通道更新检查
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReleaseFailure {
    Cancelled,
    Timeout,
    Network,
    Http(u16),
    InvalidResponse,
    TooLarge,
}

impl ReleaseFailure {
    pub fn code(self) -> &'static str {
        match self {
            Self::Cancelled => "cancelled",
            Self::Timeout => "timeout",
            Self::Network => "network",
            Self::Http(_) => "http_error",
            Self::InvalidResponse => "invalid_response",
            Self::TooLarge => "too_large",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ReleaseState {
    UpToDate,
    UpdateAvailable { latest: String },
    Unknown { reason: ReleaseFailure },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReleaseCheckResult {
    pub channel: &'static str,
    pub installed_version: String,
    pub latest_version: Option<String>,
    pub state: ReleaseState,
    pub http_status: Option<u16>,
    pub elapsed_ms: u64,
}

fn release_ms(started: Instant) -> u64 {
    started.elapsed().as_millis().min(u64::MAX as u128) as u64
}

fn release_unknown(current: &str, started: Instant, reason: ReleaseFailure) -> ReleaseCheckResult {
    ReleaseCheckResult {
        channel: CHANNEL,
        installed_version: current.to_string(),
        latest_version: None,
        state: ReleaseState::Unknown { reason },
        http_status: None,
        elapsed_ms: release_ms(started),
    }
}

/// 检查默认 latest 通道是否有比 `current` 更新的正式版本。阻塞调用，GUI 放工作线程。
///
/// 保留旧的路由行为（Windows 跟随系统 WinHTTP 代理，其他平台跟随环境代理）；GUI 与
/// CLI 应使用 [`check_latest_for_with_proxy`] 以遵守 ClaudeSwitch 自己的代理偏好。
pub fn check_latest_for(current: &str, cancel: &AtomicBool, timeout: Duration) -> ReleaseCheckResult {
    check_latest_for_at(RELEASE_LATEST_URL, current, cancel, timeout)
}

/// GUI / CLI online entry point: like [`crate::update::check_latest_with_proxy`], an enabled
/// configuration uses only the selected SOCKS5 / HTTP proxy and a disabled one connects
/// directly, ignoring environment and Windows proxy settings. An invalid enabled configuration
/// is reported as an unknown update result without any network traffic. The installer process
/// spawned by [`install_latest_claude`] is Anthropic's own and is not routed by this function.
pub fn check_latest_for_with_proxy(
    config: &ProxyConfig,
    current: &str,
    cancel: &AtomicBool,
    timeout: Duration,
) -> ReleaseCheckResult {
    check_latest_for_at_with_proxy(RELEASE_LATEST_URL, config, current, cancel, timeout)
}

/// Loopback-testable variant of [`check_latest_for_with_proxy`] with an explicit endpoint.
/// Production always uses the fixed official URL.
pub fn check_latest_for_at_with_proxy(
    endpoint: &str,
    config: &ProxyConfig,
    current: &str,
    cancel: &AtomicBool,
    timeout: Duration,
) -> ReleaseCheckResult {
    let started = Instant::now();
    let route = match ProxyRoute::from_config(config) {
        Ok(route) => route,
        Err(_) => return release_unknown(current, started, ReleaseFailure::Network),
    };
    check_latest_for_at_with_route(endpoint, current, cancel, timeout, Some(route))
}

/// 同 [`check_latest_for`]，允许回环 mock 注入端点；生产只使用固定官方 URL。
pub fn check_latest_for_at(
    endpoint: &str,
    current: &str,
    cancel: &AtomicBool,
    timeout: Duration,
) -> ReleaseCheckResult {
    check_latest_for_at_with_route(endpoint, current, cancel, timeout, None)
}

fn check_latest_for_at_with_route(
    endpoint: &str,
    current: &str,
    cancel: &AtomicBool,
    timeout: Duration,
    route: Option<ProxyRoute>,
) -> ReleaseCheckResult {
    let started = Instant::now();
    if cancel.load(Ordering::SeqCst) {
        return release_unknown(current, started, ReleaseFailure::Cancelled);
    }
    if timeout.is_zero() {
        return release_unknown(current, started, ReleaseFailure::Timeout);
    }
    if crate::update::compare_semver(current, current).is_none() {
        return release_unknown(current, started, ReleaseFailure::InvalidResponse);
    }
    let Some(prepared) = prepare_release_request(endpoint) else {
        return release_unknown(current, started, ReleaseFailure::InvalidResponse);
    };

    let shared_cancel = Arc::new(AtomicBool::new(false));
    let worker_cancel = Arc::clone(&shared_cancel);
    let (tx, rx) = mpsc::sync_channel::<ReleaseTransport>(1);
    let spawned = std::thread::Builder::new()
        .name("claude-tool-release".to_string())
        .spawn(move || {
            let _ = tx.send(run_release_transport(prepared, timeout, &worker_cancel, route));
        });
    if spawned.is_err() {
        return release_unknown(current, started, ReleaseFailure::Network);
    }
    loop {
        if cancel.load(Ordering::SeqCst) {
            shared_cancel.store(true, Ordering::SeqCst);
            return release_unknown(current, started, ReleaseFailure::Cancelled);
        }
        let elapsed = started.elapsed();
        if elapsed >= timeout {
            shared_cancel.store(true, Ordering::SeqCst);
            return release_unknown(current, started, ReleaseFailure::Timeout);
        }
        match rx.recv_timeout((timeout - elapsed).min(POLL_SLICE)) {
            Ok(outcome) => return finish_release(outcome, current, started),
            Err(mpsc::RecvTimeoutError::Timeout) => continue,
            Err(mpsc::RecvTimeoutError::Disconnected) => {
                return release_unknown(current, started, ReleaseFailure::Network);
            }
        }
    }
}

enum ReleaseTransport {
    Response { status: u16, body: Vec<u8> },
    Failure(ReleaseFailure),
}

fn finish_release(outcome: ReleaseTransport, current: &str, started: Instant) -> ReleaseCheckResult {
    let ReleaseTransport::Response { status, body } = outcome else {
        let ReleaseTransport::Failure(reason) = outcome else { unreachable!() };
        return release_unknown(current, started, reason);
    };
    if status != 200 {
        let reason = ReleaseFailure::Http(status);
        let mut r = release_unknown(current, started, reason);
        r.http_status = Some(status);
        return r;
    }
    let latest = match parse_release_version(&body) {
        Some(v) => v,
        None => {
            let mut r = release_unknown(current, started, ReleaseFailure::InvalidResponse);
            r.http_status = Some(200);
            return r;
        }
    };
    let state = match crate::update::compare_semver(current, &latest) {
        Some(CmpOrdering::Less) => ReleaseState::UpdateAvailable { latest: latest.clone() },
        Some(_) => ReleaseState::UpToDate,
        None => ReleaseFailure::InvalidResponse.into_state(),
    };
    ReleaseCheckResult {
        channel: CHANNEL,
        installed_version: current.to_string(),
        latest_version: Some(latest),
        state,
        http_status: Some(200),
        elapsed_ms: release_ms(started),
    }
}

impl ReleaseFailure {
    fn into_state(self) -> ReleaseState {
        ReleaseState::Unknown { reason: self }
    }
}

fn parse_release_version(body: &[u8]) -> Option<String> {
    if body.is_empty() || body.len() > MAX_RELEASE_BYTES {
        return None;
    }
    let text = std::str::from_utf8(body).ok()?.trim();
    if text.is_empty() || text.len() > 64 || text.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return None;
    }
    let normalized = text.strip_prefix('v').or_else(|| text.strip_prefix('V')).unwrap_or(text);
    crate::update::compare_semver(normalized, normalized)?;
    Some(normalized.to_string())
}

struct ReleaseRequest {
    https: bool,
    direct: bool,
    host: String,
    port: u16,
    path: String,
}

fn prepare_release_request(endpoint: &str) -> Option<ReleaseRequest> {
    let url = endpoint.trim();
    if url.is_empty() || url.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return None;
    }
    let (https, rest) = if let Some(r) = url.strip_prefix("https://") {
        (true, r)
    } else if let Some(r) = url.strip_prefix("http://") {
        (false, r)
    } else {
        return None;
    };
    let (authority, tail) = rest.find('/').map_or((rest, "/"), |i| (&rest[..i], &rest[i..]));
    if authority.is_empty() || authority.contains('@') {
        return None;
    }
    let (host, port) = if let Some((h, p)) = authority.rsplit_once(':') {
        (h, p.parse::<u16>().ok()?)
    } else {
        (authority, if https { 443 } else { 80 })
    };
    if host.is_empty() || port == 0 {
        return None;
    }
    let lower = host.to_ascii_lowercase();
    let direct = lower == "localhost" || lower == "127.0.0.1" || lower == "[::1]";
    Some(ReleaseRequest { https, direct, host: host.to_string(), port, path: tail.to_string() })
}

#[cfg(windows)]
fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(std::iter::once(0)).collect()
}

#[cfg(windows)]
struct WinHttpHandle(*mut std::ffi::c_void);
#[cfg(windows)]
impl Drop for WinHttpHandle {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe { windows_sys::Win32::Networking::WinHttp::WinHttpCloseHandle(self.0); }
        }
    }
}

/// Legacy / system-proxy transport on Windows. Explicit proxies (and the explicit direct mode)
/// use the shared ureq + rustls stack in `run_release_transport_ureq`, because WinHTTP has no
/// SOCKS5 client and follows the Windows system proxy instead of the user's app preference.
#[cfg(windows)]
fn run_release_transport_winhttp(
    req: ReleaseRequest,
    timeout: Duration,
    cancel: &AtomicBool,
) -> ReleaseTransport {
    use windows_sys::Win32::Networking::WinHttp::*;
    use std::ptr;
    if cancel.load(Ordering::SeqCst) {
        return ReleaseTransport::Failure(ReleaseFailure::Cancelled);
    }
    let started = Instant::now();
    let guess_timeout = |code: u32| {
        if code == windows_sys::Win32::Networking::WinHttp::ERROR_WINHTTP_TIMEOUT {
            ReleaseFailure::Timeout
        } else if code == windows_sys::Win32::Networking::WinHttp::ERROR_WINHTTP_OPERATION_CANCELLED {
            ReleaseFailure::Cancelled
        } else {
            ReleaseFailure::Network
        }
    };
    unsafe {
        let agent = wide(&format!("ClaudeSwitch/{} claude-tool-status", env!("CARGO_PKG_VERSION")));
        // DEFAULT_PROXY follows the configured Windows proxy (the same source the official
        // PowerShell installer uses). AUTOMATIC_PROXY/WPAD was observed to receive HTTP 403
        // from the official release host on a direct machine, so it is not used here.
        let access = if req.direct { WINHTTP_ACCESS_TYPE_NO_PROXY } else { WINHTTP_ACCESS_TYPE_DEFAULT_PROXY };
        let session = WinHttpOpen(agent.as_ptr(), access, ptr::null(), ptr::null(), 0);
        if session.is_null() {
            return ReleaseTransport::Failure(guess_timeout(windows_sys::Win32::Foundation::GetLastError()));
        }
        let session = WinHttpHandle(session);
        let t = timeout.as_millis().clamp(1, i32::MAX as u128) as i32;
        WinHttpSetTimeouts(session.0, t, t, t, t);
        let retries: u32 = 1;
        WinHttpSetOption(session.0, WINHTTP_OPTION_CONNECT_RETRIES, (&retries as *const u32).cast(), 4);
        let host = wide(&req.host);
        let connect = WinHttpConnect(session.0, host.as_ptr(), req.port, 0);
        if connect.is_null() {
            return ReleaseTransport::Failure(guess_timeout(windows_sys::Win32::Foundation::GetLastError()));
        }
        let connect = WinHttpHandle(connect);
        let method = wide("GET");
        let path = wide(&req.path);
        let request = WinHttpOpenRequest(
            connect.0,
            method.as_ptr(),
            path.as_ptr(),
            ptr::null(),
            ptr::null(),
            ptr::null(),
            if req.https { WINHTTP_FLAG_SECURE } else { 0 },
        );
        if request.is_null() {
            return ReleaseTransport::Failure(guess_timeout(windows_sys::Win32::Foundation::GetLastError()));
        }
        let request = WinHttpHandle(request);
        let redirect: u32 = WINHTTP_OPTION_REDIRECT_POLICY_NEVER;
        WinHttpSetOption(request.0, WINHTTP_OPTION_REDIRECT_POLICY, (&redirect as *const u32).cast(), 4);
        let accept = wide("Accept: text/plain\r\n");
        let sent = WinHttpSendRequest(
            request.0,
            accept.as_ptr(),
            accept.len().saturating_sub(1) as u32,
            ptr::null(),
            0,
            0,
            0,
        );
        if sent == 0 {
            return ReleaseTransport::Failure(guess_timeout(windows_sys::Win32::Foundation::GetLastError()));
        }
        if WinHttpReceiveResponse(request.0, ptr::null_mut()) == 0 {
            return ReleaseTransport::Failure(guess_timeout(windows_sys::Win32::Foundation::GetLastError()));
        }
        let mut status: u32 = 0;
        let mut status_len = std::mem::size_of::<u32>() as u32;
        if WinHttpQueryHeaders(
            request.0,
            WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
            ptr::null(),
            (&mut status as *mut u32).cast(),
            &mut status_len,
            ptr::null_mut(),
        ) == 0
        {
            return ReleaseTransport::Failure(guess_timeout(windows_sys::Win32::Foundation::GetLastError()));
        }
        if status > u16::MAX as u32 {
            return ReleaseTransport::Failure(ReleaseFailure::Network);
        }
        if status != 200 {
            return ReleaseTransport::Response { status: status as u16, body: Vec::new() };
        }
        let mut body = Vec::new();
        loop {
            if cancel.load(Ordering::SeqCst) {
                return ReleaseTransport::Failure(ReleaseFailure::Cancelled);
            }
            if started.elapsed() >= timeout {
                return ReleaseTransport::Failure(ReleaseFailure::Timeout);
            }
            let mut available: u32 = 0;
            if WinHttpQueryDataAvailable(request.0, &mut available) == 0 {
                return ReleaseTransport::Failure(guess_timeout(windows_sys::Win32::Foundation::GetLastError()));
            }
            if available == 0 {
                break;
            }
            let want = (available as usize).min(1024);
            let mut chunk = vec![0u8; want];
            let mut got: u32 = 0;
            if WinHttpReadData(request.0, chunk.as_mut_ptr().cast(), want as u32, &mut got) == 0 {
                return ReleaseTransport::Failure(guess_timeout(windows_sys::Win32::Foundation::GetLastError()));
            }
            if got == 0 {
                break;
            }
            if body.len().saturating_add(got as usize) > MAX_RELEASE_BYTES {
                return ReleaseTransport::Failure(ReleaseFailure::TooLarge);
            }
            body.extend_from_slice(&chunk[..got as usize]);
        }
        ReleaseTransport::Response { status: 200, body }
    }
}

fn run_release_transport(
    req: ReleaseRequest,
    timeout: Duration,
    cancel: &AtomicBool,
    route: Option<ProxyRoute>,
) -> ReleaseTransport {
    #[cfg(windows)]
    if !matches!(&route, Some(ProxyRoute::Explicit(_))) {
        // Legacy/system keeps the original WinHTTP transport on Windows. An explicitly
        // disabled proxy means direct: bypass any configured Windows system proxy too.
        let mut req = req;
        if matches!(&route, Some(ProxyRoute::Direct)) {
            req.direct = true;
        }
        return run_release_transport_winhttp(req, timeout, cancel);
    }
    run_release_transport_ureq(req, timeout, cancel, route.as_ref())
}

/// ureq + rustls transport used on Unix and for explicit proxy/direct modes on Windows.
fn run_release_transport_ureq(
    req: ReleaseRequest,
    timeout: Duration,
    cancel: &AtomicBool,
    route: Option<&ProxyRoute>,
) -> ReleaseTransport {
    use std::io::Read as _;
    if cancel.load(Ordering::SeqCst) {
        return ReleaseTransport::Failure(ReleaseFailure::Cancelled);
    }
    let started = Instant::now();
    let user_agent = format!("ClaudeSwitch/{} claude-tool-status", env!("CARGO_PKG_VERSION"));
    // Legacy routes keep the original loopback/private environment-proxy bypass. Explicit
    // routes pin `.proxy(...)`; direct disables every proxy and ignores the environment.
    let agent = match crate::proxy::configure_agent(
        ureq::AgentBuilder::new(),
        route,
        !req.direct,
        &user_agent,
        timeout,
    ) {
        Ok(builder) => builder.build(),
        Err(()) => return ReleaseTransport::Failure(ReleaseFailure::Network),
    };
    let host = if req.host.contains(':') && !req.host.starts_with('[') { format!("[{}]", req.host) } else { req.host };
    let url = format!("{}://{}:{}{}", if req.https { "https" } else { "http" }, host, req.port, req.path);
    let mut request = agent.get(&url).set("Accept", "text/plain");
    // ureq authenticates CONNECT tunnels and SOCKS5 itself; a plain-HTTP forward request to an
    // explicit HTTP proxy carries the proxy credentials on the proxy request only.
    if let Some(auth) = crate::proxy::plain_http_proxy_authorization(route, req.https) {
        request = request.set("Proxy-Authorization", &auth);
    }
    let response = match request.call() {
        Ok(r) => r,
        Err(ureq::Error::Status(status, _)) => {
            if status == 407 {
                return ReleaseTransport::Failure(ReleaseFailure::Network);
            }
            return ReleaseTransport::Response { status, body: Vec::new() };
        }
        Err(ureq::Error::Transport(t)) => {
            use crate::proxy::ProxyTestStatus;
            let reason = match crate::proxy::classify_transport(&t) {
                ProxyTestStatus::Timeout => ReleaseFailure::Timeout,
                ProxyTestStatus::Cancelled => ReleaseFailure::Cancelled,
                _ => ReleaseFailure::Network,
            };
            return ReleaseTransport::Failure(reason);
        }
    };
    let status = response.status();
    if status != 200 {
        return ReleaseTransport::Response { status, body: Vec::new() };
    }
    let mut body = Vec::new();
    let mut reader = response.into_reader().take((MAX_RELEASE_BYTES + 1) as u64);
    let mut chunk = [0u8; 1024];
    loop {
        if cancel.load(Ordering::SeqCst) {
            return ReleaseTransport::Failure(ReleaseFailure::Cancelled);
        }
        if started.elapsed() >= timeout {
            return ReleaseTransport::Failure(ReleaseFailure::Timeout);
        }
        match reader.read(&mut chunk) {
            Ok(0) => break,
            Ok(n) => {
                body.extend_from_slice(&chunk[..n]);
                if body.len() > MAX_RELEASE_BYTES {
                    return ReleaseTransport::Failure(ReleaseFailure::TooLarge);
                }
            }
            Err(err) => {
                let timed_out = matches!(err.kind(), std::io::ErrorKind::TimedOut | std::io::ErrorKind::WouldBlock)
                    || err.to_string().to_ascii_lowercase().contains("timed out");
                return ReleaseTransport::Failure(if timed_out { ReleaseFailure::Timeout } else { ReleaseFailure::Network });
            }
        }
    }
    ReleaseTransport::Response { status, body }
}

// ---------------------------------------------------------------------------
// 用户 PATH（只写 HKCU\Environment\Path；不碰系统 PATH）
// ---------------------------------------------------------------------------

/// PATH 列表是否已包含目标目录；按 Windows 语义忽略大小写、斜杠方向、尾随斜杠和引号。
pub fn path_list_contains(raw_path: &str, target: &Path) -> bool {
    let want = path_key(target);
    raw_path
        .split(';')
        .map(|s| s.trim().trim_matches('"'))
        .filter(|s| !s.is_empty())
        .any(|s| path_key(Path::new(s)) == want)
}

/// 返回追加后的 PATH 文本；已包含时不改，避免重复、避免引入连续多余分号。
pub fn path_list_with(raw_path: &str, target: &Path) -> String {
    if path_list_contains(raw_path, target) {
        return raw_path.to_string();
    }
    let entry = target.to_string_lossy();
    let trimmed = raw_path.trim_end_matches(';');
    if trimmed.is_empty() {
        entry.into_owned()
    } else {
        format!("{trimmed};{entry}")
    }
}

#[cfg(windows)]
fn expand_environment_strings(text: &str) -> String {
    use windows_sys::Win32::System::Environment::ExpandEnvironmentStringsW;
    let source = wide(text);
    let needed = unsafe { ExpandEnvironmentStringsW(source.as_ptr(), std::ptr::null_mut(), 0) };
    if needed == 0 {
        return text.to_string();
    }
    let mut buffer = vec![0u16; needed as usize];
    let written = unsafe { ExpandEnvironmentStringsW(source.as_ptr(), buffer.as_mut_ptr(), needed) };
    if written == 0 || written > needed {
        return text.to_string();
    }
    String::from_utf16_lossy(&buffer[..written.saturating_sub(1) as usize])
}

#[cfg(windows)]
fn read_user_path_raw() -> Result<Option<(String, u32)>, ()> {
    use windows_sys::Win32::Foundation::{ERROR_FILE_NOT_FOUND, ERROR_PATH_NOT_FOUND, ERROR_SUCCESS};
    use windows_sys::Win32::System::Registry::{
        HKEY_CURRENT_USER, REG_EXPAND_SZ, REG_SZ, RRF_NOEXPAND, RRF_RT_REG_EXPAND_SZ,
        RRF_RT_REG_SZ, RegGetValueW,
    };
    let subkey = wide("Environment");
    let name = wide("Path");
    let flags = RRF_RT_REG_SZ | RRF_RT_REG_EXPAND_SZ | RRF_NOEXPAND;
    let mut kind: u32 = 0;
    let mut bytes: u32 = 0;
    let code = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            subkey.as_ptr(),
            name.as_ptr(),
            flags,
            &mut kind,
            std::ptr::null_mut(),
            &mut bytes,
        )
    };
    if code == ERROR_FILE_NOT_FOUND || code == ERROR_PATH_NOT_FOUND {
        return Ok(None);
    }
    if code != ERROR_SUCCESS || bytes == 0 || bytes % 2 != 0 || bytes > 64 * 1024 {
        return Err(());
    }
    let mut buffer = vec![0u16; (bytes as usize / 2) + 1];
    let mut got = bytes;
    let code = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            subkey.as_ptr(),
            name.as_ptr(),
            flags,
            &mut kind,
            buffer.as_mut_ptr().cast(),
            &mut got,
        )
    };
    if code != ERROR_SUCCESS || got as usize > buffer.len() * 2 {
        return Err(());
    }
    let words = (got as usize / 2).min(buffer.len());
    let len = buffer[..words].iter().position(|&c| c == 0).unwrap_or(words);
    let text = String::from_utf16_lossy(&buffer[..len]);
    let kind = if kind == REG_EXPAND_SZ { REG_EXPAND_SZ } else { REG_SZ };
    Ok(Some((text, kind)))
}

#[cfg(windows)]
fn registered_user_path_entries() -> Vec<PathBuf> {
    match read_user_path_raw() {
        Ok(Some((raw, _))) => {
            let expanded = expand_environment_strings(&raw);
            std::env::split_paths(std::ffi::OsStr::new(&expanded))
                .filter(|p| p.is_absolute())
                .collect()
        }
        _ => Vec::new(),
    }
}

#[cfg(windows)]
fn ensure_user_path_includes(dir: &Path) -> Result<bool, ()> {
    use std::ffi::c_void;
    use windows_sys::Win32::Foundation::ERROR_SUCCESS;
    use windows_sys::Win32::System::Registry::{HKEY_CURRENT_USER, REG_EXPAND_SZ, REG_SZ, RegSetKeyValueW};
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        HWND_BROADCAST, SMTO_ABORTIFHUNG, SendMessageTimeoutW, WM_SETTINGCHANGE,
    };
    let (raw, kind) = read_user_path_raw()?.unwrap_or_else(|| (String::new(), REG_EXPAND_SZ));
    let expanded = expand_environment_strings(&raw);
    if path_list_contains(&expanded, dir) {
        return Ok(false);
    }
    // Append to the stored form so existing REG_EXPAND_SZ entries such as %USERPROFILE%
    // keep their variables instead of being frozen to one machine's expanded text.
    let updated = path_list_with(&raw, dir);
    let data = wide(&updated);
    let subkey = wide("Environment");
    let name = wide("Path");
    let bytes = (data.len() * 2) as u32;
    let code = unsafe {
        RegSetKeyValueW(
            HKEY_CURRENT_USER,
            subkey.as_ptr(),
            name.as_ptr(),
            if kind == REG_EXPAND_SZ { REG_EXPAND_SZ } else { REG_SZ },
            data.as_ptr().cast::<c_void>(),
            bytes,
        )
    };
    if code != ERROR_SUCCESS {
        return Err(());
    }
    // 通知外壳刷新环境；已有终端仍保留旧环境，这是 Windows 的既有语义。
    let param = wide("Environment");
    let mut result: usize = 0;
    unsafe {
        SendMessageTimeoutW(
            HWND_BROADCAST,
            WM_SETTINGCHANGE,
            0,
            param.as_ptr() as isize,
            SMTO_ABORTIFHUNG,
            5000,
            &mut result,
        );
    }
    Ok(true)
}

// ---------------------------------------------------------------------------
// 安装：仅委托官方脚本，默认 latest；已有健康安装时 no-op
// ---------------------------------------------------------------------------

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InstallOutcome {
    pub already_installed: bool,
    pub version: String,
    pub binary_path: PathBuf,
    pub source: InstallSource,
    pub on_path: bool,
    pub path_added: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum InstallErrorKind {
    UnsupportedPlatform,
    ExistingInstallUnusable,
    PowerShellMissing,
    LaunchFailed,
    InstallerFailed(Option<i32>),
    PathUpdateFailed,
    VerificationFailed,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InstallError {
    pub kind: InstallErrorKind,
}

impl InstallError {
    fn new(kind: InstallErrorKind) -> Self {
        Self { kind }
    }

    pub fn code(&self) -> &'static str {
        match self.kind {
            InstallErrorKind::UnsupportedPlatform => "UNSUPPORTED_PLATFORM",
            InstallErrorKind::ExistingInstallUnusable => "INSTALL_UNUSABLE",
            InstallErrorKind::PowerShellMissing => "POWERSHELL_MISSING",
            InstallErrorKind::LaunchFailed => "INSTALL_LAUNCH_FAILED",
            InstallErrorKind::InstallerFailed(_) => "INSTALL_FAILED",
            InstallErrorKind::PathUpdateFailed => "PATH_UPDATE_FAILED",
            InstallErrorKind::VerificationFailed => "INSTALL_VERIFY_FAILED",
        }
    }

    pub fn retryable(&self) -> bool {
        !matches!(self.kind, InstallErrorKind::UnsupportedPlatform | InstallErrorKind::ExistingInstallUnusable | InstallErrorKind::PowerShellMissing)
    }
}

#[cfg(windows)]
fn run_official_installer() -> Result<(), InstallError> {
    use std::os::windows::process::CommandExt;
    use std::process::{Command, Stdio};
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let root = std::env::var_os("SystemRoot").map(PathBuf::from).unwrap_or_else(|| PathBuf::from(r"C:\Windows"));
    let powershell = root.join("System32").join("WindowsPowerShell").join("v1.0").join("powershell.exe");
    if !powershell.is_file() {
        return Err(InstallError::new(InstallErrorKind::PowerShellMissing));
    }
    // 原样使用官方文档的 latest 路径；在内存里执行下载文本，不写临时脚本、不改执行策略。
    let command = format!("$ErrorActionPreference = 'Stop'; irm {OFFICIAL_INSTALL_URL} | iex");
    // Only the exit status is needed. Discarding both streams keeps installer output out of
    // our memory, logs and error messages and cannot block on a full pipe buffer.
    let status = Command::new(&powershell)
        .args(["-NoLogo", "-NoProfile", "-NonInteractive", "-Command", &command])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .creation_flags(CREATE_NO_WINDOW)
        .status()
        .map_err(|_| InstallError::new(InstallErrorKind::LaunchFailed))?;
    if status.success() {
        Ok(())
    } else {
        Err(InstallError::new(InstallErrorKind::InstallerFailed(status.code())))
    }
}

/// 仅当没有健康安装且不存在“别家来源但已损坏”的安装时调用官方安装器。
/// 原生文件存在但无法运行时允许重跑官方安装器修复（也用于中断后的恢复）。
pub fn install_latest_claude() -> Result<InstallOutcome, InstallError> {
    #[cfg(windows)]
    {
        install_latest_claude_with(&mut || inspect_claude(), &mut |dir| ensure_user_path_includes(dir))
    }
    #[cfg(not(windows))]
    {
        Err(InstallError::new(InstallErrorKind::UnsupportedPlatform))
    }
}

/// 安装流程的可注入版本；`rescan` 同时承担安装前检测和安装后复核，`ensure_path`
/// 只负责把官方原生目录幂等登记到当前用户 PATH（测试注入闭包，不碰真实注册表）。
///
/// 健康安装已存在时不运行安装器。唯一的附带动作是：若它是官方原生版却不在 PATH，
/// 补登记一次；初次安装后 PATH 登记失败时，重试也走这条路径而不是误报为 no-op。
#[cfg(any(windows, test))]
fn install_latest_claude_with(
    rescan: &mut dyn FnMut() -> ClaudeStatus,
    ensure_path: &mut dyn FnMut(&Path) -> Result<bool, ()>,
) -> Result<InstallOutcome, InstallError> {
    let existing_from = |candidate: &ClaudeInstallation, path_added: bool| InstallOutcome {
        already_installed: true,
        version: candidate.version.clone().unwrap_or_default(),
        binary_path: candidate.binary_path.clone(),
        source: candidate.source,
        on_path: candidate.on_path || path_added,
        path_added,
    };
    let before = rescan();
    if let Some(existing) = before.healthy_installation() {
        if existing.source == InstallSource::Native && !existing.on_path {
            let dir = existing
                .binary_path
                .parent()
                .ok_or_else(|| InstallError::new(InstallErrorKind::PathUpdateFailed))?;
            let path_added = ensure_path(dir).map_err(|_| InstallError::new(InstallErrorKind::PathUpdateFailed))?;
            // 登记成功（或本来就已经登记）即代表新终端可用。
            return Ok(InstallOutcome { on_path: true, path_added, ..existing_from(existing, false) });
        }
        return Ok(existing_from(existing, false));
    }
    // 损坏的 npm/其他来源不能靠并排装原生版“覆盖”；只有原生位置残留才继续修复。
    if before.installations.iter().any(|i| i.source != InstallSource::Native && !i.healthy()) {
        return Err(InstallError::new(InstallErrorKind::ExistingInstallUnusable));
    }
    #[cfg(windows)]
    {
        run_official_installer()?;
        let after = rescan();
        let native = after
            .installations
            .iter()
            .find(|i| i.source == InstallSource::Native && i.healthy())
            .ok_or_else(|| InstallError::new(InstallErrorKind::VerificationFailed))?;
        let mut on_path = native.on_path;
        let mut path_added = false;
        if !on_path {
            let dir = native
                .binary_path
                .parent()
                .ok_or_else(|| InstallError::new(InstallErrorKind::PathUpdateFailed))?;
            path_added = ensure_path(dir).map_err(|_| InstallError::new(InstallErrorKind::PathUpdateFailed))?;
            on_path = true;
        }
        Ok(InstallOutcome {
            already_installed: false,
            version: native.version.clone().unwrap_or_default(),
            binary_path: native.binary_path.clone(),
            source: native.source,
            on_path,
            path_added,
        })
    }
    #[cfg(not(windows))]
    {
        let _ = (rescan, ensure_path);
        Err(InstallError::new(InstallErrorKind::UnsupportedPlatform))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn temp_dir(tag: &str) -> PathBuf {
        let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
        let p = std::env::temp_dir().join(format!("claude-switch-tools-{tag}-{}-{nanos}", std::process::id()));
        fs::create_dir_all(&p).unwrap();
        p
    }

    fn touch(path: &Path) {
        if let Some(parent) = path.parent() { fs::create_dir_all(parent).unwrap(); }
        fs::write(path, b"fixture").unwrap();
    }

    #[test]
    fn parses_real_version_output_and_rejects_noise() {
        assert_eq!(parse_claude_version("2.1.353 (Claude Code)\r\n").as_deref(), Some("2.1.353"));
        assert_eq!(parse_claude_version("\n v2.1.353-beta.1 (Claude Code)\n").as_deref(), Some("2.1.353-beta.1"));
        assert_eq!(parse_claude_version("random 1.2.3"), None);
        assert_eq!(parse_claude_version("2.1 (Claude Code)"), None);
        assert_eq!(parse_claude_version(""), None);
    }

    #[test]
    fn detection_separates_direct_exe_from_npm_shim_and_reports_bundle() {
        let root = temp_dir("detect");
        let profile = root.join("profile");
        let npm_bin = root.join("npm-bin");
        let bundled = npm_bin.join("node_modules/@anthropic-ai/claude-code/bin/claude.exe");
        touch(&npm_bin.join("claude.cmd"));
        touch(&npm_bin.join("claude.ps1"));
        touch(&bundled);
        let env = ToolEnvironment { user_profile: profile.clone(), path_entries: vec![npm_bin.clone()], probe_timeout: Duration::from_secs(1) };
        let status = detect_with(&env, &mut |p| if p == bundled { Ok("2.1.353".into()) } else { Err(ProbeIssue::NotFound) });
        assert!(status.installed());
        let primary = status.primary().unwrap();
        assert_eq!(primary.source, InstallSource::Npm);
        assert_eq!(primary.binary_path, bundled);
        assert_eq!(primary.launcher_path.as_deref(), Some(npm_bin.join("claude.cmd").as_path()));
        assert_eq!(primary.version.as_deref(), Some("2.1.353"));
        assert!(primary.on_path);
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn detection_preserves_off_path_native_install_and_marks_broken_probe() {
        let root = temp_dir("native");
        let profile = root.join("profile");
        let native = profile.join(".local/bin/claude.exe");
        touch(&native);
        let env = ToolEnvironment { user_profile: profile.clone(), path_entries: vec![], probe_timeout: Duration::from_secs(1) };
        let status = detect_with(&env, &mut |_| Ok("2.2.0".into()));
        let p = status.primary().unwrap();
        assert_eq!(p.source, InstallSource::Native);
        assert_eq!(p.binary_path, native);
        assert_eq!(p.version.as_deref(), Some("2.2.0"));
        assert!(!p.on_path);
        assert!(status.active.is_none());

        let broken = detect_with(&env, &mut |_| Err(ProbeIssue::TimedOut));
        assert!(!broken.installed());
        assert!(broken.primary_index().is_some());
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn native_on_path_wins_over_offpath_duplicate_and_multiple_are_kept() {
        let root = temp_dir("multi");
        let profile = root.join("profile");
        let native_dir = profile.join(".local/bin");
        let native = native_dir.join("claude.exe");
        touch(&native);
        let other = root.join("tools");
        let other_exe = other.join("claude.exe");
        touch(&other_exe);
        let env = ToolEnvironment { user_profile: profile.clone(), path_entries: vec![other.clone(), native_dir.clone()], probe_timeout: Duration::from_secs(1) };
        let status = detect_with(&env, &mut |_| Ok("2.2.0".into()));
        assert_eq!(status.installations.len(), 2);
        assert_eq!(status.active, Some(0));
        assert_eq!(status.primary().unwrap().source, InstallSource::Other);
        assert_eq!(status.primary().unwrap().binary_path, other_exe);
        assert_eq!(status.installations[1].source, InstallSource::Native);
        assert!(status.installations[1].on_path);
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn missing_npm_bundle_is_broken_not_absent() {
        let root = temp_dir("broken-npm");
        let profile = root.join("profile");
        let npm_bin = root.join("npm-bin");
        touch(&npm_bin.join("claude.cmd"));
        let env = ToolEnvironment { user_profile: profile, path_entries: vec![npm_bin], probe_timeout: Duration::from_secs(1) };
        let mut called = false;
        let status = detect_with(&env, &mut |_| { called = true; Ok("2.0.0".into()) });
        assert!(!called);
        let p = status.primary().unwrap();
        assert_eq!(p.source, InstallSource::Npm);
        assert_eq!(p.issue, Some(ProbeIssue::NotFound));
        assert!(!status.installed());
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn path_append_is_idempotent_case_insensitive_and_preserves_existing_entries() {
        let target = Path::new(r"C:\Users\Alice\.local\bin");
        let original = r"C:\Windows;C:\Tools;;C:\Users\Alice\AppData\Local";
        let updated = path_list_with(original, target);
        assert_eq!(updated, r"C:\Windows;C:\Tools;;C:\Users\Alice\AppData\Local;C:\Users\Alice\.local\bin");
        assert_eq!(path_list_with(&updated, target), updated);
        let mixed = r#""c:/users/alice/.local/bin/";C:\Other"#;
        assert_eq!(path_list_with(mixed, target), mixed);
        assert_eq!(path_list_with("", target), r"C:\Users\Alice\.local\bin");
        assert_eq!(path_list_with("C:\\Only;", target), r"C:\Only;C:\Users\Alice\.local\bin");
    }

    #[test]
    fn release_compare_is_semver_and_only_200_text_is_trusted() {
        assert_eq!(parse_release_version(b"2.1.353\n").as_deref(), Some("2.1.353"));
        assert_eq!(parse_release_version(b"  v2.1.353  ").as_deref(), Some("2.1.353"));
        assert_eq!(parse_release_version(b"<html>2.1.353</html>"), None);
        assert_eq!(parse_release_version(b"2.1.353 extra"), None);
        assert_eq!(parse_release_version(&vec![b'1'; 129]), None);
        let started = Instant::now();
        let http = finish_release(ReleaseTransport::Response { status: 403, body: Vec::new() }, "2.1.0", started);
        assert!(matches!(http.state, ReleaseState::Unknown { reason: ReleaseFailure::Http(403) }));
        let bad = finish_release(ReleaseTransport::Response { status: 200, body: b"<html>".to_vec() }, "2.1.0", started);
        assert!(matches!(bad.state, ReleaseState::Unknown { reason: ReleaseFailure::InvalidResponse }));
        let same = finish_release(ReleaseTransport::Response { status: 200, body: b"2.1.353\n".to_vec() }, "2.1.353", started);
        assert_eq!(same.state, ReleaseState::UpToDate);
        let newer = finish_release(ReleaseTransport::Response { status: 200, body: b"2.1.354\n".to_vec() }, "2.1.353", started);
        assert_eq!(newer.state, ReleaseState::UpdateAvailable { latest: "2.1.354".into() });
        let older = finish_release(ReleaseTransport::Response { status: 200, body: b"2.1.352\n".to_vec() }, "2.1.353", started);
        assert_eq!(older.state, ReleaseState::UpToDate);
        let pre = finish_release(ReleaseTransport::Response { status: 200, body: b"2.1.354-beta.1\n".to_vec() }, "2.1.353", started);
        assert_eq!(pre.state, ReleaseState::UpdateAvailable { latest: "2.1.354-beta.1".into() });
    }

    #[test]
    fn release_http_failure_is_unknown_not_up_to_date() {
        use std::io::{Read, Write};
        use std::net::TcpListener;
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let server = std::thread::spawn(move || {
            for body in [&b"2.1.354\n"[..], &b"<html>"[..]] {
                let (mut s, _) = listener.accept().unwrap();
                let mut buf = [0u8; 1024];
                let _ = s.read(&mut buf);
                let head = format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len());
                let _ = s.write_all(head.as_bytes());
                let _ = s.write_all(body);
            }
        });
        let endpoint = format!("http://{addr}/latest");
        let ok = check_latest_for_at(&endpoint, "2.1.353", &AtomicBool::new(false), Duration::from_secs(3));
        assert!(matches!(ok.state, ReleaseState::UpdateAvailable { .. }), "{ok:?}");
        let bad = check_latest_for_at(&endpoint, "2.1.353", &AtomicBool::new(false), Duration::from_secs(3));
        assert!(matches!(bad.state, ReleaseState::Unknown { reason: ReleaseFailure::InvalidResponse }), "{bad:?}");
        server.join().unwrap();
    }

    #[test]
    fn install_is_noop_for_existing_healthy_install_of_any_source() {
        let existing = ClaudeInstallation {
            source: InstallSource::Npm,
            version: Some("2.1.353".into()),
            binary_path: PathBuf::from(r"C:\npm\claude.exe"),
            launcher_path: Some(PathBuf::from(r"C:\npm\claude.cmd")),
            on_path: true,
            issue: None,
        };
        let mut scans = 0;
        let mut rescan = || { scans += 1; ClaudeStatus { supported: true, installations: vec![existing.clone()], active: Some(0) } };
        let mut ensure = |_dir: &Path| -> Result<bool, ()> { panic!("npm install must never touch native PATH") };
        let out = install_latest_claude_with(&mut rescan, &mut ensure).unwrap();
        assert!(out.already_installed);
        assert_eq!(out.version, "2.1.353");
        assert_eq!(out.source, InstallSource::Npm);
        assert_eq!(scans, 1, "must not invoke installer or rescan after finding existing install");
    }

    #[test]
    fn off_path_native_repair_is_idempotent_and_retries_after_path_failure() {
        let root = temp_dir("native-path-repair");
        let binary = root.join("profile/.local/bin/claude.exe");
        let native = ClaudeInstallation {
            source: InstallSource::Native,
            version: Some("2.2.0".into()),
            binary_path: binary.clone(),
            launcher_path: None,
            on_path: false,
            issue: None,
        };
        let status = ClaudeStatus { supported: true, installations: vec![native.clone()], active: None };
        let mut scans = 0;
        let mut rescan = || { scans += 1; status.clone() };
        let mut attempts = 0;
        let mut ensure = |dir: &Path| -> Result<bool, ()> {
            attempts += 1;
            assert_eq!(dir, binary.parent().unwrap());
            if attempts == 1 { Err(()) } else { Ok(true) }
        };
        let err = install_latest_claude_with(&mut rescan, &mut ensure).unwrap_err();
        assert_eq!((&err.kind, err.code(), err.retryable()), (&InstallErrorKind::PathUpdateFailed, "PATH_UPDATE_FAILED", true));
        // Retry sees the healthy native install (installer is never rerun) and repairs PATH.
        let out = install_latest_claude_with(&mut rescan, &mut ensure).unwrap();
        assert!(out.already_installed && out.on_path && out.path_added);
        assert_eq!(out.source, InstallSource::Native);
        assert_eq!(out.binary_path, binary);
        assert_eq!(out.version, "2.2.0");
        assert_eq!((attempts, scans), (2, 2));
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn broken_non_native_install_blocks_side_by_side_native_install() {
        let existing = ClaudeInstallation {
            source: InstallSource::Npm,
            version: None,
            binary_path: PathBuf::from(r"C:\npm\missing.exe"),
            launcher_path: Some(PathBuf::from(r"C:\npm\claude.cmd")),
            on_path: true,
            issue: Some(ProbeIssue::NotFound),
        };
        let mut rescan = || ClaudeStatus { supported: true, installations: vec![existing.clone()], active: Some(0) };
        let mut ensure = |_dir: &Path| -> Result<bool, ()> { panic!("broken npm install must never be bypassed or touch PATH") };
        let err = install_latest_claude_with(&mut rescan, &mut ensure).unwrap_err();
        assert_eq!(err.kind, InstallErrorKind::ExistingInstallUnusable);
    }
}