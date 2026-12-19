![ClaudeSwitch](docs/screenshot.png)

# ClaudeSwitch

管理 Claude Code 的模型供应商配置：保存多套 Anthropic 兼容端点（Base URL、API Key、模型列表），需要时一键切换到其中一套。

提供两个入口：Windows 原生图形界面，以及 Windows 和 Linux 上都能运行的控制台 CLI（适合脚本和 agent）。

## 功能

- 管理供应商：名称、Base URL、认证方式（`bearer` / `api_key`）、Key、模型、默认模型，以及可选的独立模型列表地址
- 在线拉取供应商的模型列表；用一次最小请求验证 Key 是否可用
- 应用：把 Base URL、Key、模型写进 Claude Code 的 `settings.json`，同时把 Key 登记到 Claude Code 的信任列表，下次启动不再询问
- 撤销上一次应用
- 导出 / 导入全部供应商（明文 JSON）
- 写入前检查是否有运行中的 Claude Code 会话，忙或状态不明就拒绝写入
- 开机自启（可选）：登录 Windows 后自动启动本工具，顶部语言选择器左侧的开关可随时开启或关闭，不需要管理员权限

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

1. 顶部显示磁盘上 Claude Code 当前生效的配置（Base URL、打码的 Key、主模型）
2. 「供应商与模型」里新增供应商：填 Base URL、认证方式、Key，点「拉取模型列表」或手填模型 ID，再保存。保存只写本工具自己的库，不动 Claude 配置
3. 选一个模型，先点「测试所选 Key」确认可用
4. 点「应用所选模型到 Claude」写入
5. 新开一个 Claude Code 会话才会生效，已在运行的不会热更新
6. 「撤销上次切换」恢复应用前改过的那几个字段

界面使用 Windows 标准标题栏和窗口边框，拖动、缩放、贴靠以及在不同显示缩放的显示器之间移动都交给系统处理。语言选择器位于标题栏下方、应用自己的顶部工具行右侧；主界面的语言选择与「开机自启」控件从工具行右缘向内排列。

默认界面采用紧凑密度：收紧留白与控件外框高度，去掉重复的解释句，让首屏能看到更多供应商和模型而无需滚动。校验、遮罩、危险操作、忙碌与恢复提示仍然保留。复制已有 Key 成功后，按钮会变为绿色「已复制」并保持 1.5 秒，不再额外弹出第二条成功提示。新增或编辑供应商时，保存栏始终贴着窗口底部；窗口比表单自然高度更高时，多出的空间交给模型列表和右侧拉取面板，不会在页脚下方空出一块。

语言选择器左侧是「开机自启」开关：拨钮在右、胶囊呈赤陶色表示已开启；拨钮在左、胶囊为暖色常态表示已关闭。开启后每次登录 Windows 会自动启动本工具；关闭时会同时删除当前用户注册表里的启动项和同名系统记录，不留残留。程序被移动或更新后，运行一次新位置的 `ClaudeSwitch.exe` 即可把启动项路径自动改为当前路径。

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
| `%LOCALAPPDATA%\ClaudeSwitch\` | 本工具自己的数据：供应商库 `state.dat`、日志、锁文件、界面偏好（`prefs.json`） |
| Linux：`$XDG_DATA_HOME/claude-switch/`（默认 `~/.local/share/claude-switch/`） | 同上 |
| 注册表 `HKCU\Software\Microsoft\Windows\CurrentVersion\Run` | 仅当开启「开机自启」时写入值 `ClaudeSwitch`（`REG_SZ`，带双引号的当前 exe 路径） |
| 注册表 `HKCU\Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run` | 系统界面记录的启用/停用状态；开启或关闭时删除本程序的同名值，正常开启时不存在，关闭后无残留 |

供应商库：Windows 上 `state.dat` 用当前用户的 DPAPI 加密。Linux 没有 DPAPI，`state.dat` 和导出文件都是明文 JSON（权限 0600）。

## 安全边界

- 写入前会查运行中的 Claude Code 会话，全部空闲才写；状态不明按忙处理
- GUI 和 CLI 共用一把锁，不会并发写同一个库
- 撤销只恢复上一次应用改过的字段

## 构建与测试

```bash
cargo test --locked
```

Windows 目标需要 MSVC 工具链。测试不访问网络，不读写真实的 Claude 配置，也不读写真实的启动项（自启动测试使用隔离的 `HKCU\Software\ClaudeSwitchAutostartTest-*` 临时键并在结束时删除）。

## 已知限制

- 不支持多套 Claude Profile，也不支持自定义 `CLAUDE_CONFIG_DIR` 下的 `settings.json`
- 应用后不会重启正在运行的 Claude Code 会话
- 模型列表只认 `GET {Base URL}/v1/models`（Anthropic 风格 `data[].id`），或者你单独配置的 OpenAI 兼容模型列表地址
- 会话检测只识别 `claude` 进程和命令行里带 `@anthropic-ai/claude-code` 的 node/bun 进程，其他启动方式检测不到，请手动退出这些会话
- Linux 上没有图形界面，也没有开机自启
- 开机自启仅对当前 Windows 用户的登录生效，不是系统服务；Windows 可能按自己的策略延迟 `Run` 项的启动时间
- 启动项路径在新版或新位置的程序运行一次时才校准；移动后从未运行新副本的话，注册表仍指向旧路径
- `Run` 项命令最长 260 个 UTF-16 字符（含引号），路径过长的位置无法开启自启，界面会提示失败原因

## License

[MIT](LICENSE)

[English README](README.md)
