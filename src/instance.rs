//! 同一 Windows 登录会话内只允许一个切换器实例。
//!
//! 使用 `Local\` 命名内核互斥体：同一登录会话的第二个进程会收到
//! `ERROR_ALREADY_EXISTS`，并在创建任何窗口、读取配置或供应商库之前退出。

use std::fmt;
use std::ptr;

use windows_sys::Win32::Foundation::{
    CloseHandle, GetLastError, SetLastError, ERROR_ALREADY_EXISTS, HANDLE,
};
use windows_sys::Win32::System::Threading::CreateMutexW;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    FindWindowW, IsIconic, SetForegroundWindow, ShowWindow, SW_RESTORE, SW_SHOW,
};

pub const MAIN_WINDOW_CLASS: &str = "ClaudeSwitch.Ui.Main";

const INSTANCE_MUTEX_NAME: &str = "Local\\ClaudeSwitch.SingleInstance.v1";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InstanceError {
    /// 同一会话内已经有一个持有运行锁的切换器实例。
    AlreadyRunning,
    /// 互斥体创建失败，附带 Win32 错误码。
    Win32(u32),
}

impl fmt::Display for InstanceError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::AlreadyRunning => write!(f, "程序已在运行"),
            Self::Win32(code) => write!(f, "Win32 错误 {code}"),
        }
    }
}

/// 持有命名互斥体的句柄；随 `Drop` 关闭，进程退出时由内核自动释放。
pub struct InstanceGuard {
    handle: HANDLE,
}

impl InstanceGuard {
    /// 获取本程序的单实例运行锁。
    pub fn acquire() -> Result<Self, InstanceError> {
        Self::acquire_named(INSTANCE_MUTEX_NAME)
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

/// 第二个实例退出前，把已存在的主窗口恢复到前台（不创建任何新窗口）。
pub fn activate_existing_window() -> bool {
    let class: Vec<u16> = MAIN_WINDOW_CLASS.encode_utf16().chain(std::iter::once(0)).collect();
    unsafe {
        let hwnd = FindWindowW(class.as_ptr(), ptr::null());
        if hwnd.is_null() {
            return false;
        }
        if IsIconic(hwnd) != 0 {
            ShowWindow(hwnd, SW_RESTORE);
        } else {
            ShowWindow(hwnd, SW_SHOW);
        }
        SetForegroundWindow(hwnd);
        true
    }
}

#[cfg(test)]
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
