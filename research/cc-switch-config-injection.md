# cc-switch 配置注入研究：应用 Claude 供应商时到底写了什么

> **研究时间**：2026-12-22（UTC+8）　**仓库**：https://github.com/farion1231/cc-switch
> **克隆位置**：`H:\Project\claude-switch\tmp\cc-switch-research`　**默认分支**：`main`
> **HEAD**：`4e9fb3075fa6bd495bbe9da040d85c5f4272f38b`　**提交时间**：2026-12-21T07:05:31-08:00　**提交说明**：`docs(release): add v4.0.60 release notes`
> **版本**：4.0.60（`package.json:3`、`src-tauri/Cargo.toml:3`；`CHANGELOG.md:9` 标题日期 2026-12-21）
> **方法**：只读静态分析。`git clone --depth 1 --no-tags` 后只读取源码、README、`CHANGELOG.md` 与用户手册；没有运行、安装、构建或导入仓库任何代码，没有访问真实 Claude 配置，也没有外发内容或抓取 GitHub issue。预设统计由放在克隆目录之外的只读解析脚本完成（把 TS 对象字面量剥离注释后按数据解析），不是运行项目。下文证据路径均相对克隆根目录。

## 一、结论速览

1. **v4.0.60 的直连切换不是“整份写 settings.json”，也不是“切一次就注一套默认 env”。** 它只把目标供应商行里属于“关键字段（floor）”和“独有字段（exclusive）”的值投影进用户级 `~/.claude/settings.json`；后端在切换时不补超时、遥测、上下文窗口或默认模型。see `src-tauri/src/services/provider/claude_direct.rs:1-5`、`src-tauri/src/live/project/claude.rs:83-114`。
2. **“所有新供应商通用的默认注入”只有一条**：新增 Claude 供应商时，前端给非 `official`、非 `cloud_provider`、Base URL 不是 `https://api.anthropic.com` 且尚未设置该键的卡，默认加上 `env.CLAUDE_CODE_AUTO_MODE_SERVER="0"`。这是**建卡时写进供应商行**，之后随卡投影；老卡不追溯。see `src/utils/claudeEditorOverlay.ts:5-37`、`CHANGELOG.md:2266-2320`。
3. **其余值都来自所选模板或用户自己写进卡里的字段。** 151 个内置 Claude 预设的 `settingsConfig` 全部只有 `env` 一个顶层键，共出现 21 种 env 名；绝大多数只给 `ANTHROPIC_BASE_URL`、凭据占位和模型映射。see `tests/config/claudePresetKeyFields.test.ts:6-8,27-33`、`tests/config/claudeKeyFields.json`。
4. **模型映射是主力**：`ANTHROPIC_MODEL` 及 `OPUS/SONNET/HAIKU` 默认模型键各约 91–96 个预设携带，`ANTHROPIC_DEFAULT_FABLE_MODEL` 3 个，`ANTHROPIC_SMALL_FAST_MODEL` 2 个，`CLAUDE_CODE_SUBAGENT_MODEL` 2 个；其中 46 个预设的模型 id 带 `[1m]` 后缀。
5. **带“兼容开关/窗口值”的预设是少数**：`CLAUDE_CODE_MAX_CONTEXT_TOKENS` 14 个、`CLAUDE_CODE_AUTO_COMPACT_WINDOW` 9 个、`CLAUDE_CODE_DISABLE_EXPERIMENTAL_BETAS` 3 个、`CLAUDE_CODE_MAX_OUTPUT_TOKENS` 2 个、`ENABLE_TOOL_SEARCH` 2 个、`CLAUDE_CODE_AUTO_MODE_SERVER` 2 个；没有预设设置 `API_TIMEOUT_MS`、`MAX_THINKING_TOKENS`、`CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC`、`CLAUDE_CODE_MAX_RETRIES`、`DISABLE_PROMPT_CACHING`、`API_FORCE_IDLE_TIMEOUT` 或任何代理变量。
6. **用户自定义 env 不再“原样透传”到 live。** 只有 `ANTHROPIC_*`、`AWS_*`、`VERTEX_REGION_*` 前缀、明确列出的协议/模型/云端键，以及 16 个 exclusive 键会被投影；`API_TIMEOUT_MS` 之类的卡内字段仍留在供应商行里，但不随切换生效，编辑器列为只读的 inactive 字段。see `src-tauri/src/live/floor.rs:13-120`、`src-tauri/src/services/provider/claude_editor.rs:1-9,186-216`、`src-tauri/tests/integration/provider_service.rs:3303-3337`。
7. **清除也分三档**：关键字段整类清空再写目标；独有字段只在“上一家带进来且 live 里的值没被改过”时撤回；旧版遗留的特定窗口值按精确 `(键, 值)` 对清理。用户自己的键不动。see `live/project/claude.rs:83-114`、`live/residue.rs:1-38`。
8. **热更新兼容**：Claude Code 2.1.318 只把 `env` 增量合并进进程，删键不会从已开会话消失。cc-switch 对核实过的连接/模型/窗口键先把值写成 `""`（墓碑），约 10 秒后再删；这只是过渡，最终文件等同直接删除。see `live/project/claude.rs:116-197`、`claude_direct.rs:139-154`、`CHANGELOG.md:1059`。
9. **本地路由（Routing）/聚合（Stack/Aggregation）是另一套写入契约**：接管时写本地代理地址、占位凭据 `PROXY_MANAGED`、合成的 `claude-*` 角色别名和 `_MODEL_NAME/_MODEL_DESCRIPTION`，而不是把上游真实 Key 和真实模型名原样写进 `settings.json`。默认是直连模式，不启用就没有这套值。see `live/project/claude.rs:330-420,556-714`、`mode/controller.rs:434-485`。
10. **非 env 键**：预设不写权限、hooks、`alwaysThinkingEnabled`、`effortLevel`、`permissions.defaultMode` 等；这些属于 live 里的用户设置，切换保留。`~/.claude.json` 只在切换后幂等重投影 MCP、或授权中心绑定的 Claude 官方账号切换/显式设置开关时被改；`primaryApiKey:"any"` 是可选插件兼容开关，不是供应商切换注入。

## 二、数据模型与写入管线（直连模式）

- **供应商行**：`Provider.settings_config` 是一份 JSON；Claude 预设模板落在 `settingsConfig.env`。v4 把一行中真正有所有权的部分提取成 `ClaudeProjection { top, env, exclusive }`（`live/project/claude.rs:18-81`）。行里其余内容（旧版回填的 hooks、插件、深链超时等）不投影，仍保留在行里供降级兼容。
- **列类型字段**：顶层 `top` 只收 `apiKeyHelper`、`apiBaseUrl`、`primaryModel`、`smallFastModel`、`apiKey`、`model`、`fallbackModel`、`modelOverrides`、`modelPicker`、`advisorModel`、`awsAuthRefresh`、`awsCredentialExport`、`gcpAuthRefresh`（`live/floor.rs:59-84`）。`env` 的 `floor` 判定见 `live/floor.rs:13-57`；`exclusive` 清单见 `live/floor.rs:86-120`。
- **Bedrock 旧行转换**：若 `env.CLAUDE_CODE_USE_BEDROCK` 为真且顶层有 `apiKey`，投影时把它转成 `env.AWS_BEARER_TOKEN_BEDROCK`（`env` 里已有则以 `env` 为准）；行本身不改写。这就是 v4.0.0 的 “Bedrock API Key 放 Claude Code 真正读取的位置” 兼容（`live/project/claude.rs:15-16,53-64,309-328`；`CHANGELOG.md:2575`）。
- **入口**：切换、重新应用、新增第一个供应商、编辑当前供应商、统一供应商同步、进入/退出路由都走 `claude_direct.rs` 或同一 `direct_patch`（`src-tauri/src/services/provider/claude_direct.rs:1-5,51-96`；`src-tauri/src/services/provider/mod.rs:6601-6608,8394-8419`；`src-tauri/src/services/provider/live.rs:468,976`）。新增第一个供应商也“只写关键字段，不覆盖用户已有配置”。
- **补丁顺序**：`direct_patch(prev, target)` 生成 `clear`（顶层与 `env` 的关键字段）+ `set`（目标所有 top/env/exclusive）+ `remove_if`（上家 exclusive 与残留对）。`JsonPatch::apply_to` 实际按 `clear → remove → set → seed → remove_if → remove_when` 执行；目标 `set` 的键不会被 `remove_if` 误删，`clear` 也跳过目标要写的键（`live/project/claude.rs:83-114`；`live/patch/json.rs:29-128`）。
- **合并/覆盖/清理语义**：关键字段是“整类归供应商”，live 里目标没有的关键字段被清除；exclusive 是“切入写、切走仅在值仍等于上一家原值且目标不写时移除”，用户把值改成第三个值则保留；其余未知键完全不碰。v4 **不合并**通用配置片段、不回填 live、不注入上下文默认值（`claude_direct.rs:1-5`；`CHANGELOG.md:2500-2504,2573`）。
- **格式与原子性**：注释说“其余字节不碰”是语义上的；实现会重新序列化 JSON。保留键、值、顺序、缩进风格、CRLF/BOM，但首次引擎写入可能规范化空白与转义（`live/patch/json.rs:1-9,164-263`；`CHANGELOG.md:2500`）。写入拿应用写锁，经 `mode::operation` 先记 pending 再发布，文件与当前指针同一操作提交；故障后启动时**前滚补完**已开始发布的操作，不是 ClaudeSwitch 那种撤销到旧供应商的 undo。v4 不再为每次切换保留 live 快照，只有首次引擎写入的兜底备份（`claude_direct.rs:100-125`；`CHANGELOG.md:2424,2430-2434,2593`）。含 Key 的 live 以 owner-only `0600` 写（`CHANGELOG.md:2574`）。
- **编辑器不是第二条注入捷径**：`editor_view` 在内存里把“目标行投影到当前 live”的结果给用户看；保存时关键/独有字段写回供应商行，其余改动被当作 Claude Code 全局设置写入 live，带三方冲突检查；行里不生效字段以 `inactive` 只读展示。测试明确：行内 `env.API_TIMEOUT_MS` 在编辑器里是 inactive；用户把它加进全局设置后才写进 live，行原值不变（`services/provider/claude_editor.rs:1-9,112-134,186-216,300-340`；`tests/integration/provider_service.rs:3303-3338`）。
- **特殊旁路：从卡片“打开终端”**。它另写私有的临时 `--settings` 文件并以 `claude --settings` 启动；`extract_env_vars_from_config` 收集卡上 `env` 里**所有字符串值**，不按 floor/exclusive 过滤，还会补 `modelPicker` 并用空串/空容器挡住会从 live 漏入的键（`commands/terminal_launch.rs:317-365,669-690,1311-1355`）。这是临时文件，不是 `~/.claude/settings.json`；因此卡里的 `API_TIMEOUT_MS` 等可能在这个终端里生效，但这不改变切换的规则。

## 三、直连模式到底写哪些 env 键

### 3.1 关键字段 env：目标行有就原样写入（`live/floor.rs:28-57`；`live/project/claude.rs:68-80,99-113`）

| env key | 值来源 / 模板默认值 | 写入或透传条件 | 证据 |
|---|---|---|---|
| `ANTHROPIC_BASE_URL` | 150/151 个预设都写；各厂商端点，如 TokenPlus `https://api.tokenplus.cn`；`Claude Official` 预设 `env:{}` 不含 | 属于 `ANTHROPIC_` 前缀；目标行有就设，缺省即清空；代理接管时被换成本地代理 URL | `claudeProviderPresets.ts:89,100-104`；`floor.rs:30`；`live/project/claude.rs:390-393` |
| `ANTHROPIC_AUTH_TOKEN` | 135 个预设携带，普通第三方为 `""` 等用户填；本地模板的公开假占位：Ollama `ollama`、LM Studio `lmstudio`、llama.cpp `no-key`、vLLM `dummy`（非真实凭据） | 同上；代理非托管路由只写此键为 `PROXY_MANAGED`；不与 `ANTHROPIC_API_KEY` 同写占位 | `claudeProviderPresets.ts:127,2347,2376,2414,2452`；`live/project/claude.rs:348-354,401-414` |
| `ANTHROPIC_API_KEY` | 15 个预设含它：10 个把它作为 `apiKeyField`（如 TokenPlus、OpenCode Go、Microsoft Foundry、Anthropic API），另 5 个同时有 `AUTH_TOKEN` 和空的 `ANTHROPIC_API_KEY`（TheRouter、Ollama Cloud、Ollama、Vercel AI Gateway、Vercel Token Pass） | 前缀 floor，目标 env 里有就原样投影；前端填 Key 时若已有 `AUTH_TOKEN` 优先写它，否则写已有 `API_KEY`，都不存在才按 `apiKeyField` 新建（官方/云类别不新建）。代理仅 Copilot 表单显式选 API key 时写 `ANTHROPIC_API_KEY=PROXY_MANAGED` | `claudeProviderPresets.ts:90,2788,3476`；`src/utils/providerConfigUtils.ts:144-220`；`live/project/claude.rs:346-362,401-414` |
| `ANTHROPIC_MODEL` | 91 个预设；值为厂商默认模型；常见 `auto`、带 `[1m]` 的非 Claude id；官方预设不写 | 直连原样写。代理模式不写原值，改为角色别名；Stack 也用 Stack id | `claudeProviderPresets.ts:91,133,1999,3477`；`live/project/claude.rs:598-619` |
| `ANTHROPIC_DEFAULT_OPUS_MODEL` | 91 个预设。例：TokenPlus `moonshot-ai/kimi-k3.1-pro`；Kimi 全系 `kimi-k3.1-pro[1m]` | 同上；代理模式由 Opus 角色解析后改写 | `claudeProviderPresets.ts:94,136`；`live/project/claude.rs:456-463,557-572,598-612` |
| `ANTHROPIC_DEFAULT_SONNET_MODEL` | 91 个预设。例：TokenPlus `deepseek/deepseek-v4.1-flash-1017`；Anthropic API `claude-sonnet-5-5` | 同上 | `claudeProviderPresets.ts:92,3479`；`live/project/claude.rs:557-572` |
| `ANTHROPIC_DEFAULT_HAIKU_MODEL` | 96 个预设。例：TokenPlus `z-ai/glm-5.3-flash`；MiniMax `DeepSeek-Flash`（不带 1m）；Anthropic API `claude-haiku-5-5` | 同上；直连允许 Haiku 模型串自带 `[1m]`；代理别名 Haiku 不追加 marker | `claudeProviderPresets.ts:93,3478`；`live/floor.rs:107-110`；`live/project/claude.rs:492-495` |
| `ANTHROPIC_DEFAULT_FABLE_MODEL` | 3 个预设：Codex、OpenAI API 为 `gpt-6.3-astra`；Anthropic API 为 `claude-fable-5-2` | `ANTHROPIC_` 前缀；目标有就写。代理模式 Fable 无回落，只有源行显式给了才写 | `claudeProviderPresets.ts:2964,3024,3481`；`live/project/claude.rs:557-572` |
| `ANTHROPIC_SMALL_FAST_MODEL` | 2 个预设：TokenPlus `minimax/m3.1-flash`；Longcat `LongCat-2.5`（不带 1m，其他档为 `[1m]`） | 前缀 floor，直连原样写。代理模式不直接写此键，只拿它做 Haiku/Sonnet/Opus 的回落来源；部分上游已弃用但仍由预设携带 | `claudeProviderPresets.ts:95,2000`；`live/project/claude.rs:557-572`；`CHANGELOG.md:1059` |
| `ANTHROPIC_DEFAULT_{OPUS,SONNET,HAIKU,FABLE}_MODEL_NAME` 与 `..._DESCRIPTION`（8 个） | 预设均不含、也不由后端自动生成默认 | 均为 `ANTHROPIC_` 前缀，卡里显式有就直连投影；路由接管时为实际存在的档位生成/覆盖，见第五节 | `live/floor.rs:30`；`live/project/claude.rs:465-481,598-619`；预设统计 |
| `ANTHROPIC_CUSTOM_HEADERS`、`ANTHROPIC_DEFAULT_MODEL` 等其它 `ANTHROPIC_*` | 151 个预设均未使用 | 不是专门支持项，但按整个 `ANTHROPIC_*` 前缀归供应商：用户自己写进行里会被直连投影；不自动生成。`ANTHROPIC_DEFAULT_MODEL` 不是本项目的模板字段 | `live/floor.rs:28-30,50-57`；`live/project/claude.rs:128-148`（热撤列表含 `ANTHROPIC_CUSTOM_HEADERS`） |
| `CLAUDE_CODE_SUBAGENT_MODEL` | 2 个预设：Meta Model API `muse-spark-1.3[1m]`；Vercel Token Pass `zai/glm-5.3[1m]` | **按名列入 floor**（不是 `CLAUDE_CODE_` 前缀）。直连有就写；代理路由若有则改写成客户端认识的值；Stack 不写 | `claudeProviderPresets.ts:2483,2576`；`live/floor.rs:33-34`；`live/project/claude.rs:613-618,663-676,681` |

### 3.2 其它 floor 键（都是“卡里有什么写什么”，没有模板默认就不注入）

| env key / 组 | 预设携带情况与默认值 | 条件 | 证据 |
|---|---|---|---|
| `CLAUDE_CODE_USE_BEDROCK` | AWS Bedrock (AKSK) 与 (API Key) 两个预设为 `"1"` | 7 个协议选择器之一，属 floor；仅这些名字，不扩成 `CLAUDE_CODE_USE_*` 前缀 | `claudeProviderPresets.ts:3128,3169`；`live/floor.rs:13-26` |
| `AWS_REGION`、`AWS_ACCESS_KEY_ID`、`AWS_SECRET_ACCESS_KEY`、`AWS_BEARER_TOKEN_BEDROCK` | Bedrock 模板的 Base URL/区域/凭据写成 `${AWS_REGION}` 等占位，新增时由模板值替换：`AWS_REGION` 的 `editorValue` 默认 `us-west-2`；AKSK 两把 Key 的 `editorValue` 为空待用户填；API Key 模板写空 `AWS_BEARER_TOKEN_BEDROCK` 由 Key 输入回填 | `AWS_` 整前缀 floor；只要行里有即投影。旧版顶层 `apiKey` 也会被转换为 `AWS_BEARER_TOKEN_BEDROCK` | `claudeProviderPresets.ts:3118-3128,3133-3146,3159-3175`；`src/utils/providerConfigUtils.ts:63-106,158-174`；`live/floor.rs:30`；`live/project/claude.rs:53-64` |
| `CLAUDE_CODE_USE_VERTEX`、`_FOUNDRY`、`_GATEWAY`、`_MANTLE`、`_ANTHROPIC_AWS`、`_ANTHROPIC_GOOGLE_CLOUD` | 当前 151 个内置预设没有使用 Vertex 等其余选择器（前端测试仍校验协议选择器闭集） | 均为 floor 名单；行里有才写。`CLAUDE_CODE_USE_POWERSHELL_TOOL`、`USE_NATIVE_FILE_SEARCH` 等无关功能开关明确不属于 | `live/floor.rs:13-26,50-57`；`tests/config/claudePresetKeyFields.test.ts:35-46`；`CHANGELOG.md:2579` |
| `VERTEX_REGION_*`、`CLOUD_ML_REGION`、`GOOGLE_APPLICATION_CREDENTIALS` | 预设统计无 | `VERTEX_REGION_` 为前缀 floor；后两个按名；用于 Vertex/Google 认证 | `live/floor.rs:30-44,50-57` |
| `CLAUDE_CODE_SKIP_*_AUTH`（如 Bedrock/Vertex 跳过认证） | 预设统计无 | 规则是 `CLAUDE_CODE_SKIP_` 开头且 `_AUTH` 结尾 | `live/floor.rs:56` |
| `CLAUDE_CODE_OAUTH_TOKEN`、`CLAUDE_CODE_OAUTH_REFRESH_TOKEN`、`CLAUDE_CODE_OAUTH_SCOPES`、`CLAUDE_CODE_API_KEY_HELPER_TTL_MS` | 预设统计无 | 按名 floor，属于订阅令牌/与顶层 `apiKeyHelper` 配套的供应商字段；有就投影，不生成 helper 脚本 | `live/floor.rs:38-44` |

### 3.3 供应商独有 env：兼容开关与窗口值（exclusive；`live/floor.rs:86-120`）

共同规则：目标行有就切入写入；切走只在“上一家带进来且 live 值仍等于上一家值”时撤回。**不是所有卡都有，也不是 cc-switch 自动补的默认值。**“热撤”表示走 `""` 墓碑，否则直接删（`live/project/claude.rs:165-187`）。

| env key | 内置预设是否携带 / 值 | 热撤 | 预设/语义证据 |
|---|---|---|---|
| `CLAUDE_CODE_MAX_CONTEXT_TOKENS` | 14 个。取值：Kimi For Coding 两版 `262144`；`92160` Astron；`131072` LM Studio、Groq；`272000` Codex、OpenAI API；`500000` xAI；`983616` 千问三版；`1000000` AtlasCloud；`1048576` Meta、Hugging Face | 是 | `claudeProviderPresets.ts:191,213,1281,1726,1753,1799,1878,2385,2490,2662,2755,2971,2995,3025`；`claude.rs:169` |
| `CLAUDE_CODE_AUTO_COMPACT_WINDOW` | 9 个。`262144` Kimi For Coding 两版；`1000000` AtlasCloud + MiniMax 四版；`272000` Codex、OpenAI API | 是 | `claudeProviderPresets.ts:192,214,1282,2041,2068,2096,2124,2972,3026`；`claude.rs:171` |
| `CLAUDE_CODE_MAX_OUTPUT_TOKENS` | 2 个。Longcat `131072`；XingChenAGI `128000`。没有全局默认 | 是 | `claudeProviderPresets.ts:2004,2024`；`claude.rs:168` |
| `CLAUDE_CODE_DISABLE_EXPERIMENTAL_BETAS` | 3 个为 `"1"`：AtlasCloud、Soshow、DigitalOcean（注释称这些上游不接受实验性 beta 头） | 是 | `claudeProviderPresets.ts:1278,1302,2723`；`floor.rs:88-89`；`claude.rs:170` |
| `ENABLE_TOOL_SEARCH` | 2 个为 `"true"`：E-FlowCode、Meta Model API。Claude Code 2.1.304 起第三方默认开；上游拒绝搜索字段可显式写 `"false"` 关 | 否（启动期） | `claudeProviderPresets.ts:2214,2484-2486`；`floor.rs:93-95`；`claude.rs:157-164`；`CHANGELOG.md:139,487,2052` |
| `CLAUDE_CODE_AUTO_MODE_SERVER` | 静态预设 2 个显式 `"0"`：Microsoft Foundry、Cloudflare AI Gateway。另外前端对**新卡**默认补 `"0"`，见 3.5 | 是 | `claudeProviderPresets.ts:2793,2909`；`claudeEditorOverlay.ts:5-37`；`claude.rs:175` |
| `CLAUDE_CODE_DISABLE_THINKING` | 预设 0 个；只有用户/旧卡显式写入才随卡生效 | 是 | `floor.rs:96-97`；`claude.rs:166` |
| `CLAUDE_CODE_ALWAYS_ENABLE_EFFORT` | 预设 0 个。属于可随卡的强制 effort 开关，不是自动注入；Stack 仅当所有成员都开才保留 | 是 | `floor.rs:99`；`claude.rs:172`；`mode/controller.rs:286-290,342-349` |
| `CLAUDE_CODE_EXTRA_BODY` | 预设 0 个；每供应商 JSON 字符串，Stack 只跟默认那家 | 是 | `floor.rs:100`；`claude.rs:167`；`mode/controller.rs:316-320` |
| `CLAUDE_CODE_ENABLE_FINE_GRAINED_TOOL_STREAMING` | 预设 0 个；Stack 仅当所有成员都开才保留 | 是 | `floor.rs:101`；`claude.rs:173`；`mode/controller.rs:287-290` |
| `CLAUDE_CODE_DISABLE_ARTIFACT` | 预设 0 个；旧行/旧开关的值保留并继续按供应商生效（4.0.57 移除开关，不再新增） | 是 | `floor.rs:90-92`；`claude.rs:174`；`CHANGELOG.md:128` |
| `CLAUDE_CODE_DISABLE_UNKNOWN_MODEL_WINDOW_ENFORCEMENT` | 预设 0 个；窗口类显式开关 | 是 | `floor.rs:112`；`claude.rs:176` |
| `CLAUDE_CODE_ENABLE_GATEWAY_MODEL_DISCOVERY` | 预设 0 个。4.0.2 起代理契约不再主动写，旧契约值会被清；但仍列 exclusive/热撤，卡里显式有会投影 | 是 | `floor.rs:113-115`；`claude.rs:177`；`CHANGELOG.md:2352` |
| `DISABLE_INTERLEAVED_THINKING` | 预设 0 个 | 否（启动期） | `floor.rs:98`；`claude.rs:162-164` |
| `CLAUDE_CODE_SUBAGENT_MODEL_FORCE` | 预设 0 个；4.0.31 起从路由关键字段改为供应商 exclusive，影响子代理模型选取顺序 | 否（启动期） | `floor.rs:102-103`；`CHANGELOG.md:1153` |
| `CLAUDE_CODE_DISABLE_1M_CONTEXT` | 预设 0 个 | 否（启动期） | `floor.rs:111`；`claude.rs:163-164` |

### 3.4 明确“不注入、也不从供应商行透传”的 env（只在用户 live 已有，或用户经编辑器加成全局设置时才存在）

| env key | 说明与证据 |
|---|---|
| `API_TIMEOUT_MS` | v4.0.0 起 Claude 预设去掉 timeout/telemetry 键；当前 151 预设无。它不在 floor/exclusive。测试证明行里带着也显示为 inactive，只有用户改动全局设置后才写入 live | `CHANGELOG.md:2504,2597`；`floor.rs:33-44,87-116`；`tests/integration/provider_service.rs:3303-3337` |
| `CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC` | 当前预设不写。v4.0.0 清楚记录旧预设移除了 timeout/telemetry 键；旧版公共配置片段里曾出现它，但 v4 的片段已冻结且不在切换时合并（golden 只留作降级快照） | `CHANGELOG.md:2500-2504,2573`；`claude_direct.rs:1-5`；`src-tauri/tests/integration/golden/snapshots/rows/first-run-claude.txt`（common config snippet） |
| `CLAUDE_CODE_MAX_RETRIES`、`MAX_THINKING_TOKENS`、`DISABLE_PROMPT_CACHING`、`API_FORCE_IDLE_TIMEOUT` | 后端 floor/exclusive 清单均没有；内置预设 env 统计没有；代码里没有写入路径。若用户在 live 手写，它们是普通用户键，切换不动。`MAX_THINKING_TOKENS` 只在一处说明“旧公共片段可共享配置”的注释出现，不是 v4 切换注入 | `floor.rs:13-120`；`claudeProviderPresets.ts` 全量解析；`services/provider/mod.rs:8653-8657`；`claude_editor.rs:312-340` |
| `CLAUDE_CODE_EFFORT_LEVEL`、`CLAUDE_CODE_EXPERIMENTAL_AGENT_TEAMS` | 4.0.3 已移除“Max effort”“Teammates”快捷开关；既有配置里的值原样保留、不主动加，也不属于 regular preset。`meta.claudeReasoningEffort` 是路由转成 OpenAI Chat/Responses 时“自动/原样/不发”的代理行为，不是写进 Claude env | `CHANGELOG.md:2309`；`src/components/providers/forms/ClaudeReasoningEffortField.tsx:32-35`；`src-tauri/src/proxy/providers/claude_reasoning.rs:1-6` |
| `HTTP_PROXY`、`HTTPS_PROXY`、`ALL_PROXY`、`NO_PROXY` 等代理变量 | 不属于 floor/exclusive，预设不发。CC Switch 自己的全局/卡片代理用于其启动的进程或本地路由转发，不等于切换时写进 Claude `settings.json`（CC Switch 代理模式下客户端只被指向本地路由；Claude Code 自己是否需要代理由用户/环境处理）。用户 live 里已有则原样保留 | `floor.rs:13-120`；`mode/controller.rs:434-485`；`commands/terminal_launch.rs:295-300` |

### 3.5 唯一的新增通用默认：`CLAUDE_CODE_AUTO_MODE_SERVER="0"`

`withClaudeGatewayDefaults(fields, category)` 的精确条件：`category` 不是 `"official"` 且不是 `"cloud_provider"`；`env.ANTHROPIC_BASE_URL` trim 并去尾斜杠后不等于 `https://api.anthropic.com`；`env` 里尚不存在 `CLAUDE_CODE_AUTO_MODE_SERVER`。满足则返回浅拷贝并追加该键 `"0"`，否则原样（`src/utils/claudeEditorOverlay.ts:5-37`）。它用于 `ProviderForm` 的新建预设套用和新建自定义空配置默认值（`src/components/providers/forms/ProviderForm.tsx:611-622,2798-2813`），所以会落进新卡 `settingsConfig.env`，之后按 exclusive 投影；Anthropic API 直连预设因 URL 例外不加，官方订阅卡不加，云厂商卡不加。旧卡不会补，需用户勾开关或自己加（`CHANGELOG.md:2266-2267,2320`）。注释提醒这是临时兼容：Claude Code 2.1.345 提示其本地检查 2027-02-16 前停用，届时 `"0"` 失效（`claudeEditorOverlay.ts:4-10`）。后端 `live/` 中没有任何自动追加此键的代码。

## 四、内置 Claude 模板预设（`src/config/claudeProviderPresets.ts`，151 条）

- **结构与分类**：`ProviderPreset.settingsConfig` 全部只有 `env`。分类计数：aggregator 68、third_party 26、cn_official 44、cloud_provider 8、local 4、official 1。`apiFormat`：未写/默认 anthropic 138、显式 anthropic 1、openai_chat 8、openai_responses 3、gemini_native 1；带 `providerType` 的托管 OAuth 有 GitHub Copilot、Codex、xAI (Grok) 各 1（`requiresOAuth:true`），这些卡不带 Key env，改由本地路由注入登录（`src/config/claudeProviderPresets.ts:7-75`；`tests/config/claudePresetKeyFields.test.ts:49-58`）。
- **凭据键**：130 个只含 `ANTHROPIC_AUTH_TOKEN`；10 个只含 `ANTHROPIC_API_KEY` 且 `apiKeyField="ANTHROPIC_API_KEY"`；5 个两者都含（Ollama 的 AUTH_TOKEN 是公开假占位 `ollama`、API_KEY 为空；TheRouter、Ollama Cloud、Vercel AI Gateway、Vercel Token Pass 两者皆为空占位）；6 个都不含（Claude Official、三种 OAuth、两个 Bedrock 用 AWS 凭据）。`ANTHROPIC_API_KEY` 的 10 个专用预设：TokenPlus、PatewayAI、XycAi、Tu-zi、Gemini Native、OpenCode Go、OpenCode Zen、AiHubMix、Microsoft Foundry、Anthropic API。
- **全量 env 频次**：`ANTHROPIC_BASE_URL` 150、`ANTHROPIC_AUTH_TOKEN` 135、`ANTHROPIC_DEFAULT_HAIKU_MODEL` 96、`ANTHROPIC_MODEL` 91、`SONNET` 91、`OPUS` 91、`ANTHROPIC_API_KEY` 15、`CLAUDE_CODE_MAX_CONTEXT_TOKENS` 14、`CLAUDE_CODE_AUTO_COMPACT_WINDOW` 9、`CLAUDE_CODE_DISABLE_EXPERIMENTAL_BETAS` 3、`ANTHROPIC_DEFAULT_FABLE_MODEL` 3、`ANTHROPIC_SMALL_FAST_MODEL` 2、`CLAUDE_CODE_MAX_OUTPUT_TOKENS` 2、`ENABLE_TOOL_SEARCH` 2、`CLAUDE_CODE_SUBAGENT_MODEL` 2、`CLAUDE_CODE_AUTO_MODE_SERVER` 2、`AWS_REGION` 2、`CLAUDE_CODE_USE_BEDROCK` 2、`AWS_ACCESS_KEY_ID`/`AWS_SECRET_ACCESS_KEY`/`AWS_BEARER_TOKEN_BEDROCK` 各 1。合计 21 种，全部属于 floor 或 exclusive；前端测试会拒绝任何“非关键、非独有”的预设 env，防止模板塞进永远不生效的键（`tests/config/claudePresetKeyFields.test.ts:6-8,27-47`）。

| 模板（代表预设） | 除常规 Base URL / 凭据 / 模型映射外，新增模板固定值 | 关键证据 |
|---|---|---|
| Kimi、Kimi Global | 仅 `ANTHROPIC_MODEL` 与 Haiku/Sonnet/Opus 全为 `kimi-k3.1-pro[1m]`，**没有**窗口 env | `claudeProviderPresets.ts:117-171` |
| Kimi For Coding、Kimi For Coding Global | 四档与主模型全为 `kimi-for-coding`（不带 `[1m]`）；`MAX_CONTEXT_TOKENS=262144` 且 `AUTO_COMPACT_WINDOW=262144`；注释解释非 `claude-` id 必须显式钉窗口 | `claudeProviderPresets.ts:173-215` |
| AtlasCloud；Soshow；DigitalOcean | 三个都加 `CLAUDE_CODE_DISABLE_EXPERIMENTAL_BETAS=1`；AtlasCloud 另有 `MAX_CONTEXT=1000000`、`AUTO_COMPACT_WINDOW=1000000`，后两个只有该 beta 开关 | `claudeProviderPresets.ts:1267-1305,2702-2724` |
| Astron Coding Plan | 四档与主模型 `astron-code-latest`；`MAX_CONTEXT_TOKENS=92160` | `claudeProviderPresets.ts:1712-1728` |
| 千问AI平台、千问AI平台 Token Plan、QwenCloud Token Plan | 模型 `qwen3.8-max[1m]`/`qwen4-max[1m]`、Sonnet `qwen3.7-plus[1m]`、Haiku `qwen3.8-flash[1m]` 等；三者都 `MAX_CONTEXT_TOKENS=983616` | `claudeProviderPresets.ts:1736-1753,1781-1799,1861-1878` |
| Longcat | 主循环与 Haiku/Sonnet/Opus `LongCat-2.5[1m]`，`ANTHROPIC_SMALL_FAST_MODEL=LongCat-2.5`；`MAX_OUTPUT_TOKENS=131072` | `claudeProviderPresets.ts:1992-2004` |
| XingChenAGI | 四档与主模型 `Xing4.1-Preview[1m]`；`MAX_OUTPUT_TOKENS=128000` | `claudeProviderPresets.ts:2012-2024` |
| MiniMax（CN/EN）、MiniMax Pay-as-you-go（CN/EN） | 四版都 `AUTO_COMPACT_WINDOW=1000000`；主/Opus/Sonnet 为 `MiniMax-M4[1m]`；Haiku 分别为 `DeepSeek-Flash`（前两版）或 `MiniMax-M3.1-Flash[1m]`（后两版） | `claudeProviderPresets.ts:2031-2124` |
| Groq | 四档映射 gpt-oss；`MAX_CONTEXT_TOKENS=131072`；`apiFormat:"openai_chat"` 需经路由转换 | `claudeProviderPresets.ts:2640-2662` |
| LM Studio；Ollama；llama.cpp；vLLM | 本地地址 + 公开假占位 token；LM Studio 另加 `MAX_CONTEXT_TOKENS=131072` | `claudeProviderPresets.ts:2333-2348,2360-2385,2393-2414,2429-2452` |
| Meta Model API | 主 `muse-wonder-1.0[1m]`、Opus 同、Sonnet/Haiku/`CLAUDE_CODE_SUBAGENT_MODEL` 为 `muse-spark-1.3[1m]`；`ENABLE_TOOL_SEARCH=true`；`MAX_CONTEXT_TOKENS=1048576` | `claudeProviderPresets.ts:2464-2491` |
| Hugging Face | 主/Sonnet/Opus `zai-org/GLM-5.3:baseten[1m]`，Haiku `zai-org/GLM-5.3-Flash:baseten[1m]`；`MAX_CONTEXT_TOKENS=1048576`（没有 auto compact 键） | `claudeProviderPresets.ts:2731-2755` |
| E-FlowCode | 只有 Base URL、空 AUTH_TOKEN、`ENABLE_TOOL_SEARCH=true`；没有预设模型 | `claudeProviderPresets.ts:2207-2215` |
| Vercel Token Pass | 四档 `zai/glm-5.3[1m]`；`CLAUDE_CODE_SUBAGENT_MODEL=zai/glm-5.3[1m]`；同时含空 `AUTH_TOKEN` 与空 `API_KEY` | `claudeProviderPresets.ts:2557-2576` |
| Microsoft Foundry；Cloudflare AI Gateway | 模型 Anthropic 官方名；`CLAUDE_CODE_AUTO_MODE_SERVER=0`；Base URL 由模板值替换：Foundry 资源名、Cloudflare `ACCOUNT_ID`/`GATEWAY_ID`（网关 `editorValue` 默认 `default`） | `claudeProviderPresets.ts:2763-2795,2879-2909`；`src/utils/providerConfigUtils.ts:63-106` |
| Anthropic API | `apiKeyField=ANTHROPIC_API_KEY`，`ANTHROPIC_BASE_URL=https://api.anthropic.com`，模型 `claude-opus-5-5`/`claude-haiku-5-5`/`claude-sonnet-5-5`，Fable `claude-fable-5-2`；不获得 auto-mode 默认因 URL 例外 | `claudeProviderPresets.ts:3469-3482`；`claudeEditorOverlay.ts:22-36` |
| AWS Bedrock (AKSK)/(API Key) | 两条都 `CLAUDE_CODE_USE_BEDROCK=1`、四档 Bedrock 模型 id；AKSK 用占位 `AWS_ACCESS_KEY_ID/AWS_SECRET_ACCESS_KEY`；API Key 版用空 `AWS_BEARER_TOKEN_BEDROCK`；`AWS_REGION` 新卡默认替换成 `us-west-2` | `claudeProviderPresets.ts:3112-3146,3153-3178` |
| TokenPlus | `apiKeyField=ANTHROPIC_API_KEY`；主/Sonnet `deepseek/deepseek-v4.1-flash-1017`、Haiku `z-ai/glm-5.3-flash`、Opus `moonshot-ai/kimi-k3.1-pro`、`ANTHROPIC_SMALL_FAST_MODEL=minimax/m3.1-flash` | `claudeProviderPresets.ts:79-96` |
| Claude Official | `settingsConfig:{env:{}}`；切到它 = 清空/撤回第三方关键与独有字段；不写任何凭据或模型 env | `claudeProviderPresets.ts:100-113`；`claude_direct.rs:517-549` |

说明：其余大多数中转/官方/第三方模板是“Base URL + 空凭据占位 + 二至五个厂商模型 id”，其中大量模型名带 `[1m]`（共 46 个预设至少有一个模型含该标记）。模板更新只影响新建卡，已保存卡不改（`CHANGELOG.md:2597`）；旧版曾有的超时/遥测键不复活。

## 五、路由接管 / 聚合模式写进 settings.json 的另一套 env

以下仅在用户启用 CC Switch 本地路由（Routing）或聚合（Stack/Aggregation）时由 `mode::controller` 写契约；默认直连不写。`proxy_projection` 生成关键字段 env，`direct_patch` 仍会清掉所有其它供应商关键字段（协议选择器、云凭据、`/model` 选择等），防止绕过代理（`live/project/claude.rs:374-420`；`mode/controller.rs:434-485`）。

- **`ANTHROPIC_BASE_URL`** = 本地代理 origin（`http://<监听主机>:<端口>`，由监听配置和实际运行端口生成，`services/proxy.rs:281-303`）。
- **凭据占位**：普通第三方路由只写 `ANTHROPIC_AUTH_TOKEN="PROXY_MANAGED"`，即使原行配的是 `ANTHROPIC_API_KEY`（如 OpenCode Go）也不写 `API_KEY`——注释说 Claude Code 会把自定义 API key 当未登录或弹确认框，且两键同设会警告；上游真实凭据由代理按路由注入。托管账号（Copilot/Codex/xAI）也只写一个键：Codex/xAI 写 `AUTH_TOKEN`；GitHub Copilot 仅当表单显式选 `ANTHROPIC_API_KEY` 时写 `API_KEY=PROXY_MANAGED`（`live/project/claude.rs:346-362,401-414`）。
- **角色别名（路由模式）**：先按回落解析上游模型：Haiku=`HAIKU_MODEL` → `ANTHROPIC_SMALL_FAST_MODEL` → `ANTHROPIC_MODEL`；Sonnet/Opus=自己的档位键 → `ANTHROPIC_MODEL` → `ANTHROPIC_SMALL_FAST_MODEL`；Fable 只用自己的键，没有就整档不写（`live/project/claude.rs:556-572`）。

| 档位 env | 写给客户端的默认别名 | 上游是较新小版本时换成的客户端目录 id | `[1m]` 处理 |
|---|---|---|---|
| `ANTHROPIC_DEFAULT_OPUS_MODEL` | `claude-opus-5` | 上游含 `opus-5` + `5` → `claude-opus-5-5` | 上游模型串以 `[1m]` 结尾（大小写不敏感）时别名追加 `[1m]` |
| `ANTHROPIC_DEFAULT_SONNET_MODEL` | `claude-sonnet-5` | `sonnet-5` + `5` → `claude-sonnet-5-5` | 同上 |
| `ANTHROPIC_DEFAULT_HAIKU_MODEL` | `claude-haiku-5-5` | 无小版本映射 | 不追加（Haiku 别名本身按 1M 算） |
| `ANTHROPIC_DEFAULT_FABLE_MODEL` | `claude-fable-5` | `fable-5` + `1` → `claude-fable-5-1`；+`2` → `claude-fable-5-2` | 同上，支持追加 |

证据：`live/project/claude.rs:334-345,422-496,598-612,622-676`；背景解释是 Claude Code 按客户端 id 查自己的模型表决定显示名/输出/思考参数，例如 5.5 才显示正确并拿到 128K 输出上限（同文件注释；`CHANGELOG.md:1758`）。这不是修改上游模型，代理在转发时再映射回真实上游模型。

- **显示名/说明**：每个实际存在的档位还写 `ANTHROPIC_DEFAULT_<TIER>_MODEL_NAME`（行里同名键优先，否则是去掉 `[1m]` 的上游模型名）与 `ANTHROPIC_DEFAULT_<TIER>_MODEL_DESCRIPTION`（行里有就用，否则生成 `<供应商名> · <上游模型> · <窗口>`，仅 1M 时带窗口）；`/model` 菜单才看得出是哪家模型而不是 “Custom Sonnet model”（`live/project/claude.rs:498-554,598-612`）。
- **`CLAUDE_CODE_SUBAGENT_MODEL`**：仅当路由行该键为非空字符串才写；值经 `client_model_for_subagent`：若是 opus/sonnet/fable 小版本改写为对应目录 id 并保留 `[1m]` 后缀，否则原样写上游串（`live/project/claude.rs:613-618,663-676`）。
- **Stack/聚合模式**：四个档位全部写成同一个 Stack 默认模型 id（`StackRoleModel.id`，1M 模型 id 自带 `[1m]`；非 `claude-` 前缀的 Stack id 不带 marker 会被按 200K 算，所以 Haiku 也带），同时写四个 `_NAME`；**不写** `CLAUDE_CODE_SUBAGENT_MODEL`、不写 `_DESCRIPTION`，让子代理跟随 `/model`。顶层新增 `modelPicker: {replaceBuiltInOptions:true, options:[…]}`，其余 non-owned top 不写。模型 id 形如 `ccs-claude-<key>--<model>`（`live/project/claude.rs:678-714`；`mode/controller.rs:230-270`；`CHANGELOG.md:2447-2451`）。
- **Stack 的窗口/开关合并**：先从路由行 exclusive 去掉 `MAX_CONTEXT_TOKENS`，再在所有非 1M Stack 模型里取最小窗口；若存在且不等于默认 200000，才写 `CLAUDE_CODE_MAX_CONTEXT_TOKENS=<最小窗口>`。成员开关：`DISABLE_EXPERIMENTAL_BETAS`、`DISABLE_ARTIFACT`、`AUTO_MODE_SERVER`、`ENABLE_TOOL_SEARCH` 任意成员要求关就整体关（值取第一个要求的）；`ALWAYS_ENABLE_EFFORT` 与 `ENABLE_FINE_GRAINED_TOOL_STREAMING` 要所有成员都开才保留；`EXTRA_BODY`、`DISABLE_THINKING` 及窗口类仍只跟默认路由供应商（`mode/controller.rs:272-350`；`CHANGELOG.md:2068`）。
- **退出路由**回到直连目标投影；退出 CC Switch 时的 detach 不加墓碑、直接删连接键（`mode/controller.rs:596-629`；`claude_direct.rs:127-137,595-611`）。

## 六、清除、热更新与版本兼容处理

- **墓碑（hot-unset）名单**：`CLAUDE_HOT_UNSET_ENV` 19 项：`ANTHROPIC_BASE_URL`、`ANTHROPIC_AUTH_TOKEN`、`ANTHROPIC_API_KEY`、`ANTHROPIC_CUSTOM_HEADERS`、`ANTHROPIC_MODEL`、`ANTHROPIC_SMALL_FAST_MODEL`、四档 `ANTHROPIC_DEFAULT_{OPUS,SONNET,HAIKU,FABLE}_MODEL` 及各自 `_NAME/_DESCRIPTION`、`CLAUDE_CODE_SUBAGENT_MODEL`；另加全部 7 个协议选择器。`CLAUDE_HOT_UNSET_EXCLUSIVE_ENV` 12 项：上表 3.3 标“热撤=是”的键。只有 `clear`/`remove_if` 要删且 live 当前非空（非 null、非空白串）且目标不写的这些键才先改写为 `""`（`live/project/claude.rs:128-197`；`live/patch/json.rs:44-50,130-155`）。`AWS_*`、OAuth 令牌、非热撤 exclusive 等仍直接删，避免空串传给子进程/其他 SDK。
- **墓碑生命周期**：写前先在设备状态目录记 `claude-tombstones.json`；写成功约 10 秒（`TOMBSTONE_TTL`）后后台清扫，只删仍为 `""` 的值；用户/其他工具在这期间写回真值则不删。Windows 上 `settings.json` 被占用替换失败（os error 1175）时按 2、10、60、300 秒重试；退出时若墓碑可见不足 3 秒会等够，启动时恢复未完成清扫。`DETACH`（退出应用指回直连）不写空串直接删。`CHANGELOG.md:1059,140`；`claude_direct.rs:139-154,197-278,339-357,396-452`。
- **旧版残留值清理**：每次直接投影的 `remove_if` 都带冻结的 `CLAUDE_RESIDUE_ENV`：`MAX_CONTEXT_TOKENS` ∈ {`262144`,`372000`,`983616`}，`AUTO_COMPACT_WINDOW` ∈ {`262144`,`372000`,`1000000`}，`MAX_OUTPUT_TOKENS` ∈ {`131072`}；字符串或 JSON 数字写法都匹配，目标自己要写的键除外。来源是旧版写入时注入的默认值和兼容期旧 GUI/CLI 整份写入的过大窗口；超时/遥测不收，因为残留无害且常是用户全局设置（`live/residue.rs:1-38`）。这解释了为什么当前 Kimi For Coding/AtlasCloud/Qwen 自己仍写某些相同数值但不会被误删。
- **历史对照（不是当前行为）**：v3.20.4 切换时把整行 `settings_config` 当客户端快照整份写入；v3.17.0 曾在 Claude Code 路由到 Codex OAuth 时往 effective live 注入 `CLAUDE_CODE_MAX_CONTEXT_TOKENS=372000` 和 `AUTO_COMPACT_WINDOW=372000`；Kimi 等预设早年还带超时、遥测或模板化窗口输入。v4.0.0 改为只写关键/独有字段并冻结片段；v4.0.60 源码里这些只以“兼容清理值”或“不生效的存量行字段”形式存在（`CHANGELOG.md:2424,2442,2500-2504,2597,3201,3217,3232`）。
- **1M 上下文与模型名兼容**：CHANGELOG 4.0.13 记录 Claude Code 对非 `claude-` id 默认按 200K、除非 id 以 `[1M]` 结尾或设了 `CLAUDE_CODE_MAX_CONTEXT_TOKENS`；因此 23 个 1M 预设每档都加标记，已钉窗口的 5 个也保留作兜底，Kimi For Coding 保留 256K 压缩窗。Claude Code 2.1.296 起 Haiku 档也认 `[1m]`（`CHANGELOG.md:1882,1890-1891`）。4.0.37 把写入改成小写 `[1m]`，读取仍大小写不敏感（`CHANGELOG.md:934`；`live/project/claude.rs:342-344,723-728`）。`[1m]` 是写在模型 id 字符串里的后缀，不是独立 env。
- **模型名/思考/输出上限兼容**：路由模式不把上游新模型名裸交给 Claude Code 识别，而用已知目录别名，否则按代际别名会显示错模型并只给 64K 输出而非 128K（`live/project/claude.rs:330-345,622-638`）。旧模型 `claude-haiku-4-5` 会被当成可关思考的旧模型并给强制思考上游发 `thinking: disabled`，故 Haiku 改用 `claude-haiku-5-5`（同文件 `:333-341`）。`CLAUDE_CODE_MAX_OUTPUT_TOKENS` 只有 Longcat/XingChenAGI 模板显式给值；没有统一默认。v4.0.35 还在本地路由侧对“模型强制思考却收到 disabled 被 400”做过去掉该字段重试一次（`CHANGELOG.md:998`），属于代理行为而非写 env。
- **提示缓存**：预设与写入路径没有 `DISABLE_PROMPT_CACHING`；v4.0.57 修的 prompt cache 命中率是 Codex Persistent Mode 转发 `<current_time_reminder>` 的问题，不是 Claude settings 注入（`CHANGELOG.md:136`）。`CHANGELOG.md:276` 的 Anthropic native safeguards 透传属于代理转发兼容，不属于 env。
- **auto mode / 工具搜索 / effort 开关的版本起落**：Claude Code 2.1.281 新服务端 auto mode 分类器只官方端点支持，网关每会话卡一次；cc-switch 4.0.3 加 `CLAUDE_CODE_AUTO_MODE_SERVER=0` 快速开关并默认给新建第三方，4.0.57 提示该本地检查将停用。工具搜索自 2.1.304 第三方默认开，上游不支持搜索字段又不用 4xx 拒绝时（注释举例 llama.cpp 回 500）可显式写 `"false"` 关闭；Artifact schema 在 2.1.268 修复，DeepSeek 等曾因 2.1.265–2.1.267 每请求 400；4.0.57 移除 Tool Search/Artifact 开关但保留已有卡值。Max effort 开关被移除因为 `CLAUDE_CODE_EFFORT_LEVEL=max` 让 `/effort` 失效；旧值不主动清（`floor.rs:88-115`；`claude.rs:157-164`；`CHANGELOG.md:128,139,487,998,2266-2267,2309`）。

## 七、与 ClaudeSwitch 当前白名单的对比和可借鉴点

**事实（对照本机仓库当前代码）**：ClaudeSwitch 常规应用白名单是 `ANTHROPIC_BASE_URL`、`ANTHROPIC_AUTH_TOKEN`、`ANTHROPIC_API_KEY`、`ANTHROPIC_MODEL`、`ANTHROPIC_DEFAULT_OPUS_MODEL`、`ANTHROPIC_DEFAULT_SONNET_MODEL`、`ANTHROPIC_DEFAULT_HAIKU_MODEL`、`CLAUDE_CODE_SUBAGENT_MODEL` 和上下文键 `CLAUDE_CODE_MAX_CONTEXT_TOKENS`（`H:\Project\claude-switch\src\model.rs:8-20`）；`CLAUDE_CODE_AUTO_COMPACT_WINDOW` 只出现在独立的配置注入器枚举（`H:\Project\claude-switch\src\inject.rs:47`），不是常规供应商白名单。cc-switch 直连则把整个 `ANTHROPIC_*`、`AWS_*`、`VERTEX_REGION_*`、协议选择器、OAuth/helper 和 16 个兼容/窗口键都作为“按供应商拥有”的字段，但普通模板实际只用到其中一部分。

| 维度 | ClaudeSwitch 现状（据题设与本地白名单） | cc-switch v4.0.60 做法 | 差异要点 |
|---|---|---|---|
| 写入范围 | 只改 settings.json env 白名单 + 上下文元数据 | 用户级 settings.json 的 top/env 关键字段 + exclusive + 墓碑清理 | cc-switch 还接管顶层 `model/apiKeyHelper/fallbackModel/...` 及 Bedrock/AWS/Vertex/OAuth 选择器 |
| 上下文窗口 | 自有 `MAX_CONTEXT_TOKENS`（及独立注入器里的 AUTO_COMPACT） | 窗口 env 是 exclusive，值完全由模板/卡决定，无全局默认；混合使用 `[1m]` 与显式数值；旧值精确清理 | 没有“统一给所有供应商设 N” |
| 超时/遥测/思考/缓存/代理 env | 不在常规白名单 | 同样不注入；卡里普通键 inactive，要用户作为全局设置写 live | 两者都刻意不碰这些；不要误以为 cc-switch 会帮配 `API_TIMEOUT_MS` 等 |
| 供应商扩展字段 | 固定白名单 | 整个 `ANTHROPIC_*` 前缀透传 + 显式 exclusive，允许第三方兼容开关按卡切换 | 灵活度更高，也意味着用户卡里的任意 `ANTHROPIC_*` 都会进 live |
| 清理运行中会话旧 env | 题设未说明 | 热撤键先写 `""` 约 10 秒再清扫，失败重试，重启恢复 | 针对 Claude Code 增量合并 process.env 的兼容 |
| 本地代理/模型别名 | 未涉及 | 可选路由/Stack：占位凭据、稳定 `claude-*` 别名、小版本目录 id、`[1m]`、`_NAME/_DESCRIPTION` | 若要做代理/聚合可参考这套客户端契约 |
| JSON 书写 | 字节级白名单计划（保留用户其他内容与格式） | 语义保留所有其他键值顺序，但重新序列化可能改空白/转义 | cc-switch 并非字节级保真；ClaudeSwitch 现有字节级策略不应退化为整份 serde 重写 |

**以下是建议，不是 cc-switch 的事实，也未改动 ClaudeSwitch：**

1. **优先借鉴“热撤”思路做兼容验证**：若 ClaudeSwitch 发现运行中的 Claude Code 在切换后仍带上一家 `ANTHROPIC_BASE_URL/AUTH_TOKEN/MODEL` 等，可研究 cc-switch 的“先 `""`（仅对确认空串等于未设的键）→ 宽限期 → 条件清扫”。不要对所有键统一用空串，尤其 `AWS_*`、OAuth token 和传给子进程的可选功能键；并保留用户在中途写回新值时不删除的保护。
2. **可考虑把兼容开关做成供应商显式字段而非全局默认**：模板只在确有上游要求时带 `CLAUDE_CODE_MAX_OUTPUT_TOKENS`、`ENABLE_TOOL_SEARCH`、`ANTHROPIC_SMALL_FAST_MODEL` 等；`CLAUDE_CODE_AUTO_MODE_SERVER="0"` 若引入，建议只对明确网关/第三方卡建卡时默认、官方端点不写，并预留未来失效的移除路径。不要默认注入 `DISABLE_THINKING`、`ALWAYS_ENABLE_EFFORT`、`EXTRA_BODY`，它们会改变会话行为。
3. **模型 id 原样透传时注意 `[1m]` 与非 Claude 模型**：若 ClaudeSwitch 模板面向 1M 非 Claude 模型，可考虑沿用 cc-switch 的“模板里每个档位都显式带 `[1m]` +（可选）窗口 env 兜底”约定；做兼容提示或模板校验时不要只依赖 `MAX_CONTEXT_TOKENS`，因为 cc-switch 注释称 Claude Code 对不认识的模型 id 有 200K 默认，而单设压缩窗口可能被 min 夹回 200K（`claudeProviderPresets.ts:128-137`；`CHANGELOG.md:3232`）。
4. **重新评估“用户自定义 env 透传”**：cc-switch v4 明确不再让卡内任意 env（如 `API_TIMEOUT_MS`）随切换生效，只允许受控兼容字段。ClaudeSwitch 若支持自定义 env，建议继续限制在显式枚举并做模型能力校验，而不是改成 `ANTHROPIC_*` 全前缀或整行透传，避免把凭据/协议选择器/未知开关泄露到官方卡或其他供应商。
5. **旧值清理要做成精确对**：如果 ClaudeSwitch 以后改过某些默认窗口常量，可参考 `residue.rs` 只清自己历史发布过的精确旧值，并跳过目标本次要写的键；不要泛化成“数值变大就删”，否则会破坏用户手调窗口。
6. **路由/别名映射仅在确有本地代理计划时再借鉴**：其中 `claude-opus-5-5` 等目录 id、`PROXY_MANAGED` 与 `_MODEL_DESCRIPTION` 都是 cc-switch 与其代理配套的契约，直接照搬到纯直连工具既无意义也可能把占位符当模型名发给上游。
7. **两键同设问题值得自检**：cc-switch 注释反复提到同时写 `ANTHROPIC_AUTH_TOKEN` 与 `ANTHROPIC_API_KEY` 会触发 Claude Code 警告或自定义 Key 确认框；ClaudeSwitch 已做二选一认证模式（`H:\Project\claude-switch\src\model.rs:29-36`），在代理占位或模板回填时应继续保持互斥，并注意模板里“空字符串占位”若写入 live 也可能被客户端视为已设置该变量。

## 八、局限

- 浅克隆无历史 commit；兼容修复的演进只引用了仓库自带的 `CHANGELOG.md`、代码注释与用户手册，未独立查阅 GitHub issue/PR/官方 Claude Code 文档。文中涉及 Claude Code 版本行为（2.1.3xx 等）均为 cc-switch 作者注释或 CHANGELOG 表述，未在本机对真实 Claude Code 复现。
- 预设计数是对 `4e9fb307…` 这一个 commit 的静态解析；模型厂商名称/默认值会随上游模板更新，不代表对厂商现状的独立确认。报告没有引用任何真实 Key，出现的 `ollama`、`dummy` 等是仓库公开的本地假占位。