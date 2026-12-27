# ClaudeSwitch CLI（v1.2.3）

同一个 `ClaudeSwitch` 可执行文件既是 Windows 图形界面，也是给 agent / 脚本用的无窗口命令行入口；不再单独构建或发布独立的 CLI 可执行文件。GUI 与 CLI 共用供应商库、Claude 配置、写前日志、崩溃恢复和撤销历史。CLI 可自行新增/编辑/删除供应商、在线拉取模型列表并检测 Key，也可选择已保存的供应商与模型应用/撤销，并在 Windows 与 Linux 上导出/导入供应商。Windows 上还可用 `tools status` / `tools install` 检测或安装官方原生 Claude Code（与 GUI 工具面板共用后端）。`injector status` / `injector apply` / `injector restore` 在 Windows 与 Linux 上都可用，和 GUI 的 Claude 配置注入器共用同一套封闭预设、加密归属记录、写前日志与恢复规则。

Windows 只发布 `ClaudeSwitch.exe`；Linux 只构建 `ClaudeSwitch`。命令行子命令、参数、JSON 形状、错误码、退出码与原来单独发布的 CLI 完全一致，只是入口程序名改成主程序：以前脚本里调用旧 CLI 可执行文件的地方，全部换成 `ClaudeSwitch.exe <command>`（Linux 为 `ClaudeSwitch <command>`）即可。安装包不再包含第二个 exe；覆盖安装会删除旧版留在安装目录里的独立 CLI 副本，避免脚本继续调用过期的可执行文件。

## 入口与调用方式（Windows 单 exe）

- 无参数，或带登录自启标记 `--autostart`：启动图形界面（与以前双击/自启行为一致；已有 GUI 在运行时唤出它的窗口）。`--autostart` 只由登录启动项写入，出现该标记时不会被当作 CLI 参数解析。
- 带任意其它参数（子命令、`--help` / `-h` / `help`、`--version` / `version`、未知选项）：只走命令行入口，在初始化语言、运行锁、窗口和托盘之前完成分派，不显示任何 GUI。`--help`、`--version` 与用法错误不读写状态、不取锁。
- `--test-mode` 仍是编译期 `test-hooks` 门禁的专用参数，优先级高于以上两者，契约见 [test-hooks.md](test-hooks.md)。
- GUI 正在运行时从命令行执行子命令：仍按单写者锁规则立即返回 `APP_BUSY`（退出码 3），不会被当成"再次启动 GUI"去唤出窗口。
- 控制台输出：从管道、`>` / `<` 重定向、`Start-Process -RedirectStandardOutput` 或 `Command::output()` 启动时沿用继承的标准句柄；直接在 cmd / PowerShell 提示符里键入时，发布版 GUI 子系统 exe 会自动附着到父控制台（`AttachConsole(ATTACH_PARENT_PROCESS)`）来写 stdout/stderr，绝不新建控制台窗口。没有父控制台（例如从资源管理器直接拉起带参数的 exe）时不报错也不弹窗，命令照常执行并返回退出码，只是没有可显示的终端输出。
- 交互式 cmd / PowerShell 提示符按 PE 子系统判断是否等待，对 GUI 子系统程序可能不等待进程结束就显示下一个提示符，此时 `$LASTEXITCODE` / `%ERRORLEVEL%` 可能还是上一条命令的值；直接从管道、重定向、批处理或 `Command::output()` 等显式捕获输出的启动则会等待。**PowerShell 里只赋值而不接管道（`$r = ClaudeSwitch.exe providers --json`）既不等待也拿不到输出**；要等待并捕获，把输出接入管道：`$r = ClaudeSwitch.exe providers --json | Out-String`、`$providers = ClaudeSwitch.exe providers --json | ConvertFrom-Json`、`ClaudeSwitch.exe providers --json | Out-Host`，或用 `Start-Process -Wait -PassThru -RedirectStandardOutput <文件>` / .NET `Process` API（`RedirectStandardOutput = $true` 后 `ReadToEnd()` + `WaitForExit()`，退出码取 `ExitCode`）。cmd 在批处理里直接调用、用 `for /f` 捕获，或 `start /wait "" ClaudeSwitch.exe ...`。Linux 的 `ClaudeSwitch` 是普通控制台程序，没有此限制。

## 最短流程

```powershell
# 1. 新增供应商（Key 从文件读取；也可用 --key-stdin、--key-file - 或管道 stdin）
ClaudeSwitch.exe add --name Work --base-url https://api.example.com/anthropic --auth bearer `
  --models "claude-opus-5-5,claude-sonnet-5-5" --default-model claude-opus-5-5 --key-file .\key.txt --json

# 2. 在线拉取模型列表 / 检测 Key（都不打印 Key）
ClaudeSwitch.exe models --provider 2 --json
ClaudeSwitch.exe check --provider 2 --json

# 3. 编辑 / 删除供应商
ClaudeSwitch.exe edit --provider 2 --name "Work" --models "claude-opus-5-5,claude-sonnet-5-5" --json
ClaudeSwitch.exe remove --provider 2 --json

# 4. 看已有供应商、模型及实际磁盘上的当前配置
ClaudeSwitch.exe providers --json

# 5. 应用（provider 用数字 ID，model 精确取自上一步的 models）
ClaudeSwitch.exe apply --provider 2 --model claude-opus-5-5 --json

# 需要时撤销上一次成功应用
ClaudeSwitch.exe undo --json

# 备份 / 迁移已保存的供应商（导出文件为明文 JSON，含 Key）
ClaudeSwitch.exe export --out providers.json --json
ClaudeSwitch.exe import --in providers.json --json
```

```bash
# Linux 上是无 .exe 后缀的 ClaudeSwitch，用法相同
ClaudeSwitch providers --json
printf '%s\n' "$MY_KEY" | ClaudeSwitch add --name Work --base-url https://api.example.com/anthropic \
  --auth bearer --models "claude-opus-5-5,claude-sonnet-5-5" --key-stdin --json
./ClaudeSwitch models --provider 1 --json
./ClaudeSwitch check --provider 1 --json
./ClaudeSwitch export --out providers.json --json
./ClaudeSwitch import --in providers.json --json
```

先退出正在运行的 GUI（Windows；GUI 持有单写者锁时，同一 exe 的命令行入口会立即返回 `APP_BUSY`）。写入成功或已是目标配置退出码都是 `0`；`apply`/`undo` 直接写入，不检测 Claude Code 是否在运行。新写入的地址与 Key 会被运行中的会话采用；被删除的键、模型名变更以及新配置结构需新开 Claude Code 会话生效。

## 输出

省略 `--json` 是人读的短表格/几行结果；加 `--json` 时 stdout **只有一个紧凑 JSON 对象**，错误也如此，stderr 为空。任何 stdout/stderr/日志输出都不含 Key、配置原文或请求头。唯一包含明文 Key 的文件是用户主动 `export` 生成的目标文件。

```json
{"ok":true,"schema":1,"command":"providers","pending":false,"providers":[{"id":2,"name":"Work","current":true,"default_model":"claude-opus-5-5","models":["claude-opus-5-5","claude-sonnet-5-5"]}]}
```

- `current` 与 GUI 的绿色「当前配置」同一判定，来自磁盘实际配置；最多一个 `true`。`pending` 为 `true` 表示有未解决的写前日志，apply/undo 会被阻止。
- 隐藏的旧版自动导入快照不出现在 `providers`，也不能通过 CLI 应用、导出、编辑、删除、拉取模型或检测 Key。

```json
{"ok":true,"schema":1,"command":"apply","already_active":false,"provider_id":2,"provider_name":"Work","model":"claude-opus-5-5","changed_fields":["ANTHROPIC_BASE_URL","ANTHROPIC_AUTH_TOKEN","ANTHROPIC_MODEL"],"next_action":"start_new_session","key_trust":"approved"}
```

- `already_active:true` 时 `changed_fields` 为空、`next_action` 为 `none`、`key_trust` 为 `not_attempted`，重复调用是幂等成功。
- 每次非幂等 `apply` 都把主模型同时写入 `ANTHROPIC_DEFAULT_OPUS_MODEL`、`ANTHROPIC_DEFAULT_SONNET_MODEL`、`ANTHROPIC_DEFAULT_HAIKU_MODEL`、`CLAUDE_CODE_SUBAGENT_MODEL`、`ANTHROPIC_DEFAULT_FABLE_MODEL`（已有不同值会被覆盖，新增键出现在 `changed_fields`）；已存在的 `ANTHROPIC_SMALL_FAST_MODEL` 同步为主模型，但不存在时不创建。不会写 `CLAUDE_CODE_SUBAGENT_MODEL_FORCE`。`undo` 逐项恢复旧值或删除当时新增的键。
- 上下文窗口：所选模型已核实的窗口不低于 1,000,000 token 时，写入主模型与各档槽位的模型 ID 统一追加 `[1m]` 后缀（例如 `vendor/model-x[1m]`；已有该后缀则不重复，大小写不敏感），且不写 `env.CLAUDE_CODE_MAX_CONTEXT_TOKENS`。`changed_fields` 中各模型槽位的新值即带后缀；切换历史与 `undone_model` 仍保留供应商的原始模型 ID，`providers` 的 `current` 判定也按去掉后缀后的 ID 匹配。已写入 `[1m]` 的配置重复 `apply` 同一模型是幂等成功。已核实窗口低于 1M 时保留原模型 ID，并写入 `env.CLAUDE_CODE_MAX_CONTEXT_TOKENS`（纯十进制字符串），`changed_fields` 相应包含该键。窗口来源优先使用供应商模型列表返回的已核实整数（`limit.context`、`context_window`、`contextWindow`、`context_length`、`contextLength`、`max_context_tokens`、`max_context_length`、`max_input_tokens`、`input_token_limit`、`max_model_len`、`context_size`、`top_provider.context_length`），其次按 Base URL 使用打包的 models.dev 快照，自定义网关仅采用全局无歧义的值。
- 输出上限同理：优先使用供应商模型列表声明的整数最大输出（Anthropic Models API `max_tokens`，以及 `max_output_tokens`、`max_completion_tokens`、`maxOutputTokens`、`max_output_length`、`output_token_limit`、`limit.output`、`top_provider.max_completion_tokens`），其次打包的 models.dev `limit.output` 快照。只接受 1024–100000000 的整数；`apply` 把 `min(值, 128000)` 写入 `env.CLAUDE_CODE_MAX_OUTPUT_TOKENS`（十进制字符串），这是 Claude Code 对未识别模型 ID 的上限。自定义网关只有所有匹配该模型 ID 的目录条目折算到该上限后一致时才采用；例如不同供应商报 393216 与 384000 都折算为 128000，可以采用；64000 与 128000 有分歧则不猜。输入与输出字段严格分开解析，不会互相当作上限。
- 某类元数据两边都查不到时不猜、不写入该键，也不会拿另一类上限代替；上次由 ClaudeSwitch 写入的输出/上下文旧值仍原样留在配置中时才会清除，用户手改或自行设置的值保留。`undo` 对新增的这些键删除、对被改值的键恢复旧值。`CLAUDE_CODE_AUTO_COMPACT_WINDOW` 不由此流程自动写入，配置注入器也不再提供该项；文件中已有的该键保持不动。
- GUI 拉取模型列表时识别并随供应商保存上述两类已核实整数；CLI `models` 只展示列表，不写供应商库。元数据保存在加密库并随 `export`/`import` 的可选字段往返，内容不会写进日志或新拼出其他 Claude 配置字段。
- 删除直接执行：`apply`/`undo` 需要移除的受管 env 键直接从 `settings.json` 删除，不写 `""` 占位，不等待任何会话状态。运行中的 Claude Code 会话不会采用被删除的键与模型名变更；这些变更和已删除的键在新开的会话中生效。`changed_fields` 报告被移除的字段；`already_active` 与幂等语义不变。
- 应用成功写入 Claude `settings.json` 后，会 best-effort 把本次写入 Key 的最后 20 个字符加入 Claude Code 信任文件 `~/.claude.json`（`$CLAUDE_CONFIG_DIR/.claude.json` 非空时优先，Windows 为 `%USERPROFILE%\.claude.json`）的 `customApiKeyResponses.approved` 并从 `rejected` 移除，只改该字段、保留其余内容，避免下次启动 Claude Code 再次询问是否信任该 Key。`key_trust` 报告结果：`approved` / `already_approved` / `skipped_short_key`（Key 少于 20 字符）/ `failed`（文件缺失且无法创建、只读或格式异常，只在日志记脱敏告警）；失败不影响退出码、切换结果或撤销，`undo` 也不改动该信任文件。

```json
{"ok":true,"schema":1,"command":"undo","undone_provider_id":2,"undone_provider_name":"Work","undone_model":"claude-opus-5-5","changed_fields":["ANTHROPIC_BASE_URL","ANTHROPIC_AUTH_TOKEN","ANTHROPIC_MODEL"],"next_action":"start_new_session"}
```

## tools 契约（Windows，Claude Code 原生安装与状态）

`tools` 与 GUI 的「工具」面板共用 `claude_switch::tools`。它只安装、检测和提示，不登录、不保存或读取 Claude 凭据，也不改写已有健康安装。唯一通道是官方默认 `latest`；没有 `--channel` 或镜像选项。

```powershell
ClaudeSwitch.exe tools status claude-code --json    # 只读：版本、真实二进制路径、默认通道更新提示
ClaudeSwitch.exe tools install claude-code --json   # 没装时委托官方原生安装；已安装时 no-op
ClaudeSwitch.exe tools status claude-code           # 人读短输出（英文）
```

### `tools status claude-code [--json]`

- 只读，不打开供应商库、不取单写者锁、不读写 `settings.json`。扫描当前 PATH（并合并注册表里的当前用户 PATH）：目录中的 `claude.exe` 直接作为候选；npm 的 `claude.cmd` / `.ps1` / `claude` 外壳解析到其 `node_modules/@anthropic-ai/claude-code/bin/claude.exe` 真实二进制。`%USERPROFILE%\.local\bin\claude.exe` 即使不在 PATH 也会检测并追加到列表。每份候选只运行一次带 8 秒超时的 `claude.exe --version`，不启动交互会话。
- `source`：`native`（官方原生的固定位置）、`npm`（npm 外壳及其捆绑 exe）、`other`（PATH 中其他直接的 `claude.exe`）。`binary_path` 永远是实际探测的 exe，不把 npm 的 `.cmd` 外壳当二进制；`launcher_path` 仅 npm 项返回。`healthy` 表示 `--version` 输出了合法版本；失败项的 `issue` 为 `not_found` / `spawn_failed` / `timed_out` / `nonzero_exit` / `invalid_output`，不回显原始输出。
- 顶层 `version` / `binary_path` / `source` / `on_path` 是主项（PATH 首个命中，即使它已损坏；否则第一份健康项；再否则第一份项）。`installed` 为是否存在任意健康安装；`multiple` 表示发现多份；`installations` 保留全部项及顺序。只有 `--version` 成功且无错误项才算健康，因此无版本、超时或损坏都不会被当作「未安装」而被覆盖。

成功 JSON（VM 实测形状）：

```json
{"ok":true,"schema":1,"command":"tools.status","tool":"claude-code","supported":true,"installed":true,"version":"2.1.353","binary_path":"C:\\Users\\admin\\.local\\bin\\claude.exe","source":"native","on_path":true,"multiple":false,"installations":[{"source":"native","version":"2.1.353","binary_path":"C:\\Users\\admin\\.local\\bin\\claude.exe","on_path":true,"healthy":true}],"update":{"channel":"latest","state":"up_to_date","installed_version":"2.1.353","latest_version":"2.1.353","http_status":200,"elapsed_ms":1199}}
```

- 有健康安装版本时才查询更新。仅对固定官方地址 `https://downloads.claude.ai/claude-code-releases/latest` 发起匿名 HTTPS GET：不发送 Key、Cookie 或凭据，总预算 15 秒，响应正文最多接受 128 字节的纯 ASCII 版本号（多余内容一律视为无效），不跟随重定向，校验系统默认 HTTPS 证书。`update.channel` 恒为 `latest`；`state` 为 `up_to_date`（安装版本等于或新于最新正式版）、`update_available`（给出 `latest_version`）、`unknown`（给出 `reason`，绝不冒充最新）或 `not_applicable`（未安装健康版本，此时不发请求）。`reason` 为 `timeout` / `network` / `http_error` / `invalid_response` / `too_large`；HTTP 非 200 时保留 `http_status`。更新只是提示：本命令不运行 `claude update`，也不修改安装。离线、代理失败或响应异常时仍是 `ok:true` 的本地状态读取，退出码 0，`update.state:"unknown"`。这次是 ClaudeSwitch 自己的在线动作，路由与 CLI 的 `models` / `check` 相同：需要查询时只读数据目录的 `proxy.dat`（不创建、不修改），存在且 `enabled=true` 时显式走保存的 SOCKS5 或 HTTP 代理，不回退系统/环境代理，代理认证失败或代理不可达映射为 `reason:"network"`、超时映射为 `timeout`；`enabled=false` 时直连并忽略残留字段；没有 `proxy.dat` 时保留旧行为（Windows 跟随 WinHTTP 系统代理，其他平台跟随环境代理）。`proxy.dat` 损坏或不可读时返回 `STATE_ERROR`（退出码 5），不会静默改为直连。
- 未安装时 `installed:false`，顶层 `version` / `binary_path` / `source` 为 `null`，`update.state` 为 `not_applicable`，`latest_version:null`，不访问网络。非 Windows 返回 `supported:false` 的同形只读结果。人读输出使用 `Claude Code: installed (<source>)` / `not installed` / `installation found but not usable`、`Version`、`Issue`、`Binary`、`Launcher`、`PATH`、`Update` 等短行；平台不支持时只输出 `Claude Code tooling: unsupported on this platform`。

### `tools install claude-code [--json]`

- 先获取与 GUI/其他 CLI 共用的单写者锁（GUI 开着时立即 `APP_BUSY`，退出码 3，可重试），但不读写供应商库或 Claude 配置，也不检测 Claude Code 是否在运行。非 Windows 返回 `UNSUPPORTED_PLATFORM`（退出码 5）。
- **没有健康安装**时，用系统自带的 `%SystemRoot%\System32\WindowsPowerShell\v1.0\powershell.exe` 无窗口、无配置、非交互地执行官方文档的默认脚本 `irm https://claude.ai/install.ps1 | iex`。不调用 npm/Node/Git，不提权、不写系统 PATH、不创建后台服务、不自动登录。这个官方 PowerShell 进程自行按它的网络设置下载安装脚本与 Claude Code，不经过 ClaudeSwitch 的应用内代理，ClaudeSwitch 也不把 `proxy.dat` 中的代理设置或凭据传给它；`tools install` 不会为了安装而新增任何自己的联网请求。脚本输出只用于判断退出状态，不转发、不写日志。结束后重新扫描并实际运行 `%USERPROFILE%\.local\bin\claude.exe --version` 复核；成功才报告 `version`。只有该原生目录不在用户 PATH 时才追加到 `HKCU\Environment\Path` 末尾（保留原值为 `REG_EXPAND_SZ` 或其他条目里的 `%USERPROFILE%` 等变量、不重复、不碰系统 PATH），并广播环境变更；已经打开的旧终端/其他进程可能仍需重开。
- **已有健康安装**（native、npm 或 other）时绝不运行安装器，不覆盖、不迁移、不更新、不卸载；返回 `already_installed:true`、该实际版本与二进制路径、`path_added:false`。唯一附带动作是原生安装若健康却不在用户 PATH，则补登记该目录，此时 `already_installed:true`、`path_added:true`、`on_path:true`，未重装任何文件。
- 已有**无法运行**的 npm/其他安装时返回 `INSTALL_UNUSABLE`（退出码 4，不可原样重试），不做并排安装。无法运行的官方原生安装（例如上次中断/复核失败）允许显式再次运行官方安装器修复；`INSTALL_VERIFY_FAILED` 后重试也可走此路径。若原生复核已健康、仅 PATH 登记失败，重试只修复 PATH，不再下载或覆盖二进制。

成功 JSON（VM 实装形状）：

```json
{"ok":true,"schema":1,"command":"tools.install","tool":"claude-code","channel":"latest","already_installed":false,"version":"2.1.353","binary_path":"C:\\Users\\admin\\.local\\bin\\claude.exe","source":"native","on_path":true,"path_added":true}
```

- `already_installed:false` 表示本次委托安装器并新复核到原生版；`already_installed:true` 表示原本已有健康安装。`path_added` 只表示本次是否真的在用户 PATH 追加了条目。人读输出在已安装且无需改动时写明 `no changes were made`；仅补 PATH 时写明加入了当前用户 PATH，并提示新开终端使用 `claude`。安装结束于已验证的原生二进制，不执行 `claude` 登录。

|错误码|退出码|retryable|触发条件与处理|
|---|---|---|---|
|`UNSUPPORTED_PLATFORM`|5|false|非 Windows；安装属于 Windows 功能|
|`INSTALL_UNUSABLE`|4|false|找到无法运行的非原生安装；先由用户修复/移除，不覆盖|
|`POWERSHELL_MISSING`|5|false|找不到运行官方脚本所需的 Windows PowerShell 5.1|
|`INSTALL_LAUNCH_FAILED`|5|true|无法启动 PowerShell（策略/安全软件/系统限制）|
|`INSTALL_FAILED`|5|true|官方安装器非零退出或异常终止；消息仅含分类与可选退出码，不含安装器原始输出|
|`PATH_UPDATE_FAILED`|5|true|原生二进制已复核，但写当前用户 PATH 失败；重试只补 PATH|
|`INSTALL_VERIFY_FAILED`|5|true|安装器结束但未复核到可运行的原生二进制；稍后重试修复|

参数错误（未知工具、额外参数、`--channel`、`tools update` 等）退出码 2、错误码 `USAGE`，`command` 为 `tools`。失败 JSON 沿用统一 `{ok:false,schema,command,error:{code,message,hint,retryable}}` 形状。人读错误只写 stderr。

## injector 契约（Claude 配置注入器）

```powershell
ClaudeSwitch.exe injector status --json
ClaudeSwitch.exe injector apply --hide-attribution --disable-auto-updater --json
ClaudeSwitch.exe injector restore --json
```

`injector` 与 GUI「工具 → Claude 配置注入器」共用 `AppService::inspect_injector` / `update_injector`、加密的归属记录（`state.dat` 内的 `injector`）与 `pending` 写前日志，不另写一套 JSON 编辑或存储。与供应商 `apply` 一样直接读写，不检测 Claude Code 是否在运行；新开 Claude Code 会话后生效。CLI 只接受下表的封闭预设，没有任意键值、原始 JSON 输入或文件路径选项。

| 选项 | 字段 id | `settings.json` 位置 | 写入的值（精确 JSON） |
|---|---|---|---|
| `--disable-artifact` | `disable_artifact` | `env.CLAUDE_CODE_DISABLE_ARTIFACT` | 字符串 `"1"` |
| `--default-mode <MODE>` | `default_mode` | `permissions.defaultMode` | 字符串，只接受 `default` / `acceptEdits` / `plan` / `auto` / `dontAsk` / `bypassPermissions` |
| `--disable-nonessential-traffic` | `disable_nonessential_traffic` | `env.CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC` | 字符串 `"1"` |
| `--hide-attribution` | `hide_attribution` | 顶层 `attribution` 对象 | 完整替换为 `{"commit":"","pr":"","sessionUrl":false}`，不合并成员 |
| `--disable-auto-updater` | `disable_auto_updater` | `env.DISABLE_AUTOUPDATER` | 字符串 `"1"` |

- 不提供 `CLAUDE_CODE_AUTO_MODE_SERVER`、`modelSettings.*.autoCompactWindow` 或任何 `_MODEL_NAME` 写入。`auto_compact_window` / `CLAUDE_CODE_AUTO_COMPACT_WINDOW` 已退役：不出现在 `status`，不接受为选项，普通更新不会写入或删除它；它只留在旧库/旧 pending 的归属记录中，显式 `injector restore`（或 GUI 全部恢复）才会按记忆的原值还原或删除并释放归属。文件中已有的该键在普通 `apply` 中原样保留。
- 其余环境变量、模型槽位、权限对象其他成员与无关内容及原有格式都保持原样；字符串预设只写表内字面值，不会把 `"0"`、`"true"` 等当成关闭选项。`--default-mode` 区分大小写且不接受缩写。

### `injector status [--json]`

- 取得与 GUI 共用的单写者锁（被占用返回 `APP_BUSY`，退出码 3），读当前用户 Claude `settings.json` 与本地注入器记录，报告五项预设的实时磁盘值、归属和待处理事务状态；不改写 `settings.json` 或暂存任何选择。配置文件缺失、不可读、JSON 损坏或结构不支持时返回 `STATE_ERROR`（退出码 5），不输出文件内容。
- `--json` 成功输出固定顺序的五个字段：

```json
{"ok":true,"schema":1,"command":"injector.status","pending":false,"fields":[{"id":"disable_artifact","path":"env.CLAUDE_CODE_DISABLE_ARTIFACT","type":"string","allowed":["1"],"state":"absent","value":null,"owned":false,"applied":false},{"id":"default_mode","path":"permissions.defaultMode","type":"string","allowed":["default","acceptEdits","plan","auto","dontAsk","bypassPermissions"],"state":"absent","value":null,"owned":false,"applied":false},{"id":"disable_nonessential_traffic","path":"env.CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC","type":"string","allowed":["1"],"state":"absent","value":null,"owned":false,"applied":false},{"id":"hide_attribution","path":"attribution","type":"object","allowed":["{\"commit\":\"\",\"pr\":\"\",\"sessionUrl\":false}"],"state":"absent","value":null,"owned":false,"applied":false},{"id":"disable_auto_updater","path":"env.DISABLE_AUTOUPDATER","type":"string","allowed":["1"],"state":"absent","value":null,"owned":false,"applied":false}]}
```

  - `pending`：存在任何未解决的中断写入（供应商切换或注入）时为 `true`；此时 `apply` / `restore` 返回 `PENDING_WRITE`，`status` 仍可用来核对。
  - `type`：该字段所管值的 JSON 类型，`hide_attribution` 是唯一的 `object`，其余均为 `string`。`allowed` 是完整封闭预设列表；`hide_attribution` 的对象预设以规范紧凑 JSON 字符串列出。
  - `state`：`absent` 表示未设置；`present` 表示现值属于 `allowed`，此时 `value` 只回显该规范预设值（身份、署名等外部对象只有恰好等价于关闭预设时才算 `present`）；`other` 表示存在同类型的其他值（例如 `default_mode` 为 `plan`、`disable_artifact` 为 `"0"`，或其他成员的 `attribution` 对象），`value` 固定为 `null`，不回显外部配置；`unsupported` 表示该位置或包含它的容器 JSON 类型不对（例如 `attribution` 不是对象或 `env` 不是对象），`value` 也为 `null`，且注入器不会接管。
  - `owned`：本地库是否有本工具对这项的归属记录（包括旧版遗留但已退役的项不在此输出中）；单看 `owned` 不代表现值未被外部改动。`applied`：`owned` 且磁盘现值仍与上次写入值完全相同（对象按规范 JSON 语义比较）。未托管但与预设同值的 `present` 字段 `owned:false`、`applied:false`，可直接显式接管（只记归属，不重写文件）。
- 人读输出是 `FIELD / STATE / OWNED / APPLIED / VALUE` 短表，只显示 `id`、状态、归属、是否生效与允许回显的预设值；不打印 Claude 配置的其他字段。`pending:true` 时末尾有英文警告行。退出码 0。

### `injector apply <presets> [--takeover] [--allow-bypass-permissions] [--json]`

- 必须至少指定一个预设选项，可任意组合；重复同一预设、给无值开关加 `=值`、不支持的权限模式、未知选项或把确认开关单独使用都返回 `USAGE`（退出码 2），不打开配置或库。人读与 `--json` 都可用。
- **`apply` 声明完整目标状态**：列出的预设写入（或显式接管同值），未列出的预设若由本工具托管则还原/删除并释放归属，未托管的磁盘原值一律不动。例子：先 `apply --hide-attribution --disable-auto-updater`，再 `apply --hide-attribution`，第二步只还原 `env.DISABLE_AUTOUPDATER`，署名保持隐藏；要一次还原全部请用 `injector restore`。这允许调用方幂等地声明所需组合，而不是在 CLI 里模拟 GUI 的逐行暂存。
- 新写入字段的先前值不存在时记为缺失；容器 `env` / `permissions` 只在原本不存在且由本工具新建时记录，最后一项离开后仅在仍为空且确属本次创建时清理。`attribution` 是顶层整体对象值，替换时删除旧对象的全部成员并只写固定三成员，不合并。
- 显式选择与磁盘相同的未托管值（包括 `--hide-attribution` 对应已有的语义等价对象，或 `--default-mode plan` 对应已有 `"plan"`）：属于显式同值接管，不检查也不需要 `--takeover`，只记录归属和原值，不改写 `settings.json`（对象成员顺序/空白差异也不算改写）；但 `bypassPermissions` 例外，见下一条。重复执行同一已托管目标完全幂等，不写配置或归属。
- `--takeover`：允许替换**不同**的未托管现值（字符串或对象，按所管类型）。缺少该开关时整笔拒绝、`settings.json` 与库均不变，返回 `CONFIRM_REQUIRED`（退出码 4），提示加 `--takeover`；原值第一次被接管前的完整值（对象取规范紧凑形式）记入加密库，之后还原恢复该完整旧值，内部空白/成员顺序可能规范化为紧凑形式，语义不变。没有需要接管的值时传了也无害，不会借机接管未列出的字段。
- `--allow-bypass-permissions`：`bypassPermissions` 会跳过大部分权限确认与安全检查，是单独的高风险选择。无论新写缺失字段、接管不同的已有模式，还是接管本来就等于 `bypassPermissions` 的未托管值，缺少该开关都整笔拒绝并返回 `CONFIRM_REQUIRED`（退出码 4，提示加此开关）；标志本身不会开启该模式，仍需显式 `--default-mode bypassPermissions`（若原值不是它还需要 `--takeover`）。它不会批准其他预设的接管。
- 值类型/容器类型错误（如 `attribution` 是字符串/数组、`env` 不是对象、环境变量现有值不是字符串）：即使带 `--takeover` 也拒绝为 `INJECTOR_UNSUPPORTED`（退出码 4），绝不把错误类型值记为原值或覆盖。
- 任一已托管字段被其他程序修改或删除（包括 `restore` 时）：在写入前整笔拒绝为 `INJECTOR_CONFLICT`（退出码 4），不部分更新、不覆盖外部修改，归属记录保持原样，供核对后处理。任何需要写盘/改库的注入事务都先写 `pending` 记录再原子替换，失败/中断沿用 `AppService` 恢复规则。存在任何 `pending` 返回 `PENDING_WRITE`（退出码 4）。
- 成功 `--json`：

```json
{"ok":true,"schema":1,"command":"injector.apply","changed_fields":["hide_attribution","disable_auto_updater"],"next_action":"start_new_session"}
```

  - `changed_fields` 是本次实际改动的字段 id（不是环境变量名），按上表字段顺序；实际未改 `settings.json` 时为空数组（包括显式同值只记归属、重复已生效的 `apply`）。`next_action` 在配置字节实际改变时为 `start_new_session`，否则为 `none`。
  - 人读成功：有改动输出 `Injector updated.`、`changed: ...`、`next: start a new Claude Code session.`；仅记归属/无字节改动输出 `Injector: no settings changed.`。
- 任何错误输出只含固定的分类消息与提示，**不回显已有外部值、配置原文或库密文**（例如拒绝接管时不会打印原 `attribution` 对象）；stdout/stderr 只含以下固定英文消息或既有统一错误形状。失败不会返回成功 DTO。
- `INJECTOR_FAILED`（退出码 5）：写前日志/归属库保存失败，或原子写入 Claude 配置失败且未提交本次改动（服务会尽力清掉本次未提交的 pending）。提示先检查权限/格式/数据目录并用 `status` 核对。`PARTIAL_WRITE`（退出码 5）：Claude 配置已实际写入，但最终本地注入记录保存失败；不可盲目重试，先打开 GUI 或检查后恢复（与供应商 apply 的部分写入同类，`command` 为 `injector.apply`）。

### `injector restore [--json]`

- 不带预设参数，不接受 `--takeover` / `--allow-bypass-permissions`；等价于完整目标状态为「五项都不注入」。只处理本工具托管的字段（含旧版仍记录的 `auto_compact_window`）：字符串恢复首次接管前的原值或删除原先缺失的键；`attribution` 恢复记忆的完整原对象，原先缺失则删除。若容器由本工具创建且恢复后为空则清理；不删除外部原有空容器或任何未托管字段。被外部修改的托管字段拒绝为 `INJECTOR_CONFLICT`；`pending` 阻止为 `PENDING_WRITE`。不检测 Claude Code 是否运行。
- 成功 `--json` 示例：`{"ok":true,"schema":1,"command":"injector.restore","changed_fields":["hide_attribution","disable_auto_updater"],"next_action":"start_new_session"}`。`changed_fields` 只列实际改动的字段（含旧版 `auto_compact_window` 若被还原/删除）；没有可改字节（无托管项、原值已等于当前值、或只是释放同值接管）时为空，`next_action` 为 `none`。再次 `restore` 幂等。
- 若所有被删项原先都不存在且外部未修改其他内容，最后一项恢复后文件回到原字节（包括原换行/缩进/末尾换行）；原有字符串按原字节写回，原有 `attribution` 对象按规范紧凑 JSON 写回完整原值。人读有改动输出 `Injector restored.`、`changed: ...`、`next: start a new Claude Code session.`；无改动输出 `Injector: no settings changed.`。
- 常见错误与 `apply` 相同：`INJECTOR_CONFLICT` / `CONFIRM_REQUIRED` / `INJECTOR_UNSUPPORTED` 为退出码 4 的阻止（`restore` 自身只会遇到冲突或 pending），`PENDING_WRITE` 为退出码 4，`STATE_ERROR` / `INJECTOR_FAILED` / `PARTIAL_WRITE` 为退出码 5。

### `injector` 错误码补充

|错误码|退出码|retryable|触发条件与处理|
|---|---|---|---|
|`CONFIRM_REQUIRED`|4|false|未带 `--takeover` 却要替换不同外部值，或未带 `--allow-bypass-permissions` 却写入/接管 `bypassPermissions`；均未写入。按提示补明确确认开关后重试。|
|`INJECTOR_CONFLICT`|4|false|已托管字段被外部改动/删除，整笔未写入；先核对 `settings.json` 再决定，不要盲目重试。|
|`INJECTOR_UNSUPPORTED`|4|false|现值/容器类型错误，注入器不会接管；需用户在 Claude 配置自行处理该值。|
|`INJECTOR_FAILED`|5|false|注入事务在提交前保存记录、写前日志或原子替换失败；检查权限、格式与数据目录，用 `injector status` 核对。|
|`PARTIAL_WRITE`|5|false|`apply`/`undo`/`injector apply` 已写配置但本地历史或注入记录未保存；不要盲目重试，打开 GUI 核对恢复。|
|`STATE_ERROR`|5|false|`injector status` 无法读取/解析 Claude 配置，或后端报告本地状态损坏/不可读；不回显配置内容。|

## add / edit / remove 契约

### `add --name <NAME> --base-url <URL> --auth <bearer|api_key> --models <LIST> [key] [--default-model <MODEL>] [--models-url <URL>] [--json]`

- 创建供应商。字段校验与 GUI 完全一致（复用同一 `validate_provider_draft`）：Base URL 规范化并拒绝公网 `http://` 与 `/v1` 结尾（Claude Code 会再追加 `/v1/messages`）；可选 `--models-url` 会规范化并去掉末尾 `/models`；`--auth` 仅接受 `bearer` 或 `api_key`；至少一个模型（`--models` 用逗号分隔，去重并去掉首尾空白）。`--default-model` 可省略（默认取列表第一个），若指定则必须出现在规范化后的模型列表中，并会被移到 `models` 首位（默认模型即 `models[0]`）。
- 名称与 GUI 一致只作为展示名，不要求唯一；`import` 的“相同条目跳过 / 同名同地址自动改名”去重规则仅用于 `import`，不会在 `add` 自动改名。
- 必须提供 Key，但**不要求在 argv 传 Key**：
  - `--key-file <FILE>`：从文件读取；`--key-file -` 或 `--key-stdin` 从 stdin 读取；`add` 未给任何 Key 选项且 stdin 不是终端时也读取管道 stdin。
  - `--key`：为兼容存在，但 **Key 会进入 shell 历史与进程参数列表（ps）**，仅建议在受控脚本中临时使用；优先 `--key-file` / `--key-stdin`。
  - Key 会去掉首尾空白；空 Key、含控制字符或超长 Key 由统一校验拒绝。Key 输入上限 64 KiB；Key 文件缺失返回 `INPUT_NOT_FOUND`（退出码 2），非普通文件/不可读/非 UTF-8/过大返回 `KEY_INPUT_ERROR`（退出码 2），错误信息不回显 Key 或文件内容。
- 在单写者锁下读写供应商库（被占用返回 `APP_BUSY`），保存沿用完整性校验与原子替换；**不读取也不写入 Claude 的 `settings.json`、不自动导入 Claude 配置、不检测 Claude Code 是否在运行**。
- `--json` 输出（不含 Key）：

```json
{"ok":true,"schema":1,"command":"add","provider_id":2,"name":"Work","auth":"bearer","base_url":"https://api.example.com/anthropic","models_url":"https://api.example.com/v1","default_model":"claude-opus-5-5","models":["claude-opus-5-5","claude-sonnet-5-5"]}
```

  `models_url` 未设置时不出现。人读输出显示 ID、名称、Base URL、可选模型列表地址、认证方式与默认模型，不含 Key。

### `edit --provider <ID> [--name <NAME>] [--base-url <URL>] [--auth <bearer|api_key>] [--models <LIST>] [--default-model <MODEL>] [--models-url <URL>] [key] [--json]`

- 修改任一子集字段；省略的字段保持原值（省略任何 Key 选项时保留原 Key）。`--models-url ""` 或 `--models-url=` 清空可选模型列表地址。
- 校验规则、Key 输入方式、单写者锁以及与 Claude 配置的隔离与 `add` 相同；只有全部校验通过且落盘成功后才生效，失败时库保持不变。
- 修改 Provider 不存在或指向隐藏自动导入快照时返回 `PROVIDER_NOT_FOUND`（退出码 2）；至少需要一个字段选项。
- `--json` 形状与 `add` 相同，`command` 为 `edit`。

### `remove --provider <ID> [--json]`

- 删除一个**可见**供应商（隐藏自动导入快照不可作为目标，返回 `PROVIDER_NOT_FOUND`）；不存在的 ID 同样返回 `PROVIDER_NOT_FOUND`。
- 与 GUI 删除一致：只从供应商库移除该条记录；已有 `history` / `pending` 切换记录保持原样（完整性校验不要求历史引用的供应商仍存在，验证通过），不修改 Claude 配置。
- `--json` 输出：`{"ok":true,"schema":1,"command":"remove","provider_id":2,"name":"Work"}`。

## models / check 契约

### `models --provider <ID> [--json]`

- 读取供应商库中的可见供应商（不读写 Claude 配置；在单写者锁下读取），按与 GUI「拉取模型列表」相同的规则发起请求：
  - 未设置 `models_url`：`GET {base_url}/v1/models?limit=1000`，带 `anthropic-version: 2023-06-01`、`Accept: application/json` 与按 `auth` 发送的 `Authorization: Bearer <key>` 或 `x-api-key: <key>`；按 Anthropic `has_more` + `last_id` 分页（最多 20 页、5000 个模型，重复游标即停）。
  - 设置了 `models_url`（OpenAI 兼容）：单次 `GET {models_url}/models`，只带 `Accept: application/json` 与 `Authorization: Bearer <key>`，不发送 `anthropic-version` 或 `x-api-key`。
  - 响应上限 1 MiB，不跟随重定向（避免把认证头带到别的地址），总超时 15 秒；解析代码与 GUI/WinHTTP 共用。
  - 与 GUI 共用代理偏好：数据目录存在 `proxy.dat` 且其中 `enabled=true` 时，请求显式走保存的 SOCKS5 或 HTTP 代理（HTTPS 目标走 CONNECT，HTTP 目标由代理转发），不回退系统/环境代理；`enabled=false` 时直连并忽略残留字段。没有 `proxy.dat` 时保持旧的系统/环境代理行为。CLI 只读该文件，不创建也不修改它。
- 成功时 stdout 为人读的一行一个模型 ID；`--json` 输出：

```json
{"ok":true,"schema":1,"command":"models","provider_id":2,"provider_name":"Work","models":["claude-opus-5-5","claude-sonnet-5-5"]}
```

  服务端返回合法空列表（HTTP 200 且 `data: []`）视为成功，`models` 为空数组（人读输出 `No models returned.`）。
- 错误统一映射为结构化错误码（不回显响应正文或 Key）：`AUTH_FAILED`（HTTP 401/403）、`HTTP_ERROR`（其他非 200 状态；429 与 5xx `retryable:true`，其余 `false`）、`NETWORK_ERROR`（连接/DNS/TLS 失败，`retryable:true`）、`TIMEOUT`（`retryable:true`）、`PROTOCOL_ERROR`（非法 JSON、结构不符、超过 1 MiB 或分页异常）、`INVALID_PROVIDER`（保存的地址/Key 未通过发送前校验，或保存的已启用代理配置未通过校验，消息以 `代理设置无效：` 开头）。退出码：`INVALID_PROVIDER` 为 2，其余在线错误为 5。经代理时，代理认证被拒（HTTP `407` 或 SOCKS5 认证失败）映射为 `NETWORK_ERROR`（`retryable:true`），消息含 `代理认证失败`，不含代理密码；`proxy.dat` 本身损坏或不可读时为 `STATE_ERROR`（退出码 5），不会静默直连。

### `check --provider <ID> [--model <MODEL>] [--json]`

- 与 GUI「测试所选 Key」同一探测：向 `{base_url}/v1/messages` 发送一条最小 Anthropic Messages 请求（`max_tokens: 32`、单条 `hi`、`stream: false`），使用供应商的认证方式与 Key；与 GUI「测试所选 Key」共用同一份代理偏好，规则同 `models`。默认使用供应商默认模型（`models[0]`）；指定 `--model` 时必须是该供应商已保存的模型，否则返回 `MODEL_NOT_FOUND`（退出码 2）。
- 成功（HTTP 200 且响应为合法 Anthropic message 对象且 `content` 非空）输出：

```json
{"ok":true,"schema":1,"command":"check","provider_id":2,"provider_name":"Work","model":"claude-opus-5-5","usable":true,"http_status":200,"elapsed_ms":412,"summary":"Key 可用：模型已正常回应（HTTP 200，412 ms）"}
```

  人读输出为 `Key usable: ...` 与摘要。失败按与 `models` 相同的错误码映射（`AUTH_FAILED` / `HTTP_ERROR` / `NETWORK_ERROR` / `TIMEOUT` / `PROTOCOL_ERROR` / `INVALID_PROVIDER`），摘要与错误信息均为固定中文模板，绝不包含 Key、请求头或响应正文。

## export / import 契约

### `export --out <FILE> [--force] [--json]`

- 读取本工具自己的供应商库（不读取/修改 Claude 的 `settings.json`），在同一单写者锁下导出所有 **可见** 供应商；隐藏的旧版自动导入快照（名称为「当前 Claude 配置」）不导出。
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
  - `model_context_windows` 仅在保存了至少一个已核实上下文窗口时出现，是 `{模型ID: 整数 token 数}` 对象；`model_output_tokens` 同理保存供应商声明的原始最大输出上限（可能是 393216 这类超过 Claude Code 上限的原始值，应用时才折算并封顶 128000）。两者都可由 GUI 从供应商模型列表取得并保存，旧导出文件没有这些字段仍可导入，空映射省略。导入时每个键必须是该供应商 `models` 中的模型，上下文值必须是 1000–100000000 的整数，输出值必须是 1024–100000000 的整数，否则整笔按 `INVALID_JSON` 拒绝；整笔导入校验与写入在提交前完成。元数据只随供应商库和导出文件流动，不直接原样写进 Claude 配置或日志，也不改变 `providers`/`export`/`import` 的顶层 JSON 形状。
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
- **不读取也不写入 Claude 的 `settings.json`**；即使 Claude 配置缺失或损坏，导入也能成功。
- 去重与改名：
  - 与现有供应商的 `name + base_url + auth + api_key` 完全相同：跳过（计入 `skipped`）。
  - `name + base_url` 相同但 Key/认证方式不同：新增，并自动改名为 `name (2)`、`name (3)`……（计入 `imported` 与 `renamed`）。
  - 其他情况直接新增（计入 `imported`）。
- `imported` 包含被改名的条目；`skipped` 与 `renamed` 是它的子集/并列计数。输出不含任何 Key：

```json
{"ok":true,"schema":1,"command":"import","imported":2,"skipped":1,"renamed":1}
```

### 安全提示

导出文件是明文 JSON，包含所有可见供应商的完整 Key/Token；`state.dat` 在 Linux 上同样按约定为明文 JSON（0600）。请限制文件权限与备份范围。CLI 的 stdout、stderr、日志与错误信息仍然严格不回显 Key；导入错误和 Key 输入错误也不会回显文件里的 Key 内容。

## Linux 支持

Linux 没有 GUI（原生界面与 Win32 剪贴板仍仅 Windows），同一个 `ClaudeSwitch` 可执行文件只提供控制台 CLI：

```bash
cargo build --release --locked
# 产物：target/release/ClaudeSwitch
```

对外发布的 Linux x64 产物是真实的 gzip 压缩 tar 归档 `ClaudeSwitch-v<版本>-linux-x64.tar.gz`，不再发布无扩展名裸 ELF，也不使用 `.AppImage`、`.deb` 等未实际制作的格式。它由仓库的 `installer/build-linux.ps1` 生成：按锁文件真实构建 `x86_64-unknown-linux-musl` 静态目标（Windows 主机经 `cargo-zigbuild` + zig 0.17.1，Linux 主机若没有 zig 则使用本机 musl 工具链的 `cargo build`），校验产物确为 x86_64 静态 ELF 后，再写入归档。归档内只有一个名为 `ClaudeSwitch` 的普通文件，权限 `0755`；解压运行：`tar -xzf ClaudeSwitch-v<版本>-linux-x64.tar.gz && ./ClaudeSwitch`。上面直接 `cargo build` 的输出是内部构建产物 `target/release/ClaudeSwitch`，不是对外分发的资产名；`dist/latest.json` 中它的条目为 `platform: "linux-x64"`、`name: "ClaudeSwitch-v<版本>-linux-x64.tar.gz"`，`size`/`sha256` 对最终归档字节计算。Windows 自升级只读取 `windows-x64` 的 exe 条目，不下载或执行 Linux 归档。

不编译任何 Win32 GUI 代码；`build.rs` 在非 Windows 上跳过 rc/图标嵌入。Linux 上不带参数运行 `ClaudeSwitch` 打印 CLI 帮助（Windows 上不带参数是启动 GUI）；其余命令、输出和退出码与 Windows 相同。

- Claude 配置路径：`$HOME/.claude/settings.json`（对应 Windows 的 `%USERPROFILE%\.claude\settings.json`）；`HOME` 未设置时给出明确错误。
- 本工具数据目录：`$XDG_DATA_HOME/claude-switch`（`XDG_DATA_HOME` 已设置且非空时），否则 `$HOME/.local/share/claude-switch`；对应 Windows 的 `%LOCALAPPDATA%\ClaudeSwitch`。
  - `state.dat`：Linux 上无 DPAPI，按约定保存 `AppData` 明文 JSON，文件权限固定 `0600`，临时文件 + 原子替换，加载/保存均执行与 Windows 相同的完整性校验。
  - `proxy.dat`：与 GUI 共用的代理偏好，由 GUI 写入；Windows 为 CurrentUser DPAPI 密文，Linux 为权限 `0600` 的明文 JSON（同样采用原子替换）。CLI 的 `models` / `check` 以及需要查询更新的 `tools status` 只读取它，不保存密码到日志或输出。
  - `claude-switch.log`：脱敏业务日志；时间格式为本地时间 `YYYY-MM-DD HH:MM:SS`。
  - `claude-switch.lock`：单写者锁文件。
- 单写者锁：对数据目录下的 `claude-switch.lock` 做非阻塞 `flock(LOCK_EX | LOCK_NB)`；被占用时与 Windows 一样返回 `APP_BUSY`（退出码 3）。Linux 没有 GUI 进程。
- `injector status/apply/restore` 在 Linux 上同样可用，使用 `$HOME/.claude/settings.json` 与 `state.dat` 中的注入器归属记录；不需要任何 Win32 API。`hide_attribution` 等预设与写前日志规则和 Windows 完全相同。
- 在线检测（`models` / `check`）：Linux 通过 `ureq` + `rustls`（`ring` 加密后端、内置 `webpki-roots`）实现 HTTPS，执行正常证书校验，不 shell 出 curl；不跟随重定向。存在保存的 `proxy.dat` 时按其偏好路由：启用则全程显式走所填 SOCKS5 或 HTTP 代理（HTTPS 使用 CONNECT，凭据只与代理握手或随代理请求发送；包含回环地址在内的目标也交给代理），关闭则直连。没有 `proxy.dat` 时保留旧行为：回环/局域网私有地址直连且不使用环境代理，其余地址沿用环境代理。Windows 在未保存代理或代理关闭时仍用 WinHTTP 直连（不走系统代理）；代理启用时因 WinHTTP 不支持 SOCKS5，两端统一走同一套 `ureq` + `rustls` 显式代理传输。URL 推导、请求头、超时（15 秒）、1 MiB 响应上限、代理校验与响应解析由 GUI 和 CLI 共用，不另写一套规则。

## 退出码与错误码

|退出码|意义|
|---|---|
|0|成功；apply 的 already active、add/edit/remove/models/check、injector status/apply/restore 成功（含幂等无字节改动）都算成功|
|2|命令行用法错误、输入错误、供应商或模型不存在、供应商字段校验失败（`USAGE` / `PROVIDER_NOT_FOUND` / `MODEL_NOT_FOUND` / `INPUT_NOT_FOUND` / `INVALID_JSON` / `INVALID_PROVIDER` / `KEY_INPUT_ERROR`）|
|3|可重试的占用：GUI/另一 CLI 在用（`APP_BUSY`）|
|4|被阻止、不要原样重试：`PENDING_WRITE`、`NOTHING_TO_UNDO`、`UNDO_BLOCKED`、`EXPORT_EXISTS`（导出目标已存在且未加 `--force`）；注入器 `CONFIRM_REQUIRED` / `INJECTOR_CONFLICT` / `INJECTOR_UNSUPPORTED`|
|5|执行失败：`APPLY_FAILED`、`STATE_ERROR`、`LOCK_FAILED`、`EXPORT_FAILED`、`IMPORT_FAILED`、`INJECTOR_FAILED`；在线检测/模型拉取失败 `NETWORK_ERROR`、`TIMEOUT`、`AUTH_FAILED`、`HTTP_ERROR`、`PROTOCOL_ERROR`；或 `PARTIAL_WRITE` / `PARTIAL_UNDO`，表示 Claude 已写但本地历史或注入记录异常，勿盲目重试，先开 GUI 核对恢复|

错误码明细：

|错误码|退出码|触发条件|
|---|---|---|
|`USAGE`|2|参数错误、未知命令/选项、缺少必填选项（不回显未知参数或 Key）|
|`PROVIDER_NOT_FOUND` / `MODEL_NOT_FOUND`|2|指定的供应商（含隐藏自动导入快照）或模型不存在，或 `check --model` 不在该供应商模型列表中|
|`INPUT_NOT_FOUND`|2|`import --in` 或 `--key-file` 指定的文件不存在|
|`KEY_INPUT_ERROR`|2|Key 文件/标准输入不可读、不是普通文件、不是 UTF-8 或超过 64 KiB|
|`INVALID_JSON`|2|导入文件不是合法 JSON、schema 不受支持、包含未知字段或供应商字段校验失败|
|`INVALID_PROVIDER`|2|`add` / `edit` 字段未通过与 GUI 相同的校验（URL 规范化、至少一个模型、默认模型必须在模型列表中等），或在线请求发送前校验失败（含保存的已启用代理配置无效）；库与 Claude 配置均不变|
|`APP_BUSY`|3|单写者锁被 GUI 或另一 CLI 占用（Windows 命名互斥体 / Linux flock），可重试|
|`PENDING_WRITE`|4|存在未解决的中断写入，apply/undo/injector apply/injector restore 被阻止|
|`NOTHING_TO_UNDO`|4|没有可撤销的成功切换|
|`UNDO_BLOCKED`|4|配置已被修改或当前状态不适合撤销|
|`EXPORT_EXISTS`|4|`export --out` 目标已存在且未提供 `--force`，未写入任何内容|
|`APPLY_FAILED` / `STATE_ERROR` / `LOCK_FAILED`|5|应用失败、本地数据读写失败（含 `proxy.dat` 损坏或不可读）、单写者锁创建/flock 失败|
|`EXPORT_FAILED` / `IMPORT_FAILED`|5|导出写入目标失败、导入文件读取或合并保存失败|
|`AUTH_FAILED`|5|在线请求返回 HTTP 401/403（Key 无效或无权访问），不可重试|
|`HTTP_ERROR`|5|在线请求返回其他非 200 状态；429 与 5xx `retryable:true`，其余 `false`|
|`NETWORK_ERROR`|5|连接失败、DNS/代理/TLS 隧道失败，或代理拒绝凭据（摘要含 `代理认证失败`），可重试|
|`TIMEOUT`|5|在线请求在 15 秒总预算内未完成，可重试|
|`PROTOCOL_ERROR`|5|在线响应不是合法 JSON/预期结构、超过 1 MiB、分页异常或空模型列表中的非法项|
|`PARTIAL_WRITE` / `PARTIAL_UNDO`|5|Claude 配置已改动但本地历史异常，先核对再处理|

失败形状：

```json
{"ok":false,"schema":1,"command":"import","error":{"code":"INVALID_JSON","message":"Import file is not valid JSON or does not match schema 1 (line 1, column 2).","hint":"Use plain JSON produced by `ClaudeSwitch export` (schema 1).","retryable":false}}
```

参数解析/用法错误不会打开配置或供应商库；失败消息不回显任意未知参数，避免误传的 Key 出现在 stderr。`--help` 或 `--version` 同样不读写状态。

## 单写者与限制

- CLI 与 GUI 争用同一个单写者锁：Windows 上是会话级命名互斥体（GUI 开着时 CLI 立即返回 `APP_BUSY`，GUI 不会启动第二条写入路径）；Linux 上是数据目录锁文件上的非阻塞 `flock`。当前生产路径不做 GUI IPC、不自动关闭 GUI；测试用的 `--test-mode` 回环控制面仅在编译期 feature `test-hooks` 且显式参数 + 沙箱根 + 令牌下启用，契约见 `docs/test-hooks.md`，不改变本文件任何 CLI 命令、JSON 形状、错误码或退出码。
- `add` / `edit` / `remove` / `import` / `export` 在单写者锁下只读写本工具供应商库：不读取或写入 Claude 的 `settings.json`、不自动导入 Claude 配置、不检测 Claude Code 是否在运行。`models` / `check` 同样只读供应商库并发起在线探测，不修改 Claude 配置与供应商库；它们还会只读同目录下可能存在的 `proxy.dat`，但不会创建、修改或删除它。代理设置可在 GUI 设置中修改并测试。
- Windows 供应商库由 DPAPI（CurrentUser）加密；Linux 上为 `0600` 明文 JSON（无 DPAPI）。`export`/`import` 在两端使用同一明文 JSON 格式，可用于跨平台迁移。
- `apply/undo` 与 `injector apply/restore` 和 GUI 一样直接写入，不检测 Claude Code 是否在运行，调用方本身就是活动 Claude 会话时也照常写入；写入仍经过 `pending` 写前日志、原子替换与崩溃恢复。`injector status` 及只读错误路径只返回封闭预设状态或固定消息，不转储配置原文或外部现有值。
- `add/edit/remove` 的名称唯一性策略与 GUI 相同（不强制唯一）；`import` 的去重/改名规则仅用于导入。
- 每次调用只输出最终结构化结果，不打印进度动画或冗长日志；内部仍写原有脱敏日志（日志不含 Key）。
