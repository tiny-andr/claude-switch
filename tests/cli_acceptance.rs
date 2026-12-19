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
    data_dir: PathBuf,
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
        let data_dir = if cfg!(windows) {
            local.join("ClaudeSwitch")
        } else {
            local.join("claude-switch")
        };
        fs::create_dir_all(&data_dir).unwrap();
        fs::write(
            &settings,
            "{\n  \"env\": {\n    \"ANTHROPIC_BASE_URL\": \"https://old.integration.test\",\n    \"ANTHROPIC_MODEL\": \"old-integration-model\"\n  }\n}\n",
        )
        .unwrap();
        Self { dir, home, local, data_dir, settings }
    }

    fn vault(&self) -> PathBuf {
        self.data_dir.join("state.dat")
    }

    #[cfg(not(windows))]
    fn lock_file(&self) -> PathBuf {
        self.data_dir.join("claude-switch.lock")
    }

    fn run(&self, args: &[&str]) -> Output {
        Command::new(env!("CARGO_BIN_EXE_ClaudeSwitchCli"))
            .args(args)
            .env("USERPROFILE", &self.home)
            .env("HOME", &self.home)
            .env("XDG_DATA_HOME", &self.local)
            .env("LOCALAPPDATA", &self.local)
            .env("APPDATA", self.dir.join("appdata"))
            .env_remove("CLAUDE_CONFIG_DIR")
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
        assert_eq!(value["key_trust"], "approved");
        let disk: Value = serde_json::from_slice(&fs::read(&sandbox.settings).unwrap()).unwrap();
        assert_eq!(disk["env"]["ANTHROPIC_MODEL"], MODEL);
        assert_eq!(disk["env"]["ANTHROPIC_BASE_URL"], "https://new.integration.test");
        let suffix = claude_switch::settings::key_trust_suffix(KEY).unwrap();
        let trust_path = sandbox.home.join(".claude.json");
        let trust: Value = serde_json::from_slice(&fs::read(&trust_path).unwrap()).unwrap();
        assert_eq!(
            trust["customApiKeyResponses"]["approved"],
            serde_json::json!([suffix])
        );
        let trust_before_undo = fs::read(&trust_path).unwrap();
        let undo = sandbox.run(&["undo", "--json"]);
        assert_eq!(exit_code(&undo), 0, "stderr={}", String::from_utf8_lossy(&undo.stderr));
        assert_eq!(stdout_json(&undo)["undone_model"], MODEL);
        assert_eq!(fs::read(&sandbox.settings).unwrap(), before);
        assert_eq!(fs::read(&trust_path).unwrap(), trust_before_undo, "undo must not touch trust file");
    } else {
        assert_eq!(code, 3, "unexpected apply result: {value}");
        assert_eq!(value["ok"], false);
        assert_eq!(value["error"]["code"], "CLAUDE_BUSY");
        assert_eq!(value["error"]["retryable"], true);
        assert!(applied.stderr.is_empty());
        assert_eq!(fs::read(&sandbox.settings).unwrap(), before);
    }

    // Same single-writer lock as the GUI: while held, a real CLI command must refuse immediately.
    // If the developer already has the GUI open, that condition is already satisfied externally.
    #[cfg(windows)]
    let guard = InstanceGuard::acquire();
    #[cfg(not(windows))]
    let guard = InstanceGuard::acquire_at(sandbox.lock_file());
    match guard {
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

#[test]
fn real_console_export_import_roundtrip_on_isolated_sandbox() {
    let sandbox = Sandbox::new();
    let mut service = AppService::with_paths(sandbox.settings.clone(), sandbox.vault()).unwrap();
    service
        .save_provider(
            None,
            ProviderDraft {
                name: "Export Provider".into(),
                base_url: "https://export.integration.test".into(),
                models_url: "https://export.integration.test/v1".into(),
                auth: AuthMode::ApiKey,
                api_key: KEY.into(),
                models: vec![MODEL.into(), "claude-cli-second-model".into()],
            },
        )
        .unwrap();
    drop(service);
    let settings_before = fs::read(&sandbox.settings).unwrap();

    let out = sandbox.dir.join("providers-export.json");
    let out_text = out.to_str().unwrap().to_string();
    let exported = sandbox.run(&["export", "--out", &out_text, "--json"]);
    assert_eq!(
        exit_code(&exported),
        0,
        "stderr={}",
        String::from_utf8_lossy(&exported.stderr)
    );
    assert!(exported.stderr.is_empty());
    let value = stdout_json(&exported);
    assert_eq!(value["ok"], true);
    assert_eq!(value["schema"], 1);
    assert_eq!(value["command"], "export");
    assert_eq!(value["path"], out_text);
    assert_eq!(value["providers"], 1);
    let stdout_text = String::from_utf8_lossy(&exported.stdout);
    assert!(!stdout_text.contains(KEY) && !stdout_text.contains("api_key"));
    assert_eq!(fs::read(&sandbox.settings).unwrap(), settings_before);

    let export_text = fs::read_to_string(&out).unwrap();
    assert!(export_text.contains(KEY), "export file intentionally contains the plaintext key");
    let export_value: Value = serde_json::from_str(&export_text).unwrap();
    assert_eq!(export_value["schema"], 1);
    assert_eq!(export_value["providers"][0]["name"], "Export Provider");
    assert_eq!(export_value["providers"][0]["base_url"], "https://export.integration.test");
    assert_eq!(export_value["providers"][0]["models_url"], "https://export.integration.test/v1");
    assert_eq!(export_value["providers"][0]["auth"], "api_key");
    assert_eq!(export_value["providers"][0]["api_key"], KEY);
    assert_eq!(export_value["providers"][0]["default_model"], MODEL);
    assert!(export_value["providers"][0].get("id").is_none());
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(fs::metadata(&out).unwrap().permissions().mode() & 0o777, 0o600);
    }

    // Existing target without --force is refused and left untouched.
    let export_before = fs::read(&out).unwrap();
    let refused = sandbox.run(&["export", "--out", &out_text, "--json"]);
    assert_eq!(exit_code(&refused), 4);
    assert!(refused.stderr.is_empty());
    assert_eq!(stdout_json(&refused)["error"]["code"], "EXPORT_EXISTS");
    assert_eq!(fs::read(&out).unwrap(), export_before);
    let forced = sandbox.run(&["export", "--out", &out_text, "--force", "--json"]);
    assert_eq!(exit_code(&forced), 0, "stderr={}", String::from_utf8_lossy(&forced.stderr));
    assert_eq!(stdout_json(&forced)["providers"], 1);

    // Delete the vault, then import restores exactly the exported providers without touching settings.json.
    fs::remove_file(sandbox.vault()).unwrap();
    let imported = sandbox.run(&["import", "--in", &out_text, "--json"]);
    assert_eq!(
        exit_code(&imported),
        0,
        "stderr={} stdout={}",
        String::from_utf8_lossy(&imported.stderr),
        String::from_utf8_lossy(&imported.stdout)
    );
    assert!(imported.stderr.is_empty());
    let iv = stdout_json(&imported);
    assert_eq!(iv["ok"], true);
    assert_eq!(iv["schema"], 1);
    assert_eq!(iv["command"], "import");
    assert_eq!(iv["imported"], 1);
    assert_eq!(iv["skipped"], 0);
    assert_eq!(iv["renamed"], 0);
    assert!(!String::from_utf8_lossy(&imported.stdout).contains(KEY));
    assert_eq!(fs::read(&sandbox.settings).unwrap(), settings_before);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(
            fs::metadata(sandbox.vault()).unwrap().permissions().mode() & 0o777,
            0o600
        );
    }

    let listed = sandbox.run(&["providers", "--json"]);
    assert_eq!(exit_code(&listed), 0);
    let listed_value = stdout_json(&listed);
    let providers = listed_value["providers"].as_array().unwrap();
    assert_eq!(providers.len(), 1);
    assert_eq!(providers[0]["name"], "Export Provider");
    assert_eq!(providers[0]["default_model"], MODEL);
    assert_eq!(providers[0]["models"], serde_json::json!([MODEL, "claude-cli-second-model"]));
    assert!(!String::from_utf8_lossy(&listed.stdout).contains(KEY));

    // Re-importing the same file skips the identical entry.
    let again = sandbox.run(&["import", "--in", &out_text, "--json"]);
    assert_eq!(exit_code(&again), 0);
    let av = stdout_json(&again);
    assert_eq!(av["imported"], 0);
    assert_eq!(av["skipped"], 1);
    assert_eq!(av["renamed"], 0);

    let missing = sandbox.dir.join("missing.json");
    let missing_out = sandbox.run(&["import", "--in", missing.to_str().unwrap(), "--json"]);
    assert_eq!(exit_code(&missing_out), 2);
    assert_eq!(stdout_json(&missing_out)["error"]["code"], "INPUT_NOT_FOUND");

    let invalid = sandbox.dir.join("invalid.json");
    fs::write(&invalid, "{not-json").unwrap();
    let invalid_out = sandbox.run(&["import", "--in", invalid.to_str().unwrap(), "--json"]);
    assert_eq!(exit_code(&invalid_out), 2);
    assert_eq!(stdout_json(&invalid_out)["error"]["code"], "INVALID_JSON");

    // Import through the production executable does not touch settings.json even when it is broken.
    let broken = Sandbox::new();
    fs::write(&broken.settings, "BROKEN-SETTINGS-NOT-JSON").unwrap();
    let broken_before = fs::read(&broken.settings).unwrap();
    let out2 = sandbox.dir.join("providers-export-2.json");
    let out2_text = out2.to_str().unwrap().to_string();
    let exported2 = sandbox.run(&["export", "--out", &out2_text, "--json"]);
    assert_eq!(exit_code(&exported2), 0);
    let broken_import = broken.run(&["import", "--in", &out2_text, "--json"]);
    assert_eq!(
        exit_code(&broken_import),
        0,
        "stdout={} stderr={}",
        String::from_utf8_lossy(&broken_import.stdout),
        String::from_utf8_lossy(&broken_import.stderr)
    );
    assert_eq!(stdout_json(&broken_import)["imported"], 1);
    assert_eq!(fs::read(&broken.settings).unwrap(), broken_before);
}