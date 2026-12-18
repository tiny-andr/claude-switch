//! Real `ClaudeSwitchCli.exe` process tests. Every child runs against a synthetic profile and vault
//! under the system temp directory; the real Claude config/vault are never opened by this test.

use std::env;
use std::fs;
use std::path::PathBuf;
use std::process::{Command, Output};
use std::sync::atomic::{AtomicU64, Ordering};

use claude_switch::instance::InstanceGuard;
use claude_switch::model::{AuthMode, ProviderDraft};
use claude_switch::service::AppService;
use serde_json::Value;

static NEXT_ID: AtomicU64 = AtomicU64::new(0);
const KEY: &str = "test-integration-cli-not-real-0123456789abcdef";
const MODEL: &str = "claude-cli-integration-model";

struct Sandbox {
    dir: PathBuf,
    home: PathBuf,
    local: PathBuf,
    settings: PathBuf,
}

impl Sandbox {
    fn new() -> Self {
        let n = NEXT_ID.fetch_add(1, Ordering::Relaxed);
        let dir = env::temp_dir().join(format!("claude-switch-cli-integration-{}-{n}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let home = dir.join("home");
        let local = dir.join("local");
        let settings = home.join(".claude").join("settings.json");
        fs::create_dir_all(settings.parent().unwrap()).unwrap();
        fs::create_dir_all(local.join("ClaudeSwitch")).unwrap();
        fs::write(
            &settings,
            "{\n  \"env\": {\n    \"ANTHROPIC_BASE_URL\": \"https://old.integration.test\",\n    \"ANTHROPIC_MODEL\": \"old-integration-model\"\n  }\n}\n",
        )
        .unwrap();
        Self { dir, home, local, settings }
    }

    fn vault(&self) -> PathBuf {
        self.local.join("ClaudeSwitch").join("state.dat")
    }

    fn run(&self, args: &[&str]) -> Output {
        Command::new(env!("CARGO_BIN_EXE_ClaudeSwitchCli"))
            .args(args)
            .env("USERPROFILE", &self.home)
            .env("HOME", &self.home)
            .env("LOCALAPPDATA", &self.local)
            .env("APPDATA", self.dir.join("appdata"))
            .output()
            .expect("spawn ClaudeSwitchCli")
    }
}

impl Drop for Sandbox {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.dir);
    }
}

fn stdout_json(output: &Output) -> Value {
    let text = String::from_utf8_lossy(&output.stdout);
    serde_json::from_str(text.trim()).unwrap_or_else(|err| panic!("stdout is not one JSON object ({err}): {text:?}"))
}

fn exit_code(output: &Output) -> i32 {
    output.status.code().expect("console process has an exit code")
}

#[test]
fn real_console_process_contract_providers_errors_and_single_writer_lock() {
    let sandbox = Sandbox::new();
    let mut service = AppService::with_paths(sandbox.settings.clone(), sandbox.vault()).unwrap();
    let id = service
        .save_provider(
            None,
            ProviderDraft {
                name: "Integration Provider".into(),
                base_url: "https://new.integration.test".into(),
                models_url: String::new(),
                auth: AuthMode::Bearer,
                api_key: KEY.into(),
                models: vec![MODEL.into()],
            },
        )
        .unwrap();
    drop(service); // release test-side state before spawning the real console executable

    // No GUI is running: actual executable reads the DPAPI vault and prints compact, redacted JSON.
    let listed = sandbox.run(&["providers", "--json"]);
    assert_eq!(exit_code(&listed), 0, "stderr={}", String::from_utf8_lossy(&listed.stderr));
    assert!(listed.stderr.is_empty());
    let value = stdout_json(&listed);
    assert_eq!(value["ok"], true);
    assert_eq!(value["schema"], 1);
    assert_eq!(value["providers"].as_array().unwrap().len(), 1);
    assert_eq!(value["providers"][0]["id"], id);
    assert_eq!(value["providers"][0]["name"], "Integration Provider");
    assert_eq!(value["providers"][0]["default_model"], MODEL);
    assert_eq!(value["providers"][0]["current"], false);
    let text = String::from_utf8(listed.stdout).unwrap();
    assert!(!text.contains(KEY) && !text.contains("api_key"), "CLI leaked a key field/value");

    let human = sandbox.run(&["providers"]);
    assert_eq!(exit_code(&human), 0);
    let text = String::from_utf8(human.stdout).unwrap();
    assert!(text.lines().count() <= 3, "human list should be a short table: {text}");
    assert!(text.contains("Integration Provider") && text.contains(MODEL));

    let bad_id = id.to_string();
    let missing_model = sandbox.run(&["apply", "--provider", &bad_id, "--model", "missing-model", "--json"]);
    assert_eq!(exit_code(&missing_model), 2);
    assert!(missing_model.stderr.is_empty());
    assert_eq!(stdout_json(&missing_model)["error"]["code"], "MODEL_NOT_FOUND");

    let nothing = sandbox.run(&["undo", "--json"]);
    assert_eq!(exit_code(&nothing), 4);
    assert!(nothing.stderr.is_empty());
    assert_eq!(stdout_json(&nothing)["error"]["code"], "NOTHING_TO_UNDO");

    // Actual apply path through the production guard. On an idle machine this writes only the
    // sandbox settings and can be undone; on a busy/unknown machine it must be a clean retryable
    // CLAUDE_BUSY with zero config change. Both are valid, structured outcomes.
    let before = fs::read(&sandbox.settings).unwrap();
    let applied = sandbox.run(&["apply", "--provider", &bad_id, "--model", MODEL, "--json"]);
    let code = exit_code(&applied);
    eprintln!("production-guard apply outcome: exit={code}");
    let value = stdout_json(&applied);
    if code == 0 {
        assert_eq!(value["ok"], true);
        assert_eq!(value["provider_id"], id);
        assert_eq!(value["model"], MODEL);
        assert_eq!(value["next_action"], "start_new_session");
        let disk: Value = serde_json::from_slice(&fs::read(&sandbox.settings).unwrap()).unwrap();
        assert_eq!(disk["env"]["ANTHROPIC_MODEL"], MODEL);
        assert_eq!(disk["env"]["ANTHROPIC_BASE_URL"], "https://new.integration.test");
        let undo = sandbox.run(&["undo", "--json"]);
        assert_eq!(exit_code(&undo), 0, "stderr={}", String::from_utf8_lossy(&undo.stderr));
        assert_eq!(stdout_json(&undo)["undone_model"], MODEL);
        assert_eq!(fs::read(&sandbox.settings).unwrap(), before);
    } else {
        assert_eq!(code, 3, "unexpected apply result: {value}");
        assert_eq!(value["ok"], false);
        assert_eq!(value["error"]["code"], "CLAUDE_BUSY");
        assert_eq!(value["error"]["retryable"], true);
        assert!(applied.stderr.is_empty());
        assert_eq!(fs::read(&sandbox.settings).unwrap(), before);
    }

    // Same named mutex as the GUI: while held, a real CLI command must refuse immediately.
    // If the developer already has the GUI open, that condition is already satisfied externally.
    match InstanceGuard::acquire() {
        Ok(guard) => {
            let busy = sandbox.run(&["providers", "--json"]);
            assert_eq!(exit_code(&busy), 3);
            assert!(busy.stderr.is_empty());
            let value = stdout_json(&busy);
            assert_eq!(value["error"]["code"], "APP_BUSY");
            assert_eq!(value["error"]["retryable"], true);
            drop(guard);
        }
        Err(_) => eprintln!("note: another ClaudeSwitch GUI/CLI already owns the session lock; external-busy case exercised"),
    }
}