//! netcheck：主动的 Key / 模型可用性检测，以及供应商模型列表拉取。
//!
//! 只由用户主动点击触发：向选定 Provider 的 `messages_endpoint()` 发送一条最小的
//! Anthropic Messages 请求（内容只有 "hi"），根据 HTTP 状态与响应结构给出脱敏结论。
//! 模型列表拉取默认使用同一套凭据与传输访问 `GET {Base URL}/v1/models`；
//! 若供应商设置了可选的“模型列表地址（OpenAI 兼容）”，则请求 `GET {该地址}/models`。
//! 本模块不写日志、不读写文件或配置，只访问所选 Provider 的端点。
//!
//! 实现要点：
//! - 无代理参数的旧接口保留原传输：Windows 走 WinHTTP（系统代理自动发现，回环及局域网私有地址
//!   NO_PROXY 直连），其他平台走 ureq 环境代理。始终校验证书、不跟随重定向。
//! - `*_with_proxy` 读取保存的代理偏好：启用时必须显式走所选 SOCKS5 或 HTTP 代理（HTTPS 经
//!   CONNECT 隧道），包括本地地址在内都不回退系统/环境代理；关闭时直接连接。显式代理统一走
//!   `proxy::configure_agent` 的 ureq + rustls（WinHTTP 不支持 SOCKS5）。代理凭据只交给代理，
//!   不写日志、不进结果摘要、不发给上游供应商。
//! - 阻塞传输调用放在工作线程里；调用线程以 ≤250ms 的粒度轮询取消与总 deadline。
//! - 响应体最多读取 1 MiB（超出返回 ProtocolError）。

use std::collections::{BTreeMap, HashSet};
#[cfg(windows)]
use std::ffi::c_void;
use std::io::Read as _;
#[cfg(windows)]
use std::ptr;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use crate::model::{
    is_local_or_private_host, messages_endpoint, normalize_base_url, normalize_models_list_url,
    validate_claude_base_url, AuthMode, Provider,
};
use crate::proxy::{self, ProxyConfig, ProxyRoute};
use zeroize::Zeroize;

pub const DEFAULT_TIMEOUT: Duration = Duration::from_secs(15);

/// 响应体上限：1 MiB。
const MAX_BODY_BYTES: usize = 1024 * 1024;
/// 等待响应时，调用线程检查 cancel / deadline 的最长间隔。
const POLL_SLICE: Duration = Duration::from_millis(250);
/// 每次 WinHttpReadData 的最大分片，避免按服务端宣称的大小一次性分配。
const READ_CHUNK: usize = 64 * 1024;
/// 每页请求的条数上限（Anthropic Models API 允许的最大值）。
pub const MODELS_PAGE_LIMIT: usize = 1000;
/// 分页保护：避免异常的 has_more / last_id 让一次拉取无休止地发请求。
pub const MAX_MODEL_PAGES: usize = 20;
/// 单次拉取累积的模型 ID 数量上限。
pub const MAX_MODELS: usize = 5000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KeyCheckStatus {
    Usable,
    AuthFailed,
    Forbidden,
    PaymentRequired,
    RateLimited,
    ModelOrEndpointUnavailable,
    BadRequest,
    ServerError,
    NetworkError,
    Timeout,
    Cancelled,
    ProtocolError,
    InvalidInput,
}

/// Raw upstream HTTP response for the GUI's explicit connection-test result dialog.
/// Never logged, persisted, or emitted by the CLI. Invalid UTF-8 is replaced lossily;
/// `truncated` means the capture hit the bounded-read limit.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RawHttpResponse {
    pub status: u16,
    pub body: String,
    pub truncated: bool,
}

#[derive(Clone, Debug)]
pub struct KeyCheckResult {
    pub status: KeyCheckStatus,
    pub http_status: Option<u16>,
    pub elapsed_ms: u64,
    /// 中文一行，可直接显示；不包含 Key/Token、响应原文或请求头。
    pub summary: String,
    /// 仅成功时存在：首个 text 块清理后的短摘录，≤80 个字符。
    pub reply_preview: Option<String>,
    /// Unmodified (bounded) HTTP response bytes for the in-memory GUI result dialog.
    pub raw_http: Option<RawHttpResponse>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ModelListStatus {
    Success,
    Empty,
    AuthFailed,
    Forbidden,
    PaymentRequired,
    RateLimited,
    EndpointUnavailable,
    BadRequest,
    ServerError,
    NetworkError,
    Timeout,
    Cancelled,
    ProtocolError,
    InvalidInput,
}

/// 模型列表拉取结果。`summary` 只含本模块生成的中文说明，不含 Key 或响应原文。
#[derive(Clone, Debug)]
pub struct ModelListResult {
    pub status: ModelListStatus,
    pub http_status: Option<u16>,
    pub elapsed_ms: u64,
    pub summary: String,
    /// 按服务端返回顺序去重后的模型 ID；仅在 Success 时非空。
    pub models: Vec<String>,
    /// Context windows returned by the vendor for models in `models` (validated token counts).
    pub context_windows: BTreeMap<String, u64>,
    /// Maximum output tokens per model declared by the vendor's model metadata. Absence is
    /// normal; a response's own `max_tokens` limit is never inferred from anything else.
    pub output_tokens: BTreeMap<String, u64>,
}

pub fn check_key(provider: &Provider, model: &str, cancel: &AtomicBool) -> KeyCheckResult {
    check_key_with_timeout(provider, model, cancel, DEFAULT_TIMEOUT)
}

pub fn check_key_with_timeout(
    provider: &Provider,
    model: &str,
    cancel: &AtomicBool,
    timeout: Duration,
) -> KeyCheckResult {
    check_key_with_route(provider, model, cancel, timeout, None)
}

/// Key check using the saved proxy preference: enabled uses only the configured SOCKS5 or
/// HTTP proxy; disabled forces a direct connection. Unlike the legacy functions above there
/// is no system/environment proxy fallback.
pub fn check_key_with_proxy(
    provider: &Provider,
    model: &str,
    cancel: &AtomicBool,
    timeout: Duration,
    config: &ProxyConfig,
) -> KeyCheckResult {
    let started = Instant::now();
    let route = match ProxyRoute::from_config(config) {
        Ok(route) => route,
        Err(err) => {
            return text_result(
                KeyCheckStatus::InvalidInput,
                None,
                started,
                &format!("代理设置无效：{err}"),
            );
        }
    };
    check_key_with_route(provider, model, cancel, timeout, Some(route))
}

fn check_key_with_route(
    provider: &Provider,
    model: &str,
    cancel: &AtomicBool,
    timeout: Duration,
    route: Option<ProxyRoute>,
) -> KeyCheckResult {
    let started = Instant::now();

    if cancel.load(Ordering::SeqCst) {
        return text_result(KeyCheckStatus::Cancelled, None, started, "检测已取消");
    }

    let prepared = match prepare_request(provider, model) {
        Ok(prepared) => prepared,
        Err(reason) => {
            return text_result(
                KeyCheckStatus::InvalidInput,
                None,
                started,
                &format!("输入无效：{reason}"),
            );
        }
    };

    if timeout.is_zero() {
        return timeout_result(started);
    }

    let (tx, rx) = mpsc::sync_channel::<AttemptResult>(1);
    let spawned = std::thread::Builder::new()
        .name("netcheck-http".to_string())
        .spawn(move || {
            let outcome = run_attempt(prepared, timeout, route.as_ref());
            let _ = tx.send(outcome);
        });
    if spawned.is_err() {
        return text_result(
            KeyCheckStatus::NetworkError,
            None,
            started,
            "网络错误：无法启动检测线程",
        );
    }

    loop {
        if cancel.load(Ordering::SeqCst) {
            return text_result(KeyCheckStatus::Cancelled, None, started, "检测已取消");
        }
        let elapsed = started.elapsed();
        if elapsed >= timeout {
            return timeout_result(started);
        }
        let slice = (timeout - elapsed).min(POLL_SLICE);
        match rx.recv_timeout(slice) {
            Ok(attempt) => return finish_attempt(attempt, started),
            Err(mpsc::RecvTimeoutError::Timeout) => continue,
            Err(mpsc::RecvTimeoutError::Disconnected) => {
                return text_result(
                    KeyCheckStatus::NetworkError,
                    None,
                    started,
                    "网络错误：检测线程意外退出",
                );
            }
        }
    }
}

/// 使用供应商的 Base URL、认证方式与 Key 拉取模型列表（默认 15 秒总预算）。
pub fn fetch_models(provider: &Provider, cancel: &AtomicBool) -> ModelListResult {
    fetch_models_with_timeout(provider, cancel, DEFAULT_TIMEOUT)
}

/// 拉取模型列表。支持 Anthropic 标准 `data[].id` 形状与 OpenAI 兼容的
/// `{"object":"list","data":[{"id":"..."}]}`；Anthropic 模式按 `has_more` + `last_id`
/// 自动翻页，设置了 OpenAI 兼容模型列表地址时只请求一次 `{该地址}/models`。
/// 返回前会校验输入、去重、限制页数与数量，并保证所有错误说明都不回显响应正文。
pub fn fetch_models_with_timeout(
    provider: &Provider,
    cancel: &AtomicBool,
    timeout: Duration,
) -> ModelListResult {
    fetch_models_with_route(provider, cancel, timeout, None)
}

/// Model-list fetch using the saved proxy preference (enabled = explicit SOCKS5 / HTTP proxy,
/// disabled = direct). The URL, request headers, response parsing and limits are identical
/// to [`fetch_models_with_timeout`].
pub fn fetch_models_with_proxy(
    provider: &Provider,
    cancel: &AtomicBool,
    timeout: Duration,
    config: &ProxyConfig,
) -> ModelListResult {
    let started = Instant::now();
    let route = match ProxyRoute::from_config(config) {
        Ok(route) => route,
        Err(err) => {
            return models_text_result(
                ModelListStatus::InvalidInput,
                None,
                started,
                &format!("代理设置无效：{err}"),
            );
        }
    };
    fetch_models_with_route(provider, cancel, timeout, Some(route))
}

fn fetch_models_with_route(
    provider: &Provider,
    cancel: &AtomicBool,
    timeout: Duration,
    route: Option<ProxyRoute>,
) -> ModelListResult {
    let started = Instant::now();

    if cancel.load(Ordering::SeqCst) {
        return models_text_result(ModelListStatus::Cancelled, None, started, "拉取已取消");
    }
    if let Err(reason) = validated_models_source(provider) {
        return models_text_result(
            ModelListStatus::InvalidInput,
            None,
            started,
            &format!("输入无效：{reason}"),
        );
    }
    if timeout.is_zero() {
        return models_timeout_result(started);
    }

    // 外层只负责取消/总超时；内层串行拉取分页，并在每页之间共享取消标志。
    // 与 check_key 一样，阻塞的 WinHTTP 调用留在后台线程，UI 线程无需等待。
    let shared_cancel = Arc::new(AtomicBool::new(false));
    let inner_cancel = shared_cancel.clone();
    let worker_provider = provider.clone();
    let (tx, rx) = mpsc::sync_channel::<ModelListResult>(1);
    let spawned = std::thread::Builder::new()
        .name("netcheck-models".to_string())
        .spawn(move || {
            let outcome = fetch_models_worker(&worker_provider, &inner_cancel, started, timeout, route.as_ref());
            let _ = tx.send(outcome);
        });
    if spawned.is_err() {
        return models_text_result(
            ModelListStatus::NetworkError,
            None,
            started,
            "网络错误：无法启动拉取线程",
        );
    }

    loop {
        if cancel.load(Ordering::SeqCst) {
            shared_cancel.store(true, Ordering::SeqCst);
            return models_text_result(ModelListStatus::Cancelled, None, started, "拉取已取消");
        }
        let elapsed = started.elapsed();
        if elapsed >= timeout {
            shared_cancel.store(true, Ordering::SeqCst);
            return models_timeout_result(started);
        }
        let slice = (timeout - elapsed).min(POLL_SLICE);
        match rx.recv_timeout(slice) {
            Ok(result) => return result,
            Err(mpsc::RecvTimeoutError::Timeout) => continue,
            Err(mpsc::RecvTimeoutError::Disconnected) => {
                return models_text_result(
                    ModelListStatus::NetworkError,
                    None,
                    started,
                    "网络错误：拉取线程意外退出",
                );
            }
        }
    }
}

fn models_text_result(
    status: ModelListStatus,
    http_status: Option<u16>,
    started: Instant,
    text: &str,
) -> ModelListResult {
    let ms = elapsed_ms(started);
    let summary = match http_status {
        Some(code) => format!("{text}（HTTP {code}，{ms} ms）"),
        None => format!("{text}（{ms} ms）"),
    };
    ModelListResult {
        status,
        http_status,
        elapsed_ms: ms,
        summary,
        models: Vec::new(),
        context_windows: BTreeMap::new(),
        output_tokens: BTreeMap::new(),
    }
}

fn models_timeout_result(started: Instant) -> ModelListResult {
    models_text_result(
        ModelListStatus::Timeout,
        None,
        started,
        "拉取超时：在限定时间内未完成模型列表拉取，请检查网络或稍后重试",
    )
}

fn fetch_models_worker(
    provider: &Provider,
    cancel: &AtomicBool,
    started: Instant,
    timeout: Duration,
    route: Option<&ProxyRoute>,
) -> ModelListResult {
    let mut models: Vec<String> = Vec::new();
    let mut context_windows: BTreeMap<String, u64> = BTreeMap::new();
    let mut output_tokens: BTreeMap<String, u64> = BTreeMap::new();
    let mut seen: HashSet<String> = HashSet::new();
    let mut seen_cursors: HashSet<String> = HashSet::new();
    let mut cursor: Option<String> = None;
    let mut pages = 0usize;
    let custom_openai = provider
        .models_url
        .as_deref()
        .is_some_and(|url| !url.trim().is_empty());

    loop {
        if cancel.load(Ordering::SeqCst) {
            return models_text_result(ModelListStatus::Cancelled, None, started, "拉取已取消");
        }
        let elapsed = started.elapsed();
        if elapsed >= timeout {
            return models_timeout_result(started);
        }

        let path = if custom_openai {
            // OpenAI 兼容 /models：只请求一次，不追加 Anthropic 分页参数。
            "/models".to_string()
        } else {
            let query = match cursor.as_deref() {
                Some(after) => format!(
                    "limit={MODELS_PAGE_LIMIT}&after_id={}",
                    percent_encode_query_value(after)
                ),
                None => format!("limit={MODELS_PAGE_LIMIT}"),
            };
            format!("/v1/models?{query}")
        };
        let prepared = match prepare_models_get(provider, &path) {
            Ok(prepared) => prepared,
            Err(reason) => {
                return models_text_result(
                    ModelListStatus::InvalidInput,
                    None,
                    started,
                    &format!("输入无效：{reason}"),
                );
            }
        };

        let (status, body) = match run_attempt(prepared, timeout - elapsed, route) {
            AttemptResult::Response { status, body, .. } => (status, body),
            AttemptResult::Timeout => return models_timeout_result(started),
            AttemptResult::Cancelled => {
                return models_text_result(ModelListStatus::Cancelled, None, started, "拉取已取消");
            }
            AttemptResult::ProxyAuth => {
                return models_text_result(
                    ModelListStatus::NetworkError,
                    None,
                    started,
                    "代理认证失败：请检查代理用户名和密码",
                );
            }
            AttemptResult::Network => {
                return models_text_result(
                    ModelListStatus::NetworkError,
                    None,
                    started,
                    "网络错误：无法连接到服务或 TLS 校验失败",
                );
            }
            AttemptResult::TooLarge => {
                return models_text_result(
                    ModelListStatus::ProtocolError,
                    None,
                    started,
                    "协议错误：响应超过 1 MiB 上限",
                );
            }
        };
        if status != 200 {
            return models_http_result(status, started, custom_openai);
        }

        let page = match parse_models_page(&body) {
            Ok(page) => page,
            Err(reason) => {
                return models_text_result(
                    ModelListStatus::ProtocolError,
                    Some(200),
                    started,
                    &format!("协议错误：{reason}"),
                );
            }
        };
        pages += 1;
        // First occurrence wins, matching the order in which duplicate IDs are folded into
        // `models`. Metadata from a repeated ID on a later page is ignored.
        for (id, tokens) in page.context_windows {
            if !seen.contains(&id) {
                context_windows.insert(id, tokens);
            }
        }
        for (id, tokens) in page.output_tokens {
            if !seen.contains(&id) {
                output_tokens.insert(id, tokens);
            }
        }
        for id in page.models {
            if seen.insert(id.clone()) {
                if models.len() >= MAX_MODELS {
                    return models_text_result(
                        ModelListStatus::ProtocolError,
                        Some(200),
                        started,
                        &format!("协议错误：模型数量超过 {MAX_MODELS} 个上限，已停止拉取"),
                    );
                }
                models.push(id);
            }
        }

        // 自定义 OpenAI 兼容地址按单次 GET 使用：data[].id 即完整结果。
        if custom_openai || !page.has_more {
            let ms = elapsed_ms(started);
            let source_label = if custom_openai {
                "OpenAI 兼容列表".to_string()
            } else {
                format!("{pages} 页")
            };
            if models.is_empty() {
                return ModelListResult {
                    status: ModelListStatus::Empty,
                    http_status: Some(200),
                    elapsed_ms: ms,
                    summary: format!("接口调用成功，但未返回任何模型（HTTP 200，{ms} ms）"),
                    models,
                    context_windows: BTreeMap::new(),
                    output_tokens: BTreeMap::new(),
                };
            }
            return ModelListResult {
                status: ModelListStatus::Success,
                http_status: Some(200),
                elapsed_ms: ms,
                summary: format!(
                    "已拉取 {} 个模型（{source_label}，HTTP 200，{ms} ms）",
                    models.len()
                ),
                models,
                context_windows,
                output_tokens,
            };
        }

        if pages >= MAX_MODEL_PAGES {
            return models_text_result(
                ModelListStatus::ProtocolError,
                Some(200),
                started,
                &format!("协议错误：模型分页超过 {MAX_MODEL_PAGES} 页上限，已停止拉取"),
            );
        }
        let Some(next) = page.last_id else {
            return models_text_result(
                ModelListStatus::ProtocolError,
                Some(200),
                started,
                "协议错误：服务表示还有更多模型，但响应缺少 last_id，无法继续拉取",
            );
        };
        if !seen_cursors.insert(next.clone()) {
            return models_text_result(
                ModelListStatus::ProtocolError,
                Some(200),
                started,
                "协议错误：分页游标重复，已停止拉取",
            );
        }
        cursor = Some(next);
    }
}

fn models_http_result(status: u16, started: Instant, custom_openai: bool) -> ModelListResult {
    let not_found = if custom_openai {
        "模型列表接口不可用：请检查“模型列表地址（OpenAI 兼容）”是否正确（通常以 /v1 结尾，将请求 /models）；也可以清空该地址改用主 Base URL，或手动填写模型 ID"
    } else {
        "模型列表接口不可用：请确认供应商支持 GET /v1/models 且 Base URL 正确；也可以手动填写模型 ID"
    };
    let bad_request = if custom_openai {
        "请求无效：无法拉取模型列表，请检查“模型列表地址（OpenAI 兼容）”是否正确；也可以手动填写模型 ID"
    } else {
        "请求无效：无法拉取模型列表，该供应商可能不支持 /v1/models 或参数"
    };
    match status {
        401 => models_text_result(
            ModelListStatus::AuthFailed,
            Some(401),
            started,
            "认证失败：API Key 或 Token 无效，无法拉取模型列表",
        ),
        403 => models_text_result(
            ModelListStatus::Forbidden,
            Some(403),
            started,
            "访问被拒绝：该 Key 无权查看模型列表",
        ),
        402 => models_text_result(
            ModelListStatus::PaymentRequired,
            Some(402),
            started,
            "账户余额或套餐额度不足：请充值或检查订阅后重试",
        ),
        429 => models_text_result(
            ModelListStatus::RateLimited,
            Some(429),
            started,
            "请求被限流，暂无法拉取模型列表，请稍后重试",
        ),
        404 => models_text_result(
            ModelListStatus::EndpointUnavailable,
            Some(404),
            started,
            not_found,
        ),
        400 => models_text_result(
            ModelListStatus::BadRequest,
            Some(400),
            started,
            bad_request,
        ),
        code @ 400..=499 => models_text_result(
            ModelListStatus::BadRequest,
            Some(code),
            started,
            "请求无效：服务返回了客户端错误，无法拉取模型列表",
        ),
        code @ 500..=599 => models_text_result(
            ModelListStatus::ServerError,
            Some(code),
            started,
            "服务端错误：服务暂时不可用，请稍后重试",
        ),
        code @ 200..=299 => models_text_result(
            ModelListStatus::ProtocolError,
            Some(code),
            started,
            "协议错误：服务返回了非预期的成功状态",
        ),
        code => models_text_result(
            ModelListStatus::ProtocolError,
            Some(code),
            started,
            "协议错误：服务返回了非预期的 HTTP 状态",
        ),
    }
}

struct ModelsPage {
    models: Vec<String>,
    context_windows: BTreeMap<String, u64>,
    output_tokens: BTreeMap<String, u64>,
    has_more: bool,
    last_id: Option<String>,
}

fn context_tokens_value(value: &serde_json::Value) -> Option<u64> {
    let tokens = match value {
        serde_json::Value::Number(number) => number.as_u64()?,
        serde_json::Value::String(text) => {
            let text = text.trim();
            if text.is_empty() || text.len() > 12 || !text.bytes().all(|b| b.is_ascii_digit()) {
                return None;
            }
            text.parse::<u64>().ok()?
        }
        _ => return None,
    };
    crate::model::valid_context_window(tokens).then_some(tokens)
}

/// Reviewed vendor extensions that describe the model's input/context window. Deliberately
/// excludes `max_tokens`/`max_output_tokens`, which are output limits. Missing, malformed or
/// implausible values are ignored per field, and absence is normal (many gateways only send id).
fn extract_context_window(item: &serde_json::Value) -> Option<u64> {
    const FIELDS: [&str; 10] = [
        "context_window",
        "contextWindow",
        "context_length",
        "contextLength",
        "max_context_tokens",
        "max_context_length",
        "max_input_tokens",
        "input_token_limit",
        "max_model_len",
        "context_size",
    ];
    for key in FIELDS {
        if let Some(value) = item.get(key).and_then(context_tokens_value) {
            return Some(value);
        }
    }
    for (object, key) in [("limit", "context"), ("top_provider", "context_length")] {
        if let Some(value) = item.get(object).and_then(|v| v.get(key)).and_then(context_tokens_value) {
            return Some(value);
        }
    }
    None
}

fn output_tokens_value(value: &serde_json::Value) -> Option<u64> {
    let tokens = match value {
        serde_json::Value::Number(number) => number.as_u64()?,
        serde_json::Value::String(text) => {
            let text = text.trim();
            if text.is_empty() || text.len() > 12 || !text.bytes().all(|b| b.is_ascii_digit()) {
                return None;
            }
            text.parse::<u64>().ok()?
        }
        _ => return None,
    };
    crate::model::valid_output_limit(tokens).then_some(tokens)
}

/// Maximum-output metadata, kept separate from context limits. Anthropic's Models API uses
/// `max_tokens`; models.dev/OpenRouter-style objects use `limit.output` or
/// `top_provider.max_completion_tokens`; several compatible gateways use the remaining names.
/// Anything else (including missing/zero/float/negative values) is ignored rather than guessed.
fn extract_output_limit(item: &serde_json::Value) -> Option<u64> {
    const FIELDS: [&str; 6] = [
        "max_tokens",
        "max_output_tokens",
        "max_completion_tokens",
        "maxOutputTokens",
        "max_output_length",
        "output_token_limit",
    ];
    for key in FIELDS {
        if let Some(value) = item.get(key).and_then(output_tokens_value) {
            return Some(value);
        }
    }
    for (object, key) in [("limit", "output"), ("top_provider", "max_completion_tokens")] {
        if let Some(value) = item.get(object).and_then(|v| v.get(key)).and_then(output_tokens_value) {
            return Some(value);
        }
    }
    None
}

/// 解析一页模型列表。只接受顶层 `data` 数组（Anthropic / OpenAI 兼容形状），
/// 提取每个对象的字符串 `id`；Anthropic 的 display_name 等展示字段不进入模型配置。
fn parse_models_page(body: &[u8]) -> Result<ModelsPage, &'static str> {
    let value: serde_json::Value =
        serde_json::from_slice(body).map_err(|_| "模型列表响应不是合法 JSON")?;
    let object = value.as_object().ok_or("模型列表响应不是 JSON 对象")?;
    let data = object.get("data").ok_or("模型列表响应缺少 data 数组")?;
    let items = data.as_array().ok_or("模型列表响应的 data 不是数组")?;

    let mut models = Vec::new();
    let mut context_windows = BTreeMap::new();
    let mut output_tokens = BTreeMap::new();
    for item in items {
        let Some(id) = item.get("id").and_then(|v| v.as_str()) else {
            continue;
        };
        let id = id.trim();
        if id.is_empty() || id.chars().any(char::is_control) || id.chars().count() > 200 {
            continue;
        }
        models.push(id.to_string());
        if let Some(tokens) = extract_context_window(item) {
            context_windows.entry(id.to_string()).or_insert(tokens);
        }
        if let Some(tokens) = extract_output_limit(item) {
            output_tokens.entry(id.to_string()).or_insert(tokens);
        }
    }
    if !items.is_empty() && models.is_empty() {
        return Err("模型列表中没有有效的模型 ID");
    }

    let has_more = match object.get("has_more") {
        Some(v) => v.as_bool().ok_or("has_more 不是布尔值")?,
        None => false,
    };
    let last_id = object
        .get("last_id")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    Ok(ModelsPage {
        models,
        context_windows,
        output_tokens,
        has_more,
        last_id,
    })
}

fn percent_encode_query_value(value: &str) -> String {
    let mut encoded = String::new();
    for byte in value.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~') {
            encoded.push(byte as char);
        } else {
            encoded.push_str(&format!("%{byte:02X}"));
        }
    }
    encoded
}

fn elapsed_ms(started: Instant) -> u64 {
    let ms = started.elapsed().as_millis();
    if ms > u64::MAX as u128 { u64::MAX } else { ms as u64 }
}

/// 固定中文模板 + 耗时（无 HTTP 状态时）。
fn text_result(
    status: KeyCheckStatus,
    http_status: Option<u16>,
    started: Instant,
    text: &str,
) -> KeyCheckResult {
    let ms = elapsed_ms(started);
    KeyCheckResult {
        status,
        http_status,
        elapsed_ms: ms,
        summary: format!("{text}（{ms} ms）"),
        reply_preview: None,
        raw_http: None,
    }
}

/// 固定中文模板 + HTTP 状态 + 耗时。
fn http_result(status: KeyCheckStatus, code: u16, started: Instant, text: &str) -> KeyCheckResult {
    let ms = elapsed_ms(started);
    KeyCheckResult {
        status,
        http_status: Some(code),
        elapsed_ms: ms,
        summary: format!("{text}（HTTP {code}，{ms} ms）"),
        reply_preview: None,
        raw_http: None,
    }
}

fn timeout_result(started: Instant) -> KeyCheckResult {
    text_result(
        KeyCheckStatus::Timeout,
        None,
        started,
        "检测超时：在限定时间内未收到完整响应",
    )
}

// ---------------------------------------------------------------------------
// 请求构造与输入校验
// ---------------------------------------------------------------------------

/// 平台无关的已校验请求。请求头含明文 Key，Drop 时清零。
struct PreparedRequest {
    method: &'static str,
    https: bool,
    direct: bool,
    host: String,
    path: String,
    port: u16,
    headers: String,
    body: Vec<u8>,
}

impl Drop for PreparedRequest {
    fn drop(&mut self) {
        // 请求头里有明文 Key，用完清零。
        self.headers.zeroize();
        self.body.zeroize();
    }
}

#[cfg(windows)]
fn to_wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn validated_api_key(provider: &Provider) -> Result<&str, String> {
    let key = provider.api_key.trim();
    if key.is_empty() {
        return Err("API Key / Token 不能为空".to_string());
    }
    if key.chars().any(char::is_control) {
        return Err("API Key / Token 不能包含控制字符".to_string());
    }
    if key.len() > 8192 {
        return Err("API Key / Token 过长".to_string());
    }
    Ok(key)
}

/// 校验认证输入与 Base URL，返回规范化后的 Base URL（不含末尾斜杠）。
fn validated_base_url(provider: &Provider) -> Result<String, String> {
    validated_api_key(provider)?;
    let base = normalize_base_url(&provider.base_url)?;
    validate_claude_base_url(&base)?;
    Ok(base)
}

struct ModelsSource {
    base_url: String,
    custom_openai: bool,
}

/// 模型列表的来源：优先使用可选的 OpenAI 兼容模型列表地址；未设置时沿用
/// Claude 主 Base URL 的 Anthropic 风格 `/v1/models`。两条路径都只使用同一 Key。
fn validated_models_source(provider: &Provider) -> Result<ModelsSource, String> {
    validated_api_key(provider)?;
    if let Some(base_url) = normalize_models_list_url(provider.models_url.as_deref().unwrap_or(""))? {
        return Ok(ModelsSource {
            base_url,
            custom_openai: true,
        });
    }
    let base_url = normalize_base_url(&provider.base_url)?;
    validate_claude_base_url(&base_url)?;
    Ok(ModelsSource {
        base_url,
        custom_openai: false,
    })
}

fn prepare_request(provider: &Provider, model: &str) -> Result<PreparedRequest, String> {
    let model = model.trim();
    if model.is_empty() {
        return Err("模型 ID 不能为空".to_string());
    }
    if model.chars().any(char::is_control) {
        return Err("模型 ID 不能包含控制字符".to_string());
    }
    if model.chars().count() > 200 {
        return Err("模型 ID 过长".to_string());
    }

    let key = provider.api_key.trim();
    let base = validated_base_url(provider)?;
    let endpoint = messages_endpoint(&base);
    let parsed = parse_endpoint(&endpoint).ok_or_else(|| "Base URL 格式无效".to_string())?;

    let payload = serde_json::json!({
        "model": model,
        "max_tokens": 32,
        "messages": [{"role": "user", "content": "hi"}],
        "stream": false,
    });
    let body = serde_json::to_vec(&payload).map_err(|_| "无法构造请求 JSON".to_string())?;

    let mut headers = String::new();
    headers.push_str("Content-Type: application/json\r\n");
    headers.push_str("anthropic-version: 2023-06-01\r\n");
    headers.push_str("Accept: application/json\r\n");
    match provider.auth {
        AuthMode::Bearer => {
            headers.push_str("Authorization: Bearer ");
            headers.push_str(key);
            headers.push_str("\r\n");
        }
        AuthMode::ApiKey => {
            headers.push_str("x-api-key: ");
            headers.push_str(key);
            headers.push_str("\r\n");
        }
    }
    append_opencode_session_header(&mut headers, &parsed);

    Ok(PreparedRequest {
        method: "POST",
        https: parsed.https,
        direct: parsed.direct,
        host: parsed.host,
        path: parsed.path,
        port: parsed.port,
        headers,
        body,
    })
}

/// 构造模型列表 GET 请求。Anthropic 模式 `path_and_query` 形如
/// `/v1/models?limit=1000`；自定义 OpenAI 兼容模式固定传入 `/models`，
/// 只带 `Authorization: Bearer <key>`，不发送 `anthropic-version` 或 `x-api-key`。
/// 凭据不会发往用户为该列表地址配置的主机之外。
fn prepare_models_get(provider: &Provider, path_and_query: &str) -> Result<PreparedRequest, String> {
    let source = validated_models_source(provider)?;
    let key = validated_api_key(provider)?;
    let endpoint = format!("{}{path_and_query}", source.base_url);
    let parsed = parse_endpoint(&endpoint).ok_or_else(|| {
        if source.custom_openai {
            "模型列表地址格式无效".to_string()
        } else {
            "Base URL 格式无效".to_string()
        }
    })?;

    let mut headers = String::new();
    if source.custom_openai {
        headers.push_str("Accept: application/json\r\n");
        headers.push_str("Authorization: Bearer ");
        headers.push_str(key);
        headers.push_str("\r\n");
    } else {
        headers.push_str("anthropic-version: 2023-06-01\r\n");
        headers.push_str("Accept: application/json\r\n");
        match provider.auth {
            AuthMode::Bearer => {
                headers.push_str("Authorization: Bearer ");
                headers.push_str(key);
                headers.push_str("\r\n");
            }
            AuthMode::ApiKey => {
                headers.push_str("x-api-key: ");
                headers.push_str(key);
                headers.push_str("\r\n");
            }
        }
    }
    Ok(PreparedRequest {
        method: "GET",
        https: parsed.https,
        direct: parsed.direct,
        host: parsed.host,
        path: parsed.path,
        port: parsed.port,
        headers,
        body: Vec::new(),
    })
}

struct EndpointParts {
    https: bool,
    direct: bool,
    host: String,
    port: u16,
    path: String,
}

/// OpenCode Go routes inference by conversation and rejects a probe without
/// `x-opencode-session` (`MissingSessionID`). Claude Code's own chat requests carry its
/// native session header, so the same provider works there. Restrict this opt-in routing
/// header to the official Go Messages endpoints; never forward it to arbitrary compatible
/// gateways or to the separate Zen (`/inference/anthropic`, `/inference/zen`) surfaces.
///
/// The documented Go base can be used either directly (`.../inference/go`, producing
/// `/inference/go/v1/messages`) or through its Claude-specific prefix
/// (`.../inference/go/anthropic`, producing `/inference/go/anthropic/v1/messages`, the
/// form stored by existing ClaudeSwitch providers). Both are the same official gateway.
fn is_opencode_go_messages(endpoint: &EndpointParts) -> bool {
    endpoint.https
        && endpoint.host.eq_ignore_ascii_case("opencode.ai")
        && matches!(
            endpoint.path.as_str(),
            "/inference/go/v1/messages" | "/inference/go/anthropic/v1/messages"
        )
}

/// Append the Go session header for a single probe conversation. It is an opaque,
/// non-secret routing ID (RFC 4122 version 4 from OS randomness), fresh per probe. It
/// is never persisted or logged, and `PreparedRequest::drop` clears it with the headers.
fn append_opencode_session_header(headers: &mut String, endpoint: &EndpointParts) {
    if !is_opencode_go_messages(endpoint) {
        return;
    }
    headers.push_str("x-opencode-session: ");
    headers.push_str(&new_session_uuid_v4());
    headers.push_str("\r\n");
}

fn new_session_uuid_v4() -> String {
    let mut bytes = [0u8; 16];
    #[cfg(windows)]
    {
        use windows_sys::Win32::Security::Cryptography::{
            BCryptGenRandom, BCRYPT_USE_SYSTEM_PREFERRED_RNG,
        };
        let status = unsafe {
            BCryptGenRandom(ptr::null_mut(), bytes.as_mut_ptr(), bytes.len() as u32, BCRYPT_USE_SYSTEM_PREFERRED_RNG)
        };
        if status < 0 {
            fill_non_secret_session_fallback(&mut bytes);
        }
    }
    #[cfg(not(windows))]
    fill_non_secret_session_fallback(&mut bytes);
    // Version 4 and RFC 4122 variant bits.
    bytes[6] = (bytes[6] & 0x0f) | 0x40;
    bytes[8] = (bytes[8] & 0x3f) | 0x80;
    let mut out = String::with_capacity(36);
    for (i, b) in bytes.iter().enumerate() {
        if matches!(i, 4 | 6 | 8 | 10) {
            out.push('-');
        }
        use std::fmt::Write as _;
        let _ = write!(out, "{b:02x}");
    }
    out
}

/// Only used if the OS random source is unavailable or on non-Windows builds. The ID is
/// routing metadata, not an authentication credential; uniqueness still comes from a
/// process-local atomic counter mixed with the standard library's randomly keyed hasher.
#[cfg_attr(windows, allow(dead_code))]
fn fill_non_secret_session_fallback(bytes: &mut [u8; 16]) {
    use std::hash::{BuildHasher, Hasher};
    use std::sync::atomic::{AtomicU64, Ordering as AtomicOrdering};
    static SEQ: AtomicU64 = AtomicU64::new(0);
    let seq = SEQ.fetch_add(1, AtomicOrdering::Relaxed);
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos() as u64)
        .unwrap_or(0);
    let mut first = std::collections::hash_map::RandomState::new().build_hasher();
    first.write_u64(now);
    first.write_u32(std::process::id());
    first.write_u64(seq);
    let lo = first.finish();
    let mut second = std::collections::hash_map::RandomState::new().build_hasher();
    second.write_u64(lo);
    second.write_u64(seq);
    let hi = second.finish();
    bytes[..8].copy_from_slice(&lo.to_le_bytes());
    bytes[8..].copy_from_slice(&hi.to_le_bytes());
}

fn parse_endpoint(url: &str) -> Option<EndpointParts> {
    let (https, rest) = if let Some(rest) = url.strip_prefix("https://") {
        (true, rest)
    } else if let Some(rest) = url.strip_prefix("http://") {
        (false, rest)
    } else {
        return None;
    };
    let (authority, tail) = match rest.find('/') {
        Some(index) => (&rest[..index], &rest[index..]),
        None => (rest, ""),
    };
    if authority.is_empty() {
        return None;
    }
    let default_port = if https { 443 } else { 80 };

    let (host, port) = if let Some(bracketed) = authority.strip_prefix('[') {
        let close = bracketed.find(']')?;
        let host = &bracketed[..close];
        let after = &bracketed[close + 1..];
        let port = if after.is_empty() {
            default_port
        } else {
            after.strip_prefix(':')?.parse::<u16>().ok()?
        };
        (host, port)
    } else if let Some((host, port)) = authority.rsplit_once(':') {
        (host, port.parse::<u16>().ok()?)
    } else {
        (authority, default_port)
    };
    if host.is_empty() {
        return None;
    }
    Some(EndpointParts {
        https,
        direct: is_local_or_private_host(host),
        host: host.to_string(),
        port,
        path: if tail.is_empty() {
            "/".to_string()
        } else {
            tail.to_string()
        },
    })
}

// ---------------------------------------------------------------------------
// 传输：Windows WinHTTP；Linux/Unix ureq + rustls（正常证书校验）
// ---------------------------------------------------------------------------

enum AttemptResult {
    Response { status: u16, body: Vec<u8>, truncated: bool },
    Timeout,
    Cancelled,
    /// The proxy rejected the configured credentials (HTTP 407 or SOCKS5 auth failure).
    ProxyAuth,
    Network,
    TooLarge,
}

#[cfg(windows)]
/// RAII 包装 WinHTTP 句柄，Drop 时 WinHttpCloseHandle。
struct WinHttpHandle(*mut c_void);

#[cfg(windows)]
impl Drop for WinHttpHandle {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe {
                windows_sys::Win32::Networking::WinHttp::WinHttpCloseHandle(self.0);
            }
        }
    }
}

/// 宽字符请求头的 RAII 清零包装（含明文 Key）。
#[cfg(windows)]
struct ZeroizingWide(Vec<u16>);

#[cfg(windows)]
impl Drop for ZeroizingWide {
    fn drop(&mut self) {
        self.0.zeroize();
    }
}

#[cfg(windows)]
fn clamp_timeout_ms(timeout: Duration) -> i32 {
    let ms = timeout.as_millis();
    if ms == 0 {
        1
    } else if ms > i32::MAX as u128 {
        i32::MAX
    } else {
        ms as i32
    }
}

#[cfg(windows)]
fn classify_winhttp_error(code: u32) -> AttemptResult {
    use windows_sys::Win32::Networking::WinHttp::{
        ERROR_WINHTTP_OPERATION_CANCELLED, ERROR_WINHTTP_TIMEOUT,
    };
    if code == ERROR_WINHTTP_TIMEOUT {
        AttemptResult::Timeout
    } else if code == ERROR_WINHTTP_OPERATION_CANCELLED {
        AttemptResult::Cancelled
    } else {
        AttemptResult::Network
    }
}

#[cfg(windows)]
fn run_attempt_winhttp(prepared: PreparedRequest, timeout: Duration) -> AttemptResult {
    use windows_sys::Win32::Networking::WinHttp::{
        WinHttpConnect, WinHttpOpen, WinHttpOpenRequest, WinHttpQueryDataAvailable,
        WinHttpQueryHeaders, WinHttpReadData, WinHttpReceiveResponse, WinHttpSendRequest,
        WinHttpSetOption, WinHttpSetTimeouts, WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
        WINHTTP_ACCESS_TYPE_DEFAULT_PROXY, WINHTTP_ACCESS_TYPE_NO_PROXY, WINHTTP_FLAG_SECURE,
        WINHTTP_OPTION_CONNECT_RETRIES, WINHTTP_OPTION_REDIRECT_POLICY,
        WINHTTP_OPTION_REDIRECT_POLICY_NEVER, WINHTTP_QUERY_FLAG_NUMBER, WINHTTP_QUERY_STATUS_CODE,
    };

    unsafe {
        let agent: Vec<u16> =
            to_wide(concat!("ClaudeSwitch/", env!("CARGO_PKG_VERSION"), " netcheck"));
        let access = if prepared.direct {
            WINHTTP_ACCESS_TYPE_NO_PROXY
        } else {
            WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY
        };
        let mut session = WinHttpOpen(agent.as_ptr(), access, ptr::null(), ptr::null(), 0);
        if session.is_null() && !prepared.direct {
            // WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY 需要 Windows 8.1+；失败时退回系统默认代理配置。
            session = WinHttpOpen(
                agent.as_ptr(),
                WINHTTP_ACCESS_TYPE_DEFAULT_PROXY,
                ptr::null(),
                ptr::null(),
                0,
            );
        }
        if session.is_null() {
            return classify_winhttp_error(windows_sys::Win32::Foundation::GetLastError());
        }
        let session = WinHttpHandle(session);

        let t = clamp_timeout_ms(timeout);
        WinHttpSetTimeouts(session.0, t, t, t, t);

        let retries: u32 = 1;
        WinHttpSetOption(
            session.0,
            WINHTTP_OPTION_CONNECT_RETRIES,
            (&retries as *const u32).cast(),
            4,
        );

        let host_wide = to_wide(&prepared.host);
        let connect = WinHttpConnect(session.0, host_wide.as_ptr(), prepared.port, 0);
        if connect.is_null() {
            return classify_winhttp_error(windows_sys::Win32::Foundation::GetLastError());
        }
        let connect = WinHttpHandle(connect);

        let flags = if prepared.https { WINHTTP_FLAG_SECURE } else { 0 };
        let method_wide = to_wide(prepared.method);
        let path_wide = to_wide(&prepared.path);
        let request = WinHttpOpenRequest(
            connect.0,
            method_wide.as_ptr(),
            path_wide.as_ptr(),
            ptr::null(),
            ptr::null(),
            ptr::null(),
            flags,
        );
        if request.is_null() {
            return classify_winhttp_error(windows_sys::Win32::Foundation::GetLastError());
        }
        let request = WinHttpHandle(request);

        // 不跟随重定向：Authorization / x-api-key 不能带到别的地址。
        let redirect_policy: u32 = WINHTTP_OPTION_REDIRECT_POLICY_NEVER;
        WinHttpSetOption(
            request.0,
            WINHTTP_OPTION_REDIRECT_POLICY,
            (&redirect_policy as *const u32).cast(),
            4,
        );

        let headers_wide = ZeroizingWide(to_wide(&prepared.headers));
        let body_len = prepared.body.len() as u32;
        let body_ptr = if prepared.body.is_empty() {
            ptr::null()
        } else {
            prepared.body.as_ptr().cast()
        };
        let sent = WinHttpSendRequest(
            request.0,
            headers_wide.0.as_ptr(),
            (headers_wide.0.len().saturating_sub(1)) as u32,
            body_ptr,
            body_len,
            body_len,
            0,
        );
        if sent == 0 {
            return classify_winhttp_error(windows_sys::Win32::Foundation::GetLastError());
        }

        if WinHttpReceiveResponse(request.0, ptr::null_mut()) == 0 {
            return classify_winhttp_error(windows_sys::Win32::Foundation::GetLastError());
        }

        let mut status: u32 = 0;
        let mut status_len = std::mem::size_of::<u32>() as u32;
        let queried = WinHttpQueryHeaders(
            request.0,
            WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
            ptr::null(),
            (&mut status as *mut u32).cast(),
            &mut status_len,
            ptr::null_mut(),
        );
        if queried == 0 {
            return classify_winhttp_error(windows_sys::Win32::Foundation::GetLastError());
        }
        if status > u16::MAX as u32 {
            return AttemptResult::TooLarge;
        }
        let status = status as u16;

        // Read the actual upstream body for both success and error statuses. Success keeps the
        // existing 1 MiB hard limit (TooLarge); an oversized error page is bounded and flagged
        // truncated while preserving its real HTTP status. This is needed so the GUI can show
        // the provider's own error text instead of a synthesized diagnosis.
        let mut body: Vec<u8> = Vec::new();
        let mut truncated = false;
        loop {
            let mut available: u32 = 0;
            if WinHttpQueryDataAvailable(request.0, &mut available) == 0 {
                return classify_winhttp_error(windows_sys::Win32::Foundation::GetLastError());
            }
            if available == 0 {
                break;
            }
            let want = (available as usize).min(READ_CHUNK);
            let mut chunk = vec![0u8; want];
            let mut got: u32 = 0;
            if WinHttpReadData(request.0, chunk.as_mut_ptr().cast(), want as u32, &mut got) == 0 {
                return classify_winhttp_error(windows_sys::Win32::Foundation::GetLastError());
            }
            if got == 0 {
                break;
            }
            let got = got as usize;
            if body.len().saturating_add(got) > MAX_BODY_BYTES {
                if status == 200 {
                    return AttemptResult::TooLarge;
                }
                let room = MAX_BODY_BYTES.saturating_sub(body.len());
                body.extend_from_slice(&chunk[..got.min(room)]);
                truncated = true;
                break;
            }
            body.extend_from_slice(&chunk[..got]);
        }
        AttemptResult::Response { status, body, truncated }
    }
}

/// 把底层 I/O 错误归类为超时或一般网络错误（不携带任何服务端/请求内容）。
fn classify_io_error(err: &std::io::Error) -> AttemptResult {
    if matches!(
        err.kind(),
        std::io::ErrorKind::TimedOut | std::io::ErrorKind::WouldBlock
    ) {
        return AttemptResult::Timeout;
    }
    let text = err.to_string().to_ascii_lowercase();
    if text.contains("timed out") || text.contains("timeout") {
        return AttemptResult::Timeout;
    }
    AttemptResult::Network
}

/// Maps ureq transport failures to the same small result vocabulary for direct and proxied
/// requests. Proxy authentication errors are kept distinct so the user can fix credentials.
fn classify_transport_error(err: &ureq::Transport) -> AttemptResult {
    use crate::proxy::ProxyTestStatus;
    match proxy::classify_transport(err) {
        ProxyTestStatus::AuthFailed => AttemptResult::ProxyAuth,
        ProxyTestStatus::Timeout => AttemptResult::Timeout,
        ProxyTestStatus::Cancelled => AttemptResult::Cancelled,
        _ => AttemptResult::Network,
    }
}

fn read_ureq_response(response: ureq::Response, status: u16) -> AttemptResult {
    if status == 407 {
        // HTTP proxy demanded different credentials for a plain-HTTP request.
        return AttemptResult::ProxyAuth;
    }
    let mut body: Vec<u8> = Vec::new();
    let mut truncated = false;
    let mut reader = response.into_reader().take((MAX_BODY_BYTES + 1) as u64);
    let mut chunk = [0u8; READ_CHUNK];
    loop {
        match reader.read(&mut chunk) {
            Ok(0) => break,
            Ok(got) => {
                if body.len().saturating_add(got) > MAX_BODY_BYTES {
                    if status == 200 {
                        return AttemptResult::TooLarge;
                    }
                    let room = MAX_BODY_BYTES.saturating_sub(body.len());
                    body.extend_from_slice(&chunk[..got.min(room)]);
                    truncated = true;
                    break;
                }
                body.extend_from_slice(&chunk[..got]);
            }
            Err(err) => return classify_io_error(&err),
        }
    }
    AttemptResult::Response { status, body, truncated }
}

/// Shared ureq + rustls attempt used on Unix and for every explicit proxy on Windows.
/// Legacy routes preserve the old private/loopback environment-proxy bypass; an explicit
/// user proxy applies to every destination, including localhost providers.
fn run_attempt_ureq(
    prepared: PreparedRequest,
    timeout: Duration,
    route: Option<&ProxyRoute>,
) -> AttemptResult {
    let agent = match proxy::configure_agent(
        ureq::AgentBuilder::new(),
        route,
        !prepared.direct,
        concat!("ClaudeSwitch/", env!("CARGO_PKG_VERSION"), " netcheck"),
        timeout,
    ) {
        Ok(builder) => builder.build(),
        Err(()) => return AttemptResult::Network,
    };

    let host = if prepared.host.contains(':') && !prepared.host.starts_with('[') {
        format!("[{}]", prepared.host)
    } else {
        prepared.host.clone()
    };
    let url = format!(
        "{}://{}:{}{}",
        if prepared.https { "https" } else { "http" },
        host,
        prepared.port,
        prepared.path
    );

    let mut request = agent.request(prepared.method, &url);
    for line in prepared.headers.split("\r\n") {
        if line.is_empty() {
            continue;
        }
        if let Some((name, value)) = line.split_once(':') {
            request = request.set(name.trim(), value.trim());
        }
    }
    // ureq 2.x attaches Basic proxy auth only to HTTPS CONNECT. For a plain-HTTP target sent
    // to an HTTP proxy, add the header to the proxy request only (never to origin HTTPS).
    if let Some(auth) = proxy::plain_http_proxy_authorization(route, prepared.https) {
        request = request.set("Proxy-Authorization", &auth);
    }

    let response = if prepared.method == "POST" {
        request.send_bytes(&prepared.body)
    } else {
        request.call()
    };

    let response = match response {
        Ok(response) => response,
        Err(ureq::Error::Status(status, response)) => return read_ureq_response(response, status),
        Err(ureq::Error::Transport(transport)) => {
            return classify_transport_error(&transport);
        }
    };
    let status = response.status();
    read_ureq_response(response, status)
}

fn run_attempt(prepared: PreparedRequest, timeout: Duration, route: Option<&ProxyRoute>) -> AttemptResult {
    #[cfg(windows)]
    {
        // Keep the native WinHTTP path for legacy/system and explicit-direct modes. Only a
        // user-configured explicit proxy needs the SOCKS5-capable ureq transport.
        if !matches!(route, Some(ProxyRoute::Explicit(_))) {
            let mut prepared = prepared;
            if matches!(route, Some(ProxyRoute::Direct)) {
                prepared.direct = true;
            }
            return run_attempt_winhttp(prepared, timeout);
        }
    }
    run_attempt_ureq(prepared, timeout, route)
}

// ---------------------------------------------------------------------------
// 结果映射
// ---------------------------------------------------------------------------

fn finish_attempt(attempt: AttemptResult, started: Instant) -> KeyCheckResult {
    match attempt {
        AttemptResult::Response { status, body, truncated } => finish_response(status, &body, truncated, started),
        AttemptResult::Timeout => timeout_result(started),
        AttemptResult::Cancelled => {
            text_result(KeyCheckStatus::Cancelled, None, started, "检测已取消")
        }
        AttemptResult::ProxyAuth => text_result(
            KeyCheckStatus::NetworkError,
            None,
            started,
            "代理认证失败：请检查代理用户名和密码",
        ),
        AttemptResult::Network => text_result(
            KeyCheckStatus::NetworkError,
            None,
            started,
            "网络错误：无法连接到服务或 TLS 校验失败",
        ),
        AttemptResult::TooLarge => text_result(
            KeyCheckStatus::ProtocolError,
            None,
            started,
            "协议错误：响应超过 1 MiB 上限",
        ),
    }
}

fn finish_response(status: u16, body: &[u8], truncated: bool, started: Instant) -> KeyCheckResult {
    let raw = RawHttpResponse { status, body: String::from_utf8_lossy(body).into_owned(), truncated };
    let mut result = match status {
        200 => match parse_message_reply(body) {
            Ok(preview) => {
                let ms = elapsed_ms(started);
                KeyCheckResult {
                    status: KeyCheckStatus::Usable,
                    http_status: Some(200),
                    elapsed_ms: ms,
                    summary: format!("Key 可用：模型已正常回应（HTTP 200，{ms} ms）"),
                    reply_preview: preview,
                    raw_http: None,
                }
            }
            Err(reason) => http_result(
                KeyCheckStatus::ProtocolError,
                200,
                started,
                &format!("协议错误：{reason}"),
            ),
        },
        401 => http_result(
            KeyCheckStatus::AuthFailed,
            401,
            started,
            "认证失败：API Key 或 Token 无效",
        ),
        403 => http_result(
            KeyCheckStatus::Forbidden,
            403,
            started,
            "访问被拒绝：该 Key 无权使用此模型或端点",
        ),
        402 => http_result(
            KeyCheckStatus::PaymentRequired,
            402,
            started,
            "账户余额或套餐额度不足：请充值或检查订阅后再试",
        ),
        429 => http_result(
            KeyCheckStatus::RateLimited,
            429,
            started,
            "请求被限流，暂无法确认 Key 可用性，请稍后重试",
        ),
        404 => http_result(
            KeyCheckStatus::ModelOrEndpointUnavailable,
            404,
            started,
            "模型或端点不可用：请检查 Base URL 与模型 ID",
        ),
        400 => http_result(
            KeyCheckStatus::BadRequest,
            400,
            started,
            "请求无效：可能是 Key、模型 ID 或请求参数问题",
        ),
        code @ 400..=499 => http_result(
            KeyCheckStatus::BadRequest,
            code,
            started,
            "请求无效：服务返回了客户端错误",
        ),
        code @ 500..=599 => http_result(
            KeyCheckStatus::ServerError,
            code,
            started,
            "服务端错误：服务暂时不可用，请稍后重试",
        ),
        code @ 200..=299 => http_result(
            KeyCheckStatus::ProtocolError,
            code,
            started,
            "协议错误：服务返回了非预期的成功状态",
        ),
        code => http_result(
            KeyCheckStatus::ProtocolError,
            code,
            started,
            "协议错误：服务返回了非预期的 HTTP 状态",
        ),
    };
    result.raw_http = Some(raw);
    result
}

/// 成功判定的全部条件：JSON 对象、type=="message"、content 数组存在且非空。
/// 返回 Ok(reply_preview)。错误理由都是本模块的固定中文短句，不含响应原文。
fn parse_message_reply(body: &[u8]) -> Result<Option<String>, &'static str> {
    let value: serde_json::Value =
        serde_json::from_slice(body).map_err(|_| "响应不是合法 JSON")?;
    let object = value.as_object().ok_or("响应不是 JSON 对象")?;
    if object.get("type").and_then(|v| v.as_str()) != Some("message") {
        return Err("响应不是 Anthropic message 对象");
    }
    let content = object.get("content").ok_or("响应缺少 content")?;
    let items = content.as_array().ok_or("content 不是数组")?;
    if items.is_empty() {
        return Err("content 为空");
    }

    let mut preview: Option<String> = None;
    for item in items {
        if item.get("type").and_then(|v| v.as_str()) == Some("text") {
            if let Some(text) = item.get("text").and_then(|v| v.as_str()) {
                let cleaned = clean_preview(text);
                if !cleaned.is_empty() {
                    preview = Some(cleaned);
                }
            }
            break;
        }
    }
    Ok(preview)
}

/// 清理控制符、压缩空白，并按 Unicode 字符截断到最多 80 个字符。
fn clean_preview(text: &str) -> String {
    let mut normalized = String::new();
    for ch in text.chars() {
        if ch.is_whitespace() {
            normalized.push(' ');
        } else if ch.is_control() {
            // 丢弃其他控制字符。
        } else {
            normalized.push(ch);
        }
    }
    let joined = normalized.split_whitespace().collect::<Vec<_>>().join(" ");
    joined.chars().take(80).collect()
}

// ---------------------------------------------------------------------------
// 测试：只用本地回环 TcpListener 的假 HTTP 服务、假 Key，不访问外网。
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{AuthMode, Provider};
    use std::io::{Read, Write};
    use std::net::{TcpListener, TcpStream};
    use std::sync::mpsc::{self, Receiver};
    use std::sync::Arc;
    use std::thread;

    const TEST_KEY: &str = "sk-test-netcheck-SECRET-0123456789";

    fn provider(base_url: &str, auth: AuthMode) -> Provider {
        Provider {
            id: 1,
            name: "测试供应商".into(),
            base_url: base_url.into(),
            models_url: None,
            auth,
            api_key: TEST_KEY.into(),
            models: vec!["claude-test".into()],
            model_context_windows: Default::default(),
            model_output_tokens: Default::default(),
        }
    }

    #[derive(Clone)]
    struct Captured {
        method: String,
        path: String,
        headers: Vec<(String, String)>,
        body: Vec<u8>,
    }

    impl Captured {
        fn header(&self, name: &str) -> Option<&str> {
            self.headers
                .iter()
                .find(|(k, _)| k == name)
                .map(|(_, v)| v.as_str())
        }
        fn header_count(&self, name: &str) -> usize {
            self.headers.iter().filter(|(k, _)| k == name).count()
        }
    }

    fn find_sub(haystack: &[u8], needle: &[u8]) -> Option<usize> {
        haystack.windows(needle.len()).position(|w| w == needle)
    }

    /// 读完整 HTTP 请求（头部 + Content-Length 正文）再返回，供测试断言。
    fn read_request(stream: &mut TcpStream) -> Option<Captured> {
        stream.set_read_timeout(Some(Duration::from_secs(5))).ok()?;
        let mut buf = Vec::new();
        let mut tmp = [0u8; 4096];
        let header_end = loop {
            if let Some(pos) = find_sub(&buf, b"\r\n\r\n") {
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
        Some(Captured {
            method,
            path,
            headers,
            body,
        })
    }

    fn response_bytes(status: u16, body: &[u8]) -> Vec<u8> {
        let reason = match status {
            200 => "OK",
            400 => "Bad Request",
            401 => "Unauthorized",
            403 => "Forbidden",
            404 => "Not Found",
            418 => "I'm a Teapot",
            429 => "Too Many Requests",
            500 => "Internal Server Error",
            503 => "Service Unavailable",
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

    /// 起一个只接受一次连接的本地 mock：读完整请求 → 回调决定响应字节。
    /// 回调返回 None 表示不回响应（用于超时/取消）。
    fn start_server<F>(handler: F) -> (String, Receiver<Captured>, thread::JoinHandle<()>)
    where
        F: FnOnce(&Captured) -> Option<Vec<u8>> + Send + 'static,
    {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind 127.0.0.1:0");
        let addr = listener.local_addr().unwrap();
        let (tx, rx) = mpsc::channel();
        let handle = thread::spawn(move || {
            if let Ok((mut stream, _)) = listener.accept() {
                let captured = match read_request(&mut stream) {
                    Some(c) => c,
                    None => return,
                };
                let _ = tx.send(captured.clone());
                if let Some(response) = handler(&captured) {
                    let _ = stream.write_all(&response);
                    let _ = stream.flush();
                }
            }
        });
        (format!("http://127.0.0.1:{}", addr.port()), rx, handle)
    }

    /// 固定响应序列：依次接受 `responses.len()` 个连接，每个连接发一个响应。
    /// 用于分页与游标保护的确定性测试。
    fn start_fixed_server(
        responses: Vec<Vec<u8>>,
    ) -> (String, Receiver<Captured>, thread::JoinHandle<()>) {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind 127.0.0.1:0");
        let addr = listener.local_addr().unwrap();
        let (tx, rx) = mpsc::channel();
        let handle = thread::spawn(move || {
            for response in responses {
                let Ok((mut stream, _)) = listener.accept() else {
                    return;
                };
                let Some(captured) = read_request(&mut stream) else {
                    continue;
                };
                let _ = tx.send(captured);
                let _ = stream.write_all(&response);
                let _ = stream.flush();
            }
        });
        (format!("http://127.0.0.1:{}", addr.port()), rx, handle)
    }

    fn call_once(status: u16, body: &[u8]) -> (KeyCheckResult, Captured) {
        let body = body.to_vec();
        let (base, rx, handle) = start_server(move |_| Some(response_bytes(status, &body)));
        let provider = provider(&base, AuthMode::Bearer);
        let result = check_key_with_timeout(
            &provider,
            "claude-test",
            &AtomicBool::new(false),
            Duration::from_secs(5),
        );
        let captured = rx.recv_timeout(Duration::from_secs(2)).expect("captured request");
        handle.join().unwrap();
        (result, captured)
    }

    fn assert_no_secret(result: &KeyCheckResult) {
        assert!(!result.summary.contains(TEST_KEY), "summary 不能含 Key");
        assert!(
            !result.summary.to_lowercase().contains("secret"),
            "summary 不能含 Key 片段"
        );
        if let Some(preview) = &result.reply_preview {
            assert!(!preview.contains(TEST_KEY));
        }
    }

    const VALID_MESSAGE: &str = r#"{"id":"msg_test","type":"message","role":"assistant","content":[{"type":"text","text":"你好！这是一个测试回应。"}],"model":"claude-test","stop_reason":"end_turn"}"#;

    #[test]
    fn bearer_request_uses_authorization_only_and_success_is_usable() {
        let body = VALID_MESSAGE.as_bytes().to_vec();
        let (base, rx, handle) = start_server(move |_| Some(response_bytes(200, &body)));
        let provider = provider(&base, AuthMode::Bearer);
        let result = check_key_with_timeout(
            &provider,
            "claude-test",
            &AtomicBool::new(false),
            Duration::from_secs(5),
        );
        let captured = rx.recv_timeout(Duration::from_secs(2)).expect("captured request");
        handle.join().unwrap();

        assert_eq!(result.status, KeyCheckStatus::Usable);
        assert_eq!(result.http_status, Some(200));
        assert_eq!(result.reply_preview.as_deref(), Some("你好！这是一个测试回应。"));
        assert!(result.summary.contains("HTTP 200"));
        assert!(result.summary.contains("ms"));
        assert_no_secret(&result);
        let raw = result.raw_http.as_ref().expect("raw HTTP response for the GUI dialog");
        assert_eq!(raw.status, 200);
        assert_eq!(raw.body.as_bytes(), VALID_MESSAGE.as_bytes());
        assert!(!raw.truncated);

        assert_eq!(captured.method, "POST");
        assert_eq!(captured.path, "/v1/messages");
        assert_eq!(captured.header("content-type"), Some("application/json"));
        assert_eq!(captured.header("anthropic-version"), Some("2023-06-01"));
        assert_eq!(
            captured.header("authorization"),
            Some(format!("Bearer {TEST_KEY}").as_str())
        );
        assert_eq!(captured.header_count("x-api-key"), 0);
        assert_eq!(captured.header_count("authorization"), 1);
        assert_eq!(captured.header_count("x-opencode-session"), 0, "routing header is scoped to OpenCode Go");

        let json: serde_json::Value = serde_json::from_slice(&captured.body).unwrap();
        assert_eq!(json["model"], "claude-test");
        assert_eq!(json["max_tokens"], 32);
        assert_eq!(json["stream"], false);
        assert_eq!(json["messages"].as_array().unwrap().len(), 1);
        assert_eq!(json["messages"][0]["role"], "user");
        assert_eq!(json["messages"][0]["content"], "hi");
    }

    #[test]
    fn api_key_request_uses_x_api_key_only_and_preview_truncates_by_chars() {
        let text = "测".repeat(200);
        let body = format!(
            "{{\"type\":\"message\",\"content\":[{{\"type\":\"text\",\"text\":\"{text}\"}}]}}"
        )
        .into_bytes();
        let (base, rx, handle) = start_server(move |_| Some(response_bytes(200, &body)));
        let provider = provider(&base, AuthMode::ApiKey);
        let result = check_key_with_timeout(
            &provider,
            "claude-test",
            &AtomicBool::new(false),
            Duration::from_secs(5),
        );
        let captured = rx.recv_timeout(Duration::from_secs(2)).expect("captured request");
        handle.join().unwrap();

        assert_eq!(result.status, KeyCheckStatus::Usable);
        let preview = result.reply_preview.as_deref().expect("preview");
        assert_eq!(preview.chars().count(), 80);
        assert_eq!(preview, "测".repeat(80));
        assert_no_secret(&result);

        assert_eq!(captured.header("x-api-key"), Some(TEST_KEY));
        assert_eq!(captured.header_count("authorization"), 0);
        assert_eq!(captured.header_count("x-api-key"), 1);
        assert_eq!(captured.header("anthropic-version"), Some("2023-06-01"));
    }

    #[test]
    fn base_url_path_prefix_is_kept_in_request_path() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        drop(listener);
        let url = format!("http://127.0.0.1:{port}/api/claude");
        let parts = parse_endpoint(&format!("{url}/v1/messages")).unwrap();
        assert_eq!(parts.path, "/api/claude/v1/messages");
        assert_eq!(parts.port, port);
        assert!(parts.direct);
        assert!(!parts.https);
    }

    #[test]
    fn private_lan_gateway_is_marked_direct_while_public_hosts_use_proxy() {
        let magpie = parse_endpoint("http://192.168.1.12:3425/v1/models?limit=1000").unwrap();
        assert!(magpie.direct);
        assert!(!magpie.https);
        assert_eq!(magpie.host, "192.168.1.12");
        assert_eq!(magpie.port, 3425);
        assert_eq!(magpie.path, "/v1/models?limit=1000");

        for local in [
            "http://127.0.0.2:4321/v1/models",
            "http://10.0.0.1/v1/models",
            "http://172.16.0.1/v1/models",
            "http://[fd12:3456::1]:3425/v1/models",
            "http://localhost:3425/v1/models",
            "https://192.168.1.12:3425/v1/models",
        ] {
            assert!(parse_endpoint(local).unwrap().direct, "{local}");
        }
        for remote in [
            "https://example.com/v1/models",
            "http://8.8.8.8/v1/models",
            "http://192.168.1.12.evil.com/v1/models",
        ] {
            assert!(!parse_endpoint(remote).unwrap().direct, "{remote}");
        }
    }

    #[test]
    fn response_shape_errors_are_protocol_error() {
        let cases: Vec<Vec<u8>> = vec![
            b"not json at all".to_vec(),
            b"[]".to_vec(),
            b"\"str\"".to_vec(),
            b"{}".to_vec(),
            br#"{"type":"error","error":{"message":"x"}}"#.to_vec(),
            br#"{"type":"message"}"#.to_vec(),
            br#"{"type":"message","content":[]}"#.to_vec(),
            br#"{"type":"message","content":"text"}"#.to_vec(),
            br#"{"type":"message","content":[{"type":"text","text":"x"}]"#.to_vec(),
            Vec::new(),
        ];
        for body in cases {
            let (result, _) = call_once(200, &body);
            assert_eq!(
                result.status,
                KeyCheckStatus::ProtocolError,
                "body={:?}",
                String::from_utf8_lossy(&body)
            );
            assert_eq!(result.http_status, Some(200));
            assert_no_secret(&result);
        }
    }

    #[test]
    fn http_statuses_map_to_fixed_statuses() {
        let cases: &[(u16, KeyCheckStatus)] = &[
            (401, KeyCheckStatus::AuthFailed),
            (403, KeyCheckStatus::Forbidden),
            (402, KeyCheckStatus::PaymentRequired),
            (429, KeyCheckStatus::RateLimited),
            (400, KeyCheckStatus::BadRequest),
            (404, KeyCheckStatus::ModelOrEndpointUnavailable),
            (418, KeyCheckStatus::BadRequest),
            (500, KeyCheckStatus::ServerError),
            (503, KeyCheckStatus::ServerError),
        ];
        for &(code, expected) in cases {
            let (result, _) = call_once(code, b"{\"error\":\"server text that must not appear\"}");
            assert_eq!(result.status, expected, "HTTP {code}");
            assert_eq!(result.http_status, Some(code));
            assert!(result.summary.contains(&format!("HTTP {code}")), "{}", result.summary);
            assert!(!result.summary.contains("server text"));
            if code == 429 {
                assert!(result
                    .summary
                    .contains("请求被限流，暂无法确认 Key 可用性，请稍后重试"));
            }
            if code == 404 {
                assert!(result.summary.contains("Base URL"));
                assert!(result.summary.contains("模型 ID"));
            }
            if code == 402 {
                assert!(result.summary.contains("余额或套餐额度不足"), "{}", result.summary);
            }
            assert_no_secret(&result);
            assert!(result.reply_preview.is_none());
            let raw = result.raw_http.as_ref().expect("error body is available to the GUI raw dialog");
            assert_eq!((raw.status, raw.body.as_str(), raw.truncated), (code, "{\"error\":\"server text that must not appear\"}", false));
            // The machine summary remains redacted; only the explicitly displayed raw body carries upstream text.
            assert!(!result.summary.contains("server text"));
        }
    }

    #[test]
    fn max_tokens_stop_reason_is_still_a_usable_message() {
        // max_tokens limits output tokens, not characters. Hitting the cap is a normal complete
        // HTTP 200 Messages response with stop_reason=max_tokens; it must not be treated as an error.
        let body = br#"{"id":"msg_cap","type":"message","role":"assistant","content":[{"type":"text","text":"This reply is longer than thirty-two characters."}],"stop_reason":"max_tokens"}"#;
        let (result, captured) = call_once(200, body);
        assert_eq!(result.status, KeyCheckStatus::Usable);
        assert_eq!(result.http_status, Some(200));
        assert_eq!(result.raw_http.as_ref().unwrap().body.as_bytes(), body.as_slice());
        let json: serde_json::Value = serde_json::from_slice(&captured.body).unwrap();
        assert_eq!(json["max_tokens"], 32);
        assert_eq!(json["messages"][0]["content"], "hi");
    }

    #[test]
    fn other_2xx_is_protocol_error() {
        let (result, _) = call_once(204, b"");
        assert_eq!(result.status, KeyCheckStatus::ProtocolError);
        assert_eq!(result.http_status, Some(204));
    }

    #[test]
    fn slow_response_times_out_within_short_timeout() {
        let body = VALID_MESSAGE.as_bytes().to_vec();
        let (base, _rx, handle) = start_server(move |_| {
            thread::sleep(Duration::from_millis(600));
            Some(response_bytes(200, &body))
        });
        let provider = provider(&base, AuthMode::Bearer);
        let before = Instant::now();
        let result = check_key_with_timeout(
            &provider,
            "claude-test",
            &AtomicBool::new(false),
            Duration::from_millis(200),
        );
        let wall = before.elapsed();
        assert_eq!(result.status, KeyCheckStatus::Timeout);
        assert_eq!(result.http_status, None);
        assert!(wall < Duration::from_millis(1500), "实际等待 {:?}", wall);
        assert!(result.elapsed_ms >= 100);
        assert_no_secret(&result);
        let _ = handle.join();
    }

    #[test]
    fn cancel_flag_returns_quickly_while_waiting() {
        let body = VALID_MESSAGE.as_bytes().to_vec();
        let (base, rx, handle) = start_server(move |_| {
            thread::sleep(Duration::from_millis(600));
            Some(response_bytes(200, &body))
        });
        let provider = provider(&base, AuthMode::Bearer);
        let cancel = Arc::new(AtomicBool::new(false));
        let cancel_thread = cancel.clone();
        let checker = thread::spawn(move || {
            check_key_with_timeout(&provider, "claude-test", &cancel_thread, Duration::from_secs(5))
        });
        let _captured = rx.recv_timeout(Duration::from_secs(2)).expect("request arrived");
        thread::sleep(Duration::from_millis(30));
        let before = Instant::now();
        cancel.store(true, Ordering::SeqCst);
        let result = checker.join().unwrap();
        let reaction = before.elapsed();
        assert_eq!(result.status, KeyCheckStatus::Cancelled);
        assert_eq!(result.http_status, None);
        assert!(reaction < Duration::from_millis(500), "取消响应耗时 {:?}", reaction);
        assert_no_secret(&result);
        let _ = handle.join();
    }

    #[test]
    fn cancel_already_set_returns_immediately() {
        let provider = provider("http://127.0.0.1:1", AuthMode::Bearer);
        let before = Instant::now();
        let result = check_key_with_timeout(
            &provider,
            "claude-test",
            &AtomicBool::new(true),
            Duration::from_secs(5),
        );
        assert_eq!(result.status, KeyCheckStatus::Cancelled);
        assert!(before.elapsed() < Duration::from_millis(100));
        assert!(result.reply_preview.is_none());
    }

    #[test]
    fn connection_failure_is_network_error() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        drop(listener); // 关掉：该端口没有监听者

        let provider = provider(&format!("http://127.0.0.1:{port}"), AuthMode::Bearer);
        let result = check_key_with_timeout(
            &provider,
            "claude-test",
            &AtomicBool::new(false),
            Duration::from_secs(3),
        );
        assert_eq!(result.status, KeyCheckStatus::NetworkError);
        assert_eq!(result.http_status, None);
        assert_no_secret(&result);
    }

    #[test]
    fn oversized_response_is_protocol_error_without_reading_unbounded() {
        let mut big = b"{\"type\":\"message\",\"content\":[{\"type\":\"text\",\"text\":\"".to_vec();
        big.extend(std::iter::repeat(b'a').take(MAX_BODY_BYTES + 1024));
        big.extend_from_slice(b"\"}]}");
        assert!(big.len() > MAX_BODY_BYTES);
        let (base, _rx, handle) = start_server(move |_| Some(response_bytes(200, &big)));
        let provider = provider(&base, AuthMode::Bearer);
        let result = check_key_with_timeout(
            &provider,
            "claude-test",
            &AtomicBool::new(false),
            Duration::from_secs(5),
        );
        assert_eq!(result.status, KeyCheckStatus::ProtocolError);
        assert!(result.summary.contains("1 MiB"));
        let _ = handle.join();
    }

    #[test]
    fn invalid_inputs_are_rejected_before_any_network_call() {
        let provider = provider("http://127.0.0.1:1", AuthMode::Bearer);
        let cancel = AtomicBool::new(false);

        let r = check_key_with_timeout(&provider, "", &cancel, Duration::from_secs(1));
        assert_eq!(r.status, KeyCheckStatus::InvalidInput);
        let r = check_key_with_timeout(&provider, "bad\nmodel", &cancel, Duration::from_secs(1));
        assert_eq!(r.status, KeyCheckStatus::InvalidInput);
        let r = check_key_with_timeout(&provider, "ok", &cancel, Duration::from_secs(1));
        // http://127.0.0.1:1 合法输入会走网络并很快连接失败；这里只验证不会 panic。
        assert!(matches!(
            r.status,
            KeyCheckStatus::NetworkError | KeyCheckStatus::Timeout | KeyCheckStatus::Cancelled
        ));

        let mut no_key = provider.clone();
        no_key.api_key = String::new();
        let r = check_key_with_timeout(&no_key, "ok", &cancel, Duration::from_secs(1));
        assert_eq!(r.status, KeyCheckStatus::InvalidInput);

        let mut bad_base = provider.clone();
        bad_base.base_url = "ftp://example.com".into();
        let r = check_key_with_timeout(&bad_base, "ok", &cancel, Duration::from_secs(1));
        assert_eq!(r.status, KeyCheckStatus::InvalidInput);

        let mut openai_base = provider.clone();
        openai_base.base_url = format!("{}/v1", provider.base_url.trim_end_matches('/'));
        let r = check_key_with_timeout(&openai_base, "ok", &cancel, Duration::from_secs(1));
        assert_eq!(r.status, KeyCheckStatus::InvalidInput);
        assert!(r.summary.contains("不能以 /v1 结尾"), "{}", r.summary);
        assert!(r.summary.contains("https://api.minimax.cn/anthropic"), "{}", r.summary);

        assert_eq!(DEFAULT_TIMEOUT, Duration::from_secs(15));
    }

    #[test]
    fn clean_preview_removes_controls_and_compresses_whitespace() {
        assert_eq!(clean_preview("  你好 \n\t世界  "), "你好 世界");
        assert_eq!(clean_preview("a\u{0007}b"), "ab");
        assert_eq!(clean_preview("   "), "");
        let long = format!("{}", "字".repeat(100));
        assert_eq!(clean_preview(&long).chars().count(), 80);
    }

    #[test]
    fn message_without_text_block_is_still_usable_without_preview() {
        let body = br#"{"type":"message","content":[{"type":"tool_use","id":"x"}]}"#;
        let (result, _) = call_once(200, body);
        assert_eq!(result.status, KeyCheckStatus::Usable);
        assert!(result.reply_preview.is_none());
    }

    // -----------------------------------------------------------------------
    // 模型列表拉取
    // -----------------------------------------------------------------------

    fn assert_models_no_secret(result: &ModelListResult) {
        assert!(!result.summary.contains(TEST_KEY), "summary 不能含 Key");
        assert!(
            !result.summary.to_lowercase().contains("secret"),
            "summary 不能含 Key 片段"
        );
        for model in &result.models {
            assert!(!model.contains(TEST_KEY));
        }
    }

    fn fetch_fixed(responses: Vec<Vec<u8>>, auth: AuthMode) -> (ModelListResult, Vec<Captured>) {
        let expected = responses.len();
        let (base, rx, handle) = start_fixed_server(responses);
        let provider = provider(&base, auth);
        let result = fetch_models_with_timeout(
            &provider,
            &AtomicBool::new(false),
            Duration::from_secs(5),
        );
        let mut captured = Vec::new();
        for _ in 0..expected {
            captured.push(
                rx.recv_timeout(Duration::from_secs(2))
                    .expect("captured model-list request"),
            );
        }
        handle.join().unwrap();
        assert_models_no_secret(&result);
        (result, captured)
    }

    #[test]
    fn fetch_models_bearer_keeps_base_prefix_and_parses_anthropic_shape() {
        let body = br#"{"data":[{"type":"model","id":"claude-a","display_name":"A"},{"id":"claude-b"}],"has_more":false,"first_id":"claude-a","last_id":"claude-b"}"#;
        let (base, rx, handle) = start_fixed_server(vec![response_bytes(200, body)]);
        let mut provider = provider(&format!("{base}/api/anthropic/"), AuthMode::Bearer);
        provider.base_url = format!("{base}/api/anthropic/");
        let result = fetch_models_with_timeout(
            &provider,
            &AtomicBool::new(false),
            Duration::from_secs(5),
        );
        let captured = rx.recv_timeout(Duration::from_secs(2)).expect("request");
        handle.join().unwrap();

        assert_eq!(result.status, ModelListStatus::Success);
        assert_eq!(result.http_status, Some(200));
        assert_eq!(result.models, vec!["claude-a", "claude-b"]);
        assert!(result.summary.contains("2 个模型"));
        assert!(result.summary.contains("HTTP 200"));
        assert_models_no_secret(&result);

        assert_eq!(captured.method, "GET");
        assert_eq!(captured.path, "/api/anthropic/v1/models?limit=1000");
        assert_eq!(captured.body.len(), 0);
        assert_eq!(captured.header("anthropic-version"), Some("2023-06-01"));
        assert_eq!(captured.header("accept"), Some("application/json"));
        assert_eq!(
            captured.header("authorization"),
            Some(format!("Bearer {TEST_KEY}").as_str())
        );
        assert_eq!(captured.header_count("authorization"), 1);
        assert_eq!(captured.header_count("x-api-key"), 0);
    }

    #[test]
    fn fetch_models_api_key_accepts_openai_shape_and_dedupes() {
        let long_id = "x".repeat(201);
        let body = format!(
            "{{\"object\":\"list\",\"data\":[{{\"id\":\" gpt-a \"}},{{\"id\":\"gpt-a\"}},{{\"id\":\"gpt-b\",\"owned_by\":\"vendor\"}},{{\"id\":\"\"}},{{\"id\":\"bad\\nid\"}},{{\"id\":\"{long_id}\"}},{{\"display_name\":\"no id\"}}]}}"
        );
        let (result, captured) = fetch_fixed(
            vec![response_bytes(200, body.as_bytes())],
            AuthMode::ApiKey,
        );
        assert_eq!(result.status, ModelListStatus::Success);
        assert_eq!(result.models, vec!["gpt-a", "gpt-b"]);
        assert!(result.summary.contains("2 个模型"));
        assert_eq!(captured.len(), 1);
        assert_eq!(captured[0].header("x-api-key"), Some(TEST_KEY));
        assert_eq!(captured[0].header_count("authorization"), 0);
        assert_eq!(captured[0].header_count("x-api-key"), 1);
    }

    #[test]
    fn custom_models_url_uses_bearer_same_key_single_get_and_ignores_anthropic_paging() {
        let body = br#"{"object":"list","data":[{"id":" MiniMax-M4 "},{"id":"MiniMax-M4"},{"id":"minimax-m2"},{"id":""}],"has_more":true}"#;
        let (base, rx, handle) = start_fixed_server(vec![response_bytes(200, body)]);
        let mut list_provider = provider(&format!("{base}/anthropic/"), AuthMode::ApiKey);
        // 与主 Base URL 完全不同的路径和认证方式：这里故意以 /models/ 结尾验证规范化。
        list_provider.models_url = Some(format!(" {base}/openai/v1/models/ "));
        let result = fetch_models_with_timeout(
            &list_provider,
            &AtomicBool::new(false),
            Duration::from_secs(5),
        );
        let captured = rx.recv_timeout(Duration::from_secs(2)).expect("request");
        handle.join().unwrap();

        assert_eq!(result.status, ModelListStatus::Success, "{}", result.summary);
        assert_eq!(result.http_status, Some(200));
        assert_eq!(result.models, vec!["MiniMax-M4", "minimax-m2"]);
        assert!(result.summary.contains("2 个模型"), "{}", result.summary);
        assert!(result.summary.contains("OpenAI 兼容列表"), "{}", result.summary);
        assert!(result.summary.contains("HTTP 200"), "{}", result.summary);
        assert!(!result.summary.contains("页"), "{}", result.summary);
        assert_models_no_secret(&result);

        assert_eq!(captured.method, "GET");
        // 单次请求：不请求 /anthropic/v1/models，不带 Anthropic 分页参数，也不跟随 has_more。
        assert_eq!(captured.path, "/openai/v1/models");
        assert_eq!(captured.body.len(), 0);
        assert_eq!(captured.header("accept"), Some("application/json"));
        assert_eq!(
            captured.header("authorization"),
            Some(format!("Bearer {TEST_KEY}").as_str())
        );
        assert_eq!(captured.header_count("authorization"), 1);
        assert_eq!(captured.header_count("x-api-key"), 0);
        assert_eq!(captured.header_count("anthropic-version"), 0);
    }

    #[test]
    fn custom_models_url_empty_and_http_errors_are_reported_without_overwriting() {
        let (base, rx, handle) = start_fixed_server(vec![response_bytes(200, br#"{"object":"list","data":[]}"#)]);
        let mut list_provider = provider(&format!("{base}/anthropic"), AuthMode::Bearer);
        list_provider.models_url = Some(format!("{base}/v1"));
        let result = fetch_models_with_timeout(
            &list_provider,
            &AtomicBool::new(false),
            Duration::from_secs(5),
        );
        let captured = rx.recv_timeout(Duration::from_secs(2)).expect("request");
        handle.join().unwrap();
        assert_eq!(result.status, ModelListStatus::Empty);
        assert_eq!(result.http_status, Some(200));
        assert!(result.models.is_empty());
        assert!(result.summary.contains("未返回任何模型"), "{}", result.summary);
        assert_eq!(captured.path, "/v1/models");

        for (code, expected, needle) in [
            (404, ModelListStatus::EndpointUnavailable, "模型列表地址（OpenAI 兼容）"),
            (400, ModelListStatus::BadRequest, "模型列表地址（OpenAI 兼容）"),
            (401, ModelListStatus::AuthFailed, "认证失败"),
        ] {
            let (base, rx, handle) = start_fixed_server(vec![response_bytes(code, b"upstream secret body")]);
            let mut list_provider = provider(&format!("{base}/anthropic"), AuthMode::ApiKey);
            list_provider.models_url = Some(format!("{base}/openai"));
            let result = fetch_models_with_timeout(
                &list_provider,
                &AtomicBool::new(false),
                Duration::from_secs(5),
            );
            let captured = rx.recv_timeout(Duration::from_secs(2)).expect("request");
            handle.join().unwrap();
            assert_eq!(result.status, expected, "HTTP {code}: {}", result.summary);
            assert_eq!(result.http_status, Some(code));
            assert!(result.summary.contains(needle), "HTTP {code}: {}", result.summary);
            assert!(result.summary.contains(&format!("HTTP {code}")), "{}", result.summary);
            assert!(!result.summary.contains("upstream secret body"));
            assert!(result.models.is_empty());
            assert_eq!(captured.path, "/openai/models");
            assert_models_no_secret(&result);
        }
    }

    #[test]
    fn invalid_custom_models_url_is_rejected_before_any_network_request() {
        for invalid in [
            "ftp://api.minimax.cn/v1",
            "https://user:pass@api.minimax.cn/v1",
            "http://api.minimax.cn/v1",
        ] {
            let mut list_provider = provider("http://127.0.0.1:1", AuthMode::Bearer);
            list_provider.models_url = Some(invalid.to_string());
            let before = Instant::now();
            let result = fetch_models_with_timeout(
                &list_provider,
                &AtomicBool::new(false),
                Duration::from_secs(5),
            );
            assert_eq!(result.status, ModelListStatus::InvalidInput, "{invalid}");
            assert_eq!(result.http_status, None);
            assert!(result.summary.contains("模型列表地址"), "{}", result.summary);
            assert!(result.models.is_empty());
            assert!(before.elapsed() < Duration::from_millis(300));
        }

        // 自定义列表地址合法时，列表拉取不依赖主 Base URL 的 /v1 限制。
        let mut list_provider = provider("https://api.minimax.cn/v1", AuthMode::Bearer);
        list_provider.models_url = Some("https://api.minimax.cn/v1".into());
        assert!(validated_models_source(&list_provider).unwrap().custom_openai);
    }

    #[test]
    fn key_check_still_uses_claude_messages_endpoint_when_models_url_is_set() {
        let (base, rx, handle) =
            start_fixed_server(vec![response_bytes(200, VALID_MESSAGE.as_bytes())]);
        let mut key_provider = provider(&format!("{base}/anthropic/"), AuthMode::Bearer);
        key_provider.models_url = Some(format!("{base}/v1"));
        let result = check_key_with_timeout(
            &key_provider,
            "claude-test",
            &AtomicBool::new(false),
            Duration::from_secs(5),
        );
        let captured = rx.recv_timeout(Duration::from_secs(2)).expect("request");
        handle.join().unwrap();

        assert_eq!(result.status, KeyCheckStatus::Usable, "{}", result.summary);
        assert_eq!(result.reply_preview.as_deref(), Some("你好！这是一个测试回应。"));
        assert_eq!(captured.method, "POST");
        assert_eq!(captured.path, "/anthropic/v1/messages");
        assert_eq!(captured.header("anthropic-version"), Some("2023-06-01"));
        assert_eq!(
            captured.header("authorization"),
            Some(format!("Bearer {TEST_KEY}").as_str())
        );
        assert_eq!(captured.header_count("x-api-key"), 0);
        assert_eq!(captured.body, br#"{"max_tokens":32,"messages":[{"content":"hi","role":"user"}],"model":"claude-test","stream":false}"#);
    }

    #[test]
    fn fetch_models_paginates_and_percent_encodes_cursor() {
        let page1 = br#"{"data":[{"id":"m1","context_window":100000,"max_tokens":8192}],"has_more":true,"last_id":"models/\u5019\u9009+1"}"#;
        // Duplicate m1 on a later page has conflicting metadata and must not overwrite the
        // first occurrence (regression: an inverted condition dropped all first-page metadata).
        let page2 = br#"{"data":[{"id":"m2"},{"id":"m1","context_window":200000,"max_tokens":4096},{"id":"m3","max_input_tokens":131072,"max_output_tokens":64000}],"has_more":false}"#;
        let (result, captured) = fetch_fixed(
            vec![
                response_bytes(200, page1),
                response_bytes(200, page2),
            ],
            AuthMode::Bearer,
        );
        assert_eq!(result.status, ModelListStatus::Success);
        assert_eq!(result.models, vec!["m1", "m2", "m3"]);
        assert_eq!(result.context_windows.len(), 2);
        assert_eq!(result.context_windows.get("m1"), Some(&100_000));
        assert_eq!(result.context_windows.get("m3"), Some(&131_072));
        assert_eq!(result.output_tokens.len(), 2);
        assert_eq!(result.output_tokens.get("m1"), Some(&8_192));
        assert_eq!(result.output_tokens.get("m3"), Some(&64_000));
        assert!(!result.output_tokens.contains_key("m2"));
        assert!(result.summary.contains("3 个模型"));
        assert!(result.summary.contains("2 页"));
        assert_eq!(captured.len(), 2);
        assert_eq!(captured[0].path, "/v1/models?limit=1000");
        assert_eq!(
            captured[1].path,
            "/v1/models?limit=1000&after_id=models%2F%E5%80%99%E9%80%89%2B1"
        );
        assert_eq!(
            captured[1].header("authorization"),
            Some(format!("Bearer {TEST_KEY}").as_str())
        );
        assert_eq!(captured[1].body.len(), 0);
    }

    #[test]
    fn fetch_models_empty_or_malformed_response_is_not_success() {
        let (result, _) = fetch_fixed(vec![response_bytes(200, br#"{"data":[]}"#)], AuthMode::Bearer);
        assert_eq!(result.status, ModelListStatus::Empty);
        assert_eq!(result.http_status, Some(200));
        assert!(result.models.is_empty());
        assert!(result.summary.contains("未返回任何模型"));

        let bad: Vec<&[u8]> = vec![
            b"not json at all",
            b"[]",
            b"{}",
            br#"{"data":{}}"#,
            br#"{"data":[{}]}"#,
            br#"{"data":[{"id":""}]}"#,
            br#"{"data":[{"id":"ok"}],"has_more":"yes"}"#,
            br#"{"data":[{"id":"ok"}],"has_more":true}"#,
        ];
        for body in bad {
            let (result, _) = fetch_fixed(vec![response_bytes(200, body)], AuthMode::Bearer);
            assert_eq!(
                result.status,
                ModelListStatus::ProtocolError,
                "body={:?}",
                String::from_utf8_lossy(body)
            );
            assert_eq!(result.http_status, Some(200));
            assert!(result.models.is_empty());
            assert!(result.summary.contains("协议错误"));
            assert_models_no_secret(&result);
        }
    }

    #[test]
    fn fetch_models_repeated_cursor_is_stopped() {
        let page = br#"{"data":[{"id":"a"}],"has_more":true,"last_id":"same"}"#;
        let (result, captured) = fetch_fixed(
            vec![response_bytes(200, page), response_bytes(200, page)],
            AuthMode::Bearer,
        );
        assert_eq!(result.status, ModelListStatus::ProtocolError);
        assert!(result.summary.contains("分页游标重复"));
        assert!(result.models.is_empty());
        assert_eq!(captured.len(), 2);
    }

    #[test]
    fn fetch_models_http_statuses_map_to_fixed_messages() {
        let cases: &[(u16, ModelListStatus)] = &[
            (401, ModelListStatus::AuthFailed),
            (403, ModelListStatus::Forbidden),
            (402, ModelListStatus::PaymentRequired),
            (404, ModelListStatus::EndpointUnavailable),
            (400, ModelListStatus::BadRequest),
            (418, ModelListStatus::BadRequest),
            (429, ModelListStatus::RateLimited),
            (500, ModelListStatus::ServerError),
            (503, ModelListStatus::ServerError),
            (204, ModelListStatus::ProtocolError),
        ];
        for &(code, expected) in cases {
            let (result, _) = fetch_fixed(
                vec![response_bytes(code, b"{\"error\":\"server text that must not appear sk-test-netcheck-SECRET-0123456789\"}")],
                AuthMode::Bearer,
            );
            assert_eq!(result.status, expected, "HTTP {code}");
            assert_eq!(result.http_status, Some(code));
            assert!(result.summary.contains(&format!("HTTP {code}")), "{}", result.summary);
            assert!(!result.summary.contains("server text"));
            assert!(!result.summary.contains(TEST_KEY));
            assert!(result.models.is_empty());
            if code == 404 {
                assert!(result.summary.contains("/v1/models"));
                assert!(result.summary.contains("Base URL"));
            }
            if code == 402 {
                assert!(result.summary.contains("余额或套餐额度不足"), "{}", result.summary);
            }
        }
    }

    #[test]
    fn fetch_models_slow_response_times_out_within_short_timeout() {
        let (base, _rx, handle) = start_server(move |_| {
            thread::sleep(Duration::from_millis(600));
            Some(response_bytes(200, br#"{"data":[{"id":"a"}]}"#))
        });
        let provider = provider(&base, AuthMode::Bearer);
        let before = Instant::now();
        let result = fetch_models_with_timeout(
            &provider,
            &AtomicBool::new(false),
            Duration::from_millis(200),
        );
        let wall = before.elapsed();
        assert_eq!(result.status, ModelListStatus::Timeout);
        assert_eq!(result.http_status, None);
        assert!(result.models.is_empty());
        assert!(wall < Duration::from_millis(1500), "实际等待 {:?}", wall);
        assert!(result.elapsed_ms >= 100);
        assert_models_no_secret(&result);
        let _ = handle.join();
    }

    #[test]
    fn fetch_models_cancel_returns_quickly_while_waiting() {
        let (base, rx, handle) = start_server(move |_| {
            thread::sleep(Duration::from_millis(600));
            Some(response_bytes(200, br#"{"data":[{"id":"a"}]}"#))
        });
        let provider = provider(&base, AuthMode::Bearer);
        let cancel = Arc::new(AtomicBool::new(false));
        let cancel_thread = cancel.clone();
        let fetcher = thread::spawn(move || {
            fetch_models_with_timeout(&provider, &cancel_thread, Duration::from_secs(5))
        });
        let _captured = rx.recv_timeout(Duration::from_secs(2)).expect("request arrived");
        thread::sleep(Duration::from_millis(30));
        let before = Instant::now();
        cancel.store(true, Ordering::SeqCst);
        let result = fetcher.join().unwrap();
        let reaction = before.elapsed();
        assert_eq!(result.status, ModelListStatus::Cancelled);
        assert_eq!(result.http_status, None);
        assert!(result.models.is_empty());
        assert!(reaction < Duration::from_millis(500), "取消响应耗时 {:?}", reaction);
        assert_models_no_secret(&result);
        let _ = handle.join();
    }

    #[test]
    fn fetch_models_invalid_inputs_do_not_spawn_network_requests() {
        let provider = provider("http://127.0.0.1:1", AuthMode::Bearer);

        let mut no_key = provider.clone();
        no_key.api_key = String::new();
        let result = fetch_models_with_timeout(
            &no_key,
            &AtomicBool::new(false),
            Duration::from_secs(1),
        );
        assert_eq!(result.status, ModelListStatus::InvalidInput);
        assert!(result.summary.contains("API Key"));
        assert!(result.models.is_empty());

        let mut bad_base = provider.clone();
        bad_base.base_url = "ftp://example.com".into();
        let result = fetch_models_with_timeout(
            &bad_base,
            &AtomicBool::new(false),
            Duration::from_secs(1),
        );
        assert_eq!(result.status, ModelListStatus::InvalidInput);
        assert!(result.summary.contains("Base URL"));

        let mut openai_base = provider.clone();
        openai_base.base_url = format!("{}/v1", provider.base_url.trim_end_matches('/'));
        let result = fetch_models_with_timeout(
            &openai_base,
            &AtomicBool::new(false),
            Duration::from_secs(1),
        );
        assert_eq!(result.status, ModelListStatus::InvalidInput);
        assert!(result.summary.contains("不能以 /v1 结尾"), "{}", result.summary);
        assert!(result.summary.contains("https://api.minimax.cn/anthropic"), "{}", result.summary);
        assert!(result.models.is_empty());

        let before = Instant::now();
        let result = fetch_models_with_timeout(&provider, &AtomicBool::new(true), Duration::from_secs(1));
        assert_eq!(result.status, ModelListStatus::Cancelled);
        assert!(before.elapsed() < Duration::from_millis(100));

        let before = Instant::now();
        let result = fetch_models_with_timeout(&provider, &AtomicBool::new(false), Duration::ZERO);
        assert_eq!(result.status, ModelListStatus::Timeout);
        assert!(before.elapsed() < Duration::from_millis(100));
    }

    #[test]
    fn fetch_models_connection_failure_is_network_error() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        drop(listener);
        let provider = provider(&format!("http://127.0.0.1:{port}"), AuthMode::Bearer);
        let result = fetch_models_with_timeout(
            &provider,
            &AtomicBool::new(false),
            Duration::from_secs(3),
        );
        assert_eq!(result.status, ModelListStatus::NetworkError);
        assert_eq!(result.http_status, None);
        assert!(result.models.is_empty());
        assert_models_no_secret(&result);
    }

    fn routing_header<'a>(request: &'a PreparedRequest, name: &str) -> Option<&'a str> {
        request.headers.split("\r\n").find_map(|line| {
            let (key, value) = line.split_once(':')?;
            key.eq_ignore_ascii_case(name).then_some(value.trim())
        })
    }

    #[test]
    fn opencode_go_probe_identifies_its_session_without_changing_other_providers() {
        // Pure request construction against the documented public endpoint; no network or real key.
        let mut p = provider("https://opencode.ai/inference/go", AuthMode::Bearer);
        p.models = vec!["deepseek-v4.1-flash".into()];
        for (base, expected_path) in [
            ("https://opencode.ai/inference/go", "/inference/go/v1/messages"),
            ("https://OPENCODE.AI/inference/go/", "/inference/go/v1/messages"),
            // Existing real providers store this longer Claude-specific Go base. It must
            // receive the same routing header as the short form (MissingSessionID regression).
            ("https://opencode.ai/inference/go/anthropic", "/inference/go/anthropic/v1/messages"),
            ("https://opencode.ai/inference/go/anthropic/", "/inference/go/anthropic/v1/messages"),
        ] {
            p.base_url = base.into();
            let first = prepare_request(&p, "deepseek-v4.1-flash").expect("valid OpenCode Go request");
            let second = prepare_request(&p, "deepseek-v4.1-flash").expect("valid OpenCode Go request");
            assert_eq!(first.method, "POST");
            assert_eq!(first.host.to_ascii_lowercase(), "opencode.ai");
            assert_eq!(first.path, expected_path);
            let sid = routing_header(&first, "x-opencode-session").expect("session header");
            let again = routing_header(&second, "x-opencode-session").expect("session header");
            // Canonical UUID v4. Compare length/bytes only; the value is non-secret anyway.
            assert_eq!(sid.len(), 36, "{base}");
            assert!(sid.bytes().enumerate().all(|(i, b)| if matches!(i, 8 | 13 | 18 | 23) { b == b'-' } else { b.is_ascii_hexdigit() && !b.is_ascii_uppercase() }), "{base}");
            assert_eq!(sid.as_bytes()[14], b'4', "RFC 4122 version 4");
            assert!(matches!(sid.as_bytes()[19], b'8' | b'9' | b'a' | b'b'), "RFC 4122 variant");
            assert_ne!(sid, again, "each standalone probe is its own conversation");
            assert!(first.headers.contains("Authorization: Bearer "));
            assert!(!first.headers.to_ascii_lowercase().contains("user-agent"), "WinHTTP/ureq already identify ClaudeSwitch");
            let body: serde_json::Value = serde_json::from_slice(&first.body).unwrap();
            assert_eq!(body["model"], "deepseek-v4.1-flash");
            assert_eq!(body["max_tokens"], 32);
        }

        for base in [
            "https://opencode.ai/inference/anthropic",
            "https://opencode.ai/inference/zen",
            "https://api.example.test/inference/go",
        ] {
            p.base_url = base.into();
            let request = prepare_request(&p, "deepseek-v4.1-flash").unwrap();
            assert!(routing_header(&request, "x-opencode-session").is_none(), "must not leak routing header to {base}");
        }
        let not_go = [
            "https://opencode.ai/inference/go-other/v1/messages",
            "https://opencode.ai/inference/go/v1/messages/extra",
            "https://opencode.ai/inference/go/openai/v1/messages",
            "https://opencode.ai/inference/go/anthropic-other/v1/messages",
            "https://opencode.ai/inference/go/anthropic/v1/messages/extra",
            "https://opencode.ai.evil.test/inference/go/v1/messages",
            "http://opencode.ai/inference/go/v1/messages",
        ];
        for url in not_go {
            let endpoint = parse_endpoint(url).unwrap();
            assert!(!is_opencode_go_messages(&endpoint), "{url}");
        }
        assert!(is_opencode_go_messages(&parse_endpoint("https://opencode.ai/inference/go/v1/messages").unwrap()));
    }

    #[test]
    fn percent_encoder_matches_query_component_rules() {
        assert_eq!(
            percent_encode_query_value("aZ09-._~ /+?%候选"),
            "aZ09-._~%20%2F%2B%3F%25%E5%80%99%E9%80%89"
        );
    }

    #[test]
    fn models_page_extracts_only_verified_integer_context_limits() {
        let body = serde_json::json!({"data": [
            {"id": "vendor-nested", "limit": {"context": 1000000}, "type": "model"},
            {"id": "vendor-window-string", "context_window": " 262144 "},
            {"id": "vendor-camel", "contextWindow": 131072},
            {"id": "vendor-openrouter", "top_provider": {"context_length": 65536}},
            {"id": "output-only", "max_tokens": 8192, "max_output_tokens": 4096},
            {"id": "bad-string", "context_window": "1m"},
            {"id": "bad-negative", "context_window": -5},
            {"id": "bad-small", "context_window": 999},
            {"id": "bad-huge", "context_window": 100000001},
            {"id": "bad-float", "context_window": 131072.5},
            {"id": "real-opencode-shape", "type": "model", "display_name": "DeepSeek", "created_at": "2026-01-01"}
        ]});
        let page = parse_models_page(body.to_string().as_bytes()).unwrap();
        assert_eq!(page.models.len(), 11);
        assert_eq!(page.context_windows.len(), 4);
        assert_eq!(page.context_windows["vendor-nested"], 1_000_000);
        assert_eq!(page.context_windows["vendor-window-string"], 262_144);
        assert_eq!(page.context_windows["vendor-camel"], 131_072);
        assert_eq!(page.context_windows["vendor-openrouter"], 65_536);
        assert_eq!(page.output_tokens.get("output-only"), Some(&8_192));
        assert_eq!(page.output_tokens.len(), 1, "context fields must never be treated as output limits");
        for absent in ["output-only", "bad-string", "bad-negative", "bad-small", "bad-huge", "bad-float", "real-opencode-shape"] {
            assert!(!page.context_windows.contains_key(absent), "{absent}");
        }
        assert_eq!(context_tokens_value(&serde_json::json!(1000)), Some(1000));
        assert_eq!(context_tokens_value(&serde_json::json!("100000000")), Some(100_000_000));
        assert_eq!(context_tokens_value(&serde_json::json!("+1000")), None);
        assert_eq!(context_tokens_value(&serde_json::json!(null)), None);
    }

    #[test]
    fn models_page_extracts_verified_output_limits_separately_from_context() {
        let body = serde_json::json!({"data": [
            {"id": "anthropic-official", "max_tokens": 64000, "max_input_tokens": 200000},
            {"id": "prefer-canonical", "max_tokens": 8192, "max_output_tokens": 4096},
            {"id": "output-string", "max_output_tokens": " 128000 "},
            {"id": "output-camel", "maxOutputTokens": 32768},
            {"id": "output-max-completion", "max_completion_tokens": 16384},
            {"id": "output-length", "max_output_length": 12288},
            {"id": "output-token-limit", "output_token_limit": 24576},
            {"id": "vendor-nested", "limit": {"context": 1000000, "output": 393216}},
            {"id": "vendor-openrouter", "top_provider": {"context_length": 65536, "max_completion_tokens": 65536}},
            {"id": "bad-zero", "max_tokens": 0},
            {"id": "bad-small-int", "max_tokens": 1023},
            {"id": "bad-small-string", "max_output_tokens": "512"},
            {"id": "bad-negative", "max_tokens": -5},
            {"id": "bad-huge", "max_tokens": 100000001},
            {"id": "bad-float", "max_tokens": 8192.5},
            {"id": "bad-suffix", "max_output_tokens": "1m"},
            {"id": "bad-null", "max_tokens": null},
            {"id": "context-only", "context_window": 200000, "max_input_tokens": 200000}
        ]});
        let page = parse_models_page(body.to_string().as_bytes()).unwrap();
        assert_eq!(page.models.len(), 18);
        assert_eq!(page.output_tokens.len(), 9);
        assert_eq!(page.output_tokens["anthropic-official"], 64_000);
        assert_eq!(page.output_tokens["prefer-canonical"], 8_192);
        assert_eq!(page.output_tokens["output-string"], 128_000);
        assert_eq!(page.output_tokens["output-camel"], 32_768);
        assert_eq!(page.output_tokens["output-max-completion"], 16_384);
        assert_eq!(page.output_tokens["output-length"], 12_288);
        assert_eq!(page.output_tokens["output-token-limit"], 24_576);
        assert_eq!(page.output_tokens["vendor-nested"], 393_216);
        assert_eq!(page.output_tokens["vendor-openrouter"], 65_536);
        for absent in ["bad-zero", "bad-small-int", "bad-small-string", "bad-negative", "bad-huge", "bad-float", "bad-suffix", "bad-null", "context-only"] {
            assert!(!page.output_tokens.contains_key(absent), "{absent}");
        }
        // Output metadata never leaks into context metadata and vice versa.
        assert_eq!(page.context_windows.len(), 4);
        assert_eq!(page.context_windows["vendor-nested"], 1_000_000);
        assert_eq!(page.context_windows["vendor-openrouter"], 65_536);
        // `max_input_tokens` is documented context metadata; it must not enter output_tokens,
        // while max_tokens/max_output/limit.output stay out of context_windows.
        assert_eq!(page.context_windows["anthropic-official"], 200_000);
        assert_eq!(page.context_windows["context-only"], 200_000);
        for output_name in ["prefer-canonical", "output-string", "output-camel", "output-max-completion", "output-length", "output-token-limit"] {
            assert!(!page.context_windows.contains_key(output_name), "{output_name}");
        }
        assert!(!page.output_tokens.contains_key("context-only"));
        assert_eq!(page.output_tokens["anthropic-official"], 64_000);

        assert_eq!(output_tokens_value(&serde_json::json!(1024)), Some(1024));
        assert_eq!(output_tokens_value(&serde_json::json!("100000000")), Some(100_000_000));
        assert_eq!(output_tokens_value(&serde_json::json!(1_000)), None);
        assert_eq!(output_tokens_value(&serde_json::json!("+8192")), None);
    }
}
