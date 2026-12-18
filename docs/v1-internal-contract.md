# Claude 模型切换器 v1 内部接口契约

本文件冻结第一版的模块边界与公开接口。实现可以增加私有辅助函数和内部测试，但不要改动已列出的公开名称、字段和语义。共享文件 `src/model.rs`、`src/lib.rs`、`Cargo.toml` 由 lead 维护；各工作流只写自己负责的源文件（`src/*.rs` 或 `docs/`），不要改真实 Claude 配置、真实用户目录或做 git 提交。新增第三方依赖前先联系 lead。

> **后续版本覆盖说明（1.0.0）**：本文件其余内容保留第一版冻结时的契约。之后新增的可选模型列表地址、编辑页「复制 Key」、内嵌应用图标、官方空闲会话判定、0.3.3 的同会话单实例运行锁、供应商列表双击进入编辑、首屏可选槽位逐行展示与编辑页布局调整，以及 0.3.4 引入、1.0.0 正式定版的密码框掩码显示与可缩放窗口，均以当前源码和 README 为准。`guard::find_running_claude()` 现返回 `SessionActivity::{Idle,Busy,Unknown}`：没有检测到 CLI，或所有相关会话均被 `claude agents --json` 明确标为 `idle` 才放行；其他非 idle 状态、探测失败/超时、输出异常或缺少对应 PID 均拒绝写入。`src/instance.rs` 在创建窗口和读取任何配置前获取 `Local\` 命名互斥体；第二个实例只尝试唤起已有窗口后退出，不打开新窗口。1.0.0 中编辑已有供应商时，密码框只写入 `Provider::masked_key()` 生成的掩码展示文本并暂时关闭密码字符，用户真正点击/Tab 聚焦后清空展示并恢复密码输入；页面切换期间的临时焦点不得清空掩码，未输入任何新 Key 时保存必须复用旧 Key，只有真实输入非空内容才替换。主窗口以 1060×700 客户区为最小基准并允许拖拽放大，`WM_SIZE` 按逻辑尺寸重排全部控件，`WM_GETMINMAXINFO` 限制不小于基准；窗口隐藏、按钮启用状态和 `EN_SETFOCUS` 等消息不得改变 Key 的“仅输入后替换”语义。下文“检测到任一运行中 CLI 即拒绝”、固定尺寸和“不要预填明文 Key”中与掩码展示相关的第一版描述已不再适用，Claude 配置字段的白名单与字节保留边界未变。

环境：Windows，Rust 1.99.1 MSVC，edition 2024，已有依赖 `serde`、`serde_json`、`windows-sys 0.61.2`、`zeroize`。所有面向用户的错误/状态用简体中文；错误信息不得包含 API Key、Token、完整请求头或原始响应体。时间统一 `YYYY-MM-DD HH:MM:SS` 本地时间。

## 已冻结的共享类型（`src/model.rs`）

- 常量：`AUTH_TOKEN_KEY`、`API_KEY_KEY`、`BASE_URL_KEY`、`PRIMARY_MODEL_KEY`、`OPTIONAL_MODEL_SLOTS`（4 项：DEFAULT_OPUS/SONNET/HAIKU、SUBAGENT）、`MAX_HISTORY=20`、`DATA_VERSION=1`。
- `AuthMode::{Bearer, ApiKey}`，serde `snake_case`；`env_key()` / `other_env_key()` / `label()`。
- `Provider { id: u64, name, base_url, auth, api_key, models: Vec<String> }`；`masked_key()`、`messages_endpoint()`；`Debug` 与日志不输出明文；Drop 清零。
- `ProviderDraft { name, base_url, auth, api_key, models }`；`validate_provider_draft(&ProviderDraft) -> Result<Provider,String>` 会规范化名称/URL/Key、去重模型并校验。`mask_key` 固定 15 星、不泄露真实长度。`normalize_base_url` 只允许 https 或回环/局域网私有地址的 http（localhost/127.0.0.1/[::1]/10.0.0.0/8/172.16.0.0/12/192.168.0.0/16/IPv6 ULA）；`validate_claude_base_url` 另行拒绝以 `/v1` 结尾的地址（Claude Code 会追加 `/v1/messages`），避免把 OpenAI 兼容地址误配为 `ANTHROPIC_BASE_URL`。只读检测/自动导入仍只用 `normalize_base_url`，不得因为已有配置以 `/v1` 结尾而无法展示。
- `FieldChange { env_key, before: Option<String>, after: Option<String> }`；`None` 表示 env 中不存在该键，`Some` 表示字符串值（空字符串也是 Some）。
- `SwitchRecord { created_at, provider_id, provider_name, model, changes: Vec<FieldChange> }`，只保留实际发生变化的字段。
- `PendingOperation::{Apply{record}, Undo{record}}`，`AppData { version, next_id, providers, history, pending: Option<PendingOperation> }`；`history` 旧→新，`pending` 为写前日志。`AppData::validate_integrity()` 检查版本、ID、Provider 规范化和记录合法性。
- `AppData` 的 `add_provider` / `update_provider` / `remove_provider` / `provider` / `push_record` / `last_record` / `pop_record` 已实现。供应商增删改只写本工具加密库，不碰 Claude 文件。

## A. `src/settings.rs` — 负责：settings 工作流

Claude 配置文件固定为 `%USERPROFILE%\.claude\settings.json`。只允许修改 `env` 下这 5 个白名单键：`ANTHROPIC_BASE_URL`、`ANTHROPIC_AUTH_TOKEN`、`ANTHROPIC_API_KEY`、`ANTHROPIC_MODEL`、4 个 `OPTIONAL_MODEL_SLOTS`（存在才改）。顶层 `model` 只检测和警告，不修改；其他任何字段、其他文件不得改写。

### 公开接口（名称和字段必须一致）

```rust
use std::path::{Path, PathBuf};
use crate::model::{AuthMode, FieldChange, SwitchRecord};

pub enum CheckLevel { Ok, Info, Warning, Error }
pub struct ConfigCheck { pub level: CheckLevel, pub title: String, pub detail: String }

#[derive(Clone)]
pub struct ModelField { pub key: String, pub value: String }

#[derive(Clone)]
pub struct DetectedConfig {
    pub file_path: PathBuf,
    pub exists: bool,
    pub base_url: Option<String>,
    pub auth_token: Option<String>,
    pub api_key: Option<String>,
    pub primary_model: Option<String>,
    pub top_level_model: Option<String>,
    pub slot_models: Vec<ModelField>,          // 只含实际存在的可选槽位，按 OPTIONAL_MODEL_SLOTS 顺序
    pub other_env_model_keys: Vec<ModelField>, // 其他键名含 MODEL 的 env 字符串（如 SMALL_FAST），只读提示
}
// Debug 必须脱敏（不得输出 auth_token/api_key 原文）。Clone、不要求 Serialize。

#[derive(Clone)]
pub struct SettingsInspection {
    pub path: PathBuf,
    pub exists: bool,
    pub detected: Option<DetectedConfig>,
    pub error: Option<String>,   // 读取/语法/结构错误；可安全展示
    pub checks: Vec<ConfigCheck>, // 配置可用性检测条目
}

#[derive(Clone)]
pub struct ApplyTarget {
    pub base_url: String,
    pub auth: AuthMode,
    pub api_key: String,
    pub model: String,
}

pub struct WritePlan {
    pub path: PathBuf,
    pub original: Vec<u8>,
    pub replacement: Vec<u8>,
    pub changes: Vec<FieldChange>,
}
impl WritePlan { pub fn is_noop(&self) -> bool; }
// WritePlan 不得实现会打印内容的 Debug。

pub enum ChangePosition { Before, After, Mixed }

pub fn default_settings_path() -> Result<PathBuf, String>; // USERPROFILE + .claude\settings.json
pub fn inspect_settings(path: &Path) -> SettingsInspection;
pub fn plan_apply(path: &Path, target: &ApplyTarget) -> Result<WritePlan, String>;
pub fn plan_rollback(path: &Path, record: &SwitchRecord) -> Result<WritePlan, String>;
pub fn apply_plan(plan: &WritePlan) -> Result<(), String>;
pub fn locate_record(path: &Path, changes: &[FieldChange]) -> Result<ChangePosition, String>;
```

`CheckLevel` 建议 derive `Clone, Copy, Debug, PartialEq, Eq`；`ChangePosition` 同样。其余无需 Debug（避免秘密）。

### 语义与安全要求

1. **严格读取**：只接受 UTF-8 JSON 对象；文件不存在 → `inspect_settings` 返回 `exists=false, detected=None, error=None`，checks 含 Error 条目说明未找到；读取失败/非法 JSON/根不是对象 → `detected=None, error=Some(中文原因)`，checks 含 Error。`env` 存在但不是对象、或 5 个白名单键/顶层 `model` 出现但类型不是字符串 → 结构错误（`detected=None, error=Some(...)`）。非法/带注释/尾逗号等一律拒绝修改，不试图修复。读取支持可选 UTF-8 BOM 并原样保留（不把 BOM 算作 JSON 内容）；不支持其他编码。
2. **严格解析**：若能用自定义严格 JSON 扫描器，应拒绝重复对象键（至少根对象、`env` 及其被修改键），避免歧义；不能容忍重复键时静默选一个。保留原始字节的空白、键顺序、数字格式、换行、BOM 等，只有被改/增/删的 env 字符串属性字节可变；其他字节必须原样。
3. **inspect 结果**：有效配置即使缺字段也返回 `detected=Some(...)`；检查条目至少覆盖：文件成功解析（Ok）；`ANTHROPIC_BASE_URL` 存在且通过 `normalize_base_url`（缺失/非法 Error）；认证键（AUTH_TOKEN/API_KEY 同时存在 Warning；都没有 Error；有则显示 `mask_key` 掩码结果，绝不显示明文）；`ANTHROPIC_MODEL`（缺失 Warning；存在显示值）；顶层 `model` 存在时 Info/Warning 说明本工具不改它、可能影响实际模型；可选槽位存在时列出；`other_env_model_keys` 存在时 Info/Warning 说明不修改；槽位值与主模型不同时提示沿用现有映射（Info 即可）。`checks` 不要包含明文 Key。异常时 `inspected.detected` 为 None 仍应有 Error check。
4. **`plan_apply`**：要求文件已存在（第一版不创建 `settings.json` 或目录；不存在报中文错误提示先启动 Claude Code/创建配置）。校验 target（`normalize_base_url` + `validate_claude_base_url`、Key 非空、模型非空且无控制字符）。从当前准确字节计算：
   - 设置 `env.ANTHROPIC_BASE_URL` 为规范化（无尾 `/`）URL；
   - 设置所选 `auth.env_key()` 为 Key；
   - 若另一个认证键存在则**删除**（避免旧凭据残留）；若不在白名单的其他字段不动；
   - 设置 `env.ANTHROPIC_MODEL` 为所选模型；
   - 对每个在 env 中**已存在**的 `OPTIONAL_MODEL_SLOTS`，把其值设置为所选模型；不存在的槽位不要新增；
   - `env` 缺失时在根对象内最小插入 `env` 对象及必需字段；`env` 为 `{}` 时最小插入字段；`env` 非对象或目标键已存在但非字符串 → 返回错误、不产出修改计划；
   - 只把值实际发生变化的键放入 `changes`（before/after 镜像 env 中该键的旧/新状态；删除为 after=None，新增为 before=None）；`changes` 按稳定顺序（建议：BASE_URL、所选 auth、删除的 auth、MODEL、可选槽位）。若无变化，`replacement == original`、`changes` 为空、`is_noop()==true`。
   - `apply_plan` 不能留下任何备份/临时文件；错误消息不包含密钥或配置原文。
5. **`plan_rollback`**：读当前文件，验证 record 非空且每个 change 的当前值精确等于 `after`（缺失= None；键存在但非字符串视为冲突）。全部匹配才生成恢复计划：按 `before` 恢复（Some 写回字符串，None 删除该键）；不触碰 record 之外的键。任何不匹配 → `Err("配置已被其他程序修改，无法安全撤销：<env_key>")`，绝不部分恢复。若文件无法解析/不存在 → 报错不修改。`changes` 原样复制用于记录。若当前已经等于 before 全部？应报冲突而不是生成 no-op（service 用 `locate_record` 判断恢复）。
6. **`apply_plan`**：只允许应用到 `plan.path`。先读取当前文件字节与 `plan.original` 精确比较，不同 → `Err("配置文件在计划生成后发生变化，已取消写入")`；若 `is_noop` 直接 Ok 不写。写同目录唯一临时文件（如 `.settings.json.cs-<pid>-<nonce>.tmp`，`create_new`），写入并 `sync_all`；替换前再次校验 current==original（必要时），再用原子替换（Rust `fs::rename`/Win32 ReplaceFile 均可；必须覆盖现有目标且失败时原文件保持完整）。成功后不要留下临时文件；任何失败清理自己创建的临时文件并保留原文件。不得创建长期 `.bak`、不得更改其他文件。拒绝符号链接/重解析点目标更佳；至少不要跟随损坏。
7. **`locate_record`**：只读，不修改任何东西。对每个 change 读取当前 env 中对应键的 `Option<String>`（缺失 None；非字符串/结构异常返回 Err）；若全部等于 `after` → After；若全部等于 `before` → Before；否则 Mixed。用于崩溃恢复。
8. **测试（`#[cfg(test)]`，只用 std 临时目录，不读写真实 `~/.claude`）**：必须覆盖：真实结构样本（test fixture 中另造字符串，不复制真实 Key）；缺失文件；BOM/CRLF/缩进/未知嵌套字段/其他 env 键字节保留；顶层 `model` 和其他字段不动；`env` 缺失与空对象插入；只有部分槽位时只改存在项；更换 auth 模式删除旧键；no-op；目标键非字符串/根或 env 错误/注释/重复键拒绝；计划生成后文件被改 → 取消；`plan_rollback` 恢复到 before（含删除新增键）；冲突不写入；重复 apply/rollback 后其他字段严格不变；失败不留临时文件；含中文/引号/反斜杠的字符串正确转义（Key 含特殊字符时）。`apply_plan` 成功后可再 inspect。

## B. `src/vault.rs` — 负责：vault 工作流

本工具私有数据（供应商、模型、Base URL、Key、切换记录、pending 写前日志）整体 DPAPI CurrentUser 加密，磁盘只存密文。不得在磁盘/日志/临时文件出现明文 Key 或明文 JSON。DPAPI 防扫盘，不防同一 Windows 账户下运行的恶意程序。

```rust
use std::path::{Path, PathBuf};
use crate::model::AppData;

pub struct Vault { /* private */ }
impl Vault {
    pub fn new(path: impl Into<PathBuf>) -> Self;
    pub fn path(&self) -> &Path;
    /// 文件不存在 → Ok(AppData::default())；读取/解密/解析/完整性失败 → Err(中文错误，不含密文/明文)
    pub fn load(&self) -> Result<AppData, String>;
    /// 校验完整性 → serde_json → DPAPI 加密 → 同目录临时文件（仅密文）→ 原子替换；失败不留明文/临时文件
    pub fn save(&self, data: &AppData) -> Result<(), String>;
}
pub fn default_vault_path() -> Result<PathBuf, String>;
```

- 默认路径：`%LOCALAPPDATA%\ClaudeSwitch\state.dat`；目录不存在时 `save` 创建。`load` 不创建文件，文件不存在不创建。允许测试传入任意临时路径。
- 使用 Win32 DPAPI `CryptProtectData`/`CryptUnprotectData`，`CRYPTPROTECT_UI_FORBIDDEN`，CurrentUser 作用域；可带固定应用 entropy 常量（不是秘密）；不要机器作用域或弱自造加密。密文 blob 可加固定 magic/version 前缀但不加明文 JSON。保存前对明文缓冲清零（普通 heap Vec 用 zeroize；DPAPI output 用 `LocalFree` 后清零/释放；解密得到的明文在反序列化后尽量清零，不复制到日志）。限制密文和明文最大尺寸（例如 16 MiB）防异常。
- `load` 必须调用 `data.validate_integrity()`；`save` 也先校验，非法数据不得落盘。错误对用户可读，不泄漏任何秘密。DPAPI 失败信息可用中文概括，不包含系统返回的敏感路径/values。
- `save` 使用同目录临时文件 + `sync_all` + 原子替换；临时文件只含密文；失败清理；并发覆盖可接受（单实例 GUI，无锁依赖）。
- 测试：临时目录内 round-trip（含 Provider/Key/模型、无 pending、Apply/Undo pending、历史）；磁盘字节不含已知 Key/供应商名/模型名明文；缺失返回 default；损坏/篡改/截断密文报错；保存后再次加载相等；非法 AppData 保存失败且不覆盖旧文件；连续保存原子替换；测试结束清理临时目录。测试使用当前 Windows 用户 DPAPI，不依赖网络。

## C. `src/netcheck.rs` — 负责：netcheck 工作流

只由用户主动点击触发；模块本身不发日志、不读 Claude 配置、不写文件。向选定 Provider 的 `messages_endpoint()` POST Anthropic Messages 请求验证 Key/模型/端点连通性。

```rust
use std::sync::atomic::AtomicBool;
use std::time::Duration;
use crate::model::Provider;

pub const DEFAULT_TIMEOUT: Duration = Duration::from_secs(15);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KeyCheckStatus { Usable, AuthFailed, Forbidden, RateLimited, ModelOrEndpointUnavailable, BadRequest, ServerError, NetworkError, Timeout, Cancelled, ProtocolError, InvalidInput }

#[derive(Clone, Debug)]
pub struct KeyCheckResult {
    pub status: KeyCheckStatus,
    pub http_status: Option<u16>,
    pub elapsed_ms: u64,
    pub summary: String,          // 中文一行，可直接显示/写日志；不含 Key/Token、完整响应体、请求头
    pub reply_preview: Option<String>, // 仅成功时，简短干净的文本摘录，≤80 个字符，无控制字符
}

pub fn check_key(provider: &Provider, model: &str, cancel: &AtomicBool) -> KeyCheckResult;
/// 测试/复用入口：可指定总超时；cancel 可取消
pub fn check_key_with_timeout(provider: &Provider, model: &str, cancel: &AtomicBool, timeout: Duration) -> KeyCheckResult;
```

- 请求：`POST {base}/v1/messages`；必须带 `Content-Type: application/json`、`anthropic-version: 2023-06-01`；`AuthMode::Bearer` → 仅 `Authorization: Bearer <key>`；`ApiKey` → 仅 `x-api-key: <key>`（不要混用/发送另一个）。JSON 体含 `model`（所选）、`max_tokens: 32`（可以 16–64 但固定）、`messages:[{"role":"user","content":"hi"}]`、`stream:false`。可带产品 User-Agent。正文用 serde_json 构造，不手工拼接。
- 传输：WinHTTP（`windows-sys` 已有 WinHttp features）。必须走系统代理自动发现/配置（`WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY` 或等价）；本机回环与局域网私有地址（localhost/127.0.0.1/[::1]/10.0.0.0/8/172.16.0.0/12/192.168.0.0/16/IPv6 ULA）必须直连（`WINHTTP_ACCESS_TYPE_NO_PROXY`），不得把局域网网关 Key 交给系统代理；外部主机不要硬编码禁用代理。校验 TLS 证书（不得关闭验证）。总超时默认 15 秒，连接/发送/接收各自超时受总 deadline 约束；`cancel` 置位应尽快返回 `Cancelled`（不能等满 15 秒；同步 WinHTTP 若不能完全即时，按 ≤250ms 轮询/异步实现，尽力在可观察等待期间响应取消）。超时 → Timeout；WinHTTP 网络/TLS 错误 → NetworkError（中文概括，不贴原始含敏感内容）。响应体最多读取 1 MiB，超出按 ProtocolError/说明处理；不无限分配。
- 结果映射：HTTP 200 且响应是合法 JSON 对象、`type=="message"`、`content` 数组存在（可接受有内容；空 content 视为 ProtocolError）→ Usable；摘要含 HTTP 200 和耗时（如 `Key 可用：模型已正常回应（HTTP 200，123 ms）`），reply_preview 取第一个 `type=="text"` 的 text，压缩空白、去控制符、截断 ≤80 字符（注意 UTF-8 字符边界），没有 text 则 None（仍 Usable 若合法 message）。401 → AuthFailed；403 → Forbidden；402 → PaymentRequired（提示“账户余额或套餐额度不足”）；429 → RateLimited（注明“请求被限流，暂无法确认 Key 可用性，请稍后重试”）；400 → BadRequest（可能是 Key、模型 ID 或参数问题，概括说明，不贴服务端原文）；404 → ModelOrEndpointUnavailable（提示检查 Base URL 与模型 ID）；其他 4xx → BadRequest（若 400/402/404 特殊）；5xx → ServerError；其他 2xx 非有效 message → ProtocolError。InvalidInput：model 空/含控制、provider key 空、base URL 非法或以 `/v1` 结尾（规范化后调用 `validate_claude_base_url`）。summary 必须只来自固定中文模板+HTTP 状态+耗时+必要安全短标签，不包含响应原文/请求头/Key。`elapsed_ms` 用单调时钟。
- 测试（`#[cfg(test)]`，本地 `TcpListener` mock，不访问外网，不读真实 Key）：验证 Bearer 请求头且无 x-api-key、ApiKey 请求头且无 Authorization、路径 `/v1/messages`、anthropic-version、请求 JSON 的 model/max_tokens/messages/stream；200 正常返回 → Usable 且 preview 截断安全（中文边界）；200 非 JSON/错误 shape/空 content → ProtocolError；401/403/402/429/400/404/418/500/503 映射；`/v1` 结尾的 Base URL 在发起网络前返回 InvalidInput 并提示 Anthropic 兼容地址；慢响应在 200ms 测试超时内返回 Timeout；cancel 置位快速 Cancelled；连接失败 NetworkError；summary 和 preview 不含测试 Key；超大响应不崩溃（可专项）。测试注意读完整请求再响应，避免死锁。

## D. `src/guard.rs` — 负责：guard 工作流

写入和回滚前检测运行中的 Claude Code CLI，不杀进程、不自动等待、不提供强制写入。排除 Claude Desktop。不启动可见控制台/子进程弹窗。

```rust
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ClaudeProcess { pub pid: u32, pub name: String, pub path: Option<String> }
#[derive(Clone, Debug)]
pub struct GuardReport {
    pub processes: Vec<ClaudeProcess>, // 仅判定为 Claude Code CLI 的进程
    pub scan_complete: bool,           // 报告本身是否可信；快照等失败为 false
    pub warnings: Vec<String>,         // 可安全展示/记录，不含敏感信息
}
pub fn find_running_claude() -> GuardReport;
```

- 用 Toolhelp32 进程快照。核心识别：进程 exe 名 `claude.exe`（大小写不敏感），且其可执行路径不是 Claude Desktop（排除路径中含 `AnthropicClaude` 的 Desktop 安装；典型 CLI 路径 `...\npm\node_modules\@anthropic-ai\claude-code\bin\claude.exe`）。路径查询失败但名字是 `claude.exe` 时按保守原则计入（path=None，加 warning），不能确认时宁可阻止。若 `claude.exe` 位于明确 Desktop 路径绝不阻止。可额外识别 `node.exe`/`bun.exe` 命令行中含 `@anthropic-ai\claude-code` 的旧式 CLI（若能可靠取到命令行；取不到普通 node 不据此让整个扫描失败）。不要用窗口标题判断。
- 快照失败 → processes 空、scan_complete=false、warnings 说明。单个进程打开失败：候选 claude.exe 按保守策略计入；无关进程忽略。提供纯分类函数（私有或 pub 均可）便于单测：CLI npm 原生路径 true；`C:\Users\...\AnthropicClaude\claude.exe` false；notepad false；node+`@anthropic-ai\claude-code\cli.js` true；普通 node false。
- 测试：分类器 fixture 全部覆盖；`find_running_claude()` 返回类型/scan_complete 的基本检查（不要依赖本机正好有/无真实 Claude 会话，不要终止任何进程）。lead 会真实只读检查本机当前 PID 5456 应被识别。

## E. `src/service.rs` — 负责：integration 工作流

核心控制器：读取配置检查结果、管理加密供应商库、执行带 guard 与写前日志的切换/撤销、恢复未完成操作、记录脱敏日志。不要实现 UI/网络检测线程；不修改 Claude 文件，除通过 `settings::apply_plan`。所有写入前检查 guard。

```rust
use std::path::{Path, PathBuf};
use crate::model::{Provider, ProviderDraft, SwitchRecord};
use crate::settings::SettingsInspection;

pub struct AppService { /* private */ }

#[derive(Clone, Debug)]
pub struct ApplyOutcome { pub already_active: bool, pub record: Option<SwitchRecord> }

impl AppService {
    pub fn new_default() -> Result<Self, String>;
    pub fn with_paths(settings_path: PathBuf, vault_path: PathBuf) -> Result<Self, String>;
    pub fn settings_path(&self) -> &Path;
    pub fn vault_path(&self) -> &Path;
    pub fn inspect_claude(&self) -> SettingsInspection; // 每次重新读取
    pub fn providers(&self) -> &[Provider];
    pub fn provider(&self, id: u64) -> Option<&Provider>;
    pub fn last_record(&self) -> Option<&SwitchRecord>;
    pub fn pending(&self) -> bool;
    pub fn startup_notices(&self) -> &[String]; // 自动导入/崩溃恢复等的安全提示，可直接显示
    pub fn save_provider(&mut self, id: Option<u64>, draft: ProviderDraft) -> Result<u64, String>;
    pub fn delete_provider(&mut self, id: u64) -> Result<(), String>;
    pub fn apply(&mut self, provider_id: u64, model: &str) -> Result<ApplyOutcome, String>;
    pub fn undo_last(&mut self) -> Result<SwitchRecord, String>;
}
```

- `with_paths`：`Vault::new(vault_path)` → `vault.load()`（缺失为默认）→ `recover_pending` → 若 providers 空且当前配置可自动导入则导入并保存本工具库（只写加密库，不改 Claude 文件）。任何 vault 读取/保存失败向 UI 返回明确错误；不得静默清空数据。自动导入条件：detected 有规范化合法 base_url、主模型 primary_model 非空、且 AUTH_TOKEN/API_KEY 恰有一个非空（两者都有时因歧义不自动导入，可在 notices 提示手动新增；都没有则不导入）。名称如 `"当前 Claude 配置"`；models 为主模型优先的 primary+可选槽位去重。auto import 不主动联网。`new_default` 用 `settings::default_settings_path()` 与 `vault::default_vault_path()`。
- `recover_pending`（启动时）：若 `data.pending` 有值，调用 `settings::locate_record(settings_path, &record.changes)`。Apply：当前位置 After → `push_record(record)` 并清 pending（提示“已恢复上次已完成的切换记录”）；Before → 清 pending（提示“上次切换未写入 Claude 配置，已清理未完成记录”）；Mixed/无法读取 → **保留 pending**、不清除、不伪造记录，notices 添加醒目警告，后续 `apply`/`undo_last` 一律拒绝并提示“存在未完成的切换记录，请先检查 Claude 配置”。Undo：Before → 从 history 弹出对应最后一条（校验最后一条与 record 的 changes/created_at 相符；不符则按冲突保留 pending）并清 pending；After → 清 pending、保留 history；Mixed/错误按冲突保留。清理/推进后保存库；保存失败返回 Err（启动失败）比静默丢状态安全，错误含中文提示。`startup_notices` 按发生顺序记录恢复/自动导入提示。
- `save_provider(Some(id), draft)`：先从 `data.clone()` 更新（必须存在 id）；`vault.save(&new_data)` 成功才替换内存；失败返回 Err 且内存不变。`save_provider(None, ...)` 新增，返回新 id。自动导入/新增后不改变 Claude。`delete_provider` 同理；若不存在 Err。编辑正在使用的 Provider 只影响本工具库，不自动写 Claude。日志只记录脱敏后的供应商名/id/模型，绝不 Key。
- `apply(provider_id, model)`：若 `pending` 为 Some → 拒绝。查找 provider、确认 model 非空且在其 `models` 中（否则 Err）。guard：`find_running_claude()`；若 `!processes.is_empty()` → Err 明确“检测到正在运行的 Claude 会话（PID ...），请等待会话结束后再切换或撤销”；若 `!scan_complete` → Err 无法确认会话状态，已取消写入。构造 `ApplyTarget`；`settings::plan_apply`；错误直接转成安全中文。若 `plan.changes.is_empty()` → 返回 `already_active=true, record=None`，不写 Claude/不写历史/不需要 pending（可先完成 guard 或先 plan 均可，但不得写）。否则 record（时间本地 `YYYY-MM-DD HH:MM:SS`）→ 克隆 data 设 `pending=Some(PendingOperation::Apply{record})` → `vault.save`（失败则 Abort，Claude 未改）→ 提交内存 → **再次 guard**（防在写前日志期间新启动；若失败/运行中，尽力清 pending 并保存，返回 Err 且不写 Claude）→ `settings::apply_plan(&plan)`；失败则清 pending（保存失败也如实说明），返回错误（原子写失败时原配置应没变）。成功 → 在 data 中 `push_record(record.clone())`, `pending=None` → `vault.save`；若最终保存失败：返回错误但必须清楚区分“Claude 配置已更新，但本地历史保存失败，请重启应用核对状态”，内存保持/恢复 pending 语义以便阻止继续写入。成功返回 record Some。日志在操作关键节点写脱敏摘要（provider id/name, model, 变更 env 键名、结果；不记录值）。`already_active` 不写历史也不记成功切换（可信息日志）。
- `undo_last()`：pending → 拒绝。取 `history.last()`（无则 Err “没有可撤销的切换”）。guard 同上。`settings::plan_rollback(settings_path, record)`（冲突不写入，Err 告知配置已被修改无法安全撤销）。克隆 data 设 `pending=Some(PendingOperation::Undo{record})` → vault.save → 提交 → 再次 guard（失败清 pending）→ `settings::apply_plan` → 失败清 pending/Err；成功 → 弹出 history 最后一条（确认是同一 record），pending=None → vault.save；最终保存失败提示“Claude 配置已恢复，但本地历史保存失败，请重启应用核对状态”。成功返回被撤销的 record。日志脱敏。
- 写前日志恢复是防进程在“Claude 已改、本工具库未最终化”之间崩溃的保障；测试必须覆盖模拟 pending 的场景（可以直接构造 AppData 并通过 Vault.save 写入测试库，再调用 `with_paths`）。不要直接访问真实用户路径；测试全用 std 临时目录 + 自造配置/Key（不得真实 Key）。
- 测试（`#[cfg(test)]` 若方便也可放 `tests/` 自己的文件，但不要与其他工作流重叠）：至少覆盖：空库+当前配置自动导入；双认证键不自动导入；增改删供应商持久化；apply 成功写入正确 5 类字段并产生历史；无变化 already_active；运行中 guard 阻止逻辑要靠可注入？`AppService` 真实 guard 在测试机可能真有 Claude 运行——为避免依赖环境，service 可提供 `#[cfg(test)]` 的内部测试钩子/私有方法拆分纯流程，或 lead 后续用 fake 测试；不要杀掉真实 Claude，也不要为了让测试通过绕过 guard。主流程测试若真实 guard 阻止，接受并用内部结构测试 plan/pending/恢复，报告实际。撤销恢复 before 并弹历史；撤销冲突不改文件；pending Apply After/Before/Mixed 恢复；pending Undo Before/After/Mixed；vault 保存失败不落 Claude（可用不可写路径或目录占位模拟）；重复撤销；历史上限。不要 mock 掉核心逻辑只测 happy path。

## F. `src/log.rs` — 负责：integration 工作流（与 service 同一人）

```rust
pub fn log_line(level: &str, message: &str); // 业务日志入口，best-effort，不 panic
pub fn log_to_file(path: &std::path::Path, level: &str, message: &str) -> Result<(), String>; // 测试/复用
```

- 路径 `%LOCALAPPDATA%\ClaudeSwitch\claude-switch.log`；只写日志级别、本地时间和消息，自动创建目录；追加写入，单文件超 1 MiB 轮转为 `.log.old`（仅保留一份旧日志），不阻塞 UI（简单同步写小日志即可）。`log_line` 失败静默（不得把错误弹到用户界面或递归记录）。
- **脱敏是最后防线**：即使调用方误传，也要在写入前清理敏感模式：`Bearer <token>` → `Bearer [REDACTED]`；`sk-...` / `Bearer` 后的值不保留；`x-api-key:` 后的值 → `[REDACTED]`；不要记录请求/响应原文。业务调用只传已脱敏摘要（绝不传 Key 或原始配置）。测试：日志含中文/时间；`sk-secret...` 等被清理；轮转生效（可用小阈值内部函数测试，避免写 1MiB 很慢）。错误信息不含秘密。

## G. `src/ui.rs` + `src/main.rs` — 负责：ui 工作流

仅使用 Win32 API（`windows-sys`，不引入 WebView/Electron/egui/iced 等重依赖）和 `claude_switch` 库；`src/ui.rs` 实现 `pub fn run_ui() -> Result<(), String>`；`src/main.rs` 最小入口（release `#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]`，`mod ui;`，调用 `ui::run_ui()`，失败时用 MessageBoxW 显示错误，不写 stderr 给双击用户）。只改 `src/ui.rs` 和 `src/main.rs`；不要改 Cargo.toml/build.rs（如需 manifest 告诉 lead）。

**必须实现的用户功能与验收：**
1. 启动 `AppService::new_default()`；失败 MessageBox 中文错误后退出；启动 notices 可见（内联提示条或 MessageBox）。不要自动联网测试 Key。
2. 主窗口包含清晰中文标题/分区：**当前 Claude 配置**（配置文件路径、是否可用、当前供应商/Base URL、认证方式/掩码 Key、当前主模型、可选槽位/顶层 model 提示、配置检测 `checks` 的结果摘要）与 **供应商/模型**（供应商列表、所选供应商的模型列表及 Base URL/认证方式/掩码 Key 信息）、操作按钮。当前供应商推断只用于显示（用 base_url 匹配库中 provider；没有匹配就显示“未在供应商库中”或显示当前 Base URL/模型），不能自动修改 Claude。当前主模型来自 `detected.primary_model`（没有则显示“未设置”并辅以 top-level model 警告）。掩码用 `provider.masked_key()` / `mask_key`；绝不把明文 Key 放入任何窗口文本、状态栏、日志或 MessageBox。`DetectedConfig` 中的 auth_token/api_key 由 service 自动导入使用；UI 显示当前配置时只用 `mask_key` 生成的掩码。
3. 供应商管理：列表选择；新增、编辑、删除。编辑表单字段：名称、Base URL、认证方式下拉（Bearer / x-api-key）、API Key（密码样式编辑框；**编辑已有供应商时留空表示保留现有 Key**，新增时必填；不要预填明文 Key 到控件）、模型 ID 多行输入（每行一个；提示第一行/主模型为默认选择或单独说明）。保存走 `save_provider`，错误 MessageBox/内联提示且不静默；成功后刷新列表并保持合理选择。删除前 MessageBox 确认。至少有一个供应商时默认选择第一个，模型默认第一个；无供应商时显示引导“点击新增供应商”。表单可以用同窗口页面切换或独立模态窗口，但必须键盘/鼠标可用、Tab 顺序合理、中文可输入，取消不保存。编辑/删除不自动写 Claude。
4. Key 可用性检测：选中供应商+模型后点击“测试所选 Key”；后台线程调用 `netcheck::check_key(&provider_clone, model, &cancel)`（或 with_timeout 默认 15s），UI 线程不阻塞（窗口仍可拖动/重绘/按钮响应）。显示“检测中…（发送 hi，超时 15 秒）”和可用的“取消检测”；结果回来后显示 `summary`，按状态用颜色/文本区分成功/失败；禁止在 UI 展示 `reply_preview` 中未经处理的敏感内容（它已清理；可不显示或简短显示）。检测期间可切换选择/编辑？简单做法：检测期间禁用编辑/应用/再次检测，只允许取消和窗口操作；结果绑定到发起检测的 provider id + model，若选择已变则不误显示为当前选择（可显示“上次检测：<provider>/<model> ...”或直接丢弃结果并提示）。窗口关闭时置位 cancel；不得在 UI 线程同步网络调用。
5. 一键切换：选择供应商+模型后点击主按钮“应用所选模型到 Claude”。调用 `service.apply(provider.id, &model)`；成功且 `record=Some` 显示“已切换：供应商 / 模型。请新开 Claude 会话；运行中的旧会话不会被更改。”并刷新配置与撤销按钮；`already_active` 显示“当前 Claude 配置已是该供应商 / 模型，无需切换”。失败显示 service 的安全错误（尤其是运行中会话）；不得谎报成功、不自动重试、不强制写入。可在应用/撤销附近主动调用 `guard::find_running_claude()` 显示“检测到 N 个运行中的 Claude 会话，请结束后再切换”/“未检测到运行中的 Claude 会话”，刷新按钮/操作后重查；即使显示空闲也由 service 写入前再次校验。若扫描不完整提示无法确认，操作由 service 拒绝。
6. 撤销：显示“撤销上次切换”按钮，当 `last_record()` 存在时可用；旁边显示将撤销的摘要（如 `上次切换：<provider> / <model>`；不显示密钥）。点击调用 `service.undo_last()`；成功显示“已恢复到切换前的配置。请新开 Claude 会话。”并刷新配置；失败显示错误。不做隐藏自动备份/自动回滚。
7. 刷新：主界面有“重新检测配置/刷新”按钮或操作后自动刷新；重新 `inspect_claude()`、列表、last_record、guard 状态。显示上次操作状态以及成功/失败色彩区分。启动后如配置异常（解析失败/缺失）主界面仍能打开并显示错误，不应崩溃；可查看供应商库和报错。要能关闭窗口正常退出（WM_DESTROY/PostQuitMessage；释放自建 GDI 对象；取消网络检测）。

**窗口/实现要求：**
- 预想逻辑尺寸约 1060×700（可按 DPI 缩放；窗口需能在常见 1366×768/125% 缩放下使用，必要时按工作区限制缩放或允许调整大小）。使用系统 UI 字体（优先 `Microsoft YaHei UI`/`Segoe UI` 回退），高 DPI 感知（运行时 `SetProcessDpiAwarenessContext` 或告知 lead 加 manifest）。使用原生 static/edit/button/listbox/combobox 控件；CRT/API 全宽字符版本（`CreateWindowExW` 等）。不要自绘浏览器或加载图标/位图大资源；内存优先（见下）。
- 内存预算：空闲私有工作集目标 <10 MB，全过程（含检测期间）峰值 ≤30 MB 绝对上限 50 MB。不要引入重依赖或每帧重绘/轮询泄漏；定时器只用于检测结果轮询（如 50–100ms，仅检测期间）或低频 guard 状态；不持续高频率轮询。测试时 lead 会用系统性能计数器量化；UI 应尽量简单干净。勿用 `println!/eprintln!` 影响 GUI；日志走 log 模块（UI 可记录脱敏结果，但不记录 Key）。
- 所有输入通过 Win32 宽字符读取；空值/过长等由 service 返回错误并显示。不要 panic 崩溃；FFI unsafe 块加必要检查，处理 null HWND、`GetWindowTextLengthW` 等边界。窗口类注册/消息循环正确。使用 `WM_APP` 自定义消息或共享 `Arc<Mutex<Option<KeyCheckResult>>>`+timer 回收后台结果；确保后台线程不直接操作 UI 控件。
- 视觉：干净专业的原生分组，明确的按钮层级（应用为主按钮，删除为危险操作并确认），文字不重叠、不截断关键内容；长 Base URL/错误可用 tooltip/多行静态/只读编辑展示（tooltip 可选）。状态反馈可见且持久。
- 测试/验证：UI 代码本身可加纯逻辑测试（如展示映射/脱敏摘要）若合适；lead 将做真实 GUI 启动与交互验证。请在完成前至少确保 `cargo check --bin ClaudeSwitch`（或 `cargo build`）通过，并报告发现的 UI/服务接口问题。不要读写真实 `~/.claude` 做 UI 测试；不要启动真实 Claude 会话。

## H. v0.2 增量：模型列表拉取

本增量不改变既有配置写入边界：拉取模型列表只发起只读的 `GET /v1/models` 并把结果回填到当前供应商编辑框，不读写 Claude 的 `settings.json`；只有之后显式点击“保存供应商”/“应用”才会按既有流程写库/写配置。

```rust
// src/netcheck.rs（新增；与 check_key 共用校验、WinHTTP 传输与脱敏约定）
pub const MODELS_PAGE_LIMIT: usize = 1000;
pub const MAX_MODEL_PAGES: usize = 20;
pub const MAX_MODELS: usize = 5000;

pub enum ModelListStatus { Success, Empty, AuthFailed, Forbidden, PaymentRequired, RateLimited, EndpointUnavailable, BadRequest, ServerError, NetworkError, Timeout, Cancelled, ProtocolError, InvalidInput }

pub struct ModelListResult {
    pub status: ModelListStatus,
    pub http_status: Option<u16>,
    pub elapsed_ms: u64,
    pub summary: String,       // 固定中文模板 + 状态 + 耗时，不含 Key、响应体、请求头
    pub models: Vec<String>,   // 仅 Success 非空；跨页去重、保序
}

pub fn fetch_models(provider: &Provider, cancel: &AtomicBool) -> ModelListResult; // 默认总超时 15s
pub fn fetch_models_with_timeout(provider: &Provider, cancel: &AtomicBool, timeout: Duration) -> ModelListResult;
```

- 请求：`GET {base}/v1/models?limit=1000`，后续页追加 `&after_id=<urlencoded last_id>`；`Base URL` 的路径前缀保留。`base` 必须先通过 `normalize_base_url` 与 `validate_claude_base_url`；以 `/v1` 结尾的 OpenAI 兼容地址在发请求前返回 InvalidInput，并提示 Claude Code 的 Anthropic 兼容地址（例如 MiniMax 为 `https://api.minimax.cn/anthropic`）。回环/局域网私有地址的 Base URL 可经 http 使用直连（与 `check_key` 相同），公网仍要求 https 并走系统代理。认证与 `check_key` 一致且互斥：Bearer 只带 `Authorization: Bearer <key>`，API Key 只带 `x-api-key: <key>`；带 `anthropic-version: 2023-06-01`、`Accept: application/json`，无请求体；不跟随重定向。HTTP 402 映射为 PaymentRequired，固定中文提示“账户余额或套餐额度不足”，不读取或显示响应正文。
- 响应：仅 HTTP 200 解析 JSON；支持 `data[].id`，忽略非对象/缺 `id` 项，ID 去首尾空白，丢弃空、含控制字符或超过 200 字符的项；若 `data` 非空但没有任何有效 ID，按 ProtocolError。`has_more` 缺省为 false，非布尔为 ProtocolError；`has_more=true` 时必须有非空 `last_id`，游标重复或超过 20 页/5000 模型上限即 ProtocolError。`data=[]` 且无更多页为 Empty（成功但未返回模型）。
- 超时/取消与 `check_key` 同构：外层轮询总 deadline 与取消标志，内层线程执行阻塞 WinHTTP 请求并在翻页间检查取消；单响应体上限 1 MiB；错误摘要不包含响应正文、请求头或 Key；失败/Empty/Cancelled 时 `models` 返回空，由 UI 决定不覆盖原列表。
- UI：新增和编辑页都有“拉取模型列表”按钮，新增必填 Key；编辑时 Key 留空复用已保存 Key，输入新 Key 优先且仅用于本次临时拉取，不提前写库。拉取在后台线程执行，期间禁用当前页输入与保存/取消编辑按钮，但保留“取消拉取”；`WM_TIMER` 轮询结果。Success 用换行拼接结果覆盖模型文本框，仍须点击“保存供应商”落库；失败/空/取消保留原文本框并显示脱敏结果。离开编辑页/关闭窗口在拉取中应被拒绝或先取消并等待后台外层返回，后台线程不得直接操作控件。
