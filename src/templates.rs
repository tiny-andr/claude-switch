//! 内嵌的 Anthropic Messages 兼容供应商模板（编译期静态数据，运行时零网络）。
//!
//! 数据来源：`anomalyco/opencode` 的 `packages/core/src/models-dev/snapshot.txt`
//! @ `6d62256fea729ba16f4ed403871fdc3ce8557eb3`（2026-12-19），与 `deepseek-ai/deepseek-harness`
//! @ `9e7a0955611d0ce6ad198b8b750cbb90ee1d120b` / pi-ai 1.10.0 交叉印证 9 条。
//!
//! 收录口径（2026-12-20 产品确认）：
//! - 只收原生提供 Anthropic Messages 协议端点的服务（不要求它是唯一协议）；
//! - 只要 API Key / Token 路径且端点静态；账号 OAuth、云凭证、多字段动态端点不进模板；
//! - A 级（双源印证 / 专用适配器）与 B 级（通用 Anthropic 兼容适配器）共 45 条。
//!
//! `base_url` 已把上游消息协议 `base_url` 末尾的 `/v1` 去掉，可直接填入 `Provider.base_url`。
//! `fallback_models` 是该模板中上游标注支持 Messages 的聊天模型（推荐 Messages 的排前），
//! 用于部分支持模板的拉取结果过滤与拉取失败时的一键兜底；运行时不会自动写入模型框。
//! 该文件中的清单是静态数据；更新时请带来源提交重新生成并审阅 diff。

use crate::model::{AuthMode, Provider};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TemplateGroup {
    /// 模型厂商官方端点。
    Vendor,
    /// Coding Plan / Token Plan 等套餐端点。
    Plan,
    /// 云平台、推理托管与聚合网关。
    Gateway,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ModelSupport {
    /// 上游目录中该 provider 的全部聊天模型都暴露 Messages 协议。
    Full,
    /// 只有部分聊天模型暴露 Messages；拉取结果需按 `fallback_models` 过滤。
    Partial,
}

#[derive(Clone, Copy, Debug)]
pub struct ProviderTemplate {
    /// 稳定 slug（沿用上游 provider id，便于溯源；不会写入供应商库）。
    pub id: &'static str,
    /// 选择模板后自动填入的供应商名称。
    pub name: &'static str,
    pub group: TemplateGroup,
    /// 归一化后的 Claude Code Base URL：https、无尾斜杠、不以 /v1 结尾。
    pub base_url: &'static str,
    /// API Key 在 Messages 端点上的推荐发送方式（用户仍可在表单中手动切换）。
    pub auth: AuthMode,
    pub support: ModelSupport,
    /// 上游目录里该 provider 支持 Messages 的聊天模型 ID：推荐 Messages 的在前，其余在后。
    /// 同时用作拉取结果过滤白名单与拉取失败时的推荐模型兜底。
    pub fallback_models: &'static [&'static str],
}

/// 45 条内嵌模板：按「模型厂商 → 套餐 → 云平台与网关」分组排列。
pub static TEMPLATES: &[ProviderTemplate] = &[
    ProviderTemplate {
        id: "anthropic",
        name: "Anthropic",
        group: TemplateGroup::Vendor,
        base_url: "https://api.anthropic.com",
        auth: AuthMode::ApiKey,
        support: ModelSupport::Full,
        fallback_models: &[
            "claude-fable-5-2",
            "claude-opus-4-5",
            "claude-haiku-4-5",
            "claude-opus-5-5",
            "claude-fable-5",
            "claude-haiku-4-5-20251001",
            "claude-sonnet-5",
            "claude-opus-4-5-20251101",
            "claude-fable-5-1",
            "claude-opus-4-8",
            "claude-haiku-5-5",
            "claude-opus-5",
            "claude-opus-4-6",
            "claude-opus-4-7",
            "claude-sonnet-5-5",
            "claude-sonnet-4-6",
        ],
    },
    ProviderTemplate {
        id: "deepseek",
        name: "DeepSeek",
        group: TemplateGroup::Vendor,
        base_url: "https://api.deepseek.com/anthropic",
        auth: AuthMode::ApiKey,
        support: ModelSupport::Full,
        fallback_models: &[
            "deepseek-v4-flash",
            "deepseek-v4-flash-vision-exp",
            "deepseek-flash",
            "deepseek-v4-pro",
        ],
    },
    ProviderTemplate {
        id: "meta",
        name: "Meta",
        group: TemplateGroup::Vendor,
        base_url: "https://api.meta.ai",
        auth: AuthMode::Bearer,
        support: ModelSupport::Full,
        fallback_models: &[
            "muse-spark-1.1",
            "muse-spark-1.2",
            "muse-spark-1.3-contributor",
            "muse-wonder-1.0",
            "muse-spark-1.3",
            "muse-ember-1.1",
            "muse-spark-1.2-contributor",
            "muse-ember-1.0",
        ],
    },
    ProviderTemplate {
        id: "minimax",
        name: "MiniMax (minimax.io)",
        group: TemplateGroup::Vendor,
        base_url: "https://api.minimax.io/anthropic",
        auth: AuthMode::Bearer,
        support: ModelSupport::Full,
        fallback_models: &[
            "MiniMax-M2.5-highspeed",
            "MiniMax-M2.7-highspeed",
            "MiniMax-M2",
            "MiniMax-M3.1-Flash",
            "MiniMax-M3",
            "MiniMax-M2.5",
            "MiniMax-M2.1",
            "MiniMax-M2.7",
            "MiniMax-M4",
        ],
    },
    ProviderTemplate {
        id: "minimax-cn",
        name: "MiniMax (minimax.cn)",
        group: TemplateGroup::Vendor,
        base_url: "https://api.minimax.cn/anthropic",
        auth: AuthMode::Bearer,
        support: ModelSupport::Full,
        fallback_models: &[
            "MiniMax-M2.5-highspeed",
            "MiniMax-M2.7-highspeed",
            "MiniMax-M2",
            "MiniMax-M3.1-Flash",
            "MiniMax-M3",
            "MiniMax-M2.5",
            "MiniMax-M2.1",
            "MiniMax-M2.7",
            "MiniMax-M4",
        ],
    },
    ProviderTemplate {
        id: "moonshotai",
        name: "Moonshot AI",
        group: TemplateGroup::Vendor,
        base_url: "https://api.moonshot.ai/anthropic",
        auth: AuthMode::Bearer,
        support: ModelSupport::Full,
        fallback_models: &[
            "kimi-k2.7-code-highspeed",
            "kimi-k3.1-pro-highspeed",
            "kimi-k3.1-pro",
            "kimi-k2.7-code",
            "kimi-k3",
            "kimi-k2.6",
        ],
    },
    ProviderTemplate {
        id: "moonshotai-cn",
        name: "Moonshot AI (China)",
        group: TemplateGroup::Vendor,
        base_url: "https://api.moonshot.cn/anthropic",
        auth: AuthMode::Bearer,
        support: ModelSupport::Full,
        fallback_models: &[
            "kimi-k2.7-code-highspeed",
            "kimi-k3.1-pro-highspeed",
            "kimi-k3.1-pro",
            "kimi-k2.7-code",
            "kimi-k3",
            "kimi-k2.6",
        ],
    },
    ProviderTemplate {
        id: "zai",
        name: "Z.AI",
        group: TemplateGroup::Vendor,
        base_url: "https://api.z.ai/api/anthropic",
        auth: AuthMode::Bearer,
        support: ModelSupport::Partial,
        fallback_models: &[
            "glm-4.7-flash",
            "glm-4.5-air",
            "glm-4.6v",
            "glm-5.1",
            "glm-4.5",
            "glm-5-turbo",
            "glm-5.3",
            "glm-4.5-flash",
            "glm-5.3-flash",
            "glm-4.6v-flash",
            "glm-4.6",
            "glm-4.5-x",
            "glm-4.7-flashx",
            "glm-4.5v",
            "glm-4.7",
            "glm-4-32b-0414-128k",
            "glm-5v-turbo",
            "glm-5.4",
            "glm-5.3-flashx",
            "glm-4.6v-flashx",
            "glm-4.5-airx",
            "glm-5.3-flashx-legal",
            "glm-5",
            "glm-5.2",
        ],
    },
    ProviderTemplate {
        id: "zhipuai",
        name: "Zhipu AI",
        group: TemplateGroup::Vendor,
        base_url: "https://open.bigmodel.cn/api/anthropic",
        auth: AuthMode::Bearer,
        support: ModelSupport::Partial,
        fallback_models: &[
            "glm-4.7-flash",
            "glm-4.5-air",
            "glm-4.6v",
            "glm-5.1",
            "glm-4.5",
            "glm-5-turbo",
            "glm-5.3",
            "glm-4.5-flash",
            "glm-5.3-flash",
            "glm-4.6v-flash",
            "glm-4.6",
            "glm-4.7-flashx",
            "glm-4.5v",
            "glm-4.7",
            "glm-5v-turbo",
            "glm-5.4",
            "glm-5.3-flashx",
            "glm-4.6v-flashx",
            "glm-5.3-flashx-legal",
            "glm-5",
            "glm-5.2",
        ],
    },
    ProviderTemplate {
        id: "alibaba",
        name: "Alibaba",
        group: TemplateGroup::Vendor,
        base_url: "https://dashscope-intl.aliyuncs.com/apps/anthropic",
        auth: AuthMode::Bearer,
        support: ModelSupport::Partial,
        fallback_models: &[
            "deepseek-v4-pro-0813",
            "qwen3.8-max-0902",
            "glm-5.1",
            "qwen3.8-flash",
            "qwen3.7-max",
            "qwen3-vl-plus",
            "glm-5.3",
            "qwen3.5-35b-a3b",
            "qwen-plus",
            "deepseek-v4-flash-0731",
            "qwen3.5-122b-a10b",
            "qwen4-35b-a3b",
            "qwen3.8-27b",
            "qwen3.6-flash",
            "kimi-k3.1-pro",
            "qwen3-vl-30b-a3b",
            "qwen3.5-plus",
            "qwen3.6-27b",
            "deepseek-v4.1-flash-1017",
            "kimi-k2.7-code",
            "qwen3.5-27b",
            "qwen3.7-plus",
            "kimi-k3",
            "qwen3-coder-flash",
            "qwen3.5-397b-a17b",
            "qwen3.6-35b-a3b",
            "glm-5.3-prime",
            "qwen3-omni-flash",
            "glm-5.4",
            "qwen3.8-max",
            "qwen3.6-plus",
            "qwen-flash",
            "qwen-max",
            "qwen3.5-flash",
            "qwen4-max",
            "kimi-k3.1-pro-prime",
            "qwen3.7-flash",
            "deepseek-v4-pro",
            "qwen3.8-2.4t-a95b",
            "qwen3.8-omni-flash",
            "glm-5.2",
            "deepseek-v4.1-flash",
            "mindlab/macaron-v1.1-coding-venti",
            "mindlab/macaron-v1.1-venti",
            "mindlab/macaron-v1-tall",
            "mindlab/macaron-v1.1-venti-pro",
        ],
    },
    ProviderTemplate {
        id: "alibaba-cn",
        name: "Alibaba (China)",
        group: TemplateGroup::Vendor,
        base_url: "https://dashscope.aliyuncs.com/apps/anthropic",
        auth: AuthMode::Bearer,
        support: ModelSupport::Partial,
        fallback_models: &[
            "deepseek-v4-pro-0813",
            "qwen3.8-max-0902",
            "glm-5.1",
            "qwen3.8-flash",
            "qwen3.7-max",
            "qwen3-vl-plus",
            "glm-5.3",
            "qwen3.5-35b-a3b",
            "qwen-plus",
            "deepseek-v4-flash-0731",
            "qwen3.5-122b-a10b",
            "qwen4-35b-a3b",
            "qwen3.8-27b",
            "qwen3.6-flash",
            "kimi-k3.1-pro",
            "qwen3.5-plus",
            "qwen3.6-27b",
            "deepseek-v4.1-flash-1017",
            "kimi-k2.7-code",
            "qwen3.5-27b",
            "qwen3.7-plus",
            "kimi-k3",
            "qwen3-coder-flash",
            "qwen3.5-397b-a17b",
            "qwen3.6-35b-a3b",
            "MiniMax-M2.5",
            "kimi-k2.5",
            "glm-5.3-prime",
            "qwen3-omni-flash",
            "glm-5.4",
            "qwen3.8-max",
            "qwen3.6-plus",
            "qwen-flash",
            "qwen-max",
            "qwen3.5-flash",
            "qwen4-max",
            "kimi-k3.1-pro-prime",
            "qwen3.7-flash",
            "deepseek-v4-pro",
            "qwen3.8-2.4t-a95b",
            "qwen3.8-omni-flash",
            "glm-5",
            "glm-5.2",
            "kimi-k2.6",
            "deepseek-v4.1-flash",
        ],
    },
    ProviderTemplate {
        id: "xiaomi",
        name: "Xiaomi",
        group: TemplateGroup::Vendor,
        base_url: "https://api.xiaomimimo.com/anthropic",
        auth: AuthMode::ApiKey,
        support: ModelSupport::Full,
        fallback_models: &[
            "mimo-v2.6-pro-ultraspeed",
            "mimo-v2.6-flash",
            "mimo-v2.6-pro",
        ],
    },
    ProviderTemplate {
        id: "stepfun-ai",
        name: "StepFun (Global)",
        group: TemplateGroup::Vendor,
        base_url: "https://api.stepfun.ai",
        auth: AuthMode::ApiKey,
        support: ModelSupport::Partial,
        fallback_models: &[
            "step-3.5-flash-2603",
            "step-5",
            "step-5-preview",
            "step-3.5-flash",
            "step-3.7-flash",
        ],
    },
    ProviderTemplate {
        id: "stepfun",
        name: "StepFun (China)",
        group: TemplateGroup::Vendor,
        base_url: "https://api.stepfun.com",
        auth: AuthMode::ApiKey,
        support: ModelSupport::Partial,
        fallback_models: &[
            "step-3.5-flash-2603",
            "step-5",
            "step-5-preview",
            "step-3.5-flash",
            "step-3.7-flash",
        ],
    },
    ProviderTemplate {
        id: "bailing",
        name: "Bailing",
        group: TemplateGroup::Vendor,
        base_url: "https://api.ant-ling.com/anthropic",
        auth: AuthMode::ApiKey,
        support: ModelSupport::Full,
        fallback_models: &[
            "Ling-3.1-flash",
            "Ling-3.2-flash",
            "Ling-3.0-tiny",
            "Ling-3.0-flash-VL",
            "Ling-3.0-flash",
        ],
    },
    ProviderTemplate {
        id: "longcat",
        name: "LongCat",
        group: TemplateGroup::Vendor,
        base_url: "https://api.longcat.chat/anthropic",
        auth: AuthMode::ApiKey,
        support: ModelSupport::Full,
        fallback_models: &["LongCat-2.5", "LongCat-2.0"],
    },
    ProviderTemplate {
        id: "alibaba-token-plan",
        name: "Alibaba Token Plan",
        group: TemplateGroup::Plan,
        base_url: "https://token-plan.maas.qwencloudapi.com/apps/anthropic",
        auth: AuthMode::Bearer,
        support: ModelSupport::Full,
        fallback_models: &[
            "deepseek-v4-pro-0813",
            "glm-5.1",
            "qwen3.8-flash",
            "qwen3.7-max",
            "glm-5.3",
            "deepseek-v4-flash-0731",
            "qwen3.6-flash",
            "kimi-k3.1-pro",
            "deepseek-v4.1-flash-1017",
            "kimi-k2.7-code",
            "qwen3.7-plus",
            "MiniMax-M2.5",
            "kimi-k2.5",
            "glm-5.4",
            "qwen3.8-max",
            "qwen3.6-plus",
            "qwen4-max-preview",
            "qwen4-max",
            "deepseek-v4-pro",
            "glm-5",
            "glm-5.2",
            "kimi-k2.6",
            "deepseek-v4.1-flash",
        ],
    },
    ProviderTemplate {
        id: "alibaba-token-plan-cn",
        name: "Alibaba Token Plan (China)",
        group: TemplateGroup::Plan,
        base_url: "https://token-plan.maas.qianwenaiapi.com/apps/anthropic",
        auth: AuthMode::Bearer,
        support: ModelSupport::Full,
        fallback_models: &[
            "deepseek-v4-pro-0813",
            "glm-5.1",
            "qwen3.8-flash",
            "qwen3.7-max",
            "glm-5.3",
            "deepseek-v4-flash-0731",
            "qwen3.6-flash",
            "kimi-k3.1-pro",
            "deepseek-v4.1-flash-1017",
            "kimi-k2.7-code",
            "qwen3.7-plus",
            "MiniMax-M2.5",
            "kimi-k2.5",
            "glm-5.4",
            "qwen3.8-max",
            "qwen3.6-plus",
            "qwen4-max-preview",
            "qwen4-max",
            "deepseek-v4-pro",
            "glm-5",
            "glm-5.2",
            "kimi-k2.6",
            "deepseek-v4.1-flash",
        ],
    },
    ProviderTemplate {
        id: "alibaba-coding-plan",
        name: "Alibaba Coding Plan",
        group: TemplateGroup::Plan,
        base_url: "https://coding-intl.dashscope.aliyuncs.com/apps/anthropic",
        auth: AuthMode::Bearer,
        support: ModelSupport::Full,
        fallback_models: &[
            "qwen3.5-plus",
            "qwen3.7-plus",
            "MiniMax-M2.5",
            "kimi-k2.5",
            "qwen3.6-plus",
            "glm-5",
        ],
    },
    ProviderTemplate {
        id: "alibaba-coding-plan-cn",
        name: "Alibaba Coding Plan (China)",
        group: TemplateGroup::Plan,
        base_url: "https://coding.dashscope.aliyuncs.com/apps/anthropic",
        auth: AuthMode::Bearer,
        support: ModelSupport::Full,
        fallback_models: &[
            "qwen3.5-plus",
            "qwen3.7-plus",
            "MiniMax-M2.5",
            "kimi-k2.5",
            "qwen3.6-plus",
            "glm-5",
        ],
    },
    ProviderTemplate {
        id: "minimax-coding-plan",
        name: "MiniMax Token Plan (minimax.io)",
        group: TemplateGroup::Plan,
        base_url: "https://api.minimax.io/anthropic",
        auth: AuthMode::Bearer,
        support: ModelSupport::Full,
        fallback_models: &[
            "MiniMax-M2.5-highspeed",
            "MiniMax-M2.7-highspeed",
            "MiniMax-M2",
            "MiniMax-M3.1-Flash",
            "MiniMax-M3",
            "MiniMax-M2.5",
            "MiniMax-M2.1",
            "MiniMax-M3.1-Flash-Preview",
            "MiniMax-M2.7",
            "MiniMax-M4",
        ],
    },
    ProviderTemplate {
        id: "minimax-cn-coding-plan",
        name: "MiniMax Token Plan (minimax.cn)",
        group: TemplateGroup::Plan,
        base_url: "https://api.minimax.cn/anthropic",
        auth: AuthMode::Bearer,
        support: ModelSupport::Full,
        fallback_models: &[
            "MiniMax-M2.5-highspeed",
            "MiniMax-M2.7-highspeed",
            "MiniMax-M2",
            "MiniMax-M3.1-Flash",
            "MiniMax-M3",
            "MiniMax-M2.5",
            "MiniMax-M2.1",
            "MiniMax-M3.1-Flash-Preview",
            "MiniMax-M2.7",
            "MiniMax-M4",
        ],
    },
    ProviderTemplate {
        id: "kimi-code-plan-global",
        name: "Kimi For Coding (kimi.ai)",
        group: TemplateGroup::Plan,
        base_url: "https://api.kimi.ai/coding",
        auth: AuthMode::Bearer,
        support: ModelSupport::Full,
        fallback_models: &[
            "k3.1-pro",
            "k3.1-pro-highspeed",
            "k3-256k",
            "kimi-for-coding-highspeed",
            "k3",
            "kimi-for-coding",
        ],
    },
    ProviderTemplate {
        id: "kimi-code-plan-cn",
        name: "Kimi For Coding (kimi.com)",
        group: TemplateGroup::Plan,
        base_url: "https://api.kimi.com/coding",
        auth: AuthMode::Bearer,
        support: ModelSupport::Full,
        fallback_models: &[
            "k3.1-pro",
            "k3.1-pro-highspeed",
            "k3-256k",
            "kimi-for-coding-highspeed",
            "k3",
            "kimi-for-coding",
        ],
    },
    ProviderTemplate {
        id: "zai-coding-plan",
        name: "Z.AI Coding Plan",
        group: TemplateGroup::Plan,
        base_url: "https://api.z.ai/api/anthropic",
        auth: AuthMode::Bearer,
        support: ModelSupport::Partial,
        fallback_models: &["glm-5.3", "glm-5.3-flash", "glm-5.3-highspeed", "glm-5.4"],
    },
    ProviderTemplate {
        id: "zhipuai-coding-plan",
        name: "Zhipu AI Coding Plan",
        group: TemplateGroup::Plan,
        base_url: "https://open.bigmodel.cn/api/anthropic",
        auth: AuthMode::Bearer,
        support: ModelSupport::Full,
        fallback_models: &["glm-5.3", "glm-5.3-flash", "glm-5.4"],
    },
    ProviderTemplate {
        id: "xiaomi-token-plan-ams",
        name: "Xiaomi Token Plan (Europe)",
        group: TemplateGroup::Plan,
        base_url: "https://token-plan-ams.xiaomimimo.com/anthropic",
        auth: AuthMode::ApiKey,
        support: ModelSupport::Full,
        fallback_models: &[
            "mimo-v2.6-pro-ultraspeed",
            "mimo-v2.6-flash",
            "mimo-v2.6-pro",
        ],
    },
    ProviderTemplate {
        id: "xiaomi-token-plan-cn",
        name: "Xiaomi Token Plan (China)",
        group: TemplateGroup::Plan,
        base_url: "https://token-plan-cn.xiaomimimo.com/anthropic",
        auth: AuthMode::ApiKey,
        support: ModelSupport::Full,
        fallback_models: &[
            "mimo-v2.6-pro-ultraspeed",
            "mimo-v2.6-flash",
            "mimo-v2.6-pro",
        ],
    },
    ProviderTemplate {
        id: "xiaomi-token-plan-sgp",
        name: "Xiaomi Token Plan (Singapore)",
        group: TemplateGroup::Plan,
        base_url: "https://token-plan-sgp.xiaomimimo.com/anthropic",
        auth: AuthMode::ApiKey,
        support: ModelSupport::Full,
        fallback_models: &[
            "mimo-v2.6-pro-ultraspeed",
            "mimo-v2.6-flash",
            "mimo-v2.6-pro",
        ],
    },
    ProviderTemplate {
        id: "stepfun-ai-step-plan",
        name: "StepFun Step Plan (Global)",
        group: TemplateGroup::Plan,
        base_url: "https://api.stepfun.ai/step_plan",
        auth: AuthMode::ApiKey,
        support: ModelSupport::Full,
        fallback_models: &[
            "step-3.5-flash-2603",
            "step-5",
            "step-5-preview",
            "step-3.5-flash",
            "step-3.7-flash",
        ],
    },
    ProviderTemplate {
        id: "stepfun-step-plan",
        name: "StepFun Step Plan (China)",
        group: TemplateGroup::Plan,
        base_url: "https://api.stepfun.com/step_plan",
        auth: AuthMode::ApiKey,
        support: ModelSupport::Partial,
        fallback_models: &[
            "step-3.5-flash-2603",
            "step-5",
            "step-5-preview",
            "step-router-v1",
            "step-3.5-flash",
            "step-3.7-flash",
        ],
    },
    ProviderTemplate {
        id: "openrouter",
        name: "OpenRouter",
        group: TemplateGroup::Gateway,
        base_url: "https://openrouter.ai/api",
        auth: AuthMode::ApiKey,
        support: ModelSupport::Partial,
        fallback_models: &[
            "baidu/ernie-light-dt-1.0-intl",
            "baidu/ernie-5.5-flash-preview",
            "recursive/flint-v1.1:free",
            "xiaomi/mimo-v2.6-flash-mopd",
            "xiaomi/mimo-v2.6-pro-ultraspeed",
            "xiaomi/mimo-v2.6-flash",
            "xiaomi/mimo-v2.6-pro",
            "scaledown/extract",
            "scaledown/toolcall:free",
            "scaledown/summarize",
            "~moonshotai/kimi-latest",
            "~moonshotai/kimi-pro-latest",
            "bytedance-seed/seed-2.0-mini",
            "bytedance-seed/seed-2-1-turbo",
            "bytedance-seed/seed-2.0-lite",
            "amazon/nova-micro-v1",
            "amazon/ergo-1.0:tee",
            "amazon/nova-2-lite-v1",
            "amazon/ergo-1.0",
            "amazon/nova-pro-v1",
            "amazon/nova-lite-v1",
            "minimax/minimax-m3.1-flash",
            "minimax/minimax-m4",
            "minimax/minimax-m3",
            "minimax/minimax-m2.5",
            "minimax/minimax-m2.7",
            "mistralai/mistral-small-24b-instruct-2501",
            "mistralai/mistral-small-3.1-24b-instruct",
            "mistralai/mistral-nemo",
            "mistralai/ministral-14b-2512",
            "mistralai/voxtral-small-24b-2507",
            "mistralai/ministral-3b-2512",
            "mistralai/codestral-2508",
            "mistralai/mistral-small-2603",
            "mistralai/pixtral-large-2502",
            "mistralai/mistral-large-4-0",
            "mistralai/mistral-medium-3-5",
            "mistralai/ministral-8b-2512",
            "mistralai/mistral-large-2512",
            "mistralai/mistral-small-3.2-24b-instruct",
            "~google/gemini-carbon-latest",
            "~google/gemini-pro-latest",
            "~google/gemini-hydrogen-latest",
            "~google/gemini-neon-latest",
            "~google/gemini-flash-latest",
            "anthropic/claude-opus-4.7",
            "anthropic/claude-sonnet-5.5",
            "anthropic/claude-haiku-4.5",
            "anthropic/claude-fable-5.1",
            "anthropic/claude-fable-5",
            "anthropic/claude-sonnet-4.5",
            "anthropic/claude-sonnet-4.6",
            "anthropic/claude-sonnet-5",
            "anthropic/claude-opus-4.8",
            "anthropic/claude-opus-4.6",
            "anthropic/claude-opus-4.1",
            "anthropic/claude-opus-5.5",
            "anthropic/claude-opus-5",
            "anthropic/claude-fable-5.2",
            "anthropic/claude-opus-4.5",
            "anthropic/claude-haiku-5.5",
            "sao10k/l3-lunaris-8b",
            "~deepseek/deepseek-flash-latest:tee",
            "~deepseek/deepseek-flash-latest",
            "~deepseek/deepseek-pro-latest",
            "~deepseek/deepseek-v4-flash-latest",
            "tencent/hy-mt2-30b-a3b",
            "tencent/hy4-flash",
            "tencent/hy-mt2-1.8b",
            "tencent/hy4",
            "tencent/hy-mt2-7b",
            "reflection/beam-1.0-501b-a23b",
            "openrouter/free",
            "nousresearch/hermes-4-405b",
            "perceptron/perceptron-mk1",
            "perceptron/perceptron-mk1.5",
            "microsoft/phi-4",
            "perplexity/sonar-reasoning-pro",
            "perplexity/sonar-pro-search",
            "perplexity/sonar",
            "perplexity/sonar-pro",
            "perplexity/sonar-deep-research",
            "~openai/gpt-sol-latest",
            "~openai/gpt-terra-latest",
            "~openai/gpt-mini-latest",
            "~openai/gpt-luna-latest",
            "~openai/gpt-astra-latest",
            "thinkingmachines/inkling-2-mini:tee",
            "thinkingmachines/inkling-2-mini",
            "thinkingmachines/inkling-small",
            "thinkingmachines/inkling-2-small",
            "thinkingmachines/inkling",
            "relace/relace-search",
            "relace/relace-apply-3",
            "cohere/command-r-08-2024",
            "cohere/command-r7b-12-2024",
            "cohere/command-r-plus-08-2024",
            "cohere/command-a",
            "cohere/command-a-plus",
            "sakana/sakana-namazu",
            "sakana/fugu-max",
            "sakana/fugu-ultra",
            "sakana/fugu-ultra-v2",
            "upstage/solar-mini-4-5",
            "upstage/solar-pro-4-contributor",
            "upstage/solar-pro4",
            "radixark/daisyrose-27b",
            "ricursiveai/ripple-65b-preview",
            "meta-llama/llama-3.1-8b-instruct",
            "meta-llama/llama-3.2-3b-instruct",
            "meta-llama/llama-guard-4-12b",
            "meta-llama/llama-4-maverick",
            "meta-llama/llama-3.1-70b-instruct",
            "meta-llama/llama-3.3-70b-instruct",
            "meta-llama/llama-4-scout",
            "ibm-granite/granite-4.2-8b",
            "~x-ai/grok-latest",
            "rekaai/reka-flash-3",
            "rekaai/reka-edge",
            "~z-ai/glm-flash-latest",
            "~z-ai/glm-flash-latest:tee",
            "~z-ai/glm-latest",
            "particle-ai/particle-1",
            "z-ai/glm-4.7-flash",
            "z-ai/glm-4.5-air",
            "z-ai/glm-4.6v",
            "z-ai/glm-5.1",
            "z-ai/glm-4.5",
            "z-ai/glm-5-turbo",
            "z-ai/glm-5.3",
            "z-ai/glm-5.3-flash",
            "z-ai/glm-5.3-flash:tee",
            "z-ai/glm-4.6",
            "z-ai/glm-4.5v",
            "z-ai/glm-4.7",
            "z-ai/glm-5.3-prime",
            "z-ai/glm-5v-turbo",
            "z-ai/glm-5.1:tee",
            "z-ai/glm-5.4",
            "z-ai/glm-5.3-flashx",
            "z-ai/glm-5.3-flashx-legal",
            "z-ai/glm-5",
            "z-ai/glm-5.2",
            "liquid/lfm-2.5-24b-a2b",
            "liquid/lfm-3-1.7b",
            "liquid/lfm-3-1.7b:free",
            "~anthropic/claude-haiku-latest",
            "~anthropic/claude-opus-latest",
            "~anthropic/claude-sonnet-latest",
            "~anthropic/claude-fable-latest",
            "meta/muse-spark-1.1",
            "meta/muse-glimmer-30b",
            "meta/muse-spark-1.2",
            "meta/muse-spark-1.3-contributor",
            "meta/muse-spark-open",
            "meta/muse-spark-1.3",
            "meta/muse-ember",
            "meta/muse-ember-1.1:free",
            "meta/muse-spark-1.2-contributor",
            "meta/muse-wonder",
            "google/gemma-4-31b-it",
            "google/gemma-4-31b-it:free",
            "google/gemini-4-hydrogen",
            "google/gemma-3-27b-it",
            "google/gemma-4-26b-a4b-it",
            "google/gemini-4-carbon",
            "google/gemini-4-neon",
            "google/gemini-3.7-flash",
            "google/gemini-3.8-flash",
            "google/gemma-4-31b-it:tee",
            "google/gemma-2-27b-it",
            "google/gemini-3.5-flash-lite",
            "google/gemini-3.1-flash-lite-preview",
            "google/gemma-3-4b-it",
            "google/gemma-4-26b-a4b-it:free",
            "google/gemma-3-12b-it",
            "google/gemini-3.1-pro-preview-customtools",
            "google/gemini-3.6-flash",
            "google/gemini-2.5-pro-preview",
            "google/gemma-4-26b-a4b-it:tee",
            "google/gemini-2.5-flash-lite",
            "google/gemini-4-argon",
            "google/gemini-3.5-flash",
            "google/gemini-3-flash-preview",
            "google/gemini-3.1-flash-lite",
            "google/gemini-3.1-pro-preview",
            "kt/midm-k-3.0-pro",
            "gryphe/mythomax-l2-13b",
            "elorian/glimpse",
            "inclusionai/ling-3.0-flash-vl",
            "inclusionai/ling-3.1-flash",
            "inclusionai/ling-3.0-flash",
            "inclusionai/lingsante-3.1-air-vl",
            "inclusionai/ling-3.2-air",
            "inclusionai/ling-3.2-flash",
            "fireworks/ember-1",
            "nvidia/nemotron-3-ultra-550b-a55b",
            "nvidia/nemotron-3-nano-omni-30b-a3b-reasoning:free",
            "nvidia/nemotron-3-super-120b-a12b",
            "nvidia/nemotron-3.5-lightning:free",
            "nvidia/nemotron-3-ultra-550b-a55b:free",
            "nvidia/nemotron-3.5-super-vl:free",
            "nvidia/nemotron-3.5-super-vl",
            "nvidia/nemotron-3.5-lightning",
            "nvidia/nemotron-3-nano-30b-a3b",
            "qwen/qwen-2.5-coder-32b-instruct",
            "qwen/qwen3-vl-8b-instruct",
            "qwen/qwen3.8-max-0902",
            "qwen/qwen3.8-flash",
            "qwen/qwen3.7-max",
            "qwen/qwen3.5-plus-20260420",
            "qwen/qwen3.5-27b:tee",
            "qwen/qwen3.5-35b-a3b",
            "qwen/qwen-plus",
            "qwen/qwen3-30b-a3b",
            "qwen/qwen3.6-27b:tee",
            "qwen/qwen3-235b-a22b-2507",
            "qwen/qwen3.5-122b-a10b",
            "qwen/qwen4-35b-a3b",
            "qwen/qwen3-coder",
            "qwen/qwen3-vl-235b-a22b-instruct",
            "qwen/qwen3.8-27b",
            "qwen/qwen2.5-vl-72b-instruct",
            "qwen/qwen3.6-flash",
            "qwen/qwen-2.5-72b-instruct",
            "qwen/qwen3.6-27b",
            "qwen/qwen3-next-80b-a3b-instruct",
            "qwen/qwen3.5-27b",
            "qwen/qwen3.7-plus",
            "qwen/qwen3-coder-flash",
            "qwen/qwen4-35b-a3b:tee",
            "qwen/qwen3-32b",
            "qwen/qwen3.5-397b-a17b",
            "qwen/qwen3.6-35b-a3b",
            "qwen/qwen3.5-9b",
            "qwen/qwen3.6-plus",
            "qwen/qwen3.8-max-prime",
            "qwen/qwen3-coder-30b-a3b-instruct",
            "qwen/qwen3.5-plus-02-15",
            "qwen/qwen4-max",
            "qwen/qwen3-coder-next",
            "qwen/qwen3.8-27b:tee",
            "qwen/qwen3.7-flash",
            "qwen/qwen3-14b",
            "qwen/qwen3.5-flash-02-23",
            "qwen/qwen3.8-2.4t-a95b",
            "qwen/qwen3-vl-30b-a3b-instruct",
            "qwen/qwen3.8-omni-flash",
            "qwen/qwen3-30b-a3b-instruct-2507",
            "motif-technologies/motif-3",
            "cognitivecomputations/dolphin-mistral-24b-venice-edition",
            "openai/gpt-6.1-terra",
            "openai/gpt-5.4",
            "openai/gpt-5.1-codex-max",
            "openai/gpt-4o-2024-08-06",
            "openai/gpt-oss-20b",
            "openai/gpt-5.1-codex",
            "openai/gpt-4o-2024-11-20",
            "openai/gpt-5.2-codex",
            "openai/gpt-oss-safeguard-20b",
            "openai/gpt-5.6-sol-pro",
            "openai/gpt-6.2-sol",
            "openai/gpt-chat-latest",
            "openai/gpt-6.2-astra",
            "openai/gpt-5.1",
            "openai/gpt-5.2",
            "openai/gpt-5.3-codex",
            "openai/gpt-4o",
            "openai/gpt-5.4-nano",
            "openai/gpt-5.4-mini",
            "openai/gpt-5.6-terra-pro",
            "openai/gpt-6.2-sol-pro",
            "openai/gpt-5.4-pro",
            "openai/gpt-4.1-nano",
            "openai/gpt-6.1-terra-pro",
            "openai/gpt-6-luna-pro",
            "openai/gpt-5.2-pro",
            "openai/gpt-6-luna",
            "openai/gpt-5.6-luna-pro",
            "openai/gpt-5.1-codex-mini",
            "openai/gpt-6-sol-pro",
            "openai/gpt-4o-2024-05-13",
            "openai/gpt-6-sol",
            "openai/gpt-4.1",
            "openai/gpt-4o-mini-2024-07-18",
            "openai/gpt-5.6-luna",
            "openai/gpt-5.5",
            "openai/gpt-5.6-terra",
            "openai/gpt-5.6-sol",
            "openai/gpt-6.2-astra-pro",
            "openai/gpt-5.5-pro",
            "openai/gpt-4.1-mini",
            "openai/gpt-4o-mini",
            "openai/gpt-6.1-sol",
            "openai/gpt-5-mini",
            "openai/gpt-6.1-sol-pro",
            "openai/gpt-6-astra-pro",
            "openai/gpt-oss-120b",
            "openai/gpt-5-nano",
            "openai/gpt-6-astra",
            "openai/gpt-5",
            "writer/palmyra-x5",
            "tngtech/deepseek-r1t2-chimera",
            "prism-ml/ternary-bonsai-2-9b",
            "prism-ml/ternary-bonsai-2-27b",
            "inference-net/schematron-v2-turbo",
            "inference-net/schematron-v2-small",
            "moonshotai/kimi-k3.1-pro",
            "moonshotai/kimi-k2.7-code",
            "moonshotai/kimi-k3",
            "moonshotai/kimi-k2.5",
            "moonshotai/kimi-k2.6",
            "bytedance/ui-tars-1.5-7b",
            "x-ai/grok-4.7",
            "x-ai/grok-4.5",
            "x-ai/grok-4.3",
            "x-ai/grok-4.20-multi-agent",
            "x-ai/grok-4.6",
            "x-ai/grok-4.20",
            "deepseek/deepseek-v4-pro-0813",
            "deepseek/deepseek-v4-flash",
            "deepseek/deepseek-r1-0528",
            "deepseek/deepseek-v4-flash-0731",
            "deepseek/deepseek-chat-v3-0324",
            "deepseek/deepseek-chat",
            "deepseek/deepseek-v3.2",
            "deepseek/deepseek-v4.1-flash-1017",
            "deepseek/deepseek-v4-flash-vision-exp",
            "deepseek/deepseek-chat-v3.1",
            "deepseek/deepseek-v4.1-flash-1017:tee",
            "deepseek/deepseek-v4-pro",
            "deepseek/deepseek-v3.2-exp",
            "deepseek/deepseek-v3.1-terminus",
            "deepseek/deepseek-v4.1-flash",
            "thedrummer/skyfall-36b-v2",
            "thedrummer/unslopnemo-12b",
            "thedrummer/cydonia-24b-v4.1",
            "morph/morph-v3-fast",
            "morph/morph-v3-large",
            "stepfun/step-5",
            "stepfun/step-3.7-flash",
            "aion-labs/aion-rp-llama-3.1-8b",
            "aion-labs/aion-3.0",
            "aion-labs/aion-3.5-mini",
            "aion-labs/aion-3.0-mini",
            "aion-labs/aion-3.5",
            "aion-labs/aion-2.0",
        ],
    },
    ProviderTemplate {
        id: "vercel",
        name: "Vercel AI Gateway",
        group: TemplateGroup::Gateway,
        base_url: "https://ai-gateway.vercel.sh",
        auth: AuthMode::Bearer,
        support: ModelSupport::Partial,
        fallback_models: &[
            "recursive/flint-v1.1",
            "xiaomi/mimo-v2.6-pro-ultraspeed",
            "xiaomi/mimo-v2.6-flash",
            "xiaomi/mimo-v2.6-pro",
            "scaledown/scaledown-summarize-1",
            "scaledown/toolcall",
            "scaledown/scaledown-extract-1",
            "subquadratic/subq-savant-1.4",
            "amazon/nova-pro",
            "amazon/nova-lite",
            "amazon/nova-2-lite",
            "amazon/ergo-1.0",
            "amazon/nova-micro",
            "minimax/minimax-m3.1-flash",
            "minimax/minimax-m4",
            "minimax/minimax-m3",
            "minimax/minimax-m2.5",
            "minimax/minimax-m2.1",
            "minimax/minimax-m2.7",
            "meituan/longcat-2.5",
            "anthropic/claude-opus-4.7",
            "anthropic/claude-sonnet-5.5",
            "anthropic/claude-fable-5.2-fast",
            "anthropic/claude-opus-4.8-fast",
            "anthropic/claude-haiku-4.5",
            "anthropic/claude-opus-5.5-fast",
            "anthropic/claude-fable-5.1",
            "anthropic/claude-fable-5",
            "anthropic/claude-sonnet-4.5",
            "anthropic/claude-sonnet-4.6",
            "anthropic/claude-sonnet-5",
            "anthropic/claude-opus-4.8",
            "anthropic/claude-opus-5-fast",
            "anthropic/claude-opus-4.6",
            "anthropic/claude-opus-5.5",
            "anthropic/claude-opus-5",
            "anthropic/claude-fable-5.2",
            "anthropic/claude-opus-4.5",
            "anthropic/claude-haiku-5.5",
            "tencent/hy4-flash",
            "tencent/hy-mt2-lite",
            "tencent/hy4",
            "tencent/hy-mt2-plus",
            "tencent/hy4-preview",
            "tencent/hy3",
            "tencent/hy-mt2-pro",
            "reflection/beam-contributor",
            "reflection/beam",
            "perplexity/sonar",
            "thinkingmachines/inkling-2-mini",
            "thinkingmachines/inkling-small",
            "thinkingmachines/inkling-2-small",
            "thinkingmachines/inkling",
            "zai/glm-4.7-flash",
            "zai/glm-4.5-air",
            "zai/glm-5.1",
            "zai/glm-4.5",
            "zai/glm-5-turbo",
            "zai/glm-5.3",
            "zai/glm-5.3-flash",
            "zai/glm-5.2-fast",
            "zai/glm-4.6",
            "zai/glm-4.7-flashx",
            "zai/glm-4.5v",
            "zai/glm-4.7",
            "zai/glm-5v-turbo",
            "zai/glm-5.4",
            "zai/glm-5.3-flashx",
            "zai/glm-5.3-fast",
            "zai/glm-5.3-flashx-legal",
            "zai/glm-5",
            "zai/glm-5.2",
            "cohere/command-a",
            "particle/particle-1",
            "sakana/fugu-max",
            "sakana/fugu-ultra",
            "sakana/namazu",
            "sakana/fugu-ultra-v2",
            "alibaba/qwen3.8-max-0902",
            "alibaba/qwen3.8-flash",
            "alibaba/qwen3.7-max",
            "alibaba/qwen4-35b-a3b",
            "alibaba/qwen3.8-27b",
            "alibaba/qwen3.5-plus",
            "alibaba/qwen3.6-27b",
            "alibaba/qwen3-next-80b-a3b-instruct",
            "alibaba/qwen3-vl-instruct",
            "alibaba/qwen3.7-plus",
            "alibaba/qwen3.6-35b-a3b",
            "alibaba/qwen3.8-max",
            "alibaba/qwen3.6-plus",
            "alibaba/qwen3.8-max-prime",
            "alibaba/qwen3-coder-30b-a3b",
            "alibaba/qwen-3-14b",
            "alibaba/qwen3.5-flash",
            "alibaba/qwen4-max",
            "alibaba/qwen3-coder-next",
            "alibaba/qwen3.7-flash",
            "alibaba/qwen-3-32b",
            "alibaba/qwen3.8-2.4t-a95b",
            "alibaba/qwen-3-30b",
            "alibaba/qwen3.8-omni-flash",
            "humansand/ampersand-v0.1",
            "liquid/lfm2.5-24b-a2b",
            "quiverai/arrow-2",
            "quiverai/arrow-2-telos",
            "inception/mercury-3",
            "mixedbread/toast-1",
            "meta/llama-3.1-70b",
            "meta/muse-spark-1.1",
            "meta/muse-glimmer-30b",
            "meta/llama-3.3-70b",
            "meta/muse-spark-1.2",
            "meta/muse-spark-1.3-contributor",
            "meta/llama-guard-4-12b",
            "meta/llama-4-maverick",
            "meta/muse-wonder-1.0",
            "meta/llama-3.1-8b",
            "meta/llama-4-scout",
            "meta/muse-spark-open",
            "meta/muse-spark-1.3",
            "meta/muse-ember-1.1",
            "meta/muse-ember",
            "meta/muse-spark-1.2-contributor",
            "google/gemma-4-31b-it",
            "google/gemini-4-hydrogen",
            "google/gemini-4-neon-fast",
            "google/gemma-4-26b-a4b-it",
            "google/gemini-4-carbon",
            "google/gemini-4-neon",
            "google/gemini-3.7-flash",
            "google/gemini-3.8-flash",
            "google/gemini-3-flash",
            "google/gemini-3.5-flash-lite",
            "google/gemini-2.5-flash",
            "google/gemini-3.6-flash",
            "google/gemini-2.5-flash-lite",
            "google/gemini-4-argon",
            "google/gemini-3.5-flash",
            "google/gemini-3.1-flash-lite",
            "google/gemini-3.1-pro-preview",
            "google/gemini-2.5-pro",
            "stealth/glyph-cluster",
            "elorian/glimpse",
            "inclusionai/ling-3.0-flash-vl",
            "inclusionai/ling-3.1-flash",
            "inclusionai/ling-3.0-flash-fin",
            "inclusionai/ling-3.1-flash-1019",
            "inclusionai/ling-3.0-flash",
            "inclusionai/ling-3.0-flash-sante",
            "fireworks/ember-1",
            "nvidia/nemotron-3-ultra-550b-a55b",
            "nvidia/nemotron-3-super-120b-a12b",
            "nvidia/nemotron-nano-9b-v2",
            "nvidia/nemotron-3.5-lightning-free",
            "nvidia/nemotron-3.5-super-vl",
            "nvidia/nemotron-nano-12b-v2-vl",
            "nvidia/nemotron-3.5-lightning",
            "interfaze/interfaze-beta",
            "openai/gpt-6.1-terra",
            "openai/gpt-6.2-astra-fast",
            "openai/gpt-5.4",
            "openai/gpt-5.1-codex-max",
            "openai/o3-mini",
            "openai/gpt-5-codex",
            "openai/gpt-5.5-fast",
            "openai/gpt-oss-20b",
            "openai/gpt-5.1-codex",
            "openai/gpt-6-sol-fast",
            "openai/gpt-5.2-codex",
            "openai/gpt-oss-safeguard-20b",
            "openai/gpt-6.2-sol",
            "openai/gpt-5.6-luna-fast",
            "openai/gpt-5.6-sol-fast",
            "openai/o4-mini",
            "openai/gpt-6.1-sol-fast",
            "openai/gpt-5.3-codex-fast",
            "openai/gpt-6.2-astra",
            "openai/gpt-6.1-terra-fast",
            "openai/gpt-5.4-fast",
            "openai/gpt-5.2",
            "openai/gpt-5.2-fast",
            "openai/o1",
            "openai/gpt-5.3-codex",
            "openai/gpt-4o",
            "openai/gpt-5.4-nano",
            "openai/gpt-5.4-mini",
            "openai/gpt-4.1-fast",
            "openai/gpt-5.4-pro",
            "openai/gpt-4.1-nano",
            "openai/gpt-5.2-pro",
            "openai/gpt-6-luna",
            "openai/gpt-4.1-mini-fast",
            "openai/gpt-5.1-codex-mini",
            "openai/gpt-6-sol",
            "openai/gpt-6.2-sol-fast",
            "openai/gpt-4.1",
            "openai/gpt-5.1-thinking-fast",
            "openai/gpt-4o-mini-fast",
            "openai/gpt-5.6-luna",
            "openai/gpt-oss-safeguard-120b",
            "openai/gpt-5.5",
            "openai/gpt-6-luna-fast",
            "openai/gpt-5.6-terra",
            "openai/gpt-5.6-sol",
            "openai/gpt-5.1-thinking",
            "openai/gpt-5.5-pro",
            "openai/gpt-4.1-mini",
            "openai/gpt-5.6-terra-fast",
            "openai/gpt-6-astra-fast",
            "openai/gpt-4o-mini",
            "openai/gpt-6.1-sol",
            "openai/gpt-5-mini",
            "openai/gpt-5.4-mini-fast",
            "openai/gpt-4o-fast",
            "openai/gpt-oss-120b",
            "openai/gpt-5-nano",
            "openai/gpt-6-astra",
            "openai/gpt-5",
            "inference-net/schematron-v2-turbo",
            "inference-net/schematron-v2-small",
            "moonshotai/kimi-k2.7-code-highspeed",
            "moonshotai/kimi-k3.1-pro-highspeed",
            "moonshotai/kimi-k3.1-pro",
            "moonshotai/kimi-k2.7-code",
            "moonshotai/kimi-k3",
            "moonshotai/kimi-k2.5",
            "moonshotai/kimi-k2",
            "moonshotai/kimi-k3-fast",
            "moonshotai/kimi-k2.6",
            "bytedance/seed-2.1-turbo",
            "deepseek/deepseek-v3.2-thinking",
            "deepseek/deepseek-v4-pro-0813",
            "deepseek/deepseek-v4-flash",
            "deepseek/deepseek-v4-flash-0731",
            "deepseek/deepseek-v4.1-flash-1017-fast",
            "deepseek/deepseek-r1",
            "deepseek/deepseek-v3.1",
            "deepseek/deepseek-v3.2",
            "deepseek/deepseek-v4.1-flash-1017",
            "deepseek/deepseek-v4.1-flash-fast",
            "deepseek/deepseek-v4-flash-vision-exp",
            "deepseek/deepseek-v4.1-flash-1017-ultrafast",
            "deepseek/deepseek-v4-pro",
            "deepseek/deepseek-v4.1-flash",
            "mistral/ministral-14b",
            "mistral/mistral-nemo",
            "mistral/ministral-8b",
            "mistral/mistral-medium-3.5",
            "mistral/mistral-small",
            "mistral/codestral",
            "mistral/ministral-3b",
            "mistral/mistral-large-4",
            "mistral/mistral-large-3",
            "morph/morph-v3-fast",
            "morph/morph-v3-large",
            "spacexai/grok-4.7",
            "spacexai/grok-4.20-non-reasoning",
            "spacexai/grok-4.20-reasoning-beta",
            "spacexai/grok-4.5",
            "spacexai/grok-4.3",
            "spacexai/grok-4.20-multi-agent",
            "spacexai/grok-4.20-reasoning",
            "spacexai/grok-4.20-multi-agent-beta",
            "spacexai/grok-4.20-non-reasoning-beta",
            "spacexai/grok-4.6",
            "paperinstruments/ultramarine-1-flash",
            "stepfun/step-5",
            "stepfun/step-5-preview",
            "stepfun/step-3.7-flash",
            "callstack/apex",
        ],
    },
    ProviderTemplate {
        id: "fireworks-ai",
        name: "Fireworks AI",
        group: TemplateGroup::Gateway,
        base_url: "https://api.fireworks.ai/inference",
        auth: AuthMode::ApiKey,
        support: ModelSupport::Full,
        fallback_models: &[
            "accounts/fireworks/models/kimi-k3p1-pro",
            "accounts/fireworks/models/glm-5p3",
            "accounts/fireworks/models/hy4-flash",
            "accounts/fireworks/models/qwen3p8-2p4t-a95b",
            "accounts/fireworks/models/ember-1",
            "accounts/fireworks/models/nemotron-lightning-3p5-30b-a3b",
            "accounts/fireworks/models/inkling-2-mini",
            "accounts/fireworks/models/minimax-m3p1-flash",
            "accounts/fireworks/models/glm-5p3-flash",
            "accounts/fireworks/models/deepseek-v4p1-flash-1017",
            "accounts/fireworks/models/inkling-2-small",
            "accounts/fireworks/models/kimi-k3",
            "accounts/fireworks/models/minimax-m3",
            "accounts/fireworks/models/deepseek-v4p1-flash",
            "accounts/fireworks/models/ultramarine-1-flash-us",
            "accounts/fireworks/models/muse-spark-open",
            "accounts/fireworks/models/qwen3p8-max",
            "accounts/fireworks/models/qwen4-max",
            "accounts/fireworks/models/nemotron-3-ultra-nvfp4",
            "accounts/fireworks/routers/glm-5p3-fast",
            "accounts/fireworks/routers/minimax-latest",
            "accounts/fireworks/routers/deepseek-v4p1-flash-1017-spot",
            "accounts/fireworks/routers/glm-5p3-us",
            "accounts/fireworks/routers/kimi-fast-latest",
            "accounts/fireworks/routers/deepseek-v4p1-flash-1017-flex",
            "accounts/fireworks/routers/kimi-k3-us-spot",
            "accounts/fireworks/routers/ember-1-spot",
            "accounts/fireworks/routers/glm-5p3-flash-spot",
            "accounts/fireworks/routers/nemotron-lightning-3p5-30b-a3b-spot",
            "accounts/fireworks/routers/glm-flash-latest",
            "accounts/fireworks/routers/qwen-max-latest",
            "accounts/fireworks/routers/glm-5p3-flash-us",
            "accounts/fireworks/routers/deepseek-v4p1-flash-spot",
            "accounts/fireworks/routers/kimi-k3-spot",
            "accounts/fireworks/routers/glm-5p3-flash-flex",
            "accounts/fireworks/routers/kimi-latest",
            "accounts/fireworks/routers/deepseek-v4p1-flash-1017-us",
            "accounts/fireworks/routers/kimi-k3-us",
            "accounts/fireworks/routers/glm-fast-latest",
            "accounts/fireworks/routers/muse-spark-open-spot",
            "accounts/fireworks/routers/kimi-k3p1-pro-us",
            "accounts/fireworks/routers/kimi-k3p1-pro-spot",
            "accounts/fireworks/routers/inkling-2-mini-spot",
            "accounts/fireworks/routers/glm-5p3-flash-flex-spot",
            "accounts/fireworks/routers/glm-5p3-spot",
            "accounts/fireworks/routers/kimi-k3p1-pro-ultrafast",
            "accounts/fireworks/routers/glm-5p3-us-spot",
            "accounts/fireworks/routers/deepseek-flash-latest",
            "accounts/fireworks/routers/nemotron-3-ultra-nvfp4-spot",
            "accounts/fireworks/routers/qwen4-max-spot",
            "accounts/fireworks/routers/deepseek-v4p1-flash-1017-us-spot",
            "accounts/fireworks/routers/kimi-k3-fast",
            "accounts/fireworks/routers/glm-5p3-flex-spot",
            "accounts/fireworks/routers/deepseek-v4p1-flash-us",
            "accounts/fireworks/routers/deepseek-v4p1-flash-1017-flex-spot",
            "accounts/fireworks/routers/deepseek-v4p1-flash-1017-ultrafast",
            "accounts/fireworks/routers/deepseek-v4p1-flash-us-spot",
            "accounts/fireworks/routers/glm-latest",
            "accounts/fireworks/routers/hy4-flash-spot",
            "accounts/fireworks/routers/glm-5p3-flex",
            "accounts/fireworks/routers/kimi-k3p1-pro-us-spot",
            "accounts/fireworks/routers/glm-5p3-flash-us-spot",
        ],
    },
    ProviderTemplate {
        id: "togetherai",
        name: "Together AI",
        group: TemplateGroup::Gateway,
        base_url: "https://api.together.xyz",
        auth: AuthMode::ApiKey,
        support: ModelSupport::Partial,
        fallback_models: &[
            "zai-org/GLM-5.3-Flash",
            "zai-org/GLM-5.3",
            "deepseek-ai/DeepSeek-V4.1-Flash-1017-spot",
            "deepseek-ai/DeepSeek-V4.1-Flash-1017",
        ],
    },
    ProviderTemplate {
        id: "baseten",
        name: "Baseten",
        group: TemplateGroup::Gateway,
        base_url: "https://inference.baseten.co",
        auth: AuthMode::ApiKey,
        support: ModelSupport::Full,
        fallback_models: &[
            "zai-org/GLM-5.3-Fast",
            "zai-org/GLM-5.2",
            "zai-org/GLM-5.2-Fast",
            "zai-org/GLM-5.3-Flash",
            "zai-org/GLM-5.4",
            "zai-org/GLM-5.3",
            "reflection/Beam-1.0",
            "meta-models/muse-spark-open",
            "deepseek-ai/DeepSeek-V4-Pro-0813",
            "deepseek-ai/DeepSeek-V4.1-Flash-Fast",
            "deepseek-ai/DeepSeek-V4-Flash-0731",
            "deepseek-ai/DeepSeek-V4.1-Flash-1017",
            "deepseek-ai/DeepSeek-V4.1-Flash-1017-Fast",
            "deepseek-ai/DeepSeek-V4.1-Flash",
            "nvidia/NVIDIA-Nemotron-3.5-Super-VL-120B-A12B",
            "nvidia/NVIDIA-Nemotron-3-Ultra-550B-A55B",
            "openai/gpt-oss-120b",
            "moonshotai/Kimi-K3.1-Pro",
            "moonshotai/Kimi-K3",
        ],
    },
    ProviderTemplate {
        id: "novita-ai",
        name: "Novita AI",
        group: TemplateGroup::Gateway,
        base_url: "https://api.novita.ai/anthropic",
        auth: AuthMode::ApiKey,
        support: ModelSupport::Partial,
        fallback_models: &[
            "zai-org/glm-5.1",
            "zai-org/glm-5.3",
            "zai-org/glm-5.3-flash",
            "zai-org/glm-4.6",
            "zai-org/glm-4.7",
            "zai-org/glm-5",
            "zai-org/glm-5.2",
            "zai-org/glm-5.3-flashX",
            "minimax/minimax-m3.1-flash",
            "minimax/minimax-m2.7-highspeed",
            "minimax/minimax-m3",
            "minimax/minimax-m2.5",
            "minimax/minimax-m2.7",
            "tencent/hy4-flash",
            "tencent/hy4",
            "tencent/hy4-preview",
            "inclusionai/ling-3.0-flash-vl",
            "inclusionai/ling-3.1-flash",
            "inclusionai/ling-3.0-flash-sante",
            "xiaomimimo/mimo-v2.6-flash",
            "xiaomimimo/mimo-v2.6-pro",
            "qwen/qwen3.8-flash",
            "qwen/qwen3-vl-plus",
            "qwen/qwen4-35b-a3b",
            "qwen/qwen3.8-27b",
            "qwen/qwen3.8-max",
            "qwen/qwen4-max",
            "openai/gpt-6.1-terra",
            "openai/gpt-6.2-sol",
            "moonshotai/kimi-k2-instruct",
            "moonshotai/kimi-k3.1-pro-highspeed",
            "moonshotai/kimi-k3.1-pro",
            "moonshotai/kimi-k2.7-code",
            "moonshotai/kimi-k3",
            "moonshotai/kimi-k2-0905",
            "moonshotai/kimi-k2.6",
            "moonshotai/kimi-k2-thinking",
            "deepseek/deepseek-v4-pro-0813",
            "deepseek/deepseek-v4-flash-0731",
            "deepseek/deepseek-v4.1-flash-1017",
            "deepseek/deepseek-v4-pro",
            "deepseek/deepseek-v4.1-flash",
            "stepfun/step-5",
            "stepfun/step-5-preview",
            "mindai/macaron-v1-venti",
            "mindai/macaron-v1-tall",
        ],
    },
    ProviderTemplate {
        id: "ollama-cloud",
        name: "Ollama Cloud",
        group: TemplateGroup::Gateway,
        base_url: "https://ollama.com",
        auth: AuthMode::ApiKey,
        support: ModelSupport::Full,
        fallback_models: &[
            "nemotron-3-super",
            "minimax-m3.1-flash",
            "glm-5.3",
            "glm-5.3-flash",
            "hy4",
            "gpt-oss:20b",
            "deepseek-v4.1-flash:1017",
            "kimi-k3.1-pro",
            "inkling-2-small",
            "kimi-k2.7-code",
            "ergo",
            "kimi-k3",
            "minimax-m3",
            "gpt-oss:120b",
            "mistral-large-4",
            "glm-5.4",
            "muse-spark-open",
            "minimax-m2.7",
            "beam",
            "nemotron-3-ultra",
            "mistral-large-3:675b",
            "deepseek-v4-pro:0813",
            "mimo-v2.6-flash",
            "deepseek-v4-pro",
            "mimo-v2.6-pro",
            "glm-5.2",
            "gemma4:31b",
            "kimi-k2.6",
            "deepseek-v4.1-flash",
            "nemotron-3-nano:30b",
        ],
    },
    ProviderTemplate {
        id: "zenmux",
        name: "ZenMux",
        group: TemplateGroup::Gateway,
        base_url: "https://zenmux.ai/api/anthropic",
        auth: AuthMode::ApiKey,
        support: ModelSupport::Partial,
        fallback_models: &[
            "minimax/minimax-m3.1-flash",
            "minimax/minimax-m2.7-highspeed",
            "minimax/minimax-m3",
            "minimax/minimax-m2.5",
            "minimax/minimax-m2.1",
            "minimax/minimax-m2.7",
            "minimax/minimax-m2",
            "minimax/minimax-m2.5-lightning",
            "anthropic/claude-opus-4.7",
            "anthropic/claude-haiku-4.5",
            "anthropic/claude-fable-5.1",
            "anthropic/claude-fable-5",
            "anthropic/claude-sonnet-4.5",
            "anthropic/claude-sonnet-4.6",
            "anthropic/claude-sonnet-5",
            "anthropic/claude-opus-4.8",
            "anthropic/claude-opus-4.6",
            "anthropic/claude-opus-5.5",
            "anthropic/claude-opus-4.5",
        ],
    },
    ProviderTemplate {
        id: "concentrate",
        name: "Concentrate",
        group: TemplateGroup::Gateway,
        base_url: "https://api.concentrate.ai",
        auth: AuthMode::ApiKey,
        support: ModelSupport::Partial,
        fallback_models: &[
            "claude-fable-5-2",
            "claude-opus-4-5",
            "claude-haiku-4-5",
            "claude-opus-5-5",
            "claude-fable-5",
            "claude-sonnet-4-5",
            "claude-sonnet-5",
            "claude-fable-5-1",
            "claude-opus-4-8",
            "claude-haiku-5-5",
            "claude-opus-5",
            "claude-opus-4-6",
            "claude-opus-4-7",
            "claude-sonnet-5-5",
            "claude-sonnet-4-6",
        ],
    },
    ProviderTemplate {
        id: "morph",
        name: "Morph",
        group: TemplateGroup::Gateway,
        base_url: "https://api.morphllm.com",
        auth: AuthMode::ApiKey,
        support: ModelSupport::Partial,
        fallback_models: &[
            "morph-kimik31",
            "morph-ergo",
            "morph-glm53flash",
            "morph-glm53-744b",
            "morph-dsv4flash",
            "morph-dsv41flash",
            "morph-qwen4-35b-a3b",
            "morph-kimik3",
            "morph-glm52-744b",
            "morph-kimik3-fast",
            "morph-dsv41flash-1017",
        ],
    },
    ProviderTemplate {
        id: "digitalocean",
        name: "DigitalOcean",
        group: TemplateGroup::Gateway,
        base_url: "https://inference.do-ai.run",
        auth: AuthMode::ApiKey,
        support: ModelSupport::Partial,
        fallback_models: &[
            "deepseek-3.2",
            "deepseek-v4-pro-0813",
            "mistral-3-14B",
            "openai-gpt-4.1",
            "openai-gpt-6-luna",
            "minimax-m3.1-flash",
            "anthropic-claude-5-sonnet",
            "openai-gpt-5.2",
            "anthropic-claude-4.6-sonnet",
            "glm-5.3",
            "anthropic-claude-5.5-haiku",
            "anthropic-claude-fable-5.1",
            "openai-gpt-5.4",
            "anthropic-claude-fable-5.2",
            "openai-gpt-4o-mini",
            "deepseek-v4-flash-0731",
            "openai-gpt-6-sol",
            "openai-gpt-5.5",
            "anthropic-claude-fable-5",
            "glm-5.3-flash",
            "openai-gpt-5.6-sol",
            "anthropic-claude-sonnet-5.5",
            "openai-gpt-5.6-luna",
            "reflection-beam",
            "llama-4-maverick",
            "openai-gpt-5.4-mini",
            "kimi-k3.1-pro",
            "openai-gpt-5.2-pro",
            "openai-gpt-6-1-sol",
            "nemotron-3-nano-omni",
            "inkling-2-small",
            "anthropic-claude-4.5-sonnet",
            "nemotron-3-ultra-550b",
            "anthropic-claude-opus-4.6",
            "openai-o3-mini",
            "anthropic-claude-opus-5",
            "deepseek-v4.1-flash-1017",
            "mimo-v2.5-pro",
            "openai-gpt-5.3-codex",
            "anthropic-claude-opus-4.7",
            "openai-gpt-5",
            "openai-gpt-5.6-terra",
            "kimi-k3",
            "qwen3.5-397b-a17b",
            "deepseek-4-flash",
            "anthropic-claude-opus-4.5",
            "anthropic-claude-haiku-4.5",
            "nemotron-3.5-super-vl",
            "minimax-m2.5",
            "qwen3.8-max",
            "openai-gpt-5-mini",
            "openai-gpt-oss-20b",
            "openai-o1",
            "openai-gpt-5.4-pro",
            "openai-gpt-oss-120b",
            "openai-gpt-5.4-nano",
            "openai-gpt-4o",
            "anthropic-claude-opus-5.5",
            "nemotron-nano-12b-v2-vl",
            "openai-gpt-5-nano",
            "anthropic-claude-opus-4.8",
            "gemma-4-31B-it",
            "deepseek-v4-pro",
            "openai-gpt-6-astra",
            "glm-5.2",
            "kimi-k2.6",
            "openai-o3",
            "deepseek-v4.1-flash",
        ],
    },
    ProviderTemplate {
        id: "thinkingmachines",
        name: "Thinking Machines",
        group: TemplateGroup::Gateway,
        base_url: "https://tinker.thinkingmachines.dev/services/tinker-prod/anthropic/api",
        auth: AuthMode::ApiKey,
        support: ModelSupport::Full,
        fallback_models: &[
            "zai-org/GLM-5.3:peft:262144",
            "zai-org/GLM-5.3-Flash:peft:262144",
            "Qwen/Qwen4-35B-A3B",
            "Qwen/Qwen3.6-35B-A3B:peft:262144",
            "Qwen/Qwen3.8-27B:peft:262144",
            "Qwen/Qwen3.6-35B-A3B",
            "Qwen/Qwen3.5-9B-Base",
            "Qwen/Qwen3-8B",
            "Qwen/Qwen3.5-35B-A3B-Base",
            "Qwen/Qwen3.5-397B-A17B",
            "Qwen/Qwen3.5-9B",
            "Qwen/Qwen3.8-27B",
            "Qwen/Qwen3.5-4B",
            "Qwen/Qwen3.5-4B:peft:262144",
            "Qwen/Qwen4-35B-A3B:peft:262144",
            "Qwen/Qwen3.5-397B-A17B:peft:262144",
            "thinkingmachines/Inkling-Small",
            "thinkingmachines/Inkling-Small:peft:262144:sampling-nvfp4",
            "thinkingmachines/Inkling-Small:peft:262144",
            "thinkingmachines/Inkling-2-Mini:peft:262144",
            "thinkingmachines/Inkling-2-Small:peft:262144",
            "thinkingmachines/Inkling-2-Mini",
            "thinkingmachines/Inkling:peft:262144",
            "thinkingmachines/Inkling-2-Small",
            "thinkingmachines/Inkling:peft:262144:sampling-nvfp4",
            "thinkingmachines/Inkling",
            "deepseek-ai/DeepSeek-V4.1-Flash-1017:peft:262144",
            "deepseek-ai/DeepSeek-V4.1-Flash:peft:262144",
            "nvidia/NVIDIA-Nemotron-3.5-Lightning-30B-A3B-BF16:peft:262144",
            "nvidia/NVIDIA-Nemotron-3.5-Lightning-30B-A3B-BF16",
            "nvidia/NVIDIA-Nemotron-3-Super-120B-A12B-BF16:peft:262144",
            "nvidia/NVIDIA-Nemotron-3-Ultra-550B-A55B-BF16:peft:262144",
            "nvidia/NVIDIA-Nemotron-3-Super-120B-A12B-BF16",
            "nvidia/NVIDIA-Nemotron-3-Ultra-550B-A55B-BF16",
            "nvidia/NVIDIA-Nemotron-3.5-Super-VL-120B-A12B-BF16",
            "nvidia/NVIDIA-Nemotron-3.5-Super-VL-120B-A12B-BF16:peft:262144",
            "openai/gpt-oss-20b",
            "openai/gpt-oss-120b:peft:131072",
            "openai/gpt-oss-120b",
            "moonshotai/Kimi-K2.6",
            "moonshotai/Kimi-K3.1-Pro:peft:262144",
            "moonshotai/Kimi-K2.6:peft:131072",
        ],
    },
    ProviderTemplate {
        id: "opencode",
        name: "OpenCode",
        group: TemplateGroup::Gateway,
        base_url: "https://opencode.ai/inference/anthropic",
        auth: AuthMode::ApiKey,
        support: ModelSupport::Partial,
        fallback_models: &[
            "claude-fable-5-2",
            "qwen4-max-free",
            "claude-opus-4-5",
            "qwen3.8-flash",
            "claude-haiku-4-5",
            "claude-opus-5-5",
            "claude-fable-5",
            "minimax-m2.1-free",
            "qwen3.5-plus",
            "claude-sonnet-4-5",
            "minimax-m2.5-free",
            "claude-sonnet-5",
            "claude-opus-4-1",
            "claude-fable-5-1",
            "claude-opus-4-8",
            "claude-haiku-5-5",
            "claude-3-5-haiku",
            "claude-sonnet-4",
            "qwen3.6-plus",
            "claude-opus-5",
            "minimax-m3-free",
            "claude-opus-4-6",
            "claude-opus-4-7",
            "claude-sonnet-5-5",
            "claude-sonnet-4-6",
            "qwen3.6-plus-free",
        ],
    },
    ProviderTemplate {
        id: "opencode-go",
        name: "OpenCode Go",
        group: TemplateGroup::Gateway,
        base_url: "https://opencode.ai/inference/go/anthropic",
        auth: AuthMode::ApiKey,
        support: ModelSupport::Partial,
        fallback_models: &[
            "qwen3.8-flash",
            "qwen3.7-plus",
            "minimax-m3",
            "claude-haiku-5-5",
            "qwen3.8-max",
            "minimax-m2.7",
            "qwen4-max",
            "minimax-m4",
        ],
    },
];

/// 全部内嵌模板（顺序即下拉列表顺序）。
pub fn all() -> &'static [ProviderTemplate] {
    TEMPLATES
}

/// 按上游 id 查找模板（测试与溯源用）。
pub fn find(id: &str) -> Option<&'static ProviderTemplate> {
    TEMPLATES.iter().find(|t| t.id == id)
}

/// 把上游 Messages 模型列表按大小写不敏感的精确 ID 判断是否属于该模板的已知 Messages 模型。
/// 仅对 `ModelSupport::Partial` 的拉取结果做过滤；未知的新模型 ID 不会放行，等待模板更新。
pub fn is_known_messages_model(template: &ProviderTemplate, model_id: &str) -> bool {
    let id = model_id.trim();
    template.fallback_models.iter().any(|m| *m == id)
}

/// Bundled offline fallback generated from the public models.dev catalog for the same 45
/// template providers (`{provider_id: {model_id: limit.context}}`). It is consulted only when
/// the vendor's own model-list response did not supply a verified value. Providers are matched
/// by normalized Base URL first; unrelated/custom providers fall back to an unambiguous global
/// model-ID match. Provider-specific values always win over this snapshot.
pub fn bundled_context_window(provider: &Provider, model: &str) -> Option<u64> {
    use std::collections::HashMap;
    use std::sync::OnceLock;
    static CATALOG: OnceLock<HashMap<String, HashMap<String, u64>>> = OnceLock::new();
    let catalog = CATALOG.get_or_init(|| {
        serde_json::from_str(include_str!("../resources/model_context.json")).unwrap_or_default()
    });
    let model = model.trim();
    if model.is_empty() {
        return None;
    }
    if let Some(template) = all().iter().find(|t| t.base_url.eq_ignore_ascii_case(&provider.base_url)) {
        // A recognized provider is answered strictly from its own snapshot entry. A model
        // missing there must not borrow another provider's value via the global fallback.
        return catalog.get(template.id).and_then(|models| models.get(model)).copied();
    }
    let mut agreed: Option<u64> = None;
    for models in catalog.values() {
        if let Some(&tokens) = models.get(model) {
            match agreed {
                None => agreed = Some(tokens),
                Some(previous) if previous != tokens => return None,
                _ => {}
            }
        }
    }
    agreed
}

/// Bundled offline maximum-output limits (`{provider_id: {model_id: limit.output}}`) from the
/// public models.dev snapshot (captured 2026-12-22 for the same 45 template providers). Only
/// integer values in the valid output range are retained. The same ownership rules as
/// [`bundled_context_window`] apply: a recognized template reads only its own entry; a custom
/// gateway gets a global fallback only when every catalog provider listing that exact ID agrees
/// on the effective value. Returns the value to inject: the vendor ceiling clamped to Claude
/// Code's 128000 cap for unrecognized model IDs. Comparing after clamping lets a custom gateway
/// use an ID whose vendors report 393216 and 384000 (both effectively 128000) without guessing
/// between conflicting values below the cap.
pub fn bundled_output_limit(provider: &Provider, model: &str) -> Option<u64> {
    use std::collections::HashMap;
    use std::sync::OnceLock;
    static CATALOG: OnceLock<HashMap<String, HashMap<String, u64>>> = OnceLock::new();
    let catalog = CATALOG.get_or_init(|| {
        serde_json::from_str(include_str!("../resources/model_output.json")).unwrap_or_default()
    });
    let model = model.trim();
    if model.is_empty() {
        return None;
    }
    if let Some(template) = all().iter().find(|t| t.base_url.eq_ignore_ascii_case(&provider.base_url)) {
        return catalog
            .get(template.id)
            .and_then(|models| models.get(model))
            .copied()
            .and_then(crate::model::effective_claude_output_limit);
    }
    let mut agreed: Option<u64> = None;
    for models in catalog.values() {
        if let Some(&raw) = models.get(model) {
            let Some(tokens) = crate::model::effective_claude_output_limit(raw) else {
                continue;
            };
            match agreed {
                None => agreed = Some(tokens),
                Some(previous) if previous != tokens => return None,
                _ => {}
            }
        }
    }
    agreed
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{normalize_base_url, validate_claude_base_url};
    use std::collections::HashSet;

    #[test]
    fn manifest_contains_the_agreed_a_and_b_templates() {
        assert_eq!(TEMPLATES.len(), 45);
        let vendors = TEMPLATES
            .iter()
            .filter(|t| t.group == TemplateGroup::Vendor)
            .count();
        let plans = TEMPLATES
            .iter()
            .filter(|t| t.group == TemplateGroup::Plan)
            .count();
        let gateways = TEMPLATES
            .iter()
            .filter(|t| t.group == TemplateGroup::Gateway)
            .count();
        assert_eq!((vendors, plans, gateways), (16, 15, 14));
        let api_key = TEMPLATES
            .iter()
            .filter(|t| t.auth == AuthMode::ApiKey)
            .count();
        let bearer = TEMPLATES
            .iter()
            .filter(|t| t.auth == AuthMode::Bearer)
            .count();
        assert_eq!((api_key, bearer), (25, 20));
        let full = TEMPLATES
            .iter()
            .filter(|t| t.support == ModelSupport::Full)
            .count();
        let partial = TEMPLATES
            .iter()
            .filter(|t| t.support == ModelSupport::Partial)
            .count();
        assert_eq!((full, partial), (27, 18));
        // 分组顺序连续：厂商 → 套餐 → 云平台与网关。
        let mut last = 0u8;
        for t in TEMPLATES {
            let rank = match t.group {
                TemplateGroup::Vendor => 0,
                TemplateGroup::Plan => 1,
                TemplateGroup::Gateway => 2,
            };
            assert!(rank >= last, "模板分组必须连续：{}", t.id);
            last = rank;
        }
        // 代表条目与关键端点。
        let anthropic = find("anthropic").unwrap();
        assert_eq!(anthropic.name, "Anthropic");
        assert_eq!(anthropic.base_url, "https://api.anthropic.com");
        assert_eq!(anthropic.auth, AuthMode::ApiKey);
        assert_eq!(
            find("deepseek").unwrap().base_url,
            "https://api.deepseek.com/anthropic"
        );
        assert_eq!(
            find("opencode-go").unwrap().base_url,
            "https://opencode.ai/inference/go/anthropic"
        );
        assert_eq!(
            find("kimi-code-plan-global").unwrap().base_url,
            "https://api.kimi.ai/coding"
        );
        assert!(find("openrouter").is_some());
        assert!(find("digitalocean").is_some());
        // C 级长尾与账号/动态端点不得混入。
        for excluded in [
            "github-copilot",
            "gitlab",
            "google-vertex",
            "azure",
            "cloudflare-ai-gateway",
            "databricks",
            "snowflake-cortex",
            "modal",
            "neon",
            "amazon-bedrock",
            "commandcode",
            "saygm",
            "xxapi",
            "freemodel",
            "morph-not-a-provider",
        ] {
            assert!(find(excluded).is_none(), "不应收录 {excluded}");
        }
    }

    #[test]
    fn every_template_is_safe_to_prefill_and_normalizes_to_itself() {
        let mut ids = HashSet::new();
        let mut names = HashSet::new();
        for t in TEMPLATES {
            assert!(ids.insert(t.id), "重复模板 id：{}", t.id);
            assert!(names.insert(t.name), "重复模板名称：{}", t.name);
            assert!(
                !t.id.trim().is_empty()
                    && t.id
                        .chars()
                        .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
            );
            assert!(
                !t.name.trim().is_empty() && t.name.chars().count() <= 80,
                "名称非法：{}",
                t.name
            );
            assert!(
                !t.name.chars().any(|c| c.is_control()),
                "名称含控制字符：{}",
                t.name
            );
            assert!(
                t.base_url.starts_with("https://"),
                "必须为 https：{}",
                t.base_url
            );
            assert!(!t.base_url.ends_with('/'), "不得有尾斜杠：{}", t.base_url);
            assert_eq!(
                normalize_base_url(t.base_url).as_deref(),
                Ok(t.base_url),
                "{}",
                t.id
            );
            validate_claude_base_url(t.base_url).unwrap_or_else(|e| panic!("{}: {e}", t.id));
            assert!(
                !t.base_url.ends_with("/v1"),
                "不得以 /v1 结尾：{}",
                t.base_url
            );
            assert!(!t.fallback_models.is_empty(), "{} 缺少推荐模型", t.id);
        }
        assert_eq!(ids.len(), 45);
        assert_eq!(names.len(), 45);
    }

    #[test]
    fn fallback_models_are_unique_safe_ids_and_partial_templates_are_a_strict_subset() {
        for t in TEMPLATES {
            let mut seen = HashSet::new();
            for id in t.fallback_models {
                assert!(
                    !id.is_empty() && id.chars().count() <= 200,
                    "{}: 非法模型 ID {id:?}",
                    t.id
                );
                assert!(
                    !id.chars().any(|c| c.is_control()),
                    "{}: 模型 ID 含控制字符",
                    t.id
                );
                assert_eq!(id.trim(), *id, "{}: 模型 ID 不应含首尾空白", t.id);
                assert!(seen.insert(*id), "{}: 重复模型 ID {id}", t.id);
            }
            match t.support {
                ModelSupport::Full => {
                    // 全量模板：目录中全部聊天模型都走 Messages，白名单即完整聊天目录。
                    assert!(t.fallback_models.len() >= 2, "{}", t.id);
                }
                ModelSupport::Partial => {
                    // 部分模板：白名单只保留已确认的 Messages 模型，数量少于总聊天目录。
                    let full_chat_total = match t.id {
                        "opencode" => 154,
                        "opencode-go" => 49,
                        "vercel" => 272,
                        "openrouter" => 352,
                        "zai" => 25,
                        "zhipuai" => 22,
                        "alibaba" => 58,
                        "alibaba-cn" => 78,
                        "digitalocean" => 72,
                        "togetherai" => 25,
                        "novita-ai" => 73,
                        "zenmux" => 96,
                        "concentrate" => 164,
                        "morph" => 14,
                        "stepfun-ai" | "stepfun" | "stepfun-step-plan" => 7,
                        "zai-coding-plan" => 8,
                        other => panic!("未登记 total chat count: {other}"),
                    };
                    assert!(
                        t.fallback_models.len() < full_chat_total,
                        "{} 应为严格子集",
                        t.id
                    );
                }
            }
        }
        // 推荐 messages 的排在前面：Zen 的 26 个全部是推荐模型；OpenCode Go 7 个推荐在前、1 个其次。
        let zen = find("opencode").unwrap();
        assert_eq!(zen.fallback_models.len(), 26);
        assert_eq!(zen.support, ModelSupport::Partial);
        let go = find("opencode-go").unwrap();
        assert_eq!(go.fallback_models.len(), 8);
        assert!(is_known_messages_model(zen, zen.fallback_models[0]));
        assert!(!is_known_messages_model(zen, "definitely-not-a-model"));
        let or = find("openrouter").unwrap();
        assert_eq!(or.fallback_models.len(), 347);
        assert_eq!(or.auth, AuthMode::ApiKey);
        let zai = find("zai").unwrap();
        assert_eq!(
            (zai.fallback_models.len(), zai.support),
            (24, ModelSupport::Partial)
        );
    }

    #[test]
    fn bundled_context_windows_are_provider_scoped_and_never_guess_ambiguous_ids() {
        let provider = |base_url: &str| Provider {
            id: 1,
            name: "test".into(),
            base_url: base_url.into(),
            models_url: None,
            auth: AuthMode::Bearer,
            api_key: "test-not-real".into(),
            models: vec!["deepseek-v4.1-flash".into(), "deepseek-v4.1-flash-1214".into(), "claude-opus-4-5".into()],
            model_context_windows: Default::default(),
            model_output_tokens: Default::default(),
        };
        // The exact observed VM endpoint: OpenCode Go's own snapshot entry.
        let go = find("opencode-go").unwrap();
        let go_provider = provider(go.base_url);
        assert_eq!(bundled_context_window(&go_provider, "deepseek-v4.1-flash"), Some(1_000_000));
        // An OpenCode-only model must not leak into a different template provider.
        let alibaba = find("alibaba").unwrap();
        assert_eq!(bundled_context_window(&provider(alibaba.base_url), "claude-opus-4-5"), None);
        assert_eq!(bundled_context_window(&provider(alibaba.base_url), "deepseek-v4.1-flash-1214"), Some(1_000_000));
        // Custom/unlisted gateway: globally unambiguous IDs work even when their value differs from another provider's entry for a different model.
        let custom = provider("https://gateway.example.test/anthropic");
        assert_eq!(bundled_context_window(&custom, "deepseek-v4.1-flash-1214"), Some(1_000_000));
        // "deepseek-v4.1-flash" has conflicting provider-reported values (1M vs 1,048,576) in the snapshot; without a matching Base URL it must not guess.
        assert_eq!(bundled_context_window(&custom, "deepseek-v4.1-flash"), None);
        assert_eq!(bundled_context_window(&provider(alibaba.base_url), "not-a-real-model"), None);
        assert_eq!(bundled_context_window(&go_provider, ""), None);
    }

    #[test]
    fn bundled_context_snapshot_has_only_valid_template_providers_and_values() {
        use std::collections::HashMap;
        let catalog: HashMap<String, HashMap<String, u64>> = serde_json::from_str(include_str!("../resources/model_context.json")).unwrap();
        assert_eq!(catalog.len(), TEMPLATES.len());
        let mut total = 0usize;
        for (id, models) in &catalog {
            assert!(TEMPLATES.iter().any(|t| t.id == id), "unknown provider {id}");
            assert!(!models.is_empty());
            for (model, &tokens) in models {
                assert!(!model.is_empty() && !model.chars().any(char::is_control));
                assert!(crate::model::valid_context_window(tokens), "{id}/{model}: {tokens}");
                total += 1;
            }
        }
        assert!(total > 1500, "unexpectedly small bundled snapshot: {total}");
    }

    #[test]
    fn bundled_output_limits_are_provider_scoped_and_never_guess_ambiguous_ids() {
        let provider = |base_url: &str| Provider {
            id: 1,
            name: "test".into(),
            base_url: base_url.into(),
            models_url: None,
            auth: AuthMode::Bearer,
            api_key: "test-not-real".into(),
            models: vec!["deepseek-v4.1-flash".into(), "deepseek-v4.1-flash-1214".into()],
            model_context_windows: Default::default(),
            model_output_tokens: Default::default(),
        };
        let alibaba = find("alibaba").unwrap();
        let custom = provider("https://gateway.example.test/anthropic");
        // Template-scoped raw vendor ceiling 393216 is returned as the effective Claude Code value.
        assert_eq!(bundled_output_limit(&provider(alibaba.base_url), "deepseek-v4.1-flash-1214"), Some(128_000));
        // Catalog rows disagree on the raw ceiling (393216 vs 384000) but all are above Claude
        // Code's 128000 unknown-model cap, so a custom gateway can safely use 128000.
        assert_eq!(bundled_output_limit(&custom, "deepseek-v4.1-flash-1214"), Some(128_000));
        assert_eq!(bundled_output_limit(&provider(alibaba.base_url), "not-a-real-model"), None);
        assert_eq!(bundled_output_limit(&custom, ""), None);
    }

    #[test]
    fn bundled_output_snapshot_has_only_valid_template_providers_and_values() {
        use std::collections::HashMap;
        let catalog: HashMap<String, HashMap<String, u64>> =
            serde_json::from_str(include_str!("../resources/model_output.json")).unwrap();
        assert_eq!(catalog.len(), TEMPLATES.len());
        let mut total = 0usize;
        for (id, models) in &catalog {
            assert!(TEMPLATES.iter().any(|t| t.id == id), "unknown provider {id}");
            assert!(!models.is_empty());
            for (model, &tokens) in models {
                assert!(!model.is_empty() && !model.chars().any(char::is_control));
                assert!(crate::model::valid_output_limit(tokens), "{id}/{model}: {tokens}");
                total += 1;
            }
        }
        assert!(total > 1800, "unexpectedly small bundled snapshot: {total}");
    }
}
