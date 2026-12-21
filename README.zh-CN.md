![ClaudeSwitch](docs/screenshot.png)

# ClaudeSwitch

管理 Claude Code 的模型供应商配置：保存多套 Anthropic 兼容端点（Base URL、API Key、模型列表），需要时一键切换到其中一套。

提供两个入口：Windows 原生图形界面，以及 Windows 和 Linux 上都能运行的控制台 CLI（适合脚本和 agent）。

## 功能

- 管理供应商：名称、Base URL、认证方式（`bearer` / `api_key`）、Key、模型、默认模型，以及可选的独立模型列表地址
- 在线拉取供应商的模型列表，并以可搜索、可折叠、可勾选的分组目录浏览，支持「取消全选」，同时保留无损的多行文本编辑兜底
- 一次只检测一个模型（最小请求），在弹窗中查看上游 HTTP 状态和原始响应正文；对 OpenCode Go 官方端点的检测会携带它要求的会话路由头
- 设置对话框：界面语言、登录时自动启动、界面上隐藏密钥、供本工具自身请求使用的可选网络代理，以及手动检查 GitHub 更新
- 应用：把 Base URL、Key、模型写进 Claude Code 的 `settings.json`，同时把 Key 登记到 Claude Code 的信任列表，下次启动不再询问
- 撤销上一次应用
- 导出 / 导入全部供应商（明文 JSON）
- 写入前检查是否有运行中的 Claude Code 会话，忙或状态不明就拒绝写入
- 当前用户开机自启：新配置默认开启，可在「设置」中随时开关，不需要管理员权限

## 平台

| | GUI | CLI |
|---|---|---|
| Windows 10/11 x64 | 支持 | 支持 |
| Linux x86_64 | 不支持 | 支持 |

前提：本机已安装 Claude Code（`claude`）。

## 安装

Windows 便携包：下载 Release 里的 `ClaudeSwitch-v*-win-x64.zip`，解压后直接运行 `ClaudeSwitch.exe`。没有安装器，没有后台服务。

从源码构建（Rust 1.85+，edition 2024）：

```bash
cargo build --release --locked
```

Windows 生成 `target/release/ClaudeSwitch.exe` 和 `ClaudeSwitchCli.exe`；Linux 只生成 `ClaudeSwitchCli`。

## 图形界面怎么用

1. 顶部 Hero 显示磁盘上 Claude Code 当前生效的配置：主模型、Base URL、认证 Key 的值。认证 Key 只显示值本身，不再带 `ANTHROPIC_AUTH_TOKEN =` 或 `ANTHROPIC_API_KEY =` 前缀。设置里「隐藏密钥」开启时只显示打码值；关闭后显示完整值。Base URL 与认证 Key 各有一个固定在右侧的「复制」按钮：长地址或长 Key 只在可伸缩的值列里以省略号截断，绝不会把复制按钮挤走；点击复制得到的始终是底下完整的原值。复制成功只在按钮上原地显示绿色对勾与「已复制」1.5 秒，不另弹成功 toast。
2. 「供应商与模型」标题右边紧挨着一个「设置」按钮，和「新增供应商」同为 Soft 胶囊样式。设置弹窗里依次有语言下拉框、「登录时自动启动」、「隐藏密钥」、「使用代理」和「检查更新」，更新结果显示在按钮右边。点「完成」、右上角 × 或按 Esc 关闭。
3. 在「供应商与模型」中新增或编辑供应商：填 Base URL、认证方式、Key，拉取模型列表或手填模型 ID，再保存。保存只写本工具自己的库，不动 Claude 配置。拉取成功后，通栏的模型区变成带搜索框的结构化目录：分组标题可折叠/展开，每个模型前有复选框，列表可真实纵向滚动（鼠标滚轮或 Page Up/Page Down/Home/End）。增删勾选会同步到真正保存的模型列表。「取消全选」位于「拉取模型列表」和「改为文本编辑」之间：一次清空所有已勾选模型（包括被当前搜索隐藏的以及手动添加后勾选的条目），但保留全部已拉取行，之后仍可逐项重新勾选；一项未选时按钮留在原位并禁用。点「改为文本编辑」可切回无损的多行文本框；在文本里手改后点「返回列表」，已知 ID 按原顺序还原为勾选行，拉取列表里没有的自定义 ID 也会保留并显示为已勾选（无法归类的归入「其他模型」）。重新拉取会用新结果替换目录。拉取成功只报告拉取结果，不再追加“点击保存后才写入供应商库”的提醒；页脚常驻说明已交代保存只写本工具供应商库、不改 Claude 配置。
4. 在模型列表里保持单选：用鼠标右键点某一行会先选中它，并弹出只有一个动作的菜单「测试所选模型」。底部操作台不再有「测试所选 Key」按钮，也不提供多选批量测试。
5. 点菜单后立即弹出检测弹窗：先显示进行中，完成后显示 HTTP 状态、耗时以及「响应正文（原始）」——按上游返回原样展示，只按面板宽度折行，长内容可滚动，不改写、不美化成友好诊断。若根本没连上服务器（无 HTTP 响应），原样区改为显示传输诊断。返回合法 HTTP 200 且 `stop_reason` 为 `max_tokens` 的 message 仍然算 Key/模型可用；检测超时仍为 15 秒。进行中可按 Esc 或「取消」中止，完成后点「关闭」或按 Esc 返回。

   OpenCode Go 的官方 Messages 端点要求通过 `x-opencode-session` 标明稳定的会话标识。你在 Claude Code 里聊天时，它会自动带上自己的原生会话标识，所以在 Claude 里可用；而本工具直接发出的裸探测没有这个头，就会被网关以 HTTP 400 `MissingSessionID` 拒绝，并不是 Key 或模型不可用。现在对 OpenCode Go 的两种官方 Base URL `https://opencode.ai/inference/go` 与 `https://opencode.ai/inference/go/anthropic`（内置模板和已有供应商保存的正是后者），每次独立探测都会附带一个新的、不透明的 UUID 会话标识。它只是路由元数据，不是凭据：由系统随机源生成，不保存、不写日志；其他供应商以及同域名的 OpenCode Zen / Anthropic 端点不会收到这个头。
6. 点「应用所选模型到 Claude」写入，然后新开一个 Claude Code 会话才会生效，已在运行的不会热更新。「撤销上次切换」只恢复上一次应用改过的字段。

界面只保留 Windows 原生标题栏与窗口边框，应用内不再有第二条顶部工具条；主界面和编辑页都从原生标题栏下方直接开始，四周留白一致。拖动、缩放、贴靠以及在不同显示缩放的显示器之间移动都交给系统，语言和自启只在设置里。

整体保持紧凑密度：收紧留白、控件外框和重复说明，校验、遮罩、危险操作、忙碌与恢复提示照常可见。新增/编辑供应商时表单铺满卡片宽度，「拉取模型列表」「取消全选」「改为文本编辑」和拉取状态排成一行放在模型目录下方，保存栏始终贴底；窗口比表单自然高度更高时，多出的高度全部给结构化模型目录，不再有旧的右侧拉取面板。设置弹窗保留压暗的页面与弹窗静态底图：鼠标掠过设置控件或在语言列表项之间移动时，只从底图恢复并重绘旧、新高亮所在的局部矩形，不再整窗重画。圆角矩形、圆与圆形裁剪使用 CPU 解析覆盖率光栅化：卡片、弹窗、面板等空间充足的圆角矩形采用 Apple 风格的连续曲率轮廓（每个角由三段三次贝塞尔组成，肩部曲率从零渐入、再对称切出），胶囊、药丸和几何更紧的小控件自动保持同半径圆弧；在 100%、125%、150%、200% 缩放下边缘都平滑。

动效克制且只改局部像素：设置里的开关在 180 ms 内由 Canvas 直接插值，旋钮与轨道颜色一起过渡，每次只重画开关所在的小矩形，不重建整窗；操作反馈 Toast 在 240 ms 内上移 8 px 并淡入，只在缓存的底图上合成它自己的矩形。开关停稳后，设置弹窗背后压暗的页面才统一刷新，因此切换「隐藏密钥」后重新打码的密钥会随即更新。指针高亮、选择、菜单开合、页面切换和滚轮均为即时状态更新，没有整窗交叉淡化、滚动缓停或悬停动画。遵循 Windows「设置 → 辅助功能 → 视觉效果 → 动画效果（显示动画）」：关闭后，开关与 Toast 直接呈现最终状态，真实进度、忙碌旋转、成功与错误反馈仍保留。

「登录时自动启动」对新配置默认开启：首次运行且能读到系统启动项状态时设置一次；若 Windows 已记录为启用，或用户/系统已明确停用，则保留该状态，不覆盖用户通过任务管理器等系统界面作出的决定。开启后每次登录 Windows 会自动启动本工具；关闭时会同时删除当前用户注册表里的启动项和同名系统记录，不留残留。程序被移动或更新后，运行一次新位置的 `ClaudeSwitch.exe` 即可把启动项路径自动改为当前路径。「隐藏密钥」同样默认开启，它只影响屏幕显示和已保存 Key 输入框的回显，不改变「复制」或供应商库里保存的完整值。

「使用代理」默认开启：协议为「HTTP / HTTPS」，地址 `127.0.0.1`，端口 `7897`，用户名和密码留空。点「SOCKS5」或「HTTP / HTTPS」切换协议；地址栏接受主机名或 IPv4 地址（不要带 `http://`、路径或端口），端口单独填写。认证是可选的：用户名和密码要么都填，要么都留空。「HTTP / HTTPS」指用 HTTP 代理：普通 `http://` 请求由代理转发，`https://` 目标通过 `CONNECT` 隧道到达，常见的本地混合端口代理即可这样使用。SOCKS5 在本地完成握手，支持 RFC 1929 用户名/密码认证。

修改会立即保存。「测试代理」先校验输入框里的当前值：地址或端口不合法、只填了一半凭据时只在按钮旁显示错误，不发起任何请求。校验通过后经所填代理匿名请求 `https://api.github.com/zen`（HTTPS GET，15 秒预算），在原地显示「代理连接成功」、认证失败、超时或无法连接。只要目标返回了任意 HTTP 响应（包括错误状态码）就说明代理隧道已连通；HTTP `407` 或 SOCKS5 拒绝认证会单独报认证失败。编辑任一字段、切换协议或关闭代理都会取消进行中的测试并清除旧结果。

开关开启时，ClaudeSwitch 自己的每个在线动作都走选中的代理：Key 检测、模型列表拉取、更新检查（含其 GitHub 请求）以及代理测试本身；本地地址也不绕过。不会回退到环境变量或 Windows 系统代理。开关关闭时，代理卡片收起为只剩标题和开关：协议选择、地址/端口、用户名/密码、测试按钮及旧测试结果全部隐藏，下方的更新检查与弹窗底部也随之上移。再次开启会原样恢复已保存的字段，此时 ClaudeSwitch 直接连接并忽略这些残留值。这套设置只属于 ClaudeSwitch：它不配置 Claude Code，不往 `settings.json` 写代理环境变量，也不改变 Claude Code 自身的网络流量。密码随其余代理配置一起保存在受保护的 `proxy.dat`，不进 `prefs.json`，不会出现在日志、测试结果或错误消息中。

「检查更新」只在你主动点击设置里的按钮时发起请求：用 HTTPS 读取本仓库在 GitHub 上的公开最新 Release 信息（不发送 API Key 或任何供应商凭据），与当前版本比较，并在按钮右侧原地显示「发现新版本 / 已是最新 / 网络错误 / 代理认证失败 / 代理设置无效 / 超时 / 被限流 / 响应无效」等结果。它只报告结果，不会自动下载、安装或运行更新，也不会在后台定时检查。

## 命令行怎么用

所有命令都支持 `--json`（stdout 输出单个 JSON 对象，给程序读）；默认输出给人看的短文本。任何输出都不含 Key。

```bash
# 查看已有供应商（id 从这里来）
ClaudeSwitchCli providers --json

# 新增：key 从文件或 stdin 读，避免出现在进程参数里
ClaudeSwitchCli add --name Work --base-url https://api.example.com/anthropic --auth bearer \
  --models "claude-opus-5-5,claude-sonnet-5-5" --default-model claude-opus-5-5 \
  --key-file key.txt --json

ClaudeSwitchCli models --provider 1 --json          # 拉取模型列表
ClaudeSwitchCli check --provider 1 --json           # 验证 Key
ClaudeSwitchCli edit --provider 1 --name Work2 --json
ClaudeSwitchCli remove --provider 1 --json

ClaudeSwitchCli apply --provider 2 --model claude-opus-5-5 --json
ClaudeSwitchCli undo --json

ClaudeSwitchCli export --out providers.json --json  # 明文，含 Key
ClaudeSwitchCli import --in providers.json --json
```

Key 可以用 `--key-file <FILE>`（填 `-` 表示 stdin）、`--key-stdin` 或管道 stdin 传入；`--key <KEY>` 也能用，但会留在 shell 历史和 `ps` 里。

退出码：0 成功；2 用法或输入错误；3 忙、可重试；4 被阻止（例如导出目标已存在）；5 执行失败。完整错误码和 JSON 字段见 [docs/cli.md](docs/cli.md)。

## 会改动哪些文件和注册表

| 位置 | 内容 |
|---|---|
| `%USERPROFILE%\.claude\settings.json`（Linux：`$HOME/.claude/settings.json`） | 只改白名单字段（Base URL、Key、模型）；写入前会校验文件内容 |
| `%USERPROFILE%\.claude.json`（或 `$CLAUDE_CONFIG_DIR/.claude.json`） | 只把应用所用 Key 的后 20 位加进 `customApiKeyResponses.approved`，避免 Claude Code 再次询问信任 |
| `%LOCALAPPDATA%\ClaudeSwitch\` | 本工具自己的数据：供应商库 `state.dat`、日志、锁文件、`prefs.json` 中的非敏感界面偏好（语言、隐藏密钥显示偏好、一次性默认自启标记；不保存自启开关的实时状态），以及 `proxy.dat` 中的代理偏好（首次启动 GUI 时按本地默认值创建） |
| Linux：`$XDG_DATA_HOME/claude-switch/`（默认 `~/.local/share/claude-switch/`） | 同上 |
| 注册表 `HKCU\Software\Microsoft\Windows\CurrentVersion\Run` | 仅当开启「开机自启」时写入值 `ClaudeSwitch`（`REG_SZ`，带双引号的当前 exe 路径） |
| 注册表 `HKCU\Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run` | 系统界面记录的启用/停用状态；开启或关闭时删除本程序的同名值，正常开启时不存在，关闭后无残留 |

供应商库：Windows 上 `state.dat` 用当前用户的 DPAPI 加密。代理偏好采用同一安全边界：Windows 上整份 `proxy.dat`（包括可选用户名、密码）用 CurrentUser DPAPI 加密，使用与供应商库不同的附加熵，并以原子替换写入。Linux 没有 DPAPI，`state.dat`、`proxy.dat` 与导出文件都是明文（权限 0600）。`proxy.dat` 不会进入导出文件。GUI 首次启动会按默认值创建它；`ClaudeSwitchCli models` 与 `check` 只读地沿用已保存的 `proxy.dat`。若该文件不存在（例如从未运行过 GUI 的独立 CLI 环境），CLI 保持原有行为：Windows 走 WinHTTP 系统代理，其他平台走环境代理。`proxy.dat` 损坏或不可读时，这两个 CLI 在线命令返回 `STATE_ERROR`，不会静默改为直连。

## 安全边界

- 写入前会查运行中的 Claude Code 会话，全部空闲才写；状态不明按忙处理
- GUI 和 CLI 共用一把锁，不会并发写同一个库
- 撤销只恢复上一次应用改过的字段
- 供应商 Key 与模型列表请求只发往你配置的供应商。其余网络请求只有你主动点击的「检查更新」（对本仓库 GitHub 公开 Release API 的匿名 HTTPS GET）和「测试代理」（经所填代理向 `api.github.com/zen` 发起的匿名 HTTPS GET）。「使用代理」开启时，这些请求全部只走该显式代理；关闭时绕过系统与环境代理直连
- 代理凭据是可选的，且只交给所配置的代理：SOCKS5 在握手阶段校验用户名/密码，HTTP 代理在代理请求或 CONNECT 中校验 Basic 凭据。凭据绝不发给模型供应商或 GitHub，不进入 `raw_http`、日志、测试结果、导出文件或 `prefs.json`；`Debug` 输出对密码打码。保存的代理偏好与供应商库采用同一级保护
- 连接检测的原始上游响应正文只留在 GUI 内存里供结果弹窗展示，不写日志、供应商库、CLI stdout/stderr 或错误消息。弹窗最多显示前 64 KiB，底层网络读取上限仍是 1 MiB
- 「隐藏密钥」只影响显示和已保存 Key 输入框的回显；即使处于隐藏状态，明确点击「复制」得到的仍是完整值
- OpenCode Go 会话头仅发给官方 HTTPS Go Messages 端点（`/inference/go/v1/messages` 与 `/inference/go/anthropic/v1/messages`）；它只是每次探测随机生成的路由标识，不是认证秘密，也不跨探测复用或持久化；认证仍只使用你为该供应商配置的 Key

## 构建与测试

```bash
cargo test --locked
```

Windows 目标需要 MSVC 工具链。测试不访问网络，不读写真实的 Claude 配置，也不读写真实的启动项（自启动测试使用隔离的 `HKCU\Software\ClaudeSwitchAutostartTest-*` 临时键并在结束时删除）。

## 已知限制

- 不支持多套 Claude Profile，也不支持自定义 `CLAUDE_CONFIG_DIR` 下的 `settings.json`
- 应用后不会重启正在运行的 Claude Code 会话
- 模型列表只认 `GET {Base URL}/v1/models`（Anthropic 风格 `data[].id`），或者你单独配置的 OpenAI 兼容模型列表地址
- 模型目录的分组只是保守的展示规则：`namespace/model` 用显式命名空间，常见模型家族按名称前缀归类，其余全部放到「其他模型」。真正保存的仍是原始 ID；想不经分组查看或修改，请随时用「改为文本编辑」
- 原始响应查看器最多显示前 64 KiB；上游正文超过 1 MiB 时会截断并标出。非 200 响应仍保留真实 HTTP 状态与原始错误正文，不会被改写成看似友好的诊断摘要
- 更新检查只报告 GitHub 最新已发布的 Release，不会自行下载、安装或运行更新
- 代理支持 SOCKS5 与 HTTP 代理（HTTPS 走 `CONNECT`），可选用户名/密码认证。代理地址接受主机名、IPv4 地址和 `localhost`；不支持 IPv6 字面量，也不支持到代理本身先建立 TLS（即代理协议不是 `https://`）。仅支持用户名/密码认证，不支持 SOCKS5 GSSAPI 或 HTTP Negotiate/NTLM
- 代理只作用于 ClaudeSwitch 自己的请求，不替代其他程序的系统代理，也不会改变 Claude Code 会话自己的环境变量与代理配置
- OpenCode Go 兼容仅针对官方 `https://opencode.ai/inference/go` 与 `https://opencode.ai/inference/go/anthropic` 下的 Messages 端点；不会自动识别同样要求 `x-opencode-session` 的代理、镜像或自定义路径，模型列表请求也不冒充聊天会话
- 会话检测只识别 `claude` 进程和命令行里带 `@anthropic-ai/claude-code` 的 node/bun 进程，其他启动方式检测不到，请手动退出这些会话
- Linux 上没有图形界面，也没有开机自启
- 开机自启仅对当前 Windows 用户的登录生效，不是系统服务；Windows 可能按自己的策略延迟 `Run` 项的启动时间
- 启动项路径在新版或新位置的程序运行一次时才校准；移动后从未运行新副本的话，注册表仍指向旧路径
- `Run` 项命令最长 260 个 UTF-16 字符（含引号），路径过长的位置无法开启自启，界面会提示失败原因

## License

[MIT](LICENSE)

[English README](README.md)
