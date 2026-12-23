//! Windows 控制台接入：让 GUI 子系统的发布版 `ClaudeSwitch.exe` 在命令行模式下像控制台程序。
//!
//! 发布版可执行文件是 GUI 子系统（双击不闪黑窗口）。从 cmd / PowerShell / 终端直接键入命令时，
//! 系统不会把它接到父进程的控制台，标准句柄缺失；而脚本、`|`、`>` 或 `Command::output()` 启动时，
//! 继承到的管道/文件句柄本身可用。这里只处理前者：
//!
//! - 标准句柄全部可用 → 原样使用继承的句柄，不碰控制台；
//! - stdout 或 stderr 缺失 → `AttachConsole(ATTACH_PARENT_PROCESS)`，成功后才把缺失的流接到
//!   `CONOUT$` / `CONIN$`；不 `AllocConsole`，没有父控制台（例如资源管理器）时什么都不做；
//! - 已经有重定向输出的管道/文件时不重复绑定，避免把结果串到父控制台。
//!
//! 必须在第一次写 stdout/stderr 之前调用。Rust 标准库每次写入都读取当前标准句柄，所以
//! `SetStdHandle` 之后 `io::stdout()` / `io::stderr()` / `io::stdin()` 直接生效。

use std::ptr;

use windows_sys::Win32::Foundation::{GENERIC_READ, GENERIC_WRITE, HANDLE, INVALID_HANDLE_VALUE};
use windows_sys::Win32::Storage::FileSystem::{
    CreateFileW, GetFileType, FILE_SHARE_READ, FILE_SHARE_WRITE, FILE_TYPE_UNKNOWN, OPEN_EXISTING,
};
use windows_sys::Win32::System::Console::{
    AttachConsole, GetStdHandle, SetStdHandle, ATTACH_PARENT_PROCESS, STD_ERROR_HANDLE,
    STD_INPUT_HANDLE, STD_OUTPUT_HANDLE,
};

/// 句柄非空、不是 `INVALID_HANDLE_VALUE`，且系统认得它的类型（磁盘文件、字符设备或管道）。
fn handle_usable(handle: HANDLE) -> bool {
    if handle.is_null() || handle == INVALID_HANDLE_VALUE {
        return false;
    }
    // GetFileType 对无效/已关闭句柄返回 FILE_TYPE_UNKNOWN；对 NUL、管道、文件和控制台返回具体类型。
    unsafe { GetFileType(handle) != FILE_TYPE_UNKNOWN }
}

fn stream_usable(which_std_handle: u32) -> bool {
    handle_usable(unsafe { GetStdHandle(which_std_handle) })
}

fn open_console_device(name: &str, access: u32) -> Option<HANDLE> {
    let wide: Vec<u16> = name.encode_utf16().chain(std::iter::once(0)).collect();
    let handle = unsafe {
        CreateFileW(
            wide.as_ptr(),
            access,
            FILE_SHARE_READ | FILE_SHARE_WRITE,
            ptr::null(),
            OPEN_EXISTING,
            0,
            ptr::null_mut(),
        )
    };
    if handle.is_null() || handle == INVALID_HANDLE_VALUE {
        None
    } else {
        Some(handle)
    }
}

/// 命令行入口启动时调用一次：仅当输出流缺失时接入父控制台，已有重定向句柄一律保留。
pub fn attach_parent_console_if_needed() {
    let stdin_missing = !stream_usable(STD_INPUT_HANDLE);
    let stdout_missing = !stream_usable(STD_OUTPUT_HANDLE);
    let stderr_missing = !stream_usable(STD_ERROR_HANDLE);

    // 已有可用的 stdout 与 stderr（重定向文件、管道，或调试构建的控制台）：不改动任何句柄。
    // 仅 stdin 缺失时也不接入父控制台，避免输出已被捕获的命令意外挂到控制台等待输入。
    if !stdout_missing && !stderr_missing {
        return;
    }
    if unsafe { AttachConsole(ATTACH_PARENT_PROCESS) } == 0 {
        return;
    }
    // 只替换缺失的流；另一个流若是继承的重定向句柄则保持原样。
    if stdout_missing {
        if let Some(handle) = open_console_device("CONOUT$", GENERIC_WRITE) {
            unsafe {
                SetStdHandle(STD_OUTPUT_HANDLE, handle);
            }
        }
    }
    if stderr_missing {
        if let Some(handle) = open_console_device("CONOUT$", GENERIC_WRITE) {
            unsafe {
                SetStdHandle(STD_ERROR_HANDLE, handle);
            }
        }
    }
    if stdin_missing {
        if let Some(handle) = open_console_device("CONIN$", GENERIC_READ | GENERIC_WRITE) {
            unsafe {
                SetStdHandle(STD_INPUT_HANDLE, handle);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn null_and_invalid_handles_are_not_usable() {
        assert!(!handle_usable(ptr::null_mut()));
        assert!(!handle_usable(INVALID_HANDLE_VALUE));
    }

    #[test]
    fn real_inherited_standard_handles_are_recognized() {
        // `cargo test` 为子进程提供继承的标准句柄；只要句柄有效就必须被识别为可用。
        let stdout = unsafe { GetStdHandle(STD_OUTPUT_HANDLE) };
        assert_eq!(handle_usable(stdout), !stdout.is_null() && stdout != INVALID_HANDLE_VALUE);
    }
}
