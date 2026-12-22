//! 应用服务：配置检测、供应商库管理、带 guard 与写前日志的切换/撤销、崩溃恢复。
//!
//! 这是 UI 与底层 `settings` / `vault` / `guard` 之间的集成层：
//! - 所有对 Claude 配置的写入都通过 `settings::plan_*` + `settings::apply_plan`；
//! - 写入前先把 `pending` 写进加密库（写前日志），成功后推进 history 并清 pending；
//! - 启动时按 `settings::locate_record` 的实际状态恢复未完成操作；
//! - 运行中的 Claude 会话 / 无法确认的扫描结果一律拒绝写入；
//! - 日志只记脱敏摘要，绝不记录 Key 或原始配置。

use std::cell::Cell;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use crate::guard;
use crate::model::{
    effective_claude_output_limit, is_hot_unset_key, normalize_base_url, valid_context_window,
    AppData, AuthMode, PendingOperation, Provider, ProviderDraft, SwitchRecord, Tombstone,
    MAX_CONTEXT_TOKENS_KEY, MAX_OUTPUT_TOKENS_KEY, TOMBSTONE_TTL_MS,
};
use crate::settings::{self, ApplyTarget, ChangePosition, DetectedConfig, SettingsInspection};
use crate::vault::{self, Vault};

/// 有未完成（或状态冲突）的 pending 时，后续写入统一返回的提示。
pub(crate) const PENDING_BLOCKED_MESSAGE: &str = "存在未完成的切换记录，请先检查 Claude 配置";

/// 旧版自动导入到供应商库的内部记录名称；界面不把它当作可管理的供应商展示。
pub const AUTO_IMPORT_NAME: &str = "当前 Claude 配置";

/// 可管理的供应商：排除旧版启动自动导入的内部快照。GUI 与 CLI 共用同一可见性规则。
pub fn visible_providers(providers: &[Provider]) -> Vec<&Provider> {
    providers.iter().filter(|provider| provider.name != AUTO_IMPORT_NAME).collect()
}

/// 一个供应商库条目是否与 Claude 当前实际读取的配置一致（Base URL 标准化后相等、
/// 唯一认证键与 Key 完全匹配）。只看磁盘配置，不把上次选择或应用记录当作事实。
pub fn provider_matches_detected(provider: &Provider, detected: &DetectedConfig) -> bool {
    let Some(actual_base) = detected.base_url.as_deref() else {
        return false;
    };
    let (Ok(actual_base), Ok(provider_base)) = (
        normalize_base_url(actual_base),
        normalize_base_url(&provider.base_url),
    ) else {
        return false;
    };
    if actual_base != provider_base {
        return false;
    }
    let expected_key = provider.api_key.trim();
    if expected_key.is_empty() {
        return false;
    }
    let (active, other) = match provider.auth {
        AuthMode::Bearer => (detected.auth_token.as_deref(), detected.api_key.as_ref()),
        AuthMode::ApiKey => (detected.api_key.as_deref(), detected.auth_token.as_ref()),
    };
    active == Some(expected_key) && other.is_none()
}

/// 从可见供应商中选出唯一的「当前配置」：先匹配连接与凭据，优先模型列表包含当前主模型的条目，
/// 并列时用最近成功应用记录决胜，否则取首项。GUI 标记与 CLI 的 `current` 共用这一判定。
pub fn current_provider_id(
    insp: &SettingsInspection,
    visible: &[&Provider],
    last_applied_provider_id: Option<u64>,
) -> Option<u64> {
    let detected = insp.detected.as_ref()?;
    let candidates: Vec<&Provider> = visible
        .iter()
        .copied()
        .filter(|p| provider_matches_detected(p, detected))
        .collect();
    if candidates.is_empty() {
        return None;
    }
    let primary = detected
        .primary_model
        .as_deref()
        .map(str::trim)
        .filter(|m| !m.is_empty());
    let model_matches: Vec<&Provider> = candidates
        .iter()
        .copied()
        .filter(|p| primary.is_some_and(|m| p.models.iter().any(|candidate| candidate == m)))
        .collect();
    let pool = if model_matches.is_empty() { &candidates } else { &model_matches };
    if let Some(last_id) = last_applied_provider_id {
        if let Some(p) = pool.iter().find(|p| p.id == last_id) {
            return Some(p.id);
        }
    }
    pool.first().map(|p| p.id)
}

/// `apply` 时预批准 Claude Code API Key 的结果。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum KeyTrustOutcome {
    /// 已写入 approved（并确保不在 rejected 中）。
    Approved,
    /// 后缀本就在 approved 且不在 rejected 中，无需改写文件。
    AlreadyApproved,
    /// Key 少于 20 个字符，按 Claude Code 的规则无法计算后缀，已跳过。
    SkippedShortKey,
    /// best-effort 失败（文件缺失且无法创建、只读、格式异常等）；原因已脱敏并写入日志。
    Failed(String),
    /// 本次 apply 没有实际写入 settings.json（如已是目标配置）。
    NotAttempted,
}

impl KeyTrustOutcome {
    pub fn code(&self) -> &'static str {
        match self {
            Self::Approved => "approved",
            Self::AlreadyApproved => "already_approved",
            Self::SkippedShortKey => "skipped_short_key",
            Self::Failed(_) => "failed",
            Self::NotAttempted => "not_attempted",
        }
    }
}

/// `apply` 的结果。
#[derive(Clone, Debug)]
pub struct ApplyOutcome {
    pub already_active: bool,
    pub record: Option<SwitchRecord>,
    pub key_trust: KeyTrustOutcome,
}

/// 应用到 Claude 的可见阶段。后台线程用它驱动按钮内的进度条；它不是写入百分比的承诺，
/// 只表示当前进行到哪一步，UI 再据此平滑推进。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum ApplyStage {
    /// 启动后的会话保护检查（含 `claude agents --json` 探测）。
    CheckingSession = 1,
    /// 会话空闲，读取并校验当前配置，准备目标字段。
    Preparing = 2,
    /// 写前日志已落盘，正在做写入前的第二次会话保护检查。
    RecheckingSession = 3,
    /// 正在原子替换 Claude 配置。
    Writing = 4,
    /// Claude 配置已写入，正在保存本地历史与清理写前日志。
    Finalizing = 5,
    /// 后台任务已经返回（成功或失败）。
    Done = 6,
}

impl ApplyStage {
    pub fn code(self) -> u8 {
        self as u8
    }
}

/// `apply` 失败的类别。UI 只对已确认被会话保护拦下的情况给出面向用户的简短文案，
/// 其他失败仍保留具体原因，避免错误地声称「未写入」但实际已写入。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ApplyErrorKind {
    /// 会话忙碌或无法确认空闲：保护检查在写入 Claude 配置前拒绝了操作。
    SessionNotIdle,
    /// 其他错误（参数、配置文件、写前日志、写入或本地历史等）。
    Other,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ApplyError {
    pub kind: ApplyErrorKind,
    pub message: String,
}

impl ApplyError {
    pub fn other(message: impl Into<String>) -> Self {
        Self { kind: ApplyErrorKind::Other, message: message.into() }
    }

    fn guard(message: String) -> Self {
        // `guard_check_from_report` 是这些前缀的唯一生产来源；注入的测试 guard 若返回其他
        // 文案则仍保留为 Other，不误归类成会话保护。
        let kind = if message.starts_with("检测到 Claude 会话正在回复或执行任务")
            || message.starts_with("检测到正在运行的 Claude 会话")
            || message.starts_with("无法确认 Claude 会话是否空闲")
        {
            ApplyErrorKind::SessionNotIdle
        } else {
            ApplyErrorKind::Other
        };
        Self { kind, message }
    }
}

impl std::fmt::Display for ApplyError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for ApplyError {}

impl From<String> for ApplyError {
    fn from(message: String) -> Self {
        Self::other(message)
    }
}

impl From<&str> for ApplyError {
    fn from(message: &str) -> Self {
        Self::other(message)
    }
}

impl std::ops::Deref for ApplyError {
    type Target = str;
    fn deref(&self) -> &str {
        &self.message
    }
}

/// 集成层核心控制器。
pub struct AppService {
    settings_path: PathBuf,
    claude_config_path: PathBuf,
    vault_path: PathBuf,
    /// 业务日志与本地库放在同一目录：Windows 默认是 %LOCALAPPDATA%\ClaudeSwitch，
    /// Linux 默认是 $XDG_DATA_HOME/claude-switch 或 $HOME/.local/share/claude-switch；
    /// 注入路径（测试/复用）时跟随传入的库目录，绝不回落到真实用户目录。
    log_path: Option<PathBuf>,
    vault: Vault,
    data: AppData,
    notices: Vec<String>,
    /// Grace between writing hot-unset `""` placeholders and their conditional physical
    /// removal. Production uses 10 seconds; tests shorten it.
    tombstone_grace: Duration,
}

impl AppService {
    /// 使用默认的 Claude 配置（Windows `%USERPROFILE%\.claude\settings.json`，
    /// Linux `$HOME/.claude/settings.json`）与默认数据目录下的 `state.dat`。
    pub fn new_default() -> Result<Self, String> {
        let settings_path = settings::default_settings_path()?;
        let vault_path = vault::default_vault_path()?;
        let claude_config_path = settings::default_claude_config_path()?;
        Self::with_paths_and_claude_config(settings_path, vault_path, claude_config_path)
    }

    /// 指定配置路径与本地加密库路径（测试 / 复用入口）。只读写传入的路径；
    /// Claude Code 信任文件按 settings.json 所在目录推导（`<root>/.claude/settings.json` → `<root>/.claude.json`，
    /// 否则同目录 `.claude.json`），绝不回落到真实用户主目录。
    pub fn with_paths(settings_path: PathBuf, vault_path: PathBuf) -> Result<Self, String> {
        let claude_config_path = derived_claude_config_path(&settings_path);
        Self::with_paths_and_claude_config(settings_path, vault_path, claude_config_path)
    }

    /// 指定配置路径、本地库路径与 Claude Code 信任文件路径（测试 / 沙箱入口）。
    pub fn with_paths_and_claude_config(
        settings_path: PathBuf,
        vault_path: PathBuf,
        claude_config_path: PathBuf,
    ) -> Result<Self, String> {
        Self::with_paths_claude_grace(
            settings_path,
            vault_path,
            claude_config_path,
            Duration::from_millis(TOMBSTONE_TTL_MS),
        )
    }

    #[cfg(test)]
    fn with_paths_and_grace(
        settings_path: PathBuf,
        vault_path: PathBuf,
        tombstone_grace: Duration,
    ) -> Result<Self, String> {
        let claude_config_path = derived_claude_config_path(&settings_path);
        Self::with_paths_claude_grace(settings_path, vault_path, claude_config_path, tombstone_grace)
    }

    fn with_paths_claude_grace(
        settings_path: PathBuf,
        vault_path: PathBuf,
        claude_config_path: PathBuf,
        tombstone_grace: Duration,
    ) -> Result<Self, String> {
        let vault = Vault::new(vault_path.clone());
        let log_path = vault_path
            .parent()
            .filter(|parent| !parent.as_os_str().is_empty())
            .map(|parent| parent.join("claude-switch.log"));
        let mut data = vault
            .load()
            .map_err(|err| format!("读取本地数据失败：{err}"))?;
        let mut notices: Vec<String> = Vec::new();

        recover_pending(
            &settings_path,
            &vault,
            &mut data,
            &mut notices,
            log_path.as_deref(),
            tombstone_grace,
        )?;

        // 仅当供应商库为空时，才尝试从当前 Claude 配置自动导入（只写本地库，不改 Claude）。
        if data.providers.is_empty() {
            let inspection = settings::inspect_settings(&settings_path);
            if let Some(draft) = auto_import_draft(&inspection, &mut notices) {
                match data.add_provider(draft) {
                    Ok(id) => {
                        if let Err(err) = vault.save(&data) {
                            return Err(format!("保存自动导入的当前 Claude 配置失败：{err}"));
                        }
                        notices.push(format!(
                            "已从当前 Claude 配置自动导入供应商（id={id}），可继续添加或切换模型。"
                        ));
                        log_to_path(
                            log_path.as_deref(),
                            "INFO",
                            &format!("已从当前 Claude 配置自动导入供应商（provider_id={id}）"),
                        );
                    }
                    Err(err) => {
                        notices.push(format!("当前 Claude 配置无法自动导入：{err}"));
                    }
                }
            }
        }

        let mut service = Self {
            settings_path,
            claude_config_path,
            vault_path,
            log_path,
            vault,
            data,
            notices,
            tombstone_grace,
        };
        // Finish any tombstone grace period interrupted by a previous exit, or retry a sweep
        // whose target file was temporarily locked. Best effort: failures stay persisted.
        service.settle_tombstones();
        Ok(service)
    }

    /// best-effort 业务日志：只写与当前库同目录的日志文件。
    fn log_line(&self, level: &str, message: &str) {
        log_to_path(self.log_path.as_deref(), level, message);
    }

    pub fn settings_path(&self) -> &Path {
        &self.settings_path
    }

    pub fn vault_path(&self) -> &Path {
        &self.vault_path
    }

    pub fn claude_config_path(&self) -> &Path {
        &self.claude_config_path
    }

    /// 每次调用都重新读取磁盘上的 Claude 配置文件。
    pub fn inspect_claude(&self) -> SettingsInspection {
        settings::inspect_settings(&self.settings_path)
    }

    pub fn providers(&self) -> &[Provider] {
        &self.data.providers
    }

    pub fn provider(&self, id: u64) -> Option<&Provider> {
        self.data.provider(id)
    }

    pub fn last_record(&self) -> Option<&SwitchRecord> {
        self.data.last_record()
    }

    pub fn pending(&self) -> bool {
        self.data.pending.is_some()
    }

    pub fn startup_notices(&self) -> &[String] {
        &self.notices
    }

    /// 新增（`id=None`）或修改（`id=Some`）供应商。先在克隆上修改并成功落库，
    /// 才替换内存中的状态；任何失败都不改变内存、不改变磁盘上的库。
    pub fn save_provider(&mut self, id: Option<u64>, draft: ProviderDraft) -> Result<u64, String> {
        self.save_provider_with_context(id, draft, None)
    }

    /// GUI save with verified context-window metadata captured during model-list fetch.
    /// `None` preserves existing metadata for surviving models (plain edits); `Some(map)`
    /// replaces it atomically together with the provider.
    pub fn save_provider_with_context(
        &mut self,
        id: Option<u64>,
        draft: ProviderDraft,
        context_windows: Option<std::collections::BTreeMap<String, u64>>,
    ) -> Result<u64, String> {
        self.save_provider_with_metadata(id, draft, context_windows, None)
    }

    /// GUI save with both verified metadata maps captured during a model-list fetch. `None`
    /// for either map preserves the previous values for surviving models; `Some(map)` replaces
    /// that map atomically with the provider.
    pub fn save_provider_with_metadata(
        &mut self,
        id: Option<u64>,
        draft: ProviderDraft,
        context_windows: Option<std::collections::BTreeMap<String, u64>>,
        output_tokens: Option<std::collections::BTreeMap<String, u64>>,
    ) -> Result<u64, String> {
        let mut new_data = self.data.clone();
        let saved_id = match id {
            Some(existing_id) => {
                new_data.update_provider(existing_id, draft)?;
                existing_id
            }
            None => new_data.add_provider(draft)?,
        };
        if let Some(windows) = context_windows {
            new_data.set_provider_context_windows(saved_id, windows)?;
        }
        if let Some(limits) = output_tokens {
            new_data.set_provider_output_tokens(saved_id, limits)?;
        }

        self.vault
            .save(&new_data)
            .map_err(|err| format!("保存供应商库失败：{err}"))?;
        self.data = new_data;

        match self.data.provider(saved_id) {
            Some(provider) => self.log_line(
                "INFO",
                &format!(
                    "已保存供应商：provider_id={} name={} models={}",
                    provider.id,
                    provider.name,
                    provider.models.join(",")
                ),
            ),
            None => self.log_line(
                "INFO",
                &format!("已保存供应商：provider_id={saved_id}"),
            ),
        }
        Ok(saved_id)
    }

    /// Merge already-decoded import entries into the provider vault (GUI Tools import).
    /// Validation and merge run on a clone; the encrypted vault is saved once and replaces
    /// memory only on success. A call that adds nothing skips the write entirely. Like the
    /// CLI import this touches only this tool's vault — never Claude's settings, no session
    /// guard, no history rewrite — and logs counts only, never names, keys or payload bytes.
    pub fn import_providers(
        &mut self,
        entries: Vec<crate::export::ImportEntry>,
    ) -> Result<crate::export::ImportCounts, crate::export::ImportError> {
        let mut new_data = self.data.clone();
        let counts = crate::export::merge_imported(&mut new_data, entries)?;
        if counts.imported > 0 {
            if self.vault.save(&new_data).is_err() {
                self.log_line("WARN", "导入供应商配置失败：无法保存本地供应商库");
                return Err(crate::export::ImportError::SaveFailed);
            }
            self.data = new_data;
        }
        self.log_line(
            "INFO",
            &format!(
                "已导入供应商配置：imported={} skipped={} renamed={}",
                counts.imported, counts.skipped, counts.renamed
            ),
        );
        Ok(counts)
    }

    /// 删除供应商（先在克隆上删除并成功落库，才替换内存）。
    pub fn delete_provider(&mut self, id: u64) -> Result<(), String> {
        let mut new_data = self.data.clone();
        if !new_data.remove_provider(id) {
            return Err("找不到要删除的供应商".to_string());
        }
        self.vault
            .save(&new_data)
            .map_err(|err| format!("保存供应商库失败：{err}"))?;
        self.data = new_data;
        self.log_line("INFO", &format!("已删除供应商：provider_id={id}"));
        Ok(())
    }

    /// 把所选供应商的模型应用到 Claude 配置。
    ///
    /// 生产入口：两次 guard 都调用真实 `guard::find_running_claude()`（含官方会话状态探测）。
    pub fn apply(&mut self, provider_id: u64, model: &str) -> Result<ApplyOutcome, ApplyError> {
        self.apply_observed(provider_id, model, &mut |_| {})
    }

    /// 与 [`Self::apply`] 相同，并在关键阶段通过 `observer` 报告进度阶段。
    /// 观察者运行在调用线程上，不能阻塞；UI 用它更新按钮进度条。
    pub fn apply_observed(
        &mut self,
        provider_id: u64,
        model: &str,
        observer: &mut dyn FnMut(ApplyStage),
    ) -> Result<ApplyOutcome, ApplyError> {
        let claude_running = Cell::new(false);
        let mut guard_check = || real_guard_check_capturing(&claude_running);
        self.apply_with_guard_observed_inner(
            provider_id,
            model,
            &mut guard_check,
            observer,
            &claude_running,
        )
    }

    /// Compatibility wrapper for existing service tests that call the observer form directly.
    #[cfg(test)]
    fn apply_with_guard_observed<F>(
        &mut self,
        provider_id: u64,
        model: &str,
        guard_check: &mut F,
        observer: &mut dyn FnMut(ApplyStage),
    ) -> Result<ApplyOutcome, ApplyError>
    where
        F: FnMut() -> Result<(), String>,
    {
        let claude_running = Cell::new(false);
        self.apply_with_guard_observed_inner(
            provider_id,
            model,
            guard_check,
            observer,
            &claude_running,
        )
    }

    /// 与 `apply` 相同，但接受可注入的 guard 判断（仅测试；生产走 `apply_observed`）。
    #[cfg(test)]
    pub(crate) fn apply_with_guard<F>(
        &mut self,
        provider_id: u64,
        model: &str,
        guard_check: &mut F,
    ) -> Result<ApplyOutcome, ApplyError>
    where
        F: FnMut() -> Result<(), String>,
    {
        let claude_running = Cell::new(false);
        self.apply_with_guard_observed_inner(
            provider_id,
            model,
            guard_check,
            &mut |_| {},
            &claude_running,
        )
    }

    /// Test-only entry that also exercises the running-session tombstone path.
    #[cfg(test)]
    pub(crate) fn apply_with_guard_running<F>(
        &mut self,
        provider_id: u64,
        model: &str,
        guard_check: &mut F,
    ) -> Result<ApplyOutcome, ApplyError>
    where
        F: FnMut() -> Result<(), String>,
    {
        let claude_running = Cell::new(true);
        self.apply_with_guard_observed_inner(
            provider_id,
            model,
            guard_check,
            &mut |_| {},
            &claude_running,
        )
    }

    fn apply_with_guard_observed_inner<F>(
        &mut self,
        provider_id: u64,
        model: &str,
        guard_check: &mut F,
        observer: &mut dyn FnMut(ApplyStage),
        claude_running: &Cell<bool>,
    ) -> Result<ApplyOutcome, ApplyError>
    where
        F: FnMut() -> Result<(), String>,
    {
        observer(ApplyStage::CheckingSession);
        if self.data.pending.is_some() {
            return Err(PENDING_BLOCKED_MESSAGE.into());
        }

        let provider = match self.data.provider(provider_id) {
            Some(provider) => provider.clone(),
            None => return Err("找不到所选的供应商".into()),
        };
        let model = model.trim();
        if model.is_empty() {
            return Err("请选择要应用的模型".into());
        }
        if !provider.models.iter().any(|candidate| candidate == model) {
            return Err("所选模型不在该供应商的模型列表中".into());
        }

        // 第一次 guard：确认没有运行中的 Claude 会话、扫描结果可信。
        guard_check().map_err(ApplyError::guard)?;

        observer(ApplyStage::Preparing);
        let max_context_tokens = provider
            .model_context_windows
            .get(model)
            .copied()
            .or_else(|| crate::templates::bundled_context_window(&provider, model))
            .filter(|tokens| valid_context_window(*tokens));
        let remove_owned_context_value = self
            .data
            .last_record()
            .and_then(|record| record.changes.iter().find(|c| c.env_key == MAX_CONTEXT_TOKENS_KEY))
            .and_then(|change| change.after.clone());
        // Vendor-reported output metadata wins; otherwise consult the bundled snapshot. Only
        // a valid, verified value is written, clamped to Claude Code's cap for unknown IDs.
        let max_output_tokens = provider
            .model_output_tokens
            .get(model)
            .copied()
            .or_else(|| crate::templates::bundled_output_limit(&provider, model))
            .and_then(effective_claude_output_limit);
        let remove_owned_output_value = self
            .data
            .last_record()
            .and_then(|record| record.changes.iter().find(|c| c.env_key == MAX_OUTPUT_TOKENS_KEY))
            .and_then(|change| change.after.clone());
        let target = ApplyTarget {
            base_url: provider.base_url.clone(),
            auth: provider.auth,
            api_key: provider.api_key.clone(),
            model: model.to_string(),
            max_context_tokens,
            remove_owned_context_value,
            max_output_tokens,
            remove_owned_output_value,
        };
        // A running (idle) Claude Code process hot-merges settings and may miss immediate
        // deletions, so only that case writes `""` tombstones and performs the delayed sweep.
        let mut plan = if claude_running.get() {
            settings::plan_apply_with_tombstones(&self.settings_path, &target)?
        } else {
            settings::plan_apply(&self.settings_path, &target)?
        };
        if plan.changes.is_empty() {
            self.log_line(
                "INFO",
                &format!(
                    "apply 无需切换：当前配置已是目标（provider_id={provider_id} model={model}）"
                ),
            );
            return Ok(ApplyOutcome {
                already_active: true,
                record: None,
                key_trust: KeyTrustOutcome::NotAttempted,
            });
        }

        let record = SwitchRecord {
            created_at: crate::log::local_timestamp(),
            provider_id,
            provider_name: provider.name.clone(),
            model: model.to_string(),
            changes: plan.changes.clone(),
        };

        // 写前日志：先把 pending 落进加密库；失败则 Claude 完全未改。
        let mut pending_data = self.data.clone();
        pending_data.pending = Some(PendingOperation::Apply {
            record: record.clone(),
        });
        if let Err(err) = self.vault.save(&pending_data) {
            self.log_line(
                "ERROR",
                &format!("apply 写前日志保存失败，已取消（provider_id={provider_id}）"),
            );
            return Err(format!("无法保存切换写前日志，已取消切换：{err}").into());
        }
        self.data = pending_data;
        self.log_line(
            "INFO",
            &format!(
                "apply 已写入写前日志：provider_id={provider_id} name={} model={model} changes=[{}]",
                provider.name,
                change_key_list(&record.changes)
            ),
        );

        // 第二次 guard：防止在写前日志落盘期间新启动了 Claude。
        observer(ApplyStage::RecheckingSession);
        if let Err(err) = guard_check() {
            let cleanup = self.clear_pending_and_save();
            self.log_line(
                "WARN",
                &format!("apply 第二次 guard 未通过，已取消（provider_id={provider_id}）"),
            );
            return Err(ApplyError::guard(join_cleanup_error(err, cleanup)));
        }
        // A Claude process may have started (idle) between the first guard and here. The
        // original plan was built for direct deletion, so rebuild it in tombstone mode before
        // touching the file; the logical record is unchanged.
        if claude_running.get()
            && plan.tombstones.is_empty()
            && plan.changes.iter().any(|change| change.after.is_none())
        {
            match settings::plan_apply_with_tombstones(&self.settings_path, &target) {
                Ok(tombstoned) => plan = tombstoned,
                Err(err) => {
                    let cleanup = self.clear_pending_and_save();
                    self.log_line(
                        "ERROR",
                        &format!("apply 第二次 guard 后重新规划墓碑失败（provider_id={provider_id}）"),
                    );
                    let message = format!("无法为运行中的 Claude 规划安全清理：{err}");
                    return Err(join_cleanup_error(message, cleanup).into());
                }
            }
        }

        // 真正写 Claude 配置。失败则清 pending（保存失败也如实说明）。
        observer(ApplyStage::Writing);
        if let Err(err) = settings::apply_plan(&plan) {
            let cleanup = self.clear_pending_and_save();
            self.log_line(
                "ERROR",
                &format!("apply 写入 Claude 配置失败（provider_id={provider_id}）"),
            );
            let message = format!("写入 Claude 配置失败：{err}");
            return Err(join_cleanup_error(message, cleanup).into());
        }

        // 成功写入 settings.json 后，best-effort 预批准 Claude Code 的 Key 信任；
        // 任何失败都只记脱敏告警，不影响本次切换或回滚。
        let key_trust = match settings::approve_claude_api_key(
            &self.claude_config_path,
            target.api_key.trim(),
        ) {
            Ok(settings::KeyTrustResult::Approved) => {
                self.log_line(
                    "INFO",
                    &format!(
                        "已预批准 Claude Code API Key（信任文件：{}）",
                        self.claude_config_path.display()
                    ),
                );
                KeyTrustOutcome::Approved
            }
            Ok(settings::KeyTrustResult::AlreadyApproved) => KeyTrustOutcome::AlreadyApproved,
            Ok(settings::KeyTrustResult::SkippedShortKey) => {
                self.log_line(
                    "INFO",
                    "API Key 少于 20 个字符，已跳过 Claude Code 信任预批准",
                );
                KeyTrustOutcome::SkippedShortKey
            }
            Err(reason) => {
                self.log_line(
                    "WARN",
                    &format!(
                        "apply 已写 Claude 配置，但预批准 Claude Code API Key 失败（信任文件：{}）：{reason}",
                        self.claude_config_path.display()
                    ),
                );
                KeyTrustOutcome::Failed(reason)
            }
        };

        // 成功：推进 history、清 pending，再保存本地库。
        observer(ApplyStage::Finalizing);
        let mut finalized = self.data.clone();
        finalized.push_record(record.clone());
        finalized.pending = None;
        queue_tombstones(&mut finalized, &plan.tombstones, self.tombstone_grace);
        if let Err(err) = self.vault.save(&finalized) {
            // 磁盘仍是 pending 状态，内存也保持 pending，阻止继续写入。
            self.log_line(
                "ERROR",
                &format!("apply 已写 Claude，但本地历史保存失败（provider_id={provider_id}）"),
            );
            return Err(format!(
                "Claude 配置已更新，但本地历史保存失败，请重启应用核对状态：{err}"
            )
            .into());
        }
        self.data = finalized;
        self.log_line(
            "INFO",
            &format!(
                "apply 成功：provider_id={provider_id} name={} model={model} changes=[{}]",
                provider.name,
                change_key_list(&record.changes)
            ),
        );
        self.settle_tombstones();
        Ok(ApplyOutcome {
            already_active: false,
            record: Some(record),
            key_trust,
        })
    }

    /// 撤销最近一次成功切换，恢复到切换前的配置。
    ///
    /// 生产入口：两次 guard 都调用真实 `guard::find_running_claude()`（含官方会话状态探测）。
    pub fn undo_last(&mut self) -> Result<SwitchRecord, String> {
        let claude_running = Cell::new(false);
        let mut guard_check = || real_guard_check_capturing(&claude_running);
        self.undo_last_with_guard_inner(&mut guard_check, &claude_running)
    }

    /// 与 `undo_last` 相同，但接受可注入的 guard 判断（仅用于测试）。
    #[cfg(test)]
    pub(crate) fn undo_last_with_guard<F>(&mut self, guard_check: &mut F) -> Result<SwitchRecord, String>
    where
        F: FnMut() -> Result<(), String>,
    {
        let claude_running = Cell::new(false);
        self.undo_last_with_guard_inner(guard_check, &claude_running)
    }

    #[cfg(test)]
    pub(crate) fn undo_last_with_guard_running<F>(
        &mut self,
        guard_check: &mut F,
    ) -> Result<SwitchRecord, String>
    where
        F: FnMut() -> Result<(), String>,
    {
        let claude_running = Cell::new(true);
        self.undo_last_with_guard_inner(guard_check, &claude_running)
    }

    fn undo_last_with_guard_inner<F>(
        &mut self,
        guard_check: &mut F,
        claude_running: &Cell<bool>,
    ) -> Result<SwitchRecord, String>
    where
        F: FnMut() -> Result<(), String>,
    {
        if self.data.pending.is_some() {
            return Err(PENDING_BLOCKED_MESSAGE.to_string());
        }
        let record = match self.data.last_record() {
            Some(record) => record.clone(),
            None => return Err("没有可撤销的切换".to_string()),
        };

        guard_check()?;
        let mut plan = if claude_running.get() {
            settings::plan_rollback_with_tombstones(&self.settings_path, &record)?
        } else {
            settings::plan_rollback(&self.settings_path, &record)?
        };

        let mut pending_data = self.data.clone();
        pending_data.pending = Some(PendingOperation::Undo {
            record: record.clone(),
        });
        if let Err(err) = self.vault.save(&pending_data) {
            self.log_line(
                "ERROR",
                &format!("undo 写前日志保存失败，已取消（provider_id={}）", record.provider_id),
            );
            return Err(format!("无法保存撤销写前日志，已取消撤销：{err}"));
        }
        self.data = pending_data;
        self.log_line(
            "INFO",
            &format!(
                "undo 已写入写前日志：provider_id={} name={} model={} changes=[{}]",
                record.provider_id,
                record.provider_name,
                record.model,
                change_key_list(&record.changes)
            ),
        );

        if let Err(err) = guard_check() {
            let cleanup = self.clear_pending_and_save();
            self.log_line(
                "WARN",
                &format!("undo 第二次 guard 未通过，已取消（provider_id={}）", record.provider_id),
            );
            return Err(join_cleanup_error(err, cleanup));
        }
        // A newly started idle Claude process may have loaded the pre-apply config before
        // our write; rebuild an offline plan with tombstones for keys undo would newly remove.
        if claude_running.get()
            && plan.tombstones.is_empty()
            && record.changes.iter().any(|change| change.before.is_none())
        {
            match settings::plan_rollback_with_tombstones(&self.settings_path, &record) {
                Ok(tombstoned) => plan = tombstoned,
                Err(err) => {
                    let cleanup = self.clear_pending_and_save();
                    self.log_line(
                        "ERROR",
                        &format!("undo 第二次 guard 后重新规划墓碑失败（provider_id={}）", record.provider_id),
                    );
                    return Err(join_cleanup_error(format!("无法为运行中的 Claude 规划安全恢复：{err}"), cleanup));
                }
            }
        }

        if let Err(err) = settings::apply_plan(&plan) {
            let cleanup = self.clear_pending_and_save();
            self.log_line(
                "ERROR",
                &format!("undo 恢复 Claude 配置失败（provider_id={}）", record.provider_id),
            );
            let message = format!("恢复 Claude 配置失败：{err}");
            return Err(join_cleanup_error(message, cleanup));
        }

        let mut finalized = self.data.clone();
        let popped = finalized.pop_record();
        if !popped
            .as_ref()
            .map(|last| records_match(last, &record))
            .unwrap_or(false)
        {
            // 理论不可达（&mut self，无并发）。此时 Claude 已恢复，保留 pending 阻止写入。
            return Err(
                "Claude 配置已恢复，但无法确认本地历史记录，请重启应用核对状态".to_string(),
            );
        }
        finalized.pending = None;
        queue_tombstones(&mut finalized, &plan.tombstones, self.tombstone_grace);
        if let Err(err) = self.vault.save(&finalized) {
            self.log_line(
                "ERROR",
                &format!("undo 已恢复 Claude，但本地历史保存失败（provider_id={}）", record.provider_id),
            );
            return Err(format!(
                "Claude 配置已恢复，但本地历史保存失败，请重启应用核对状态：{err}"
            ));
        }
        self.data = finalized;
        self.log_line(
            "INFO",
            &format!(
                "undo 成功：provider_id={} name={} model={} changes=[{}]",
                record.provider_id,
                record.provider_name,
                record.model,
                change_key_list(&record.changes)
            ),
        );
        self.settle_tombstones();
        Ok(record)
    }

    /// Wait out the persisted grace period, then remove only placeholders that are still `""`.
    /// Runs only when this operation actually wrote tombstones, on the caller's worker thread.
    fn settle_tombstones(&mut self) {
        if self.data.tombstones.is_empty() {
            return;
        }
        let now = unix_time_ms();
        let expiry = self
            .data
            .tombstones
            .iter()
            .map(|t| t.expires_at_ms)
            .max()
            .unwrap_or(now);
        if expiry > now {
            std::thread::sleep(Duration::from_millis(expiry - now));
        }
        let keys: Vec<String> = self.data.tombstones.iter().map(|t| t.env_key.clone()).collect();
        let mut last_err = String::new();
        for attempt in 0..3 {
            match settings::finish_tombstones(&self.settings_path, &keys) {
                Ok(completed) => {
                    let mut next = self.data.clone();
                    next.tombstones.retain(|t| !completed.iter().any(|key| key == &t.env_key));
                    match self.vault.save(&next) {
                        Ok(()) => self.data = next,
                        Err(err) => {
                            // Settings are already clean; the persisted tombstones are harmless
                            // and a later startup will observe the keys absent and drop them.
                            last_err = format!("保存墓碑清理状态失败：{err}");
                            break;
                        }
                    }
                    self.log_line(
                        "INFO",
                        &format!("环境变量占位已条件清理：keys=[{}]", keys.join(",")),
                    );
                    return;
                }
                Err(err) => {
                    last_err = err;
                    if attempt < 2 {
                        std::thread::sleep(Duration::from_millis(80));
                    }
                }
            }
        }
        self.log_line(
            "WARN",
            &format!("环境变量占位暂未清理，将在下次启动或操作时重试：{last_err}"),
        );
        let notice = "部分环境变量暂留为空字符串占位，稍后将自动清理；若持续失败请重启应用".to_string();
        if !self.notices.contains(&notice) {
            self.notices.push(notice);
        }
    }

    /// Fresh live values of the four injectable settings plus this vault's ownership
    /// metadata. Never writes and never logs the file contents.
    pub fn inspect_injector(&self) -> Result<crate::inject::InjectorInspection, String> {
        let values = settings::inspect_injector(&self.settings_path)?;
        Ok(crate::inject::InjectorInspection { values, meta: self.data.injector.clone() })
    }

    pub fn injector_pending(&self) -> bool {
        matches!(
            self.data.pending,
            Some(PendingOperation::InjectorApply { .. }) | Some(PendingOperation::InjectorRestore { .. })
        )
    }

    /// Explicit, reversible injection of the closed preset set. The same session guard,
    /// encrypted write-ahead log, atomic replacement and recovery rules as provider writes
    /// apply. Provider history and all unrelated settings bytes are left untouched.
    ///
    /// Production entry points call the real session guard twice. Tests use the injected
    /// guard variant below with temporary files only.
    pub fn update_injector(
        &mut self,
        selections: &[(crate::inject::InjectorField, Option<String>)],
        allow_takeover: bool,
        allow_bypass: bool,
    ) -> Result<Vec<crate::inject::InjectorField>, String> {
        let mut guard_check = real_guard_check;
        self.update_injector_with_guard(selections, allow_takeover, allow_bypass, &mut guard_check)
    }

    pub(crate) fn update_injector_with_guard<F>(
        &mut self,
        selections: &[(crate::inject::InjectorField, Option<String>)],
        allow_takeover: bool,
        allow_bypass: bool,
        guard_check: &mut F,
    ) -> Result<Vec<crate::inject::InjectorField>, String>
    where
        F: FnMut() -> Result<(), String>,
    {
        if self.data.pending.is_some() {
            return Err(PENDING_BLOCKED_MESSAGE.to_string());
        }
        guard_check()?;
        let plan = settings::plan_injector(
            &self.settings_path,
            &self.data.injector,
            selections,
            allow_takeover,
            allow_bypass,
        )?;
        let changed: Vec<_> = plan.changes.iter().map(|c| c.field).collect();
        if plan.original == plan.replacement {
            // Metadata-only transition (for example restoring a field whose captured original
            // already equals the live value). No Claude settings byte is written.
            if plan.next_meta != self.data.injector {
                let mut next = self.data.clone();
                next.injector = plan.next_meta.clone();
                self.vault.save(&next).map_err(|err| format!("保存注入记录失败：{err}"))?;
                self.data = next;
            }
            return Ok(changed);
        }

        let restore_only = selections.iter().all(|(_, value)| value.is_none());
        let record = crate::inject::InjectorRecord {
            created_at: crate::log::local_timestamp(),
            changes: plan.changes.clone(),
        };
        let pending_op = if restore_only {
            PendingOperation::InjectorRestore { record: record.clone(), next_meta: plan.next_meta.clone() }
        } else {
            PendingOperation::InjectorApply { record: record.clone(), next_meta: plan.next_meta.clone() }
        };
        let mut pending_data = self.data.clone();
        pending_data.pending = Some(pending_op);
        if let Err(err) = self.vault.save(&pending_data) {
            self.log_line("ERROR", "配置注入写前日志保存失败，已取消");
            return Err(format!("无法保存配置注入写前日志，已取消：{err}"));
        }
        self.data = pending_data;

        if let Err(err) = guard_check() {
            let cleanup = self.clear_pending_and_save();
            self.log_line("WARN", "配置注入第二次会话检查未通过，已取消");
            return Err(join_cleanup_error(err, cleanup));
        }
        if let Err(err) = settings::apply_injector_plan(&plan) {
            let cleanup = self.clear_pending_and_save();
            self.log_line("ERROR", "配置注入写入 Claude 配置失败");
            return Err(join_cleanup_error(format!("写入 Claude 配置失败：{err}"), cleanup));
        }

        let mut finalized = self.data.clone();
        finalized.injector = plan.next_meta.clone();
        finalized.pending = None;
        if let Err(err) = self.vault.save(&finalized) {
            self.log_line("ERROR", "配置注入已写 Claude，但本地记录保存失败");
            return Err(format!(
                "Claude 配置已更新，但本地注入记录保存失败，请重启应用核对状态：{err}"
            ));
        }
        self.data = finalized;
        let fields: Vec<&str> = changed.iter().map(|f| f.id()).collect();
        self.log_line("INFO", &format!("配置注入完成：fields=[{}]", fields.join(",")));
        Ok(changed)
    }

    /// 清 pending 并保存；成功才替换内存。失败时内存仍保持 pending，阻止继续写入。
    fn clear_pending_and_save(&mut self) -> Result<(), String> {
        let mut cleared = self.data.clone();
        cleared.pending = None;
        self.vault.save(&cleared)?;
        self.data = cleared;
        Ok(())
    }
}

/// 注入路径时从 settings.json 推导信任文件位置，避免测试/复用入口触碰真实用户目录。
fn derived_claude_config_path(settings_path: &Path) -> PathBuf {
    let parent = settings_path.parent().unwrap_or_else(|| Path::new(""));
    if parent.file_name() == Some(std::ffi::OsStr::new(".claude")) {
        if let Some(root) = parent.parent() {
            return root.join(".claude.json");
        }
    }
    parent.join(".claude.json")
}

/// 真实环境的 guard 判断（生产入口使用）。Only a completely idle report is accepted; when
/// that report also saw live Claude processes, remember it so deletions use hot-unset
/// tombstones. Busy/unknown reports keep the flag false and are rejected as before.
fn real_guard_check_capturing(claude_running: &Cell<bool>) -> Result<(), String> {
    let report = guard::find_running_claude();
    let verdict = guard_check_from_report(&report);
    if verdict.is_ok() && !report.processes.is_empty() {
        claude_running.set(true);
    }
    verdict
}

/// Guard used by the injector's own transactional paths (they never use provider tombstones).
fn real_guard_check() -> Result<(), String> {
    guard_check_from_report(&guard::find_running_claude())
}

fn unix_time_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|elapsed| u64::try_from(elapsed.as_millis()).unwrap_or(u64::MAX))
        .unwrap_or(0)
}

/// Persist placeholders before waiting: the expiry is saved together with the finalized
/// history so a crash mid-grace resumes cleanup instead of stranding `""` in settings.
fn queue_tombstones(data: &mut AppData, keys: &[String], grace: Duration) {
    if keys.is_empty() {
        return;
    }
    let grace_ms = u64::try_from(grace.as_millis()).unwrap_or(u64::MAX);
    let expires_at_ms = unix_time_ms().saturating_add(grace_ms);
    for key in keys {
        if !is_hot_unset_key(key) {
            continue;
        }
        if let Some(existing) = data.tombstones.iter_mut().find(|t| t.env_key == *key) {
            existing.expires_at_ms = existing.expires_at_ms.max(expires_at_ms);
        } else {
            data.tombstones.push(Tombstone {
                env_key: key.clone(),
                expires_at_ms,
            });
        }
    }
}

/// best-effort 业务日志：没有注入日志目录时静默跳过，绝不回落到真实用户目录。
fn log_to_path(path: Option<&Path>, level: &str, message: &str) {
    if let Some(path) = path {
        let _ = crate::log::log_to_file(path, level, message);
    }
}

/// 把 `GuardReport` 映射为是否允许写入的中文判断（纯函数，可测试）。
fn guard_check_from_report(report: &guard::GuardReport) -> Result<(), String> {
    use guard::SessionActivity;
    match report.activity {
        SessionActivity::Idle => Ok(()),
        SessionActivity::Busy => {
            let mut pids: Vec<u32> = report
                .sessions
                .iter()
                .filter(|session| session.activity == SessionActivity::Busy)
                .map(|session| session.pid)
                .collect();
            if pids.is_empty() {
                pids = report.processes.iter().map(|process| process.pid).collect();
            }
            pids.sort_unstable();
            pids.dedup();
            let pids = pids
                .iter()
                .map(u32::to_string)
                .collect::<Vec<_>>()
                .join(", ");
            Err(format!(
                "检测到 Claude 会话正在回复或执行任务（PID {pids}），请等当前回复结束后再切换或撤销"
            ))
        }
        SessionActivity::Unknown => {
            let detail = if report.warnings.is_empty() {
                "请先刷新状态；若仍失败，请结束相关 Claude 会话后再切换或撤销".to_string()
            } else {
                report.warnings.join("；")
            };
            Err(format!("无法确认 Claude 会话是否空闲，已取消写入：{detail}"))
        }
    }
}

/// 在错误文案后追加清理 pending 失败的信息（若有）。
fn join_cleanup_error(message: String, cleanup: Result<(), String>) -> String {
    match cleanup {
        Ok(()) => message,
        Err(err) => format!("{message}；清理未完成的切换记录也失败：{err}"),
    }
}

fn change_key_list(changes: &[crate::model::FieldChange]) -> String {
    changes
        .iter()
        .map(|change| change.env_key.as_str())
        .collect::<Vec<_>>()
        .join(",")
}

/// 比较两条切换记录是否表示同一次操作（用于 Undo Before 恢复时校验 history 最后一条）。
fn records_match(left: &SwitchRecord, right: &SwitchRecord) -> bool {
    if left.created_at != right.created_at
        || left.provider_id != right.provider_id
        || left.provider_name != right.provider_name
        || left.model != right.model
        || left.changes.len() != right.changes.len()
    {
        return false;
    }
    left.changes.iter().zip(right.changes.iter()).all(|(a, b)| {
        a.env_key == b.env_key && a.before == b.before && a.after == b.after
    })
}

/// 启动时恢复未完成的写前日志。
///
/// 只根据 `settings::locate_record` 的实际状态推进；无法确认（Mixed / Err）时保留
/// pending、绝不伪造历史记录，并给出醒目警告，后续写入一律被 `pending` 拒绝。
fn recover_pending(
    settings_path: &Path,
    vault: &Vault,
    data: &mut AppData,
    notices: &mut Vec<String>,
    log_path: Option<&Path>,
    tombstone_grace: Duration,
) -> Result<(), String> {
    let log = |level: &str, message: &str| {
        log_to_path(log_path, level, message);
    };
    let Some(pending) = data.pending.clone() else {
        return Ok(());
    };
    let save_after_recovery = |data: &AppData| -> Result<(), String> {
        vault
            .save(data)
            .map_err(|err| format!("保存本地数据失败：{err}"))
    };

    // Injector writes carry their own recovery metadata and never alter provider history.
    if let PendingOperation::InjectorApply { record, next_meta }
    | PendingOperation::InjectorRestore { record, next_meta } = &pending
    {
        match settings::locate_injector(settings_path, &record.changes) {
            Ok(ChangePosition::After) => {
                data.injector = next_meta.clone();
                data.pending = None;
                notices.push("已核对并恢复上次完成的配置注入记录".to_string());
                save_after_recovery(data)?;
                log("INFO", "启动恢复：已核对并恢复上次完成的配置注入记录");
            }
            Ok(ChangePosition::Before) => {
                data.pending = None;
                notices.push("上次配置注入/恢复未写入 Claude 配置，已清理未完成记录".to_string());
                save_after_recovery(data)?;
                log("INFO", "启动恢复：上次配置注入未写入 Claude 配置，已清理未完成记录");
            }
            Ok(ChangePosition::Mixed) | Err(_) => {
                notices.push(format!(
                    "警告：上次配置注入/恢复状态无法确认，{PENDING_BLOCKED_MESSAGE}"
                ));
                log("WARN", "启动恢复：配置注入状态为 Mixed 或无法读取，保留 pending");
            }
        }
        return Ok(());
    }

    let Some(record) = pending.record().cloned() else {
        return Ok(());
    };
    let located = settings::locate_record(settings_path, &record.changes);

    match pending {
        PendingOperation::Apply { .. } => match located {
            Ok(ChangePosition::After) => {
                // The settings already contain the new state. If it still holds `""`
                // placeholders, persist their grace period so construction can sweep them.
                let candidates: Vec<String> = record
                    .changes
                    .iter()
                    .filter(|change| change.after.is_none() && is_hot_unset_key(&change.env_key))
                    .map(|change| change.env_key.clone())
                    .collect();
                // If the live file cannot be re-read after a successful locate, track every
                // candidate rather than losing a possibly-still-present placeholder. Sweeping
                // an already-absent key is a harmless no-op.
                let active = settings::empty_hot_env_keys(settings_path, &candidates)
                    .unwrap_or_else(|_| candidates.clone());
                queue_tombstones(data, &active, tombstone_grace);
                data.push_record(record);
                data.pending = None;
                notices.push("已恢复上次已完成的切换记录".to_string());
                save_after_recovery(data)?;
                log("INFO", "启动恢复：已恢复上次已完成的切换记录");
            }
            Ok(ChangePosition::Before) => {
                data.pending = None;
                notices.push("上次切换未写入 Claude 配置，已清理未完成记录".to_string());
                save_after_recovery(data)?;
                log("INFO", "启动恢复：上次切换未写入 Claude 配置，已清理未完成记录");
            }
            Ok(ChangePosition::Mixed) | Err(_) => {
                notices.push(format!(
                    "警告：上次切换状态无法确认，{PENDING_BLOCKED_MESSAGE}"
                ));
                log("WARN", "启动恢复：上次切换状态为 Mixed 或无法读取，保留 pending");
            }
        },
        PendingOperation::Undo { .. } => match located {
            Ok(ChangePosition::Before) => {
                let matches_last = data
                    .last_record()
                    .map(|last| records_match(last, &record))
                    .unwrap_or(false);
                if matches_last {
                    let candidates: Vec<String> = record
                        .changes
                        .iter()
                        .filter(|change| change.before.is_none() && is_hot_unset_key(&change.env_key))
                        .map(|change| change.env_key.clone())
                        .collect();
                    // If the live file cannot be re-read after a successful locate, track every
                    // candidate rather than losing a possibly-still-present placeholder. Sweeping
                    // an already-absent key is a harmless no-op.
                    let active = settings::empty_hot_env_keys(settings_path, &candidates)
                        .unwrap_or_else(|_| candidates.clone());
                    queue_tombstones(data, &active, tombstone_grace);
                    data.pop_record();
                    data.pending = None;
                    notices.push("已恢复上次已完成的撤销记录".to_string());
                    save_after_recovery(data)?;
                    log("INFO", "启动恢复：已恢复上次已完成的撤销记录");
                } else {
                    notices.push(format!(
                        "警告：上次撤销的历史记录不一致，{PENDING_BLOCKED_MESSAGE}"
                    ));
                    log("WARN", "启动恢复：Undo Before 但 history 最后一条不符，保留 pending");
                }
            }
            Ok(ChangePosition::After) => {
                data.pending = None;
                notices.push("上次撤销未写入 Claude 配置，已清理未完成记录".to_string());
                save_after_recovery(data)?;
                log("INFO", "启动恢复：上次撤销未写入 Claude 配置，已清理未完成记录");
            }
            Ok(ChangePosition::Mixed) | Err(_) => {
                notices.push(format!(
                    "警告：上次撤销状态无法确认，{PENDING_BLOCKED_MESSAGE}"
                ));
                log("WARN", "启动恢复：上次撤销状态为 Mixed 或无法读取，保留 pending");
            }
        },
        // Handled above and returned before provider history recovery.
        PendingOperation::InjectorApply { .. } | PendingOperation::InjectorRestore { .. } => {}
    }
    Ok(())
}

/// 自动导入的准入判断：合法 BaseURL + 主模型非空 + AUTH_TOKEN / API_KEY 恰有一个非空。
/// 双认证键有歧义时只在 notices 提醒，不导入。
fn auto_import_draft(
    inspection: &SettingsInspection,
    notices: &mut Vec<String>,
) -> Option<ProviderDraft> {
    let detected = inspection.detected.as_ref()?;

    let base_url = match detected.base_url.as_deref() {
        Some(raw) => match normalize_base_url(raw) {
            Ok(normalized) => normalized,
            Err(_) => return None,
        },
        None => return None,
    };
    let primary = match detected.primary_model.as_deref().map(str::trim) {
        Some(value) if !value.is_empty() => value,
        _ => return None,
    };

    let token = detected
        .auth_token
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty());
    let api_key = detected
        .api_key
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty());

    let (auth, secret) = match (token, api_key) {
        (Some(_), Some(_)) => {
            notices.push(
                "检测到 ANTHROPIC_AUTH_TOKEN 与 ANTHROPIC_API_KEY 同时存在，认证方式不明确，未自动导入当前 Claude 配置；请手动新增供应商。"
                    .to_string(),
            );
            return None;
        }
        (None, None) => return None,
        (Some(token), None) => (AuthMode::Bearer, token),
        (None, Some(key)) => (AuthMode::ApiKey, key),
    };

    let mut models = Vec::new();
    models.push(primary.to_string());
    for slot in &detected.slot_models {
        let value = slot.value.trim();
        if value.is_empty() {
            continue;
        }
        if !models.iter().any(|existing| existing == value) {
            models.push(value.to_string());
        }
    }

    Some(ProviderDraft {
        name: AUTO_IMPORT_NAME.to_string(),
        base_url: base_url.to_string(),
        models_url: String::new(),
        auth,
        api_key: secret.to_string(),
        models,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::guard::{AgentSession, ClaudeProcess, GuardReport, SessionActivity};
    use crate::model::{
        FieldChange, API_KEY_KEY, AUTH_TOKEN_KEY, BASE_URL_KEY, MAX_HISTORY, OPTIONAL_MODEL_SLOTS,
        PRIMARY_MODEL_KEY,
    };
    use crate::settings::{plan_apply, ApplyTarget};
    use std::cell::Cell;
    use std::fs;
    use std::sync::atomic::{AtomicU64, Ordering};

    static NEXT_TEMP_ID: AtomicU64 = AtomicU64::new(0);

    /// 自建临时目录：仅使用系统临时目录，Drop 时清理，不碰真实用户路径。
    struct TempEnv {
        dir: PathBuf,
        settings: PathBuf,
        vault: PathBuf,
    }

    impl TempEnv {
        fn new(tag: &str) -> Self {
            let id = NEXT_TEMP_ID.fetch_add(1, Ordering::Relaxed);
            let dir = std::env::temp_dir().join(format!(
                "claude-switch-service-test-{}-{}-{}",
                std::process::id(),
                tag,
                id
            ));
            let _ = fs::remove_dir_all(&dir);
            fs::create_dir_all(&dir).expect("create temp dir");
            Self {
                settings: dir.join("settings.json"),
                vault: dir.join("state.dat"),
                dir,
            }
        }

        fn write_settings(&self, json: &str) {
            fs::write(&self.settings, json).expect("write temp settings");
        }

        fn service(&self) -> AppService {
            AppService::with_paths(self.settings.clone(), self.vault.clone())
                .expect("service with temp paths")
        }
    }

    impl Drop for TempEnv {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.dir);
        }
    }

    const TEST_KEY: &str = "test-token-not-real-0123456789abcdef";
    const TEST_KEY_2: &str = "test-apikey-not-real-fedcba9876543210";
    const NEW_MODEL: &str = "claude-test-new-model";
    const OLD_MODEL: &str = "claude-test-old-model";

    fn draft(name: &str, base_url: &str, auth: AuthMode, key: &str, models: &[&str]) -> ProviderDraft {
        ProviderDraft {
            name: name.to_string(),
            base_url: base_url.to_string(),
            models_url: String::new(),
            auth,
            api_key: key.to_string(),
            models: models.iter().map(|model| model.to_string()).collect(),
        }
    }

    fn valid_single_auth_json() -> String {
        r#"{
  "env": {
    "ANTHROPIC_BASE_URL": "https://api.example.com/",
    "ANTHROPIC_AUTH_TOKEN": "test-token-not-real-0123456789abcdef",
    "ANTHROPIC_MODEL": "claude-test-sonnet",
    "ANTHROPIC_DEFAULT_OPUS_MODEL": "claude-test-opus",
    "ANTHROPIC_DEFAULT_SONNET_MODEL": "claude-test-sonnet"
  }
}"#
        .to_string()
    }

    fn initial_apply_json() -> String {
        format!(
            r#"{{
  "env": {{
    "ANTHROPIC_BASE_URL": "https://old.example.com",
    "ANTHROPIC_API_KEY": "test-old-apikey-not-real-000000000000",
    "ANTHROPIC_MODEL": "{OLD_MODEL}",
    "ANTHROPIC_DEFAULT_OPUS_MODEL": "old-opus",
    "ANTHROPIC_DEFAULT_SONNET_MODEL": "old-sonnet",
    "ANTHROPIC_DEFAULT_HAIKU_MODEL": "old-haiku",
    "CLAUDE_CODE_SUBAGENT_MODEL": "old-subagent"
  }}
}}"#
        )
    }

    fn bare_env_json() -> String {
        r#"{"env": {}}"#.to_string()
    }

    fn add_test_provider(svc: &mut AppService) -> u64 {
        svc.save_provider(
            None,
            draft(
                "测试供应商",
                "https://api.example.com",
                AuthMode::Bearer,
                TEST_KEY,
                &[NEW_MODEL, "claude-test-second-model"],
            ),
        )
        .expect("save test provider")
    }

    fn change_map(record: &SwitchRecord) -> std::collections::HashMap<String, &FieldChange> {
        record
            .changes
            .iter()
            .map(|change| (change.env_key.clone(), change))
            .collect()
    }

    // ------------------------------------------------------------------
    // 自动导入
    // ------------------------------------------------------------------

    #[test]
    fn empty_vault_auto_imports_valid_single_auth_config() {
        let env = TempEnv::new("auto-import");
        env.write_settings(&valid_single_auth_json());
        let svc = env.service();

        assert_eq!(svc.providers().len(), 1);
        let provider = &svc.providers()[0];
        assert_eq!(provider.name, "当前 Claude 配置");
        assert_eq!(provider.base_url, "https://api.example.com");
        assert_eq!(provider.auth, AuthMode::Bearer);
        assert_eq!(provider.api_key, TEST_KEY);
        assert_eq!(provider.models[0], "claude-test-sonnet");
        assert!(provider.models.contains(&"claude-test-opus".to_string()));
        assert_eq!(
            provider.models.iter().filter(|m| *m == "claude-test-sonnet").count(),
            1
        );
        assert!(!svc.pending());
        assert!(!svc.startup_notices().is_empty());

        let loaded = Vault::new(env.vault.clone()).load().expect("reload vault");
        assert_eq!(loaded.providers.len(), 1);
        assert_eq!(loaded.providers[0].name, "当前 Claude 配置");

        // 已有供应商时再次启动不重复导入。
        let svc2 = env.service();
        assert_eq!(svc2.providers().len(), 1);
    }

    #[test]
    fn injected_vault_routes_business_logs_next_to_injected_state_only() {
        let env = TempEnv::new("log-routing");
        env.write_settings(&valid_single_auth_json());
        let mut svc = env.service();
        add_test_provider(&mut svc);

        let log = env.dir.join("claude-switch.log");
        assert_eq!(svc.log_path.as_deref(), Some(log.as_path()));
        let text = fs::read_to_string(&log).expect("injected service log exists");
        assert!(text.contains("自动导入供应商"));
        assert!(text.contains("已保存供应商"));
        assert!(!text.contains(TEST_KEY), "Key 不得写入日志");
        assert!(!text.contains(TEST_KEY_2), "Key 不得写入日志");
    }

    #[test]
    fn auto_import_accepts_api_key_only_config() {
        let env = TempEnv::new("auto-import-apikey");
        env.write_settings(
            r#"{"env":{"ANTHROPIC_BASE_URL":"http://127.0.0.1:8080/","ANTHROPIC_API_KEY":"test-apikey-only-not-real-0123456789","ANTHROPIC_MODEL":"m1"}}"#,
        );
        let svc = env.service();
        assert_eq!(svc.providers().len(), 1);
        assert_eq!(svc.providers()[0].auth, AuthMode::ApiKey);
        assert_eq!(svc.providers()[0].base_url, "http://127.0.0.1:8080");
        assert_eq!(svc.providers()[0].models, vec!["m1".to_string()]);
    }

    #[test]
    fn double_auth_keys_are_not_auto_imported_and_notice_explains() {
        let env = TempEnv::new("double-auth");
        env.write_settings(
            r#"{
  "env": {
    "ANTHROPIC_BASE_URL": "https://api.example.com",
    "ANTHROPIC_AUTH_TOKEN": "test-token-not-real-0123456789abcdef",
    "ANTHROPIC_API_KEY": "test-apikey-not-real-fedcba9876543210",
    "ANTHROPIC_MODEL": "claude-test-sonnet"
  }
}"#,
        );
        let svc = env.service();
        assert!(svc.providers().is_empty());
        assert!(!env.vault.exists());
        assert!(
            svc.startup_notices()
                .iter()
                .any(|notice| notice.contains("同时存在") && notice.contains("未自动导入")),
            "notices={:?}",
            svc.startup_notices()
        );
    }

    #[test]
    fn missing_or_invalid_auto_import_inputs_do_not_import() {
        let env = TempEnv::new("no-auto-import");
        env.write_settings(r#"{"env":{"ANTHROPIC_MODEL":"m1"}}"#);
        let svc = env.service();
        assert!(svc.providers().is_empty());

        let env2 = TempEnv::new("bad-url-auto-import");
        env2.write_settings(
            r#"{"env":{"ANTHROPIC_BASE_URL":"ftp://bad","ANTHROPIC_AUTH_TOKEN":"test-token-not-real-0123456789abcdef","ANTHROPIC_MODEL":"m1"}}"#,
        );
        assert!(env2.service().providers().is_empty());
    }

    // ------------------------------------------------------------------
    // 供应商 CRUD
    // ------------------------------------------------------------------

    #[test]
    fn provider_crud_persists_and_reloads() {
        let env = TempEnv::new("crud");
        env.write_settings(&bare_env_json());
        let mut svc = env.service();
        assert!(svc.providers().is_empty());

        let id = svc
            .save_provider(
                None,
                draft(
                    " 测试供应商 ",
                    "https://api.example.com/",
                    AuthMode::Bearer,
                    TEST_KEY,
                    &[NEW_MODEL, "m2"],
                ),
            )
            .unwrap();
        assert_eq!(id, 1);
        assert_eq!(svc.provider(id).unwrap().name, "测试供应商");
        assert_eq!(svc.provider(id).unwrap().base_url, "https://api.example.com");

        let reloaded = Vault::new(env.vault.clone()).load().unwrap();
        assert_eq!(reloaded.providers.len(), 1);
        assert_eq!(reloaded.providers[0].name, "测试供应商");
        assert_eq!(reloaded.providers[0].api_key, TEST_KEY);

        svc.save_provider(
            Some(id),
            draft("改名", "https://api2.example.com", AuthMode::ApiKey, TEST_KEY_2, &["m3"]),
        )
        .unwrap();
        assert_eq!(svc.provider(id).unwrap().name, "改名");
        assert_eq!(svc.provider(id).unwrap().auth, AuthMode::ApiKey);
        let reloaded = Vault::new(env.vault.clone()).load().unwrap();
        assert_eq!(reloaded.providers[0].name, "改名");

        svc.delete_provider(id).unwrap();
        assert!(svc.provider(id).is_none());
        assert!(Vault::new(env.vault.clone()).load().unwrap().providers.is_empty());
        assert!(svc.delete_provider(id).is_err());
        assert!(svc.save_provider(Some(999), draft("x", "https://x.example.com", AuthMode::Bearer, TEST_KEY, &["m"])).is_err());
    }

    #[test]
    fn invalid_provider_save_leaves_memory_and_vault_unchanged() {
        let env = TempEnv::new("crud-invalid");
        env.write_settings(&bare_env_json());
        let mut svc = env.service();
        let id = add_test_provider(&mut svc);
        let before_mem: Vec<Provider> = svc.providers().to_vec();
        let before_bytes = fs::read(&env.vault).unwrap();

        let bad = draft("", "https://api.example.com", AuthMode::Bearer, TEST_KEY, &[NEW_MODEL]);
        assert!(svc.save_provider(None, bad).is_err());
        assert_eq!(svc.providers(), before_mem.as_slice());
        assert_eq!(fs::read(&env.vault).unwrap(), before_bytes);

        let bad_edit = draft("name", "not-a-url", AuthMode::Bearer, TEST_KEY, &[NEW_MODEL]);
        assert!(svc.save_provider(Some(id), bad_edit).is_err());
        assert_eq!(svc.providers(), before_mem.as_slice());
        assert_eq!(fs::read(&env.vault).unwrap(), before_bytes);
    }

    // ------------------------------------------------------------------
    // apply / undo 主流程（注入 fake guard）
    // ------------------------------------------------------------------

    #[test]
    fn apply_success_updates_fields_history_and_then_undo_restores() {
        let env = TempEnv::new("apply-undo");
        env.write_settings(&initial_apply_json());
        let mut svc = env.service();
        // initial_apply_json 只有一个 API_KEY，会被自动导入；再新增一个测试供应商。
        let id = add_test_provider(&mut svc);
        let expected_changes = settings::plan_apply(
            &env.settings,
            &ApplyTarget {
                base_url: "https://api.example.com".to_string(),
                auth: AuthMode::Bearer,
                api_key: TEST_KEY.to_string(),
                model: NEW_MODEL.to_string(),
                max_context_tokens: None,
                remove_owned_context_value: None,
                max_output_tokens: None,
                remove_owned_output_value: None,
            },
        )
        .unwrap()
        .changes;
        assert!(!expected_changes.is_empty());

        let calls = Cell::new(0u32);
        let mut guard = || -> Result<(), String> {
            calls.set(calls.get() + 1);
            Ok(())
        };
        let outcome = svc.apply_with_guard(id, NEW_MODEL, &mut guard).unwrap();
        assert_eq!(calls.get(), 2, "apply 必须走两次 guard");
        assert!(!outcome.already_active);
        let record = outcome.record.clone().expect("record");
        assert_eq!(record.provider_id, id);
        assert_eq!(record.provider_name, "测试供应商");
        assert_eq!(record.model, NEW_MODEL);
        assert_eq!(record.created_at.len(), 19);
        assert_eq!(&record.created_at[4..5], "-");
        assert_eq!(&record.created_at[10..11], " ");
        assert_eq!(&record.created_at[13..14], ":");
        assert_eq!(record.changes.len(), expected_changes.len());
        assert_eq!(
            record.changes.iter().map(|c| c.env_key.clone()).collect::<Vec<_>>(),
            expected_changes.iter().map(|c| c.env_key.clone()).collect::<Vec<_>>()
        );

        let map = change_map(&record);
        assert_eq!(map[BASE_URL_KEY].after.as_deref(), Some("https://api.example.com"));
        assert_eq!(map[AUTH_TOKEN_KEY].after.as_deref(), Some(TEST_KEY));
        assert_eq!(map[AUTH_TOKEN_KEY].before, None);
        assert_eq!(map[API_KEY_KEY].after, None);
        assert_eq!(map[PRIMARY_MODEL_KEY].after.as_deref(), Some(NEW_MODEL));
        for slot in &OPTIONAL_MODEL_SLOTS[..crate::model::PROACTIVE_MODEL_SLOT_COUNT] {
            assert_eq!(map[*slot].after.as_deref(), Some(NEW_MODEL), "slot {slot}");
        }
        assert!(!map.contains_key("ANTHROPIC_SMALL_FAST_MODEL"), "deprecated key must not be invented");

        // 磁盘上的 Claude 配置真的改了。
        let insp = svc.inspect_claude();
        let detected = insp.detected.expect("detected after apply");
        assert_eq!(detected.base_url.as_deref(), Some("https://api.example.com"));
        assert_eq!(detected.auth_token.as_deref(), Some(TEST_KEY));
        assert_eq!(detected.api_key, None);
        assert_eq!(detected.primary_model.as_deref(), Some(NEW_MODEL));

        assert!(svc.last_record().is_some());
        assert_eq!(svc.last_record().unwrap().model, NEW_MODEL);
        assert!(!svc.pending());

        // 重开服务，历史仍从加密库恢复。
        let reloaded_data = Vault::new(env.vault.clone()).load().unwrap();
        assert_eq!(reloaded_data.history.len(), 1);
        assert!(reloaded_data.pending.is_none());

        // 随后 undo：恢复切换前的值并弹出历史。
        let undo_calls = Cell::new(0u32);
        let mut guard2 = || -> Result<(), String> {
            undo_calls.set(undo_calls.get() + 1);
            Ok(())
        };
        let undone = svc.undo_last_with_guard(&mut guard2).unwrap();
        assert_eq!(undo_calls.get(), 2);
        assert_eq!(undone.model, NEW_MODEL);
        let after_undo = svc.inspect_claude().detected.expect("detected after undo");
        assert_eq!(after_undo.base_url.as_deref(), Some("https://old.example.com"));
        assert_eq!(after_undo.auth_token, None);
        assert_eq!(after_undo.api_key.as_deref(), Some("test-old-apikey-not-real-000000000000"));
        assert_eq!(after_undo.primary_model.as_deref(), Some(OLD_MODEL));
        assert!(svc.last_record().is_none());
        assert!(!svc.pending());
        assert_eq!(Vault::new(env.vault.clone()).load().unwrap().history.len(), 0);

        // 重复 undo：没有可撤销的切换。
        let mut ok_guard = || -> Result<(), String> { Ok(()) };
        let err = svc.undo_last_with_guard(&mut ok_guard).unwrap_err();
        assert!(err.contains("没有可撤销的切换"), "err={err}");
    }

    #[test]
    fn apply_with_models_url_writes_only_model_fields_and_never_model_list_endpoint() {
        let env = TempEnv::new("apply-models-url-isolation");
        env.write_settings(&format!(
            r#"{{
  "env": {{
    "ANTHROPIC_BASE_URL": "https://old.example.com",
    "ANTHROPIC_API_KEY": "test-old-apikey-not-real-000000000000",
    "ANTHROPIC_MODEL": "{OLD_MODEL}",
    "ANTHROPIC_DEFAULT_OPUS_MODEL": "old-opus",
    "ANTHROPIC_DEFAULT_SONNET_MODEL": "old-sonnet",
    "ANTHROPIC_DEFAULT_HAIKU_MODEL": "old-haiku",
    "CLAUDE_CODE_SUBAGENT_MODEL": "old-subagent"
  }},
  "theme": "dark",
  "permissions": {{"allow": ["Read"]}}
}}"#
        ));
        let mut svc = env.service();
        let mut gateway_draft = draft(
            "模型列表专用供应商",
            "https://gateway.example.invalid/anthropic",
            AuthMode::Bearer,
            TEST_KEY,
            &[NEW_MODEL],
        );
        gateway_draft.models_url = "https://gateway.example.invalid/openai/v1/models".to_string();
        let id = svc.save_provider(None, gateway_draft).expect("save gateway provider");
        let saved = svc.provider(id).expect("saved provider");
        assert_eq!(
            saved.models_url.as_deref(),
            Some("https://gateway.example.invalid/openai/v1")
        );

        let mut guard = || -> Result<(), String> { Ok(()) };
        let outcome = svc.apply_with_guard(id, NEW_MODEL, &mut guard).unwrap();
        assert!(!outcome.already_active);
        assert!(!svc.pending());

        let raw = fs::read_to_string(&env.settings).expect("read applied settings");
        assert!(!raw.contains("models_url"), "Claude 配置不得出现模型列表地址字段");
        assert!(!raw.contains("/openai/v1"), "Claude 配置不得出现模型列表端点");
        let actual: serde_json::Value = serde_json::from_str(&raw).expect("applied JSON");
        let expected = serde_json::json!({
            "env": {
                "ANTHROPIC_BASE_URL": "https://gateway.example.invalid/anthropic",
                "ANTHROPIC_AUTH_TOKEN": TEST_KEY,
                "ANTHROPIC_MODEL": NEW_MODEL,
                "ANTHROPIC_DEFAULT_OPUS_MODEL": NEW_MODEL,
                "ANTHROPIC_DEFAULT_SONNET_MODEL": NEW_MODEL,
                "ANTHROPIC_DEFAULT_HAIKU_MODEL": NEW_MODEL,
                "CLAUDE_CODE_SUBAGENT_MODEL": NEW_MODEL,
                "ANTHROPIC_DEFAULT_FABLE_MODEL": NEW_MODEL
            },
            "theme": "dark",
            "permissions": {"allow": ["Read"]}
        });
        assert_eq!(actual, expected, "只允许写入选定的模型相关字段，其他字段原样保留");
    }

    #[test]
    fn apply_when_already_active_is_noop_and_writes_no_history() {
        let env = TempEnv::new("already-active");
        env.write_settings(
            r#"{"env":{"ANTHROPIC_BASE_URL":"https://api.example.com","ANTHROPIC_AUTH_TOKEN":"test-token-not-real-0123456789abcdef","ANTHROPIC_MODEL":"claude-test-sonnet","ANTHROPIC_DEFAULT_OPUS_MODEL":"claude-test-sonnet","ANTHROPIC_DEFAULT_SONNET_MODEL":"claude-test-sonnet","ANTHROPIC_DEFAULT_HAIKU_MODEL":"claude-test-sonnet","CLAUDE_CODE_SUBAGENT_MODEL":"claude-test-sonnet","ANTHROPIC_DEFAULT_FABLE_MODEL":"claude-test-sonnet"}}"#,
        );
        let mut svc = env.service();
        let provider = svc.providers()[0].clone();
        let model = provider.models[0].clone();
        let before = fs::read(&env.settings).unwrap();

        let calls = Cell::new(0u32);
        let mut guard = || -> Result<(), String> {
            calls.set(calls.get() + 1);
            Ok(())
        };
        let outcome = svc.apply_with_guard(provider.id, &model, &mut guard).unwrap();
        assert!(outcome.already_active);
        assert!(outcome.record.is_none());
        assert_eq!(calls.get(), 1, "already_active 在第一次 guard + plan 后即返回");
        assert!(svc.last_record().is_none());
        assert!(!svc.pending());
        assert_eq!(fs::read(&env.settings).unwrap(), before);
    }

    #[test]
    fn apply_injects_saved_output_metadata_clamps_to_claude_cap_and_tracks_ownership() {
        let env = TempEnv::new("output-metadata");
        env.write_settings(&initial_apply_json());
        let mut svc = env.service();
        let id = svc
            .save_provider(
                None,
                draft(
                    "输出上限供应商",
                    "https://api.example.com",
                    AuthMode::Bearer,
                    TEST_KEY,
                    &["model-a", "model-b", "model-c"],
                ),
            )
            .unwrap();
        let mut contexts = std::collections::BTreeMap::new();
        contexts.insert("model-a".to_string(), 200_000u64);
        let mut outputs = std::collections::BTreeMap::new();
        outputs.insert("model-a".to_string(), 393_216u64);
        outputs.insert("model-b".to_string(), 64_000u64);
        svc.save_provider_with_metadata(
            Some(id),
            draft(
                "输出上限供应商",
                "https://api.example.com",
                AuthMode::Bearer,
                TEST_KEY,
                &["model-a", "model-b", "model-c"],
            ),
            Some(contexts),
            Some(outputs.clone()),
        )
        .unwrap();
        let persisted = svc.provider(id).unwrap();
        assert_eq!(persisted.model_context_windows.get("model-a"), Some(&200_000));
        assert_eq!(persisted.model_output_tokens, outputs);

        let read_env = || -> serde_json::Value {
            serde_json::from_slice::<serde_json::Value>(&fs::read(&env.settings).unwrap()).unwrap()["env"].clone()
        };
        let mut ok = || -> Result<(), String> { Ok(()) };
        let first = svc.apply_with_guard(id, "model-a", &mut ok).unwrap();
        let record_a = first.record.expect("record a");
        let output_a = record_a.changes.iter().find(|c| c.env_key == MAX_OUTPUT_TOKENS_KEY).unwrap();
        assert_eq!(output_a.before, None);
        assert_eq!(output_a.after.as_deref(), Some("128000"), "393216 is clamped to Claude Code's unknown-model cap");
        let first_env = read_env();
        assert_eq!(first_env[MAX_OUTPUT_TOKENS_KEY], "128000");
        assert_eq!(first_env["CLAUDE_CODE_MAX_CONTEXT_TOKENS"], "200000");

        // Switching to model-b overwrites with its own verified 64000 limit.
        svc.apply_with_guard(id, "model-b", &mut ok).unwrap();
        assert_eq!(read_env()[MAX_OUTPUT_TOKENS_KEY], "64000");
        let undone = svc.undo_last_with_guard(&mut ok).unwrap();
        assert_eq!(undone.model, "model-b");
        assert_eq!(read_env()[MAX_OUTPUT_TOKENS_KEY], "128000");

        // model-c has no verified output metadata. The stale 128000 was written by us and is
        // still live, so it is removed (directly when no Claude process is running).
        let third = svc.apply_with_guard(id, "model-c", &mut ok).unwrap();
        let record_c = third.record.expect("record c");
        assert!(record_c.changes.iter().any(|c| c.env_key == MAX_OUTPUT_TOKENS_KEY && c.before.as_deref() == Some("128000") && c.after.is_none()));
        assert!(read_env().get(MAX_OUTPUT_TOKENS_KEY).is_none());
        svc.undo_last_with_guard(&mut ok).unwrap();
        assert_eq!(read_env()[MAX_OUTPUT_TOKENS_KEY], "128000");

        // A manual edit to the output setting is not owned by the latest record and survives
        // a switch to a model without metadata.
        let mut edited: serde_json::Value = serde_json::from_slice(&fs::read(&env.settings).unwrap()).unwrap();
        edited["env"][MAX_OUTPUT_TOKENS_KEY] = serde_json::json!("77777");
        fs::write(&env.settings, serde_json::to_vec(&edited).unwrap()).unwrap();
        let fourth = svc.apply_with_guard(id, "model-c", &mut ok).unwrap();
        assert!(fourth.record.unwrap().changes.iter().all(|c| c.env_key != MAX_OUTPUT_TOKENS_KEY));
        assert_eq!(read_env()[MAX_OUTPUT_TOKENS_KEY], "77777");
    }

    #[test]
    fn bundled_metadata_injects_output_and_context_for_the_observed_unknown_deepseek_model() {
        let env = TempEnv::new("bundled-deepseek-metadata");
        env.write_settings(&initial_apply_json());
        let mut svc = env.service();
        // Even a custom gateway URL can use an unambiguous bundled ID. Its raw vendor output
        // ceilings (393216/384000) both clamp to 128000; catalog context windows agree on 1M.
        let model = "deepseek-v4.1-flash-1214";
        let id = svc
            .save_provider(
                None,
                draft(
                    "自定义网关",
                    "https://gateway.example.test/anthropic",
                    AuthMode::Bearer,
                    TEST_KEY,
                    &[model],
                ),
            )
            .unwrap();
        assert!(svc.provider(id).unwrap().model_output_tokens.is_empty());
        assert!(svc.provider(id).unwrap().model_context_windows.is_empty());
        let mut ok = || -> Result<(), String> { Ok(()) };
        let outcome = svc.apply_with_guard(id, model, &mut ok).unwrap();
        assert!(!outcome.already_active);
        let stored: serde_json::Value = serde_json::from_slice(&fs::read(&env.settings).unwrap()).unwrap();
        assert_eq!(stored["env"][PRIMARY_MODEL_KEY], model);
        assert_eq!(stored["env"][MAX_OUTPUT_TOKENS_KEY], "128000");
        assert_eq!(stored["env"]["CLAUDE_CODE_MAX_CONTEXT_TOKENS"], "1000000");
        let record = outcome.record.unwrap();
        assert!(record.changes.iter().any(|c| c.env_key == MAX_OUTPUT_TOKENS_KEY && c.after.as_deref() == Some("128000")));
    }

    #[test]
    fn running_apply_writes_tombstone_waits_then_preserves_user_replacement() {
        let env = TempEnv::new("service-tombstone-apply");
        env.write_settings(&initial_apply_json());
        let grace = Duration::from_millis(140);
        let mut svc = env.service();
        svc.tombstone_grace = grace;
        let id = add_test_provider(&mut svc);

        let settings_path = env.settings.clone();
        let (seen_tx, seen_rx) = std::sync::mpsc::channel();
        let editor = std::thread::spawn(move || {
            let deadline = std::time::Instant::now() + Duration::from_secs(3);
            loop {
                if let Ok(raw) = fs::read(&settings_path) {
                    if let Ok(mut value) = serde_json::from_slice::<serde_json::Value>(&raw) {
                        if value["env"][API_KEY_KEY].as_str() == Some("") {
                            // Simulate the user setting a real value during the grace period.
                            value["env"][API_KEY_KEY] = serde_json::json!("user-written-during-grace");
                            let _ = seen_tx.send(());
                            fs::write(&settings_path, serde_json::to_vec(&value).unwrap()).unwrap();
                            return true;
                        }
                    }
                }
                if std::time::Instant::now() >= deadline {
                    return false;
                }
                std::thread::sleep(Duration::from_millis(4));
            }
        });
        let started = std::time::Instant::now();
        let mut ok = || -> Result<(), String> { Ok(()) };
        let outcome = svc.apply_with_guard_running(id, NEW_MODEL, &mut ok).unwrap();
        let elapsed = started.elapsed();
        assert!(seen_rx.try_recv().is_ok(), "the running-session path must expose an empty-string tombstone during grace");
        assert!(editor.join().unwrap());
        assert!(elapsed >= grace - Duration::from_millis(15), "must wait out the grace period: {elapsed:?}");
        assert!(elapsed < Duration::from_secs(2), "shortened test grace must be honored: {elapsed:?}");
        assert!(!outcome.already_active);
        assert!(svc.data.tombstones.is_empty());
        assert!(!svc.pending());
        let final_env: serde_json::Value = serde_json::from_slice::<serde_json::Value>(&fs::read(&env.settings).unwrap()).unwrap()["env"].clone();
        assert_eq!(final_env[AUTH_TOKEN_KEY], TEST_KEY);
        assert_eq!(final_env[API_KEY_KEY], "user-written-during-grace", "conditional sweep must not delete a real replacement");
        assert_eq!(final_env[PRIMARY_MODEL_KEY], NEW_MODEL);
        assert_eq!(final_env["ANTHROPIC_DEFAULT_FABLE_MODEL"], NEW_MODEL);
        assert!(final_env.as_object().unwrap().values().all(|v| v.as_str() != Some("")));
        let reloaded = Vault::new(env.vault.clone()).load().unwrap();
        assert!(reloaded.tombstones.is_empty());
        assert!(reloaded.pending.is_none());
        assert_eq!(reloaded.history.len(), 1);
    }

    #[test]
    fn process_starting_between_the_two_guards_triggers_replan_with_tombstones() {
        let env = TempEnv::new("service-tombstone-second-guard");
        env.write_settings(&initial_apply_json());
        let grace = Duration::from_millis(120);
        let mut svc = env.service();
        svc.tombstone_grace = grace;
        let id = add_test_provider(&mut svc);
        let running = Cell::new(false);
        let calls = Cell::new(0u32);
        let mut guard = || -> Result<(), String> {
            calls.set(calls.get() + 1);
            // First guard: no Claude process. By the second guard an idle one has appeared.
            if calls.get() == 2 {
                running.set(true);
            }
            Ok(())
        };
        let started = std::time::Instant::now();
        let outcome = svc
            .apply_with_guard_observed_inner(id, NEW_MODEL, &mut guard, &mut |_| {}, &running)
            .unwrap();
        let elapsed = started.elapsed();
        assert_eq!(calls.get(), 2);
        assert!(!outcome.already_active);
        assert!(elapsed >= grace - Duration::from_millis(15), "replanned tombstones must be waited out: {elapsed:?}");
        assert!(svc.data.tombstones.is_empty());
        let stored: serde_json::Value = serde_json::from_slice(&fs::read(&env.settings).unwrap()).unwrap();
        assert!(stored["env"].get(API_KEY_KEY).is_none(), "placeholder must have been swept");
        assert_eq!(stored["env"][AUTH_TOKEN_KEY], TEST_KEY);
        assert!(stored["env"].as_object().unwrap().values().all(|v| v.as_str() != Some("")));
    }

    #[test]
    fn running_undo_tombstones_new_keys_then_sweeps_them_to_original_values() {
        let env = TempEnv::new("service-tombstone-undo");
        env.write_settings(&initial_apply_json());
        let grace = Duration::from_millis(140);
        let mut svc = env.service();
        svc.tombstone_grace = grace;
        let id = add_test_provider(&mut svc);
        let mut ok = || -> Result<(), String> { Ok(()) };
        svc.apply_with_guard(id, NEW_MODEL, &mut ok).unwrap();

        let settings_path = env.settings.clone();
        let watcher = std::thread::spawn(move || {
            let deadline = std::time::Instant::now() + Duration::from_secs(3);
            loop {
                if let Ok(raw) = fs::read(&settings_path) {
                    if let Ok(value) = serde_json::from_slice::<serde_json::Value>(&raw) {
                        if value["env"][AUTH_TOKEN_KEY].as_str() == Some("")
                            && value["env"]["ANTHROPIC_DEFAULT_FABLE_MODEL"].as_str() == Some("")
                        {
                            return true;
                        }
                    }
                }
                if std::time::Instant::now() >= deadline {
                    return false;
                }
                std::thread::sleep(Duration::from_millis(4));
            }
        });
        let started = std::time::Instant::now();
        let undone = svc.undo_last_with_guard_running(&mut ok).unwrap();
        let elapsed = started.elapsed();
        assert!(watcher.join().unwrap(), "undo must tombstone newly added hot keys while Claude is running");
        assert!(elapsed >= grace - Duration::from_millis(15), "undo must wait out the grace period: {elapsed:?}");
        assert_eq!(undone.model, NEW_MODEL);
        assert!(svc.data.tombstones.is_empty());
        assert!(svc.last_record().is_none());
        let final_value: serde_json::Value = serde_json::from_slice(&fs::read(&env.settings).unwrap()).unwrap();
        let original: serde_json::Value = serde_json::from_str(&initial_apply_json()).unwrap();
        assert_eq!(final_value, original, "after the sweep only original settings remain");
        assert!(final_value["env"].as_object().unwrap().values().all(|v| v.as_str() != Some("")));
        let reloaded = Vault::new(env.vault.clone()).load().unwrap();
        assert!(reloaded.tombstones.is_empty());
        assert!(reloaded.pending.is_none());
        assert!(reloaded.history.is_empty());
    }

    #[test]
    fn startup_recovery_resumes_apply_tombstones_left_by_a_crash() {
        let env = TempEnv::new("recover-tombstone-apply");
        env.write_settings(&initial_apply_json());
        let mut svc = env.service();
        let id = add_test_provider(&mut svc);
        let target = ApplyTarget {
            base_url: "https://api.example.com".to_string(),
            auth: AuthMode::Bearer,
            api_key: TEST_KEY.to_string(),
            model: NEW_MODEL.to_string(),
            max_context_tokens: None,
            remove_owned_context_value: None,
            max_output_tokens: None,
            remove_owned_output_value: None,
        };
        let plan = settings::plan_apply_with_tombstones(&env.settings, &target).unwrap();
        assert_eq!(plan.tombstones, vec![API_KEY_KEY.to_string()]);
        settings::apply_plan(&plan).unwrap();
        let record = SwitchRecord {
            created_at: "2026-12-22 10:00:00".to_string(),
            provider_id: id,
            provider_name: "测试供应商".to_string(),
            model: NEW_MODEL.to_string(),
            changes: plan.changes.clone(),
        };
        // Simulate a crash after settings.json was written but before the finalized vault
        // (including tombstone records) was saved: the vault still holds only pending.
        let mut crashed = svc.data.clone();
        crashed.pending = Some(PendingOperation::Apply { record });
        crashed.tombstones.clear();
        Vault::new(env.vault.clone()).save(&crashed).unwrap();
        let interim: serde_json::Value = serde_json::from_slice::<serde_json::Value>(&fs::read(&env.settings).unwrap()).unwrap();
        assert_eq!(interim["env"][API_KEY_KEY], "", "fixture must be a real placeholder state");

        let grace = Duration::from_millis(40);
        let started = std::time::Instant::now();
        let recovered = AppService::with_paths_and_grace(env.settings.clone(), env.vault.clone(), grace).unwrap();
        assert!(started.elapsed() >= grace - Duration::from_millis(10), "recovery must honor the grace period");
        assert!(!recovered.pending());
        assert_eq!(recovered.last_record().map(|r| r.model.as_str()), Some(NEW_MODEL));
        assert!(recovered.data.tombstones.is_empty());
        let final_value: serde_json::Value = serde_json::from_slice(&fs::read(&env.settings).unwrap()).unwrap();
        assert!(final_value["env"].get(API_KEY_KEY).is_none());
        assert_eq!(final_value["env"][AUTH_TOKEN_KEY], TEST_KEY);
        assert_eq!(final_value["env"][PRIMARY_MODEL_KEY], NEW_MODEL);
        assert!(final_value["env"].as_object().unwrap().values().all(|v| v.as_str() != Some("")));
        let disk = Vault::new(env.vault.clone()).load().unwrap();
        assert!(disk.pending.is_none());
        assert!(disk.tombstones.is_empty());
        assert_eq!(disk.history.len(), 1);
    }

    #[test]
    fn startup_recovery_resumes_undo_tombstones_left_by_a_crash() {
        let env = TempEnv::new("recover-tombstone-undo");
        env.write_settings(&initial_apply_json());
        let mut svc = env.service();
        let id = add_test_provider(&mut svc);
        let mut ok = || -> Result<(), String> { Ok(()) };
        svc.apply_with_guard(id, NEW_MODEL, &mut ok).unwrap();
        let record = svc.last_record().unwrap().clone();
        let plan = settings::plan_rollback_with_tombstones(&env.settings, &record).unwrap();
        assert_eq!(plan.tombstones, vec![AUTH_TOKEN_KEY.to_string(), "ANTHROPIC_DEFAULT_FABLE_MODEL".to_string()]);
        settings::apply_plan(&plan).unwrap();
        let mut crashed = svc.data.clone();
        crashed.pending = Some(PendingOperation::Undo { record });
        crashed.tombstones.clear();
        Vault::new(env.vault.clone()).save(&crashed).unwrap();
        let interim: serde_json::Value = serde_json::from_slice::<serde_json::Value>(&fs::read(&env.settings).unwrap()).unwrap();
        assert_eq!(interim["env"][AUTH_TOKEN_KEY], "");
        assert_eq!(interim["env"]["ANTHROPIC_DEFAULT_FABLE_MODEL"], "");
        assert_eq!(interim["env"][API_KEY_KEY], "test-old-apikey-not-real-000000000000");

        let grace = Duration::from_millis(40);
        let started = std::time::Instant::now();
        let recovered = AppService::with_paths_and_grace(env.settings.clone(), env.vault.clone(), grace).unwrap();
        assert!(started.elapsed() >= grace - Duration::from_millis(10), "recovery must honor the grace period");
        assert!(!recovered.pending());
        assert!(recovered.last_record().is_none());
        assert!(recovered.data.tombstones.is_empty());
        let final_value: serde_json::Value = serde_json::from_slice(&fs::read(&env.settings).unwrap()).unwrap();
        let original: serde_json::Value = serde_json::from_str(&initial_apply_json()).unwrap();
        assert_eq!(final_value, original);
        assert!(final_value["env"].as_object().unwrap().values().all(|v| v.as_str() != Some("")));
        let disk = Vault::new(env.vault.clone()).load().unwrap();
        assert!(disk.pending.is_none());
        assert!(disk.tombstones.is_empty());
        assert!(disk.history.is_empty());
    }

    #[test]
    fn undo_conflict_leaves_file_and_history_untouched() {
        let env = TempEnv::new("undo-conflict");
        env.write_settings(&initial_apply_json());
        let mut svc = env.service();
        let id = add_test_provider(&mut svc);
        let mut ok = || -> Result<(), String> { Ok(()) };
        svc.apply_with_guard(id, NEW_MODEL, &mut ok).unwrap();

        // 其他程序改了配置，apply 的 after 不再完全匹配。
        let changed = fs::read_to_string(&env.settings)
            .unwrap()
            .replace("claude-test-new-model", "changed-by-other");
        fs::write(&env.settings, changed).unwrap();
        let before = fs::read(&env.settings).unwrap();
        let history_len = svc.last_record().map(|_| 1).unwrap_or(0);

        let err = svc.undo_last_with_guard(&mut ok).unwrap_err();
        assert!(err.contains("无法安全撤销") || err.contains("已被其他程序修改"), "err={err}");
        assert_eq!(fs::read(&env.settings).unwrap(), before);
        assert!(svc.last_record().is_some());
        assert!(!svc.pending());
        assert_eq!(history_len, 1);
    }

    fn report_with_process(pid: u32) -> GuardReport {
        GuardReport {
            processes: vec![ClaudeProcess {
                pid,
                name: "claude.exe".to_string(),
                path: Some("C:\\temp\\claude.exe".to_string()),
            }],
            scan_complete: true,
            sessions: Vec::new(),
            activity: SessionActivity::Unknown,
            warnings: Vec::new(),
        }
    }

    #[test]
    fn guard_report_accepts_only_confirmed_idle_sessions() {
        let mut busy = report_with_process(4242);
        busy.sessions = vec![AgentSession {
            pid: 4242,
            activity: SessionActivity::Busy,
        }];
        busy.activity = SessionActivity::Busy;
        let err = guard_check_from_report(&busy).unwrap_err();
        assert!(err.contains("正在回复或执行任务"), "err={err}");
        assert!(err.contains("4242"), "err={err}");
        assert!(err.contains("等当前回复结束后再切换或撤销"), "err={err}");

        let mut idle = report_with_process(4343);
        idle.sessions = vec![AgentSession {
            pid: 4343,
            activity: SessionActivity::Idle,
        }];
        idle.activity = SessionActivity::Idle;
        assert!(
            guard_check_from_report(&idle).is_ok(),
            "空闲的已运行会话不应阻止切换"
        );

        let mut missing = report_with_process(4444);
        missing.activity = SessionActivity::Unknown;
        missing.warnings = vec!["claude agents --json 未返回 PID 4444 的会话状态".to_string()];
        let err = guard_check_from_report(&missing).unwrap_err();
        assert!(err.contains("无法确认 Claude 会话是否空闲，已取消写入"), "err={err}");
        assert!(err.contains("未返回 PID 4444"), "err={err}");

        let incomplete = GuardReport {
            processes: Vec::new(),
            scan_complete: false,
            sessions: Vec::new(),
            activity: SessionActivity::Unknown,
            warnings: vec!["w".to_string()],
        };
        let err = guard_check_from_report(&incomplete).unwrap_err();
        assert!(err.contains("无法确认 Claude 会话是否空闲，已取消写入"), "err={err}");

        let ok = GuardReport {
            processes: Vec::new(),
            scan_complete: true,
            sessions: Vec::new(),
            activity: SessionActivity::Idle,
            warnings: Vec::new(),
        };
        assert!(guard_check_from_report(&ok).is_ok());
    }

    #[test]
    fn guard_refusal_blocks_apply_before_any_write() {
        let env = TempEnv::new("guard-block");
        env.write_settings(&bare_env_json());
        let mut svc = env.service();
        let id = add_test_provider(&mut svc);
        let before = fs::read(&env.settings).unwrap();

        let mut report = report_with_process(7777);
        report.sessions = vec![AgentSession {
            pid: 7777,
            activity: SessionActivity::Busy,
        }];
        report.activity = SessionActivity::Busy;
        let mut guard = || guard_check_from_report(&report);
        let err = svc.apply_with_guard(id, NEW_MODEL, &mut guard).unwrap_err();
        assert!(err.contains("正在回复或执行任务"), "err={err}");
        assert_eq!(err.kind, ApplyErrorKind::SessionNotIdle);
        assert_eq!(fs::read(&env.settings).unwrap(), before);
        assert!(svc.last_record().is_none());
        assert!(!svc.pending());
    }

    #[test]
    fn apply_observer_reports_real_stages_and_finalizing_is_after_config_write() {
        let env = TempEnv::new("observe-stages");
        env.write_settings(&bare_env_json());
        let mut svc = env.service();
        let id = add_test_provider(&mut svc);
        let mut seen = Vec::new();
        let mut saw_written_at_finalizing = false;
        let mut guard = || -> Result<(), String> { Ok(()) };
        let mut observer = |stage: ApplyStage| {
            seen.push(stage);
            if stage == ApplyStage::Finalizing {
                // 到 Finalizing 时 Claude 配置已在磁盘上更新，只剩本地历史落库。
                let now = settings::inspect_settings(&env.settings);
                saw_written_at_finalizing = now
                    .detected
                    .and_then(|d| d.primary_model)
                    .as_deref()
                    == Some(NEW_MODEL);
            }
        };
        let outcome = svc
            .apply_with_guard_observed(id, NEW_MODEL, &mut guard, &mut observer)
            .expect("apply with idle guard");
        assert!(!outcome.already_active);
        assert_eq!(
            seen,
            vec![
                ApplyStage::CheckingSession,
                ApplyStage::Preparing,
                ApplyStage::RecheckingSession,
                ApplyStage::Writing,
                ApplyStage::Finalizing,
            ]
        );
        assert!(saw_written_at_finalizing, "Finalizing 必须在真实写入之后上报");
        assert!(svc.pending() == false);
        assert!(svc.last_record().is_some());
    }

    #[test]
    fn apply_error_kinds_distinguish_session_guard_from_other_failures() {
        let env = TempEnv::new("error-kinds");
        env.write_settings(&bare_env_json());
        let mut svc = env.service();
        let id = add_test_provider(&mut svc);

        let mut unknown = report_with_process(4444);
        unknown.activity = SessionActivity::Unknown;
        unknown.warnings = vec!["claude agents --json 未返回 PID 4444 的会话状态".into()];
        let mut stages = Vec::new();
        let mut guard = || guard_check_from_report(&unknown);
        let err = svc
            .apply_with_guard_observed(id, NEW_MODEL, &mut guard, &mut |s| stages.push(s))
            .unwrap_err();
        assert_eq!(err.kind, ApplyErrorKind::SessionNotIdle);
        assert!(err.contains("未返回 PID 4444"), "err={err}");
        assert_eq!(stages, vec![ApplyStage::CheckingSession], "失败前不应虚报后续阶段");
        assert!(!svc.pending());
        assert!(svc.last_record().is_none());

        // 参数/目标错误不会被误分类成会话保护，因而 UI 不会错误宣称「未写入任何配置」。
        let mut ok = || -> Result<(), String> { Ok(()) };
        let err = svc.apply_with_guard(id, "not-a-model-of-this-provider", &mut ok).unwrap_err();
        assert_eq!(err.kind, ApplyErrorKind::Other);
        assert!(err.contains("不在该供应商的模型列表"), "err={err}");

        // 第二次 guard 在真实写前日志流程中拒绝：同样归为会话保护，并确实没有改配置。
        let before = fs::read(&env.settings).unwrap();
        let calls = Cell::new(0u32);
        let mut second = || -> Result<(), String> {
            calls.set(calls.get() + 1);
            if calls.get() == 2 {
                guard_check_from_report(&unknown)
            } else {
                Ok(())
            }
        };
        let mut stages = Vec::new();
        let err = svc
            .apply_with_guard_observed(id, NEW_MODEL, &mut second, &mut |s| stages.push(s))
            .unwrap_err();
        assert_eq!(err.kind, ApplyErrorKind::SessionNotIdle);
        assert_eq!(
            stages,
            vec![
                ApplyStage::CheckingSession,
                ApplyStage::Preparing,
                ApplyStage::RecheckingSession,
            ],
            "第二次 guard 拒绝时尚未进入 Writing"
        );
        assert!(!stages.contains(&ApplyStage::Writing));
        assert_eq!(fs::read(&env.settings).unwrap(), before);
        assert!(!svc.pending());
        assert!(svc.last_record().is_none());
    }

    #[test]
    fn idle_running_session_allows_apply_to_complete() {
        let env = TempEnv::new("guard-idle");
        env.write_settings(&bare_env_json());
        let mut svc = env.service();
        let id = add_test_provider(&mut svc);
        let mut report = report_with_process(8888);
        report.sessions = vec![AgentSession {
            pid: 8888,
            activity: SessionActivity::Idle,
        }];
        report.activity = SessionActivity::Idle;
        let calls = Cell::new(0u32);
        let mut guard = || -> Result<(), String> {
            calls.set(calls.get() + 1);
            guard_check_from_report(&report)
        };
        let outcome = svc.apply_with_guard(id, NEW_MODEL, &mut guard).unwrap();
        assert_eq!(calls.get(), 2, "idle 会话仍须经过两次实时 guard");
        assert!(!outcome.already_active);
        assert!(svc.last_record().is_some());
    }

    #[test]
    fn second_guard_failure_clears_pending_and_writes_no_claude_change() {
        let env = TempEnv::new("second-guard");
        env.write_settings(&bare_env_json());
        let mut svc = env.service();
        let id = add_test_provider(&mut svc);
        let before = fs::read(&env.settings).unwrap();

        let calls = Cell::new(0u32);
        let mut guard = || -> Result<(), String> {
            calls.set(calls.get() + 1);
            if calls.get() == 2 {
                Err("检测到正在运行的 Claude 会话（PID 1），请等待会话结束后再切换或撤销".to_string())
            } else {
                Ok(())
            }
        };
        let err = svc.apply_with_guard(id, NEW_MODEL, &mut guard).unwrap_err();
        assert_eq!(calls.get(), 2);
        assert!(err.contains("检测到正在运行的 Claude 会话"));
        assert_eq!(fs::read(&env.settings).unwrap(), before);
        assert!(svc.last_record().is_none());
        assert!(!svc.pending());
        assert!(Vault::new(env.vault.clone()).load().unwrap().pending.is_none());
    }

    // ------------------------------------------------------------------
    // 写前日志 / pending 恢复
    // ------------------------------------------------------------------

    fn make_apply_change_set(env: &TempEnv) -> (ApplyTarget, Vec<FieldChange>, Vec<u8>, Vec<u8>) {
        env.write_settings(&initial_apply_json());
        let target = ApplyTarget {
            base_url: "https://api.example.com".to_string(),
            auth: AuthMode::Bearer,
            api_key: TEST_KEY.to_string(),
            model: NEW_MODEL.to_string(),
            max_context_tokens: None,
            remove_owned_context_value: None,
            max_output_tokens: None,
            remove_owned_output_value: None,
        };
        let plan = plan_apply(&env.settings, &target).expect("plan apply");
        assert!(!plan.changes.is_empty());
        (target, plan.changes, plan.original, plan.replacement)
    }

    fn record_from_changes(changes: &[FieldChange]) -> SwitchRecord {
        SwitchRecord {
            created_at: "2026-01-02 03:04:05".to_string(),
            provider_id: 1,
            provider_name: "测试供应商".to_string(),
            model: NEW_MODEL.to_string(),
            changes: changes.to_vec(),
        }
    }

    fn pending_base_data(record: &SwitchRecord, with_history: bool) -> AppData {
        let mut data = AppData::default();
        data.add_provider(draft(
            "测试供应商",
            "https://api.example.com",
            AuthMode::Bearer,
            TEST_KEY,
            &[NEW_MODEL],
        ))
        .unwrap();
        if with_history {
            data.push_record(record.clone());
        }
        data
    }

    #[test]
    fn pending_apply_after_recovers_and_pushes_history() {
        let env = TempEnv::new("pending-apply-after");
        let (_target, changes, _orig, replacement) = make_apply_change_set(&env);
        fs::write(&env.settings, &replacement).unwrap();

        let record = record_from_changes(&changes);
        let mut data = pending_base_data(&record, false);
        data.pending = Some(PendingOperation::Apply { record: record.clone() });
        Vault::new(env.vault.clone()).save(&data).unwrap();

        let svc = env.service();
        assert!(!svc.pending());
        assert_eq!(svc.last_record().unwrap().model, NEW_MODEL);
        assert!(svc.startup_notices().iter().any(|n| n.contains("已恢复上次已完成的切换记录")));
        let loaded = Vault::new(env.vault.clone()).load().unwrap();
        assert!(loaded.pending.is_none());
        assert_eq!(loaded.history.len(), 1);
    }

    #[test]
    fn pending_apply_before_clears_without_history() {
        let env = TempEnv::new("pending-apply-before");
        let (_target, changes, _orig, _replacement) = make_apply_change_set(&env);
        // settings 保持 before 状态。
        let record = record_from_changes(&changes);
        let mut data = pending_base_data(&record, false);
        data.pending = Some(PendingOperation::Apply { record: record.clone() });
        Vault::new(env.vault.clone()).save(&data).unwrap();

        let svc = env.service();
        assert!(!svc.pending());
        assert!(svc.last_record().is_none());
        assert!(svc.startup_notices().iter().any(|n| {
            n.contains("上次切换未写入 Claude 配置") && n.contains("已清理未完成记录")
        }));
        let loaded = Vault::new(env.vault.clone()).load().unwrap();
        assert!(loaded.pending.is_none());
        assert!(loaded.history.is_empty());
    }

    #[test]
    fn pending_apply_mixed_keeps_pending_and_blocks_writes() {
        let env = TempEnv::new("pending-apply-mixed");
        let (_target, changes, original, replacement) = make_apply_change_set(&env);
        // 只把 BASE_URL 改成 after，其余保持 before → Mixed。
        let mut value: serde_json::Value = serde_json::from_slice(&replacement).unwrap();
        let before_value: serde_json::Value = serde_json::from_slice(&original).unwrap();
        if let Some(after_env) = value.get_mut("env").and_then(|v| v.as_object_mut()) {
            for c in &changes {
                if c.env_key == BASE_URL_KEY {
                    after_env.insert(c.env_key.clone(), serde_json::json!(c.after.clone().unwrap()));
                } else {
                    match &c.before {
                        Some(v) => { after_env.insert(c.env_key.clone(), serde_json::json!(v)); }
                        None => { after_env.remove(&c.env_key); }
                    }
                }
            }
        }
        let _ = before_value;
        fs::write(&env.settings, serde_json::to_vec(&value).unwrap()).unwrap();
        assert!(matches!(
            settings::locate_record(&env.settings, &changes),
            Ok(ChangePosition::Mixed)
        ));

        let record = record_from_changes(&changes);
        let mut data = pending_base_data(&record, false);
        data.pending = Some(PendingOperation::Apply { record: record.clone() });
        Vault::new(env.vault.clone()).save(&data).unwrap();

        let mut svc = env.service();
        assert!(svc.pending());
        assert!(svc.last_record().is_none());
        assert!(svc.startup_notices().iter().any(|n| n.contains(PENDING_BLOCKED_MESSAGE)));

        let mut ok = || -> Result<(), String> { Ok(()) };
        let err = svc.apply_with_guard(1, NEW_MODEL, &mut ok).unwrap_err();
        assert!(err.contains(PENDING_BLOCKED_MESSAGE), "err={err}");
        let err = svc.undo_last_with_guard(&mut ok).unwrap_err();
        assert!(err.contains(PENDING_BLOCKED_MESSAGE), "err={err}");
        // 未改动 vault 里的 pending。
        let loaded = Vault::new(env.vault.clone()).load().unwrap();
        assert!(loaded.pending.is_some());
        assert!(loaded.history.is_empty());
    }

    #[test]
    fn pending_undo_before_pops_history_and_clears() {
        let env = TempEnv::new("pending-undo-before");
        let (_target, changes, original, _replacement) = make_apply_change_set(&env);
        fs::write(&env.settings, &original).unwrap();
        let record = record_from_changes(&changes);
        let mut data = pending_base_data(&record, true);
        data.pending = Some(PendingOperation::Undo { record: record.clone() });
        Vault::new(env.vault.clone()).save(&data).unwrap();

        let svc = env.service();
        assert!(!svc.pending());
        assert!(svc.last_record().is_none());
        assert!(svc.startup_notices().iter().any(|n| n.contains("已恢复上次已完成的撤销记录")));
        let loaded = Vault::new(env.vault.clone()).load().unwrap();
        assert!(loaded.pending.is_none());
        assert!(loaded.history.is_empty());
    }

    #[test]
    fn pending_undo_after_clears_pending_and_keeps_history() {
        let env = TempEnv::new("pending-undo-after");
        let (_target, changes, _original, replacement) = make_apply_change_set(&env);
        fs::write(&env.settings, &replacement).unwrap();
        let record = record_from_changes(&changes);
        let mut data = pending_base_data(&record, true);
        data.pending = Some(PendingOperation::Undo { record: record.clone() });
        Vault::new(env.vault.clone()).save(&data).unwrap();

        let svc = env.service();
        assert!(!svc.pending());
        assert_eq!(svc.last_record().unwrap().model, NEW_MODEL);
        assert!(svc.startup_notices().iter().any(|n| {
            n.contains("上次撤销未写入 Claude 配置") && n.contains("已清理未完成记录")
        }));
        let loaded = Vault::new(env.vault.clone()).load().unwrap();
        assert!(loaded.pending.is_none());
        assert_eq!(loaded.history.len(), 1);
    }

    #[test]
    fn pending_undo_mixed_keeps_pending_and_blocks_writes() {
        let env = TempEnv::new("pending-undo-mixed");
        let (_target, changes, original, replacement) = make_apply_change_set(&env);
        let mut value: serde_json::Value = serde_json::from_slice(&replacement).unwrap();
        let mut old_value: serde_json::Value = serde_json::from_slice(&original).unwrap();
        // 改一个字段为 before 状态，其余 after → Mixed。
        if let (Some(env_after), Some(env_before)) = (
            value.get_mut("env").and_then(|v| v.as_object_mut()),
            old_value.get_mut("env").and_then(|v| v.as_object_mut()),
        ) {
            let key = changes[0].env_key.clone();
            match env_before.get(&key) {
                Some(v) => { env_after.insert(key, v.clone()); }
                None => { env_after.remove(&key); }
            }
        }
        fs::write(&env.settings, serde_json::to_vec(&value).unwrap()).unwrap();
        assert!(matches!(
            settings::locate_record(&env.settings, &changes),
            Ok(ChangePosition::Mixed)
        ));

        let record = record_from_changes(&changes);
        let mut data = pending_base_data(&record, true);
        data.pending = Some(PendingOperation::Undo { record: record.clone() });
        Vault::new(env.vault.clone()).save(&data).unwrap();

        let svc = env.service();
        assert!(svc.pending());
        assert!(svc.last_record().is_some());
        assert!(svc.startup_notices().iter().any(|n| n.contains(PENDING_BLOCKED_MESSAGE)));
    }

    #[test]
    fn pending_undo_before_with_mismatched_history_is_treated_as_conflict() {
        let env = TempEnv::new("pending-undo-mismatch");
        let (_target, changes, original, _replacement) = make_apply_change_set(&env);
        fs::write(&env.settings, &original).unwrap();
        let record = record_from_changes(&changes);
        let mut other = record.clone();
        other.created_at = "2025-01-01 00:00:00".to_string();
        let mut data = pending_base_data(&other, true);
        data.pending = Some(PendingOperation::Undo { record: record.clone() });
        Vault::new(env.vault.clone()).save(&data).unwrap();

        let svc = env.service();
        assert!(svc.pending());
        assert_eq!(svc.last_record().unwrap().created_at, other.created_at);
        assert!(svc.startup_notices().iter().any(|n| n.contains(PENDING_BLOCKED_MESSAGE)));
        let loaded = Vault::new(env.vault.clone()).load().unwrap();
        assert!(loaded.pending.is_some());
        assert_eq!(loaded.history.len(), 1);
    }

    #[test]
    fn pending_apply_with_unreadable_settings_stays_pending() {
        let env = TempEnv::new("pending-apply-err");
        let (_target, changes, _orig, _replacement) = make_apply_change_set(&env);
        fs::write(&env.settings, "{ this is not json").unwrap();
        let record = record_from_changes(&changes);
        let mut data = pending_base_data(&record, false);
        data.pending = Some(PendingOperation::Apply { record: record.clone() });
        Vault::new(env.vault.clone()).save(&data).unwrap();

        let svc = env.service();
        assert!(svc.pending());
        assert!(svc.last_record().is_none());
        assert!(svc.startup_notices().iter().any(|n| n.contains(PENDING_BLOCKED_MESSAGE)));
    }

    // ------------------------------------------------------------------
    // vault 失败路径
    // ------------------------------------------------------------------

    #[test]
    fn vault_save_failure_during_pending_log_aborts_before_claude_write() {
        let env = TempEnv::new("vault-fail-pending");
        env.write_settings(&bare_env_json());
        let mut svc = env.service();
        let id = add_test_provider(&mut svc);
        let before = fs::read(&env.settings).unwrap();

        // 用目录占位原 vault 文件路径，让 vault.save 失败。
        fs::remove_file(&env.vault).unwrap();
        fs::create_dir(&env.vault).unwrap();
        let mut ok = || -> Result<(), String> { Ok(()) };
        let err = svc.apply_with_guard(id, NEW_MODEL, &mut ok).unwrap_err();
        assert!(err.contains("写前日志") || err.contains("本地数据"), "err={err}");
        assert_eq!(fs::read(&env.settings).unwrap(), before, "Claude 配置绝不能改");
        assert!(svc.last_record().is_none());
        assert!(!svc.pending());
        assert!(svc.providers().len() >= 1);
    }

    #[test]
    fn final_history_save_failure_keeps_pending_and_reports_distinction() {
        let env = TempEnv::new("vault-fail-final");
        env.write_settings(&bare_env_json());
        let mut svc = env.service();
        let id = add_test_provider(&mut svc);

        // 在第二次 guard 调用时把 vault 文件换成目录（此时 pending 已成功落盘）。
        let vault_path = env.vault.clone();
        let calls = Cell::new(0u32);
        let mut guard = || -> Result<(), String> {
            calls.set(calls.get() + 1);
            if calls.get() == 2 {
                fs::remove_file(&vault_path).unwrap();
                fs::create_dir(&vault_path).unwrap();
            }
            Ok(())
        };
        let err = svc.apply_with_guard(id, NEW_MODEL, &mut guard).unwrap_err();
        assert_eq!(calls.get(), 2);
        assert!(err.contains("Claude 配置已更新，但本地历史保存失败，请重启应用核对状态"), "err={err}");
        assert!(svc.pending(), "最终保存失败后内存必须保持 pending 阻止继续写入");
        assert!(svc.last_record().is_none());
        // Claude 配置确实已经更新。
        let det = svc.inspect_claude().detected.expect("detected");
        assert_eq!(det.primary_model.as_deref(), Some(NEW_MODEL));
    }

    // ------------------------------------------------------------------
    // 历史记录上限
    // ------------------------------------------------------------------

    #[test]
    fn history_limit_is_enforced() {
        let mut data = AppData::default();
        for i in 0..(MAX_HISTORY + 5) {
            data.push_record(SwitchRecord {
                created_at: format!("2026-01-01 00:00:{:02}", i % 60),
                provider_id: i as u64 + 1,
                provider_name: "p".to_string(),
                model: format!("m{i}"),
                changes: vec![FieldChange {
                    env_key: "ANTHROPIC_MODEL".to_string(),
                    before: Some("old".to_string()),
                    after: Some(format!("m{i}")),
                }],
            });
        }
        assert_eq!(data.history.len(), MAX_HISTORY);
        assert_eq!(data.history.last().unwrap().model, format!("m{}", MAX_HISTORY + 4));
        assert_eq!(data.history.first().unwrap().model, "m5");
    }

    #[test]
    fn repeated_apply_keeps_history_within_limit_and_last_is_latest() {
        let env = TempEnv::new("history-limit-service");
        env.write_settings(&bare_env_json());
        let mut svc = env.service();
        let models: Vec<String> = (0..(MAX_HISTORY + 3)).map(|i| format!("mock-model-{i}")).collect();
        let refs: Vec<&str> = models.iter().map(String::as_str).collect();
        let id = svc
            .save_provider(None, draft("上限测试", "https://api.example.com", AuthMode::Bearer, TEST_KEY, &refs))
            .unwrap();
        let mut ok = || -> Result<(), String> { Ok(()) };
        for model in &models {
            let outcome = svc.apply_with_guard(id, model, &mut ok).unwrap();
            assert!(!outcome.already_active);
        }
        assert_eq!(svc.last_record().unwrap().model, models[models.len() - 1]);
        let loaded = Vault::new(env.vault.clone()).load().unwrap();
        assert_eq!(loaded.history.len(), MAX_HISTORY);
    }

    // ------------------------------------------------------------------
    // 真实的 guard 阻止路径：临时启动一个名为 claude.exe 的无害进程
    // ------------------------------------------------------------------

    #[cfg(windows)]
    #[test]
    fn real_guard_blocks_apply_while_a_claude_named_process_runs() {
        use std::os::windows::process::CommandExt;
        use std::process::{Command, Stdio};

        let Some(comspec) = std::env::var_os("COMSPEC") else {
            return;
        };
        let env = TempEnv::new("real-guard");
        let fake = env.dir.join("claude.exe");
        if fs::copy(&comspec, &fake).is_err() {
            return;
        }
        let mut child = match Command::new(&fake)
            .args(["/C", "ping", "-n", "30", "127.0.0.1"])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .creation_flags(0x0800_0000) // CREATE_NO_WINDOW
            .spawn()
        {
            Ok(child) => child,
            Err(_) => return,
        };
        let pid = child.id();

        let mut seen = false;
        for _ in 0..50 {
            let report = guard::find_running_claude();
            if report.processes.iter().any(|p| p.pid == pid) {
                seen = true;
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
        assert!(seen, "guard 必须能识别临时 claude.exe（pid={pid}）");

        env.write_settings(&bare_env_json());
        let mut svc = env.service();
        let id = add_test_provider(&mut svc);
        let before = fs::read(&env.settings).unwrap();
        let err = svc.apply(id, NEW_MODEL).unwrap_err();
        // 测试机可能同时有真实 Claude 会话：真实会话忙时返回 Busy，否则临时
        // claude.exe 没有官方会话状态而返回 Unknown；两者都必须拒绝写入。
        assert!(
            err.contains("无法确认 Claude 会话是否空闲")
                || err.contains("检测到 Claude 会话正在回复或执行任务"),
            "err={err}"
        );
        assert_eq!(fs::read(&env.settings).unwrap(), before);
        assert!(svc.last_record().is_none());
        assert!(!svc.pending());

        let _ = child.kill();
        let _ = child.wait();
    }

    // ------------------------------------------------------------------
    // Claude Code API Key 信任预批准（~/.claude.json）
    // ------------------------------------------------------------------

    #[test]
    fn derived_claude_config_path_maps_settings_locations() {
        let home = std::env::temp_dir().join("claude-switch-derived-home");
        let standard = home.join(".claude").join("settings.json");
        assert_eq!(
            derived_claude_config_path(&standard),
            home.join(".claude.json")
        );
        let injected = home.join("custom").join("settings.json");
        assert_eq!(
            derived_claude_config_path(&injected),
            home.join("custom").join(".claude.json")
        );
        assert_eq!(
            derived_claude_config_path(Path::new("settings.json")),
            PathBuf::from(".claude.json")
        );
    }

    #[test]
    fn apply_preapproves_key_and_undo_leaves_trust_file_untouched() {
        let env = TempEnv::new("trust-apply");
        env.write_settings(&initial_apply_json());
        let suffix = settings::key_trust_suffix(TEST_KEY).unwrap();
        let trust = env.dir.join(".claude.json");
        let original = format!(
            r#"{{"userID":"keep-me","customApiKeyResponses":{{"approved":["old-approval"],"rejected":["{suffix}","other-rej"]}},"flags":{{"a":true}}}}"#
        );
        fs::write(&trust, &original).unwrap();

        let mut svc = env.service();
        assert_eq!(svc.claude_config_path(), trust.as_path());
        let id = add_test_provider(&mut svc);
        let mut ok = || -> Result<(), String> { Ok(()) };
        let outcome = svc.apply_with_guard(id, NEW_MODEL, &mut ok).unwrap();
        assert_eq!(outcome.key_trust, KeyTrustOutcome::Approved);
        assert!(!outcome.already_active);

        let value: serde_json::Value = serde_json::from_slice(&fs::read(&trust).unwrap()).unwrap();
        assert_eq!(value["userID"], "keep-me");
        assert_eq!(value["flags"]["a"], true);
        assert_eq!(
            value["customApiKeyResponses"]["approved"],
            serde_json::json!(["old-approval", suffix])
        );
        assert_eq!(
            value["customApiKeyResponses"]["rejected"],
            serde_json::json!(["other-rej"])
        );
        let after_apply = fs::read(&trust).unwrap();

        let log = fs::read_to_string(env.dir.join("claude-switch.log")).unwrap();
        assert!(log.contains("已预批准"), "log={log}");
        assert!(!log.contains(TEST_KEY), "日志不得含 Key");
        assert!(!log.contains(&suffix), "日志不得含 Key 后缀");

        // 撤销只恢复 settings.json，不触碰信任文件，保留已有批准。
        svc.undo_last_with_guard(&mut ok).unwrap();
        assert_eq!(fs::read(&trust).unwrap(), after_apply);
        let value: serde_json::Value = serde_json::from_slice(&fs::read(&trust).unwrap()).unwrap();
        assert_eq!(
            value["customApiKeyResponses"]["approved"],
            serde_json::json!(["old-approval", suffix])
        );
    }

    #[test]
    fn apply_api_key_mode_preapproves_the_written_key_and_creates_missing_file() {
        let env = TempEnv::new("trust-apikey");
        env.write_settings(&bare_env_json());
        let suffix = settings::key_trust_suffix(TEST_KEY_2).unwrap();
        let trust = env.dir.join(".claude.json");
        assert!(!trust.exists());
        let mut svc = env.service();
        let id = svc
            .save_provider(
                None,
                draft(
                    "API Key 供应商",
                    "https://api.example.com",
                    AuthMode::ApiKey,
                    TEST_KEY_2,
                    &[NEW_MODEL],
                ),
            )
            .unwrap();
        let mut ok = || -> Result<(), String> { Ok(()) };
        let outcome = svc.apply_with_guard(id, NEW_MODEL, &mut ok).unwrap();
        assert_eq!(outcome.key_trust, KeyTrustOutcome::Approved);
        let detected = svc.inspect_claude().detected.expect("detected");
        assert_eq!(detected.api_key.as_deref(), Some(TEST_KEY_2));
        assert!(detected.auth_token.is_none());
        let value: serde_json::Value = serde_json::from_slice(&fs::read(&trust).unwrap()).unwrap();
        assert_eq!(
            value["customApiKeyResponses"]["approved"],
            serde_json::json!([suffix])
        );
    }

    #[test]
    fn apply_tolerates_malformed_or_unwritable_claude_json_and_still_switches() {
        let env = TempEnv::new("trust-malformed");
        env.write_settings(&initial_apply_json());
        let suffix = settings::key_trust_suffix(TEST_KEY).unwrap();
        let trust = env.dir.join(".claude.json");
        let malformed = format!(r#"{{"secret":"MALFORMED-SECRET-CONTENT","customApiKeyResponses":"#);
        fs::write(&trust, &malformed).unwrap();
        let mut svc = env.service();
        let id = add_test_provider(&mut svc);
        let mut ok = || -> Result<(), String> { Ok(()) };
        let outcome = svc.apply_with_guard(id, NEW_MODEL, &mut ok).unwrap();
        assert!(!outcome.already_active);
        assert!(matches!(outcome.key_trust, KeyTrustOutcome::Failed(_)));
        assert_eq!(fs::read(&trust).unwrap(), malformed.as_bytes());
        let detected = svc.inspect_claude().detected.expect("detected after apply");
        assert_eq!(detected.primary_model.as_deref(), Some(NEW_MODEL));
        assert!(svc.last_record().is_some());
        assert!(!svc.pending());
        let log = fs::read_to_string(env.dir.join("claude-switch.log")).unwrap();
        assert!(log.contains("WARN") && log.contains("预批准"), "log={log}");
        assert!(!log.contains(TEST_KEY));
        assert!(!log.contains(&suffix));
        assert!(!log.contains("MALFORMED-SECRET-CONTENT"));
        let vault_bytes = fs::read(&env.vault).unwrap();
        let vault_text = String::from_utf8_lossy(&vault_bytes);
        assert!(!vault_text.contains("MALFORMED-SECRET-CONTENT"));

        // 信任目标不可读（目录占位）：同样只告警，不阻止或回滚切换。
        let env2 = TempEnv::new("trust-directory");
        env2.write_settings(&bare_env_json());
        let trust2 = env2.dir.join(".claude.json");
        fs::create_dir(&trust2).unwrap();
        let mut svc2 = env2.service();
        let id2 = add_test_provider(&mut svc2);
        let outcome2 = svc2.apply_with_guard(id2, NEW_MODEL, &mut ok).unwrap();
        assert!(!outcome2.already_active);
        assert!(matches!(outcome2.key_trust, KeyTrustOutcome::Failed(_)));
        assert_eq!(
            svc2.inspect_claude().detected.expect("detected").primary_model.as_deref(),
            Some(NEW_MODEL)
        );
        assert!(!svc2.pending());
        assert!(trust2.is_dir());
    }

    #[test]
    fn apply_skips_trust_for_short_key_without_creating_file() {
        let env = TempEnv::new("trust-short");
        env.write_settings(&bare_env_json());
        let trust = env.dir.join(".claude.json");
        let mut svc = env.service();
        let id = svc
            .save_provider(
                None,
                draft(
                    "短 Key 供应商",
                    "https://api.example.com",
                    AuthMode::Bearer,
                    "short-key-123",
                    &[NEW_MODEL],
                ),
            )
            .unwrap();
        let mut ok = || -> Result<(), String> { Ok(()) };
        let outcome = svc.apply_with_guard(id, NEW_MODEL, &mut ok).unwrap();
        assert_eq!(outcome.key_trust, KeyTrustOutcome::SkippedShortKey);
        assert!(!outcome.already_active);
        assert!(!trust.exists());
        assert_eq!(
            svc.inspect_claude().detected.expect("detected").primary_model.as_deref(),
            Some(NEW_MODEL)
        );
        let log = fs::read_to_string(env.dir.join("claude-switch.log")).unwrap();
        assert!(log.contains("跳过"), "log={log}");
        assert!(!log.contains("short-key-123"));
    }

    #[test]
    fn apply_already_active_reports_not_attempted_and_leaves_trust_file_alone() {
        let env = TempEnv::new("trust-noop");
        env.write_settings(
            r#"{"env":{"ANTHROPIC_BASE_URL":"https://api.example.com","ANTHROPIC_AUTH_TOKEN":"test-token-not-real-0123456789abcdef","ANTHROPIC_MODEL":"claude-test-sonnet","ANTHROPIC_DEFAULT_OPUS_MODEL":"claude-test-sonnet","ANTHROPIC_DEFAULT_SONNET_MODEL":"claude-test-sonnet","ANTHROPIC_DEFAULT_HAIKU_MODEL":"claude-test-sonnet","CLAUDE_CODE_SUBAGENT_MODEL":"claude-test-sonnet","ANTHROPIC_DEFAULT_FABLE_MODEL":"claude-test-sonnet"}}"#,
        );
        let trust = env.dir.join(".claude.json");
        let mut svc = env.service();
        let provider = svc.providers()[0].clone();
        let model = provider.models[0].clone();
        let mut ok = || -> Result<(), String> { Ok(()) };
        let outcome = svc.apply_with_guard(provider.id, &model, &mut ok).unwrap();
        assert!(outcome.already_active);
        assert_eq!(outcome.key_trust, KeyTrustOutcome::NotAttempted);
        assert!(!trust.exists());
    }

    // ---- Settings injector: real temp files, injected guard only ----

    fn inject_choices(pairs: &[(crate::inject::InjectorField, Option<&str>)]) -> Vec<(crate::inject::InjectorField, Option<String>)> {
        use crate::inject::InjectorField;
        InjectorField::ALL.into_iter().map(|field| {
            let value = pairs.iter().find(|(f, _)| *f == field).and_then(|(_, v)| v.map(str::to_string));
            (field, value)
        }).collect()
    }

    fn json_value(path: &Path) -> serde_json::Value {
        serde_json::from_slice(&fs::read(path).unwrap()).unwrap()
    }

    #[test]
    fn injector_injects_exact_raw_values_updates_keeps_original_and_restores_bytes() {
        use crate::inject::InjectorField as F;
        let env = TempEnv::new("inject-roundtrip");
        let original = b"{\n  \"theme\": \"dark\",\n  \"env\": {\n    \"KEEP_ME\": \"exact\"\n  },\n  \"permissions\": {\"allow\": [\"Read\"]}\n}\n";
        fs::write(&env.settings, original).unwrap();
        let mut svc = env.service();
        let calls = Cell::new(0u32);
        let mut guard = || -> Result<(), String> { calls.set(calls.get() + 1); Ok(()) };
        let changed = svc.update_injector_with_guard(&inject_choices(&[
            (F::AutoCompactWindow, Some("400000")),
            (F::DisableArtifact, Some("1")),
            (F::DefaultMode, Some("default")),
            (F::DisableNonessentialTraffic, Some("1")),
        ]), false, false, &mut guard).unwrap();
        assert_eq!(changed.len(), 4);
        assert_eq!(calls.get(), 2, "guard runs before planning and again before writing");
        let v = json_value(&env.settings);
        assert_eq!(v["env"]["CLAUDE_CODE_AUTO_COMPACT_WINDOW"], "400000");
        assert_eq!(v["env"]["CLAUDE_CODE_DISABLE_ARTIFACT"], "1");
        assert_eq!(v["permissions"]["defaultMode"], "default");
        assert_eq!(v["env"]["CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC"], "1");
        assert_eq!(v["env"]["KEEP_ME"], "exact");
        assert_eq!(v["permissions"]["allow"][0], "Read");
        assert!(svc.inspect_injector().unwrap().meta.entries.iter().all(|e| e.original.is_none()));
        assert_eq!(vault::Vault::new(env.vault.clone()).load().unwrap().injector.entries.len(), 4);
        // Raw vault bytes are DPAPI ciphertext, never plaintext settings.
        let vault_bytes = fs::read(&env.vault).unwrap();
        assert!(!vault_bytes.windows(20).any(|w| w == b"CLAUDE_CODE_DISABLE_" || w == b"bypassPermissions"));

        // Change two presets; the first captured originals stay untouched.
        let mut guard = || -> Result<(), String> { calls.set(calls.get() + 1); Ok(()) };
        let changed = svc.update_injector_with_guard(&inject_choices(&[
            (F::AutoCompactWindow, Some("1000000")),
            (F::DisableArtifact, Some("1")),
            (F::DefaultMode, Some("plan")),
            (F::DisableNonessentialTraffic, Some("1")),
        ]), false, false, &mut guard).unwrap();
        assert_eq!(changed.len(), 2);
        let meta = svc.inspect_injector().unwrap().meta;
        assert_eq!(meta.owned(F::AutoCompactWindow).unwrap().written, "1000000");
        assert!(meta.owned(F::AutoCompactWindow).unwrap().original.is_none());
        assert_eq!(meta.owned(F::DefaultMode).unwrap().written, "plan");
        assert_eq!(json_value(&env.settings)["env"]["CLAUDE_CODE_AUTO_COMPACT_WINDOW"], "1000000");

        // Restore all: original values were absent, so members are removed and the original
        // formatting/bytes of the pre-existing env and permissions objects return exactly.
        let mut guard = || -> Result<(), String> { calls.set(calls.get() + 1); Ok(()) };
        let restored = svc.update_injector_with_guard(&inject_choices(&[]), false, false, &mut guard).unwrap();
        assert_eq!(restored.len(), 4);
        assert_eq!(fs::read(&env.settings).unwrap(), original);
        let insp = svc.inspect_injector().unwrap();
        assert!(insp.meta.entries.is_empty());
        assert!(!insp.meta.created_env && !insp.meta.created_permissions);
        assert_eq!(calls.get(), 6);
    }

    #[test]
    fn injector_takes_over_existing_values_only_when_confirmed_and_prunes_only_owned_containers() {
        use crate::inject::InjectorField as F;
        let env = TempEnv::new("inject-takeover");
        let original = br#"{"theme":"dark","env":{"CLAUDE_CODE_AUTO_COMPACT_WINDOW":"800000"}}"#;
        fs::write(&env.settings, original).unwrap();
        let mut svc = env.service();
        let mut ok = || -> Result<(), String> { Ok(()) };

        // Different existing value: invisible overwrite is forbidden.
        let err = svc.update_injector_with_guard(&inject_choices(&[(F::AutoCompactWindow, Some("400000"))]), false, false, &mut ok).unwrap_err();
        assert!(err.contains("接管") && err.contains("CLAUDE_CODE_AUTO_COMPACT_WINDOW"), "err={err}");
        assert_eq!(fs::read(&env.settings).unwrap(), original);
        assert!(svc.inspect_injector().unwrap().meta.entries.is_empty());

        // bypassPermissions requires its own explicit confirmation even when takeover is allowed.
        let err = svc.update_injector_with_guard(&inject_choices(&[(F::DefaultMode, Some("bypassPermissions"))]), true, false, &mut ok).unwrap_err();
        assert!(err.contains("bypassPermissions"), "err={err}");
        assert_eq!(fs::read(&env.settings).unwrap(), original);

        // Missing env is not created for fields left at "do not inject"; existing external
        // auto-compact value is preserved. Missing permissions is created for defaultMode.
        let changed = svc.update_injector_with_guard(&inject_choices(&[
            (F::AutoCompactWindow, None),
            (F::DisableArtifact, Some("1")),
            (F::DefaultMode, Some("bypassPermissions")),
        ]), true, true, &mut ok).unwrap();
        assert_eq!(changed.len(), 2);
        let v = json_value(&env.settings);
        assert_eq!(v["env"]["CLAUDE_CODE_AUTO_COMPACT_WINDOW"], "800000");
        assert_eq!(v["env"]["CLAUDE_CODE_DISABLE_ARTIFACT"], "1");
        assert_eq!(v["permissions"]["defaultMode"], "bypassPermissions");
        let meta = svc.inspect_injector().unwrap().meta;
        assert!(!meta.created_env, "env already existed and stays");
        assert!(meta.created_permissions);
        assert!(meta.owned(F::AutoCompactWindow).is_none(), "external value was never taken over");
        assert_eq!(meta.owned(F::DefaultMode).unwrap().original, None);
        assert!(!svc.pending());

        // Restoring removes only what we added; the external auto value stays untouched.
        svc.update_injector_with_guard(&inject_choices(&[]), false, false, &mut ok).unwrap();
        let expected: serde_json::Value = serde_json::from_slice(original).unwrap();
        assert_eq!(json_value(&env.settings), expected);
        assert!(svc.inspect_injector().unwrap().meta.entries.is_empty());
    }

    #[test]
    fn injector_takeover_restores_the_remembered_original_string() {
        use crate::inject::InjectorField as F;
        let env = TempEnv::new("inject-takeover-restore");
        let original = br#"{"env":{},"permissions":{"defaultMode":"manual","allow":["Read"]}}"#;
        fs::write(&env.settings, original).unwrap();
        let mut svc = env.service();
        let mut ok = || -> Result<(), String> { Ok(()) };
        // Fresh UI sends None for every unowned field: an existing explicit defaultMode is
        // not silently adopted, removed, or reported as ours.
        svc.update_injector_with_guard(&inject_choices(&[(F::DefaultMode, Some("dontAsk"))]), true, false, &mut ok).unwrap();
        let v = json_value(&env.settings);
        assert_eq!(v["permissions"]["defaultMode"], "dontAsk");
        assert_eq!(v["permissions"]["allow"][0], "Read");
        let meta = svc.inspect_injector().unwrap().meta;
        assert_eq!(meta.owned(F::DefaultMode).unwrap().original.as_deref(), Some("manual"));
        assert!(meta.entries.iter().all(|e| e.field == F::DefaultMode));
        // A metadata-only restore path still works.
        svc.update_injector_with_guard(&inject_choices(&[]), false, false, &mut ok).unwrap();
        assert_eq!(json_value(&env.settings)["permissions"]["defaultMode"], "manual");
        assert!(svc.inspect_injector().unwrap().meta.entries.is_empty());
    }

    #[test]
    fn injector_explicit_existing_values_are_adopted_without_rewriting_and_restore_relinquishes() {
        use crate::inject::InjectorField as F;
        use crate::inject::InjectorValue;
        let env = TempEnv::new("inject-adopt-existing");
        let original = br#"{
  "theme": "dark",
  "env": {
    "CLAUDE_CODE_AUTO_COMPACT_WINDOW": "400000",
    "CLAUDE_CODE_DISABLE_ARTIFACT": "1",
    "KEEP_ME": "untouched"
  },
  "permissions": {"defaultMode": "bypassPermissions", "allow": ["Read"]}
}
"#;
        fs::write(&env.settings, original).unwrap();
        let mut svc = env.service();
        let calls = Cell::new(0u32);
        let mut guard = || -> Result<(), String> { calls.set(calls.get() + 1); Ok(()) };

        // Choosing exactly one field whose current on-disk value already equals the preset
        // is an explicit adoption, not a no-op: it is recorded as managed and Apply is real.
        let adopted = svc.update_injector_with_guard(&inject_choices(&[(F::DisableArtifact, Some("1"))]), false, false, &mut guard).unwrap();
        assert!(adopted.is_empty(), "no byte change is needed for an equal value");
        assert_eq!(calls.get(), 1, "the idle-session guard still gates recording ownership");
        assert_eq!(fs::read(&env.settings).unwrap(), original, "settings.json bytes are not rewritten");
        assert!(!svc.pending());
        let inspected = svc.inspect_injector().unwrap();
        assert_eq!(inspected.meta.entries.len(), 1, "only the explicitly selected field is taken over");
        let entry = inspected.meta.owned(F::DisableArtifact).unwrap();
        assert_eq!((entry.written.as_str(), entry.original.as_deref()), ("1", Some("1")));
        assert!(inspected.meta.owned(F::AutoCompactWindow).is_none());
        assert_eq!(inspected.value(F::AutoCompactWindow), &InjectorValue::Text("400000".into()));
        assert_eq!(inspected.value(F::DefaultMode), &InjectorValue::Text("bypassPermissions".into()));
        assert_eq!(inspected.value(F::DisableNonessentialTraffic), &InjectorValue::Absent);

        // Restoring an adopted value has nothing to rewrite either. Ownership is released,
        // while every pre-existing value stays exactly where it was.
        let restored = svc.update_injector_with_guard(&inject_choices(&[]), false, false, &mut guard).unwrap();
        assert!(restored.is_empty());
        assert_eq!(fs::read(&env.settings).unwrap(), original);
        assert!(!svc.pending());
        assert!(svc.inspect_injector().unwrap().meta.entries.is_empty());

        // Taking over an already-present bypassPermissions still needs its explicit danger
        // confirmation. A refused attempt leaves both the file and ownership metadata alone.
        let refused = svc.update_injector_with_guard(&inject_choices(&[(F::DefaultMode, Some("bypassPermissions"))]), false, false, &mut guard);
        assert!(refused.is_err());
        assert_eq!(fs::read(&env.settings).unwrap(), original);
        assert!(svc.inspect_injector().unwrap().meta.entries.is_empty());
        let bypass = svc.update_injector_with_guard(&inject_choices(&[(F::DefaultMode, Some("bypassPermissions"))]), false, true, &mut guard).unwrap();
        assert!(bypass.is_empty());
        assert_eq!(fs::read(&env.settings).unwrap(), original);
        let inspected = svc.inspect_injector().unwrap();
        assert_eq!(inspected.meta.entries.len(), 1);
        let entry = inspected.meta.owned(F::DefaultMode).unwrap();
        assert_eq!((entry.written.as_str(), entry.original.as_deref()), ("bypassPermissions", Some("bypassPermissions")));
        svc.update_injector_with_guard(&inject_choices(&[]), false, false, &mut guard).unwrap();
        assert_eq!(fs::read(&env.settings).unwrap(), original);
        assert!(svc.inspect_injector().unwrap().meta.entries.is_empty());
    }

    #[test]
    fn injector_external_conflict_blocks_all_writes_and_is_never_clobbered() {
        use crate::inject::InjectorField as F;
        let env = TempEnv::new("inject-conflict");
        env.write_settings(r#"{"theme":"dark"}"#);
        let mut svc = env.service();
        let mut ok = || -> Result<(), String> { Ok(()) };
        svc.update_injector_with_guard(&inject_choices(&[
            (F::DisableArtifact, Some("1")),
            (F::DisableNonessentialTraffic, Some("1")),
        ]), false, false, &mut ok).unwrap();
        let after_inject = fs::read(&env.settings).unwrap();
        let external = String::from_utf8(after_inject.clone()).unwrap().replace(
            "\"CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC\":\"1\"",
            "\"CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC\":\"0\"",
        );
        assert_ne!(external.as_bytes(), after_inject.as_slice());
        fs::write(&env.settings, &external).unwrap();
        let err = svc.update_injector_with_guard(&inject_choices(&[]), false, false, &mut ok).unwrap_err();
        assert!(err.contains("已被其他程序修改"), "err={err}");
        assert_eq!(fs::read(&env.settings).unwrap(), external.as_bytes(), "not even the still-matching sibling is restored partially");
        assert_eq!(svc.inspect_injector().unwrap().meta.entries.len(), 2);
        // Updating the conflicting field is likewise blocked unless the user reconciles it.
        let err = svc.update_injector_with_guard(&inject_choices(&[(F::DisableNonessentialTraffic, Some("1"))]), false, false, &mut ok).unwrap_err();
        assert!(err.contains("已被其他程序修改"), "err={err}");
        assert_eq!(fs::read(&env.settings).unwrap(), external.as_bytes());
        // A pending provider transaction also blocks the injector before any plan is made.
        let mut blocked = env.service();
        let before = fs::read(&blocked.settings_path()).unwrap();
        blocked.data.pending = Some(crate::model::PendingOperation::Apply { record: SwitchRecord {
            created_at: crate::log::local_timestamp(), provider_id: 1, provider_name: "x".into(), model: "m".into(),
            changes: vec![FieldChange { env_key: BASE_URL_KEY.into(), before: None, after: Some("https://x.example".into()) }],
        }});
        let err = blocked.update_injector_with_guard(&inject_choices(&[(F::DisableArtifact, Some("1"))]), false, false, &mut ok).unwrap_err();
        assert!(err.contains("pending") || err.contains("未完成"), "err={err}");
        assert_eq!(fs::read(&blocked.settings_path()).unwrap(), before);
    }

    #[test]
    fn injector_pending_recovery_installs_metadata_only_after_verified_after_state() {
        use crate::inject::{InjectorMeta, InjectorRecord, InjectorField as F};
        let env = TempEnv::new("inject-recovery");
        let original = br#"{"theme":"dark"}"#;
        fs::write(&env.settings, original).unwrap();
        let initial = env.service();
        let selections = inject_choices(&[(F::DisableArtifact, Some("1")), (F::DefaultMode, Some("default"))]);
        let plan = settings::plan_injector(&env.settings, &InjectorMeta::default(), &selections, false, false).unwrap();
        let record = InjectorRecord { created_at: crate::log::local_timestamp(), changes: plan.changes.clone() };

        // Before: write-ahead saved, file never replaced. Reload clears pending and keeps no ownership.
        let mut before_data = vault::Vault::new(env.vault.clone()).load().unwrap();
        before_data.pending = Some(PendingOperation::InjectorApply { record: record.clone(), next_meta: plan.next_meta.clone() });
        vault::Vault::new(env.vault.clone()).save(&before_data).unwrap();
        let recovered = AppService::with_paths(env.settings.clone(), env.vault.clone()).unwrap();
        assert!(!recovered.pending());
        assert!(recovered.inspect_injector().unwrap().meta.entries.is_empty());
        assert_eq!(fs::read(&env.settings).unwrap(), original);

        // After: the file has every planned value. Reload installs next_meta without touching history.
        let mut after_data = vault::Vault::new(env.vault.clone()).load().unwrap();
        after_data.pending = Some(PendingOperation::InjectorApply { record: record.clone(), next_meta: plan.next_meta.clone() });
        vault::Vault::new(env.vault.clone()).save(&after_data).unwrap();
        settings::apply_injector_plan(&plan).unwrap();
        let recovered = AppService::with_paths(env.settings.clone(), env.vault.clone()).unwrap();
        assert!(!recovered.pending());
        assert_eq!(recovered.inspect_injector().unwrap().meta.entries.len(), 2);
        assert!(recovered.last_record().is_none());
        assert!(recovered.startup_notices().iter().any(|n| n.contains("恢复")));
        let value = json_value(&env.settings);
        assert_eq!(value["env"]["CLAUDE_CODE_DISABLE_ARTIFACT"], "1");
        assert_eq!(value["permissions"]["defaultMode"], "default");
        drop(initial);
    }

    #[test]
    fn injector_mixed_pending_keeps_guard_closed_and_never_guesses_metadata() {
        use crate::inject::{InjectorMeta, InjectorRecord, InjectorField as F};
        let env = TempEnv::new("inject-recovery-mixed");
        fs::write(&env.settings, br#"{"theme":"dark"}"#).unwrap();
        let selections = inject_choices(&[(F::DisableArtifact, Some("1")), (F::DisableNonessentialTraffic, Some("1"))]);
        let plan = settings::plan_injector(&env.settings, &InjectorMeta::default(), &selections, false, false).unwrap();
        // Simulate only the env field landing, then a crash: actual values match neither all
        // Before nor all After. Mixed must stay pending and block every later write.
        fs::write(&env.settings, br#"{"theme":"dark","env":{"CLAUDE_CODE_DISABLE_ARTIFACT":"1"}}"#).unwrap();
        let mut data = vault::Vault::new(env.vault.clone()).load().unwrap();
        data.pending = Some(PendingOperation::InjectorRestore {
            record: InjectorRecord { created_at: crate::log::local_timestamp(), changes: plan.changes.clone() },
            next_meta: plan.next_meta.clone(),
        });
        vault::Vault::new(env.vault.clone()).save(&data).unwrap();
        let mut recovered = AppService::with_paths(env.settings.clone(), env.vault.clone()).unwrap();
        assert!(recovered.pending() && recovered.injector_pending());
        assert!(recovered.inspect_injector().unwrap().meta.entries.is_empty(), "metadata never advanced");
        assert!(recovered.startup_notices().iter().any(|n| n.contains("无法确认")));
        let before = fs::read(&env.settings).unwrap();
        let mut ok = || -> Result<(), String> { Ok(()) };
        assert!(recovered.update_injector_with_guard(&inject_choices(&[]), false, false, &mut ok).is_err());
        assert_eq!(fs::read(&env.settings).unwrap(), before);
    }

    fn env_map(path: &std::path::Path) -> serde_json::Map<String, serde_json::Value> {
        let value: serde_json::Value = serde_json::from_slice(&fs::read(path).unwrap()).unwrap();
        value["env"].as_object().expect("env object").clone()
    }

    #[test]
    fn verified_context_window_is_applied_undone_and_persisted_with_the_provider() {
        let env = TempEnv::new("ctx-apply-undo");
        env.write_settings(r#"{"env": {}}"#);
        let mut svc = env.service();
        let mut windows = std::collections::BTreeMap::new();
        windows.insert(NEW_MODEL.to_string(), 1_000_000u64);
        windows.insert("claude-test-second-model".to_string(), 200_000);
        let id = svc.save_provider_with_context(
            None,
            draft("测试供应商", "https://api.example.com", AuthMode::Bearer, TEST_KEY, &[NEW_MODEL, "claude-test-second-model"]),
            Some(windows.clone()),
        ).unwrap();
        assert_eq!(svc.providers().iter().find(|p| p.id == id).unwrap().model_context_windows, windows);
        // A plain service save (CLI-style edit) preserves metadata for models still listed.
        svc.save_provider(Some(id), draft("测试供应商", "https://api.example.com", AuthMode::Bearer, TEST_KEY, &[NEW_MODEL])).unwrap();
        assert_eq!(svc.providers().iter().find(|p| p.id == id).unwrap().model_context_windows.get(NEW_MODEL), Some(&1_000_000));
        assert!(!svc.providers().iter().find(|p| p.id == id).unwrap().model_context_windows.contains_key("claude-test-second-model"));

        let mut guard = || -> Result<(), String> { Ok(()) };
        let outcome = svc.apply_with_guard(id, NEW_MODEL, &mut guard).unwrap();
        let record = outcome.record.expect("apply record");
        let record_changes = change_map(&record);
        let max = record_changes.get(MAX_CONTEXT_TOKENS_KEY).expect("MAX context field recorded");
        assert_eq!(max.before, None);
        assert_eq!(max.after.as_deref(), Some("1000000"));
        assert_eq!(env_map(&env.settings).get(MAX_CONTEXT_TOKENS_KEY).and_then(|v| v.as_str()), Some("1000000"));

        // Reopening from the encrypted vault keeps verified metadata alongside the provider.
        let reloaded = AppService::with_paths(env.settings.clone(), env.vault.clone()).unwrap();
        assert_eq!(reloaded.providers().iter().find(|p| p.id == id).unwrap().model_context_windows.get(NEW_MODEL), Some(&1_000_000));
        drop(reloaded);

        let undone = svc.undo_last_with_guard(&mut guard).unwrap();
        assert!(undone.changes.iter().any(|c| c.env_key == MAX_CONTEXT_TOKENS_KEY && c.after.as_deref() == Some("1000000")), "undo returns the forward record and accepts the new key");
        assert!(!env_map(&env.settings).contains_key(MAX_CONTEXT_TOKENS_KEY), "undo removes the tool-added variable it created");
    }

    #[test]
    fn owned_context_value_is_cleared_when_next_model_has_no_metadata_but_manual_value_is_preserved() {
        // Path 1: settings still equal the value recorded by the last apply -> owned, safe to clear
        // when switching to a model whose vendor/bundled metadata is absent.
        let env = TempEnv::new("ctx-owned-clear");
        env.write_settings(r#"{"env": {}}"#);
        let mut svc = env.service();
        let mut windows = std::collections::BTreeMap::new();
        windows.insert(NEW_MODEL.to_string(), 262_144u64);
        let a = svc.save_provider_with_context(None, draft("A", "https://a.example.com", AuthMode::Bearer, TEST_KEY, &[NEW_MODEL]), Some(windows)).unwrap();
        let b = svc.save_provider_with_context(None, draft("B", "https://b.example.com", AuthMode::Bearer, TEST_KEY_2, &["custom-unknown-model"]), None).unwrap();
        let mut guard = || -> Result<(), String> { Ok(()) };
        svc.apply_with_guard(a, NEW_MODEL, &mut guard).unwrap();
        assert_eq!(env_map(&env.settings).get(MAX_CONTEXT_TOKENS_KEY).and_then(|v| v.as_str()), Some("262144"));
        let switched = svc.apply_with_guard(b, "custom-unknown-model", &mut guard).unwrap();
        let record = switched.record.expect("switch record");
        let record_changes = change_map(&record);
        let max = record_changes.get(MAX_CONTEXT_TOKENS_KEY).expect("owned removal recorded for undo");
        assert_eq!(max.before.as_deref(), Some("262144"));
        assert_eq!(max.after, None);
        assert!(!env_map(&env.settings).contains_key(MAX_CONTEXT_TOKENS_KEY));

        // Path 2: the user manually changed the value after our apply -> not ours anymore; leave
        // it byte-for-byte while switching to a model without metadata.
        let manual_env = TempEnv::new("ctx-manual-preserve");
        manual_env.write_settings(r#"{"env": {}}"#);
        let mut manual = manual_env.service();
        let mut windows = std::collections::BTreeMap::new();
        windows.insert(NEW_MODEL.to_string(), 262_144u64);
        let a = manual.save_provider_with_context(None, draft("A", "https://a.example.com", AuthMode::Bearer, TEST_KEY, &[NEW_MODEL]), Some(windows)).unwrap();
        let b = manual.save_provider_with_context(None, draft("B", "https://b.example.com", AuthMode::Bearer, TEST_KEY_2, &["custom-unknown-model"]), None).unwrap();
        manual.apply_with_guard(a, NEW_MODEL, &mut guard).unwrap();
        let mut document: serde_json::Value = serde_json::from_slice(&fs::read(&manual_env.settings).unwrap()).unwrap();
        document["env"][MAX_CONTEXT_TOKENS_KEY] = serde_json::Value::String("999999".into());
        fs::write(&manual_env.settings, serde_json::to_vec_pretty(&document).unwrap()).unwrap();
        let switched = manual.apply_with_guard(b, "custom-unknown-model", &mut guard).unwrap();
        assert!(!change_map(&switched.record.expect("switch record")).contains_key(MAX_CONTEXT_TOKENS_KEY));
        assert_eq!(env_map(&manual_env.settings).get(MAX_CONTEXT_TOKENS_KEY).and_then(|v| v.as_str()), Some("999999"));
        assert!(String::from_utf8_lossy(&fs::read(&manual_env.settings).unwrap()).contains("999999"));
    }
}
