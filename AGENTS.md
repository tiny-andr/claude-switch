# AGENTS.md

本文件面向在本仓库工作的编码代理（Claude Code、Codex 等）。开始修改前先读完本文件；CLI 与界面的详细契约见 `docs/cli.md`、`docs/ui-design-spec.md` 和两份 README。

## 0. 硬性交付规则（最高优先级）

### 0.1 改完必须编译最新结果

**每次修改了会影响程序的源码或资源后，必须重新编译 release 可执行文件。** 只改源码、只跑 `cargo test`、或只构建 debug 版本都不算完成——用户实际运行的是 `target/release/ClaudeSwitch.exe` 和 `target/release/ClaudeSwitchCli.exe`，不重新编译他们尝试到的就还是旧程序。

```powershell
cargo build --release --locked
```

- 必须在收尾前执行并确认退出码为 0；构建失败要修好，或如实告诉用户没有可用的新程序，不能声称已可尝试。
- 构建前确认没有正在运行的 `ClaudeSwitch.exe`：Windows 会锁住正在运行的 exe，`cargo build --release` 会因无法覆盖而失败。请用户先退出程序再重试，不要用终止进程/删除产物之外的方式绕过。
- Windows 上 release 会生成两个 exe：`ClaudeSwitch.exe`（GUI）和 `ClaudeSwitchCli.exe`（CLI），缺一不可。

### 0.2 提交时必须编译便携式 zip

**每次 `git commit` 前（无论改了什么）都必须完成上一节的 release 构建，并重新生成 Windows x64 便携包。** 用户通过 `dist/` 下的 zip 获取可直接运行的版本；只提交源码而没有新 zip，等于用户拿不到这次改动。

当前打包约定（与已有 `dist/ClaudeSwitch-v1.1.0-win-x64.zip` 一致）：

- 目录：`dist/ClaudeSwitch-v<version>-win-x64/`
- 压缩包：`dist/ClaudeSwitch-v<version>-win-x64.zip`，`<version>` 取自 `Cargo.toml` 的 `[package] version`。
- zip **根目录直接**包含且只包含三个文件：`ClaudeSwitch.exe`、`ClaudeSwitchCli.exe`、`README.md`（仓库根目录的英文 README）。外面不再套一层文件夹。
- 不打包 `.pdb`、源码、`research/`、`tmp/`、中文 README 或旧版本文件。
- `dist/` 只在本机 `.git/info/exclude` 中忽略，**不进入 git**；不要 `git add -f`。历史归档已停止跟踪（`342555a`）。zip 是本地交付产物，提交代码与生成 zip 是两件都要做的事。
- 发版递增版本号时同步 `Cargo.toml`、`Cargo.lock`、`resources/app.manifest` 中的版本（manifest 是四段式，如 `1.1.0.0`）；非发版提交不要擅自改版本号。

每次提交前可原样执行（PowerShell，仓库根目录）：

```powershell
$ErrorActionPreference = 'Stop'

cargo build --release --locked
if ($LASTEXITCODE -ne 0) { throw 'release build failed' }

$version = ([regex]::Match((Get-Content Cargo.toml -Raw), '(?m)^version\s*=\s*"([^"]+)"')).Groups[1].Value
$name = "ClaudeSwitch-v$version-win-x64"
$stage = Join-Path 'dist' $name
$zip = Join-Path 'dist' "$name.zip"

if (Test-Path $stage) { Remove-Item -Recurse -Force $stage }
New-Item -ItemType Directory -Force -Path $stage | Out-Null
Copy-Item -Path target\release\ClaudeSwitch.exe, target\release\ClaudeSwitchCli.exe, README.md -Destination $stage
if (Test-Path $zip) { Remove-Item -Force $zip }
Compress-Archive -Path (Join-Path $stage '*') -DestinationPath $zip -CompressionLevel Optimal

# 自检：zip 根目录应为三个条目；暂存区 exe 应与刚构建的产物哈希一致
Add-Type -AssemblyName System.IO.Compression.FileSystem
$z = [System.IO.Compression.ZipFile]::OpenRead((Resolve-Path $zip))
$z.Entries | Select-Object FullName, Length
$z.Dispose()
Get-FileHash target\release\ClaudeSwitch.exe, target\release\ClaudeSwitchCli.exe, "$stage\ClaudeSwitch.exe", "$stage\ClaudeSwitchCli.exe" -Algorithm SHA256
Get-FileHash $zip -Algorithm SHA256
```

收尾报告里请写明：release 是否构建成功、zip 的路径与生成时间、测试真实结果（有失败就原样说明）。除非用户明确要求，否则不要自行 `git commit` 或 `git push`；一旦提交，就必须已经按本节生成了新 zip。用户要求发布说明或更新校验值时，zip 的 SHA-256 可用于 `tmp/release-notes-*.md`（该目录被忽略，不随仓库发布）。

## 1. 项目概览

ClaudeSwitch（`claude-switch`）是管理 Claude Code 模型供应商配置的 Rust 桌面工具：保存多套 Anthropic 兼容端点（Base URL、认证方式、API Key、模型列表），需要时把选中的一套写入 Claude Code 的 `settings.json`，并登记 Key 信任、支持撤销、导入导出、Windows 开机自启。

- 语言/工具链：Rust 1.85+，edition 2024，Windows 目标使用 MSVC 工具链；当前机器为 rustc/cargo 1.100.1。
- 平台：Windows 10/11 x64 提供原生 GUI + CLI；Linux x86_64 只提供控制台 CLI（Linux 上 `ClaudeSwitch` 只是打印提示的占位程序）。
- 形态：便携、无安装器、无后台服务、无 WebView/Electron。GUI 直接用 `windows-sys` 调 Win32/GDI+/GDI/WinHTTP。
- 依赖刻意保持很少：`serde`、`serde_json`、`zeroize`；Windows 上 `windows-sys`，非 Windows 上 `ureq`（rustls/ring）。新增 crate 前先确认确有必要，不要引入 GUI 框架或异步运行时。
- 三个发布目标：`ClaudeSwitch`（`src/main.rs`）、`ClaudeSwitchCli`（`src/bin/ClaudeSwitchCli.rs`）、库 `claude_switch`（`src/lib.rs`）。

## 2. 常用命令

```powershell
cargo test --locked                      # 全部单测 + 集成测试；不访问外网、不读写真实 Claude 配置/供应商库/真实启动项
cargo build --release --locked           # 用户可运行的 release：target/release/ClaudeSwitch.exe、ClaudeSwitchCli.exe
cargo build --locked                     # 调试构建，仅供开发，不能替代上面的 release 构建
.\target\debug\ClaudeSwitchCli.exe --help
```

Linux 只构建 CLI：`cargo build --release --locked --bin ClaudeSwitchCli`，产物为 `target/release/ClaudeSwitchCli`。

- 只跑部分测试：`cargo test --locked <模块或测试名>`，例如 `cargo test --locked templates`。
- `build.rs` 在 Windows 上查找 `rc.exe`（可用 `RC_EXE` 指定）把 `resources/app.manifest` 和图标嵌入二进制；找不到只告警跳过，不阻断构建。非 Windows 直接跳过。
- `tests/cli_acceptance.rs` 会启动真实 CLI 进程，它与 GUI 共用当前登录会话的命名互斥体。跑测试前请先退出正在运行的 `ClaudeSwitch.exe`（包括 `target\debug` 的调试实例），否则这些用例会收到 `APP_BUSY` 而失败。不要为此杀掉用户的进程或放宽互斥体。
- **已知环境相关测试失败**：在当前中文 Windows 上，`i18n::tests::prefs_round_trip_invalid_and_missing`（`src/i18n.rs`）会以 `left: ZhCn, right: En` 失败——测试假设损坏的 `prefs.json` 回退到默认 `En`，而 `load_language_for_vault` 实际回退到系统界面语言。它与构建无关，不要误报成你的改动引入，也不要为了让测试变绿而随意改产品行为。

## 3. 代码地图

| 路径 | 职责 |
|---|---|
| `src/main.rs` | GUI 入口：初始化语言、获取单实例锁、`ui::run_ui()`；非 Windows 仅打印提示。release 使用 `windows` 子系统，无控制台窗口。 |
| `src/bin/ClaudeSwitchCli.rs` | CLI 薄壳，所有行为在 `claude_switch::cli`。 |
| `src/lib.rs` | 库模块导出；`autostart`、`ui` 仅在 Windows 编译。 |
| `src/model.rs` | 领域模型：`Provider`、`ProviderDraft`、`AuthMode`、`AppData`、切换记录、校验、URL 规范化、Key 打码。 |
| `src/settings.rs` | Claude Code `settings.json` 的严格只读检测，以及只改白名单字段的字节级修改计划/回滚计划。 |
| `src/vault.rs` | 供应商库 `state.dat`：Windows 为 DPAPI（CurrentUser）密文；Linux 为 0600 明文 JSON；完整性校验与原子替换。 |
| `src/service.rs` | `AppService` 集成层：供应商 CRUD、apply/undo、写前日志 `pending`、历史、崩溃恢复、Key 信任登记。GUI 与 CLI 共用。 |
| `src/guard.rs` | 写入前检测运行中的 Claude Code 会话；只有全部明确 `idle` 才放行。 |
| `src/netcheck.rs` | 用户触发的 Key 检测（最小 `POST /v1/messages`）与模型列表拉取；WinHTTP（Windows）/ ureq（其他平台）。 |
| `src/instance.rs` | 单写者运行锁：Windows `Local\` 命名互斥体，Linux `flock`；被占用时 CLI 返回 `APP_BUSY`（退出码 3）。 |
| `src/autostart.rs` | Windows 每用户开机自启开关（`HKCU\...\Run`），注册表是唯一状态来源。 |
| `src/i18n.rs` | 界面文案表、语言选择、`prefs.json`、按语言估算文本宽度/客户区工具行与菜单布局。 |
| `src/clipboard.rs` | 仅 Windows：用户显式点击「复制已保存 Key」时写剪贴板。 |
| `src/templates.rs` | 内嵌的 Anthropic Messages 兼容供应商模板（编译期静态数据、运行时零网络）；含拉取过滤与推荐模型兜底清单。 |
| `src/log.rs` | 脱敏业务日志，写入应用数据目录，超 1 MiB 轮转。 |
| `src/ui.rs` | GUI 控制器：状态机、命中测试、交互、后台线程回收、消息循环；顶层为标准 `WS_OVERLAPPEDWINDOW`，标题栏/边框/阴影/圆角及跨屏 DPI 建议由 Windows/DWM 管理，客户区由应用自绘。文件很大，改动前先定位对应 `impl UiState` 方法。 |
| `src/ui/paint.rs`、`icons.rs`、`theme.rs` | 自绘引擎 `Canvas`（逻辑像素；GDI+ 矢量 + GDI ClearType）、矢量图标、设计 token。 |
| `src/ui/view.rs` | 纯数据的视图模型 `MainVm`/`EditorVm`、`MainGeometry`/`EditorGeometry`、`Hit`/`Focus` 命中；不调用 Win32，适合单测。 |
| `src/ui/view_main.rs`、`view_editor.rs`、`view_overlay.rs`、`view_caption.rs`、`view_common.rs` | 各区域绘制。只读视图模型与几何并绘制，不管理状态、不 `present`。 |
| `tests/cli_acceptance.rs` | 启动真实 `ClaudeSwitchCli` 子进程，在临时沙箱里做黑盒验收（含回环 mock HTTP）。 |
| `tests/lead_acceptance.rs` | 只用公开 API 与临时夹具的黑盒验收。 |
| `docs/cli.md` | CLI 命令、JSON 形状、退出码/错误码的权威契约。 |
| `docs/ui-design-spec.md` | 「咖啡工坊 / Cafe」UI 设计规范与验收清单。 |
| `README.md`、`README.zh-CN.md` | 英文/简体中文用户文档，面向用户的行为变化要同步更新两份。 |
| `research/`、`tmp/` | 调研笔记与本地开发脚本/测试输出；`tmp/` 被忽略，不属于发布物或权威规范。 |

## 4. 必须保持的架构约束与安全不变量

### 写 Claude 配置

- 对 `%USERPROFILE%\.claude\settings.json`（或 `CLAUDE_CONFIG_DIR` 相关路径）的写入必须走 `settings::plan_*` + `apply_plan` 和 `AppService` 的流程；只改白名单 env 字段：`ANTHROPIC_BASE_URL`、`ANTHROPIC_AUTH_TOKEN` / `ANTHROPIC_API_KEY`（二选一）、`ANTHROPIC_MODEL` 以及可选模型槽位 `ANTHROPIC_DEFAULT_OPUS_MODEL`、`ANTHROPIC_DEFAULT_SONNET_MODEL`、`ANTHROPIC_DEFAULT_HAIKU_MODEL`、`CLAUDE_CODE_SUBAGENT_MODEL`。保留用户文件里其他所有内容与格式，不要改成“解析整个 JSON 再整体重写”。
- 应用/撤销前必须过会话 guard，且状态不明按忙处理；写前日志 `pending`、历史、崩溃恢复、幂等 apply、只恢复上次改过字段的 undo 是核心安全语义，不要为方便绕过或放宽。GUI 与 CLI 必须继续共用 `AppService`/`model` 的校验逻辑，不要在 CLI 另写一套规则。
- Key 信任登记只动 `customApiKeyResponses` 的对应值，失败仅记脱敏告警，不影响切换结果或撤销。

### 秘密与日志

- 任何 stdout、stderr、错误消息、日志、窗口文本都不得出现明文 Key、配置原文或认证头。CLI 只有 `export` 由用户显式生成的明文文件是例外；导出/导入文件含明文 Key，不要写进仓库或日志。
- 新的错误路径回显要谨慎：不要打印未知参数、请求头、响应正文或文件内容；日志写入前有 `redact` 兜底，但不要依赖它。
- `state.dat`：Windows 上必须保持 DPAPI 加密；测试生成的假 Key 也应明确是假值。

### 外部请求与文件

- 在线请求只由用户主动操作触发；模型列表/检测的 URL 推导、认证头、超时（15 秒）、1 MiB 上限、不跟随重定向、私有地址直连等逻辑 GUI 与 CLI 共用，不要分叉。
- 供应商库写入使用原子替换和完整性校验；GUI 与 CLI 共用同一把单写者锁，测试里通过注入 guard/临时路径隔离，不要关闭生产锁。
- 开机自启只写当前用户 `HKCU`，开关状态永远从注册表读回，不在 `prefs.json` 另存一份；关闭时同时清理 `Run` 值与同名 `StartupApproved` 记录，保留用户通过系统界面停用的决定。测试只能碰隔离的 `HKCU\Software\ClaudeSwitchAutostartTest-*` 临时键并清理。

### 测试隔离

- 测试不得访问真实网络、真实 `%USERPROFILE%\.claude` / `.claude.json`、真实 `%LOCALAPPDATA%\ClaudeSwitch` 供应商库或真实启动项。新测试沿用现有模式：系统临时目录 + 合成 profile/vault + 注入空闲/忙碌 guard + 进程内回环 `TcpListener`。
- 不要为了“手工验证”而对用户真实 Claude 配置执行 apply/undo/import/export，除非用户明确要求；CLI 在线检测会消耗请求，也不属于自动化测试。

### CLI 契约

- 所有命令支持 `--json`：stdout 恰好一个紧凑 JSON 对象，失败也是；默认人读输出为短表格/几行结果，不打印进度动画。
- 退出码：0 成功；2 用法/输入/校验错误；3 可重试的占用（`APP_BUSY`、`CLAUDE_BUSY`）；4 被阻止（`PENDING_WRITE`、`NOTHING_TO_UNDO`、`UNDO_BLOCKED`、`EXPORT_EXISTS`）；5 执行失败或在线错误（含 `PARTIAL_WRITE`/`PARTIAL_UNDO`）。具体错误码和 JSON 字段以 `docs/cli.md` 为准；改契约时同步更新该文件与相关验收测试。
- CLI 的 JSON key 名、错误码和幂等语义（如重复 apply 返回 `already_active: true`）是给脚本/agent 用的稳定接口，不要随意重命名。

### GUI 与文案

- GUI 是纯 Win32 原生自绘，不是网页。新增绘制/交互时遵循 `view.rs`（状态与几何的唯一来源，绘制和命中测试共用同一组 rect）→ `view_*.rs`（只画）→ `ui.rs`（控制器/事件）的边界；几何尽量保持为纯函数并加单测。编辑页的 5 个输入框是覆盖在自绘底板上的原生 `EDIT` 子控件，颜色需与绘制底色一致。
- 视觉 token 在 `src/ui/theme.rs`，设计依据 `docs/ui-design-spec.md`；不要擅自改品牌色、字体层级或标准原生外壳。顶层窗口只使用系统非客户区和 Per-Monitor V2；缩放因子仅 `dpi/96`，由 `WM_DPICHANGED` 采用系统建议矩形，`WM_SIZE` 只异步失效重绘。不要恢复自绘窗口按钮、`SetWindowRgn` 顶层异形区、第二层 halo 窗口、启动时桌面快照背景或额外舒适缩放系数。编辑页卡片应填满视口、页脚贴底，多出的空间给模型列表与拉取面板。窗口宽度低至约 1000 逻辑像素仍要可用。
- 界面新增或修改文案时，在 `src/i18n.rs` 的 `TABLE_EN` 和 `TABLE_ZH_CN` 同时添加稳定 key（占位符用 `{name}` 形式）；其余语言表目前为空并回退英文。不要在绘制代码里硬编码只有单一语言的用户可见句子（`view_editor.rs` 中少量沿袭设计稿的固定标签是既有例外，新代码优先走 `t()`/`tf()`/`tnf()`）。
- CLI 的摘要/错误文案目前以固定中文模板为主，不要把它误当成需要补全多语言的 GUI 表。

### 供应商模板

- `src/templates.rs` 是编译期静态数据，运行时不得为模板访问网络；更新清单要带可追溯来源并审阅 diff。`base_url` 必须是已归一化的 https 地址，不带尾斜杠、不以 `/v1` 结尾；模板 id 只是稳定 slug，不写入供应商库。
- 模板选择只预填新增表单（名称、Base URL、认证方式等），不保存供应商、不自动写入模型框、不覆盖已有手工内容（需确认弹窗）；`fallback_models` 只用于部分支持模板（`ModelSupport::Partial`）拉取结果的过滤和失败后的一键填入。编辑已有供应商时不显示模板选择器。

## 5. 工作方式与文档同步

- 先读相关模块的 `//!` 顶部注释和对应契约再改代码；本项目很多不变量写在注释里。保持现有代码风格、命名与错误处理方式，尽量做小而聚焦的修改，不顺手大重构。
- 工作区可能有用户或其他代理未提交的改动（例如模板功能）。不要用 `git reset --hard`、`git checkout -- .`、`git stash` 或整文件覆盖来“清理”；只动任务相关文件并保留既有改动。
- 用户可见行为变化：同步 `README.md` 与 `README.zh-CN.md`；CLI 契约变化：同步 `docs/cli.md`；界面变化：对照 `docs/ui-design-spec.md` 并在说明里列出验证结果（如自动化测试/实际启动截图；截图脚本等开发工具放在被忽略的 `tmp/`，不要提交）。
- 最终回复用简体中文，如实列出改了哪些文件、验证命令及真实结果（包括已知失败或未执行的步骤），以及按第 0 节生成的 release 产物/便携 zip 的位置（若本次需要交付）。