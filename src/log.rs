//! 脱敏业务日志：best-effort 写入应用数据目录下的 `claude-switch.log`
//! （Windows `%LOCALAPPDATA%\ClaudeSwitch`，Linux `$XDG_DATA_HOME/claude-switch` 或 `$HOME/.local/share/claude-switch`）。
//!
//! 日志只记录日志级别、本地时间和消息。任何写入前都会经过 [`redact`] 的
//! 最后防线脱敏：即使调用方误传了 Key，也不会以明文落盘。

use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};

/// 单个日志文件超过 1 MiB 就轮转为 `.log.old`（只保留一份旧日志）。
const MAX_LOG_BYTES: u64 = 1024 * 1024;
/// 单条消息最多保留的字符数，避免异常调用把超大对象写进日志。
const MAX_MESSAGE_CHARS: usize = 4000;
/// 脱敏替换文本。
const REDACTED: &str = "[REDACTED]";

/// 业务日志入口：best-effort，任何失败都静默忽略，不 panic、不向用户报错。
pub fn log_line(level: &str, message: &str) {
    if let Ok(path) = default_log_path() {
        let _ = log_to_file_with_limit(&path, level, message, MAX_LOG_BYTES);
    }
}

/// 测试 / 复用入口：向指定路径追加一行脱敏日志。
pub fn log_to_file(path: &Path, level: &str, message: &str) -> Result<(), String> {
    log_to_file_with_limit(path, level, message, MAX_LOG_BYTES)
}

fn default_log_path() -> Result<PathBuf, String> {
    Ok(crate::vault::default_data_dir()?.join("claude-switch.log"))
}

fn log_to_file_with_limit(
    path: &Path,
    level: &str,
    message: &str,
    max_bytes: u64,
) -> Result<(), String> {
    let level = sanitize_level(level);
    let text = truncate_chars(&redact(message), MAX_MESSAGE_CHARS);
    let line = format!("{} [{}] {}\n", local_timestamp(), level, text);

    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent).map_err(|e| format!("创建日志目录失败：{e}"))?;
        }
    }

    let existing_len = fs::metadata(path).map(|m| m.len()).unwrap_or(0);
    if existing_len > 0 && existing_len.saturating_add(line.len() as u64) > max_bytes {
        rotate_log(path)?;
    }

    let mut file = OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
        .map_err(|e| format!("打开日志文件失败：{e}"))?;
    file.write_all(line.as_bytes())
        .map_err(|e| format!("写入日志失败：{e}"))?;
    file.flush().map_err(|e| format!("刷新日志失败：{e}"))?;
    Ok(())
}

fn rotate_log(path: &Path) -> Result<(), String> {
    let mut old_os = path.as_os_str().to_os_string();
    old_os.push(".old");
    let old = PathBuf::from(old_os);
    let _ = fs::remove_file(&old);
    fs::rename(path, &old).map_err(|e| format!("轮转日志失败：{e}"))?;
    Ok(())
}

fn sanitize_level(level: &str) -> String {
    let cleaned: String = level
        .chars()
        .filter(|c| !c.is_control() && !c.is_whitespace())
        .take(16)
        .collect();
    if cleaned.is_empty() {
        "INFO".to_string()
    } else {
        cleaned
    }
}

fn truncate_chars(s: &str, max: usize) -> String {
    if s.chars().count() <= max {
        return s.to_string();
    }
    let mut out: String = s.chars().take(max).collect();
    out.push_str("…（已截断）");
    out
}

/// 本地时间，格式 `YYYY-MM-DD HH:MM:SS`。
#[cfg(windows)]
pub(crate) fn local_timestamp() -> String {
    // SAFETY: SYSTEMTIME 是普通输出结构，GetLocalTime 会完整写入。
    let mut st: windows_sys::Win32::Foundation::SYSTEMTIME = unsafe { std::mem::zeroed() };
    unsafe { windows_sys::Win32::System::SystemInformation::GetLocalTime(&mut st) };
    format!(
        "{:04}-{:02}-{:02} {:02}:{:02}:{:02}",
        st.wYear, st.wMonth, st.wDay, st.wHour, st.wMinute, st.wSecond
    )
}

#[cfg(not(windows))]
pub(crate) fn local_timestamp() -> String {
    use std::time::{SystemTime, UNIX_EPOCH};

    // Linux/Unix 上没有 windows-sys，用 libc 的 localtime_r 取本地时间；
    // x86_64 glibc/musl 的 struct tm 布局一致（9 个 int + tm_gmtoff + tm_zone）。
    #[repr(C)]
    struct Tm {
        tm_sec: i32,
        tm_min: i32,
        tm_hour: i32,
        tm_mday: i32,
        tm_mon: i32,
        tm_year: i32,
        tm_wday: i32,
        tm_yday: i32,
        tm_isdst: i32,
        tm_gmtoff: core::ffi::c_long,
        tm_zone: *const core::ffi::c_char,
    }
    unsafe extern "C" {
        fn localtime_r(timep: *const i64, result: *mut Tm) -> *mut Tm;
    }

    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    let mut tm: Tm = unsafe { std::mem::zeroed() };
    let result = unsafe { localtime_r(&secs, &mut tm) };
    if result.is_null() {
        // 极端情况下仍返回固定长度的合法时间格式，避免日志测试/写入 panic。
        return "1970-01-01 00:00:00".to_string();
    }
    format!(
        "{:04}-{:02}-{:02} {:02}:{:02}:{:02}",
        tm.tm_year + 1900,
        tm.tm_mon + 1,
        tm.tm_mday,
        tm.tm_hour,
        tm.tm_min,
        tm.tm_sec
    )
}

// ---------------------------------------------------------------------------
// 脱敏（最后防线）
// ---------------------------------------------------------------------------

/// 兜底脱敏。命中以下模式的值全部替换为 `[REDACTED]`：
/// - `Bearer <token>`（保留 `Bearer ` 前缀）
/// - `x-api-key: <value>`、`api_key=...` 等常见标签
/// - 任何 `sk-...` 形式的 token
pub(crate) fn redact(input: &str) -> String {
    let mut out = input.to_string();
    for keyword in [
        "x-api-key",
        "x_api_key",
        "api-key",
        "api_key",
        "apikey",
        "anthropic_auth_token",
        "anthropic_api_key",
        "auth_token",
        "access_token",
        "token",
        "bearer",
    ] {
        out = redact_after_keyword(&out, keyword);
    }
    redact_sk_tokens(&out)
}

fn boundary_before(input: &str, idx: usize) -> bool {
    match input[..idx].chars().next_back() {
        None => true,
        Some(c) => !(c.is_ascii_alphanumeric() || c == '_'),
    }
}

fn is_value_delim(c: char) -> bool {
    c.is_whitespace()
        || matches!(
            c,
            '"' | '\''
                | ','
                | ';'
                | ')'
                | ']'
                | '}'
                | '>'
                | '<'
                | '['
                | '，'
                | '。'
                | '；'
                | '、'
        )
}

/// 把 `keyword` 后（允许空白或 `:`/`=` 分隔）的第一个值替换成 `[REDACTED]`。
fn redact_after_keyword(input: &str, keyword: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut cursor = 0usize;
    loop {
        let lower = input[cursor..].to_ascii_lowercase();
        let Some(rel) = lower.find(keyword) else {
            break;
        };
        let start = cursor + rel;
        let end = start + keyword.len();
        if !boundary_before(input, start) {
            out.push_str(&input[cursor..end]);
            cursor = end;
            continue;
        }
        let rest = &input[end..];
        let mut pos = 0usize;
        let mut saw_sep = false;
        for (i, ch) in rest.char_indices() {
            if ch == ' ' || ch == '\t' || ch == ':' || ch == '=' {
                saw_sep = true;
                pos = i + ch.len_utf8();
            } else {
                break;
            }
        }
        if !saw_sep {
            out.push_str(&input[cursor..end]);
            cursor = end;
            continue;
        }
        let value_start = end + pos;
        let mut value_end = value_start;
        for (i, ch) in input[value_start..].char_indices() {
            if is_value_delim(ch) {
                break;
            }
            value_end = value_start + i + ch.len_utf8();
        }
        if value_end == value_start {
            out.push_str(&input[cursor..value_start]);
            cursor = value_start;
            continue;
        }
        out.push_str(&input[cursor..value_start]);
        out.push_str(REDACTED);
        cursor = value_end;
    }
    out.push_str(&input[cursor..]);
    out
}

/// 把 `sk-...` 形式的 token 整体替换为 `[REDACTED]`。
fn redact_sk_tokens(input: &str) -> String {
    let lower = input.to_ascii_lowercase();
    let mut out = String::with_capacity(input.len());
    let mut cursor = 0usize;
    while let Some(rel) = lower[cursor..].find("sk-") {
        let start = cursor + rel;
        if !boundary_before(input, start) {
            out.push_str(&input[cursor..start + 3]);
            cursor = start + 3;
            continue;
        }
        let mut end = start + 3;
        for (i, ch) in input[start..].char_indices() {
            if is_value_delim(ch) {
                end = start + i;
                break;
            }
            end = start + i + ch.len_utf8();
        }
        out.push_str(&input[cursor..start]);
        out.push_str(REDACTED);
        cursor = end;
    }
    out.push_str(&input[cursor..]);
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};

    static NEXT_ID: AtomicU64 = AtomicU64::new(0);

    struct TempDir {
        path: PathBuf,
    }

    impl TempDir {
        fn new(tag: &str) -> Self {
            let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
            let path = std::env::temp_dir().join(format!(
                "claude-switch-log-test-{}-{}-{}",
                std::process::id(),
                tag,
                id
            ));
            let _ = fs::remove_dir_all(&path);
            fs::create_dir_all(&path).unwrap();
            Self { path }
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.path);
        }
    }

    #[test]
    fn log_to_file_writes_time_level_and_chinese_message() {
        let dir = TempDir::new("write");
        let path = dir.path.join("nested").join("claude-switch.log");
        let before = local_timestamp();
        log_to_file(&path, "INFO", "切换成功：供应商 测试，模型 model-a").unwrap();
        let content = fs::read_to_string(&path).unwrap();
        assert_eq!(content.lines().count(), 1);
        assert!(content.contains("[INFO]"));
        assert!(content.contains("切换成功：供应商 测试，模型 model-a"));
        assert!(content.ends_with('\n'));
        // 时间格式 YYYY-MM-DD HH:MM:SS 且是本地日期。
        assert_eq!(&content[..10], &before[..10]);
        assert!(content.as_bytes()[4] == b'-' && content.as_bytes()[10] == b' ' && content.as_bytes()[13] == b':');
        assert_eq!(local_timestamp().len(), 19);
    }

    #[test]
    fn redact_masks_bearer_sk_and_api_key_patterns() {
        let input = "Authorization: Bearer sk-secret12345; note: sk-othersecret999; x-api-key: plain-api-key-value; api_key=another-secret; 正常中文 unaffected";
        let out = redact(input);
        assert!(!out.contains("sk-secret12345"));
        assert!(!out.contains("sk-othersecret999"));
        assert!(!out.contains("plain-api-key-value"));
        assert!(!out.contains("another-secret"));
        assert!(out.contains("Bearer [REDACTED]"));
        assert!(out.contains("x-api-key: [REDACTED]"));
        assert!(out.contains("api_key=[REDACTED]"));
        assert!(out.contains("正常中文 unaffected"));
    }

    #[test]
    fn log_to_file_redacts_sensitive_patterns_before_writing() {
        let dir = TempDir::new("redact");
        let path = dir.path.join("claude-switch.log");
        log_to_file(
            &path,
            "ERROR",
            "请求失败 Authorization: Bearer sk-test-secret-abcdef，x-api-key: plain-test-key",
        )
        .unwrap();
        let content = fs::read_to_string(&path).unwrap();
        assert!(!content.contains("sk-test-secret-abcdef"));
        assert!(!content.contains("plain-test-key"));
        assert!(content.contains("[REDACTED]"));
        assert!(content.contains("[ERROR]"));
    }

    #[test]
    fn log_rotation_moves_old_log_and_keeps_single_old_file() {
        let dir = TempDir::new("rotate");
        let path = dir.path.join("claude-switch.log");
        let max_bytes = 200u64;
        for i in 0..30 {
            let msg = format!("旋转测试 {i} {}", "x".repeat(40));
            log_to_file_with_limit(&path, "INFO", &msg, max_bytes).unwrap();
        }
        assert!(path.exists());
        let old = PathBuf::from(format!("{}.old", path.display()));
        assert!(old.exists());

        let mut old_count = 0usize;
        for entry in fs::read_dir(&dir.path).unwrap() {
            let name = entry.unwrap().file_name().to_string_lossy().to_string();
            if name.ends_with(".old") {
                old_count += 1;
            }
        }
        assert_eq!(old_count, 1);

        let current = fs::read_to_string(&path).unwrap();
        let previous = fs::read_to_string(&old).unwrap();
        assert!(!current.is_empty());
        assert!(!previous.is_empty());
        assert!(current.contains("旋转测试"));
        assert!(previous.contains("旋转测试"));
        // 当前文件不应无限增长：轮转后重新开始。
        assert!(fs::metadata(&path).unwrap().len() <= max_bytes);
        // 旧日志只保留一代。
        assert!(!dir.path.join("claude-switch.log.old.old").exists());
    }

    #[test]
    fn long_message_is_truncated_without_panicking() {
        let dir = TempDir::new("truncate");
        let path = dir.path.join("claude-switch.log");
        let msg = "长".repeat(MAX_MESSAGE_CHARS + 100);
        log_to_file(&path, "INFO", &msg).unwrap();
        let content = fs::read_to_string(&path).unwrap();
        assert!(content.contains("（已截断）"));
        assert!(content.chars().count() < MAX_MESSAGE_CHARS + 200);
    }
}
