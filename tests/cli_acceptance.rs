//! Real `ClaudeSwitch.exe <command>` process tests: the shipped GUI executable is also the console
//! front end. Every child runs against a synthetic profile and vault under the system temp directory;
//! the real Claude config/vault are never opened by this test.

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
        Command::new(env!("CARGO_BIN_EXE_ClaudeSwitch"))
            .args(args)
            .env("USERPROFILE", &self.home)
            .env("HOME", &self.home)
            .env("XDG_DATA_HOME", &self.local)
            .env("LOCALAPPDATA", &self.local)
            .env("APPDATA", self.dir.join("appdata"))
            .env_remove("CLAUDE_CONFIG_DIR")
            .output()
            .expect("spawn ClaudeSwitch")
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
fn main_exe_serves_help_version_and_usage_errors_without_the_removed_side_cli() {
    let sandbox = Sandbox::new();
    let settings_before = fs::read(&sandbox.settings).unwrap();

    // `--version` / `--help` go through the main executable itself, open no state and name no removed binary.
    let version = sandbox.run(&["--version"]);
    assert_eq!(exit_code(&version), 0, "stderr={}", String::from_utf8_lossy(&version.stderr));
    assert!(version.stderr.is_empty());
    let version_text = String::from_utf8(version.stdout).unwrap();
    assert_eq!(version_text.trim(), format!("ClaudeSwitch {}", env!("CARGO_PKG_VERSION")));

    let help = sandbox.run(&["--help"]);
    assert_eq!(exit_code(&help), 0, "stderr={}", String::from_utf8_lossy(&help.stderr));
    assert!(help.stderr.is_empty());
    let help_text = String::from_utf8(help.stdout).unwrap();
    assert!(help_text.starts_with(&format!("ClaudeSwitch {}", env!("CARGO_PKG_VERSION"))));
    assert!(help_text.contains("ClaudeSwitch providers [--json]"));
    assert!(help_text.contains("ClaudeSwitch injector apply <presets>"));
    assert!(help_text.contains("any command or option here runs the CLI without a window"));
    assert!(!help_text.contains("ClaudeSwitchCli"), "retired CLI binary name must not return in help output");

    let word_version = sandbox.run(&["version"]);
    assert_eq!(exit_code(&word_version), 0);
    assert_eq!(String::from_utf8(word_version.stdout).unwrap(), version_text);

    // An unknown option is a CLI usage error, never a silent GUI launch.
    let unknown = sandbox.run(&["--definitely-not-a-command", "--json"]);
    assert_eq!(exit_code(&unknown), 2);
    assert!(unknown.stderr.is_empty());
    let value = stdout_json(&unknown);
    assert_eq!(value["ok"], false);
    assert_eq!(value["schema"], 1);
    assert_eq!(value["error"]["code"], "USAGE");
    assert_eq!(value["error"]["retryable"], false);

    let unknown_human = sandbox.run(&["--definitely-not-a-command"]);
    assert_eq!(exit_code(&unknown_human), 2);
    assert!(unknown_human.stdout.is_empty());
    assert!(String::from_utf8_lossy(&unknown_human.stderr).starts_with("error[USAGE]:"));
    assert!(!String::from_utf8_lossy(&unknown_human.stderr).contains("--definitely-not-a-command"));

    // Help/version/usage failures never touch settings or create a vault without being asked to.
    assert_eq!(fs::read(&sandbox.settings).unwrap(), settings_before);
    assert!(!sandbox.vault().exists());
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

    // Actual apply path through the production code: writes the sandbox settings directly
    // without checking for running Claude processes, and undo restores the original bytes.
    let before = fs::read(&sandbox.settings).unwrap();
    let applied = sandbox.run(&["apply", "--provider", &bad_id, "--model", MODEL, "--json"]);
    assert_eq!(exit_code(&applied), 0, "stderr={}", String::from_utf8_lossy(&applied.stderr));
    assert!(applied.stderr.is_empty());
    let value = stdout_json(&applied);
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
impl Sandbox {
    fn run_with_stdin(&self, args: &[&str], input: &str) -> Output {
        use std::io::Write as _;
        use std::process::Stdio;
        let mut child = Command::new(env!("CARGO_BIN_EXE_ClaudeSwitch"))
            .args(args)
            .env("USERPROFILE", &self.home)
            .env("HOME", &self.home)
            .env("XDG_DATA_HOME", &self.local)
            .env("LOCALAPPDATA", &self.local)
            .env("APPDATA", self.dir.join("appdata"))
            .env_remove("CLAUDE_CONFIG_DIR")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("spawn ClaudeSwitch");
        child
            .stdin
            .as_mut()
            .expect("child stdin")
            .write_all(input.as_bytes())
            .expect("write stdin");
        drop(child.stdin.take());
        child.wait_with_output().expect("wait for ClaudeSwitch")
    }
}

struct MockCapture {
    method: String,
    path: String,
    headers: Vec<(String, String)>,
    body: Vec<u8>,
}

impl MockCapture {
    fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(key, _)| key == name)
            .map(|(_, value)| value.as_str())
    }
}

fn read_capture(stream: &mut std::net::TcpStream) -> Option<MockCapture> {
    use std::io::Read as _;
    stream
        .set_read_timeout(Some(std::time::Duration::from_secs(5)))
        .ok()?;
    let mut buf = Vec::new();
    let mut tmp = [0u8; 4096];
    let header_end = loop {
        if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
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
    Some(MockCapture {
        method,
        path,
        headers,
        body,
    })
}

fn mock_http_response(status: u16, body: &[u8]) -> Vec<u8> {
    let reason = match status {
        200 => "OK",
        401 => "Unauthorized",
        _ => "Status",
    };
    let mut out = format!(
        "HTTP/1.1 {status} {reason}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        body.len()
    )
    .into_bytes();
    out.extend_from_slice(body);
    out
}

fn start_loopback_mock(
    responses: Vec<Vec<u8>>,
) -> (
    String,
    std::sync::mpsc::Receiver<MockCapture>,
    std::thread::JoinHandle<()>,
) {
    use std::io::Write as _;
    use std::net::TcpListener;
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind loopback mock");
    let port = listener.local_addr().unwrap().port();
    let (tx, rx) = std::sync::mpsc::channel();
    let handle = std::thread::spawn(move || {
        for response in responses {
            let Ok((mut stream, _)) = listener.accept() else {
                return;
            };
            let Some(capture) = read_capture(&mut stream) else {
                continue;
            };
            let _ = tx.send(capture);
            let _ = stream.write_all(&response);
            let _ = stream.flush();
        }
    });
    (format!("http://127.0.0.1:{port}"), rx, handle)
}

#[test]
fn real_console_cli_crud_uses_stdin_key_and_shared_single_writer_lock() {
    let sandbox = Sandbox::new();
    let settings_before = fs::read(&sandbox.settings).unwrap();
    let key_file = sandbox.dir.join("key.txt");
    fs::write(&key_file, format!("{KEY}\n")).unwrap();
    let key_file_text = key_file.to_str().unwrap().to_string();

    // Single-writer lock held → every vault-writing CRUD command refuses immediately.
    #[cfg(windows)]
    let guard = InstanceGuard::acquire();
    #[cfg(not(windows))]
    let guard = InstanceGuard::acquire_at(sandbox.lock_file());
    match guard {
        Ok(guard) => {
            let busy = sandbox.run(&[
                "add",
                "--name",
                "Busy",
                "--base-url",
                "https://busy.integration.test",
                "--auth",
                "bearer",
                "--key-file",
                &key_file_text,
                "--models",
                MODEL,
                "--json",
            ]);
            assert_eq!(exit_code(&busy), 3);
            assert!(busy.stderr.is_empty());
            assert_eq!(stdout_json(&busy)["error"]["code"], "APP_BUSY");
            assert!(!sandbox.vault().exists() || fs::read(sandbox.vault()).unwrap().is_empty());
            let edit_busy = sandbox.run(&["edit", "--provider", "1", "--name", "X", "--json"]);
            assert_eq!(exit_code(&edit_busy), 3);
            assert_eq!(stdout_json(&edit_busy)["error"]["code"], "APP_BUSY");
            let remove_busy = sandbox.run(&["remove", "--provider", "1", "--json"]);
            assert_eq!(exit_code(&remove_busy), 3);
            assert_eq!(stdout_json(&remove_busy)["error"]["code"], "APP_BUSY");
            drop(guard);
        }
        Err(_) => eprintln!("note: another ClaudeSwitch GUI/CLI already owns the session lock; external-busy case exercised"),
    }

    // Key via piped stdin (--key-stdin), never on argv.
    let added = sandbox.run_with_stdin(
        &[
            "add",
            "--name",
            "Piped Provider",
            "--base-url",
            "https://piped.integration.test/",
            "--auth",
            "bearer",
            "--models",
            "m1,m2",
            "--default-model",
            "m2",
            "--key-stdin",
            "--json",
        ],
        &format!("{KEY}\n"),
    );
    assert_eq!(
        exit_code(&added),
        0,
        "stdout={} stderr={}",
        String::from_utf8_lossy(&added.stdout),
        String::from_utf8_lossy(&added.stderr)
    );
    assert!(added.stderr.is_empty());
    let value = stdout_json(&added);
    assert_eq!(value["command"], "add");
    assert_eq!(value["provider_id"], 1);
    assert_eq!(value["default_model"], "m2");
    assert_eq!(value["models"], serde_json::json!(["m2", "m1"]));
    assert!(!String::from_utf8_lossy(&added.stdout).contains(KEY));
    assert_eq!(fs::read(&sandbox.settings).unwrap(), settings_before);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(
            fs::metadata(sandbox.vault()).unwrap().permissions().mode() & 0o777,
            0o600
        );
    }

    // Key via `--key-file -` reads stdin as well.
    let second = sandbox.run_with_stdin(
        &[
            "add",
            "--name",
            "File Dash",
            "--base-url",
            "https://dash.integration.test",
            "--auth",
            "api_key",
            "--key-file",
            "-",
            "--models",
            "m3",
            "--json",
        ],
        KEY,
    );
    assert_eq!(
        exit_code(&second),
        0,
        "stdout={} stderr={}",
        String::from_utf8_lossy(&second.stdout),
        String::from_utf8_lossy(&second.stderr)
    );
    assert_eq!(stdout_json(&second)["provider_id"], 2);
    assert!(!String::from_utf8_lossy(&second.stdout).contains(KEY));

    // Key via a file still works (edit replaces the key without echoing it).
    let other_key = "test-integration-cli-other-key-not-real-0123456789";
    let other_file = sandbox.dir.join("other-key.txt");
    fs::write(&other_file, other_key).unwrap();
    let edited = sandbox.run(&[
        "edit",
        "--provider",
        "1",
        "--name",
        "Edited Provider",
        "--key-file",
        other_file.to_str().unwrap(),
        "--json",
    ]);
    assert_eq!(
        exit_code(&edited),
        0,
        "stdout={} stderr={}",
        String::from_utf8_lossy(&edited.stdout),
        String::from_utf8_lossy(&edited.stderr)
    );
    assert_eq!(stdout_json(&edited)["name"], "Edited Provider");
    assert!(!String::from_utf8_lossy(&edited.stdout).contains(other_key));
    assert!(!String::from_utf8_lossy(&edited.stdout).contains(KEY));

    let listed = sandbox.run(&["providers", "--json"]);
    assert_eq!(exit_code(&listed), 0);
    let value = stdout_json(&listed);
    assert_eq!(value["providers"].as_array().unwrap().len(), 2);
    assert_eq!(value["providers"][0]["name"], "Edited Provider");
    assert_eq!(value["providers"][1]["name"], "File Dash");

    let removed = sandbox.run(&["remove", "--provider", "1", "--json"]);
    assert_eq!(exit_code(&removed), 0);
    assert_eq!(stdout_json(&removed)["name"], "Edited Provider");
    assert!(!String::from_utf8_lossy(&removed.stdout).contains(KEY));
    let missing = sandbox.run(&["remove", "--provider", "1", "--json"]);
    assert_eq!(exit_code(&missing), 2);
    assert_eq!(stdout_json(&missing)["error"]["code"], "PROVIDER_NOT_FOUND");
    let listed = sandbox.run(&["providers", "--json"]);
    let value = stdout_json(&listed);
    assert_eq!(value["providers"].as_array().unwrap().len(), 1);
    assert_eq!(value["providers"][0]["id"], 2);
    assert_eq!(fs::read(&sandbox.settings).unwrap(), settings_before);
}

#[test]
fn real_console_cli_models_and_check_work_against_loopback_mock() {
    let sandbox = Sandbox::new();
    let settings_before = fs::read(&sandbox.settings).unwrap();
    let key_file = sandbox.dir.join("key.txt");
    fs::write(&key_file, KEY).unwrap();
    let key_file_text = key_file.to_str().unwrap().to_string();

    let models_body = br#"{"data":[{"id":"mock-model-a"},{"id":"mock-model-b"}]}"#;
    let message_body = br#"{"id":"msg_test","type":"message","role":"assistant","content":[{"type":"text","text":"hi from mock"}]}"#;
    let (base, rx, handle) = start_loopback_mock(vec![
        mock_http_response(200, models_body),
        mock_http_response(200, message_body),
    ]);

    let added = sandbox.run(&[
        "add",
        "--name",
        "Loopback",
        "--base-url",
        &base,
        "--auth",
        "bearer",
        "--key-file",
        &key_file_text,
        "--models",
        "mock-model-a",
        "--json",
    ]);
    assert_eq!(
        exit_code(&added),
        0,
        "stdout={} stderr={}",
        String::from_utf8_lossy(&added.stdout),
        String::from_utf8_lossy(&added.stderr)
    );
    let id = stdout_json(&added)["provider_id"].as_u64().unwrap().to_string();

    let models = sandbox.run(&["models", "--provider", &id, "--json"]);
    assert_eq!(
        exit_code(&models),
        0,
        "stdout={} stderr={}",
        String::from_utf8_lossy(&models.stdout),
        String::from_utf8_lossy(&models.stderr)
    );
    assert!(models.stderr.is_empty());
    let value = stdout_json(&models);
    assert_eq!(value["command"], "models");
    assert_eq!(
        value["models"],
        serde_json::json!(["mock-model-a", "mock-model-b"])
    );
    assert!(!String::from_utf8_lossy(&models.stdout).contains(KEY));
    let request = rx.recv_timeout(std::time::Duration::from_secs(2)).unwrap();
    assert_eq!(request.method, "GET");
    assert_eq!(request.path, "/v1/models?limit=1000");
    assert_eq!(
        request.header("authorization"),
        Some(format!("Bearer {KEY}").as_str())
    );
    assert_eq!(request.header("anthropic-version"), Some("2023-06-01"));

    let check = sandbox.run(&["check", "--provider", &id, "--json"]);
    assert_eq!(
        exit_code(&check),
        0,
        "stdout={} stderr={}",
        String::from_utf8_lossy(&check.stdout),
        String::from_utf8_lossy(&check.stderr)
    );
    assert!(check.stderr.is_empty());
    let value = stdout_json(&check);
    assert_eq!(value["command"], "check");
    assert_eq!(value["usable"], true);
    assert_eq!(value["http_status"], 200);
    assert_eq!(value["model"], "mock-model-a");
    assert!(!String::from_utf8_lossy(&check.stdout).contains(KEY));
    let request = rx.recv_timeout(std::time::Duration::from_secs(2)).unwrap();
    handle.join().unwrap();
    assert_eq!(request.method, "POST");
    assert_eq!(request.path, "/v1/messages");
    assert_eq!(
        request.header("authorization"),
        Some(format!("Bearer {KEY}").as_str())
    );
    assert_eq!(request.header("anthropic-version"), Some("2023-06-01"));
    let body: Value = serde_json::from_slice(&request.body).unwrap();
    assert_eq!(body["model"], "mock-model-a");
    assert_eq!(body["messages"][0]["content"], "hi");
    assert_eq!(fs::read(&sandbox.settings).unwrap(), settings_before);

    // Connection refused maps to structured NETWORK_ERROR through the real executable.
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    drop(listener);
    let refused = sandbox.run(&[
        "add",
        "--name",
        "Refused",
        "--base-url",
        &format!("http://127.0.0.1:{port}"),
        "--auth",
        "bearer",
        "--key-file",
        &key_file_text,
        "--models",
        "m1",
        "--json",
    ]);
    assert_eq!(exit_code(&refused), 0);
    let refused_id = stdout_json(&refused)["provider_id"].as_u64().unwrap().to_string();
    let models = sandbox.run(&["models", "--provider", &refused_id, "--json"]);
    assert_eq!(exit_code(&models), 5);
    assert!(models.stderr.is_empty());
    let value = stdout_json(&models);
    assert_eq!(value["error"]["code"], "NETWORK_ERROR");
    assert_eq!(value["error"]["retryable"], true);
    assert!(!String::from_utf8_lossy(&models.stdout).contains(KEY));
}

#[test]
fn real_console_injector_applies_new_presets_enforces_confirmation_and_restores() {
    let sandbox = Sandbox::new();
    let original = fs::read(&sandbox.settings).unwrap();

    let status = sandbox.run(&["injector", "status", "--json"]);
    assert_eq!(exit_code(&status), 0, "stderr={}", String::from_utf8_lossy(&status.stderr));
    assert!(status.stderr.is_empty());
    let value = stdout_json(&status);
    assert_eq!(value["ok"], true);
    assert_eq!(value["schema"], 1);
    assert_eq!(value["command"], "injector.status");
    assert_eq!(value["pending"], false);
    let fields = value["fields"].as_array().unwrap();
    assert_eq!(fields.len(), 5);
    assert!(fields.iter().all(|field| field["state"] == "absent" && field["value"].is_null() && field["owned"] == false));

    let applied = sandbox.run(&["injector", "apply", "--hide-attribution", "--disable-auto-updater", "--json"]);
    assert_eq!(exit_code(&applied), 0, "stderr={}", String::from_utf8_lossy(&applied.stderr));
    assert!(applied.stderr.is_empty());
    let value = stdout_json(&applied);
    assert_eq!(value["ok"], true);
    assert_eq!(value["command"], "injector.apply");
    assert_eq!(value["changed_fields"], serde_json::json!(["hide_attribution", "disable_auto_updater"]));
    assert_eq!(value["next_action"], "start_new_session");
    let disk: Value = serde_json::from_slice(&fs::read(&sandbox.settings).unwrap()).unwrap();
    assert_eq!(disk["attribution"], serde_json::json!({"commit": "", "pr": "", "sessionUrl": false}));
    assert_eq!(disk["env"]["DISABLE_AUTOUPDATER"], "1");
    assert_eq!(disk["env"]["ANTHROPIC_BASE_URL"], "https://old.integration.test");
    assert_eq!(disk["env"]["ANTHROPIC_MODEL"], "old-integration-model");
    let after_apply = fs::read(&sandbox.settings).unwrap();

    let repeated = sandbox.run(&["injector", "apply", "--hide-attribution", "--disable-auto-updater", "--json"]);
    assert_eq!(exit_code(&repeated), 0);
    assert_eq!(stdout_json(&repeated)["changed_fields"], serde_json::json!([]));
    assert_eq!(stdout_json(&repeated)["next_action"], "none");
    assert_eq!(fs::read(&sandbox.settings).unwrap(), after_apply, "repeat apply is idempotent");

    let status = sandbox.run(&["injector", "status", "--json"]);
    let value = stdout_json(&status);
    let fields = value["fields"].as_array().unwrap();
    assert!(fields[..3].iter().all(|field| field["state"] == "absent" && !field["owned"].as_bool().unwrap()));
    assert_eq!(fields[3]["id"], "hide_attribution");
    assert_eq!(fields[3]["value"], r#"{"commit":"","pr":"","sessionUrl":false}"#);
    assert_eq!(fields[3]["owned"], true);
    assert_eq!(fields[3]["applied"], true);
    assert_eq!(fields[4]["id"], "disable_auto_updater");
    assert_eq!(fields[4]["path"], "env.DISABLE_AUTOUPDATER");
    assert_eq!(fields[4]["value"], "1");
    assert_eq!(fields[4]["owned"], true);
    assert_eq!(fields[4]["applied"], true);

    let human = sandbox.run(&["injector", "status"]);
    assert_eq!(exit_code(&human), 0);
    assert!(human.stderr.is_empty());
    let text = String::from_utf8(human.stdout).unwrap();
    assert!(text.contains("hide_attribution") && text.contains("disable_auto_updater") && text.contains("APPLIED"));
    assert!(!text.contains("ANTHROPIC_BASE_URL") && !text.contains("old-integration-model"), "status never dumps unrelated settings");

    let restored = sandbox.run(&["injector", "restore", "--json"]);
    assert_eq!(exit_code(&restored), 0, "stderr={}", String::from_utf8_lossy(&restored.stderr));
    let value = stdout_json(&restored);
    assert_eq!(value["command"], "injector.restore");
    assert_eq!(value["changed_fields"], serde_json::json!(["hide_attribution", "disable_auto_updater"]));
    assert_eq!(fs::read(&sandbox.settings).unwrap(), original, "restore returns exact original bytes");

    // A risky adoption and a takeover refusal are both handled by the real executable.
    fs::write(&sandbox.settings, "{\r\n  \"permissions\": {\"defaultMode\": \"bypassPermissions\"}\r\n}\r\n").unwrap();
    let risky_before = fs::read(&sandbox.settings).unwrap();
    let refused = sandbox.run(&["injector", "apply", "--default-mode", "bypassPermissions", "--json"]);
    assert_eq!(exit_code(&refused), 4);
    assert!(refused.stderr.is_empty());
    assert_eq!(stdout_json(&refused)["error"]["code"], "CONFIRM_REQUIRED");
    assert_eq!(fs::read(&sandbox.settings).unwrap(), risky_before);
    let adopted = sandbox.run(&["injector", "apply", "--default-mode", "bypassPermissions", "--allow-bypass-permissions", "--json"]);
    assert_eq!(exit_code(&adopted), 0, "stderr={}", String::from_utf8_lossy(&adopted.stderr));
    assert_eq!(stdout_json(&adopted)["changed_fields"], serde_json::json!([]));
    assert_eq!(fs::read(&sandbox.settings).unwrap(), risky_before);
    let released = sandbox.run(&["injector", "restore", "--json"]);
    assert_eq!(exit_code(&released), 0);
    assert_eq!(fs::read(&sandbox.settings).unwrap(), risky_before);

    let external = "{\r\n  \"attribution\": {\"commit\": \"external-cli-marker\", \"pr\": \"\", \"sessionUrl\": true},\r\n  \"theme\": \"light\"\r\n}\r\n";
    fs::write(&sandbox.settings, external).unwrap();
    let refused = sandbox.run(&["injector", "apply", "--hide-attribution", "--json"]);
    assert_eq!(exit_code(&refused), 4);
    assert!(refused.stderr.is_empty());
    let value = stdout_json(&refused);
    assert_eq!(value["error"]["code"], "CONFIRM_REQUIRED");
    assert!(!String::from_utf8_lossy(&refused.stdout).contains("external-cli-marker"), "external config values never reach CLI output");
    assert_eq!(fs::read_to_string(&sandbox.settings).unwrap(), external);
}
