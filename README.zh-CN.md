![ClaudeSwitch](docs/screenshot.png)

# ClaudeSwitch

管理 Claude Code 的模型供应商配置：保存多套 Anthropic 兼容端点（Base URL、API Key、模型列表），需要时一键切换到其中一套。

提供两个入口：Windows 原生图形界面，以及 Windows 和 Linux 上都能运行的控制台 CLI（适合脚本和 agent）。

## 功能

- 管理供应商：名称、Base URL、认证方式（`bearer` / `api_key`）、Key、模型、默认模型，以及可选的独立模型列表地址
- 在线拉取供应商的模型列表，并以可搜索、可折叠、可勾选的分组目录浏览，支持「取消全选」，同时保留无损的多行文本编辑兜底
- 一次只检测一个模型（最小请求），在弹窗中查看上游 HTTP 状态和原始响应正文；对 OpenCode Go 官方端点的检测会携带它要求的会话路由头
- 设置对话框：界面语言、登录时自动启动、界面上隐藏密钥，以及手动检查 GitHub 更新
- **工具**（Windows）：没装 Claude Code 时安装 Anthropic 官方原生版（仅当前用户）；已安装时显示当前版本、真实可执行文件路径、PATH 可用性，并提示官方 `latest` 默认通道是否有更新。GUI 与 CLI 共用同一后端。第二个工具 **Claude 配置注入器**按一组固定的可恢复预设修改 `settings.json`；独立的只读窗口可全览原始文件，只提供「复制全部」与关闭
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

切换供应商功能以本机已安装 Claude Code（`claude`）为前提；Windows 上如果尚未安装，可以用「工具」安装。

## 安装

Windows 便携包：下载 Release 里的 `ClaudeSwitch-v*-win-x64.zip`，解压后直接运行 `ClaudeSwitch.exe`。没有安装器，没有后台服务，也不需要另装 Visual C++ 运行库：Windows 的两个 exe 都静态链接 C 运行库（`.cargo/config.toml`）。

从源码构建（Rust 1.85+，edition 2024）：

```bash
cargo build --release --locked
```

Windows 生成 `target/release/ClaudeSwitch.exe` 和 `ClaudeSwitchCli.exe`；Linux 只生成 `ClaudeSwitchCli`。

## 图形界面怎么用

1. 顶部 Hero 显示磁盘上 Claude Code 当前生效的配置：主模型、Base URL、认证 Key 的值。认证 Key 只显示值本身，不再带 `ANTHROPIC_AUTH_TOKEN =` 或 `ANTHROPIC_API_KEY =` 前缀。设置里「隐藏密钥」开启时只显示打码值；关闭后显示完整值。Base URL 与认证 Key 各有一个固定在右侧的「复制」按钮：长地址或长 Key 只在可伸缩的值列里以省略号截断，绝不会把复制按钮挤走；点击复制得到的始终是底下完整的原值。复制成功只在按钮上原地显示绿色对勾与「已复制」1.5 秒，不另弹成功 toast。
2. 「供应商与模型」标题右边紧挨着一个「设置」按钮，和「新增供应商」同为 Soft 胶囊样式。设置弹窗里依次有语言下拉框、「登录时自动启动」、「隐藏密钥」和「检查更新」，更新结果显示在按钮右边。点「完成」、右上角 × 或按 Esc 关闭。
3. 「设置」右边紧挨着一个同款 Soft 胶囊「工具」，目前内置第一个工具「Claude Code 安装器」。打开后先只做本地检测；只有发现健康安装时才查询更新。面板报告 PATH 首个命中的安装（npm 启动器会解析成它实际捆绑的 `claude.exe`，不把 `.cmd`/`.ps1` 外壳当二进制），并保留其他多份安装的列表；原生版即使装在 `%USERPROFILE%\.local\bin` 但暂不在 PATH 中，也照样能被识别。未安装时点「安装 Claude Code」：走 Anthropic 官方原生安装程序，只为当前 Windows 用户安装，只用默认 `latest` 通道，不需要 Node.js、npm、Git 或管理员权限。下载和校验期间可能较久没有输出，请保持窗口打开；安装一旦开始不能取消，也不能关闭面板。完成后会重新检测并实际运行已安装的 `claude.exe --version`，显示复核到的版本、真实路径；仅当目录不在当前用户 PATH 时追加 `%USERPROFILE%\.local\bin`。结束于可运行的原生二进制；需要登录时请用户自己在新终端运行 `claude`，本工具不登录，也不接触或保存 Claude 凭据。
4. 如果已有健康安装（官方原生、npm 或其他来源），**「工具」不会运行安装器、更新、覆盖、迁移或卸载它**，只显示已安装版本、来源、真实二进制路径与「复制路径」，以及官方 `latest` 默认通道是否有更新。「发现新版本」只是提示，不会执行更新；点「重新检查」可再次查询。离线、超时、HTTP 错误或响应不可识别都会明确显示「无法确认是否有更新」，不会说成已是最新。原生安装健康但不在用户 PATH 时显示警告和「添加到 PATH」按钮，该动作只补当前用户 PATH，不重装文件。官方原生安装存在但无法运行时提供「修复安装」（经用户明确点击才重跑 Anthropic 官方安装器）；npm/其他来源已损坏时只报告问题并原样保留、不改动。没有安装或修复进行中时，可以用「完成」、右上角 × 或 Esc 关闭。
5. 在「工具」左侧的工具栏点选 **Claude 配置注入器**。只提供四项固定预设，没有自由输入框：`env.CLAUDE_CODE_AUTO_COMPACT_WINDOW`（`200K`、`400K`、`600K`、`800K`、`1M`，实际写入纯数字字符串 `"200000"`、`"400000"`、`"600000"`、`"800000"`、`"1000000"`）；`env.CLAUDE_CODE_DISABLE_ARTIFACT`（禁用 Artifacts → 只写 `"1"`）；`permissions.defaultMode`（`"default"`、`"acceptEdits"`、`"plan"`、`"auto"`、`"dontAsk"`，或经单独明确确认的 `"bypassPermissions"`，界面标为 `"bypassPermissions" · 全部权限（高风险）`）；`env.CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC`（禁用非必要流量 → 只写 `"1"`）。每行都显示准确的 JSON 位置和磁盘上的实时状态，下拉选项的友好名称旁同时标出实际写入的原始字符串。新字段或未托管字段默认都是「不注入」：本工具不会替你预选 `bypassPermissions`，甚至不会擅自替你显式写入某个权限模式；需要写 `"default"`（标准确认）或其他档位时由你明确选择。两个禁用开关故意没有 `true/false` 或 `"0"` 档，因为这些变量只要非空（包括 `"0"`、`"false"`）就仍然生效，只有移除变量才恢复默认行为。自动压缩窗口的值只是按 token 计的压缩阈值，不会扩大模型上下文。这里只改用户级设置；项目/本地/托管设置、命令行参数或网关限额可能优先，应用后请新开 Claude Code 会话。
6. **应用更改**与**全部恢复**放在注入器卡片内部、四项字段正下方，只作用于本工具托管的注入项，不管安装器或其他工具。只要你明确暂存了可执行的选择，**应用更改**就可用，哪怕只选了一项，哪怕该字段尚未托管而文件里已经是同一个值。显式选择已有同值是「接管」：本工具记录归属，但因为无需改值，不会改写 `settings.json`，原文件字节保持不变。**原始值 / 注入前的值**指本工具第一次接管该字段时，`settings.json` 里的当前值，包括你手动改过的值；如果当时没有这个键，就记住「未设置」。它不是 Claude 出厂默认或内置默认。以后更换预设保留这份首次快照。文件里已有不同值时绝不静默替换：接管替换需要确认；显式接管或写入 `bypassPermissions`（哪怕文件原本就是该值）还要经过单独的高风险确认，明确提示它会跳过大部分权限确认和安全检查。把某一项选成「恢复注入前的值」再应用即可只还原该项；「全部恢复」还原所有托管字段（原值不存在就删除；若容器是工具新建的且已空，也一并移除）。接管后从未改值的字段，恢复只解除托管，不再改写文件。需要改文件的更新或恢复会先把磁盘现值与上次注入值比对，若被外部修改则整笔拒绝，不覆盖也不部分恢复；实际写字节经过两次会话 guard、写前 pending 日志和原子替换，仅记录归属或解除归属则不写文件，只在空闲会话检查与加密库校验后更新元数据。若会话保护因 Claude Code 正忙或状态无法确认而拦下操作，注入器提示与主界面状态行会按当前界面语言说明原因，不会把原始诊断串混进英文界面。只按字节修改所选字段，其余设置原样保留。状态行对可识别的预设也同时显示友好名称和原始串，例如 `"bypassPermissions" · 全部权限（高风险）`；较长的状态说明在行内放不下时，鼠标悬停可查看完整悬浮提示。**查看 settings.json** 会在工具页上方打开独立的只读预览。完整 UTF-8 原文显示在自绘外框内的原生只读多行编辑控件中，鼠标拖选、Ctrl+A 全选、Ctrl+C 复制所选、光标移动、键盘翻页和滚轮滚动都由 Windows 原生文本控件处理，不再用自绘段落逐帧重排整份文件。蓝色高亮是真实文本选区；Ctrl+C 只复制你选中的部分，不再误复制整份文件。界面绘制的按钮仍只有「复制全部」和右上角 ×，Esc 也可关闭。预览明确不做打码，可能显示 API Key、Token 等敏感信息，但不能编辑、保存或调用外部编辑器；文本选择是只读操作，不写入文件。**复制全部**始终把内存中未经改动的完整原文逐字节写入剪贴板，保留原始换行。仅用于显示时，孤立的 CR/LF 会规范成 Windows EDIT 所需的 CRLF，使每一行都正确显示；若原文含 NUL 则显示为 `␀`，避免原生字符串被提前截断；鼠标选中复制得到的是屏幕上显示的文字。关闭时先清空并隐藏原生控件，再释放内存中的原文副本并回到注入器；内容不会写入日志或本地库。

7. 在「供应商与模型」中新增或编辑供应商：填 Base URL、认证方式、Key，拉取模型列表或手填模型 ID，再保存。保存只写本工具自己的库，不动 Claude 配置。拉取成功后，通栏的模型区变成带搜索框的结构化目录：分组标题可折叠/展开，每个模型前有复选框，列表可真实纵向滚动（鼠标滚轮或 Page Up/Page Down/Home/End）。增删勾选会同步到真正保存的模型列表。「取消全选」位于「拉取模型列表」和「改为文本编辑」之间：一次清空所有已勾选模型（包括被当前搜索隐藏的以及手动添加后勾选的条目），但保留全部已拉取行，之后仍可逐项重新勾选；一项未选时按钮留在原位并禁用。点「改为文本编辑」可切回无损的多行文本框；在文本里手改后点「返回列表」，已知 ID 按原顺序还原为勾选行，拉取列表里没有的自定义 ID 也会保留并显示为已勾选（无法归类的归入「其他模型」）。重新拉取会用新结果替换目录。拉取成功只报告拉取结果，不再追加“点击保存后才写入供应商库”的提醒；页脚常驻说明已交代保存只写本工具供应商库、不改 Claude 配置。
8. 在模型列表里保持单选：用鼠标右键点某一行会先选中它，并弹出只有一个动作的菜单「测试所选模型」。底部操作台不再有「测试所选 Key」按钮，也不提供多选批量测试。
9. 点菜单后立即弹出检测弹窗：先显示进行中，完成后显示 HTTP 状态、耗时以及「响应正文（原始）」——按上游返回原样展示，只按面板宽度折行，长内容可滚动，不改写、不美化成友好诊断。若根本没连上服务器（无 HTTP 响应），原样区改为显示传输诊断。返回合法 HTTP 200 且 `stop_reason` 为 `max_tokens` 的 message 仍然算 Key/模型可用；检测超时仍为 15 秒。进行中可按 Esc 或「取消」中止，完成后点「关闭」或按 Esc 返回。

   OpenCode Go 的官方 Messages 端点要求通过 `x-opencode-session` 标明稳定的会话标识。你在 Claude Code 里聊天时，它会自动带上自己的原生会话标识，所以在 Claude 里可用；而本工具直接发出的裸探测没有这个头，就会被网关以 HTTP 400 `MissingSessionID` 拒绝，并不是 Key 或模型不可用。现在对 OpenCode Go 的两种官方 Base URL `https://opencode.ai/inference/go` 与 `https://opencode.ai/inference/go/anthropic`（内置模板和已有供应商保存的正是后者），每次独立探测都会附带一个新的、不透明的 UUID 会话标识。它只是路由元数据，不是凭据：由系统随机源生成，不保存、不写日志；其他供应商以及同域名的 OpenCode Zen / Anthropic 端点不会收到这个头。
10. 点「应用所选模型到 Claude」写入，然后新开一个 Claude Code 会话才会生效，已在运行的不会热更新。「撤销上次切换」只恢复上一次应用改过的字段。

界面只保留 Windows 原生标题栏与窗口边框，应用内不再有第二条顶部工具条；主界面和编辑页都从原生标题栏下方直接开始，四周留白一致。拖动、缩放、贴靠以及在不同显示缩放的显示器之间移动都交给系统，语言和自启只在设置里。

整体保持紧凑密度：收紧留白、控件外框和重复说明，校验、遮罩、危险操作、忙碌与恢复提示照常可见。新增/编辑供应商时表单铺满卡片宽度，「拉取模型列表」「取消全选」「改为文本编辑」和拉取状态排成一行放在模型目录下方，保存栏始终贴底；窗口比表单自然高度更高时，多出的高度全部给结构化模型目录，不再有旧的右侧拉取面板。工具面板是 960×620 逻辑像素的固定高度工作区（在支持的最小窗口下），检测、安装和注入状态之间不会让整窗上下跳。现在真实登记了两个工具：左侧 240 像素的紧凑状态卡片列在「Claude Code 安装器」与「Claude 配置注入器」之间切换，所选工具占满右侧工作区。安装器里版本与来源仍在同一行，二进制路径优先在目录分隔符后换行，不把包名从中间劈开；注入器里四行带标签的预设同时显示准确 JSON 路径和磁盘状态，浮出的候选列表只覆盖工作区卡片内部，不遮挡底部操作按钮。只有不带注入器的旧版合成 `ToolsVm` 测试夹具还会走单工具全宽布局。设置与工具弹窗各自保留压暗的页面与弹窗静态底图：鼠标掠过控件或在语言列表项之间移动时，只从底图恢复并重绘旧、新高亮所在的局部矩形，不再整窗重画。工具面板在检测、安装或复查等待旋转动画时，压暗的主页面缓存不重建，只重绘上层弹窗；关闭工具面板会释放它额外持有的两份整帧缓存。圆角矩形、圆与圆形裁剪使用 CPU 解析覆盖率光栅化：卡片、弹窗、面板等空间充足的圆角矩形采用 Apple 风格的连续曲率轮廓（每个角由三段三次贝塞尔组成，肩部曲率从零渐入、再对称切出），胶囊、药丸和几何更紧的小控件自动保持同半径圆弧；在 100%、125%、150%、200% 缩放下边缘都平滑。

动效克制且只改局部像素：设置里的开关在 180 ms 内由 Canvas 直接插值，旋钮与轨道颜色一起过渡，每次只重画开关所在的小矩形，不重建整窗；操作反馈 Toast 在 240 ms 内上移 8 px 并淡入，只在缓存的底图上合成它自己的矩形。开关停稳后，设置弹窗背后压暗的页面才统一刷新，因此切换「隐藏密钥」后重新打码的密钥会随即更新。指针高亮、选择、菜单开合、页面切换和滚轮均为即时状态更新，没有整窗交叉淡化、滚动缓停或悬停动画。遵循 Windows「设置 → 辅助功能 → 视觉效果 → 动画效果（显示动画）」：关闭后，开关与 Toast 直接呈现最终状态，真实进度、忙碌旋转、成功与错误反馈仍保留。

「登录时自动启动」对新配置默认开启：首次运行且能读到系统启动项状态时设置一次；若 Windows 已记录为启用，或用户/系统已明确停用，则保留该状态，不覆盖用户通过任务管理器等系统界面作出的决定。开启后每次登录 Windows 会自动启动本工具；关闭时会同时删除当前用户注册表里的启动项和同名系统记录，不留残留。程序被移动或更新后，运行一次新位置的 `ClaudeSwitch.exe` 即可把启动项路径自动改为当前路径。「隐藏密钥」同样默认开启，它只影响屏幕显示和已保存 Key 输入框的回显，不改变「复制」或供应商库里保存的完整值。

「检查更新」只在你主动点击设置里的按钮时发起请求：用 HTTPS 读取本仓库在 GitHub 上的公开最新 Release 信息（不发送 API Key 或任何供应商凭据），与当前版本比较，并在按钮右侧原地显示「发现新版本 / 已是最新 / 网络错误 / 超时 / 被限流 / 响应无效」等结果。它只报告结果，不会自动下载、安装或运行更新，也不会在后台定时检查。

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

# Windows：与 GUI「工具」共用后端；status 只提示更新，install 对已有健康安装是 no-op
ClaudeSwitchCli tools status claude-code --json
ClaudeSwitchCli tools install claude-code --json
```

Key 可以用 `--key-file <FILE>`（填 `-` 表示 stdin）、`--key-stdin` 或管道 stdin 传入；`--key <KEY>` 也能用，但会留在 shell 历史和 `ps` 里。

退出码：0 成功；2 用法或输入错误；3 忙、可重试；4 被阻止（例如导出目标已存在）；5 执行失败。完整错误码和 JSON 字段见 [docs/cli.md](docs/cli.md)。

## 会改动哪些文件和注册表

| 位置 | 内容 |
|---|---|
| `%USERPROFILE%\.claude\settings.json`（Linux：`$HOME/.claude/settings.json`） | 只改白名单字段（Base URL、Key、模型）；写入前会校验文件内容 |
| `%USERPROFILE%\.claude.json`（或 `$CLAUDE_CONFIG_DIR/.claude.json`） | 只把应用所用 Key 的后 20 位加进 `customApiKeyResponses.approved`，避免 Claude Code 再次询问信任 |
| `%LOCALAPPDATA%\ClaudeSwitch\` | 本工具自己的数据：加密的供应商库 `state.dat`（同时保存注入器的归属与原值记录）、日志、锁文件，以及 `prefs.json` 中的非敏感界面偏好（语言、隐藏密钥显示偏好、一次性默认自启标记；这里不保存自启开关的实时状态） |
| Linux：`$XDG_DATA_HOME/claude-switch/`（默认 `~/.local/share/claude-switch/`） | 同上 |
| 注册表 `HKCU\Software\Microsoft\Windows\CurrentVersion\Run` | 仅当开启「开机自启」时写入值 `ClaudeSwitch`（`REG_SZ`，带双引号的当前 exe 路径） |
| 注册表 `HKCU\Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run` | 系统界面记录的启用/停用状态；开启或关闭时删除本程序的同名值，正常开启时不存在，关闭后无残留 |
| `%USERPROFILE%\.local\bin\claude.exe`、`%USERPROFILE%\.local\share\claude\` | 仅当你主动点「安装 Claude Code」或运行 `tools install` 且没有健康安装时，由 Anthropic 官方安装程序下载、校验并管理这些 Claude Code 文件。ClaudeSwitch 自己只在检测时用 `--version` 运行真实二进制，不写凭据，也不登录或执行更新 |
| 注册表 `HKCU\Environment\Path` | 仅当已安装的官方原生版可运行、但当前用户 PATH 缺少其目录时，在末尾补 `%USERPROFILE%\.local\bin`；保留原值类型（`REG_EXPAND_SZ` 中已有变量不被展开覆盖），不碰系统 PATH，不重复追加 |

供应商库：Windows 上 `state.dat` 用当前用户的 DPAPI 加密，注入器的归属与原值记录共用这份加密库，绝不写进 `settings.json`。Linux 没有 DPAPI，`state.dat` 和导出文件都是明文 JSON（权限 0600；GUI 注入器仅 Windows 提供）。

## 安全边界

- 写入前会查运行中的 Claude Code 会话，全部空闲才写；状态不明按忙处理
- GUI 和 CLI 共用一把锁，不会并发写同一个库
- 撤销只恢复上一次应用改过的字段
- 供应商 Key 与模型列表请求只发往你配置的供应商。其他主动触发的请求各自独立：设置里点「检查更新」时对本仓库 GitHub 公开 Release API 发匿名 HTTPS GET；「工具」发现健康 Claude Code 版本时对 Anthropic 固定地址 `https://downloads.claude.ai/claude-code-releases/latest` 发匿名 HTTPS GET 读取版本元数据（不带供应商 Key、Claude 登录态或 Cookie）；没有健康安装时点「安装 Claude Code」/运行 `tools install` 才会运行官方 `https://claude.ai/install.ps1` 下载并校验原生版。它们都不发供应商凭据，也没有后台定时轮询；只做检测且没有健康安装时不会请求更新
- 「工具」不索取、不保存 Claude 凭据，不启动交互式 Claude 会话，也不对已有健康安装执行更新；更新提示仅用于通知。原生版安装后可能按 Claude Code 自身的机制独立自动更新，与本工具无关
- 配置注入器只写上面列出的四项用户级设置，不接受任意输入；现有非字符串值一律拒绝改写，接管已有值和写入 `bypassPermissions` 都需要明确确认，已托管字段被外部修改时拒绝更新或恢复。注入归属记录（含记住的原值）只保存在加密的本地库中，不写进 Claude 配置或日志，也不碰 `permissions.allow`/`deny` 等其他键
- 只读配置窗口只由用户主动点击打开。原始文本可能包含凭据，只留在 GUI 内存中直到关窗，不写日志、本地库、CLI 输出或错误消息。「复制全部」是唯一的剪贴板动作，会有意复制未打码原文；截图或分享剪贴板都可能泄露其中的密钥
- 连接检测的原始上游响应正文只留在 GUI 内存里供结果弹窗展示，不写日志、供应商库、CLI stdout/stderr 或错误消息。弹窗最多显示前 64 KiB，底层网络读取上限仍是 1 MiB
- 「隐藏密钥」只影响显示和已保存 Key 输入框的回显；即使处于隐藏状态，明确点击「复制」得到的仍是完整值
- OpenCode Go 会话头仅发给官方 HTTPS Go Messages 端点（`/inference/go/v1/messages` 与 `/inference/go/anthropic/v1/messages`）；它只是每次探测随机生成的路由标识，不是认证秘密，也不跨探测复用或持久化；认证仍只使用你为该供应商配置的 Key

## 构建与测试

```bash
cargo test --locked
```

Windows 目标需要 MSVC 工具链；`.cargo/config.toml` 静态链接 C 运行库，release 可执行文件在没有安装 Visual C++ 运行库的全新 Windows 上也能直接运行。自动化测试不访问外网、不读写真实的 Claude 配置/真实 Claude 安装目录/真实启动项：「工具」测试注入假安装与探测闭包，并用进程内回环 HTTP 服务器验证版本元数据（自启动测试使用隔离的 `HKCU\Software\ClaudeSwitchAutostartTest-*` 临时键并在结束时删除）。真实官方原生安装在全新的 Windows 11 虚拟机上另行验收。

## 已知限制

- 不支持多套 Claude Profile，也不支持自定义 `CLAUDE_CONFIG_DIR` 下的 `settings.json`
- 应用后不会重启正在运行的 Claude Code 会话
- 模型列表只认 `GET {Base URL}/v1/models`（Anthropic 风格 `data[].id`），或者你单独配置的 OpenAI 兼容模型列表地址
- 模型目录的分组只是保守的展示规则：`namespace/model` 用显式命名空间，常见模型家族按名称前缀归类，其余全部放到「其他模型」。真正保存的仍是原始 ID；想不经分组查看或修改，请随时用「改为文本编辑」
- 原始响应查看器最多显示前 64 KiB；上游正文超过 1 MiB 时会截断并标出。非 200 响应仍保留真实 HTTP 状态与原始错误正文，不会被改写成看似友好的诊断摘要
- 更新检查只报告 GitHub 最新已发布的 Release，不会自行下载、安装或运行更新
- 「工具」的安装/检测仅支持 Windows（Windows 10 1809+ / Windows 11；实际可安装架构跟随 Anthropic 安装器，本产物为 x64）。其他平台报告不支持，Linux CLI 的 `tools install` 返回 `UNSUPPORTED_PLATFORM`
- 「工具」只安装 Anthropic 的当前用户原生版，只用默认 `latest` 通道；没有通道选择、镜像、版本锁定、卸载或更新命令，不登录，也不会迁移或替换已有健康的 npm/其他来源安装。新补的 PATH 对已经打开的旧终端/进程可能要到重开后才生效。更新徽标只把已安装版本与官方 `latest` 元数据比较：比 latest 更新的本地版本显示已是最新，离线/失败显示无法确认，不猜测
- OpenCode Go 兼容仅针对官方 `https://opencode.ai/inference/go` 与 `https://opencode.ai/inference/go/anthropic` 下的 Messages 端点；不会自动识别同样要求 `x-opencode-session` 的代理、镜像或自定义路径，模型列表请求也不冒充聊天会话
- 会话检测只识别 `claude` 进程和命令行里带 `@anthropic-ai/claude-code` 的 node/bun 进程，其他启动方式检测不到，请手动退出这些会话
- Linux 上没有图形界面，也没有开机自启
- 开机自启仅对当前 Windows 用户的登录生效，不是系统服务；Windows 可能按自己的策略延迟 `Run` 项的启动时间
- 启动项路径在新版或新位置的程序运行一次时才校准；移动后从未运行新副本的话，注册表仍指向旧路径
- `Run` 项命令最长 260 个 UTF-16 字符（含引号），路径过长的位置无法开启自启，界面会提示失败原因

## License

[MIT](LICENSE)

[English README](README.md)
