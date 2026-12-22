# Claude Code 第三方兼容细节与输出上限调研

- 调研日期：2026-12-22
- 对象：Claude Code 走 `ANTHROPIC_BASE_URL` 接入第三方 Anthropic Messages 兼容端点（用户当前版本 2.1.354）
- 方法：只读官方在线文档 + 只读核对本仓库；未改代码、未读写真实 Claude 配置、未向任何供应商发请求
- 调研时只读拉取官方在线文档到被忽略的 `tmp/`，结束后已清理临时快照；正文引用以文末官方链接为准。Claude Code 迭代很快，版本门槛均已保留

> **官方立场先说清**：Anthropic 的 gateway 文档明确写着 “doesn't support routing Claude Code to non-Claude models through any gateway”。下面说的是 Claude Code 实际会发什么、提供哪些兼容开关，不代表 Anthropic 对第三方模型兼容性的承诺。[[gateway]](https://code.claude.com/docs/en/llm-gateway)

## 0. 结论摘要

1. **`CLAUDE_CODE_MAX_OUTPUT_TOKENS` 应成为按「供应商 + 模型」注入的元数据，而不是所有供应商同一个固定值。** 对 Claude Code 不认识的模型 ID，官方文档写明默认 `32000`、上限 `128000`；超过模型上限时 Claude Code 只会按它认为的上限截低，**并不会知道你供应商真实的输出上限**。[[env-vars]](https://code.claude.com/docs/en/env-vars)
2. 输出上限填错有两种坏法：**设高了供应商直接 400**（很多模型真实上限低于默认 32000）；**不设或设低了**回答在 `stop_reason=max_tokens` 处被截断，用户以为模型坏了。
3. **拿得到，但看来源**：
   - Anthropic 官方 `GET /v1/models` 现在直接返回 `max_tokens`（该模型 `max_tokens` 参数的最大值）与 `max_input_tokens`（输入上下文），还有 `capabilities`。[[models-list]](https://platform.claude.com/docs/en/api/models/list)
   - 第三方 Anthropic 兼容端点是否透传这些字段**没有任何保证**；很多 OpenAI 兼容 `/models` 只有 `id/object/owned_by`。
   - 不依赖供应商响应也有来源：仓库已内嵌的 **models.dev 目录上游本身带 `limit.output`**，本次拉取时 45 个模板供应商全部有带 output 的条目，1938 条已打包模型中 1885 条能按精确 provider+model 匹配到 `limit.output`。但同一模型 ID 在不同转售商上限不同，且偶有离谱值，必须按供应商匹配、校验、允许用户覆盖。**当前 `resources/model_context.json` 只保留了 `limit.context`，把 output 丢掉了。**
   - Claude Code 自己的网关模型发现只读 `id` / `display_name` / `description`，**不会拿 `/v1/models` 的 `max_tokens` 去设置输出上限**（官方协议页明确列出它读哪些字段）；普通推理响应也只回报 `usage.output_tokens` / `stop_reason`，不公布模型能力上限。[[protocol]](https://code.claude.com/docs/en/llm-gateway-protocol)
4. **比输出上限更容易“整会话不能用”的是请求体能力假设**：对不认识的模型 ID，Claude Code 走 `ANTHROPIC_BASE_URL` 时按“当前 Claude 模型”发送 adaptive thinking、effort、context management、beta 工具字段、会话中 `role:"system"` 消息等；不少第三方端点会回 400。新版 Claude Code 会自动重试去掉其中一部分，但不是全部，官方给了专门的兼容环境变量（见 §3）。
5. **模型别名/后台任务模型是第二个大坑**：ClaudeSwitch 目前对 `ANTHROPIC_DEFAULT_OPUS/SONNET/HAIKU_MODEL`、`CLAUDE_CODE_SUBAGENT_MODEL` 只在键已存在时改成所选模型，不会主动补齐；且没有 `ANTHROPIC_DEFAULT_FABLE_MODEL`、没有 `CLAUDE_CODE_SUBAGENT_MODEL_FORCE`。第三方供应商没有 Claude 的内置模型，任何仍解析到内置 Claude ID 的别名/后台请求都会 404/400。[[model-config]](https://code.claude.com/docs/en/model-config)
6. ClaudeSwitch 自己的 Key 检测是 `max_tokens: 32` 的最小非流式请求，只能证明端点/Key/该模型基本可用，**不能证明 Claude Code 的真实流式工具调用、thinking/effort 字段、长输出都兼容**。

---

## 1. 输出上限：官方规则与注入建议

### 1.1 官方语义

| 项 | 官方说明 |
|---|---|
| 变量 | `CLAUDE_CODE_MAX_OUTPUT_TOKENS`，`env` 中是字符串，例如 `"64000"` |
| 作用 | 设置“大多数请求”的最大输出 token；不是上下文窗口 |
| 已知模型 | 默认值与上限随模型而变；高于该模型上限的值会被 Claude Code 降到上限 |
| 不认识的模型 ID（不限于第三方，含网关别名） | **默认 32000，上限 128000** |
| 未设时的实际表现 | 用户资料中实测 Claude Code 2.1.354 请求体 `max_tokens=32000`，同时提示不认识该模型；设 `64000` 后同一请求变为 `64000` |
| 何时读取 | Claude Code 启动/环境配置读取；写入 `settings.json` 后新会话最稳；运行中改 settings 文件多数 env 会重新应用，但删除键不会在当前会话 unset |

补充细节：

- 这个值只约束**单次模型调用**的输出；带 server tools 的一次请求可能多次调用模型，累计 `usage.output_tokens` 可超过它。[[messages-create]](https://platform.claude.com/docs/en/api/messages/create)
- 它**不是** `MAX_THINKING_TOKENS`。后者是固定思考预算（1,024 到“本次 max output − 1”）；若有固定预算 thinking 且输出上限调得太低，可能报 `max_tokens must be greater than thinking.budget_tokens`。自适应思考不归它管。[[errors]](https://code.claude.com/docs/en/errors)
- `CLAUDE_CODE_FILE_READ_MAX_OUTPUT_TOKENS`、`MAX_MCP_OUTPUT_TOKENS`、`BASH_MAX_OUTPUT_LENGTH` 都只管本地工具结果进入上下文的量，和供应商 `max_tokens` 无关，别混用。
- Claude Code 对未知模型上限 128000，意味着 models.dev 里那些 `limit.output` 是 384000、393216、1048576 的模型，通过这个变量最多也只能让 Claude Code 发到 128000；超过 128000 的部分不要向用户承诺可用。
- 官方 gateway 排障表直接建议：网关报上下文/输出上限的 400 时，把 `CLAUDE_CODE_AUTO_COMPACT_WINDOW` 设为网关上文限制，并 **“set CLAUDE_CODE_MAX_OUTPUT_TOKENS below the gateway model's output limit”**。[[connect]](https://code.claude.com/docs/en/llm-gateway-connect)

### 1.2 供应商的 `max_tokens` 值到底从哪拿

| 来源 | 能否得到 | 可信度与限制 |
|---|---|---|
| Anthropic 官方 `GET /v1/models`（以及 Models API 的模型对象） | **能**：`max_tokens: number \| null` = “Maximum value for the `max_tokens` parameter when using this model”；同对象有 `max_input_tokens`、`capabilities.*` | 仅对遵循新版官方协议的端点成立。ClaudeSwitch 目前主 Base URL 的 Anthropic 形状拉取正好打 `/v1/models`，可直接收 `max_tokens` 作为输出上限；`max_input_tokens` 继续归上下文 |
| 供应商自己的 Anthropic 兼容 `/v1/models` | **看它返回什么**，可选、非标准保证；有 `max_tokens` 才是输出上限，缺了就不知道 | 需要实际响应或供应商文档佐证；不能用“Anthropic 官方有”推断所有网关都有 |
| 自定义 OpenAI 兼容 `models_url` 的 `/models` | **看它返回什么**；不同厂商字段名不同（常见仅 `id`） | 必须按字段语义审阅；`context_length` / `top_provider.context_length` 是上下文，不是输出上限。OpenRouter 风格的 `top_provider.max_completion_tokens` 等输出字段若采用需单独列入白名单 |
| models.dev 公共目录 `https://models.dev/api.json` → `providers[id].models[id].limit.output` | **能离线拿到**（本次实测） | 社区目录，可能滞后/有噪声；必须 provider-scoped；仅作自己列表没给时的回退，绝不能仅凭模型 ID 跨供应商取 |
| 模型推理响应 | **拿不到该模型的能力上限**；只有本次 `usage.output_tokens`、`stop_reason`。返回 `stop_reason:"max_tokens"` 只说明被这次请求的上限截断 | 不要用“故意发一个大 max_tokens 看报错”的探测方式： oversized 请求可能计费/触发风控，而且各网关报错不一致，不能作为常规元数据来源 |
| Claude Code 网关模型发现 | **不拿来用**。只读 `id`、`display_name`、`description`，还只保留 ID 含 `claude` 或 `anthropic` 的条目，并把结果缓存在 `~/.claude/cache/gateway-models.json` | 不能指望 Claude Code 自动发现第三方模型上限；这是 ClaudeSwitch 自己做元数据的价值 |

**models.dev 实测样本（2026-12-22 只读拉取 `https://models.dev/api.json` 后解析统计，临时文件已清理；未执行任何外部代码）**

- 330 个 provider；`limit` 的键为 `context` / `input` / `output`；10700 个模型带整数 `output`。
- 与本仓库 `resources/model_context.json` 的 1938 条逐条按 provider+model 精确匹配：1885 条有上游 `output`，45/45 个模板供应商至少有值。
- 覆盖不等于都能直接写：区间从 `1`、`512`、`1024` 到 `4194304` 都有，明显混入非聊天模型、实验模型或错录；必须做合理性校验并允许手工覆盖。
- 同一 ID 不同供应商差异很大。例如 `deepseek-v4.1-flash-1214` 在该快照中：`requesty` / `zro` = 64000，`saygm` = 384000，`alibaba-cn` = 393216，`volcengine-coding-plan` = 393216，另一些网关是 262144 等。**输出上限属于「这个供应商提供的这个模型」，不属于模型名本身。**
- DeepSeek 官方条目 `deepseek-v4-pro/flash` 为 context 1048576、output 393216；但这不能套到转售同一模型的其它网关。用户实际使用的 `deepseek-v4.1-flash-1214` 取决于配置的 Base URL 是哪家。

### 1.3 对 ClaudeSwitch 的落地建议

数据模型：
- `Provider` 增加按模型 ID 保存的输出上限（如 `model_output_tokens: BTreeMap<String,u64>`），与 `model_context_windows` 平级、独立；导出/导入/旧库反序列化/模板回退都沿用现有上下文元数据的路径。
- 解析优先级建议：**供应商本次 `/v1/models` 返回的已审阅输出字段 > 随模板打包的 models.dev `limit.output`（仅按 Base URL/供应商匹配）> 用户手工值**。手工值应是明确覆盖，不被下次拉取悄悄改掉。自定义未知网关没有精确匹配就显示未知，不要拿全局同名模型的 output 猜。
- 解析时按 API 形状分开：Anthropic 形状的 `max_tokens` 表示输出上限；把它从 `extract_context_window` 的排除项改成单独的 `extract_output_limit`，不要混进上下文。OpenAI 自定义形状另列各自确认过的输出字段，别把含义不明的 `max_tokens` 一把抓。
- 校验：只接受正的十进制整数（不接受浮点/科学计数/超长）；设一个合理业务上限（至少挡住 1、512 这类明显可疑值，具体阈值产品定），无效则忽略该字段并回退；原始值可展示给用户看，注入时对未知模型取 `min(值, 128000)`，因为更高不会被 Claude Code 采用。

写配置与撤销：
- `ApplyTarget` 增加 `max_output_tokens: Option<u64>`；`plan_apply` 写入/删除 `env.CLAUDE_CODE_MAX_OUTPUT_TOKENS`，纯十进制字符串；`is_whitelist_key`、变化记录、pending/rollback/undo 全部纳入。
- **切换清理语义和 `CLAUDE_CODE_MAX_CONTEXT_TOKENS` 一样重要**：从“有输出元数据的 A 模型”切到“没有元数据/上限更低的 B 模型”时，如果磁盘上还是上次本工具写的旧值，必须删除或改写；否则旧的大值会带到新模型，供应商 400。用户手改过的值不能当自己的删除。撤销恢复旧值。
- 元数据缺失时：可以不注入，让 Claude Code 用它自己的 32000 默认值，同时在界面标明“未知，当前走 Claude Code 默认 32000”；也可以给高级用户一个显式覆盖。不要静默塞一个看似通用的 64000。
- `CLAUDE_CODE_MAX_OUTPUT_TOKENS` 与现有「配置注入器」的 `CLAUDE_CODE_AUTO_COMPACT_WINDOW` 是两回事：前者模型输出上限、随供应商应用；后者压缩阈值、用户显式预设。两者不要互相覆盖。

---

## 2. 模型映射、后台任务与上下文：其它必查项

### 2.1 别名、后台任务、子代理

| 变量 | 官方作用 | 第三方场景的风险 / 建议 |
|---|---|---|
| `ANTHROPIC_MODEL` | 当前会话主模型；优先于 settings 的 `model` | 已在注入。注意 CLI `--model`、会话内 `/model` 可覆盖它 |
| `ANTHROPIC_DEFAULT_OPUS_MODEL` / `SONNET` / `HAIKU` / `FABLE` | `opus`/`sonnet`/`haiku`/`fable` 别名解析到哪个模型 ID；`opusplan` 与子代理 frontmatter/Agent 调用里的别名也用它 | **ClaudeSwitch 目前只改已存在的 OPUS/SONNET/HAIKU 槽，不补齐；未处理 FABLE。** 别名未 pin 时会解析成内置 Claude 模型 ID，第三方无此模型即失败。对单模型第三方端点，建议把这些别名统一 pin 到所选模型；FABLE 是较新别名且文档说它还会被当作 Fable 识别影响自动 fallback，落地前按当前 Claude Code 实测一轮再决定默认写入还是仅在用户选过 fable 时写 |
| `ANTHROPIC_DEFAULT_HAIKU_MODEL` | 还负责后台功能（标题、摘要等） | 官方协议表：走 `ANTHROPIC_BASE_URL` 时后台任务通常用主模型或默认 Haiku；`ANTHROPIC_AUTH_TOKEN` 且未 pin Haiku 时用主模型；`ANTHROPIC_API_KEY`/helper 且无 AUTH_TOKEN 时若提供的是 Anthropic Console key 会用默认 Haiku。第三方 Key 模式不要依赖这段推断，**主动把 HAIKU 设为所选模型最稳** |
| `ANTHROPIC_DEFAULT_MODEL` | 仅决定新会话默认，优先级低于 `ANTHROPIC_MODEL`；v2.1.236+ | 已有 `ANTHROPIC_MODEL` 即可，可不注入；同时存在 shell 旧值时注意 |
| `ANTHROPIC_SMALL_FAST_MODEL` | 已弃用，旧名；官方让改用 `ANTHROPIC_DEFAULT_HAIKU_MODEL` | 不写它；检测到旧值不要当新配置来源 |
| `CLAUDE_CODE_SUBAGENT_MODEL` | 仅当调用参数和子代理定义都没指定模型时的默认；设 `inherit` 等同未设 | 已有键才写不够。直接写它**不会改变内置 Explore/Plan**；v2.1.251 前还会压过定义，版本差异大 |
| `CLAUDE_CODE_SUBAGENT_MODEL_FORCE=1` | v2.1.257+；配合 `CLAUDE_CODE_SUBAGENT_MODEL=<所选模型>` 强制所有子代理/teammate/workflow agent 用一个模型（fork 和 `model: inherit` 的 skill 子代理仍跟父会话） | 对“一个第三方 Key 只买了一个模型”的场景很适合，建议作为默认或兼容档；不设 FORCE 时内置 `statusline-setup`(Sonnet)、`claude-code-guide`(Haiku)、`web-fetch`(Haiku，或不可用时回落父模型) 等仍可能找默认别名模型。后台 / 子代理的模型错误常表现为主对话正常、一到摘要/探索/特定命令就 400/404 |
| `CLAUDE_CODE_WEB_SEARCH_MODEL` | WebSearch 的模型，可 `inherit`；v2.1.349+ | 第三方若不支持 Anthropic 服务端 web_search 工具，相关工具可能仍不可用；不是基础对话必需 |
| `CLAUDE_CODE_AUTO_MODE_MODEL` | auto mode 分类器模型 | 使用 auto mode 时要确保解析到供应商可用的模型，或不用 auto mode |

来源：[[env-vars]](https://code.claude.com/docs/en/env-vars)、[[model-config]](https://code.claude.com/docs/en/model-config)、[[sub-agents]](https://code.claude.com/docs/en/sub-agents)、[[protocol]](https://code.claude.com/docs/en/llm-gateway-protocol)。

### 2.2 上下文窗口：已有注入也有边角

- 官方规则（当前版本）：`ANTHROPIC_BASE_URL` 指向网关时，Claude Code 对**认识的**模型沿用 Anthropic API 的窗口假设，且检测不到网关后端的更低限制；对**不认识的 ID**，自 v2.1.323 起默认假设 **1M**，旧版默认 200K。用户 2.1.354 属于默认 1M 的一代。[[model-config]](https://code.claude.com/docs/en/model-config)
- `CLAUDE_CODE_MAX_CONTEXT_TOKENS` 只对“不认识且不含 `[1m]` 的 ID”独立生效；不认识但带 `[1m]` 的要同时 `CLAUDE_CODE_DISABLE_1M_CONTEXT=1` 才让它生效；如果 ID 实际能被解析到已知 Claude 模型（例如 `anthropic/claude-opus-4-8`、带日期的 ID、Bedrock 形式），该变量**只有同时设 `DISABLE_COMPACT` 才生效**，而后者会关掉所有压缩，不适合作为常规兜底。v2.1.324+ 改善了对 `claude-sonnet-latest` 这类以 claude 开头但未知 ID 的独立生效。
- 所以如果第三方模型名里嵌入已知 Claude 名，ClaudeSwitch 现有 `MAX_CONTEXT_TOKENS` 可能被 Claude Code 无视。更稳的“网关真实窗口更低”兜底是 `CLAUDE_CODE_AUTO_COMPACT_WINDOW`（会封顶在模型窗口；设为网关限制，官方排障表推荐）；但它最小 100K，低于 100K 的窗口无法用它提前压缩，且它是用户级全局，不是按模型。是否把上下文元数据同时映射到 AUTO_COMPACT_WINDOW 要权衡与注入器预置的归属冲突。
- `CLAUDE_CODE_DISABLE_UNKNOWN_MODEL_WINDOW_ENFORCEMENT=1`（v2.1.223+）：对未知模型关掉主动压缩，等 API 报 too-long 再被动恢复；只在 Claude Code 认得该报错措辞时有效，网关改写错误就不行，不建议默认。
- 不认识的 ID 会告警 “Claude Code doesn't recognize the model … context assumed to be …”；`[1m]` 后缀发给供应商前会被剥掉，但会改变客户端假设，不要为了“窗口大”乱加。[[model-config]](https://code.claude.com/docs/en/model-config)
- `CLAUDE_CODE_MAX_CONTEXT_TOKENS` 与 `CLAUDE_CODE_MAX_OUTPUT_TOKENS` 正交互补：一个决定何时压缩，一个决定单次输出预算。窗口够大但输出上限默认低，会表现为回答半截；输出上限够大但窗口假设过大，会在长会话突然 too-long。

---

## 3. 真正容易让第三方 400 / 挂掉的请求差异

官方 [[gateway protocol]](https://code.claude.com/docs/en/llm-gateway-protocol) 明确：`ANTHROPIC_BASE_URL` 网关被 Claude Code 当作 Anthropic API 本体，发送它发给 `api.anthropic.com` 的 beta 头和请求字段（除少量直连专属项）；而且**对不认识的模型 ID 也按当前 Claude 模型处理**。第三方兼容层通常只实现了 Messages 的基础子集，差异集中如下。

| 差异 | Claude Code 会发什么 / 症状 | 官方给出的兼容手段 | 是否建议 ClaudeSwitch 自动注入 |
|---|---|---|---|
| Adaptive reasoning | 无 beta 头，直接发 `thinking:{"type":"adaptive"}`；文档明说 Opus/Sonnet 4.6、Haiku 5.5、Fable 5+ 以及**不认识的模型 ID**都会收到。上游不认时 400 指向 `thinking`/`adaptive` | 400 说 `enabled`/`adaptive` 不支持时 Claude Code 会用另一种 type 重试一次并保留 `thinking` 字段；若供应商根本不接受任何 thinking，用 `CLAUDE_CODE_DISABLE_THINKING=1`（官方称就是给拒绝该参数的代理/网关的兼容项；只省略参数，自带思考的模型可能仍会思考）。`CLAUDE_CODE_DISABLE_ADAPTIVE_THINKING=1` 文档只覆盖 Opus4.6/Sonnet4.6，不能当万灵药；`MAX_THINKING_TOKENS=0` 是 Anthropic API 关思考用的 | **按供应商/模型兼容档**。非 Claude 且不支持 Anthropic thinking 的端点建议开 `DISABLE_THINKING`；支持 thinking/预算的另配，不要一律关 |
| Interleaved thinking | `anthropic-beta` 中带交错思考值，不认的网关可能报不支持 beta | `DISABLE_INTERLEAVED_THINKING=1` 不发送该 beta 头 | 兼容档可选 |
| Effort / `output_config` | 随当前能力发送 `output_config.effort`（以及结构化输出格式、task budget 等）；不认的常见 `output_config: Extra inputs are not permitted`。`CLAUDE_CODE_DISABLE_EXPERIMENTAL_BETAS=1` **不剥离 effort** | 若 400 点名 `output_config.effort` 不支持/值非法/对应 beta 被拒，Claude Code 会自动去掉重试并记住到进程退出；也可 `CLAUDE_CODE_EFFORT_LEVEL=auto`（或 `unset`）让客户端不发送 effort。`CLAUDE_CODE_ALWAYS_ENABLE_EFFORT=1` 是反方向强制发送，非必要别开 | 兼容档可设 `EFFORT_LEVEL=auto`；默认不要开 ALWAYS_ENABLE |
| 预发布 beta 与成对字段 | `context_management`、tool schema 的 `strict`/`defer_loading`/`eager_input_streaming`、`tool_reference` 块、`output_config.format`、`task_budget` 等；网关只透传 body 不透传 beta 头或上游 schema 不认就 400 | `CLAUDE_CODE_DISABLE_EXPERIMENTAL_BETAS=1` 去掉大部分预发布 beta 及配对字段/beta 工具 schema；v2.1.288+ 可只关结构化输出 `CLAUDE_CODE_DISABLE_STRUCTURED_OUTPUTS=1`。新版也会针对 context_management（v2.1.304+）、tool search（v2.1.305+）、被点名的 beta 值等自动重试去掉，但依赖上游错误原文透传 | 对精简第三方兼容层很值得做**按供应商开关**；开了会失去 MCP tool search 等预发布功能，且不剥离 thinking/effort/部分其他 beta |
| 会话中 `role:"system"` 消息 | 对 Opus4.8+ 及不认识的 ID，Claude Code 把部分提醒作为 `messages[].role="system"` 发送；只接受 user/assistant 的端点报 `Unexpected role "system"` | 新版会把它并入 user 重试一次并沿用；也可用 `modelOverrides` 把别名映射到旧模型以停止这些字段（但这会让客户端按旧模型能力行事，是否可用取决于供应商真正支持的模型） | 依赖 Claude Code 自动重试；若旧版/改写错误仍失败，记作兼容风险 |
| Prompt caching | 在 `system` 块和 `messages` 项附加 `cache_control`，无需 beta 头；不理解的上游可能直接忽略（只表现为费用高/每次都全价 input），也可能严格校验拒绝 | 设计上多数只是失效不报错；若上游明确拒绝 `cache_control`，`DISABLE_PROMPT_CACHING=1` 全局关闭；也有按 Haiku/Fable 等分模型变量 | **不要默认关闭**（会显著涨 token 成本）。仅对确认不兼容的供应商开 |
| 流式 SSE | 必须按序完整事件流，到 `message_delta`/`message_stop`；网关整段缓冲会卡住；提前干净断流会被当 dropped connection；thinking 长停顿靠 SSE `ping` 续命，网关剥掉 ping/缓冲会触发空闲 watchdog；流中途失败可能自动非流式重发 | 修网关透传/不缓冲、保留 ping；`CLAUDE_CODE_DISABLE_NONSTREAMING_FALLBACK=1` 可禁用中途失败后的非流式回落（官方用途是避免代理导致工具被执行两次）；非流式回落有 64K 输出限制且该限制不能用 MAX_OUTPUT_TOKENS 提高。v2.1.222+ 改善了网关 keep-alive 误判，2.1.227+ 改善“未完成”提示 | 非流式回落默认保留；`DISABLE_NONSTREAMING_FALLBACK` 只在出现重复工具副作用时排查用，不默认 |
| 非流式回退 | 输出上限只能 64K；流式被网关破坏时回落请求可能上限变低，回复被截断 | 同上；尽量用可靠流式 | 不在 MAX_OUTPUT 注入里解决 |
| Fine-grained tool streaming | 自定义 Base URL 默认关闭；只有显式 `CLAUDE_CODE_ENABLE_FINE_GRAINED_TOOL_STREAMING=1` 才开启。大工具输入（长文件写）会等生成完才整块到达，看起来像卡住但不是错 | 上游确认支持细粒度输入流再开；否则别开 | **不要自动设为 1** |
| Token counting | `POST /v1/messages/count_tokens` 可选；缺了 Claude Code 用字符估算，`/context` 不精确但不阻断 | 网关实现最好；ClaudeSwitch 不需要为此注入 env | — |
| 启动/附加流量 | `HEAD /api/hello` 预热属尽力而为；提示路由头默认对自定义 URL 关闭；attribution system block 自 v2.1.181 起在自定义 URL 下会话内稳定，通常不再需要关 | 旧版/特殊缓存才考虑 `CLAUDE_CODE_ATTRIBUTION_HEADER=0`；`CLAUDE_CODE_GATEWAY_HINT_HEADERS=1` 是 opt-in 增加头，可能反而被严格代理拒 | 当前版本无需默认 |
| 自动非流式重试/错误改写 | 自动恢复很多靠匹配上游 400 原文（字段名、`Unexpected value(s)`、`capability_rejected:` 等）；网关把错误包成自己的外壳会破坏恢复 | 网关原样透传错误正文和状态；ClaudeSwitch 无法从客户端 env 修网关错误包装 | 记录为兼容性诊断项 |

**关于 `ANTHROPIC_DEFAULT_*_MODEL_SUPPORTED_CAPABILITIES`**：文档明确它只在 `CLAUDE_CODE_USE_BEDROCK/VERTEX/FOUNDRY/MANTLE` 等 provider 配置生效，**在 `ANTHROPIC_BASE_URL` 网关后面无效**。不要把它当第三方能力声明写进配置。`_NAME`/`_DESCRIPTION` 可改选择器显示；`modelOverrides` 可让未知 ID 被当成指定 Claude 模型，但会同时改变客户端对上下文的假设与发送字段，是双刃剑，不建议 ClaudeSwitch 默认注入。[[model-config]](https://code.claude.com/docs/en/model-config) §Customize pinned model capabilities、[[protocol]](https://code.claude.com/docs/en/llm-gateway-protocol) §Feature pass-through

---

## 4. 认证、非必要流量、网络与生效条件

### 4.1 认证

- `ANTHROPIC_AUTH_TOKEN` → `Authorization: Bearer …`；`ANTHROPIC_API_KEY` → `x-api-key`；`apiKeyHelper` 输出同时用于两个头。变量用错头，端点读不到就是 401。官方说没被告知用哪种时先试 `ANTHROPIC_AUTH_TOKEN`。[[connect]](https://code.claude.com/docs/en/llm-gateway-connect)
- 冲突与交互提示：`AUTH_TOKEN` 立即优先于已保存 claude.ai 登录；`ANTHROPIC_API_KEY` 在交互模式要首次批准，之前拒绝过会静默忽略，需要 `/config` 的 Use custom API key 开启或 `/logout`。ClaudeSwitch 已在切换时删除另一认证键，方向正确；但**应用后若用户仍被要求登录/确认自定义 Key，是客户端登录态/批准问题，不是模型配置没写**。`DISABLE_LOGIN_COMMAND=1` 只隐藏命令不解决认证。
- 托管策略 `forceLoginMethod`/`forceLoginOrgUUID` 与网关凭据变量互斥，用户级 env 无法盖过 managed；这是企业策略问题。
- 认证/模型配置写 `~/.claude/settings.json` 的 `env` 才能在首次向导之前生效；项目级 `.claude/settings.json` 的 env 要信任项目后应用。ClaudeSwitch 写用户级正确，但项目/本地/托管 settings 的 env 与命令行参数可能覆盖它（settings 优先级 managed > CLI > local > project > user；`--model`/`/model` 盖 `ANTHROPIC_MODEL`，`/effort` 等各自不同）。shell 导出与用户 settings env 冲突时通常 settings 文件值生效（少数会话例外）。**“应用后新开会话仍不生效”先查更高优先级来源，而不是继续加 env。**

### 4.2 非必要流量

- `CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC`：官方定义是任意非空值（含 `"0"`、`"false"`）都启用禁用；要恢复只能删变量。关掉自动更新、遥测、错误上报、`/feedback`、发布说明、GitHub PR 徽标、fast mode 可用性检查、feature flag 拉取及一些依赖 feature flag 的功能（Remote Control、部分云端/skill/plugin 同步等）。它**不影响网关自己的推理请求**，也不是修 400 的手段；但对只允许访问供应商网关的网络可减少无关外连和报错。ClaudeSwitch 注入器目前已有这个预设，属正确放置。
- 它**不覆盖** WebFetch 的域名安全检查（仍可能直连 `api.anthropic.com`，需 `skipWebFetchPreflight: true`）；fast mode 检查、官方插件市场自动安装、网关模型发现各有独立开关。只带第三方 `AUTH_TOKEN` 且无 Anthropic API key 的会话本来就没有凭据去拉 feature flag（文档明确说这类会话后续也可能没有新 flag）。[[env-vars]](https://code.claude.com/docs/en/env-vars)、[[data-usage]](https://code.claude.com/docs/en/data-usage) 相关段落、[[connect]](https://code.claude.com/docs/en/llm-gateway-connect)

### 4.3 超时、重试、代理

- `API_TIMEOUT_MS`：每次尝试等待响应头的上限，默认 600000（10 分钟），最大 2147483647；不是整个流式响应时长上限。慢推理供应商/代理可调大；`CLAUDE_CODE_CONNECT_TIMEOUT_MS` 自 v2.1.186 已移除是 no-op，不要再写。
- `API_FORCE_IDLE_TIMEOUT`：对非直连 Anthropic provider，流式 body 无字节的空闲中止默认 5 分钟；慢本地模型/网关思考停顿超 5 分钟可设 `0`，但事件级/字节级 watchdog 独立仍可能中止。`CLAUDE_STREAM_IDLE_TIMEOUT_MS` 最小被钳到 300000；`CLAUDE_ENABLE_STREAM_WATCHDOG`/`CLAUDE_ENABLE_BYTE_WATCHDOG` 可显式禁用对应 watchdog。属于慢供应商高级调优，不建议默认注入。
- `CLAUDE_CODE_MAX_RETRIES` 默认 10，可重试 429/5xx/529 等；重试可能重复等待。`CLAUDE_CODE_DISABLE_NONSTREAMING_FALLBACK` 见 §3。默认值对多数第三方 OK，出问题再按症状调。
- Claude Code 自身的网络代理是 `HTTP_PROXY`/`HTTPS_PROXY`/`NO_PROXY`（不是 ClaudeSwitch 的 `proxy.dat` 自动继承）；企业 TLS 检查用 `NODE_EXTRA_CA_CERTS`。ClaudeSwitch 目前只把代理用于自己的检测/列表/更新请求，**不会把它写入 Claude Code**。若需给 Claude Code 注入代理，注意 `settings.json` 的 env 是明文，带账号密码的代理 URL 不应随手写进这里；能走系统环境/直连网关就不要复制。`ANTHROPIC_CUSTOM_HEADERS`、`ANTHROPIC_BETAS`、`CLAUDE_CODE_EXTRA_BODY` 是通用透传后门，只在明确知道要加什么时用，不属于默认注入白名单；`EXTRA_BODY` 是 JSON 对象合并顶层、可能覆盖意外字段。[[env-vars]](https://code.claude.com/docs/en/env-vars)、[[network-config]](https://code.claude.com/docs/en/network-config)

### 4.4 对 ClaudeSwitch 现有检测的含义

- `netcheck::fetch_models_worker` 已能从 Anthropic 列表抽多家扩展的上下文整数，`extract_context_window` 明确排除 `max_tokens`/`max_output_tokens`——作为上下文解析这是对的，但应新增独立输出上限通道吸收官方 `max_tokens`。
- `check_key` 的 `max_tokens: 32` 非流式最小请求即使 200，也只证明最小 Messages 子集可用；Claude Code 真正还会发流式 SSE、工具定义、adaptive thinking/effort/上下文管理 beta 等。现有“检测可用”不应被宣传为“Claude Code 一定可正常干活”。后续若要降支持成本，可加一个用户显式触发的“Claude Code 兼容性探测”（真实上限、流式、工具调用），但会消耗额度且不是本次改动范围。

---

## 5. 建议写入策略一览（研究结论，未改代码）

| 层级 | 键 | 建议 |
|---|---|---|
| 应用供应商时必写（已有） | `ANTHROPIC_BASE_URL`、`ANTHROPIC_AUTH_TOKEN` 或 `ANTHROPIC_API_KEY`、`ANTHROPIC_MODEL`、已解析的 `CLAUDE_CODE_MAX_CONTEXT_TOKENS` | 保持并继续负责归属/撤销 |
| 应用供应商时必写（新增） | `CLAUDE_CODE_MAX_OUTPUT_TOKENS`，按已解析的供应商+模型上限，未知则不写/显式标默认 | 最高优先级；旧归属清理不可漏 |
| 建议补齐/默认 pin | `ANTHROPIC_DEFAULT_OPUS_MODEL`、`ANTHROPIC_DEFAULT_SONNET_MODEL`、`ANTHROPIC_DEFAULT_HAIKU_MODEL`、`CLAUDE_CODE_SUBAGENT_MODEL` 全部指向所选模型；`CLAUDE_CODE_SUBAGENT_MODEL_FORCE=1` 可选 | 目前只改已存在键；是否需要新增 FABLE、强制子代理按“供应商只提供一个可用模型”产品定位决定，写入后都要可撤销恢复原值 |
| 按供应商兼容档显式开启 | `CLAUDE_CODE_DISABLE_THINKING`、`CLAUDE_CODE_DISABLE_INTERLEAVED_THINKING`、`CLAUDE_CODE_DISABLE_EXPERIMENTAL_BETAS`、`CLAUDE_CODE_DISABLE_STRUCTURED_OUTPUTS`、`CLAUDE_CODE_EFFORT_LEVEL=auto`、`DISABLE_PROMPT_CACHING` | 不要全局默认；用实际报错定位。这些是给不完整兼容层的逃生舱 |
| 已有独立注入器，不并入模型元数据 | `CLAUDE_CODE_AUTO_COMPACT_WINDOW`、`CLAUDE_CODE_DISABLE_ARTIFACT`、`CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC`、`permissions.defaultMode` | 保持用户显式选择与归属；避免模型切换和工具预设互相覆盖 |
| 不建议自动写 | `ANTHROPIC_SMALL_FAST_MODEL`（弃用）、`*_SUPPORTED_CAPABILITIES`（网关后无效）、`CLAUDE_CODE_ALWAYS_ENABLE_EFFORT=1`、`CLAUDE_CODE_ENABLE_FINE_GRAINED_TOOL_STREAMING=1`、`CLAUDE_CODE_CONNECT_TIMEOUT_MS`（no-op）、`ANTHROPIC_BETAS`/`ANTHROPIC_CUSTOM_HEADERS`/`CLAUDE_CODE_EXTRA_BODY` 任意透传、带明文密码的代理变量 | 按需手工/高级配置 |

**最小落地顺序建议**：① 先做输出上限数据（保存字段、列表解析、models.dev `limit.output` 打包、合理性校验、GUI/CLI 显示与手改覆盖）；② 接入 `plan_apply` 白名单、归属清理、undo、导入导出；③ 再补别名/子代理 pin；④ 兼容档可以后做成一类带说明的风险开关，不要一开始就默认塞一堆禁用变量。

## 参考

- Claude Code Environment variables：https://code.claude.com/docs/en/env-vars
- Claude Code Model configuration：https://code.claude.com/docs/en/model-config
- Claude Code LLM gateway overview：https://code.claude.com/docs/en/llm-gateway
- Connect Claude Code to an LLM gateway：https://code.claude.com/docs/en/llm-gateway-connect
- Claude Code gateway compatibility guide：https://code.claude.com/docs/en/llm-gateway-protocol
- Subagents：https://code.claude.com/docs/en/sub-agents ；Costs / background token usage：https://code.claude.com/docs/en/costs
- Errors：https://code.claude.com/docs/en/errors ；Network：https://code.claude.com/docs/en/network-config
- Anthropic Models API — List Models：https://platform.claude.com/docs/en/api/models/list
- Anthropic Messages API — Create a Message：https://platform.claude.com/docs/en/api/messages/create
- models.dev 公共数据：https://models.dev/api.json （2026-12-22 只读拉取解析；上游数据非 Anthropic 官方；临时文件已清理）
- 本仓库：`src/model.rs:8-20`、`src/settings.rs:260-267,928-1109`、`src/service.rs:504-523`、`src/netcheck.rs:630-718`、`src/templates.rs:1806-1838`、`resources/model_context.json`