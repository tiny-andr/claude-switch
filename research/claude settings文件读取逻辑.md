# Claude Code settings 文件读取逻辑

## 结论

Claude Code 不是每轮都重读配置文件，而是启动时加载，之后监听 settings 文件变化并热重载。但「热重载」不等于模型、BaseURL、Token 都实时生效：实测 BaseURL 和 Token 会热生效，模型名不会。

## 实测环境

- 版本：本机 Claude Code 2.1.352
- 方式：与当前相同的 `env.ANTHROPIC_AUTH_TOKEN` + 自定义 `ANTHROPIC_BASE_URL`
- 隔离的临时配置，对本地 mock 接口实测，没有改动现有 `settings.json`

## 实测结果

中途修改 `~/.claude/settings.json` 后，正在运行的会话表现如下：

| 中途修改 | 正在运行的会话 | 实测结果 |
| --- | --- | --- |
| `env.ANTHROPIC_MODEL` | 不换模型 | 改成 `model-b` 后，后续请求仍带旧的 `model-a`；启动后再新增该变量也无效 |
| 顶层 `"model"` | 不换模型 | 启动时读取一次；官方文档明确说改用 `/model` 切当前会话 |
| `env.ANTHROPIC_BASE_URL` | 会热生效 | 从 `/a` 改成 `/b` 后，下一轮的新请求实际发到了 `/b` |
| `env.ANTHROPIC_AUTH_TOKEN` | 会热生效 | 改成新值后，下一轮请求的 `Authorization` 用了新 Token |
| BaseURL + Token + 模型一起改 | 新地址 + 新 Token + 旧模型 | 下一轮请求发到新地址并用了新 Token，但 body 里的 `model` 仍是启动时的旧模型名 |

## 中途切换供应商的后果

如果中途把配置从当前供应商改成另一个供应商的 BaseURL 和新模型名，正在跑的会话会变成：拿新 Token 去新 BaseURL，请求里却仍写着旧的 `deepseek-v4.1-flash`，新端点很可能直接报模型不存在；整段对话历史也会发到新端点。已发出、正在流式接收的那次请求不会改道，变化从后续新请求开始。

## 额外注意点

1. **只改 BaseURL 不改 Token，会用旧 Token 访问新地址。** 实测只把 `/a` 改成 `/b` 时，请求带着旧的 `Bearer tok-aaaa-1111` 发到了 `/b`。切供应商前先退出旧会话最稳妥，别让旧凭据发到新端点。
2. **从 env 删掉变量不等于运行时清除。** 官方文档说明：删掉的变量在运行中的会话里不会 unset，下次启动才恢复。`ANTHROPIC_DEFAULT_*_MODEL`、`CLAUDE_CODE_SUBAGENT_MODEL` 这类模型选择配置也别依赖中途热切；主模型已实测固定，其他映射最稳妥按重启后生效处理。`effortLevel`、`modelSettings` 官方也列为启动时读取，应改用 `/effort`。

## 操作建议

- **只换当前会话的模型**：在会话里用 `/model`，不要改配置文件等它生效。改用 `/effort` 调 effort 档位。
- **换供应商、BaseURL、Token 或默认模型**：退出正在跑的 `claude` 后改配置，重新启动新会话再继续；想留旧会话，就用 `/resume`，用之前先确认旧会话也已退出，避免它带着旧模型名或旧 Token 打到新端点。
- **只轮换同一家的 Token**：实测可以下一轮热生效，但正在流式返回的那次仍用旧连接。

## 依据

- 官方 Settings 文档 · [When edits take effect](https://code.claude.com/docs/en/settings#when-edits-take-effect)
- 官方 [Environment variables 文档](https://code.claude.com/docs/en/env-vars)
- 本机 Claude Code 2.1.352 的隔离实测

官方也提到，不同登录方式可能对 BaseURL 变更另有防改道保护；以上实测对应现在使用的 `ANTHROPIC_AUTH_TOKEN` 自定义网关模式。
