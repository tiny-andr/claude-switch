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

界面提供 English 和 简体中文，语言选择器在标题条上。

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

## 会改动哪些文件

| 文件 | 内容 |
|---|---|
| `%USERPROFILE%\.claude\settings.json`（Linux：`$HOME/.claude/settings.json`） | 只改白名单字段（Base URL、Key、模型）；写入前会校验文件内容 |
| `%USERPROFILE%\.claude.json`（或 `$CLAUDE_CONFIG_DIR/.claude.json`） | 只把应用所用 Key 的后 20 位加进 `customApiKeyResponses.approved`，避免 Claude Code 再次询问信任 |
| `%LOCALAPPDATA%\ClaudeSwitch\` | 本工具自己的数据：供应商库 `state.dat`、日志、锁文件、界面偏好（`prefs.json`） |
| Linux：`$XDG_DATA_HOME/claude-switch/`（默认 `~/.local/share/claude-switch/`） | 同上 |

供应商库：Windows 上 `state.dat` 用当前用户的 DPAPI 加密。Linux 没有 DPAPI，`state.dat` 和导出文件都是明文 JSON（权限 0600）。

## 安全边界

- 写入前会查运行中的 Claude Code 会话，全部空闲才写；状态不明按忙处理
- GUI 和 CLI 共用一把锁，不会并发写同一个库
- 撤销只恢复上一次应用改过的字段

## 构建与测试

```bash
cargo test --locked
```

Windows 目标需要 MSVC 工具链。测试不访问网络，不读写真实的 Claude 配置。

## 已知限制

- 不支持多套 Claude Profile，也不支持自定义 `CLAUDE_CONFIG_DIR` 下的 `settings.json`
- 应用后不会重启正在运行的 Claude Code 会话
- 模型列表只认 `GET {Base URL}/v1/models`（Anthropic 风格 `data[].id`），或者你单独配置的 OpenAI 兼容模型列表地址
- 会话检测只识别 `claude` 进程和命令行里带 `@anthropic-ai/claude-code` 的 node/bun 进程，其他启动方式检测不到，请手动退出这些会话
- Linux 上没有图形界面

## License

[MIT](LICENSE)

[English README](README.md)
