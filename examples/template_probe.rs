//! 可重复运行的模板端点联通性探测（显式手动运行；不参与应用启动、构建或普通测试）。
//!
//! 用法：`cargo run --example template_probe`
//!
//! 对 `templates::all()` 每一条模板，用与桌面应用完全相同的 `netcheck` 请求路径、
//! 认证头和证书校验，携带明确无效的测试凭据依次检查两项：
//! 1. `GET .../v1/models?limit=1000`（界面「拉取模型列表」路径）；
//! 2. `POST .../v1/messages`（模板真正要服务的 Anthropic 推理入口，使用该模板第一条推荐模型）。
//!
//! 目标只是确认端点有 HTTP 响应；任何 HTTP 状态都说明有反应，401/403 是无效凭据的预期结果。
//! 仅发送固定无效的 `TEST_KEY`；不读取用户 Key，不保存供应商。若某个端点错误地接受无效
//! 凭据返回 200，也不会重试或继续请求。请只手动运行，不要接入自动测试。

use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::Duration;

use claude_switch::model::{AuthMode, Provider};
use claude_switch::netcheck::{check_key_with_timeout, fetch_models_with_timeout};
use claude_switch::templates;

const TEST_KEY: &str = "sk-claude-switch-connectivity-probe-invalid-0000000000";
const WORKERS: usize = 6;
const TIMEOUT_SECS: u64 = 15;

fn main() {
    let all = templates::all();
    let next = AtomicUsize::new(0);
    let results: Mutex<Vec<Option<String>>> = Mutex::new((0..all.len()).map(|_| None).collect());
    std::thread::scope(|scope| {
        for _ in 0..WORKERS.min(all.len()) {
            scope.spawn(|| loop {
                let i = next.fetch_add(1, Ordering::SeqCst);
                let Some(tpl) = all.get(i) else { break };
                let provider = Provider {
                    id: 0,
                    name: tpl.name.to_string(),
                    base_url: tpl.base_url.to_string(),
                    models_url: None,
                    auth: tpl.auth,
                    api_key: TEST_KEY.to_string(),
                    models: Vec::new(),
                    model_context_windows: Default::default(),
                    model_output_tokens: Default::default(),
                };
                let cancel = AtomicBool::new(false);
                let timeout = Duration::from_secs(TIMEOUT_SECS);
                let models = fetch_models_with_timeout(&provider, &cancel, timeout);
                // `check_key` 只发送最小 Messages 请求，不回显响应正文，只报告状态与是否收到回应。
                let probe_model = tpl.fallback_models.first().copied().unwrap_or_default();
                let messages = check_key_with_timeout(&provider, probe_model, &cancel, timeout);
                let messages_responded = messages.http_status.is_some();
                let models_responded = models.http_status.is_some();
                let row = serde_json::json!({
                    "index": i,
                    "id": tpl.id,
                    "name": tpl.name,
                    "group": match tpl.group {
                        templates::TemplateGroup::Vendor => "vendor",
                        templates::TemplateGroup::Plan => "plan",
                        templates::TemplateGroup::Gateway => "gateway",
                    },
                    "base_url": tpl.base_url,
                    "auth": match tpl.auth { AuthMode::ApiKey => "api_key", AuthMode::Bearer => "bearer" },
                    "support": match tpl.support {
                        templates::ModelSupport::Full => "full",
                        templates::ModelSupport::Partial => "partial",
                    },
                    "fallback_count": tpl.fallback_models.len(),
                    "models_status": format!("{:?}", models.status),
                    "models_http_status": models.http_status,
                    "models_elapsed_ms": models.elapsed_ms,
                    "models_responded": models_responded,
                    "models_summary": models.summary,
                    "models_returned": models.models.len(),
                    "probe_model": probe_model,
                    "messages_status": format!("{:?}", messages.status),
                    "messages_http_status": messages.http_status,
                    "messages_elapsed_ms": messages.elapsed_ms,
                    "messages_responded": messages_responded,
                    "messages_answered_200": messages.reply_preview.is_some(),
                    "messages_summary": messages.summary,
                    "responded": models_responded || messages_responded,
                });
                *results.lock().unwrap().get_mut(i).unwrap() = Some(row.to_string());
            });
        }
    });
    let rows = results.into_inner().unwrap();
    for row in rows {
        println!("{}", row.expect("worker must fill every row"));
    }
    // 便于人工快速扫读的统计输出到 stderr，不污染 JSONL 标准输出。
    eprintln!("probe complete: {} templates", all.len());
}
