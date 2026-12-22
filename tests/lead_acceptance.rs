//! Lead-owned black-box acceptance tests. These use only public crate APIs and
//! temporary fixtures; they never touch the real Claude settings or vault.

use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use claude_switch::model::{
    AppData, AuthMode, ProviderDraft, SwitchRecord, AUTH_TOKEN_KEY, API_KEY_KEY, BASE_URL_KEY,
    PRIMARY_MODEL_KEY,
};
use claude_switch::service::AppService;
use claude_switch::settings::{
    apply_plan, inspect_settings, plan_apply, plan_rollback, ApplyTarget, CheckLevel,
};
use claude_switch::vault::Vault;

static NEXT_DIR: AtomicU64 = AtomicU64::new(0);

struct TempDir {
    path: PathBuf,
}

impl TempDir {
    fn new(label: &str) -> Self {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("system time")
            .as_nanos();
        let serial = NEXT_DIR.fetch_add(1, Ordering::SeqCst);
        let path = std::env::temp_dir().join(format!(
            "claude-switch-lead-{label}-{}-{nanos}-{serial}",
            std::process::id()
        ));
        fs::create_dir_all(&path).expect("create temp dir");
        Self { path }
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

const OLD_TOKEN: &str = "sk-old-fixture-token-0123456789abcdef";
const OLD_API_KEY: &str = "sk-old-second-credential-9876543210";
const NEW_BEARER: &str = "sk-new-\"quote\"-\\slash-中文-0123456789abcdef";

fn rich_fixture() -> Vec<u8> {
    let body = r#"{
  "env": {
    "ANTHROPIC_BASE_URL": "https://old.example.invalid/anthropic/",
    "ANTHROPIC_AUTH_TOKEN": "sk-old-fixture-token-0123456789abcdef",
    "ANTHROPIC_API_KEY": "sk-old-second-credential-9876543210",
    "ANTHROPIC_MODEL": "old-primary",
    "ANTHROPIC_DEFAULT_OPUS_MODEL": "old-opus",
    "CLAUDE_CODE_SUBAGENT_MODEL": "old-subagent",
    "HTTPS_PROXY": "http://127.0.0.1:7890",
    "CLAUDE_CODE_AUTO_COMPACT_WINDOW": "786432"
  },
  "model": "legacy-top-level-model",
  "permissions": { "allow": ["Read", "Bash(git status)"] },
  "enabledPlugins": { "vendor@marketplace": true },
  "statusLine": { "type": "command", "command": "echo keep-me" },
  "theme": "dark",
  "spinnerTipsEnabled": false,
  "nestedNumbers": [1, 1.50, -3e+2, null, true]
}
"#;
    let mut bytes = vec![0xEF, 0xBB, 0xBF];
    bytes.extend_from_slice(body.replace('\n', "\r\n").as_bytes());
    bytes
}

fn parse_json_bytes(bytes: &[u8]) -> serde_json::Value {
    let content = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(bytes);
    serde_json::from_slice(content).expect("valid fixture JSON")
}

#[test]
fn settings_apply_then_rollback_is_byte_exact_outside_model_fields() {
    let dir = TempDir::new("settings");
    let path = dir.path.join("settings.json");
    let original = rich_fixture();
    fs::write(&path, &original).expect("write fixture");

    let initial = inspect_settings(&path);
    assert!(initial.exists);
    assert!(initial.error.is_none(), "initial error: {:?}", initial.error);
    let detected = initial.detected.as_ref().expect("detected config");
    assert_eq!(detected.auth_token.as_deref(), Some(OLD_TOKEN));
    assert_eq!(detected.api_key.as_deref(), Some(OLD_API_KEY));
    assert_eq!(detected.top_level_model.as_deref(), Some("legacy-top-level-model"));
    assert!(initial.checks.iter().any(|c| c.level == CheckLevel::Warning));
    for check in &initial.checks {
        assert!(!check.title.contains(OLD_TOKEN));
        assert!(!check.detail.contains(OLD_TOKEN));
        assert!(!check.detail.contains(OLD_API_KEY));
    }

    let target = ApplyTarget {
        base_url: "https://new.example.invalid/anthropic///".to_string(),
        auth: AuthMode::Bearer,
        api_key: NEW_BEARER.to_string(),
        model: "vendor/model-a".to_string(),
        max_context_tokens: None,
        remove_owned_context_value: None,
        max_output_tokens: None,
        remove_owned_output_value: None,
    };
    let plan = plan_apply(&path, &target).expect("plan apply");
    assert_eq!(plan.path, path);
    let keys: Vec<&str> = plan.changes.iter().map(|c| c.env_key.as_str()).collect();
    assert_eq!(
        keys,
        vec![
            BASE_URL_KEY,
            AUTH_TOKEN_KEY,
            API_KEY_KEY,
            PRIMARY_MODEL_KEY,
            "ANTHROPIC_DEFAULT_OPUS_MODEL",
            "ANTHROPIC_DEFAULT_SONNET_MODEL",
            "ANTHROPIC_DEFAULT_HAIKU_MODEL",
            "CLAUDE_CODE_SUBAGENT_MODEL",
            "ANTHROPIC_DEFAULT_FABLE_MODEL",
        ]
    );
    assert_eq!(plan.changes[0].before.as_deref(), Some("https://old.example.invalid/anthropic/"));
    assert_eq!(plan.changes[0].after.as_deref(), Some("https://new.example.invalid/anthropic"));
    assert_eq!(plan.changes[1].before.as_deref(), Some(OLD_TOKEN));
    assert_eq!(plan.changes[1].after.as_deref(), Some(NEW_BEARER));
    assert_eq!(plan.changes[2].before.as_deref(), Some(OLD_API_KEY));
    assert_eq!(plan.changes[2].after, None);

    apply_plan(&plan).expect("apply plan");
    let after_bytes = fs::read(&path).expect("read after apply");
    assert_ne!(after_bytes, original);
    assert_eq!(after_bytes, plan.replacement);

    // Byte-level oracle: start from the original text and edit only the
    // whitelisted model fields. Every other byte (CRLF, indentation, key order,
    // escaped numeric literals, BOM, non-model settings) must equal this.
    let quoted_new_token = serde_json::to_string(NEW_BEARER).expect("quote bearer");
    let expected_text = String::from_utf8(original[3..].to_vec())
        .expect("fixture is UTF-8")
        .replace("https://old.example.invalid/anthropic/", "https://new.example.invalid/anthropic")
        .replace(&format!("\"{OLD_TOKEN}\""), &quoted_new_token)
        .replace(
            &format!(",\r\n    \"ANTHROPIC_API_KEY\": \"{OLD_API_KEY}\""),
            "",
        )
        .replace("\"old-primary\"", "\"vendor/model-a\"")
        .replace("\"old-opus\"", "\"vendor/model-a\"")
        .replace("\"old-subagent\"", "\"vendor/model-a\"")
        .replace(
            "\"CLAUDE_CODE_AUTO_COMPACT_WINDOW\": \"786432\"\r\n",
            "\"CLAUDE_CODE_AUTO_COMPACT_WINDOW\": \"786432\",\"ANTHROPIC_DEFAULT_SONNET_MODEL\":\"vendor/model-a\",\"ANTHROPIC_DEFAULT_HAIKU_MODEL\":\"vendor/model-a\",\"ANTHROPIC_DEFAULT_FABLE_MODEL\":\"vendor/model-a\"\r\n",
        );
    let mut expected_after = vec![0xEF, 0xBB, 0xBF];
    expected_after.extend_from_slice(expected_text.as_bytes());
    assert_eq!(
        after_bytes, expected_after,
        "apply must change only whitelisted model-related string values / members"
    );

    let after_json = parse_json_bytes(&after_bytes);
    let after_obj = after_json.as_object().expect("object");
    let after_env = after_obj["env"].as_object().expect("env object");
    assert_eq!(after_env["ANTHROPIC_BASE_URL"], "https://new.example.invalid/anthropic");
    assert_eq!(after_env["ANTHROPIC_AUTH_TOKEN"], NEW_BEARER);
    assert_eq!(after_env["ANTHROPIC_MODEL"], "vendor/model-a");
    assert_eq!(after_env["ANTHROPIC_DEFAULT_OPUS_MODEL"], "vendor/model-a");
    assert_eq!(after_env["CLAUDE_CODE_SUBAGENT_MODEL"], "vendor/model-a");
    assert_eq!(after_env.get("ANTHROPIC_API_KEY"), None);
    assert_eq!(after_env["HTTPS_PROXY"], "http://127.0.0.1:7890");
    assert_eq!(after_env["CLAUDE_CODE_AUTO_COMPACT_WINDOW"], "786432");
    assert_eq!(after_env["ANTHROPIC_DEFAULT_SONNET_MODEL"], "vendor/model-a");
    assert_eq!(after_env["ANTHROPIC_DEFAULT_HAIKU_MODEL"], "vendor/model-a");
    assert_eq!(after_env["ANTHROPIC_DEFAULT_FABLE_MODEL"], "vendor/model-a");
    assert_eq!(after_env.get("ANTHROPIC_SMALL_FAST_MODEL"), None);

    let inspected_after = inspect_settings(&path);
    let detected_after = inspected_after.detected.as_ref().expect("detected after");
    assert_eq!(detected_after.auth_token.as_deref(), Some(NEW_BEARER));
    assert_eq!(detected_after.api_key, None);
    assert_eq!(detected_after.primary_model.as_deref(), Some("vendor/model-a"));

    let record = SwitchRecord {
        created_at: "2026-01-02 03:04:05".to_string(),
        provider_id: 9,
        provider_name: "验收供应商".to_string(),
        model: "vendor/model-a".to_string(),
        changes: plan.changes.clone(),
    };
    let rollback = plan_rollback(&path, &record).expect("plan rollback");
    apply_plan(&rollback).expect("rollback");
    let rolled_back_bytes = fs::read(&path).expect("read rollback");
    let rolled_back_json = parse_json_bytes(&rolled_back_bytes);
    let before_json = parse_json_bytes(&original);
    assert_eq!(
        rolled_back_json, before_json,
        "rollback must restore every original JSON field and value"
    );
    assert_eq!(
        &rolled_back_bytes[..3],
        &[0xEF, 0xBB, 0xBF],
        "UTF-8 BOM must be retained after apply and rollback"
    );
    assert!(rolled_back_bytes.windows(2).any(|w| w == b"\r\n"));
    assert_eq!(
        fs::read_dir(&dir.path).expect("list dir").count(),
        1,
        "no temp or backup files may remain beside settings.json"
    );
}

#[cfg(windows)]
#[test]
fn vault_roundtrip_is_encrypted_and_tamper_is_rejected() {
    let dir = TempDir::new("vault");
    let path = dir.path.join("nested").join("state.dat");
    let vault = Vault::new(&path);
    let empty = vault.load().expect("missing vault is default");
    assert!(empty.providers.is_empty());

    let mut data = AppData::default();
    let secret = "sk-vault-fixture-0123456789abcdefghij";
    let id = data
        .add_provider(ProviderDraft {
            name: "验收加密供应商".to_string(),
            base_url: "https://vault.example.invalid/api/".to_string(),
            models_url: "https://models.vault.example.invalid/v1/".to_string(),
            auth: AuthMode::ApiKey,
            api_key: secret.to_string(),
            models: vec!["vault-model-a".to_string(), "vault-model-b".to_string()],
        })
        .expect("valid provider");
    assert_eq!(id, 1);
    vault.save(&data).expect("save encrypted vault");
    let on_disk = fs::read(&path).expect("read vault bytes");
    for forbidden in [
        secret,
        "验收加密供应商",
        "vault-model-a",
        "https://models.vault.example.invalid/v1",
    ] {
        assert!(
            !on_disk.windows(forbidden.len()).any(|w| w == forbidden.as_bytes()),
            "plaintext must not occur in vault: {forbidden}"
        );
    }
    let loaded = vault.load().expect("load encrypted vault");
    assert_eq!(loaded.providers, data.providers);

    let mut truncated = on_disk.clone();
    truncated.truncate(truncated.len() / 2);
    fs::write(&path, truncated).expect("write corrupted vault");
    let error = vault.load().expect_err("truncated blob must fail");
    assert!(!error.contains(secret));
}

#[cfg(not(windows))]
#[test]
fn vault_roundtrip_is_plaintext_mode_0600_and_tamper_is_rejected() {
    use std::os::unix::fs::PermissionsExt;

    let dir = TempDir::new("vault-unix");
    let path = dir.path.join("nested").join("state.dat");
    let vault = Vault::new(&path);
    let empty = vault.load().expect("missing vault is default");
    assert!(empty.providers.is_empty());

    let mut data = AppData::default();
    let secret = "sk-vault-fixture-0123456789abcdefghij";
    let id = data
        .add_provider(ProviderDraft {
            name: "验收明文供应商".to_string(),
            base_url: "https://vault.example.invalid/api/".to_string(),
            models_url: "https://models.vault.example.invalid/v1/".to_string(),
            auth: AuthMode::ApiKey,
            api_key: secret.to_string(),
            models: vec!["vault-model-a".to_string(), "vault-model-b".to_string()],
        })
        .expect("valid provider");
    assert_eq!(id, 1);
    vault.save(&data).expect("save plaintext vault");
    assert_eq!(
        fs::metadata(&path).expect("metadata").permissions().mode() & 0o777,
        0o600
    );
    let on_disk = fs::read(&path).expect("read vault bytes");
    assert!(
        on_disk.windows(secret.len()).any(|w| w == secret.as_bytes()),
        "Linux vault is documented plaintext JSON"
    );
    let loaded = vault.load().expect("load plaintext vault");
    assert_eq!(loaded.providers, data.providers);

    let mut corrupted = on_disk.clone();
    corrupted.truncate(corrupted.len() / 2);
    fs::write(&path, corrupted).expect("write corrupted vault");
    let error = vault.load().expect_err("truncated JSON must fail");
    assert!(!error.contains(secret));

    let mut tampered: serde_json::Value = serde_json::from_slice(&on_disk).expect("json");
    tampered["version"] = serde_json::json!(99);
    fs::write(&path, serde_json::to_vec(&tampered).unwrap()).expect("write tampered vault");
    let error = vault.load().expect_err("unsupported version must fail");
    assert!(error.contains("版本"));
    assert!(!error.contains(secret));
}

#[test]
fn service_auto_import_crud_roundtrips_through_encrypted_vault() {
    let dir = TempDir::new("service");
    let settings = dir.path.join("home").join(".claude").join("settings.json");
    fs::create_dir_all(settings.parent().expect("parent")).expect("create settings parent");
    let initial = r#"{
  "env": {
    "ANTHROPIC_BASE_URL": "https://current.example.invalid/api",
    "ANTHROPIC_AUTH_TOKEN": "sk-current-fixture-token-0123456789",
    "ANTHROPIC_MODEL": "current-model",
    "CLAUDE_CODE_SUBAGENT_MODEL": "current-model"
  },
  "theme": "dark"
}
"#;
    fs::write(&settings, initial).expect("write initial settings");
    let vault_path = dir.path.join("local").join("ClaudeSwitch").join("state.dat");

    let mut service = AppService::with_paths(settings.clone(), vault_path.clone())
        .expect("service should start");
    assert_eq!(service.providers().len(), 1);
    let imported = &service.providers()[0];
    assert_eq!(imported.name, "当前 Claude 配置");
    assert_eq!(imported.base_url, "https://current.example.invalid/api");
    assert_eq!(imported.models_url, None);
    assert_eq!(imported.models, vec!["current-model".to_string()]);
    assert_eq!(imported.auth, AuthMode::Bearer);
    assert!(vault_path.is_file());
    assert_eq!(fs::read(&settings).expect("read settings"), initial.as_bytes());
    let stored = fs::read(&vault_path).expect("read vault");
    #[cfg(windows)]
    for forbidden in ["sk-current-fixture-token-0123456789", "current-model"] {
        assert!(!stored.windows(forbidden.len()).any(|w| w == forbidden.as_bytes()));
    }
    #[cfg(not(windows))]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(
            fs::metadata(&vault_path).expect("metadata").permissions().mode() & 0o777,
            0o600
        );
        assert!(stored.windows("current-model".len()).any(|w| w == b"current-model"));
    }

    let new_secret = "sk-second-fixture-token-zyxwvutsrqponmlk";
    let second_id = service
        .save_provider(
            None,
            ProviderDraft {
                name: "第二供应商".to_string(),
                base_url: "https://second.example.invalid/anthropic/".to_string(),
                models_url: "https://second.example.invalid/v1/".to_string(),
                auth: AuthMode::ApiKey,
                api_key: new_secret.to_string(),
                models: vec!["second-model-a".to_string(), "second-model-b".to_string()],
            },
        )
        .expect("save new provider");
    assert_eq!(service.providers().len(), 2);
    drop(service);

    let reopened = AppService::with_paths(settings.clone(), vault_path.clone())
        .expect("reopen service");
    assert_eq!(reopened.providers().len(), 2);
    let second = reopened.provider(second_id).expect("persisted provider");
    assert_eq!(second.name, "第二供应商");
    assert_eq!(second.base_url, "https://second.example.invalid/anthropic");
    assert_eq!(
        second.models_url.as_deref(),
        Some("https://second.example.invalid/v1")
    );
    assert_eq!(second.auth, AuthMode::ApiKey);
    assert_eq!(second.api_key, new_secret);
    assert_eq!(second.models, vec!["second-model-a", "second-model-b"]);
    assert_eq!(fs::read(&settings).expect("read settings"), initial.as_bytes());

    let updated = ProviderDraft {
        name: "第二供应商（改）".to_string(),
        base_url: "https://second.example.invalid/anthropic".to_string(),
        models_url: "https://second.example.invalid/v1".to_string(),
        auth: AuthMode::ApiKey,
        api_key: new_secret.to_string(),
        models: vec!["second-model-b".to_string()],
    };
    let mut reopened = reopened;
    reopened.save_provider(Some(second_id), updated).expect("update provider");
    let persisted = fs::read(&vault_path).expect("read vault");
    #[cfg(windows)]
    assert!(!persisted.windows(new_secret.len()).any(|w| w == new_secret.as_bytes()));
    #[cfg(not(windows))]
    assert!(persisted.windows(new_secret.len()).any(|w| w == new_secret.as_bytes()));
    drop(reopened);

    let mut reopened = AppService::with_paths(settings.clone(), vault_path.clone())
        .expect("reopen after update");
    assert_eq!(reopened.provider(second_id).expect("updated").models, vec!["second-model-b"]);
    reopened.delete_provider(second_id).expect("delete provider");
    assert!(reopened.provider(second_id).is_none());
    assert_eq!(reopened.providers().len(), 1);
    assert_eq!(fs::read(&settings).expect("read settings"), initial.as_bytes());
}
