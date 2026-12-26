//! 单写者运行锁：同一时刻只允许一个切换器进程写库。
//!
//! Windows：使用 `Local\` 命名内核互斥体，同一登录会话的第二个进程会收到
//! `ERROR_ALREADY_EXISTS`，并在创建任何窗口、读取配置或供应商库之前退出。
//! Linux：在应用数据目录的 `claude-switch.lock` 上做非阻塞 `flock(LOCK_EX | LOCK_NB)`；
//! 占用时同样返回 `AlreadyRunning`（CLI 映射为 `APP_BUSY` 退出码 3）。

use std::fmt;
#[cfg(windows)]
use std::ptr;

#[cfg(windows)]
use windows_sys::Win32::Foundation::{
    CloseHandle, GetLastError, SetLastError, ERROR_ALREADY_EXISTS, HANDLE,
};
#[cfg(windows)]
use windows_sys::Win32::System::Threading::CreateMutexW;
#[cfg(windows)]
use windows_sys::Win32::UI::WindowsAndMessaging::{
    FindWindowW, IsIconic, IsWindowVisible, SendMessageW, SetForegroundWindow, ShowWindow, SW_RESTORE,
    SW_SHOW, WM_APP,
};

#[cfg(windows)]
pub const MAIN_WINDOW_CLASS: &str = "ClaudeSwitch.Ui.Main";

/// Private message sent by a second instance to a primary window that is hidden in the tray.
/// The owner restores itself with the same path as a tray click and keeps its persistent icon.
/// Cross-process `WM_APP`-range messages carry no pointers or handles and need no marshalling.
#[cfg(windows)]
pub const WM_RESTORE_FROM_TRAY: u32 = WM_APP + 0x71;

/// Private request posted by Setup during a manual install/upgrade, or by this process during
/// its own verified self-upgrade exit, while ClaudeSwitch is running. The owner stops accepting
/// new work, lets an in-flight configuration write or Claude Code installation finish, removes
/// its tray icon and then closes normally. Uninstall does not send this message: it terminates
/// processes running from the install directory after the user confirms.
/// Cross-process `WM_APP`-range messages carry no pointers or handles and need no marshalling.
#[cfg(windows)]
pub const WM_EXIT_FOR_UPDATE: u32 = WM_APP + 0x72;

#[cfg(windows)]
const INSTANCE_MUTEX_NAME: &str = "Local\\ClaudeSwitch.SingleInstance.v1";

#[cfg(not(windows))]
const LOCK_FILE_NAME: &str = "claude-switch.lock";

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InstanceError {
    /// 已经有一个持有运行锁的切换器实例。
    AlreadyRunning,
    /// 互斥体创建失败，附带 Win32 错误码。
    #[cfg(windows)]
    Win32(u32),
    /// flock 或锁文件打开失败，附带系统错误码。
    #[cfg(not(windows))]
    Io(i32),
    /// 无法确定锁文件路径（例如缺少 HOME/XDG_DATA_HOME）。
    #[cfg(not(windows))]
    Unavailable(String),
}

impl fmt::Display for InstanceError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::AlreadyRunning => write!(f, "程序已在运行"),
            #[cfg(windows)]
            Self::Win32(code) => write!(f, "Win32 错误 {code}"),
            #[cfg(not(windows))]
            Self::Io(code) => write!(f, "系统错误 {code}"),
            #[cfg(not(windows))]
            Self::Unavailable(message) => write!(f, "{message}"),
        }
    }
}

/// 持有单写者锁的句柄；随 `Drop` 释放，进程退出时由内核/系统自动释放。
#[cfg(windows)]
pub struct InstanceGuard {
    handle: HANDLE,
}

#[cfg(not(windows))]
pub struct InstanceGuard {
    file: std::fs::File,
}

#[cfg(windows)]
impl InstanceGuard {
    /// 获取本程序的单实例运行锁。
    pub fn acquire() -> Result<Self, InstanceError> {
        Self::acquire_named(INSTANCE_MUTEX_NAME)
    }

    /// 按显式互斥体名获取锁（测试模式按沙箱根派生独立名字，生产仍用固定名）。
    pub fn acquire_scoped(name: &str) -> Result<Self, InstanceError> {
        Self::acquire_named(name)
    }

    fn acquire_named(name: &str) -> Result<Self, InstanceError> {
        let mut wide: Vec<u16> = name.encode_utf16().collect();
        wide.push(0);
        unsafe {
            // 必须先清零，才能可靠区分“新建成功”和“对象已存在”。
            SetLastError(0);
            let handle = CreateMutexW(ptr::null(), 1, wide.as_ptr());
            if handle.is_null() {
                return Err(InstanceError::Win32(GetLastError()));
            }
            if GetLastError() == ERROR_ALREADY_EXISTS {
                CloseHandle(handle);
                return Err(InstanceError::AlreadyRunning);
            }
            Ok(Self { handle })
        }
    }
}

#[cfg(windows)]
impl Drop for InstanceGuard {
    fn drop(&mut self) {
        if !self.handle.is_null() {
            unsafe {
                CloseHandle(self.handle);
            }
            self.handle = ptr::null_mut();
        }
    }
}

#[cfg(windows)]
/// 第二个实例退出前，把已存在的主窗口恢复到前台（不创建任何新窗口）。
pub fn activate_existing_window() -> bool {
    let class: Vec<u16> = MAIN_WINDOW_CLASS.encode_utf16().chain(std::iter::once(0)).collect();
    unsafe {
        let hwnd = FindWindowW(class.as_ptr(), ptr::null());
        if hwnd.is_null() {
            return false;
        }
        if IsWindowVisible(hwnd) == 0 {
            // Hidden in the notification area: let the owner run its normal reveal path
            // (show, update, foreground) while keeping the persistent tray icon installed.
            SendMessageW(hwnd, WM_RESTORE_FROM_TRAY, 0, 0);
        } else if IsIconic(hwnd) != 0 {
            ShowWindow(hwnd, SW_RESTORE);
        } else {
            ShowWindow(hwnd, SW_SHOW);
        }
        SetForegroundWindow(hwnd);
        true
    }
}

#[cfg(not(windows))]
unsafe extern "C" {
    fn flock(fd: i32, operation: i32) -> i32;
}

#[cfg(not(windows))]
const LOCK_EX: i32 = 2;
#[cfg(not(windows))]
const LOCK_NB: i32 = 4;
#[cfg(not(windows))]
const LOCK_UN: i32 = 8;

#[cfg(not(windows))]
impl InstanceGuard {
    /// 获取默认数据目录下的单写者锁。
    pub fn acquire() -> Result<Self, InstanceError> {
        let data_dir = crate::vault::default_data_dir().map_err(InstanceError::Unavailable)?;
        Self::acquire_at(data_dir.join(LOCK_FILE_NAME))
    }

    /// 在指定锁文件路径上获取非阻塞排他 flock（测试 / 隔离沙箱用）。
    pub fn acquire_at(path: impl AsRef<std::path::Path>) -> Result<Self, InstanceError> {
        use std::fs::OpenOptions;
        use std::os::unix::io::AsRawFd;

        let path = path.as_ref();
        if let Some(parent) = path.parent() {
            if !parent.as_os_str().is_empty() {
                std::fs::create_dir_all(parent).map_err(|err| {
                    InstanceError::Unavailable(format!(
                        "无法创建锁文件目录（错误码 {}）",
                        err.raw_os_error().unwrap_or(0)
                    ))
                })?;
            }
        }
        let mut options = OpenOptions::new();
        options.read(true).write(true).create(true);
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        let file = options.open(path).map_err(|err| {
            InstanceError::Io(err.raw_os_error().unwrap_or(0))
        })?;
        let rc = unsafe { flock(file.as_raw_fd(), LOCK_EX | LOCK_NB) };
        if rc != 0 {
            let err = std::io::Error::last_os_error();
            if err.kind() == std::io::ErrorKind::WouldBlock {
                return Err(InstanceError::AlreadyRunning);
            }
            return Err(InstanceError::Io(err.raw_os_error().unwrap_or(0)));
        }
        // 锁文件本身不是秘密，但收紧权限避免其他用户探测/复用。
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600));
        }
        Ok(Self { file })
    }
}

#[cfg(not(windows))]
impl Drop for InstanceGuard {
    fn drop(&mut self) {
        use std::os::unix::io::AsRawFd;
        unsafe {
            flock(self.file.as_raw_fd(), LOCK_UN);
        }
    }
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};

    static NEXT_NAME: AtomicU64 = AtomicU64::new(0);

    fn test_name(label: &str) -> String {
        format!(
            "Local\\ClaudeSwitch.InstanceTest.{label}.{}.{}",
            std::process::id(),
            NEXT_NAME.fetch_add(1, Ordering::SeqCst)
        )
    }

    #[test]
    fn second_acquire_reports_already_running_and_drop_releases_lock() {
        let name = test_name("exclusive");
        let first = InstanceGuard::acquire_named(&name).expect("first lock");
        let second = InstanceGuard::acquire_named(&name);
        assert!(
            matches!(second, Err(InstanceError::AlreadyRunning)),
            "second lock should be rejected"
        );
        drop(first);
        let after_release =
            InstanceGuard::acquire_named(&name).expect("lock must be reusable after release");
        drop(after_release);
    }

    #[test]
    fn independent_mutex_names_do_not_conflict() {
        let first = InstanceGuard::acquire_named(&test_name("a")).expect("lock a");
        let second = InstanceGuard::acquire_named(&test_name("b")).expect("lock b");
        drop((first, second));
    }
}

#[cfg(all(test, not(windows)))]
mod unix_tests {
    use super::*;
    use std::fs;
    use std::os::unix::fs::PermissionsExt;
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicU64, Ordering};

    static NEXT_ID: AtomicU64 = AtomicU64::new(0);

    struct TestDir {
        path: PathBuf,
    }

    impl TestDir {
        fn new(tag: &str) -> Self {
            let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
            let path = std::env::temp_dir().join(format!(
                "claude-switch-instance-test-{}-{tag}-{id}",
                std::process::id()
            ));
            let _ = fs::remove_dir_all(&path);
            fs::create_dir_all(&path).unwrap();
            Self { path }
        }
    }

    impl Drop for TestDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.path);
        }
    }

    #[test]
    fn second_acquire_reports_already_running_and_drop_releases_lock() {
        let dir = TestDir::new("exclusive");
        let lock = dir.path.join("claude-switch.lock");
        let first = InstanceGuard::acquire_at(&lock).expect("first lock");
        let second = InstanceGuard::acquire_at(&lock);
        assert!(
            matches!(second, Err(InstanceError::AlreadyRunning)),
            "second lock should be rejected"
        );
        let mode = fs::metadata(&lock).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600);
        drop(first);
        let after_release =
            InstanceGuard::acquire_at(&lock).expect("lock must be reusable after release");
        drop(after_release);
    }

    #[test]
    fn independent_lock_paths_do_not_conflict_and_parent_dirs_are_created() {
        let dir = TestDir::new("independent");
        let first = InstanceGuard::acquire_at(dir.path.join("a").join("lock")).expect("lock a");
        let second = InstanceGuard::acquire_at(dir.path.join("b").join("lock")).expect("lock b");
        drop((first, second));
    }
}
