//! settings 工作流：Claude Code `settings.json` 的严格只读检测，
//! 以及只改 env 白名单字段的字节级修改计划。

use std::collections::HashSet;
use std::fmt;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use crate::model::{
    is_hot_unset_key, mask_key, normalize_base_url, valid_context_window, valid_output_limit,
    validate_claude_base_url, AuthMode, FieldChange, SwitchRecord, API_KEY_KEY, AUTH_TOKEN_KEY,
    BASE_URL_KEY, CLAUDE_UNKNOWN_MODEL_MAX_OUTPUT_TOKENS, MAX_CONTEXT_TOKENS_KEY,
    MAX_OUTPUT_TOKENS_KEY, OPTIONAL_MODEL_SLOTS, PRIMARY_MODEL_KEY, PROACTIVE_MODEL_SLOT_COUNT,
};

const MAX_SETTINGS_BYTES: usize = 16 * 1024 * 1024;
const MAX_JSON_DEPTH: usize = 128;
const BOM: [u8; 3] = [0xEF, 0xBB, 0xBF];

/// 检查条目的级别。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CheckLevel {
    Ok,
    Info,
    Warning,
    Error,
}

/// 一条面向用户的检查结果。
#[derive(Clone, Debug)]
pub struct ConfigCheck {
    pub level: CheckLevel,
    pub title: String,
    pub detail: String,
}

/// env 中一个“模型类”键值对。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ModelField {
    pub key: String,
    pub value: String,
}

/// 从设置文件中读到的检测结果。
#[derive(Clone)]
pub struct DetectedConfig {
    pub file_path: PathBuf,
    pub exists: bool,
    pub base_url: Option<String>,
    pub auth_token: Option<String>,
    pub api_key: Option<String>,
    pub primary_model: Option<String>,
    pub top_level_model: Option<String>,
    pub slot_models: Vec<ModelField>,
    pub other_env_model_keys: Vec<ModelField>,
}

impl fmt::Debug for DetectedConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let masked = |v: &Option<String>| v.as_deref().map(mask_key);
        f.debug_struct("DetectedConfig")
            .field("file_path", &self.file_path)
            .field("exists", &self.exists)
            .field("base_url", &self.base_url)
            .field("auth_token", &masked(&self.auth_token))
            .field("api_key", &masked(&self.api_key))
            .field("primary_model", &self.primary_model)
            .field("top_level_model", &self.top_level_model)
            .field("slot_models", &self.slot_models)
            .field("other_env_model_keys", &self.other_env_model_keys)
            .finish()
    }
}

/// `inspect_settings` 的整体结果。
#[derive(Clone)]
pub struct SettingsInspection {
    pub path: PathBuf,
    pub exists: bool,
    pub detected: Option<DetectedConfig>,
    pub error: Option<String>,
    pub checks: Vec<ConfigCheck>,
}

/// 用户选择的认证方式与目标模型。
#[derive(Clone)]
pub struct ApplyTarget {
    pub base_url: String,
    pub auth: AuthMode,
    pub api_key: String,
    pub model: String,
    /// Verified context window for the selected model; when present it is written as
    /// `CLAUDE_CODE_MAX_CONTEXT_TOKENS`.
    pub max_context_tokens: Option<u64>,
    /// When the selected model has no known window, remove this key only if it still equals
    /// the value ClaudeSwitch itself last wrote (stale value from a previous model).
    pub remove_owned_context_value: Option<String>,
    /// Verified maximum output for the selected model, already clamped to Claude Code's
    /// 128000 ceiling for unrecognized IDs; written as `CLAUDE_CODE_MAX_OUTPUT_TOKENS`.
    pub max_output_tokens: Option<u64>,
    /// When output metadata is unavailable, remove this key only if it still equals the value
    /// ClaudeSwitch itself last wrote; a user-edited value is preserved.
    pub remove_owned_output_value: Option<String>,
}

/// 一份可审计的修改计划：原始字节、替换字节与逐字段变化。
pub struct WritePlan {
    pub path: PathBuf,
    pub original: Vec<u8>,
    pub replacement: Vec<u8>,
    pub changes: Vec<FieldChange>,
    /// Hot env keys that received an empty-string tombstone instead of immediate deletion.
    pub tombstones: Vec<String>,
}

impl fmt::Debug for WritePlan {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("WritePlan")
            .field("path", &self.path)
            .field("original_len", &self.original.len())
            .field("replacement_len", &self.replacement.len())
            .field("change_count", &self.changes.len())
            .finish()
    }
}

impl WritePlan {
    pub fn is_noop(&self) -> bool {
        self.changes.is_empty()
    }
}

/// `locate_record` 的判定位置。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChangePosition {
    Before,
    After,
    Mixed,
}

// ---------------------------------------------------------------------------
// 默认路径
// ---------------------------------------------------------------------------

#[cfg(windows)]
pub fn default_settings_path() -> Result<PathBuf, String> {
    match std::env::var_os("USERPROFILE").filter(|v| !v.is_empty()) {
        Some(profile) => Ok(PathBuf::from(profile).join(".claude").join("settings.json")),
        None => Err("无法确定用户主目录：环境变量 USERPROFILE 未设置".to_string()),
    }
}

#[cfg(not(windows))]
pub fn default_settings_path() -> Result<PathBuf, String> {
    let home = std::env::var_os("HOME").filter(|v| !v.is_empty());
    unix_settings_path(home.as_deref()).ok_or_else(|| {
        "无法确定用户主目录：环境变量 HOME 未设置".to_string()
    })
}

#[cfg(not(windows))]
fn unix_settings_path(home: Option<&std::ffi::OsStr>) -> Option<PathBuf> {
    let home = home.filter(|v| !v.is_empty())?;
    Some(PathBuf::from(home).join(".claude").join("settings.json"))
}

/// 解析 Claude Code 自身的 `~/.claude.json` 路径：`CLAUDE_CONFIG_DIR`（非空）优先，
/// 否则回落到用户主目录（Linux/macOS 为 `HOME`，Windows 为 `USERPROFILE`）。
fn resolve_claude_config_path(
    config_dir: Option<&std::ffi::OsStr>,
    home: Option<&std::ffi::OsStr>,
) -> Option<PathBuf> {
    if let Some(dir) = config_dir.filter(|v| !v.is_empty()) {
        return Some(PathBuf::from(dir).join(".claude.json"));
    }
    let home = home.filter(|v| !v.is_empty())?;
    Some(PathBuf::from(home).join(".claude.json"))
}

#[cfg(windows)]
pub fn default_claude_config_path() -> Result<PathBuf, String> {
    let config_dir = std::env::var_os("CLAUDE_CONFIG_DIR");
    let home = std::env::var_os("USERPROFILE");
    resolve_claude_config_path(config_dir.as_deref(), home.as_deref()).ok_or_else(|| {
        "无法确定 Claude Code 配置路径：环境变量 CLAUDE_CONFIG_DIR 与 USERPROFILE 均为空".to_string()
    })
}

#[cfg(not(windows))]
pub fn default_claude_config_path() -> Result<PathBuf, String> {
    let config_dir = std::env::var_os("CLAUDE_CONFIG_DIR");
    let home = std::env::var_os("HOME");
    unix_claude_config_path(config_dir.as_deref(), home.as_deref()).ok_or_else(|| {
        "无法确定 Claude Code 配置路径：环境变量 CLAUDE_CONFIG_DIR 与 HOME 均为空".to_string()
    })
}

#[cfg(not(windows))]
fn unix_claude_config_path(
    config_dir: Option<&std::ffi::OsStr>,
    home: Option<&std::ffi::OsStr>,
) -> Option<PathBuf> {
    resolve_claude_config_path(config_dir, home)
}

// ---------------------------------------------------------------------------
// 严格 JSON 扫描器（保留每个节点的原始字节区间）
// ---------------------------------------------------------------------------

#[derive(Debug)]
struct JNode {
    start: usize,
    end: usize,
    kind: JKind,
}

#[derive(Debug)]
#[allow(dead_code)]
enum JKind {
    Object(Vec<JMember>),
    Array(Vec<JNode>),
    Str(String),
    Number,
    Bool,
    Null,
}

#[derive(Debug)]
struct JMember {
    key: String,
    key_start: usize,
    value: JNode,
}

impl JNode {
    fn as_str(&self) -> Option<&str> {
        match &self.kind {
            JKind::Str(s) => Some(s.as_str()),
            _ => None,
        }
    }

    fn as_object(&self) -> Option<&[JMember]> {
        match &self.kind {
            JKind::Object(v) => Some(v.as_slice()),
            _ => None,
        }
    }
}

struct ParsedDoc {
    root: JNode,
}

fn find_member<'a>(members: &'a [JMember], key: &str) -> Option<&'a JMember> {
    members.iter().find(|m| m.key == key)
}

fn env_object_node(doc: &ParsedDoc) -> Option<&JNode> {
    doc.root
        .as_object()
        .and_then(|m| find_member(m, "env"))
        .map(|m| &m.value)
}

fn is_whitelist_key(key: &str) -> bool {
    key == BASE_URL_KEY
        || key == AUTH_TOKEN_KEY
        || key == API_KEY_KEY
        || key == PRIMARY_MODEL_KEY
        || key == MAX_CONTEXT_TOKENS_KEY
        || key == MAX_OUTPUT_TOKENS_KEY
        || OPTIONAL_MODEL_SLOTS.iter().any(|slot| *slot == key)
}

struct Parser<'a> {
    b: &'a [u8],
    i: usize,
}

impl<'a> Parser<'a> {
    fn new(b: &'a [u8], start: usize) -> Self {
        Self { b, i: start }
    }

    fn peek(&self) -> Option<u8> {
        self.b.get(self.i).copied()
    }

    fn error(&self, what: &str) -> String {
        format!("JSON 语法错误（第 {} 字节）：{}", self.i, what)
    }

    fn skip_ws(&mut self) {
        while matches!(self.peek(), Some(b' ') | Some(b'\t') | Some(b'\n') | Some(b'\r')) {
            self.i += 1;
        }
    }

    fn parse_value(&mut self, depth: usize) -> Result<JNode, String> {
        self.skip_ws();
        match self.peek() {
            None => Err(self.error("JSON 意外结束")),
            Some(b'{') => self.parse_object(depth),
            Some(b'[') => self.parse_array(depth),
            Some(b'"') => {
                let (s, start, end) = self.parse_string()?;
                Ok(JNode { start, end, kind: JKind::Str(s) })
            }
            Some(b't') => {
                let start = self.i;
                if self.b[self.i..].starts_with(b"true") {
                    self.i += 4;
                    Ok(JNode { start, end: self.i, kind: JKind::Bool })
                } else {
                    Err(self.error("无效的字面量"))
                }
            }
            Some(b'f') => {
                let start = self.i;
                if self.b[self.i..].starts_with(b"false") {
                    self.i += 5;
                    Ok(JNode { start, end: self.i, kind: JKind::Bool })
                } else {
                    Err(self.error("无效的字面量"))
                }
            }
            Some(b'n') => {
                let start = self.i;
                if self.b[self.i..].starts_with(b"null") {
                    self.i += 4;
                    Ok(JNode { start, end: self.i, kind: JKind::Null })
                } else {
                    Err(self.error("无效的字面量"))
                }
            }
            Some(b'-') | Some(b'0'..=b'9') => {
                let start = self.i;
                self.parse_number()?;
                Ok(JNode { start, end: self.i, kind: JKind::Number })
            }
            Some(_) => Err(self.error("意外的字符")),
        }
    }

    fn parse_object(&mut self, depth: usize) -> Result<JNode, String> {
        if depth > MAX_JSON_DEPTH {
            return Err(self.error("JSON 嵌套过深"));
        }
        let start = self.i;
        self.i += 1;
        let mut members: Vec<JMember> = Vec::new();
        let mut seen: HashSet<String> = HashSet::new();
        self.skip_ws();
        if self.peek() == Some(b'}') {
            self.i += 1;
            return Ok(JNode { start, end: self.i, kind: JKind::Object(members) });
        }
        loop {
            self.skip_ws();
            if self.peek() != Some(b'"') {
                return Err(self.error("对象的键必须是字符串"));
            }
            let key_start = self.i;
            let (key, _ks, _ke) = self.parse_string()?;
            if !seen.insert(key.clone()) {
                return Err(format!("JSON 存在重复键：{}", key));
            }
            self.skip_ws();
            if self.peek() != Some(b':') {
                return Err(self.error("对象的键后缺少冒号"));
            }
            self.i += 1;
            let value = self.parse_value(depth + 1)?;
            members.push(JMember { key, key_start, value });
            self.skip_ws();
            match self.peek() {
                Some(b',') => self.i += 1,
                Some(b'}') => {
                    self.i += 1;
                    break;
                }
                _ => return Err(self.error("对象成员之间缺少逗号或右花括号")),
            }
        }
        Ok(JNode { start, end: self.i, kind: JKind::Object(members) })
    }

    fn parse_array(&mut self, depth: usize) -> Result<JNode, String> {
        if depth > MAX_JSON_DEPTH {
            return Err(self.error("JSON 嵌套过深"));
        }
        let start = self.i;
        self.i += 1;
        let mut values: Vec<JNode> = Vec::new();
        self.skip_ws();
        if self.peek() == Some(b']') {
            self.i += 1;
            return Ok(JNode { start, end: self.i, kind: JKind::Array(values) });
        }
        loop {
            let v = self.parse_value(depth + 1)?;
            values.push(v);
            self.skip_ws();
            match self.peek() {
                Some(b',') => self.i += 1,
                Some(b']') => {
                    self.i += 1;
                    break;
                }
                _ => return Err(self.error("数组元素之间缺少逗号或右方括号")),
            }
        }
        Ok(JNode { start, end: self.i, kind: JKind::Array(values) })
    }

    fn parse_string(&mut self) -> Result<(String, usize, usize), String> {
        let start = self.i;
        if self.peek() != Some(b'"') {
            return Err(self.error("字符串必须以双引号开始"));
        }
        self.i += 1;
        let mut out: Vec<u8> = Vec::new();
        loop {
            let c = match self.peek() {
                Some(c) => c,
                None => return Err(self.error("字符串没有闭合")),
            };
            match c {
                b'"' => {
                    self.i += 1;
                    break;
                }
                b'\\' => {
                    self.i += 1;
                    let e = match self.peek() {
                        Some(e) => e,
                        None => return Err(self.error("字符串转义不完整")),
                    };
                    self.i += 1;
                    match e {
                        b'"' => out.push(b'"'),
                        b'\\' => out.push(b'\\'),
                        b'/' => out.push(b'/'),
                        b'b' => out.push(0x08),
                        b'f' => out.push(0x0C),
                        b'n' => out.push(b'\n'),
                        b'r' => out.push(b'\r'),
                        b't' => out.push(b'\t'),
                        b'u' => {
                            let unit = self.parse_hex4()?;
                            if (0xD800..=0xDBFF).contains(&unit) {
                                if self.peek() != Some(b'\\') {
                                    return Err(self.error("代理对不完整"));
                                }
                                self.i += 1;
                                if self.peek() != Some(b'u') {
                                    return Err(self.error("代理对不完整"));
                                }
                                self.i += 1;
                                let low = self.parse_hex4()?;
                                if !(0xDC00..=0xDFFF).contains(&low) {
                                    return Err(self.error("代理对不完整"));
                                }
                                let cp = 0x10000u32
                                    + (((unit as u32) - 0xD800) << 10)
                                    + ((low as u32) - 0xDC00);
                                let ch = char::from_u32(cp)
                                    .ok_or_else(|| self.error("无效的 Unicode 转义"))?;
                                let mut buf = [0u8; 4];
                                out.extend_from_slice(ch.encode_utf8(&mut buf).as_bytes());
                            } else if (0xDC00..=0xDFFF).contains(&unit) {
                                return Err(self.error("孤立的低代理项"));
                            } else {
                                let ch = char::from_u32(unit as u32)
                                    .ok_or_else(|| self.error("无效的 Unicode 转义"))?;
                                let mut buf = [0u8; 4];
                                out.extend_from_slice(ch.encode_utf8(&mut buf).as_bytes());
                            }
                        }
                        _ => return Err(self.error("无效的字符串转义")),
                    }
                }
                0x00..=0x1F => return Err(self.error("字符串中含有未转义的控制字符")),
                _ => {
                    out.push(c);
                    self.i += 1;
                }
            }
        }
        let s = String::from_utf8(out).map_err(|_| self.error("字符串不是有效的 UTF-8"))?;
        Ok((s, start, self.i))
    }

    fn parse_hex4(&mut self) -> Result<u16, String> {
        if self.i + 4 > self.b.len() {
            return Err(self.error("\\u 转义不完整"));
        }
        let mut v: u16 = 0;
        for _ in 0..4 {
            let c = self.b[self.i];
            let d = match c {
                b'0'..=b'9' => c - b'0',
                b'a'..=b'f' => c - b'a' + 10,
                b'A'..=b'F' => c - b'A' + 10,
                _ => return Err(self.error("\\u 转义含非法十六进制数字")),
            };
            v = (v << 4) | d as u16;
            self.i += 1;
        }
        Ok(v)
    }

    fn parse_number(&mut self) -> Result<(), String> {
        if self.peek() == Some(b'-') {
            self.i += 1;
        }
        match self.peek() {
            Some(b'0') => {
                self.i += 1;
                if matches!(self.peek(), Some(b'0'..=b'9')) {
                    return Err(self.error("数字含有前导零"));
                }
            }
            Some(b'1'..=b'9') => {
                while matches!(self.peek(), Some(b'0'..=b'9')) {
                    self.i += 1;
                }
            }
            _ => return Err(self.error("无效的数字")),
        }
        if self.peek() == Some(b'.') {
            self.i += 1;
            if !matches!(self.peek(), Some(b'0'..=b'9')) {
                return Err(self.error("小数点后必须有数字"));
            }
            while matches!(self.peek(), Some(b'0'..=b'9')) {
                self.i += 1;
            }
        }
        if matches!(self.peek(), Some(b'e') | Some(b'E')) {
            self.i += 1;
            if matches!(self.peek(), Some(b'+') | Some(b'-')) {
                self.i += 1;
            }
            if !matches!(self.peek(), Some(b'0'..=b'9')) {
                return Err(self.error("指数部分必须有数字"));
            }
            while matches!(self.peek(), Some(b'0'..=b'9')) {
                self.i += 1;
            }
        }
        Ok(())
    }
}

fn parse_json_document(bytes: &[u8]) -> Result<ParsedDoc, String> {
    if bytes.len() > MAX_SETTINGS_BYTES {
        return Err("配置文件过大".to_string());
    }
    let start = if bytes.starts_with(&BOM) { BOM.len() } else { 0 };
    if let Err(err) = std::str::from_utf8(&bytes[start..]) {
        return Err(format!("配置文件不是有效的 UTF-8：{}", err));
    }
    let mut p = Parser::new(bytes, start);
    let root = p.parse_value(0)?;
    p.skip_ws();
    if p.i != bytes.len() {
        return Err(format!("JSON 语法错误（第 {} 字节）：JSON 之后有多余内容", p.i));
    }
    Ok(ParsedDoc { root })
}

fn parse_settings_document(bytes: &[u8]) -> Result<ParsedDoc, String> {
    let doc = parse_json_document(bytes)?;
    if doc.root.as_object().is_none() {
        return Err("配置文件结构错误：根节点必须是 JSON 对象".to_string());
    }
    Ok(doc)
}

/// 结构校验：env 必须是对象；白名单键与顶层 model 若存在必须是字符串。
fn validate_structure(doc: &ParsedDoc) -> Result<(), String> {
    let Some(root) = doc.root.as_object() else {
        return Err("配置文件结构错误：根节点必须是 JSON 对象".to_string());
    };
    if let Some(env) = find_member(root, "env") {
        let Some(members) = env.value.as_object() else {
            return Err("配置文件结构错误：env 必须是 JSON 对象".to_string());
        };
        for m in members {
            if is_whitelist_key(&m.key) && m.value.as_str().is_none() {
                return Err(format!("配置文件结构错误：env.{} 必须是字符串", m.key));
            }
        }
    }
    if let Some(m) = find_member(root, "model") {
        if m.value.as_str().is_none() {
            return Err("配置文件结构错误：顶层 model 必须是字符串".to_string());
        }
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// inspect
// ---------------------------------------------------------------------------

pub fn inspect_settings(path: &Path) -> SettingsInspection {
    let mut out = SettingsInspection {
        path: path.to_path_buf(),
        exists: false,
        detected: None,
        error: None,
        checks: Vec::new(),
    };

    let meta = match fs::metadata(path) {
        Ok(m) => m,
        Err(err) => {
            if err.kind() == std::io::ErrorKind::NotFound {
                out.checks.push(ConfigCheck {
                    level: CheckLevel::Error,
                    title: "未找到 Claude 配置文件".to_string(),
                    detail: format!(
                        "未找到 {}。请先启动 Claude Code 或创建该配置文件。",
                        path.display()
                    ),
                });
            } else {
                let msg = format!("无法读取 Claude 配置文件信息：{}", err);
                out.error = Some(msg.clone());
                out.checks.push(ConfigCheck {
                    level: CheckLevel::Error,
                    title: "无法读取 Claude 配置文件".to_string(),
                    detail: msg,
                });
            }
            return out;
        }
    };
    out.exists = true;

    if meta.is_dir() {
        let msg = format!("Claude 配置文件路径是目录：{}", path.display());
        out.error = Some(msg.clone());
        out.checks.push(ConfigCheck {
            level: CheckLevel::Error,
            title: "无法读取 Claude 配置文件".to_string(),
            detail: msg,
        });
        return out;
    }

    let bytes = match fs::read(path) {
        Ok(b) => b,
        Err(err) => {
            let msg = format!("读取 Claude 配置文件失败：{}", err);
            out.error = Some(msg.clone());
            out.checks.push(ConfigCheck {
                level: CheckLevel::Error,
                title: "无法读取 Claude 配置文件".to_string(),
                detail: msg,
            });
            return out;
        }
    };

    let doc = match parse_settings_document(&bytes) {
        Ok(d) => d,
        Err(msg) => {
            out.error = Some(msg.clone());
            out.checks.push(ConfigCheck {
                level: CheckLevel::Error,
                title: "配置文件无法解析".to_string(),
                detail: msg,
            });
            return out;
        }
    };
    if let Err(msg) = validate_structure(&doc) {
        out.error = Some(msg.clone());
        out.checks.push(ConfigCheck {
            level: CheckLevel::Error,
            title: "配置文件结构错误".to_string(),
            detail: msg,
        });
        return out;
    }

    let detected = build_detected(path, &doc);
    out.checks = build_checks(&detected);
    out.detected = Some(detected);
    out
}

fn build_detected(path: &Path, doc: &ParsedDoc) -> DetectedConfig {
    let root = doc.root.as_object().unwrap_or(&[]);
    let env_members = find_member(root, "env")
        .and_then(|m| m.value.as_object())
        .unwrap_or(&[]);
    let get = |key: &str| -> Option<String> {
        find_member(env_members, key)
            .and_then(|m| m.value.as_str())
            .map(str::to_string)
    };

    let mut slot_models = Vec::new();
    for slot in OPTIONAL_MODEL_SLOTS.iter() {
        if let Some(value) = get(slot) {
            slot_models.push(ModelField { key: (*slot).to_string(), value });
        }
    }

    let mut other_env_model_keys = Vec::new();
    for m in env_members {
        if is_whitelist_key(&m.key) {
            continue;
        }
        if m.key.to_uppercase().contains("MODEL") {
            if let Some(v) = m.value.as_str() {
                other_env_model_keys.push(ModelField {
                    key: m.key.clone(),
                    value: v.to_string(),
                });
            }
        }
    }

    DetectedConfig {
        file_path: path.to_path_buf(),
        exists: true,
        base_url: get(BASE_URL_KEY),
        auth_token: get(AUTH_TOKEN_KEY),
        api_key: get(API_KEY_KEY),
        primary_model: get(PRIMARY_MODEL_KEY),
        top_level_model: root
            .iter()
            .find(|m| m.key == "model")
            .and_then(|m| m.value.as_str())
            .map(str::to_string),
        slot_models,
        other_env_model_keys,
    }
}

fn build_checks(d: &DetectedConfig) -> Vec<ConfigCheck> {
    let mut checks = Vec::new();
    checks.push(ConfigCheck {
        level: CheckLevel::Ok,
        title: "配置文件已成功解析".to_string(),
        detail: format!("已读取并解析 {}", d.file_path.display()),
    });

    match d.base_url.as_deref() {
        None => checks.push(ConfigCheck {
            level: CheckLevel::Error,
            title: "未设置 ANTHROPIC_BASE_URL".to_string(),
            detail: "env 中缺少 ANTHROPIC_BASE_URL，无法确定模型服务地址。".to_string(),
        }),
        Some(v) => match normalize_base_url(v) {
            Ok(n) => checks.push(ConfigCheck {
                level: CheckLevel::Ok,
                title: "ANTHROPIC_BASE_URL 有效".to_string(),
                detail: format!("当前值：{}", n),
            }),
            Err(e) => checks.push(ConfigCheck {
                level: CheckLevel::Error,
                title: "ANTHROPIC_BASE_URL 无效".to_string(),
                detail: e,
            }),
        },
    }

    match (&d.auth_token, &d.api_key) {
        (Some(t), Some(k)) => checks.push(ConfigCheck {
            level: CheckLevel::Warning,
            title: "同时设置了两个认证键".to_string(),
            detail: format!(
                "ANTHROPIC_AUTH_TOKEN（掩码：{}）与 ANTHROPIC_API_KEY（掩码：{}）同时存在，请确认只保留一个。",
                mask_key(t),
                mask_key(k)
            ),
        }),
        (Some(t), None) => checks.push(ConfigCheck {
            level: CheckLevel::Ok,
            title: "已设置 ANTHROPIC_AUTH_TOKEN".to_string(),
            detail: format!("掩码：{}", mask_key(t)),
        }),
        (None, Some(k)) => checks.push(ConfigCheck {
            level: CheckLevel::Ok,
            title: "已设置 ANTHROPIC_API_KEY".to_string(),
            detail: format!("掩码：{}", mask_key(k)),
        }),
        (None, None) => checks.push(ConfigCheck {
            level: CheckLevel::Error,
            title: "未设置认证键".to_string(),
            detail: "env 中缺少 ANTHROPIC_AUTH_TOKEN 与 ANTHROPIC_API_KEY。".to_string(),
        }),
    }

    match &d.primary_model {
        None => checks.push(ConfigCheck {
            level: CheckLevel::Warning,
            title: "未设置 ANTHROPIC_MODEL".to_string(),
            detail: "env 中缺少 ANTHROPIC_MODEL，将沿用 Claude Code 的默认模型。".to_string(),
        }),
        Some(v) => checks.push(ConfigCheck {
            level: CheckLevel::Ok,
            title: "当前主模型".to_string(),
            detail: format!("ANTHROPIC_MODEL = {}", v),
        }),
    }

    if let Some(v) = &d.top_level_model {
        checks.push(ConfigCheck {
            level: CheckLevel::Warning,
            title: "顶层 model 字段存在".to_string(),
            detail: format!(
                "顶层 model = {}。本工具不会修改该字段；它可能影响 Claude Code 的实际模型。",
                v
            ),
        });
    }

    for sf in &d.slot_models {
        let differs = matches!(d.primary_model.as_deref(), Some(p) if p != sf.value);
        if differs {
            checks.push(ConfigCheck {
                level: CheckLevel::Info,
                title: format!("可选槽位 {}", sf.key),
                detail: format!("当前值：{}；与主模型不同，应用供应商时会统一为所选主模型。", sf.value),
            });
        } else {
            checks.push(ConfigCheck {
                level: CheckLevel::Ok,
                title: format!("可选槽位 {}", sf.key),
                detail: format!("当前值：{}", sf.value),
            });
        }
    }

    if !d.other_env_model_keys.is_empty() {
        let list: Vec<String> = d
            .other_env_model_keys
            .iter()
            .map(|f| format!("{} = {}", f.key, f.value))
            .collect();
        checks.push(ConfigCheck {
            level: CheckLevel::Info,
            title: "发现其他含 MODEL 的 env 键（只读提示）".to_string(),
            detail: format!("{}；本工具不会修改这些键。", list.join("；")),
        });
    }

    checks
}

// ---------------------------------------------------------------------------
// 字节编辑原语
// ---------------------------------------------------------------------------

struct Edit {
    start: usize,
    end: usize,
    bytes: Vec<u8>,
}

fn apply_edits(original: &[u8], mut edits: Vec<Edit>) -> Result<Vec<u8>, String> {
    edits.sort_by_key(|e| (e.start, e.end));
    let mut out = Vec::with_capacity(original.len() + 64);
    let mut cursor = 0usize;
    for e in edits {
        if e.start < cursor || e.end < e.start || e.end > original.len() {
            return Err("内部错误：配置修改区间无效".to_string());
        }
        out.extend_from_slice(&original[cursor..e.start]);
        out.extend_from_slice(&e.bytes);
        cursor = e.end;
    }
    out.extend_from_slice(&original[cursor..]);
    Ok(out)
}

fn json_quote(s: &str) -> String {
    serde_json::to_string(s).unwrap_or_else(|_| "\"\"".to_string())
}

fn member_pair(key: &str, value: &str) -> String {
    format!("{}:{}", json_quote(key), json_quote(value))
}

/// 在对象末尾（或空对象内部）插入若干 `"key":value` 成员。
fn insert_members_edit(obj: &JNode, pairs: &[String]) -> Result<Edit, String> {
    let Some(members) = obj.as_object() else {
        return Err("内部错误：插入目标不是 JSON 对象".to_string());
    };
    let joined = pairs.join(",");
    match members.last() {
        None => {
            let pos = obj.start + 1;
            Ok(Edit { start: pos, end: pos, bytes: joined.into_bytes() })
        }
        Some(last) => {
            let pos = last.value.end;
            Ok(Edit { start: pos, end: pos, bytes: format!(",{}", joined).into_bytes() })
        }
    }
}

/// 计算删除 `members[index]` 的字节区间，保留相邻逗号与空白。
fn delete_member_edit(members: &[JMember], index: usize) -> Result<Edit, String> {
    if index >= members.len() {
        return Err("内部错误：删除位置无效".to_string());
    }
    if members.len() == 1 {
        let m = &members[0];
        return Ok(Edit { start: m.key_start, end: m.value.end, bytes: Vec::new() });
    }
    if index == 0 {
        let m = &members[0];
        let next = &members[1];
        Ok(Edit { start: m.key_start, end: next.key_start, bytes: Vec::new() })
    } else {
        let prev = &members[index - 1];
        let m = &members[index];
        Ok(Edit { start: prev.value.end, end: m.value.end, bytes: Vec::new() })
    }
}

// ---------------------------------------------------------------------------
// plan_apply
// ---------------------------------------------------------------------------

pub fn plan_apply(path: &Path, target: &ApplyTarget) -> Result<WritePlan, String> {
    plan_apply_inner(path, target, false)
}

/// Plan a provider switch that may race a running Claude Code process. Deletions of model env
/// keys are written as `""` and reported in `WritePlan::tombstones`; the caller must sweep them
/// after the grace period. `plan_apply` keeps direct deletion for offline/test callers.
pub fn plan_apply_with_tombstones(path: &Path, target: &ApplyTarget) -> Result<WritePlan, String> {
    plan_apply_inner(path, target, true)
}

fn plan_apply_inner(path: &Path, target: &ApplyTarget, tombstone_mode: bool) -> Result<WritePlan, String> {
    let base_url = normalize_base_url(&target.base_url)?;
    validate_claude_base_url(&base_url)?;

    let api_key = target.api_key.trim();
    if api_key.is_empty() {
        return Err("API Key / Token 不能为空".to_string());
    }
    if api_key.chars().any(|c| c.is_control()) {
        return Err("API Key / Token 不能包含控制字符".to_string());
    }
    if api_key.len() > 8192 {
        return Err("API Key / Token 过长".to_string());
    }

    let model = target.model.trim();
    if model.is_empty() {
        return Err("模型 ID 不能为空".to_string());
    }
    if model.chars().any(|c| c.is_control()) {
        return Err("模型 ID 不能包含控制字符".to_string());
    }
    if model.chars().count() > 200 {
        return Err("模型 ID 最长 200 个字符".to_string());
    }
    if let Some(tokens) = target.max_context_tokens {
        if !valid_context_window(tokens) {
            return Err("模型上下文窗口无效".to_string());
        }
    }
    if let Some(tokens) = target.max_output_tokens {
        if !valid_output_limit(tokens) || tokens > CLAUDE_UNKNOWN_MODEL_MAX_OUTPUT_TOKENS {
            return Err("模型输出上限无效".to_string());
        }
    }
    let desired_max = target.max_context_tokens.map(|v| v.to_string());
    let desired_output = target.max_output_tokens.map(|v| v.to_string());

    let original = fs::read(path).map_err(|err| {
        if err.kind() == std::io::ErrorKind::NotFound {
            format!(
                "未找到 Claude 配置文件（{}），请先启动 Claude Code 或创建配置文件",
                path.display()
            )
        } else {
            format!("读取 Claude 配置文件失败：{}", err)
        }
    })?;

    let doc = parse_settings_document(&original)?;
    validate_structure(&doc)?;

    let root_members = doc
        .root
        .as_object()
        .ok_or_else(|| "配置文件结构错误：根节点必须是 JSON 对象".to_string())?;

    if find_member(root_members, "env").is_none() {
        // env 缺失：在根对象内最小插入一个全新的 env 对象。
        let mut pairs = vec![
            member_pair(BASE_URL_KEY, &base_url),
            member_pair(target.auth.env_key(), api_key),
            member_pair(PRIMARY_MODEL_KEY, model),
        ];
        if let Some(tokens) = &desired_max {
            pairs.push(member_pair(MAX_CONTEXT_TOKENS_KEY, tokens));
        }
        if let Some(tokens) = &desired_output {
            pairs.push(member_pair(MAX_OUTPUT_TOKENS_KEY, tokens));
        }
        for slot in &OPTIONAL_MODEL_SLOTS[..PROACTIVE_MODEL_SLOT_COUNT] {
            pairs.push(member_pair(slot, model));
        }
        let env_member_text = format!("{}:{{{}}}", json_quote("env"), pairs.join(","));
        let edit = insert_members_edit(&doc.root, &[env_member_text])?;
        let replacement = apply_edits(&original, vec![edit])?;
        let mut changes = vec![
            FieldChange {
                env_key: BASE_URL_KEY.to_string(),
                before: None,
                after: Some(base_url.clone()),
            },
            FieldChange {
                env_key: target.auth.env_key().to_string(),
                before: None,
                after: Some(api_key.to_string()),
            },
            FieldChange {
                env_key: PRIMARY_MODEL_KEY.to_string(),
                before: None,
                after: Some(model.to_string()),
            },
        ];
        if let Some(tokens) = &desired_max {
            changes.push(FieldChange {
                env_key: MAX_CONTEXT_TOKENS_KEY.to_string(),
                before: None,
                after: Some(tokens.clone()),
            });
        }
        if let Some(tokens) = &desired_output {
            changes.push(FieldChange {
                env_key: MAX_OUTPUT_TOKENS_KEY.to_string(),
                before: None,
                after: Some(tokens.clone()),
            });
        }
        for slot in &OPTIONAL_MODEL_SLOTS[..PROACTIVE_MODEL_SLOT_COUNT] {
            changes.push(FieldChange {
                env_key: (*slot).to_string(),
                before: None,
                after: Some(model.to_string()),
            });
        }
        return Ok(WritePlan {
            path: path.to_path_buf(),
            original,
            replacement,
            changes,
            tombstones: Vec::new(),
        });
    }

    let env_node = env_object_node(&doc)
        .ok_or_else(|| "配置文件结构错误：env 必须是 JSON 对象".to_string())?;
    let env_members = env_node
        .as_object()
        .ok_or_else(|| "配置文件结构错误：env 必须是 JSON 对象".to_string())?;

    let get_initial = |key: &str| -> Option<String> {
        find_member(env_members, key)
            .and_then(|m| m.value.as_str())
            .map(str::to_string)
    };

    let before_base = get_initial(BASE_URL_KEY);
    let before_auth = get_initial(target.auth.env_key());
    let before_other = get_initial(target.auth.other_env_key());
    let before_model = get_initial(PRIMARY_MODEL_KEY);
    let before_max = get_initial(MAX_CONTEXT_TOKENS_KEY);
    let before_output = get_initial(MAX_OUTPUT_TOKENS_KEY);
    let remove_owned_max = desired_max.is_none()
        && before_max.is_some()
        && target.remove_owned_context_value.as_deref() == before_max.as_deref();
    let remove_owned_output = desired_output.is_none()
        && before_output.is_some()
        && target.remove_owned_output_value.as_deref() == before_output.as_deref();

    let mut set_values: Vec<(&str, String)> = vec![
        (BASE_URL_KEY, base_url.clone()),
        (target.auth.env_key(), api_key.to_string()),
        (PRIMARY_MODEL_KEY, model.to_string()),
    ];
    if let Some(tokens) = &desired_max {
        set_values.push((MAX_CONTEXT_TOKENS_KEY, tokens.clone()));
    }
    if let Some(tokens) = &desired_output {
        set_values.push((MAX_OUTPUT_TOKENS_KEY, tokens.clone()));
    }
    for (index, slot) in OPTIONAL_MODEL_SLOTS.iter().enumerate() {
        // Opus/Sonnet/Haiku/subagent/Fable are always created or pointed at the selected model.
        // The deprecated small/fast key is only kept in sync if the user already has it.
        if index < PROACTIVE_MODEL_SLOT_COUNT || find_member(env_members, slot).is_some() {
            set_values.push((*slot, model.to_string()));
        }
    }

    let mut changes: Vec<FieldChange> = Vec::new();
    if before_base.as_deref() != Some(base_url.as_str()) {
        changes.push(FieldChange {
            env_key: BASE_URL_KEY.to_string(),
            before: before_base.clone(),
            after: Some(base_url.clone()),
        });
    }
    if before_auth.as_deref() != Some(api_key) {
        changes.push(FieldChange {
            env_key: target.auth.env_key().to_string(),
            before: before_auth.clone(),
            after: Some(api_key.to_string()),
        });
    }
    if before_other.is_some() {
        changes.push(FieldChange {
            env_key: target.auth.other_env_key().to_string(),
            before: before_other.clone(),
            after: None,
        });
    }
    if before_model.as_deref() != Some(model) {
        changes.push(FieldChange {
            env_key: PRIMARY_MODEL_KEY.to_string(),
            before: before_model.clone(),
            after: Some(model.to_string()),
        });
    }
    if let Some(tokens) = &desired_max {
        if before_max.as_deref() != Some(tokens.as_str()) {
            changes.push(FieldChange {
                env_key: MAX_CONTEXT_TOKENS_KEY.to_string(),
                before: before_max.clone(),
                after: Some(tokens.clone()),
            });
        }
    } else if remove_owned_max {
        changes.push(FieldChange {
            env_key: MAX_CONTEXT_TOKENS_KEY.to_string(),
            before: before_max.clone(),
            after: None,
        });
    }
    if let Some(tokens) = &desired_output {
        if before_output.as_deref() != Some(tokens.as_str()) {
            changes.push(FieldChange {
                env_key: MAX_OUTPUT_TOKENS_KEY.to_string(),
                before: before_output.clone(),
                after: Some(tokens.clone()),
            });
        }
    } else if remove_owned_output {
        changes.push(FieldChange {
            env_key: MAX_OUTPUT_TOKENS_KEY.to_string(),
            before: before_output.clone(),
            after: None,
        });
    }
    for (index, slot) in OPTIONAL_MODEL_SLOTS.iter().enumerate() {
        match get_initial(slot) {
            Some(before) if before != model => changes.push(FieldChange {
                env_key: (*slot).to_string(),
                before: Some(before),
                after: Some(model.to_string()),
            }),
            None if index < PROACTIVE_MODEL_SLOT_COUNT => changes.push(FieldChange {
                env_key: (*slot).to_string(),
                before: None,
                after: Some(model.to_string()),
            }),
            _ => {}
        }
    }

    if changes.is_empty() {
        return Ok(WritePlan {
            path: path.to_path_buf(),
            original: original.clone(),
            replacement: original,
            changes,
            tombstones: Vec::new(),
        });
    }
    let mut tombstones: Vec<String> = Vec::new();

    let mut state = original.clone();

    // 阶段 1：替换已有键的字符串值（只动值 token 本身）。
    {
        let doc1 = parse_settings_document(&state)?;
        let members1 = env_object_node(&doc1)
            .and_then(|n| n.as_object())
            .ok_or_else(|| "配置文件结构错误：env 必须是 JSON 对象".to_string())?;
        let mut edits = Vec::new();
        for (key, value) in &set_values {
            if let Some(m) = find_member(members1, key) {
                if m.value.as_str() != Some(value.as_str()) {
                    edits.push(Edit {
                        start: m.value.start,
                        end: m.value.end,
                        bytes: json_quote(value).into_bytes(),
                    });
                }
            }
        }
        state = apply_edits(&state, edits)?;
    }

    // 阶段 2：删除另一认证键；运行中的会话先写 "" 墓碑。
    let other_auth = target.auth.other_env_key();
    {
        let doc2 = parse_settings_document(&state)?;
        let env2 = env_object_node(&doc2)
            .ok_or_else(|| "配置文件结构错误：env 必须是 JSON 对象".to_string())?;
        let members2 = env2
            .as_object()
            .ok_or_else(|| "配置文件结构错误：env 必须是 JSON 对象".to_string())?;
        if let Some(idx) = members2.iter().position(|m| m.key == other_auth) {
            let member = &members2[idx];
            if tombstone_mode && is_hot_unset_key(other_auth) {
                tombstones.push(other_auth.to_string());
                if member.value.as_str() != Some("") {
                    let edit = Edit {
                        start: member.value.start,
                        end: member.value.end,
                        bytes: b"\"\"".to_vec(),
                    };
                    state = apply_edits(&state, vec![edit])?;
                }
            } else {
                let edit = delete_member_edit(members2, idx)?;
                state = apply_edits(&state, vec![edit])?;
            }
        }
    }

    // 阶段 2b：新模型没有已核实的上限时，只清除本工具上次写下的过期值。
    let mut owned_stale: Vec<&str> = Vec::new();
    if remove_owned_max {
        owned_stale.push(MAX_CONTEXT_TOKENS_KEY);
    }
    if remove_owned_output {
        owned_stale.push(MAX_OUTPUT_TOKENS_KEY);
    }
    for key in owned_stale {
        let doc2 = parse_settings_document(&state)?;
        let members2 = env_object_node(&doc2)
            .and_then(|n| n.as_object())
            .ok_or_else(|| "配置文件结构错误：env 必须是 JSON 对象".to_string())?;
        if let Some(idx) = members2.iter().position(|m| m.key == key) {
            let member = &members2[idx];
            if tombstone_mode && is_hot_unset_key(key) {
                tombstones.push(key.to_string());
                if member.value.as_str() != Some("") {
                    let edit = Edit {
                        start: member.value.start,
                        end: member.value.end,
                        bytes: b"\"\"".to_vec(),
                    };
                    state = apply_edits(&state, vec![edit])?;
                }
            } else {
                let edit = delete_member_edit(members2, idx)?;
                state = apply_edits(&state, vec![edit])?;
            }
        }
    }

    // 阶段 3：向 env 对象插入缺失的必需字段（重新解析，位置始终来自最新字节）。
    {
        let doc3 = parse_settings_document(&state)?;
        let env3 = env_object_node(&doc3)
            .ok_or_else(|| "配置文件结构错误：env 必须是 JSON 对象".to_string())?;
        let members3 = env3
            .as_object()
            .ok_or_else(|| "配置文件结构错误：env 必须是 JSON 对象".to_string())?;
        let mut pairs = Vec::new();
        for (key, value) in &set_values {
            if find_member(members3, key).is_none() {
                pairs.push(member_pair(key, value));
            }
        }
        if !pairs.is_empty() {
            let edit = insert_members_edit(env3, &pairs)?;
            state = apply_edits(&state, vec![edit])?;
        }
    }

    // 最终自校验：结果必须仍是可解析、结构合法的设置。
    let check = parse_settings_document(&state)
        .map_err(|e| format!("内部错误：修改后的配置无法解析（{}）", e))?;
    validate_structure(&check)?;

    Ok(WritePlan {
        path: path.to_path_buf(),
        original,
        replacement: state,
        changes,
        tombstones,
    })
}

// ---------------------------------------------------------------------------
// Guarded settings injector: read-only inspection, closed-preset planning, recovery
// ---------------------------------------------------------------------------

/// Full raw settings text for the read-only viewer. No parsing, normalising, masking or
/// logging: the viewer shows exactly what is on disk and Copy returns the same text.
pub fn read_settings_text(path: &Path) -> Result<String, String> {
    let bytes = fs::read(path).map_err(|err| {
        if err.kind() == std::io::ErrorKind::NotFound {
            format!("未找到 Claude 配置文件（{}）。请先启动 Claude Code 或创建 settings.json。", path.display())
        } else {
            format!("读取 Claude 配置文件失败：{}", err)
        }
    })?;
    if bytes.len() > MAX_SETTINGS_BYTES {
        return Err("配置文件超过 16 MiB，无法在查看窗口中完整呈现".to_string());
    }
    // A UTF-8 BOM is encoding metadata rather than visible JSON text; every other byte is
    // preserved, including whitespace, line endings and secrets.
    let body = bytes.strip_prefix(&BOM).unwrap_or(&bytes);
    String::from_utf8(body.to_vec()).map_err(|_| "配置文件不是有效的 UTF-8 文本，无法完整呈现".to_string())
}

fn read_for_injector(path: &Path) -> Result<Vec<u8>, String> {
    fs::read(path).map_err(|err| {
        if err.kind() == std::io::ErrorKind::NotFound {
            format!("未找到 Claude 配置文件（{}），请先启动 Claude Code 或创建配置文件", path.display())
        } else {
            format!("读取 Claude 配置文件失败：{}", err)
        }
    })
}

fn injector_value_in_doc(doc: &ParsedDoc, field: crate::inject::InjectorField) -> crate::inject::InjectorValue {
    use crate::inject::InjectorValue;
    use crate::inject::InjectorField;
    let Some(root) = doc.root.as_object() else { return InjectorValue::Unsupported };
    if let Some(key) = field.env_key() {
        return match find_member(root, "env") {
            None => InjectorValue::Absent,
            Some(env) => match env.value.as_object() {
                None => InjectorValue::Unsupported,
                Some(members) => match find_member(members, key) {
                    None => InjectorValue::Absent,
                    Some(m) => match m.value.as_str() {
                        Some(v) => InjectorValue::Text(v.to_string()),
                        None => InjectorValue::Unsupported,
                    },
                },
            },
        };
    }
    debug_assert_eq!(field, InjectorField::DefaultMode);
    match find_member(root, "permissions") {
        None => InjectorValue::Absent,
        Some(permissions) => match permissions.value.as_object() {
            None => InjectorValue::Unsupported,
            Some(members) => match find_member(members, "defaultMode") {
                None => InjectorValue::Absent,
                Some(m) => match m.value.as_str() {
                    Some(v) => InjectorValue::Text(v.to_string()),
                    None => InjectorValue::Unsupported,
                },
            },
        },
    }
}

/// Fresh read of the four injectable settings. Callers combine this with vault ownership
/// metadata; the live file is always authoritative for what is currently present.
pub fn inspect_injector(path: &Path) -> Result<Vec<(crate::inject::InjectorField, crate::inject::InjectorValue)>, String> {
    let bytes = read_for_injector(path)?;
    let doc = parse_settings_document(&bytes)?;
    validate_structure(&doc)?;
    Ok(crate::inject::InjectorField::ALL
        .into_iter()
        .map(|field| (field, injector_value_in_doc(&doc, field)))
        .collect())
}

/// A planned injector write. It carries the new encrypted-vault metadata snapshot so the
/// pending write-ahead record can install exactly that snapshot after a confirmed write.
pub struct InjectorWritePlan {
    pub path: PathBuf,
    pub original: Vec<u8>,
    pub replacement: Vec<u8>,
    pub changes: Vec<crate::inject::InjectorChange>,
    pub next_meta: crate::inject::InjectorMeta,
}

fn injector_conflict(field: crate::inject::InjectorField) -> String {
    let path = field.env_key().map(|k| format!("env.{k}")).unwrap_or_else(|| "permissions.defaultMode".to_string());
    format!("{path} 已被其他程序修改或删除；为保护你的配置，本次没有写入任何字段。")
}

/// Plan an explicit injector update. `selections` is the complete desired staged state.
/// Passing `None` never touches an unmanaged value: it only restores/removes fields this
/// tool owns. Existing different values need `allow_takeover`; writing bypassPermissions
/// needs `allow_bypass`. Both checks happen before any bytes or vault data are changed.
pub fn plan_injector(
    path: &Path,
    current_meta: &crate::inject::InjectorMeta,
    selections: &[(crate::inject::InjectorField, Option<String>)],
    allow_takeover: bool,
    allow_bypass: bool,
) -> Result<InjectorWritePlan, String> {
    use crate::inject::{InjectorChange, InjectorField, InjectorOwnership, InjectorValue};
    crate::inject::validate_selections(selections)?;
    current_meta.validate()?;
    let original = read_for_injector(path)?;
    let doc = parse_settings_document(&original)?;
    validate_structure(&doc)?;
    let root_initial = doc.root.as_object().ok_or_else(|| "配置文件结构错误：根节点必须是 JSON 对象".to_string())?;
    let had_env_object = matches!(find_member(root_initial, "env"), Some(m) if m.value.as_object().is_some());
    let had_permissions_object = matches!(find_member(root_initial, "permissions"), Some(m) if m.value.as_object().is_some());

    #[derive(Debug)]
    struct Action {
        field: InjectorField,
        before: Option<String>,
        after: Option<String>,
    }
    let mut actions: Vec<Action> = Vec::new();
    let mut next_meta = current_meta.clone();

    for (field, desired) in selections {
        let field = *field;
        let now = injector_value_in_doc(&doc, field);
        let owned = current_meta.owned(field).cloned();
        match desired {
            Some(target) => {
                if let Some(entry) = owned.as_ref() {
                    if now != InjectorValue::Text(entry.written.clone()) {
                        return Err(injector_conflict(field));
                    }
                    if entry.written == *target {
                        continue;
                    }
                    if field == InjectorField::DefaultMode && target == "bypassPermissions" && !allow_bypass {
                        return Err("bypassPermissions 会跳过大部分权限确认和检查，需要明确确认后才能写入。".to_string());
                    }
                    actions.push(Action { field, before: Some(entry.written.clone()), after: Some(target.clone()) });
                    if let Some(slot) = next_meta.owned_mut(field) {
                        slot.written = target.clone();
                    }
                } else {
                    match now {
                        InjectorValue::Absent => {
                            if field == InjectorField::DefaultMode && target == "bypassPermissions" && !allow_bypass {
                                return Err("bypassPermissions 会跳过大部分权限确认和检查，需要明确确认后才能写入。".to_string());
                            }
                            if field.is_env() && !had_env_object {
                                next_meta.created_env = true;
                            }
                            if field == InjectorField::DefaultMode && !had_permissions_object {
                                next_meta.created_permissions = true;
                            }
                            actions.push(Action { field, before: None, after: Some(target.clone()) });
                            next_meta.entries.push(InjectorOwnership {
                                field,
                                written: target.clone(),
                                original: None,
                            });
                        }
                        InjectorValue::Text(existing) => {
                            let same = existing == *target;
                            if !same && !allow_takeover {
                                let name = field.env_key().map(|k| format!("env.{k}")).unwrap_or_else(|| "permissions.defaultMode".to_string());
                                return Err(format!("{name} 已有其他值（{}）。接管并替换会先记住原值，但需要你明确确认。", json_quote(&existing)));
                            }
                            if field == InjectorField::DefaultMode && target == "bypassPermissions" && !allow_bypass {
                                return Err("bypassPermissions 会跳过大部分权限确认和检查，需要明确确认后才能写入。".to_string());
                            }
                            if !same {
                                actions.push(Action { field, before: Some(existing.clone()), after: Some(target.clone()) });
                            }
                            // Explicitly choosing an existing value takes ownership without rewriting
                            // the file. This makes a one-field injection actionable even when the value
                            // already matches, and remembers that exact pre-injection value for restore.
                            next_meta.entries.push(InjectorOwnership {
                                field,
                                written: target.clone(),
                                original: Some(existing),
                            });
                        }
                        InjectorValue::Unsupported => {
                            return Err(format!("{} 的现有值不是字符串，注入器不会改写它。", field.env_key().map(|k| format!("env.{k}")).unwrap_or_else(|| "permissions.defaultMode".to_string())));
                        }
                    }
                }
            }
            None => {
                let Some(entry) = owned else {
                    // Unmanaged external values, including explicit defaults, stay exactly as they are.
                    continue;
                };
                if now != InjectorValue::Text(entry.written.clone()) {
                    return Err(injector_conflict(field));
                }
                if let Some(orig) = entry.original.clone() {
                    if orig != entry.written {
                        actions.push(Action { field, before: Some(entry.written.clone()), after: Some(orig) });
                    }
                } else {
                    actions.push(Action { field, before: Some(entry.written.clone()), after: None });
                }
                next_meta.entries.retain(|e| e.field != field);
            }
        }
    }

    // A container is pruned/forgotten only when this tool created it and owns nothing inside it.
    if !next_meta.entries.iter().any(|e| e.field.is_env()) {
        next_meta.created_env = false;
    }
    if !next_meta.entries.iter().any(|e| e.field == InjectorField::DefaultMode) {
        next_meta.created_permissions = false;
    }
    next_meta.validate()?;

    let mut state = original.clone();
    for action in &actions {
        let cur = parse_settings_document(&state)?;
        let root = cur.root.as_object().ok_or_else(|| "配置文件结构错误：根节点必须是 JSON 对象".to_string())?;
        match action.after.as_deref() {
            Some(value) => {
                if let Some(key) = action.field.env_key() {
                    match find_member(root, "env") {
                        None => {
                            let env_text = format!("{}:{{{}}}", json_quote("env"), member_pair(key, value));
                            let edit = insert_members_edit(&cur.root, &[env_text])?;
                            state = apply_edits(&state, vec![edit])?;
                            next_meta.created_env = true;
                        }
                        Some(env) => {
                            let members = env.value.as_object().ok_or_else(|| "配置文件结构错误：env 必须是 JSON 对象".to_string())?;
                            if let Some(m) = find_member(members, key) {
                                if m.value.as_str() != Some(value) {
                                    state = apply_edits(&state, vec![Edit { start: m.value.start, end: m.value.end, bytes: json_quote(value).into_bytes() }])?;
                                }
                            } else {
                                let edit = insert_members_edit(&env.value, &[member_pair(key, value)])?;
                                state = apply_edits(&state, vec![edit])?;
                            }
                        }
                    }
                } else {
                    match find_member(root, "permissions") {
                        None => {
                            let perms_text = format!("{}:{{{}}}", json_quote("permissions"), member_pair("defaultMode", value));
                            let edit = insert_members_edit(&cur.root, &[perms_text])?;
                            state = apply_edits(&state, vec![edit])?;
                            next_meta.created_permissions = true;
                        }
                        Some(perms) => {
                            let members = perms.value.as_object().ok_or_else(|| "配置文件结构错误：permissions 必须是 JSON 对象".to_string())?;
                            if let Some(m) = find_member(members, "defaultMode") {
                                if m.value.as_str() != Some(value) {
                                    state = apply_edits(&state, vec![Edit { start: m.value.start, end: m.value.end, bytes: json_quote(value).into_bytes() }])?;
                                }
                            } else {
                                let edit = insert_members_edit(&perms.value, &[member_pair("defaultMode", value)])?;
                                state = apply_edits(&state, vec![edit])?;
                            }
                        }
                    }
                }
            }
            None => {
                if let Some(key) = action.field.env_key() {
                    let env = env_object_node(&cur).ok_or_else(|| injector_conflict(action.field))?;
                    let members = env.as_object().ok_or_else(|| "配置文件结构错误：env 必须是 JSON 对象".to_string())?;
                    let idx = members.iter().position(|m| m.key == key).ok_or_else(|| injector_conflict(action.field))?;
                    let edit = if members.len() == 1 && current_meta.created_env && !next_meta.entries.iter().any(|e| e.field.is_env()) {
                        let root_idx = root.iter().position(|m| m.key == "env").ok_or_else(|| injector_conflict(action.field))?;
                        delete_member_edit(root, root_idx)?
                    } else {
                        delete_member_edit(members, idx)?
                    };
                    state = apply_edits(&state, vec![edit])?;
                } else {
                    let perms = find_member(root, "permissions").map(|m| &m.value).ok_or_else(|| injector_conflict(action.field))?;
                    let members = perms.as_object().ok_or_else(|| "配置文件结构错误：permissions 必须是 JSON 对象".to_string())?;
                    let idx = members.iter().position(|m| m.key == "defaultMode").ok_or_else(|| injector_conflict(action.field))?;
                    let edit = if members.len() == 1 && current_meta.created_permissions && !next_meta.entries.iter().any(|e| e.field == InjectorField::DefaultMode) {
                        let root_idx = root.iter().position(|m| m.key == "permissions").ok_or_else(|| injector_conflict(action.field))?;
                        delete_member_edit(root, root_idx)?
                    } else {
                        delete_member_edit(members, idx)?
                    };
                    state = apply_edits(&state, vec![edit])?;
                }
            }
        }
    }

    let check = parse_settings_document(&state).map_err(|e| format!("内部错误：注入后的配置无法解析（{e}）"))?;
    validate_structure(&check)?;
    // Confirm the planned result really contains every requested value and no stale managed field.
    for (field, desired) in selections {
        let expect = match desired {
            Some(v) => InjectorValue::Text(v.clone()),
            None => match next_meta.owned(*field) {
                Some(e) => e.original.as_ref().map(|v| InjectorValue::Text(v.clone())).unwrap_or(InjectorValue::Absent),
                None => injector_value_in_doc(&check, *field),
            },
        };
        if injector_value_in_doc(&check, *field) != expect {
            return Err("内部错误：注入结果与请求不一致，已取消写入".to_string());
        }
    }

    let changes = actions.into_iter().filter_map(|a| {
        if a.before == a.after { None } else { Some(InjectorChange { field: a.field, before: a.before, after: a.after }) }
    }).collect();
    Ok(InjectorWritePlan { path: path.to_path_buf(), original, replacement: state, changes, next_meta })
}

/// Apply an injector plan using the same byte recheck and atomic replacement as provider writes.
pub fn apply_injector_plan(plan: &InjectorWritePlan) -> Result<(), String> {
    apply_replacement(&plan.path, &plan.original, &plan.replacement)
}

/// Compare actual live values with a pending injector write's Before/After pairs. Any
/// non-string or third value makes the operation Mixed, which keeps pending and blocks writes.
pub fn locate_injector(path: &Path, changes: &[crate::inject::InjectorChange]) -> Result<ChangePosition, String> {
    use crate::inject::InjectorValue;
    if changes.is_empty() {
        return Ok(ChangePosition::Mixed);
    }
    let bytes = read_for_injector(path)?;
    let doc = parse_settings_document(&bytes)?;
    let mut all_after = true;
    let mut all_before = true;
    for change in changes {
        let now = injector_value_in_doc(&doc, change.field);
        let matches = |expected: &Option<String>| match expected {
            Some(v) => now == InjectorValue::Text(v.clone()),
            None => now == InjectorValue::Absent,
        };
        if !matches(&change.after) { all_after = false; }
        if !matches(&change.before) { all_before = false; }
    }
    if all_after {
        Ok(ChangePosition::After)
    } else if all_before {
        Ok(ChangePosition::Before)
    } else {
        Ok(ChangePosition::Mixed)
    }
}

// ---------------------------------------------------------------------------
// plan_rollback / locate_record
// ---------------------------------------------------------------------------

fn conflict_error(env_key: &str) -> String {
    format!("配置已被其他程序修改，无法安全撤销：{}", env_key)
}

fn read_for_rollback(path: &Path) -> Result<Vec<u8>, String> {
    fs::read(path).map_err(|err| {
        if err.kind() == std::io::ErrorKind::NotFound {
            format!("未找到 Claude 配置文件（{}），无法撤销", path.display())
        } else {
            format!("读取 Claude 配置文件失败：{}", err)
        }
    })
}

/// Whether a live env value matches one side of a switch record. A hot key whose recorded
/// value is `None` may still be an empty-string tombstone awaiting its conditional sweep.
fn value_matches_record(key: &str, current: Option<&str>, expected: Option<&str>) -> bool {
    current == expected
        || (expected.is_none() && current == Some("") && is_hot_unset_key(key))
}

pub fn plan_rollback(path: &Path, record: &SwitchRecord) -> Result<WritePlan, String> {
    plan_rollback_inner(path, record, false)
}

/// Rollback while Claude Code is running: newly added hot keys are tombstoned (`""`) rather
/// than deleted so the live process sees the unset. The caller owns the delayed sweep.
pub fn plan_rollback_with_tombstones(path: &Path, record: &SwitchRecord) -> Result<WritePlan, String> {
    plan_rollback_inner(path, record, true)
}

fn plan_rollback_inner(
    path: &Path,
    record: &SwitchRecord,
    tombstone_mode: bool,
) -> Result<WritePlan, String> {
    if record.changes.is_empty() {
        return Err("切换记录为空，无法撤销".to_string());
    }
    let mut seen: HashSet<&str> = HashSet::new();
    for change in &record.changes {
        if change.before == change.after {
            return Err(format!("切换记录无效：{} 的前后值相同", change.env_key));
        }
        if !is_whitelist_key(&change.env_key) {
            return Err(format!("切换记录包含不支持的配置项：{}", change.env_key));
        }
        if !seen.insert(change.env_key.as_str()) {
            return Err(format!("切换记录包含重复的配置项：{}", change.env_key));
        }
    }

    let original = read_for_rollback(path)?;
    let doc = parse_settings_document(&original)?;

    let env_node = env_object_node(&doc);
    if let Some(node) = env_node {
        if node.as_object().is_none() {
            return Err(conflict_error(&record.changes[0].env_key));
        }
    }
    let env_members: Option<&[JMember]> = env_node.and_then(|n| n.as_object());

    // 先全量验证：每一项当前值必须精确等于 after，否则整体拒绝。
    for change in &record.changes {
        let cur: Option<String> = match env_members {
            None => None,
            Some(members) => match find_member(members, &change.env_key) {
                None => None,
                Some(m) => match m.value.as_str() {
                    Some(v) => Some(v.to_string()),
                    None => return Err(conflict_error(&change.env_key)),
                },
            },
        };
        if !value_matches_record(&change.env_key, cur.as_deref(), change.after.as_deref()) {
            return Err(conflict_error(&change.env_key));
        }
    }

    let mut state = original.clone();
    let mut tombstones: Vec<String> = Vec::new();

    for change in &record.changes {
        match &change.before {
            Some(target) => {
                let cur_doc = parse_settings_document(&state)?;
                let cur_env = env_object_node(&cur_doc)
                    .ok_or_else(|| conflict_error(&change.env_key))?;
                let members = cur_env
                    .as_object()
                    .ok_or_else(|| conflict_error(&change.env_key))?;
                if let Some(m) = find_member(members, &change.env_key) {
                    if m.value.as_str() != Some(target.as_str()) {
                        state = apply_edits(
                            &state,
                            vec![Edit {
                                start: m.value.start,
                                end: m.value.end,
                                bytes: json_quote(target).into_bytes(),
                            }],
                        )?;
                    }
                } else {
                    // 这项之前被删除（after=None），现在写回 before。
                    let pair = member_pair(&change.env_key, target);
                    let edit = insert_members_edit(cur_env, &[pair])?;
                    state = apply_edits(&state, vec![edit])?;
                }
            }
            None => {
                // before=None：这项是当时新增的，撤销即删除。
                let cur_doc = parse_settings_document(&state)?;
                if let Some(cur_env) = env_object_node(&cur_doc) {
                    let members = cur_env
                        .as_object()
                        .ok_or_else(|| conflict_error(&change.env_key))?;
                    if let Some(idx) = members.iter().position(|m| m.key == change.env_key) {
                        let member = &members[idx];
                        if tombstone_mode && is_hot_unset_key(&change.env_key) {
                            tombstones.push(change.env_key.clone());
                            if member.value.as_str() != Some("") {
                                let edit = Edit {
                                    start: member.value.start,
                                    end: member.value.end,
                                    bytes: b"\"\"".to_vec(),
                                };
                                state = apply_edits(&state, vec![edit])?;
                            }
                        } else {
                            let edit = delete_member_edit(members, idx)?;
                            state = apply_edits(&state, vec![edit])?;
                        }
                    }
                }
            }
        }
    }

    let check = parse_settings_document(&state)
        .map_err(|e| format!("内部错误：撤销后的配置无法解析（{}）", e))?;
    validate_structure(&check)?;

    Ok(WritePlan {
        path: path.to_path_buf(),
        original,
        replacement: state,
        changes: record.changes.clone(),
        tombstones,
    })
}

pub fn locate_record(path: &Path, changes: &[FieldChange]) -> Result<ChangePosition, String> {
    let bytes = fs::read(path).map_err(|err| {
        if err.kind() == std::io::ErrorKind::NotFound {
            format!("未找到 Claude 配置文件（{}）", path.display())
        } else {
            format!("读取 Claude 配置文件失败：{}", err)
        }
    })?;
    let doc = parse_settings_document(&bytes)?;

    let env_node = env_object_node(&doc);
    let env_members: Option<&[JMember]> = match env_node {
        None => None,
        Some(node) => Some(
            node.as_object()
                .ok_or_else(|| "配置文件结构错误：env 必须是 JSON 对象".to_string())?,
        ),
    };
    if changes.is_empty() {
        return Ok(ChangePosition::Mixed);
    }

    let mut all_after = true;
    let mut all_before = true;
    for change in changes {
        let cur: Option<String> = match env_members {
            None => None,
            Some(members) => match find_member(members, &change.env_key) {
                None => None,
                Some(m) => Some(
                    m.value
                        .as_str()
                        .ok_or_else(|| {
                            format!("配置文件结构错误：env.{} 不是字符串", change.env_key)
                        })?
                        .to_string(),
                ),
            },
        };
        if !value_matches_record(&change.env_key, cur.as_deref(), change.after.as_deref()) {
            all_after = false;
        }
        if !value_matches_record(&change.env_key, cur.as_deref(), change.before.as_deref()) {
            all_before = false;
        }
    }

    if all_after {
        Ok(ChangePosition::After)
    } else if all_before {
        Ok(ChangePosition::Before)
    } else {
        Ok(ChangePosition::Mixed)
    }
}

// ---------------------------------------------------------------------------
// apply_plan
// ---------------------------------------------------------------------------

static TEMP_SEQ: AtomicU64 = AtomicU64::new(0);

fn temp_candidate(path: &Path) -> PathBuf {
    let seq = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let fname = path
        .file_name()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| "settings.json".to_string());
    path.with_file_name(format!(
        ".{}.cs-{}-{:x}-{:x}.tmp",
        fname,
        std::process::id(),
        nanos,
        seq
    ))
}

fn reject_reparse_target(path: &Path) -> Result<(), String> {
    let md = fs::symlink_metadata(path)
        .map_err(|err| format!("无法检查 Claude 配置文件：{}", err))?;
    if md.file_type().is_symlink() {
        return Err("拒绝写入符号链接或重解析点目标".to_string());
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if md.file_attributes() & 0x400 != 0 {
            return Err("拒绝写入符号链接或重解析点目标".to_string());
        }
    }
    Ok(())
}

pub fn apply_plan(plan: &WritePlan) -> Result<(), String> {
    if plan.is_noop() {
        let current = fs::read(&plan.path).map_err(|err| {
            if err.kind() == std::io::ErrorKind::NotFound {
                format!("未找到 Claude 配置文件（{}），无法应用修改", plan.path.display())
            } else {
                format!("读取 Claude 配置文件失败：{}", err)
            }
        })?;
        if current != plan.original {
            return Err("配置文件在计划生成后发生变化，已取消写入".to_string());
        }
        return Ok(());
    }
    apply_replacement(&plan.path, &plan.original, &plan.replacement)
}

/// Of `keys`, report which hot env keys currently hold exactly the empty-string placeholder.
/// Used by crash recovery to decide which deletions still need a persisted grace period.
pub fn empty_hot_env_keys(path: &Path, keys: &[String]) -> Result<Vec<String>, String> {
    let bytes = fs::read(path).map_err(|err| format!("读取 Claude 配置文件失败：{err}"))?;
    let doc = parse_settings_document(&bytes)?;
    validate_structure(&doc)?;
    let Some(env) = env_object_node(&doc) else {
        return Ok(Vec::new());
    };
    let members = env
        .as_object()
        .ok_or_else(|| "配置文件结构错误：env 必须是 JSON 对象".to_string())?;
    Ok(keys
        .iter()
        .filter(|key| {
            is_hot_unset_key(key)
                && find_member(members, key).and_then(|m| m.value.as_str()) == Some("")
        })
        .cloned()
        .collect())
}

/// Remove only those tombstoned env keys whose live value is still exactly `""`. Keys already
/// absent or changed to any real value (including non-strings) are left untouched. Returns the
/// keys that no longer need tracking (removed now or overwritten by someone else). A CAS/IO
/// failure returns Err and leaves the whole list persisted for a later retry.
pub fn finish_tombstones(path: &Path, keys: &[String]) -> Result<Vec<String>, String> {
    if keys.is_empty() {
        return Ok(Vec::new());
    }
    for key in keys {
        if !is_hot_unset_key(key) {
            return Err("内部错误：墓碑字段不在允许清理的范围内".to_string());
        }
    }
    let original = fs::read(path).map_err(|err| {
        if err.kind() == std::io::ErrorKind::NotFound {
            format!("清理环境变量占位失败：未找到 Claude 配置文件（{}）", path.display())
        } else {
            format!("清理环境变量占位失败：{}", err)
        }
    })?;
    let initial = parse_settings_document(&original)?;
    validate_structure(&initial)?;
    if env_object_node(&initial).is_none() {
        return Ok(keys.to_vec());
    }
    let mut state = original.clone();
    let mut completed: Vec<String> = Vec::new();
    for key in keys {
        let doc = parse_settings_document(&state)?;
        validate_structure(&doc)?;
        let Some(env) = env_object_node(&doc) else {
            completed.push(key.clone());
            continue;
        };
        let members = env
            .as_object()
            .ok_or_else(|| "配置文件结构错误：env 必须是 JSON 对象".to_string())?;
        let Some(idx) = members.iter().position(|m| m.key == *key) else {
            completed.push(key.clone());
            continue;
        };
        if members[idx].value.as_str() != Some("") {
            // The user (or another tool) wrote a real value during the grace period.
            completed.push(key.clone());
            continue;
        }
        let edit = delete_member_edit(members, idx)?;
        state = apply_edits(&state, vec![edit])?;
        completed.push(key.clone());
    }
    let check = parse_settings_document(&state)
        .map_err(|e| format!("内部错误：墓碑清理后的配置无法解析（{}）", e))?;
    validate_structure(&check)?;
    if state != original {
        apply_replacement(path, &original, &state)?;
    }
    Ok(completed)
}

/// Atomically replace a settings file only if it still matches the bytes a plan was built
/// from. Shared by provider switching and the guarded settings injector.
fn apply_replacement(path: &Path, original: &[u8], replacement: &[u8]) -> Result<(), String> {
    let current = fs::read(path).map_err(|err| {
        if err.kind() == std::io::ErrorKind::NotFound {
            format!("未找到 Claude 配置文件（{}），无法应用修改", path.display())
        } else {
            format!("读取 Claude 配置文件失败：{}", err)
        }
    })?;
    if current != original {
        return Err("配置文件在计划生成后发生变化，已取消写入".to_string());
    }
    if original == replacement {
        return Ok(());
    }
    reject_reparse_target(path)?;

    let mut temp: Option<PathBuf> = None;
    for _ in 0..8 {
        let candidate = temp_candidate(path);
        match OpenOptions::new().write(true).create_new(true).open(&candidate) {
            Ok(mut f) => {
                let write_res = f
                    .write_all(replacement)
                    .and_then(|_| f.sync_all());
                drop(f);
                if let Err(err) = write_res {
                    let _ = fs::remove_file(&candidate);
                    return Err(format!("写入临时文件失败：{}", err));
                }
                temp = Some(candidate);
                break;
            }
            Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(err) => return Err(format!("无法创建临时文件：{}", err)),
        }
    }
    let Some(tmp) = temp else {
        return Err("无法创建临时文件：重试次数用尽".to_string());
    };

    // 替换前再校验一次原始字节，避免计划生成后被其他程序改动。
    let now = match fs::read(path) {
        Ok(v) => v,
        Err(err) => {
            let _ = fs::remove_file(&tmp);
            return Err(format!("重新读取 Claude 配置文件失败：{}", err));
        }
    };
    if now != original {
        let _ = fs::remove_file(&tmp);
        return Err("配置文件在计划生成后发生变化，已取消写入".to_string());
    }

    if let Err(err) = fs::rename(&tmp, path) {
        let _ = fs::remove_file(&tmp);
        return Err(format!("原子替换配置文件失败：{}", err));
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// Claude Code API Key 信任（~/.claude.json）
// ---------------------------------------------------------------------------

/// 预批准 API Key 的结果。密钥过短时跳过，不视为错误。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum KeyTrustResult {
    Approved,
    AlreadyApproved,
    SkippedShortKey,
}

const TRUST_BAD_DOCUMENT: &str = "Claude Code 配置文件格式不符合预期";

/// Claude Code 用 Key 的最后 20 个字符作为信任条目标识；不足 20 个字符无法计算。
pub fn key_trust_suffix(api_key: &str) -> Option<String> {
    let chars: Vec<char> = api_key.chars().collect();
    if chars.len() < 20 {
        return None;
    }
    Some(chars[chars.len() - 20..].iter().collect())
}

/// 删除数组中指定下标元素的字节区间编辑（保留其余元素的原始字节）。
fn array_remove_edits(nodes: &[JNode], remove: &[usize]) -> Vec<Edit> {
    let mut edits = Vec::new();
    if remove.is_empty() {
        return edits;
    }
    if remove.len() == nodes.len() {
        if let (Some(first), Some(last)) = (nodes.first(), nodes.last()) {
            edits.push(Edit { start: first.start, end: last.end, bytes: Vec::new() });
        }
        return edits;
    }
    let mut i = 0;
    while i < remove.len() {
        let mut j = i;
        while j + 1 < remove.len() && remove[j + 1] == remove[j] + 1 {
            j += 1;
        }
        let first_idx = remove[i];
        let last_idx = remove[j];
        if first_idx == 0 {
            // 从开头删除：去掉首个元素到下一个保留元素之前（含逗号与空白）。
            edits.push(Edit {
                start: nodes[0].start,
                end: nodes[last_idx + 1].start,
                bytes: Vec::new(),
            });
        } else {
            // 从上一个保留元素的结尾删到最后一个被删元素结尾（含其前面的逗号）。
            edits.push(Edit {
                start: nodes[first_idx - 1].end,
                end: nodes[last_idx].end,
                bytes: Vec::new(),
            });
        }
        i = j + 1;
    }
    edits
}

/// 只修改 `customApiKeyResponses`，保留其余字段（包括缩进、键顺序、BOM 与换行）原样。
/// 返回修改后的字节与是否发生变化。
fn modify_trust_document(original: &[u8], suffix: &str) -> Result<(Vec<u8>, bool), String> {
    let doc = parse_json_document(original).map_err(|_| TRUST_BAD_DOCUMENT.to_string())?;
    let root_members = doc.root.as_object().ok_or_else(|| TRUST_BAD_DOCUMENT.to_string())?;
    if find_member(root_members, "customApiKeyResponses").is_none() {
        let text = format!(
            "{}:{{\"approved\":[{}]}}",
            json_quote("customApiKeyResponses"),
            json_quote(suffix)
        );
        let edit = insert_members_edit(&doc.root, &[text])?;
        let state = apply_edits(original, vec![edit])?;
        return Ok((state, true));
    }

    let mut state = original.to_vec();
    let mut changed = false;

    // 阶段 1：确保 approved 数组包含后缀。
    {
        let doc1 = parse_json_document(&state).map_err(|_| TRUST_BAD_DOCUMENT.to_string())?;
        let root1 = doc1.root.as_object().ok_or_else(|| TRUST_BAD_DOCUMENT.to_string())?;
        let responses = find_member(root1, "customApiKeyResponses")
            .ok_or_else(|| TRUST_BAD_DOCUMENT.to_string())?;
        let response_members = responses
            .value
            .as_object()
            .ok_or_else(|| TRUST_BAD_DOCUMENT.to_string())?;
        match find_member(response_members, "approved") {
            None => {
                let text = format!("{}:[{}]", json_quote("approved"), json_quote(suffix));
                let edit = insert_members_edit(&responses.value, &[text])?;
                state = apply_edits(&state, vec![edit])?;
                changed = true;
            }
            Some(member) => {
                let JKind::Array(nodes) = &member.value.kind else {
                    return Err(TRUST_BAD_DOCUMENT.to_string());
                };
                if !nodes.iter().any(|node| node.as_str() == Some(suffix)) {
                    let edit = match nodes.last() {
                        Some(last) => Edit {
                            start: last.end,
                            end: last.end,
                            bytes: format!(",{}", json_quote(suffix)).into_bytes(),
                        },
                        None => Edit {
                            start: member.value.start + 1,
                            end: member.value.start + 1,
                            bytes: json_quote(suffix).into_bytes(),
                        },
                    };
                    state = apply_edits(&state, vec![edit])?;
                    changed = true;
                }
            }
        }
    }

    // 阶段 2：从 rejected 中移除后缀（若存在）。
    {
        let doc2 = parse_json_document(&state).map_err(|_| TRUST_BAD_DOCUMENT.to_string())?;
        let root2 = doc2.root.as_object().ok_or_else(|| TRUST_BAD_DOCUMENT.to_string())?;
        let responses = find_member(root2, "customApiKeyResponses")
            .ok_or_else(|| TRUST_BAD_DOCUMENT.to_string())?;
        let response_members = responses
            .value
            .as_object()
            .ok_or_else(|| TRUST_BAD_DOCUMENT.to_string())?;
        if let Some(member) = find_member(response_members, "rejected") {
            let JKind::Array(nodes) = &member.value.kind else {
                return Err(TRUST_BAD_DOCUMENT.to_string());
            };
            let remove: Vec<usize> = nodes
                .iter()
                .enumerate()
                .filter(|(_, node)| node.as_str() == Some(suffix))
                .map(|(idx, _)| idx)
                .collect();
            if !remove.is_empty() {
                let edits = array_remove_edits(nodes, &remove);
                state = apply_edits(&state, edits)?;
                changed = true;
            }
        }
    }

    // 最终自校验：结果必须仍是合法 JSON 对象。
    let check = parse_json_document(&state).map_err(|_| TRUST_BAD_DOCUMENT.to_string())?;
    if check.root.as_object().is_none() {
        return Err(TRUST_BAD_DOCUMENT.to_string());
    }
    Ok((state, changed))
}

fn write_trust_document_atomic(
    path: &Path,
    bytes: &[u8],
    original: Option<&[u8]>,
) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent)
                .map_err(|err| format!("无法创建 Claude Code 配置目录：{err}"))?;
        }
    }

    let mut temp: Option<PathBuf> = None;
    for _ in 0..8 {
        let candidate = temp_candidate(path);
        let mut options = OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        match options.open(&candidate) {
            Ok(mut f) => {
                let write_res = f.write_all(bytes).and_then(|_| f.sync_all());
                drop(f);
                if let Err(err) = write_res {
                    let _ = fs::remove_file(&candidate);
                    return Err(format!("写入 Claude Code 临时文件失败：{err}"));
                }
                temp = Some(candidate);
                break;
            }
            Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(err) => return Err(format!("无法创建 Claude Code 临时文件：{err}")),
        }
    }
    let Some(tmp) = temp else {
        return Err("无法创建 Claude Code 临时文件：重试次数用尽".to_string());
    };

    // Unix 上保留已有文件的权限位，绝不放宽；新文件以 0600 创建。
    #[cfg(unix)]
    if original.is_some() {
        use std::os::unix::fs::PermissionsExt;
        let mode = match fs::metadata(path) {
            Ok(meta) => meta.permissions().mode() & 0o7777,
            Err(err) => {
                let _ = fs::remove_file(&tmp);
                return Err(format!("无法读取 Claude Code 配置文件权限：{err}"));
            }
        };
        if let Err(err) = fs::set_permissions(&tmp, fs::Permissions::from_mode(mode)) {
            let _ = fs::remove_file(&tmp);
            return Err(format!("无法设置 Claude Code 临时文件权限：{err}"));
        }
    }

    // 替换前再确认原文件内容未被其他程序改动。
    if let Some(original) = original {
        match fs::read(path) {
            Ok(now) if now == original => {}
            Ok(_) => {
                let _ = fs::remove_file(&tmp);
                return Err("Claude Code 配置文件在处理期间发生变化，已跳过写入".to_string());
            }
            Err(err) => {
                let _ = fs::remove_file(&tmp);
                return Err(format!("重新读取 Claude Code 配置文件失败：{err}"));
            }
        }
    }

    if let Err(err) = fs::rename(&tmp, path) {
        let _ = fs::remove_file(&tmp);
        return Err(format!("原子替换 Claude Code 配置文件失败：{err}"));
    }
    Ok(())
}

/// best-effort 预批准：把 `api_key` 最后 20 个字符加入 Claude Code 的 approved 列表，
/// 并从 rejected 中移除。任何失败都只返回脱敏原因（不含 Key 或文件内容），由调用方记日志。
pub fn approve_claude_api_key(path: &Path, api_key: &str) -> Result<KeyTrustResult, String> {
    let Some(suffix) = key_trust_suffix(api_key) else {
        return Ok(KeyTrustResult::SkippedShortKey);
    };

    let existed = match fs::symlink_metadata(path) {
        Ok(_) => {
            reject_reparse_target(path)?;
            true
        }
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => false,
        Err(err) => return Err(format!("无法检查 Claude Code 配置文件：{err}")),
    };
    let original = if existed {
        Some(fs::read(path).map_err(|err| format!("读取 Claude Code 配置文件失败：{err}"))?)
    } else {
        None
    };
    let (state, changed) = modify_trust_document(original.as_deref().unwrap_or(b"{}"), &suffix)?;
    if !changed {
        return Ok(KeyTrustResult::AlreadyApproved);
    }
    write_trust_document_atomic(path, &state, original.as_deref())?;
    Ok(KeyTrustResult::Approved)
}

// ---------------------------------------------------------------------------
// tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicUsize;

    static TEST_SEQ: AtomicUsize = AtomicUsize::new(0);

    struct TestDir {
        path: PathBuf,
    }

    impl TestDir {
        fn new(tag: &str) -> Self {
            let n = TEST_SEQ.fetch_add(1, Ordering::Relaxed);
            let path = std::env::temp_dir().join(format!(
                "claude-switch-settings-test-{}-{}-{}",
                std::process::id(),
                n,
                tag
            ));
            fs::create_dir_all(&path).unwrap();
            Self { path }
        }

        fn file(&self) -> PathBuf {
            self.path.join("settings.json")
        }

        fn write(&self, bytes: &[u8]) -> PathBuf {
            let p = self.file();
            fs::write(&p, bytes).unwrap();
            p
        }
    }

    impl Drop for TestDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.path);
        }
    }

    fn entries(dir: &TestDir) -> Vec<String> {
        fs::read_dir(&dir.path)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect()
    }

    fn bearer_target() -> ApplyTarget {
        ApplyTarget {
            base_url: "https://new.example.com/api/".to_string(),
            auth: AuthMode::Bearer,
            api_key: "new-token-xyz-789".to_string(),
            model: "claude-new-model".to_string(),
            max_context_tokens: None,
            remove_owned_context_value: None,
            max_output_tokens: None,
            remove_owned_output_value: None,
        }
    }

    fn tuples(changes: &[FieldChange]) -> Vec<(String, Option<String>, Option<String>)> {
        changes
            .iter()
            .map(|c| (c.env_key.clone(), c.before.clone(), c.after.clone()))
            .collect()
    }

    fn has_phrase(checks: &[ConfigCheck], phrase: &str) -> bool {
        checks
            .iter()
            .any(|c| c.title.contains(phrase) || c.detail.contains(phrase))
    }

    fn all_check_text(checks: &[ConfigCheck]) -> String {
        checks
            .iter()
            .map(|c| format!("{} {}", c.title, c.detail))
            .collect::<Vec<_>>()
            .join("\n")
    }

    // ---- inspect -------------------------------------------------------

    #[test]
    fn inspect_missing_file_is_not_an_error_but_has_error_check() {
        let dir = TestDir::new("missing");
        let path = dir.file();
        let r = inspect_settings(&path);
        assert!(!r.exists);
        assert!(r.detected.is_none());
        assert!(r.error.is_none());
        assert!(r.checks.iter().any(|c| c.level == CheckLevel::Error));
        assert!(r.path == path);
        assert!(!path.exists());
    }

    #[test]
    fn inspect_typical_config_and_checks() {
        let dir = TestDir::new("typical");
        let body = r#"{
  "env": {
    "ANTHROPIC_AUTH_TOKEN": "sk-test-auth-token-0001",
    "ANTHROPIC_BASE_URL": "https://api.example.com/anthropic",
    "ANTHROPIC_MODEL": "claude-sonnet-4-5",
    "ANTHROPIC_DEFAULT_SONNET_MODEL": "claude-sonnet-4-5",
    "CLAUDE_CODE_SUBAGENT_MODEL": "claude-haiku-4-5",
    "ANTHROPIC_SMALL_FAST_MODEL": "claude-haiku-4-5",
    "SOME_NUMBER": 42
  },
  "model": "claude-top-level",
  "permissions": {"allow": ["Bash(ls:*)"]},
  "hooks": {"PreToolUse": []},
  "enabledPlugins": {"foo@bar": true}
}"#;
        let path = dir.write(body.as_bytes());
        let r = inspect_settings(&path);
        assert!(r.exists);
        assert!(r.error.is_none());
        let d = r.detected.as_ref().unwrap();
        assert_eq!(d.file_path, path);
        assert_eq!(d.base_url.as_deref(), Some("https://api.example.com/anthropic"));
        assert_eq!(d.auth_token.as_deref(), Some("sk-test-auth-token-0001"));
        assert!(d.api_key.is_none());
        assert_eq!(d.primary_model.as_deref(), Some("claude-sonnet-4-5"));
        assert_eq!(d.top_level_model.as_deref(), Some("claude-top-level"));
        assert_eq!(
            d.slot_models,
            vec![
                ModelField { key: "ANTHROPIC_DEFAULT_SONNET_MODEL".into(), value: "claude-sonnet-4-5".into() },
                ModelField { key: "CLAUDE_CODE_SUBAGENT_MODEL".into(), value: "claude-haiku-4-5".into() },
                ModelField { key: "ANTHROPIC_SMALL_FAST_MODEL".into(), value: "claude-haiku-4-5".into() },
            ]
        );
        // Legacy small/fast is now a recognized (conditionally synchronized) slot, not an unknown key.
        assert!(d.other_env_model_keys.is_empty());

        assert!(r.checks.iter().any(|c| c.level == CheckLevel::Ok && c.title.contains("解析")));
        assert!(has_phrase(&r.checks, "ANTHROPIC_BASE_URL 有效"));
        assert!(has_phrase(&r.checks, "ANTHROPIC_AUTH_TOKEN"));
        assert!(has_phrase(&r.checks, "顶层 model"));
        assert!(has_phrase(&r.checks, "ANTHROPIC_SMALL_FAST_MODEL"));
        assert!(has_phrase(&r.checks, "统一为所选主模型"));
        let text = all_check_text(&r.checks);
        assert!(!text.contains("sk-test-auth-token-0001"), "checks 不得含明文 Key");
        assert!(text.contains(&mask_key("sk-test-auth-token-0001")));
    }

    #[test]
    fn inspect_debug_redacts_secrets() {
        let dir = TestDir::new("debug-redact");
        let body = r#"{"env":{"ANTHROPIC_BASE_URL":"https://api.example.com","ANTHROPIC_AUTH_TOKEN":"sk-debug-auth-token-0001","ANTHROPIC_API_KEY":"sk-debug-api-key-0002","ANTHROPIC_MODEL":"m"}}"#;
        let path = dir.write(body.as_bytes());
        let r = inspect_settings(&path);
        let d = r.detected.unwrap();
        let dbg = format!("{:?}", d);
        assert!(dbg.contains("DetectedConfig"));
        assert!(!dbg.contains("sk-debug-auth-token-0001"));
        assert!(!dbg.contains("sk-debug-api-key-0002"));
        assert!(dbg.contains("****"));

        // 两个认证键同时存在 -> Warning；无明文。
        assert!(r.checks.iter().any(|c| c.level == CheckLevel::Warning && c.title.contains("两个认证键")));
        let text = all_check_text(&r.checks);
        assert!(!text.contains("sk-debug-auth-token-0001"));
        assert!(!text.contains("sk-debug-api-key-0002"));
    }

    #[test]
    fn inspect_missing_fields_still_detected_some_with_error_checks() {
        let dir = TestDir::new("partial");
        let path = dir.write(br#"{"env": {}}"#);
        let r = inspect_settings(&path);
        assert!(r.exists);
        assert!(r.error.is_none());
        let d = r.detected.as_ref().unwrap();
        assert!(d.base_url.is_none());
        assert!(d.auth_token.is_none());
        assert!(d.primary_model.is_none());
        assert!(r.checks.iter().any(|c| c.level == CheckLevel::Error && c.title.contains("BASE_URL")));
        assert!(r.checks.iter().any(|c| c.level == CheckLevel::Error && c.title.contains("认证键")));
        assert!(r.checks.iter().any(|c| c.level == CheckLevel::Warning && c.title.contains("ANTHROPIC_MODEL")));

        // env 都没有（但根合法）同样 detected=Some。
        let path2 = dir.path.join("no-env.json");
        fs::write(&path2, br#"{"permissions":{}}"#).unwrap();
        let r2 = inspect_settings(&path2);
        assert!(r2.error.is_none());
        assert!(r2.detected.is_some());
    }

    #[test]
    fn inspect_bom_is_accepted() {
        let dir = TestDir::new("bom");
        let mut b = Vec::from(BOM);
        b.extend_from_slice(br#"{"env":{"ANTHROPIC_BASE_URL":"https://api.example.com","ANTHROPIC_AUTH_TOKEN":"sk-bom-token-0123456789","ANTHROPIC_MODEL":"m"}}"#);
        let path = dir.write(&b);
        let r = inspect_settings(&path);
        assert!(r.error.is_none());
        assert!(r.detected.is_some());
        assert_eq!(fs::read(&path).unwrap(), b, "inspect 不得改文件");
    }

    #[test]
    fn inspect_rejects_invalid_documents() {
        let dir = TestDir::new("invalid-docs");
        let cases: Vec<(&str, Vec<u8>)> = vec![
            ("not json", b"not json".to_vec()),
            ("empty", b"".to_vec()),
            ("trailing comma", br#"{"env": {"ANTHROPIC_BASE_URL": "a",}}"#.to_vec()),
            ("comment", br#"{"env": {}} // trailing"#.to_vec()),
            ("root array", br#"[1,2]"#.to_vec()),
            ("env not object", br#"{"env": [], "x": 1}"#.to_vec()),
            ("whitelist non-string", br#"{"env": {"ANTHROPIC_MODEL": 7}}"#.to_vec()),
            ("top model non-string", br#"{"env": {}, "model": 5}"#.to_vec()),
            ("dup env key", br#"{"env": {"ANTHROPIC_MODEL": "a", "ANTHROPIC_MODEL": "b"}}"#.to_vec()),
            ("dup root key", br#"{"env": {}, "env": {}}"#.to_vec()),
            ("invalid utf8", vec![b'{', 0xFF, b'}']),
            ("bad escape", br#"{"env": {"ANTHROPIC_MODEL": "a\q"}}"#.to_vec()),
            ("unclosed", br#"{"env": {}"#.to_vec()),
        ];
        for (name, body) in cases {
            let p = dir.path.join(format!("{}.json", name.replace(' ', "-")));
            fs::write(&p, &body).unwrap();
            let r = inspect_settings(&p);
            assert!(r.exists, "{name}: exists");
            assert!(r.detected.is_none(), "{name}: detected none ({}:{:?})", name, r.error);
            assert!(r.error.is_some(), "{name}: error present");
            assert!(r.checks.iter().any(|c| c.level == CheckLevel::Error), "{name}: has error check");
        }
    }

    #[cfg(windows)]
    #[test]
    fn default_settings_path_points_to_userprofile() {
        if let Some(profile) = std::env::var_os("USERPROFILE") {
            let p = default_settings_path().unwrap();
            assert_eq!(p, PathBuf::from(profile).join(".claude").join("settings.json"));
        }
        if let Ok(p) = default_settings_path() {
            assert_eq!(p.file_name().unwrap(), "settings.json");
            assert_eq!(p.parent().unwrap().file_name().unwrap(), ".claude");
        }
    }

    #[cfg(not(windows))]
    #[test]
    fn unix_default_settings_path_uses_home_and_requires_it() {
        let home = std::ffi::OsStr::new("/tmp/claude-switch-home-test");
        assert_eq!(
            unix_settings_path(Some(home)).unwrap(),
            PathBuf::from("/tmp/claude-switch-home-test/.claude/settings.json")
        );
        assert!(unix_settings_path(Some(std::ffi::OsStr::new(""))).is_none());
        assert!(unix_settings_path(None).is_none());
        if let Some(actual_home) = std::env::var_os("HOME").filter(|v| !v.is_empty()) {
            let p = default_settings_path().unwrap();
            assert_eq!(p, PathBuf::from(actual_home).join(".claude").join("settings.json"));
        } else {
            let err = default_settings_path().unwrap_err();
            assert!(err.contains("HOME"));
        }
    }

    // ---- plan_apply ----------------------------------------------------

    fn complex_original() -> String {
        let body = r#"{
  "env": {
    "ANTHROPIC_BASE_URL": "https://old.example.com/v1/",
    "ANTHROPIC_AUTH_TOKEN": "sk-old-token-0001",
    "ANTHROPIC_MODEL": "claude-old-model",
    "ANTHROPIC_DEFAULT_SONNET_MODEL": "claude-old-sonnet",
    "CLAUDE_CODE_SUBAGENT_MODEL": "claude-old-subagent",
    "KEEP_ME": "keep value 中文",
    "WEIRD_NESTED": {"array": [1, 2.50, true, null, "中文"], "obj": {"deep": false}},
    "NUM": 1.2300e+05
  },
  "model": "top-level-model",
  "permissions": {"allow": ["Bash(ls:*)"], "deny": []},
  "hooks": {"PreToolUse": []},
  "enabledPlugins": {"plugin@market": true}
}"#;
        let mut s = String::from("\u{feff}");
        s.push_str(&body.replace('\n', "\r\n"));
        s
    }

    #[test]
    fn plan_apply_complex_preserves_other_bytes_and_applies_whitelist() {
        let dir = TestDir::new("complex");
        let original = complex_original();
        let path = dir.write(original.as_bytes());
        let target = bearer_target();
        let plan = plan_apply(&path, &target).unwrap();
        assert!(!plan.is_noop());
        assert_eq!(plan.original, original.as_bytes());
        assert_eq!(plan.path, path);

        let exp = original
            .replace("\"https://old.example.com/v1/\"", "\"https://new.example.com/api\"")
            .replace("\"sk-old-token-0001\"", "\"new-token-xyz-789\"")
            .replace("\"claude-old-model\"", "\"claude-new-model\"")
            .replace("\"claude-old-sonnet\"", "\"claude-new-model\"")
            .replace("\"claude-old-subagent\"", "\"claude-new-model\"")
            // Missing proactive aliases are appended to the end of env; the pre-existing NUM
            // token, whitespace, CRLF and BOM are otherwise untouched.
            .replace(
                "\"NUM\": 1.2300e+05\r\n",
                "\"NUM\": 1.2300e+05,\"ANTHROPIC_DEFAULT_OPUS_MODEL\":\"claude-new-model\",\"ANTHROPIC_DEFAULT_HAIKU_MODEL\":\"claude-new-model\",\"ANTHROPIC_DEFAULT_FABLE_MODEL\":\"claude-new-model\"\r\n",
            );
        assert_eq!(plan.replacement, exp.as_bytes());

        assert_eq!(
            tuples(&plan.changes),
            vec![
                ("ANTHROPIC_BASE_URL".into(), Some("https://old.example.com/v1/".into()), Some("https://new.example.com/api".into())),
                ("ANTHROPIC_AUTH_TOKEN".into(), Some("sk-old-token-0001".into()), Some("new-token-xyz-789".into())),
                ("ANTHROPIC_MODEL".into(), Some("claude-old-model".into()), Some("claude-new-model".into())),
                ("ANTHROPIC_DEFAULT_OPUS_MODEL".into(), None, Some("claude-new-model".into())),
                ("ANTHROPIC_DEFAULT_SONNET_MODEL".into(), Some("claude-old-sonnet".into()), Some("claude-new-model".into())),
                ("ANTHROPIC_DEFAULT_HAIKU_MODEL".into(), None, Some("claude-new-model".into())),
                ("CLAUDE_CODE_SUBAGENT_MODEL".into(), Some("claude-old-subagent".into()), Some("claude-new-model".into())),
                ("ANTHROPIC_DEFAULT_FABLE_MODEL".into(), None, Some("claude-new-model".into())),
            ]
        );

        apply_plan(&plan).unwrap();
        assert_eq!(fs::read(&path).unwrap(), exp.as_bytes());
        assert_eq!(entries(&dir), vec!["settings.json".to_string()]);

        let r = inspect_settings(&path);
        let d = r.detected.unwrap();
        assert_eq!(d.base_url.as_deref(), Some("https://new.example.com/api"));
        assert_eq!(d.auth_token.as_deref(), Some("new-token-xyz-789"));
        assert_eq!(d.primary_model.as_deref(), Some("claude-new-model"));
        assert_eq!(d.top_level_model.as_deref(), Some("top-level-model"));
        // Five proactive slots are present; the deprecated small/fast key was never invented.
        assert_eq!(d.slot_models.len(), 5);
        assert!(d.slot_models.iter().all(|m| m.value == "claude-new-model"));
        assert!(d.slot_models.iter().all(|m| m.key != "ANTHROPIC_SMALL_FAST_MODEL"));
        assert_eq!(d.other_env_model_keys.len(), 0);
    }

    #[test]
    fn plan_apply_switches_auth_and_deletes_other_key() {
        for (name, body) in [
            ("first", r#"{"env": {"ANTHROPIC_AUTH_TOKEN": "old-bearer-token", "ANTHROPIC_API_KEY": "old-api-key", "ANTHROPIC_BASE_URL": "https://same.example.com", "ANTHROPIC_MODEL": "same-model"}, "zzz": 1}"#),
            ("last", r#"{"env": {"ANTHROPIC_API_KEY": "old-api-key", "ANTHROPIC_BASE_URL": "https://same.example.com", "ANTHROPIC_MODEL": "same-model", "ANTHROPIC_AUTH_TOKEN": "old-bearer-token"}, "zzz": 1}"#),
        ] {
            let dir = TestDir::new(&format!("switch-{}", name));
            let path = dir.write(body.as_bytes());
            let target = ApplyTarget {
                base_url: "https://same.example.com".into(),
                auth: AuthMode::ApiKey,
                api_key: "new-api-key".into(),
                model: "same-model".into(),
                max_context_tokens: None,
                remove_owned_context_value: None,
                max_output_tokens: None,
                remove_owned_output_value: None,
            };
            let plan = plan_apply(&path, &target).unwrap();
            let keys: Vec<&str> = plan.changes.iter().map(|c| c.env_key.as_str()).collect();
            assert_eq!(
                keys,
                vec![
                    "ANTHROPIC_API_KEY",
                    "ANTHROPIC_AUTH_TOKEN",
                    "ANTHROPIC_DEFAULT_OPUS_MODEL",
                    "ANTHROPIC_DEFAULT_SONNET_MODEL",
                    "ANTHROPIC_DEFAULT_HAIKU_MODEL",
                    "CLAUDE_CODE_SUBAGENT_MODEL",
                    "ANTHROPIC_DEFAULT_FABLE_MODEL",
                ],
                "{name}"
            );
            assert_eq!(plan.changes[0].before.as_deref(), Some("old-api-key"));
            assert_eq!(plan.changes[0].after.as_deref(), Some("new-api-key"));
            assert_eq!(plan.changes[1].before.as_deref(), Some("old-bearer-token"));
            assert!(plan.changes[1].after.is_none());

            apply_plan(&plan).unwrap();
            let v: serde_json::Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
            assert_eq!(v["env"]["ANTHROPIC_API_KEY"], "new-api-key");
            assert!(v["env"].get("ANTHROPIC_AUTH_TOKEN").is_none());
            assert_eq!(v["zzz"], 1);
            let r = inspect_settings(&path);
            let d = r.detected.unwrap();
            assert_eq!(d.api_key.as_deref(), Some("new-api-key"));
            assert!(d.auth_token.is_none());
        }
    }

    #[test]
    fn plan_apply_inserts_env_when_missing_and_fields_when_env_empty() {
        for body in ["{}", r#"{"permissions": {"allow": []}}"#, r#"{"env": {}}"#] {
            let dir = TestDir::new("insert");
            let path = dir.write(body.as_bytes());
            let plan = plan_apply(&path, &bearer_target()).unwrap();
            assert_eq!(plan.changes.len(), 8);
            assert_eq!(plan.changes[0].env_key, "ANTHROPIC_BASE_URL");
            assert_eq!(plan.changes[1].env_key, "ANTHROPIC_AUTH_TOKEN");
            assert_eq!(plan.changes[2].env_key, "ANTHROPIC_MODEL");
            assert!(plan.changes.iter().all(|c| c.before.is_none()));

            let v: serde_json::Value = serde_json::from_slice(&plan.replacement).unwrap();
            assert_eq!(v["env"]["ANTHROPIC_BASE_URL"], "https://new.example.com/api");
            assert_eq!(v["env"]["ANTHROPIC_AUTH_TOKEN"], "new-token-xyz-789");
            assert_eq!(v["env"]["ANTHROPIC_MODEL"], "claude-new-model");
            for slot in ["ANTHROPIC_DEFAULT_OPUS_MODEL", "ANTHROPIC_DEFAULT_SONNET_MODEL", "ANTHROPIC_DEFAULT_HAIKU_MODEL", "CLAUDE_CODE_SUBAGENT_MODEL", "ANTHROPIC_DEFAULT_FABLE_MODEL"] {
                assert_eq!(v["env"][slot], "claude-new-model", "{slot}");
            }
            assert!(v["env"].get("ANTHROPIC_SMALL_FAST_MODEL").is_none());
            assert_eq!(v["env"].as_object().unwrap().len(), 8);

            apply_plan(&plan).unwrap();
            let r = inspect_settings(&path);
            assert!(r.error.is_none(), "invalid after insert: {:?}", r.error);
            assert!(r.detected.is_some());
            assert!(entries(&dir).len() == 1);
        }
    }

    #[test]
    fn plan_apply_populates_proactive_slots_without_creating_legacy_slot() {
        let dir = TestDir::new("slots");
        let body = r#"{"env":{"ANTHROPIC_BASE_URL":"https://x.example.com","ANTHROPIC_AUTH_TOKEN":"t-old-1234567890","ANTHROPIC_MODEL":"m-old","ANTHROPIC_DEFAULT_OPUS_MODEL":"o-old","ANTHROPIC_DEFAULT_HAIKU_MODEL":"h-old"}}"#;
        let path = dir.write(body.as_bytes());
        let plan = plan_apply(&path, &bearer_target()).unwrap();
        let after_str = String::from_utf8(plan.replacement.clone()).unwrap();
        for slot in ["ANTHROPIC_DEFAULT_SONNET_MODEL", "CLAUDE_CODE_SUBAGENT_MODEL", "ANTHROPIC_DEFAULT_FABLE_MODEL"] {
            assert!(after_str.contains(slot), "{slot}");
        }
        assert!(!after_str.contains("ANTHROPIC_SMALL_FAST_MODEL"));
        let keys: Vec<&str> = plan.changes.iter().map(|c| c.env_key.as_str()).collect();
        for slot in ["ANTHROPIC_DEFAULT_OPUS_MODEL", "ANTHROPIC_DEFAULT_HAIKU_MODEL", "ANTHROPIC_DEFAULT_SONNET_MODEL", "CLAUDE_CODE_SUBAGENT_MODEL", "ANTHROPIC_DEFAULT_FABLE_MODEL"] {
            assert!(keys.contains(&slot), "{slot}");
        }
        assert!(!keys.contains(&"ANTHROPIC_SMALL_FAST_MODEL"));
        apply_plan(&plan).unwrap();
        let v: serde_json::Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        for slot in ["ANTHROPIC_DEFAULT_OPUS_MODEL", "ANTHROPIC_DEFAULT_SONNET_MODEL", "ANTHROPIC_DEFAULT_HAIKU_MODEL", "CLAUDE_CODE_SUBAGENT_MODEL", "ANTHROPIC_DEFAULT_FABLE_MODEL"] {
            assert_eq!(v["env"][slot], "claude-new-model", "{slot}");
        }
        assert!(v["env"].get("ANTHROPIC_SMALL_FAST_MODEL").is_none());
    }

    #[test]
    fn plan_apply_noop_does_not_write() {
        let dir = TestDir::new("noop");
        let original = r#"{"env":{"ANTHROPIC_BASE_URL":"https://new.example.com/api","ANTHROPIC_AUTH_TOKEN":"new-token-xyz-789","ANTHROPIC_MODEL":"claude-new-model","ANTHROPIC_DEFAULT_OPUS_MODEL":"claude-new-model","ANTHROPIC_DEFAULT_SONNET_MODEL":"claude-new-model","ANTHROPIC_DEFAULT_HAIKU_MODEL":"claude-new-model","CLAUDE_CODE_SUBAGENT_MODEL":"claude-new-model","ANTHROPIC_DEFAULT_FABLE_MODEL":"claude-new-model"}}"#;
        let path = dir.write(original.as_bytes());
        let plan = plan_apply(&path, &bearer_target()).unwrap();
        assert!(plan.is_noop());
        assert!(plan.changes.is_empty());
        assert_eq!(plan.original, plan.replacement);
        apply_plan(&plan).unwrap();
        assert_eq!(fs::read(&path).unwrap(), original.as_bytes());
        assert_eq!(entries(&dir), vec!["settings.json".to_string()]);
    }

    #[test]
    fn plan_apply_rejects_bad_targets_and_missing_file() {
        let dir = TestDir::new("bad-target");
        let path = dir.write(br#"{"env":{}}"#);

        let mut t = bearer_target();
        t.base_url = "http://example.com".into();
        assert!(plan_apply(&path, &t).is_err());

        let mut t = bearer_target();
        t.base_url = "https://api.minimax.cn/v1/".into();
        let e = plan_apply(&path, &t).unwrap_err();
        assert!(e.contains("不能以 /v1 结尾"));
        assert!(e.contains("https://api.minimax.cn/anthropic"));
        assert_eq!(fs::read(&path).unwrap(), br#"{"env":{}}"#);

        let mut t = bearer_target();
        t.api_key = "   ".into();
        assert!(plan_apply(&path, &t).is_err());

        let mut t = bearer_target();
        t.api_key = "secret-with\ncontrol".into();
        let e = plan_apply(&path, &t).unwrap_err();
        assert!(!e.contains("secret-with"));

        let mut t = bearer_target();
        t.model = "\u{0007}".into();
        assert!(plan_apply(&path, &t).is_err());

        let mut t = bearer_target();
        t.model = "  ".into();
        assert!(plan_apply(&path, &t).is_err());

        let missing = dir.path.join("missing.json");
        let e = plan_apply(&missing, &bearer_target()).unwrap_err();
        assert!(e.contains("未找到"));
        assert!(!missing.exists());
    }

    #[test]
    fn plan_apply_rejects_invalid_documents() {
        let dir = TestDir::new("plan-invalid");
        let cases: Vec<(&str, &[u8])> = vec![
            ("comment", br#"{"env": {}} // c"#),
            ("dup", br#"{"env": {"ANTHROPIC_MODEL": "a", "ANTHROPIC_MODEL": "b"}}"#),
            ("env-not-object", br#"{"env": []}"#),
            ("nonstring-target", br#"{"env": {"ANTHROPIC_MODEL": 1}}"#),
            ("root-array", br#"[]"#),
            ("trailing-comma", br#"{"env": {},}"#),
        ];
        for (name, body) in cases {
            let p = dir.path.join(format!("{}.json", name));
            fs::write(&p, body).unwrap();
            let e = plan_apply(&p, &bearer_target()).unwrap_err();
            assert!(!e.is_empty(), "{name}");
            assert_eq!(fs::read(&p).unwrap(), body, "{name}: must not modify on error");
        }
    }

    #[test]
    fn apply_plan_cancels_when_file_changed_after_plan() {
        let dir = TestDir::new("changed");
        let original = complex_original();
        let path = dir.write(original.as_bytes());
        let plan = plan_apply(&path, &bearer_target()).unwrap();
        let mut changed = original.as_bytes().to_vec();
        changed.push(b' ');
        fs::write(&path, &changed).unwrap();
        let err = apply_plan(&plan).unwrap_err();
        assert_eq!(err, "配置文件在计划生成后发生变化，已取消写入");
        assert_eq!(fs::read(&path).unwrap(), changed);
        assert_eq!(entries(&dir), vec!["settings.json".to_string()]);
    }

    #[test]
    fn apply_plan_twice_cancels_second_time() {
        let dir = TestDir::new("twice");
        let path = dir.write(complex_original().as_bytes());
        let plan = plan_apply(&path, &bearer_target()).unwrap();
        apply_plan(&plan).unwrap();
        let after = fs::read(&path).unwrap();
        let err = apply_plan(&plan).unwrap_err();
        assert_eq!(err, "配置文件在计划生成后发生变化，已取消写入");
        assert_eq!(fs::read(&path).unwrap(), after);
        assert_eq!(entries(&dir), vec!["settings.json".to_string()]);
    }

    #[test]
    fn plan_apply_escapes_quotes_backslashes_and_unicode() {
        let dir = TestDir::new("escape");
        let original = r#"{"env":{"ANTHROPIC_BASE_URL":"https://api.example.com/anthropic","ANTHROPIC_AUTH_TOKEN":"old-token-abcdefghij","ANTHROPIC_MODEL":"old-model"}}"#;
        let path = dir.write(original.as_bytes());
        let special_key = "sk-中文-\"引号\"-反斜杠\\-尾|Tab";
        let special_model = "模型\"M\"\\1";
        let target = ApplyTarget {
            base_url: "https://api.example.com/anthropic".into(),
            auth: AuthMode::Bearer,
            api_key: special_key.into(),
            model: special_model.into(),
            max_context_tokens: None,
            remove_owned_context_value: None,
            max_output_tokens: None,
            remove_owned_output_value: None,
        };
        let plan = plan_apply(&path, &target).unwrap();
        let s = std::str::from_utf8(&plan.replacement).unwrap();
        assert!(s.contains("\\\"引号\\\""));
        assert!(s.contains("\\\\"));
        let v: serde_json::Value = serde_json::from_slice(&plan.replacement).unwrap();
        assert_eq!(v["env"]["ANTHROPIC_AUTH_TOKEN"], special_key);
        assert_eq!(v["env"]["ANTHROPIC_MODEL"], special_model);

        apply_plan(&plan).unwrap();
        let r = inspect_settings(&path);
        assert!(r.error.is_none());
        let d = r.detected.unwrap();
        assert_eq!(d.auth_token.as_deref(), Some(special_key));
        assert_eq!(d.primary_model.as_deref(), Some(special_model));
    }

    // ---- plan_rollback / locate_record ---------------------------------

    fn make_record(changes: Vec<FieldChange>) -> SwitchRecord {
        SwitchRecord {
            created_at: "2026-12-18 15:30:00".to_string(),
            provider_id: 1,
            provider_name: "测试供应商".to_string(),
            model: "claude-new-model".to_string(),
            changes,
        }
    }

    #[test]
    fn locate_record_then_rollback_restores_exact_bytes() {
        let dir = TestDir::new("rollback");
        let original = complex_original();
        let path = dir.write(original.as_bytes());
        let plan = plan_apply(&path, &bearer_target()).unwrap();
        let rec = make_record(plan.changes.clone());

        assert_eq!(locate_record(&path, &rec.changes).unwrap(), ChangePosition::Before);
        apply_plan(&plan).unwrap();
        assert_eq!(locate_record(&path, &rec.changes).unwrap(), ChangePosition::After);

        let rb = plan_rollback(&path, &rec).unwrap();
        assert_eq!(tuples(&rb.changes), tuples(&rec.changes));
        assert!(!rb.is_noop());
        assert_eq!(rb.original, fs::read(&path).unwrap());
        apply_plan(&rb).unwrap();
        assert_eq!(fs::read(&path).unwrap(), original.as_bytes());
        assert_eq!(locate_record(&path, &rec.changes).unwrap(), ChangePosition::Before);
        assert_eq!(entries(&dir), vec!["settings.json".to_string()]);

        // 再 rollback 一次：当前已是 before，必须冲突（不能 no-op）。
        let err = plan_rollback(&path, &rec).unwrap_err();
        assert!(err.starts_with("配置已被其他程序修改，无法安全撤销："));
    }

    #[test]
    fn rollback_conflict_when_one_value_modified_does_not_write() {
        let dir = TestDir::new("rollback-conflict");
        let path = dir.write(complex_original().as_bytes());
        let plan = plan_apply(&path, &bearer_target()).unwrap();
        let rec = make_record(plan.changes.clone());
        apply_plan(&plan).unwrap();

        let after = String::from_utf8(fs::read(&path).unwrap()).unwrap();
        let tampered = after.replace("\"claude-new-model\"", "\"tampered-model\"");
        fs::write(&path, tampered.as_bytes()).unwrap();
        let err = plan_rollback(&path, &rec).unwrap_err();
        assert_eq!(err, "配置已被其他程序修改，无法安全撤销：ANTHROPIC_MODEL");
        assert_eq!(fs::read(&path).unwrap(), tampered.as_bytes());
        assert_eq!(locate_record(&path, &rec.changes).unwrap(), ChangePosition::Mixed);

        // 键存在但非字符串 -> 冲突。
        let bad = after.replace("\"ANTHROPIC_MODEL\":\"claude-new-model\"", "\"ANTHROPIC_MODEL\":7");
        let bad = if bad == after {
            after.replace("\"ANTHROPIC_MODEL\": \"claude-new-model\"", "\"ANTHROPIC_MODEL\": 7")
        } else { bad };
        fs::write(&path, bad.as_bytes()).unwrap();
        let err = plan_rollback(&path, &rec).unwrap_err();
        assert!(err.starts_with("配置已被其他程序修改，无法安全撤销："));
        assert_eq!(fs::read(&path).unwrap(), bad.as_bytes());
    }

    #[test]
    fn rollback_restores_deleted_keys_and_removes_added_keys() {
        // env 缺失：apply 新增 env -> rollback 把它恢复成原来的空根。
        let dir = TestDir::new("rollback-insert");
        let path = dir.write(br#"{"permissions": {}}"#);
        let plan = plan_apply(&path, &bearer_target()).unwrap();
        let rec = make_record(plan.changes.clone());
        apply_plan(&plan).unwrap();
        assert_eq!(locate_record(&path, &rec.changes).unwrap(), ChangePosition::After);
        let rb = plan_rollback(&path, &rec).unwrap();
        apply_plan(&rb).unwrap();
        // record 只有字段级变化：字段都被删除后，当初新建的 env 空对象仍在（无 record 之外的键被改）。
        assert_eq!(fs::read(&path).unwrap(), br#"{"permissions": {},"env":{}}"#);
        let v: serde_json::Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        assert!(v["env"].as_object().unwrap().is_empty());
        assert!(v["permissions"].is_object());

        // 空 env -> apply 插 3 个键 -> rollback 删回 3 个键。
        let path2 = dir.path.join("empty-env.json");
        fs::write(&path2, br#"{"env": {}}"#).unwrap();
        let plan2 = plan_apply(&path2, &bearer_target()).unwrap();
        let rec2 = make_record(plan2.changes.clone());
        apply_plan(&plan2).unwrap();
        let rb2 = plan_rollback(&path2, &rec2).unwrap();
        apply_plan(&rb2).unwrap();
        assert_eq!(fs::read(&path2).unwrap(), br#"{"env": {}}"#);

        // 换 auth 删除的旧键在 rollback 时要写回原值。
        let path3 = dir.path.join("auth.json");
        fs::write(&path3, r#"{"env":{"ANTHROPIC_BASE_URL":"https://same.example.com","ANTHROPIC_AUTH_TOKEN":"old-bearer-token","ANTHROPIC_MODEL":"same-model"}}"#).unwrap();
        let target = ApplyTarget { base_url: "https://same.example.com".into(), auth: AuthMode::ApiKey, api_key: "new-api-key".into(), model: "same-model".into(), max_context_tokens: None, remove_owned_context_value: None, max_output_tokens: None, remove_owned_output_value: None };
        let plan3 = plan_apply(&path3, &target).unwrap();
        let rec3 = make_record(plan3.changes.clone());
        apply_plan(&plan3).unwrap();
        let rb3 = plan_rollback(&path3, &rec3).unwrap();
        apply_plan(&rb3).unwrap();
        let v: serde_json::Value = serde_json::from_slice(&fs::read(&path3).unwrap()).unwrap();
        assert_eq!(v["env"]["ANTHROPIC_AUTH_TOKEN"], "old-bearer-token");
        assert!(v["env"].get("ANTHROPIC_API_KEY").is_none());
    }

    #[test]
    fn plan_rollback_rejects_empty_record_and_missing_file() {
        let dir = TestDir::new("rollback-invalid");
        let path = dir.write(b"{}");
        let rec = make_record(vec![]);
        assert!(plan_rollback(&path, &rec).is_err());
        let missing = dir.path.join("missing.json");
        let rec2 = make_record(vec![FieldChange { env_key: "ANTHROPIC_MODEL".into(), before: Some("a".into()), after: Some("b".into()) }]);
        assert!(plan_rollback(&missing, &rec2).is_err());
    }

    #[test]
    fn locate_record_mixed_and_error() {
        let dir = TestDir::new("locate");
        let path = dir.write(complex_original().as_bytes());
        let plan = plan_apply(&path, &bearer_target()).unwrap();
        let changes = plan.changes.clone();
        assert_eq!(locate_record(&path, &changes).unwrap(), ChangePosition::Before);
        apply_plan(&plan).unwrap();
        assert_eq!(locate_record(&path, &changes).unwrap(), ChangePosition::After);

        let after = String::from_utf8(fs::read(&path).unwrap()).unwrap();
        let mixed = after.replacen("claude-new-model", "some-other", 1);
        fs::write(&path, mixed.as_bytes()).unwrap();
        assert_eq!(locate_record(&path, &changes).unwrap(), ChangePosition::Mixed);

        fs::write(&path, b"not json").unwrap();
        assert!(locate_record(&path, &changes).is_err());
    }

    #[test]
    fn apply_plan_no_leftover_temp_on_failure_and_normal_apply() {
        let dir = TestDir::new("no-leftover");
        let path = dir.write(complex_original().as_bytes());
        let plan = plan_apply(&path, &bearer_target()).unwrap();
        // 成功路径
        apply_plan(&plan).unwrap();
        assert_eq!(entries(&dir), vec!["settings.json".to_string()]);
        // 失败路径（计划过期）：不留临时文件
        let err = apply_plan(&plan).unwrap_err();
        assert!(!err.is_empty());
        assert_eq!(entries(&dir), vec!["settings.json".to_string()]);
    }

    #[test]
    fn apply_plan_accepts_bom_and_preserves_it() {
        let dir = TestDir::new("apply-bom");
        let mut b = Vec::from(BOM);
        b.extend_from_slice(br#"{"env":{"ANTHROPIC_BASE_URL":"https://old.example.com","ANTHROPIC_AUTH_TOKEN":"old-token-abcdefghij","ANTHROPIC_MODEL":"old-model"}}"#);
        let path = dir.write(&b);
        let plan = plan_apply(&path, &bearer_target()).unwrap();
        assert!(plan.replacement.starts_with(&BOM));
        apply_plan(&plan).unwrap();
        let got = fs::read(&path).unwrap();
        assert!(got.starts_with(&BOM));
        let r = inspect_settings(&path);
        assert!(r.error.is_none());
        assert_eq!(r.detected.unwrap().base_url.as_deref(), Some("https://new.example.com/api"));
    }

    #[test]
    fn proactive_slots_sync_existing_legacy_small_fast_and_rollback_restores_bytes() {
        let dir = TestDir::new("legacy-slot");
        let original = r#"{"env":{"ANTHROPIC_BASE_URL":"https://old.example.com","ANTHROPIC_AUTH_TOKEN":"old-token-not-real","ANTHROPIC_MODEL":"old-model","ANTHROPIC_SMALL_FAST_MODEL":"old-haiku"}}
"#;
        let path = dir.write(original.as_bytes());
        let plan = plan_apply(&path, &bearer_target()).unwrap();
        let map: std::collections::HashMap<&str, &FieldChange> =
            plan.changes.iter().map(|c| (c.env_key.as_str(), c)).collect();
        for slot in &OPTIONAL_MODEL_SLOTS[..PROACTIVE_MODEL_SLOT_COUNT] {
            assert_eq!(map[slot].after.as_deref(), Some("claude-new-model"), "{slot}");
        }
        assert_eq!(map["ANTHROPIC_SMALL_FAST_MODEL"].before.as_deref(), Some("old-haiku"));
        assert_eq!(map["ANTHROPIC_SMALL_FAST_MODEL"].after.as_deref(), Some("claude-new-model"));
        let record = make_record(plan.changes.clone());
        apply_plan(&plan).unwrap();
        let v: serde_json::Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        assert_eq!(v["env"]["ANTHROPIC_SMALL_FAST_MODEL"], "claude-new-model");
        for slot in &OPTIONAL_MODEL_SLOTS[..PROACTIVE_MODEL_SLOT_COUNT] {
            assert_eq!(v["env"][slot], "claude-new-model", "{slot}");
        }
        let rb = plan_rollback(&path, &record).unwrap();
        assert!(rb.tombstones.is_empty(), "offline rollback deletes directly");
        apply_plan(&rb).unwrap();
        assert_eq!(fs::read(&path).unwrap(), original.as_bytes());
    }

    #[test]
    fn output_limit_is_injected_with_ownership_and_manual_value_preserved() {
        let dir = TestDir::new("output-limit");
        let original = r#"{"env":{"ANTHROPIC_BASE_URL":"https://new.example.com/api","ANTHROPIC_AUTH_TOKEN":"new-token-xyz-789","ANTHROPIC_MODEL":"claude-new-model","ANTHROPIC_DEFAULT_OPUS_MODEL":"claude-new-model","ANTHROPIC_DEFAULT_SONNET_MODEL":"claude-new-model","ANTHROPIC_DEFAULT_HAIKU_MODEL":"claude-new-model","CLAUDE_CODE_SUBAGENT_MODEL":"claude-new-model","ANTHROPIC_DEFAULT_FABLE_MODEL":"claude-new-model","CLAUDE_CODE_MAX_OUTPUT_TOKENS":"64000"}}"#;
        let path = dir.write(original.as_bytes());
        // A user's own output setting is overwritten when verified metadata exists, but kept in
        // the record and restored by undo.
        let mut target = bearer_target();
        target.max_output_tokens = Some(128_000);
        let plan = plan_apply(&path, &target).unwrap();
        let output_change = plan.changes.iter().find(|c| c.env_key == MAX_OUTPUT_TOKENS_KEY).unwrap();
        assert_eq!(output_change.before.as_deref(), Some("64000"));
        assert_eq!(output_change.after.as_deref(), Some("128000"));
        assert_eq!(plan.changes.len(), 1);
        let record = make_record(plan.changes.clone());
        apply_plan(&plan).unwrap();
        let v: serde_json::Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        assert_eq!(v["env"][MAX_OUTPUT_TOKENS_KEY], "128000");
        let rb = plan_rollback(&path, &record).unwrap();
        apply_plan(&rb).unwrap();
        assert_eq!(fs::read(&path).unwrap(), original.as_bytes());

        // No verified metadata for the next model: a stale value ClaudeSwitch wrote is removed
        // only when it still equals the owned value. A manual edit survives untouched.
        let mut no_metadata = bearer_target();
        no_metadata.remove_owned_output_value = Some("128000".into());
        let tomb = plan_apply_with_tombstones(&path, &no_metadata).unwrap();
        assert!(tomb.is_noop(), "path currently holds manual 64000, which is not owned");
        assert!(tomb.tombstones.is_empty());
        fs::write(&path, original.replace("\"64000\"", "\"128000\"").as_bytes()).unwrap();
        let stale = plan_apply_with_tombstones(&path, &no_metadata).unwrap();
        assert_eq!(stale.tombstones, vec![MAX_OUTPUT_TOKENS_KEY.to_string()]);
        assert!(stale.changes.iter().any(|c| c.env_key == MAX_OUTPUT_TOKENS_KEY && c.after.is_none()));
        let bytes = String::from_utf8(stale.replacement.clone()).unwrap();
        assert!(bytes.contains(r#""CLAUDE_CODE_MAX_OUTPUT_TOKENS":"""#), "{bytes}");

        for invalid in [0, 1023, 128_001, 393_216, 100_000_001] {
            let mut bad = bearer_target();
            bad.max_output_tokens = Some(invalid);
            assert!(plan_apply(&path, &bad).is_err(), "{invalid}");
        }
        let mut floor = bearer_target();
        floor.max_output_tokens = Some(1024);
        assert!(plan_apply_with_tombstones(&path, &floor).is_ok());
    }

    #[test]
    fn running_session_tombstones_apply_then_conditional_sweep_preserves_user_edits() {
        let dir = TestDir::new("tombstone-apply");
        let original = r#"{"env":{"ANTHROPIC_BASE_URL":"https://new.example.com/api","ANTHROPIC_AUTH_TOKEN":"old-bearer","ANTHROPIC_API_KEY":"old-api","ANTHROPIC_MODEL":"claude-new-model","CLAUDE_CODE_MAX_CONTEXT_TOKENS":"200000","CLAUDE_CODE_MAX_OUTPUT_TOKENS":"32000","KEEP":"yes"},"theme":"dark"}"#;
        let path = dir.write(original.as_bytes());
        let mut target = bearer_target();
        target.auth = AuthMode::ApiKey;
        target.api_key = "new-api-key".into();
        target.remove_owned_context_value = Some("200000".into());
        target.remove_owned_output_value = Some("32000".into());
        let plan = plan_apply_with_tombstones(&path, &target).unwrap();
        assert_eq!(
            plan.tombstones,
            vec![AUTH_TOKEN_KEY.to_string(), MAX_CONTEXT_TOKENS_KEY.to_string(), MAX_OUTPUT_TOKENS_KEY.to_string()]
        );
        for key in &plan.tombstones {
            let change = plan.changes.iter().find(|c| c.env_key == *key).unwrap();
            assert!(change.after.is_none() && change.before.is_some(), "{key}");
        }
        let record = make_record(plan.changes.clone());
        apply_plan(&plan).unwrap();
        let interim: serde_json::Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        for key in &plan.tombstones {
            assert!(interim["env"].get(key).is_some(), "{key} must still be present as placeholder");
            assert_eq!(interim["env"][key], "", "{key}");
        }
        assert_eq!(interim["env"]["ANTHROPIC_API_KEY"], "new-api-key");
        assert_eq!(interim["env"]["KEEP"], "yes");
        assert_eq!(interim["theme"], "dark");
        assert_eq!(interim["env"]["ANTHROPIC_DEFAULT_FABLE_MODEL"], "claude-new-model");
        // An interim file full of placeholders is recognized as the completed apply, not Mixed.
        assert_eq!(locate_record(&path, &record.changes).unwrap(), ChangePosition::After);
        assert_eq!(empty_hot_env_keys(&path, &plan.tombstones).unwrap(), plan.tombstones);

        // During the grace period a user replaces one placeholder with a real value.
        let mut edited: serde_json::Value = interim.clone();
        edited["env"][AUTH_TOKEN_KEY] = serde_json::json!("user-written-during-grace");
        fs::write(&path, serde_json::to_vec(&edited).unwrap()).unwrap();
        let completed = finish_tombstones(&path, &plan.tombstones).unwrap();
        assert_eq!(completed.len(), 3);
        let after: serde_json::Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        assert_eq!(after["env"][AUTH_TOKEN_KEY], "user-written-during-grace");
        assert!(after["env"].get(MAX_CONTEXT_TOKENS_KEY).is_none());
        assert!(after["env"].get(MAX_OUTPUT_TOKENS_KEY).is_none());
        assert_eq!(after["env"]["ANTHROPIC_API_KEY"], "new-api-key");
        assert_eq!(after["env"]["KEEP"], "yes");
        assert_eq!(after["env"]["ANTHROPIC_DEFAULT_OPUS_MODEL"], "claude-new-model");
        // Re-running is idempotent and never touches the remaining real values.
        let before_repeat = fs::read(&path).unwrap();
        assert_eq!(finish_tombstones(&path, &plan.tombstones).unwrap().len(), 3);
        assert_eq!(fs::read(&path).unwrap(), before_repeat);
        // The overwritten auth key now conflicts with undo: nothing is silently deleted.
        assert!(plan_rollback(&path, &record).is_err());
        assert_eq!(fs::read(&path).unwrap(), before_repeat);
    }

    #[test]
    fn running_session_tombstones_rollback_restores_old_auth_and_sweeps_new_keys() {
        let dir = TestDir::new("tombstone-undo");
        let original = r#"{"env":{"ANTHROPIC_BASE_URL":"https://new.example.com/api","ANTHROPIC_AUTH_TOKEN":"old-token-not-real","ANTHROPIC_MODEL":"claude-new-model"}}"#;
        let path = dir.write(original.as_bytes());
        let mut target = bearer_target();
        target.auth = AuthMode::ApiKey;
        target.api_key = "new-api-key".into();
        let plan = plan_apply_with_tombstones(&path, &target).unwrap();
        let record = make_record(plan.changes.clone());
        assert_eq!(plan.tombstones, vec![AUTH_TOKEN_KEY.to_string()]);
        apply_plan(&plan).unwrap();
        assert_eq!(locate_record(&path, &record.changes).unwrap(), ChangePosition::After);

        let rb = plan_rollback_with_tombstones(&path, &record).unwrap();
        let expected: Vec<String> = std::iter::once(API_KEY_KEY.to_string())
            .chain(OPTIONAL_MODEL_SLOTS[..PROACTIVE_MODEL_SLOT_COUNT].iter().map(|s| s.to_string()))
            .collect();
        assert_eq!(rb.tombstones, expected);
        // Undo itself also wrote/observed placeholders for the keys it introduced, so the
        // original state is recognized as Before despite `""` still being present.
        apply_plan(&rb).unwrap();
        assert_eq!(locate_record(&path, &record.changes).unwrap(), ChangePosition::Before);
        let interim: serde_json::Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        assert_eq!(interim["env"][AUTH_TOKEN_KEY], "old-token-not-real");
        assert_eq!(interim["env"][API_KEY_KEY], "");
        for slot in &OPTIONAL_MODEL_SLOTS[..PROACTIVE_MODEL_SLOT_COUNT] {
            assert_eq!(interim["env"][slot], "", "{slot}");
        }
        assert_eq!(finish_tombstones(&path, &rb.tombstones).unwrap(), expected);
        let cleaned: serde_json::Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        let wanted: serde_json::Value = serde_json::from_str(original).unwrap();
        assert_eq!(cleaned, wanted);
        assert_eq!(fs::read(&path).unwrap(), original.as_bytes());
    }

    // ---- Claude Code API Key 信任预批准 ---------------------------------

    const TRUST_KEY: &str = "sk-fixture-0123456789abcdefghij";
    const TRUST_SUFFIX: &str = "0123456789abcdefghij";

    #[test]
    fn key_trust_suffix_uses_last_20_chars_and_skips_short_keys() {
        assert_eq!(key_trust_suffix(TRUST_KEY).as_deref(), Some(TRUST_SUFFIX));
        assert_eq!(
            key_trust_suffix("01234567890123456789").as_deref(),
            Some("01234567890123456789")
        );
        assert_eq!(key_trust_suffix(&"x".repeat(19)), None);
        assert_eq!(key_trust_suffix(""), None);
        assert_eq!(key_trust_suffix("短密钥"), None);
    }

    #[test]
    fn approve_adds_suffix_preserves_other_bytes_and_removes_rejected() {
        let dir = TestDir::new("trust-modify");
        let path = dir.path.join(".claude.json");
        let original = r#"{
  "userID": "user-secret-123",
  "mcpServers": {"srv": {"token": "mcp-token"}},
  "customApiKeyResponses": {
    "approved": ["existing-suffix-000000"],
    "rejected": ["old-rej", "0123456789abcdefghij", "keep-rej"],
    "other": 1
  },
  "flags": [1, 2.50, true, null],
  "note": "中文"
}"#;
        fs::write(&path, original.as_bytes()).unwrap();

        let result = approve_claude_api_key(&path, TRUST_KEY).unwrap();
        assert_eq!(result, KeyTrustResult::Approved);
        let expected = original
            .replace(
                r#"["existing-suffix-000000"]"#,
                r#"["existing-suffix-000000","0123456789abcdefghij"]"#,
            )
            .replace(
                r#"["old-rej", "0123456789abcdefghij", "keep-rej"]"#,
                r#"["old-rej", "keep-rej"]"#,
            );
        assert_eq!(fs::read(&path).unwrap(), expected.as_bytes());

        // 再次调用：已批准且不在 rejected -> 不改写。
        let result = approve_claude_api_key(&path, TRUST_KEY).unwrap();
        assert_eq!(result, KeyTrustResult::AlreadyApproved);
        assert_eq!(fs::read(&path).unwrap(), expected.as_bytes());
    }

    #[test]
    fn approve_creates_missing_file_and_custom_responses_container() {
        let dir = TestDir::new("trust-create");
        let missing = dir.path.join(".claude.json");
        let result = approve_claude_api_key(&missing, TRUST_KEY).unwrap();
        assert_eq!(result, KeyTrustResult::Approved);
        let v: serde_json::Value = serde_json::from_slice(&fs::read(&missing).unwrap()).unwrap();
        assert_eq!(
            v,
            serde_json::json!({
                "customApiKeyResponses": {"approved": [TRUST_SUFFIX]}
            })
        );
        assert_eq!(entries(&dir), vec![".claude.json".to_string()]);

        // 已有文件但没有 customApiKeyResponses：只在根对象末尾追加，其余字节不变。
        let dir2 = TestDir::new("trust-no-container");
        let path2 = dir2.path.join(".claude.json");
        let body = r#"{"userID":"u1","nested":{"n":[1,2.50]}}"#;
        fs::write(&path2, body).unwrap();
        assert_eq!(
            approve_claude_api_key(&path2, TRUST_KEY).unwrap(),
            KeyTrustResult::Approved
        );
        let expected = format!(
            r#"{{"userID":"u1","nested":{{"n":[1,2.50]}},"customApiKeyResponses":{{"approved":["{TRUST_SUFFIX}"]}}}}"#
        );
        assert_eq!(fs::read_to_string(&path2).unwrap(), expected);

        // 空 customApiKeyResponses 对象 / 空 approved 数组 / 缺 approved 但有 rejected。
        for (name, body, expected_approved, expected_rejected) in [
            (
                "empty-responses",
                r#"{"x":1,"customApiKeyResponses":{}}"#,
                vec![TRUST_SUFFIX],
                None,
            ),
            (
                "empty-approved",
                r#"{"customApiKeyResponses":{"approved":[]}}"#,
                vec![TRUST_SUFFIX],
                None,
            ),
            (
                "only-rejected",
                r#"{"customApiKeyResponses":{"rejected":["other"]}}"#,
                vec![TRUST_SUFFIX],
                Some(vec!["other"]),
            ),
        ] {
            let p = dir2.path.join(format!("{name}.json"));
            fs::write(&p, body).unwrap();
            assert_eq!(
                approve_claude_api_key(&p, TRUST_KEY).unwrap(),
                KeyTrustResult::Approved,
                "{name}"
            );
            let v: serde_json::Value = serde_json::from_slice(&fs::read(&p).unwrap()).unwrap();
            let responses = &v["customApiKeyResponses"];
            let approved: Vec<&str> = responses["approved"]
                .as_array()
                .unwrap()
                .iter()
                .map(|x| x.as_str().unwrap())
                .collect();
            assert_eq!(approved, expected_approved, "{name}");
            match expected_rejected {
                None => assert!(responses.get("rejected").is_none(), "{name}"),
                Some(expected) => assert_eq!(
                    responses["rejected"],
                    serde_json::json!(expected),
                    "{name}"
                ),
            }
        }
    }

    #[test]
    fn approve_removes_rejected_from_first_middle_last_and_duplicates() {
        let dir = TestDir::new("trust-rejected");
        for (name, rejected, expected) in [
            ("only", format!(r#"["{TRUST_SUFFIX}"]"#), serde_json::json!([])),
            (
                "first",
                format!(r#"["{TRUST_SUFFIX}","keep"]"#),
                serde_json::json!(["keep"]),
            ),
            (
                "last",
                format!(r#"["keep","{TRUST_SUFFIX}"]"#),
                serde_json::json!(["keep"]),
            ),
            (
                "middle",
                format!(r#"["a","{TRUST_SUFFIX}","b"]"#),
                serde_json::json!(["a", "b"]),
            ),
            (
                "duplicates",
                format!(r#"["a","{TRUST_SUFFIX}","{TRUST_SUFFIX}","b"]"#),
                serde_json::json!(["a", "b"]),
            ),
            (
                "with-non-string",
                format!(r#"[1,"{TRUST_SUFFIX}",true,null]"#),
                serde_json::json!([1, true, null]),
            ),
        ] {
            let p = dir.path.join(format!("{name}.json"));
            let body = format!(r#"{{"customApiKeyResponses":{{"approved":[],"rejected":{rejected}}}}}"#);
            fs::write(&p, body).unwrap();
            assert_eq!(
                approve_claude_api_key(&p, TRUST_KEY).unwrap(),
                KeyTrustResult::Approved,
                "{name}"
            );
            let v: serde_json::Value = serde_json::from_slice(&fs::read(&p).unwrap()).unwrap();
            assert_eq!(v["customApiKeyResponses"]["rejected"], expected, "{name}");
            assert_eq!(
                v["customApiKeyResponses"]["approved"],
                serde_json::json!([TRUST_SUFFIX]),
                "{name}"
            );
        }
    }

    #[test]
    fn approve_tolerates_malformed_and_invalid_shapes_without_touching_file() {
        let dir = TestDir::new("trust-malformed");
        let cases: Vec<(&str, &[u8])> = vec![
            ("not-json", b"{\"secret\":\"MALFORMED-CONTENT\", not json"),
            ("empty", b""),
            ("root-array", b"[\"MALFORMED-CONTENT\"]"),
            ("responses-not-object", b"{\"customApiKeyResponses\": []}"),
            ("approved-not-array", b"{\"customApiKeyResponses\":{\"approved\":\"x\"}}"),
            ("rejected-not-array", b"{\"customApiKeyResponses\":{\"approved\":[],\"rejected\":{}}}"),
        ];
        for (name, body) in cases {
            let p = dir.path.join(format!("{name}.json"));
            fs::write(&p, body).unwrap();
            let err = approve_claude_api_key(&p, TRUST_KEY).unwrap_err();
            assert!(!err.is_empty(), "{name}");
            assert!(!err.contains(TRUST_KEY), "{name}: error leaked key");
            assert!(!err.contains(TRUST_SUFFIX), "{name}: error leaked suffix");
            assert!(!err.contains("MALFORMED-CONTENT"), "{name}: error leaked file content");
            assert_eq!(fs::read(&p).unwrap(), body, "{name}: must not modify malformed file");
        }
    }

    #[test]
    fn approve_skips_short_key_without_touching_or_creating_file() {
        let dir = TestDir::new("trust-short");
        let missing = dir.path.join(".claude.json");
        assert_eq!(
            approve_claude_api_key(&missing, "short-key-123").unwrap(),
            KeyTrustResult::SkippedShortKey
        );
        assert!(!missing.exists());
        assert!(entries(&dir).is_empty());

        let existing = dir.path.join(".claude.json");
        fs::write(&existing, b"{\"keep\":1}").unwrap();
        assert_eq!(
            approve_claude_api_key(&existing, "short-key-123").unwrap(),
            KeyTrustResult::SkippedShortKey
        );
        assert_eq!(fs::read(&existing).unwrap(), b"{\"keep\":1}");
    }

    #[test]
    fn approve_preserves_bom_and_crlf_and_refuses_symlink() {
        let dir = TestDir::new("trust-bom");
        let path = dir.path.join(".claude.json");
        let mut bytes = Vec::from(BOM);
        bytes.extend_from_slice(b"{\r\n  \"other\": \"keep\",\r\n  \"customApiKeyResponses\": {\"approved\": []}\r\n}\r\n");
        fs::write(&path, &bytes).unwrap();
        assert_eq!(
            approve_claude_api_key(&path, TRUST_KEY).unwrap(),
            KeyTrustResult::Approved
        );
        let after = fs::read(&path).unwrap();
        assert!(after.starts_with(&BOM));
        assert!(after.ends_with(b"\r\n"));
        assert!(after.windows(4).any(|w| w == b"\r\n  "));
        let v: serde_json::Value =
            serde_json::from_slice(after.strip_prefix(&BOM).unwrap()).unwrap();
        assert_eq!(v["other"], "keep");
        assert_eq!(v["customApiKeyResponses"]["approved"], serde_json::json!([TRUST_SUFFIX]));

        #[cfg(unix)]
        {
            let link = dir.path.join("link.json");
            std::os::unix::fs::symlink(&path, &link).unwrap();
            let before = fs::read(&path).unwrap();
            let err = approve_claude_api_key(&link, "another-key-0123456789abcdef").unwrap_err();
            assert!(!err.is_empty());
            assert_eq!(fs::read(&path).unwrap(), before);
            assert!(fs::symlink_metadata(&link).unwrap().file_type().is_symlink());
        }
    }

    #[cfg(unix)]
    #[test]
    fn approve_preserves_existing_unix_permissions_and_refusal_keeps_mode() {
        use std::os::unix::fs::PermissionsExt;
        let dir = TestDir::new("trust-perms");
        let path = dir.path.join(".claude.json");
        fs::write(&path, b"{\"other\":1}").unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o640)).unwrap();
        assert_eq!(
            approve_claude_api_key(&path, TRUST_KEY).unwrap(),
            KeyTrustResult::Approved
        );
        let mode = fs::metadata(&path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o640, "已有文件权限不得被放宽或改变");
        assert_eq!(entries(&dir), vec![".claude.json".to_string()]);
    }

    #[test]
    fn claude_config_path_resolution_prefers_config_dir_then_home() {
        use std::ffi::OsStr;
        let cfg = OsStr::new("/tmp/claude-switch-cfg-test");
        let home = OsStr::new("/tmp/claude-switch-home-test");
        assert_eq!(
            resolve_claude_config_path(Some(cfg), Some(home)).unwrap(),
            PathBuf::from("/tmp/claude-switch-cfg-test/.claude.json")
        );
        assert_eq!(
            resolve_claude_config_path(Some(OsStr::new("")), Some(home)).unwrap(),
            PathBuf::from("/tmp/claude-switch-home-test/.claude.json")
        );
        assert_eq!(
            resolve_claude_config_path(None, Some(home)).unwrap(),
            PathBuf::from("/tmp/claude-switch-home-test/.claude.json")
        );
        assert!(resolve_claude_config_path(None, None).is_none());
        assert!(resolve_claude_config_path(Some(OsStr::new("")), Some(OsStr::new(""))).is_none());
        #[cfg(windows)]
        assert_eq!(
            resolve_claude_config_path(
                Some(OsStr::new(r"C:\Users\u\.claude")),
                Some(OsStr::new(r"C:\Users\u"))
            )
            .unwrap(),
            PathBuf::from(r"C:\Users\u\.claude").join(".claude.json")
        );
    }

    #[cfg(not(windows))]
    #[test]
    fn unix_default_claude_config_path_uses_config_dir_then_home() {
        use std::ffi::OsStr;
        let cfg = OsStr::new("/tmp/claude-switch-cfg-test");
        let home = OsStr::new("/tmp/claude-switch-home-test");
        assert_eq!(
            unix_claude_config_path(Some(cfg), Some(home)).unwrap(),
            PathBuf::from("/tmp/claude-switch-cfg-test/.claude.json")
        );
        assert_eq!(
            unix_claude_config_path(Some(OsStr::new("")), Some(home)).unwrap(),
            PathBuf::from("/tmp/claude-switch-home-test/.claude.json")
        );
        assert!(unix_claude_config_path(Some(OsStr::new("")), Some(OsStr::new(""))).is_none());
        assert!(unix_claude_config_path(None, None).is_none());
        if let Some(dir) = std::env::var_os("CLAUDE_CONFIG_DIR").filter(|v| !v.is_empty()) {
            let p = default_claude_config_path().unwrap();
            assert_eq!(p, PathBuf::from(dir).join(".claude.json"));
        } else if let Some(actual_home) = std::env::var_os("HOME").filter(|v| !v.is_empty()) {
            let p = default_claude_config_path().unwrap();
            assert_eq!(p, PathBuf::from(actual_home).join(".claude.json"));
        } else {
            assert!(default_claude_config_path().is_err());
        }
    }

    #[cfg(windows)]
    #[test]
    fn default_claude_config_path_prefers_config_dir_then_userprofile() {
        if let Some(dir) = std::env::var_os("CLAUDE_CONFIG_DIR").filter(|v| !v.is_empty()) {
            let p = default_claude_config_path().unwrap();
            assert_eq!(p, PathBuf::from(dir).join(".claude.json"));
        } else if let Some(profile) = std::env::var_os("USERPROFILE") {
            let p = default_claude_config_path().unwrap();
            assert_eq!(p, PathBuf::from(profile).join(".claude.json"));
        } else {
            assert!(default_claude_config_path().is_err());
        }
        if let Ok(p) = default_claude_config_path() {
            assert_eq!(p.file_name().unwrap(), ".claude.json");
        }
    }

}
