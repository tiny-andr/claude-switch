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

### 0.2 提交时必须编译 Windows 安装器

**每次 `git commit` 前（无论改了什么）都必须完成上一节的 release 构建，并重新生成 Windows x64 安装器。** 最终发布的产物是单个标准 Inno Setup 安装器 exe；便携 zip 已停止作为发布物，只保留为本地历史归档，不再新生成或上传。

当前打包约定（`installer/ClaudeSwitch.iss`，Inno Setup 6.5+，当前机器 `C:\Users\Administrator\InnoSetup6\ISCC.exe`）：

- 产物：`dist/ClaudeSwitch-v<version>-win-x64.exe`，`<version>` 取自 `Cargo.toml` 的 `[package] version`，同时写入安装器版本资源与默认目录名。不再产出 `dist/ClaudeSwitch-v<version>-win-x64/` 或对应 `.zip`。
- 安装器内含 `target\release\ClaudeSwitch.exe`、`target\release\ClaudeSwitchCli.exe`、仓库根英文 `README.md`；不打包 `.pdb`、源码、`research/`、`tmp/` 或旧版本文件。
- 按当前用户安装到 `%LOCALAPPDATA%\Programs\ClaudeSwitch`，`PrivilegesRequired=lowest`，不弹 UAC；开始菜单快捷方式必建、桌面快捷方式可选。数据始终在 `%LOCALAPPDATA%\ClaudeSwitch`，升级保留，卸载默认保留；卸载同时清理本应用自己的 HKCU `Run` / `StartupApproved` 登记。
- `dist/` 是本地交付目录，**不进入 git**；不要 `git add -f`。安装器是本地交付产物，提交代码与生成安装器是两件都要做的事。
- 发版递增版本号时同步 `Cargo.toml`、`Cargo.lock`、`resources/app.manifest`（四段式，如 `1.2.0.0`）与 `installer/ClaudeSwitch.iss` 顶部默认 `AppVersion`；非发版提交不要擅自改版本号。构建脚本会把 `Cargo.toml` 的版本传给编译器的 `/DAppVersion`。

每次提交前在仓库根目录（pwsh 7）执行 `installer\build.ps1` 即可；它先执行 `cargo build --release --locked`，再调用 ISCC，并输出最终 exe 的路径、大小、UTC 本地显示的最后写入时间与 SHA-256。等价手动命令：

```powershell
$ErrorActionPreference = 'Stop'
cargo build --release --locked
if ($LASTEXITCODE -ne 0) { throw 'release build failed' }
$version = ([regex]::Match((Get-Content Cargo.toml -Raw), '(?m)^version\s*=\s*"([^"]+)"')).Groups[1].Value
& 'C:\Users\Administrator\InnoSetup6\ISCC.exe' "/DAppVersion=$version" 'installer\ClaudeSwitch.iss'
if ($LASTEXITCODE -ne 0) { throw 'installer compilation failed' }
$installer = "dist\ClaudeSwitch-v$version-win-x64.exe"
Get-Item $installer | Select-Object FullName, Length, LastWriteTime
Get-FileHash $installer -Algorithm SHA256
```

**桌面自升级清单（发布时必做）**：Release 必须同时上传安装器 exe 和名为 `latest.json` 的清单资产。客户端固定请求 `https://github.com/tiny-andr/claude-switch/releases/latest/download/latest.json`（GitHub 的 latest 跳转由客户端手动跟随，限制 5 次且 HTTPS 不得降级）：

```json
{"schema":1,"version":"1.2.0","notes":"用户可见的版本说明","assets":[{"platform":"windows-x64","name":"ClaudeSwitch-v1.2.0-win-x64.exe","size":3145728,"sha256":"<安装器 exe 的 64 位小写 SHA-256>","url":"https://github.com/tiny-andr/claude-switch/releases/download/v1.2.0/ClaudeSwitch-v1.2.0-win-x64.exe"}]}
```

- `version` 使用不带 `v` 的 SemVer；`notes` 是纯文本（不是 HTML/Markdown），上限 16 KiB。旧版 1.1.x 客户端只认 portable zip，会被新清单标为不可自动安装，需要手动运行安装器一次；从 1.2.0 起才走安装器自升级。
- `assets` 中 `platform` 为 `windows-x64` 的条目必须是 `.exe` 文件名（拒绝 `.zip`、路径分隔符、盘符与空白）、非零 `size`（不超过 256 MiB）、恰好 64 位十六进制 `sha256` 和绝对 HTTPS `url`；缺失或非法时只提示有新版本并拒绝自动下载。
- 生成顺序：先按本节完成 release 构建和安装器 → 对最终 exe 计算 `(Get-FileHash $installer -Algorithm SHA256).Hash.ToLower()` 与 `(Get-Item $installer).Length` → 写入 `dist/latest.json` → 把安装器 exe、`latest.json` 与可选的发布说明作为同一 Release 的资产上传。不要在编译完成后再改动 exe。
- 自升级只下载安装器 exe 到 `%LOCALAPPDATA%\ClaudeSwitch\updates\v<version>\`，校验大小与 SHA-256 后才以 `/SILENT /NORESTART /WAITPID=<当前 PID> /RELAUNCH=1` 启动。GUI 收到退出请求后等正在进行的配置写入 / Claude Code 安装 / 导入导出结束，移除托盘图标并正常退出；安装器等待该 PID 退出后原地覆盖程序并重新启动。不存在 portable 解包或 `--apply-update` 维护模式。
- 安装器手动升级或卸载时若发现新版 GUI 在托盘运行，会向窗口类 `ClaudeSwitch.Ui.Main` 投递私有消息 `WM_APP + 0x72`（`src/instance.rs::WM_EXIT_FOR_UPDATE`，ISS 中 `$8072`）请求优雅退出并等待；旧版不认识该消息时提示用户从托盘退出后重试。不要改成 `taskkill` 或 Restart Manager `CloseApplications`：本程序普通 `WM_CLOSE` 只隐藏到托盘，强杀可能撞上未完成的配置写入。
- 切勿在本机测试时对真实用户库或真实 `%LOCALAPPDATA%\ClaudeSwitch\updates` 触发安装；单元测试使用临时目录与回环 HTTP。手动验收安装器时使用 `/DIR=` 与隔离的 `LOCALAPPDATA` 沙箱，并在结束后卸载清理测试登记。

收尾报告里请写明：release 是否构建成功、安装器 exe 的路径/大小/SHA-256 与生成时间、测试真实结果（有失败就原样说明）。除非用户明确要求，否则不要自行 `git commit` 或 `git push`；一旦提交，就必须已经按本节生成了新安装器。发布说明或更新校验值可写 `tmp/release-notes-*.md`（该目录被忽略，不随仓库发布）。

## 1. 项目概览

ClaudeSwitch（`claude-switch`）是管理 Claude Code 模型供应商配置的 Rust 桌面工具：保存多套 Anthropic 兼容端点（Base URL、认证方式、API Key、模型列表），需要时把选中的一套写入 Claude Code 的 `settings.json`，并登记 Key 信任、支持撤销、导入导出、Windows 开机自启。

- 语言/工具链：Rust 1.85+，edition 2024，Windows 目标使用 MSVC 工具链；当前机器为 rustc/cargo 1.100.1。
- 平台：Windows 10/11 x64 提供原生 GUI + CLI；Linux x86_64 只提供控制台 CLI（Linux 上 `ClaudeSwitch` 只是打印提示的占位程序）。
- 形态：原生 Windows 桌面程序，按当前用户安装的 Inno Setup exe 分发，无后台服务、无 WebView/Electron。GUI 直接用 `windows-sys` 调 Win32/GDI ClearType/WinHTTP；圆角、圆、渐变和圆形裁剪由自有 CPU 解析覆盖率光栅化（不再依赖 GDI+）。托盘常驻由主窗口消息循环直接管理，退出 × 只隐藏，右键菜单可一层应用供应商模型、检查更新、打开主界面/工具面板或退出。
- 依赖刻意保持很少：`serde`、`serde_json`、`zeroize`、`base64`；`ureq`（rustls/ring，启用 `socks-proxy`）在所有平台用于显式代理与旧非 Windows 传输；Windows 另有 `windows-sys`。新增 crate 前先确认确有必要，不要引入 GUI 框架或异步运行时。
- 三个发布目标：`ClaudeSwitch`（`src/main.rs`）、`ClaudeSwitchCli`（`src/bin/ClaudeSwitchCli.rs`）、库 `claude_switch`（`src/lib.rs`）。

## 2. 常用命令

```powershell
cargo test --locked                      # 全部单测 + 集成测试；不访问外网、不读写真实 Claude 配置/供应商库/真实启动项
cargo build --release --locked           # 用户可运行的 release：target/release/ClaudeSwitch.exe、ClaudeSwitchCli.exe
cargo build --locked                     # 调试构建，仅供开发，不能替代上面的 release 构建
.\target\debug\ClaudeSwitchCli.exe --help
```

Linux 只构建 CLI：`cargo build --release --locked --bin ClaudeSwitchCli`，产物为 `target/release/ClaudeSwitchCli`。

- **GUI 测试钩子（默认关闭）**：`test-hooks` feature 不在 `default` 中，权威契约见 `docs/test-hooks.md`。带 feature 的构建**必须**设置独立输出目录，禁止写入默认 `target/release`：

```powershell
$env:CARGO_TARGET_DIR = (Join-Path $PWD 'tmp\test-hooks-target')
cargo test --locked --features test-hooks --test gui_hook_gate
cargo test --locked --features test-hooks --test gui_test_hook -- --test-threads=1
Remove-Item Env:CARGO_TARGET_DIR
```

  测试钩子只在显式 `--test-mode` + `CLAUDE_SWITCH_TEST_ROOT` 沙箱 + `CLAUDE_SWITCH_TEST_TOKEN` 令牌 + 仅 `127.0.0.1` 下启动，隐藏窗口、独立互斥体、不装托盘/不写自启/不查更新/不碰真实外网；`gui_test_hook` 只在交互式 Windows 会话运行。feature 关闭时 `--test-mode` 必须退出 2（由 `cargo test --locked --test gui_hook_gate` 验证）。

- 只跑部分测试：`cargo test --locked <模块或测试名>`，例如 `cargo test --locked templates`。
- `build.rs` 在 Windows 上查找 `rc.exe`（可用 `RC_EXE` 指定）把 `resources/app.manifest` 和图标嵌入二进制；找不到只告警跳过，不阻断构建。非 Windows 直接跳过。
- `tests/cli_acceptance.rs` 会启动真实 CLI 进程，它与 GUI 共用当前登录会话的命名互斥体。跑测试前请先退出正在运行的 `ClaudeSwitch.exe`（包括 `target\debug` 的调试实例），否则这些用例会收到 `APP_BUSY` 而失败。不要为此杀掉用户的进程或放宽互斥体。
- **已知环境相关测试失败**：在当前中文 Windows 上，`i18n::tests::prefs_round_trip_invalid_and_missing`（`src/i18n.rs`）会以 `left: ZhCn, right: En` 失败——测试假设损坏的 `prefs.json` 回退到默认 `En`，而 `load_language_for_vault` 实际回退到系统界面语言。它与构建无关，不要误报成你的改动引入，也不要为了让测试变绿而随意改产品行为。GUI 二进制测试另有既有的 `ui::paint::tests::translucent_text_and_tracked_text_handle_negative_and_offscreen_coordinates` 基线失败（实际像素计数 `got 89`，半透明负坐标文字裁剪）；同样不要为变绿而放宽真实绘制断言。

## 3. 代码地图

| 路径 | 职责 |
|---|---|
| `src/main.rs` | GUI 入口：初始化语言、获取单实例锁、`ui::run_ui()`；非 Windows 仅打印提示。release 使用 `windows` 子系统，无控制台窗口。 |
| `src/bin/ClaudeSwitchCli.rs` | CLI 薄壳，所有行为在 `claude_switch::cli`。 |
| `src/lib.rs` | 库模块导出；`autostart`、`ui` 仅在 Windows 编译。 |
| `src/model.rs` | 领域模型：`Provider`、`ProviderDraft`、`AuthMode`、`AppData`（含加密的注入归属元数据、注入器待完成事务）、切换记录、校验、URL 规范化、Key 打码。 |
| `src/settings.rs` | Claude Code `settings.json` 的严格只读检测；供应商切换的白名单字节级计划/回滚；配置注入器的只读检查、四项封闭预设的字节级计划、嵌套 `permissions.defaultMode` 恢复与只读原文读取。 |
| `src/vault.rs` | 供应商库 `state.dat`：Windows 为 DPAPI（CurrentUser）密文；Linux 为 0600 明文 JSON；完整性校验与原子替换。 |
| `src/service.rs` | `AppService` 集成层：供应商 CRUD、apply/undo、写前日志 `pending`、历史、崩溃恢复、Key 信任登记；`inspect_injector`/`update_injector` 复用会话 guard、加密 pending、原子替换与恢复，不动供应商历史。GUI 与 CLI 共用供应商路径。 |
| `src/inject.rs` | 配置注入器的封闭预设、原值/归属元数据、待完成注入记录；不接受自由输入，不保存秘密到 settings。 |
| `src/guard.rs` | 写入前检测运行中的 Claude Code 会话；只有全部明确 `idle` 才放行。 |
| `src/netcheck.rs` | 用户触发的 Key 检测（最小 `POST /v1/messages`）与模型列表拉取；无代理旧接口走 WinHTTP（Windows）/ ureq 环境代理（其他平台），`*_with_proxy` 读取保存的偏好：启用时统一经 `proxy::configure_agent` 的 ureq+rustls 显式代理（WinHTTP 无 SOCKS5），关闭时直连。`KeyCheckResult.raw_http` 保留上游真实状态/正文（含非 200，受 1 MiB 上限约束），只供 GUI 原始响应弹窗；CLI/日志/摘要契约不变。仅对官方 `opencode.ai` 的 `/inference/go/v1/messages` 和 `/inference/go/anthropic/v1/messages`（模板/已有库的 Base URL 为 `.../inference/go/anthropic`）追加 `x-opencode-session`（每次 OS 随机 UUIDv4，非凭据、不持久化/不记录）；其他主机/路径不加，模型列表 GET 不加。不要缩成只认短前缀，否则真实 Go 配置仍会 `MissingSessionID`。 |
| `src/update.rs` | 依赖为零的手动 GitHub 最新 Release 检查（公开 API、HTTPS、15 秒、1 MiB、不跟随重定向、无凭据）；仅在设置里点击后调用，不下载安装。`check_latest_with_proxy` 经保存的代理，认证/配置错误分别映射 `ProxyAuth` / `ProxyInvalid`。 |
| `src/proxy.rs` | 设置里的出站代理后端：默认开启的本地 `127.0.0.1:7897` HTTP 代理，可选 SOCKS5、主机/IPv4、端口、可选成对用户名密码；校验、`ureq` 显式路由、Key/模型/更新/Tools 版本元数据共用的传输配置、认证/超时/不可达分类、测试代理（固定匿名 HTTPS GET `api.github.com/zen`，15 秒）。`proxy.dat` 与 `state.dat` 同目录，Windows 整份载荷 CurrentUser DPAPI（独立附加熵）/Linux 0600 明文，密码不写 `prefs.json`、日志、结果或错误。CLI `models`/`check` 与需要查询更新的 `tools status` 只读沿用已保存文件；不存在时保留旧系统/环境代理行为。代理只作用于 ClaudeSwitch 自身请求，不写 Claude Code 的配置或环境变量；官方安装器的 PowerShell 进程自行联网，不经应用内代理。 |
| `tests/proxy_transport.rs` | 只用回环 socket 与假凭据的代理端到端测试：SOCKS5 RFC 1929、HTTP 前向 Basic/无认证、密码特殊字符、407/SOCKS 认证失败映射、代理头不泄露到源站、拒绝与静默代理分类、禁用/非法配置，以及 `tools::check_latest_for_at_with_proxy` 的版本元数据查询同样遵守显式代理/直连。 |
| `src/instance.rs` | 单写者运行锁：Windows `Local\` 命名互斥体，Linux `flock`；被占用时 CLI 返回 `APP_BUSY`（退出码 3）。 |
| `src/autostart.rs` | Windows 每用户开机自启开关（`HKCU\...\Run`），注册表是唯一实时状态来源。GUI 首次运行的默认开启决策在 `ui.rs::init_autostart/default_autostart_action`：尊重已启用或 Windows 明确停用的状态，只启用一次并记标记。 |
| `src/i18n.rs` | 界面文案表、语言选择、`prefs.json`（语言、`mask_keys` 默认 true、`autostart_default_applied` 一次性标记；不存实时自启状态）、按语言估算文本宽度与旧工具行菜单布局（工具行现仅历史/测试）。 |
| `src/clipboard.rs` | 仅 Windows：用户显式点击 Hero 的 Base URL / Auth Key 复制或编辑页复制已保存 Key 时写剪贴板；复制源始终是完整原值，不受屏幕打码影响。 |
| `src/templates.rs` | 内嵌的 Anthropic Messages 兼容供应商模板（编译期静态数据、运行时零网络）；含拉取过滤与推荐模型兜底清单。 |
| `src/tools.rs` | GUI 与 CLI 共用的 Claude Code 工具后端：扫描真实 `claude.exe`（含 npm 外壳解析）、官方 `latest` 更新提示、受控的官方原生安装与当前用户 PATH 补登记。测试注入探测/路径闭包，只走回环 mock；真实安装仅限已授权的测试 VM。`check_latest_for`/`check_latest_for_at` 保留旧的系统/环境代理行为供兼容与单测；GUI 与 CLI 必须用 `check_latest_for_with_proxy`/`check_latest_for_at_with_proxy`：启用时显式走所选 SOCKS5/HTTP 代理，关闭时直连，无效配置不发请求。官方安装器进程本身不经应用内代理。 |
| `src/ui/view_tools.rs` | 「工具」面板纯绘制：安装器各状态、左侧真实工具卡、四行配置注入器（卡片内操作栏、浮动封闭下拉、长状态悬浮完整说明）、上层只读 settings.json 查看窗外壳（正文为原生只读 EDIT，支持拖选/Ctrl+C/原生滚动；绘制按钮只有复制全部/关闭）。几何与 VM 在 `view.rs`，状态与控制器在 `ui.rs`。 |
| `src/log.rs` | 脱敏业务日志，写入应用数据目录，超 1 MiB 轮转。 |
| `src/ui.rs` | GUI 控制器：状态机、命中测试、交互、后台线程回收、消息循环；顶层为标准 `WS_OVERLAPPEDWINDOW`，标题栏/边框/阴影/圆角及跨屏 DPI 建议由 Windows/DWM 管理，客户区由应用自绘。文件很大，改动前先定位对应 `impl UiState` 方法。设置弹窗走保留式合成：`frame_surface`/`settings_backdrop`/`settings_baseline`；仅鼠标悬停变化用 `invalidate_hover_move` 恢复并裁剪重绘旧/新高亮矩形，状态变化才用 `invalidate()` 重建整帧；纯弹层动画可用 `invalidate_overlay_only()` 保留压暗页面缓存。 |
| `src/ui/paint.rs`、`icons.rs`、`theme.rs` | 自绘引擎 `Canvas`（逻辑像素；GDI ClearType 文本、CPU 解析覆盖率光栅化几何/圆角裁剪、BitBlt 提交）、矢量图标、设计 token。圆角毛刺必须在光栅化层修，不要逐控件打补丁。`Canvas` 为持久帧复用提供同尺寸 `copy_all_from`/`copy_rect_from`（GDI flush 后原始像素拷贝），不得用于绕过裁剪/命中或另画一套控件。 |
| `src/ui/view.rs` | 纯数据的视图模型 `MainVm`/`EditorVm`/`SettingsVm`/`TestResultVm`/`CatalogVm`/`ToolsVm`（含 `InjectorVm` 与只读 `SettingsReaderVm`）、对应 Geometry（含 `ToolsGeometry` 的注入器/只读窗几何）、`Hit`/`Focus` 命中；不调用 Win32，适合单测。 |
| `src/ui/view_main.rs`、`view_editor.rs`、`view_settings.rs`、`view_overlay.rs`、`view_caption.rs`、`view_common.rs` | 各区域绘制（`view_settings.rs` 画设置弹窗、右键检测菜单、原始响应/检测弹窗；`view_caption.rs` 的语言菜单仍复用，旧工具行绘制已不由主界面调用）。只读视图模型与几何并绘制，不管理状态、不 `present`。 |
| `tests/cli_acceptance.rs` | 启动真实 `ClaudeSwitchCli` 子进程，在临时沙箱里做黑盒验收（含回环 mock HTTP）。 |
| `tests/lead_acceptance.rs` | 只用公开 API 与临时夹具的黑盒验收。 |
| `docs/cli.md` | CLI 命令、JSON 形状、退出码/错误码的权威契约。 |
| `docs/ui-design-spec.md` | 「咖啡工坊 / Cafe」UI 设计规范与验收清单。 |
| `README.md`、`README.zh-CN.md` | 英文/简体中文用户文档，面向用户的行为变化要同步更新两份。 |
| `research/`、`tmp/` | 调研笔记与本地开发脚本/测试输出；`tmp/` 被忽略，不属于发布物或权威规范。 |

## 4. 必须保持的架构约束与安全不变量

### 写 Claude 配置

- 供应商切换仍只改上述 env 白名单。第二工具配置注入器是独立、显式触发的受限写入路径：只接受 `src/inject.rs` 的四个预设（三个 env 键和 `permissions.defaultMode`），调用 `settings::plan_injector`/`apply_injector_plan` 与 `AppService::update_injector`，写文件事务同样两次 guard、加密 pending、原子替换与恢复；无字节变化的显式同值接管/解除归属经第一次会话 guard 后只更新加密元数据或记录，不写 settings 或 pending。`original` 是本工具第一次接管该字段前文件里的当前字符串（含用户手改值）或缺失，不是 Claude 出厂默认；后续更新不改原始快照。用户显式选择无归属字段的已有同值是可应用的单项接管，不改写文件但记录归属与原值；有归属且被外部修改时整笔拒绝。接管不同值须确认，`bypassPermissions` 无论新写或接管已有同值都须单独高风险确认；不得扩成任意键值编辑器。只读查看窗原文只留在 GUI 内存，无打码；运行中由隐藏创建的原生只读多行 EDIT 显示和负责拖选/Ctrl+C/滚动，父层重绘不得再对原生正文做全文折行光栅化；关闭必须先清空并隐藏该控件再释放原文引用。`Copy all` 只复制未经规范化的完整原文；选区复制只复制所选文本。原文与任何复制内容绝不写日志/本地库/错误输出。

- 对 `%USERPROFILE%\.claude\settings.json`（或 `CLAUDE_CONFIG_DIR` 相关路径）的写入必须走 `settings::plan_*` + `apply_plan` 和 `AppService` 的流程；只改白名单 env 字段：`ANTHROPIC_BASE_URL`、`ANTHROPIC_AUTH_TOKEN` / `ANTHROPIC_API_KEY`（二选一）、`ANTHROPIC_MODEL` 以及可选模型槽位 `ANTHROPIC_DEFAULT_OPUS_MODEL`、`ANTHROPIC_DEFAULT_SONNET_MODEL`、`ANTHROPIC_DEFAULT_HAIKU_MODEL`、`CLAUDE_CODE_SUBAGENT_MODEL`。保留用户文件里其他所有内容与格式，不要改成“解析整个 JSON 再整体重写”。
- 应用/撤销前必须过会话 guard，且状态不明按忙处理；写前日志 `pending`、历史、崩溃恢复、幂等 apply、只恢复上次改过字段的 undo 是核心安全语义，不要为方便绕过或放宽。GUI 与 CLI 必须继续共用 `AppService`/`model` 的校验逻辑，不要在 CLI 另写一套规则。
- Key 信任登记只动 `customApiKeyResponses` 的对应值，失败仅记脱敏告警，不影响切换结果或撤销。

### 秘密与日志

- 任何 stdout、stderr、错误消息、日志都不得出现明文 Key、配置原文或认证头。CLI 只有 `export` 由用户显式生成的明文文件是例外；导出/导入文件含明文 Key，不要写进仓库或日志。GUI 默认打码（`mask_keys` 默认 true）；用户明确在设置里关闭打码后，Hero 的 Auth Key 值、连接档案及已保存 Key 回显按批准需求显示完整值，但日志/错误仍不得记录；复制源始终是完整原值，与屏幕是否打码无关。
- 检测的上游原始响应可留在 GUI 内存的 `raw_http` 供结果弹窗逐字显示（成功与非 200 都保留，上限 1 MiB；界面最多展示前 64 KiB）；它不是日志，不写磁盘/不打印/不进 CLI 输出，也不能被当作可信 HTML/Markdown。没有 HTTP 响应时只显示传输诊断。新增错误路径仍不要打印请求头或文件内容；日志写入前有 `redact` 兜底，但不要依赖它。
- `state.dat`：Windows 上必须保持 DPAPI 加密；测试生成的假 Key 也应明确是假值。

### 外部请求与文件

- 在线请求只由用户主动操作触发；模型列表/检测的 URL 推导、认证头、超时（15 秒）、1 MiB 上限、不跟随重定向、私有地址直连等逻辑 GUI 与 CLI 共用，不要分叉。检测仅单选模型，经右键上下文菜单一个动作触发，无自动后台检测。OpenCode Go 的路由头仅由 `netcheck::prepare_request` 按两个官方端点路径精确判定后附加（包括模板所用的 `/inference/go/anthropic/v1/messages`），不扩到通用网关/模型列表，不进入日志或 `raw_http`。
- GitHub 更新检查（`src/update.rs`）同样只在用户点击设置里的按钮时发 HTTPS GET 到 `tiny-andr/claude-switch` 的公开 latest release API；不发送 Key/凭据，15 秒、1 MiB、不跟随重定向，只报告不下载安装；关闭设置或退出时取消并回收线程。GUI 的更新检查、Key 检测、模型拉取与代理测试，以及 CLI `models`/`check` 均按保存的代理偏好路由：启用只走显式 SOCKS5/HTTP 代理（含 CONNECT 与本地目标），关闭直连；代理凭据只交给代理。
- 供应商库写入使用原子替换和完整性校验；GUI 与 CLI 共用同一把单写者锁，测试里通过注入 guard/临时路径隔离，不要关闭生产锁。
- 开机自启只写当前用户 `HKCU`，实时开关状态永远从注册表读回，不在 `prefs.json` 另存一份；关闭时同时清理 `Run` 值与同名 `StartupApproved` 记录，保留用户通过系统界面停用的决定。`prefs.json` 只保存一次性默认迁移标记 `autostart_default_applied`：首次运行默认开启，已启用或 Windows 明确停用则保留，注册表不可用则稍后重试，只有成功启用才落标记。测试只能碰隔离的临时注册表键（如 `HKCU\Software\ClaudeSwitchAutostartTest-*`）并清理。默认决策本身是纯函数单测；**启动沙箱 GUI 做截图/手工验证前，必须把沙箱 `prefs.json` 预置为 `"autostart_default_applied": true`（及所需 `language`/`mask_keys`），否则首次运行会真实写用户的 Run 启动项。** 不要对真实注册表验证默认开启。

### 测试隔离

- 测试不得访问真实网络、真实 `%USERPROFILE%\.claude` / `.claude.json`、真实 `%LOCALAPPDATA%\ClaudeSwitch` 供应商库或真实启动项。新测试沿用现有模式：系统临时目录 + 合成 profile/vault + 注入空闲/忙碌 guard + 进程内回环 `TcpListener`。
- 不要为了“手工验证”而对用户真实 Claude 配置执行 apply/undo/import/export，除非用户明确要求；CLI 在线检测会消耗请求，也不属于自动化测试。
- GUI 黑盒测试只走 feature `test-hooks` + 显式 `--test-mode` 的沙箱回环控制面（见 `docs/test-hooks.md`），使用临时 `CLAUDE_SWITCH_TEST_ROOT`、独立测试互斥体、隐藏窗口与令牌；测试模式不读写真实配置/供应商库/HKCU `Run`/升级目录/真实外网，自启、更新、代理测试、安装、文件选择框与沙箱外路径永久拒绝。不要对真实运行中的 `ClaudeSwitch.exe` 启用测试模式、发送测试消息或杀掉用户进程。

### CLI 契约

- 所有命令支持 `--json`：stdout 恰好一个紧凑 JSON 对象，失败也是；默认人读输出为短表格/几行结果，不打印进度动画。
- 退出码：0 成功；2 用法/输入/校验错误；3 可重试的占用（`APP_BUSY`、`CLAUDE_BUSY`）；4 被阻止（`PENDING_WRITE`、`NOTHING_TO_UNDO`、`UNDO_BLOCKED`、`EXPORT_EXISTS`）；5 执行失败或在线错误（含 `PARTIAL_WRITE`/`PARTIAL_UNDO`）。具体错误码和 JSON 字段以 `docs/cli.md` 为准；改契约时同步更新该文件与相关验收测试。
- CLI 的 JSON key 名、错误码和幂等语义（如重复 apply 返回 `already_active: true`）是给脚本/agent 用的稳定接口，不要随意重命名。

### GUI 与文案

- GUI 是纯 Win32 原生自绘，不是网页。新增绘制/交互时遵循 `view.rs`（状态与几何的唯一来源，绘制和命中测试共用同一组 rect）→ `view_*.rs`（只画）→ `ui.rs`（控制器/事件）的边界；几何尽量保持为纯函数并加单测。编辑页的 5 个原生 `EDIT` 子控件仍存在并接受同一输入校验；模型成功拉取后视觉目录由自绘行覆盖模型框并隐藏该原生 EDIT，底层模型文本仍是规范数据源（勾选写回文本）；切到 Edit as text 时恢复原生多行编辑，返回列表无损解析并保留未知 ID。自绘圆角/圆/渐变/裁剪统一走 `paint.rs` 的 CPU 覆盖率路径，不要为某个控件恢复 GDI+ 或另塞位图；新增几何必须保持抗锯齿并更新光栅化对照测试。
- 视觉 token 在 `src/ui/theme.rs`，设计依据 `docs/ui-design-spec.md`（附录 E 起为当前增量，冲突处优先于早期原型稿）；不要擅自改品牌色、字体层级或标准原生外壳。顶层窗口只使用系统非客户区和 Per-Monitor V2；缩放因子仅 `dpi/96`，由 `WM_DPICHANGED` 采用系统建议矩形，`WM_SIZE` 只异步失效重绘。不要恢复自绘窗口按钮、`SetWindowRgn` 顶层异形区、第二层 halo 窗口、启动时桌面快照背景或额外舒适缩放系数。已移除客户区旧顶部工具条；语言、自启、打码、更新检查只在「设置」弹窗。主界面是原生标题栏下直接 Hero + 工作台，Hero 仅显示 Auth Key 原始值（不带 env 名），两枚复制按钮固定在右；底部操作台只留 Undo/Apply 与状态行，不恢复底部测试按钮，也不做多选测试。编辑页卡片填满视口、页脚贴底，多出的高度全部给通栏模型目录/结构化列表，不再有右侧拉取卡片；Fetch/Deselect all/Edit as text/状态与说明位于目录下方；取消全选清空全部勾选但保留 fetched/extras 行，0 项时仍可见但禁用，文本模式不显示。拉取成功只报结果，不再附加保存提醒（常驻页脚范围说明保留）。窗口宽度低至约 1000 逻辑像素仍要可用。
- 界面新增或修改文案时，在 `src/i18n.rs` 的 `TABLE_EN` 和 `TABLE_ZH_CN` 同时添加稳定 key（占位符用 `{name}` 形式）；其余语言表目前为空并回退英文。不要在绘制代码里硬编码只有单一语言的用户可见句子（`view_editor.rs` 中少量沿袭设计稿的固定标签是既有例外，新代码优先走 `t()`/`tf()`/`tnf()`）。
- CLI 的摘要/错误文案目前以固定中文模板为主，不要把它误当成需要补全多语言的 GUI 表。

### 供应商模板

- `src/templates.rs` 是编译期静态数据，运行时不得为模板访问网络；更新清单要带可追溯来源并审阅 diff。`base_url` 必须是已归一化的 https 地址，不带尾斜杠、不以 `/v1` 结尾；模板 id 只是稳定 slug，不写入供应商库。
- 模板选择只预填新增表单（名称、Base URL、认证方式等），不保存供应商、不自动写入模型框、不覆盖已有手工内容（需确认弹窗）；`fallback_models` 只用于部分支持模板（`ModelSupport::Partial`）拉取结果的过滤和失败后的一键填入。编辑已有供应商时不显示模板选择器。

## 5. 工作方式与文档同步

- 先读相关模块的 `//!` 顶部注释和对应契约再改代码；本项目很多不变量写在注释里。保持现有代码风格、命名与错误处理方式，尽量做小而聚焦的修改，不顺手大重构。
- 工作区可能有用户或其他代理未提交的改动（例如模板功能）。不要用 `git reset --hard`、`git checkout -- .`、`git stash` 或整文件覆盖来“清理”；只动任务相关文件并保留既有改动。
- 用户可见行为变化：同步 `README.md` 与 `README.zh-CN.md`；CLI 契约变化：同步 `docs/cli.md`；界面变化：对照 `docs/ui-design-spec.md` 并在说明里列出验证结果（如自动化测试/实际启动截图；截图脚本等开发工具放在被忽略的 `tmp/`，不要提交）。
- 最终回复用简体中文，如实列出改了哪些文件、验证命令及真实结果（包括已知失败或未执行的步骤），以及按第 0 节生成的 release 产物/安装器 exe 的位置（若本次需要交付）。