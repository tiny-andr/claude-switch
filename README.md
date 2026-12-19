# Claude 模型切换器

一个面向 Windows 的原生小工具，用来查看 Claude Code 当前的模型配置、拉取并整理供应商的模型列表、检测 Key 是否可用，并把选定的「供应商 / 模型」一键应用到 Claude Code；附带可在 Windows 与 Linux 上运行的无窗口控制台 CLI。

- 原生 Win32 图形界面（「咖啡工坊」暖色主题，自绘 GDI+/ClearType 双缓冲渲染 + 原生 EDIT 输入控件），GUI 主程序约 0.81 MiB；另带无窗口的控制台伙伴 `ClaudeSwitchCli.exe`（约 0.55 MiB；Linux 上为 `ClaudeSwitchCli`），供 agent/脚本自行管理供应商并一键应用、撤销、导出/导入。两者共用同一核心与数据，无安装器、无 WebView、无常驻后台服务
- CLI 可独立完成供应商全流程：`add` / `edit --provider <ID>` / `remove --provider <ID>` 在单写者锁下校验并维护供应商库（Key 支持 `--key-file`、`--key-stdin` 或管道 stdin，不要求出现在 argv）；`models --provider <ID>` 在线拉取模型列表，`check --provider <ID>` 用与 GUI 相同的最小 Messages 请求检测 Key；均不读写 Claude `settings.json`、不运行会话 guard、不回显 Key
- CLI 支持 `export --out <FILE> [--force]` / `import --in <FILE>`：把可见供应商（不含隐藏自动导入快照）导出为明文 JSON，并在同一单写者锁下合并回供应商库；导入去重（相同 `name+base_url+auth+key` 跳过，同名同地址但 Key/认证不同自动改名 `name (2)`、`(3)`…），不读写 Claude `settings.json`，不运行会话 guard。导出文件本身含明文 Key（Unix 权限 0600），stdout/stderr/日志仍不回显 Key
- 窗口支持拖动标题条、从四边/四角缩放与最大化；用户缩放的逻辑下限为 **1000×720**（按有效 DPI 缩放换算成物理像素），默认逻辑尺寸 1252×920，Hero、输入框、列表、工作台和底部操作区随窗口大小自适应
- 应用空闲时工作集约 12 MB（私有内存约 2 MB），无常驻后台服务或高频轮询
- 只在 Claude 的 `settings.json` 里改动白名单字段，不生成长期备份文件；唯一的额外写入是应用成功后 best-effort 更新 `~/.claude.json` 的 `customApiKeyResponses` 以免 Claude Code 再次询问是否信任该 Key（见「改动边界」）
- 同一 Windows 登录会话内 GUI 与 `ClaudeSwitchCli.exe` 共用一个单写者互斥体：GUI 已运行时再次启动 GUI 会唤起已有窗口；GUI 占用时 CLI 立即返回结构化 `APP_BUSY`，不会让两个进程用各自的内存快照互相覆盖供应商库。Linux 上 CLI 使用数据目录锁文件上的非阻塞 `flock`，占用时同样返回 `APP_BUSY`（退出码 3）

> 当前版本 **v1.1.0** 适用于 **Windows 10/11 x64**，目标配置文件固定为 `%USERPROFILE%\.claude\settings.json`；Linux（x86_64）上只提供控制台 CLI，目标配置文件为 `$HOME/.claude/settings.json`（见下方「Linux（仅 CLI）」）。

## 快速开始

1. 运行源码构建产物 `target\release\ClaudeSwitch.exe`（在项目根目录执行 `cargo build --release --locked` 同时生成 GUI 与 `target\release\ClaudeSwitchCli.exe`）；也可以解压当前 **v1.1.0** 便携包 `dist\ClaudeSwitch-v1.1.0-win-x64.zip`（包内为两个 exe 与本说明）后直接运行，无需安装。`dist\` 是本机的发布归档目录，已由全局 Git 忽略规则排除、不纳入版本控制：`v1.1.0` 在 v1.0.1 的第七/八轮界面改动之上增加控制台 CLI；`v1.0.1` 是不含 CLI 的历史归档，`v1.0.0` 是 round6 历史归档，更早的 `v0.1.0–v0.3.4` 也未覆盖。
2. 首屏「当前 Claude 配置」只显示本工具可能修改的字段及其当前值：Base URL、认证 Key（只显示掩码）、主模型，以及已存在的可选槽位；每个可选槽位单独一行，并标注“已设置才同步替换”。文件路径、完整检查列表等不再平铺。配置读取失败、缺失或不可用时仍会给出简短原因。
3. 「供应商与模型」列表只显示你主动新增或保存的供应商。空库首次启动时工具仍可能在内部保留一份当前配置快照，但它只存于本工具自己的加密供应商库，不会出现在供应商列表中，不会改 Claude 配置，也不会联网。
4. 在「供应商与模型」中新增或编辑供应商：**单击**供应商只做选择，**双击**供应商（或选中后点 **编辑**）进入编辑页。**新增时**填写 Base URL、认证方式和 Key 后，可点击 **拉取模型列表**，工具会读取供应商的模型列表接口并填入左侧「模型 ID」多行文本框；也可以继续手动增删。如果 Claude 的 Anthropic 地址与模型列表不在同一路径（例如 MiniMax 的 Claude 地址是 `/anthropic`，模型列表在 `/v1/models`），请在可选的 **模型列表地址（OpenAI 兼容）** 中单独填写；留空则沿用主 Base URL。**编辑已有供应商时**，API Key 密码框先显示该供应商 Key 的固定长度掩码，旁边的提示只有一句「留空保留现有 Key」；点击或按 Tab 进入密码框时掩码立即清空并恢复真正的密码输入，此时并未修改已保存的 Key。若只是点进去不输入就保存（或直接点 **保存供应商**），供应商库中的旧 Key 保持不变；只有保存时密码框里有新输入才会替换旧 Key。可点击 API Key 标签右侧的 **复制 Key** 把供应商库中**已保存**的 Key 放入系统剪贴板（界面仍只显示掩码，输入框里尚未保存的新 Key 不会被复制）。先点 **拉取模型列表** 确认列表，再点 **保存供应商** 才会写入本工具自己的供应商库，不会改动 Claude 配置。
5. 选择模型后：
   - 点击 **测试所选 Key**：后台向选定端点发送一次只有一个 `hi` 的请求，检查 Key / 模型 / 端点是否可用；
   - 点击 **应用所选模型到 Claude**：按钮自身变成从左到右的暖色进度条（带轻微流光与前沿柔光），后台执行真实的会话保护检查与配置写入；成功后按钮变为绿色「应用成功」并停留约 2.6 秒，随后恢复可再次操作。失败时弹窗直接说明结果与下一步，不写入任何配置；
   - 点击 **撤销上次切换**：恢复到切换前这些字段的值。
6. 切换或撤销成功后，请**新开 Claude Code 会话**；已经在运行的旧会话不会热更新模型。
7. 可拖拽窗口边缘或右下角放大窗口，也可以使用最大化按钮；输入框、两个列表、详情区与底部按钮会随窗口同步扩展，文字和控件不会重叠。

**给 agent / 脚本**：先关闭 GUI 和正在活动的 Claude 会话（或等待空闲），可用控制台入口直接新增/编辑/删除供应商、在线拉取模型/检测 Key，再应用与撤销；默认输出短表格/几行结果，`--json` 输出单个紧凑结构化对象，任何输出都不含 Key：

```powershell
# 新增供应商（Key 从文件或 stdin 读取；--key 会进入 shell 历史/ps，不推荐）
ClaudeSwitchCli.exe add --name Work --base-url https://api.example.com/anthropic --auth bearer `
  --models "claude-opus-5-5,claude-sonnet-5-5" --default-model claude-opus-5-5 --key-file .\key.txt --json
ClaudeSwitchCli.exe providers --json
ClaudeSwitchCli.exe models --provider 1 --json
ClaudeSwitchCli.exe check --provider 1 --json
ClaudeSwitchCli.exe edit --provider 1 --name "Work" --json
ClaudeSwitchCli.exe remove --provider 1 --json
ClaudeSwitchCli.exe apply --provider 2 --model claude-opus-5-5 --json
ClaudeSwitchCli.exe undo --json
ClaudeSwitchCli.exe export --out providers.json --json
ClaudeSwitchCli.exe import --in providers.json --json
```

```bash
# Linux：Key 从管道 stdin 传入（或 --key-file <FILE> / --key-file -）
printf '%s\n' "$MY_KEY" | ClaudeSwitchCli add --name Work --base-url https://api.example.com/anthropic \
  --auth bearer --models "claude-opus-5-5,claude-sonnet-5-5" --key-stdin --json
ClaudeSwitchCli models --provider 1 --json
ClaudeSwitchCli check --provider 1 --json
```

命令、错误码和稳定 JSON 字段见 [`docs/cli.md`](docs/cli.md)；`ClaudeSwitchCli.exe --help` 只有十几行速查。

CLI 退出码：`0` 成功；`2` 用法/输入/不存在/字段校验失败（`USAGE` / `PROVIDER_NOT_FOUND` / `MODEL_NOT_FOUND` / `INPUT_NOT_FOUND` / `INVALID_JSON` / `INVALID_PROVIDER` / `KEY_INPUT_ERROR`）；`3` 可重试占用（`APP_BUSY` / `CLAUDE_BUSY`）；`4` 被阻止（`PENDING_WRITE` / `NOTHING_TO_UNDO` / `UNDO_BLOCKED` / `EXPORT_EXISTS`）；`5` 执行失败（`APPLY_FAILED` / `STATE_ERROR` / `LOCK_FAILED` / `EXPORT_FAILED` / `IMPORT_FAILED` / `PARTIAL_WRITE` / `PARTIAL_UNDO`，以及在线检测/拉取失败 `NETWORK_ERROR` / `TIMEOUT` / `AUTH_FAILED` / `HTTP_ERROR` / `PROTOCOL_ERROR`）。新增的 export/import 错误：导出目标已存在且无 `--force` → `EXPORT_EXISTS`（4）；导入文件缺失 → `INPUT_NOT_FOUND`（2）；JSON 非法、schema 不支持或字段无效 → `INVALID_JSON`（2）。在线错误中 `NETWORK_ERROR` / `TIMEOUT` 可重试，`AUTH_FAILED`（HTTP 401/403）不可重试，`HTTP_ERROR` 仅 429 与 5xx 可重试，`PROTOCOL_ERROR` 表示响应非法；`add`/`edit` 字段校验失败返回 `INVALID_PROVIDER`（2），Key 输入不可读/超限返回 `KEY_INPUT_ERROR`（2），Key 文件不存在返回 `INPUT_NOT_FOUND`（2）。

## Linux（仅 CLI）

Linux 上不需要也不构建 Win32 GUI、剪贴板与 Win32 guard：`cargo build --release --locked` 生成库与控制台 `target/release/ClaudeSwitchCli`（另有一个在 Linux 上仅打印提示并退出 1 的 `ClaudeSwitch` 占位可执行文件）；也可只构建 `cargo build --release --locked --bin ClaudeSwitchCli`。`build.rs` 在非 Windows 上自动跳过 rc 图标/清单嵌入。Windows 上原有 GUI + CLI 构建方式不变。

- **在线检测**：`models` / `check` 在 Linux 上通过 `ureq` + `rustls`（`ring` 加密后端、内置 `webpki-roots`）访问 HTTPS 并执行正常证书校验，不 shell 出 curl；不跟随重定向，回环/局域网私有地址直连且不使用环境代理，其余地址沿用环境代理设置。URL 推导、认证/版本请求头、15 秒总超时、1 MiB 响应上限与响应解析与 Windows WinHTTP 路径共用同一套代码（Windows 仍走 WinHTTP）。

- **路径**：Claude 配置为 `$HOME/.claude/settings.json`（镜像 Windows `%USERPROFILE%\.claude\settings.json`；`HOME` 未设置会给出明确错误）。Claude Code 信任文件为 `$CLAUDE_CONFIG_DIR/.claude.json`（`CLAUDE_CONFIG_DIR` 已设置且非空时）否则 `$HOME/.claude.json`（Windows 为 `%USERPROFILE%\.claude.json`）。本工具数据目录为 `$XDG_DATA_HOME/claude-switch`（`XDG_DATA_HOME` 已设置且非空时），否则 `$HOME/.local/share/claude-switch`，其中保存 `state.dat`、`claude-switch.log` 与锁文件 `claude-switch.lock`。
- **供应商库**：Linux 没有 DPAPI，`state.dat` 按约定保存 `AppData` 的明文 JSON，文件权限固定 `0600`，临时文件 + 原子替换，读取/保存执行同样的完整性校验；Windows 上仍走 DPAPI 加密路径。导出文件在 Unix 上也固定 `0600`。请注意 `state.dat` 与导出 JSON 都含明文 Key/Token，需限制访问权限与备份范围。
- **单写者锁**：在数据目录 `claude-switch.lock` 上做非阻塞 `flock(LOCK_EX | LOCK_NB)`，被占用时与 Windows 一样返回 `APP_BUSY` 退出码 3；Linux 无 GUI 进程。
- **会话 guard**：扫描 `/proc` 识别 Claude Code CLI（`claude`，以及命令行含 `@anthropic-ai/claude-code` 的 `node`/`bun`；排除 Claude Desktop 路径/名称），发现进程后运行 `claude agents --json`，沿用与 Windows 相同的判定：每个检测到的 PID 都必须为 `idle`，否则（忙碌、缺少 PID、探测拒绝/超时/输出异常）CLI 返回 `CLAUDE_BUSY`（退出码 3）。`add`/`edit`/`remove`/`import`/`export`/`models`/`check` 不运行 guard、不读写 Claude 配置（`models`/`check` 只读供应商库并访问供应商接口）。
- **日志本地时间**：Linux 上使用 `localtime_r` 输出 `YYYY-MM-DD HH:MM:SS` 本地时间。
- **测试**：`cargo test --locked` 在 Linux 上编译并运行全部非 Windows 测试（含 Linux 默认路径、明文 vault 0600、flock 占用/释放、伪 `/proc` guard 扫描、export/import 往返、CRUD 校验/锁、回环 mock 的 `models`/`check` 在线路径与真实进程验收）；Windows 专用测试（GUI、Win32 guard/vault 密文等）仅 Windows 编译。测试不访问真实外网；HTTPS 证书校验依赖 rustls + webpki-roots 默认链，未在自动化测试中做真实 TLS 握手。

## 界面结构

界面按 `H:\OpenDesign-design-draft\claude-switch` 的「咖啡工坊」设计稿施工（量化规范见 `docs/ui-design-spec.md`）：

- **磨砂标题条**：无系统外框；自绘圆角 + 浅暖白霜面 + 柔和外投影。标题条左侧是品牌标记与「Claude 模型切换器」，右侧是最小化/最大化(还原)/关闭；右上角的会话守护状态徽标已移除，整条可拖动（窗口按钮区域除外）。
- **深烘 Hero（紧凑配置摘要条）**：展示当前 Claude 配置（主模型以约 24–36px Georgia 展示，默认宽约 135px 高、无槽位时约 84px；Base URL、认证 Key 掩码）；本地配置读取失败或不可用时给出简短原因；存在未完成的写入时在 Hero 内显示警示条；已设置的可选槽位才列出，按可用宽度自动分列。**刷新按钮**位于 eyebrow 行「当前 Claude 配置 · 只读」胶囊右侧，是与深咖底融合的半透明暖光胶囊（悬停/按下提亮，Key 检测时显示旋转指示，应用写入期间禁用）；编辑页没有 Hero，因此不显示刷新按钮。
- **三栏工作台（紧凑、流体铺满）**：内容宽度 = 窗口宽度 − 32px（左右各留 16px 呼吸边，没有固定 1180 容器、不居中），供应商列 220–300px、模型列 250–420px、连接档案吃剩余宽度，三列等高。供应商列表每条为两行（首字头像 + 第一行名称 + 第二行「N 个模型」或绿色「当前配置」胶囊，行高 48px；单击选中、双击编辑；右上角「新增供应商」）。「当前配置」与当前浏览/选中的暖咖色高亮互相独立：未选中但实际生效的供应商整行浅鼠尾草绿 + 绿色状态胶囊；浏览另一个供应商时，暖咖色选中高亮移动，而「当前配置」标记仍留在真正生效的那一行。模型列表每条为一行（单选圆点 + 名称，行高 28px，默认模型勾选）；连接档案展示名称、供应商 ID、Base URL、Messages 端点、认证方式、Key 掩码、模型数、模型列表地址。列表视口随窗口高度拉伸、工作台一直铺到窗口底部（列表超出时可用滚轮/键盘滚动）。
- **命令栏**：运行中会话状态、上次切换记录、Key 检测结果/进度，以及「撤销上次切换」「测试所选 Key / 取消检测」「应用所选模型到 Claude」三个动作。会话守护信息仍在这里以文字展示，但不再有右上角胶囊指示器。
- **编辑页**：通栏流体（卡片左右各留 16px、随窗口变宽；三节左列说明约 184px，字段区随宽度伸展，右侧拉取卡片 240–360px）：深色标题区 + 三段表单（连接信息 / 认证凭据 / 模型目录）；输入框为空时显示占位符（Key 与模型文本域同样支持），聚焦的输入框带橙色描边与光晕，编辑已有供应商时密码框先显示固定长度掩码；右侧「拉取模型列表」卡片显示空闲说明、按当前「模型列表地址」变化的请求说明、拉取进度/结果与底部限制说明。四个单行输入框（名称 / Base URL / 模型列表地址 / API Key）的原生文本、占位符和密码掩码均垂直居中；认证方式与 API Key 同基线对齐；模型 ID 多行文本域保留顶部对齐和 12px 内边距。**编辑页是固定高度的桌面表单，不是可滚网页**：窗口从默认 920 高缩到最小 720 时，垂直留白、Hero/标题字号与拉取卡片内边距在 720–880 间连续收紧，使新增/编辑整张卡片（包括底部取消/保存、右侧按钮/状态/说明）始终在窗口内；≥880 继续使用原设计间距，默认 1252×920 不再有幽灵滚动范围。极端长的标题、拉取失败/说明或校验错误在各自区域内按可用行数截断并加省略号，优先保留校验错误，不把 footer 推出去。
- **反馈**：应用进行中由主按钮自身承担——深咖轨底 + 暖琥珀进度从左到右填充 + 轻柔的移动高光与前沿光晕；成功变绿色「✓ 应用成功」，停留约 2.6 秒，不再弹旧的底部成功 Toast；失败时居中模态弹窗（标题 18px、正文 13.5px，完整显示、绝不省略），应用失败标题统一「配置应用失败」，会话保护拒绝时正文为「未写入任何配置，claude会话活动中，请中断或等待当前活动的claude会话。」其他位置仍使用底部 Toast（信息 / 警示 / 错误等，可手动关闭并自动消失）、删除确认弹窗；所有文案与状态由真实数据驱动。
- **键盘**：Tab / Shift+Tab 在控件与输入框间循环，Enter / Space 激活当前控件，方向键移动列表选择或切换认证方式，Esc 关闭弹窗或退出编辑页（后台检测/拉取进行中时不退出）。PageUp / PageDown / Home / End 的整页滚动只作用于主界面，编辑页不响应。
- **滚动**：主界面用鼠标滚轮滚动整页或指针所在的供应商 / 模型列表。**新增与编辑供应商页面不随滚轮上下滚动，也不会整页翻页**；原生多行「模型 ID」文本框仍可在内容超出时由控件自身滚动内部文字，不影响整页位置。界面完全自绘，**不画浏览器式滚动条**（原生窗口、原生 EDIT 输入框与 GDI+ 自绘，不使用 Electron / WebView）。
- **缩放与 HiDPI**：用户鼠标拖动缩放的最小逻辑尺寸为 **1000×720**（`WM_GETMINMAXINFO.ptMinTrackSize`，随有效缩放换算为物理像素；主界面底部三颗操作按钮在最小窗口仍完整可见）。进程启用 Per-Monitor V2 DPI 感知。有效缩放 = 系统 DPI 缩放 × 大屏舒适系数，其中舒适系数 = `clamp(min(工作区宽/1920, 工作区高/1040), 1.0, 1.75)`（例如本机工作区 2560×1392 @100% 时取 1.333；4K@150% 时被工作区适配限制在约 2.21），并始终把默认窗口限制在工作区内（极端小屏才允许低于系统 DPI 缩放）。因此高分辨率或大尺寸屏幕上文字、控件与间距会随分辨率自动放大，而不是维持 13px 的物理小字；默认窗口在工作区居中，跨不同缩放的显示器时由 `WM_DPICHANGED` 用新显示器 DPI 重算缩放并重建字体。

## 改动边界

工具只读 `%USERPROFILE%\.claude\settings.json`，只可能修改其中 `env` 对象下的这些键：

| 字段 | 作用 |
| --- | --- |
| `env.ANTHROPIC_BASE_URL` | 供应商 API 基址（自动去掉末尾 `/`） |
| `env.ANTHROPIC_AUTH_TOKEN` | Bearer 认证时写入的 Key |
| `env.ANTHROPIC_API_KEY` | `x-api-key` 认证时写入的 Key |
| `env.ANTHROPIC_MODEL` | Claude Code 当前主模型 |
| `env.ANTHROPIC_DEFAULT_OPUS_MODEL` | 已存在时更新为所选模型；不存在不新增 |
| `env.ANTHROPIC_DEFAULT_SONNET_MODEL` | 同上 |
| `env.ANTHROPIC_DEFAULT_HAIKU_MODEL` | 同上 |
| `env.CLAUDE_CODE_SUBAGENT_MODEL` | 同上 |

具体行为：

- 只更新 `env` 中**已经存在**的可选槽位；不存在的槽位不会创建。
- 切换认证方式时写入所选认证键，并删除另一个旧认证键，避免两套凭据共存。
- 其余环境变量、根对象中的其他字段、键顺序、缩进、数字写法、换行符（CRLF/LF）、BOM 都保留。写入采用同目录临时文件 + 原子替换；不改系统环境变量。
- 应用成功写入 `settings.json` 后，工具会 best-effort 预批准 Claude Code 的 API Key 信任：在 `$CLAUDE_CONFIG_DIR/.claude.json`（未设置或为空时为 `$HOME/.claude.json`，Windows 为 `%USERPROFILE%\.claude.json`）的 `customApiKeyResponses.approved` 中加入本次写入 Key（`ANTHROPIC_AUTH_TOKEN` 或 `ANTHROPIC_API_KEY`）的**最后 20 个字符**，并把同一后缀从 `rejected` 中移除；文件或 `customApiKeyResponses` 缺失时会创建。只改该字段，其余内容原样保留，同样使用临时文件 + 原子替换，Unix 上保留已有文件权限（新文件 0600），Windows 上拒绝符号链接/重解析点。该步骤失败（文件缺失且无法创建、只读、格式异常等）只记脱敏告警，不回滚也不影响切换；少于 20 个字符的 Key 跳过且不输出任何敏感信息。撤销不会改动 `~/.claude.json`，已写入的批准会保留。
- 顶层 `model` 字段只检测提示，**不会修改**；名字含 `MODEL` 的其他环境变量也只提示、不修改。
- 第一版要求配置文件已经存在且是严格 UTF-8 JSON 对象；文件缺失、带注释或尾逗号、重复键、关键字段类型不对时会拒绝修改并显示原因，不会替你重写或“修复”配置。
- Base URL 接受 `https://`，以及本机回环或局域网私有地址的 `http://`：`localhost` / `127.0.0.1` / `[::1]`，`10.0.0.0/8`、`172.16.0.0/12`、`192.168.0.0/16`，IPv6 ULA `fc00::/7`。公网 `http://` 会被拒绝，避免明文传输 Key；局域网 `http://` 仍可能被同网段设备监听，只应用于你信任的网络（如自建 Magpie 网关 `http://192.168.1.12:3425`）。这里要填 Claude Code 的 **Anthropic 兼容地址**，不能以 `/v1` 结尾，因为 Claude Code 会再追加 `/v1/messages`；例如 MiniMax 应填 `https://api.minimax.cn/anthropic`，而不是 OpenAI 兼容地址 `https://api.minimax.cn/v1`。保存、检测、拉取和应用前都会校验并给出修正提示；已有 Claude 配置的只读展示不受影响。

## 功能说明

### 配置检测

每次打开、刷新、应用或撤销后会重新读取配置文件，并在本地校验文件是否可读、JSON 是否有效、Base URL 是否合法、认证键是否存在/是否重复。首屏顶部只展示本工具会改写的字段当前值：Base URL、`ANTHROPIC_AUTH_TOKEN` / `ANTHROPIC_API_KEY`（若同时存在会提示歧义）、`ANTHROPIC_MODEL` 以及已存在的可选槽位；其他 Claude 字段只参与本地校验，不会平铺到顶部。读取失败、文件缺失或配置不可用时会显示一行简短原因；存在未完成切换时会额外给出暂停写入的警告。Key 在任何界面文本、日志和错误信息中都只以固定长度的掩码显示。

这里的“配置可用性”只检查本地配置的结构和完整性，不需要联网。

### 模型列表拉取

只有点击 **拉取模型列表** 才会拉取模型目录，有两种来源：

- **未填写“模型列表地址（OpenAI 兼容）”（默认）**：请求 `GET {Base URL}/v1/models`，使用编辑框当前的 Base URL、认证方式（`Authorization: Bearer` 或 `x-api-key`）与 Key，带 `anthropic-version: 2023-06-01`。这是 Anthropic 风格接口，自动翻页最多 20 页，单页最多 1000 条。
- **填写了“模型列表地址（OpenAI 兼容）”**：使用该地址而不是主 Base URL 获取模型目录。可填基址（如 `https://api.minimax.cn/v1`）或完整列表地址（如 `https://api.minimax.cn/v1/models`）；工具会保存为去掉末尾 `/models` 后的基址，实际只请求一次 `GET {保存的基址}/models`。这条路径始终用同一 Key 以 `Authorization: Bearer` 认证，不带 `x-api-key`、`anthropic-version` 或分页参数，也不会自动翻页。该字段只用于本工具的模型列表拉取，**不会写入 Claude 配置**；Key 检测和应用仍只使用主 Base URL。填错或接口不可用时，错误提示会指出模型列表地址，可改回留空或手动填写模型 ID。
- 无论哪种来源：新增供应商时 Key 必填；编辑已有供应商时，Key 留空会复用已保存的 Key，填写新 Key 则临时使用新 Key（点保存前不会写库）。工具兼容 Anthropic 的 `{"data":[{"id":"..."}], "has_more": ..., "last_id": ...}` 与 OpenAI 风格的 `{"object":"list","data":[{"id":"..."}]}`；最终去重后最多保留 5000 个模型，模型 ID 去除首尾空白，忽略为空、含控制字符或超过 200 字符的项。
- 不跟随重定向，不把 Key 发往所配置的模型列表地址之外的主机；单次响应最多读取 1 MiB；总超时 15 秒，可点击 **取消拉取**。
- 若返回 HTTP 402，会明确提示“账户余额或套餐额度不足”，而不是笼统的请求错误；请充值或检查套餐，仍可继续手动填写模型 ID。
- 认证方式和 Base URL 要按供应商的 Claude Code / Anthropic SDK 文档配对。以 MiniMax 为例：Base URL 填 `https://api.minimax.cn/anthropic`；其 Anthropic SDK 文档写入 `ANTHROPIC_API_KEY`，所以这里选 **API Key（x-api-key）**。如果供应商文档要求 `ANTHROPIC_AUTH_TOKEN`（`Authorization: Bearer`），才选 Bearer。若仍提示 401/403，请检查 Key、账户权限或套餐状态。
- **成功**时把当前模型文本框整体替换为本次结果；**失败、空列表或取消**时保留左侧原有文本，不覆盖手工填写的内容。错误只显示脱敏后的固定中文提示，不展示服务端原文，也不显示 Key。
- 拉取期间输入框和保存按钮暂时锁定，窗口不阻塞。结果只进入当前编辑框，点击 **保存供应商** 后才连同可选的模型列表地址一起写入加密供应商库；保存供应商本身仍然不会修改 Claude 配置。

### Key 可用性检测

只有你主动点击 **测试所选 Key** 才会发起网络请求：

- `POST {Base URL}/v1/messages`
- `anthropic-version: 2023-06-01`，`Content-Type: application/json`
- Bearer 模式只带 `Authorization: Bearer <key>`；API Key 模式只带 `x-api-key: <key>`
- 请求体固定为所选模型、`max_tokens: 32`、`stream: false`、一条内容为 `hi` 的用户消息
- 本机回环与局域网私有地址直连（不经过系统代理）；其他主机走系统代理设置。校验 TLS；默认总超时 15 秒，可点击 **取消检测**；检测在后台线程进行，不阻塞窗口
- 根据 HTTP 状态、响应结构给出“Key 可用 / 认证失败 / 账户余额或套餐额度不足 / 被限流 / 模型或端点不可用 / 超时 / 网络错误 / 协议错误”等脱敏结论，不展示原始响应正文或请求头

成功只表示该模型端点此刻对这次最小请求有正常响应；限流、付费额度、地域限制、某些模型对 `max_tokens` 的特殊要求等可能影响实际聊天，工具不会自动重试或自动检测。

### 应用、撤销与运行中会话保护

- 供应商库可保存多个供应商，每个供应商可带多个模型；只有点击“应用”才会改 Claude 配置。
- 可以随时编辑已有供应商并再次拉取模型列表；拉取的新列表保存在供应商库中，只有之后点击“应用”才会影响 Claude。
- 应用在独立后台线程执行，窗口保持响应；按钮内进度由真实阶段驱动：会话检查 → 读取/校验配置 → 写入前复查 → 写入 Claude → 保存本地记录。进度是阶段反馈而非写入字节百分比；即使写入瞬间完成，至少展示约 0.9 秒进度动画再切成功绿，避免一闪而过。后台运行期间列表选择、刷新、新增/编辑/删除、检测、撤销和应用入口暂时锁定，避免并发写供应商库；失败时立即退出进度态弹窗，成功时保留绿色「应用成功」约 2.6 秒，用户开始其他操作会提前收起旧成功提示。
- 应用失败弹窗：被会话保护拦下时统一显示标题「配置应用失败」与两行正文「未写入任何配置，claude会话活动中，请中断或等待当前活动的claude会话。」不再展示 `claude agents --json`、PID、未返回状态等内部细节。其他类别的失败（如目标配置无效，或 Claude 已写入但本地历史保存失败）保留实际原因，不会错误声称“未写入”。
- 应用前和真正写文件前各检查一次运行中的 Claude Code CLI（排除 Claude Desktop）。没有检测到 CLI 时直接放行；检测到 CLI 时运行一次官方的 `claude agents --json`，只有每个检测到的进程 PID 都被明确标记为 `idle` 才放行。官方状态为其他值（正在回复或执行任务等）时拒绝；探测超时/失败、输出异常或缺少对应 PID 时也按会话保护拒绝，弹窗统一建议中断或等待当前活动会话。工具不会结束 Claude 进程，也不提供强制写入。
- 供应商列表的「当前配置」标记由磁盘上真实读到的 Claude 配置推导，不是简单记住“上次点了谁”：要求 Base URL（标准化后）、认证方式与对应 Key 完全一致、另一认证键不存在、优先模型列表包含当前主模型；完全重复的连接档案按最近成功应用记录决胜，否则取列表首项，始终最多标记一行。仅重命名供应商不影响标记；改了地址/Key/认证方式而尚未重新应用则不再标记；外部修改配置或撤销后点刷新/自动刷新会校正。该标记只表达“实际生效的供应商”，不会改变浏览选中态，也不代表当前所选模型已经被应用。
- 每次成功应用会记录实际变化的字段及旧值（最多保留 20 条）。不创建长期 `.bak` 文件；写前日志保存在加密库中，异常中断后重启会按 Claude 配置文件的实际状态恢复/提示，无法判定时保留待处理状态并拒绝继续写入，避免雪崩式误改。
- 撤销前要求每个被改字段的当前值仍等于上次写入值；如果 Claude 配置已被别的程序修改就会停止撤销，不会部分恢复或覆盖别人的修改。
- 清理历史、删除供应商不会修改 Claude 配置。

## 本工具自己的数据

Windows 上工具只额外在 `%LOCALAPPDATA%\ClaudeSwitch\` 写入自己的数据；Linux 上在 `$XDG_DATA_HOME/claude-switch` 或 `$HOME/.local/share/claude-switch` 写入同样的文件：

- `state.dat`：供应商、模型列表、Key、切换记录和写前日志。Windows 上整体用 DPAPI（CurrentUser 作用域）加密，磁盘上没有明文 Key 或明文 JSON，换 Windows 用户或换机器后无法解密；Linux 上无 DPAPI，按约定保存明文 JSON，文件权限固定 `0600`，原子替换并在加载/保存时执行相同的完整性校验。
- `claude-switch.log`：脱敏操作日志；超过 1 MiB 自动轮转为 `claude-switch.log.old`，只保留一份旧日志。日志不记录 Key、请求头或响应正文。
- `claude-switch.lock`（仅 Linux）：单写者 flock 锁文件。
- `export --out <FILE>` 生成的导出的文件是明文 JSON，包含所有可见供应商的完整 Key/Token（Unix 权限 0600）；该文件由用户自行保管，CLI 不会把它打印到 stdout/stderr/日志。

Windows DPAPI 可以降低误拷库/扫盘造成的泄露风险，但**不能防御以同一 Windows 用户身份运行的恶意程序**，也不能替代系统账户安全；Linux 明文 `state.dat` 更应依赖文件系统权限与目录隔离。删除整个应用数据目录等于丢弃供应商库和撤销历史，不会改动 Claude 配置。

**复制 Key** 成功后，Key 会以明文留在 Windows 系统剪贴板中，直到被覆盖或清空；Windows 剪贴板历史、云同步或其他读取剪贴板的程序可能接触该明文。请只在你信任的桌面会话中使用，粘贴后及时清空或覆盖剪贴板。

## 从源码构建与测试

Windows：环境要求为 Windows x64、Rust 工具链（edition 2024，已在 Rust 1.99.1 MSVC 验证）。运行时不需要安装 .NET/Node/Python。

```powershell
cargo build --release --locked
cargo test --locked
```

产物为 `target\release\ClaudeSwitch.exe` 与控制台伙伴 `target\release\ClaudeSwitchCli.exe`。

Linux（如 N6005 x86_64）：只需 Rust 工具链（edition 2024；已在 Rust 1.100.1 验证），`cargo build --release --locked` 不会编译任何 Windows-only 代码（Cargo.toml 中 `windows-sys` 为 Windows 目标专属依赖，`src/main.rs` GUI 仅在 Windows 编译，`netcheck`/`clipboard`/`ui` 仅在 Windows 编译，`build.rs` 跳过 rc）：

```bash
cargo build --release --locked                      # 库 + ClaudeSwitchCli（及 Linux 占位 ClaudeSwitch）
cargo build --release --locked --bin ClaudeSwitchCli
cargo test --locked
```

Linux 产物为 `target/release/ClaudeSwitchCli`。测试只使用临时目录、合成 settings/vault 与本地回环 mock 服务，不读写真实 Claude 配置或供应商库、不访问真实模型服务（CLI 的生产 guard 路径只会在没有活动 Claude 时写测试沙箱，否则断言返回 `CLAUDE_BUSY` 且沙箱未变）。Linux 上的 guard 测试使用伪 `/proc` 根目录与注入探测函数，不依赖机器上存在真实 Claude 进程。

界面与交互验收（同样在隔离沙箱与本机回环 mock 中运行，不触碰真实 Claude 配置）：

```powershell
python scripts\ui_round3_verify.py --exe target\release\ClaudeSwitch.exe --out target\ui-round3
python scripts\ui_closure_verify.py --out target\ui-closure
```

脚本真实启动成品窗口、模拟鼠标/键盘/滚轮输入并逐像素比对截图，报告分别写入 `target\ui-round3\report.json` 与 `target\ui-closure\report.json`（含被测 exe 的 SHA-256、每项检查与截图哈希）。

第三轮归档验收记录（历史版本 exe SHA-256 `042ee86f…baf0`，815104 字节；仅作历史记录，不代表当前构建）：

- `cargo test --locked`：单元 121 + 界面 92 + 跨模块 3 全部通过（另 1 个既有 `#[ignore]` 用例会临时改写系统剪贴板，需显式 `--ignored` 运行；剪贴板往返由收尾验收覆盖）。
- `ui_round3_verify.py`：27 pass / 0 fail / 3 not_tested（该脚本未执行的成功保存 toast、复制 Key、toast 关闭三项）。
- `ui_closure_verify.py`：21 pass / 0 fail / 0 not_tested —— 补证保存成功 toast 与落盘、复制 Key 的剪贴板逐字节往返、toast 自动消失（Apply / Undo / Save 实测 3995 / 4017 / 4013 ms）与手动关闭，以及新增 / 编辑 / 删除 / 撤销等完整交互。

第三轮原生适配的改动对照、缩放公式、验收中修复的问题（无菜单窗口的 Alt 菜单模式吞键、滚轮后悬停跟随旧行、Toast 到点补时）与验收说明见 `docs/ui-round3-native-adaptation.md`。

第四轮（玻璃外壳拖动卡顿/拖影/无法鼠标缩放修复、徽章与刷新并入标题条、紧凑响应式 Hero、列表与按钮去粗体）见 `docs/ui-round4-glass-typography.md`；该轮的实测数据、鼠标交互与截图记录在 `target\ui-round4\report.json`。

第五轮（最小缩放下限 760×560 → 1000×720，避免缩小时主界面底部操作栏被挤出窗口）见 `docs/ui-round5-minimum-window.md`；真实鼠标拖拽证据与下限尺寸实拍在 `target\ui-round5\`。

第六轮（去掉 `WS_THICKFRAME` 消除失焦白线/焦点灰线、单行原生输入框文字垂直居中、认证方式与 API Key 对齐、修复编辑页缩放闪烁、任务栏改用程序内嵌图标；另记录了会话状态刷新时机）见 `docs/ui-round6-focus-border-editor-flicker.md`；最终实机证据在 `target\ui-round6\`。

第七轮（应用失败弹窗改为短而直接的说明并缩小字号/取消截断；应用主按钮内嵌左→右进度条、暖色微光、绿色「应用成功」；供应商列表用两行布局和浅绿状态胶囊标记真实当前配置；删掉标题条右上角会话状态徽标、刷新按钮移到 Hero eyebrow 的只读胶囊右侧）见 `docs/ui-round7-apply-feedback.md`。该轮结束时 `target\release\ClaudeSwitch.exe` 为 848384 字节，SHA-256 `4ef83b2aa0e93da1080c00e1b4f169287c0e249d4812757927677209e2fa2377`；`cargo test --locked`：库 123 + 界面 114（另 1 个既有剪贴板 ignored）+ 跨模块 3 全通过。合成状态离屏实拍在 `target\ui-round7\`，隔离沙箱成品实拍验证了真实后台应用与失败弹窗。

第八轮（新增/编辑供应商表单禁止整页滚轮；修正 Hero 高度重复计入造成的幽灵滚动范围；720–880 连续收紧垂直密度，1000×720 整卡与底栏仍完整可操作；超长动态文字区域内截断；不自动滚页）见 `docs/ui-round8-fixed-editor.md`，其中也记录了本轮对模型可用性探活文档与现有 Key 检测实现的评估（未改 `netcheck`）。随后定版 **v1.0.1**：Cargo 包版本与内嵌清单版本升到 1.0.1 后重新构建，功能/布局代码不再变化。该版 `target\release\ClaudeSwitch.exe` 与 `dist\ClaudeSwitch-v1.0.1-win-x64.zip` 内的 exe 均为 849408 字节，SHA-256 `726CF1B48AA10264AD6CB5F0CA24A5422D7D348C2DACFB3C9C0CDE9009F2C6CB`；定版 `cargo test --locked`：库 123 + 界面 115（另 1 个既有剪贴板 ignored）+ 跨模块 3 全部通过。隔离沙箱默认/最小尺寸成品实拍与滚轮前后证据在 `target\ui-round8\`（实拍使用定版前同功能的 1.0.0 构建，SHA-256 `765A4846…923D1`）。

**v1.1.0（ClaudeSwitchCli）**：新增独立控制台 `ClaudeSwitchCli.exe`，复用 `AppService` 的 DPAPI 库、两次会话保护、原子写入、撤销与「当前配置」判定；开放 `providers` / `apply` / `undo`，支持人读短输出与 `--json` 单对象、稳定退出码/错误码、默认不回显未知参数。GUI 与 CLI 共用原单实例互斥体，GUI 开着时 CLI 结构化拒绝且不并发写库；不提供绕过 guard 或命令行传 Key 的入口。实现与契约见 `docs/cli.md`。`cargo test --locked`：库 131 + GUI 113（另 1 个既有剪贴板 ignored）+ CLI 子进程验收 1 + 既有集成 3 全通过；本机真实 CLI 在生产 guard 下因活动 Claude 会话返回 `CLAUDE_BUSY`（退出 3，合成配置未变），空闲 guard 的成功 apply/undo 由库级隔离测试覆盖。当前 `target\release\ClaudeSwitch.exe`：848896 字节，SHA-256 `E8F217C36E1935FB0833EBCE3A9FF8FB64A1C73B506DC595F799FE6027C4B03A`；`ClaudeSwitchCli.exe`：577024 字节，SHA-256 `344A1ABB163E3717E6A81A23C5E29729DF1942221D3B1CB10DD3FF143C78822D`。便携包为 `dist\ClaudeSwitch-v1.1.0-win-x64.zip`。

项目结构：

- `src/settings.rs`：严格读取、保留原始字节的字段级修改与回滚计划
- `src/vault.rs`：本地供应商库（Windows DPAPI 加密；Linux 明文 JSON 0600 + 原子替换 + 完整性校验）与数据目录默认路径
- `src/netcheck.rs`：Key 检测与供应商模型列表拉取（Windows WinHTTP；Linux ureq + rustls；URL/请求头/超时/解析共用）
- `src/guard.rs`：运行中 Claude Code 进程识别与官方空闲会话状态判定（Windows Toolhelp32；Linux `/proc` 扫描；共用 `claude agents --json` 解析与严格空闲判定）
- `src/clipboard.rs`：用户点击「复制 Key」时的 Windows 剪贴板写入
- `src/instance.rs`：库级共享的单写者锁（Windows 命名互斥体；Linux 数据目录 flock），以及 Windows GUI 唤回已有窗口
- `src/service.rs`：供应商管理、应用/撤销、崩溃恢复与审计日志；`apply_observed` 提供阶段回调，`ApplyErrorKind` 区分会话保护拒绝与其他失败；`visible_providers` / `current_provider_id` 为 GUI 与 CLI 共用
- `src/cli.rs`、`src/bin/ClaudeSwitchCli.rs`：无窗口控制台的参数解析、单写者后端、guard 错误映射、供应商 CRUD（`add`/`edit`/`remove`，Key 文件/stdin 输入）、在线 `models`/`check` 与错误码映射、export/import（明文 JSON、去重/改名、不触碰 Claude 配置与 guard）、结构化 JSON/短文本输出；控制台子系统由独立 bin 默认提供
- `src/ui.rs`：Win32 原生界面控制器（窗口过程、可缩放布局与几何计算、命中测试、焦点/键盘/滚动、原生 EDIT 对齐与占位符覆盖层、已有 Key 的掩码显示与聚焦清空、后台检测/拉取/应用线程与结果回收、进度动画和成功态定时器、真实配置→当前供应商匹配、Toast）
- `src/ui/theme.rs`：设计 token（咖啡工坊色板、圆角、字号）与颜色混合工具
- `src/ui/glass.rs`：无边框圆角玻璃外壳（锚定窗口的霜面纹理、分层亮沿/柔影、外轮廓圆角区域、移动只平移表面、交互式缩放延迟重建）
- `src/ui/view_caption.rs`：磨砂标题条自绘标题与窗口控制按钮
- `src/ui/paint.rs`：双缓冲 Canvas（GDI+ 抗锯齿矢量与半透明合成、水平线性/多色标预设渐变、GDI ClearType 文字、段落换行与椭圆裁剪）
- `src/ui/icons.rs`：矢量图标（SVG path 解析与栅格化，含 Spinner 旋转帧）
- `src/ui/view.rs`、`src/ui/view_main.rs`、`src/ui/view_editor.rs`、`src/ui/view_overlay.rs`、`src/ui/view_common.rs`：主界面（深烘 Hero 内的刷新按钮、三栏工作台、当前配置行标记、按钮内进度/成功反馈、状态带）、编辑页（三节表单、拉取卡片；自适应垂直密度与动态文字行数限额保证固定版式）与 Toast/模态的纯绘制层与视图模型
- `docs/ui-design-spec.md`：按设计稿量化出的设计规范（色值、逐区盒坐标、字体、全部状态与文案）
- `scripts/`：设计原型基准截图（`capture-prototype-shots.py`）、成品窗口截图（`ui-shot.ps1`、`test-ui-shot.ps1`）与真实鼠标/键盘/滚轮驱动的交互验收脚本（`ui_interaction_acceptance.py`、`ui_round3_verify.py`、`ui_closure_verify.py`）
- `resources/app.ico`、`resources/app.rc`：由 `docs/cli-256.png` 生成并内嵌的窗口/可执行文件图标与清单
- `tests/lead_acceptance.rs`：跨模块验收测试；`tests/cli_acceptance.rs`：真实 `ClaudeSwitchCli` 进程的沙箱契约验收（含 Linux 路径、export/import 往返、CRUD/stdin Key/锁占用与回环 mock 在线检测）
- `docs/cli.md`：CLI 快速流程、add/edit/remove 契约、models/check 契约与错误码、export/import 契约、JSON 形状、退出/错误码、Linux 路径/明文 vault/flock/proc guard/在线传输、并发与会话保护限制
- `docs/v1-internal-contract.md`：第一版内部接口与行为契约

## 已知限制

- 当前版本范围：不支持多套 Claude 配置/多 Profile 共存，不支持自定义 `CLAUDE_CONFIG_DIR`，不管理系统策略级 settings，也不适配会绕过这些变量的第三方路由工具。Windows 单实例锁只在同一登录会话内生效，不同 Windows 用户/会话仍各自独立运行；Linux 锁按数据目录（`XDG_DATA_HOME`/`HOME`）生效。
- Linux 仅支持 CLI：无 GUI、无剪贴板集成；`models`/`check` 在线检测可用（ureq + rustls 正常证书校验）。Linux 的 `state.dat` 与 export 文件为明文（0600），无 DPAPI 保护。
- 模型列表拉取默认只认 `GET {Base URL}/v1/models` 以及 `data[].id` 结构，分页按 Anthropic 的 `has_more` + `last_id`（请求参数 `after_id`）处理；若填写了可选的 OpenAI 兼容模型列表地址，则只对该地址做一次带 Bearer 的 `GET {基址}/models`，也不翻页。两种方式都不支持 GraphQL、其他认证头（如 `x-api-key` 的独立 OpenAI 兼容列表）或需要额外权限的目录接口。若供应商返回 404、403、畸形数据或空列表，仍可手动填写模型 ID。
- Windows 只识别 `claude.exe` 和命令行中包含 `@anthropic-ai/claude-code` 的 `node.exe` / `bun.exe`；Linux 扫描 `/proc` 识别 `claude` 以及命令行含 `@anthropic-ai/claude-code` 的 `node`/`bun`，并排除 Claude Desktop。其他启动方式可能检测不到，因此运行前请自行结束相关 Claude 会话。检测到进程后依赖 PATH 中可用的 `claude` 执行 `claude agents --json`（单次查询限时 2.5 秒、输出上限 2 MiB）；官方状态不是 `idle`、查询失败或缺少对应 PID 都会阻止写入并给出原因。
- CLI 的 `add`/`edit` 支持 `--key` 显式传 Key，但 Key 会留在 shell 历史与 `ps` 参数中，文档明确建议改用 `--key-file` / `--key-stdin` / `--key-file -` 或管道 stdin；任何命令输出、错误与日志都不回显 Key。CLI 的 `add`/`edit`/`remove` 名称不强制唯一（与 GUI 一致）；`import` 的自动改名仅用于导入合并。Windows GUI 运行期间 CLI 不提供只读旁路，统一返回 `APP_BUSY`，不做本地 IPC；其他 Windows 用户或会话的进程不能共享本用户的 DPAPI 库。
- 应用成功只改配置，不会重启或刷新现有 Claude Code 会话。
- 若第三方中转站不完全兼容 Anthropic Messages 协议（例如需要非标准认证头或响应结构），Key 检测可能失败；界面会显示脱敏原因，但不会显示服务端原文。
