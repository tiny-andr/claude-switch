//! 最小化的 Windows 剪贴板写入封装。
//!
//! 只用于「编辑供应商 → 复制已保存 Key」这一个用户显式触发的动作：
//! - 不读剪贴板旧内容，不清空除目标文本外的系统行为由 `EmptyClipboard` 负责；
//! - 不打印、不记录传入内容；
//! - 若打开、分配或写入失败则返回不含敏感信息的错误，不回显 Key。

#![allow(unsafe_op_in_unsafe_fn)]

use std::mem::size_of;
use std::ptr;
use std::thread;
use std::time::Duration;

use windows_sys::Win32::Foundation::{GlobalFree, HANDLE, HWND};
use windows_sys::Win32::System::DataExchange::{
    CloseClipboard, EmptyClipboard, OpenClipboard, SetClipboardData,
};
use windows_sys::Win32::System::Memory::{GlobalAlloc, GlobalLock, GlobalUnlock, GMEM_MOVEABLE};
use windows_sys::Win32::System::Ole::CF_UNICODETEXT;
use zeroize::Zeroize;

struct ClipboardGuard;

impl Drop for ClipboardGuard {
    fn drop(&mut self) {
        // 只有成功 OpenClipboard 后才创建本守卫，因此这里必然配对关闭。
        unsafe {
            CloseClipboard();
        }
    }
}

/// 把文本以 UTF-16 (`CF_UNICODETEXT`) 写入系统剪贴板。
///
/// `owner` 可为窗口句柄或空句柄。返回的 `Err` 只含固定文案，绝不包含 `text`。
pub fn copy_secret_text(owner: HWND, text: &str) -> Result<(), &'static str> {
    if text.is_empty() {
        return Err("没有可复制的已保存 Key。");
    }
    if text.contains('\0') {
        return Err("已保存的 Key 含有无效字符，无法复制。");
    }

    let mut wide: Vec<u16> = text.encode_utf16().collect();
    wide.push(0);
    let result = unsafe { write_unicode_text(owner, &wide) };
    wide.zeroize();
    result
}

unsafe fn write_unicode_text(owner: HWND, wide: &[u16]) -> Result<(), &'static str> {
    let Some(bytes) = wide.len().checked_mul(size_of::<u16>()) else {
        return Err("Key 过长，无法写入剪贴板。");
    };
    if bytes == 0 {
        return Err("没有可复制的内容。");
    }

    // 剪贴板通常瞬间可用；遇到其他程序短暂占用时最多重试约 80ms，避免一次误报。
    let mut opened = false;
    for attempt in 0..5 {
        if OpenClipboard(owner) != 0 {
            opened = true;
            break;
        }
        if attempt < 4 {
            thread::sleep(Duration::from_millis(20));
        }
    }
    if !opened {
        return Err("剪贴板正被其他程序占用，请稍后重试。");
    }
    let _guard = ClipboardGuard;

    if EmptyClipboard() == 0 {
        return Err("无法清空剪贴板，请稍后重试。");
    }

    let hmem = GlobalAlloc(GMEM_MOVEABLE, bytes);
    if hmem.is_null() {
        return Err("系统内存不足，无法写入剪贴板。");
    }
    let dst = GlobalLock(hmem);
    if dst.is_null() {
        // 尚未交给系统所有权，失败路径必须释放。
        GlobalFree(hmem);
        return Err("无法写入剪贴板，请稍后重试。");
    }
    ptr::copy_nonoverlapping(wide.as_ptr(), dst as *mut u16, wide.len());
    GlobalUnlock(hmem);

    // SetClipboardData 成功后 hmem 归系统所有，绝不能在此处或之后 GlobalFree。
    // 失败时所有权仍归调用方，必须释放。
    let handle = SetClipboardData(CF_UNICODETEXT as u32, hmem as HANDLE);
    if handle.is_null() {
        GlobalFree(hmem);
        return Err("无法将 Key 写入剪贴板，请稍后重试。");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::ptr::null_mut;

    #[test]
    fn rejects_empty_and_embedded_nul_without_touching_clipboard() {
        assert_eq!(
            copy_secret_text(null_mut(), "").unwrap_err(),
            "没有可复制的已保存 Key。"
        );
        assert_eq!(
            copy_secret_text(null_mut(), "sk-test\0tail").unwrap_err(),
            "已保存的 Key 含有无效字符，无法复制。"
        );
    }

    #[test]
    #[ignore = "会临时改写系统剪贴板；需要时用 cargo test -- --ignored 显式运行"]
    fn clipboard_round_trip_and_restore() {
        use windows_sys::Win32::System::DataExchange::{
            GetClipboardData, IsClipboardFormatAvailable,
        };
        use windows_sys::Win32::System::Memory::GlobalSize;

        unsafe fn read_text() -> Option<String> {
            if IsClipboardFormatAvailable(CF_UNICODETEXT as u32) == 0 {
                return None;
            }
            if OpenClipboard(null_mut()) == 0 {
                panic!("OpenClipboard failed while reading");
            }
            let handle = GetClipboardData(CF_UNICODETEXT as u32);
            if handle.is_null() {
                CloseClipboard();
                return None;
            }
            let ptr = GlobalLock(handle) as *const u16;
            if ptr.is_null() {
                CloseClipboard();
                return None;
            }
            let max_units = GlobalSize(handle) / size_of::<u16>();
            let mut len = 0usize;
            while len < max_units && *ptr.add(len) != 0 {
                len += 1;
            }
            let text = String::from_utf16_lossy(std::slice::from_raw_parts(ptr, len));
            GlobalUnlock(handle);
            CloseClipboard();
            Some(text)
        }

        let previous = unsafe { read_text() };
        let token = format!(
            "claude-switch-clipboard-selftest-{}-中文-😀",
            std::process::id()
        );
        assert!(copy_secret_text(null_mut(), &token).is_ok());
        assert_eq!(unsafe { read_text() }, Some(token));

        // 恢复原文本；若之前没有文本，则清空本测试写入的内容。
        match previous {
            Some(old) => {
                assert!(copy_secret_text(null_mut(), &old).is_ok());
                assert_eq!(unsafe { read_text() }, Some(old));
            }
            None => unsafe {
                if OpenClipboard(null_mut()) != 0 {
                    EmptyClipboard();
                    CloseClipboard();
                }
            },
        }
    }
}
