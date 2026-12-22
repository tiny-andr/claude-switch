//! End-to-end tests for the feature-gated `ClaudeSwitch.exe --test-mode` control surface.
//!
//! Every test runs its own hidden sandbox process with a disposable root under the system
//! temp directory. No test drives real input, moves the cursor, or touches real user data.
#![cfg(all(windows, feature = "test-hooks"))]

use std::env;
use std::fs;
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use claude_switch::autostart;
use claude_switch::model::{AuthMode, ProviderDraft};
use claude_switch::proxy;
use claude_switch::service::AppService;
use serde_json::Value;
use windows_sys::Win32::Foundation::POINT;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GetClassNameW, GetCursorPos, GetForegroundWindow, GetWindowThreadProcessId,
    IsWindowVisible,
};

static NEXT_ID: AtomicU64 = AtomicU64::new(0);
const TOKEN: &str = "test_hook_token_0123456789abcdefABCDEF";

fn free_sandbox_root(tag: &str) -> (PathBuf, PathBuf) {
    let n = NEXT_ID.fetch_add(1, Ordering::Relaxed);
    let dir = env::temp_dir().join(format!(
        "claude-switch-gui-hook-{}-{tag}-{n}",
        std::process::id()
    ));
    let _ = fs::remove_dir_all(&dir);
    let root = dir.join("root");
    fs::create_dir_all(root.join("data")).unwrap();
    fs::create_dir_all(root.join("home").join(".claude")).unwrap();
    fs::create_dir_all(root.join("files")).unwrap();
    fs::create_dir_all(dir.join("profile").join(".claude")).unwrap();
    (dir, root)
}

struct Sandbox {
    dir: PathBuf,
    root: PathBuf,
    token: String,
    port: Option<String>,
}

impl Sandbox {
    fn new(tag: &str) -> Self {
        let (dir, root) = free_sandbox_root(tag);
        Self { dir, root, token: TOKEN.to_string(), port: None }
    }

    fn env_pairs<'a>(&'a self) -> Vec<(&'static str, String)> {
        let profile = self.dir.join("profile");
        vec![
            ("USERPROFILE", profile.display().to_string()),
            ("LOCALAPPDATA", profile.join("local").display().to_string()),
            ("APPDATA", profile.join("appdata").display().to_string()),
            ("HOME", profile.display().to_string()),
            ("XDG_DATA_HOME", profile.join("local").display().to_string()),
        ]
    }

    fn spawn_raw(&self, root: &Path, token: Option<&str>, port: Option<&str>, extra: &[&str]) -> Child {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_ClaudeSwitch"));
        cmd.arg("--test-mode").args(extra);
        for (k, v) in self.env_pairs() {
            cmd.env(k, v);
        }
        cmd.env("CLAUDE_SWITCH_TEST_ROOT", root);
        match token {
            Some(t) => {
                cmd.env("CLAUDE_SWITCH_TEST_TOKEN", t);
            }
            None => {
                cmd.env_remove("CLAUDE_SWITCH_TEST_TOKEN");
            }
        }
        match port {
            Some(p) => {
                cmd.env("CLAUDE_SWITCH_TEST_PORT", p);
            }
            None => {
                cmd.env_remove("CLAUDE_SWITCH_TEST_PORT");
            }
        }
        cmd.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
        cmd.spawn().expect("spawn ClaudeSwitch --test-mode")
    }

    fn spawn(&self) -> Hook {
        let child = self.spawn_raw(
            &self.root,
            Some(&self.token),
            self.port.as_deref(),
            &[],
        );
        Hook {
            child,
            root: self.root.clone(),
            token: self.token.clone(),
            started: Instant::now(),
            killed: false,
        }
    }
}

impl Drop for Sandbox {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.dir);
    }
}

fn wait_child(child: &mut Child, timeout: Duration) -> Option<ExitStatus> {
    let deadline = Instant::now() + timeout;
    loop {
        if let Some(status) = child.try_wait().expect("try_wait child") {
            return Some(status);
        }
        if Instant::now() >= deadline {
            return None;
        }
        thread::sleep(Duration::from_millis(20));
    }
}

struct Hook {
    child: Child,
    root: PathBuf,
    token: String,
    #[allow(dead_code)]
    started: Instant,
    killed: bool,
}

impl Hook {
    fn ready_path(&self) -> PathBuf {
        self.root.join("data").join("test-control.json")
    }

    fn wait_ready(&mut self, timeout: Duration) -> Value {
        let deadline = Instant::now() + timeout;
        loop {
            if let Some(status) = self.child.try_wait().expect("try_wait during ready wait") {
                panic!(
                    "test-mode process exited before writing test-control.json: {status:?}"
                );
            }
            if let Ok(text) = fs::read_to_string(self.ready_path()) {
                if let Ok(value) = serde_json::from_str::<Value>(&text) {
                    return value;
                }
            }
            if Instant::now() >= deadline {
                panic!("ready file timeout: {}", self.ready_path().display());
            }
            thread::sleep(Duration::from_millis(25));
        }
    }

    fn wait_ready_for_pid(&mut self, expected_pid: u32, timeout: Duration) -> Value {
        let deadline = Instant::now() + timeout;
        loop {
            if let Some(status) = self.child.try_wait().expect("try_wait during ready wait") {
                panic!("test-mode process exited before writing fresh ready file: {status:?}");
            }
            if let Ok(text) = fs::read_to_string(self.ready_path()) {
                if let Ok(value) = serde_json::from_str::<Value>(&text) {
                    if value["pid"].as_u64() == Some(expected_pid as u64) {
                        return value;
                    }
                }
            }
            if Instant::now() >= deadline {
                panic!("ready file timeout for pid {expected_pid}");
            }
            thread::sleep(Duration::from_millis(25));
        }
    }

    fn port(&mut self) -> u16 {
        let ready = self.wait_ready(Duration::from_secs(10));
        ready["port"].as_u64().expect("ready port") as u16
    }

    fn http(
        &self,
        port: u16,
        method: &str,
        path: &str,
        token: Option<&str>,
        host: Option<&str>,
        origin: Option<&str>,
        body: Option<&str>,
    ) -> (u16, Value, String) {
        http_call(port, method, path, token, host, origin, body)
    }

    fn get_state(&self, port: u16) -> (u16, Value, String) {
        self.http(port, "GET", "/v1/state", Some(&self.token), None, None, None)
    }

    fn action(&self, port: u16, body: Value) -> (u16, Value, String) {
        let body = body.to_string();
        self.http(port, "POST", "/v1/actions", Some(&self.token), None, None, Some(&body))
    }

    fn click(&self, port: u16, target: &str) -> (u16, Value, String) {
        self.action(
            port,
            serde_json::json!({"schema": 1, "action": "click", "target": target}),
        )
    }

    fn set_text(&self, port: u16, target: &str, value: &str) -> (u16, Value, String) {
        self.action(
            port,
            serde_json::json!({"schema": 1, "action": "set_text", "target": target, "value": value}),
        )
    }

    fn wait_busy_false(&self, port: u16, key: &str, timeout: Duration) -> Value {
        let deadline = Instant::now() + timeout;
        loop {
            let (status, state, _) = self.get_state(port);
            assert_eq!(status, 200, "state during busy wait: {state}");
            if state["busy"][key] != true {
                return state;
            }
            if Instant::now() >= deadline {
                panic!("busy.{key} stayed true: {state}");
            }
            thread::sleep(Duration::from_millis(25));
        }
    }

    fn wait_exit(&mut self, timeout: Duration) -> Option<ExitStatus> {
        let status = wait_child(&mut self.child, timeout);
        if status.is_some() {
            self.killed = true;
        }
        status
    }

    fn kill(&mut self) -> ExitStatus {
        let _ = self.child.kill();
        let status = self.child.wait().expect("wait after kill");
        self.killed = true;
        status
    }
}

impl Drop for Hook {
    fn drop(&mut self) {
        if !self.killed {
            if let Ok(None) = self.child.try_wait() {
                let _ = self.child.kill();
                let _ = self.child.wait();
            }
        }
    }
}

fn http_call(
    port: u16,
    method: &str,
    path: &str,
    token: Option<&str>,
    host: Option<&str>,
    origin: Option<&str>,
    body: Option<&str>,
) -> (u16, Value, String) {
    let mut stream = TcpStream::connect_timeout(
        &SocketAddr::from(([127, 0, 0, 1], port)),
        Duration::from_secs(2),
    )
    .expect("connect loopback control port");
    stream.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
    stream.set_write_timeout(Some(Duration::from_secs(5))).unwrap();
    let host = host.map(str::to_string).unwrap_or_else(|| format!("127.0.0.1:{port}"));
    let mut req = format!("{method} {path} HTTP/1.1\r\nHost: {host}\r\n");
    if let Some(t) = token {
        req.push_str(&format!("Authorization: Bearer {t}\r\n"));
    }
    if let Some(o) = origin {
        req.push_str(&format!("Origin: {o}\r\n"));
    }
    if let Some(b) = body {
        req.push_str(&format!("Content-Length: {}\r\n", b.len()));
    }
    req.push_str("\r\n");
    let _ = stream.write_all(req.as_bytes());
    if let Some(b) = body {
        // Oversize requests may be rejected (413) before the whole body is sent.
        let _ = stream.write_all(b.as_bytes());
    }
    let _ = stream.flush();
    let mut raw = Vec::new();
    let mut buf = [0u8; 4096];
    loop {
        match stream.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => raw.extend_from_slice(&buf[..n]),
            Err(err) if err.kind() == std::io::ErrorKind::WouldBlock => break,
            Err(err)
                if matches!(
                    err.kind(),
                    std::io::ErrorKind::ConnectionReset | std::io::ErrorKind::ConnectionAborted
                ) =>
            {
                // Oversize requests can be answered with 413 and an immediate close while
                // the client is still sending; treat the reset as end-of-response.
                break;
            }
            Err(err) => panic!("read response: {err}"),
        }
    }
    let text = String::from_utf8_lossy(&raw).into_owned();
    let (head, body_text) = text.split_once("\r\n\r\n").expect("HTTP head terminator");
    let status_line = head.lines().next().unwrap_or("");
    let status: u16 = status_line
        .split_whitespace()
        .nth(1)
        .and_then(|s| s.parse().ok())
        .unwrap_or_else(|| panic!("bad status line: {status_line:?} full={text:?}"));
    let value: Value = serde_json::from_str(body_text.trim())
        .unwrap_or_else(|e| panic!("response body is not one JSON object ({e}): {body_text:?}"));
    (status, value, text)
}

fn find_main_window(pid: u32) -> Option<(usize, bool)> {
    use windows_sys::Win32::Foundation::{HWND, LPARAM};
    struct Search {
        pid: u32,
        found: Option<(usize, bool)>,
    }
    #[allow(unsafe_op_in_unsafe_fn)]
    unsafe extern "system" fn callback(hwnd: HWND, lparam: LPARAM) -> i32 {
        let search = &mut *(lparam as *mut Search);
        let mut wpid = 0u32;
        GetWindowThreadProcessId(hwnd, &mut wpid);
        if wpid == search.pid {
            let mut class = [0u16; 128];
            let n = GetClassNameW(hwnd, class.as_mut_ptr(), class.len() as i32);
            if n > 0 {
                let name = String::from_utf16_lossy(&class[..n as usize]);
                if name == "ClaudeSwitch.Ui.Main" {
                    search.found = Some((hwnd as usize, IsWindowVisible(hwnd) != 0));
                    return 0;
                }
            }
        }
        1
    }
    let mut search = Search { pid, found: None };
    unsafe {
        EnumWindows(Some(callback), &mut search as *mut Search as LPARAM);
    }
    search.found
}

#[test]
fn starts_hidden_on_loopback_with_auth_and_ready_file() {
    let sandbox = Sandbox::new("start-hidden");
    let mut hook = sandbox.spawn();
    let ready = hook.wait_ready(Duration::from_secs(10));
    let port = ready["port"].as_u64().expect("port") as u16;
    let pid = ready["pid"].as_u64().expect("pid") as u32;
    assert_eq!(ready["schema"], 1);
    assert_eq!(pid, hook.child.id());
    let file_text = fs::read_to_string(hook.ready_path()).unwrap();
    assert!(!file_text.contains(&hook.token), "ready file must never contain the token");

    // Loopback listener is reachable.
    TcpStream::connect_timeout(
        &SocketAddr::from(([127, 0, 0, 1], port)),
        Duration::from_secs(2),
    )
    .expect("control listener reachable on loopback");

    // No token -> 401 structured error.
    let (status, value, _) = hook.http(port, "GET", "/v1/health", None, None, None, None);
    assert_eq!(status, 401);
    assert_eq!(value["ok"], false);
    assert_eq!(value["schema"], 1);
    assert_eq!(value["error"]["code"], "E_UNAUTHORIZED");

    // Wrong token -> 401.
    let wrong = "wrong_token_0123456789abcdefghijklmnopqrstuvwxyz";
    let (status, value, _) = hook.http(port, "GET", "/v1/health", Some(wrong), None, None, None);
    assert_eq!(status, 401);
    assert_eq!(value["error"]["code"], "E_UNAUTHORIZED");

    // Correct token -> health envelope.
    let (status, value, _) =
        hook.http(port, "GET", "/v1/health", Some(&hook.token), None, None, None);
    assert_eq!(status, 200, "health response: {value}");
    assert_eq!(value["ok"], true);
    assert_eq!(value["schema"], 1);
    assert_eq!(value["mode"], "test");
    assert_eq!(value["pid"], pid);

    // Origin -> 403.
    let (status, value, _) = hook.http(
        port,
        "GET",
        "/v1/health",
        Some(&hook.token),
        None,
        Some("http://example.invalid"),
        None,
    );
    assert_eq!(status, 403);
    assert_eq!(value["error"]["code"], "E_FORBIDDEN");

    // Mismatched Host -> 403.
    let (status, value, _) = hook.http(
        port,
        "GET",
        "/v1/health",
        Some(&hook.token),
        Some("evil.invalid"),
        None,
        None,
    );
    assert_eq!(status, 403);
    assert_eq!(value["error"]["code"], "E_FORBIDDEN");

    // The GUI window exists but is never shown.
    let (_, visible) = find_main_window(pid).expect("ClaudeSwitch.Ui.Main window created");
    assert!(!visible, "test-mode window must remain hidden");
}

#[test]
fn rejects_bad_root_port_and_token_before_launch() {
    let sandbox = Sandbox::new("bad-env");
    let fresh = || {
        let root = sandbox.root.clone();
        root
    };
    let token31 = "a".repeat(31);
    let token_space = format!("bad token {}", "x".repeat(30));
    let token129 = "b".repeat(129);
    let missing_root = sandbox.root.join("does-not-exist");
    let parent_escape = sandbox.root.join("..").join("..");
    let cases: Vec<(&str, PathBuf, Option<&str>, Option<&str>)> = vec![
        ("missing root", missing_root, Some(TOKEN), None),
        ("drive root", PathBuf::from("C:\\"), Some(TOKEN), None),
        ("escape root", parent_escape, Some(TOKEN), None),
        ("port 80", fresh(), Some(TOKEN), Some("80")),
        ("port abc", fresh(), Some(TOKEN), Some("abc")),
        ("token 31", fresh(), Some(token31.as_str()), None),
        ("token space", fresh(), Some(token_space.as_str()), None),
        ("token 129", fresh(), Some(token129.as_str()), None),
    ];
    for (label, root, token, port) in cases {
        let mut child = sandbox.spawn_raw(&root, token, port, &[]);
        let status = wait_child(&mut child, Duration::from_secs(5));
        if status.is_none() {
            let _ = child.kill();
            let _ = child.wait();
        }
        let code = status.and_then(|s| s.code());
        assert!(
            code == Some(2) || code == Some(4),
            "case {label}: expected exit 2 or 4, got {code:?}"
        );
        assert!(
            !sandbox.root.join("data").join("test-control.json").exists(),
            "case {label}: rejected launch must not create the ready file"
        );
    }
}

fn seed_provider(sandbox: &Sandbox, name: &str, key: &str) {
    let settings = sandbox.root.join("home").join(".claude").join("settings.json");
    let vault = sandbox.root.join("data").join("state.dat");
    let claude_json = sandbox.root.join("home").join(".claude.json");
    let mut service =
        AppService::with_paths_and_claude_config(settings, vault, claude_json).unwrap();
    service
        .save_provider(
            None,
            ProviderDraft {
                name: name.to_string(),
                base_url: "https://api.example.invalid/anthropic".to_string(),
                models_url: String::new(),
                auth: AuthMode::Bearer,
                api_key: key.to_string(),
                models: vec!["m-1".to_string()],
            },
        )
        .unwrap();
}

fn find_control<'a>(state: &'a Value, id: &str) -> Option<&'a Value> {
    state["controls"]
        .as_array()?
        .iter()
        .find(|c| c["id"].as_str() == Some(id))
}

fn find_field<'a>(state: &'a Value, id: &str) -> Option<&'a Value> {
    state["fields"]
        .as_array()?
        .iter()
        .find(|f| f["id"].as_str() == Some(id))
}

#[test]
fn state_endpoint_reports_semantic_main_controls_without_secrets() {
    let sandbox = Sandbox::new("state-main");
    let fake_key = "test-hook-not-real-key-0123456789abcdef";
    seed_provider(&sandbox, "Work", fake_key);
    let mut hook = sandbox.spawn();
    let port = hook.port();
    let (status, state, raw) = hook.get_state(port);
    assert_eq!(status, 200, "state response: {state}");
    assert_eq!(state["ok"], true);
    assert_eq!(state["schema"], 1);
    assert_eq!(state["page"], "main");
    assert_eq!(state["seq"], 0);
    let controls = state["controls"].as_array().expect("controls array");
    for id in ["main.add", "main.settings", "main.tools", "main.provider.0"] {
        assert!(
            controls.iter().any(|c| c["id"] == id),
            "missing control {id} in {controls:?}"
        );
    }
    let row = find_control(&state, "main.provider.0").unwrap();
    assert_eq!(row["role"], "row");
    assert_eq!(row["enabled"], true);
    assert_eq!(row["selected"], true);
    assert_eq!(row["label"], "Work");
    assert!(!raw.contains(fake_key), "state leaked the fake API key");
    assert!(!raw.contains("api_key"), "state exposed an api_key field");
    let fields = state["fields"].as_array().expect("fields array");
    for field in fields {
        if field["sensitive"] == true {
            assert!(field["value"].is_null(), "sensitive field leaked a value: {field}");
            assert!(!raw.contains(fake_key));
        }
    }
}

#[test]
fn unknown_route_and_bad_schema_return_structured_errors() {
    let sandbox = Sandbox::new("errors");
    let mut hook = sandbox.spawn();
    let port = hook.port();

    let (status, value, _) =
        hook.http(port, "GET", "/v1/nope", Some(&hook.token), None, None, None);
    assert_eq!(status, 404);
    assert_eq!(value["ok"], false);
    assert_eq!(value["schema"], 1);
    assert_eq!(value["error"]["code"], "E_NOT_FOUND");

    let (status, value, _) = hook.action(port, serde_json::json!({"schema": 2, "action": "click", "target": "main.add"}));
    assert_eq!(status, 400);
    assert_eq!(value["ok"], false);
    assert_eq!(value["schema"], 1);
    assert_eq!(value["error"]["code"], "E_BAD_REQUEST");

    let (status, value, _) =
        hook.http(port, "POST", "/v1/state", Some(&hook.token), None, None, Some("{}"));
    assert_eq!(status, 405);
    assert_eq!(value["schema"], 1);
    assert_eq!(value["error"]["code"], "E_METHOD_NOT_ALLOWED");
}

fn current_cursor() -> (i32, i32) {
    let mut pt = POINT { x: 0, y: 0 };
    let ok = unsafe { GetCursorPos(&mut pt) };
    assert_ne!(ok, 0, "GetCursorPos failed");
    (pt.x, pt.y)
}

fn current_foreground() -> usize {
    unsafe { GetForegroundWindow() as usize }
}

#[test]
fn semantic_click_opens_editor_without_focus_or_cursor_change() {
    let sandbox = Sandbox::new("click-editor");
    let fg_before = current_foreground();
    let cursor_before = current_cursor();
    let mut hook = sandbox.spawn();
    let port = hook.port();

    let (status, value, _) =
        hook.action(port, serde_json::json!({"schema": 1, "action": "click", "target": "main.add"}));
    assert_eq!(status, 200, "click main.add: {value}");
    assert_eq!(value["ok"], true);
    assert_eq!(value["schema"], 1);
    assert_eq!(value["seq"], 1);
    assert_eq!(value["action"], "click");
    assert_eq!(value["target"], "main.add");

    let (status, state, raw) = hook.get_state(port);
    assert_eq!(status, 200);
    assert_eq!(state["page"], "edit");
    assert_eq!(state["seq"], 1);
    let name = find_field(&state, "editor.field.name").expect("editor.field.name listed");
    assert_eq!(name["value"], "");
    assert_eq!(name["sensitive"], false);
    assert_eq!(name["enabled"], true);
    let key = find_field(&state, "editor.field.key").expect("editor.field.key listed");
    assert_eq!(key["value"], Value::Null);
    assert_eq!(key["sensitive"], true);
    assert_eq!(key["filled"], false);
    assert!(!raw.contains("api_key"));

    assert_eq!(current_foreground(), fg_before, "foreground window must not change");
    assert_eq!(current_cursor(), cursor_before, "cursor position must not change");
    let pid = hook.child.id();
    let (_, visible) = find_main_window(pid).expect("main window exists");
    assert!(!visible, "test-mode window must stay hidden");

    let (status, value, _) =
        hook.action(port, serde_json::json!({"schema": 1, "action": "click", "target": "editor.cancel"}));
    assert_eq!(status, 200, "click editor.cancel: {value}");
    assert_eq!(value["seq"], 2);
    let (status, state, _) = hook.get_state(port);
    assert_eq!(status, 200);
    assert_eq!(state["page"], "main");
}

#[test]
fn click_rejects_disabled_missing_and_blocked_targets_fail_closed() {
    let sandbox = Sandbox::new("click-reject");
    let startup_before = autostart::status().expect("read startup status before");
    let mut hook = sandbox.spawn();
    let port = hook.port();
    let (_, state_before, _) = hook.get_state(port);
    let apply_control = find_control(&state_before, "main.apply").cloned();
    let (status, value, _) =
        hook.action(port, serde_json::json!({"schema": 1, "action": "click", "target": "main.apply"}));
    assert_eq!(status, 409, "disabled apply: {value}");
    assert_eq!(value["error"]["code"], "E_TARGET_UNAVAILABLE");
    let expected_detail = match &apply_control {
        Some(c) if c["enabled"] == false => "disabled",
        Some(_) => "missing",
        None => "missing",
    };
    assert_eq!(value["error"]["detail"], expected_detail);

    let (status, value, _) =
        hook.action(port, serde_json::json!({"schema": 1, "action": "click", "target": "no.such.control"}));
    assert_eq!(status, 409);
    assert_eq!(value["error"]["code"], "E_TEST_BLOCKED");
    assert_eq!(value["error"]["detail"], "not_allowed");

    let (status, value, _) =
        hook.action(port, serde_json::json!({"schema": 1, "action": "click", "target": "main.settings"}));
    assert_eq!(status, 200, "open settings: {value}");
    let (_, state, _) = hook.get_state(port);
    assert_eq!(state["flags"]["settings_open"], true);
    let (status, value, _) =
        hook.action(port, serde_json::json!({"schema": 1, "action": "click", "target": "settings.autostart"}));
    assert_eq!(status, 409, "blocked autostart: {value}");
    assert_eq!(value["error"]["code"], "E_TEST_BLOCKED");
    assert_eq!(value["error"]["detail"], "autostart");
    let startup_after = autostart::status().expect("read startup status after");
    assert_eq!(startup_before, startup_after, "blocked autostart must not touch HKCU Run");
    let (_, state_after, _) = hook.get_state(port);
    assert!(state_after["status"]["toast"].is_null(), "blocked click must not change UI toast");
}

#[test]
fn repeated_provider_row_clicks_do_not_trigger_double_click_edit() {
    let sandbox = Sandbox::new("no-double-click");
    seed_provider(&sandbox, "Work", "test-hook-fake-key-work-0123456789");
    seed_provider(&sandbox, "Home", "test-hook-fake-key-home-0123456789");
    let mut hook = sandbox.spawn();
    let port = hook.port();
    let (_, state, _) = hook.get_state(port);
    assert_eq!(state["page"], "main");
    assert!(find_control(&state, "main.provider.1").is_some());
    for attempt in 0..2 {
        let (status, value, _) = hook
            .action(port, serde_json::json!({"schema": 1, "action": "click", "target": "main.provider.1"}));
        assert_eq!(status, 200, "row click #{attempt}: {value}");
    }
    let (_, state, _) = hook.get_state(port);
    assert_eq!(state["page"], "main", "two rapid row clicks must stay on main page");
    let row1 = find_control(&state, "main.provider.1").unwrap();
    assert_eq!(row1["selected"], true);
    let row0 = find_control(&state, "main.provider.0").unwrap();
    assert_eq!(row0["selected"], false);
}

#[test]
fn set_text_fills_editor_fields_and_never_echoes_secrets() {
    let sandbox = Sandbox::new("set-text-editor");
    let fake_key = "test-hook-fake-key-0123456789";
    let mut hook = sandbox.spawn();
    let port = hook.port();
    let (status, value, _) =
        hook.action(port, serde_json::json!({"schema": 1, "action": "click", "target": "main.add"}));
    assert_eq!(status, 200, "open editor: {value}");

    let mut expected_seq = 1u64;
    for (target, text) in [
        ("editor.field.name", "Work"),
        ("editor.field.base_url", "http://127.0.0.1:9/anthropic"),
        ("editor.field.models", "m-a,m-b"),
        ("editor.field.key", fake_key),
    ] {
        expected_seq += 1;
        let (status, value, raw) = hook.action(
            port,
            serde_json::json!({"schema": 1, "action": "set_text", "target": target, "value": text}),
        );
        assert_eq!(status, 200, "set_text {target}: {value}");
        assert_eq!(value["ok"], true);
        assert_eq!(value["schema"], 1);
        assert_eq!(value["seq"], expected_seq);
        assert_eq!(value["action"], "set_text");
        assert_eq!(value["target"], target);
        assert_eq!(value["filled"], true);
        assert!(!raw.contains(fake_key), "set_text response echoed the secret");
    }

    let (status, state, raw_state) = hook.get_state(port);
    assert_eq!(status, 200);
    assert_eq!(find_field(&state, "editor.field.name").unwrap()["value"], "Work");
    assert_eq!(
        find_field(&state, "editor.field.base_url").unwrap()["value"],
        "http://127.0.0.1:9/anthropic"
    );
    assert_eq!(find_field(&state, "editor.field.models").unwrap()["value"], "m-a,m-b");
    let key = find_field(&state, "editor.field.key").unwrap();
    assert_eq!(key["value"], Value::Null);
    assert_eq!(key["sensitive"], true);
    assert_eq!(key["filled"], true);
    assert!(!raw_state.contains(fake_key), "state leaked the fake API key");
    let ready_text = fs::read_to_string(hook.ready_path()).unwrap();
    assert!(!ready_text.contains(fake_key));
    if let Ok(log_text) = fs::read_to_string(sandbox.root.join("data").join("claude-switch.log")) {
        assert!(!log_text.contains(fake_key), "log leaked the fake API key");
    }

    let (status, value, _) =
        hook.action(port, serde_json::json!({"schema": 1, "action": "click", "target": "editor.save"}));
    assert_eq!(status, 200, "save provider: {value}");
    let (status, state, raw_state) = hook.get_state(port);
    assert_eq!(status, 200);
    assert_eq!(state["page"], "main");
    let row = find_control(&state, "main.provider.0").expect("saved provider row");
    assert_eq!(row["label"], "Work");
    assert!(!raw_state.contains(fake_key));
    assert!(sandbox.root.join("data").join("state.dat").exists(), "vault must be written in sandbox");
    assert!(
        !sandbox.root.join("home").join(".claude").join("settings.json").exists(),
        "saving a provider must not write the Claude settings file"
    );
}

#[test]
fn set_text_settings_proxy_fields_sync_and_persist() {
    let sandbox = Sandbox::new("set-text-proxy");
    let fake_pass = "test-hook-fake-pass";
    let mut hook = sandbox.spawn();
    let port = hook.port();
    let (status, value, _) =
        hook.action(port, serde_json::json!({"schema": 1, "action": "click", "target": "main.settings"}));
    assert_eq!(status, 200, "open settings: {value}");
    // Enable the sandbox proxy switch first so the detail fields are visible/enabled like production.
    let (status, value, _) =
        hook.action(port, serde_json::json!({"schema": 1, "action": "click", "target": "settings.proxy.toggle"}));
    assert_eq!(status, 200, "enable proxy: {value}");

    for (target, text) in [
        ("settings.proxy.host", "127.0.0.1"),
        ("settings.proxy.port", "18080"),
        ("settings.proxy.pass", fake_pass),
    ] {
        let (status, value, raw) = hook.action(
            port,
            serde_json::json!({"schema": 1, "action": "set_text", "target": target, "value": text}),
        );
        assert_eq!(status, 200, "set_text {target}: {value}");
        assert!(!raw.contains(fake_pass), "proxy set_text response leaked password");
    }
    let (status, state, raw_state) = hook.get_state(port);
    assert_eq!(status, 200);
    assert_eq!(find_field(&state, "settings.proxy.host").unwrap()["value"], "127.0.0.1");
    assert_eq!(find_field(&state, "settings.proxy.port").unwrap()["value"], "18080");
    let pass = find_field(&state, "settings.proxy.pass").unwrap();
    assert_eq!(pass["value"], Value::Null);
    assert_eq!(pass["sensitive"], true);
    assert_eq!(pass["filled"], true);
    assert!(!raw_state.contains(fake_pass), "state leaked the proxy password");

    let (status, value, _) =
        hook.action(port, serde_json::json!({"schema": 1, "action": "click", "target": "settings.close"}));
    assert_eq!(status, 200, "close settings: {value}");
    let proxy_path = sandbox.root.join("data").join("proxy.dat");
    assert!(proxy_path.exists(), "proxy.dat must be persisted in sandbox");
    let saved = proxy::load_proxy(&proxy_path).unwrap().expect("saved proxy config");
    assert_eq!(saved.host, "127.0.0.1");
    assert_eq!(saved.port, 18080);
    assert_eq!(saved.password, fake_pass);
    if let Ok(log_text) = fs::read_to_string(sandbox.root.join("data").join("claude-switch.log")) {
        assert!(!log_text.contains(fake_pass), "log leaked the proxy password");
    }
}

#[test]
fn set_text_rejects_oversize_missing_and_readonly() {
    let sandbox = Sandbox::new("set-text-invalid");
    let mut hook = sandbox.spawn();
    let port = hook.port();
    let (status, value, _) =
        hook.action(port, serde_json::json!({"schema": 1, "action": "click", "target": "main.add"}));
    assert_eq!(status, 200, "open editor: {value}");

    let huge = "a".repeat(65537);
    let (status, value, _) = hook.action(
        port,
        serde_json::json!({"schema": 1, "action": "set_text", "target": "editor.field.key", "value": huge}),
    );
    assert_eq!(status, 422, "oversize value: {value}");
    assert_eq!(value["error"]["code"], "E_INVALID_VALUE");

    let (status, value, _) = hook.action(
        port,
        serde_json::json!({"schema": 1, "action": "set_text", "target": "editor.field.key", "value": "bad\u{0000}value"}),
    );
    assert_eq!(status, 422, "NUL value: {value}");
    assert_eq!(value["error"]["code"], "E_INVALID_VALUE");

    let (status, value, _) = hook.action(
        port,
        serde_json::json!({"schema": 1, "action": "set_text", "target": "no.such.field", "value": "x"}),
    );
    assert_eq!(status, 409, "unknown field: {value}");
    assert_eq!(value["error"]["code"], "E_TEST_BLOCKED");
    assert_eq!(value["error"]["detail"], "not_allowed");

    let (status, value, _) = hook.action(
        port,
        serde_json::json!({"schema": 1, "action": "set_text", "target": "tools.reader.text", "value": "x"}),
    );
    assert_eq!(status, 409, "reader field while closed: {value}");
    assert_eq!(value["error"]["code"], "E_TARGET_UNAVAILABLE");
    assert_eq!(value["error"]["detail"], "missing");

    let (status, value, _) = hook.action(
        port,
        serde_json::json!({"schema": 1, "action": "set_text", "target": "editor.field.key", "value": 123}),
    );
    assert_eq!(status, 422, "non-string value: {value}");
    assert_eq!(value["error"]["code"], "E_INVALID_VALUE");
}

#[test]
fn ui_journey_add_edit_delete_and_modal_intent() {
    let sandbox = Sandbox::new("ui-journey");
    let fg_before = current_foreground();
    let cursor_before = current_cursor();
    let mut hook = sandbox.spawn();
    let port = hook.port();

    // Add a provider through the editor.
    let (status, value, _) = hook.click(port, "main.add");
    assert_eq!(status, 200, "main.add: {value}");
    for (target, text) in [
        ("editor.field.name", "Work"),
        ("editor.field.base_url", "http://127.0.0.1:9/anthropic"),
        ("editor.field.models", "m-a"),
        ("editor.field.key", "test-hook-fake-key-1"),
    ] {
        let (status, value, _) = hook.set_text(port, target, text);
        assert_eq!(status, 200, "set_text {target}: {value}");
    }
    let (status, value, _) = hook.click(port, "editor.save");
    assert_eq!(status, 200, "editor.save: {value}");
    let (_, state, _) = hook.get_state(port);
    assert_eq!(state["page"], "main");
    assert_eq!(find_control(&state, "main.provider.0").unwrap()["label"], "Work");

    // Edit the provider.
    let (status, value, _) = hook.click(port, "main.provider.0");
    assert_eq!(status, 200, "select provider: {value}");
    let (status, value, _) = hook.click(port, "main.edit");
    assert_eq!(status, 200, "main.edit: {value}");
    let (_, state, _) = hook.get_state(port);
    assert_eq!(state["page"], "edit");
    assert_eq!(find_field(&state, "editor.field.name").unwrap()["value"], "Work");
    assert_eq!(find_field(&state, "editor.field.key").unwrap()["filled"], true);

    let (status, value, _) = hook.set_text(port, "editor.field.name", "Work 2");
    assert_eq!(status, 200, "rename: {value}");
    let (status, value, _) = hook.set_text(port, "editor.field.key", "test-hook-fake-key-2");
    assert_eq!(status, 200, "replace key: {value}");
    let (status, value, _) = hook.click(port, "editor.save");
    assert_eq!(status, 200, "save edit: {value}");
    let (_, state, _) = hook.get_state(port);
    assert_eq!(state["page"], "main");
    assert_eq!(find_control(&state, "main.provider.0").unwrap()["label"], "Work 2");

    // Delete confirmation: cancel first, then confirm.
    let (status, value, _) = hook.click(port, "main.delete");
    assert_eq!(status, 200, "main.delete: {value}");
    let (_, state, _) = hook.get_state(port);
    assert_eq!(state["modal"]["kind"], "delete_provider");
    assert_eq!(state["modal"]["buttons"][0]["intent"], "cancel");
    assert_eq!(state["modal"]["buttons"][1]["intent"], "confirm");
    assert_eq!(state["flags"]["modal_open"], true);
    let (status, value, _) = hook.click(port, "modal.button.0");
    assert_eq!(status, 200, "modal cancel: {value}");
    let (_, state, _) = hook.get_state(port);
    assert_eq!(state["modal"], Value::Null);
    assert_eq!(find_control(&state, "main.provider.0").unwrap()["label"], "Work 2");

    let (status, value, _) = hook.click(port, "main.delete");
    assert_eq!(status, 200, "delete again: {value}");
    let (status, value, _) = hook.click(port, "modal.button.1");
    assert_eq!(status, 200, "modal confirm: {value}");
    let (_, state, _) = hook.get_state(port);
    assert_eq!(state["modal"], Value::Null);
    assert!(find_control(&state, "main.provider.0").is_none(), "provider row must be deleted");

    assert_eq!(current_foreground(), fg_before, "foreground changed during UI journey");
    assert_eq!(current_cursor(), cursor_before, "cursor moved during UI journey");
    let (_, visible) = find_main_window(hook.child.id()).expect("main window exists");
    assert!(!visible);
}

fn spawn_mock_401_server() -> (u16, std::sync::Arc<std::sync::atomic::AtomicBool>, thread::JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind mock models server");
    let port = listener.local_addr().unwrap().port();
    listener.set_nonblocking(true).unwrap();
    let stop = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let stop_thread = std::sync::Arc::clone(&stop);
    let handle = thread::spawn(move || {
        while !stop_thread.load(Ordering::SeqCst) {
            match listener.accept() {
                Ok((mut stream, _)) => {
                    let mut buf = [0u8; 4096];
                    let _ = stream.read(&mut buf);
                    let body = r#"{"type":"error","error":{"type":"authentication_error","message":"invalid x-api-key"}}"#;
                    let resp = format!(
                        "HTTP/1.1 401 Unauthorized\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                        body.len(),
                        body
                    );
                    let _ = stream.write_all(resp.as_bytes());
                    let _ = stream.flush();
                }
                Err(err) if err.kind() == std::io::ErrorKind::WouldBlock => {
                    thread::sleep(Duration::from_millis(10));
                }
                Err(_) => break,
            }
        }
    });
    (port, stop, handle)
}

#[test]
fn dangerous_actions_are_blocked_without_side_effects() {
    let sandbox = Sandbox::new("dangerous");
    seed_provider(&sandbox, "Work", "test-hook-fake-key-work-0123456789");
    let fake_pass = "test-hook-fake-pass";
    let startup_before = autostart::status().expect("startup status before");
    let root_parent_before: Vec<String> = fs::read_dir(&sandbox.dir)
        .unwrap()
        .filter_map(|e| e.ok())
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect();
    let foreign_file = sandbox.dir.join("escape.json");
    let inside_dir = sandbox.root.join("files");
    let inside_file = inside_dir.join("out.zip");
    let mut hook = sandbox.spawn();
    let port = hook.port();

    // Blocked settings controls.
    let (status, value, _) = hook.click(port, "main.settings");
    assert_eq!(status, 200, "main.settings: {value}");
    let (status, value, _) = hook.click(port, "settings.autostart");
    assert_eq!(status, 409);
    assert_eq!(value["error"]["code"], "E_TEST_BLOCKED");
    assert_eq!(value["error"]["detail"], "autostart");
    let (status, value, _) = hook.click(port, "settings.update");
    assert_eq!(status, 409);
    assert_eq!(value["error"]["code"], "E_TEST_BLOCKED");
    assert_eq!(value["error"]["detail"], "update");
    let (status, value, _) = hook.click(port, "settings.proxy.toggle");
    assert_eq!(status, 200, "enable proxy switch: {value}");
    let (status, value, _) = hook.click(port, "settings.proxy.test");
    assert_eq!(status, 409);
    assert_eq!(value["error"]["code"], "E_TEST_BLOCKED");
    assert_eq!(value["error"]["detail"], "network");
    let (status, value, _) = hook.click(port, "settings.close");
    assert_eq!(status, 200, "settings.close: {value}");

    // Tools: installer install blocked, browse dialogs blocked, outside-sandbox export blocked.
    let (status, value, _) = hook.click(port, "main.tools");
    assert_eq!(status, 200, "main.tools: {value}");
    let state = hook.wait_busy_false(port, "tools", Duration::from_secs(5));
    assert_eq!(state["flags"]["tools_open"], true);
    let (status, value, _) = hook.click(port, "tools.primary");
    assert_eq!(status, 409, "tools.primary: {value}");
    assert_eq!(value["error"]["code"], "E_TEST_BLOCKED");
    assert_eq!(value["error"]["detail"], "install");

    let (status, value, _) = hook.click(port, "tools.item.2");
    assert_eq!(status, 200, "tools.item.2: {value}");
    let (status, value, _) = hook.click(port, "tools.export.browse");
    assert_eq!(status, 409);
    assert_eq!(value["error"]["code"], "E_TEST_BLOCKED");
    assert_eq!(value["error"]["detail"], "file_dialog");
    let (status, value, _) = hook.click(port, "tools.export.mode.import");
    assert_eq!(status, 200, "mode import: {value}");
    let (status, value, _) = hook.click(port, "tools.export.browse");
    assert_eq!(status, 409);
    assert_eq!(value["error"]["code"], "E_TEST_BLOCKED");
    assert_eq!(value["error"]["detail"], "file_dialog");
    let (status, value, _) = hook.click(port, "tools.export.mode.export");
    assert_eq!(status, 200, "mode export: {value}");

    let outside = foreign_file.display().to_string();
    let (status, value, _) = hook.set_text(port, "tools.export.path", &outside);
    assert_eq!(status, 200, "set outside path: {value}");
    let (status, value, _) = hook.click(port, "tools.export.submit");
    assert_eq!(status, 409, "outside submit: {value}");
    assert_eq!(value["error"]["code"], "E_TEST_BLOCKED");
    assert_eq!(value["error"]["detail"], "outside_sandbox");
    assert!(!foreign_file.exists(), "outside sandbox path must never be created");

    let inside = inside_file.display().to_string();
    let (status, value, _) = hook.set_text(port, "tools.export.path", &inside);
    assert_eq!(status, 200, "set inside path: {value}");
    let (status, value, _) = hook.set_text(port, "tools.export.password", fake_pass);
    assert_eq!(status, 200, "set export password: {value}");
    let (status, value, _) = hook.click(port, "tools.export.submit");
    assert_eq!(status, 200, "inside submit: {value}");
    let _state = hook.wait_busy_false(port, "transfer", Duration::from_secs(5));
    let bytes = fs::read(&inside_file).expect("export archive written inside sandbox files");
    assert!(bytes.len() > 4 && &bytes[..4] == b"PK\x03\x04", "export must be a ZIP archive");
    let root_parent_after: Vec<String> = fs::read_dir(&sandbox.dir)
        .unwrap()
        .filter_map(|e| e.ok())
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect();
    let mut before_sorted = root_parent_before;
    let mut after_sorted = root_parent_after;
    before_sorted.sort();
    after_sorted.sort();
    assert_eq!(before_sorted, after_sorted, "no new files outside sandbox root");

    let startup_after = autostart::status().expect("startup status after");
    assert_eq!(startup_before, startup_after, "HKCU Run must stay untouched");

    // Fetch: non-loopback blocked; loopback mock allowed to run in background.
    let (status, value, _) = hook.click(port, "tools.close");
    assert_eq!(status, 200, "tools.close: {value}");
    let (status, value, _) = hook.click(port, "main.provider.0");
    assert_eq!(status, 200, "select provider: {value}");
    let (status, value, _) = hook.click(port, "main.edit");
    assert_eq!(status, 200, "main.edit: {value}");
    let (status, value, _) = hook.click(port, "editor.fetch");
    assert_eq!(status, 409, "fetch external: {value}");
    assert_eq!(value["error"]["code"], "E_TEST_BLOCKED");
    assert_eq!(value["error"]["detail"], "network");

    let (mock_port, mock_stop, mock_handle) = spawn_mock_401_server();
    let mock_url = format!("http://127.0.0.1:{mock_port}/anthropic");
    let (status, value, _) = hook.set_text(port, "editor.field.base_url", &mock_url);
    assert_eq!(status, 200, "set loopback base_url: {value}");
    let (status, value, _) = hook.click(port, "editor.fetch");
    assert_eq!(status, 200, "fetch loopback: {value}");
    let state = hook.wait_busy_false(port, "fetching", Duration::from_secs(5));
    assert!(!state["status"]["fetch"].is_null(), "fetch status must be reported: {state}");
    mock_stop.store(true, Ordering::SeqCst);
    let _ = mock_handle.join();

    if let Ok(log_text) = fs::read_to_string(sandbox.root.join("data").join("claude-switch.log")) {
        assert!(!log_text.contains(fake_pass), "log leaked the export password");
    }
}

#[test]
fn reader_controls_are_visible_masked_and_read_only() {
    let sandbox = Sandbox::new("reader");
    let settings = sandbox.root.join("home").join(".claude").join("settings.json");
    fs::write(&settings, "{\"env\":{\"ANTHROPIC_MODEL\":\"claude-reader-test\"}}\n").unwrap();
    let mut hook = sandbox.spawn();
    let port = hook.port();
    let (status, value, _) = hook.click(port, "main.tools");
    assert_eq!(status, 200, "main.tools: {value}");
    let _state = hook.wait_busy_false(port, "tools", Duration::from_secs(5));
    let (status, value, _) = hook.click(port, "tools.item.1");
    assert_eq!(status, 200, "tools.item.1: {value}");
    let (status, value, _) = hook.click(port, "tools.inject.viewer");
    assert_eq!(status, 200, "tools.inject.viewer: {value}");
    let (status, state, raw) = hook.get_state(port);
    assert_eq!(status, 200);
    assert_eq!(state["flags"]["reader_open"], true);
    assert!(find_control(&state, "tools.reader.copy_all").is_some(), "reader copy control: {state}");
    assert!(find_control(&state, "tools.reader.close").is_some(), "reader close control: {state}");
    let text = find_field(&state, "tools.reader.text").expect("reader field");
    assert_eq!(text["value"], Value::Null);
    assert_eq!(text["sensitive"], true);
    assert_eq!(text["read_only"], true);
    assert_eq!(text["filled"], true);
    assert!(!raw.contains("claude-reader-test"), "reader text leaked in state");

    let (status, value, _) = hook.set_text(port, "tools.reader.text", "overwrite");
    assert_eq!(status, 409, "reader set_text: {value}");
    assert_eq!(value["error"]["code"], "E_TARGET_UNAVAILABLE");
    assert_eq!(value["error"]["detail"], "read_only");

    let (status, value, _) = hook.click(port, "tools.reader.close");
    assert_eq!(status, 200, "reader close: {value}");
    let (_, state, _) = hook.get_state(port);
    assert_eq!(state["flags"]["reader_open"], false);
    assert!(find_field(&state, "tools.reader.text").is_none());
    assert!(find_control(&state, "tools.reader.close").is_none());
    let (status, value, _) = hook.click(port, "tools.close");
    assert_eq!(status, 200, "tools.close: {value}");
}

#[test]
fn shutdown_requires_auth_cleans_ready_file_and_releases_lock() {
    let sandbox = Sandbox::new("shutdown");
    let mut hook = sandbox.spawn();
    let port = hook.port();

    // Unauthenticated shutdown is rejected and the process stays alive.
    let (status, value, _) =
        hook.http(port, "POST", "/v1/shutdown", None, None, None, Some("{}"));
    assert_eq!(status, 401, "shutdown without token: {value}");
    assert_eq!(value["error"]["code"], "E_UNAUTHORIZED");
    assert!(hook.child.try_wait().unwrap().is_none(), "unauthenticated shutdown must not exit");
    let (status, value, _) =
        hook.http(port, "GET", "/v1/health", Some(&hook.token), None, None, None);
    assert_eq!(status, 200, "health after rejected shutdown: {value}");

    let (status, value, _) =
        hook.http(port, "POST", "/v1/shutdown", Some(&hook.token), None, None, Some("{}"));
    assert_eq!(status, 200, "authorized shutdown: {value}");
    assert_eq!(value["ok"], true);
    assert_eq!(value["schema"], 1);
    assert_eq!(value["shutting_down"], true);
    let exit = hook.wait_exit(Duration::from_secs(5));
    assert_eq!(exit.and_then(|s| s.code()), Some(0), "graceful shutdown must exit 0");
    assert!(!hook.ready_path().exists(), "ready file must be deleted on graceful exit");

    // The same sandbox can launch again immediately (mutex released).
    let mut hook2 = sandbox.spawn();
    let port2 = hook2.port();
    let (status, value, _) =
        hook2.http(port2, "GET", "/v1/health", Some(&hook2.token), None, None, None);
    assert_eq!(status, 200, "relaunched instance health: {value}");
    let ready_before = fs::read_to_string(hook2.ready_path()).unwrap();

    // A second instance on the same root exits 3 and leaves the first untouched.
    let mut second = sandbox.spawn_raw(&sandbox.root, Some(&sandbox.token), None, &[]);
    let second_status = wait_child(&mut second, Duration::from_secs(5));
    if second_status.is_none() {
        let _ = second.kill();
        let _ = second.wait();
    }
    assert_eq!(
        second_status.and_then(|s| s.code()),
        Some(3),
        "second instance on the same root must exit 3"
    );
    let ready_after = fs::read_to_string(hook2.ready_path()).unwrap();
    assert_eq!(ready_before, ready_after, "first instance ready file must not change");
    let (status, _, _) =
        hook2.http(port2, "GET", "/v1/health", Some(&hook2.token), None, None, None);
    assert_eq!(status, 200, "first instance still healthy after second launch rejected");

    let (status, value, _) =
        hook2.http(port2, "POST", "/v1/shutdown", Some(&hook2.token), None, None, Some(""));
    assert_eq!(status, 200, "empty-body shutdown: {value}");
    assert_eq!(
        hook2.wait_exit(Duration::from_secs(5)).and_then(|s| s.code()),
        Some(0)
    );
}

#[test]
fn forced_kill_leaves_stale_ready_file_that_next_launch_replaces() {
    let sandbox = Sandbox::new("kill-recovery");
    let mut hook = sandbox.spawn();
    let old_port = hook.port();
    let old_pid = hook.child.id();
    let _ = hook.kill();
    assert!(
        hook.ready_path().exists(),
        "forced kill should leave the stale ready file behind"
    );

    let mut hook2 = sandbox.spawn();
    let ready = hook2.wait_ready_for_pid(hook2.child.id(), Duration::from_secs(10));
    let new_port = ready["port"].as_u64().unwrap() as u16;
    assert_eq!(ready["pid"], hook2.child.id());
    assert_ne!(ready["pid"].as_u64().unwrap() as u32, old_pid);
    let (status, value, _) =
        hook2.http(new_port, "GET", "/v1/health", Some(&hook2.token), None, None, None);
    assert_eq!(status, 200, "new instance health: {value}");
    assert_eq!(value["pid"], hook2.child.id());

    // The killed process's listener is gone unless the OS reused the same port for the new instance.
    if old_port != new_port {
        let old_addr = SocketAddr::from(([127, 0, 0, 1], old_port));
        let connected = TcpStream::connect_timeout(&old_addr, Duration::from_millis(500)).is_ok();
        assert!(!connected, "old port must not accept after forced kill");
    }
    let (status, _, _) =
        hook2.http(new_port, "POST", "/v1/shutdown", Some(&hook2.token), None, None, Some("{}"));
    assert_eq!(status, 200);
    assert_eq!(
        hook2.wait_exit(Duration::from_secs(5)).and_then(|s| s.code()),
        Some(0)
    );
    assert!(!hook2.ready_path().exists());
}

#[test]
fn protocol_limits_and_malformed_requests_return_structured_errors() {
    let sandbox = Sandbox::new("protocol");
    let mut hook = sandbox.spawn();
    let port = hook.port();

    // Oversized body > 1 MiB -> 413 E_TOO_LARGE. Declare the oversize Content-Length
    // without sending the body: the server must reject from the declared length alone,
    // and not sending a body avoids a TCP reset discarding the 413 response on loopback.
    {
        let mut stream = TcpStream::connect_timeout(
            &SocketAddr::from(([127, 0, 0, 1], port)),
            Duration::from_secs(2),
        )
        .unwrap();
        stream.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
        let req = format!(
            "POST /v1/actions HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nAuthorization: Bearer {}\r\nContent-Length: 1048577\r\n\r\n",
            hook.token
        );
        stream.write_all(req.as_bytes()).unwrap();
        let mut raw = Vec::new();
        let mut buf = [0u8; 2048];
        loop {
            match stream.read(&mut buf) {
                Ok(0) => break,
                Ok(n) => raw.extend_from_slice(&buf[..n]),
                Err(err)
                    if matches!(
                        err.kind(),
                        std::io::ErrorKind::ConnectionReset
                            | std::io::ErrorKind::ConnectionAborted
                    ) =>
                {
                    break;
                }
                Err(err) => panic!("oversize body response read: {err}"),
            }
        }
        let text = String::from_utf8_lossy(&raw);
        assert!(text.starts_with("HTTP/1.1 413"), "oversize body response: {text}");
        let body_text = text.split_once("\r\n\r\n").unwrap().1;
        let value: Value = serde_json::from_str(body_text.trim()).unwrap();
        assert_eq!(value["error"]["code"], "E_TOO_LARGE");
    }

    // Request line > 8 KiB -> 413.
    let long_path = format!("/v1/{}", "a".repeat(9000));
    let (status, value, _) =
        hook.http(port, "GET", &long_path, Some(&hook.token), None, None, None);
    assert_eq!(status, 413, "oversize request line: {value}");
    assert_eq!(value["error"]["code"], "E_TOO_LARGE");

    // Malformed JSON and unknown action -> 400 E_BAD_REQUEST.
    let (status, value, _) =
        hook.http(port, "POST", "/v1/actions", Some(&hook.token), None, None, Some("{"));
    assert_eq!(status, 400, "malformed json: {value}");
    assert_eq!(value["error"]["code"], "E_BAD_REQUEST");
    let (status, value, _) = hook.action(port, serde_json::json!({"schema": 1, "action": "nope"}));
    assert_eq!(status, 400, "unknown action: {value}");
    assert_eq!(value["error"]["code"], "E_BAD_REQUEST");

    // Chunked transfer encoding is refused (400) without hanging.
    {
        let mut stream = TcpStream::connect_timeout(
            &SocketAddr::from(([127, 0, 0, 1], port)),
            Duration::from_secs(2),
        )
        .unwrap();
        stream.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
        let req = format!(
            "POST /v1/actions HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nAuthorization: Bearer {}\r\nTransfer-Encoding: chunked\r\n\r\n2\r\n{{}}\r\n0\r\n\r\n",
            hook.token
        );
        stream.write_all(req.as_bytes()).unwrap();
        let mut raw = Vec::new();
        let mut buf = [0u8; 2048];
        while let Ok(n) = stream.read(&mut buf) {
            if n == 0 {
                break;
            }
            raw.extend_from_slice(&buf[..n]);
        }
        let text = String::from_utf8_lossy(&raw);
        assert!(text.starts_with("HTTP/1.1 400"), "chunked response: {text}");
        let body_text = text.split_once("\r\n\r\n").unwrap().1;
        let value: Value = serde_json::from_str(body_text.trim()).unwrap();
        assert_eq!(value["error"]["code"], "E_BAD_REQUEST");
    }

    // Invalid shutdown schema/body -> 400 and the process stays alive.
    let (status, value, _) =
        hook.http(port, "POST", "/v1/shutdown", Some(&hook.token), None, None, Some("{\"schema\":2}"));
    assert_eq!(status, 400, "bad shutdown schema: {value}");
    assert!(hook.child.try_wait().unwrap().is_none());
}

#[test]
fn parallel_state_reads_and_mask_clicks_are_serialized() {
    let sandbox = Sandbox::new("parallel");
    let mut hook = sandbox.spawn();
    let port = hook.port();
    let token = hook.token.clone();
    let (status, value, _) = hook.click(port, "main.settings");
    assert_eq!(status, 200, "open settings: {value}");
    assert_eq!(value["seq"], 1);

    let mut handles = Vec::new();
    let seqs = std::sync::Arc::new(std::sync::Mutex::new(Vec::<u64>::new()));
    for _ in 0..8 {
        let token = token.clone();
        handles.push(thread::spawn(move || {
            for _ in 0..5 {
                let (status, value, _) =
                    http_call(port, "GET", "/v1/state", Some(&token), None, None, None);
                assert_eq!(status, 200, "parallel state read: {value}");
                assert_eq!(value["ok"], true);
                assert_eq!(value["schema"], 1);
            }
        }));
    }
    for _ in 0..4 {
        let token = token.clone();
        let seqs = std::sync::Arc::clone(&seqs);
        handles.push(thread::spawn(move || {
            for _ in 0..5 {
                let body = r#"{"schema":1,"action":"click","target":"settings.mask"}"#;
                let (status, value, _) =
                    http_call(port, "POST", "/v1/actions", Some(&token), None, None, Some(body));
                assert_eq!(status, 200, "parallel mask click: {value}");
                assert_eq!(value["ok"], true);
                let seq = value["seq"].as_u64().expect("click seq");
                seqs.lock().unwrap().push(seq);
            }
        }));
    }
    for handle in handles {
        handle.join().expect("worker thread");
    }
    let mut seqs = seqs.lock().unwrap().clone();
    assert_eq!(seqs.len(), 20);
    seqs.sort_unstable();
    for window in seqs.windows(2) {
        assert!(window[0] < window[1], "successful click seqs must be unique and strictly increasing");
    }
    assert_eq!(seqs[0], 2, "first mask click follows the settings-open action");
    let (status, state, _) = hook.get_state(port);
    assert_eq!(status, 200);
    assert_eq!(state["seq"].as_u64().unwrap(), *seqs.last().unwrap());
    assert_eq!(state["flags"]["settings_open"], true);

    let prefs_text = fs::read_to_string(sandbox.root.join("data").join("prefs.json"))
        .expect("prefs.json persisted in sandbox");
    let prefs: Value = serde_json::from_str(&prefs_text).unwrap();
    assert_eq!(prefs["mask_keys"], true, "20 toggles must restore the initial mask preference");

    let (status, _, _) =
        hook.http(port, "POST", "/v1/shutdown", Some(&hook.token), None, None, Some("{}"));
    assert_eq!(status, 200);
    assert_eq!(
        hook.wait_exit(Duration::from_secs(5)).and_then(|s| s.code()),
        Some(0)
    );
}
