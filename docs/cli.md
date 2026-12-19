# ClaudeSwitchCli（v1.1.0）

给 agent / 脚本用的无窗口控制台入口，与 `ClaudeSwitch.exe` 共用供应商库、Claude 配置、会话保护和撤销历史。供应商的新增/编辑仍在 GUI 完成；CLI 可选择已保存的供应商与模型，并在 Windows 与 Linux 上导出/导入供应商。

Windows 上提供 GUI（`ClaudeSwitch.exe`）与 CLI（`ClaudeSwitchCli.exe`）；Linux 上只构建与提供 `ClaudeSwitchCli`。

## 最短流程

```powershell
# 1. 看已有供应商、模型及实际磁盘上的当前配置
ClaudeSwitchCli.exe providers --json

# 2. 应用（provider 用数字 ID，model 精确取自上一步的 models）
ClaudeSwitchCli.exe apply --provider 2 --model claude-opus-5-5 --json

# 需要时撤销上一次成功应用
ClaudeSwitchCli.exe undo --json

# 备份 / 迁移已保存的供应商（导出文件为明文 JSON，含 Key）
ClaudeSwitchCli.exe export --out providers.json --json
ClaudeSwitchCli.exe import --in providers.json --json
```

```bash
# Linux 上是无 .exe 后缀的 ClaudeSwitchCli，用法相同
ClaudeSwitchCli providers --json
./ClaudeSwitchCli export --out providers.json --json
./ClaudeSwitchCli import --in providers.json --json
```

先关闭 GUI（Windows）。写入成功或已是目标配置退出码都是 `0`；`apply` 不会等待正在活动的 Claude 会话，也不会绕过原有保护。应用/撤销后需新开 Claude Code 会话。

## 输出

省略 `--json` 是人读的短表格/几行结果；加 `--json` 时 stdout **只有一个紧凑 JSON 对象**，错误也如此，stderr 为空。任何 stdout/stderr/日志输出都不含 Key、配置原文或请求头。唯一包含明文 Key 的文件是用户主动 `export` 生成的目标文件。

```json
{"ok":true,"schema":1,"command":"providers","pending":false,"providers":[{"id":2,"name":"Work","current":true,"default_model":"claude-opus-5-5","models":["claude-opus-5-5","claude-sonnet-5-5"]}]}
```

- `current` 与 GUI 的绿色「当前配置」同一判定，来自磁盘实际配置；最多一个 `true`。`pending` 为 `true` 表示有未解决的写前日志，apply/undo 会被阻止。

```json
{"ok":true,"schema":1,"command":"apply","already_active":false,"provider_id":2,"provider_name":"Work","model":"claude-opus-5-5","changed_fields":["ANTHROPIC_BASE_URL","ANTHROPIC_AUTH_TOKEN","ANTHROPIC_MODEL"],"next_action":"start_new_session","key_trust":"approved"}
```

- `already_active:true` 时 `changed_fields` 为空、`next_action` 为 `none`、`key_trust` 为 `not_attempted`，重复调用是幂等成功。
- 应用成功写入 Claude `settings.json` 后，会 best-effort 把本次写入 Key 的最后 20 个字符加入 Claude Code 信任文件 `~/.claude.json`（`$CLAUDE_CONFIG_DIR/.claude.json` 非空时优先，Windows 为 `%USERPROFILE%\.claude.json`）的 `customApiKeyResponses.approved` 并从 `rejected` 移除，只改该字段、保留其余内容，避免下次启动 Claude Code 再次询问是否信任该 Key。`key_trust` 报告结果：`approved` / `already_approved` / `skipped_short_key`（Key 少于 20 字符）/ `failed`（文件缺失且无法创建、只读或格式异常，只在日志记脱敏告警）；失败不影响退出码、切换结果或撤销，`undo` 也不改动该信任文件。
- 隐藏的旧版自动导入快照不出现在 `providers`，也不能通过 CLI 应用或导出。

```json
{"ok":true,"schema":1,"command":"undo","undone_provider_id":2,"undone_provider_name":"Work","undone_model":"claude-opus-5-5","changed_fields":["ANTHROPIC_BASE_URL","ANTHROPIC_AUTH_TOKEN","ANTHROPIC_MODEL"],"next_action":"start_new_session"}
```

## export / import 契约

### `export --out <FILE> [--force] [--json]`

- 读取本工具自己的供应商库（不读取/修改 Claude 的 `settings.json`，不运行会话 guard），在同一单写者锁下导出所有 **可见** 供应商；隐藏的旧版自动导入快照（名称为「当前 Claude 配置」）不导出。
- 目标文件是**明文 JSON**，顶层 `schema: 1`，每项字段为：

```json
{
  "schema": 1,
  "providers": [
    {
      "name": "Work",
      "base_url": "https://api.example.com/anthropic",
      "models_url": "https://api.example.com/v1",
      "auth": "bearer",
      "api_key": "sk-plaintext-key",
      "models": ["claude-opus-5-5", "claude-sonnet-5-5"],
      "default_model": "claude-opus-5-5"
    }
  ]
}
```

  - `models_url` 仅在已设置时出现；`default_model` 为 `models` 中的默认模型（第一个）。
  - 不包含内部 `id`、`history`、`pending`、settings 或任何 Claude 配置内容。
  - 输出文件含明文 API Key / Token，这是导出功能的目的；请妥善保管，不要提交到版本库或发给不可信的人。
  - Unix（含 Linux）上文件权限固定为 `0600`；写入使用同目录临时文件 + 原子重命名。
  - 目标已存在且未指定 `--force` 时返回 `EXPORT_EXISTS`（退出码 4），不写入、不覆盖原文件。
- `--json` 输出：

```json
{"ok":true,"schema":1,"command":"export","path":"/path/to/providers.json","providers":2}
```

人读输出只显示导出数量与路径，并提醒文件是明文且含 Key；任何 stdout/stderr 都不打印 Key。

### `import --in <FILE> [--json]`

- 读取 `export` 生成的同格式 JSON（`schema` 必须为 `1`，未知字段/缺失字段/非法供应商字段会被拒绝），校验每条供应商与现有库规则一致（Base URL 规范化、认证方式、Key、至少一个模型、`default_model` 必须出现在 `models` 中）。
- 在现有单写者锁下合并进供应商库，保存时仍执行完整性与原子写入校验。
- **不读取也不写入 Claude 的 `settings.json`，不运行 Claude 会话 guard**；即使 Claude 配置缺失或损坏，导入也能成功。
- 去重与改名：
  - 与现有供应商的 `name + base_url + auth + api_key` 完全相同：跳过（计入 `skipped`）。
  - `name + base_url` 相同但 Key/认证方式不同：新增，并自动改名为 `name (2)`、`name (3)`……（计入 `imported` 与 `renamed`）。
  - 其他情况直接新增（计入 `imported`）。
- `imported` 包含被改名的条目；`skipped` 与 `renamed` 是它的子集/并列计数。输出不含任何 Key：

```json
{"ok":true,"schema":1,"command":"import","imported":2,"skipped":1,"renamed":1}
```

### 安全提示

导出文件是明文 JSON，包含所有可见供应商的完整 Key/Token；`state.dat` 在 Linux 上同样按约定为明文 JSON（0600）。请限制文件权限与备份范围。CLI 的 stdout、stderr、日志与错误信息仍然严格不回显 Key；导入错误也不会回显文件里的 Key 内容。

## Linux 支持

Linux 只构建控制台 CLI（GUI、Win32 剪贴板、WinHTTP 网络检测与 Win32 guard 仍仅 Windows）：

```bash
cargo build --release --locked --bin ClaudeSwitchCli
# 产物：target/release/ClaudeSwitchCli
```

或 `cargo build --release --locked`（同时生成一个在 Linux 上仅打印提示并退出的 ClaudeSwitch 占位可执行文件；不编译任何 Win32 GUI 代码）。`build.rs` 在非 Windows 上跳过 rc/图标嵌入。

- Claude 配置路径：`$HOME/.claude/settings.json`（对应 Windows 的 `%USERPROFILE%\.claude\settings.json`）；`HOME` 未设置时给出明确错误。
- 本工具数据目录：`$XDG_DATA_HOME/claude-switch`（`XDG_DATA_HOME` 已设置且非空时），否则 `$HOME/.local/share/claude-switch`；对应 Windows 的 `%LOCALAPPDATA%\ClaudeSwitch`。
  - `state.dat`：Linux 上无 DPAPI，按约定保存 `AppData` 明文 JSON，文件权限固定 `0600`，临时文件 + 原子替换，加载/保存均执行与 Windows 相同的完整性校验。
  - `claude-switch.log`：脱敏业务日志；时间格式为本地时间 `YYYY-MM-DD HH:MM:SS`。
  - `claude-switch.lock`：单写者锁文件。
- 单写者锁：对数据目录下的 `claude-switch.lock` 做非阻塞 `flock(LOCK_EX | LOCK_NB)`；被占用时与 Windows 一样返回 `APP_BUSY`（退出码 3）。Linux 没有 GUI 进程。
- 会话 guard：扫描 `/proc` 识别 Claude Code CLI 进程（`claude`，以及命令行含 `@anthropic-ai/claude-code` 的 `node`/`bun`；排除 Claude Desktop 路径/名称），发现进程后运行 `claude agents --json`。判定语义与 Windows 相同：每个检测到的 PID 都必须明确为 `idle`；探测失败、超时、输出异常、缺少 PID 或非 `idle` 都返回 `CLAUDE_BUSY`（退出码 3）。

## 退出码与错误码

|退出码|意义|
|---|---|
|0|成功；apply 的 already active 也算成功|
|2|命令行用法错误、供应商或模型不存在、导入输入错误（`USAGE` / `PROVIDER_NOT_FOUND` / `MODEL_NOT_FOUND` / `INPUT_NOT_FOUND` / `INVALID_JSON`）|
|3|可重试的占用：GUI/另一 CLI 在用（`APP_BUSY`）；Claude 会话活动或状态无法确认（`CLAUDE_BUSY`）|
|4|被阻止、不要原样重试：`PENDING_WRITE`、`NOTHING_TO_UNDO`、`UNDO_BLOCKED`、`EXPORT_EXISTS`（导出目标已存在且未加 `--force`）|
|5|执行失败：`APPLY_FAILED`、`STATE_ERROR`、`LOCK_FAILED`、`EXPORT_FAILED`、`IMPORT_FAILED`；或 `PARTIAL_WRITE` / `PARTIAL_UNDO`，表示 Claude 已写但本地历史异常，勿盲目重试，先开 GUI 核对恢复|

错误码明细：

|错误码|退出码|触发条件|
|---|---|---|
|`USAGE`|2|参数错误、未知命令/选项（不回显未知参数）|
|`PROVIDER_NOT_FOUND` / `MODEL_NOT_FOUND`|2|apply 指定的供应商/模型不存在|
|`INPUT_NOT_FOUND`|2|`import --in` 指定的文件不存在|
|`INVALID_JSON`|2|导入文件不是合法 JSON、schema 不受支持、包含未知字段或供应商字段校验失败|
|`APP_BUSY`|3|单写者锁被 GUI 或另一 CLI 占用（Windows 命名互斥体 / Linux flock），可重试|
|`CLAUDE_BUSY`|3|检测到活动 Claude 会话，或扫描/`claude agents --json` 无法确认空闲，可重试|
|`PENDING_WRITE`|4|存在未解决的中断写入，apply/undo 被阻止|
|`NOTHING_TO_UNDO`|4|没有可撤销的成功切换|
|`UNDO_BLOCKED`|4|配置已被修改或当前状态不适合撤销|
|`EXPORT_EXISTS`|4|`export --out` 目标已存在且未提供 `--force`，未写入任何内容|
|`APPLY_FAILED` / `STATE_ERROR` / `LOCK_FAILED`|5|应用失败、本地数据读写失败、单写者锁创建/flock 失败|
|`EXPORT_FAILED` / `IMPORT_FAILED`|5|导出写入目标失败、导入文件读取或合并保存失败|
|`PARTIAL_WRITE` / `PARTIAL_UNDO`|5|Claude 配置已改动但本地历史异常，先核对再处理|

失败形状：

```json
{"ok":false,"schema":1,"command":"import","error":{"code":"INVALID_JSON","message":"Import file is not valid JSON or does not match schema 1 (line 1, column 2).","hint":"Use plain JSON produced by `ClaudeSwitchCli export` (schema 1).","retryable":false}}
```

参数解析/用法错误不会打开配置或供应商库；失败消息不回显任意未知参数，避免误传的 Key 出现在 stderr。`--help` 或 `--version` 同样不读写状态。

## 单写者与限制

- CLI 与 GUI 争用同一个单写者锁：Windows 上是会话级命名互斥体（GUI 开着时 CLI 立即返回 `APP_BUSY`，GUI 不会启动第二条写入路径）；Linux 上是数据目录锁文件上的非阻塞 `flock`。当前不做 GUI IPC、不自动关闭 GUI。
- Windows 供应商库由 DPAPI（CurrentUser）加密；Linux 上为 `0600` 明文 JSON（无 DPAPI）。`export`/`import` 在两端使用同一明文 JSON 格式，可用于跨平台迁移。
- `apply/undo` 与 GUI 一样做两次 guard 检查，只有所有运行中的 Claude Code CLI 会话明确空闲才写入。调用方本身就是活动 Claude 会话时会被拒绝，这是安全边界。
- `import` 不运行 guard、不读写 Claude 配置；它只合并本工具自己的供应商库。`export` 同样只读取供应商库。
- 每次调用只输出最终结构化结果，不打印进度动画或冗长日志；内部仍写原有脱敏日志。

## 验证

- 库单测通过注入空闲/忙碌 guard，在临时目录验证真实 `AppService` 落盘：apply → providers `current` → 幂等重复 apply → undo → 再 undo，以及部分写入错误映射、输出不含假 Key。
- `tests/cli_acceptance.rs` 真实启动 `ClaudeSwitchCli`：在合成 profile/vault 验证 `providers --json`、人读表格、错误码、单写者锁 `APP_BUSY`，以及真实进程 export → 删除 state.dat → import → providers 的完整往返、0600 权限、重复跳过与不触碰损坏的 settings.json。
- Linux 专项测试覆盖：`HOME`/`XDG_DATA_HOME` 默认路径、`state.dat` 明文模式 0600 与完整性校验、flock 占用/释放、伪 `/proc` 目录的确定性 guard 进程扫描与探测语义、日志本地时间格式。
- `cargo test --locked` 在 Linux 上全部通过（无 ignored 用例）；Windows GUI 测试仍保留并仅在 Windows 编译。