//! Compile-time and runtime gated GUI test control surface (Windows + `test-hooks` only).
//!
//! Nothing here exists in default production builds (`default = []`). Even with the feature
//! compiled in, the control surface only starts for an explicit `--test-mode` launch with a
//! valid sandbox root, strong bearer token and optional loopback port, and it never touches
//! real user data, registry autostart, tray, update checks or the real upgrade directory.

use std::ffi::OsString;
use std::fs;
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use claude_switch::instance::{InstanceError, InstanceGuard};
use claude_switch::proxy::{self, ProxyConfig};
use zeroize::Zeroizing;

pub mod bridge;
pub mod http;
pub mod semantic;

/// Cross-process UI-thread command message (`WM_APP + 0x73`).
pub const WM_TEST_COMMAND: u32 =
    windows_sys::Win32::UI::WindowsAndMessaging::WM_APP + 0x73;
/// Graceful shutdown request message (`WM_APP + 0x74`).
pub const WM_TEST_SHUTDOWN: u32 =
    windows_sys::Win32::UI::WindowsAndMessaging::WM_APP + 0x74;

pub const READY_FILE_NAME: &str = "test-control.json";

static SANDBOX_ROOT: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();

/// Canonical sandbox root of the active test-mode process, if any. Used by semantic path
/// policies so every file-writing action can enforce the `<root>\files\` boundary.
pub fn sandbox_root() -> Option<&'static Path> {
    SANDBOX_ROOT.get().map(|p| p.as_path())
}

/// Validated test-mode startup configuration. The token is kept in a `Zeroizing` buffer and
/// is never serialized, logged or written into the sandbox ready file.
#[derive(Clone)]
pub struct TestModeConfig {
    root: PathBuf,
    token: Zeroizing<String>,
    port: u16,
}

impl TestModeConfig {
    pub fn from_env<F>(args_rest: &[OsString], mut env: F) -> Result<Self, i32>
    where
        F: FnMut(&str) -> Option<OsString>,
    {
        if !args_rest.is_empty() {
            return Err(2);
        }
        let root_os = env("CLAUDE_SWITCH_TEST_ROOT").ok_or(2i32)?;
        let root_text = root_os.to_str().ok_or(2i32)?;
        if root_text.is_empty() {
            return Err(2);
        }
        let raw = PathBuf::from(root_text);
        if !raw.is_absolute() {
            return Err(2);
        }
        // Path traversal components are rejected before touching the filesystem.
        if raw
            .components()
            .any(|c| matches!(c, Component::ParentDir))
        {
            return Err(4);
        }
        if !raw.exists() || !raw.is_dir() {
            return Err(2);
        }
        let root = fs::canonicalize(&raw).map_err(|_| 4i32)?;
        if is_filesystem_root(&root) {
            return Err(4);
        }

        let token_os = env("CLAUDE_SWITCH_TEST_TOKEN").ok_or(2i32)?;
        let token_text = token_os.to_str().ok_or(2i32)?;
        if !valid_token(token_text) {
            return Err(2);
        }
        let token = Zeroizing::new(token_text.to_string());

        let port = match env("CLAUDE_SWITCH_TEST_PORT") {
            None => 0,
            Some(os) => {
                let s = os.to_str().ok_or(2i32)?;
                if s == "0" {
                    0
                } else {
                    if s.is_empty() || !s.bytes().all(|b| b.is_ascii_digit()) {
                        return Err(2);
                    }
                    let parsed: u32 = s.parse().map_err(|_| 2i32)?;
                    if !(1024..=65535).contains(&parsed) {
                        return Err(2);
                    }
                    parsed as u16
                }
            }
        };
        Ok(Self { root, token, port })
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn token(&self) -> &str {
        &self.token
    }

    pub fn requested_port(&self) -> u16 {
        self.port
    }

    pub fn data_dir(&self) -> PathBuf {
        self.root.join("data")
    }

    pub fn home_dir(&self) -> PathBuf {
        self.root.join("home")
    }

    pub fn files_dir(&self) -> PathBuf {
        self.root.join("files")
    }

    pub fn vault_path(&self) -> PathBuf {
        self.data_dir().join("state.dat")
    }

    pub fn prefs_path(&self) -> PathBuf {
        self.data_dir().join("prefs.json")
    }

    pub fn proxy_path(&self) -> PathBuf {
        self.data_dir().join("proxy.dat")
    }

    pub fn log_path(&self) -> PathBuf {
        self.data_dir().join("claude-switch.log")
    }

    pub fn settings_path(&self) -> PathBuf {
        self.home_dir().join(".claude").join("settings.json")
    }

    pub fn claude_config_path(&self) -> PathBuf {
        self.home_dir().join(".claude.json")
    }

    pub fn ready_path(&self) -> PathBuf {
        self.data_dir().join(READY_FILE_NAME)
    }

    /// Per-sandbox instance mutex name (independent from the production single-instance lock).
    pub fn instance_mutex_name(&self) -> String {
        let normalized = self.root.to_string_lossy().to_lowercase();
        format!(
            "Local\\ClaudeSwitch.TestInstance.{:016x}",
            fnv1a64(normalized.as_bytes())
        )
    }
}

fn is_filesystem_root(path: &Path) -> bool {
    path.parent().is_none()
}

fn valid_token(token: &str) -> bool {
    let len = token.len();
    (32..=128).contains(&len)
        && token
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

fn fnv1a64(bytes: &[u8]) -> u64 {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for &b in bytes {
        hash ^= b as u64;
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    hash
}

fn now_unix_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

fn prepare_sandbox(cfg: &TestModeConfig) -> Result<(), i32> {
    for dir in [cfg.data_dir(), cfg.home_dir().join(".claude"), cfg.files_dir()] {
        fs::create_dir_all(&dir).map_err(|_| 4i32)?;
    }
    // Fail-closed default: no outbound proxy is configured unless a sandbox file already
    // exists. Kept explicit even though production also defaults to a disabled proxy.
    if !cfg.proxy_path().exists() {
        let disabled = ProxyConfig {
            enabled: false,
            ..ProxyConfig::default()
        };
        proxy::save_proxy(&cfg.proxy_path(), &disabled).map_err(|_| 4i32)?;
    }
    Ok(())
}

/// UI-thread runtime guard: stops the accept loop and removes the ready file on exit.
pub struct TestRuntime {
    stop: Arc<AtomicBool>,
    ready_path: PathBuf,
}

impl Drop for TestRuntime {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        let _ = fs::remove_file(&self.ready_path);
    }
}

fn write_ready_file(path: &Path, port: u16) -> Result<(), ()> {
    let body = serde_json::json!({
        "schema": 1,
        "pid": std::process::id(),
        "port": port,
        "started_unix_ms": now_unix_ms(),
    });
    let bytes = serde_json::to_vec(&body).map_err(|_| ())?;
    let tmp = path.with_extension(format!("json.{}.tmp", std::process::id()));
    fs::write(&tmp, &bytes).map_err(|_| ())?;
    if fs::rename(&tmp, path).is_err() {
        let _ = fs::remove_file(path);
        if fs::rename(&tmp, path).is_err() {
            let _ = fs::remove_file(&tmp);
            return Err(());
        }
    }
    Ok(())
}

/// Bind the loopback-only HTTP control listener, start its detached accept thread and write
/// the ready file atomically. Called on the UI thread after the hidden window exists.
pub fn start_runtime(
    hwnd: windows_sys::Win32::Foundation::HWND,
    cfg: &TestModeConfig,
) -> Result<TestRuntime, ()> {
    let _ = bridge::install(hwnd);
    let listener = std::net::TcpListener::bind(("127.0.0.1", cfg.requested_port()))
        .map_err(|_| ())?;
    let port = listener.local_addr().map_err(|_| ())?.port();
    listener.set_nonblocking(true).map_err(|_| ())?;
    let stop = Arc::new(AtomicBool::new(false));
    let ctx = Arc::new(http::HttpContext {
        token: cfg.token.clone(),
        port,
        pid: std::process::id(),
    });
    let stop_thread = Arc::clone(&stop);
    std::thread::Builder::new()
        .name("claude-test-http".to_string())
        .spawn(move || http::serve(listener, ctx, stop_thread))
        .map_err(|_| ())?;
    if write_ready_file(&cfg.ready_path(), port).is_err() {
        stop.store(true, Ordering::SeqCst);
        return Err(());
    }
    Ok(TestRuntime {
        stop,
        ready_path: cfg.ready_path(),
    })
}

/// Entry point called from `main` only when `--test-mode` was explicitly passed.
pub fn run_test_mode(args_rest: &[OsString]) -> i32 {
    let cfg = match TestModeConfig::from_env(args_rest, |key| std::env::var_os(key)) {
        Ok(cfg) => cfg,
        Err(code) => return code,
    };
    if let Err(code) = prepare_sandbox(&cfg) {
        return code;
    }
    let _ = SANDBOX_ROOT.set(cfg.root().to_path_buf());
    let lock_name = cfg.instance_mutex_name();
    let _guard = match InstanceGuard::acquire_scoped(&lock_name) {
        Ok(guard) => guard,
        Err(InstanceError::AlreadyRunning) => return 3,
        Err(_) => return 5,
    };
    // Remove a stale ready file left by a previously killed test instance.
    let _ = fs::remove_file(cfg.ready_path());
    match super::run_ui_with(super::UiRunMode::Test(cfg)) {
        Ok(()) => 0,
        Err(err) => err.code,
    }
}

/// UI-thread entry for `WM_TEST_COMMAND` (`wparam` carries the request id).
pub(super) fn on_test_command(state: &mut super::UiState, request_id: u64) {
    bridge::handle_command(state, request_id);
}

/// UI-thread entry for `WM_TEST_SHUTDOWN`: reuse the existing graceful-exit path so
/// in-flight guarded writers finish before WM_CLOSE destroys the hidden window.
pub(super) fn on_shutdown_message(state: &mut super::UiState) {
    state.request_graceful_exit();
}

/// UI-thread entry for `WM_DESTROY`: wake every pending bridge waiter with 503.
pub(super) fn on_wm_destroy() {
    bridge::on_destroy();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn token_validation_enforces_length_and_charset() {
        assert!(valid_token(&"a".repeat(32)));
        assert!(valid_token(&"A-z_09".repeat(20)));
        assert!(!valid_token(&"a".repeat(31)));
        assert!(!valid_token(&"a".repeat(129)));
        assert!(!valid_token(&format!("{} ", "a".repeat(32))));
        assert!(!valid_token(&format!("{}+", "a".repeat(32))));
    }

    #[test]
    fn mutex_names_differ_by_canonical_root_hash() {
        let a = format!(
            "Local\\ClaudeSwitch.TestInstance.{:016x}",
            fnv1a64(br"c:\temp\a")
        );
        let b = format!(
            "Local\\ClaudeSwitch.TestInstance.{:016x}",
            fnv1a64(br"c:\temp\b")
        );
        assert_ne!(a, b);
    }
}

