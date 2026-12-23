use std::collections::{BTreeMap, HashSet};
use std::fmt;
use std::net::{Ipv4Addr, Ipv6Addr};

use serde::{Deserialize, Serialize};
use zeroize::Zeroize;

pub const AUTH_TOKEN_KEY: &str = "ANTHROPIC_AUTH_TOKEN";
pub const API_KEY_KEY: &str = "ANTHROPIC_API_KEY";
pub const BASE_URL_KEY: &str = "ANTHROPIC_BASE_URL";
pub const PRIMARY_MODEL_KEY: &str = "ANTHROPIC_MODEL";
/// Model slots this tool keeps pinned to the selected model. The first five are created when
/// absent; the deprecated small/fast key is only kept in sync when the user already has it.
pub const OPTIONAL_MODEL_SLOTS: [&str; 6] = [
    "ANTHROPIC_DEFAULT_OPUS_MODEL",
    "ANTHROPIC_DEFAULT_SONNET_MODEL",
    "ANTHROPIC_DEFAULT_HAIKU_MODEL",
    "CLAUDE_CODE_SUBAGENT_MODEL",
    "ANTHROPIC_DEFAULT_FABLE_MODEL",
    "ANTHROPIC_SMALL_FAST_MODEL",
];
pub const PROACTIVE_MODEL_SLOT_COUNT: usize = 5;
pub const LEGACY_SMALL_FAST_MODEL_KEY: &str = "ANTHROPIC_SMALL_FAST_MODEL";
pub const MAX_CONTEXT_TOKENS_KEY: &str = "CLAUDE_CODE_MAX_CONTEXT_TOKENS";
pub const MAX_OUTPUT_TOKENS_KEY: &str = "CLAUDE_CODE_MAX_OUTPUT_TOKENS";
pub const MIN_CONTEXT_WINDOW_TOKENS: u64 = 1_000;
pub const MAX_CONTEXT_WINDOW_TOKENS: u64 = 100_000_000;
/// Output ceilings below this are treated as catalog noise/non-chat entries rather than limits
/// suitable for an agentic coding session.
pub const MIN_OUTPUT_LIMIT_TOKENS: u64 = 1_024;
pub const MAX_OUTPUT_LIMIT_TOKENS: u64 = 100_000_000;
/// Claude Code's documented cap for a model ID it cannot resolve to one of its known models.
pub const CLAUDE_UNKNOWN_MODEL_MAX_OUTPUT_TOKENS: u64 = 128_000;
pub const MAX_HISTORY: usize = 20;
pub const DATA_VERSION: u32 = 1;

/// Context-window values come from remote model catalogs. Only accept plausible whole token counts.
pub fn valid_context_window(value: u64) -> bool {
    (MIN_CONTEXT_WINDOW_TOKENS..=MAX_CONTEXT_WINDOW_TOKENS).contains(&value)
}

/// At or above this window, Claude Code assumes 1M context only when the model ID carries the
/// `[1m]` suffix; without it, a non-`claude-` ID defaults to 200K.
pub const ONE_MILLION_CONTEXT_TOKENS: u64 = 1_000_000;

/// The model ID actually written to Claude env. A verified window of 1M or more appends the
/// lowercase `[1m]` marker Claude Code reads (an existing marker is never doubled). This is what
/// makes Claude Code give the session the full 1M window instead of its 200K default.
pub fn claude_env_model_id(model: &str, context_window: Option<u64>) -> String {
    let model = model.trim();
    if context_window.is_some_and(|tokens| tokens >= ONE_MILLION_CONTEXT_TOKENS)
        && !model.to_ascii_lowercase().ends_with("[1m]")
    {
        format!("{model}[1m]")
    } else {
        model.to_string()
    }
}

/// Whether a detected model ID is `base` or `base[1m]`, ignoring the marker. Used so an applied
/// `[1m]` ID still matches the provider's stored base model when detecting the current config.
pub fn same_model_ignoring_context_marker(detected: &str, candidate: &str) -> bool {
    let strip = |value: &str| {
        let value = value.trim();
        value
            .get(..value.len().saturating_sub(4))
            .filter(|_| value.to_ascii_lowercase().ends_with("[1m]"))
            .unwrap_or(value)
            .to_string()
    };
    strip(detected) == strip(candidate)
}

/// A verified maximum-output value captured from a vendor catalog or bundled snapshot.
pub fn valid_output_limit(value: u64) -> bool {
    (MIN_OUTPUT_LIMIT_TOKENS..=MAX_OUTPUT_LIMIT_TOKENS).contains(&value)
}

/// Value written to `CLAUDE_CODE_MAX_OUTPUT_TOKENS`. Claude Code clamps an unidentified model
/// to 128000, so writing more would misrepresent what is actually requested.
pub fn effective_claude_output_limit(value: u64) -> Option<u64> {
    valid_output_limit(value).then(|| value.min(CLAUDE_UNKNOWN_MODEL_MAX_OUTPUT_TOKENS))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AuthMode {
    /// Sent as `Authorization: Bearer ...`, stored in `ANTHROPIC_AUTH_TOKEN`.
    Bearer,
    /// Sent as `x-api-key: ...`, stored in `ANTHROPIC_API_KEY`.
    ApiKey,
}

impl AuthMode {
    pub fn env_key(self) -> &'static str {
        match self {
            Self::Bearer => AUTH_TOKEN_KEY,
            Self::ApiKey => API_KEY_KEY,
        }
    }

    pub fn other_env_key(self) -> &'static str {
        match self {
            Self::Bearer => API_KEY_KEY,
            Self::ApiKey => AUTH_TOKEN_KEY,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Bearer => "Bearer 认证（AUTH_TOKEN）",
            Self::ApiKey => "API Key 认证（x-api-key）",
        }
    }
}

#[derive(Clone, Serialize, Deserialize)]
pub struct Provider {
    pub id: u64,
    pub name: String,
    pub base_url: String,
    /// Optional OpenAI-compatible base URL used only for `GET /models`.
    /// This is never written to Claude Code configuration.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub models_url: Option<String>,
    pub auth: AuthMode,
    pub api_key: String,
    pub models: Vec<String>,
    /// Verified context window per model ID, captured when the provider's model list is fetched.
    /// Older vaults deserialize with an empty map; optional bundled catalog data is consulted
    /// separately at apply time when this map has no entry.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub model_context_windows: BTreeMap<String, u64>,
    /// Verified maximum output tokens per model ID, from the provider's model list or the
    /// bundled models.dev snapshot. Older vaults load with an empty map.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub model_output_tokens: BTreeMap<String, u64>,
}

impl Provider {
    pub fn masked_key(&self) -> String {
        mask_key(&self.api_key)
    }

    /// Claude appends `/v1/messages` to the configured base URL prefix.
    pub fn messages_endpoint(&self) -> String {
        messages_endpoint(&self.base_url)
    }
}

impl Drop for Provider {
    fn drop(&mut self) {
        self.api_key.zeroize();
    }
}

impl fmt::Debug for Provider {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Provider")
            .field("id", &self.id)
            .field("name", &self.name)
            .field("base_url", &self.base_url)
            .field("models_url", &self.models_url)
            .field("auth", &self.auth)
            .field("api_key", &self.masked_key())
            .field("models", &self.models)
            .finish()
    }
}

impl PartialEq for Provider {
    fn eq(&self, other: &Self) -> bool {
        self.id == other.id
        && self.name == other.name
        && self.base_url == other.base_url
        && self.models_url == other.models_url
        && self.auth == other.auth
        && self.api_key == other.api_key
        && self.models == other.models
        && self.model_context_windows == other.model_context_windows
        && self.model_output_tokens == other.model_output_tokens
    }
}

impl Eq for Provider {}

#[derive(Clone, Default)]
pub struct ProviderDraft {
    pub name: String,
    pub base_url: String,
    pub models_url: String,
    pub auth: AuthMode,
    pub api_key: String,
    pub models: Vec<String>,
}

impl Default for AuthMode {
    fn default() -> Self {
        Self::Bearer
    }
}

/// Format a masked key for the UI and logs. The fixed-width suffix never reveals
/// the real key length, and short keys reveal no characters at all.
pub fn mask_key(key: &str) -> String {
    const STARS: &str = "***************";
    if key.is_empty() {
        return "（未设置）".to_string();
    }
    let chars: Vec<char> = key.chars().collect();
    if chars.len() < 20 || chars.iter().any(|c| c.is_control()) {
        return STARS.to_string();
    }
    let prefix: String = chars.iter().take(10).collect();
    format!("{prefix}{STARS}")
}

pub fn messages_endpoint(base_url: &str) -> String {
    format!("{}/v1/messages", base_url.trim_end_matches('/'))
}

/// Claude Code 会在 `ANTHROPIC_BASE_URL` 后追加 `/v1/messages`。
/// 以 `/v1` 结尾的通常是 OpenAI 兼容地址，填作 `ANTHROPIC_BASE_URL` 会请求
/// `/v1/v1/messages`；因此在保存、检测和应用前拒绝，并给出常见供应商的正确示例。
pub fn validate_claude_base_url(base_url: &str) -> Result<(), String> {
    let trimmed = base_url.trim_end_matches('/');
    let lower = trimmed.to_ascii_lowercase();
    let after_scheme = lower.split_once("://").map(|(_, rest)| rest).unwrap_or(&lower);
    let path = after_scheme.split_once('/').map(|(_, path)| path).unwrap_or("");
    if path == "v1" || path.ends_with("/v1") {
        return Err(
            "Base URL 不能以 /v1 结尾：Claude Code 会再追加 /v1/messages。请改用 Anthropic 兼容地址（例如 MiniMax 为 https://api.minimax.cn/anthropic），并按供应商文档选择认证方式"
                .to_string(),
        );
    }
    Ok(())
}

/// Whether a Base URL host is local or on the private LAN. Plain HTTP is only
/// permitted for these hosts: loopback, RFC 1918 IPv4, IPv6 loopback, and
/// IPv6 unique-local addresses (fc00::/7). Hostnames other than `localhost`
/// stay HTTPS-only because their resolved address cannot be checked here.
pub(crate) fn is_local_or_private_host(host: &str) -> bool {
    let lowered = host.trim().to_ascii_lowercase();
    if lowered == "localhost" {
        return true;
    }
    let bare = lowered
        .strip_prefix('[')
        .and_then(|value| value.strip_suffix(']'))
        .unwrap_or(&lowered);
    if let Ok(v4) = bare.parse::<Ipv4Addr>() {
        return v4.is_loopback() || v4.is_private();
    }
    if let Ok(v6) = bare.parse::<Ipv6Addr>() {
        return v6.is_loopback() || (v6.segments()[0] & 0xfe00) == 0xfc00;
    }
    false
}

pub fn normalize_base_url(input: &str) -> Result<String, String> {
    let trimmed = input.trim();
    if trimmed.is_empty() {
        return Err("Base URL 不能为空".to_string());
    }
    if trimmed.len() > 2048 {
        return Err("Base URL 过长".to_string());
    }
    if trimmed
        .chars()
        .any(|c| c.is_control() || c.is_whitespace() || c == '\\')
    {
        return Err("Base URL 不能包含空白、控制字符或反斜杠".to_string());
    }
    if trimmed.contains('?') || trimmed.contains('#') {
        return Err("Base URL 不能包含查询参数或片段".to_string());
    }

    let lower = trimmed.to_ascii_lowercase();
    let (scheme, rest) = if lower.starts_with("https://") {
        ("https", &trimmed[8..])
    } else if lower.starts_with("http://") {
        ("http", &trimmed[7..])
    } else {
        return Err("Base URL 必须以 https:// 开头（本机回环或局域网私有地址可用 http://）".to_string());
    };

    let authority = rest.split('/').next().unwrap_or("");
    if authority.is_empty() {
        return Err("Base URL 缺少主机名".to_string());
    }
    if authority.contains('@') {
        return Err("Base URL 不能内嵌用户名或密码".to_string());
    }
    let host = if let Some(bracketed) = authority.strip_prefix('[') {
        let Some(end) = bracketed.find(']') else {
            return Err("Base URL 的 IPv6 主机格式不正确".to_string());
        };
        let after = &bracketed[end + 1..];
        if !after.is_empty() && !after.starts_with(':') {
            return Err("Base URL 的 IPv6 主机格式不正确".to_string());
        }
        &authority[..end + 2]
    } else {
        authority.split(':').next().unwrap_or("")
    };
    if host.is_empty() {
        return Err("Base URL 缺少主机名".to_string());
    }
    let port_text = if authority.starts_with('[') {
        let close = authority.find(']').ok_or_else(|| "Base URL 的 IPv6 主机格式不正确".to_string())?;
        let suffix = &authority[close + 1..];
        if suffix.is_empty() {
            None
        } else if let Some(port) = suffix.strip_prefix(':') {
            Some(port)
        } else {
            return Err("Base URL 的 IPv6 主机格式不正确".to_string());
        }
    } else {
        authority.rsplit_once(':').map(|(_, port)| port)
    };
    if let Some(port) = port_text {
        if port.is_empty() || port.parse::<u16>().is_err() {
            return Err("Base URL 的端口格式不正确".to_string());
        }
    }

    if scheme == "http" && !is_local_or_private_host(host) {
        return Err(
            "为避免明文传输 Key，http:// 仅允许本机回环或局域网私有地址（10.0.0.0/8、172.16.0.0/12、192.168.0.0/16、IPv6 ULA）"
                .to_string(),
        );
    }

    let mut normalized = trimmed.trim_end_matches('/').to_string();
    normalized.replace_range(..scheme.len(), scheme);
    Ok(normalized)
}

/// Normalize the optional OpenAI-compatible model-list base URL.
/// Empty input means "not set". A pasted `/models` suffix is accepted and
/// removed, so both `https://host/v1` and `https://host/v1/models` produce
/// requests to `https://host/v1/models`. Unlike the Claude base URL, a `/v1`
/// ending is expected here and is therefore allowed.
pub fn normalize_models_list_url(input: &str) -> Result<Option<String>, String> {
    let trimmed = input.trim();
    if trimmed.is_empty() {
        return Ok(None);
    }
    let base = normalize_base_url(trimmed).map_err(|e| {
        let message = e.replace("Base URL", "模型列表地址");
        if message.contains("模型列表地址") {
            message
        } else {
            format!("模型列表地址无效：{message}")
        }
    })?;
    let lower = base.to_ascii_lowercase();
    let without_endpoint = if lower.ends_with("/models") {
        base[..base.len() - "/models".len()].trim_end_matches('/')
    } else {
        base.trim_end_matches('/')
    };
    Ok(Some(without_endpoint.to_string()))
}

pub fn validate_provider_draft(draft: &ProviderDraft) -> Result<Provider, String> {
    let name = draft.name.trim().to_string();
    if name.is_empty() {
        return Err("供应商名称不能为空".to_string());
    }
    if name.chars().count() > 80 || name.chars().any(|c| c.is_control()) {
        return Err("供应商名称最多 80 个字符，且不能包含控制字符".to_string());
    }

    let base_url = normalize_base_url(&draft.base_url)?;
    validate_claude_base_url(&base_url)?;
    let models_url = normalize_models_list_url(&draft.models_url)?;
    let api_key = draft.api_key.trim().to_string();
    if api_key.is_empty() {
        return Err("API Key / Token 不能为空".to_string());
    }
    if api_key.len() > 8192 || api_key.chars().any(|c| c.is_control()) {
        return Err("API Key / Token 不能包含控制字符且不能过长".to_string());
    }

    let mut models = Vec::new();
    let mut seen = HashSet::new();
    for raw in &draft.models {
        let model = raw.trim();
        if model.is_empty() || model.chars().any(|c| c.is_control()) {
            continue;
        }
        if model.chars().count() > 200 {
            return Err("模型 ID 最长 200 个字符".to_string());
        }
        if seen.insert(model.to_string()) {
            models.push(model.to_string());
        }
    }
    if models.is_empty() {
        return Err("至少填写一个模型".to_string());
    }

    Ok(Provider {
        id: 0,
        name,
        base_url,
        models_url,
        auth: draft.auth,
        api_key,
        models,
        model_context_windows: BTreeMap::new(),
        model_output_tokens: BTreeMap::new(),
    })
}

/// Validate fetched context-window metadata against the provider's final model list.
pub fn validate_context_windows(
    models: &[String],
    windows: &BTreeMap<String, u64>,
) -> Result<(), String> {
    for (model, &tokens) in windows {
        if !models.iter().any(|candidate| candidate == model) || !valid_context_window(tokens) {
            return Err("模型上下文窗口元数据无效".to_string());
        }
    }
    Ok(())
}

/// Validate fetched maximum-output metadata against the provider's final model list.
pub fn validate_output_tokens(
    models: &[String],
    limits: &BTreeMap<String, u64>,
) -> Result<(), String> {
    for (model, &tokens) in limits {
        if !models.iter().any(|candidate| candidate == model) || !valid_output_limit(tokens) {
            return Err("模型输出上限元数据无效".to_string());
        }
    }
    Ok(())
}

/// 校验并应用默认模型：默认模型必须已存在于规范化后的模型列表（首个元素即默认模型），
/// 因此只需把它移到列表首位。调用方应先用 [`validate_provider_draft`] 规范化模型列表。
pub fn apply_default_model(models: &mut Vec<String>, default_model: &str) -> Result<(), String> {
    let default = default_model.trim();
    if default.is_empty() || default.chars().any(char::is_control) {
        return Err("默认模型不能为空且不能包含控制字符".to_string());
    }
    let Some(index) = models.iter().position(|model| model == default) else {
        return Err("默认模型必须出现在模型列表中".to_string());
    };
    if index > 0 {
        let value = models.remove(index);
        models.insert(0, value);
    }
    Ok(())
}

#[derive(Clone, Serialize, Deserialize)]
pub struct FieldChange {
    /// Environment variable name inside the `env` object.
    pub env_key: String,
    /// Value before the tool's write; `None` means the key was absent.
    pub before: Option<String>,
    /// Value after the tool's write; `None` means the key was removed.
    pub after: Option<String>,
}

impl fmt::Debug for FieldChange {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("FieldChange")
            .field("env_key", &self.env_key)
            .field("before_present", &self.before.is_some())
            .field("after_present", &self.after.is_some())
            .finish()
    }
}

#[derive(Clone, Serialize, Deserialize)]
pub struct SwitchRecord {
    pub created_at: String,
    pub provider_id: u64,
    pub provider_name: String,
    pub model: String,
    pub changes: Vec<FieldChange>,
}

impl fmt::Debug for SwitchRecord {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SwitchRecord")
            .field("created_at", &self.created_at)
            .field("provider_id", &self.provider_id)
            .field("provider_name", &self.provider_name)
            .field("model", &self.model)
            .field("changes", &self.changes)
            .finish()
    }
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum PendingOperation {
    Apply { record: SwitchRecord },
    Undo { record: SwitchRecord },
    /// A tracked write made by the settings injector. `next_meta` is installed only after
    /// recovery confirms the file reached the After state. Provider history is untouched.
    InjectorApply { record: crate::inject::InjectorRecord, next_meta: crate::inject::InjectorMeta },
    /// A tracked restore/update that returns one or more managed fields toward their captured
    /// originals (or removes them when originally absent).
    InjectorRestore { record: crate::inject::InjectorRecord, next_meta: crate::inject::InjectorMeta },
}

impl PendingOperation {
    pub fn record(&self) -> Option<&SwitchRecord> {
        match self {
            Self::Apply { record } | Self::Undo { record } => Some(record),
            Self::InjectorApply { .. } | Self::InjectorRestore { .. } => None,
        }
    }
}

#[derive(Clone, Serialize, Deserialize)]
pub struct AppData {
    pub version: u32,
    pub next_id: u64,
    pub providers: Vec<Provider>,
    /// Oldest first; the final item is the only switch eligible for undo.
    pub history: Vec<SwitchRecord>,
    /// A write-ahead operation that has not yet been finalized in the vault.
    /// Recovery compares these changes with the actual Claude settings file.
    #[serde(default)]
    pub pending: Option<PendingOperation>,
    /// Values written by the settings injector and the originals captured before its first
    /// write. Defaulted so provider vaults created by older versions load unchanged.
    #[serde(default)]
    pub injector: crate::inject::InjectorMeta,
}

impl Default for AppData {
    fn default() -> Self {
        Self {
            version: DATA_VERSION,
            next_id: 1,
            providers: Vec::new(),
            history: Vec::new(),
            pending: None,
            injector: crate::inject::InjectorMeta::default(),
        }
    }
}

impl fmt::Debug for AppData {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AppData")
            .field("version", &self.version)
            .field("next_id", &self.next_id)
            .field("providers", &self.providers)
            .field("history", &self.history)
            .field("pending", &self.pending.as_ref().map(PendingOperation::record))
            .field("injector_fields", &self.injector.entries.iter().map(|e| e.field.id()).collect::<Vec<_>>())
            .finish()
    }
}

impl AppData {
    pub fn add_provider(&mut self, draft: ProviderDraft) -> Result<u64, String> {
        let mut provider = validate_provider_draft(&draft)?;
        let id = self.next_id;
        let next_id = id.checked_add(1).ok_or_else(|| "供应商标识已耗尽".to_string())?;
        provider.id = id;
        self.providers.push(provider);
        self.next_id = next_id;
        Ok(id)
    }

    pub fn update_provider(&mut self, id: u64, draft: ProviderDraft) -> Result<(), String> {
        let mut provider = validate_provider_draft(&draft)?;
        provider.id = id;
        let previous = self
            .providers
            .iter()
            .find(|p| p.id == id)
            .ok_or_else(|| "找不到要修改的供应商".to_string())?;
        // A plain CLI edit keeps verified metadata for models that are still listed.
        provider.model_context_windows = previous
            .model_context_windows
            .iter()
            .filter(|(model, _)| provider.models.iter().any(|candidate| candidate == *model))
            .map(|(model, &tokens)| (model.clone(), tokens))
            .collect();
        provider.model_output_tokens = previous
            .model_output_tokens
            .iter()
            .filter(|(model, _)| provider.models.iter().any(|candidate| candidate == *model))
            .map(|(model, &tokens)| (model.clone(), tokens))
            .collect();
        let slot = self.providers.iter_mut().find(|p| p.id == id).expect("provider exists");
        *slot = provider;
        Ok(())
    }

    /// Replace the verified context-window map after a GUI fetch. Validation happens before
    /// the caller persists the cloned vault.
    pub fn set_provider_context_windows(
        &mut self,
        id: u64,
        windows: BTreeMap<String, u64>,
    ) -> Result<(), String> {
        let provider = self
            .providers
            .iter_mut()
            .find(|p| p.id == id)
            .ok_or_else(|| "找不到要修改的供应商".to_string())?;
        validate_context_windows(&provider.models, &windows)?;
        provider.model_context_windows = windows;
        Ok(())
    }

    /// Replace the verified maximum-output map captured from the provider's model catalog.
    pub fn set_provider_output_tokens(
        &mut self,
        id: u64,
        limits: BTreeMap<String, u64>,
    ) -> Result<(), String> {
        let provider = self
            .providers
            .iter_mut()
            .find(|p| p.id == id)
            .ok_or_else(|| "找不到要修改的供应商".to_string())?;
        validate_output_tokens(&provider.models, &limits)?;
        provider.model_output_tokens = limits;
        Ok(())
    }

    pub fn remove_provider(&mut self, id: u64) -> bool {
        let old_len = self.providers.len();
        self.providers.retain(|p| p.id != id);
        self.providers.len() != old_len
    }

    pub fn provider(&self, id: u64) -> Option<&Provider> {
        self.providers.iter().find(|p| p.id == id)
    }

    pub fn push_record(&mut self, record: SwitchRecord) {
        self.history.push(record);
        if self.history.len() > MAX_HISTORY {
            let excess = self.history.len() - MAX_HISTORY;
            self.history.drain(..excess);
        }
    }

    pub fn last_record(&self) -> Option<&SwitchRecord> {
        self.history.last()
    }

    pub fn pop_record(&mut self) -> Option<SwitchRecord> {
        self.history.pop()
    }

    /// Validate decrypted data before trusting it. This does not normalize or
    /// mutate stored values.
    pub fn validate_integrity(&self) -> Result<(), String> {
        if self.version != DATA_VERSION {
            return Err(format!("不支持的本地数据版本：{}", self.version));
        }
        if self.next_id == 0 {
            return Err("本地数据损坏：供应商标识计数器无效".to_string());
        }
        if self.history.len() > MAX_HISTORY {
            return Err("本地数据损坏：历史记录超出上限".to_string());
        }
        let mut ids = HashSet::new();
        for provider in &self.providers {
            if provider.id == 0 || !ids.insert(provider.id) {
                return Err("本地数据损坏：供应商标识重复或无效".to_string());
            }
            if provider.id >= self.next_id {
                return Err("本地数据损坏：供应商标识超出计数器".to_string());
            }
            let draft = ProviderDraft {
                name: provider.name.clone(),
                base_url: provider.base_url.clone(),
                models_url: provider.models_url.clone().unwrap_or_default(),
                auth: provider.auth,
                api_key: provider.api_key.clone(),
                models: provider.models.clone(),
            };
            let normalized = validate_provider_draft(&draft).map_err(|e| {
                format!("本地数据损坏：{}", e)
            })?;
            if normalized.name != provider.name
                || normalized.base_url != provider.base_url
                || normalized.models_url != provider.models_url
                || normalized.api_key != provider.api_key
                || normalized.models != provider.models
            {
                return Err("本地数据损坏：供应商字段未规范化".to_string());
            }
            validate_context_windows(&provider.models, &provider.model_context_windows).map_err(|e| {
                format!("本地数据损坏：{e}")
            })?;
            validate_output_tokens(&provider.models, &provider.model_output_tokens).map_err(|e| {
                format!("本地数据损坏：{e}")
            })?;
        }
        for record in &self.history {
            validate_record(record)?;
        }
        self.injector.validate()?;
        if let Some(pending) = &self.pending {
            match pending {
                PendingOperation::Apply { record } | PendingOperation::Undo { record } => validate_record(record)?,
                PendingOperation::InjectorApply { record, next_meta }
                | PendingOperation::InjectorRestore { record, next_meta } => {
                    record.validate()?;
                    next_meta.validate()?;
                }
            }
        }
        Ok(())
    }
}

fn validate_record(record: &SwitchRecord) -> Result<(), String> {
    if record.changes.is_empty() {
        return Err("本地数据损坏：切换记录没有字段变化".to_string());
    }
    for change in &record.changes {
        if change.before == change.after {
            return Err("本地数据损坏：切换记录包含无变化的字段".to_string());
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mask_keeps_fixed_suffix_and_hides_short_keys() {
        assert_eq!(mask_key(""), "（未设置）");
        assert_eq!(mask_key("short-key"), "***************");
        assert_eq!(mask_key(&"x".repeat(19)), "***************");
        let key = "sk-e45tget-0123456789abcdefghijklmnopqrstuvwxyz";
        assert_eq!(mask_key(key), "sk-e45tget***************");
        assert!(!mask_key(key).contains("0123456789"));
        let different_len = &key[..key.len() - 5];
        assert_eq!(mask_key(key), mask_key(different_len));
    }

    #[test]
    fn base_url_normalization_and_private_lan_http_rule() {
        assert_eq!(
            normalize_base_url(" https://opencode.ai/inference/go/anthropic/ ").unwrap(),
            "https://opencode.ai/inference/go/anthropic"
        );
        assert_eq!(
            normalize_base_url("http://127.0.0.1:4321/").unwrap(),
            "http://127.0.0.1:4321"
        );
        assert_eq!(normalize_base_url("HTTP://LOCALHOST:8080/").unwrap(), "http://LOCALHOST:8080");
        for allowed in [
            "http://127.0.0.2:4321/",
            "http://10.0.0.1/",
            "http://10.255.255.254:3425",
            "http://172.16.0.1/",
            "http://172.31.255.254:3425/",
            "http://192.168.0.1/",
            "http://192.168.1.12:3425/",
            "http://[::1]:3425/",
            "http://[fc00::1]:3425/",
            "http://[fd12:3456::1]/",
        ] {
            let normalized = normalize_base_url(allowed).unwrap_or_else(|e| panic!("{allowed}: {e}"));
            assert!(!normalized.ends_with('/'), "{allowed} -> {normalized}");
            assert!(normalized.starts_with("http://"), "{allowed} -> {normalized}");
        }
        assert_eq!(
            normalize_base_url("http://192.168.1.12:3425/").unwrap(),
            "http://192.168.1.12:3425"
        );
        for rejected in [
            "http://example.com",
            "http://localhost.evil.com",
            "http://192.168.1.12.evil.com",
            "http://8.8.8.8:3425",
            "http://172.15.255.255",
            "http://172.32.0.1",
            "http://192.169.0.1",
            "http://100.64.0.1",
            "http://2130706433",
            "http://[2001:db8::1]",
            "http://[::ffff:192.168.1.12]",
        ] {
            let error = normalize_base_url(rejected).unwrap_err();
            assert!(error.contains("局域网私有地址"), "{rejected}: {error}");
        }
        assert!(normalize_base_url("ftp://example.com").is_err());
        assert!(normalize_base_url("https://user:pass@example.com").is_err());
        assert!(normalize_base_url("https://example.com?token=x").is_err());
        assert!(normalize_base_url("https://example.com:abc").is_err());
        assert!(normalize_base_url("https://example.com:99999").is_err());
    }

    #[test]
    fn endpoint_is_consistent_with_messages_api() {
        assert_eq!(
            messages_endpoint("https://opencode.ai/inference/go/anthropic"),
            "https://opencode.ai/inference/go/anthropic/v1/messages"
        );
        assert_eq!(
            messages_endpoint("http://127.0.0.1:1234/"),
            "http://127.0.0.1:1234/v1/messages"
        );
    }

    #[test]
    fn claude_base_url_rejects_openai_v1_suffix_but_inspection_normalization_keeps_it() {
        // 现有 Claude 配置仍可被只读展示；只有保存、检测与应用前才拒绝这份无效地址。
        assert_eq!(
            normalize_base_url("https://api.minimax.cn/v1/").unwrap(),
            "https://api.minimax.cn/v1"
        );
        for invalid in [
            "https://api.minimax.cn/v1",
            "https://api.minimax.cn/v1/",
            "https://example.com/gateway/v1",
            "https://example.com/V1/",
        ] {
            let error = validate_claude_base_url(invalid).unwrap_err();
            assert!(error.contains("不能以 /v1 结尾"), "{invalid}: {error}");
            assert!(error.contains("https://api.minimax.cn/anthropic"), "{invalid}: {error}");
            let draft = ProviderDraft {
                name: "MiniMax".into(),
                base_url: invalid.into(),
                models_url: String::new(),
                auth: AuthMode::ApiKey,
                api_key: "sk-test-0123456789abcdef".into(),
                models: vec!["MiniMax-M4".into()],
            };
            assert!(validate_provider_draft(&draft).is_err(), "{invalid}");
        }
        for valid in [
            "https://api.minimax.cn/anthropic",
            "https://api.minimax.cn/anthropic/",
            "https://example.com/v1/chat",
            "https://example.com/v10",
            "http://127.0.0.1:1234",
            "http://192.168.1.12:3425",
        ] {
            assert!(validate_claude_base_url(valid).is_ok(), "{valid}");
        }
    }

    #[test]
    fn provider_draft_accepts_private_lan_magpie_gateway() {
        let draft = ProviderDraft {
            name: "本地 Magpie".into(),
            base_url: "http://192.168.1.12:3425/".into(),
            models_url: String::new(),
            auth: AuthMode::Bearer,
            api_key: "sk-magpie-0123456789abcdef".into(),
            models: vec!["group/magpie-cheap-first".into()],
        };
        let provider = validate_provider_draft(&draft).unwrap();
        assert_eq!(provider.base_url, "http://192.168.1.12:3425");
        assert_eq!(messages_endpoint(&provider.base_url), "http://192.168.1.12:3425/v1/messages");
    }

    #[test]
    fn provider_crud_and_history_cap() {
        let mut data = AppData::default();
        let draft = ProviderDraft {
            name: " Demo ".into(),
            base_url: "https://example.com/".into(),
            models_url: String::new(),
            auth: AuthMode::Bearer,
            api_key: "sk-demo-0123456789abcdef".into(),
            models: vec![" model-a ".into(), "model-a".into(), "model-b".into()],
        };
        let id = data.add_provider(draft).unwrap();
        assert_eq!(id, 1);
        assert_eq!(data.provider(id).unwrap().name, "Demo");
        assert_eq!(data.provider(id).unwrap().models, vec!["model-a", "model-b"]);
        let mut updated = ProviderDraft {
            name: "Demo2".into(),
            base_url: "https://example.com/api".into(),
            models_url: String::new(),
            auth: AuthMode::ApiKey,
            api_key: "sk-demo2-0123456789abcdef".into(),
            models: vec!["m".into()],
        };
        data.update_provider(id, updated.clone()).unwrap();
        assert_eq!(data.provider(id).unwrap().auth, AuthMode::ApiKey);
        for _ in 0..(MAX_HISTORY + 5) {
            data.push_record(SwitchRecord {
                created_at: "t".into(),
                provider_id: id,
                provider_name: "Demo2".into(),
                model: "m".into(),
                changes: vec![FieldChange {
                    env_key: "ANTHROPIC_MODEL".into(),
                    before: Some("a".into()),
                    after: Some("m".into()),
                }],
            });
        }
        assert_eq!(data.history.len(), MAX_HISTORY);
        assert_eq!(data.next_id, 2);
        data.validate_integrity().unwrap();
        updated.models.clear();
        assert!(data.update_provider(id, updated).is_err());
        assert!(data.remove_provider(id));
        assert!(data.provider(id).is_none());
    }

    #[test]
    fn models_list_url_normalization_is_independent_from_claude_base_url() {
        assert_eq!(normalize_models_list_url("   ").unwrap(), None);
        assert_eq!(normalize_models_list_url("").unwrap(), None);
        for (input, expected) in [
            (" https://api.minimax.cn/v1/ ", "https://api.minimax.cn/v1"),
            (
                "https://api.minimax.cn/v1/models",
                "https://api.minimax.cn/v1",
            ),
            (
                "https://api.minimax.cn/v1/models/",
                "https://api.minimax.cn/v1",
            ),
            (
                "HTTP://127.0.0.1:8080/v1/MODELS",
                "http://127.0.0.1:8080/v1",
            ),
            (
                "http://192.168.1.12:3425/gateway/v1/",
                "http://192.168.1.12:3425/gateway/v1",
            ),
            (
                "https://api.minimax.cn/models",
                "https://api.minimax.cn",
            ),
        ] {
            assert_eq!(
                normalize_models_list_url(input).unwrap().as_deref(),
                Some(expected),
                "input={input}"
            );
        }
        for invalid in [
            "ftp://api.minimax.cn/v1",
            "https://user:pass@api.minimax.cn/v1",
            "https://api.minimax.cn/v1?token=x",
            "http://api.minimax.cn/v1",
            "https://api.minimax.cn:abc/v1",
        ] {
            let error = normalize_models_list_url(invalid).unwrap_err();
            assert!(error.contains("模型列表地址"), "{invalid}: {error}");
            assert!(!error.contains("Base URL"), "{invalid}: {error}");
        }
    }

    #[test]
    fn provider_draft_normalizes_optional_models_url_and_old_provider_json_still_loads() {
        let draft = ProviderDraft {
            name: "MiniMax".into(),
            base_url: "https://api.minimax.cn/anthropic/".into(),
            models_url: " https://api.minimax.cn/v1/models/ ".into(),
            auth: AuthMode::ApiKey,
            api_key: "sk-minimax-0123456789abcdef".into(),
            models: vec!["MiniMax-M4".into()],
        };
        let provider = validate_provider_draft(&draft).unwrap();
        assert_eq!(
            provider.base_url,
            "https://api.minimax.cn/anthropic",
            "Claude 主地址必须保持 Anthropic 前缀"
        );
        assert_eq!(
            provider.models_url.as_deref(),
            Some("https://api.minimax.cn/v1")
        );
        assert_eq!(
            provider.messages_endpoint(),
            "https://api.minimax.cn/anthropic/v1/messages"
        );

        let mut blank = draft.clone();
        blank.models_url = "   ".into();
        assert_eq!(validate_provider_draft(&blank).unwrap().models_url, None);

        let mut bad_base = draft.clone();
        bad_base.base_url = "https://api.minimax.cn/v1".into();
        bad_base.models_url = "https://api.minimax.cn/v1".into();
        assert!(validate_provider_draft(&bad_base)
            .unwrap_err()
            .contains("不能以 /v1 结尾"));

        // 升级前保存的加密库 JSON 没有 models_url；必须按“未设置”加载并可重新序列化。
        let old_json = r#"{
            "version": 1,
            "next_id": 2,
            "providers": [{
                "id": 1,
                "name": "旧供应商",
                "base_url": "https://api.minimax.cn/anthropic",
                "auth": "api_key",
                "api_key": "sk-old-0123456789abcdef",
                "models": ["MiniMax-M4"]
            }],
            "history": []
        }"#;
        let data: AppData = serde_json::from_str(old_json).unwrap();
        let old = data.provider(1).unwrap();
        assert_eq!(old.models_url, None);
        assert_eq!(old.auth, AuthMode::ApiKey);
        data.validate_integrity().unwrap();
        let serialized = serde_json::to_string(&data).unwrap();
        assert!(!serialized.contains("models_url"), "未设置时不写冗余字段");

        let mut with_models = data.clone();
        let new_id = with_models.add_provider(draft).unwrap();
        assert_eq!(new_id, 2, "旧库的 next_id 必须继续递增");
        let serialized = serde_json::to_string(&with_models).unwrap();
        assert!(serialized.contains(r#""models_url":"https://api.minimax.cn/v1""#));
        let reloaded: AppData = serde_json::from_str(&serialized).unwrap();
        assert_eq!(
            reloaded.provider(new_id).unwrap().models_url.as_deref(),
            Some("https://api.minimax.cn/v1")
        );
        assert_eq!(reloaded.provider(1).unwrap().models_url, None);
        reloaded.validate_integrity().unwrap();

        // 即使内存中对象被篡改成未规范化形式，完整性校验也会拒绝。
        let mut tampered = reloaded;
        tampered
            .providers
            .iter_mut()
            .find(|p| p.id == new_id)
            .unwrap()
            .models_url = Some("https://api.minimax.cn/v1/models/".into());
        assert!(tampered.validate_integrity().is_err());
    }

    #[test]
    fn one_million_windows_declare_the_marker_and_never_double_it() {
        assert_eq!(claude_env_model_id("glm-5", None), "glm-5");
        assert_eq!(claude_env_model_id("glm-5", Some(200_000)), "glm-5");
        assert_eq!(claude_env_model_id("glm-5", Some(999_999)), "glm-5");
        assert_eq!(claude_env_model_id("glm-5", Some(1_000_000)), "glm-5[1m]");
        assert_eq!(claude_env_model_id("glm-5", Some(2_000_000)), "glm-5[1m]");
        assert_eq!(claude_env_model_id(" glm-5 ", Some(1_048_576)), "glm-5[1m]");
        // Already-marked IDs are left as-is in any letter case.
        for marked in ["glm-5[1m]", "glm-5[1M]", "vendor/model-x[1m]"] {
            assert_eq!(claude_env_model_id(marked, Some(1_000_000)), marked);
            assert_eq!(claude_env_model_id(marked, None), marked);
        }
        // Native claude-* IDs are declared the same way; the marker is what Claude Code reads.
        assert_eq!(claude_env_model_id("claude-sonnet-5-5", Some(1_000_000)), "claude-sonnet-5-5[1m]");
    }

    #[test]
    fn context_marker_is_ignored_when_matching_the_active_model() {
        assert!(same_model_ignoring_context_marker("glm-5[1m]", "glm-5"));
        assert!(same_model_ignoring_context_marker("glm-5", "glm-5[1m]"));
        assert!(same_model_ignoring_context_marker("glm-5[1M]", " glm-5[1m] "));
        assert!(same_model_ignoring_context_marker("glm-5", "glm-5"));
        assert!(same_model_ignoring_context_marker("中文模型[1m]", "中文模型[1M]"));
        assert!(!same_model_ignoring_context_marker("glm-5-air", "glm-5"));
        assert!(!same_model_ignoring_context_marker("glm-5[1m]", "glm-5-air"));
        assert!(!same_model_ignoring_context_marker("glm-5[1m]x", "glm-5"), "only an exact trailing marker is stripped");
        assert!(!same_model_ignoring_context_marker("glm-5[2m]", "glm-5"));
    }
}
