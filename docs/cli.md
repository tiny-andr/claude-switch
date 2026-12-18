# ClaudeSwitchCli（v1.1.0）

给 agent / 脚本用的无窗口控制台入口，与 `ClaudeSwitch.exe` 共用加密供应商库、Claude 配置、会话保护和撤销历史。供应商的新增/编辑仍在 GUI 完成；CLI 只选择已保存的供应商与模型。

## 最短流程

```powershell
# 1. 看已有供应商、模型及实际磁盘上的当前配置
ClaudeSwitchCli.exe providers --json

# 2. 应用（provider 用数字 ID，model 精确取自上一步的 models）
ClaudeSwitchCli.exe apply --provider 2 --model claude-opus-5-5 --json

# 需要时撤销上一次成功应用
ClaudeSwitchCli.exe undo --json
```

先关闭 GUI。写入成功或已是目标配置退出码都是 `0`；`apply` 不会等待正在活动的 Claude 会话，也不会绕过原有保护。应用/撤销后需新开 Claude Code 会话。

## 输出

省略 `--json` 是人读的短表格/几行结果；加 `--json` 时 stdout **只有一个紧凑 JSON 对象**，错误也如此，stderr 为空。任何输出都不含 Key、配置原文或请求头。

```json
{"ok":true,"schema":1,"command":"providers","pending":false,"providers":[{"id":2,"name":"Work","current":true,"default_model":"claude-opus-5-5","models":["claude-opus-5-5","claude-sonnet-5-5"]}]}
```

- `current` 与 GUI 的绿色「当前配置」同一判定，来自磁盘实际配置；最多一个 `true`。`pending` 为 `true` 表示有未解决的写前日志，apply/undo 会被阻止。

```json
{"ok":true,"schema":1,"command":"apply","already_active":false,"provider_id":2,"provider_name":"Work","model":"claude-opus-5-5","changed_fields":["ANTHROPIC_BASE_URL","ANTHROPIC_AUTH_TOKEN","ANTHROPIC_MODEL"],"next_action":"start_new_session"}
```

- `already_active:true` 时 `changed_fields` 为空、`next_action` 为 `none`，重复调用是幂等成功。
- 隐藏的旧版自动导入快照不出现在 `providers`，也不能通过 CLI 应用。

```json
{"ok":true,"schema":1,"command":"undo","undone_provider_id":2,"undone_provider_name":"Work","undone_model":"claude-opus-5-5","changed_fields":["ANTHROPIC_BASE_URL","ANTHROPIC_AUTH_TOKEN","ANTHROPIC_MODEL"],"next_action":"start_new_session"}
```

失败形状：

```json
{"ok":false,"schema":1,"command":"apply","error":{"code":"CLAUDE_BUSY","message":"Claude sessions are active or their state is unknown; nothing was written.","hint":"Wait until active Claude sessions finish or interrupt them, then retry.","retryable":true}}
```

## 退出码与错误码

|退出码|意义|
|---|---|
|0|成功；apply 的 already active 也算成功|
|2|命令行用法错误、供应商或模型不存在（`USAGE` / `PROVIDER_NOT_FOUND` / `MODEL_NOT_FOUND`）|
|3|可重试的占用：GUI/另一 CLI 在用（`APP_BUSY`）；Claude 会话活动或状态无法确认（`CLAUDE_BUSY`）|
|4|被阻止、不要原样重试：`PENDING_WRITE`、`NOTHING_TO_UNDO`、`UNDO_BLOCKED`|
|5|执行失败：`APPLY_FAILED`、`STATE_ERROR`、`LOCK_FAILED`；或 `PARTIAL_WRITE` / `PARTIAL_UNDO`，表示 Claude 已写但本地历史异常，勿盲目重试，先开 GUI 核对恢复|

参数解析/用法错误不会打开配置或供应商库；失败消息不回显任意未知参数，避免误传的 Key 出现在 stderr。`--help` 或 `--version` 同样不读写状态。

## 单写者与限制

- CLI 与 GUI 争用同一个会话级命名互斥体。GUI 开着时 CLI 立即返回 `APP_BUSY`；CLI 执行时 GUI 不会启动第二条写入路径。当前不做 GUI IPC、不自动关闭 GUI。
- 仅支持同一 Windows 用户会话；供应商库由 Windows DPAPI（CurrentUser）解密。不新增 provider、不直接接收/保存 Key。
- `apply/undo` 与 GUI 一样做两次 guard 检查，只有所有运行中的 Claude Code CLI 会话明确空闲才写入。调用方本身就是活动 Claude 会话时会被拒绝，这是安全边界。
- 每次调用只输出最终结构化结果，不打印进度动画或冗长日志；内部仍写原有脱敏日志。

## 验证

- 库单测通过注入空闲/忙碌 guard，在临时目录验证真实 `AppService` 落盘：apply → providers `current` → 幂等重复 apply → undo → 再 undo，以及部分写入错误映射、输出不含假 Key。
- `tests/cli_acceptance.rs` 真实启动 `ClaudeSwitchCli.exe`：在合成 profile/vault 验证 `providers --json`、人读表格、错误码、同互斥体 `APP_BUSY`；生产 guard 的 apply 在本机因有活动 Claude 会话返回 `CLAUDE_BUSY` 且合成配置不变。
- `cargo test --locked`：库 131 + GUI 113（另 1 个既有剪贴板 ignored）+ CLI 集成 1 + 原有集成 3 全部通过。
- release：`ClaudeSwitchCli.exe` 577024 字节；`ClaudeSwitch.exe` 沿用同一核心，GUI 行为未改。