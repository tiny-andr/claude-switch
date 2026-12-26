//! 开机自启动（仅 Windows 图形界面）。
//!
//! 采用每个用户一份的注册表 `Run` 启动项，不需要管理员权限，也没有后台服务：
//!
//! - 启动项：`HKCU\Software\Microsoft\Windows\CurrentVersion\Run`，值名 [`VALUE_NAME`]，
//!   类型 `REG_SZ`，数据是带双引号的当前 exe 绝对路径，后接登录启动标记 [`LAUNCH_FLAG`]。
//!   该参数只用于区分「Windows 按启动项拉起」与「用户手动运行 exe」：只有前者才允许
//!   按偏好直接隐藏到托盘，双击 exe 永远不会带这个参数。注册表字符串原生为 UTF-16，
//!   所以路径里的空格、中文等非 ASCII 字符都能原样保存。
//! - 任务管理器「启动」页和「设置 → 应用 → 启动」还会参考
//!   `HKCU\Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run` 下同名值
//!   （`REG_BINARY`）：不存在＝启用；首字节为偶数（常见 `0x02`/`0x06`）＝启用；
//!   为奇数（常见 `0x03`/`0x07`）＝用户已在系统界面里停用。该格式没有公开文档，
//!   这里只把它当作「是否被系统界面停用」的只读判据，并在开启/关闭时删除本程序自己的同名值。
//!
//! 开关状态永远以注册表读回的结果为准，不在 `prefs.json` 里另存一份，避免两处状态漂移：
//!
//! - 开启：写入 `Run` 值，再清掉同名 `StartupApproved` 记录（让系统界面重新显示为已启用）；
//! - 关闭：先删除 `Run` 值，再删除同名 `StartupApproved` 记录，两项都不残留，重复关闭也成功；
//! - 校准：[`sync_current_exe`] 在每次图形界面启动时调用。只要 `Run` 里已有本程序的值，
//!   就把命令改写为当前正在运行的 exe 路径，因此程序被移动目录或新版解压到新位置后，
//!   运行一次新版即可修复失效的旧路径；若用户曾在任务管理器里停用它，只修路径、不改停用状态。

use std::ffi::{c_void, OsStr};
use std::fmt;
use std::path::Path;
use std::ptr;

use windows_sys::Win32::Foundation::{
    ERROR_FILE_NOT_FOUND, ERROR_MORE_DATA, ERROR_PATH_NOT_FOUND, ERROR_SUCCESS, WIN32_ERROR,
};
use windows_sys::Win32::System::Registry::{
    HKEY_CURRENT_USER, REG_ROUTINE_FLAGS, REG_SZ, RRF_NOEXPAND, RRF_RT_REG_BINARY,
    RRF_RT_REG_SZ, RegDeleteKeyValueW, RegGetValueW, RegSetKeyValueW,
};

/// 当前用户 `Run` 启动项的位置。
pub const RUN_SUBKEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
/// 任务管理器 / 设置页记录启动项启用或停用状态的位置。
pub const APPROVED_SUBKEY: &str =
    r"Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run";
/// 启动项值名，同时也是系统「启动」列表里显示的名称。
pub const VALUE_NAME: &str = "ClaudeSwitch";
/// Microsoft 文档给出的 `Run` 命令长度上限（字符）。
pub const MAX_RUN_COMMAND_CHARS: usize = 260;
/// Appended to the `Run` command only. Windows passes it to the process it starts at sign-in;
/// a double-click or any other manual launch has no arguments and never matches it.
pub const LAUNCH_FLAG: &str = "--autostart";

/// Whether a process argument list contains the sign-in launch marker. Pure and testable;
/// callers pass `std::env::args_os().skip(1)` so the executable name is never inspected.
pub fn args_request_autostart<I, S>(args: I) -> bool
where
    I: IntoIterator<Item = S>,
    S: AsRef<OsStr>,
{
    let flag = OsStr::new(LAUNCH_FLAG);
    args.into_iter().any(|arg| arg.as_ref() == flag)
}

/// 自启动操作失败的原因。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum StartupError {
    /// 路径无法安全写入启动项（为空、非绝对路径、含引号或 NUL、不是有效 Unicode）。
    InvalidPath(&'static str),
    /// 带引号的完整命令行超过 `Run` 项上限。
    CommandTooLong { chars: usize, max: usize },
    /// 取当前进程的可执行文件路径失败。
    CurrentExe(String),
    /// Win32 注册表 API 返回非成功错误码。
    Registry { action: &'static str, code: u32 },
    /// 写入或删除后读回的状态与预期不符。
    VerifyFailed(&'static str),
}

impl fmt::Display for StartupError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidPath(why) => write!(f, "invalid executable path: {why}"),
            Self::CommandTooLong { chars, max } => {
                write!(f, "startup command is {chars} characters; the Run key allows at most {max}")
            }
            Self::CurrentExe(e) => write!(f, "cannot locate current executable: {e}"),
            Self::Registry { action, code } => {
                let message = std::io::Error::from_raw_os_error(*code as i32);
                write!(f, "{action} failed: {message} (Windows error {code})")
            }
            Self::VerifyFailed(what) => write!(f, "startup state did not match after {what}"),
        }
    }
}

impl std::error::Error for StartupError {}

/// 一次启动路径校准的结果。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SyncOutcome {
    /// 未开启自启动（`Run` 里没有本程序的值），未做任何写入。
    NotRegistered,
    /// 已开启且路径就是当前 exe。
    Unchanged,
    /// 已开启但路径指向旧位置，已改写为当前 exe。
    Updated,
    /// `Run` 里没有本程序的值，只剩孤立的停用记录，已清理。
    RemovedOrphanApproval,
}

/// 注册表里读回的当前状态。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StartupStatus {
    /// `Run` 下是否存在本程序的值（即使被系统界面停用，该值也可能保留）。
    pub registered: bool,
    /// 系统登录时是否真的会启动：已注册，且没有被 `StartupApproved` 停用。
    pub enabled: bool,
    /// 系统界面（任务管理器 / 设置）记录为已停用。
    pub disabled_by_user: bool,
    /// `StartupApproved` 下是否存在同名记录（启用时通常不存在，停用时存在）。
    pub approval_present: bool,
    /// `Run` 中保存的原始命令行。
    pub command: Option<String>,
}

/// 一条启动项在注册表中的坐标（子键与值名）。生产代码用 [`app_entry`]，测试用隔离的临时子键。
#[derive(Clone, Debug)]
struct StartupEntry {
    run_subkey: String,
    approved_subkey: String,
    value_name: String,
}

impl StartupEntry {
    fn read_run(&self) -> Result<Option<String>, StartupError> {
        let raw = read_value(
            &self.run_subkey,
            &self.value_name,
            RRF_RT_REG_SZ | RRF_NOEXPAND,
            "read startup entry",
        )?;
        Ok(raw.map(|bytes| decode_reg_sz(&bytes)))
    }

    fn read_approval(&self) -> Result<Option<Vec<u8>>, StartupError> {
        read_value(
            &self.approved_subkey,
            &self.value_name,
            RRF_RT_REG_BINARY,
            "read startup approval state",
        )
    }

    fn write_run(&self, command: &str) -> Result<(), StartupError> {
        let data = wide_string(command);
        let subkey = wide_string(&self.run_subkey);
        let name = wide_string(&self.value_name);
        // 数据含结尾 NUL，REG_SZ 按字节计数。
        let bytes = (data.len() * std::mem::size_of::<u16>()) as u32;
        let code = unsafe {
            RegSetKeyValueW(
                HKEY_CURRENT_USER,
                subkey.as_ptr(),
                name.as_ptr(),
                REG_SZ,
                data.as_ptr() as *const c_void,
                bytes,
            )
        };
        check(code, "write startup entry")
    }

    fn delete_run(&self) -> Result<(), StartupError> {
        delete_value(&self.run_subkey, &self.value_name, "remove startup entry")
    }

    fn delete_approval(&self) -> Result<(), StartupError> {
        delete_value(
            &self.approved_subkey,
            &self.value_name,
            "remove startup approval state",
        )
    }

    fn status(&self) -> Result<StartupStatus, StartupError> {
        let command = self.read_run()?;
        let approval = self.read_approval()?;
        let disabled_by_user = approval.as_deref().is_some_and(approval_is_disabled);
        Ok(StartupStatus {
            registered: command.is_some(),
            enabled: command.is_some() && !disabled_by_user,
            disabled_by_user,
            approval_present: approval.is_some(),
            command,
        })
    }

    /// 开启（或刷新路径）：先写 `Run`，成功后清掉系统界面的停用记录。
    /// 第二步失败时回滚到写入前的 `Run` 值，避免留下「写着却仍被停用」的半成品。
    fn enable_command(&self, command: &str) -> Result<(), StartupError> {
        validate_command(command)?;
        let previous = self.read_run()?;
        self.write_run(command)?;
        if let Err(err) = self.delete_approval() {
            let _ = match previous {
                Some(prev) => self.write_run(&prev),
                None => self.delete_run(),
            };
            return Err(err);
        }
        Ok(())
    }

    /// 彻底关闭：先删 `Run`（决定它不再运行），再删同名 `StartupApproved` 记录。
    /// 两项本来就不存在都视为成功，所以可以反复调用。
    fn disable(&self) -> Result<(), StartupError> {
        self.delete_run()?;
        self.delete_approval()
    }

    /// 启动时校准路径；只改 `Run` 的命令，不触碰 `StartupApproved` 的停用状态。
    fn sync_command(&self, command: &str) -> Result<SyncOutcome, StartupError> {
        validate_command(command)?;
        match self.read_run()? {
            None => {
                // 没有 Run 值却残留同名停用记录：对启动没有任何作用，属于本程序的残留，直接清掉。
                if self.read_approval()?.is_some() {
                    self.delete_approval()?;
                    Ok(SyncOutcome::RemovedOrphanApproval)
                } else {
                    Ok(SyncOutcome::NotRegistered)
                }
            }
            Some(existing) if existing == command => Ok(SyncOutcome::Unchanged),
            Some(_) => {
                self.write_run(command)?;
                Ok(SyncOutcome::Updated)
            }
        }
    }
}

fn app_entry() -> StartupEntry {
    StartupEntry {
        run_subkey: RUN_SUBKEY.to_string(),
        approved_subkey: APPROVED_SUBKEY.to_string(),
        value_name: VALUE_NAME.to_string(),
    }
}

/// 把可执行文件路径转换成写入 `Run` 的命令行：始终用双引号包住完整路径，
/// 这样含空格、`&`、括号或非 ASCII 字符的路径都会被当作同一个可执行文件。
/// `\\?\` 前缀会还原为普通 Win32 路径（前缀对 `Run` 没有意义，且在系统界面里不便阅读）。
pub fn command_for_path(path: &Path) -> Result<String, StartupError> {
    if !path.is_absolute() {
        return Err(StartupError::InvalidPath("path must be absolute"));
    }
    let Some(text) = path.to_str() else {
        return Err(StartupError::InvalidPath("path is not valid Unicode"));
    };
    let normalized = if let Some(rest) = text.strip_prefix(r"\\?\UNC\") {
        format!(r"\\{rest}")
    } else if let Some(rest) = text.strip_prefix(r"\\?\") {
        if rest.as_bytes().get(1) == Some(&b':') {
            rest.to_string()
        } else {
            text.to_string()
        }
    } else {
        text.to_string()
    };
    if normalized.contains('"') {
        return Err(StartupError::InvalidPath("path contains a double quote"));
    }
    if normalized.contains('\0') {
        return Err(StartupError::InvalidPath("path contains a NUL character"));
    }
    let command = format!("\"{normalized}\"");
    validate_command(&command)?;
    Ok(command)
}

/// 带登录启动标记的完整 `Run` 命令：`"<绝对路径>" --autostart`。总长度同样受
/// [`MAX_RUN_COMMAND_CHARS`] 限制，因此留给路径本身的额度比不带参数时少 12 个 UTF-16 单元。
pub fn launch_command_for_path(path: &Path) -> Result<String, StartupError> {
    let command = format!("{} {LAUNCH_FLAG}", command_for_path(path)?);
    validate_command(&command)?;
    Ok(command)
}

/// 当前进程的 exe 路径对应的 `Run` 命令（带引号、末尾带 [`LAUNCH_FLAG`]、已校验长度）。
pub fn current_exe_command() -> Result<String, StartupError> {
    let exe = std::env::current_exe().map_err(|e| StartupError::CurrentExe(e.to_string()))?;
    launch_command_for_path(&exe)
}

/// 读取当前真实的自启动状态（不写注册表）。
pub fn status() -> Result<StartupStatus, StartupError> {
    app_entry().status()
}

/// 为当前用户开启自启动，指向当前正在运行的这个 exe；重复调用幂等。
pub fn enable_current() -> Result<(), StartupError> {
    let command = current_exe_command()?;
    let entry = app_entry();
    entry.enable_command(&command)?;
    let after = entry.status()?;
    if after.enabled && after.command.as_deref() == Some(command.as_str()) {
        Ok(())
    } else {
        Err(StartupError::VerifyFailed("enabling autostart"))
    }
}

/// 关闭自启动并删除本程序的 `Run` 值与同名 `StartupApproved` 记录；重复调用幂等。
pub fn disable() -> Result<(), StartupError> {
    let entry = app_entry();
    entry.disable()?;
    let after = entry.status()?;
    if !after.registered && !after.approval_present {
        Ok(())
    } else {
        Err(StartupError::VerifyFailed("disabling autostart"))
    }
}

/// 图形界面启动时调用：若自启动已登记但命令不是当前 exe 的带标记命令（位置变化，或升级前
/// 写入的不带 `--autostart` 的旧格式），则改写为当前路径加标记。未开启自启动时不会偷偷创建启动项。
pub fn sync_current_exe() -> Result<SyncOutcome, StartupError> {
    let command = current_exe_command()?;
    app_entry().sync_command(&command)
}

/// `StartupApproved` 的前 12 字节里只有首字节表示状态：偶数（`0x02`/`0x06`）为启用，
/// 奇数（`0x03`/`0x07`）为停用，后面是停用时间。空值或无法识别的值按默认启用处理。
fn approval_is_disabled(approval: &[u8]) -> bool {
    approval.first().is_some_and(|byte| byte & 1 == 1)
}

fn validate_command(command: &str) -> Result<(), StartupError> {
    if command.is_empty() {
        return Err(StartupError::InvalidPath("command is empty"));
    }
    if command.contains('\0') {
        return Err(StartupError::InvalidPath("command contains a NUL character"));
    }
    let chars = command.encode_utf16().count();
    if chars > MAX_RUN_COMMAND_CHARS {
        return Err(StartupError::CommandTooLong {
            chars,
            max: MAX_RUN_COMMAND_CHARS,
        });
    }
    Ok(())
}

fn wide_string(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn check(code: WIN32_ERROR, action: &'static str) -> Result<(), StartupError> {
    if code == ERROR_SUCCESS {
        Ok(())
    } else {
        Err(StartupError::Registry { action, code })
    }
}

/// 读取一个注册表值；值或所在子键不存在都返回 `Ok(None)`。
fn read_value(
    subkey: &str,
    value_name: &str,
    flags: REG_ROUTINE_FLAGS,
    action: &'static str,
) -> Result<Option<Vec<u8>>, StartupError> {
    let subkey = wide_string(subkey);
    let name = wide_string(value_name);
    let mut size: u32 = 0;
    // 先传空缓冲区问所需字节数（含字符串结尾 NUL）。RRF 类型过滤保证拿到的是期望的类型。
    let code = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            subkey.as_ptr(),
            name.as_ptr(),
            flags,
            ptr::null_mut(),
            ptr::null_mut(),
            &mut size,
        )
    };
    if code == ERROR_FILE_NOT_FOUND || code == ERROR_PATH_NOT_FOUND {
        return Ok(None);
    }
    if code != ERROR_SUCCESS && code != ERROR_MORE_DATA {
        return Err(StartupError::Registry { action, code });
    }
    let mut buffer = vec![0u8; size as usize];
    if size == 0 {
        return Ok(Some(buffer));
    }
    let mut written = size;
    let code = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            subkey.as_ptr(),
            name.as_ptr(),
            flags,
            ptr::null_mut(),
            buffer.as_mut_ptr() as *mut c_void,
            &mut written,
        )
    };
    if code == ERROR_FILE_NOT_FOUND || code == ERROR_PATH_NOT_FOUND {
        return Ok(None);
    }
    check(code, action)?;
    buffer.truncate((written as usize).min(buffer.len()));
    Ok(Some(buffer))
}

fn delete_value(subkey: &str, value_name: &str, action: &'static str) -> Result<(), StartupError> {
    let subkey = wide_string(subkey);
    let name = wide_string(value_name);
    let code = unsafe { RegDeleteKeyValueW(HKEY_CURRENT_USER, subkey.as_ptr(), name.as_ptr()) };
    // 值或子键本来就不在：清理目的已经达到。
    if code == ERROR_SUCCESS || code == ERROR_FILE_NOT_FOUND || code == ERROR_PATH_NOT_FOUND {
        Ok(())
    } else {
        Err(StartupError::Registry { action, code })
    }
}

/// `REG_SZ` 字节 → UTF-16 → 字符串，在第一个 NUL 处截断。
fn decode_reg_sz(bytes: &[u8]) -> String {
    let units: Vec<u16> = bytes
        .chunks_exact(2)
        .map(|pair| u16::from_le_bytes([pair[0], pair[1]]))
        .collect();
    let end = units.iter().position(|&u| u == 0).unwrap_or(units.len());
    String::from_utf16_lossy(&units[..end])
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};
    use windows_sys::Win32::System::Registry::REG_BINARY;

    static NEXT_KEY: AtomicU64 = AtomicU64::new(0);

    /// 隔离的测试注册表子树：位于 `HKCU\Software\ClaudeSwitchAutostartTest-<pid>-<seq>`，
    /// 不读写真实 `Run` 项；离开作用域时整棵删除。
    struct TestKey {
        root: String,
    }

    impl TestKey {
        fn new() -> Self {
            let seq = NEXT_KEY.fetch_add(1, Ordering::Relaxed);
            let nanos = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0);
            Self {
                root: format!(
                    r"Software\ClaudeSwitchAutostartTest-{}-{nanos}-{seq}",
                    std::process::id()
                ),
            }
        }

        fn entry(&self) -> StartupEntry {
            StartupEntry {
                run_subkey: format!(r"{}\Run", self.root),
                approved_subkey: format!(r"{}\StartupApproved", self.root),
                value_name: VALUE_NAME.to_string(),
            }
        }
    }

    impl Drop for TestKey {
        fn drop(&mut self) {
            let root = wide_string(&self.root);
            unsafe {
                windows_sys::Win32::System::Registry::RegDeleteTreeW(HKEY_CURRENT_USER, root.as_ptr());
            }
        }
    }

    fn write_approval_raw(entry: &StartupEntry, bytes: &[u8]) {
        let subkey = wide_string(&entry.approved_subkey);
        let name = wide_string(&entry.value_name);
        let code = unsafe {
            RegSetKeyValueW(
                HKEY_CURRENT_USER,
                subkey.as_ptr(),
                name.as_ptr(),
                REG_BINARY,
                bytes.as_ptr() as *const c_void,
                bytes.len() as u32,
            )
        };
        assert_eq!(code, ERROR_SUCCESS, "seed StartupApproved test value");
    }

    const DISABLED_AT: [u8; 12] = [
        0x03, 0x00, 0x00, 0x00, 0x80, 0xC8, 0xAF, 0x72, 0x6A, 0x55, 0xDD, 0x01,
    ];
    const ENABLED_AT: [u8; 12] = [0x02, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0];

    #[test]
    fn command_quotes_spaces_and_keeps_non_ascii_verbatim() {
        let spaced = Path::new(r"C:\Program Files\Claude Switch Pro\ClaudeSwitch.exe");
        assert_eq!(
            command_for_path(spaced).unwrap(),
            r#""C:\Program Files\Claude Switch Pro\ClaudeSwitch.exe""#
        );
        let unicode = Path::new(r"C:\用户 目录\软件 更新\百度输入法 & 工具 🚀\ClaudeSwitch.exe");
        assert_eq!(
            command_for_path(unicode).unwrap(),
            "\"C:\\用户 目录\\软件 更新\\百度输入法 & 工具 🚀\\ClaudeSwitch.exe\""
        );
        // 没有空格的路径也统一加引号，保持一种格式。
        assert_eq!(
            command_for_path(Path::new(r"C:\Tools\ClaudeSwitch.exe")).unwrap(),
            r#""C:\Tools\ClaudeSwitch.exe""#
        );
        // 来自 canonicalize 一类调用的 \\?\ 前缀被还原成普通路径。
        assert_eq!(
            command_for_path(Path::new(r"\\?\C:\Program Files\中文 目录\ClaudeSwitch.exe")).unwrap(),
            r#""C:\Program Files\中文 目录\ClaudeSwitch.exe""#
        );
        assert_eq!(
            command_for_path(Path::new(r"\\?\UNC\server\share\中文 目录\ClaudeSwitch.exe")).unwrap(),
            r#""\\server\share\中文 目录\ClaudeSwitch.exe""#
        );
        // 相对路径与含引号的路径拒绝写入。
        assert_eq!(
            command_for_path(Path::new(r"ClaudeSwitch.exe")),
            Err(StartupError::InvalidPath("path must be absolute"))
        );
        assert_eq!(
            command_for_path(Path::new("C:\\Tools\\bad\"name\\ClaudeSwitch.exe")),
            Err(StartupError::InvalidPath("path contains a double quote"))
        );
    }

    #[test]
    fn command_length_limit_counts_utf16_units_including_quotes() {
        // "C:\" 3 + 文件名 n 个 ASCII + 扩展名 .exe 4 + 两侧引号 2 = n + 9。
        let exact_name = "a".repeat(MAX_RUN_COMMAND_CHARS - 9);
        let exact = format!(r"C:\{exact_name}.exe");
        let command = command_for_path(Path::new(&exact)).unwrap();
        assert_eq!(command.encode_utf16().count(), MAX_RUN_COMMAND_CHARS);

        let too_long_name = "a".repeat(MAX_RUN_COMMAND_CHARS - 8);
        let too_long = format!(r"C:\{too_long_name}.exe");
        assert_eq!(
            command_for_path(Path::new(&too_long)),
            Err(StartupError::CommandTooLong {
                chars: MAX_RUN_COMMAND_CHARS + 1,
                max: MAX_RUN_COMMAND_CHARS
            })
        );
        // 非 ASCII 字符按 UTF-16 码元计数：259 个汉字已超过 260 上限。
        let wide_name = "中".repeat(259);
        let wide = format!(r"C:\{wide_name}.exe");
        assert!(matches!(
            command_for_path(Path::new(&wide)),
            Err(StartupError::CommandTooLong { .. })
        ));

        // The Run command also has to carry the sign-in marker: " --autostart" is 12
        // UTF-16 units, so the maximum quoted path shrinks from 260 to 248 units.
        let flag_units = format!(" {LAUNCH_FLAG}").encode_utf16().count();
        assert_eq!(flag_units, 12);
        let launch_exact_name = "a".repeat(MAX_RUN_COMMAND_CHARS - 9 - flag_units);
        let launch_exact = format!(r"C:\{launch_exact_name}.exe");
        let launched = launch_command_for_path(Path::new(&launch_exact)).unwrap();
        assert_eq!(launched.encode_utf16().count(), MAX_RUN_COMMAND_CHARS);
        let launch_over_name = "a".repeat(MAX_RUN_COMMAND_CHARS - 8 - flag_units);
        let launch_over = format!(r"C:\{launch_over_name}.exe");
        // The bare quoted path fits, but the registered command with the marker does not.
        assert!(command_for_path(Path::new(&launch_over)).is_ok());
        assert_eq!(
            launch_command_for_path(Path::new(&launch_over)),
            Err(StartupError::CommandTooLong {
                chars: MAX_RUN_COMMAND_CHARS + 1,
                max: MAX_RUN_COMMAND_CHARS
            })
        );
    }

    #[test]
    fn launch_command_quotes_the_path_and_appends_the_marker() {
        let spaced = Path::new(r"C:\Program Files\Claude Switch Pro\ClaudeSwitch.exe");
        assert_eq!(
            launch_command_for_path(spaced).unwrap(),
            r#""C:\Program Files\Claude Switch Pro\ClaudeSwitch.exe" --autostart"#
        );
        assert_eq!(
            launch_command_for_path(Path::new(r"\\?\C:\Tools\ClaudeSwitch.exe")).unwrap(),
            r#""C:\Tools\ClaudeSwitch.exe" --autostart"#
        );
        assert!(launch_command_for_path(Path::new(r"ClaudeSwitch.exe")).is_err());
    }

    #[test]
    fn only_the_exact_sign_in_argument_requests_an_autostart_launch() {
        assert!(args_request_autostart(["ClaudeSwitch.exe", "--autostart"]));
        assert!(args_request_autostart(["--autostart"]));
        // Manual double-click passes no arguments at all.
        assert!(!args_request_autostart(["ClaudeSwitch.exe"]));
        assert!(!args_request_autostart(std::iter::empty::<&str>()));
        // Lookalikes are not the marker written into Run.
        assert!(!args_request_autostart(["ClaudeSwitch.exe", "--autostart=1"]));
        assert!(!args_request_autostart(["ClaudeSwitch.exe", "autostart"]));
        assert!(!args_request_autostart(["ClaudeSwitch.exe", "--AUTOSTART"]));
    }

    #[test]
    fn current_exe_command_is_quoted_absolute_marked_and_registrable() {
        let exe = std::env::current_exe().unwrap();
        let bare = command_for_path(&exe).unwrap();
        let expected = format!("{bare} {LAUNCH_FLAG}");
        assert!(bare.starts_with('"') && bare.ends_with('"'));
        assert_eq!(launch_command_for_path(&exe).unwrap(), expected);
        assert_eq!(current_exe_command().unwrap(), expected);
        assert!(expected.encode_utf16().count() <= MAX_RUN_COMMAND_CHARS);
    }

    #[test]
    fn approval_first_byte_marks_disabled_state() {
        assert!(!approval_is_disabled(&[]));
        assert!(!approval_is_disabled(&ENABLED_AT));
        assert!(approval_is_disabled(&DISABLED_AT));
        assert!(!approval_is_disabled(&[0x06, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]));
        assert!(approval_is_disabled(&[0x07, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]));
    }

    #[test]
    fn registry_entry_enables_repeatedly_and_removes_every_trace_on_disable() {
        let key = TestKey::new();
        let entry = key.entry();
        let initial = entry.status().unwrap();
        assert_eq!(
            initial,
            StartupStatus {
                registered: false,
                enabled: false,
                disabled_by_user: false,
                approval_present: false,
                command: None,
            }
        );

        let command = command_for_path(Path::new(
            r"C:\Program Files\My 工具 目录\Claude Switch & Co\ClaudeSwitch.exe",
        ))
        .unwrap();
        entry.enable_command(&command).unwrap();
        let on = entry.status().unwrap();
        assert!(on.enabled && on.registered && !on.disabled_by_user && !on.approval_present);
        // 直接从注册表读回的字符串与带引号、带中文的命令行逐字节一致。
        assert_eq!(on.command.as_deref(), Some(command.as_str()));
        assert_eq!(entry.read_run().unwrap().as_deref(), Some(command.as_str()));

        // 重复开启：仍是一条、内容不变。
        entry.enable_command(&command).unwrap();
        assert_eq!(entry.status().unwrap(), on);

        // 关闭：Run 与 StartupApproved 都不存在。
        entry.disable().unwrap();
        let off = entry.status().unwrap();
        assert!(!off.registered && !off.enabled && !off.approval_present && off.command.is_none());
        assert_eq!(entry.read_run().unwrap(), None);
        assert_eq!(entry.read_approval().unwrap(), None);

        // 重复关闭不报错；再次开启仍然可用（可反复切换）。
        entry.disable().unwrap();
        entry.enable_command(&command).unwrap();
        assert!(entry.status().unwrap().enabled);
        entry.disable().unwrap();
        assert!(!entry.status().unwrap().registered);
    }

    #[test]
    fn system_disable_is_reflected_and_our_toggle_overrides_or_clears_it() {
        let key = TestKey::new();
        let entry = key.entry();
        let command = command_for_path(Path::new(r"C:\Apps\Claude Switch\ClaudeSwitch.exe")).unwrap();
        entry.enable_command(&command).unwrap();

        // 模拟用户在任务管理器 / 设置里停用：Run 值保留，StartupApproved 写入停用时间戳。
        write_approval_raw(&entry, &DISABLED_AT);
        let disabled = entry.status().unwrap();
        assert!(disabled.registered, "Windows keeps the Run value while disabled");
        assert!(disabled.disabled_by_user && disabled.approval_present);
        assert!(!disabled.enabled, "toggle must show off when the system disabled it");

        // 在本程序里重新开启：清掉停用记录，系统界面回到启用。
        entry.enable_command(&command).unwrap();
        let reenabled = entry.status().unwrap();
        assert!(reenabled.enabled && !reenabled.disabled_by_user && !reenabled.approval_present);
        assert_eq!(entry.read_approval().unwrap(), None);

        // 系统停用状态下由本程序关闭：Run 和停用记录一并清除，不留半条记录。
        write_approval_raw(&entry, &DISABLED_AT);
        entry.disable().unwrap();
        let cleaned = entry.status().unwrap();
        assert!(!cleaned.registered && !cleaned.enabled && !cleaned.approval_present);
        assert_eq!(entry.read_run().unwrap(), None);
        assert_eq!(entry.read_approval().unwrap(), None);
    }

    #[test]
    fn enable_clears_enabled_marker_left_by_windows() {
        let key = TestKey::new();
        let entry = key.entry();
        let command = command_for_path(Path::new(r"C:\Apps\ClaudeSwitch.exe")).unwrap();
        // 任务管理器有时会为已启用项写入 02 标记；它不应当阻止开启，也不应残留。
        write_approval_raw(&entry, &ENABLED_AT);
        entry.enable_command(&command).unwrap();
        let status = entry.status().unwrap();
        assert!(status.enabled && !status.approval_present);
        entry.disable().unwrap();
        assert_eq!(entry.read_approval().unwrap(), None);
    }

    #[test]
    fn sync_after_move_or_update_rewrites_stale_path_only_when_registered() {
        let key = TestKey::new();
        let entry = key.entry();
        let old_cmd = command_for_path(Path::new(
            r"C:\Old Location\Claude Switch 旧版\ClaudeSwitch.exe",
        ))
        .unwrap();
        let new_cmd = command_for_path(Path::new(
            r"D:\New Folder\更新 后的 软件\Claude Switch\ClaudeSwitch.exe",
        ))
        .unwrap();

        // 未开启：校准不会自作主张创建启动项。
        assert_eq!(entry.sync_command(&new_cmd).unwrap(), SyncOutcome::NotRegistered);
        assert_eq!(entry.read_run().unwrap(), None);
        assert_eq!(entry.read_approval().unwrap(), None);

        // 旧位置开启过，之后移动到新目录并运行新版。
        entry.enable_command(&old_cmd).unwrap();
        assert_eq!(entry.status().unwrap().command.as_deref(), Some(old_cmd.as_str()));
        assert_eq!(entry.sync_command(&new_cmd).unwrap(), SyncOutcome::Updated);
        let moved = entry.status().unwrap();
        assert!(moved.enabled);
        assert_eq!(moved.command.as_deref(), Some(new_cmd.as_str()));
        assert_eq!(entry.read_run().unwrap().as_deref(), Some(new_cmd.as_str()));
        // 已在当前位置：无事发生。
        assert_eq!(entry.sync_command(&new_cmd).unwrap(), SyncOutcome::Unchanged);

        // 原位置原地升级（exe 路径不变）也保持原样可用。
        assert_eq!(entry.sync_command(&new_cmd).unwrap(), SyncOutcome::Unchanged);
        entry.disable().unwrap();
        assert!(!entry.status().unwrap().registered);
    }

    #[test]
    fn sync_upgrades_a_legacy_run_value_without_the_sign_in_marker() {
        let key = TestKey::new();
        let entry = key.entry();
        let path = Path::new(r"C:\Portable Apps\Claude Switch\ClaudeSwitch.exe");
        let legacy = command_for_path(path).unwrap();
        let upgraded = launch_command_for_path(path).unwrap();
        assert_eq!(upgraded, format!("{legacy} {LAUNCH_FLAG}"));
        entry.enable_command(&legacy).unwrap();
        assert_eq!(entry.read_run().unwrap().as_deref(), Some(legacy.as_str()));

        // The first launch of the fixed version repairs the old format in place, keeping
        // the user's enabled state; later launches see the marked value and leave it alone.
        assert_eq!(entry.sync_command(&upgraded).unwrap(), SyncOutcome::Updated);
        let after = entry.status().unwrap();
        assert!(after.enabled && after.registered && !after.approval_present);
        assert_eq!(after.command.as_deref(), Some(upgraded.as_str()));
        assert_eq!(entry.sync_command(&upgraded).unwrap(), SyncOutcome::Unchanged);
        entry.disable().unwrap();
    }

    #[test]
    fn sync_repairs_path_without_overriding_system_disable_and_cleans_orphans() {
        let key = TestKey::new();
        let entry = key.entry();
        let old_cmd = command_for_path(Path::new(r"C:\V1\ClaudeSwitch.exe")).unwrap();
        let new_cmd = command_for_path(Path::new(r"C:\V2 升级版\ClaudeSwitch.exe")).unwrap();

        entry.enable_command(&old_cmd).unwrap();
        write_approval_raw(&entry, &DISABLED_AT);
        // 被用户停用期间运行了新位置版本：路径修好，但停用决定保留。
        assert_eq!(entry.sync_command(&new_cmd).unwrap(), SyncOutcome::Updated);
        let status = entry.status().unwrap();
        assert_eq!(status.command.as_deref(), Some(new_cmd.as_str()));
        assert!(status.disabled_by_user && !status.enabled);
        assert_eq!(entry.read_approval().unwrap().as_deref(), Some(&DISABLED_AT[..]));
        entry.disable().unwrap();

        // 只有同名停用记录、没有 Run 值（例如删除到一半中断）：校准清理孤儿。
        write_approval_raw(&entry, &DISABLED_AT);
        assert_eq!(
            entry.sync_command(&new_cmd).unwrap(),
            SyncOutcome::RemovedOrphanApproval
        );
        let cleaned = entry.status().unwrap();
        assert!(!cleaned.registered && !cleaned.approval_present);
        assert_eq!(entry.read_run().unwrap(), None);
        assert_eq!(entry.read_approval().unwrap(), None);
        assert_eq!(entry.sync_command(&new_cmd).unwrap(), SyncOutcome::NotRegistered);
    }

    #[test]
    fn installer_written_run_value_is_recognized_enabled_and_preserved() {
        let key = TestKey::new();
        let entry = key.entry();
        // Simulate the installer's [Registry] entry: a raw REG_SZ command pointing at the
        // installed exe plus the sign-in marker, with no prefs.json consult involved.
        let installed = Path::new(r"C:\Users\Ada\AppData\Local\Programs\ClaudeSwitch\ClaudeSwitch.exe");
        let installer_command = launch_command_for_path(installed).unwrap();
        assert!(installer_command.ends_with(" --autostart"));
        entry.write_run(&installer_command).unwrap();
        let written = entry.status().unwrap();
        assert!(written.registered && written.enabled && !written.disabled_by_user);
        assert_eq!(written.command.as_deref(), Some(installer_command.as_str()));
        // First GUI launch calibrates the path, sees the same command, and leaves it untouched;
        // it neither deletes the installer's registration nor rewrites its enabled state.
        assert_eq!(entry.sync_command(&installer_command).unwrap(), SyncOutcome::Unchanged);
        let after_launch = entry.status().unwrap();
        assert!(after_launch.enabled);
        assert_eq!(after_launch.command.as_deref(), Some(installer_command.as_str()));
        assert_eq!(entry.read_approval().unwrap(), None);

        // If the user disabled that entry in Windows, calibration still preserves the command's
        // enabled registration *and* the OS disable marker instead of treating it as an orphan.
        write_approval_raw(&entry, &DISABLED_AT);
        assert_eq!(entry.sync_command(&installer_command).unwrap(), SyncOutcome::Unchanged);
        let disabled = entry.status().unwrap();
        assert!(disabled.registered && disabled.disabled_by_user && !disabled.enabled);
        assert_eq!(disabled.command.as_deref(), Some(installer_command.as_str()));
        assert_eq!(entry.read_approval().unwrap().as_deref(), Some(&DISABLED_AT[..]));
    }

    #[test]
    fn overlong_command_is_rejected_before_touching_registry() {
        let key = TestKey::new();
        let entry = key.entry();
        let too_long = format!("\"{}\"", "x".repeat(MAX_RUN_COMMAND_CHARS));
        assert!(matches!(
            entry.enable_command(&too_long),
            Err(StartupError::CommandTooLong { .. })
        ));
        assert_eq!(entry.read_run().unwrap(), None);
        assert!(!entry.status().unwrap().registered);
    }
}