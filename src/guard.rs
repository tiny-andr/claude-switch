//! guard：写入/回滚前检测运行中的 Claude Code CLI 进程及其会话状态。
//!
//! 只读：不杀用户会话、不弹窗；仅在发现运行中的 Claude Code CLI 时启动一次
//! `claude agents --json` 读取官方会话状态。只有确认所有会话都处于 `idle` 才放行；
//! 回复中、无法启动探测、超时、输出异常或缺少对应 PID 时一律拒绝写入。
//!
//! Windows 用 Toolhelp32 快照枚举进程，按进程名 + 可执行路径（+ 旧式 node/bun CLI 的命令行）分类：
//! - `claude.exe`（大小写不敏感）通常就是 Claude Code CLI；
//! - 可执行路径含 `AnthropicClaude` 的是 Claude Desktop，必须排除，绝不阻止；
//! - 路径读不到但名字是 `claude.exe` 时按保守原则计入（path=None，加 warning）。
//! - 可选：`node.exe` / `bun.exe` 且命令行含 `@anthropic-ai\claude-code` 的旧式 CLI 也计入。
//!
//! Linux/Unix 扫描 `/proc`：`claude`（含路径未知）或命令行含 `@anthropic-ai/claude-code`
//! 的 node/bun 进程计入；Claude Desktop（路径含 `AnthropicClaude` / `claude-desktop`）排除；
//! 之后运行 `claude agents --json`，判定语义与 Windows 完全相同。

use std::io::Read;
use std::process::{Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

#[cfg(windows)]
use std::ffi::c_void;
#[cfg(windows)]
use std::mem::size_of;
#[cfg(windows)]
use std::os::windows::process::CommandExt;
#[cfg(windows)]
use std::ptr;

#[cfg(windows)]
use windows_sys::Win32::Foundation::{
    CloseHandle, GetLastError, ERROR_NO_MORE_FILES, HANDLE, INVALID_HANDLE_VALUE, UNICODE_STRING,
};
#[cfg(windows)]
use windows_sys::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W, TH32CS_SNAPPROCESS,
};
#[cfg(windows)]
use windows_sys::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress};
#[cfg(windows)]
use windows_sys::Win32::System::Threading::{
    OpenProcess, QueryFullProcessImageNameW, CREATE_NO_WINDOW, PROCESS_QUERY_LIMITED_INFORMATION,
};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ClaudeProcess {
    pub pid: u32,
    pub name: String,
    pub path: Option<String>,
}

#[derive(Clone, Debug)]
pub struct GuardReport {
    pub processes: Vec<ClaudeProcess>, // 仅判定为 Claude Code CLI 的进程
    pub scan_complete: bool,           // 报告本身是否可信；快照等失败为 false
    pub sessions: Vec<AgentSession>,   // 官方 `claude agents --json` 返回的会话状态
    pub activity: SessionActivity,     // 汇总判定；Idle 才允许写入
    pub warnings: Vec<String>,         // 可安全展示/记录，不含敏感信息
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SessionActivity {
    Idle,
    Busy,
    Unknown,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AgentSession {
    pub pid: u32,
    pub activity: SessionActivity,
}

/// 官方状态查询的输入大小与耗时上限：异常输出或卡死都不能无限阻塞界面/写入。
const MAX_AGENTS_OUTPUT_BYTES: usize = 2 * 1024 * 1024;
const AGENTS_PROBE_TIMEOUT: Duration = Duration::from_millis(2500);

/// 进程分类结果（纯函数 `classify_process` 的返回值）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ProcessClass {
    /// 判定为 Claude Code CLI，应进入 `GuardReport::processes`。
    ClaudeCli,
    /// 明确是 Claude Desktop 的 claude.exe/claude，必须排除。
    ClaudeDesktop,
    /// 与 Claude Code CLI 无关。
    Unrelated,
}

/// 路径是否属于 Claude Desktop 安装（目录名含 `AnthropicClaude`，大小写不敏感）。
fn is_claude_desktop_path(path: &str) -> bool {
    path.to_lowercase().contains("anthropicclaude")
}

/// 命令行是否含 `@anthropic-ai\claude-code`（也接受正斜杠写法，大小写不敏感）。
fn command_line_is_claude_code(command_line: &str) -> bool {
    let lower = command_line.to_lowercase();
    lower.contains("@anthropic-ai\\claude-code") || lower.contains("@anthropic-ai/claude-code")
}

/// Windows 纯分类函数：给出进程名、可执行路径（读不到为 None）和命令行（取不到为 None），
/// 判断它是不是应当计入的 Claude Code CLI 进程。
#[cfg(windows)]
fn classify_process(name: &str, path: Option<&str>, command_line: Option<&str>) -> ProcessClass {
    if name.eq_ignore_ascii_case("claude.exe") {
        if let Some(p) = path {
            if is_claude_desktop_path(p) {
                return ProcessClass::ClaudeDesktop;
            }
        }
        return ProcessClass::ClaudeCli;
    }

    if name.eq_ignore_ascii_case("node.exe") || name.eq_ignore_ascii_case("bun.exe") {
        if let Some(cmd) = command_line {
            if command_line_is_claude_code(cmd) {
                return ProcessClass::ClaudeCli;
            }
        }
    }

    ProcessClass::Unrelated
}

/// Linux/Unix 纯分类函数。`claude` 进程（路径未知时保守计入）或带
/// `@anthropic-ai/claude-code` 命令行的 node/bun 计入；Claude Desktop 明确排除。
#[cfg(unix)]
fn classify_process(name: &str, path: Option<&str>, command_line: Option<&str>) -> ProcessClass {
    use std::path::Path;

    let lower_name = name.to_ascii_lowercase();
    let base = path
        .and_then(|value| Path::new(value).file_name())
        .and_then(|value| value.to_str())
        .map(|value| value.to_ascii_lowercase());
    let lower_path = path.map(|value| value.to_ascii_lowercase()).unwrap_or_default();
    let is_desktop = is_claude_desktop_path(&lower_path)
        || lower_path.contains("claude-desktop")
        || lower_path.contains("claude desktop")
        || lower_name.contains("claude-desktop")
        || lower_name.contains("claude desktop");
    let is_claude_bin = lower_name == "claude" || base.as_deref() == Some("claude");
    if is_claude_bin {
        if is_desktop {
            return ProcessClass::ClaudeDesktop;
        }
        return ProcessClass::ClaudeCli;
    }
    let is_node_or_bun = lower_name == "node"
        || lower_name == "nodejs"
        || lower_name == "bun"
        || matches!(base.as_deref(), Some("node") | Some("nodejs") | Some("bun"));
    if is_node_or_bun {
        if let Some(cmd) = command_line {
            if command_line_is_claude_code(cmd) {
                return ProcessClass::ClaudeCli;
            }
        }
    }
    ProcessClass::Unrelated
}

#[cfg(windows)]
/// 从定长 UTF-16 缓冲（可能带 NUL 结尾）取出字符串。
fn utf16_to_string(buf: &[u16]) -> String {
    let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    String::from_utf16_lossy(&buf[..end])
}

/// 读取进程的可执行路径（Win32 路径）。失败返回 Win32 错误码。
#[cfg(windows)]
fn query_process_path(pid: u32) -> Result<String, u32> {
    unsafe {
        let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if handle.is_null() {
            return Err(GetLastError());
        }

        // QueryFullProcessImageNameW 的缓冲要求足够大（最大路径 32767 个 UTF-16 单元）。
        let mut buf = vec![0u16; 32768];
        let mut len = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(handle, 0, buf.as_mut_ptr(), &mut len);
        let err = GetLastError();
        CloseHandle(handle);

        if ok == 0 {
            return Err(err);
        }
        if len == 0 || len as usize > buf.len() {
            return Err(0);
        }
        buf.truncate(len as usize);
        Ok(String::from_utf16_lossy(&buf))
    }
}

#[cfg(windows)]
const PROCESS_COMMAND_LINE_INFORMATION: u32 = 60; // PROCESSINFOCLASS::ProcessCommandLineInformation
#[cfg(windows)]
const MAX_COMMAND_LINE_BYTES: u32 = 1 << 20; // 防御异常的大长度

#[cfg(windows)]
type NtQueryInformationProcessFn = unsafe extern "system" fn(
    process_handle: HANDLE,
    process_information_class: u32,
    process_information: *mut c_void,
    process_information_length: u32,
    return_length: *mut u32,
) -> i32;

/// 从 ntdll 动态取 NtQueryInformationProcess（不引入额外链接依赖）。
#[cfg(windows)]
fn nt_query_information_process() -> Option<NtQueryInformationProcessFn> {
    unsafe {
        let module_name: Vec<u16> = "ntdll.dll\0".encode_utf16().collect();
        let module = GetModuleHandleW(module_name.as_ptr());
        if module.is_null() {
            return None;
        }
        let proc = GetProcAddress(module, b"NtQueryInformationProcess\0".as_ptr());
        proc.map(|f| {
            // SAFETY: GetProcAddress 返回的确实是该名字导出的函数地址；签名按 ntdll 声明。
            std::mem::transmute::<unsafe extern "system" fn() -> isize, NtQueryInformationProcessFn>(f)
        })
    }
}

/// 读取进程命令行（可选增强，可能因权限/系统差异失败；失败返回 None，不影响 `scan_complete`）。
#[cfg(windows)]
fn query_process_command_line(pid: u32) -> Option<String> {
    let query = nt_query_information_process()?;

    unsafe {
        let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if handle.is_null() {
            return None;
        }

        // 第一次调用拿所需字节数（预期 STATUS_INFO_LENGTH_MISMATCH）。
        let mut needed: u32 = 0;
        let status = query(
            handle,
            PROCESS_COMMAND_LINE_INFORMATION,
            ptr::null_mut(),
            0,
            &mut needed,
        );
        if status >= 0 || needed == 0 || needed > MAX_COMMAND_LINE_BYTES {
            CloseHandle(handle);
            return None;
        }

        // Vec<u64> 保证对 UNICODE_STRING（含指针）的对齐。
        let words = (needed as usize).div_ceil(size_of::<u64>());
        let mut buffer: Vec<u64> = vec![0u64; words];
        let mut returned: u32 = 0;
        let status = query(
            handle,
            PROCESS_COMMAND_LINE_INFORMATION,
            buffer.as_mut_ptr().cast(),
            (words * size_of::<u64>()) as u32,
            &mut returned,
        );
        CloseHandle(handle);
        if status < 0 {
            return None;
        }

        let unicode = &*(buffer.as_ptr() as *const UNICODE_STRING);
        let char_count = (unicode.Length as usize) / 2;
        if char_count == 0 || unicode.Buffer.is_null() {
            return Some(String::new());
        }
        if char_count > words * size_of::<u64>() / 2 {
            return None;
        }
        let slice = std::slice::from_raw_parts(unicode.Buffer as *const u16, char_count);
        Some(String::from_utf16_lossy(slice))
    }
}

/// 用已完成的进程扫描结果驱动官方会话状态探测并汇总（Windows / Unix 共用）。
fn finish_report_with_probe<F>(
    mut processes: Vec<ClaudeProcess>,
    scan_complete: bool,
    warnings: Vec<String>,
    probe: F,
) -> GuardReport
where
    F: FnOnce() -> Result<Vec<AgentSession>, String>,
{
    processes.sort_by_key(|p| p.pid);
    let mut report = GuardReport {
        processes,
        scan_complete,
        sessions: Vec::new(),
        activity: SessionActivity::Unknown,
        warnings,
    };

    if !report.scan_complete {
        return report;
    }
    if report.processes.is_empty() {
        report.activity = SessionActivity::Idle;
        return report;
    }

    match probe() {
        Ok(sessions) => {
            let (activity, mut issues) = assess_activity(&report.processes, &sessions);
            report.activity = activity;
            report.sessions = sessions;
            report.warnings.append(&mut issues);
        }
        Err(reason) => {
            report.activity = SessionActivity::Unknown;
            report.warnings.push(reason);
        }
    }
    report
}

/// 检测运行中的 Claude Code CLI 进程并确认它们是否空闲。
///
/// 没有发现进程时直接返回 `Idle`，不启动官方查询；发现进程时才运行一次
/// `claude agents --json`。只有每个检测到的 PID 都在官方列表里且状态为 `idle`
/// （官方额外列出的会话也不得处于忙碌状态）才返回 `Idle`。
/// 任何探测失败、超时、格式异常、PID 缺失或非 idle 状态都不会放行。
#[cfg(windows)]
pub fn find_running_claude() -> GuardReport {
    let snapshot = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) };
    if snapshot.is_null() || snapshot == INVALID_HANDLE_VALUE {
        let code = unsafe { GetLastError() };
        return GuardReport {
            processes: Vec::new(),
            scan_complete: false,
            sessions: Vec::new(),
            activity: SessionActivity::Unknown,
            warnings: vec![format!(
                "无法创建进程快照（错误码 {code}），无法确认是否有运行中的 Claude 会话"
            )],
        };
    }

    let mut processes: Vec<ClaudeProcess> = Vec::new();
    let mut warnings: Vec<String> = Vec::new();
    let mut scan_complete = true;

    unsafe {
        let mut entry = PROCESSENTRY32W {
            dwSize: size_of::<PROCESSENTRY32W>() as u32,
            ..Default::default()
        };

        if Process32FirstW(snapshot, &mut entry) == 0 {
            let code = GetLastError();
            if code != ERROR_NO_MORE_FILES {
                scan_complete = false;
                warnings.push(format!(
                    "枚举进程快照失败（错误码 {code}），无法确认是否有运行中的 Claude 会话"
                ));
            }
        } else {
            loop {
                collect_entry(&entry, &mut processes, &mut warnings);

                if Process32NextW(snapshot, &mut entry) == 0 {
                    let code = GetLastError();
                    if code != ERROR_NO_MORE_FILES {
                        scan_complete = false;
                        warnings.push(format!(
                            "枚举进程快照中断（错误码 {code}），结果可能不完整，无法确认是否有运行中的 Claude 会话"
                        ));
                    }
                    break;
                }
            }
        }
    }

    unsafe {
        CloseHandle(snapshot);
    }

    finish_report_with_probe(processes, scan_complete, warnings, probe_agent_sessions)
}

/// Linux/Unix：扫描 `/proc` 根目录（测试可传入伪 `/proc` 目录）。
#[cfg(unix)]
fn scan_proc_root(proc_root: &std::path::Path) -> (Vec<ClaudeProcess>, bool, Vec<String>) {
    use std::fs;
    use std::path::Path;

    let entries = match fs::read_dir(proc_root) {
        Ok(entries) => entries,
        Err(err) => {
            return (
                Vec::new(),
                false,
                vec![format!(
                    "无法读取进程目录 {}（错误码 {}），无法确认是否有运行中的 Claude 会话",
                    proc_root.display(),
                    err.raw_os_error().unwrap_or(0)
                )],
            );
        }
    };

    let mut processes: Vec<ClaudeProcess> = Vec::new();
    let mut warnings: Vec<String> = Vec::new();
    let mut scan_complete = true;

    for entry in entries {
        let entry = match entry {
            Ok(entry) => entry,
            Err(err) => {
                scan_complete = false;
                warnings.push(format!(
                    "枚举进程目录中断（错误码 {}），结果可能不完整，无法确认是否有运行中的 Claude 会话",
                    err.raw_os_error().unwrap_or(0)
                ));
                continue;
            }
        };
        let file_name = entry.file_name();
        let Some(pid_text) = file_name.to_str() else { continue };
        if pid_text.is_empty() || !pid_text.bytes().all(|byte| byte.is_ascii_digit()) {
            continue;
        }
        let Ok(pid) = pid_text.parse::<u32>() else { continue };
        if pid == 0 {
            continue;
        }
        let pid_dir = entry.path();

        let comm = fs::read_to_string(pid_dir.join("comm"))
            .ok()
            .map(|value| value.trim().to_string())
            .filter(|value| !value.is_empty());
        let cmdline_bytes = fs::read(pid_dir.join("cmdline")).unwrap_or_default();
        let args: Vec<String> = cmdline_bytes
            .split(|byte| *byte == 0)
            .filter(|part| !part.is_empty())
            .map(|part| String::from_utf8_lossy(part).into_owned())
            .collect();
        let command_line = if args.is_empty() {
            None
        } else {
            Some(args.join(" "))
        };
        let exe_path = fs::read_link(pid_dir.join("exe"))
            .ok()
            .map(|path| path.to_string_lossy().into_owned());
        let name = comm
            .or_else(|| {
                args.first().and_then(|arg| {
                    Path::new(arg)
                        .file_name()
                        .and_then(|value| value.to_str())
                        .map(str::to_string)
                })
            })
            .unwrap_or_default();
        if name.is_empty() {
            continue;
        }

        match classify_process(&name, exe_path.as_deref(), command_line.as_deref()) {
            ProcessClass::ClaudeCli => {
                if exe_path.is_none() && name.eq_ignore_ascii_case("claude") {
                    warnings.push(format!(
                        "无法读取 PID {pid} 的 claude 可执行路径，已按保守原则计入运行中的 Claude 会话"
                    ));
                }
                processes.push(ClaudeProcess {
                    pid,
                    name,
                    path: exe_path,
                });
            }
            ProcessClass::ClaudeDesktop | ProcessClass::Unrelated => {}
        }
    }

    (processes, scan_complete, warnings)
}

/// Linux/Unix：可注入探测函数与 `/proc` 根目录的扫描入口（测试用，保持确定性）。
#[cfg(unix)]
fn find_running_claude_in<F>(
    proc_root: &std::path::Path,
    probe: F,
) -> GuardReport
where
    F: FnOnce() -> Result<Vec<AgentSession>, String>,
{
    let (processes, scan_complete, warnings) = scan_proc_root(proc_root);
    finish_report_with_probe(processes, scan_complete, warnings, probe)
}

/// Linux/Unix：扫描真实 `/proc`，再按需运行 `claude agents --json`。
#[cfg(unix)]
pub fn find_running_claude() -> GuardReport {
    find_running_claude_in(std::path::Path::new("/proc"), probe_agent_sessions)
}

/// 汇总官方状态：每个检测到的进程都必须能按 PID 匹配到 `idle`。
///
/// 官方列表额外出现的会话也参与判断：额外会话忙碌仍拒绝（可能在扫描后刚启动），
/// 额外的空闲会话不影响已确认空闲的当前会话。
fn assess_activity(
    processes: &[ClaudeProcess],
    sessions: &[AgentSession],
) -> (SessionActivity, Vec<String>) {
    let mut issues = Vec::new();
    let mut saw_busy = false;
    let mut saw_unknown = false;

    for process in processes {
        match sessions.iter().find(|session| session.pid == process.pid) {
            Some(session) if session.activity == SessionActivity::Idle => {}
            Some(session) if session.activity == SessionActivity::Busy => saw_busy = true,
            Some(_) => saw_unknown = true,
            None => {
                saw_unknown = true;
                issues.push(format!(
                    "claude agents --json 未返回 PID {} 的会话状态",
                    process.pid
                ));
            }
        }
    }
    for session in sessions {
        if session.activity == SessionActivity::Busy {
            saw_busy = true;
        } else if session.activity == SessionActivity::Unknown {
            saw_unknown = true;
        }
    }

    let activity = if saw_busy {
        SessionActivity::Busy
    } else if saw_unknown {
        SessionActivity::Unknown
    } else {
        SessionActivity::Idle
    };
    (activity, issues)
}

fn classify_agent_status(raw: &str) -> Result<SessionActivity, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err("claude agents --json 的会话 status 为空".to_string());
    }
    if trimmed.eq_ignore_ascii_case("idle") {
        Ok(SessionActivity::Idle)
    } else {
        // 除官方明确标记的 idle 外，其余状态（busy/working/waiting 等）全部保守拦截。
        Ok(SessionActivity::Busy)
    }
}

/// 解析 `claude agents --json`。任何一项结构异常都视为整份状态不可信。
fn parse_agent_sessions(json: &str) -> Result<Vec<AgentSession>, String> {
    let value: serde_json::Value = serde_json::from_str(json)
        .map_err(|_| "claude agents --json 的输出不是合法 JSON".to_string())?;
    let items = value
        .as_array()
        .ok_or_else(|| "claude agents --json 的输出不是 JSON 数组".to_string())?;
    let mut sessions = Vec::with_capacity(items.len());
    for item in items {
        let object = item
            .as_object()
            .ok_or_else(|| "claude agents --json 的会话项不是对象".to_string())?;
        let pid = object
            .get("pid")
            .and_then(|value| value.as_u64())
            .and_then(|value| u32::try_from(value).ok())
            .filter(|pid| *pid != 0)
            .ok_or_else(|| "claude agents --json 的会话缺少有效 pid".to_string())?;
        let raw_status = object
            .get("status")
            .or_else(|| object.get("state"))
            .and_then(|value| value.as_str())
            .ok_or_else(|| format!("claude agents --json 的 PID {pid} 缺少字符串 status"))?;
        let activity = classify_agent_status(raw_status)?;
        if sessions.iter().any(|session: &AgentSession| session.pid == pid) {
            return Err(format!("claude agents --json 返回了重复的 PID {pid}"));
        }
        sessions.push(AgentSession { pid, activity });
    }
    Ok(sessions)
}

/// 运行官方 CLI 的状态查询。
#[cfg(windows)]
fn probe_agent_sessions() -> Result<Vec<AgentSession>, String> {
    // 通过 PATH 中的 `claude`（cmd 可解析 .exe/.cmd 安装），
    // 不经过 shell 拼接用户输入；输出/耗时都有上限，异常时关闭子进程树并失败关闭。
    let cmd_exe = std::env::var_os("SystemRoot")
        .map(std::path::PathBuf::from)
        .map(|root| root.join("System32").join("cmd.exe"))
        .filter(|path| path.is_file())
        .unwrap_or_else(|| std::path::PathBuf::from("cmd.exe"));
    let mut command = Command::new(cmd_exe);
    command.args(["/D", "/S", "/C", "claude agents --json"]);
    let output = run_probe_command(command, AGENTS_PROBE_TIMEOUT)?;
    parse_agent_sessions(&output)
}

#[cfg(unix)]
fn probe_agent_sessions() -> Result<Vec<AgentSession>, String> {
    let mut command = Command::new("claude");
    command.args(["agents", "--json"]);
    let output = run_probe_command(command, AGENTS_PROBE_TIMEOUT)?;
    parse_agent_sessions(&output)
}

/// 执行一次带超时和输出上限的探测命令；仅在超时/等待出错时结束探测子进程树。
fn run_probe_command(mut command: Command, timeout: Duration) -> Result<String, String> {
    command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    #[cfg(windows)]
    command.creation_flags(CREATE_NO_WINDOW);
    let mut child = command
        .spawn()
        .map_err(|err| format!("无法运行 claude agents --json（{}）", err.kind()))?;
    let child_pid = child.id();
    let stdout = child
        .stdout
        .take()
        .ok_or_else(|| "无法读取 claude agents --json 的输出".to_string())?;
    let reader = thread::spawn(move || -> Result<Vec<u8>, String> {
        let mut bytes = Vec::new();
        stdout
            .take((MAX_AGENTS_OUTPUT_BYTES + 1) as u64)
            .read_to_end(&mut bytes)
            .map_err(|_| "读取 claude agents --json 输出失败".to_string())?;
        Ok(bytes)
    });
    let deadline = Instant::now() + timeout;
    loop {
        match child.try_wait() {
            Ok(Some(status)) => {
                let bytes = reader
                    .join()
                    .map_err(|_| "读取 claude agents --json 输出的线程异常结束".to_string())??;
                if bytes.len() > MAX_AGENTS_OUTPUT_BYTES {
                    return Err("claude agents --json 的输出超过安全上限".to_string());
                }
                if !status.success() {
                    return Err(format!(
                        "claude agents --json 退出失败（{}）",
                        status
                            .code()
                            .map(|code| format!("退出码 {code}"))
                            .unwrap_or_else(|| "被系统终止".to_string())
                    ));
                }
                return String::from_utf8(bytes)
                    .map_err(|_| "claude agents --json 的输出不是 UTF-8".to_string());
            }
            Ok(None) => {}
            Err(err) => {
                terminate_probe_tree(child_pid);
                let _ = child.kill();
                let _ = child.wait();
                return Err(format!(
                    "等待 claude agents --json 失败（{}）",
                    err.kind()
                ));
            }
        }
        if Instant::now() >= deadline {
            terminate_probe_tree(child_pid);
            let _ = child.kill();
            let _ = child.wait();
            return Err(format!(
                "claude agents --json 超时（{} 毫秒）",
                timeout.as_millis()
            ));
        }
        thread::sleep(Duration::from_millis(20));
    }
}

/// 终止探测命令的进程树，避免 `cmd.exe` 挂起时遗留子进程占用管道或命令行。
#[cfg(windows)]
fn terminate_probe_tree(pid: u32) {
    let system_root = std::env::var_os("SystemRoot").map(std::path::PathBuf::from);
    let taskkill = system_root
        .map(|root| root.join("System32").join("taskkill.exe"))
        .filter(|path| path.is_file())
        .unwrap_or_else(|| std::path::PathBuf::from("taskkill.exe"));
    let mut command = Command::new(taskkill);
    command
        .args(["/PID", &pid.to_string(), "/T", "/F"])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .creation_flags(CREATE_NO_WINDOW);
    let _ = command.status();
}

#[cfg(not(windows))]
fn terminate_probe_tree(_pid: u32) {}

/// 处理快照中的一条进程记录：只对可能是 Claude 的进程查询路径/命令行。
#[cfg(windows)]
fn collect_entry(entry: &PROCESSENTRY32W, out: &mut Vec<ClaudeProcess>, warnings: &mut Vec<String>) {
    let pid = entry.th32ProcessID;
    if pid == 0 {
        return;
    }
    let name = utf16_to_string(&entry.szExeFile);

    if name.eq_ignore_ascii_case("claude.exe") {
        let path_result = query_process_path(pid);
        let path = path_result.as_ref().ok().map(String::as_str);
        match classify_process(&name, path, None) {
            ProcessClass::ClaudeCli => {
                if let Err(code) = &path_result {
                    warnings.push(format!(
                        "无法读取 PID {pid} 的 claude.exe 可执行路径（错误码 {code}），已按保守原则计入运行中的 Claude 会话"
                    ));
                }
                out.push(ClaudeProcess {
                    pid,
                    name,
                    path: path_result.ok(),
                });
            }
            // Claude Desktop（路径含 AnthropicClaude）明确排除，不阻止。
            ProcessClass::ClaudeDesktop | ProcessClass::Unrelated => {}
        }
        return;
    }

    if name.eq_ignore_ascii_case("node.exe") || name.eq_ignore_ascii_case("bun.exe") {
        // 旧式 node/bun CLI 只能靠命令行确认；读不到就忽略（不据此让整个扫描失败）。
        if let Some(cmd) = query_process_command_line(pid) {
            if classify_process(&name, None, Some(&cmd)) == ProcessClass::ClaudeCli {
                let path = query_process_path(pid).ok();
                out.push(ClaudeProcess { pid, name, path });
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const NPM_CLI_PATH: &str =
        r"C:\Users\dev\AppData\Roaming\npm\node_modules\@anthropic-ai\claude-code\bin\claude.exe";
    const DESKTOP_PATH: &str = r"C:\Users\dev\AppData\Local\AnthropicClaude\claude.exe";
    #[cfg(windows)]
    const NODE_PATH: &str = r"C:\Program Files\nodejs\node.exe";

    #[cfg(windows)]
    #[test]
    fn npm_native_cli_is_claude_cli() {
        assert_eq!(
            classify_process("claude.exe", Some(NPM_CLI_PATH), None),
            ProcessClass::ClaudeCli
        );
    }

    #[cfg(windows)]
    #[test]
    fn claude_desktop_is_excluded() {
        assert_eq!(
            classify_process("claude.exe", Some(DESKTOP_PATH), None),
            ProcessClass::ClaudeDesktop
        );
        // 带版本子目录的 Desktop 安装也在 AnthropicClaude 目录下。
        assert_eq!(
            classify_process(
                "claude.exe",
                Some(r"C:\Users\dev\AppData\Local\AnthropicClaude\app-1.0.0\claude.exe"),
                None
            ),
            ProcessClass::ClaudeDesktop
        );
        // 大小写不敏感。
        assert_eq!(
            classify_process(
                "CLAUDE.EXE",
                Some(r"C:\Users\dev\appdata\local\anthropicclaude\CLAUDE.EXE"),
                None
            ),
            ProcessClass::ClaudeDesktop
        );
    }

    #[cfg(windows)]
    #[test]
    fn notepad_is_unrelated() {
        assert_eq!(
            classify_process("notepad.exe", Some(r"C:\Windows\System32\notepad.exe"), None),
            ProcessClass::Unrelated
        );
        // 名字不是 claude.exe/node.exe/bun.exe，即使命令行带关键词也不算。
        assert_eq!(
            classify_process(
                "notepad.exe",
                Some(r"C:\Windows\System32\notepad.exe"),
                Some(r"notepad C:\npm\node_modules\@anthropic-ai\claude-code\cli.js")
            ),
            ProcessClass::Unrelated
        );
    }

    #[cfg(windows)]
    #[test]
    fn claude_exe_with_unknown_path_is_counted_conservatively() {
        assert_eq!(
            classify_process("claude.exe", None, None),
            ProcessClass::ClaudeCli
        );
        // 其他非 Desktop 路径也计入（例如原生安装的 ~/.local/bin/claude.exe）。
        assert_eq!(
            classify_process("claude.exe", Some(r"C:\Users\dev\.local\bin\claude.exe"), None),
            ProcessClass::ClaudeCli
        );
    }

    #[cfg(windows)]
    #[test]
    fn node_with_claude_code_cli_command_line_is_claude_cli() {
        let cmd = r#""C:\Program Files\nodejs\node.exe" "C:\Users\dev\AppData\Roaming\npm\node_modules\@anthropic-ai\claude-code\cli.js""#;
        assert_eq!(
            classify_process("node.exe", Some(NODE_PATH), Some(cmd)),
            ProcessClass::ClaudeCli
        );
        // 正斜杠写法、大小写不敏感。
        assert_eq!(
            classify_process(
                "NODE.EXE",
                Some(NODE_PATH),
                Some("node C:/x/@ANTHROPIC-AI/claude-code/cli.js")
            ),
            ProcessClass::ClaudeCli
        );
    }

    #[cfg(windows)]
    #[test]
    fn ordinary_node_is_unrelated() {
        assert_eq!(
            classify_process("node.exe", Some(NODE_PATH), Some("node server.js --port 3000")),
            ProcessClass::Unrelated
        );
        assert_eq!(classify_process("node.exe", Some(NODE_PATH), None), ProcessClass::Unrelated);
        assert_eq!(
            classify_process("node.exe", Some(NODE_PATH), Some("node C:\\tools\\claude-code-notes.js")),
            ProcessClass::Unrelated
        );
    }

    #[cfg(windows)]
    #[test]
    fn bun_with_claude_code_cli_command_line_is_claude_cli() {
        let cmd = r#"bun.exe C:\Users\dev\AppData\Roaming\npm\node_modules\@anthropic-ai\claude-code\cli.js"#;
        assert_eq!(
            classify_process("bun.exe", Some(r"C:\Users\dev\.bun\bin\bun.exe"), Some(cmd)),
            ProcessClass::ClaudeCli
        );
        assert_eq!(
            classify_process("bun.exe", Some(r"C:\Users\dev\.bun\bin\bun.exe"), Some("bun run dev")),
            ProcessClass::Unrelated
        );
    }

    #[cfg(windows)]
    #[test]
    fn python_or_other_is_unrelated() {
        assert_eq!(
            classify_process("python.exe", Some(r"C:\Python312\python.exe"), None),
            ProcessClass::Unrelated
        );
        assert_eq!(classify_process("", None, None), ProcessClass::Unrelated);
    }

    #[test]
    fn helper_predicates() {
        assert!(is_claude_desktop_path(DESKTOP_PATH));
        assert!(!is_claude_desktop_path(NPM_CLI_PATH));
        assert!(command_line_is_claude_code("x\\@anthropic-ai\\claude-code\\cli.js"));
        assert!(!command_line_is_claude_code("node server.js"));
    }

    #[cfg(windows)]
    #[test]
    fn utf16_to_string_stops_at_nul() {
        let mut buf = [0u16; 32];
        for (i, c) in "claude.exe".encode_utf16().enumerate() {
            buf[i] = c;
        }
        assert_eq!(utf16_to_string(&buf), "claude.exe");
        assert_eq!(utf16_to_string(&[0x41, 0x42]), "AB");
    }

    #[cfg(windows)]
    #[test]
    fn query_own_command_line_and_path_work() {
        let me = std::process::id();
        let cmd = query_process_command_line(me).expect("读取自身命令行应成功");
        assert!(!cmd.is_empty());
        let path = query_process_path(me).expect("读取自身路径应成功");
        assert!(path.to_lowercase().ends_with(".exe"), "unexpected path: {path}");
    }

    #[cfg(windows)]
    #[test]
    fn find_running_claude_returns_structurally_sound_report() {
        let report: GuardReport = find_running_claude();

        // 不依赖本机恰好有/无真实 Claude 会话：只检查报告自身的不变量。
        if !report.scan_complete {
            assert!(!report.warnings.is_empty(), "扫描失败时必须带 warning");
        }
        for p in &report.processes {
            assert!(p.pid != 0);
            assert!(!p.name.is_empty());
            let lower = p.name.to_ascii_lowercase();
            assert!(
                lower == "claude.exe" || lower == "node.exe" || lower == "bun.exe",
                "unexpected name: {lower}"
            );
            if let Some(path) = &p.path {
                assert!(!path.is_empty());
            }
            // 计入的 claude.exe 绝不能是 Claude Desktop 路径。
            if lower == "claude.exe" {
                if let Some(path) = &p.path {
                    assert!(!is_claude_desktop_path(path), "Desktop 被计入: {path}");
                }
            }
        }
        let mut pids: Vec<u32> = report.processes.iter().map(|p| p.pid).collect();
        let before = pids.len();
        pids.sort_unstable();
        pids.dedup();
        assert_eq!(before, pids.len(), "同一 PID 不应重复出现");
        for w in &report.warnings {
            assert!(!w.is_empty());
        }
        match report.activity {
            SessionActivity::Idle => {
                if !report.scan_complete {
                    panic!("扫描不完整时不能判定空闲");
                }
                if !report.processes.is_empty() {
                    assert!(
                        !report.sessions.is_empty(),
                        "存在运行中进程时必须有官方状态佐证"
                    );
                    for process in &report.processes {
                        let session = report
                            .sessions
                            .iter()
                            .find(|session| session.pid == process.pid)
                            .unwrap_or_else(|| panic!("缺少 PID {} 的官方状态", process.pid));
                        assert_eq!(session.activity, SessionActivity::Idle);
                    }
                    assert!(
                        report
                            .sessions
                            .iter()
                            .all(|session| session.activity == SessionActivity::Idle),
                        "存在非空闲官方会话时不能判定空闲"
                    );
                }
            }
            SessionActivity::Busy => {
                assert!(
                    report
                        .sessions
                        .iter()
                        .any(|session| session.activity == SessionActivity::Busy),
                    "忙碌结论必须有官方 busy 会话佐证"
                );
            }
            SessionActivity::Unknown => {
                assert!(!report.warnings.is_empty(), "无法确认时必须给出原因");
            }
        }

        println!(
            "find_running_claude: scan_complete={} processes={:?} sessions={:?} activity={:?} warnings={:?}",
            report.scan_complete, report.processes, report.sessions, report.activity, report.warnings
        );
    }

    fn session(pid: u32, activity: SessionActivity) -> AgentSession {
        AgentSession { pid, activity }
    }

    #[test]
    fn parse_agent_sessions_reads_status_and_state_and_blocks_non_idle() {
        let json = r#"[
            {"pid": 11, "status": "idle", "kind": "interactive"},
            {"pid": 12, "status": "busy", "name": "working"},
            {"pid": 13, "state": "IDLE"},
            {"pid": 14, "status": "waiting"},
            {"pid": 15, "state": "working"}
        ]"#;
        let sessions = parse_agent_sessions(json).unwrap();
        assert_eq!(
            sessions,
            vec![
                session(11, SessionActivity::Idle),
                session(12, SessionActivity::Busy),
                session(13, SessionActivity::Idle),
                session(14, SessionActivity::Busy),
                session(15, SessionActivity::Busy),
            ],
            "只有明确 idle 的会话才可放行，其余状态均保守视为忙碌"
        );
        assert!(parse_agent_sessions("[]").unwrap().is_empty());
    }

    #[test]
    fn parse_agent_sessions_rejects_malformed_or_ambiguous_output() {
        let cases = [
            ("", "不是合法 JSON"),
            ("{}", "不是 JSON 数组"),
            ("[1]", "不是对象"),
            (r#"[{"status":"idle"}]"#, "缺少有效 pid"),
            (r#"[{"pid":0,"status":"idle"}]"#, "缺少有效 pid"),
            (r#"[{"pid":-1,"status":"idle"}]"#, "缺少有效 pid"),
            (r#"[{"pid":1.5,"status":"idle"}]"#, "缺少有效 pid"),
            (r#"[{"pid":4294967296,"status":"idle"}]"#, "缺少有效 pid"),
            (r#"[{"pid":1}]"#, "缺少字符串 status"),
            (r#"[{"pid":1,"status":1}]"#, "缺少字符串 status"),
            (r#"[{"pid":1,"status":"  "}]"#, "status 为空"),
            (r#"[{"pid":1,"status":"idle"},{"pid":1,"status":"busy"}]"#, "重复的 PID 1"),
            (r#"[{"pid":1,"status":"idle"},{"pid":2}]"#, "缺少字符串 status"),
        ];
        for (json, needle) in cases {
            let err = parse_agent_sessions(json).unwrap_err();
            assert!(err.contains(needle), "json={json:?} err={err}");
        }
    }

    #[test]
    fn assess_activity_requires_every_detected_pid_to_be_confirmed_idle() {
        let process = |pid| ClaudeProcess {
            pid,
            name: "claude.exe".to_string(),
            path: None,
        };

        let (activity, issues) = assess_activity(
            &[process(11), process(12)],
            &[
                session(11, SessionActivity::Idle),
                session(12, SessionActivity::Idle),
            ],
        );
        assert_eq!((activity, issues.len()), (SessionActivity::Idle, 0));

        let (activity, _) = assess_activity(
            &[process(11), process(12)],
            &[
                session(11, SessionActivity::Idle),
                session(12, SessionActivity::Busy),
            ],
        );
        assert_eq!(activity, SessionActivity::Busy);

        let (activity, issues) = assess_activity(
            &[process(11), process(12)],
            &[session(11, SessionActivity::Idle)],
        );
        assert_eq!(activity, SessionActivity::Unknown);
        assert!(issues.iter().any(|issue| issue.contains("PID 12")));

        let (activity, _) = assess_activity(
            &[process(11)],
            &[
                session(11, SessionActivity::Idle),
                session(12, SessionActivity::Busy),
            ],
        );
        assert_eq!(
            activity,
            SessionActivity::Busy,
            "官方列表额外出现的忙碌会话也必须阻止"
        );

        let (activity, _) = assess_activity(
            &[process(11)],
            &[
                session(11, SessionActivity::Idle),
                session(12, SessionActivity::Idle),
            ],
        );
        assert_eq!(activity, SessionActivity::Idle);

        let (activity, issues) = assess_activity(&[process(11)], &[]);
        assert_eq!(activity, SessionActivity::Unknown);
        assert_eq!(issues.len(), 1);
    }

    #[cfg(windows)]
    #[test]
    fn probe_command_times_out_instead_of_blocking_forever() {
        let exe = std::env::var_os("SystemRoot")
            .map(std::path::PathBuf::from)
            .map(|root| root.join("System32").join("PING.EXE"))
            .filter(|path| path.is_file())
            .unwrap_or_else(|| std::path::PathBuf::from("ping.exe"));
        let mut command = Command::new(exe);
        command.args(["-n", "10", "127.0.0.1"]);
        let began = Instant::now();
        let err = run_probe_command(command, Duration::from_millis(150)).unwrap_err();
        assert!(err.contains("超时"), "err={err}");
        assert!(
            began.elapsed() < Duration::from_secs(4),
            "超时探测未及时返回：{:?}",
            began.elapsed()
        );
    }

    #[cfg(unix)]
    fn write_fake_proc(
        root: &std::path::Path,
        pid: u32,
        comm: &str,
        exe: Option<&str>,
        cmdline: &[&str],
    ) {
        let dir = root.join(pid.to_string());
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("comm"), format!("{comm}\n")).unwrap();
        let mut raw = Vec::new();
        for arg in cmdline {
            raw.extend_from_slice(arg.as_bytes());
            raw.push(0);
        }
        std::fs::write(dir.join("cmdline"), raw).unwrap();
        if let Some(exe) = exe {
            let link = dir.join("exe");
            let _ = std::fs::remove_file(&link);
            std::os::unix::fs::symlink(exe, &link).unwrap();
        }
    }

    #[cfg(unix)]
    #[test]
    fn unix_classify_recognizes_claude_and_node_cli_and_excludes_desktop() {
        assert_eq!(
            classify_process("claude", Some("/home/u/.local/bin/claude"), None),
            ProcessClass::ClaudeCli
        );
        // PATH 读取不到时路径未知，按保守原则计入。
        assert_eq!(classify_process("claude", None, None), ProcessClass::ClaudeCli);
        assert_eq!(
            classify_process("claude", Some("/usr/lib/AnthropicClaude/claude"), None),
            ProcessClass::ClaudeDesktop
        );
        assert_eq!(
            classify_process("claude", Some("/usr/lib/claude-desktop/claude"), None),
            ProcessClass::ClaudeDesktop
        );
        assert_eq!(
            classify_process(
                "node",
                Some("/usr/bin/node"),
                Some("node /usr/lib/node_modules/@anthropic-ai/claude-code/cli.js")
            ),
            ProcessClass::ClaudeCli
        );
        assert_eq!(
            classify_process("node", Some("/usr/bin/node"), Some("node server.js")),
            ProcessClass::Unrelated
        );
        assert_eq!(
            classify_process("bun", Some("/usr/bin/bun"), Some("bun x @anthropic-ai/claude-code")),
            ProcessClass::ClaudeCli
        );
        assert_eq!(
            classify_process("bash", Some("/usr/bin/bash"), Some("bash -c @anthropic-ai/claude-code")),
            ProcessClass::Unrelated
        );
    }

    #[cfg(unix)]
    #[test]
    fn unix_proc_scan_is_deterministic_with_fake_proc_root() {
        let dir = std::env::temp_dir().join(format!(
            "claude-switch-guard-proc-{}-{:?}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();

        write_fake_proc(&dir, 100, "claude", Some("/home/u/.local/bin/claude"), &["claude"]);
        write_fake_proc(
            &dir,
            101,
            "claude",
            Some("/usr/lib/AnthropicClaude/claude"),
            &["/usr/lib/AnthropicClaude/claude"],
        );
        write_fake_proc(
            &dir,
            102,
            "node",
            Some("/usr/bin/node"),
            &["node", "/usr/lib/node_modules/@anthropic-ai/claude-code/cli.js"],
        );
        write_fake_proc(&dir, 103, "bash", Some("/usr/bin/bash"), &["bash"]);
        write_fake_proc(&dir, 104, "bun", Some("/usr/bin/bun"), &["bun", "run", "dev"]);
        std::fs::write(dir.join("self"), "not a pid").unwrap();

        let (mut processes, complete, warnings) = scan_proc_root(&dir);
        assert!(complete, "fake /proc scan must be complete");
        processes.sort_by_key(|p| p.pid);
        let pids: Vec<u32> = processes.iter().map(|p| p.pid).collect();
        assert_eq!(pids, vec![100, 102], "只计入 claude CLI 与 node claude-code CLI，排除 Desktop/无关进程");
        assert!(processes[0].path.as_deref().unwrap().ends_with("/claude"));
        assert!(warnings.is_empty(), "warnings={warnings:?}");

        // 注入探测：每个检测到的 PID 都必须确认 idle 才放行。
        let root_for = |probe: &dyn Fn() -> Result<Vec<AgentSession>, String>| {
            find_running_claude_in(&dir, || probe())
        };
        let idle = root_for(&|| {
            Ok(vec![
                session(100, SessionActivity::Idle),
                session(102, SessionActivity::Idle),
            ])
        });
        assert_eq!(idle.activity, SessionActivity::Idle);
        assert_eq!(idle.sessions.len(), 2);

        let missing = root_for(&|| Ok(vec![session(100, SessionActivity::Idle)]));
        assert_eq!(missing.activity, SessionActivity::Unknown);
        assert!(missing.warnings.iter().any(|w| w.contains("PID 102")));

        let busy = root_for(&|| {
            Ok(vec![
                session(100, SessionActivity::Idle),
                session(102, SessionActivity::Busy),
            ])
        });
        assert_eq!(busy.activity, SessionActivity::Busy);

        let refused = root_for(&|| Err("无法运行 claude agents --json（NotFound）".to_string()));
        assert_eq!(refused.activity, SessionActivity::Unknown);
        assert!(refused.warnings.iter().any(|w| w.contains("claude agents")));

        // 空 /proc 或只有无关进程时不探测，直接空闲。
        let empty_root = dir.join("empty");
        std::fs::create_dir_all(&empty_root).unwrap();
        let idle_empty = find_running_claude_in(&empty_root, || {
            panic!("no claude process: probe must not be invoked")
        });
        assert_eq!(idle_empty.activity, SessionActivity::Idle);

        let missing_root = find_running_claude_in(&dir.join("does-not-exist"), || {
            panic!("incomplete scan must not probe")
        });
        assert!(!missing_root.scan_complete);
        assert_eq!(missing_root.activity, SessionActivity::Unknown);
        assert!(!missing_root.warnings.is_empty());

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(unix)]
    #[test]
    fn find_running_claude_returns_structurally_sound_report() {
        let report = find_running_claude();
        if !report.scan_complete {
            assert!(!report.warnings.is_empty());
        }
        for p in &report.processes {
            assert!(p.pid != 0);
            let lower = p.name.to_ascii_lowercase();
            assert!(
                lower == "claude" || lower == "node" || lower == "nodejs" || lower == "bun",
                "unexpected name: {lower}"
            );
            if let Some(path) = &p.path {
                let lower_path = path.to_ascii_lowercase();
                if lower == "claude" {
                    assert!(
                        !lower_path.contains("anthropicclaude")
                            && !lower_path.contains("claude-desktop"),
                        "Desktop 被计入: {path}"
                    );
                }
            }
        }
        let mut pids: Vec<u32> = report.processes.iter().map(|p| p.pid).collect();
        let before = pids.len();
        pids.sort_unstable();
        pids.dedup();
        assert_eq!(before, pids.len());
        match report.activity {
            SessionActivity::Idle => {
                assert!(report.scan_complete);
                for process in &report.processes {
                    let session = report
                        .sessions
                        .iter()
                        .find(|session| session.pid == process.pid)
                        .unwrap_or_else(|| panic!("缺少 PID {} 的官方状态", process.pid));
                    assert_eq!(session.activity, SessionActivity::Idle);
                }
            }
            SessionActivity::Busy => {
                assert!(report
                    .sessions
                    .iter()
                    .any(|s| s.activity == SessionActivity::Busy));
            }
            SessionActivity::Unknown => assert!(!report.warnings.is_empty()),
        }
    }

    #[cfg(unix)]
    #[test]
    fn probe_command_times_out_instead_of_blocking_forever() {
        let mut command = Command::new("sleep");
        command.args(["10"]);
        let began = Instant::now();
        let err = run_probe_command(command, Duration::from_millis(150)).unwrap_err();
        assert!(err.contains("超时"), "err={err}");
        assert!(
            began.elapsed() < Duration::from_secs(4),
            "超时探测未及时返回：{:?}",
            began.elapsed()
        );
    }
}
