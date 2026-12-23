//! 无界面命令行入口：`ClaudeSwitch.exe <command>`（同一个发布 exe；不再单独构建 `ClaudeSwitchCli.exe`）。
//!
//! 入口分派在 `main`：无参数或带登录自启标记 `--autostart` 启动 GUI，其余参数交给本模块。
//! CLI 路径不初始化语言、窗口或托盘，也不提前取运行锁；各命令按原有规则自己取同一把锁。
//! Windows 发布版 exe 是 GUI 子系统，[`run`] 在写出第一行之前按需接入父控制台（`crate::console`）；
//! 从管道、重定向或 `Command::output()` 启动时沿用继承的标准句柄。
//!
//! 与 GUI 共用 `AppService`（同一加密供应商库、同一 Claude 配置、同一写前日志、崩溃恢复与撤销历史），
//! 并共用 GUI 的单实例互斥体：同一 Windows 登录会话内 GUI 或另一条 CLI 命令占用时直接返回
//! `APP_BUSY`，不让两个持有旧内存快照的进程互相覆盖供应商库。
//!
//! 对调用方的契约刻意保持小：人类默认得到短表格/几行结果；`--json` 在 stdout 输出恰好一个
//! 紧凑 JSON 对象（失败也一样），不输出 Key、配置原文、进度动画或堆栈。

use std::ffi::OsString;
use std::fmt::Write as _;
use std::fs::{self, OpenOptions};
use std::io::{self, IsTerminal, Write as _};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::Serialize;
use zeroize::Zeroizing;

use crate::inject::{self, InjectorField, InjectorInspection, InjectorSelections, InjectorValue};
use crate::instance::{InstanceError, InstanceGuard};
use crate::model::{
    apply_default_model, validate_provider_draft, AppData, AuthMode, Provider, ProviderDraft,
    SwitchRecord,
};
use crate::netcheck::{self, KeyCheckResult, KeyCheckStatus, ModelListResult, ModelListStatus};
use crate::proxy;
use crate::service::{self, AppService, ApplyError, ApplyOutcome};
use crate::vault::{self, Vault};

pub const SCHEMA: u32 = 1;
pub const EXIT_OK: i32 = 0;
pub const EXIT_USAGE: i32 = 2;
pub const EXIT_BUSY: i32 = 3;
pub const EXIT_BLOCKED: i32 = 4;
pub const EXIT_FAILURE: i32 = 5;

const APPLY_PARTIAL_PREFIX: &str = "Claude 配置已更新，但本地历史保存失败";
const UNDO_PARTIAL_RESTORED: &str = "Claude 配置已恢复，但本地历史保存失败";
const UNDO_PARTIAL_HISTORY: &str = "Claude 配置已恢复，但无法确认本地历史记录";
const EXPORT_SCHEMA: u32 = 1;
const MAX_IMPORT_BYTES: usize = 16 * 1024 * 1024;
const MAX_KEY_INPUT_BYTES: usize = 64 * 1024;

#[derive(Clone, Debug, PartialEq, Eq)]
enum KeySource {
    Argument(String),
    File(PathBuf),
    Stdin,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct ProviderFields {
    name: Option<String>,
    base_url: Option<String>,
    models_url: Option<String>,
    auth: Option<AuthMode>,
    key: Option<KeySource>,
    models: Option<Vec<String>>,
    default_model: Option<String>,
}

impl ProviderFields {
    fn has_any(&self) -> bool {
        self.name.is_some()
            || self.base_url.is_some()
            || self.models_url.is_some()
            || self.auth.is_some()
            || self.key.is_some()
            || self.models.is_some()
            || self.default_model.is_some()
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Command {
    Help,
    Version,
    Providers { json: bool },
    Add { fields: ProviderFields, json: bool },
    Edit { provider: u64, fields: ProviderFields, json: bool },
    Remove { provider: u64, json: bool },
    Models { provider: u64, json: bool },
    Check { provider: u64, model: Option<String>, json: bool },
    Apply { provider: u64, model: String, json: bool },
    Undo { json: bool },
    Export { out: PathBuf, force: bool, json: bool },
    Import { input: PathBuf, json: bool },
    ToolsStatus { json: bool },
    ToolsInstall { json: bool },
    InjectorStatus { json: bool },
    InjectorApply {
        selections: InjectorSelections,
        allow_takeover: bool,
        allow_bypass: bool,
        json: bool,
    },
    InjectorRestore { json: bool },
}

impl Command {
    fn wants_json(&self) -> bool {
        matches!(
            self,
            Self::Providers { json: true }
                | Self::Add { json: true, .. }
                | Self::Edit { json: true, .. }
                | Self::Remove { json: true, .. }
                | Self::Models { json: true, .. }
                | Self::Check { json: true, .. }
                | Self::Apply { json: true, .. }
                | Self::Undo { json: true }
                | Self::Export { json: true, .. }
                | Self::Import { json: true, .. }
                | Self::ToolsStatus { json: true }
                | Self::ToolsInstall { json: true }
                | Self::InjectorStatus { json: true }
                | Self::InjectorApply { json: true, .. }
                | Self::InjectorRestore { json: true }
        )
    }

    fn name(&self) -> Option<&'static str> {
        match self {
            Self::Help | Self::Version => None,
            Self::Providers { .. } => Some("providers"),
            Self::Add { .. } => Some("add"),
            Self::Edit { .. } => Some("edit"),
            Self::Remove { .. } => Some("remove"),
            Self::Models { .. } => Some("models"),
            Self::Check { .. } => Some("check"),
            Self::Apply { .. } => Some("apply"),
            Self::Undo { .. } => Some("undo"),
            Self::Export { .. } => Some("export"),
            Self::Import { .. } => Some("import"),
            Self::ToolsStatus { .. } => Some("tools.status"),
            Self::ToolsInstall { .. } => Some("tools.install"),
            Self::InjectorStatus { .. } => Some("injector.status"),
            Self::InjectorApply { .. } => Some("injector.apply"),
            Self::InjectorRestore { .. } => Some("injector.restore"),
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
            hint: "Run ClaudeSwitch --help.",
            retryable: false,
        }
    }

    fn app_busy() -> Self {
        Self {
            exit: EXIT_BUSY,
            code: "APP_BUSY",
            message: "ClaudeSwitch.exe is already running as the GUI or another CLI command.".into(),
            hint: "Close the GUI window or wait for the other CLI command to finish, then retry.",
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

    fn lock_failed(detail: String) -> Self {
        Self {
            exit: EXIT_FAILURE,
            code: "LOCK_FAILED",
            message: format!("Unable to acquire the single-writer lock ({detail})."),
            hint: "Close ClaudeSwitch.exe and retry; report the system error code if it persists.",
            retryable: true,
        }
    }

    fn state_error(prefix: &str, detail: &str) -> Self {
        Self {
            exit: EXIT_FAILURE,
            code: "STATE_ERROR",
            message: clip(&format!("{prefix}: {detail}"), 320),
            hint: "Check Claude settings and local app data, or open ClaudeSwitch.exe for details.",
            retryable: false,
        }
    }

    fn export_exists() -> Self {
        Self {
            exit: EXIT_BLOCKED,
            code: "EXPORT_EXISTS",
            message: "Export target already exists; nothing was overwritten.".into(),
            hint: "Pass --force to overwrite the existing file.",
            retryable: false,
        }
    }

    fn input_not_found() -> Self {
        Self {
            exit: EXIT_USAGE,
            code: "INPUT_NOT_FOUND",
            message: "Import file was not found.".into(),
            hint: "Check the path passed to --in and retry.",
            retryable: false,
        }
    }

    fn provider_not_found(provider_id: u64) -> Self {
        Self {
            exit: EXIT_USAGE,
            code: "PROVIDER_NOT_FOUND",
            message: format!("No saved provider has ID {provider_id}."),
            hint: "Run providers --json to see saved provider IDs and models.",
            retryable: false,
        }
    }

    fn invalid_provider(message: impl Into<String>) -> Self {
        Self {
            exit: EXIT_USAGE,
            code: "INVALID_PROVIDER",
            message: clip(&message.into(), 320),
            hint: "Check the provider fields (name, base URL, auth, key, models, default model) and retry.",
            retryable: false,
        }
    }

    fn key_input_error(message: impl Into<String>) -> Self {
        Self {
            exit: EXIT_USAGE,
            code: "KEY_INPUT_ERROR",
            message: message.into(),
            hint: "Provide the key via --key-file <FILE>, piped stdin with --key-stdin, or --key-file -.",
            retryable: false,
        }
    }

    fn key_input_not_found() -> Self {
        Self {
            exit: EXIT_USAGE,
            code: "INPUT_NOT_FOUND",
            message: "Key file was not found.".into(),
            hint: "Check the path passed to --key-file and retry.",
            retryable: false,
        }
    }

    fn auth_failed(message: impl Into<String>) -> Self {
        Self {
            exit: EXIT_FAILURE,
            code: "AUTH_FAILED",
            message: clip(&message.into(), 320),
            hint: "Check the provider API key/token and auth mode, then retry.",
            retryable: false,
        }
    }

    fn network_error(message: impl Into<String>) -> Self {
        Self {
            exit: EXIT_FAILURE,
            code: "NETWORK_ERROR",
            message: clip(&message.into(), 320),
            hint: "Check network connectivity, DNS, the Base URL and TLS certificate, then retry.",
            retryable: true,
        }
    }

    fn timeout_error(message: impl Into<String>) -> Self {
        Self {
            exit: EXIT_FAILURE,
            code: "TIMEOUT",
            message: clip(&message.into(), 320),
            hint: "Check network connectivity and the provider endpoint, then retry.",
            retryable: true,
        }
    }

    fn protocol_error(message: impl Into<String>) -> Self {
        Self {
            exit: EXIT_FAILURE,
            code: "PROTOCOL_ERROR",
            message: clip(&message.into(), 320),
            hint: "Check that the Base URL / models URL points to a compatible API endpoint.",
            retryable: false,
        }
    }

    fn http_error(message: impl Into<String>, http_status: Option<u16>) -> Self {
        let retryable = matches!(http_status, Some(429) | Some(500..=599));
        Self {
            exit: EXIT_FAILURE,
            code: "HTTP_ERROR",
            message: clip(&message.into(), 320),
            hint: if retryable {
                "The provider service is busy or unavailable; retry later."
            } else {
                "Check the provider endpoint and saved provider settings (base URL, models URL, model)."
            },
            retryable,
        }
    }

    fn invalid_json(message: impl Into<String>) -> Self {
        Self {
            exit: EXIT_USAGE,
            code: "INVALID_JSON",
            message: message.into(),
            hint: "Use plain JSON produced by `ClaudeSwitch export` (schema 1).",
            retryable: false,
        }
    }

    fn export_failed(message: impl Into<String>) -> Self {
        Self {
            exit: EXIT_FAILURE,
            code: "EXPORT_FAILED",
            message: message.into(),
            hint: "Check that the export directory is writable and retry.",
            retryable: false,
        }
    }

    fn import_failed(message: impl Into<String>) -> Self {
        Self {
            exit: EXIT_FAILURE,
            code: "IMPORT_FAILED",
            message: message.into(),
            hint: "Check that the import file is readable and the local data directory is writable.",
            retryable: false,
        }
    }
}

/// 运行期后端。真实实现持有单写者锁；单测可替换为使用临时路径的隔离后端。
trait Backend {
    fn open(&mut self) -> Result<AppService, CliFailure>;
    /// 只取本地供应商库路径（export/import 不打开 Claude 配置、不写入任何文件）。
    fn vault_path(&mut self) -> Result<PathBuf, CliFailure>;
    fn apply(&mut self, service: &mut AppService, provider_id: u64, model: &str) -> Result<ApplyOutcome, ApplyError>;
    fn undo(&mut self, service: &mut AppService) -> Result<SwitchRecord, String>;

    fn tool_status(&mut self) -> Result<crate::tools::ClaudeStatus, CliFailure> {
        Err(CliFailure::state_error("Tool status is unavailable in this backend", "not implemented"))
    }

    fn tool_release(&mut self, current: &str) -> Result<crate::tools::ReleaseCheckResult, CliFailure> {
        Ok(crate::tools::check_latest_for(current, &AtomicBool::new(false), crate::tools::RELEASE_TIMEOUT))
    }

    fn tool_install(&mut self) -> Result<crate::tools::InstallOutcome, CliFailure> {
        Err(CliFailure::state_error("Tool installation is unavailable in this backend", "not implemented"))
    }

    fn update_injector(
        &mut self,
        service: &mut AppService,
        selections: &[(InjectorField, Option<String>)],
        allow_takeover: bool,
        allow_bypass: bool,
    ) -> Result<Vec<InjectorField>, String> {
        service.update_injector(selections, allow_takeover, allow_bypass)
    }
}

struct RealBackend {
    _guard: Option<InstanceGuard>,
}

impl RealBackend {
    fn new() -> Self {
        Self { _guard: None }
    }

    fn ensure_guard(&mut self) -> Result<(), CliFailure> {
        if self._guard.is_none() {
            match InstanceGuard::acquire() {
                Ok(guard) => self._guard = Some(guard),
                Err(InstanceError::AlreadyRunning) => return Err(CliFailure::app_busy()),
                #[cfg(windows)]
                Err(InstanceError::Win32(code)) => {
                    return Err(CliFailure::lock_failed(format!("Win32 error {code}")));
                }
                #[cfg(not(windows))]
                Err(InstanceError::Io(code)) => {
                    return Err(CliFailure::lock_failed(format!("system error {code}")));
                }
                #[cfg(not(windows))]
                Err(InstanceError::Unavailable(message)) => {
                    return Err(CliFailure::lock_failed(clip(&message, 160)));
                }
            }
        }
        Ok(())
    }
}

impl Backend for RealBackend {
    fn open(&mut self) -> Result<AppService, CliFailure> {
        self.ensure_guard()?;
        AppService::new_default().map_err(|message| CliFailure::state_error("Unable to open local state", &message))
    }

    fn vault_path(&mut self) -> Result<PathBuf, CliFailure> {
        self.ensure_guard()?;
        vault::default_vault_path()
            .map_err(|message| CliFailure::state_error("Unable to determine local data path", &message))
    }

    fn apply(&mut self, service: &mut AppService, provider_id: u64, model: &str) -> Result<ApplyOutcome, ApplyError> {
        service.apply(provider_id, model)
    }

    fn undo(&mut self, service: &mut AppService) -> Result<SwitchRecord, String> {
        service.undo_last()
    }

    fn tool_status(&mut self) -> Result<crate::tools::ClaudeStatus, CliFailure> {
        // Read-only: no vault, Claude config, or single-writer lock is opened.
        Ok(crate::tools::inspect_claude())
    }

    fn tool_release(&mut self, current: &str) -> Result<crate::tools::ReleaseCheckResult, CliFailure> {
        // Same read-only proxy rule as `models` / `check`: a saved proxy.dat is honored without
        // creating or modifying it; no file means the legacy system/environment proxy behavior.
        let vault_path = vault::default_vault_path()
            .map_err(|message| CliFailure::state_error("Unable to determine local data path", &message))?;
        let proxy_config = load_request_proxy(&vault_path)?;
        let cancel = AtomicBool::new(false);
        Ok(match proxy_config.as_ref() {
            Some(config) => crate::tools::check_latest_for_with_proxy(config, current, &cancel, crate::tools::RELEASE_TIMEOUT),
            None => crate::tools::check_latest_for(current, &cancel, crate::tools::RELEASE_TIMEOUT),
        })
    }

    fn tool_install(&mut self) -> Result<crate::tools::InstallOutcome, CliFailure> {
        // Installation changes shared user state: serialize with GUI and other CLI writers.
        self.ensure_guard()?;
        crate::tools::install_latest_claude().map_err(tool_install_failure)
    }
}

fn tool_install_failure(err: crate::tools::InstallError) -> CliFailure {
    use crate::tools::InstallErrorKind as K;
    let (exit, message, hint) = match err.kind {
        K::UnsupportedPlatform => (EXIT_FAILURE, "Installing Claude Code is supported on Windows only.".to_string(), "Run this command on Windows 10 1809+ or Windows Server 2019+."),
        K::ExistingInstallUnusable => (EXIT_BLOCKED, "A Claude Code installation was found but could not run; nothing was installed or changed.".to_string(), "Repair the existing installation first, then run tools status claude-code again."),
        K::PowerShellMissing => (EXIT_FAILURE, "Windows PowerShell is required to run the official Claude Code installer.".to_string(), "Repair or enable Windows PowerShell 5.1, then retry."),
        K::LaunchFailed => (EXIT_FAILURE, "Could not start the official Claude Code installer.".to_string(), "Check that Windows can start programs and that security software is not blocking PowerShell, then retry."),
        K::InstallerFailed(code) => (EXIT_FAILURE, format!("The official Claude Code installer failed{}.", code.map_or(String::new(), |c| format!(" (exit code {c})"))), "Check the network or proxy, make sure downloads.claude.ai is reachable and no other installer is running, then retry."),
        K::PathUpdateFailed => (EXIT_FAILURE, "Claude Code was installed, but its bin directory could not be added to the current user's PATH.".to_string(), "Check permissions on your user environment, then retry installation to finish PATH setup."),
        K::VerificationFailed => (EXIT_FAILURE, "The installer finished, but a working Claude Code binary could not be verified.".to_string(), "Wait briefly for security software to finish scanning, then retry installation to repair it."),
    };
    CliFailure { exit, code: err.code(), message, hint, retryable: err.retryable() }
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

/// 登录自启标记的字面量。`autostart::LAUNCH_FLAG` 只在 Windows 编译并写入注册表启动项，
/// 这里保留同名常量供跨平台分派与测试核对。
const GUI_AUTOSTART_FLAG: &str = "--autostart";

/// `ClaudeSwitch` 可执行文件的参数是否应启动图形界面。
///
/// 无参数启动 GUI；带登录自启标记 `--autostart` 时仍走 GUI 自启路径（标记由 `autostart` 写入，
/// 未知/额外参数不会把它误派给 CLI）。其余任何参数——包括 `--help`、`--version` 和未知选项——
/// 都交给命令行入口。`--test-mode` 由 `main` 在调用本函数之前单独门禁，不属于这里的分派范围。
pub fn args_launch_gui<I, S>(args: I) -> bool
where
    I: IntoIterator<Item = S>,
    S: AsRef<std::ffi::OsStr>,
{
    let mut empty = true;
    for arg in args {
        empty = false;
        if arg.as_ref() == std::ffi::OsStr::new(GUI_AUTOSTART_FLAG) {
            return true;
        }
    }
    empty
}

/// 进程入口：`main` 直接返回本函数的退出码。正常与错误均不 panic；参数文本不回显。
pub fn run<I, T>(args: I) -> i32
where
    I: IntoIterator<Item = T>,
    T: Into<OsString>,
{
    #[cfg(windows)]
    crate::console::attach_parent_console_if_needed();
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
                Some("add") => Some("add"),
                Some("edit") => Some("edit"),
                Some("remove") => Some("remove"),
                Some("models") => Some("models"),
                Some("check") => Some("check"),
                Some("apply") => Some("apply"),
                Some("undo") => Some("undo"),
                Some("export") => Some("export"),
                Some("import") => Some("import"),
                Some("tools") => Some("tools"),
                Some("injector") => Some("injector"),
                _ => None,
            });
            return Rendered::failure(name, &failure, json_hint);
        }
    };
    let json = command.wants_json();
    let result = match &command {
        Command::Help => return Rendered::ok(format!("{}\n", help_text())),
        Command::Version => return Rendered::ok(format!("ClaudeSwitch {}\n", env!("CARGO_PKG_VERSION"))),
        Command::Providers { .. } => command_providers(backend, json),
        Command::Add { fields, .. } => command_add(backend, fields, json),
        Command::Edit { provider, fields, .. } => command_edit(backend, *provider, fields, json),
        Command::Remove { provider, .. } => command_remove(backend, *provider, json),
        Command::Models { provider, .. } => command_models(backend, *provider, json),
        Command::Check { provider, model, .. } => command_check(backend, *provider, model.as_deref(), json),
        Command::Apply { provider, model, .. } => command_apply(backend, *provider, model, json),
        Command::Undo { .. } => command_undo(backend, json),
        Command::Export { out, force, .. } => command_export(backend, out, *force, json),
        Command::Import { input, .. } => command_import(backend, input, json),
        Command::ToolsStatus { .. } => command_tools_status(backend, json),
        Command::ToolsInstall { .. } => command_tools_install(backend, json),
        Command::InjectorStatus { .. } => command_injector_status(backend, json),
        Command::InjectorApply { selections, allow_takeover, allow_bypass, .. } => {
            command_injector_change(backend, selections, *allow_takeover, *allow_bypass, "injector.apply", json)
        }
        Command::InjectorRestore { .. } => {
            let selections = inject::empty_selections();
            command_injector_change(backend, &selections, false, false, "injector.restore", json)
        }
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
        "add" => parse_add(&rest[1..], json),
        "edit" => parse_edit(&rest[1..], json),
        "remove" | "models" => parse_provider_only(&rest[0], &rest[1..], json),
        "check" => parse_check(&rest[1..], json),
        "apply" => parse_apply(&rest[1..], json),
        "export" => parse_export(&rest[1..], json),
        "import" => parse_import(&rest[1..], json),
        "tools" => parse_tools(&rest[1..], json),
        "injector" => parse_injector(&rest[1..], json),
        _ => Err(CliFailure::usage("Unknown command or option.")),
    }
}

fn parse_tools(args: &[&str], json: bool) -> Result<Command, CliFailure> {
    match args {
        ["status", "claude-code"] => Ok(Command::ToolsStatus { json }),
        ["install", "claude-code"] => Ok(Command::ToolsInstall { json }),
        _ => Err(CliFailure::usage(
            "tools supports: status claude-code [--json] | install claude-code [--json].",
        )),
    }
}

fn parse_injector(args: &[&str], json: bool) -> Result<Command, CliFailure> {
    match args {
        ["status"] => Ok(Command::InjectorStatus { json }),
        ["restore"] => Ok(Command::InjectorRestore { json }),
        ["apply", rest @ ..] => parse_injector_apply(rest, json),
        _ => Err(CliFailure::usage(
            "injector supports: status [--json] | restore [--json] | apply <preset flags> [--takeover] [--allow-bypass-permissions] [--json].",
        )),
    }
}

/// `injector apply` declares the complete desired state. Every named preset is written (or
/// explicitly adopted when already equal); omitted presets are restored only if this tool owns
/// them. Existing unmanaged values for omitted presets are never touched.
fn parse_injector_apply(args: &[&str], json: bool) -> Result<Command, CliFailure> {
    let mut selections = inject::empty_selections();
    let mut seen = [false; InjectorField::ALL.len()];
    let mut allow_takeover = false;
    let mut allow_bypass = false;
    let mut i = 0;
    while i < args.len() {
        let (opt, inline) = split_option(args[i]);
        if matches!(opt, "--takeover" | "--allow-bypass-permissions") {
            if inline.is_some() {
                return Err(CliFailure::usage(format!("{opt} does not take a value.")));
            }
            let slot = if opt == "--takeover" { &mut allow_takeover } else { &mut allow_bypass };
            if *slot {
                return Err(CliFailure::usage(format!("Duplicate {opt}.")));
            }
            *slot = true;
            i += 1;
            continue;
        }
        let field = match opt {
            "--disable-artifact" => InjectorField::DisableArtifact,
            "--default-mode" => InjectorField::DefaultMode,
            "--disable-nonessential-traffic" => InjectorField::DisableNonessentialTraffic,
            "--hide-attribution" => InjectorField::HideAttribution,
            "--disable-auto-updater" => InjectorField::DisableAutoUpdater,
            _ => return Err(CliFailure::usage("Invalid option for injector apply.")),
        };
        let index = InjectorField::ALL.iter().position(|candidate| *candidate == field).unwrap_or(0);
        if seen[index] {
            return Err(CliFailure::usage(format!("Duplicate {opt}.")));
        }
        seen[index] = true;
        let value = if field == InjectorField::DefaultMode {
            take_value(args, &mut i, inline, opt, "a permission mode")?.to_string()
        } else {
            if inline.is_some() {
                return Err(CliFailure::usage(format!("{opt} does not take a value.")));
            }
            i += 1;
            // Every single-valued preset has exactly one reviewed stored form.
            field.allowed().first().copied().unwrap_or_default().to_string()
        };
        if !field.accepts(&value) {
            return Err(CliFailure::usage(format!(
                "Unsupported value for {opt}. Allowed: {}.",
                field.allowed().join(", ")
            )));
        }
        selections[index] = (field, Some(value));
    }
    if !seen.iter().any(|chosen| *chosen) {
        return Err(CliFailure::usage(
            "injector apply requires at least one preset: --disable-artifact, --default-mode <MODE>, --disable-nonessential-traffic, --hide-attribution, --disable-auto-updater. Use injector restore to restore every managed field.",
        ));
    }
    Ok(Command::InjectorApply { selections, allow_takeover, allow_bypass, json })
}

fn parse_add(args: &[&str], json: bool) -> Result<Command, CliFailure> {
    let fields = parse_provider_fields(args, "add", false)?.1;
    if fields.name.is_none() {
        return Err(CliFailure::usage("add requires --name <NAME>."));
    }
    if fields.base_url.is_none() {
        return Err(CliFailure::usage("add requires --base-url <URL>."));
    }
    if fields.auth.is_none() {
        return Err(CliFailure::usage("add requires --auth <bearer|api_key>."));
    }
    if fields.models.is_none() {
        return Err(CliFailure::usage("add requires --models <MODEL1,MODEL2,...>."));
    }
    Ok(Command::Add { fields, json })
}

fn parse_edit(args: &[&str], json: bool) -> Result<Command, CliFailure> {
    let (provider, fields) = parse_provider_fields(args, "edit", true)?;
    let Some(provider) = provider else {
        return Err(CliFailure::usage("edit requires --provider <ID>."));
    };
    if !fields.has_any() {
        return Err(CliFailure::usage(
            "edit requires at least one of --name, --base-url, --models-url, --auth, --key, --key-file, --key-stdin, --models, --default-model.",
        ));
    }
    Ok(Command::Edit { provider, fields, json })
}

fn parse_provider_only(command: &str, args: &[&str], json: bool) -> Result<Command, CliFailure> {
    let mut provider: Option<u64> = None;
    let mut i = 0;
    while i < args.len() {
        let arg = args[i];
        let (opt, inline) = split_option(arg);
        if opt == "--provider" {
            if provider.is_some() {
                return Err(CliFailure::usage("Duplicate --provider."));
            }
            let value = take_value(args, &mut i, inline, "--provider", "a numeric ID")?;
            provider = Some(parse_provider_id(value)?);
        } else {
            return Err(CliFailure::usage(format!("Invalid option for {command}.")));
        }
    }
    let Some(provider) = provider else {
        return Err(CliFailure::usage(format!(
            "{command} requires --provider <ID>."
        )));
    };
    if command == "remove" {
        Ok(Command::Remove { provider, json })
    } else {
        Ok(Command::Models { provider, json })
    }
}

fn parse_check(args: &[&str], json: bool) -> Result<Command, CliFailure> {
    let mut provider: Option<u64> = None;
    let mut model: Option<String> = None;
    let mut i = 0;
    while i < args.len() {
        let arg = args[i];
        let (opt, inline) = split_option(arg);
        match opt {
            "--provider" => {
                if provider.is_some() {
                    return Err(CliFailure::usage("Duplicate --provider."));
                }
                let value = take_value(args, &mut i, inline, "--provider", "a numeric ID")?;
                provider = Some(parse_provider_id(value)?);
            }
            "--model" => {
                if model.is_some() {
                    return Err(CliFailure::usage("Duplicate --model."));
                }
                let value = take_value(args, &mut i, inline, "--model", "a model ID")?;
                model = Some(parse_model(value)?);
            }
            _ => return Err(CliFailure::usage("Invalid option for check.")),
        }
    }
    let Some(provider) = provider else {
        return Err(CliFailure::usage("check requires --provider <ID>."));
    };
    Ok(Command::Check { provider, model, json })
}

fn split_option(arg: &str) -> (&str, Option<&str>) {
    if arg.starts_with("--") {
        if let Some((name, value)) = arg.split_once('=') {
            return (name, Some(value));
        }
    }
    (arg, None)
}

fn take_value<'a>(
    args: &'a [&str],
    i: &mut usize,
    inline: Option<&'a str>,
    flag: &str,
    what: &str,
) -> Result<&'a str, CliFailure> {
    if let Some(value) = inline {
        *i += 1;
        return Ok(value);
    }
    let Some(value) = args.get(*i + 1).copied() else {
        return Err(CliFailure::usage(format!("{flag} requires {what}.")));
    };
    *i += 2;
    Ok(value)
}

fn parse_auth_mode(raw: &str) -> Result<AuthMode, CliFailure> {
    match raw.trim() {
        "bearer" => Ok(AuthMode::Bearer),
        "api_key" => Ok(AuthMode::ApiKey),
        _ => Err(CliFailure::usage(
            "Invalid --auth value; expected bearer or api_key.",
        )),
    }
}

fn parse_models_list(raw: &str) -> Vec<String> {
    raw.split([',', '\n', '\r'])
        .map(str::trim)
        .filter(|item| !item.is_empty())
        .map(str::to_string)
        .collect()
}

fn parse_provider_fields(
    args: &[&str],
    command: &str,
    allow_provider: bool,
) -> Result<(Option<u64>, ProviderFields), CliFailure> {
    let mut provider: Option<u64> = None;
    let mut fields = ProviderFields::default();
    let mut i = 0;
    while i < args.len() {
        let arg = args[i];
        let (opt, inline) = split_option(arg);
        match opt {
            "--provider" if allow_provider => {
                if provider.is_some() {
                    return Err(CliFailure::usage("Duplicate --provider."));
                }
                let value = take_value(args, &mut i, inline, "--provider", "a numeric ID")?;
                provider = Some(parse_provider_id(value)?);
            }
            "--name" => {
                if fields.name.is_some() {
                    return Err(CliFailure::usage("Duplicate --name."));
                }
                let value = take_value(args, &mut i, inline, "--name", "a provider name")?;
                fields.name = Some(value.to_string());
            }
            "--base-url" => {
                if fields.base_url.is_some() {
                    return Err(CliFailure::usage("Duplicate --base-url."));
                }
                let value = take_value(args, &mut i, inline, "--base-url", "a URL")?;
                fields.base_url = Some(value.to_string());
            }
            "--models-url" => {
                if fields.models_url.is_some() {
                    return Err(CliFailure::usage("Duplicate --models-url."));
                }
                let value = take_value(args, &mut i, inline, "--models-url", "a URL (or empty to clear)")?;
                fields.models_url = Some(value.to_string());
            }
            "--auth" => {
                if fields.auth.is_some() {
                    return Err(CliFailure::usage("Duplicate --auth."));
                }
                let value = take_value(args, &mut i, inline, "--auth", "bearer or api_key")?;
                fields.auth = Some(parse_auth_mode(value)?);
            }
            "--models" => {
                if fields.models.is_some() {
                    return Err(CliFailure::usage("Duplicate --models."));
                }
                let value = take_value(args, &mut i, inline, "--models", "a comma-separated model list")?;
                fields.models = Some(parse_models_list(value));
            }
            "--default-model" => {
                if fields.default_model.is_some() {
                    return Err(CliFailure::usage("Duplicate --default-model."));
                }
                let value = take_value(args, &mut i, inline, "--default-model", "a model ID")?;
                fields.default_model = Some(value.to_string());
            }
            "--key" => {
                if fields.key.is_some() {
                    return Err(CliFailure::usage("Only one key source may be provided."));
                }
                let value = take_value(args, &mut i, inline, "--key", "an API key/token")?;
                fields.key = Some(KeySource::Argument(value.to_string()));
            }
            "--key-file" => {
                if fields.key.is_some() {
                    return Err(CliFailure::usage("Only one key source may be provided."));
                }
                let value = take_value(args, &mut i, inline, "--key-file", "a file path")?;
                fields.key = Some(if value == "-" {
                    KeySource::Stdin
                } else {
                    KeySource::File(parse_path_option(value, "--key-file")?)
                });
            }
            "--key-stdin" => {
                if inline.is_some() {
                    return Err(CliFailure::usage(format!("Invalid option for {command}.")));
                }
                if fields.key.is_some() {
                    return Err(CliFailure::usage("Only one key source may be provided."));
                }
                fields.key = Some(KeySource::Stdin);
                i += 1;
            }
            _ => return Err(CliFailure::usage(format!("Invalid option for {command}."))),
        }
    }
    Ok((provider, fields))
}

fn parse_export(args: &[&str], json: bool) -> Result<Command, CliFailure> {
    let mut out: Option<PathBuf> = None;
    let mut force = false;
    let mut i = 0;
    while i < args.len() {
        let arg = args[i];
        if arg == "--out" {
            if out.is_some() {
                return Err(CliFailure::usage("Duplicate --out."));
            }
            let Some(value) = args.get(i + 1) else {
                return Err(CliFailure::usage("--out requires a file path."));
            };
            out = Some(parse_path_option(value, "--out")?);
            i += 2;
        } else if let Some(value) = arg.strip_prefix("--out=") {
            if out.is_some() {
                return Err(CliFailure::usage("Duplicate --out."));
            }
            out = Some(parse_path_option(value, "--out")?);
            i += 1;
        } else if arg == "--force" {
            if force {
                return Err(CliFailure::usage("Duplicate --force."));
            }
            force = true;
            i += 1;
        } else {
            return Err(CliFailure::usage("Invalid option for export."));
        }
    }
    match out {
        Some(out) => Ok(Command::Export { out, force, json }),
        None => Err(CliFailure::usage("export requires --out <FILE>.")),
    }
}

fn parse_import(args: &[&str], json: bool) -> Result<Command, CliFailure> {
    let mut input: Option<PathBuf> = None;
    let mut i = 0;
    while i < args.len() {
        let arg = args[i];
        if arg == "--in" {
            if input.is_some() {
                return Err(CliFailure::usage("Duplicate --in."));
            }
            let Some(value) = args.get(i + 1) else {
                return Err(CliFailure::usage("--in requires a file path."));
            };
            input = Some(parse_path_option(value, "--in")?);
            i += 2;
        } else if let Some(value) = arg.strip_prefix("--in=") {
            if input.is_some() {
                return Err(CliFailure::usage("Duplicate --in."));
            }
            input = Some(parse_path_option(value, "--in")?);
            i += 1;
        } else {
            return Err(CliFailure::usage("Invalid option for import."));
        }
    }
    match input {
        Some(input) => Ok(Command::Import { input, json }),
        None => Err(CliFailure::usage("import requires --in <FILE>.")),
    }
}

fn parse_path_option(raw: &str, option: &str) -> Result<PathBuf, CliFailure> {
    if raw.is_empty() || raw.chars().any(char::is_control) {
        return Err(CliFailure::usage(format!(
            "{option} must be a non-empty path without control characters."
        )));
    }
    let path = PathBuf::from(raw);
    if path.file_name().is_none() {
        return Err(CliFailure::usage(format!("{option} must name a file.")));
    }
    Ok(path)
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
        "ClaudeSwitch {} - control Claude model config from the command line\n\
\n\
USAGE\n\
  ClaudeSwitch providers [--json]\n\
  ClaudeSwitch add --name <NAME> --base-url <URL> --auth <bearer|api_key> --models <LIST> [key] [--default-model <M>] [--models-url <URL>] [--json]\n\
  ClaudeSwitch edit --provider <ID> [--name <N>] [--base-url <URL>] [--auth <bearer|api_key>] [--models <LIST>] [--default-model <M>] [--models-url <URL>] [key] [--json]\n\
  ClaudeSwitch remove --provider <ID> [--json]\n\
  ClaudeSwitch models --provider <ID> [--json]\n\
  ClaudeSwitch check --provider <ID> [--model <MODEL>] [--json]\n\
  ClaudeSwitch apply --provider <ID> --model <MODEL> [--json]\n\
  ClaudeSwitch undo [--json]\n\
  ClaudeSwitch export --out <FILE> [--force] [--json]\n\
  ClaudeSwitch import --in <FILE> [--json]\n\
  ClaudeSwitch tools <status|install> claude-code [--json]\n\
  ClaudeSwitch injector status|restore [--json]\n\
  ClaudeSwitch injector apply <presets> [--takeover] [--allow-bypass-permissions] [--json]\n\
  ClaudeSwitch --version | --help\n\
COMMANDS\n\
  providers  List saved providers/models; current=yes marks the on-disk config.\n\
  add/edit/remove  Manage saved providers under the single-writer lock; never touch Claude config.\n\
  models     Fetch the provider model list online and print model IDs (GET /models).\n\
  check      Verify the provider key with a minimal Messages request; the key is never printed.\n\
  apply      Switch Claude to a saved provider and model.\n\
  undo       Restore fields changed by the last successful apply.\n\
  export     Write visible providers to a plaintext JSON file (contains keys; 0600 on Unix).\n\
  import     Merge providers from an export file into the vault; never touches Claude config.\n\
  tools status|install  Read Claude Code version/path/update hint, or install native latest (no-op if present).\n\
  injector   Inspect, apply, or restore reversible Claude settings presets (apply flags: --disable-artifact, --default-mode <MODE>, --disable-nonessential-traffic, --hide-attribution, --disable-auto-updater).\n\
\n\
CONTRACT\n\
  Windows: no arguments opens the GUI; any command or option here runs the CLI without a window.\n\
  Key flags for add/edit: --key-file <FILE> (or -), --key-stdin, or piped stdin; --key <KEY> exists but lands in history/ps.\n\
  Close the GUI before commands that write state. apply/undo write Claude config directly (no running-session check); start a new session after applying.\n\
  --json prints one compact object on stdout, including errors. Keys are never printed.\n\
  Exit: 0 ok (already active/installed counts), 2 usage/not found/invalid input, 3 busy/retry, 4 blocked, 5 failure.\n",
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
struct ToolInstallationDto {
    source: &'static str,
    version: Option<String>,
    binary_path: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    launcher_path: Option<String>,
    on_path: bool,
    healthy: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    issue: Option<&'static str>,
}

#[derive(Serialize)]
struct ToolUpdateDto {
    channel: &'static str,
    state: &'static str,
    installed_version: Option<String>,
    latest_version: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    reason: Option<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    http_status: Option<u16>,
    elapsed_ms: u64,
}

#[derive(Serialize)]
struct ToolsStatusDto {
    ok: bool,
    schema: u32,
    command: &'static str,
    tool: &'static str,
    supported: bool,
    installed: bool,
    version: Option<String>,
    binary_path: Option<String>,
    source: Option<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    launcher_path: Option<String>,
    on_path: bool,
    multiple: bool,
    installations: Vec<ToolInstallationDto>,
    update: ToolUpdateDto,
}

#[derive(Serialize)]
struct ToolsInstallDto {
    ok: bool,
    schema: u32,
    command: &'static str,
    tool: &'static str,
    channel: &'static str,
    already_installed: bool,
    version: String,
    binary_path: String,
    source: &'static str,
    on_path: bool,
    path_added: bool,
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
    key_trust: &'static str,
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

#[derive(Serialize)]
struct ExportProviderDto<'a> {
    name: &'a str,
    base_url: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    models_url: Option<&'a str>,
    auth: AuthMode,
    api_key: &'a str,
    models: &'a [String],
    default_model: &'a str,
    #[serde(skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    model_context_windows: &'a std::collections::BTreeMap<String, u64>,
    #[serde(skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    model_output_tokens: &'a std::collections::BTreeMap<String, u64>,
}

#[derive(Serialize)]
struct ExportFileDto<'a> {
    schema: u32,
    providers: Vec<ExportProviderDto<'a>>,
}

#[derive(Serialize)]
struct ExportDto {
    ok: bool,
    schema: u32,
    command: &'static str,
    path: String,
    providers: usize,
}

#[derive(Serialize)]
struct ImportDto {
    ok: bool,
    schema: u32,
    command: &'static str,
    imported: usize,
    skipped: usize,
    renamed: usize,
}

#[derive(Serialize)]
struct ProviderMutationDto {
    ok: bool,
    schema: u32,
    command: &'static str,
    provider_id: u64,
    name: String,
    auth: AuthMode,
    base_url: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    models_url: Option<String>,
    default_model: String,
    models: Vec<String>,
}

#[derive(Serialize)]
struct RemoveDto {
    ok: bool,
    schema: u32,
    command: &'static str,
    provider_id: u64,
    name: String,
}

#[derive(Serialize)]
struct ModelsDto {
    ok: bool,
    schema: u32,
    command: &'static str,
    provider_id: u64,
    provider_name: String,
    models: Vec<String>,
}

#[derive(Serialize)]
struct CheckDto {
    ok: bool,
    schema: u32,
    command: &'static str,
    provider_id: u64,
    provider_name: String,
    model: String,
    usable: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    http_status: Option<u16>,
    elapsed_ms: u64,
    summary: String,
}

#[derive(Serialize)]
struct InjectorFieldDto {
    id: &'static str,
    path: &'static str,
    #[serde(rename = "type")]
    value_type: &'static str,
    allowed: Vec<&'static str>,
    /// `absent`, `present` (value is one of the closed presets), `other` (a different value,
    /// deliberately not echoed), or `unsupported` (wrong JSON type).
    state: &'static str,
    /// Only a value from the closed preset list is ever emitted, never an arbitrary external value.
    value: Option<String>,
    owned: bool,
    applied: bool,
}

#[derive(Serialize)]
struct InjectorStatusDto {
    ok: bool,
    schema: u32,
    command: &'static str,
    pending: bool,
    fields: Vec<InjectorFieldDto>,
}

#[derive(Serialize)]
struct InjectorChangeDto {
    ok: bool,
    schema: u32,
    command: &'static str,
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

fn load_vault(path: &Path) -> Result<AppData, CliFailure> {
    Vault::new(path.to_path_buf())
        .load()
        .map_err(|err| CliFailure::state_error("Unable to load local provider vault", &err))
}

fn save_vault(path: &Path, data: &AppData) -> Result<(), CliFailure> {
    Vault::new(path.to_path_buf())
        .save(data)
        .map_err(|err| CliFailure::state_error("Unable to save local provider vault", &err))
}

fn visible_provider(data: &AppData, provider_id: u64) -> Option<&Provider> {
    service::visible_providers(&data.providers)
        .into_iter()
        .find(|provider| provider.id == provider_id)
}

/// Saved proxy preferences for CLI online actions (`models` / `check`), stored beside the vault
/// and shared with the GUI. No file yet means legacy behavior (system/environment proxy rules).
fn load_request_proxy(vault_path: &Path) -> Result<Option<proxy::ProxyConfig>, CliFailure> {
    proxy::load_proxy(&proxy::proxy_path_for_vault(vault_path)).map_err(|err| {
        CliFailure::state_error("Unable to load saved proxy settings", &err)
    })
}

fn load_visible_provider(backend: &mut dyn Backend, provider_id: u64) -> Result<Provider, CliFailure> {
    let vault_path = backend.vault_path()?;
    let data = load_vault(&vault_path)?;
    visible_provider(&data, provider_id)
        .cloned()
        .ok_or_else(|| CliFailure::provider_not_found(provider_id))
}

fn draft_from_provider(provider: &Provider) -> ProviderDraft {
    ProviderDraft {
        name: provider.name.clone(),
        base_url: provider.base_url.clone(),
        models_url: provider.models_url.clone().unwrap_or_default(),
        auth: provider.auth,
        api_key: provider.api_key.clone(),
        models: provider.models.clone(),
    }
}

fn validate_provider_fields(
    draft: ProviderDraft,
    default_model: Option<&str>,
) -> Result<Provider, CliFailure> {
    let mut normalized = validate_provider_draft(&draft)
        .map_err(|err| CliFailure::invalid_provider(format!("Provider is invalid: {err}")))?;
    if let Some(default) = default_model {
        apply_default_model(&mut normalized.models, default)
            .map_err(|err| CliFailure::invalid_provider(format!("Provider is invalid: {err}")))?;
    }
    Ok(normalized)
}

fn read_limited_key(reader: &mut impl io::Read) -> Result<Zeroizing<String>, CliFailure> {
    let mut bytes = Zeroizing::new(Vec::new());
    let mut chunk = [0u8; 4096];
    loop {
        match reader.read(&mut chunk) {
            Ok(0) => break,
            Ok(got) => {
                if bytes.len().saturating_add(got) > MAX_KEY_INPUT_BYTES {
                    return Err(CliFailure::key_input_error("Key input is too large."));
                }
                bytes.extend_from_slice(&chunk[..got]);
            }
            Err(_) => return Err(CliFailure::key_input_error("Unable to read key input.")),
        }
    }
    let text = std::str::from_utf8(&bytes)
        .map_err(|_| CliFailure::key_input_error("Key input must be valid UTF-8 text."))?;
    Ok(Zeroizing::new(text.to_string()))
}

fn read_key_source(source: KeySource) -> Result<Zeroizing<String>, CliFailure> {
    match source {
        KeySource::Argument(value) => Ok(Zeroizing::new(value)),
        KeySource::Stdin => {
            let stdin = io::stdin();
            let mut lock = stdin.lock();
            read_limited_key(&mut lock)
        }
        KeySource::File(path) => {
            let metadata = match fs::metadata(&path) {
                Ok(metadata) => metadata,
                Err(err) if err.kind() == io::ErrorKind::NotFound => {
                    return Err(CliFailure::key_input_not_found())
                }
                Err(_) => return Err(CliFailure::key_input_error("Unable to inspect the key file.")),
            };
            if !metadata.is_file() {
                return Err(CliFailure::key_input_error("Key file path is not a regular file."));
            }
            if metadata.len() > MAX_KEY_INPUT_BYTES as u64 {
                return Err(CliFailure::key_input_error("Key file is too large."));
            }
            let mut file = match fs::File::open(&path) {
                Ok(file) => file,
                Err(err) if err.kind() == io::ErrorKind::NotFound => {
                    return Err(CliFailure::key_input_not_found())
                }
                Err(_) => return Err(CliFailure::key_input_error("Unable to read the key file.")),
            };
            read_limited_key(&mut file)
        }
    }
}

fn resolve_add_key(fields: &ProviderFields) -> Result<Zeroizing<String>, CliFailure> {
    match &fields.key {
        Some(source) => read_key_source(source.clone()),
        None => {
            if io::stdin().is_terminal() {
                return Err(CliFailure::usage(
                    "add requires a key via --key-file <FILE>, --key-stdin, --key <KEY>, or piped stdin.",
                ));
            }
            let stdin = io::stdin();
            let mut lock = stdin.lock();
            read_limited_key(&mut lock)
        }
    }
}

fn provider_mutation_dto(command: &'static str, provider: &Provider) -> ProviderMutationDto {
    ProviderMutationDto {
        ok: true,
        schema: SCHEMA,
        command,
        provider_id: provider.id,
        name: provider.name.clone(),
        auth: provider.auth,
        base_url: provider.base_url.clone(),
        models_url: provider.models_url.clone(),
        default_model: provider.models.first().cloned().unwrap_or_default(),
        models: provider.models.clone(),
    }
}

fn command_add(backend: &mut dyn Backend, fields: &ProviderFields, json: bool) -> Result<String, CliFailure> {
    let key = resolve_add_key(fields)?;
    let draft = ProviderDraft {
        name: fields.name.clone().unwrap_or_default(),
        base_url: fields.base_url.clone().unwrap_or_default(),
        models_url: fields.models_url.clone().unwrap_or_default(),
        auth: fields.auth.unwrap_or_default(),
        api_key: key.to_string(),
        models: fields.models.clone().unwrap_or_default(),
    };
    let normalized = validate_provider_fields(draft, fields.default_model.as_deref())?;
    let vault_path = backend.vault_path()?;
    let mut data = load_vault(&vault_path)?;
    let id = data
        .add_provider(draft_from_provider(&normalized))
        .map_err(|err| CliFailure::invalid_provider(format!("Provider is invalid: {err}")))?;
    save_vault(&vault_path, &data)?;
    let provider = data
        .provider(id)
        .cloned()
        .ok_or_else(|| CliFailure::state_error("Unable to read saved provider", "missing after save"))?;
    let dto = provider_mutation_dto("add", &provider);
    if json {
        Ok(compact_json(&dto))
    } else {
        Ok(human_provider_mutation("Added", &dto))
    }
}

fn command_edit(
    backend: &mut dyn Backend,
    provider_id: u64,
    fields: &ProviderFields,
    json: bool,
) -> Result<String, CliFailure> {
    let key = match &fields.key {
        Some(source) => Some(read_key_source(source.clone())?),
        None => None,
    };
    let vault_path = backend.vault_path()?;
    let mut data = load_vault(&vault_path)?;
    let existing = visible_provider(&data, provider_id)
        .cloned()
        .ok_or_else(|| CliFailure::provider_not_found(provider_id))?;
    let draft = ProviderDraft {
        name: fields.name.clone().unwrap_or_else(|| existing.name.clone()),
        base_url: fields.base_url.clone().unwrap_or_else(|| existing.base_url.clone()),
        models_url: fields
            .models_url
            .clone()
            .unwrap_or_else(|| existing.models_url.clone().unwrap_or_default()),
        auth: fields.auth.unwrap_or(existing.auth),
        api_key: key
            .map(|value| value.to_string())
            .unwrap_or_else(|| existing.api_key.clone()),
        models: fields.models.clone().unwrap_or_else(|| existing.models.clone()),
    };
    let normalized = validate_provider_fields(draft, fields.default_model.as_deref())?;
    data.update_provider(provider_id, draft_from_provider(&normalized))
        .map_err(|err| CliFailure::invalid_provider(format!("Provider is invalid: {err}")))?;
    save_vault(&vault_path, &data)?;
    let provider = data
        .provider(provider_id)
        .cloned()
        .ok_or_else(|| CliFailure::state_error("Unable to read updated provider", "missing after save"))?;
    let dto = provider_mutation_dto("edit", &provider);
    if json {
        Ok(compact_json(&dto))
    } else {
        Ok(human_provider_mutation("Updated", &dto))
    }
}

fn command_remove(backend: &mut dyn Backend, provider_id: u64, json: bool) -> Result<String, CliFailure> {
    let vault_path = backend.vault_path()?;
    let mut data = load_vault(&vault_path)?;
    let name = visible_provider(&data, provider_id)
        .map(|provider| provider.name.clone())
        .ok_or_else(|| CliFailure::provider_not_found(provider_id))?;
    if !data.remove_provider(provider_id) {
        return Err(CliFailure::provider_not_found(provider_id));
    }
    save_vault(&vault_path, &data)?;
    let dto = RemoveDto {
        ok: true,
        schema: SCHEMA,
        command: "remove",
        provider_id,
        name,
    };
    if json {
        Ok(compact_json(&dto))
    } else {
        Ok(format!(
            "Removed provider {}: {}\n",
            provider_id,
            clip(&dto.name, 48)
        ))
    }
}

fn command_models(backend: &mut dyn Backend, provider_id: u64, json: bool) -> Result<String, CliFailure> {
    let provider = load_visible_provider(backend, provider_id)?;
    let proxy_config = load_request_proxy(&backend.vault_path()?)?;
    let cancel = AtomicBool::new(false);
    let result = match proxy_config.as_ref() {
        Some(config) => netcheck::fetch_models_with_proxy(&provider, &cancel, netcheck::DEFAULT_TIMEOUT, config),
        None => netcheck::fetch_models(&provider, &cancel),
    };
    match result.status {
        ModelListStatus::Success | ModelListStatus::Empty => {
            let dto = ModelsDto {
                ok: true,
                schema: SCHEMA,
                command: "models",
                provider_id,
                provider_name: provider.name.clone(),
                models: result.models,
            };
            if json {
                Ok(compact_json(&dto))
            } else if dto.models.is_empty() {
                Ok("No models returned.\n".to_string())
            } else {
                let mut out = dto.models.join("\n");
                out.push('\n');
                Ok(out)
            }
        }
        _ => Err(map_model_list_failure(&result)),
    }
}

fn command_check(
    backend: &mut dyn Backend,
    provider_id: u64,
    model: Option<&str>,
    json: bool,
) -> Result<String, CliFailure> {
    let provider = load_visible_provider(backend, provider_id)?;
    let model = match model {
        Some(model) => {
            if !provider.models.iter().any(|candidate| candidate == model) {
                return Err(CliFailure {
                    exit: EXIT_USAGE,
                    code: "MODEL_NOT_FOUND",
                    message: format!(
                        "Model '{}' is not saved under provider {provider_id}.",
                        clip(model, 96)
                    ),
                    hint: "Run providers --json to see valid model IDs.",
                    retryable: false,
                });
            }
            model.to_string()
        }
        None => provider.models.first().cloned().ok_or_else(|| {
            CliFailure::invalid_provider("Provider has no models to check.")
        })?,
    };
    let proxy_config = load_request_proxy(&backend.vault_path()?)?;
    let cancel = AtomicBool::new(false);
    let result = match proxy_config.as_ref() {
        Some(config) => netcheck::check_key_with_proxy(&provider, &model, &cancel, netcheck::DEFAULT_TIMEOUT, config),
        None => netcheck::check_key(&provider, &model, &cancel),
    };
    match result.status {
        KeyCheckStatus::Usable => {
            let dto = CheckDto {
                ok: true,
                schema: SCHEMA,
                command: "check",
                provider_id,
                provider_name: provider.name.clone(),
                model,
                usable: true,
                http_status: result.http_status,
                elapsed_ms: result.elapsed_ms,
                summary: result.summary,
            };
            if json {
                Ok(compact_json(&dto))
            } else {
                Ok(format!(
                    "Key usable: provider {} {} / {}\n{}\n",
                    dto.provider_id,
                    clip(&dto.provider_name, 48),
                    clip(&dto.model, 160),
                    clip(&dto.summary, 200)
                ))
            }
        }
        _ => Err(map_check_failure(&result)),
    }
}

fn map_model_list_failure(result: &ModelListResult) -> CliFailure {
    let summary = result.summary.clone();
    match result.status {
        ModelListStatus::AuthFailed | ModelListStatus::Forbidden => CliFailure::auth_failed(summary),
        ModelListStatus::NetworkError | ModelListStatus::Cancelled => CliFailure::network_error(summary),
        ModelListStatus::Timeout => CliFailure::timeout_error(summary),
        ModelListStatus::ProtocolError => CliFailure::protocol_error(summary),
        ModelListStatus::InvalidInput => CliFailure::invalid_provider(summary),
        _ => CliFailure::http_error(summary, result.http_status),
    }
}

fn map_check_failure(result: &KeyCheckResult) -> CliFailure {
    let summary = result.summary.clone();
    match result.status {
        KeyCheckStatus::AuthFailed | KeyCheckStatus::Forbidden => CliFailure::auth_failed(summary),
        KeyCheckStatus::NetworkError | KeyCheckStatus::Cancelled => CliFailure::network_error(summary),
        KeyCheckStatus::Timeout => CliFailure::timeout_error(summary),
        KeyCheckStatus::ProtocolError => CliFailure::protocol_error(summary),
        KeyCheckStatus::InvalidInput => CliFailure::invalid_provider(summary),
        _ => CliFailure::http_error(summary, result.http_status),
    }
}

fn lo_path(p: &Path) -> String {
    p.to_string_lossy().into_owned()
}

fn tool_update_dto(result: Option<crate::tools::ReleaseCheckResult>, current: Option<&str>) -> ToolUpdateDto {
    use crate::tools::{ReleaseFailure, ReleaseState};
    let Some(result) = result else {
        return ToolUpdateDto {
            channel: crate::tools::CHANNEL,
            state: "not_applicable",
            installed_version: current.map(str::to_string),
            latest_version: None,
            reason: None,
            http_status: None,
            elapsed_ms: 0,
        };
    };
    let (state, reason) = match &result.state {
        ReleaseState::UpToDate => ("up_to_date", None),
        ReleaseState::UpdateAvailable { .. } => ("update_available", None),
        ReleaseState::Unknown { reason } => ("unknown", Some(*reason)),
    };
    let reason = reason.map(|r: ReleaseFailure| r.code());
    ToolUpdateDto {
        channel: result.channel,
        state,
        installed_version: Some(result.installed_version),
        latest_version: result.latest_version,
        reason,
        http_status: result.http_status,
        elapsed_ms: result.elapsed_ms,
    }
}

fn human_tool_status(status: &crate::tools::ClaudeStatus, update: &ToolUpdateDto) -> String {
    let mut out = String::new();
    if !status.supported {
        out.push_str("Claude Code tooling: unsupported on this platform\n");
        return out;
    }
    let Some(primary) = status.primary() else {
        out.push_str("Claude Code: not installed\n");
        out.push_str("Update: not checked\n");
        return out;
    };
    if primary.healthy() {
        out.push_str(&format!("Claude Code: installed ({})\n", primary.source.as_str()));
        out.push_str(&format!("Version: {}\n", primary.version.as_deref().unwrap_or("unknown")));
    } else {
        out.push_str("Claude Code: installation found but not usable\n");
        out.push_str(&format!("Issue: {}\n", primary.issue.map_or("unknown", |i| i.code())));
    }
    out.push_str(&format!("Binary: {}\n", lo_path(&primary.binary_path)));
    if let Some(launcher) = &primary.launcher_path {
        out.push_str(&format!("Launcher: {}\n", lo_path(launcher)));
    }
    out.push_str(&format!("PATH: {}\n", if primary.on_path { "available" } else { "not on PATH" }));
    if update.state != "not_applicable" {
        let line = match update.state {
            "up_to_date" => format!("up to date (latest {})", update.latest_version.as_deref().unwrap_or("unknown")),
            "update_available" => format!("update available: {} (installed {}, latest channel)", update.latest_version.as_deref().unwrap_or("unknown"), update.installed_version.as_deref().unwrap_or("unknown")),
            "unknown" => format!("unable to check ({})", update.reason.unwrap_or("unknown")),
            _ => "not checked".to_string(),
        };
        out.push_str(&format!("Update: {line}\n"));
    }
    if status.installations.len() > 1 {
        out.push_str("Other installations:\n");
        for (i, inst) in status.installations.iter().enumerate() {
            if Some(i) == status.primary_index() { continue; }
            out.push_str(&format!("  {} {} ({}){}\n", inst.source.as_str(), inst.version.as_deref().unwrap_or("unusable"), lo_path(&inst.binary_path), if inst.on_path { " [on PATH]" } else { "" }));
        }
    }
    out
}

fn command_tools_status(backend: &mut dyn Backend, json: bool) -> Result<String, CliFailure> {
    let status = backend.tool_status()?;
    let current = status.current_version().map(str::to_string);
    let release = match current.as_deref() {
        Some(version) => Some(backend.tool_release(version)?),
        None => None,
    };
    let update = tool_update_dto(release, current.as_deref());
    if json {
        let primary = status.primary();
        let dto = ToolsStatusDto {
            ok: true,
            schema: SCHEMA,
            command: "tools.status",
            tool: "claude-code",
            supported: status.supported,
            installed: status.installed(),
            version: primary.and_then(|p| p.version.clone()),
            binary_path: primary.map(|p| lo_path(&p.binary_path)),
            source: primary.map(|p| p.source.as_str()),
            launcher_path: primary.and_then(|p| p.launcher_path.as_ref().map(|l| lo_path(l))),
            on_path: primary.is_some_and(|p| p.on_path),
            multiple: status.installations.len() > 1,
            installations: status.installations.iter().map(|p| ToolInstallationDto {
                source: p.source.as_str(),
                version: p.version.clone(),
                binary_path: lo_path(&p.binary_path),
                launcher_path: p.launcher_path.as_ref().map(|l| lo_path(l)),
                on_path: p.on_path,
                healthy: p.healthy(),
                issue: p.issue.map(|e| e.code()),
            }).collect(),
            update,
        };
        Ok(compact_json(&dto))
    } else {
        Ok(human_tool_status(&status, &update))
    }
}

fn command_tools_install(backend: &mut dyn Backend, json: bool) -> Result<String, CliFailure> {
    let outcome = backend.tool_install()?;
    if json {
        let dto = ToolsInstallDto {
            ok: true,
            schema: SCHEMA,
            command: "tools.install",
            tool: "claude-code",
            channel: crate::tools::CHANNEL,
            already_installed: outcome.already_installed,
            version: outcome.version,
            binary_path: lo_path(&outcome.binary_path),
            source: outcome.source.as_str(),
            on_path: outcome.on_path,
            path_added: outcome.path_added,
        };
        Ok(compact_json(&dto))
    } else if outcome.already_installed {
        let change = if outcome.path_added { "added the native bin directory to current user PATH; open a new terminal to use claude" } else { "no changes were made" };
        Ok(format!(
            "Claude Code {} is already installed ({}) and left unchanged; {}.\nBinary: {}\nPATH: {}\n",
            outcome.version,
            outcome.source.as_str(),
            change,
            lo_path(&outcome.binary_path),
            if outcome.on_path { "available" } else { "not on PATH" },
        ))
    } else {
        Ok(format!(
            "Installed Claude Code {} (native, latest channel).\nBinary: {}\nPATH: {}\n",
            outcome.version,
            lo_path(&outcome.binary_path),
            if outcome.path_added { "added to current user PATH; open a new terminal to use claude" } else if outcome.on_path { "already available" } else { "not on PATH" },
        ))
    }
}

fn human_provider_mutation(verb: &str, dto: &ProviderMutationDto) -> String {
    let mut out = format!(
        "{verb} provider {}: {}\n",
        dto.provider_id,
        clip(&dto.name, 48)
    );
    let _ = writeln!(out, "base_url: {}", clip(&dto.base_url, 160));
    if let Some(models_url) = &dto.models_url {
        let _ = writeln!(out, "models_url: {}", clip(models_url, 160));
    }
    let _ = writeln!(
        out,
        "auth: {}",
        match dto.auth {
            AuthMode::Bearer => "bearer",
            AuthMode::ApiKey => "api_key",
        }
    );
    let _ = writeln!(out, "default_model: {}", clip(&dto.default_model, 160));
    out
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
        key_trust: outcome.key_trust.code(),
    };
    if json {
        Ok(compact_json(&dto))
    } else {
        Ok(human_apply(&dto))
    }
}

fn map_apply_error(error: ApplyError) -> CliFailure {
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

fn map_undo_error(message: &str) -> CliFailure {
    if message == service::PENDING_BLOCKED_MESSAGE {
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

fn injector_fields(inspection: &InjectorInspection) -> Vec<InjectorFieldDto> {
    InjectorField::ALL
        .into_iter()
        .map(|field| {
            let observed = inspection.value(field);
            let (state, value) = match observed {
                InjectorValue::Absent => ("absent", None),
                InjectorValue::Text(text) | InjectorValue::Object(text) if field.accepts(text) => {
                    ("present", Some(text.clone()))
                }
                InjectorValue::Unsupported => ("unsupported", None),
                // Deliberately never echo a value outside the reviewed closed presets.
                _ => ("other", None),
            };
            let owned = inspection.meta.owned(field);
            InjectorFieldDto {
                id: field.id(),
                path: field.json_path(),
                value_type: if field.is_object() { "object" } else { "string" },
                allowed: field.allowed().to_vec(),
                state,
                value,
                owned: owned.is_some(),
                applied: owned.is_some_and(|entry| observed.matches_stored(field, &entry.written)),
            }
        })
        .collect()
}

fn command_injector_status(backend: &mut dyn Backend, json: bool) -> Result<String, CliFailure> {
    let service = backend.open()?;
    let inspection = service.inspect_injector().map_err(|_| CliFailure {
        exit: EXIT_FAILURE,
        code: "STATE_ERROR",
        message: "Unable to read Claude settings for the injector.".into(),
        hint: "Make sure the Claude settings file exists, is readable, and is valid JSON, then retry.",
        retryable: false,
    })?;
    let dto = InjectorStatusDto {
        ok: true,
        schema: SCHEMA,
        command: "injector.status",
        pending: service.pending(),
        fields: injector_fields(&inspection),
    };
    if json {
        Ok(compact_json(&dto))
    } else {
        Ok(human_injector_status(&dto))
    }
}

/// Translate backend failures into fixed CLI messages. The service's detailed text can contain an
/// existing external value (takeover refusal); that value is configuration content and is never
/// forwarded to stdout or stderr. Callers can read `injector status --json` for preset states.
fn map_injector_update_error(message: &str) -> CliFailure {
    if message == service::PENDING_BLOCKED_MESSAGE {
        CliFailure::pending_write()
    } else if message.starts_with("Claude 配置已更新，但本地注入记录保存失败") {
        CliFailure {
            exit: EXIT_FAILURE,
            code: "PARTIAL_WRITE",
            message: "Claude settings were updated, but saving local injector records failed.".into(),
            hint: "Do not retry blindly; open ClaudeSwitch.exe to verify and recover before making more changes.",
            retryable: false,
        }
    } else if message.contains("已被其他程序修改或删除") {
        CliFailure {
            exit: EXIT_BLOCKED,
            code: "INJECTOR_CONFLICT",
            message: "A managed injector field was changed or removed outside ClaudeSwitch; nothing was written.".into(),
            hint: "Review Claude settings and resolve the external edit before retrying.",
            retryable: false,
        }
    } else if message.contains("已有其他值") {
        CliFailure {
            exit: EXIT_BLOCKED,
            code: "CONFIRM_REQUIRED",
            message: "An existing value differs from the requested injector preset; nothing was written.".into(),
            hint: "Review Claude settings, then pass --takeover to replace it. The original value is remembered for restore.",
            retryable: false,
        }
    } else if message.contains("bypassPermissions 会跳过") {
        CliFailure {
            exit: EXIT_BLOCKED,
            code: "CONFIRM_REQUIRED",
            message: "bypassPermissions skips most permission prompts and safety checks; nothing was written.".into(),
            hint: "Pass --allow-bypass-permissions only if you explicitly accept that risk.",
            retryable: false,
        }
    } else if message.contains("现有值不是") {
        CliFailure {
            exit: EXIT_BLOCKED,
            code: "INJECTOR_UNSUPPORTED",
            message: "An existing value has a JSON type or structure the injector cannot take over; nothing was written.".into(),
            hint: "Change or remove that value in Claude settings yourself, then retry.",
            retryable: false,
        }
    } else if message.starts_with("保存注入记录失败")
        || message.starts_with("无法保存配置注入写前日志")
        || message.starts_with("写入 Claude 配置失败")
    {
        CliFailure {
            exit: EXIT_FAILURE,
            code: "INJECTOR_FAILED",
            message: "The injector could not save its records or update Claude settings; the change was not committed.".into(),
            hint: "Check Claude settings permissions/format and local app data, then run injector status before retrying.",
            retryable: false,
        }
    } else {
        CliFailure {
            exit: EXIT_FAILURE,
            code: "STATE_ERROR",
            message: "Unable to inspect or update Claude settings for the injector.".into(),
            hint: "Check that Claude settings and local app data are readable, valid, and writable.",
            retryable: false,
        }
    }
}

fn command_injector_change(
    backend: &mut dyn Backend,
    selections: &[(InjectorField, Option<String>)],
    allow_takeover: bool,
    allow_bypass: bool,
    command: &'static str,
    json: bool,
) -> Result<String, CliFailure> {
    let mut service = backend.open()?;
    if service.pending() {
        return Err(CliFailure::pending_write());
    }
    let changed = backend
        .update_injector(&mut service, selections, allow_takeover, allow_bypass)
        .map_err(|message| map_injector_update_error(&message))?;
    let changed_fields: Vec<String> = changed.iter().map(|field| field.id().to_string()).collect();
    let next_action = if changed_fields.is_empty() { "none" } else { "start_new_session" };
    let dto = InjectorChangeDto {
        ok: true,
        schema: SCHEMA,
        command,
        changed_fields,
        next_action,
    };
    if json {
        Ok(compact_json(&dto))
    } else {
        Ok(human_injector_change(&dto))
    }
}

fn human_injector_status(dto: &InjectorStatusDto) -> String {
    let mut out = String::new();
    let _ = writeln!(out, "{:<31}  {:<12}  {:<5}  {:<7}  VALUE", "FIELD", "STATE", "OWNED", "APPLIED");
    for field in &dto.fields {
        let _ = writeln!(
            out,
            "{:<31}  {:<12}  {:<5}  {:<7}  {}",
            field.id,
            field.state,
            if field.owned { "yes" } else { "no" },
            if field.applied { "yes" } else { "no" },
            field.value.as_deref().unwrap_or("-"),
        );
    }
    if dto.pending {
        out.push_str("WARNING: unresolved interrupted write (pending); injector changes are blocked.\n");
    }
    out
}

fn human_injector_change(dto: &InjectorChangeDto) -> String {
    if dto.changed_fields.is_empty() {
        return "Injector: no settings changed.\n".to_string();
    }
    let mut out = String::new();
    out.push_str(if dto.command == "injector.restore" { "Injector restored.\n" } else { "Injector updated.\n" });
    let _ = writeln!(out, "changed: {}", dto.changed_fields.join(", "));
    out.push_str("next: start a new Claude Code session.\n");
    out
}

fn command_export(
    backend: &mut dyn Backend,
    out: &Path,
    force: bool,
    json: bool,
) -> Result<String, CliFailure> {
    let vault_path = backend.vault_path()?;
    if !force {
        match fs::symlink_metadata(out) {
            Ok(_) => return Err(CliFailure::export_exists()),
            Err(err) if err.kind() == io::ErrorKind::NotFound => {}
            Err(_) => return Err(CliFailure::export_failed("Unable to inspect the export target.")),
        }
    }

    let data = Vault::new(vault_path)
        .load()
        .map_err(|err| CliFailure::state_error("Unable to load local provider vault", &err))?;
    let visible = service::visible_providers(&data.providers);
    let providers: Vec<ExportProviderDto<'_>> = visible
        .into_iter()
        .map(|provider| ExportProviderDto {
            name: &provider.name,
            base_url: &provider.base_url,
            models_url: provider.models_url.as_deref(),
            auth: provider.auth,
            api_key: &provider.api_key,
            models: &provider.models,
            default_model: provider.models.first().map(String::as_str).unwrap_or(""),
            model_context_windows: &provider.model_context_windows,
            model_output_tokens: &provider.model_output_tokens,
        })
        .collect();
    let count = providers.len();
    let file = ExportFileDto {
        schema: EXPORT_SCHEMA,
        providers,
    };
    let mut encoded = serde_json::to_vec_pretty(&file)
        .map_err(|_| CliFailure::export_failed("Unable to encode the export file."))?;
    encoded.push(b'\n');
    let encoded = Zeroizing::new(encoded);
    write_export_atomic(out, &encoded, force)?;

    let path_text = out.to_string_lossy().into_owned();
    if json {
        Ok(compact_json(&ExportDto {
            ok: true,
            schema: SCHEMA,
            command: "export",
            path: path_text,
            providers: count,
        }))
    } else {
        Ok(format!(
            "Exported {count} provider(s) to {path_text}.\nWarning: the export file is plaintext JSON and contains API keys/tokens; keep it private (mode 0600 on Unix).\n"
        ))
    }
}

fn command_import(
    backend: &mut dyn Backend,
    input: &Path,
    json: bool,
) -> Result<String, CliFailure> {
    let raw = Zeroizing::new(read_import_file(input)?);
    // Parsing, validation and merge rules are shared with the GUI tool. The CLI vocabulary
    // below is unchanged: INVALID_JSON for a bad document/entry, IMPORT_FAILED for vault work.
    let entries = crate::export::parse_import_json(&raw).map_err(import_error_to_cli)?;
    let vault_path = backend.vault_path()?;
    let mut data = Vault::new(vault_path.clone())
        .load()
        .map_err(|err| CliFailure::state_error("Unable to load local provider vault", &err))?;
    let counts = crate::export::merge_imported(&mut data, entries).map_err(import_error_to_cli)?;
    Vault::new(vault_path)
        .save(&data)
        .map_err(|err| CliFailure::state_error("Unable to save local provider vault", &err))?;

    if json {
        Ok(compact_json(&ImportDto {
            ok: true,
            schema: SCHEMA,
            command: "import",
            imported: counts.imported,
            skipped: counts.skipped,
            renamed: counts.renamed,
        }))
    } else {
        Ok(format!(
            "Imported {}, skipped {}, renamed {}.\n",
            counts.imported, counts.skipped, counts.renamed
        ))
    }
}

fn read_import_file(path: &Path) -> Result<Vec<u8>, CliFailure> {
    let metadata = match fs::metadata(path) {
        Ok(metadata) => metadata,
        Err(err) if err.kind() == io::ErrorKind::NotFound => return Err(CliFailure::input_not_found()),
        Err(_) => return Err(CliFailure::import_failed("Unable to inspect the import file.")),
    };
    if !metadata.is_file() {
        return Err(CliFailure::import_failed("Import path is not a regular file."));
    }
    if metadata.len() > MAX_IMPORT_BYTES as u64 {
        return Err(CliFailure::invalid_json("Import file is too large."));
    }
    let bytes = match fs::read(path) {
        Ok(bytes) => bytes,
        Err(err) if err.kind() == io::ErrorKind::NotFound => return Err(CliFailure::input_not_found()),
        Err(_) => return Err(CliFailure::import_failed("Unable to read the import file.")),
    };
    if bytes.len() > MAX_IMPORT_BYTES {
        return Err(CliFailure::invalid_json("Import file is too large."));
    }
    Ok(bytes)
}

/// Keep the CLI's stable English error vocabulary while sharing import rules with the GUI.
fn import_error_to_cli(err: crate::export::ImportError) -> CliFailure {
    use crate::export::ImportError as E;
    match err {
        E::InvalidJson { line, column } => CliFailure::invalid_json(format!(
            "Import file is not valid JSON or does not match schema 1 (line {}, column {}).",
            line, column
        )),
        E::UnsupportedSchema { found } => CliFailure::invalid_json(format!(
            "Unsupported import schema version {}; expected {}.",
            found, EXPORT_SCHEMA
        )),
        E::InvalidProvider { position, reason } => CliFailure::invalid_json(format!(
            "Provider entry {position} is invalid: {}",
            clip(&reason, 200)
        )),
        E::InvalidDefaultModel { position } => CliFailure::invalid_json(format!(
            "Provider entry {position} has an invalid default_model."
        )),
        E::DefaultModelNotListed { position } => CliFailure::invalid_json(format!(
            "Provider entry {position} default_model is not listed in models."
        )),
        E::AddProvider { position, reason } => CliFailure::import_failed(format!(
            "Unable to add provider entry {position}: {}",
            clip(&reason, 200)
        )),
        _ => CliFailure::import_failed("Unable to import provider configuration."),
    }
}

static EXPORT_TEMP_SEQ: AtomicU64 = AtomicU64::new(0);

fn export_temp_path(path: &Path) -> PathBuf {
    let seq = EXPORT_TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_nanos())
        .unwrap_or(0);
    let name = format!(".claude-switch-export-{}-{nanos:x}-{seq:x}.tmp", std::process::id());
    path.with_file_name(name)
}

fn write_export_atomic(path: &Path, bytes: &[u8], force: bool) -> Result<(), CliFailure> {
    if path.file_name().is_none() {
        return Err(CliFailure::export_failed("Export path must name a file."));
    }
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent)
                .map_err(|_| CliFailure::export_failed("Unable to create the export directory."))?;
        }
    }

    let mut temp: Option<PathBuf> = None;
    for _ in 0..8 {
        let candidate = export_temp_path(path);
        let mut options = OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        match options.open(&candidate) {
            Ok(mut file) => {
                #[cfg(unix)]
                {
                    use std::os::unix::fs::PermissionsExt;
                    if fs::set_permissions(&candidate, fs::Permissions::from_mode(0o600)).is_err() {
                        drop(file);
                        let _ = fs::remove_file(&candidate);
                        return Err(CliFailure::export_failed(
                            "Unable to set permissions on the export file.",
                        ));
                    }
                }
                let write_result = file.write_all(bytes).and_then(|_| file.sync_all());
                drop(file);
                if write_result.is_err() {
                    let _ = fs::remove_file(&candidate);
                    return Err(CliFailure::export_failed("Unable to write the export file."));
                }
                temp = Some(candidate);
                break;
            }
            Err(err) if err.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(_) => {
                return Err(CliFailure::export_failed(
                    "Unable to create a temporary export file.",
                ))
            }
        }
    }
    let Some(temp) = temp else {
        return Err(CliFailure::export_failed(
            "Unable to create a temporary export file after retries.",
        ));
    };
    if !force {
        match fs::symlink_metadata(path) {
            Ok(_) => {
                let _ = fs::remove_file(&temp);
                return Err(CliFailure::export_exists());
            }
            Err(err) if err.kind() == io::ErrorKind::NotFound => {}
            Err(_) => {
                let _ = fs::remove_file(&temp);
                return Err(CliFailure::export_failed("Unable to inspect the export target."));
            }
        }
    }
    if fs::rename(&temp, path).is_err() {
        let _ = fs::remove_file(&temp);
        return Err(CliFailure::export_failed("Unable to replace the export file."));
    }
    Ok(())
}

fn human_providers(dto: &ProvidersDto) -> String {
    if dto.providers.is_empty() {
        return "No saved providers. Add one with `ClaudeSwitch add` or in the ClaudeSwitch GUI.\n".to_string();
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
    if dto.key_trust == "failed" {
        out.push_str("warning: could not pre-approve the key in Claude Code trust config; Claude Code may ask you to trust it.\n");
    }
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
    use crate::inject::HIDDEN_ATTRIBUTION_JSON;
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

    /// 隔离后端：用临时路径的库入口跑完整的 CLI 分发/输出/写盘，而不访问真实配置或进程。
    struct TestBackend {
        settings: PathBuf,
        vault: PathBuf,
    }

    impl TestBackend {
        fn new(env: &CliEnv) -> Self {
            Self {
                settings: env.settings.clone(),
                vault: env.vault.clone(),
            }
        }
    }

    impl Backend for TestBackend {
        fn open(&mut self) -> Result<AppService, CliFailure> {
            AppService::with_paths(self.settings.clone(), self.vault.clone())
                .map_err(|message| CliFailure::state_error("Unable to open local state", &message))
        }

        fn vault_path(&mut self) -> Result<PathBuf, CliFailure> {
            Ok(self.vault.clone())
        }

        fn apply(&mut self, service: &mut AppService, provider_id: u64, model: &str) -> Result<ApplyOutcome, ApplyError> {
            service.apply(provider_id, model)
        }

        fn undo(&mut self, service: &mut AppService) -> Result<SwitchRecord, String> {
            service.undo_last()
        }
    }

    struct UnusedBackend;
    impl Backend for UnusedBackend {
        fn open(&mut self) -> Result<AppService, CliFailure> {
            panic!("help/version/parse errors must not open state")
        }
        fn vault_path(&mut self) -> Result<PathBuf, CliFailure> {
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

    fn invoke(env: &CliEnv, args: &[&str]) -> Rendered {
        let mut backend = TestBackend::new(env);
        execute_args(&os_args(args), &mut backend)
    }

    fn json(text: &str) -> Value {
        serde_json::from_str(text).expect("stdout must be exactly one JSON value")
    }

    #[test]
    fn gui_launch_args_are_distinct_from_cli_arguments() {
        assert!(args_launch_gui(Vec::<&str>::new()), "no arguments starts the GUI");
        assert!(args_launch_gui(["ClaudeSwitch.exe", "--autostart"]), "sign-in launch stays GUI");
        assert!(args_launch_gui(["ClaudeSwitch.exe", "--autostart", "--unexpected"]), "autostart marker is never hijacked by CLI parsing");
        for cli_args in [
            vec!["--help"],
            vec!["-h"],
            vec!["help"],
            vec!["--version"],
            vec!["version"],
            vec!["providers", "--json"],
            vec!["tools", "status", "claude-code"],
            vec!["injector", "status"],
            vec!["--unknown-option"],
            vec!["--autostart=1"],
            vec!["AUTOSTART"],
        ] {
            assert!(!args_launch_gui(&cli_args), "{cli_args:?} must be handled by the CLI");
        }
        #[cfg(windows)]
        assert_eq!(GUI_AUTOSTART_FLAG, crate::autostart::LAUNCH_FLAG);
    }

    #[test]
    fn help_version_and_usage_are_short_and_never_open_state() {
        let mut backend = UnusedBackend;
        let help = execute_args(&[], &mut backend);
        assert_eq!(help.exit, EXIT_OK);
        assert!(help.stderr.is_empty());
        assert!(help.stdout.lines().count() <= 36, "help must stay compact");
        for needle in [
            "providers [--json]",
            "apply --provider <ID> --model <MODEL>",
            "undo [--json]",
            "export --out <FILE> [--force]",
            "import --in <FILE>",
            "injector status|restore [--json]",
            "injector apply <presets>",
            "--hide-attribution",
            "--disable-auto-updater",
            "Exit: 0",
            "Start a new session",
        ] {
            assert!(help.stdout.contains(needle) || (needle == "Start a new session" && help.stdout.contains("start a new session")), "help missing {needle}: {}", help.stdout);
        }
        let version = execute_args(&os_args(&["--version"]), &mut backend);
        assert_eq!(version.exit, 0);
        assert_eq!(version.stdout.trim(), format!("ClaudeSwitch {}", env!("CARGO_PKG_VERSION")));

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
        let rendered = invoke(&env, &["providers", "--json"]);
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
    fn apply_providers_undo_round_trip_uses_real_persistence() {
        let env = CliEnv::new("roundtrip");
        let id = env.add_provider();
        let id_text = id.to_string();

        // 直接应用：CLI 返回机器可读摘要，磁盘确实切换，历史可用于撤销。
        let applied = invoke(&env, &["apply", "--provider", &id_text, "--model", NEW_MODEL, "--json"]);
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
        assert_eq!(value["key_trust"], "approved");
        assert!(value["changed_fields"].as_array().unwrap().iter().any(|v| v == "ANTHROPIC_MODEL"));
        for secret in [KEY, OLD_KEY] {
            assert!(!applied.stdout.contains(secret) && !applied.stderr.contains(secret));
        }
        let suffix = crate::settings::key_trust_suffix(KEY).unwrap();
        let trust_path = env.dir.join(".claude.json");
        let trust_value: Value =
            serde_json::from_slice(&fs::read(&trust_path).unwrap()).unwrap();
        assert_eq!(
            trust_value["customApiKeyResponses"]["approved"],
            serde_json::json!([suffix])
        );
        let disk = env.settings_json();
        assert_eq!(disk["env"]["ANTHROPIC_BASE_URL"], "https://new.example.test");
        assert_eq!(disk["env"]["ANTHROPIC_MODEL"], NEW_MODEL);
        assert_eq!(disk["env"]["ANTHROPIC_AUTH_TOKEN"], KEY);
        assert!(disk["env"].get("ANTHROPIC_API_KEY").is_none());
        assert_eq!(disk["theme"], "dark");

        // providers 的 current 由磁盘实际配置推导，不看“上次点过谁”。
        let listed = invoke(&env, &["providers", "--json"]);
        let value = json(&listed.stdout);
        let p = &value["providers"][0];
        assert_eq!(p["id"], id);
        assert_eq!(p["current"], true);

        // 再次应用同一目标是幂等成功：不写配置，不改历史。
        let after_first = fs::read(&env.settings).unwrap();
        let again = invoke(&env, &["apply", "--provider", &id_text, "--model", NEW_MODEL, "--json"]);
        assert_eq!(again.exit, 0);
        let value = json(&again.stdout);
        assert_eq!(value["already_active"], true);
        assert_eq!(value["changed_fields"], serde_json::json!([]));
        assert_eq!(value["next_action"], "none");
        assert_eq!(value["key_trust"], "not_attempted");
        assert_eq!(fs::read(&env.settings).unwrap(), after_first);

        // undo 同样直接写入，不检查 Claude 会话状态。
        let trust_before_undo = fs::read(&trust_path).unwrap();
        let undone = invoke(&env, &["undo", "--json"]);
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
        assert_eq!(fs::read(&trust_path).unwrap(), trust_before_undo, "undo 不触碰信任文件");

        let listed = invoke(&env, &["providers", "--json"]);
        assert_eq!(json(&listed.stdout)["providers"][0]["current"], false);
        let nothing = invoke(&env, &["undo", "--json"]);
        assert_eq!(nothing.exit, EXIT_BLOCKED);
        let value = json(&nothing.stdout);
        assert_eq!(value["error"]["code"], "NOTHING_TO_UNDO");
        assert_eq!(value["error"]["retryable"], false);
    }

    #[test]
    fn apply_reports_trust_failure_but_still_succeeds_without_leaking() {
        let env = CliEnv::new("trust-failed-json");
        let id = env.add_provider();
        let id_text = id.to_string();
        let trust = env.dir.join(".claude.json");
        let malformed = r#"{"secret":"MALFORMED-TRUST-SECRET", not json"#;
        fs::write(&trust, malformed).unwrap();

        let applied = invoke(&env, &["apply", "--provider", &id_text, "--model", NEW_MODEL, "--json"]);
        assert_eq!(applied.exit, 0, "stdout={} stderr={}", applied.stdout, applied.stderr);
        assert!(applied.stderr.is_empty());
        let value = json(&applied.stdout);
        assert_eq!(value["ok"], true);
        assert_eq!(value["schema"], 1);
        assert_eq!(value["key_trust"], "failed");
        assert_eq!(value["next_action"], "start_new_session");
        for forbidden in [KEY, OLD_KEY, "MALFORMED-TRUST-SECRET", "customApiKeyResponses"] {
            assert!(!applied.stdout.contains(forbidden), "CLI leaked {forbidden}");
        }
        assert_eq!(env.settings_json()["env"]["ANTHROPIC_MODEL"], NEW_MODEL);
        assert_eq!(fs::read_to_string(&trust).unwrap(), malformed, "malformed trust file untouched");

        // 人读输出同样只给简短告警，仍成功退出。
        let env2 = CliEnv::new("trust-failed-human");
        let id2 = env2.add_provider();
        let id2_text = id2.to_string();
        let trust2 = env2.dir.join(".claude.json");
        fs::write(&trust2, malformed).unwrap();
        let human = invoke(&env2, &["apply", "--provider", &id2_text, "--model", NEW_MODEL]);
        assert_eq!(human.exit, 0, "stdout={} stderr={}", human.stdout, human.stderr);
        assert!(human.stdout.starts_with("Applied.\n"));
        assert!(human.stdout.contains("warning:"), "stdout={}", human.stdout);
        assert!(human.stdout.lines().count() <= 6, "human apply output too long: {}", human.stdout);
        assert!(!human.stdout.contains(KEY) && !human.stdout.contains("MALFORMED-TRUST-SECRET"));
        assert_eq!(env2.settings_json()["env"]["ANTHROPIC_MODEL"], NEW_MODEL);
        assert_eq!(fs::read_to_string(&trust2).unwrap(), malformed);
    }

    #[test]
    fn missing_provider_or_model_is_a_structured_usage_error_and_writes_nothing() {
        let env = CliEnv::new("not-found");
        let id = env.add_provider();
        let before = fs::read(&env.settings).unwrap();

        let missing_provider = invoke(&env, &["apply", "--provider", "999", "--model", NEW_MODEL, "--json"]);
        assert_eq!(missing_provider.exit, EXIT_USAGE);
        assert_eq!(json(&missing_provider.stdout)["error"]["code"], "PROVIDER_NOT_FOUND");

        let id_text = id.to_string();
        let missing_model = invoke(&env, &["apply", "--provider", &id_text, "--model", "not-listed", "--json"]);
        assert_eq!(missing_model.exit, EXIT_USAGE);
        let value = json(&missing_model.stdout);
        assert_eq!(value["error"]["code"], "MODEL_NOT_FOUND");
        assert!(value["error"]["hint"].as_str().unwrap().contains("providers"));
        assert_eq!(fs::read(&env.settings).unwrap(), before);

        // 内部自动导入快照不通过 CLI 暴露为可选供应商。
        let hidden = invoke(&env, &["apply", "--provider", "1", "--model", OLD_MODEL, "--json"]);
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
        let listed = invoke(&env, &["providers"]);
        assert_eq!(listed.exit, 0);
        assert!(listed.stdout.lines().count() <= 3);
        assert!(listed.stdout.contains("MODELS (* = default)"));
        assert!(listed.stdout.contains("Fixture Provider"));
        assert!(listed.stdout.contains(&format!("{NEW_MODEL}*")));

        let applied = invoke(&env, &["apply", "--provider", &id_text, "--model", SECOND_MODEL]);
        assert_eq!(applied.exit, 0);
        assert!(applied.stdout.lines().count() <= 5, "human apply output too long: {}", applied.stdout);
        assert!(applied.stdout.starts_with("Applied.\n"));
        assert!(applied.stdout.contains("provider: "));
        assert!(applied.stdout.contains("next: start a new Claude Code session."));
        assert!(!applied.stdout.contains(KEY));

        let listed = invoke(&env, &["providers"]);
        assert!(listed.stdout.contains("yes"), "current marker missing: {}", listed.stdout);
        let undone = invoke(&env, &["undo"]);
        assert_eq!(undone.exit, 0);
        assert!(undone.stdout.lines().count() <= 5);
        assert!(undone.stdout.starts_with("Undone last switch.\n"));
        assert!(!undone.stdout.contains(OLD_KEY) && !undone.stdout.contains(KEY));

        let empty = CliEnv::new("empty");
        let listed = invoke(&empty, &["providers"]);
        assert_eq!(listed.stdout.trim(), "No saved providers. Add one with `ClaudeSwitch add` or in the ClaudeSwitch GUI.");
    }

    struct VaultOnlyBackend {
        vault: PathBuf,
    }

    impl Backend for VaultOnlyBackend {
        fn open(&mut self) -> Result<AppService, CliFailure> {
            panic!("export/import must not open Claude settings or the app service")
        }
        fn vault_path(&mut self) -> Result<PathBuf, CliFailure> {
            Ok(self.vault.clone())
        }
        fn apply(&mut self, _: &mut AppService, _: u64, _: &str) -> Result<ApplyOutcome, ApplyError> {
            panic!("export/import must not run apply")
        }
        fn undo(&mut self, _: &mut AppService) -> Result<SwitchRecord, String> {
            panic!("export/import must not run undo")
        }
    }

    #[test]
    fn export_import_roundtrip_preserves_visible_providers_without_internal_state() {
        let env = CliEnv::new("export-roundtrip");
        env.add_provider();
        let mut service = env.service();
        service
            .save_provider(
                None,
                ProviderDraft {
                    name: service::AUTO_IMPORT_NAME.into(),
                    base_url: "https://hidden.example.test".into(),
                    models_url: "https://hidden.example.test/v1".into(),
                    auth: AuthMode::ApiKey,
                    api_key: OLD_KEY.into(),
                    models: vec![OLD_MODEL.into()],
                },
            )
            .unwrap();
        service
            .save_provider(
                None,
                ProviderDraft {
                    name: "With Models URL".into(),
                    base_url: "https://models.example.test".into(),
                    models_url: "https://models.example.test/v1".into(),
                    auth: AuthMode::ApiKey,
                    api_key: OLD_KEY.into(),
                    models: vec!["claude-cli-models-model".into()],
                },
            )
            .unwrap();
        drop(service);

        let out = env.dir.join("export.json");
        let out_text = out.to_str().unwrap().to_string();
        let rendered = invoke(&env, &["export", "--out", &out_text, "--json"]);
        assert_eq!(rendered.exit, 0, "stdout={} stderr={}", rendered.stdout, rendered.stderr);
        assert!(rendered.stderr.is_empty());
        assert_eq!(rendered.stdout.lines().count(), 1);
        let value = json(&rendered.stdout);
        assert_eq!(value["ok"], true);
        assert_eq!(value["schema"], 1);
        assert_eq!(value["command"], "export");
        assert_eq!(value["path"], out_text);
        assert_eq!(value["providers"], 2, "hidden auto-import snapshot must be excluded");
        for secret in [KEY, OLD_KEY, "api_key"] {
            assert!(!rendered.stdout.contains(secret), "export stdout leaked {secret}");
        }

        let export_text = fs::read_to_string(&out).unwrap();
        let export_value: Value = serde_json::from_str(&export_text).unwrap();
        assert_eq!(export_value["schema"], 1);
        let entries = export_value["providers"].as_array().unwrap();
        assert_eq!(entries.len(), 2);
        let first = &entries[0];
        assert_eq!(first["name"], "Fixture Provider");
        assert_eq!(first["base_url"], "https://new.example.test");
        assert_eq!(first["auth"], "bearer");
        assert_eq!(first["api_key"], KEY);
        assert_eq!(first["models"], serde_json::json!([NEW_MODEL, SECOND_MODEL]));
        assert_eq!(first["default_model"], NEW_MODEL);
        assert!(first.get("id").is_none());
        assert!(first.get("models_url").is_none());
        let second = &entries[1];
        assert_eq!(second["name"], "With Models URL");
        assert_eq!(second["models_url"], "https://models.example.test/v1");
        for absent in ["history", "pending", "settings", "next_id", "version", "id"] {
            assert!(export_value.get(absent).is_none(), "export leaked internal field {absent}");
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(fs::metadata(&out).unwrap().permissions().mode() & 0o777, 0o600);
        }

        // 导出到已存在路径但无 --force：拒绝且不改原文件。
        let existing = env.dir.join("keep.json");
        fs::write(&existing, b"do-not-overwrite").unwrap();
        let keep_text = existing.to_str().unwrap().to_string();
        let refused = invoke(&env, &["export", "--out", &keep_text, "--json"]);
        assert_eq!(refused.exit, EXIT_BLOCKED);
        assert!(refused.stderr.is_empty());
        assert_eq!(json(&refused.stdout)["error"]["code"], "EXPORT_EXISTS");
        assert_eq!(fs::read(&existing).unwrap(), b"do-not-overwrite");
        let forced = invoke(&env, &["export", "--out", &keep_text, "--force", "--json"]);
        assert_eq!(forced.exit, 0, "stdout={} stderr={}", forced.stdout, forced.stderr);
        assert_eq!(json(&forced.stdout)["providers"], 2);
        assert_eq!(fs::read_to_string(&existing).unwrap().lines().count() > 1, true);

        // 导入到一个全新的沙箱（空库、自己的 settings.json），不读取 Claude 设置。
        let fresh = CliEnv::new("export-fresh");
        let settings_before = fs::read(&fresh.settings).unwrap();
        let imported = invoke(&fresh, &["import", "--in", &out_text, "--json"]);
        assert_eq!(imported.exit, 0, "stdout={} stderr={}", imported.stdout, imported.stderr);
        assert!(imported.stderr.is_empty());
        assert_eq!(imported.stdout.lines().count(), 1);
        let iv = json(&imported.stdout);
        assert_eq!(iv["ok"], true);
        assert_eq!(iv["schema"], 1);
        assert_eq!(iv["command"], "import");
        assert_eq!(iv["imported"], 2);
        assert_eq!(iv["skipped"], 0);
        assert_eq!(iv["renamed"], 0);
        assert!(!imported.stdout.contains(KEY) && !imported.stdout.contains(OLD_KEY));
        assert_eq!(fs::read(&fresh.settings).unwrap(), settings_before);

        let data = Vault::new(fresh.vault.clone()).load().unwrap();
        assert_eq!(data.providers.len(), 2);
        assert_eq!(data.providers[0].name, "Fixture Provider");
        assert_eq!(data.providers[0].base_url, "https://new.example.test");
        assert_eq!(data.providers[0].auth, AuthMode::Bearer);
        assert_eq!(data.providers[0].api_key, KEY);
        assert_eq!(
            data.providers[0].models,
            vec![NEW_MODEL.to_string(), SECOND_MODEL.to_string()]
        );
        assert!(data.providers[0].models_url.is_none());
        assert_eq!(
            data.providers[1].models_url.as_deref(),
            Some("https://models.example.test/v1")
        );
        assert!(data.providers[1].models.first().unwrap() == "claude-cli-models-model");

        // 同一份导出再次导入：全部按 name+base_url+auth+key 判定重复并跳过。
        let again = invoke(&fresh, &["import", "--in", &out_text, "--json"]);
        assert_eq!(again.exit, 0);
        let av = json(&again.stdout);
        assert_eq!(av["imported"], 0);
        assert_eq!(av["skipped"], 2);
        assert_eq!(av["renamed"], 0);

        // providers --json 显示同一组可见供应商。
        let old_list = json(&invoke(&env, &["providers", "--json"]).stdout);
        let new_list = json(&invoke(&fresh, &["providers", "--json"]).stdout);
        let old_providers = old_list["providers"].as_array().unwrap();
        let new_providers = new_list["providers"].as_array().unwrap();
        assert_eq!(old_providers.len(), 2);
        assert_eq!(new_providers.len(), 2);
        for i in 0..2 {
            assert_eq!(old_providers[i]["name"], new_providers[i]["name"]);
            assert_eq!(old_providers[i]["default_model"], new_providers[i]["default_model"]);
            assert_eq!(old_providers[i]["models"], new_providers[i]["models"]);
        }
        assert!(!old_list.to_string().contains(KEY));
    }

    #[test]
    fn import_dedupes_identical_and_renames_same_name_base_with_different_credentials() {
        let env = CliEnv::new("import-rename");
        let mut service = env.service();
        service
            .save_provider(
                None,
                ProviderDraft {
                    name: "Work".into(),
                    base_url: "https://work.example.test".into(),
                    models_url: String::new(),
                    auth: AuthMode::Bearer,
                    api_key: KEY.into(),
                    models: vec![NEW_MODEL.into()],
                },
            )
            .unwrap();
        drop(service);

        let file = env.dir.join("rename.json");
        let body = serde_json::json!({
            "schema": 1,
            "providers": [
                {"name": "Work", "base_url": "https://work.example.test", "auth": "bearer", "api_key": KEY, "models": [NEW_MODEL]},
                {"name": "Work", "base_url": "https://work.example.test", "auth": "bearer", "api_key": OLD_KEY, "models": [NEW_MODEL]},
                {"name": "Work", "base_url": "https://work.example.test", "auth": "api_key", "api_key": OLD_KEY, "models": [NEW_MODEL]},
                {"name": "Other", "base_url": "https://other.example.test", "auth": "bearer", "api_key": KEY, "models": [NEW_MODEL]}
            ]
        });
        fs::write(&file, serde_json::to_vec(&body).unwrap()).unwrap();
        let rendered = invoke(&env, &["import", "--in", file.to_str().unwrap(), "--json"]);
        assert_eq!(rendered.exit, 0, "stdout={} stderr={}", rendered.stdout, rendered.stderr);
        let value = json(&rendered.stdout);
        assert_eq!(value["imported"], 3);
        assert_eq!(value["skipped"], 1);
        assert_eq!(value["renamed"], 2);
        assert!(!rendered.stdout.contains(KEY) && !rendered.stdout.contains(OLD_KEY));

        let data = Vault::new(env.vault.clone()).load().unwrap();
        let rows: Vec<(String, String, AuthMode, String)> = service::visible_providers(&data.providers)
            .into_iter()
            .map(|p| (p.name.clone(), p.api_key.clone(), p.auth, p.base_url.clone()))
            .collect();
        assert_eq!(rows.len(), 4);
        assert_eq!(rows[0].0, "Work");
        assert_eq!(rows[0].1, KEY);
        assert_eq!(rows[0].3, "https://work.example.test");
        assert_eq!(rows[1].0, "Work (2)");
        assert_eq!(rows[1].1, OLD_KEY);
        assert_eq!(rows[1].2, AuthMode::Bearer);
        assert_eq!(rows[2].0, "Work (3)");
        assert_eq!(rows[2].2, AuthMode::ApiKey);
        assert_eq!(rows[3].0, "Other");
        assert_eq!(rows[3].3, "https://other.example.test");
    }

    #[test]
    fn import_rejects_missing_invalid_and_unsupported_files_without_changing_vault() {
        let env = CliEnv::new("import-invalid");
        env.add_provider();
        let before = fs::read(&env.vault).unwrap();

        let missing = env.dir.join("missing.json");
        let rendered = invoke(&env, &["import", "--in", missing.to_str().unwrap(), "--json"]);
        assert_eq!(rendered.exit, EXIT_USAGE);
        assert!(rendered.stderr.is_empty());
        assert_eq!(json(&rendered.stdout)["error"]["code"], "INPUT_NOT_FOUND");

        let secret = "sk-import-secret-must-not-leak-0123456789";
        let malformed = env.dir.join("malformed.json");
        fs::write(
            &malformed,
            format!("{{\"schema\":1,\"providers\":[{{\"api_key\":\"{secret}\""),
        )
        .unwrap();
        let rendered = invoke(&env, &["import", "--in", malformed.to_str().unwrap(), "--json"]);
        assert_eq!(rendered.exit, EXIT_USAGE);
        assert!(rendered.stderr.is_empty());
        assert_eq!(json(&rendered.stdout)["error"]["code"], "INVALID_JSON");
        assert!(!rendered.stdout.contains(secret) && !rendered.stderr.contains(secret));

        let unsupported = env.dir.join("unsupported.json");
        fs::write(&unsupported, r#"{"schema":2,"providers":[]}"#).unwrap();
        let rendered = invoke(&env, &["import", "--in", unsupported.to_str().unwrap(), "--json"]);
        assert_eq!(rendered.exit, EXIT_USAGE);
        assert_eq!(json(&rendered.stdout)["error"]["code"], "INVALID_JSON");

        let invalid_provider = env.dir.join("invalid-provider.json");
        let body = serde_json::json!({
            "schema": 1,
            "providers": [{
                "name": "Bad",
                "base_url": "http://example.com",
                "auth": "bearer",
                "api_key": secret,
                "models": [NEW_MODEL]
            }]
        });
        fs::write(&invalid_provider, serde_json::to_vec(&body).unwrap()).unwrap();
        let rendered = invoke(&env, &["import", "--in", invalid_provider.to_str().unwrap(), "--json"]);
        assert_eq!(rendered.exit, EXIT_USAGE);
        assert_eq!(json(&rendered.stdout)["error"]["code"], "INVALID_JSON");
        assert!(!rendered.stdout.contains(secret));

        let bad_default = env.dir.join("bad-default.json");
        let body = serde_json::json!({
            "schema": 1,
            "providers": [{
                "name": "BadDefault",
                "base_url": "https://bad-default.example.test",
                "auth": "bearer",
                "api_key": secret,
                "models": [NEW_MODEL],
                "default_model": "not-listed"
            }]
        });
        fs::write(&bad_default, serde_json::to_vec(&body).unwrap()).unwrap();
        let rendered = invoke(&env, &["import", "--in", bad_default.to_str().unwrap(), "--json"]);
        assert_eq!(rendered.exit, EXIT_USAGE);
        assert_eq!(json(&rendered.stdout)["error"]["code"], "INVALID_JSON");

        let unknown_field = env.dir.join("unknown-field.json");
        fs::write(&unknown_field, r#"{"schema":1,"providers":[],"extra":true}"#).unwrap();
        let rendered = invoke(&env, &["import", "--in", unknown_field.to_str().unwrap(), "--json"]);
        assert_eq!(rendered.exit, EXIT_USAGE);
        assert_eq!(json(&rendered.stdout)["error"]["code"], "INVALID_JSON");

        assert_eq!(fs::read(&env.vault).unwrap(), before);
    }

    fn write_vault_provider(env: &CliEnv, draft: ProviderDraft) -> Provider {
        let mut data = AppData::default();
        let id = data.add_provider(draft).unwrap();
        Vault::new(env.vault.clone()).save(&data).unwrap();
        data.provider(id).unwrap().clone()
    }

    struct MockRequest {
        method: String,
        path: String,
        headers: Vec<(String, String)>,
        body: Vec<u8>,
    }

    impl MockRequest {
        fn header(&self, name: &str) -> Option<&str> {
            self.headers
                .iter()
                .find(|(key, _)| key == name)
                .map(|(_, value)| value.as_str())
        }
    }

    fn mock_response(status: u16, body: &[u8]) -> Vec<u8> {
        let reason = match status {
            200 => "OK",
            401 => "Unauthorized",
            404 => "Not Found",
            500 => "Internal Server Error",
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

    fn read_mock_request(stream: &mut std::net::TcpStream) -> Option<MockRequest> {
        use std::io::Read as _;
        stream.set_read_timeout(Some(std::time::Duration::from_secs(5))).ok()?;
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
        Some(MockRequest {
            method,
            path,
            headers,
            body,
        })
    }

    fn start_mock_responses(
        responses: Vec<Vec<u8>>,
    ) -> (String, std::sync::mpsc::Receiver<MockRequest>, std::thread::JoinHandle<()>) {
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
                let Some(request) = read_mock_request(&mut stream) else {
                    continue;
                };
                let _ = tx.send(request);
                let _ = stream.write_all(&response);
                let _ = stream.flush();
            }
        });
        (format!("http://127.0.0.1:{port}"), rx, handle)
    }

    fn one_shot_response(status: u16, body: &[u8]) -> Vec<u8> {
        mock_response(status, body)
    }

    #[test]
    fn add_edit_remove_cli_manage_vault_without_touching_claude_config() {
        let env = CliEnv::new("crud-cli");
        let settings_before = fs::read(&env.settings).unwrap();
        let key_file = env.dir.join("key.txt");
        fs::write(&key_file, format!("{KEY}\n")).unwrap();
        let old_key_file = env.dir.join("old-key.txt");
        fs::write(&old_key_file, OLD_KEY).unwrap();

        let added = invoke(
            &env,
            &[
                "add",
                "--name",
                "Work",
                "--base-url",
                "https://api.example.test/",
                "--auth",
                "bearer",
                "--key-file",
                key_file.to_str().unwrap(),
                "--models",
                "m1, m2",
                "--default-model",
                "m2",
                "--models-url",
                "https://list.example.test/v1/models/",
                "--json",
            ]);
        assert_eq!(added.exit, 0, "stdout={} stderr={}", added.stdout, added.stderr);
        assert!(added.stderr.is_empty());
        assert_eq!(added.stdout.lines().count(), 1);
        let value = json(&added.stdout);
        assert_eq!(value["ok"], true);
        assert_eq!(value["schema"], 1);
        assert_eq!(value["command"], "add");
        assert_eq!(value["provider_id"], 1);
        assert_eq!(value["name"], "Work");
        assert_eq!(value["auth"], "bearer");
        assert_eq!(value["base_url"], "https://api.example.test");
        assert_eq!(value["models_url"], "https://list.example.test/v1");
        assert_eq!(value["default_model"], "m2");
        assert_eq!(value["models"], serde_json::json!(["m2", "m1"]));
        for secret in [KEY, OLD_KEY, "test-cli-token"] {
            assert!(!added.stdout.contains(secret) && !added.stderr.contains(secret));
        }
        assert_eq!(fs::read(&env.settings).unwrap(), settings_before, "add must not touch Claude settings");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(fs::metadata(&env.vault).unwrap().permissions().mode() & 0o777, 0o600);
        }

        let listed = invoke(&env, &["providers", "--json"]);
        let value = json(&listed.stdout);
        assert_eq!(value["providers"][0]["id"], 1);
        assert_eq!(value["providers"][0]["name"], "Work");
        assert_eq!(value["providers"][0]["default_model"], "m2");
        assert!(!listed.stdout.contains(KEY));

        let edited = invoke(
            &env,
            &[
                "edit",
                "--provider",
                "1",
                "--name",
                "Work 2",
                "--base-url",
                "https://api2.example.test/",
                "--auth",
                "api_key",
                "--key-file",
                old_key_file.to_str().unwrap(),
                "--models",
                "a,b",
                "--default-model",
                "b",
                "--models-url",
                "",
                "--json",
            ]);
        assert_eq!(edited.exit, 0, "stdout={} stderr={}", edited.stdout, edited.stderr);
        assert!(edited.stderr.is_empty());
        let value = json(&edited.stdout);
        assert_eq!(value["command"], "edit");
        assert_eq!(value["provider_id"], 1);
        assert_eq!(value["name"], "Work 2");
        assert_eq!(value["auth"], "api_key");
        assert_eq!(value["base_url"], "https://api2.example.test");
        assert!(value.get("models_url").is_none());
        assert_eq!(value["default_model"], "b");
        assert_eq!(value["models"], serde_json::json!(["b", "a"]));
        for secret in [KEY, OLD_KEY] {
            assert!(!edited.stdout.contains(secret) && !edited.stderr.contains(secret));
        }
        let data = Vault::new(env.vault.clone()).load().unwrap();
        let saved = data.provider(1).unwrap();
        assert_eq!(saved.name, "Work 2");
        assert_eq!(saved.base_url, "https://api2.example.test");
        assert_eq!(saved.auth, AuthMode::ApiKey);
        assert_eq!(saved.api_key, OLD_KEY);
        assert_eq!(saved.models_url, None);
        assert_eq!(saved.models, vec!["b".to_string(), "a".to_string()]);

        // 只改名称：未提供的字段（尤其是 Key）保持不变。
        let renamed = invoke(&env, &["edit", "--provider", "1", "--name", "Only Name", "--json"]);
        assert_eq!(renamed.exit, 0, "stdout={} stderr={}", renamed.stdout, renamed.stderr);
        assert_eq!(json(&renamed.stdout)["name"], "Only Name");
        let data = Vault::new(env.vault.clone()).load().unwrap();
        let saved = data.provider(1).unwrap();
        assert_eq!(saved.api_key, OLD_KEY);
        assert_eq!(saved.models, vec!["b".to_string(), "a".to_string()]);
        assert_eq!(saved.base_url, "https://api2.example.test");
        assert_eq!(fs::read(&env.settings).unwrap(), settings_before);

        // 人读输出同样简洁且不含 Key。
        let human_edit = invoke(&env, &["edit", "--provider", "1", "--name", "Human Name"]);
        assert_eq!(human_edit.exit, 0);
        assert!(human_edit.stdout.starts_with("Updated provider 1: Human Name\n"));
        assert!(human_edit.stdout.lines().count() <= 6);
        assert!(!human_edit.stdout.contains(OLD_KEY));

        let removed = invoke(&env, &["remove", "--provider", "1", "--json"]);
        assert_eq!(removed.exit, 0, "stdout={} stderr={}", removed.stdout, removed.stderr);
        let value = json(&removed.stdout);
        assert_eq!(value["command"], "remove");
        assert_eq!(value["provider_id"], 1);
        assert_eq!(value["name"], "Human Name");
        assert!(!removed.stdout.contains(OLD_KEY));
        assert!(Vault::new(env.vault.clone()).load().unwrap().providers.is_empty());
        assert_eq!(fs::read(&env.settings).unwrap(), settings_before);

        let missing_edit = invoke(&env, &["edit", "--provider", "999", "--name", "X", "--json"]);
        assert_eq!(missing_edit.exit, EXIT_USAGE);
        assert_eq!(json(&missing_edit.stdout)["error"]["code"], "PROVIDER_NOT_FOUND");
        let missing_remove = invoke(&env, &["remove", "--provider", "999", "--json"]);
        assert_eq!(missing_remove.exit, EXIT_USAGE);
        assert_eq!(json(&missing_remove.stdout)["error"]["code"], "PROVIDER_NOT_FOUND");

        // 与 GUI 一致：供应商名称只是展示名，不要求唯一。
        let dup = invoke(
            &env,
            &[
                "add",
                "--name",
                "Dup",
                "--base-url",
                "https://dup.example.test",
                "--auth",
                "bearer",
                "--key-file",
                key_file.to_str().unwrap(),
                "--models",
                "m1",
                "--json",
            ]);
        assert_eq!(dup.exit, 0, "stdout={} stderr={}", dup.stdout, dup.stderr);
        let dup2 = invoke(
            &env,
            &[
                "add",
                "--name",
                "Dup",
                "--base-url",
                "https://dup2.example.test",
                "--auth",
                "api_key",
                "--key",
                OLD_KEY,
                "--models",
                "m2",
                "--json",
            ]);
        assert_eq!(dup2.exit, 0, "stdout={} stderr={}", dup2.stdout, dup2.stderr);
        assert!(!dup2.stdout.contains(OLD_KEY) && !dup2.stderr.contains(OLD_KEY));
        let listed = invoke(&env, &["providers", "--json"]);
        assert_eq!(json(&listed.stdout)["providers"].as_array().unwrap().len(), 2);
    }

    #[test]
    fn add_edit_validation_failures_leave_vault_unchanged_and_never_echo_keys() {
        let env = CliEnv::new("crud-invalid");
        let key_file = env.dir.join("key.txt");
        fs::write(&key_file, KEY).unwrap();
        let added = invoke(
            &env,
            &[
                "add",
                "--name",
                "Base",
                "--base-url",
                "https://base.example.test",
                "--auth",
                "bearer",
                "--key-file",
                key_file.to_str().unwrap(),
                "--models",
                "m1,m2",
                "--json",
            ]);
        assert_eq!(added.exit, 0);
        let settings_before = fs::read(&env.settings).unwrap();
        let vault_before = fs::read(&env.vault).unwrap();
        let id_text = "1";
        let missing_key_path = env.dir.join("missing-key.txt");
        let missing_key_text = missing_key_path.to_str().unwrap().to_string();

        let invalid_cases: Vec<(Vec<&str>, &str, i32)> = vec![
            (
                vec!["add", "--name", "Bad", "--base-url", "http://example.com", "--auth", "bearer",
                  "--key-file", key_file.to_str().unwrap(), "--models", "m1", "--json"],
                "INVALID_PROVIDER",
                EXIT_USAGE,
            ),
            (
                vec!["add", "--name", "Bad", "--base-url", "https://api.example.test/v1", "--auth", "bearer",
                  "--key-file", key_file.to_str().unwrap(), "--models", "m1", "--json"],
                "INVALID_PROVIDER",
                EXIT_USAGE,
            ),
            (
                vec!["add", "--name", "Bad", "--base-url", "https://api.example.test", "--auth", "bearer",
                  "--key-file", key_file.to_str().unwrap(), "--models", "", "--json"],
                "INVALID_PROVIDER",
                EXIT_USAGE,
            ),
            (
                vec!["add", "--name", "Bad", "--base-url", "https://api.example.test", "--auth", "bearer",
                  "--key-file", key_file.to_str().unwrap(), "--models", "m1", "--default-model", "other", "--json"],
                "INVALID_PROVIDER",
                EXIT_USAGE,
            ),
            (
                vec!["add", "--name", "Bad", "--base-url", "https://api.example.test", "--auth", "basic",
                  "--key-file", key_file.to_str().unwrap(), "--models", "m1", "--json"],
                "USAGE",
                EXIT_USAGE,
            ),
            (
                vec!["add", "--base-url", "https://api.example.test", "--auth", "bearer",
                  "--key-file", key_file.to_str().unwrap(), "--models", "m1", "--json"],
                "USAGE",
                EXIT_USAGE,
            ),
            (
                vec!["add", "--name", "Bad", "--base-url", "https://api.example.test", "--auth", "bearer",
                  "--key-file", missing_key_text.as_str(), "--models", "m1", "--json"],
                "INPUT_NOT_FOUND",
                EXIT_USAGE,
            ),
            (
                vec!["add", "--name", "Bad", "--base-url", "https://api.example.test", "--auth", "bearer",
                  "--key-file", env.dir.to_str().unwrap(), "--models", "m1", "--json"],
                "KEY_INPUT_ERROR",
                EXIT_USAGE,
            ),
            (
                vec!["edit", "--provider", id_text, "--base-url", "ftp://bad.example.test", "--json"],
                "INVALID_PROVIDER",
                EXIT_USAGE,
            ),
            (
                vec!["edit", "--provider", id_text, "--models", "only", "--default-model", "other", "--json"],
                "INVALID_PROVIDER",
                EXIT_USAGE,
            ),
            (
                vec!["edit", "--provider", id_text, "--models", "", "--json"],
                "INVALID_PROVIDER",
                EXIT_USAGE,
            ),
            (
                vec!["edit", "--provider", id_text, "--name", "", "--json"],
                "INVALID_PROVIDER",
                EXIT_USAGE,
            ),
            (
                vec!["edit", "--provider", id_text, "--auth", "nope", "--json"],
                "USAGE",
                EXIT_USAGE,
            ),
            (
                vec!["edit", "--provider", id_text, "--json"],
                "USAGE",
                EXIT_USAGE,
            ),
        ];
        for (args, expected_code, expected_exit) in invalid_cases {
            let rendered = invoke(&env, &args);
            assert_eq!(
                rendered.exit, expected_exit,
                "args={args:?} stdout={} stderr={}",
                rendered.stdout, rendered.stderr
            );
            assert!(rendered.stderr.is_empty());
            assert_eq!(rendered.stdout.lines().count(), 1, "args={args:?}");
            let value = json(&rendered.stdout);
            assert_eq!(value["ok"], false);
            assert_eq!(value["error"]["code"], expected_code, "args={args:?}: {value}");
            for secret in [KEY, "test-cli-token"] {
                assert!(
                    !rendered.stdout.contains(secret) && !rendered.stderr.contains(secret),
                    "args={args:?} leaked key"
                );
            }
            assert_eq!(fs::read(&env.vault).unwrap(), vault_before, "args={args:?} changed vault");
            assert_eq!(fs::read(&env.settings).unwrap(), settings_before, "args={args:?} changed settings");
        }

        // 空 Key 文件 / 含控制字符的 Key / 重复 Key 来源都不回显内容。
        let empty_key = env.dir.join("empty-key.txt");
        fs::write(&empty_key, "  \n").unwrap();
        let rendered = invoke(
            &env,
            &[
                "add", "--name", "EmptyKey", "--base-url", "https://api.example.test", "--auth", "bearer",
                "--key-file", empty_key.to_str().unwrap(), "--models", "m1", "--json",
            ]);
        assert_eq!(rendered.exit, EXIT_USAGE);
        assert_eq!(json(&rendered.stdout)["error"]["code"], "INVALID_PROVIDER");

        let bad_key = env.dir.join("bad-key.txt");
        fs::write(&bad_key, "sk-bad\nkey-secret-value").unwrap();
        let rendered = invoke(
            &env,
            &[
                "add", "--name", "BadKey", "--base-url", "https://api.example.test", "--auth", "bearer",
                "--key-file", bad_key.to_str().unwrap(), "--models", "m1", "--json",
            ]);
        assert_eq!(rendered.exit, EXIT_USAGE);
        assert_eq!(json(&rendered.stdout)["error"]["code"], "INVALID_PROVIDER");
        assert!(!rendered.stdout.contains("key-secret-value"));

        let dup_key_source = invoke(
            &env,
            &[
                "add", "--name", "DupKey", "--base-url", "https://api.example.test", "--auth", "bearer",
                "--key", "sk-argv-secret-must-not-echo", "--key-stdin", "--models", "m1", "--json",
            ]);
        assert_eq!(dup_key_source.exit, EXIT_USAGE);
        assert_eq!(json(&dup_key_source.stdout)["error"]["code"], "USAGE");
        assert!(!dup_key_source.stdout.contains("sk-argv-secret-must-not-echo"));
        assert!(!dup_key_source.stderr.contains("sk-argv-secret-must-not-echo"));
    }

    #[test]
    fn hidden_snapshot_cannot_be_targeted_and_remove_keeps_history_integrity() {
        let env = CliEnv::new("hidden-crud");
        let mut data = AppData::default();
        data.add_provider(ProviderDraft {
            name: service::AUTO_IMPORT_NAME.into(),
            base_url: "https://hidden.example.test".into(),
            models_url: String::new(),
            auth: AuthMode::Bearer,
            api_key: KEY.into(),
            models: vec![NEW_MODEL.into()],
        })
        .unwrap();
        let visible_id = data
            .add_provider(ProviderDraft {
                name: "Visible".into(),
                base_url: "https://visible.example.test".into(),
                models_url: String::new(),
                auth: AuthMode::Bearer,
                api_key: OLD_KEY.into(),
                models: vec![SECOND_MODEL.into()],
            })
            .unwrap();
        let record = SwitchRecord {
            created_at: "t".into(),
            provider_id: visible_id,
            provider_name: "Visible".into(),
            model: SECOND_MODEL.into(),
            changes: vec![crate::model::FieldChange {
                env_key: "ANTHROPIC_MODEL".into(),
                before: Some(OLD_MODEL.into()),
                after: Some(SECOND_MODEL.into()),
            }],
        };
        data.history.push(record.clone());
        data.pending = Some(crate::model::PendingOperation::Apply { record });
        Vault::new(env.vault.clone()).save(&data).unwrap();
        let settings_before = fs::read(&env.settings).unwrap();

        for args in [
            vec!["edit", "--provider", "1", "--name", "X", "--json"],
            vec!["remove", "--provider", "1", "--json"],
            vec!["models", "--provider", "1", "--json"],
            vec!["check", "--provider", "1", "--json"],
        ] {
            let rendered = invoke(&env, &args);
            assert_eq!(rendered.exit, EXIT_USAGE, "args={args:?}");
            assert_eq!(json(&rendered.stdout)["error"]["code"], "PROVIDER_NOT_FOUND");
        }

        let removed = invoke(&env, &["remove", "--provider", "2", "--json"]);
        assert_eq!(removed.exit, 0, "stdout={} stderr={}", removed.stdout, removed.stderr);
        assert_eq!(json(&removed.stdout)["name"], "Visible");
        let loaded = Vault::new(env.vault.clone()).load().expect("vault integrity must still validate");
        assert_eq!(loaded.providers.len(), 1, "hidden snapshot stays; visible provider removed");
        assert_eq!(loaded.history.len(), 1, "history record is preserved like GUI delete");
        assert!(loaded.pending.is_some(), "pending record is preserved like GUI delete");
        assert_eq!(fs::read(&env.settings).unwrap(), settings_before);
    }

    #[test]
    fn models_command_online_uses_loopback_and_maps_errors() {
        let env = CliEnv::new("models-online");
        let ok_body = br#"{"data":[{"id":"claude-a"},{"id":"claude-b"}]}"#;
        let (base, rx, handle) = start_mock_responses(vec![one_shot_response(200, ok_body)]);
        let provider = write_vault_provider(
            &env,
            ProviderDraft {
                name: "Online".into(),
                base_url: base.clone(),
                models_url: String::new(),
                auth: AuthMode::Bearer,
                api_key: KEY.into(),
                models: vec![NEW_MODEL.into()],
            },
        );
        let id_text = provider.id.to_string();
        let rendered = invoke(&env, &["models", "--provider", &id_text, "--json"]);
        assert_eq!(rendered.exit, 0, "stdout={} stderr={}", rendered.stdout, rendered.stderr);
        assert!(rendered.stderr.is_empty());
        let value = json(&rendered.stdout);
        assert_eq!(value["ok"], true);
        assert_eq!(value["command"], "models");
        assert_eq!(value["provider_id"], provider.id);
        assert_eq!(value["models"], serde_json::json!(["claude-a", "claude-b"]));
        assert!(!rendered.stdout.contains(KEY));
        let request = rx.recv_timeout(std::time::Duration::from_secs(2)).unwrap();
        handle.join().unwrap();
        assert_eq!(request.method, "GET");
        assert_eq!(request.path, "/v1/models?limit=1000");
        assert_eq!(request.header("authorization"), Some(format!("Bearer {KEY}").as_str()));
        assert_eq!(request.header("anthropic-version"), Some("2023-06-01"));
        assert_eq!(request.header("accept"), Some("application/json"));

        // 人读输出只打印模型 ID。
        let (human_base, rx, handle) = start_mock_responses(vec![one_shot_response(200, ok_body)]);
        let human_provider = write_vault_provider(
            &env,
            ProviderDraft {
                name: "OnlineHuman".into(),
                base_url: human_base,
                models_url: String::new(),
                auth: AuthMode::Bearer,
                api_key: KEY.into(),
                models: vec![NEW_MODEL.into()],
            },
        );
        let human = invoke(&env, &["models", "--provider", &human_provider.id.to_string()]);
        assert_eq!(human.exit, 0, "stdout={} stderr={}", human.stdout, human.stderr);
        assert_eq!(human.stdout, "claude-a\nclaude-b\n");
        assert!(!human.stdout.contains(KEY));
        let _ = rx.recv_timeout(std::time::Duration::from_secs(2)).unwrap();
        handle.join().unwrap();

        // 401 → AUTH_FAILED（错误体不回显）。
        let (auth_base, rx, handle) = start_mock_responses(vec![one_shot_response(
            401,
            b"{\"error\":\"upstream secret text\"}",
        )]);
        let auth_provider = write_vault_provider(
            &env,
            ProviderDraft {
                name: "AuthFail".into(),
                base_url: auth_base,
                models_url: String::new(),
                auth: AuthMode::Bearer,
                api_key: KEY.into(),
                models: vec![NEW_MODEL.into()],
            },
        );
        let rendered = invoke(&env, &["models", "--provider", &auth_provider.id.to_string(), "--json"]);
        assert_eq!(rendered.exit, EXIT_FAILURE);
        assert!(rendered.stderr.is_empty());
        let value = json(&rendered.stdout);
        assert_eq!(value["error"]["code"], "AUTH_FAILED");
        assert_eq!(value["error"]["retryable"], false);
        assert!(!rendered.stdout.contains(KEY) && !rendered.stdout.contains("upstream secret text"));
        let _ = rx.recv_timeout(std::time::Duration::from_secs(2)).unwrap();
        handle.join().unwrap();

        // 非法 JSON → PROTOCOL_ERROR。
        let (bad_base, rx, handle) = start_mock_responses(vec![one_shot_response(200, b"not json")]);
        let bad_provider = write_vault_provider(
            &env,
            ProviderDraft {
                name: "BadJson".into(),
                base_url: bad_base,
                models_url: String::new(),
                auth: AuthMode::Bearer,
                api_key: KEY.into(),
                models: vec![NEW_MODEL.into()],
            },
        );
        let rendered = invoke(&env, &["models", "--provider", &bad_provider.id.to_string(), "--json"]);
        assert_eq!(rendered.exit, EXIT_FAILURE);
        assert_eq!(json(&rendered.stdout)["error"]["code"], "PROTOCOL_ERROR");
        assert_eq!(json(&rendered.stdout)["error"]["retryable"], false);
        assert!(!rendered.stdout.contains(KEY));
        let _ = rx.recv_timeout(std::time::Duration::from_secs(2)).unwrap();
        handle.join().unwrap();

        // HTTP 500 → HTTP_ERROR（可重试）。
        let (err_base, rx, handle) = start_mock_responses(vec![one_shot_response(500, b"boom")]);
        let err_provider = write_vault_provider(
            &env,
            ProviderDraft {
                name: "ServerErr".into(),
                base_url: err_base,
                models_url: String::new(),
                auth: AuthMode::Bearer,
                api_key: KEY.into(),
                models: vec![NEW_MODEL.into()],
            },
        );
        let rendered = invoke(&env, &["models", "--provider", &err_provider.id.to_string(), "--json"]);
        assert_eq!(rendered.exit, EXIT_FAILURE);
        let value = json(&rendered.stdout);
        assert_eq!(value["error"]["code"], "HTTP_ERROR");
        assert_eq!(value["error"]["retryable"], true);
        assert!(!rendered.stdout.contains("boom"));
        let _ = rx.recv_timeout(std::time::Duration::from_secs(2)).unwrap();
        handle.join().unwrap();

        // 连接被拒绝 → NETWORK_ERROR。
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let refused_port = listener.local_addr().unwrap().port();
        drop(listener);
        let refused_provider = write_vault_provider(
            &env,
            ProviderDraft {
                name: "Refused".into(),
                base_url: format!("http://127.0.0.1:{refused_port}"),
                models_url: String::new(),
                auth: AuthMode::Bearer,
                api_key: KEY.into(),
                models: vec![NEW_MODEL.into()],
            },
        );
        let rendered = invoke(&env, &["models", "--provider", &refused_provider.id.to_string(), "--json"]);
        assert_eq!(rendered.exit, EXIT_FAILURE);
        let value = json(&rendered.stdout);
        assert_eq!(value["error"]["code"], "NETWORK_ERROR");
        assert_eq!(value["error"]["retryable"], true);
        assert!(!rendered.stdout.contains(KEY));

        // 自定义模型列表地址沿用 OpenAI 兼容规则（Bearer + /models）。
        let (list_base, rx, handle) = start_mock_responses(vec![one_shot_response(
            200,
            br#"{"object":"list","data":[{"id":"gpt-a"}]}"#,
        )]);
        let list_provider = write_vault_provider(
            &env,
            ProviderDraft {
                name: "CustomList".into(),
                base_url: "https://main.example.test".into(),
                models_url: format!("{list_base}/openai/v1/models/"),
                auth: AuthMode::ApiKey,
                api_key: KEY.into(),
                models: vec![NEW_MODEL.into()],
            },
        );
        let rendered = invoke(&env, &["models", "--provider", &list_provider.id.to_string(), "--json"]);
        assert_eq!(rendered.exit, 0, "stdout={} stderr={}", rendered.stdout, rendered.stderr);
        assert_eq!(json(&rendered.stdout)["models"], serde_json::json!(["gpt-a"]));
        let request = rx.recv_timeout(std::time::Duration::from_secs(2)).unwrap();
        handle.join().unwrap();
        assert_eq!(request.path, "/openai/v1/models");
        assert_eq!(request.header("authorization"), Some(format!("Bearer {KEY}").as_str()));
        assert_eq!(request.header("x-api-key"), None);
        assert_eq!(request.header("anthropic-version"), None);

        // 超时状态映射（传输层超时由 netcheck 回环短超时测试覆盖）。
        let timeout_models = ModelListResult {
            status: ModelListStatus::Timeout,
            http_status: None,
            elapsed_ms: 10,
            summary: "timeout".into(),
            models: Vec::new(),
            context_windows: Default::default(),
            output_tokens: Default::default(),
        };
        let failure = map_model_list_failure(&timeout_models);
        assert_eq!((failure.exit, failure.code, failure.retryable), (EXIT_FAILURE, "TIMEOUT", true));
    }

    #[test]
    fn check_command_online_uses_messages_probe_and_maps_errors() {
        let env = CliEnv::new("check-online");
        let valid_message = br#"{"id":"msg_test","type":"message","role":"assistant","content":[{"type":"text","text":"hello"}]}"#;
        let (base, rx, handle) = start_mock_responses(vec![one_shot_response(200, valid_message)]);
        let provider = write_vault_provider(
            &env,
            ProviderDraft {
                name: "CheckOk".into(),
                base_url: format!("{base}/anthropic/"),
                models_url: format!("{base}/v1"),
                auth: AuthMode::ApiKey,
                api_key: KEY.into(),
                models: vec![NEW_MODEL.into(), SECOND_MODEL.into()],
            },
        );
        let id_text = provider.id.to_string();
        let rendered = invoke(&env, &["check", "--provider", &id_text, "--json"]);
        assert_eq!(rendered.exit, 0, "stdout={} stderr={}", rendered.stdout, rendered.stderr);
        assert!(rendered.stderr.is_empty());
        let value = json(&rendered.stdout);
        assert_eq!(value["ok"], true);
        assert_eq!(value["command"], "check");
        assert_eq!(value["provider_id"], provider.id);
        assert_eq!(value["model"], NEW_MODEL);
        assert_eq!(value["usable"], true);
        assert_eq!(value["http_status"], 200);
        assert!(!rendered.stdout.contains(KEY));
        let request = rx.recv_timeout(std::time::Duration::from_secs(2)).unwrap();
        handle.join().unwrap();
        assert_eq!(request.method, "POST");
        assert_eq!(request.path, "/anthropic/v1/messages");
        assert_eq!(request.header("x-api-key"), Some(KEY));
        assert_eq!(request.header("authorization"), None);
        assert_eq!(request.header("anthropic-version"), Some("2023-06-01"));
        let body: Value = serde_json::from_slice(&request.body).unwrap();
        assert_eq!(body["model"], NEW_MODEL);
        assert_eq!(body["max_tokens"], 32);
        assert_eq!(body["stream"], false);

        // 显式 --model 必须是已保存模型；不存在的模型不发起网络请求。
        let (m2_base, rx, handle) = start_mock_responses(vec![one_shot_response(200, valid_message)]);
        let m2_provider = write_vault_provider(
            &env,
            ProviderDraft {
                name: "CheckModel".into(),
                base_url: m2_base,
                models_url: String::new(),
                auth: AuthMode::Bearer,
                api_key: KEY.into(),
                models: vec![NEW_MODEL.into(), SECOND_MODEL.into()],
            },
        );
        let m2_id = m2_provider.id.to_string();
        let invalid_model = invoke(
            &env,
            &["check", "--provider", &m2_id, "--model", "not-saved", "--json"]);
        assert_eq!(invalid_model.exit, EXIT_USAGE);
        assert_eq!(json(&invalid_model.stdout)["error"]["code"], "MODEL_NOT_FOUND");
        let rendered = invoke(
            &env,
            &["check", "--provider", &m2_id, "--model", SECOND_MODEL, "--json"]);
        assert_eq!(rendered.exit, 0, "stdout={} stderr={}", rendered.stdout, rendered.stderr);
        assert_eq!(json(&rendered.stdout)["model"], SECOND_MODEL);
        let request = rx.recv_timeout(std::time::Duration::from_secs(2)).unwrap();
        handle.join().unwrap();
        let body: Value = serde_json::from_slice(&request.body).unwrap();
        assert_eq!(body["model"], SECOND_MODEL);

        // 人读成功输出。
        let (human_base, rx, handle) = start_mock_responses(vec![one_shot_response(200, valid_message)]);
        let human_provider = write_vault_provider(
            &env,
            ProviderDraft {
                name: "CheckHuman".into(),
                base_url: human_base,
                models_url: String::new(),
                auth: AuthMode::Bearer,
                api_key: KEY.into(),
                models: vec![NEW_MODEL.into()],
            },
        );
        let human = invoke(&env, &["check", "--provider", &human_provider.id.to_string()]);
        assert_eq!(human.exit, 0, "stdout={} stderr={}", human.stdout, human.stderr);
        assert!(human.stdout.starts_with("Key usable: "));
        assert!(!human.stdout.contains(KEY));
        let _ = rx.recv_timeout(std::time::Duration::from_secs(2)).unwrap();
        handle.join().unwrap();

        // 401 → AUTH_FAILED。
        let (auth_base, rx, handle) = start_mock_responses(vec![one_shot_response(
            401,
            b"{\"error\":\"bad key sk-...\"}",
        )]);
        let auth_provider = write_vault_provider(
            &env,
            ProviderDraft {
                name: "CheckAuth".into(),
                base_url: auth_base,
                models_url: String::new(),
                auth: AuthMode::Bearer,
                api_key: KEY.into(),
                models: vec![NEW_MODEL.into()],
            },
        );
        let rendered = invoke(&env, &["check", "--provider", &auth_provider.id.to_string(), "--json"]);
        assert_eq!(rendered.exit, EXIT_FAILURE);
        let value = json(&rendered.stdout);
        assert_eq!(value["error"]["code"], "AUTH_FAILED");
        assert_eq!(value["error"]["retryable"], false);
        assert!(!rendered.stdout.contains(KEY) && !rendered.stdout.contains("bad key"));
        let _ = rx.recv_timeout(std::time::Duration::from_secs(2)).unwrap();
        handle.join().unwrap();

        // 200 但响应结构不对 → PROTOCOL_ERROR。
        let (bad_base, rx, handle) = start_mock_responses(vec![one_shot_response(200, b"{\"type\":\"message\"}")]);
        let bad_provider = write_vault_provider(
            &env,
            ProviderDraft {
                name: "CheckBad".into(),
                base_url: bad_base,
                models_url: String::new(),
                auth: AuthMode::Bearer,
                api_key: KEY.into(),
                models: vec![NEW_MODEL.into()],
            },
        );
        let rendered = invoke(&env, &["check", "--provider", &bad_provider.id.to_string(), "--json"]);
        assert_eq!(rendered.exit, EXIT_FAILURE);
        assert_eq!(json(&rendered.stdout)["error"]["code"], "PROTOCOL_ERROR");
        assert!(!rendered.stdout.contains(KEY));
        let _ = rx.recv_timeout(std::time::Duration::from_secs(2)).unwrap();
        handle.join().unwrap();

        // 连接被拒绝 → NETWORK_ERROR。
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let refused_port = listener.local_addr().unwrap().port();
        drop(listener);
        let refused_provider = write_vault_provider(
            &env,
            ProviderDraft {
                name: "CheckRefused".into(),
                base_url: format!("http://127.0.0.1:{refused_port}"),
                models_url: String::new(),
                auth: AuthMode::ApiKey,
                api_key: KEY.into(),
                models: vec![NEW_MODEL.into()],
            },
        );
        let rendered = invoke(&env, &["check", "--provider", &refused_provider.id.to_string(), "--json"]);
        assert_eq!(rendered.exit, EXIT_FAILURE);
        let value = json(&rendered.stdout);
        assert_eq!(value["error"]["code"], "NETWORK_ERROR");
        assert_eq!(value["error"]["retryable"], true);
        assert!(!rendered.stdout.contains(KEY));

        let timeout_check = KeyCheckResult {
            status: KeyCheckStatus::Timeout,
            http_status: None,
            elapsed_ms: 10,
            summary: "timeout".into(),
            reply_preview: None,
            raw_http: None,
        };
        let failure = map_check_failure(&timeout_check);
        assert_eq!((failure.exit, failure.code, failure.retryable), (EXIT_FAILURE, "TIMEOUT", true));
    }

    #[test]
    fn models_and_check_online_actions_use_saved_proxy_and_report_broken_proxy_file() {
        use std::io::Write as _;
        use std::net::TcpListener;
        let env = CliEnv::new("proxy-online");
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let proxy_port = listener.local_addr().unwrap().port();
        let proxy = std::thread::spawn(move || {
            let mut targets = Vec::new();
            for _ in 0..2 {
                let Ok((mut stream, _)) = listener.accept() else { break; };
                let Some(request) = read_mock_request(&mut stream) else { continue; };
                let had_proxy_auth = request.header("proxy-authorization").is_some();
                targets.push((request.method, request.path, had_proxy_auth));
                let _ = stream.write_all(b"HTTP/1.1 407 Proxy Authentication Required\r\nProxy-Authenticate: Basic realm=\"fake\"\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
                let _ = stream.flush();
            }
            targets
        });
        let fake_proxy_password = "fake-cli-proxy-password-not-real";
        let config = crate::proxy::ProxyConfig {
            enabled: true,
            scheme: crate::proxy::ProxyScheme::Http,
            host: "127.0.0.1".into(),
            port: proxy_port,
            username: "fake-cli-proxy-user".into(),
            password: fake_proxy_password.into(),
        };
        crate::proxy::save_proxy(&crate::proxy::proxy_path_for_vault(&env.vault), &config).unwrap();
        let provider = write_vault_provider(
            &env,
            ProviderDraft {
                name: "ProxyCli".into(),
                // Direct connection to this port is never expected: the saved HTTP proxy must answer.
                base_url: "http://127.0.0.1:9".into(),
                models_url: String::new(),
                auth: AuthMode::Bearer,
                api_key: KEY.into(),
                models: vec![NEW_MODEL.into()],
            },
        );
        let id = provider.id.to_string();
        for args in [["models", "--provider", id.as_str(), "--json"], ["check", "--provider", id.as_str(), "--json"]] {
            let rendered = invoke(&env, &args);
            assert_eq!(rendered.exit, EXIT_FAILURE, "args={args:?} stdout={} stderr={}", rendered.stdout, rendered.stderr);
            let value = json(&rendered.stdout);
            assert_eq!(value["ok"], false);
            assert_eq!(value["error"]["code"], "NETWORK_ERROR");
            assert!(value["error"]["message"].as_str().unwrap().contains("代理认证失败"), "{}", rendered.stdout);
            for secret in [fake_proxy_password, KEY] {
                assert!(!rendered.stdout.contains(secret) && !rendered.stderr.contains(secret));
            }
        }
        let targets = proxy.join().unwrap();
        assert_eq!(targets.len(), 2);
        for (method, target, had_proxy_auth) in targets {
            assert!(target.starts_with("http://127.0.0.1:9/"), "explicit proxy must receive absolute-form target: {target}");
            assert!(had_proxy_auth, "plain-HTTP forward request carries proxy auth only toward the proxy");
            assert!(method == "GET" || method == "POST");
        }

        // A damaged settings file must fail closed instead of silently going direct.
        fs::write(crate::proxy::proxy_path_for_vault(&env.vault), b"corrupt proxy settings").unwrap();
        for args in [["models", "--provider", id.as_str(), "--json"], ["check", "--provider", id.as_str(), "--json"]] {
            let rendered = invoke(&env, &args);
            assert_eq!(rendered.exit, EXIT_FAILURE);
            let value = json(&rendered.stdout);
            assert_eq!(value["error"]["code"], "STATE_ERROR");
            assert!(!rendered.stdout.contains(KEY));
        }
    }

    #[test]
    fn export_and_import_never_open_claude_settings_or_write_them() {
        let env = CliEnv::new("import-no-service");
        let sentinel = b"SENTINEL settings file that is not valid JSON";
        fs::write(&env.settings, sentinel).unwrap();

        let input = env.dir.join("input.json");
        let body = serde_json::json!({
            "schema": 1,
            "providers": [{
                "name": "Sandboxed",
                "base_url": "https://sandboxed.example.test",
                "auth": "api_key",
                "api_key": KEY,
                "models": [NEW_MODEL]
            }]
        });
        fs::write(&input, serde_json::to_vec(&body).unwrap()).unwrap();

        let mut backend = VaultOnlyBackend {
            vault: env.vault.clone(),
        };
        let imported = execute_args(
            &os_args(&["import", "--in", input.to_str().unwrap(), "--json"]),
            &mut backend,
        );
        assert_eq!(imported.exit, 0, "stdout={} stderr={}", imported.stdout, imported.stderr);
        assert_eq!(json(&imported.stdout)["imported"], 1);
        assert_eq!(fs::read(&env.settings).unwrap(), sentinel);

        let output = env.dir.join("output.json");
        let exported = execute_args(
            &os_args(&["export", "--out", output.to_str().unwrap(), "--json"]),
            &mut backend,
        );
        assert_eq!(exported.exit, 0, "stdout={} stderr={}", exported.stdout, exported.stderr);
        assert_eq!(json(&exported.stdout)["providers"], 1);
        assert_eq!(fs::read(&env.settings).unwrap(), sentinel);

        // 人类可读输出同样不含 Key。
        let human = execute_args(
            &os_args(&["import", "--in", input.to_str().unwrap()]),
            &mut backend,
        );
        assert_eq!(human.exit, 0);
        assert!(!human.stdout.contains(KEY));
        let human_export = execute_args(
            &os_args(&["export", "--out", output.to_str().unwrap(), "--force"]),
            &mut backend,
        );
        assert_eq!(human_export.exit, 0);
        assert!(human_export.stdout.contains("Exported 1 provider(s)"));
        assert!(!human_export.stdout.contains(KEY));
    }

    struct ToolsBackend {
        status: crate::tools::ClaudeStatus,
        release: Option<crate::tools::ReleaseCheckResult>,
        install: Result<crate::tools::InstallOutcome, crate::tools::InstallError>,
        release_current: Option<String>,
        install_calls: usize,
    }

    impl ToolsBackend {
        fn new(status: crate::tools::ClaudeStatus) -> Self {
            Self { status, release: None, install: Err(crate::tools::InstallError { kind: crate::tools::InstallErrorKind::LaunchFailed }), release_current: None, install_calls: 0 }
        }
    }

    impl Backend for ToolsBackend {
        fn open(&mut self) -> Result<AppService, CliFailure> { panic!("tools commands must not open the vault") }
        fn vault_path(&mut self) -> Result<PathBuf, CliFailure> { panic!("tools commands must not open the vault") }
        fn apply(&mut self, _: &mut AppService, _: u64, _: &str) -> Result<ApplyOutcome, ApplyError> { unreachable!() }
        fn undo(&mut self, _: &mut AppService) -> Result<SwitchRecord, String> { unreachable!() }
        fn tool_status(&mut self) -> Result<crate::tools::ClaudeStatus, CliFailure> { Ok(self.status.clone()) }
        fn tool_release(&mut self, current: &str) -> Result<crate::tools::ReleaseCheckResult, CliFailure> {
            self.release_current = Some(current.to_string());
            Ok(self.release.clone().unwrap_or_else(|| crate::tools::check_latest_for_at("http://127.0.0.1:9/never", current, &AtomicBool::new(true), std::time::Duration::from_secs(1))))
        }
        fn tool_install(&mut self) -> Result<crate::tools::InstallOutcome, CliFailure> {
            self.install_calls += 1;
            self.install.clone().map_err(tool_install_failure)
        }
    }

    fn sample_install() -> crate::tools::ClaudeInstallation {
        crate::tools::ClaudeInstallation {
            source: crate::tools::InstallSource::Npm,
            version: Some("2.1.353".into()),
            binary_path: PathBuf::from(r"C:\Users\demo\AppData\Roaming\npm\node_modules\@anthropic-ai\claude-code\bin\claude.exe"),
            launcher_path: Some(PathBuf::from(r"C:\Users\demo\AppData\Roaming\npm\claude.cmd")),
            on_path: true,
            issue: None,
        }
    }

    #[test]
    fn tools_status_not_installed_is_successful_json_without_update_request() {
        let mut backend = ToolsBackend::new(crate::tools::ClaudeStatus { supported: true, installations: vec![], active: None });
        let r = execute_args(&os_args(&["tools", "status", "claude-code", "--json"]), &mut backend);
        assert_eq!(r.exit, 0, "stderr={}", r.stderr);
        assert!(r.stderr.is_empty());
        assert_eq!(r.stdout.lines().count(), 1);
        let v = json(&r.stdout);
        assert_eq!(v["ok"], true);
        assert_eq!(v["command"], "tools.status");
        assert_eq!(v["tool"], "claude-code");
        assert_eq!(v["installed"], false);
        assert!(v["version"].is_null());
        assert!(v["binary_path"].is_null());
        assert_eq!(v["installations"].as_array().unwrap().len(), 0);
        assert_eq!(v["update"]["state"], "not_applicable");
        assert!(backend.release_current.is_none(), "no installed version means no network check");
        let h = execute_args(&os_args(&["tools", "status", "claude-code"]), &mut backend);
        assert_eq!(h.exit, 0);
        assert_eq!(h.stdout, "Claude Code: not installed\nUpdate: not checked\n");
    }

    #[test]
    fn tools_status_reports_actual_binary_update_hint_and_offline_truthfully() {
        let mut backend = ToolsBackend::new(crate::tools::ClaudeStatus { supported: true, installations: vec![sample_install()], active: Some(0) });
        backend.release = Some(crate::tools::ReleaseCheckResult {
            channel: "latest", installed_version: "2.1.353".into(), latest_version: Some("2.1.354".into()),
            state: crate::tools::ReleaseState::UpdateAvailable { latest: "2.1.354".into() }, http_status: Some(200), elapsed_ms: 12,
        });
        let r = execute_args(&os_args(&["tools", "status", "claude-code", "--json"]), &mut backend);
        assert_eq!(r.exit, 0);
        let v = json(&r.stdout);
        assert_eq!(v["installed"], true);
        assert_eq!(v["source"], "npm");
        assert_eq!(v["version"], "2.1.353");
        assert!(v["binary_path"].as_str().unwrap().ends_with(r"claude-code\bin\claude.exe"));
        assert!(v["launcher_path"].as_str().unwrap().ends_with(r"npm\claude.cmd"));
        assert_eq!(v["on_path"], true);
        assert_eq!(v["update"]["state"], "update_available");
        assert_eq!(v["update"]["latest_version"], "2.1.354");
        assert_eq!(backend.release_current.as_deref(), Some("2.1.353"));
        let h = execute_args(&os_args(&["tools", "status", "claude-code"]), &mut backend);
        assert_eq!(h.exit, 0);
        assert!(h.stdout.contains("Version: 2.1.353"));
        assert!(h.stdout.contains("update available: 2.1.354"));
        assert!(h.stdout.contains(r"claude-code\bin\claude.exe"));

        backend.release = Some(crate::tools::ReleaseCheckResult {
            channel: "latest", installed_version: "2.1.353".into(), latest_version: None,
            state: crate::tools::ReleaseState::Unknown { reason: crate::tools::ReleaseFailure::Http(403) }, http_status: Some(403), elapsed_ms: 20,
        });
        let offline = execute_args(&os_args(&["tools", "status", "claude-code", "--json"]), &mut backend);
        assert_eq!(offline.exit, 0, "local status is still a successful read");
        let v = json(&offline.stdout);
        assert_eq!(v["installed"], true);
        assert_eq!(v["update"]["state"], "unknown");
        assert_eq!(v["update"]["reason"], "http_error");
        assert_eq!(v["update"]["http_status"], 403);
        assert!(v["update"]["latest_version"].is_null());
        let human = execute_args(&os_args(&["tools", "status", "claude-code"]), &mut backend);
        assert!(human.stdout.contains("unable to check (http_error)"));
        assert!(!human.stdout.to_ascii_lowercase().contains("up to date"));
    }

    #[test]
    fn tools_install_json_human_idempotency_and_failure_exit_codes() {
        let mut backend = ToolsBackend::new(crate::tools::ClaudeStatus { supported: true, installations: vec![], active: None });
        backend.install = Ok(crate::tools::InstallOutcome { already_installed: false, version: "2.1.353".into(), binary_path: PathBuf::from(r"C:\Users\demo\.local\bin\claude.exe"), source: crate::tools::InstallSource::Native, on_path: true, path_added: true });
        let r = execute_args(&os_args(&["tools", "install", "claude-code", "--json"]), &mut backend);
        assert_eq!(r.exit, 0, "stderr={}", r.stderr);
        assert_eq!(r.stdout.lines().count(), 1);
        let v = json(&r.stdout);
        assert_eq!(v["command"], "tools.install");
        assert_eq!(v["channel"], "latest");
        assert_eq!(v["already_installed"], false);
        assert_eq!(v["version"], "2.1.353");
        assert_eq!(v["source"], "native");
        assert_eq!(v["on_path"], true);
        assert_eq!(v["path_added"], true);
        let human = execute_args(&os_args(&["tools", "install", "claude-code"]), &mut backend);
        assert_eq!(human.exit, 0);
        assert!(human.stdout.contains("Installed Claude Code 2.1.353 (native, latest channel)."));
        assert!(human.stdout.contains("open a new terminal"));
        assert_eq!(backend.install_calls, 2);

        backend.install = Ok(crate::tools::InstallOutcome { already_installed: true, version: "2.1.353".into(), binary_path: PathBuf::from(r"C:\npm\claude.exe"), source: crate::tools::InstallSource::Npm, on_path: true, path_added: false });
        let noop = execute_args(&os_args(&["tools", "install", "claude-code", "--json"]), &mut backend);
        assert_eq!(noop.exit, 0);
        let v = json(&noop.stdout);
        assert_eq!(v["already_installed"], true);
        assert_eq!(v["source"], "npm");
        assert_eq!(v["path_added"], false);
        let human_noop = execute_args(&os_args(&["tools", "install", "claude-code"]), &mut backend);
        assert_eq!(human_noop.exit, 0);
        assert!(human_noop.stdout.contains("left unchanged; no changes were made."));

        // Existing off-PATH native install: the installer is not rerun, only user PATH is repaired.
        backend.install = Ok(crate::tools::InstallOutcome { already_installed: true, version: "2.1.353".into(), binary_path: PathBuf::from(r"C:\Users\demo\.local\bin\claude.exe"), source: crate::tools::InstallSource::Native, on_path: true, path_added: true });
        let repaired = execute_args(&os_args(&["tools", "install", "claude-code", "--json"]), &mut backend);
        assert_eq!(repaired.exit, 0);
        let v = json(&repaired.stdout);
        assert_eq!(v["already_installed"], true);
        assert_eq!(v["source"], "native");
        assert_eq!(v["path_added"], true);
        let human_repaired = execute_args(&os_args(&["tools", "install", "claude-code"]), &mut backend);
        assert!(human_repaired.stdout.contains("left unchanged; added the native bin directory to current user PATH; open a new terminal"));

        backend.install = Err(crate::tools::InstallError { kind: crate::tools::InstallErrorKind::ExistingInstallUnusable });
        let blocked = execute_args(&os_args(&["tools", "install", "claude-code", "--json"]), &mut backend);
        assert_eq!(blocked.exit, EXIT_BLOCKED);
        let v = json(&blocked.stdout);
        assert_eq!(v["ok"], false);
        assert_eq!(v["command"], "tools.install");
        assert_eq!(v["error"]["code"], "INSTALL_UNUSABLE");
        assert_eq!(v["error"]["retryable"], false);

        backend.install = Err(crate::tools::InstallError { kind: crate::tools::InstallErrorKind::InstallerFailed(Some(1)) });
        let failed = execute_args(&os_args(&["tools", "install", "claude-code", "--json"]), &mut backend);
        assert_eq!(failed.exit, EXIT_FAILURE);
        let v = json(&failed.stdout);
        assert_eq!(v["error"]["code"], "INSTALL_FAILED");
        assert!(v["error"]["message"].as_str().unwrap().contains("exit code 1"));
        assert_eq!(v["error"]["retryable"], true);
    }

    #[test]
    fn tools_parser_rejects_unknown_tool_extra_args_and_channel_flags() {
        let mut backend = UnusedBackend;
        for args in [
            &["tools"][..],
            &["tools", "status", "other-tool", "--json"],
            &["tools", "install", "claude-code", "--channel", "stable", "--json"],
            &["tools", "update", "claude-code", "--json"],
        ] {
            let r = execute_args(&os_args(args), &mut backend);
            assert_eq!(r.exit, EXIT_USAGE, "args={args:?}");
            if args.contains(&"--json") {
                let v = json(&r.stdout);
                assert_eq!(v["ok"], false, "args={args:?}");
                assert_eq!(v["command"], "tools", "args={args:?}");
                assert_eq!(v["error"]["code"], "USAGE", "args={args:?}");
            } else {
                assert!(r.stdout.is_empty(), "args={args:?}");
                assert!(r.stderr.contains("error[USAGE]"), "args={args:?}");
            }
        }
        let r = execute_args(&os_args(&["tools", "install", "claude-code", "--channel", "stable", "--json"]), &mut backend);
        let v = json(&r.stdout);
        assert_eq!(v["ok"], false);
        assert_eq!(v["command"], "tools");
        assert_eq!(v["error"]["code"], "USAGE");
        assert_eq!(parse_args(&os_args(&["tools", "status", "claude-code", "--json"])).unwrap(), Command::ToolsStatus { json: true });
        assert_eq!(parse_args(&os_args(&["tools", "install", "claude-code"])).unwrap(), Command::ToolsInstall { json: false });
    }

    #[test]
    fn injector_parser_accepts_only_closed_presets_and_fixed_confirmation_flags() {
        let parsed = parse_args(&os_args(&[
            "injector", "apply", "--disable-artifact", "--default-mode=bypassPermissions",
            "--disable-nonessential-traffic", "--hide-attribution", "--disable-auto-updater",
            "--takeover", "--allow-bypass-permissions", "--json",
        ]))
        .unwrap();
        let Command::InjectorApply { selections, allow_takeover, allow_bypass, json: as_json } = parsed else {
            panic!("expected injector apply");
        };
        assert!(allow_takeover && allow_bypass && as_json);
        assert_eq!(
            selections,
            [
                (InjectorField::DisableArtifact, Some("1".to_string())),
                (InjectorField::DefaultMode, Some("bypassPermissions".to_string())),
                (InjectorField::DisableNonessentialTraffic, Some("1".to_string())),
                (InjectorField::HideAttribution, Some(inject::HIDDEN_ATTRIBUTION_JSON.to_string())),
                (InjectorField::DisableAutoUpdater, Some("1".to_string())),
            ]
        );
        assert_eq!(parse_args(&os_args(&["injector", "status"])).unwrap(), Command::InjectorStatus { json: false });
        assert_eq!(parse_args(&os_args(&["injector", "restore", "--json"])).unwrap(), Command::InjectorRestore { json: true });
        assert_eq!(
            parse_args(&os_args(&["injector", "apply", "--default-mode", "auto"])).unwrap(),
            Command::InjectorApply {
                selections: [
                    (InjectorField::DisableArtifact, None),
                    (InjectorField::DefaultMode, Some("auto".to_string())),
                    (InjectorField::DisableNonessentialTraffic, None),
                    (InjectorField::HideAttribution, None),
                    (InjectorField::DisableAutoUpdater, None),
                ],
                allow_takeover: false,
                allow_bypass: false,
                json: false,
            }
        );

        let mut backend = UnusedBackend;
        for args in [
            &["injector", "--json"][..],
            &["injector", "unknown", "--json"],
            &["injector", "status", "extra", "--json"],
            &["injector", "restore", "--takeover", "--json"],
            &["injector", "apply", "--json"],
            &["injector", "apply", "--takeover", "--json"],
            &["injector", "apply", "--default-mode", "--json"],
            &["injector", "apply", "--default-mode", "manual", "--json"],
            &["injector", "apply", "--default-mode=plan", "--default-mode=auto", "--json"],
            &["injector", "apply", "--hide-attribution", "--hide-attribution", "--json"],
            &["injector", "apply", "--hide-attribution=yes", "--json"],
            &["injector", "apply", "--disable-artifact", "--takeover", "--takeover", "--json"],
            &["injector", "apply", "--allow-bypass-permissions=1", "--json"],
            &["injector", "apply", "--api-key", "sk-never-reflect-injector", "--json"],
            &["injector", "apply", "hide_attribution", "--json"],
        ] {
            let r = execute_args(&os_args(args), &mut backend);
            assert_eq!(r.exit, EXIT_USAGE, "args={args:?}");
            let v = json(&r.stdout);
            assert_eq!(v["ok"], false, "args={args:?}");
            assert_eq!(v["command"], "injector", "args={args:?}");
            assert_eq!(v["error"]["code"], "USAGE", "args={args:?}");
            assert!(!r.stdout.contains("sk-never-reflect"), "usage must not reflect an unknown option value");
            assert!(r.stderr.is_empty(), "args={args:?}");
        }
    }

    #[test]
    fn injector_cli_applies_declarative_presets_reports_status_and_restores_exact_bytes() {
        let env = CliEnv::new("injector-cli");
        let before = fs::read(&env.settings).unwrap();
        let status = invoke(&env, &["injector", "status", "--json"]);
        assert_eq!(status.exit, EXIT_OK, "stderr={}", status.stderr);
        assert!(status.stderr.is_empty());
        let v = json(&status.stdout);
        assert_eq!(v["command"], "injector.status");
        assert_eq!(v["pending"], false);
        let fields = v["fields"].as_array().unwrap();
        assert_eq!(fields.len(), 5);
        let ids: Vec<&str> = fields.iter().map(|f| f["id"].as_str().unwrap()).collect();
        assert_eq!(
            ids,
            ["disable_artifact", "default_mode", "disable_nonessential_traffic", "hide_attribution", "disable_auto_updater"]
        );
        assert!(fields.iter().all(|f| f["state"] == "absent" && f["value"].is_null() && f["owned"] == false && f["applied"] == false));
        assert_eq!(fields[0]["path"], "env.CLAUDE_CODE_DISABLE_ARTIFACT");
        assert_eq!(fields[0]["type"], "string");
        assert_eq!(fields[1]["allowed"], serde_json::json!(["default", "acceptEdits", "plan", "auto", "dontAsk", "bypassPermissions"]));
        assert_eq!(fields[3]["path"], "attribution");
        assert_eq!(fields[3]["type"], "object");
        assert_eq!(fields[4]["path"], "env.DISABLE_AUTOUPDATER");
        assert_eq!(fields[4]["allowed"], serde_json::json!(["1"]));

        let applied = invoke(&env, &["injector", "apply", "--hide-attribution", "--disable-auto-updater", "--json"]);
        assert_eq!(applied.exit, EXIT_OK, "stdout={} stderr={}", applied.stdout, applied.stderr);
        assert!(applied.stderr.is_empty());
        let v = json(&applied.stdout);
        assert_eq!(v["ok"], true);
        assert_eq!(v["schema"], 1);
        assert_eq!(v["command"], "injector.apply");
        assert_eq!(v["changed_fields"], serde_json::json!(["hide_attribution", "disable_auto_updater"]));
        assert_eq!(v["next_action"], "start_new_session");
        let disk = env.settings_json();
        assert_eq!(disk["attribution"], serde_json::json!({"commit": "", "pr": "", "sessionUrl": false}));
        assert_eq!(disk["env"]["DISABLE_AUTOUPDATER"], "1");
        assert_eq!(disk["env"]["ANTHROPIC_MODEL"], OLD_MODEL);
        assert_eq!(disk["env"]["ANTHROPIC_API_KEY"], OLD_KEY);
        assert_eq!(disk["theme"], "dark");
        assert!(disk["env"].get("CLAUDE_CODE_DISABLE_ARTIFACT").is_none());
        let after_apply = fs::read(&env.settings).unwrap();
        // The encrypted vault must not expose preset records as plaintext either.
        let vault = fs::read(&env.vault).unwrap();
        let vault_text = String::from_utf8_lossy(&vault);
        assert!(!vault_text.contains("hide_attribution") && !vault_text.contains("disable_auto_updater"));

        let human_status = invoke(&env, &["injector", "status"]);
        assert_eq!(human_status.exit, EXIT_OK);
        assert!(human_status.stderr.is_empty());
        assert!(human_status.stdout.contains("FIELD") && human_status.stdout.contains("STATE") && human_status.stdout.contains("APPLIED"));
        assert!(human_status.stdout.contains(HIDDEN_ATTRIBUTION_JSON));
        assert!(human_status.stdout.contains("disable_artifact"));
        assert!(!human_status.stdout.contains(OLD_KEY), "status must not echo unrelated settings");
        let after_status = invoke(&env, &["injector", "status", "--json"]);
        let v = json(&after_status.stdout);
        let fields = v["fields"].as_array().unwrap();
        assert!(fields[..3].iter().all(|f| f["state"] == "absent" && f["owned"] == false && f["applied"] == false));
        assert_eq!(fields[3]["state"], "present");
        assert_eq!(fields[3]["value"], HIDDEN_ATTRIBUTION_JSON);
        assert_eq!(fields[3]["owned"], true);
        assert_eq!(fields[3]["applied"], true);
        assert_eq!(fields[4]["state"], "present");
        assert_eq!(fields[4]["value"], "1");
        assert_eq!(fields[4]["owned"], true);
        assert_eq!(fields[4]["applied"], true);

        let repeated = invoke(&env, &["injector", "apply", "--hide-attribution", "--disable-auto-updater", "--json"]);
        assert_eq!(repeated.exit, EXIT_OK);
        let v = json(&repeated.stdout);
        assert_eq!(v["changed_fields"], serde_json::json!([]));
        assert_eq!(v["next_action"], "none");
        assert_eq!(fs::read(&env.settings).unwrap(), after_apply, "idempotent apply must not rewrite bytes");

        // apply is a complete declaration: omitting an owned preset restores just that field.
        let narrowed = invoke(&env, &["injector", "apply", "--hide-attribution", "--json"]);
        assert_eq!(narrowed.exit, EXIT_OK, "stdout={} stderr={}", narrowed.stdout, narrowed.stderr);
        let v = json(&narrowed.stdout);
        assert_eq!(v["changed_fields"], serde_json::json!(["disable_auto_updater"]));
        assert_eq!(v["next_action"], "start_new_session");
        let disk = env.settings_json();
        assert!(disk["env"].get("DISABLE_AUTOUPDATER").is_none());
        assert_eq!(disk["env"]["ANTHROPIC_MODEL"], OLD_MODEL);
        assert_eq!(disk["attribution"], serde_json::json!({"commit": "", "pr": "", "sessionUrl": false}));

        let restored_human = invoke(&env, &["injector", "restore"]);
        assert_eq!(restored_human.exit, EXIT_OK, "stderr={}", restored_human.stderr);
        assert_eq!(restored_human.stdout, "Injector restored.\nchanged: hide_attribution\nnext: start a new Claude Code session.\n");
        assert!(restored_human.stderr.is_empty());
        assert_eq!(fs::read(&env.settings).unwrap(), before, "restore must return the exact original bytes");
        let again = invoke(&env, &["injector", "restore", "--json"]);
        assert_eq!(again.exit, EXIT_OK);
        let v = json(&again.stdout);
        assert_eq!(v["command"], "injector.restore");
        assert_eq!(v["changed_fields"], serde_json::json!([]));
        assert_eq!(v["next_action"], "none");
        let v = json(&invoke(&env, &["injector", "status", "--json"]).stdout);
        assert!(v["fields"].as_array().unwrap().iter().all(|f| f["state"] == "absent" && f["owned"] == false && f["applied"] == false));

        // Human apply wording and an owned field externally changed underneath us.
        let human_apply = invoke(&env, &["injector", "apply", "--disable-artifact"]);
        assert_eq!(human_apply.exit, EXIT_OK);
        assert_eq!(human_apply.stdout, "Injector updated.\nchanged: disable_artifact\nnext: start a new Claude Code session.\n");
        let injected = fs::read_to_string(&env.settings).unwrap();
        fs::write(&env.settings, injected.replace("\"1\"", "\"external-artifact-marker\"")).unwrap();
        let changed_outside = fs::read(&env.settings).unwrap();
        let conflict = invoke(&env, &["injector", "restore", "--json"]);
        assert_eq!(conflict.exit, EXIT_BLOCKED);
        assert!(conflict.stderr.is_empty());
        let v = json(&conflict.stdout);
        assert_eq!(v["command"], "injector.restore");
        assert_eq!(v["error"]["code"], "INJECTOR_CONFLICT");
        assert_eq!(v["error"]["retryable"], false);
        assert!(!conflict.stdout.contains("external-artifact-marker"), "external setting values must not be echoed");
        assert_eq!(fs::read(&env.settings).unwrap(), changed_outside, "a conflict must not write");
        let v = json(&invoke(&env, &["injector", "status", "--json"]).stdout);
        let artifact = v["fields"].as_array().unwrap().iter().find(|f| f["id"] == "disable_artifact").unwrap();
        assert_eq!(artifact["state"], "other");
        assert!(artifact["value"].is_null());
        assert_eq!(artifact["owned"], true);
        assert_eq!(artifact["applied"], false);
    }

    #[test]
    fn injector_cli_confirmations_and_refusals_are_explicit_and_never_echo_external_values() {
        let env = CliEnv::new("injector-cli-confirm");
        let original = br#"{"attribution":{"sessionUrl":true,"pr":"","commit":"private-marker-external-value"},"theme":"dark"}"#;
        fs::write(&env.settings, original).unwrap();
        let refused = invoke(&env, &["injector", "apply", "--hide-attribution", "--json"]);
        assert_eq!(refused.exit, EXIT_BLOCKED);
        assert!(refused.stderr.is_empty());
        let v = json(&refused.stdout);
        assert_eq!(v["command"], "injector.apply");
        assert_eq!(v["error"]["code"], "CONFIRM_REQUIRED");
        assert!(v["error"]["hint"].as_str().unwrap().contains("--takeover"));
        assert!(!refused.stdout.contains("private-marker"), "takeover errors must not echo the existing object");
        assert_eq!(fs::read(&env.settings).unwrap(), original);

        let taken = invoke(&env, &["injector", "apply", "--hide-attribution", "--takeover", "--json"]);
        assert_eq!(taken.exit, EXIT_OK, "stdout={} stderr={}", taken.stdout, taken.stderr);
        assert_eq!(json(&taken.stdout)["changed_fields"], serde_json::json!(["hide_attribution"]));
        let disk: Value = serde_json::from_slice(&fs::read(&env.settings).unwrap()).unwrap();
        assert_eq!(disk["attribution"], serde_json::json!({"commit": "", "pr": "", "sessionUrl": false}));
        assert_eq!(disk["attribution"].as_object().unwrap().len(), 3, "whole-object replacement, never member merge");
        assert!(disk["attribution"].get("commit").is_some(), "replaced object retains only the fixed three members");
        assert_eq!(disk["attribution"]["commit"], "");
        let restored = invoke(&env, &["injector", "restore", "--json"]);
        assert_eq!(restored.exit, EXIT_OK);
        assert_eq!(json(&restored.stdout)["changed_fields"], serde_json::json!(["hide_attribution"]));
        let after: Value = serde_json::from_slice(&fs::read(&env.settings).unwrap()).unwrap();
        assert_eq!(
            after["attribution"],
            serde_json::json!({"commit": "private-marker-external-value", "pr": "", "sessionUrl": true}),
            "restore returns the remembered original value as a whole object"
        );

        let bypass_env = CliEnv::new("injector-cli-bypass");
        let risky = br#"{"permissions":{"defaultMode":"bypassPermissions"},"theme":"dark"}"#;
        fs::write(&bypass_env.settings, risky).unwrap();
        // Even an equal, previously unmanaged bypassPermissions must be explicitly confirmed to adopt it.
        let refused = invoke(&bypass_env, &["injector", "apply", "--default-mode", "bypassPermissions", "--json"]);
        assert_eq!(refused.exit, EXIT_BLOCKED);
        let v = json(&refused.stdout);
        assert_eq!(v["error"]["code"], "CONFIRM_REQUIRED");
        assert!(v["error"]["hint"].as_str().unwrap().contains("--allow-bypass-permissions"));
        assert_eq!(fs::read(&bypass_env.settings).unwrap(), risky);
        let adopted = invoke(&bypass_env, &["injector", "apply", "--default-mode=bypassPermissions", "--allow-bypass-permissions", "--json"]);
        assert_eq!(adopted.exit, EXIT_OK, "stdout={} stderr={}", adopted.stdout, adopted.stderr);
        let v = json(&adopted.stdout);
        assert_eq!(v["changed_fields"], serde_json::json!([]), "equal explicit adoption records ownership only");
        assert_eq!(v["next_action"], "none");
        assert_eq!(fs::read(&bypass_env.settings).unwrap(), risky);
        let v = json(&invoke(&bypass_env, &["injector", "status", "--json"]).stdout);
        let mode = v["fields"].as_array().unwrap().iter().find(|f| f["id"] == "default_mode").unwrap();
        assert_eq!(mode["value"], "bypassPermissions");
        assert_eq!(mode["owned"], true);
        assert_eq!(mode["applied"], true);
        let restored = invoke(&bypass_env, &["injector", "restore", "--json"]);
        assert_eq!(restored.exit, EXIT_OK);
        assert_eq!(json(&restored.stdout)["changed_fields"], serde_json::json!([]));
        assert_eq!(fs::read(&bypass_env.settings).unwrap(), risky, "original already equals live; release is metadata-only");

        let unsupported_env = CliEnv::new("injector-cli-unsupported");
        let wrong_type = br#"{"attribution":"private-type-marker","env":{"DISABLE_AUTOUPDATER":true}}"#;
        fs::write(&unsupported_env.settings, wrong_type).unwrap();
        for args in [
            &["injector", "apply", "--hide-attribution", "--takeover", "--json"][..],
            &["injector", "apply", "--disable-auto-updater", "--takeover", "--json"][..],
        ] {
            let refused = invoke(&unsupported_env, args);
            assert_eq!(refused.exit, EXIT_BLOCKED, "args={args:?}");
            let v = json(&refused.stdout);
            assert_eq!(v["error"]["code"], "INJECTOR_UNSUPPORTED", "args={args:?}");
            assert!(!refused.stdout.contains("private-type-marker"));
            assert_eq!(fs::read(&unsupported_env.settings).unwrap(), wrong_type);
        }
    }

    #[test]
    fn injector_failure_mapping_reports_partial_writes_and_hides_raw_backend_text() {
        for (raw, code, exit) in [
            ("Claude 配置已更新，但本地注入记录保存失败，请重启应用核对状态：private-detail", "PARTIAL_WRITE", EXIT_FAILURE),
            ("保存注入记录失败：private-detail", "INJECTOR_FAILED", EXIT_FAILURE),
            ("无法保存配置注入写前日志，已取消：private-detail", "INJECTOR_FAILED", EXIT_FAILURE),
            ("写入 Claude 配置失败：private-detail", "INJECTOR_FAILED", EXIT_FAILURE),
            ("读取 Claude 配置文件失败：private-detail", "STATE_ERROR", EXIT_FAILURE),
        ] {
            let failure = map_injector_update_error(raw);
            assert_eq!(failure.code, code, "raw={raw}");
            assert_eq!(failure.exit, exit, "raw={raw}");
            assert!(!failure.message.contains("private-detail") && !failure.hint.contains("private-detail"));
        }
        let pending = map_injector_update_error(service::PENDING_BLOCKED_MESSAGE);
        assert_eq!((pending.code, pending.exit), ("PENDING_WRITE", EXIT_BLOCKED));
        for raw in ["env.DISABLE_AUTOUPDATER 已有其他值（\"private-detail\"）。", "attribution 的现有值不是JSON 对象，注入器不会改写它。"] {
            let failure = map_injector_update_error(raw);
            assert!(!failure.message.contains("private-detail") && !failure.hint.contains("private-detail"));
        }
    }
}
