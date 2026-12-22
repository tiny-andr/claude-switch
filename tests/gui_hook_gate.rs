//! Feature gate and startup validation for the Windows GUI test-hooks control surface.
//!
//! Every child process gets a disposable profile/root under the system temp directory so a
//! red-phase production launch cannot write the real Claude config, vault, prefs or registry.
#![cfg(windows)]

use std::env;
use std::fs;
use std::path::PathBuf;
use std::process::{Command, ExitStatus, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::thread;
use std::time::{Duration, Instant};

static NEXT_ID: AtomicU64 = AtomicU64::new(0);

struct GateSandbox {
    dir: PathBuf,
    root: PathBuf,
    home: PathBuf,
    local: PathBuf,
    appdata: PathBuf,
}

impl GateSandbox {
    fn new(tag: &str) -> Self {
        let n = NEXT_ID.fetch_add(1, Ordering::Relaxed);
        let dir = env::temp_dir().join(format!(
            "claude-switch-gui-gate-{}-{tag}-{n}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        let root = dir.join("root");
        let home = root.join("home");
        let local = root.join("local");
        let appdata = root.join("appdata");
        fs::create_dir_all(root.join("data")).unwrap();
        fs::create_dir_all(home.join(".claude")).unwrap();
        fs::create_dir_all(local.join("ClaudeSwitch")).unwrap();
        fs::create_dir_all(&appdata).unwrap();
        // Mark the production prefs sandbox as already settled so a red-phase launch never
        // performs the first-run autostart registry write.
        let prefs = r#"{"autostart_default_applied":true}"#;
        fs::write(root.join("data").join("prefs.json"), prefs).unwrap();
        fs::write(local.join("ClaudeSwitch").join("prefs.json"), prefs).unwrap();
        Self { dir, root, home, local, appdata }
    }

    fn envs(&self) -> Vec<(&'static str, String)> {
        vec![
            ("USERPROFILE", self.home.display().to_string()),
            ("LOCALAPPDATA", self.local.display().to_string()),
            ("APPDATA", self.appdata.display().to_string()),
            ("HOME", self.home.display().to_string()),
            ("XDG_DATA_HOME", self.local.display().to_string()),
            ("CLAUDE_SWITCH_TEST_ROOT", self.root.display().to_string()),
        ]
    }
}

impl Drop for GateSandbox {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.dir);
    }
}

fn run_gate(args: &[&str], envs: &[(&str, &str)], timeout: Duration) -> Option<ExitStatus> {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_ClaudeSwitch"));
    cmd.args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    for (k, v) in envs {
        cmd.env(k, v);
    }
    let mut child = cmd.spawn().expect("spawn ClaudeSwitch");
    let deadline = Instant::now() + timeout;
    loop {
        match child.try_wait().expect("try_wait ClaudeSwitch") {
            Some(status) => return Some(status),
            None => {}
        }
        if Instant::now() >= deadline {
            let _ = child.kill();
            let _ = child.wait();
            return None;
        }
        thread::sleep(Duration::from_millis(25));
    }
}

fn env_refs<'a>(envs: &'a [(&'a str, String)]) -> Vec<(&'a str, &'a str)> {
    envs.iter().map(|(k, v)| (*k, v.as_str())).collect()
}

#[cfg(not(feature = "test-hooks"))]
#[test]
fn test_mode_flag_is_rejected_without_test_hooks_feature() {
    let sandbox = GateSandbox::new("feature-off");
    let envs = sandbox.envs();
    let envs = env_refs(&envs);
    let status = run_gate(&["--test-mode"], &envs, Duration::from_secs(5));
    assert_eq!(
        status.and_then(|s| s.code()),
        Some(2),
        "--test-mode must be rejected with exit code 2 when test-hooks is not compiled in"
    );
    assert!(
        !sandbox.root.join("data").join("test-control.json").exists(),
        "feature-off process must not create the test control file"
    );
}

#[test]
fn hook_contract_doc_covers_required_tokens() {
    let doc = include_str!("../docs/test-hooks.md");
    for token in [
        "--test-mode",
        "test-hooks",
        "CLAUDE_SWITCH_TEST_ROOT",
        "CLAUDE_SWITCH_TEST_TOKEN",
        "/v1/health",
        "/v1/state",
        "/v1/actions",
        "/v1/shutdown",
        "E_UNAUTHORIZED",
        "E_TEST_BLOCKED",
        "E_UI_TIMEOUT",
        "CARGO_TARGET_DIR",
        "非 Windows 不编译 GUI 钩子",
    ] {
        assert!(
            doc.contains(token),
            "docs/test-hooks.md must document the contract token {token:?}"
        );
    }
}

#[cfg(feature = "test-hooks")]
#[test]
fn test_mode_without_root_or_token_exits_2() {
    use std::collections::HashMap;
    let sandbox = GateSandbox::new("feature-on-invalid");
    let valid_root = sandbox.root.display().to_string();
    let valid_token = "test_hook_token_0123456789abcdefABCDEF";
    let base: HashMap<&'static str, String> = sandbox.envs().into_iter().collect();
    let with = |root: Option<&str>, token: Option<&str>| -> Vec<(&'static str, String)> {
        let mut out = base.clone();
        match root {
            Some(r) => out.insert("CLAUDE_SWITCH_TEST_ROOT", r.to_string()),
            None => out.remove("CLAUDE_SWITCH_TEST_ROOT"),
        };
        match token {
            Some(t) => out.insert("CLAUDE_SWITCH_TEST_TOKEN", t.to_string()),
            None => out.remove("CLAUDE_SWITCH_TEST_TOKEN"),
        };
        out.into_iter().collect()
    };
    let cases: Vec<(&str, Vec<&str>, Option<&str>, Option<&str>)> = vec![
        ("missing root", vec!["--test-mode"], None, Some(valid_token)),
        ("missing token", vec!["--test-mode"], Some(&valid_root), None),
        ("short token", vec!["--test-mode"], Some(&valid_root), Some("short123")),
        ("extra args", vec!["--test-mode", "--unexpected"], Some(&valid_root), Some(valid_token)),
    ];
    for (label, args, root, token) in cases {
        let vars = with(root, token);
        let refs = env_refs(&vars);
        let status = run_gate(&args, &refs, Duration::from_secs(5));
        assert_eq!(
            status.and_then(|s| s.code()),
            Some(2),
            "case {label}: invalid --test-mode startup must exit 2"
        );
        assert!(
            !sandbox.root.join("data").join("test-control.json").exists(),
            "case {label}: rejected startup must not create the ready file"
        );
    }
}
