//! 无界面控制入口：`ClaudeSwitchCli.exe`。
//!
//! 与 GUI 共用 `AppService`（同一加密供应商库、同一 Claude 配置、同一会话保护与撤销历史），
//! 并共用 GUI 的单实例互斥体：同一 Windows 登录会话内 GUI 或另一条 CLI 命令占用时直接返回
//! `APP_BUSY`，不让两个持有旧内存快照的进程互相覆盖供应商库。
//!
//! 对调用方的契约刻意保持小：人类默认得到短表格/几行结果；`--json` 在 stdout 输出恰好一个
//! 紧凑 JSON 对象（失败也一样），不输出 Key、配置原文、进度动画或堆栈。

use std::ffi::OsString;
use std::fmt::Write as _;
use std::io::{self, Write as _};

use serde::Serialize;

use crate::instance::{InstanceError, InstanceGuard};
use crate::model::SwitchRecord;
use crate::service::{self, AppService, ApplyError, ApplyErrorKind, ApplyOutcome};

pub const SCHEMA: u32 = 1;
pub const EXIT_OK: i32 = 0;
pub const EXIT_USAGE: i32 = 2;
pub const EXIT_BUSY: i32 = 3;
pub const EXIT_BLOCKED: i32 = 4;
pub const EXIT_FAILURE: i32 = 5;

const APPLY_PARTIAL_PREFIX: &str = "Claude 配置已更新，但本地历史保存失败";
const UNDO_PARTIAL_RESTORED: &str = "Claude 配置已恢复，但本地历史保存失败";
const UNDO_PARTIAL_HISTORY: &str = "Claude 配置已恢复，但无法确认本地历史记录";

#[derive(Clone, Debug, PartialEq, Eq)]
enum Command {
    Help,
    Version,
    Providers { json: bool },
    Apply { provider: u64, model: String, json: bool },
    Undo { json: bool },
}

impl Command {
    fn wants_json(&self) -> bool {
        matches!(self, Self::Providers { json: true } | Self::Apply { json: true, .. } | Self::Undo { json: true })
    }

    fn name(&self) -> Option<&'static str> {
        match self {
            Self::Help | Self::Version => None,
            Self::Providers { .. } => Some("providers"),
            Self::Apply { .. } => Some("apply"),
            Self::Undo { .. } => Some("undo"),
        }
    }
}

#[derive(Clone, Debug)]
struct CliFailure {
    exit: i32,
    code: &'static str,
    message: String,
    hint: &'static str,
    retryable: bool,
}

impl CliFailure {
    fn usage(message: impl Into<String>) -> Self {
        Self {
            exit: EXIT_USAGE,
            code: "USAGE",
            message: message.into(),
            hint: "Run ClaudeSwitchCli --help.",
            retryable: false,
        }
    }

    fn app_busy() -> Self {
        Self {
            exit: EXIT_BUSY,
            code: "APP_BUSY",
            message: "ClaudeSwitch.exe or another ClaudeSwitchCli command is running.".into(),
            hint: "Close the GUI and wait for other CLI commands to finish, then retry.",
            retryable: true,
        }
    }

    fn pending_write() -> Self {
        Self {
            exit: EXIT_BLOCKED,
            code: "PENDING_WRITE",
            message: "An unresolved interrupted write is pending; nothing was changed.".into(),
            hint: "Open ClaudeSwitch.exe to review it before retrying.",
            retryable: false,
        }
    }

    fn session_busy(verb: &str) -> Self {
        let message = format!("Claude sessions are active or their state is unknown; nothing was {verb}.");
        Self {
            exit: EXIT_BUSY,
            code: "CLAUDE_BUSY",
            message,
            hint: "Wait until active Claude sessions finish or interrupt them, then retry.",
            retryable: true,
        }
    }
}

/// 运行期后端。真实实现持有 GUI 的单实例锁；单测可替换为带注入 guard 的隔离服务。
trait Backend {
    fn open(&mut self) -> Result<AppService, CliFailure>;
    fn apply(&mut self, service: &mut AppService, provider_id: u64, model: &str) -> Result<ApplyOutcome, ApplyError>;
    fn undo(&mut self, service: &mut AppService) -> Result<SwitchRecord, String>;
}

struct RealBackend {
    _guard: Option<InstanceGuard>,
}

impl RealBackend {
    fn new() -> Self {
        Self { _guard: None }
    }
}

impl Backend for RealBackend {
    fn open(&mut self) -> Result<AppService, CliFailure> {
        if self._guard.is_none() {
            match InstanceGuard::acquire() {
                Ok(guard) => self._guard = Some(guard),
                Err(InstanceError::AlreadyRunning) => return Err(CliFailure::app_busy()),
                Err(InstanceError::Win32(code)) => {
                    return Err(CliFailure {
                        exit: EXIT_FAILURE,
                        code: "LOCK_FAILED",
                        message: format!("Unable to acquire the single-writer lock (Win32 error {code})."),
                        hint: "Close ClaudeSwitch.exe and retry; report the Win32 code if it persists.",
                        retryable: true,
                    });
                }
            }
        }
        AppService::new_default().map_err(|message| CliFailure {
            exit: EXIT_FAILURE,
            code: "STATE_ERROR",
            message: clip(&message, 320),
            hint: "Check Claude settings and local app data, or open ClaudeSwitch.exe for details.",
            retryable: false,
        })
    }

    fn apply(&mut self, service: &mut AppService, provider_id: u64, model: &str) -> Result<ApplyOutcome, ApplyError> {
        service.apply(provider_id, model)
    }

    fn undo(&mut self, service: &mut AppService) -> Result<SwitchRecord, String> {
        service.undo_last()
    }
}

struct Rendered {
    exit: i32,
    stdout: String,
    stderr: String,
}

impl Rendered {
    fn ok(stdout: String) -> Self {
        Self { exit: EXIT_OK, stdout, stderr: String::new() }
    }

    fn failure(command: Option<&'static str>, failure: &CliFailure, json: bool) -> Self {
        if json {
            let dto = FailDto {
                ok: false,
                schema: SCHEMA,
                command,
                error: ErrorDto {
                    code: failure.code,
                    message: failure.message.clone(),
                    hint: failure.hint,
                    retryable: failure.retryable,
                },
            };
            Self { exit: failure.exit, stdout: compact_json(&dto), stderr: String::new() }
        } else {
            Self {
                exit: failure.exit,
                stdout: String::new(),
                stderr: format!("error[{}]: {}\nhint: {}\n", failure.code, failure.message, failure.hint),
            }
        }
    }
}

/// 进程入口：`main` 直接返回本函数的退出码。正常与错误均不 panic；参数文本不回显。
pub fn run<I, T>(args: I) -> i32
where
    I: IntoIterator<Item = T>,
    T: Into<OsString>,
{
    let args: Vec<OsString> = args.into_iter().map(Into::into).collect();
    let mut backend = RealBackend::new();
    let out = execute_args(&args, &mut backend);
    if !out.stdout.is_empty() {
        let _ = io::stdout().write_all(out.stdout.as_bytes());
        let _ = io::stdout().flush();
    }
    if !out.stderr.is_empty() {
        let _ = io::stderr().write_all(out.stderr.as_bytes());
        let _ = io::stderr().flush();
    }
    out.exit
}

fn execute_args(args: &[OsString], backend: &mut dyn Backend) -> Rendered {
    let json_hint = args.iter().any(|arg| arg.to_str() == Some("--json"));
    let command = match parse_args(args) {
        Ok(command) => command,
        Err(failure) => {
            let name = args.iter().find_map(|arg| match arg.to_str() {
                Some("providers") => Some("providers"),
                Some("apply") => Some("apply"),
                Some("undo") => Some("undo"),
                _ => None,
            });
            return Rendered::failure(name, &failure, json_hint);
        }
    };
    let json = command.wants_json();
    let result = match &command {
        Command::Help => return Rendered::ok(format!("{}\n", help_text())),
        Command::Version => return Rendered::ok(format!("ClaudeSwitchCli {}\n", env!("CARGO_PKG_VERSION"))),
        Command::Providers { .. } => command_providers(backend, json),
        Command::Apply { provider, model, .. } => command_apply(backend, *provider, model, json),
        Command::Undo { .. } => command_undo(backend, json),
    };
    match result {
        Ok(stdout) => Rendered::ok(stdout),
        Err(failure) => Rendered::failure(command.name(), &failure, json),
    }
}

fn parse_args(args: &[OsString]) -> Result<Command, CliFailure> {
    if args.is_empty() {
        return Ok(Command::Help);
    }
    let mut text: Vec<String> = Vec::with_capacity(args.len());
    for arg in args {
        match arg.clone().into_string() {
            Ok(value) => text.push(value),
            Err(_) => return Err(CliFailure::usage("Arguments must be valid Unicode text.")),
        }
    }
    if text.iter().any(|arg| arg == "--help" || arg == "-h") {
        return Ok(Command::Help);
    }
    let json = text.iter().any(|arg| arg == "--json");
    let rest: Vec<&str> = text.iter().map(String::as_str).filter(|arg| *arg != "--json").collect();
    let Some(&first) = rest.first() else {
        return Ok(Command::Help);
    };
    if first == "help" {
        return Ok(Command::Help);
    }
    match first {
        "--version" | "version" => {
            if rest.len() == 1 {
                Ok(Command::Version)
            } else {
                Err(CliFailure::usage("version takes no extra arguments."))
            }
        }
        "providers" => {
            if rest.len() == 1 {
                Ok(Command::Providers { json })
            } else {
                Err(CliFailure::usage("providers accepts only --json."))
            }
        }
        "undo" => {
            if rest.len() == 1 {
                Ok(Command::Undo { json })
            } else {
                Err(CliFailure::usage("undo accepts only --json."))
            }
        }
        "apply" => parse_apply(&rest[1..], json),
        _ => Err(CliFailure::usage("Unknown command or option.")),
    }
}

fn parse_apply(args: &[&str], json: bool) -> Result<Command, CliFailure> {
    let mut provider: Option<u64> = None;
    let mut model: Option<String> = None;
    let mut i = 0;
    while i < args.len() {
        let arg = args[i];
        if arg == "--provider" {
            if provider.is_some() {
                return Err(CliFailure::usage("Duplicate --provider."));
            }
            let Some(value) = args.get(i + 1) else {
                return Err(CliFailure::usage("--provider requires a numeric ID."));
            };
            provider = Some(parse_provider_id(value)?);
            i += 2;
        } else if let Some(value) = arg.strip_prefix("--provider=") {
            if provider.is_some() {
                return Err(CliFailure::usage("Duplicate --provider."));
            }
            provider = Some(parse_provider_id(value)?);
            i += 1;
        } else if arg == "--model" {
            if model.is_some() {
                return Err(CliFailure::usage("Duplicate --model."));
            }
            let Some(value) = args.get(i + 1) else {
                return Err(CliFailure::usage("--model requires a model ID."));
            };
            model = Some(parse_model(value)?);
            i += 2;
        } else if let Some(value) = arg.strip_prefix("--model=") {
            if model.is_some() {
                return Err(CliFailure::usage("Duplicate --model."));
            }
            model = Some(parse_model(value)?);
            i += 1;
        } else {
            return Err(CliFailure::usage("Invalid option for apply."));
        }
    }
    match (provider, model) {
        (Some(provider), Some(model)) => Ok(Command::Apply { provider, model, json }),
        _ => Err(CliFailure::usage("apply requires --provider <ID> and --model <MODEL>.")),
    }
}

fn parse_provider_id(raw: &str) -> Result<u64, CliFailure> {
    match raw.parse::<u64>() {
        Ok(id) if id > 0 => Ok(id),
        _ => Err(CliFailure::usage("--provider must be a positive numeric ID.")),
    }
}

fn parse_model(raw: &str) -> Result<String, CliFailure> {
    let model = raw.trim();
    if model.is_empty() || model.chars().any(char::is_control) {
        return Err(CliFailure::usage("--model must be a non-empty model ID without control characters."));
    }
    Ok(model.to_string())
}

fn compact_json<T: Serialize>(value: &T) -> String {
    let mut text = serde_json::to_string(value).unwrap_or_else(|_| {
        r#"{"ok":false,"schema":1,"error":{"code":"SERIALIZE_FAILED","message":"Unable to encode result.","hint":"Retry the command.","retryable":false}}"#.to_string()
    });
    text.push('\n');
    text
}

fn help_text() -> String {
    format!(
        "ClaudeSwitchCli {} - control Claude model config without the GUI\n\
\n\
USAGE\n\
  ClaudeSwitchCli providers [--json]\n\
  ClaudeSwitchCli apply --provider <ID> --model <MODEL> [--json]\n\
  ClaudeSwitchCli undo [--json]\n\
  ClaudeSwitchCli --version | --help\n\
\n\
COMMANDS\n\
  providers  List saved providers/models; current=yes marks the on-disk config.\n\
  apply      Switch Claude to a saved provider and model.\n\
  undo       Restore fields changed by the last successful apply.\n\
\n\
CONTRACT\n\
  Manage providers in ClaudeSwitch.exe. Close the GUI before running any command.\n\
  apply/undo keep session guards: wait for Claude sessions to be idle, then start a new session.\n\
  --json prints one compact object on stdout, including errors. Keys are never printed.\n\
  Exit: 0 ok (already active counts), 2 usage/not found, 3 busy/retry, 4 blocked, 5 failure.\n",
        env!("CARGO_PKG_VERSION")
    )
}

#[derive(Serialize)]
struct ErrorDto<'a> {
    code: &'a str,
    message: String,
    hint: &'a str,
    retryable: bool,
}

#[derive(Serialize)]
struct FailDto<'a> {
    ok: bool,
    schema: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    command: Option<&'a str>,
    error: ErrorDto<'a>,
}

#[derive(Serialize)]
struct ProviderDto {
    id: u64,
    name: String,
    current: bool,
    default_model: String,
    models: Vec<String>,
}

#[derive(Serialize)]
struct ProvidersDto {
    ok: bool,
    schema: u32,
    command: &'static str,
    pending: bool,
    providers: Vec<ProviderDto>,
}

#[derive(Serialize)]
struct ApplyDto {
    ok: bool,
    schema: u32,
    command: &'static str,
    already_active: bool,
    provider_id: u64,
    provider_name: String,
    model: String,
    changed_fields: Vec<String>,
    next_action: &'static str,
}

#[derive(Serialize)]
struct UndoDto {
    ok: bool,
    schema: u32,
    command: &'static str,
    undone_provider_id: u64,
    undone_provider_name: String,
    undone_model: String,
    changed_fields: Vec<String>,
    next_action: &'static str,
}

fn command_providers(backend: &mut dyn Backend, json: bool) -> Result<String, CliFailure> {
    let service = backend.open()?;
    let inspection = service.inspect_claude();
    let visible = service::visible_providers(service.providers());
    let current = service::current_provider_id(&inspection, &visible, service.last_record().map(|r| r.provider_id));
    let providers: Vec<ProviderDto> = visible
        .iter()
        .map(|provider| ProviderDto {
            id: provider.id,
            name: provider.name.clone(),
            current: current == Some(provider.id),
            default_model: provider.models.first().cloned().unwrap_or_default(),
            models: provider.models.clone(),
        })
        .collect();
    let dto = ProvidersDto { ok: true, schema: SCHEMA, command: "providers", pending: service.pending(), providers };
    if json {
        Ok(compact_json(&dto))
    } else {
        Ok(human_providers(&dto))
    }
}

fn command_apply(backend: &mut dyn Backend, provider_id: u64, model: &str, json: bool) -> Result<String, CliFailure> {
    let mut service = backend.open()?;
    let provider_name = match service.provider(provider_id).filter(|p| p.name != service::AUTO_IMPORT_NAME) {
        Some(provider) => provider.name.clone(),
        None => {
            return Err(CliFailure {
                exit: EXIT_USAGE,
                code: "PROVIDER_NOT_FOUND",
                message: format!("No saved provider has ID {provider_id}."),
                hint: "Run providers --json to see saved provider IDs and models.",
                retryable: false,
            });
        }
    };
    match service.provider(provider_id) {
        Some(provider) if provider.models.iter().any(|candidate| candidate == model) => {}
        _ => {
            return Err(CliFailure {
                exit: EXIT_USAGE,
                code: "MODEL_NOT_FOUND",
                message: format!("Model '{}' is not saved under provider {provider_id}.", clip(model, 96)),
                hint: "Run providers --json to see valid model IDs.",
                retryable: false,
            });
        }
    }
    if service.pending() {
        return Err(CliFailure::pending_write());
    }
    let outcome = backend.apply(&mut service, provider_id, model).map_err(map_apply_error)?;
    let changed_fields: Vec<String> = outcome
        .record
        .as_ref()
        .map(|record| record.changes.iter().map(|change| change.env_key.clone()).collect())
        .unwrap_or_default();
    let dto = ApplyDto {
        ok: true,
        schema: SCHEMA,
        command: "apply",
        already_active: outcome.already_active,
        provider_id,
        provider_name,
        model: model.to_string(),
        changed_fields,
        next_action: if outcome.already_active { "none" } else { "start_new_session" },
    };
    if json {
        Ok(compact_json(&dto))
    } else {
        Ok(human_apply(&dto))
    }
}

fn map_apply_error(error: ApplyError) -> CliFailure {
    match error.kind {
        ApplyErrorKind::SessionNotIdle => CliFailure::session_busy("written"),
        ApplyErrorKind::Other => {
            if error.message == service::PENDING_BLOCKED_MESSAGE {
                CliFailure::pending_write()
            } else if error.message.starts_with(APPLY_PARTIAL_PREFIX) {
                CliFailure {
                    exit: EXIT_FAILURE,
                    code: "PARTIAL_WRITE",
                    message: "Claude config was updated, but saving local history failed.".into(),
                    hint: "Do not retry blindly; open ClaudeSwitch.exe to verify and recover.",
                    retryable: false,
                }
            } else {
                CliFailure {
                    exit: EXIT_FAILURE,
                    code: "APPLY_FAILED",
                    message: clip(&error.message, 320),
                    hint: "Fix the reported issue before retrying. Nothing was written unless the message says otherwise.",
                    retryable: false,
                }
            }
        }
    }
}

fn is_guard_message(message: &str) -> bool {
    message.starts_with("检测到 Claude 会话正在回复或执行任务")
        || message.starts_with("检测到正在运行的 Claude 会话")
        || message.starts_with("无法确认 Claude 会话是否空闲")
}

fn map_undo_error(message: &str) -> CliFailure {
    if is_guard_message(message) {
        CliFailure::session_busy("undone")
    } else if message == service::PENDING_BLOCKED_MESSAGE {
        CliFailure::pending_write()
    } else if message.starts_with("没有可撤销的切换") {
        CliFailure {
            exit: EXIT_BLOCKED,
            code: "NOTHING_TO_UNDO",
            message: "No successful switch is available to undo.".into(),
            hint: "Apply a switch first.",
            retryable: false,
        }
    } else if message.starts_with(UNDO_PARTIAL_RESTORED) || message.starts_with(UNDO_PARTIAL_HISTORY) {
        CliFailure {
            exit: EXIT_FAILURE,
            code: "PARTIAL_UNDO",
            message: "Claude config was restored, but updating local history failed.".into(),
            hint: "Do not retry blindly; open ClaudeSwitch.exe to verify and recover.",
            retryable: false,
        }
    } else {
        CliFailure {
            exit: EXIT_BLOCKED,
            code: "UNDO_BLOCKED",
            message: clip(message, 320),
            hint: "Nothing was undone. Check the current config in ClaudeSwitch.exe before retrying.",
            retryable: false,
        }
    }
}

fn command_undo(backend: &mut dyn Backend, json: bool) -> Result<String, CliFailure> {
    let mut service = backend.open()?;
    if service.pending() {
        return Err(CliFailure::pending_write());
    }
    let record = backend.undo(&mut service).map_err(|message| map_undo_error(&message))?;
    let changed_fields: Vec<String> = record.changes.iter().map(|change| change.env_key.clone()).collect();
    let dto = UndoDto {
        ok: true,
        schema: SCHEMA,
        command: "undo",
        undone_provider_id: record.provider_id,
        undone_provider_name: record.provider_name.clone(),
        undone_model: record.model.clone(),
        changed_fields,
        next_action: "start_new_session",
    };
    if json {
        Ok(compact_json(&dto))
    } else {
        Ok(human_undo(&dto))
    }
}

fn human_providers(dto: &ProvidersDto) -> String {
    if dto.providers.is_empty() {
        return "No saved providers. Add one in ClaudeSwitch.exe.\n".to_string();
    }
    let rows: Vec<(String, String, &str, String)> = dto
        .providers
        .iter()
        .map(|provider| {
            let mut shown: Vec<String> = provider
                .models
                .iter()
                .take(8)
                .enumerate()
                .map(|(i, model)| if i == 0 { format!("{model}*") } else { model.clone() })
                .collect();
            if provider.models.len() > 8 {
                shown.push(format!("... (+{} more; use --json)", provider.models.len() - 8));
            }
            let models = if shown.is_empty() { "-".to_string() } else { shown.join(", ") };
            (
                provider.id.to_string(),
                clip(&provider.name, 32),
                if provider.current { "yes" } else { "-" },
                clip(&models, 160),
            )
        })
        .collect();
    let w_id = rows.iter().map(|r| r.0.chars().count()).max().unwrap_or(2).max(2);
    let w_name = rows.iter().map(|r| r.1.chars().count()).max().unwrap_or(4).max(4);
    let w_current = rows.iter().map(|r| r.2.len()).max().unwrap_or(7).max(7);
    let mut out = String::new();
    let _ = writeln!(out, "{:<w_id$}  {:<w_name$}  {:<w_current$}  MODELS (* = default)", "ID", "NAME", "CURRENT");
    for (id, name, current, models) in rows {
        let _ = writeln!(out, "{:<w_id$}  {:<w_name$}  {:<w_current$}  {}", id, name, current, models);
    }
    if dto.pending {
        out.push_str("WARNING: unresolved interrupted write (pending); apply/undo are blocked.\n");
    }
    out
}

fn human_apply(dto: &ApplyDto) -> String {
    let mut out = String::new();
    if dto.already_active {
        out.push_str("Already active; nothing written.\n");
    } else {
        out.push_str("Applied.\n");
        if !dto.changed_fields.is_empty() {
            let _ = writeln!(out, "changed: {}", dto.changed_fields.join(", "));
        }
    }
    let _ = writeln!(out, "provider: {} {}", dto.provider_id, clip(&dto.provider_name, 48));
    let _ = writeln!(out, "model: {}", clip(&dto.model, 160));
    if dto.next_action == "start_new_session" {
        out.push_str("next: start a new Claude Code session.\n");
    }
    out
}

fn human_undo(dto: &UndoDto) -> String {
    let mut out = String::new();
    out.push_str("Undone last switch.\n");
    let _ = writeln!(out, "undone: {} {} / {}", dto.undone_provider_id, clip(&dto.undone_provider_name, 48), clip(&dto.undone_model, 160));
    if !dto.changed_fields.is_empty() {
        let _ = writeln!(out, "changed: {}", dto.changed_fields.join(", "));
    }
    out.push_str("next: start a new Claude Code session.\n");
    out
}

/// 单行展示与错误摘要用：控制字符转空格，按 Unicode 字符截断，避免超长输出。
fn clip(text: &str, max_chars: usize) -> String {
    let cleaned: String = text.chars().map(|c| if c.is_control() { ' ' } else { c }).collect();
    let trimmed = cleaned.trim();
    if trimmed.chars().count() <= max_chars {
        return trimmed.to_string();
    }
    if max_chars <= 3 {
        return trimmed.chars().take(max_chars).collect();
    }
    let mut out: String = trimmed.chars().take(max_chars - 3).collect();
    out.push_str("...");
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{AuthMode, ProviderDraft};
    use serde_json::Value;
    use std::fs;
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicU64, Ordering};

    static NEXT_ID: AtomicU64 = AtomicU64::new(0);
    const KEY: &str = "test-cli-token-not-real-0123456789abcdef";
    const OLD_KEY: &str = "test-cli-old-apikey-not-real-fedcba9876543210";
    const OLD_MODEL: &str = "claude-cli-old-model";
    const NEW_MODEL: &str = "claude-cli-new-model";
    const SECOND_MODEL: &str = "claude-cli-second-model";
    const BUSY: &str = "检测到 Claude 会话正在回复或执行任务（PID 4242），请等当前回复结束后再切换或撤销";

    struct CliEnv {
        dir: PathBuf,
        settings: PathBuf,
        vault: PathBuf,
    }

    impl CliEnv {
        fn new(tag: &str) -> Self {
            let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
            let dir = std::env::temp_dir().join(format!("claude-switch-cli-test-{}-{}-{}", std::process::id(), tag, id));
            let _ = fs::remove_dir_all(&dir);
            fs::create_dir_all(&dir).unwrap();
            let settings = dir.join("settings.json");
            let vault = dir.join("state.dat");
            let initial = format!(
                "{{\n  \"env\": {{\n    \"ANTHROPIC_BASE_URL\": \"https://old.example.test\",\n    \"ANTHROPIC_API_KEY\": \"{OLD_KEY}\",\n    \"ANTHROPIC_MODEL\": \"{OLD_MODEL}\"\n  }},\n  \"theme\": \"dark\"\n}}\n"
            );
            fs::write(&settings, initial).unwrap();
            Self { dir, settings, vault }
        }

        fn service(&self) -> AppService {
            AppService::with_paths(self.settings.clone(), self.vault.clone()).unwrap()
        }

        fn add_provider(&self) -> u64 {
            let mut service = self.service();
            service
                .save_provider(
                    None,
                    ProviderDraft {
                        name: "Fixture Provider".into(),
                        base_url: "https://new.example.test".into(),
                        models_url: String::new(),
                        auth: AuthMode::Bearer,
                        api_key: KEY.into(),
                        models: vec![NEW_MODEL.into(), SECOND_MODEL.into()],
                    },
                )
                .unwrap()
        }

        fn settings_json(&self) -> Value {
            serde_json::from_slice(&fs::read(&self.settings).unwrap()).unwrap()
        }
    }

    impl Drop for CliEnv {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.dir);
        }
    }

    /// 隔离后端：用注入 guard 的库入口跑完整的 CLI 分发/输出/写盘，而不访问真实配置或进程。
    struct TestBackend {
        service: Option<AppService>,
        guard_error: Option<String>,
    }

    impl TestBackend {
        fn new(env: &CliEnv, guard_error: Option<&str>) -> Self {
            Self { service: Some(env.service()), guard_error: guard_error.map(str::to_string) }
        }
    }

    impl Backend for TestBackend {
        fn open(&mut self) -> Result<AppService, CliFailure> {
            Ok(self.service.take().expect("single open per test invocation"))
        }

        fn apply(&mut self, service: &mut AppService, provider_id: u64, model: &str) -> Result<ApplyOutcome, ApplyError> {
            let failure = self.guard_error.clone();
            let mut guard = || match &failure {
                Some(message) => Err(message.clone()),
                None => Ok(()),
            };
            service.apply_with_guard(provider_id, model, &mut guard)
        }

        fn undo(&mut self, service: &mut AppService) -> Result<SwitchRecord, String> {
            let failure = self.guard_error.clone();
            let mut guard = || match &failure {
                Some(message) => Err(message.clone()),
                None => Ok(()),
            };
            service.undo_last_with_guard(&mut guard)
        }
    }

    struct UnusedBackend;
    impl Backend for UnusedBackend {
        fn open(&mut self) -> Result<AppService, CliFailure> {
            panic!("help/version/parse errors must not open state")
        }
        fn apply(&mut self, _: &mut AppService, _: u64, _: &str) -> Result<ApplyOutcome, ApplyError> {
            unreachable!()
        }
        fn undo(&mut self, _: &mut AppService) -> Result<SwitchRecord, String> {
            unreachable!()
        }
    }

    fn os_args(args: &[&str]) -> Vec<OsString> {
        args.iter().map(OsString::from).collect()
    }

    fn invoke(env: &CliEnv, args: &[&str], guard_error: Option<&str>) -> Rendered {
        let mut backend = TestBackend::new(env, guard_error);
        execute_args(&os_args(args), &mut backend)
    }

    fn json(text: &str) -> Value {
        serde_json::from_str(text).expect("stdout must be exactly one JSON value")
    }

    #[test]
    fn help_version_and_usage_are_short_and_never_open_state() {
        let mut backend = UnusedBackend;
        let help = execute_args(&[], &mut backend);
        assert_eq!(help.exit, EXIT_OK);
        assert!(help.stderr.is_empty());
        assert!(help.stdout.lines().count() <= 22, "help must stay compact");
        for needle in ["providers [--json]", "apply --provider <ID> --model <MODEL>", "undo [--json]", "Exit: 0", "Start a new session"] {
            assert!(help.stdout.contains(needle) || (needle == "Start a new session" && help.stdout.contains("start a new session")), "help missing {needle}: {}", help.stdout);
        }
        let version = execute_args(&os_args(&["--version"]), &mut backend);
        assert_eq!(version.exit, 0);
        assert_eq!(version.stdout.trim(), format!("ClaudeSwitchCli {}", env!("CARGO_PKG_VERSION")));

        let bad = execute_args(&os_args(&["apply", "--provider", "not-a-number", "--model", "m", "--json"]), &mut backend);
        assert_eq!(bad.exit, EXIT_USAGE);
        assert!(bad.stderr.is_empty());
        let value = json(&bad.stdout);
        assert_eq!(value["ok"], false);
        assert_eq!(value["schema"], 1);
        assert_eq!(value["command"], "apply");
        assert_eq!(value["error"]["code"], "USAGE");
        assert_eq!(value["error"]["retryable"], false);

        let unknown = execute_args(&os_args(&["--api-key", "sk-never-reflect-this", "--json"]), &mut backend);
        assert_eq!(unknown.exit, EXIT_USAGE);
        assert!(!unknown.stdout.contains("sk-never-reflect") && !unknown.stderr.contains("sk-never-reflect"));
        let unknown_plain = execute_args(&os_args(&["--api-key", "sk-never-reflect-this"]), &mut backend);
        assert_eq!(unknown_plain.exit, EXIT_USAGE);
        assert!(unknown_plain.stdout.is_empty() && unknown_plain.stderr.contains("error[USAGE]"));
        assert!(!unknown_plain.stderr.contains("sk-never-reflect"));

        // `help` is only a command word in command position, not a model ID value.
        let parsed = parse_args(&os_args(&["apply", "--provider", "7", "--model", "help", "--json"])).unwrap();
        assert_eq!(parsed, Command::Apply { provider: 7, model: "help".into(), json: true });
        let parsed = parse_args(&os_args(&["apply", "--provider=7", "--model=model-x"])).unwrap();
        assert_eq!(parsed, Command::Apply { provider: 7, model: "model-x".into(), json: false });
    }

    #[test]
    fn providers_json_is_compact_structured_and_never_prints_secrets() {
        let env = CliEnv::new("providers");
        let id = env.add_provider();
        let rendered = invoke(&env, &["providers", "--json"], None);
        assert_eq!(rendered.exit, 0);
        assert!(rendered.stderr.is_empty());
        assert_eq!(rendered.stdout.lines().count(), 1, "JSON must be one compact line");
        let value = json(&rendered.stdout);
        assert_eq!(value["ok"], true);
        assert_eq!(value["schema"], 1);
        assert_eq!(value["command"], "providers");
        assert_eq!(value["pending"], false);
        let providers = value["providers"].as_array().unwrap();
        assert_eq!(providers.len(), 1, "internal auto-import snapshot must stay hidden");
        let p = &providers[0];
        assert_eq!(p["id"], id);
        assert_eq!(p["name"], "Fixture Provider");
        assert_eq!(p["current"], false);
        assert_eq!(p["default_model"], NEW_MODEL);
        assert_eq!(p["models"], serde_json::json!([NEW_MODEL, SECOND_MODEL]));
        assert!(p.get("api_key").is_none() && p.get("base_url").is_none());
        for secret in [KEY, OLD_KEY, "test-cli-", "ANTHROPIC_AUTH_TOKEN", "sk-"] {
            assert!(!rendered.stdout.contains(secret), "CLI output leaked forbidden text: {secret}");
        }
    }

    #[test]
    fn apply_providers_undo_round_trip_uses_real_persistence_and_guard_mapping() {
        let env = CliEnv::new("roundtrip");
        let id = env.add_provider();
        let id_text = id.to_string();

        // 真实 guard 拒绝：退出码/结构化错误可重试，配置一字不动，不回显内部 PID 细节。
        let before = fs::read(&env.settings).unwrap();
        let blocked = invoke(&env, &["apply", "--provider", &id_text, "--model", NEW_MODEL, "--json"], Some(BUSY));
        assert_eq!(blocked.exit, EXIT_BUSY);
        assert!(blocked.stderr.is_empty());
        let value = json(&blocked.stdout);
        assert_eq!(value["error"]["code"], "CLAUDE_BUSY");
        assert_eq!(value["error"]["retryable"], true);
        assert!(!blocked.stdout.contains("4242"));
        assert_eq!(fs::read(&env.settings).unwrap(), before);

        // 成功应用：CLI 返回机器可读摘要，磁盘确实切换，历史可用于撤销。
        let applied = invoke(&env, &["apply", "--provider", &id_text, "--model", NEW_MODEL, "--json"], None);
        assert_eq!(applied.exit, 0, "stdout={} stderr={}", applied.stdout, applied.stderr);
        assert!(applied.stderr.is_empty());
        let value = json(&applied.stdout);
        assert_eq!(value["ok"], true);
        assert_eq!(value["command"], "apply");
        assert_eq!(value["already_active"], false);
        assert_eq!(value["provider_id"], id);
        assert_eq!(value["provider_name"], "Fixture Provider");
        assert_eq!(value["model"], NEW_MODEL);
        assert_eq!(value["next_action"], "start_new_session");
        assert!(value["changed_fields"].as_array().unwrap().iter().any(|v| v == "ANTHROPIC_MODEL"));
        for secret in [KEY, OLD_KEY] {
            assert!(!applied.stdout.contains(secret) && !applied.stderr.contains(secret));
        }
        let disk = env.settings_json();
        assert_eq!(disk["env"]["ANTHROPIC_BASE_URL"], "https://new.example.test");
        assert_eq!(disk["env"]["ANTHROPIC_MODEL"], NEW_MODEL);
        assert_eq!(disk["env"]["ANTHROPIC_AUTH_TOKEN"], KEY);
        assert!(disk["env"].get("ANTHROPIC_API_KEY").is_none());
        assert_eq!(disk["theme"], "dark");

        // providers 的 current 由磁盘实际配置推导，不看“上次点过谁”。
        let listed = invoke(&env, &["providers", "--json"], None);
        let value = json(&listed.stdout);
        let p = &value["providers"][0];
        assert_eq!(p["id"], id);
        assert_eq!(p["current"], true);

        // 再次应用同一目标是幂等成功：不写配置，不改历史。
        let after_first = fs::read(&env.settings).unwrap();
        let again = invoke(&env, &["apply", "--provider", &id_text, "--model", NEW_MODEL, "--json"], None);
        assert_eq!(again.exit, 0);
        let value = json(&again.stdout);
        assert_eq!(value["already_active"], true);
        assert_eq!(value["changed_fields"], serde_json::json!([]));
        assert_eq!(value["next_action"], "none");
        assert_eq!(fs::read(&env.settings).unwrap(), after_first);

        // undo 也保留 guard：忙碌时拒绝且配置保持已应用状态。
        let refused = invoke(&env, &["undo", "--json"], Some(BUSY));
        assert_eq!(refused.exit, EXIT_BUSY);
        assert_eq!(json(&refused.stdout)["error"]["code"], "CLAUDE_BUSY");
        assert_eq!(json(&refused.stdout)["error"]["retryable"], true);
        assert_eq!(fs::read(&env.settings).unwrap(), after_first);

        let undone = invoke(&env, &["undo", "--json"], None);
        assert_eq!(undone.exit, 0, "stdout={} stderr={}", undone.stdout, undone.stderr);
        let value = json(&undone.stdout);
        assert_eq!(value["ok"], true);
        assert_eq!(value["command"], "undo");
        assert_eq!(value["undone_provider_id"], id);
        assert_eq!(value["undone_provider_name"], "Fixture Provider");
        assert_eq!(value["undone_model"], NEW_MODEL);
        assert_eq!(value["next_action"], "start_new_session");
        assert!(value["changed_fields"].as_array().unwrap().iter().any(|v| v == "ANTHROPIC_MODEL"));
        let restored = env.settings_json();
        assert_eq!(restored["env"]["ANTHROPIC_BASE_URL"], "https://old.example.test");
        assert_eq!(restored["env"]["ANTHROPIC_MODEL"], OLD_MODEL);
        assert_eq!(restored["env"]["ANTHROPIC_API_KEY"], OLD_KEY);
        assert!(restored["env"].get("ANTHROPIC_AUTH_TOKEN").is_none());
        assert_eq!(restored["theme"], "dark");

        let listed = invoke(&env, &["providers", "--json"], None);
        assert_eq!(json(&listed.stdout)["providers"][0]["current"], false);
        let nothing = invoke(&env, &["undo", "--json"], None);
        assert_eq!(nothing.exit, EXIT_BLOCKED);
        let value = json(&nothing.stdout);
        assert_eq!(value["error"]["code"], "NOTHING_TO_UNDO");
        assert_eq!(value["error"]["retryable"], false);
    }

    #[test]
    fn missing_provider_or_model_is_a_structured_usage_error_and_writes_nothing() {
        let env = CliEnv::new("not-found");
        let id = env.add_provider();
        let before = fs::read(&env.settings).unwrap();

        let missing_provider = invoke(&env, &["apply", "--provider", "999", "--model", NEW_MODEL, "--json"], None);
        assert_eq!(missing_provider.exit, EXIT_USAGE);
        assert_eq!(json(&missing_provider.stdout)["error"]["code"], "PROVIDER_NOT_FOUND");

        let id_text = id.to_string();
        let missing_model = invoke(&env, &["apply", "--provider", &id_text, "--model", "not-listed", "--json"], None);
        assert_eq!(missing_model.exit, EXIT_USAGE);
        let value = json(&missing_model.stdout);
        assert_eq!(value["error"]["code"], "MODEL_NOT_FOUND");
        assert!(value["error"]["hint"].as_str().unwrap().contains("providers"));
        assert_eq!(fs::read(&env.settings).unwrap(), before);

        // 内部自动导入快照不通过 CLI 暴露为可选供应商。
        let hidden = invoke(&env, &["apply", "--provider", "1", "--model", OLD_MODEL, "--json"], None);
        assert_eq!(hidden.exit, EXIT_USAGE);
        assert_eq!(json(&hidden.stdout)["error"]["code"], "PROVIDER_NOT_FOUND");
    }

    #[test]
    fn failure_codes_keep_partial_writes_distinct_from_clean_refusals() {
        let pending = map_apply_error(ApplyError::other(service::PENDING_BLOCKED_MESSAGE));
        assert_eq!((pending.exit, pending.code, pending.retryable), (EXIT_BLOCKED, "PENDING_WRITE", false));
        let partial = map_apply_error(ApplyError::other("Claude 配置已更新，但本地历史保存失败，请重启应用核对状态：disk full"));
        assert_eq!((partial.exit, partial.code, partial.retryable), (EXIT_FAILURE, "PARTIAL_WRITE", false));
        assert!(!partial.message.contains("disk full"));
        let failed = map_apply_error(ApplyError::other("配置文件结构错误：env 必须是 JSON 对象"));
        assert_eq!((failed.exit, failed.code), (EXIT_FAILURE, "APPLY_FAILED"));
        assert!(failed.message.contains("env"));

        let guard = map_undo_error("无法确认 Claude 会话是否空闲，已取消写入：timeout");
        assert_eq!((guard.exit, guard.code, guard.retryable), (EXIT_BUSY, "CLAUDE_BUSY", true));
        let pending = map_undo_error(service::PENDING_BLOCKED_MESSAGE);
        assert_eq!((pending.exit, pending.code), (EXIT_BLOCKED, "PENDING_WRITE"));
        let nothing = map_undo_error("没有可撤销的切换");
        assert_eq!((nothing.exit, nothing.code), (EXIT_BLOCKED, "NOTHING_TO_UNDO"));
        let partial = map_undo_error("Claude 配置已恢复，但本地历史保存失败，请重启应用核对状态：io");
        assert_eq!((partial.exit, partial.code, partial.retryable), (EXIT_FAILURE, "PARTIAL_UNDO", false));
        assert!(!partial.message.contains("：io"));
        let conflict = map_undo_error("配置已被其他程序修改，无法撤销");
        assert_eq!((conflict.exit, conflict.code), (EXIT_BLOCKED, "UNDO_BLOCKED"));
    }

    #[test]
    fn human_output_is_compact_structured_and_redacted() {
        let env = CliEnv::new("human");
        let id = env.add_provider();
        let id_text = id.to_string();
        let listed = invoke(&env, &["providers"], None);
        assert_eq!(listed.exit, 0);
        assert!(listed.stdout.lines().count() <= 3);
        assert!(listed.stdout.contains("MODELS (* = default)"));
        assert!(listed.stdout.contains("Fixture Provider"));
        assert!(listed.stdout.contains(&format!("{NEW_MODEL}*")));

        let applied = invoke(&env, &["apply", "--provider", &id_text, "--model", SECOND_MODEL], None);
        assert_eq!(applied.exit, 0);
        assert!(applied.stdout.lines().count() <= 5, "human apply output too long: {}", applied.stdout);
        assert!(applied.stdout.starts_with("Applied.\n"));
        assert!(applied.stdout.contains("provider: "));
        assert!(applied.stdout.contains("next: start a new Claude Code session."));
        assert!(!applied.stdout.contains(KEY));

        let listed = invoke(&env, &["providers"], None);
        assert!(listed.stdout.contains("yes"), "current marker missing: {}", listed.stdout);
        let undone = invoke(&env, &["undo"], None);
        assert_eq!(undone.exit, 0);
        assert!(undone.stdout.lines().count() <= 5);
        assert!(undone.stdout.starts_with("Undone last switch.\n"));
        assert!(!undone.stdout.contains(OLD_KEY) && !undone.stdout.contains(KEY));

        let empty = CliEnv::new("empty");
        let listed = invoke(&empty, &["providers"], None);
        assert_eq!(listed.stdout.trim(), "No saved providers. Add one in ClaudeSwitch.exe.");
    }
}