# Claude 模型切换器 ·「咖啡工坊 / Cafe」UI 设计规范（施工量化稿）

> 用途：把高保真设计稿 1:1 量化成 Win32 原生界面可施工的规范，供绘制成员实现、验收成员逐项核对。
> 真源（只读）：`H:\OpenDesign-design-draft\claude-switch\{handoff.md, brand-spec.md, claude-switch-cafe-redesign.html, preview.png}`；已抽出的 `target/ui-ref/{design.css, design.js, sprite.txt}` 与 HTML 内联部分逐行比对一致（仅少 `<style>/<script>` 壳）。
> 测量口径：Chrome 159 无头、`Emulation.setDeviceMetricsOverride(1440×1000, DPR 1)`，等待字体就绪后读取 `getBoundingClientRect()` 与 `getComputedStyle()`；颜色用浏览器对同一 `color-mix()` 表达式求值后换算为 sRGB。CSS 1px 视为 1 DIP（96 dpi 逻辑像素）。
> 记号：坐标 `(x, y)` 为相对视口左上角、`w×h` 为边框盒尺寸，单位 px；`r/b` 为右/下边界。文字宽度依赖系统字体度量，按钮宽度是参考值，**布局必须用流式/弹性规则，不得按参考宽度写死**。设计稿字体栈：`Georgia`（展示）、`Inter, system-ui, sans-serif`（正文）、`"SF Mono", ui-monospace, Menlo, monospace`（等宽）；本机缺少的字体按栈回退即可，字号/行高/字重/颜色不变。

---

## 0. 施工前必读（关键结论与风险）

### 0.1 设计稿缺口：连接档案实际只画了 7 个字段，缺少「模型数」

- 交付说明 `handoff.md` 与 `brand-spec.md` 都声称保留原详情区全部 8 个字段，但 `design.js` 的 `renderDetails()` 只输出：名称、供应商 ID、Base URL、Messages 端点、认证方式、API Key、模型列表地址 = **7 个**。
- 真实产品 `H:\Project\claude-switch\src\ui.rs:415` 的 `build_provider_details()` 原文包含 **8 个**：`供应商 ID、名称、Base URL、模型列表地址、认证方式、API Key、模型数、Messages 端点`。**`模型数` 是真实功能信息，不得丢失。**
- 施工要求：连接档案必须补上「模型数」字段（值 = 当前供应商的模型个数，整数，例如 `3`；空模型列表显示 `0`）。建议最小改动方案：沿用 `.detail-item` 半栏宽度，插在 `API Key` 之后、`模型列表地址`（wide）之前：
  ```html
  <div class="detail-item"><dt>模型数</dt><dd>3</dd></div>
  ```
  排版取现有 `.detail-list` 规则：标签 11px/500/1.5、`letter-spacing:.06em`、`--muted`、下边距 2px；值 13.5px/400/1.55、`--fg`。1440 宽下它单独占第 4 行左半栏，右半留空，`模型列表地址` 仍在下一行整宽；详情内容高度约 +50px，三栏行高由 341.75px 增至约 391px，工作台底边从 y≈838.8 移到 y≈880，在 1000px 视口内仍完整可见。若设计负责人另有排法（例如把「模型数」做成数值徽记），只要标签仍是「模型数」、值仍可见即可验收，但不得省略。
- 验收判据：选中任一供应商时，连接档案可读出名称、供应商 ID、Base URL、Messages 端点、认证方式、API Key、模型列表地址、**模型数**全部 8 项。

### 0.2 演示数据 / 演示文案不得原样进成品

| 设计稿里的占位/演示内容 | 真实产品应如何映射 |
| --- | --- |
| 品牌副标题 `交互原型 · 演示数据`（`.brand-sub`） | **仅原型免责声明，必须替换或删除**。改成真实产品短副标题（如「本地 Claude 配置切换」之类，由产品定稿），不要出现「演示数据」。品牌主名 `Claude 模型切换器` 保留。 |
| 供应商：主力工作台 / 团队中转 / 本机实验网关 | 读取真实供应商库；头像取真实名称首个 Unicode 字符（`Array.from(name)[0]`），空名回退 `供`；模型数取 `models.len()`。 |
| 模型：`claude-opus-5-5`、`claude-sonnet-5-5`、`claude-haiku-5-5`、`local-coder-32b` 等 | 读取真实模型 ID，不内置假模型；首字母/等宽排版规则沿用。 |
| API Key `sk-ant-demo-…`、`sk-team-demo-…`、`local-demo-token-…` | 只从真实库取掩码/密钥；界面永远只显示掩码，不显示明文（编辑框聚焦规则见 §3.4）。 |
| 当前配置、历史时间 `2026-12-18 14:32:08`、`上次切换：主力工作台 / claude-sonnet-5-5` | 由真实 Claude 配置与撤销历史渲染；时间格式 `YYYY-MM-DD HH:mm:ss` 本地时间。 |
| Key 检测结果 `HTTP 200，286 ms`、固定 1500ms 后成功 | 真实后台检测返回的摘要、HTTP 状态、耗时；真实会话保护状态。 |
| `?guard=busy / unknown / idle-pids` 查询参数 | 原型评审入口，**不是产品功能**。真实产品从后端会话守卫读取空闲/忙碌/无法确认。 |
| `invalid` / `fail` 字样的 Key/URL 触发模拟失败；`copy` 仅改按钮字样不写剪贴板；刷新/应用/撤销/保存只改内存 | **原型专用模拟**。成品必须接真实网络检查、真实剪贴板、真实加密库、真实配置写入与撤销、真实刷新；失败/取消/空结果的界面状态机照规范实现。 |

### 0.3 原型已画但未驱动的状态（成品必须接上）

- **Hero 警告条** `#heroWarning`（`.hero-warning`，`role="alert"`，默认 `hidden`）：HTML/CSS 已定义，但 `design.js` 从未写入。品牌规范要求「当前配置有歧义、读取失败、待恢复警告时保留原文含义」→ 成品用这条警告在主视觉卡片内展示真实告警原文（位于 eyebrow 下方、hero-grid 上方），不可静默吞掉。
- **Key 检测更多终态**：原型计时器只产出 `usable` 与 `cancelled`；`renderCheckLine()` 已为 `rateLimited / serverError / timeout / networkError / protocolError` 预置 `warning` 色调，其余未知非可用状态落 `danger`。成品摘要文字由后端给，容器/色调按 §4.6。
- **模型拉取 `empty`（0 个模型）**：`finishFetch()` 已写 `warning` 分支文案，但原型模拟不触发；成品接口返回空列表时必须走该分支且不覆盖手工输入。
- **刷新 / 应用 / 撤销 / 保存**：原型是同步内存操作，因此只画了禁用态与结果 toast，没有定义按钮 loading 字样或转圈。真实后端若是异步，建议沿用现有禁用态（opacity .42、not-allowed）并在等待期间锁定相应按钮，文案暂沿用原名（是否加 spinner 由设计负责人另定，见 §4.9 备注）。

### 0.4 一屏一个焦点 / 一个实心主按钮（视觉铁律）

- 主界面唯一深色块是当前配置卡（深烘 Espresso 渐变），唯一 `--accent` 实心按钮是「应用所选模型到 Claude」；编辑页唯一实心主按钮是「保存供应商」，深色块是编辑页 hero。其余按钮一律描边 / 柔和 / 幽灵。
- 暖色 `--surface-warm` 表示选中，不用蓝、不用边框轰炸；危险只用于删除确认与错误文本；不引入合约外的色相、渐变按钮、玻璃拟态、emoji。

---

## 1. 设计 Token

### 1.1 颜色（`:root` 合约，原样保留）

| Token | 值 | OKLch（设计稿标注，参考） | 角色 / 使用位置 |
| --- | --- | --- | --- |
| `--bg` | `#fbf6ee` | `oklch(97.48% 0.0119 79.8)` | 奶油底色；页面底、头像底、id-chip、copy-btn、inline-tag |
| `--surface` | `#fffdf8` | `oklch(99.42% 0.0069 88.6)` | 温白工作面、卡片/输入框/描边按钮底、深色块上的主文字 |
| `--surface-warm` | `#f1e3cf` | — | 选中底、悬停底、模态图标底、toast 图标色 |
| `--fg` | `#201914` | `oklch(22.01% 0.0147 57.4)` | 深烘 Espresso：主文字、选中头像/勾选底、toast 底、modal 遮罩基色 |
| `--fg-2` | `#4c4037` | — | 暖底/白底上次级文字、幽灵/柔和按钮文字、收藏 key-hint |
| `--muted` | `#7a6d63` | `oklch(54.39% 0.0224 59.9)` | 三级说明、占位符、计数、图标弱化、默认圆点 |
| `--meta` | `#9b5b32` | — | 合约保留；本稿**未直接引用**（等值于 `--accent`） |
| `--border` | `#ded2c3` | `oklch(86.94% 0.0243 73.6)` | 发丝线、输入框轮廓、选中行边框、滚动条滑块 |
| `--border-soft` | `#eee4d7` | — | 面板/分栏/页脚/hint 卡片/标签浅描边 |
| `--accent` | `#9b5b32` | `oklch(53.59% 0.1008 51.7)` | 赤陶棕：唯一主按钮、品牌标、焦点轮廓、tone-info 基色 |
| `--accent-on` | `#ffffff` | — | 主按钮/品牌标/危险按钮上的文字 |
| `--accent-hover` | `color-mix(in oklab, var(--accent), black 8%)` | → 约 `#8a512c` | 主按钮 hover 底 |
| `--accent-active` | `color-mix(in oklab, var(--accent), black 14%)` | → 约 `#7e4927` | 主按钮 active 底 |
| `--success` | `#4f8a4f` | — | 成功状态圆点、tone-success 基色、已复制基色 |
| `--warn` | `#c9822f` | — | 警告圆点、tone-warning 基色、hero 警告边框基色 |
| `--danger` | `#b33a3a` | — | 危险圆点、tone-danger、确认删除按钮、危险图标 |

### 1.2 字体与排版 Token

| Token | 值 | 本稿实际用途 |
| --- | --- | --- |
| `--font-display` | `Georgia, "Times New Roman", serif` | 仅主模型的巨号衬线名（`#currentHeading`）；中文标题不用它 |
| `--font-body` | `Inter, system-ui, sans-serif` | 全局正文、中文标题与按钮 |
| `--font-mono` | `"SF Mono", ui-monospace, Menlo, monospace` | Base URL/认证 Key 值、槽位键值、模型 ID、计数、供应商 ID chip、输入 URL/Key/模型列表、章节编号、掩码 |
| `--text-xs` … `--text-4xl` | `12 / 14 / 17 / 20 / 28 / 42 / 64 / 88 px` | 合约比例尺；本稿组件使用逐项显式字号（见各节），这些变量未被直接 `var()` 引用 |
| `--leading-body` / `--leading-tight` | `1.62` / `1` | 合约保留，本稿未直接引用 |
| `--tracking-display` | `-0.025em` | `.hero-model` 字距（1440 下 ≈ -1.278px） |

### 1.3 圆角、阴影、焦点环、动效、栅格等

| Token | 值 | 使用位置 |
| --- | --- | --- |
| `--radius-sm` | `10px` | skip-link、`.btn-small`（编辑/删除）、copy-btn、toast-close |
| `--radius-md` | `16px` | 按钮、toast、品牌标、供应商行、fetch-aside |
| `--radius-lg` | `24px` | hero 卡、工作台、editor-card、modal |
| `--radius-pill` | `9999px` | 会话徽标、readonly-pill、id-chip |
| `--elev-flat` / `--elev-ring` | `none` / `0 0 0 1px var(--border)` | 合约保留，未引用 |
| `--elev-raised` | `0 20px 52px rgba(32, 25, 20, 0.12)` | hero 卡、toast、modal |
| `--focus-ring` | `0 0 0 4px rgba(155, 91, 50, 0.24)` | 输入框/下拉/文本域聚焦时的外发光 |
| `--motion-fast` | `150ms` | 按钮、行、输入框过渡时长 |
| `--motion-base` | `240ms` | toast 进入动画时长 |
| `--ease-standard` | `cubic-bezier(0.2, 0, 0, 1)` | 上述过渡/动画曲线 |
| `--container-max` | `1180px` | `.app` 最大宽度 |
| `--section-y-desktop/tablet/phone` | `112 / 80 / 56px` | 合约保留，未引用 |
| `--space-1…12` | `4, 8, 12, 16, 20, 24, 32, 48px` | 合约比例尺，本稿未直接引用 |
| `--container-gutter-desktop/tablet/phone` | `36 / 24 / 16px` | 合约保留，未直接引用（响应式用显式宽度，见 §2.10） |

本稿自行写死的常用圆角：`12px`（头像、hero-warning）、`13px`（模型行、输入/下拉/文本域）、`13px→14px`（modal-icon 14px、copy 10px）、`6px`（inline-tag）、`50%`（圆点/圆环）；主模型描边态不额外引入颜色。

### 1.4 派生色（浏览器实测解析值）

> 下表 sRGB 值为 Chrome 159 对设计稿 `color-mix()` 求值后换算的近似（±1/255 舍入）；**设计真源是所列 CSS 表达式**。`--surface`=#fffdf8，深色块上的白色实际上是暖白 surface。

#### A. 通用交互与强调色

| 语义 | CSS 表达式 | 解析结果（sRGB / alpha） |
| --- | --- | --- |
| 主按钮 hover | `color-mix(in oklab, var(--accent), black 8%)` | `#8a512c` |
| 主按钮 active | `color-mix(in oklab, var(--accent), black 14%)` | `#7e4927` |
| 主按钮阴影 | `0 12px 24px -14px color-mix(in srgb, var(--accent) 90%, transparent)` | `rgba(155,91,50,.90) 0 12px 24px -14px` |
| 品牌标阴影 | `0 10px 22px -12px color-mix(in oklab, var(--accent) 82%, transparent)` | `rgba(155,91,50,.82) 0 10px 22px -12px` |
| 文字选区 | `background: color-mix(in oklab, var(--surface-warm) 75%, var(--accent)); color: var(--fg)` | 底 `#dcc0a7`，字 `#201914` |
| 描边按钮边框 | `color-mix(in oklab, var(--border), var(--fg) 22%)` | `#b0a598` |
| 描边按钮 hover 边框 | `color-mix(in oklab, var(--border), var(--fg) 36%)` | `#93897e` |
| 幽灵按钮 hover 底 | `color-mix(in oklab, var(--surface-warm) 72%, transparent)` | `rgba(241,227,207,.72)` |
| 柔和按钮底 | `color-mix(in oklab, var(--surface-warm) 58%, var(--surface))` | `#f7eee0` |
| 危险按钮 hover 底/边 | `color-mix(in oklab, var(--danger), black 8%)` | `#a03333` |
| 行 hover 底（供应商/模型） | `color-mix(in oklab, var(--surface-warm) 55%, var(--surface))` | `#f7efe1` |
| 工作台/编辑器卡片阴影 | `0 26px 60px -42px color-mix(in srgb, var(--fg) 36%, transparent)` | `rgba(32,25,20,.36) 0 26px 60px -42px` |

#### B. 页面底、hero 主视觉与编辑页 hero

| 语义 | 表达式 / 值 | 解析 |
| --- | --- | --- |
| 页面底 | `radial-gradient(1000px 460px at 84% -160px, color-mix(in oklab, var(--surface-warm) 72%, transparent), transparent 68%), var(--bg)` | 尺寸 1000×460、中心 (84%, -160px)；首停 `rgba(241,227,207,.72)` → 68% 处透明；基底 `#fbf6ee`。实测左上/中下区域即奶油底 |
| 当前配置卡渐变 | `radial-gradient(120% 190% at 92% -35%, color-mix(in oklab, var(--accent) 62%, var(--fg)) 0%, color-mix(in oklab, var(--accent) 22%, var(--fg)) 34%, var(--fg) 64%)` | 0% `#694127`；34% `#39271b`；64% `#201914` |
| 当前配置卡右上光环 `::before` | `right:-128px; top:-188px; width:430px; height:430px; border-radius:50%; border:1px solid color-mix(in srgb, var(--surface) 13%, transparent)`；`box-shadow: 0 0 0 34px …surface 4%, 0 0 0 35px …surface 9%, 0 0 0 72px …surface 3%, 0 0 0 73px …surface 7%`（均 transparent 混合） | 细环 `rgba(255,253,248,.13)`；四圈 `rgba(255,253,248,.04/.09/.03/.07)`，半径偏移 34/35/72/73px；`pointer-events:none`，位于卡片内容之下 |
| 编辑页 hero 渐变 | `radial-gradient(120% 210% at 92% -35%, color-mix(in oklab, var(--accent) 56%, var(--fg)) 0%, color-mix(in oklab, var(--accent) 20%, var(--fg)) 36%, var(--fg) 64%)` | 0% `#623d26`；36% `#36251b`；64% `#201914` |
| 编辑页 hero 光环 `::before` | `right:-110px; top:-190px; width:390px; height:390px; border:1px solid color-mix(in srgb, var(--surface) 12%, transparent)`；`box-shadow: 0 0 0 32px …surface 4%, 0 0 0 33px …surface 8%` | 细环 `rgba(255,253,248,.12)`；两圈 `.04/.08`，偏移 32/33px |
| eyebrow 短横线（主/编辑） | `::before` 18×1.5px、圆角 2px、`color-mix(in srgb, var(--surface) 58%, transparent)` | `rgba(255,253,248,.58)` |

hero / editor-hero 深色底上的暖白 surface 透明度一览：

| 元素 | 颜色 |
| --- | --- |
| hero eyebrow 文本 | surface 88% → `rgba(255,253,248,.88)`；字重 650 |
| readonly-pill（只读 / 资料编辑） | 字 surface 80%、`1px solid` surface 24%；透明底 |
| 主模型标签 `.hero-model-label` | surface 68% |
| `.hero-info` 左分隔线 | surface 15% |
| `.hero-field > span`（Base URL / 认证 Key 标签） | surface 66%，字重 500 |
| `.hero-field code` / `.hero-model` / `.slot-value` | 实色 surface `#fffdf8` |
| 可选槽位顶部分隔线 | surface 13% |
| 槽位标题 strong / small | surface 90% / 62% |
| `.slot-key` / `.slot-value` | surface 65% / 实色 surface |
| editor-lead | surface 78% |
| hero-warning（未驱动） | 文字 surface；边框 `color-mix(in oklab, var(--warn) 46%, transparent)`=`rgba(201,130,47,.46)`；底 `color-mix(in srgb, var(--warn) 16%, var(--fg))`=`#3b2a18`；圆角 12px |

#### C. 会话徽标（`.session-badge`）

| 状态 `data-tone` | 文本/徽标色 | 边框色 | 背景色 | 8×8 圆点 | 圆点外圈 `box-shadow` |
| --- | --- | --- | --- | --- | --- |
| 基座（无 tone） | `--fg-2` `#4c4037` | `--border-soft` `#eee4d7` | `color-mix(in oklab, surface 82%, transparent)` ≈ `rgba(255,253,248,.82)` | `--muted` `#7a6d63` | 无 |
| `success`（会话空闲） | 基座 `#4c4037` | `#eee4d7` | `rgba(255,253,248,.82)` | `--success` `#4f8a4f` | `0 0 0 4px color-mix(in srgb, success 16%, transparent)` = `rgba(79,138,79,.16)` |
| `danger`（会话忙碌） | `color-mix(in oklab, danger, fg 30%)` → `#84322e` | `color-mix(in oklab, danger 24%, border-soft)` → `#e4bcb0` | `color-mix(in srgb, danger 6%, surface)` → `#faf1ed` | `--danger` `#b33a3a` | `0 0 0 4px rgba(179,58,58,.16)` |
| `warning`（状态待确认） | `color-mix(in oklab, warn, fg 42%)` → `#7c5327` | `color-mix(in oklab, warn 28%, border-soft)` → `#e5c9ab` | `color-mix(in srgb, warn 7%, surface)` → `#fbf4ea` | `--warn` `#c9822f` | `0 0 0 4px color-mix(in srgb, warn 18%, transparent)` = `rgba(201,130,47,.18)` |

#### D. 状态带与编辑页反馈的文本/图标混合色（保证浅底可读）

| 类 / 位置 | 文本表达式 → sRGB | 图标表达式 → sRGB |
| --- | --- | --- |
| `.tone-success`（通用） | `color-mix(in oklab, var(--success), var(--fg) 34%)` → `#41613a` | `.status-line .icon.tone-success`: `…success, fg 22%` → `#466f41` |
| `.tone-danger` | `…danger, fg 26%` → `#8a3330` | `.icon.tone-danger`: `var(--danger)` → `#b33a3a` |
| `.tone-warning` | `…warn, fg 42%` → `#7c5327` | `.icon.tone-warning`: `…warn, fg 20%` → `#a46b2c` |
| `.tone-info` | `…accent, fg 24%` → `#7b4a2b` | `.icon.tone-info`: `var(--accent)` → `#9b5b32` |
| `.fetch-status.tone-success` | `…success, fg 38%` → `#3f5c38` | 同文本色（图标继承） |
| `.fetch-status.tone-danger` | `…danger, fg 26%` → `#8a3330` | 同文本色 |
| `.fetch-status.tone-warning` | `…warn, fg 44%` → `#795127` | 同文本色 |
| `.fetch-status.tone-info` / `tone-neutral` | `var(--fg-2)` → `#4c4037` | `#4c4037` |
| `.edit-error` | `…danger, fg 24%` → `#8d3431` | 继承 |
| `.copy-btn.is-copied` | 字 `…success, fg 34%` → `#41613a` | 继承；边 `color-mix(in oklab, success 30%, border-soft)` → `#bec9ad`；底 `color-mix(in srgb, success 8%, surface)` → `#f1f4ea` |

> 注意：`renderCheckLine()` 只给 `#checkText` 加 `.tone-*`，从不给钥匙行图标加色调类；见 §4.6。

#### E. 编辑页控件与模态派生色

| 语义 | 表达式 | 解析 |
| --- | --- | --- |
| 输入框底（`.input/.select/.textarea`） | `color-mix(in oklab, var(--bg) 48%, var(--surface))` | `#fdfaf3` |
| 输入框 hover 边 | `color-mix(in oklab, var(--border), var(--fg) 26%)` | `#a89d90`（实测 oklab；约等） |
| 输入框禁用底 | `color-mix(in oklab, var(--bg) 74%, var(--surface))` | `#fcf8f1`（另有整体 opacity .52） |
| 输入框占位符 | `var(--muted)`，`opacity:1` | `#7a6d63` |
| 复制按钮底/边/字 | `var(--bg)` / `var(--border-soft)` / `var(--fg-2)` | `#fbf6ee` / `#eee4d7` / `#4c4037` |
| 复制按钮 hover | 底 `--surface-warm`、边 `--border`、字 `--fg` | `#f1e3cf` / `#ded2c3` / `#201914` |
| 拉取卡片 `.fetch-aside` 底 | `color-mix(in oklab, var(--surface-warm) 48%, var(--surface))` | `#f8f0e4`，边 `--border-soft` |
| 拉取按钮常态底 | `.fetch-aside .btn { background: var(--surface) }` | `#fffdf8` |
| 拉取按钮忙碌 `.is-active` 底 | `color-mix(in oklab, var(--surface-warm) 72%, var(--surface))` | `#f5eada` |
| 底部操作条 / 编辑页 footer 底 | `color-mix(in oklab, var(--bg) 72%, var(--surface))` | `#fcf8f1` |
| 说明文字 `.editor-note` / `.aside-caption` | `--muted` / `--fg-2` | `#7a6d63` / `#4c4037` |
| 模态图标（普通） | 底 `--surface-warm` `#f1e3cf`，色 `--fg-2` `#4c4037` |  |
| 模态图标（`.is-danger`） | 底 `color-mix(in srgb, var(--danger) 9%, var(--surface))`，色 `var(--danger)` | `#f8ebe7` / `#b33a3a` |
| 模态遮罩 `dialog.modal::backdrop` | `color-mix(in srgb, var(--fg) 52%, transparent)` + `backdrop-filter: blur(3px)` | `rgba(32,25,20,.52)` + 3px 模糊 |
| toast 图标色 | `var(--surface-warm)` | `#f1e3cf` |
| toast 关闭钮 | 字 `color-mix(in srgb, var(--surface) 72%, transparent)`；hover 底 `…surface 12%, transparent` 字 `--surface`；`:focus-visible` outline-color `--surface-warm` | `rgba(255,253,248,.72)`；hover `rgba(255,253,248,.12)` |
| 加载环 `.spin` | `border:2px solid color-mix(in oklab, currentColor, transparent 68%); border-top-color: currentColor` | 环为当前文字色 32% 透明度，缺口顶边为纯 currentColor；在 `.btn-soft` 中 currentColor=fg-2，在拉取按钮中=fg |

#### F. 按钮禁用态颜色

- `.btn:disabled, .provider-row:disabled, .model-row:disabled { opacity:.42; cursor:not-allowed; box-shadow:none }`：整枚控件（底、边、字、图标）以 42% 合成到背后表面，并去掉一切阴影（含主按钮投影）。禁用不改写原底色。
- 实测（计算样式仍是原声明色 + opacity .42）：主按钮底 `#9b5b32`、字 `#fff`；描边按钮底 `#fffdf8`、字 `#201914`、边 `#b0a598`；柔和按钮底 `#f7eee0`、字 `#4c4037`；幽灵按钮透明底、字 `#4c4037`；列表行文字/头像/勾选同样整体淡至 42%。
- 合成后的目视近似（供像素比对）：主按钮禁用坐在操作条 `#fcf8f1` 上 → 底约 `#d3b6a1`、字约 `#fdfbf7`；描边禁用同背景 → 底约 `#fdfaf4`、字约 `#a09a94`；柔和按钮禁用坐在工作台 `#fffdf8` 上 → 底约 `#fcf7ee`、字约 `#b4aea7`；危险按钮禁用坐在 surface 上 → 底约 `#dfaba8`、字约 `#fffefb`。

## 2. 主界面几何（1440 × 1000 视口，DPR 1）

### 2.1 全局与纵向骨架

- `html/body`：`body { margin:0; min-height:100vh; color:var(--fg); font-family:var(--font-body); font-size:15px; line-height:1.55; background: 径向暖光 + var(--bg); -webkit-font-smoothing:antialiased }`。实测 body 背景图 `radial-gradient(1000px 460px at 84% -160px, rgba(241,227,207,.72), rgba(0,0,0,0) 68%)`，底色 `#fbf6ee`。
- `button,input,select,textarea { font:inherit; color:inherit }`；`button{cursor:pointer}`；`button:disabled{cursor:not-allowed}`；`[hidden]{display:none!important}`。
- 图标 `.icon`：`width:18px;height:18px;flex:0 0 auto;fill:none;stroke:currentColor;stroke-width:1.8;stroke-linecap:round;stroke-linejoin:round`；SVG sprite 共 20 个符号见附录 A。
- `::selection` 背景 `#dcc0a7`、文字 `#201914`。
- `.skip-link`：绝对定位 `left:16px; top:-64px; z-index:100`，padding `10px 16px`，圆角10，底 `--fg`，字 `--surface`，无下划线，文本「跳到主要内容」；`:focus` 时 `top:12px`（出现在左上角）。实际尺寸约 122×43.25。
- `.app`：`width:min(calc(100% - 72px), 1180px); margin:0 auto; padding:18px 0 20px`。1440 下 x=130、w=1180、y=0；主页面整体高 858.8（底 858.8），文档 `scrollHeight=1000`，**无纵向滚动条**。

| 区域 | 视口盒 (x, y, w×h) | 关键外边距 / 边框 | 说明 |
| --- | --- | --- | --- |
| `.app` | (130, 0, 1180×858.8) | padding 18 0 20 | 左右各留 130，内容列 1180 |
| `.topbar` | (130, 18, 1180×44) | margin-bottom 16；min-height 44 | 品牌在左，徽标+刷新在右 |
| `.current-card` | (130, 78, 1180×226.78) | margin-bottom 18；radius 24 | 深烘 hero；min-height 214 |
| `.workbench` | (130, 322.78, 1180×516.02) | radius 24；border 1px `--border-soft` | 温白工作台，底 838.8 |
| └ `.wb-head` | (131, 323.78, 1178×76.14) | padding 15 24 14 28 | 标题组 + 新增按钮 |
| └ `.wb-grid` | (131, 399.92, 1178×342.75) | border-top 1px `--border-soft` | 三栏：286 / 318 / 574 |
| └ `.command-deck` | (131, 742.67, 1178×95.13) | padding 14 24 14 28；border-top 1 | 状态带 + 三按钮 |

### 2.2 顶栏 `.topbar`

- 盒模型：`display:flex; align-items:center; justify-content:space-between; gap:20px; min-height:44px; margin-bottom:16px`；实测 y=18..62。
- 品牌组 `.brand`：`display:flex; align-items:center; gap:13px; min-width:0`；x=130、w≈225.33。
  - `.brand-mark` 44×44，x=130 y=18；`display:grid;place-items:center;border-radius:16px;background:var(--accent);color:#fff`；投影 `0 10px 22px -12px rgba(155,91,50,.82)`。内嵌 24×24 品牌标（x140 y28）：`viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.9" stroke-linecap="round"`，三条横线 `M4 7h16 M4 12h16 M4 17h16`，三枚实心圆点 `circle(9,7) r2.2`、`circle(15,12) r2.2`、`circle(10,17) r2.2`（`fill=currentColor; stroke=none`）。
  - 文本容器距品牌标 13px → x=187。`.brand-name`（`p`，margin 0）：文本「Claude 模型切换器」，19px / 1.25（23.75px）/ 700 / `letter-spacing:.01em`（0.19px）/ `--fg`；y≈19.08..42.83。`.brand-sub`：`margin-top:2px`，11.5px / 1.4（16.09px）/ 400 / `letter-spacing:.12em`（1.38px）/ `--muted`；y≈44.83..60.92。**副标题在原型里是「交互原型 · 演示数据」，见 §0.2 必须替换。**
- 右侧 `.topbar-actions`：`display:flex;align-items:center;gap:10px`；实测 x=1056.53..1310、h=44。
  - `.session-badge`：`inline-flex;align-items:center;gap:9px;height:44px;padding:0 16px;border-radius:9999px;border:1px solid var(--border-soft);background:rgba(255,253,248,.82);color:var(--fg-2);font-size:13px;font-weight:600;white-space:nowrap`。文字 line-height 继承 1.55→20.15px。默认 success 态实测盒 (1056.53, 18, 155.47×44)；内圆点 8×8 位于 x1073.53 y36；文字 x1090.53 w104.47。三态配色见 §1.4-C，文案见 §4.2。`role="status" aria-live="polite"`。
  - `#refreshBtn`：`.btn.btn-outline`，实测 (1222, 18, 88×44)，与徽标间距 10。内容 `[i-refresh 18×18] + 8px gap + 「刷新」`；字 14px/1/650，底 `--surface` `#fffdf8`，边 1px `#b0a598`，字 `--fg`，圆角16，padding 0 16。`title="刷新（重新检测）"`。检测中：disabled + `.is-busy`（隐藏 icon）→宽缩为 62，opacity .42，不可点。

### 2.3 当前 Claude 配置卡 `.current-card`（深烘主视觉）

- 盒：`position:relative; isolation:isolate; overflow:hidden; border-radius:24px; padding:22px 32px 20px; min-height:214px; margin-bottom:18px; color:var(--surface); background: 见§1.4-B 的 hero 渐变; box-shadow:var(--elev-raised)`。实测 (130,78,1180×226.78)，内容宽 1180−64=1116，x=162..1278。`::before` 光环见 §1.4-B，`z-index:0`；所有直接子元素 `position:relative;z-index:1`，`pointer-events:none`（仅光环）。
- `.hero-eyebrow`（`p`）：`display:flex;align-items:center;gap:10px;margin:0 0 12px;font-size:12.5px;font-weight:650;line-height:1.4;letter-spacing:.1em;color:rgba(255,253,248,.88)`；实测 (162,100,1116×22.5)。`::before` 短横线 18×1.5、圆角2、`rgba(255,253,248,.58)`。文本「当前 Claude 配置」。内置 `.readonly-pill`：文本「只读」，`margin-left:2px;padding:2px 9px;border:1px solid rgba(255,253,248,.24);border-radius:9999px;color:rgba(255,253,248,.80);font-size:11px;font-weight:500;letter-spacing:.08em;line-height:1.5`，实测 (317.47,100,43.77×22.5)。
- `#heroWarning.hero-warning`（默认 hidden，未驱动）：`display:flex;align-items:flex-start;gap:8px;margin-bottom:12px;padding:9px 12px;border-radius:12px;border:1px solid rgba(201,130,47,.46);background:#3b2a18;color:var(--surface);font-size:13px;line-height:1.5`；图标 `.icon` 18×18 `margin-top:1px`；正文在 `#heroWarningText`（`span`）。出现时把下方 hero-grid/槽位整体下推自身高度+12px。
- `.hero-grid`：`display:grid; grid-template-columns:minmax(0,1.08fr) minmax(0,.92fr); gap:36px; align-items:end`；实测 (162,134.5,1116×84.28)，两列 583.19 / 496.81。
  - 左 `.hero-lead`：实测 (162,145.86,583.19×72.92)，底对齐 grid 底 218.78。
    - `.hero-model-label`（`span`，block）：`margin-bottom:2px;font-size:11.5px;line-height:1.5;font-weight:400;letter-spacing:.12em;color:rgba(255,253,248,.68)`；文本「主模型」；实测 (162,145.86,583.19×17.25)。
    - `h1.hero-model#currentHeading`：`margin:0;font-family:Georgia,"Times New Roman",serif;font-size:clamp(38px,3.55vw,52px);font-weight:400;line-height:1.05;letter-spacing:-.025em;color:#fffdf8;overflow-wrap:anywhere`。**1440 下字号 = 3.55vw = 51.12px，行高 53.676px，字距 -1.278px**，实测 (162,165.11,583.19×53.67)。这是全页唯一巨号衬线字；中文/空态「未设置」同样落此样式（中文由 Georgia 回退字体显示）。
  - 右 `.hero-info`：`display:flex;flex-direction:column;gap:8px;padding-left:28px;padding-bottom:1px;border-left:1px solid rgba(255,253,248,.15)`；实测盒 (781.19,134.5,496.81×84.28)，内容区 x=810.19..1278（宽 467.81）。内部两枚 `.hero-field`，各高 37.64，上下间距 8：
    - 标签 `.hero-field > span`：`display:block;margin-bottom:1px;font-size:11px;font-weight:500;line-height:1.5;letter-spacing:.1em;color:rgba(255,253,248,.66)`；文本固定「Base URL」「认证 Key」。
    - 值 `.hero-field code`：`display:block;font-family:"SF Mono",ui-monospace,Menlo,monospace;font-size:13px;font-weight:400;line-height:1.55;color:#fffdf8;overflow-wrap:anywhere`。字段1 标签 y134.5..151、值 y152..172.14；字段2（认证 Key）标签 y180.14..196.64、值 y197.64..217.78。
- `.hero-slots`（可选槽位，容器 `#heroSlots`，无槽位时整个 `hidden`）：`display:grid;grid-template-columns:188px minmax(0,1fr);gap:16px;align-items:start;margin-top:16px;padding-top:12px;border-top:1px solid rgba(255,253,248,.13)`；实测盒 (162,234.78,1116×50)。左 `.slots-heading` 宽188：`strong`「可选槽位」12.5px/1.5/600、`rgba(255,253,248,.90)`；`small`「已设置才同步替换」`display:block;margin-top:1px`，11.5px/1.5/400、`rgba(255,253,248,.62)`。右 `.slots-grid` 实测 (366,247.78,912×35.64)：`display:grid;grid-template-columns:repeat(auto-fit,minmax(205px,1fr));gap:10px 24px;min-width:0`；3 槽位时每列宽 288，x=366 / 678 / 990。每个 `.slot`：`.slot-key` block、等宽 10.5px / 1.55 / 400 / `letter-spacing:.01em`（0.105px）/ `rgba(255,253,248,.65)`；`.slot-value` block、等宽 12.5px / 1.55 / 400 / `#fffdf8`；两者 `overflow-wrap:anywhere`。示例键：`ANTHROPIC_DEFAULT_OPUS_MODEL`、`ANTHROPIC_DEFAULT_SONNET_MODEL`、`CLAUDE_CODE_SUBAGENT_MODEL`。槽位多时自动换行，行距 10、列距 24。
- 卡片实高随内容变化：默认演示数据为 226.78px（padding 22+20+内容 184.78）。空态（主模型/地址/认证均为未设置、无槽位）时 `.hero-grid` 仍保留两列骨架，槽位容器隐藏；卡片高度由内容决定，不小于 214px。**hero 为只读展示，无输入控件、无 hover 态。**

### 2.4 工作台头部 `.wb-head`

- 盒：`display:flex;align-items:center;justify-content:space-between;gap:16px;padding:15px 24px 14px 28px`；实测 (131,323.78,1178×76.14)，内容 x159..1285。
- 左侧标题组（宽 ≈267.89）：
  - `h2#workbenchHeading`「供应商与模型」：`margin:0;font-size:19px;font-weight:700;line-height:1.35;letter-spacing:.005em;color:var(--fg)`；实测 y338.78..364.42、行高25.65、字距0.095。
  - `p`「选择供应商与模型，再检测或应用到 Claude。」：`margin:2px 0 0;font-size:13px;font-weight:400;line-height:1.5;color:var(--muted)`；实测 y366.42..385.92。
- `#addProviderBtn`：`.btn.btn-soft`，实测 (1155, 340.34, 130×44)。内容 `[i-plus 18] + 8px + 「新增供应商」`；14px/1/650，`padding:0 16px`，圆角16，底 `#f7eee0`，边 1px `#eee4d7`，字 `--fg-2`。检测中禁用（opacity .42）。

### 2.5 工作台三栏 `.wb-grid`

- 盒：`display:grid; grid-template-columns:286px 318px minmax(0,1fr); border-top:1px solid var(--border-soft)`；实测 (131,399.92,1178×342.75)，顶边线占据 y399.92..400.92。三栏等高于 341.75（由供应商栏内容决定）。第 2、3 栏 `.column + .column { border-left:1px solid var(--border-soft) }`，竖线分别落在 x=417、x=735。
- `.column`：`min-width:0;display:flex;flex-direction:column;padding:17px 24px 16px`。

| 栏 | 盒 (x, y, w×h) | padding | 内容区 (x..right, 宽) | 顶边线/左分隔线 |
| --- | --- | --- | --- | --- |
| 供应商 `.providers-col` | (131, 400.92, 286×341.75) | 上17 右24 下16 左28 | x159..393，宽234 | 无左线 |
| 模型 `.models-col` | (417, 400.92, 318×341.75) | 17 24 16 24 | x442..711，宽269 | 左线 x417 |
| 连接档案 `.details-col` | (735, 400.92, 574×341.75) | 17 28 16 24 | x760..1281，宽521 | 左线 x735 |

#### 2.5.1 列头 `.col-head`（三栏共用）

- `display:flex;align-items:center;justify-content:space-between;gap:12px;min-height:22px;margin-bottom:10px`。设计稿中 `h3.col-title` 保留浏览器默认上下 margin 12.5px，因此列头实测高 **43.75px**、y=417.92..461.67；再加 margin-bottom 10px，列表首行顶从 y=471.67 开始（列表容器因 padding2/margin−2 盒顶在 469.67）。原生实现请保留 43.75px 的列头占位与 10px 下间距，保证三栏首行对齐。
- `.col-title`：`margin:12.5px 0;font-size:12.5px;font-weight:700;line-height:1.5;letter-spacing:.07em;color:var(--fg-2)`；文本依次「供应商列表」「模型列表」「连接档案」，实测 y430.42..449.17。
- `.col-count`：等宽 `font-size:11.5px;line-height:1.5;color:var(--muted);white-space:nowrap`；内容 `${n} 家` / `${n} 个` 或 `—`；实测 x370..393（右对齐）、y431.17。
- 第三栏 `.readonly-tag`：`display:inline-flex;align-items:center;gap:5px;font-size:11.5px;font-weight:500;letter-spacing:.03em;color:var(--muted)`；`[i-lock 13×13]` + 「只读」；实测 (1239.3,430.89,41.7×17.81)。

#### 2.5.2 供应商栏：列表、行、头像、勾选、底部操作

- `.provider-list`（`#providerList`，`role="listbox" aria-label="供应商列表"`）：`display:flex;flex-direction:column;gap:6px;min-height:0;overflow-y:auto;padding:2px;margin:-2px;scrollbar-width:thin;scrollbar-color:var(--border) transparent;flex:1 0 auto;max-height:204px`。3 条时实测盒 (157,469.67,238×196)，首行顶 y471.67；超过 3 条（4×60+3×6+4=262>204）在列表内滚动，最多显示约 3.2 行；**不撑高工作台**。padding2/margin−2 用于避免焦点环被滚动容器裁切。
- `.provider-row`（`button role="option"`）：`appearance:none;width:100%;min-height:60px;display:flex;align-items:center;gap:11px;padding:9px 11px;border:1px solid transparent;border-radius:16px;background:transparent;color:var(--fg);text-align:left`；实测行宽 234、高 60；三条 y=471.67 / 537.67 / 603.67（行距 6）。内部由左至右：
  1. `.provider-avatar` 36×36（首行 x171 y483.67）：`display:grid;place-items:center;flex:0 0 auto;border-radius:12px;border:1px solid var(--border-soft);background:var(--bg);color:var(--fg-2);font-size:13.5px;font-weight:700;line-height:1`。**未选中**：底 `#fbf6ee`、边 `#eee4d7`、字 `#4c4037`；**选中**：底 `--fg` `#201914`、边 `--fg`、字 `--surface` `#fffdf8`。
  2. `.provider-body`（`flex:1 1 auto;min-width:0`，实测 x218..350 宽132）：`.provider-name` block，14.5px / 1.4（20.3px）/ 650 / `--fg`，`overflow-wrap:anywhere`；`.provider-meta` block，`margin-top:1px`，11.5px / 1.45（16.675px）/ 400 / `--muted`，内容 `${models.length} 个模型`。行 hover 或选中时 meta 改 `--fg-2`。
  3. `.row-check` 20×20（首行 x361 y491.67）：`display:grid;place-items:center;flex:0 0 auto;border-radius:50%;border:1.5px solid var(--border);color:transparent`。未选中：空心圆、边框 `--border`、内部 `#i-check` 12×12 透明不可见；行 hover 时边框 `--muted`。选中：底 `--fg`、边 `--fg`、字 `--surface`（白色勾可见）；`.row-check .icon { width:12px;height:12px;stroke-width:2.4 }`。注：Chrome 在 DPR1 把 1.5px 边框折算显示为 1px；设计值为 1.5px，原生可按 1.5px 绘制。
- 列表为空（无供应商）：`#providerList` 内渲染 `.empty-state`，样式见 §2.5.4。
- `.library-actions`：`display:flex;align-items:center;gap:2px;margin-top:10px;padding-top:8px;border-top:1px solid var(--border-soft)`；实测 (159,673.67,234×53)。内含：
  - `#editProviderBtn`「编辑」、`#deleteProviderBtn`「删除」：`.btn.btn-ghost.btn-small`，各 70×44，y682.67；编辑 x159..229，删除 x231..301。`min-height:44px;padding:0 10px;border-radius:10px;font-size:13px;font-weight:650;gap:6px;border:1px solid transparent;background:transparent;color:var(--fg-2)`；图标 `[i-pencil]/[i-trash]` 16×16。无供应商或检测中禁用。
  - `.library-hint`：`margin-left:auto;font-size:11px;line-height:1.4;color:var(--muted);white-space:nowrap`，文本「双击可编辑」；实测 x338..393、y696.97（与按钮垂直居中）。≤1120px 时隐藏。

#### 2.5.3 模型栏

- `.model-list`（`#modelList`，`role="listbox" aria-label="所选供应商的模型列表"`）：`display:flex;flex-direction:column;gap:6px;min-height:0;overflow-y:auto;padding:2px;margin:-2px;scrollbar-width:thin;scrollbar-color:var(--border) transparent;max-height:214px`；3 条实测 (440,469.67,273×148)，首行 y471.67；超出时在列表内滚动（214px 上限）。
- `.model-row`（`button role="option"`）：`appearance:none;width:100%;min-height:44px;display:flex;align-items:center;gap:10px;padding:8px 11px;border:1px solid transparent;border-radius:13px;background:transparent;color:var(--fg-2);text-align:left`；实测三条各 269×44，y=471.67 / 521.67 / 571.67。
  - `.model-id`：`flex:1 1 auto;min-width:0;font-family:var(--font-mono);font-size:12.5px;line-height:1.5;letter-spacing:-.01em;overflow-wrap:anywhere`；实测 x454..671、宽217、字距 -0.125px。**颜色继承行**：未选中 `--fg-2`，hover `--fg`，选中 `--fg`。
  - `.row-check`：模型行缩小为 18×18，内部勾 11×11；实测首行 x681 y484.67。选中时同为深底白勾；未选中空心边 `--border`；**模型行 hover 不改勾圈边框**（仍 `--border`）；点击/选中不改变模型名称字重（始终 400，只靠颜色、暖底与勾标记区分）。
  - 行状态：默认透明底、透明边、字 `--fg-2`；hover（非禁用）底 `#f7efe1`、字 `--fg`、边保持透明；选中底 `--surface-warm #f1e3cf`、边 `--border #ded2c3`、字 `--fg`。选中行再次 hover 时因 `.model-row:hover:not(:disabled)` 特异性更高，底色被临时提亮为 `#f7efe1`，选中边框仍保留；移开后回到暖底。

#### 2.5.4 空态 `.empty-state`（两列表共用；连接档案无供应商时也用同款）

- `flex:1 1 auto;display:flex;flex-direction:column;align-items:center;justify-content:center;gap:4px;min-height:132px;padding:16px 8px;text-align:center;color:var(--muted)`。结构 `[.icon 24×24，margin-bottom:4px，color muted] + strong + span`；`strong { font-size:13px;font-weight:650;color:var(--fg-2) }`；`span { font-size:12px;line-height:1.55;color:var(--muted);overflow-wrap:anywhere }`。图标均为 `#i-inbox`。文案见 §4.4。

### 2.6 连接档案（`.details-col` → `#providerDetails`）

- 头部 `.detail-headline`：`display:flex;align-items:flex-start;justify-content:space-between;gap:12px;margin-bottom:12px`；实测 (760,471.67,521×43.14)。
  - 左块：`.detail-label` block「名称」，`margin-bottom:1px;font-size:11px;font-weight:400;line-height:1.5;letter-spacing:.08em;color:var(--muted)`（实测 y471.67..488.17、字距0.88）；`h4.detail-name`：`margin:0;font-size:19px;font-weight:700;line-height:1.35;color:var(--fg);overflow-wrap:anywhere`（实测 y489.17..514.81、宽95、行高25.65）。
  - 右块 `.id-chip`：`flex:0 0 auto;margin-top:2px;padding:3px 10px;border-radius:9999px;background:var(--bg);border:1px solid var(--border-soft);color:var(--fg-2);font-family:var(--font-mono);font-size:11px;line-height:1.5;white-space:nowrap`；文本 `供应商 ID · ${id}`；实测 (1182,473.67,99×24.5)，右贴 1281。
- 字段列表 `dl.detail-list`：`display:grid;grid-template-columns:repeat(2,minmax(0,1fr));gap:10px 22px;margin:0`；实测 (760,526.81,521×188.48)，两列各 249.5，列距 22 → 右列 x=1031.5。`.detail-item { min-width:0 }`；`.detail-item.wide { grid-column:1 / -1 }`。
  - `dt`：`margin-bottom:2px;font-size:11px;font-weight:500;line-height:1.5;letter-spacing:.06em;color:var(--muted)`（行高16.5、字距0.66）。
  - `dd`：`margin:0;font-size:13.5px;font-weight:400;line-height:1.55;color:var(--fg);overflow-wrap:anywhere`（行高20.925）。
  - `dd code`：等宽 `font-size:12px;font-weight:400;line-height:1.6;letter-spacing:-.01em;color:var(--fg);overflow-wrap:anywhere`（行高19.2、字距-0.12，inline）。
  - `.detail-note`：`color:var(--fg-2)`（继承13.5/1.55）。
  - `.inline-tag`：`display:inline-block;margin-left:6px;padding:1px 7px;border-radius:6px;background:var(--bg);border:1px solid var(--border-soft);font-size:11px;font-weight:500;line-height:1.6;color:var(--fg-2);white-space:nowrap`。
- 实测各字段（演示选中「主力工作台」；右列 = 左列 x+271.5）：

| # | 字段（标签原文） | 排布 | 盒位置（dt / dd） | 值内容与空值规则（原型 `renderDetails`） |
| --- | --- | --- | --- | --- |
| 1 | （头部）`名称` | headline 左 | label y471.67..488.17；h4 y489.17..514.81 | `h4.detail-name = p.name`。原型对空名不设回退（直接渲染空串）；真实库名称必填 1–80 字，异常空值建议显示「未设置」。字 19/700/1.35 fg。 |
| 2 | `供应商 ID · {id}`（头部右胶囊） | headline 右 | chip (1182,473.67,99×24.5) | `供应商 ID · ${p.id}`，id 为整数（演示 `1`）；等宽11/1.5 fg-2。 |
| 3 | `Base URL` | wide 第1行 | dt (760,526.81,521×16.5)；dd (760,545.31,521×21.19)；code 行内 | `code = esc(p.base_url)` 原样（演示 `https://api.example.com/anthropic`）。空串原型无回退，建议真实产品空值显示「未设置」。等宽12/1.6 fg，可任意断行。 |
| 4 | `Messages 端点` | wide 第2行 | dt (760,576.5,521×16.5)；dd (760,595,521×21.19) | `code = messagesEndpoint(p.base_url) = base_url.replace(/\/+$/,'') + '/v1/messages'`（仅去末尾斜杠，不改大小写；演示 `https://api.example.com/anthropic/v1/messages`）。空 base 在原型会得到 `/v1/messages`（无回退）；真实 Base URL 必填。等宽12/1.6 fg。 |
| 5 | `认证方式` | 半栏 左列 | dt (760,626.19,249.5×16.5)；dd (760,644.69,249.5×20.92) | `auth === 'bearer'` → `Bearer 认证（AUTH_TOKEN）`；其余 → `API Key 认证（x-api-key）`。普通文本 13.5/1.55 fg。 |
| 6 | `API Key` | 半栏 右列 | dt (1031.5,626.19,249.5×16.5)；dd (1031.5,644.69,249.5×21.19) | `code = maskKey(p.api_key)`：无 Key → `（未设置）`；长度<20 或含控制字符 → `***************`（15 个星号）；否则取前 10 个 Unicode 码点 + `***************`（15 个星号）。演示 `sk-ant-dem***************`。等宽12/1.6 fg。**永不显示明文。** |
| 7 | `模型列表地址` | wide 末行（原型） | dt (760,675.88,521×16.5)；dd (760,694.38,521×20.92) | `p.models_url` 非空 → `code = ${p.models_url}/models` + 紧跟 `span.inline-tag` 文本 `OpenAI 兼容`（margin-left 6px）；为空/null → `span.detail-note` 文本 `未单独设置（沿用主 Base URL 的 /v1/models）`（实测行内文本宽294.05、字距普通、fg-2）。存储的 `models_url` 是去掉末尾 `/models` 与斜杠后的基址；显示时统一追加 `/models`。 |
| 8 | **`模型数`（原型缺失，必须补）** | 建议半栏左列，位于 #6 之后、#7 之前 | 原型无。建议 dt 样式同 #5（11/500/1.5/.06em muted，mb2）；dd 13.5/1.55 fg | 真实值 `p.models.len()` 十进制整数（演示数据为 `3`；无模型显示 `0`）。补齐后 #7 整体下移约 49.7px，列表底约 715.3→765，栏高随行扩至约 391。 |

- `#providerDetails` 总盒 (760,471.67,521×243.63)。无供应商时整块替换为 `.empty-state`（见 §4.4）；有供应商但模型为空时仍显示档案，「模型数」显示 0，模型列表显示空态。

### 2.7 底部操作台 `.command-deck`

- 盒：`display:flex;align-items:center;gap:22px;padding:14px 24px 14px 28px;border-top:1px solid var(--border-soft);background:color-mix(in oklab, var(--bg) 72%, var(--surface))` → 底 `#fcf8f1`；实测 (131,742.67,1178×95.13)，内容区 x159..1285，垂直中心 y796.94。
- 左 `.status-stack`：`flex:1 1 auto;min-width:0;display:flex;flex-direction:column;gap:4px`；实测 (159,757.67,587.73×66.13)。三行 `.status-line`：`display:flex;align-items:flex-start;gap:8px;margin:0;font-size:12.5px;line-height:1.55;color:var(--fg-2)`；每行图标 `.icon` 15×15、`margin-top:2px`、`color:var(--muted)`、`flex:0 0 auto`；文本起点 x=182（159+15+8）。三行 y 与文本：
  1. `#guardLine.status-line.is-primary`：`font-weight:600;color:var(--fg)`；y757.67..777.05；默认演示文本「运行中 Claude 会话：空闲（未检测到正在运行的 Claude 会话）」（宽363.44）。图标 `#i-shield` + `tone-success` → 实测色 `#466f41`。
  2. `#lastSwitchLine.status-line`：y781.05..800.42；默认「上次切换：主力工作台 / claude-sonnet-5-5（2026-12-18 14:32:08）」（宽396.22）；图标 `#i-history`，muted。
  3. `#checkLine.status-line`（`role="status" aria-live="polite"`）：y804.42..823.8；默认「Key 检测：尚未检测。选择供应商与模型后点击“测试所选 Key”。」（宽359.77）；图标 `#i-key`，muted；span `#checkText` 无 tone 类。三行之间各 4px。文本超长自动换行，撑高状态带（deck 随之增高）；实际产品须允许长告警/长端点换行，不截断。
- 右 `.deck-actions`：`flex:0 0 auto;display:flex;align-items:center;gap:8px`；实测 (768.73,767.73,516.27×46)。`.deck-actions .btn { padding-left:14px;padding-right:14px }`、`.deck-actions .btn-primary { min-height:46px;padding-left:20px;padding-right:20px }`。三按钮自左至右：

| 按钮 | 类 | 实测盒 (x,y,w×h) | 内容顺序与样式 |
| --- | --- | --- | --- |
| `#undoBtn`「撤销上次切换」 | `.btn.btn-ghost` | (768.73, 768.73, 140×44) | `[i-undo 18×18] + 8px + 文字`；圆角16，透明底/透明边（1px），color `--fg-2`，14px/1/650，padding 左右14。 |
| `#testBtn`「测试所选 Key」 | `.btn.btn-outline` | (916.73, 768.73, 141.91×44) | `[i-key 18×18] + 8px + 文字`；底 `#fffdf8`、边 1px `#b0a598`、字 `--fg`。检测中见 §4.9（变 `.btn-soft`、隐藏钥匙换 x 图标、宽112）。 |
| `#applyBtn`「应用所选模型到 Claude」 | `.btn.btn-primary` | (1066.64, 767.73, 218.36×46) | 文本（150.36）+ 8px + `[i-arrow 18×18]`（箭头在右）；底 `--accent` `#9b5b32`、边同色、字 `#fff`、圆角16、padding 左右20、min-height46、投影 `rgba(155,91,50,.90) 0 12px 24px -14px`。`#applyLabel` 文本固定。 |

### 2.8 toast（`.toast#toast`）

- 位置：`position:fixed; z-index:60; left:50%; bottom:24px; transform:translateX(-50%)`；宽度 `width:max-content; max-width:min(780px, calc(100vw - 32px))`；居中悬浮在视口底部，位于 `.app` 之后、`<dialog>` 之前；不参与布局，不挤压卡片；打开模态时被顶层遮罩压暗。≤720px 时 bottom:16px。
- 外观：`display:flex;align-items:flex-start;gap:10px;padding:12px 10px 12px 16px;border-radius:16px;background:var(--fg) #201914;color:var(--surface) #fffdf8;box-shadow:var(--elev-raised);font-size:13.5px;line-height:1.6`（行高21.6）。无边框。`role="status" aria-live="polite"`。
- 子项：
  - 图标 `.toast > .icon`：18×18，`margin-top:2px`，color `--surface-warm #f1e3cf`；按 tone 映射 `#use`（见 §4.7）。
  - 文本 `.toast-text`：`flex:1 1 auto;min-width:0;overflow-wrap:anywhere`。
  - 关闭 `#toastClose.toast-close`：44×44、`margin:-10px -4px -10px 0`（实测相对 toast 右上溢出 2px 水平、2px 垂直内缩）、`display:grid;place-items:center;border:none;border-radius:10px;background:transparent;color:rgba(255,253,248,.72)`；内含 `[i-x]` 16×16；hover 底 `rgba(255,253,248,.12)` 字 `#fffdf8`；`aria-label="关闭提示"`。
- 动效：`animation:toastIn var(--motion-base) var(--ease-standard)`（240ms）；`@keyframes toastIn { from{opacity:0;transform:translate(-50%,8px)} to{opacity:1;transform:translate(-50%,0)} }`。每次 `showToast` 重置动画（设 `animation:none` 强制重排再清空）。
- 实测（1440×1000，单行，字体度量相关）：高恒为 **48px**，底 y=976（≥ bottom 24）；信息提示刷新 (479.65,928,480.71×48)，内容文本宽376.7、图标 (495.65,942,18×18)、关闭钮 (910.35,930,44×44)；「已取消 Key 检测。」宽216.19；「Key 可用…」宽445.5；应用成功长句宽681.09（未触及780上限）；422px 左右时文本自动换行增高。短时显示：`tone === 'error' ? 8000ms : 5600ms` 后自动隐藏；新 toast 覆盖旧计时与文本；点关闭或按 Esc 隐藏。on copy feedback 不是 toast，是按钮内「已复制」1600ms。

### 2.9 模态 `dialog.modal#modal`

- 原生 `<dialog>` 顶层居中；`width:min(464px, calc(100vw - 32px)); padding:0; border:1px solid var(--border-soft); border-radius:24px; background:var(--surface) #fffdf8; color:var(--fg); box-shadow:var(--elev-raised)`。打开时 `showModal()`（不支持则退回 `open` 属性）；遮罩 `::backdrop` 为 `rgba(32,25,20,.52)` + `backdrop-filter:blur(3px)`。无关闭叉号；`aria-labelledby="modalTitle" aria-describedby="modalMessage"`；打开后聚焦动作区按钮：优先 `[data-autofocus]`，否则第一个按钮；Esc 由原生 dialog 关闭（删除确认的 `close` 事件按取消处理）。
- 结构 `.modal-inner`：`padding:26px 26px 22px` → 内容宽 410px（实测删除模态：dialog (488,346,464×308)，inner (489,347,462×306) 内边距后内容 x515..925）。
  - `.modal-icon`：44×44，`display:grid;place-items:center;margin-bottom:14px;border-radius:14px;background:var(--surface-warm);color:var(--fg-2)`；内部 `.icon` **21×21**。删除确认 `.modal.is-danger .modal-icon` 底 `#f8ebe7`、字 `--danger #b33a3a`，图标 `#i-trash`；其他提示图标 `#i-alert`、暖底 `#f1e3cf` 字 `#4c4037`。实测删除模态图标 (515,373,44×44)。
  - `h2.modal-title#modalTitle`：`margin:0 0 8px;font-size:20px;font-weight:700;line-height:1.4;color:var(--fg);overflow-wrap:anywhere`；行高28；实测删除模态 (515,431,410×28)。
  - `p.modal-message#modalMessage`：`margin:0;white-space:pre-line;font-size:14px;font-weight:400;line-height:1.75;color:var(--fg-2);overflow-wrap:anywhere`；行高24.5，`\n` 生效、空行成段；实测删除模态 (515,467,410×98)。
  - `.modal-actions`：`display:flex;flex-wrap:wrap;justify-content:flex-end;gap:8px;margin-top:22px`；实测 (515,587,410×44)。按钮由 JS 创建 `button.btn + kind`（kind 缺省 `btn-soft`）：删除确认左「取消」`.btn.btn-soft` 62×44，右「确认删除」`.btn.btn-danger` 90×44；普通提示仅「知道了」`.btn.btn-primary` 84×44。所有按钮高44（primary 在 modal 中没有 deck 的46覆盖）、圆角16、padding 左右16（primary 为左右20）、14px/1/650；危险底 `--danger #b33a3a` 字 `#fff` 边同色；柔底 `#f7eee0` 字 `#4c4037` 边 `#eee4d7`；主底 `#9b5b32` 白字带主按钮投影。非危险提示模态实测（校验失败）：dialog (488,382.75,464×234.5)，icon (515,409.75,44×44)，title y467.75，message y503.75，按钮「知道了」(841,550.25,84×44)。模态高度随正文行数变化，始终视口居中。

### 2.10 响应式断点（参考；验收视口为 1440×1000）

设计稿保留桌面比例、小屏重排，不把三栏硬挤。若原生窗口可缩放，按同规则适配：
- `≤1120px`：`.app` 宽 `calc(100% - 48px)`、padding-top 18；三栏 `252px 278px minmax(0,1fr)`；供应商栏 padding `17px 18px 16px 22px`、模型栏 `17px 18px 16px 20px`、详情栏 `17px 22px 16px 20px`；操作台 padding 左右 22/20、gap14；deck 按钮左右 padding 11（主按钮16）；`.library-hint{display:none}`；hero-grid gap26、hero-info padding-left22、current-card padding 左右28；editor-body 左右26、editor-hero 左右28、editor-footer 左右26；表单 `162px minmax(0,1fr)` gap22；models-layout 侧栏 236px。
- `≤980px`：`.app` 宽 `calc(100% - 32px)`、padding-top16；topbar 可换行；hero-grid 单列 gap16，hero-info 改 `padding-left:0;padding-top:12px;border-left:none;border-top:1px solid rgba(255,253,248,.15)`；hero-slots 单列 gap8；wb-grid 两列 `1fr 1fr`，详情栏跨两列 `grid-column:1/-1`、`border-left:none;border-top:1px solid var(--border-soft)`，左右 padding24；command-deck 可换行、顶部对齐，status-stack 占整行，deck-actions 整行右对齐；form-section 单列 gap14、section-intro p max-width560；editor-footer 可换行、editor-buttons margin-left auto。
- `≤720px`：brand-name 18px；topbar-actions 整行宽，session-badge 参与拉伸居中；current-card padding 22 22 20；wb-head 纵向、padding 18 20 14；wb-grid 单列；column padding 18 20；模型栏 `border-left:none;border-top:1px solid var(--border-soft)`；两列表 max-height260px；library-hint 恢复显示；command-deck padding16 20 gap14，deck-actions 换行铺满，按钮可伸缩，主按钮 `flex-basis:100%; order:-1`（独占首行）；editor-hero padding22 20、editor-body 左右20、editor-footer padding16 20；name-url / auth-key / models-layout 全部单列；editor-buttons 整行宽、按钮等分伸展；toast bottom16。
- `prefers-reduced-motion: reduce`：所有元素 `animation-duration:.01ms!important; transition-duration:.01ms!important`。

## 3. 编辑页几何与滚动（1440 × 1000）

### 3.1 页面切换与滚动关系

- **同窗口切页，不是路由/新窗口**：点「新增供应商」或对已有供应商点「编辑」/双击行（检测中禁止）→ `#mainPage` 加 `hidden`（`display:none!important`），`#editPage` 去掉 `hidden` 显示；顶部 `.topbar`（品牌、会话徽标、刷新）原样保留在编辑页上方；`<dialog>`、`.toast` 仍是页面级固定浮层。
- 进入时 `openEditor(provider)`：清掉旧的 copy/fetch 计时器与 fetching 状态；重置错误区与拉取状态；写入标题/回填/提示；`requestAnimationFrame` 后聚焦 `#editName` 并 `select()` 全选。此时是**脚本聚焦**，Chrome 不认为 `:focus-visible`，所以初始姓名框无焦点环（见 §5.5）；键盘 Tab 进入控件时才出现焦点环。
- **文档流滚动，footer 不吸底**：新编辑器卡片实测 `#editPage`/`.editor-card` 盒 (130,78,1180×817.23)，底 y=895.23；`.app` 高 915.23（含上下 padding 18+20），文档 `scrollHeight=1000` → 在 1440×1000 **整页恰好完整可见、不滚动**（`scrollY=0`）。窗口更矮时由整个文档纵向滚动：顶栏、editor-hero、三节表单、footer 一起滚，没有内部固定页脚；`#editPage` 自身 `overflow` 可见；卡片 `overflow:hidden` 仅裁圆角/光环。内部滚动只发生在 textarea 自身（可 `resize:vertical`，滚动条细、滑块 `--border` 透明轨道）。
- 失败内联提示出现只把 `.editor-note` 下推约 13px，footer 高度在新数据下仍 71px；多行长错误/更长标题会增高文档。toast 固定 `bottom:24` 不受滚动影响；modal 顶层固定居中。滚动到卡片底部时 `.editor-footer` 实测仍在 (131,823.23,1178×71)。
- 退出：取消按钮 `#cancelEditBtn`（或保存成功）→ 隐藏编辑页、恢复主页面、清空 `#editKey` 与错误；`renderMain()` 后把焦点还给选中的供应商行（无选中行则 `#addProviderBtn`）。手动滚到别处再返回，`scrollY` 归 0（主页面不滚动）。拉取进行中「取消」按钮 disabled，`closeEditor()` 也有 `if(state.fetching) return` 防护。

### 3.2 外壳 `.editor-card` 与深色标题区 `.editor-hero`

- `.editor-card`：`overflow:hidden;border:1px solid var(--border-soft);border-radius:24px;background:var(--surface);box-shadow:0 26px 60px -42px rgba(32,25,20,.36)`。实测 (130,78,1180×817.23)。左/右/下边框内缘 x=131/1309、底894.23。
- `.editor-hero`：`position:relative;isolation:isolate;overflow:hidden;padding:17px 32px 15px;color:var(--surface);background:编辑页 hero 渐变（§1.4-B）`。实测 (131,79,1178×127.19)，内容 x163..1277、宽1114；`::before` 光环（390×390、right:-110、top:-190、两圈）在 z0，直接子元素 z1。

| 子元素 | 盒 (x, y, w×h) | 排版与样式 |
| --- | --- | --- |
| `.hero-eyebrow` | (163, 96, 1114×22.5)；生效 `margin-bottom:8px` | 同主界面 eyebrow 12.5/650/1.4 `ls:.1em` surface88%，18×1.5 短横；文本「供应商与模型」；内嵌 `.readonly-pill` 文案 **「资料编辑」**（同款半透明胶囊，实测 x285.5、宽67.53、高22.5） |
| `h1.editor-title#editorTitle` | (163, 126.5, 920×38.09) | `margin:0;max-width:920px;font-size:clamp(24px,2.1vw,30px);font-weight:700;line-height:1.27;letter-spacing:-.01em;color:#fffdf8;overflow-wrap:anywhere`。1440 下 2.1vw→封顶 **30px**，行高38.1，字距 -0.3px；无衬线（`--font-body`）。新增：「新增供应商」；编辑：`编辑供应商：${provider.name}` |
| `p.editor-lead` | (163, 169.59, 620×21.59) | `max-width:620px;margin:5px 0 0;font-size:13.5px;font-weight:400;line-height:1.6;color:rgba(255,253,248,.78)`；文案「更新连接信息与模型目录。保存只写入本工具的供应商库，不会改动 Claude 配置。」 |

- hero 顶 79+17=96（eyebrow 顶），eyebrow 底 118.5 + 8 → title 顶126.5，title 底164.59 + margin-top5 → lead 顶169.59，lead 底191.19 + 15 padding-bottom → 表单顶 **206.19**。整高127.19。

### 3.3 表单三节 `.editor-body` / `.form-section`

- `#providerForm` 实测 (131,206.19,1178×688.05)，底894.23。`.editor-body { padding:0 32px }` 实测 (131,206.19,1178×617.05) → 内部宽1114、x163..1277。`.editor-body > .form-section:first-child { border-top:none; padding-top:17px }`。
- `.form-section`：`display:grid;grid-template-columns:184px minmax(0,1fr);gap:28px;padding:15px 0;border-top:1px solid var(--border-soft)`。左说明列 x163 宽184；右字段列 x375..1277 宽 **902**（184+28 gap 后 x=375）。第 2、3 节顶边的 1px 分隔线横贯整个 1114 内容宽（x163..1277）。

| 节 | 盒 (x, y, w×h) | `.section-num` 文本/实测 | `h3`（17px/700/1.4）实测 | 说明 `p`（12.5px/400/1.65=20.625px，muted，margin-top5） | 右侧 `.fields` |
| --- | --- | --- | --- | --- | --- |
| 01 连接信息 | (163, 206.19, 1114×232.63) | `01`；(163,231.44,34.33×16.5) | 「连接信息」(163,251.94,184×23.8) | 「给供应商起个名字，并填写 Claude Code 要访问的兼容地址。」(163,280.73,184×61.88，3行) | `.fields` (375,223.19,902×200.63)：首行 name+url 高93.81，gap13 → 第二行模型列表地址高93.81，底423.81 |
| 02 认证凭据 | (163, 438.81, 1114×150.42) | `02`；(163,463.06,34.33×16.5) | 「认证凭据」(163,483.56,184×23.8) | 「按供应商的 Anthropic 兼容文档，选择认证方式并填写对应凭据。」(163,512.36,184×61.88，3行) | `.fields` (375,454.81,902×119.42)：单行 auth+key 高119.42，底574.23 |
| 03 模型目录 | (163, 589.23, 1114×234) | `03`；(163,613.48,34.33×16.5) | 「模型目录」(163,633.98,184×23.8) | 「手动维护，或从供应商接口拉取列表。第一行模型将作为该供应商的默认选择。」(163,662.78,184×61.88，3行) | `.fields` (375,605.23,902×203)：models-layout 高203，底808.23 |

- `.section-num`：`display:inline-flex;align-items:center;gap:8px;margin-bottom:4px;font-family:var(--font-mono);font-size:11px;font-weight:400;line-height:1.5;letter-spacing:.06em;color:var(--muted)`；`::before {content:"";width:14px;height:1px;background:var(--border)}`。编号与标题靠字重/留白分层，不用衬线。
- `.section-intro h3 {margin:0;font-size:17px;font-weight:700;line-height:1.4;color:var(--fg)}`；`.section-intro p {margin:5px 0 0;font-size:12.5px;line-height:1.65;color:var(--muted)}`。说明列宽仅184，故三节说明均折 3 行；右侧字段列宽 902 从 y223.19 开始，高过左列顶部，不要按左列标题顶对齐右列。

### 3.4 字段、输入框、标签、提示（第 01 / 02 节）

- 通用：`.fields {display:grid;gap:13px;min-width:0}`；`.field-row {display:grid;gap:16px;min-width:0}`；`.field {min-width:0}`。
  - `.field-row.name-url {grid-template-columns:minmax(170px,.58fr) minmax(0,1.42fr)}`：902 宽下实测姓名 **256.94**（x375..631.94）+16 gap + Base URL **629.06**（x647.94..1277）。
  - `.field-row.auth-key {grid-template-columns:264px minmax(0,1fr);align-items:start}`：认证方式 **264**（x375..639）+16 gap + API Key **622**（x655..1277）。
- `.field-label`：`display:flex;align-items:center;justify-content:space-between;gap:10px;min-height:22px;margin-bottom:5px`；内部 `label`/`.label-text`：`font-size:13px;font-weight:650;line-height:1.5;color:var(--fg)`（行高19.5）。普通字段标签带 y=字段顶，高22；**认证凭据行的两个标签带** `.field-row.auth-key .field-label { min-height:44px; margin-bottom:3px }`（实测 44 高，文字在其中垂直居中 y467.06..486.56），给右侧复制按钮留同高行，使两个输入框顶对齐 y501.81。
- 输入框 `.input`：`display:block;width:100%;height:44px;padding:0 14px;border:1px solid var(--border);border-radius:13px;background:color-mix(in oklab, var(--bg) 48%, var(--surface)) #fdfaf3;color:var(--fg);font-family:var(--font-body);font-size:14px;font-weight:400;line-height:1.5;transition:border-color/box-shadow/background 150ms ease-standard`。`::placeholder {color:var(--muted);opacity:1}`。
  - `.input.mono {font-family:var(--font-mono);font-size:13px;letter-spacing:-.01em}`（实测13px、行高19.5、字距-0.13px）。
  - `.input.secret {font-family:var(--font-mono);letter-spacing:.02em}`（**字号仍14px**，行高21，字距0.28px）；`.input.secret.is-masked {color:var(--fg-2)}`。
- 下拉 `.select-wrap {position:relative}`；`.select {appearance:none;display:block;width:100%;height:44px;padding:0 38px 0 14px;border:1px solid var(--border);border-radius:13px;background:#fdfaf3;color:var(--fg);font-family:var(--font-body);font-size:14px;line-height:1.5;cursor:pointer}`；`.select-wrap .icon {position:absolute;right:13px;top:50%;width:16px;height:16px;margin-top:-8px;color:var(--muted);pointer-events:none}`，使用 `#i-chevron`。实测 `#editAuth` (375,501.81,264×44)，chevron (610,515.81,16×16)。选项文本：value `bearer` →「Bearer 认证（AUTH_TOKEN）」；value `apikey` →「API Key 认证（x-api-key）」。新增默认 `bearer`；编辑回填真实值。
- 文本域 `.textarea`：`display:block;width:100%;height:176px;padding:11px 14px;resize:vertical;border:1px solid var(--border);border-radius:13px;background:#fdfaf3;color:var(--fg);font-family:var(--font-mono);font-size:13px;font-weight:400;line-height:1.7;letter-spacing:-.01em;scrollbar-width:thin;scrollbar-color:var(--border) transparent`；实测 `#editModels` (375,632.23,614×176)，行高22.1、字距-0.13px。placeholder 为三行（见 §4.10），显示为 muted。
- `.field-hint`：`margin:4px 0 0;font-size:12px;font-weight:400;line-height:1.55;color:var(--muted);overflow-wrap:anywhere`（行高18.6）；`.field-hint.key-hint {color:var(--fg-2)}`；`.field-hint code {font-family:var(--font-mono);font-size:11.5px}`（继承行高约17.825）。

逐字段实测（新增态为空、编辑态回填值见 §4.10）：

| 字段 | 标签文本 | 控件实测盒 (x,y,w×h) / 类 | 占位符或回填 | 提示文案与位置 |
| --- | --- | --- | --- | --- |
| 01-1 供应商名称 | `供应商名称`（label for=editName，x375 y224.44） | `#editName.input` (375,250.19,256.94×44)，type=text，Inter14/21 | placeholder「例如：主力工作台」；新增空；编辑回填真实名称（演示「主力工作台」） | 无 hint |
| 01-2 Base URL | `Base URL`（label for=editUrl，x647.94 y224.44） | `#editUrl.input.mono` (647.94,250.19,629.06×44)，type=url、inputmode=url、spellcheck=false，等宽13/19.5 | placeholder「https://api.example.com/anthropic」；编辑回填真实 base_url | `#editUrl + .field-hint` 实测 (647.94,298.19,629.06×18.81)：文本「勿以 `/v1` 结尾；Claude Code 会追加 `/v1/messages`。」其中两段反引号处为 `code` 等宽11.5px。 |
| 01-3 模型列表地址 | `模型列表地址（OpenAI 兼容，可选）`（label for=editModelsUrl，x375 y331.25 w222.3） | `#editModelsUrl.input.mono` (375,357,902×44)，type=url、inputmode=url、等宽13 | placeholder「留空则沿用主 Base URL 的 /v1/models」；编辑回填 `models_url` 或空 | 紧邻 `.field-hint` 实测 (375,405,902×18.81)：「可填基址（如 `https://api.minimax.cn/v1`）或完整 `/v1/models`；只用于本工具拉取模型目录，不会写入 Claude 配置。」两段 `code` 等宽11.5px。字段整体盒 (375,330,902×93.81)。 |
| 02-1 认证方式 | `认证方式`（label for=editAuth，x375 y467.06） | `.select-wrap > select#editAuth.select` (375,501.81,264×44)；chevron 绝对定位 | 两个 `<option>`；新增默认 Bearer；编辑回填 | 无 hint |
| 02-2 API Key | `API Key`（label for=editKey，x655 y467.06） | `#editKey.input.secret` (655,501.81,622×44) | **新增**：class `input secret`、`type=password`、value 空、placeholder「粘贴 API Key 或 Token」。**编辑初始**：class `input secret is-masked`、`type=text`、value 为掩码串（如 `sk-ant-dem***************`，25字符）、字色 `--fg-2`。**聚焦瞬间（编辑态）**：清空 value、`type=password`、移除 `.is-masked`、字色回到 `--fg`，之后输入以圆点隐藏。 | `#keyHint.field-hint.key-hint` 实测 (655,549.81,622×18.59)，color `--fg-2`。新增：「必填：请粘贴 API Key；输入框为密码样式，不会显示明文。」编辑：「留空保留现有 Key」（聚焦后不变）。 |

- 复制按钮 `#copyKeyBtn.btn.copy-btn`：仅编辑已有供应商时显示（`hidden=false`），新增 `hidden`。在 API Key 标签带右端：实测 (1183.375,454.8125,93.625×44)，右贴 1277；`min-height:44px;padding:0 11px;border-radius:10px;font-size:12px;font-weight:650;gap:6px;border:1px solid var(--border-soft);background:var(--bg) #fbf6ee;color:var(--fg-2)`；内容 `[i-copy 14×14] + 6px + span#copyKeyLabel「复制 Key」`；label 实测宽49.625、字距 normal。hover：底 `#f1e3cf`、边 `--border`、字 `--fg`。点击后加 `.is-copied`：字「已复制」、颜色见 §1.4-D（绿字绿边浅绿底），宽度缩为约 80、x≈1197；**1600ms 后**恢复「复制 Key」并移除类。拉取期间复制按钮仍可用且 `disabled=false`（始终针对已保存 Key；真实产品写系统剪贴板）。新增态不存在复制入口。
- 输入框禁用（拉取进行中）：`opacity:.52;cursor:not-allowed;background:#fcf8f1`；边框保持 `--border`；见 §4.9/§4.10。
- 表单 `novalidate autocomplete="off"`；实际校验由 JS 执行并弹错（§4.11），不依赖浏览器原生气泡。

### 3.5 第 03 节右列：模型目录与拉取卡片

- `.models-layout {display:grid;grid-template-columns:minmax(0,1fr) 272px;gap:16px;align-items:stretch}`，实测 (375,605.23,902×203)。
  - 左 `.field` 实测 (375,605.23,614×203)：`.field-label` 高22（x375 y605.23），文本「模型 ID（每行一个；第一行为默认选择）」13/650 fg；下方 `#editModels.textarea` (375,632.23,614×176)。新增为空（显示三行占位符）；编辑回填 `provider.models.join('\n')`（演示三行）。第一行是保存后默认模型。
  - 右 `aside.fetch-aside`（`aria-label="拉取模型列表"`）实测 (1005,605.23,272×203)：`display:flex;flex-direction:column;padding:15px;border-radius:16px;border:1px solid var(--border-soft);background:#f8f0e4;min-height:176px`（行拉伸至与左列同高203）。内部 x1021..1261 宽240：
    1. `button#fetchModelsBtn.btn.btn-outline`：`.fetch-aside .btn {width:100%;background:var(--surface)}`；实测 (1021,621.23,240×44)，圆角16，边 `#b0a598`，字 `--fg` 14px / 行高1（14px）/ 650，gap 8px。结构：`[svg.icon i-cloud 18×18] + span.spin#fetchSpinner[hidden] + span#fetchModelsLabel`。空闲图标 x1086 y634.23、标签 x1112..1196 文本「拉取模型列表」。hover：底 `#f1e3cf`、边 `#93897e`。忙碌：`.is-active` 底 `#f5eada`（优先级高于 hover），原生图标 `display:none`，spinner 显示，标签「取消拉取」；取消请求中禁用+spinner+「正在取消…」。spinner 16×16、`border:2px solid rgba(32,25,20,.32);border-top-color:#201914;border-radius:50%`（currentColor=fg），`animation:spinActor .8s linear infinite`（`to{transform:rotate(360deg)}`）。
    2. `.fetch-status#fetchStatus`（`role="status" aria-live="polite"`）：`display:flex;align-items:flex-start;gap:8px;margin:13px 2px 0;font-size:13px;font-weight:400;line-height:1.68;color:var(--fg-2);overflow-wrap:anywhere`；图标 `.icon` 16×16、`margin-top:4px`、颜色继承文本色；文本 `span#fetchStatusText`。默认 `class="fetch-status tone-neutral"`（`<use>` 指向 `#i-info`），实测盒 (1023,678.23,236×43.66)：图标 (1023,682.23,16×16)，文本 x1047..1259 宽212、2行。各状态图标/色调/文案见 §4.10。
    3. `.aside-caption#fetchCaption`：`margin-top:auto;padding-top:12px;font-size:11.5px;font-weight:400;line-height:1.55;color:var(--fg-2)`；实测新增态 (1021,733.11,240×47.63)，吸在卡片底部，随文案行数变高；拉取中文案变长时状态区文字自动换行，卡片允许被内容撑高（grid stretch 保持与左列同高或更高）。

### 3.6 编辑页页脚 `.editor-footer`

- 盒：`display:flex;align-items:center;justify-content:space-between;gap:24px;padding:12px 32px;border-top:1px solid var(--border-soft);background:#fcf8f1`；实测 (131,823.23,1178×71)，底与卡片内底 894.23 对齐。内容 x163..1277，高46（823.23+1border+12padding=836.23）。
- 左 `.editor-feedback`：`flex:1 1 auto;min-width:0`，实测宽882（x163..1045）。
  - `#editError.edit-error`（`role="alert"`，默认 `hidden`）：`display:flex;align-items:flex-start;gap:8px;margin:0 0 6px;font-size:13px;font-weight:600;line-height:1.55;color:#8d3431;overflow-wrap:anywhere`；图标 `.icon` 16×16（`#i-alert`）、`margin-top:3px`；文本 `#editErrorText`。可见时实测盒 (163,836.56,882×20.14)，文本 x187 宽182，下方 `.editor-note` 被推到 y862.70..881.89。
  - `.editor-note`：`display:flex;align-items:flex-start;gap:7px;margin:0;font-size:12px;font-weight:400;line-height:1.6;color:var(--muted)`；图标 `#i-shield` 14×14、`margin-top:3px;flex:0 0 auto`；文本「拉取结果只填入当前编辑框；保存只会更新本工具的供应商库，不会修改 Claude 配置。」。无错误时实测 (163,849.64,882×19.19)，图标 (163,852.64,14×14)，span x184..650.84（宽466.84）。
- 右 `.editor-buttons`：`flex:0 0 auto;display:flex;align-items:center;gap:8px`，实测 (1069,836.23,208×46)。
  - `#cancelEditBtn.btn.btn-ghost`「取消」：实测 (1069,837.23,62×44)；14/1/650，透明底边，字 `--fg-2`，圆角16，padding左右16。拉取中 disabled（opacity .42）。
  - `#saveProviderBtn.btn.btn-primary`：`.editor-buttons .btn-primary {min-height:46px}`；实测 (1139,836.23,138×46)，内容 `[i-check 18×18（x1160 y850.23）] + 8px + 「保存供应商」`；底/边 `--accent`，字白，padding左右20，圆角16，带主按钮投影。拉取中 disabled（opacity .42、无投影、not-allowed）。它是编辑页唯一实心按钮。

### 3.7 编辑态 / 新增态 / 保存返回的差异

| 项 | 新增（`openEditor(null)`） | 编辑（`openEditor(provider)`） |
| --- | --- | --- |
| 标题 | 「新增供应商」 | `编辑供应商：${provider.name}`（演示「编辑供应商：主力工作台」） |
| eyebrow / lead | 「供应商与模型」「资料编辑」/ 固定 lead | 同左 |
| 名称/Base URL/模型列表地址/认证方式/模型列表 | 空 / 空 / 空 / `bearer` / 空 | 回填真实值；模型每行一个；认证回填 |
| API Key | `password`、空、placeholder 可见、无复制钮 | 初始 `text` + 掩码显示（`is-masked`、fg-2）、hint「留空保留现有 Key」、显示复制钮 |
| key hint | 「必填：请粘贴 API Key；输入框为密码样式，不会显示明文。」 | 「留空保留现有 Key」 |
| fetch caption | 「未填写模型列表地址时，默认请求 {Base URL}/v1/models。」 | `models_url` 非空：「已单独设置模型列表地址：将请求该地址下的 /models。」；否则「沿用主 Base URL：将请求 {Base URL}/v1/models，自动翻页最多 20 页。」 |
| 保存语义（原型） | 校验通过 → 以 `max(id)+1` 新增供应商、选中它、默认选其第一个模型、回主界面 | 校验通过 → 覆盖该供应商字段、选中它、选其第一个模型（不是保留原来选中的模型）、回主界面 |

- 保存成功（原型实测，编辑「主力工作台」拉取成功后保存）：回主界面，toast 成功「已保存供应商：主力工作台」；选中行仍是「主力工作台」，模型数「3 个模型」/列计数「3 个」，详情名称/URL/掩码正确，模型列表首项 `claude-opus-5-5` 选中；焦点落在选中供应商行。保存后清空 `#editName` 与 `#editKey`。真实产品的持久化、加密写库、选中保持策略按后端契约执行。

## 4. UI 文案与状态总表（取自 `design.js` 与 HTML 标记）

> 所有引号均为中文弯引号 `“ ”`，省略号为 `…`，间隔号为 `·`，破折号为 `—`，顿号为 `、`；以下均为原文，不要替换成英文标点或改写措辞。

### 4.1 静态框架文案

| 位置 | 原文 |
| --- | --- |
| skip-link / `<title>`（浏览器标题，原生可作窗口标题参考） | 「跳到主要内容」/ HTML title「Claude 模型切换器 · Cafe 高保真设计稿」（后者是设计稿标题，成品用真实产品标题） |
| `.brand-name` / `.brand-sub` | 「Claude 模型切换器」/「交互原型 · 演示数据」**（副标题按 §0.2 替换）** |
| 顶栏按钮 `#refreshBtn` | 可见「刷新」；`title="刷新（重新检测）"` |
| hero eyebrow / pill | 「当前 Claude 配置」/「只读」 |
| hero 字段标签 | 「主模型」「Base URL」「认证 Key」 |
| 槽位标题 strong / small | 「可选槽位」/「已设置才同步替换」 |
| 工作台标题 / 副标题 | 「供应商与模型」/「选择供应商与模型，再检测或应用到 Claude。」 |
| 工作台头部按钮 | 「新增供应商」 |
| 三列列头 | 「供应商列表」「模型列表」「连接档案」；第三列右侧锁标记「只读」 |
| 供应商栏底部 | 「编辑」「删除」「双击可编辑」 |
| 底部操作台按钮 | 「撤销上次切换」「测试所选 Key」「应用所选模型到 Claude」 |
| toast 关闭钮 | `aria-label="关闭提示"`（图标无可见文字） |
| 编辑页 eyebrow / pill | 「供应商与模型」/「资料编辑」 |
| 编辑页标题 | 新增「新增供应商」；编辑 `编辑供应商：${provider.name}` |
| 编辑页 lead | 「更新连接信息与模型目录。保存只写入本工具的供应商库，不会改动 Claude 配置。」 |
| 节编号 / 标题 / 说明 | `01`「连接信息」「给供应商起个名字，并填写 Claude Code 要访问的兼容地址。」<br>`02`「认证凭据」「按供应商的 Anthropic 兼容文档，选择认证方式并填写对应凭据。」<br>`03`「模型目录」「手动维护，或从供应商接口拉取列表。第一行模型将作为该供应商的默认选择。」 |
| 全部字段标签 | 「供应商名称」「Base URL」「模型列表地址（OpenAI 兼容，可选）」「认证方式」「API Key」「模型 ID（每行一个；第一行为默认选择）」 |
| 编辑页下拉选项 | `bearer`：「Bearer 认证（AUTH_TOKEN）」；`apikey`：「API Key 认证（x-api-key）」 |
| 编辑页 hint（详见 §3.4） | Base URL：「勿以 `/v1` 结尾；Claude Code 会追加 `/v1/messages`。」<br>模型列表地址：「可填基址（如 `https://api.minimax.cn/v1`）或完整 `/v1/models`；只用于本工具拉取模型目录，不会写入 Claude 配置。」<br>Key 新增：「必填：请粘贴 API Key；输入框为密码样式，不会显示明文。」/ 编辑：「留空保留现有 Key」 |
| 拉取按钮标签 | 空闲「拉取模型列表」；拉取中「取消拉取」；取消请求中「正在取消…」 |
| 拉取卡片初始状态文案 | 「点击按钮后，才会按当前连接信息请求模型目录。」 |
| 拉取卡片底部说明 `.aside-caption` | 静态 HTML 默认「单次响应最多读取 1 MiB，最长等待 15 秒。」（首次 `openEditor` 会被下列文案覆盖，正常流程看不到默认值；若真实产品限制不同按真实值写）<br>新增态：「未填写模型列表地址时，默认请求 {Base URL}/v1/models。」<br>编辑态且已设 `models_url`：「已单独设置模型列表地址：将请求该地址下的 /models。」<br>编辑态且未设 `models_url`：「沿用主 Base URL：将请求 {Base URL}/v1/models，自动翻页最多 20 页。」 |
| 编辑页页脚说明 `.editor-note` | 「拉取结果只填入当前编辑框；保存只会更新本工具的供应商库，不会修改 Claude 配置。」 |
| 编辑页页脚按钮 | 「取消」「保存供应商」；复制按钮「复制 Key」↔「已复制」 |
| 表单占位符（空值时显示） | 名称「例如：主力工作台」；Base URL「https://api.example.com/anthropic」；模型列表地址「留空则沿用主 Base URL 的 /v1/models」；API Key「粘贴 API Key 或 Token」；模型文本框三行：`claude-opus-5-5`↵`claude-sonnet-5-5`↵`claude-haiku-5-5` |

### 4.2 会话徽标与守卫状态行（`guardStatus()` / `guardErrorText()`）

真实产品状态来自后端会话守卫。原型用 `?guard=` 切换演示（`busy` / `unknown` / `idle-pids`，缺省 `idle`）；`guardReport()` 的演示进程 PID 仅用于评审。徽标只反映守卫，不随 Key 检测变化。

| 真实语义（原型 mode） | 徽标 `data-tone` / 文案 | `#guardLine` 图标与色调 | `#guardText` 原文（变量代入后） |
| --- | --- | --- | --- |
| 空闲且无进程（默认） | `success` /「会话空闲 · 可切换」 | `#i-shield` + `.tone-success`（图标 `#466f41`） | 「运行中 Claude 会话：空闲（未检测到正在运行的 Claude 会话）」 |
| 空闲但仍有未在回复的进程（`idle-pids`） | `success` /「会话空闲 · 可切换」 | `#i-shield` + `.tone-success` | `运行中 Claude 会话：空闲（${进程数} 个会话均未在回复，PID ${PIDs}）；可切换或撤销。` 演示：`运行中 Claude 会话：空闲（2 个会话均未在回复，PID 11940、27104）；可切换或撤销。` |
| 忙碌（`busy`） | `danger` /「会话忙碌 · 暂不可写入」 | `#i-alert` + `.tone-danger`（图标 `#b33a3a`） | `运行中 Claude 会话：正在回复/忙碌中（PID ${PIDs}）；请等当前回复结束后再切换或撤销。` 演示：`…（PID 18472）；…` |
| 无法确认（`unknown`） | `warning` /「状态待确认 · 暂不可写入」 | `#i-alert` + `.tone-warning`（图标 `#a46b2c`） | `运行中 Claude 会话：无法确认是否空闲（${详情}）；切换与撤销会被拒绝。` 详情=`warnings.join('；')`，无警告时回退「进程或会话状态不可信」；演示：`运行中 Claude 会话：无法确认是否空闲（claude agents --json 查询超时）；切换与撤销会被拒绝。` |

- `PIDs`：忙碌取「忙碌会话的 pid ∪ 全部 processes 的 pid」，空闲取 processes 的 pid；去重、数值升序，用顿号 `、` 连接。
- 徽标三态配色见 §1.4-C。图标色调类只加在 `#guardLine .icon` 上（每次渲染先移除再按 tone 添加 success/danger/warning）；文本颜色始终主行 `--fg` 加粗 600，不随 tone 变色。
- 守卫阻止写入时，`guardErrorText()` 返回给 toast 与模态的正文（不是 `guardText`）：
  - 忙碌：`检测到 Claude 会话正在回复或执行任务（PID ${PIDs}），请等当前回复结束后再切换或撤销`（这里 PID 用 `, ` 英文逗号+空格连接）。
  - 无法确认：`无法确认 Claude 会话是否空闲，已取消写入：${详情}`；详情无 warnings 时为「请先刷新状态；若仍失败，请结束相关 Claude 会话后再切换或撤销」。演示：`无法确认 Claude 会话是否空闲，已取消写入：claude agents --json 查询超时`。
  - 空闲：空串（允许写入）。

### 4.3 Hero 当前配置渲染状态（`renderHero()` / `maskKey()`）

| 项 | 规则 / 文案 |
| --- | --- |
| 主模型标题 | `primary_model` 非空原样显示（演示 `claude-sonnet-5-5`）；空 →「未设置」 |
| Base URL 值 | `base_url` 非空原样显示（演示 `https://api.example.com/anthropic`）；空 →「未设置」 |
| 认证 Key 值 | 仅 `auth_token`：`ANTHROPIC_AUTH_TOKEN = ${maskKey(auth_token)}`<br>仅 `api_key`：`ANTHROPIC_API_KEY = ${maskKey(api_key)}`<br>两者都有：`ANTHROPIC_AUTH_TOKEN = ${maskKey(auth_token)}；ANTHROPIC_API_KEY = ${maskKey(api_key)}（同时设置，有歧义）`<br>都没有：`未设置`<br>演示默认（仅 auth_token）：`ANTHROPIC_AUTH_TOKEN = sk-ant-dem***************` |
| 可选槽位 | `slot_models` 为空数组/未定义 → 整个 `.hero-slots` 隐藏（含「可选槽位」标题与分隔线）；非空则每项输出 `.slot`（键、值等宽两行）。演示三项：`ANTHROPIC_DEFAULT_OPUS_MODEL`=`claude-opus-5-5`、`ANTHROPIC_DEFAULT_SONNET_MODEL`=`claude-sonnet-5-5`、`CLAUDE_CODE_SUBAGENT_MODEL`=`claude-haiku-5-5`。提示语「已设置才同步替换」是规则说明，真实同步语义由后端决定。 |
| `maskKey(key)` | ① 空/未定义 → `（未设置）`（全角括号，两个汉字）；② `Array.from(key).length < 20` 或含控制字符 `[\u0000-\u001f\u007f]` → `***************`（固定 15 个星号）；③ 否则取前 10 个 Unicode 码点 + `***************`（15 个星号）。演示完整 Key 前10位 `sk-ant-dem`。仅用于展示，真实产品不得把明文拼进界面字符串。 |
| 警告条 | `#heroWarning` 默认 `hidden`；真实读配置歧义/失败/待恢复等警告 → 去掉 hidden，图标 `#i-alert` 18×18 + `#heroWarningText` 原文。原型不产生。 |
| 应用/撤销后的联动 | 原型应用成功后立即重渲染：主模型标题变为新应用到的主模型、认证方式按所选供应商切换（`bearer` 只留 AUTH_TOKEN；`apikey` 只留 API_KEY）、所有已存在可选槽位的 value 同步为新模型；撤销恢复切换前快照（标题、Base URL、认证、槽位、上次切换记录全部回滚）。真实界面同样以实际写入结果为准重新读取展示。 |

### 4.4 列表与档案动态文案 / 空态

| 场景 | 计数 | 列表内容 |
| --- | --- | --- |
| 有供应商（演示 3 家） | `#providerCount`：`${providers.length} 家` →「3 家」 | 每行：头像首字 + 名称 + `${p.models.length} 个模型` →「3 个模型」；勾选圈由 `aria-selected` 控制可见性 |
| 无供应商 | 「0 家」 | `#providerList` → `.empty-state`：`[i-inbox]` + strong「还没有供应商」+ span「点击上方“新增供应商”创建第一个。」；无行 |
| 选中了有模型的供应商 | `#modelCount`：`${p.models.length} 个` →「3 个」 | 每行仅 `.model-id` 模型 ID + `.row-check`；无额外副标题/价格等 |
| 选中供应商但模型为空 | 「0 个」 | `#modelList` → `.empty-state`：`[i-inbox]` + strong「还没有模型」+ span「可在“编辑”中手动填写或拉取模型 ID。」 |
| 未选供应商（`currentProvider()` 为 null） | `#modelCount`：「—」（U+2014 单条破折号） | `#modelList` → `.empty-state`：`[i-inbox]` + strong「等待选择供应商」+ span「模型列表会随所选供应商更新。」 |
| 未选供应商时的连接档案 | — | `#providerDetails` → `.empty-state`：`[i-inbox]` + strong「未选择供应商」+ span「可点击“新增供应商”创建第一个供应商。」 |
| 有供应商时的连接档案 | — | 始终渲染头部+字段（不因模型为空而空态），字段见 §2.6。 |

选择逻辑：初始选中第 1 家、其第 1 个模型；单击其它供应商 → 切换选中并自动把它第 1 个模型（或 null）设为选中；单击模型 → 仅更新模型选中态与状态行/按钮，不改变供应商；双击供应商 → 先选中再进入编辑。头像/名称来自真实数据；名称首 Unicode 字符为空时回退「供」。

### 4.5 连接档案 8 个字段的标签与空值（与 §2.6 对照）

- 8 个字段标签原文：`名称`、`供应商 ID · {id}`、`Base URL`、`Messages 端点`、`认证方式`、`API Key`、`模型列表地址`、`模型数`（最后一项原型缺失，必须补，见 §0.1）。
- `authLabel(auth)`：`bearer` → `Bearer 认证（AUTH_TOKEN）`；否则 → `API Key 认证（x-api-key）`（真实产品以 `apikey` 为准，未知值建议按真实枚举处理）。
- `messagesEndpoint(base)`：`base.replace(/\/+$/,'') + '/v1/messages'`，只剥末尾斜杠与追加路径，不重写路径前缀。
- `maskKey(p.api_key)` 同 §4.3：空 → `（未设置）`；<20 字符或控制字符 → 15 星；否则前 10 码点 + 15 星。
- 模型列表地址：非空 → `<code>{models_url}/models</code>` + `<span class="inline-tag">OpenAI 兼容</span>`；空/未设置 → `<span class="detail-note">未单独设置（沿用主 Base URL 的 /v1/models）</span>`。真实产品若 `models_url` 已是完整 `/models` 结尾，显示前应按真实存储约定规范化，避免重复 `/models/models`。
- 模型数（补）：整数，无模型为 `0`；不要显示为空或省略该行。
- 其它字段空值：原型仅对 API Key 与模型列表地址给了回退；名称/Base URL/Messages 端点直接输出原始值。真实产品 Base URL 与名称是必填校验项，正常不会空；若读库损坏为空，建议统一显示「未设置」/`0`，不要画空白。

### 4.6 底部状态带其余两行（`renderStatus()` / `renderCheckLine()`）

**上次切换行 `#lastSwitchLine`**（图标 `#i-history` muted，常规 400，fg-2）：
- 有历史：`上次切换：${rec.providerName} / ${rec.model}（${rec.createdAt}）`，`createdAt` 形如 `2026-12-18 14:32:08`。
- 无历史：`上次切换：无（没有可撤销的切换）`。

**Key 检测行 `#checkLine` / `#checkText`**（图标先重置为 `#i-key`，行本身无 tone 类；只有 span 可能带 `.tone-*`）：

| 条件 | `#checkText` 原文 | span 类 / 文本色 | 图标 `<use>` 与实测色 |
| --- | --- | --- | --- |
| 从未检测、非检测中 | `Key 检测：尚未检测。选择供应商与模型后点击“测试所选 Key”。` | 无类 / `--fg-2` `#4c4037` | `#i-key`，muted `#7a6d63` |
| 检测中（未请求取消） | `Key 检测：检测中…（发送 hi，超时 15 秒）— ${providerName} / ${model}`<br>演示：`Key 检测：检测中…（发送 hi，超时 15 秒）— 主力工作台 / claude-opus-5-5` | `.tone-info` / `#7b4a2b` | `#i-alert`，**仍为 muted** `#7a6d63` |
| 检测中（已请求取消、尚未结束） | `Key 检测：正在取消…` | `.tone-info` / `#7b4a2b` | `#i-alert`，muted |
| 已有 `lastCheck` 且供应商+模型仍是当前选择 | 前缀 `Key 检测：`；整行 `${前缀}${c.summary}（${c.providerName} / ${c.model}）` | 由 `c.status` 决定（下表） | 由 tone 决定 |
| 已有 `lastCheck` 但之后改了选择 | 前缀 `上次检测（非当前选择）：`；其余同格式 | 色调沿用原结果（不因过期而变淡） | 同上 |

`lastCheck.status → tone` 映射与原型可达示例：

| 后端状态 | tone | span 类 / 文本色（实测） | 图标 | 原型实测整行示例 |
| --- | --- | --- | --- | --- |
| `usable` | `success` | `.tone-success` / `#41613a`（`color-mix(in oklab, success, fg 34%)`） | `#i-check-circle`，muted | `Key 检测：Key 可用：模型已正常回应（HTTP 200，286 ms）（主力工作台 / claude-opus-5-5）`；切到第二模型后同一结果：`上次检测（非当前选择）：Key 可用：模型已正常回应（HTTP 200，286 ms）（主力工作台 / claude-opus-5-5）` |
| `cancelled` | `neutral` | 无类 / `--fg-2` `#4c4037` | `#i-key`，muted | `Key 检测：检测已取消（主力工作台 / claude-opus-5-5）`（summary 原文「检测已取消」） |
| `rateLimited`、`serverError`、`timeout`、`networkError`、`protocolError` | `warning` | `.tone-warning` / `#7c5327` | `#i-alert`，muted | 原型不触发；由真实后端返回 summary，按公式拼接 |
| 其它任何非上述状态（兜底） | `danger` | `.tone-danger` / `#8a3330` | `#i-alert`，muted | 同上 |

- 说明：`.status-line .icon.tone-success/.tone-danger/.tone-warning/.tone-info` 的图标调色规则在 CSS 中存在，但 `renderCheckLine()` 只给文本 span 加 tone，**钥匙行图标始终 muted**；不要误把图标也染成状态色。前缀里的「Key 检测：」与原型 summary 自带的「Key 可用：」会相邻出现两个冒号，这是原型原文；真实后端 summary 若不同，统一保持「前缀 + summary +（供应商 / 模型）」结构即可，不重复叠加「Key 检测：」之类前缀（可读性微调由验收与设计负责人裁定）。
- 检测中时界面其它区域锁定（见 §5.3），但守卫行、徽标、上次切换行保持原值；检测完成后恢复。

### 4.7 toast 消息全集（`showToast(tone, text)`）

`tone → 图标` 映射：`info`→`#i-info`，`success`→`#i-check-circle`，`warning`→`#i-alert`，`error`→`#i-alert`，`neutral`→`#i-info`。所有 toast 共用深底暖白字（§2.8）。显示时长：`error` 8000ms，其余 5600ms；手动关闭/Esc 立即隐藏。

| tone | 触发 | 文案原文（变量代入后） |
| --- | --- | --- |
| `info` | 点击刷新 | `已刷新：重新读取 Claude 配置、供应商库与运行中会话状态。` |
| `info` | 应用时当前配置已等于目标（供应商 base/auth/key + 主模型 + 槽位全等） | `当前 Claude 配置已是该供应商 / 模型，无需切换。` |
| `info` | 应用时目标缺少 base_url 或主模型（防御分支） | `没有需要切换的字段。` |
| `info` | 开始检测所选 Key | `Key 检测已开始（后台进行，不阻塞界面）。` |
| `warning` | 应用时无供应商（防御，按钮通常已禁用） | `请先选择供应商与模型。` |
| `warning` | 应用时无有效选中模型（防御） | `请先选择要应用的模型。` |
| `warning` | 撤销时无历史（防御） | `没有可撤销的切换。` |
| `warning` | 检测时无供应商（防御） | `请先选择供应商与模型。` |
| `warning` | 检测时无有效选中模型（防御） | `请先选择要检测的模型。` |
| `error` | 应用被会话守卫拒绝 | `切换失败：` + `guardErrorText()`（示例见 §4.2；同时弹「无法应用所选模型」） |
| `error` | 撤销被会话守卫拒绝 | `撤销失败：` + `guardErrorText()`（同时弹「无法撤销上次切换」） |
| `error` | Key 检测终态非 `usable`/`cancelled` | `${summary}`（后端摘要原文，原型不触发） |
| `success` | 删除确认成功后 | `已删除供应商：${p.name}`（演示「已删除供应商：主力工作台」） |
| `success` | 应用成功（真实写入成功后） | `已切换：${p.name} / ${m}。请新开 Claude 会话；运行中的旧会话不会被更改。` |
| `success` | 撤销成功 | `已撤销上次切换（${rec.providerName} / ${rec.model}）。已恢复到切换前的配置。请新开 Claude 会话。` |
| `success` | Key 检测 `usable` | `Key 可用：${inflight.providerName} / ${inflight.model} 已正常回应。`（演示「Key 可用：主力工作台 / claude-opus-5-5 已正常回应。」） |
| `success` | 保存供应商成功 | `已保存供应商：${saved.name}`（演示「已保存供应商：主力工作台」） |
| `neutral` | Key 检测已取消 | `已取消 Key 检测。` |

### 4.8 模态对话框全集（`openDialog()` / `confirmDelete()`）

| 场景 | `.modal` 类 / 图标 | 标题 `#modalTitle` | 正文 `#modalMessage`（保留换行） | 按钮（左→右）与焦点 |
| --- | --- | --- | --- | --- |
| 删除供应商二次确认 | `modal is-danger`；`#i-trash`；危险图标底 | `确认删除` | `确定要删除供应商“${provider.name}”吗？`↵`将同时删除它的 ${provider.models.length} 个模型配置，且无法恢复。`↵↵`此操作只修改本工具的加密供应商库，不会修改 Claude 配置。`（演示名「主力工作台」、3 个） | 「取消」`.btn-soft`（默认焦点）+「确认删除」`.btn-danger`。取消/Esc/关闭 → 不删除；确认 → 删除并弹成功 toast、自动选中剩余列表第一家及其首模型；若删空则无选中。 |
| 应用被守卫拒绝 | `modal`；`#i-alert`；普通暖底图标 | `无法应用所选模型` | `切换失败：` + `guardErrorText()`（忙碌/无法确认两型，见 §4.2） | 「知道了」`.btn-primary`（唯一钮，默认焦点）；关闭后无额外动作。同时有 error toast。 |
| 撤销被守卫拒绝 | `modal`；`#i-alert` | `无法撤销上次切换` | `撤销失败：` + `guardErrorText()` | 「知道了」`.btn-primary`；同时有 error toast。 |
| 保存校验失败 | `modal`；`#i-alert` | `无法保存供应商` | `保存失败：` + 校验消息（消息全集见 §4.11） | 「知道了」`.btn-primary`；同时编辑页 footer 内联显示同一句 `保存失败：…` 于 `#editError`。 |
| 保存时供应商已被外部删除（编辑态） | `modal`；`#i-alert` | `无法保存供应商` | `保存失败：该供应商已不存在。` | 「知道了」`.btn-primary`；同时内联 `#editError` 同一句。 |

- 所有模态按钮点击后先执行回调再 `dialog.close()`；`alertDialog()` 通用助手（标题+正文+单个主按钮「知道了」）当前流程未直接调用，交互等价。无右上角关闭按钮。焦点陷阱、Esc、顶层遮罩由原生 `<dialog>` 负责。真实产品保存失败若来自后端（如加密写库失败），沿用「保存失败：${后端消息}」并保留内联+模态双反馈。

### 4.9 按钮文案与加载/取消状态

| 按钮 | 常态：类 / 文案 / 图标 | 加载、取消或反馈态 | 禁用条件（另见 §5.3） |
| --- | --- | --- | --- |
| 刷新 `#refreshBtn` | `btn btn-outline` /「刷新」/ `#i-refresh` | 检测中加 `.is-busy`：`.btn.is-busy .icon{display:none}` 隐藏图标，**文案仍「刷新」、无 spinner**；宽度 88→62，opacity .42 | 检测中 |
| 新增供应商 `#addProviderBtn` | `btn btn-soft` /「新增供应商」/ `#i-plus` | 无加载态 | 检测中 |
| 编辑 `#editProviderBtn`、删除 `#deleteProviderBtn` | `btn btn-ghost btn-small` /「编辑」「删除」/ 16px 图标 | 无加载态 | 检测中或无选中供应商 |
| 撤销 `#undoBtn` | `btn btn-ghost` /「撤销上次切换」/ `#i-undo` | 无加载态、无 spinner；成功/失败以 toast 呈现 | 检测中或无历史 |
| 测试 `#testBtn` | `btn btn-outline` /「测试所选 Key」/ `#i-key` 18×18 | 检测中（未请求取消）：类改 `btn btn-soft`，`aria-busy="true"`，内容 `[#i-x 18×18] + 「取消检测」`，仍可点，宽约112；点击请求取消后：内容变 `[span.spin 16×16 aria-hidden] + 「取消检测」`，`disabled=true`（opacity .42），`aria-busy` 保持 true；检测结束还原 `btn btn-outline` + key +「测试所选 Key」并移除 `aria-busy` | 非检测中时：无供应商或无有效选中模型。检测中第一下保持可点，取消请求发出后禁用至结束 |
| 应用 `#applyBtn` / `#applyLabel` | `btn btn-primary` /「应用所选模型到 Claude」/ 尾部 `#i-arrow` | **无 loading/cancel 文案**，文案恒定；会话忙碌/无法确认时按钮仍可点，由点击后的守卫拒绝弹错。真实异步写入建议等待期间沿用 disabled 视觉 | 检测中、无供应商、无有效选中模型 |
| 取消编辑 `#cancelEditBtn` | `btn btn-ghost` /「取消」 | 拉取中禁用；无 spinner/改字 | 拉取中 |
| 保存供应商 `#saveProviderBtn` | `btn btn-primary` /`#i-check` +「保存供应商」 | **无 loading 文案**；拉取中禁用+opacity .42+投影移除；校验失败不切 loading，直接内联+模态报错 | 拉取中 |
| 拉取模型列表 `#fetchModelsBtn` / `#fetchModelsLabel` | `btn btn-outline`（在 aside 内白底）/ `#i-cloud` +「拉取模型列表」/ `#fetchSpinner` 隐藏、原生图标 `display:block` | 拉取中：类加 `is-active`（底 `#f5eada`），仍可点；`aria` 无 busy；原生图标 `display:none`，`#fetchSpinner.hidden=false`（显示 16×16 转圈），标签「取消拉取」。取消请求中：标签「正在取消…」，按钮 `disabled=true`（opacity .42），spinner 仍显示。结束后标签回「拉取模型列表」，spinner 隐藏，原生图标恢复 | 空闲时从不因表单空而禁用（点后才校验报错）；仅取消请求期间禁用 |
| 复制 Key `#copyKeyBtn` | `btn copy-btn` / `#i-copy` +「复制 Key」，仅编辑态可见 | 点击后加 `.is-copied`、文字「已复制」1600ms 后恢复（真实产品此时应已把已保存 Key 写入剪贴板，界面仍只显掩码）；拉取期间仍可点 | 正常不主动禁用（新增强制 hidden） |
| 模态按钮 | 「取消」「确认删除」「知道了」 | 无加载态；点击即关闭 | — |

### 4.10 Key 检测与拉取模型的状态机、文案与计时

**Key 检测（主界面，原型模拟约 1500ms）**

| 阶段 | 时间/触发 | 状态带第三行 | toast | 控件 |
| --- | --- | --- | --- | --- |
| 空闲 | 初始 / 结束 | 见 §4.6 | — | 按 §5.3 |
| 检测中 | 点「测试所选 Key」→ 立即 | `Key 检测：检测中…（发送 hi，超时 15 秒）— 供应商 / 模型`，`.tone-info` | info「Key 检测已开始（后台进行，不阻塞界面）。」 | 全部写操作与列表锁定；测试钮变「取消检测」 |
| 正在取消 | 检测中再点测试钮 → 立即 | `Key 检测：正在取消…`，`.tone-info` | 保持上一条（不新增） | 测试钮变 spinner+「取消检测」并禁用；其余仍锁 |
| 已取消 | 约 450ms 后 | `Key 检测：检测已取消（供应商 / 模型）`，neutral | neutral「已取消 Key 检测。」 | 全部解锁；`lastCheck.summary='检测已取消'` |
| 可用 | 不取消约 1500ms 后 | `Key 检测：Key 可用：模型已正常回应（HTTP 200，286 ms）（供应商 / 模型）`，`.tone-success` | success「Key 可用：${供应商} / ${模型} 已正常回应。」 | 全部解锁；`lastCheck.summary='Key 可用：模型已正常回应（HTTP 200，286 ms）'` |
| 失败（原型不触发） | 真实后端终态 | 按 §4.6 tone 映射 | error：后端 summary 原文；8 秒 | 全部解锁 |

**拉取模型列表（编辑页）**——下列为原型实测状态；真实产品耗时/摘要由网络结果决定，但状态位、色调、文案外壳与锁定规则照用：

| 状态 | `#fetchStatus` 类 / 颜色 | 图标 | `#fetchStatusText` 原文 | 按钮 / 表单 |
| --- | --- | --- | --- | --- |
| 初始（`openEditor` 重置） | `fetch-status tone-neutral`，`--fg-2` `#4c4037` | `#i-info`，fg-2 | `点击按钮后，才会按当前连接信息请求模型目录。` | 空闲：标签「拉取模型列表」，spinner 隐藏；表单可用 |
| 本地校验失败（如空 Key） | `fetch-status tone-danger`，`#8a3330` | `#i-alert`，`#8a3330` | `无法拉取：API Key / Token 不能为空，请先填写 Key。`（其它校验错误见 §4.11，统一加 `无法拉取：`） | 不变：空闲、不锁定、左侧模型文本不动；错误只落在卡片状态区，不弹 modal |
| 拉取中 | `fetch-status tone-info`，`--fg-2` | `#i-info`，fg-2 | `正在拉取模型列表…（最多等待 15 秒；可点击“取消拉取”，期间输入框和保存暂时锁定）` | 按钮 `btn btn-outline is-active`、可用、标签「取消拉取」、spinner 显示、云图标隐藏；6 个输入控件 disabled（opacity .52、bg #fcf8f1、not-allowed）；保存/取消 disabled（opacity .42）；复制钮若可见仍启用 |
| 正在取消 | `fetch-status tone-info`，`--fg-2` | `#i-info` | `正在取消拉取，请稍候…` | 按钮标签「正在取消…」、disabled、opacity .42、spinner 显示；输入仍禁用；约 320ms 后进入已取消 |
| 已取消 | `fetch-status tone-neutral`，`--fg-2` | `#i-info` | `拉取已取消。左侧列表未改动。` | 全部解锁；标签回「拉取模型列表」；spinner 隐藏；左侧手填内容不变（实测 `manual-model` 保留） |
| 成功 | `fetch-status tone-success`，`#3f5c38` | `#i-check-circle`，`#3f5c38` | `成功获取 ${n} 个模型。已替换左侧模型列表；点击“保存供应商”后才会写入供应商库。`（原型去重后 n=3：`成功获取 3 个模型。…`） | 全部解锁；textarea 值整体替换为 `models.join('\n')`（原型结果三行：`claude-opus-5-5`、`claude-sonnet-5-5`、`claude-haiku-5-5`）；保存前不写库 |
| 空结果（原型不触发，真实 0 个模型） | `fetch-status tone-warning`，`#795127` | `#i-alert` | `${summary}。左侧列表未改动；可稍后重试或继续手动填写。` | 解锁；左侧模型文本保持不变 |
| 认证失败 | `fetch-status tone-danger`，`#8a3330` | `#i-alert` | `认证失败：API Key 或 Token 无效，无法拉取模型列表。左侧列表未改动；可修改后重试或继续手动填写。`（summary=`认证失败：API Key 或 Token 无效，无法拉取模型列表`） | 解锁；textarea 保持手填内容（实测 `manual-model-alpha` 未被清空/覆盖）；可改后重试 |
| 接口失败（未单独设模型列表地址） | `fetch-status tone-danger`，`#8a3330` | `#i-alert` | `模型列表接口不可用：请确认供应商支持 GET /v1/models 且 Base URL 正确；也可以手动填写模型 ID。左侧列表未改动；可修改后重试或继续手动填写。` | 同上 |
| 接口失败（单独设了模型列表地址） | `fetch-status tone-danger`，`#8a3330` | `#i-alert` | `模型列表接口不可用：请检查“模型列表地址（OpenAI 兼容）”是否正确（通常以 /v1 结尾，将请求 /models）；也可以清空该地址改用主 Base URL，或手动填写模型 ID。左侧列表未改动；可修改后重试或继续手动填写。` | 同上 |

- 通用外壳：成功 = `${summary}。已替换左侧模型列表；点击“保存供应商”后才会写入供应商库。`；取消 = `${summary}。左侧列表未改动。`（summary 原型为「拉取已取消」）；空 = `${summary}。左侧列表未改动；可稍后重试或继续手动填写。`；其它失败 = `${summary}。左侧列表未改动；可修改后重试或继续手动填写。`。真实后端 summary 自带句末标点时注意不要出现重复句号（原型 summary 都不带句号）。
- 原型模拟规则（**不要照搬**）：点击拉取先校验 Key 非空、`normalizeBaseUrl(base_url)`、`validateBaseForClaude(base)`、`normalizeModelsUrl(models_url)`；通过后置 `fetching`，1500ms 后按 `/invalid/i.test(key)` → 认证失败；否则 `/fail/i.test(base_url)` → 接口失败（按有无 `models_url` 二选一）；否则成功返回去重后的演示模型（编辑已有供应商时以现有 `current.models` 为底，若设置了自定义 `models_url` 仍返回现有列表；上限 5000 条）。取消在第二次点击后 320ms 落 `cancelled`。真实实现应调用 `GET {models_url}/models` 或 `{Base URL}/v1/models`（自动翻页、单次响应上限、15 秒总预算等按真实 `netcheck` 契约），取消应真正中止请求；失败/取消/空结果绝不覆盖左侧模型列表。
- 锁定期间（`renderEditorBusy`）：`#editName #editUrl #editModelsUrl #editAuth #editKey #editModels` 全部 `disabled=true`；`#saveProviderBtn`、`#cancelEditBtn` disabled；`#fetchModelsBtn` 仅 cancelRequested 时 disabled；`#copyKeyBtn` 若可见强制 `disabled=false`，复制对象是已保存 Key，与当前输入框内容无关。结束时全部恢复。
- 编辑已有供应商时原型实测：拉取期间 Key 输入仍显示掩码文本且禁用；复制钮可点；拉取成功提示「成功获取 3 个模型。…」，模型框替换为三行标准 ID；保存后 toast 成功并回主界面。

### 4.11 校验错误文案全集

所有保存校验错误先由 `validateDraft()` 抛出，`onSaveProvider()` 捕获后 `msg = '保存失败：' + e.message`，同时写入 `#editErrorText`（内联）并 `openDialog({title:'无法保存供应商', message:msg, iconName:'alert', actions:[知道了]})`。拉取前校验由 `startFetch()` 捕获，`msg = '无法拉取：' + e.message`，只写入拉取卡片的 `#fetchStatus`（加 `tone-danger`，文本在 `#fetchStatusText`），不弹窗、不写 `#editError`。以下为 `e.message` 原文：

| 校验器 | 触发条件 | 原文 |
| --- | --- | --- |
| `validateDraft` | 名称 `trim()` 后为空 | `供应商名称不能为空` |
| `validateDraft` | 名称 `Array.from(name).length > 80` 或含 C0/DEL 控制字符 | `供应商名称最多 80 个字符，且不能包含控制字符` |
| `normalizeBaseUrl`（先 `trim`） | 空串 | `Base URL 不能为空` |
| 同上 | 长度 > 2048 | `Base URL 过长` |
| 同上 | 含空白、C0/DEL 控制字符或反斜杠 | `Base URL 不能包含空白、控制字符或反斜杠` |
| 同上 | 含 `?` 或 `#` | `Base URL 不能包含查询参数或片段` |
| 同上 | 不以 `https://` 开头（且非合法 `http://` 候选） | `Base URL 必须以 https:// 开头（本机回环或局域网私有地址可用 http://）` |
| 同上 | 取 `://` 后第一段 authority 为空，或解析出的 host 为空 | `Base URL 缺少主机名` |
| 同上 | authority 含 `@` | `Base URL 不能内嵌用户名或密码` |
| 同上 | `[` 起头的 IPv6 无 `]`、`]` 后紧跟非 `:` 字符 | `Base URL 的 IPv6 主机格式不正确` |
| 同上 | 端口文本不是纯数字或 `Number > 65535` | `Base URL 的端口格式不正确` |
| 同上（仅 `http://`） | host 不是 `localhost`（忽略大小写）、不是合法私网 IPv4（127.0.0.0/8、10.0.0.0/8、172.16.0.0/12、192.168.0.0/16；各段 ≤255），也不是 IPv6 `::1` 或以 `fc`/`fd` 开头 | `为避免明文传输 Key，http:// 仅允许本机回环或局域网私有地址（10.0.0.0/8、172.16.0.0/12、192.168.0.0/16、IPv6 ULA）` |
| `normalizeBaseUrl` 成功后 | 合法时返回 `scheme + '://' + rest去掉末尾全部斜杠`（保留大小写、路径、端口写法） | — |
| `validateBaseForClaude` | 规范化后的 base，其路径（`://` 后按 `/` 切分并去掉首段）等于 `v1` 或以 `/v1` 结尾（忽略大小写） | `Base URL 不能以 /v1 结尾：Claude Code 会再追加 /v1/messages。请改用 Anthropic 兼容地址（例如 MiniMax 为 https://api.minimax.cn/anthropic），并按供应商文档选择认证方式` |
| `normalizeModelsUrl` | `trim` 后为空 | 返回 `null`（合法：表示不单独设置） |
| 同上 | 非空时复用 `normalizeBaseUrl`，把消息里的 `Base URL` 全替换为 `模型列表地址`；若替换后的消息不含「模型列表地址」则前置 `模型列表地址无效：` | 例：`模型列表地址 过长`、`模型列表地址 不能包含空白、控制字符或反斜杠`、`模型列表地址 不能包含查询参数或片段`、`模型列表地址 必须以 https:// 开头（本机回环或局域网私有地址可用 http://）`、`模型列表地址 缺少主机名`、`模型列表地址 不能内嵌用户名或密码`、`模型列表地址 的 IPv6 主机格式不正确`、`模型列表地址 的端口格式不正确`；私网限制那条因原文无「Base URL」会变成 `模型列表地址无效：为避免明文传输 Key，http:// 仅允许本机回环或局域网私有地址（10.0.0.0/8、172.16.0.0/12、192.168.0.0/16、IPv6 ULA）` |
| 同上规范化 | 若结果忽略大小写以 `/models` 结尾：去掉末尾 7 个字符再剥末尾斜杠；否则只剥末尾斜杠；返回保留原大小写的基址 | — |
| `validateDraft` / `startFetch` | `api_key.trim()` 为空。**保存**报下面第一条；**拉取**报带后半句那条 | `API Key / Token 不能为空`<br>`API Key / Token 不能为空，请先填写 Key。` |
| `validateDraft` | Key 长度 > 8192 或含控制字符 | `API Key / Token 不能包含控制字符且不能过长` |
| `parseModelsText` | 按 `[\r\n]+` 拆行、`trim`、跳空行后，某行长度 > 200（JS UTF-16 单元） | `模型 ID 最长 200 个字符` |
| `validateDraft` | 解析后没有任何模型 | `至少填写一个模型` |
| `onSaveProvider` | 编辑目标已不在库中 | `保存失败：该供应商已不存在。`（内联+模态，已是完整显示句） |
| `onCopyKey` | 编辑态不存在正在编辑的已有供应商（防御） | `请先保存供应商，再复制已保存的 Key。`（仅内联 `#editError`） |
| `onCopyKey` | 正在编辑的供应商已不在库中 | `该供应商已不存在，无法复制 Key。`（仅内联 `#editError`） |

补充：`parseModelsText` 成功时对模型 ID **去重并保持首次出现顺序**（同一行多次只留第一个），忽略空行，行的首尾空白被 trim。`validateDraft` 返回 `{name, base_url, models_url, auth, api_key, models}` 规范化结果。上述文案是原型与原工具一致的校验措辞；成品若由后端校验，优先原样显示后端返回的同一套消息。

### 4.12 计时与动效汇总

| 项 | 原型值（设计意图） | 真实产品映射 |
| --- | --- | --- |
| 通用按钮/行/输入过渡 | `background,border-color,color,box-shadow,transform` 各 `150ms cubic-bezier(.2,0,0,1)` | 同左；原生可用等价缓动或即时切换 |
| toast 进入 | `240ms cubic-bezier(.2,0,0,1)`，向上淡入 8px | 同左 |
| toast 停留 | error 8000ms；其它 5600ms | 同左；新消息覆盖旧消息并重置计时 |
| 复制反馈 | 「已复制」1600ms 后还原 | 真实剪贴板写入成功后显示同反馈 |
| Key 检测模拟 | 1500ms 自动可用；取消后 450ms 落定 | 真实异步时长；不设假延迟 |
| 拉取模拟 | 1500ms 返回；取消后 320ms 落定；等待提示写「最多等待 15 秒」 | 真实网络时长（默认总预算 15s，可取消即中止） |
| `.spin` 转圈 | 16×16、2px 环、`spinActor .8s linear infinite` | 同左；减少动效时停转/近似静止 |
| `prefers-reduced-motion` | 动画与过渡时长全部压到 `.01ms !important` | 原生若有系统减少动效偏好则禁用过渡/转圈动画 |

## 5. 交互约定（hover / active / disabled / focus / 选中）

### 5.1 焦点环、键盘与焦点归还

- 全局键盘焦点：`:where(button, input, select, textarea):focus-visible { outline:2px solid var(--accent); outline-offset:2px }`。实测按钮键盘 Tab 聚焦后 `outline:2px solid rgb(155,91,50); outline-offset:2px`；不占布局、圆角外描边随元素形状。`outline-offset:2` 可能超出列表滚动容器，`.provider-list/.model-list` 的 `padding:2px;margin:-2px` 就是为此预留；原生绘制焦点框时不要裁掉它。
- 输入类控件获得 `:focus-visible` 时更细：`outline:none; border-color:var(--accent); box-shadow:var(--focus-ring)` = 边框 `#9b5b32` + 外圈 `0 0 0 4px rgba(155,91,50,.24)`。鼠标聚焦与键盘聚焦输入框都显示该环（实测点击 `#editKey` 后同款）；脚本打开编辑页对 `#editName` 的初始聚焦不带环（`:focus-visible` 不匹配），首次 Tab 到 `#editUrl` 即出现环。原生实现建议：键盘/输入光标在控件内时显示与 focus-visible 一致的强调边+外发光。
- `.toast-close:focus-visible { outline-color: var(--surface-warm) }`（深底上用暖白描边）。`.skip-link:focus { top:12px }`（Tab 首站可见，平时藏在视口外 top −64）。
- 列表方向键：`#providerList` 与 `#modelList` 的 `keydown` 监听 `ArrowDown / ArrowUp / Home / End`（检测中或其它键忽略）。当前焦点在行上时以该行为基准；否则从 `aria-selected="true"` 的行起（找不到取 0）。下一个索引：Home→0，End→末项，ArrowDown→`(i+1)%n`，ArrowUp→`(i-1+n)%n`（循环）；`preventDefault()` 后 `rows[next].focus()` 并立即执行对应的 `selectProvider` / `selectModel`，所以键盘移动即改变选中、右侧档案/状态行/按钮实时联动。行禁用时不响应。Enter/Space 由原生 button 触发 click 选中。
- 双击供应商行：`selectProvider(id)` 成功（非检测中）后立刻 `openEditor(p)`；双击模型无特殊行为。编辑/新增入口：按钮点击。
- 模态：原生 `<dialog>.showModal()` 焦点陷阱；打开时聚焦动作区按钮（删除确认默认聚焦「取消」，普通提示默认聚焦「知道了」）；Esc 触发 `cancel` → 关闭；删除确认的 `close` 若未点确认按取消处理。「知道了」点击执行回调（如有）后关闭。
- Esc 全局监听：若 `#toast` 可见则隐藏 toast（不加 `preventDefault`；同时有模态打开时原生 dialog 自己处理 Esc）。编辑页 Esc **不会**退出（尽管注释提到可作取消；实现仅隐藏 toast），退出用「取消」或保存成功。
- 焦点归还：编辑器打开后 `name.focus(); name.select()`；关闭（取消或保存）后 `requestAnimationFrame` 聚焦选中的供应商行（若无则 `#addProviderBtn`）。原型实测保存后 `activeElement` 为选中的 `.provider-row`。删除确认取消后焦点由浏览器还原到触发按钮。
- 语义标记：两列表 `role="listbox"`，行 `role="option" aria-selected="true|false"`；徽标与 toast `role="status" aria-live="polite"`；`#checkLine role="status" aria-live="polite"`、`#fetchStatus role="status" aria-live="polite"`；hero 警告、内联编辑错误 `role="alert"`；dialog `aria-labelledby="modalTitle" aria-describedby="modalMessage"`；`<main id="mainContent" tabindex="-1">` 作为 skip-link 目标；toast-close `aria-label="关闭提示"`；装饰图标与 svg sprite `aria-hidden="true"`。原型检查中测试钮 `aria-busy="true"`，结束移除。原生 Win32 用等价无障碍/UIA 名称与实时区域通报。

### 5.2 按钮状态矩阵

通用 `.btn`：`inline-flex;align-items:center;justify-content:center;gap:8px;min-height:44px;padding:0 16px;border:1px solid transparent;border-radius:16px;font-size:14px;font-weight:650;line-height:1;white-space:nowrap;user-select:none;cursor:pointer`；过渡 `background,border-color,color,box-shadow,transform` 全部 `150ms var(--ease-standard)`。`:active:not(:disabled) { transform:translateY(1px) }`（所有变体的按下反馈）。hover/active 规则均带 `:not(:disabled)`：禁用时悬停不变色。`font-weight:650` 为可变字重语义；原生无 650 字重时取 600 或 650（SemiBold/Bold 间按字体可用性，以视觉相近优先，参考表实测来自浏览器合成）。

| 变体 | 常态 | hover（可用时） | active（可用时） | disabled |
| --- | --- | --- | --- | --- |
| `.btn-primary` | 底 `--accent #9b5b32`，边同色，字 `#ffffff`；padding 左右20；投影 `rgba(155,91,50,.90) 0 12px 24px -14px`（deck 下 min-height46） | 底/边 `--accent-hover #8a512c`，字白，投影不变 | 底/边 `--accent-active #7e4927`，字白，投影不变，另整体下移1px | opacity .42，`box-shadow:none`，字仍白但随整体变淡；底声明仍 accent。not-allowed |
| `.btn-outline` | 底 `--surface #fffdf8`，边 `#b0a598`（border mix22%），字 `--fg #201914` | 底 `--surface-warm #f1e3cf`，边 `#93897e`（mix36%），字 `--fg` | 无独立变色，仅下移1px（若同时仍悬停则保持 hover 色） | 同上 opacity .42、投影 none、not-allowed；声明底/边/字不变 |
| `.btn-soft` | 底 `#f7eee0`，边 `--border-soft #eee4d7`，字 `--fg-2 #4c4037` | 底 `--surface-warm #f1e3cf`，边 `--border #ded2c3`，字 `--fg #201914` | 仅下移1px | opacity .42；声明色不变 |
| `.btn-ghost` | 透明底、透明边（占1px），字 `--fg-2 #4c4037` | 底 `rgba(241,227,207,.72)`，字 `--fg #201914`，边仍透明 | 仅下移1px | opacity .42，bg 仍透明（悬停不变） |
| `.btn-danger`（仅模态确认删除） | 底/边 `--danger #b33a3a`，字 `#fff` | 底/边 `#a03333`（danger 混黑8%），字白 | 仅下移1px（无额外深色） | opacity .42、`box-shadow:none`；合成约 #dfaba8/#fffefb |
| `.btn-small`（编辑/删除） | 在 ghost 基础上 `min-height:44px;padding:0 10px;border-radius:10px;font-size:13px;gap:6px`；图标16×16 | 同 ghost hover（实测底 rgba(241,227,207,.72)、字 fg） | 同 btn 下移1px | 同 `.btn:disabled` |
| `.copy-btn`（复制 Key） | 见 §3.4：底 `#fbf6ee` 边 `#eee4d7` 字 fg-2，12px/650，radius10，padding 0 11，gap6，图标14 | 底 `#f1e3cf` 边 `#ded2c3` 字 fg | 同 btn 下移1px | 原型不主动禁用；`.is-copied` 覆盖为绿系（见 §1.4-D），`opacity:1` |
| `.deck-actions .btn` | 左右 padding 14（primary 20）；primary min-height46 | 同各自变体 | 同各自变体 | 同上；检测中所有 deck 按钮 disabled（测试钮按钮态例外见 §4.9） |

### 5.3 禁用与锁定矩阵

**主界面（`renderControlStates()`）**——`checking = !!state.checking`；`hasProvider = !!currentProvider()`；`hasModel = hasProvider && selectedModel && p.models.includes(selectedModel)`：

| 状态 | 刷新 | 新增 | 编辑 | 删除 | 撤销 | 测试 | 应用 | 供应商/模型行 |
| --- | --- | --- | --- | --- | --- | --- | --- | --- |
| 非检测，有供应商+有效模型，有历史（初始演示） | 可用 | 可用 | 可用 | 可用 | 可用 | 可用（outline） | 可用（primary） | 可用 |
| 非检测，无历史（如用户删光或撤销到底） | 可用 | 可用 | 视供应商 | 视供应商 | **禁用**（opacity .42） | 可用 | 可用 | 可用 |
| 非检测，无供应商 | 可用 | 可用 | 禁用 | 禁用 | 视历史 | 禁用 | 禁用 | 无行 |
| 非检测，有供应商但无有效模型 | 可用 | 可用 | 可用 | 可用 | 视历史 | 禁用 | 禁用 | 模型可能为空态 |
| Key 检测中（含取消请求中） | **禁用** + `.is-busy` 隐藏图标、文案仍「刷新」 | **禁用** | **禁用** | **禁用** | **禁用** | 特例：取消前可用且软底「取消检测」+ x；请求取消后禁用并换 spinner | **禁用** | 全部 `disabled`，整行 opacity .42、not-allowed |

- 会话守卫 `busy` / `unknown` **不会**把应用或撤销预先置灰；它们保持可用，点击后由 `guardErrorText()` 拒绝：error toast + 对应模态，不修改配置。这是原型也是真实产品必须保留的「点击时二次守卫」语义（守卫状态可能在用户停留期间变化）。`idle` 放行。
- 禁用态视觉统一：整控件 opacity .42、`box-shadow:none`、`cursor:not-allowed`；行禁用由 `.provider-row:disabled,.model-row:disabled` 同一规则处理；原底色/文字/勾选不换色，只整体淡出并禁止悬停高亮。禁用控件不能聚焦/触发点击，不响应方向键选择。
- 编辑页锁定矩阵（`renderEditorBusy()`，拉取期间）：`#editName #editUrl #editModelsUrl #editAuth #editKey #editModels` 禁用（opacity .52、底 `#fcf8f1`、not-allowed）；`#saveProviderBtn #cancelEditBtn` 禁用（opacity .42、投影移除、not-allowed）；`#fetchModelsBtn` 取消请求前保持可用（软高亮 `.is-active`），请求取消后禁用 opacity .42；`#copyKeyBtn` 若可见保持可用。拉取结束（成功/失败/取消）全部恢复。原型 `onSaveProvider` 在 fetching 时直接 return，`closeEditor` 同样防护；真实产品也必须保证进行中的请求不能被重复提交或关页丢失。

### 5.4 列表选中、悬停、点击与滚动

- 供应商行：默认透明底/透明边，头像奶油底；**hover**（未选中、可用）底 `#f7efe1`、meta 变 `--fg-2`、空心勾圈边框 `#7a6d63`；**选中**底 `--surface-warm #f1e3cf`、边 `--border #ded2c3`、头像变深烘底白字、勾圈深底白勾、meta `--fg-2`。选中后再 hover：底被 hover 规则提亮为 `#f7efe1`，边框/头像/勾仍为选中态（实测）。
- 模型行：默认透明底/透明边、字 `--fg-2`、空心勾边 `--border`；**hover** 底 `#f7efe1`、字变 `--fg`、勾圈仍空心且边不变；**选中**底 `#f1e3cf`、边 `#ded2c3`、字 `--fg`、勾圈深底白勾；选中后再 hover 底同样暂时变 `#f7efe1`。字重不随状态变化。
- 单击切换选中即时联动：供应商 → 模型列表重绘并默认选其首项、连接档案重绘、检查行可能变成「上次检测（非当前选择）」、按钮可用性更新；模型 → 只更新选中态、检查行新旧前缀判断、按钮。检测中行整体被 disabled，点击/双击/方向键均不生效。
- 滚动：列表 `overflow-y:auto;scrollbar-width:thin;scrollbar-color:var(--border) transparent`，供应商上限 204px、模型上限 214px；滚动只发生在栏内，列头、底部操作条不动。选择长名称/长模型 ID 时 `overflow-wrap:anywhere` 允许折行并增高行（`min-height` 而非固定高度），不横向溢出。模型/端点的长文本同理（hero、detail、toast）。
- 编辑页切换文案与状态见 §4.10；返回主界面后选中供应商/模型保持 `renderMain()` 结果并把焦点放到选中行。

### 5.5 输入框 / 下拉 / 文本域状态

| 状态 | 样式（`.input/.select/.textarea` 共用，特例注明） |
| --- | --- |
| 默认 | 底 `#fdfaf3`（bg 48% + surface），1px 边 `--border #ded2c3`，圆角13，字 `--fg`；输入类 44px 高（textarea 176px）；placeholder `--muted #7a6d63` 不透明 |
| hover（可用） | 边 `color-mix(in oklab, var(--border), var(--fg) 26%)` ≈ `#a89d90`（实测可能显示 oklab 原值）；底/字不变；textarea/select 同规则 |
| 键盘/点击聚焦 | 边 `--accent #9b5b32` + `box-shadow:0 0 0 4px rgba(155,91,50,.24)`；`outline:none`；hover + focused 时边仍 accent；过渡 border-color/box-shadow/background 150ms |
| disabled（拉取中） | `opacity:.52;cursor:not-allowed;background:#fcf8f1`；边保持 `--border`，placeholder/值随整体淡出；不响应输入；select 仍显示当前选项，textarea 仍显示手填文本 |
| `.input.mono` | SF Mono 13px / 行高19.5 / 字距-.13px（URL、模型列表地址） |
| `.input.secret` / `.is-masked` | SF Mono 14px / 行高21 / 字距+.28px；`is-masked` 字色 `--fg-2`（编辑初始掩码文本）；聚焦后移除类回到 `--fg` 并用 `type=password` 圆点 |
| select | `appearance:none` 去掉原生箭头，自绘 `#i-chevron` 16×16 位于右侧13px 垂直居中，颜色 `--muted`，不截获鼠标；右侧预留 padding38px |
| textarea | 行高1.7（22.1px），字距-.13px，padding 11px 14px，`resize:vertical`，细滚动条滑块 `--border`；placeholder 可多行 |
| 全局选区 | `::selection` 底 `#dcc0a7` 字 `#201914` |

- Key 输入框完整焦点行为（编辑已有）：初始 `type=text` + 掩码值 + `is-masked` → 任一聚焦方式（鼠标/键盘）触发 `focus` → 清空可见掩码、`type=password`、去 `is-masked`、边框+焦点环出现；输入的字符只显示为圆点；提示仍为「留空保留现有 Key」；失焦不恢复掩码（保持密码框，空值保存时沿用已保存 Key；输入了新值则用新值）。新增态始终 `type=password` 空白+占位符。真实产品按相同交互把新 Key 写入真实库，绝不把已保存明文回填到可见控件；掩码串仅用于展示/占位。
- 点击复制钮不会改变 Key 输入框的掩码/UIA 值；只更新按钮为「已复制」1600ms。

### 5.6 浮层交互与动效

- toast：任意时刻可由 `showToast` 替换文本/图标并重置 240ms 入场上滑淡入动画与计时；非 error 5.6s、error 8s 自动消失；点关闭钮或 Esc 立即隐藏；`hidden` 用 `display:none!important`。toast 不抢焦点（`role=status` 非阻塞）。真实产品错误提示保留到 8s 且同样在适当位置留可追溯信息（原型对内联/模态双写只用于保存报错，其它错误为 toast+可能的模态）。
- 模态：顶层居中、遮罩 `rgba(32,25,20,.52)+blur(3px)` 覆盖全屏含 toast（实测打开删除确认时底部 toast 被压暗模糊）；动作按钮悬停/按下/聚焦遵循 §5.2；不提供右上角 X；背景交互被原生 dialog 阻断。删除确认成功后弹 success toast 并回到主界面更新；取消无任何状态变化。
- 减少动效：`@media (prefers-reduced-motion: reduce)` 下所有元素动画/过渡缩到 `.01ms !important`（入场位移几乎瞬时）；原生遵守系统「显示动画」关闭时同理。

---

## 6. 验收清单（逐项勾选）

**A. Token 与颜色**
- [ ] 六个核心色、辅助色、语义色值与 §1.1 一致；深色块文字只用 surface 及透明度混合，无新色相；未出现渐变按钮、玻璃拟态、emoji。
- [ ] 主按钮 hover `#8a512c` / active `#7e4927`；描边按钮 hover 底 `#f1e3cf` 边 `#93897e`；幽灵 hover `rgba(241,227,207,.72)`；柔和 hover `#f1e3cf` 边 `#ded2c3`；危险 hover `#a03333`。
- [ ] 徽标三态（success/danger/warning）文字、底、边、圆点及 4px 光晕与 §1.4-C 一致；状态带成功/警告/危险/信息文字使用混合后的深色（如 `#41613a`、`#7c5327`、`#8a3330`、`#7b4a2b`），不是原色浅底小字。
- [ ] 焦点环 2px `--accent` offset2（按钮）/ 边框 accent + 4px `rgba(155,91,50,.24)`（输入）；选区底 `#dcc0a7`。
- [ ] 禁用态整控件 opacity .42、无投影；输入框禁用 opacity .52、底 `#fcf8f1`。

**B. 主界面 1440×1000**
- [ ] app 宽 1180 居中（x130..1310），上内边距18/下20；顶栏 y18..62 高44；hero y78..304.78 高226.78；工作台 y322.78..838.8；页面不滚动。
- [ ] 品牌标 44×44 圆角16 赤陶底白标；主名19/700、副标11.5/.12em muted 且**已替换演示字样**。
- [ ] hero：左列宽583.19 主模型衬线 51.12px/53.676/400/-1.278px 暖白；右列宽496.81 左边线15%白、padding-left28；Base URL 与认证 Key 标签11/500/.1em/66%白，值等宽13/1.55；字段间距8；槽位三列各288、键10.5/65%白、值12.5/暖白；只读胶囊、光环位置与透明度正确。
- [ ] 工作台头部 padding `15 24 14 28`，标题19/700，说明13 muted；新增按钮 44 高软底 130 宽（字体度量容差）。
- [ ] 三栏 286/318/574，竖分隔 x417、x735 为 1px `--eee4d7`；列头三栏同一水平线；行首 y471.67。
- [ ] 供应商行 60 高、234 宽、gap6、padding 9/11、圆角16、gap11；头像36圆角12、选中反色；名称14.5/650、元信息11.5；勾圈20（模型18）选中深底白勾；编辑/删除幽灵小按钮 44 高圆角10；「双击可编辑」11px muted 右靠。
- [ ] 模型行 44 高、269 宽、圆角13、padding 8/11、gap10，ID 等宽12.5；选中暖底暖边+勾；未选字 fg-2。
- [ ] 连接档案 8 字段齐全（含**模型数**）：名称19/700；ID 等宽11 胶囊；dt 11/500/.06em muted；dd 13.5/1.55 fg；代码等宽12/1.6/-.12px；两列各249.5 gap22 行距10；API Key/地址规则与空值回退正确；模型列表地址默认文案与 `OpenAI 兼容` inline-tag 或「未单独设置（沿用主 Base URL 的 /v1/models）」正确；补入模型数后 1440×1000 仍完整可见不溢出。
- [ ] 底部操作台高约95（内容增长可撑高）、浅暖底 `#fcf8f1`、顶边线、padding `14 24 14 28` gap22；状态带三行 12.5/1.55 gap4，首行加粗 fg，图标15×15 上偏2px；三按钮：幽灵撤销140×44、描边测试约142×44、赤陶主按钮约218×46 箭头在右、圆角16 gap8、主按钮带投影。
- [ ] toast 底部居中 fixed bottom24、z60、最大宽780、深底暖白字、圆角16、阴影 elev-raised、图标18暖色、关闭44×44、单行高48；error 8s/其它5.6s；模态 464 宽圆角24、标题20/700、正文14/1.75 fg-2、内边距26/26/22、遮罩52%+3px 模糊；删除确认危险图标底 `#f8ebe7` 字 danger、取消/确认按钮正确，默认焦点取消。

**C. 编辑页**
- [ ] 同窗口切页：主页面隐藏、顶栏保留；卡片 (130,78,1180×817.23)，1440×1000 无滚动；footer 不吸底、整页随窗口变矮滚动；取消/保存后回主界面并聚焦选中行。
- [ ] editor hero 127.19 高：padding `17 32 15`，eyebrow 下边距8、胶囊「资料编辑」、标题30/700/38.1/-0.3px、lead 13.5/1.6/78%白 max-width620、光环390×390；新/旧标题正确。
- [ ] 三节左说明184 + gap28 + 右字段902；分隔线仅在第2、3节顶；第一节 padding-top17，其余 padding15 0；编号等宽11 muted 带14×1短横；h3 17/700/23.8、说明12.5/1.65 muted；节起止 y206.19/438.81/589.23/底823.23。
- [ ] 名称/URL 行 256.94+16+629.06；认证/Key 行 264+16+622；标签13/650、普通标签带22高下距5、认证行标签带44高下距3；输入框44高圆角13底 `#fdfaf3` 边 `--border` padding 水平14；URL/模型地址等宽13；Key 等宽14字距.28；下拉自绘 chevron；textarea 614×176 等宽13行高22.1 padding 11/14 resize vertical。
- [ ] 提示12/1.55 muted 上距4，`code` 等宽11.5；key-hint fg-2；新增/编辑 hint 文案正确；复制钮仅编辑态显示在 API Key 标签带右端，44高圆角10 bg底 fg-2字，点击「已复制」绿系1600ms、禁用态不受拉取影响。
- [ ] Key 新增密码框空白；编辑初始 text+掩码字色 fg-2；点击/聚焦立刻清空转 password 去掩码类，输入圆点；留空保留行为说明正确。
- [ ] 模型目录左列614 + gap16 + aside 272；aside 圆角16底 `#f8f0e4` padding15 min-height176；拉取按钮 240×44 白底描边，含云标；状态行13/1.68 gap8 图标16 上偏4px；caption 11.5/1.55 fg-2 吸底；忙碌时按钮 `#f5eada` + spinner 替换云标 + 标签「取消拉取」，取消请求禁用+「正在取消…」；状态文案/颜色/图标全表一致。
- [ ] footer 高71 padding `12 32` 顶边线 `#fcf8f1`；说明12/1.6 muted gap7 图标14；错误内联13/600 `#8d3431` 上图标16 mt3 下距6；按钮「取消」幽灵62×44 + 8 +「保存供应商」主按钮138×46 对勾在左；拉取中均禁用。

**D. 文案 / 状态 / 交互**
- [ ] 会话徽标三态文案与守卫行/图标色调/长句标点完全一致；忙碌/无法确认时不预先禁用应用/撤销，点击弹对应标题正文并 toast。
- [ ] Hero 空态「未设置」、双认证歧义原文、槽位隐藏条件、maskKey 三规则正确；警告条接口已接入真实告警而不是永远隐藏。
- [ ] 供应商/模型空态三套文案、计数单位「家/个/—」、头像首字回退「供」、meta `${n} 个模型` 正确。
- [ ] 连接档案 8 标签（含模型数）与空值显示逐项正确，掩码永不明文。
- [ ] 状态带上次切换有/无历史两句；Key 检测六种展示行（未检测/检测中/正在取消/可用/已取消/过期结果前缀）颜色与图标正确；真实更多终态按映射落色。
- [ ] toast 17 条文案、图标映射、时长、关闭钮、Esc、替换重置正确；4 类模态标题正文按钮焦点与关闭语义正确；保存错误内联+模态同句。
- [ ] 按钮加载/取消：刷新 `.is-busy` 隐图标不改字；测试变 soft+x「取消检测」→ spinner+禁用；拉取「取消拉取」→「正在取消…」；复制「已复制」；应用/保存无虚构 loading 文案；所有禁用条件矩阵正确。
- [ ] 校验错误文案（§4.11）与真实后端一致；保存与拉取前缀不同；拉取失败/取消/空结果不覆盖手填模型；成功只填编辑框、保存才写库。
- [ ] 悬停/按下/焦点/选中/禁用状态按 §5 实现；键盘方向键/Home/End/双击/Esc/焦点归还/跳转链接可用；长端点与长名称换行不截断、不横向溢出。

---

## 附录 A：SVG 图标 sprite（`target/ui-ref/sprite.txt`）

统一 24×24 viewBox、线性描边（`.icon` 默认 18px、stroke-width 1.8、round 线帽/连接、`fill:none`、`stroke:currentColor`），特殊尺寸见各节。共 20 个符号：

| 符号 id | 形态要点 | 使用位置 |
| --- | --- | --- |
| `i-refresh` | 不闭合圆弧箭头（回转刷新） | 顶栏刷新按钮 |
| `i-plus` | 十字加号 | 新增供应商 |
| `i-pencil` | 斜铅笔+底线 | 编辑按钮 |
| `i-trash` | 垃圾桶带竖线 | 删除按钮、删除确认模态图标（21px） |
| `i-check` | 对勾 | 行选中勾（12/11px，stroke2.4）、保存供应商按钮18px |
| `i-check-circle` | 圆环内对勾 | toast success、Key 检测可用图标、拉取成功状态 |
| `i-shield` | 盾牌内对勾 | 守卫空闲行图标、编辑页说明 `.editor-note` |
| `i-history` | 逆时针历史钟箭头 | 上次切换行 |
| `i-key` | 钥匙圆环+齿 | 测试按钮、Key 检测默认/取消态图标 |
| `i-alert` | 三角感叹号 | toast warning/error、守卫忙碌/无法确认、检查行 info/warning/danger、hero 警告、内联错误、模态、拉取失败/警告状态 |
| `i-info` | 圆环内 i | toast info/neutral、拉取状态 neutral/info |
| `i-x` | 叉号 | 测试按钮取消态图标、toast 关闭 |
| `i-copy` | 两层重叠文档 | 复制 Key 按钮（14px） |
| `i-arrow` | 右箭头 | 应用主按钮尾部（18px） |
| `i-undo` | 回弯箭头 | 撤销按钮 |
| `i-lock` | 闭合挂锁 | 连接档案列头「只读」（13px） |
| `i-cloud` | 云+向下箭头 | 拉取按钮云标（拉取中隐藏） |
| `i-chevron` | 向下折线 | 下拉自绘箭头（16px） |
| `i-inbox` | 收件托盘方框 | 所有 `.empty-state`（24px，muted） |
| `i-arrow-up` | 右上斜箭头方框 | sprite 保留，当前流程未引用 |

另有品牌标（非 sprite，见 §2.2）：三条横线+三圆点、stroke-width 1.9。所有装饰性图标 `aria-hidden="true"`。

## 附录 B：原型初始演示状态（验收对照预览图用）

| 项 | 演示值 |
| --- | --- |
| 供应商库（顺序） | ① id1「主力工作台」`https://api.example.com/anthropic`，models_url=null，auth=`bearer`，3 模型 `claude-opus-5-5 / claude-sonnet-5-5 / claude-haiku-5-5`<br>② id2「团队中转」`https://relay.example.com/anthropic`，models_url=null，auth=`apikey`，模型顺序 `claude-sonnet-5-5 / claude-haiku-5-5 / claude-opus-5-5`<br>③ id3「本机实验网关」`http://192.168.1.12:3425`，models_url=`http://192.168.1.12:8000/v1`，auth=`bearer`，模型 `local-coder-32b / local-reasoner-14b / qwen3-coder-next` |
| 初始选中 | 供应商 id1「主力工作台」；模型 `claude-opus-5-5`（其首项） |
| 初始当前 Claude 配置 | `primary_model=claude-sonnet-5-5`，`base_url=https://api.example.com/anthropic`，`auth_token=sk-ant-demo-7f3a9c2e-4b1d-4e2f-9a7c-000000000000`，`api_key=null`；槽位 3 项见 §4.3 |
| 初始历史 | 1 条：`主力工作台 / claude-sonnet-5-5 / 2026-12-18 14:32:08`，before 为团队中转配置（relay URL、apikey、主模型 haiku、原三槽位）。故初始撤销可用；撤销后回到该快照。 |
| 初始守卫 | `idle`：无进程，徽标 success 空闲，文案见 §4.2 |
| 初始 lastCheck | `null`：Key 检测尚未检测 |
| 页面 | `main`，toast/modal 隐藏，编辑页 hidden |
| 连接档案（id1 选中时） | 名称主力工作台；ID 1；Base URL `https://api.example.com/anthropic`；Messages 端点 `https://api.example.com/anthropic/v1/messages`；认证方式「Bearer 认证（AUTH_TOKEN）」；API Key `sk-ant-dem***************`；模型列表地址默认说明；模型数 3（待补字段）。切到 id2 时 API Key `sk-team-de***************`（TEAM_KEY 前10码 `sk-team-de` + 15 星）、认证方式变「API Key 认证（x-api-key）」、Messages 端点 `https://relay.example.com/anthropic/v1/messages`、模型列表地址仍为「未单独设置（沿用主 Base URL 的 /v1/models）」。切到 id3 时 Base URL `http://192.168.1.12:3425`、Messages 端点 `http://192.168.1.12:3425/v1/messages`、API Key `local-demo***************`（LOCAL_KEY 前10码 `local-demo` + 15 星）、模型列表地址显示 `http://192.168.1.12:8000/v1/models` + `OpenAI 兼容` 标签。 |

> 以上演示数据仅用于设计走查与原型回归；成品实现严禁硬编码这些值，所有显示从真实状态读取。规范正文中的实测盒坐标/宽度均可在 1440×1000、DPR1、字体栈回退一致的环境复现；若系统字体不同，文本宽度会有几像素差异，属于允许的字体度量容差，布局间距、字号、行高、字重、颜色不得偏离。

## 附录 C：紧凑默认密度实施记录（2026-12-20）

正文 §1–附录 B 保留了浏览器高保真稿的历史量化基线；**当前 Win32 原生默认值以本附录及 `src/ui/theme.rs`、`src/ui/view.rs` 为准**。设计依据、逐项原文对照与风险见 `research/compact-ux-design.md`。本次只改密度与重复文案：两页导航、三栏工作台、编辑三节顺序、全部控件/快捷键/网络与写入语义不变；色板、渐变、圆角品牌层级、焦点环、图标与危险/忙碌/恢复提示均未删减。

### C.1 共享非颜色 token

- `theme::space::{S2,S4,S6,S8,S10,S12,S16,S20,S24}`（逻辑 px），间距只从阶梯取值；字形居中微调仍可局部使用 1–3px。
- `theme::control`：`ROW_PROVIDER=42`、`ROW_PROVIDER_BG=38`、`ROW_MODEL=26`、`ROW_MODEL_BG=24`、`AVATAR=24`、`LIST_GAP=2`、`INPUT=38`、`BUTTON_COMPACT=32`、`BUTTON=36`、`BUTTON_PRIMARY=38`、`COPY=24`、`WORKBENCH_INSET=16`。
- `WORKBENCH_TITLE_PX=18`、`WORKBENCH_TITLE_LH=23`、`MODAL_TITLE_PX=17`、`MODAL_TITLE_LH=23`、`MODAL_BODY_LH=20.5`。Provider 名称仍 13px、模型 ID 仍 12.5px mono、编辑标签 13px、hint ≥12px、正文/状态 ≥12.5px、主模型/编辑标题字号不变。

### C.2 主页面实施基线（逻辑 px，四槽位且各内容单行）

| 项目 | 默认 1252×920 | 原生下限 1000×720 | 宽屏 1920×1040 |
|---|---|---|---|
| Hero 外盒 y / 高 | 46 / **127** | 46 / **127** | 46 / **127.32** |
| 页顶、Hero–工作台、页底 | 8 / 8 / 8 | 同左 | 同左 |
| `wb_head` y / 高；三栏顶 | 182 / 44；226 | 同左 | 182.32 / 44；226.32 |
| 三栏高；供应商/模型视口 | 613；527 / 569 | 413；327 / 369 | 732.68；646.68 / 688.68 |
| 供应商 / 模型 / 详情列宽 | **267.96 / 316.68 / 633.36** | **224 / 260 / 482** | **300 / 420 / 1166** |
| 供应商 / 模型行宽 | 235.96 / 284.68 | 192 / 228 | 268 / 388 |
| 详情正文宽 | 601.36 | 450 | 1134 |
| 完整可见行数（供应商 / 模型） | **12 / 20** | **7 / 13** | **14 / 24** |
| 无槽位时完整可见行数 | **13 / 22**（Hero 80） | **8 / 15** | — |

- Hero：左右内边距 32→24，上下内边距 12→10，主列与连接列间距 28→24，槽位列距 18→16，分隔上下留白 10+8→8+6，槽位高仍 33，最小高 84→80。模型字号仍 `clamp(24, app_w×0.026, 36)`。
- 工作台：标题 20/25.65→18/23 Semibold，只保留一行；新增按钮 40→36。列头三列统一左右 16、顶 8、高 20、距列表 4，列表顶偏移 36→32；动作条顶距 8→6、高 40→36、底距 12→8，其中 Edit/Delete 仍 32 高并垂直居中。固定列 chrome：供应商 100→86、模型 52→44、详情 50→40。
- 列宽公式：供应商 `clamp(grid_w×.22,224,300)`，模型 `clamp(grid_w×.26,260,420)`，详情吃余量。默认详情正文比旧版少 28.72px；若真实长 URL 需要更宽详情，可只回退比例至 `.20/.24`，行密度收益不受影响（R1）。
- 列表：供应商槽 48→42、绘制胶囊 42→38、头像 26→24；名称盒 `bg.y+1` 高18，次行 `bg.y+19`；当前配置胶囊高 17，其他元信息盒 `bg.y+20.5` 高15；行距 3→2。模型槽 28→26、胶囊 26→24，行距同 token；字号、选中/悬停/按下/禁用透明度与指示图形不缩。槽位仍为两行内容，不新增 hover 提示或改变滚动输入步长。
- 底部命令栏：高 86→72，左右内边距 24/28→16，按钮间距 8→6；Apply 42→38、Undo/Test 40→36；状态仍 12.5px 三行，行高 19.375→18.6、行距 4→3（合计 61.8px，盒高62）。状态列左对齐到栏内16px；颜色、进行中/成功动画与省略保护不变。

### C.3 编辑页实施基线

- 卡片左右内容内边距统一 32→24；编号标题轨 `SECTION_HEAD_W 184→160`、字段间距 28→24。输入/认证/模板触发器高 `control::INPUT=38`；原生单行 EDIT 仍为 22.5px 并垂直居中，多行原生 EDIT 仍随外框且内边距不变。复制胶囊仍24。
- Hero 只保留 eyebrow、标题、新增态模板触发器；主标题字号不变，上下留白为 dense→roomy：顶 6→12、eyebrow 后 4→6、底 6→10。提示字号/行高不变；`label→input` 22→24、`input→hint` 2→3、两行字段间距 6→10。分区上下内边距：第1节 6→14 / 6→12，第2/3节 6→12 / 6→12。
- 模型文本域下限保持 dense140 / roomy176；右侧拉取按钮44→36，aside 内边距 8→12、状态间距 6→10、说明间距 8→10。底部保存 46→38、取消44→36、上下内边距统一10，最小内容高38；正常无错误时页脚实测高59。
- **自然排版实测（不经 `EditorGeometry::new` 的截断保护，EN/ZH、新建/编辑均相同外轮廓）**：

| 视口 | Hero | `content_height` 自然内容底边 | 余量 | 字段宽 | 文本域自然下限高 |
|---|---:|---:|---:|---:|---:|
| 1000×720 | 61.44 | **615.24** | 104.76 | 736 | 140 |
| 1252×920 | 78.89 | **721.69** | 198.31 | 988 | 176 |
| 1920×1040 | 83.60 | **726.40** | 313.60 | 1656 | 176 |

- 原调研稿曾把最小视口自然底边估为603.24；实施后按同一几何函数实测为615.24，仍完整落在720内。`EditorLineLimits` 保留为病态长动态文本的安全网；正常英/中静态文案与列出的正常拉取状态不会触发缩行或省略。
- **视口填充返工（见附录 D）：**上表是内容自然需要的高度，不是最终可见卡片底边。`content_height` 保留这一自然底边用于滚动与测量；可见 `card.h` 至少铺到 `height−PAGE_TOP`，多出的高度全部给第 03 节模型文本域和右侧拉取面板，页脚贴卡片底边。因此上表三档的可见卡片底边分别为 **712 / 912 / 1032**，不再在页脚下方留下大块空白。

### C.4 文案与浮层

- 主界面：删除工作标题导语、双击提示与详情「名称」标签；页脚状态去掉重复问句/操作说明，保留会话数量、PID、忙碌/无法确认原因与阻止切换/撤销的后果；Key 检测空闲与上次切换为空用短句；刷新成功用 `Refreshed.` / `已刷新。`；撤销成功仍要求新开 Claude 会话。
- 编辑页：删除 hero 引导段、三段轨道说明、名称 hint、Key/可选 Models URL 的浮动占位、首次拉取前的空闲说明；取消期间按钮自身显示禁用 `Cancelling…` 并带 spinner，不再重复第二行说明。Key 必填/遮罩、`/v1` 结尾限制、Models URL 只供本工具使用且不写入、凭据跟随供应商文档的必要说明仍由标签与现有 hint 表达；保存范围只在页脚保存按钮旁说明一次，中英文均为单行。
- 拉取普通成功、筛选成功、无确认模型、空列表、失败与取消结果保留结果/未改动状态/重试或手填路径；`{summary}`、`{kept}`、`{total}` 等占位符不变，底层的固定中文摘要本次不改（R8）。真实 GDI 测量发现最长英文无确认状态比乐观估算多一行，故进一步压短为 `{summary} This template confirms 0 of {total} models for Anthropic Messages. Models unchanged; use suggested or edit manually.`；中文仍保留模板筛选原因、列表未改动与推荐/手填两条恢复路径。
- 弹窗：内边距26→22，图标44→40（字形仍21并居中），标题18/26→17/23、标题后间距8→6，正文行高22→20.5，按钮44→36、上下间距22→18；删除确认保留确切名称、单复数/数量、不可恢复及只改加密库不动 Claude 配置；会话忙碌保留未写入、原因、中断或等待、重试；模板覆盖说明逐字保留。Toast 与语言/模板菜单尺寸不动；客户区工具行的原生外壳调整见附录 D。
- 采用可选 C13：复制成功只让按钮绿色 `Copied` / `已复制` 1.5 秒，不再额外弹第二条成功 toast；权限失败仍用错误 toast。成功时同时收起此前仍在停留的旧 toast（例如上一次复制失败或刷新提示），避免按钮成功态与旧错误并存。英文与简体中文表同步更新（各187条），其余语言继续回退英文。

### C.5 实施后的自动验证说明

- `src/ui/view.rs` 增补主页面密度/容量、EN+ZH 新建/编辑自然适配的几何断言；`src/ui/view_editor.rs` 用真实 GDI 离屏测量静态文案、正常校验错误及 `running/success/empty/filtered/no_confirmed/failed`（新建与编辑可用状态）在三种尺寸下的文本高度与预留。估行对动态状态保留宽度安全余量（状态0.88；说明0.78，编辑态含真实 URL 的说明估行宽度封顶220），因为原来的乐观估算在部分真实字体下会少算一行。最紧正常状态是英文新建 `no_confirmed` 于1000×720：实测状态6行、aside高232.69、自然底边707.93，距底12.07px；真实中文同状态5行但几何保守预留6行，底边707.93；编辑态最紧实测底边703.92。均未触发自动截断。余量小于原报告的估算值，后续改文案/字体或新增状态时须重跑该测量。
- 独立只读复核后的三项收尾：详情页去掉「名称」标签后，名称折行宽度显式让出右上 ID 胶囊与 12px 净距（`details_headline_name_width`），长名称不会进入胶囊后被遮住，并有真实 GDI 字宽断言；复制成功先收起任何旧 toast；EN/ZH 的 GDI 测量改用线程局部的 `i18n::with_lang` 作用域（返回或 panic 都恢复），不再写进程全局语言，因此可与其它 UI 测试默认并行运行。该阶段独立复核时 `--lib` 为 188 通过、GUI 测试二进制（默认并行）为 128 通过，仍各只有本阶段记录的既有环境失败一项；删除旧外壳后的最终计数见附录 D。

## 附录 D：原生窗口外壳与编辑页视口填充（2026-12-20 返工）

### D.1 旧外壳为什么必须撤掉

旧实现把应用窗口设为 `WS_POPUP`，再由应用自己绘制标题栏和三个伪窗口按钮、命中测试拖动/缩放、禁用并重画 DWM 非客户区，用 `SetWindowRgn` 裁顶层圆角，外加一层 `WS_EX_LAYERED` 光晕窗口和启动时的桌面快照霜面背景，还用 `comfort_factor` 放大系统 DPI。这些机制都绕开了 Windows 对普通桌面窗口的管理，叠加后跨屏出现反复重排、透明/黑色空洞与尺寸累积失真。自绘的咖啡工坊内容不是根因；错误在于给内容套了一层自造的窗口地基。

### D.2 当前 Win32 外壳契约

- 顶层为标准 `WS_OVERLAPPEDWINDOW | WS_CLIPCHILDREN` + `WS_EX_APPWINDOW`。标题栏、最小化/最大化/关闭、原生边框与阴影、圆角、拖动、边缘缩放、最大化动画、系统菜单全部交还 Windows/DWM。已删除 `src/ui/glass.rs`、`src/window_shape.rs` 及顶层 `SetWindowRgn`、分层光晕和桌面快照路径。
- Per-Monitor V2。缩放只等于 `effective_scale(dpi)=dpi/96`，无主屏/屏幕尺寸相关的舒适系数。启动以 `AdjustWindowRectExForDpi` 从 1252×920 逻辑客户区求完整外框，再在主屏工作区内居中。
- `WM_SIZE` 只更新逻辑客户区、重算纯几何、摆放原生子窗口并异步 `InvalidateRect`；连续拖动不再每个事件同步整窗 BitBlt。`WM_DPICHANGED` 换字体后直接采用 Windows 给出的物理建议矩形，不再二次乘 `client_w/client_h`。`WM_GETMINMAXINFO` 将最大化限制在当前显示器工作区；最小外框目标是 1000×720 逻辑客户区加原生非客户区，但不会超过目标显示器工作区。
- 客户区顶部 38 逻辑 px 是应用工具行：仅右对齐的开机自启和语言胶囊，右缘内缩 16px；原生标题栏上的窗口按钮不再有伪命中。语言菜单仍由应用绘制，位置按当前客户区实时计算。
- 原生子窗口 `EDIT` 仍覆盖在自绘底板上；模态框和 Toast 的命中矩形改为按当前客户区即时计算，不在 `WM_PAINT` 中缓存，避免拖动/跨屏后下一次点击早于重绘时命中旧坐标。

### D.3 编辑页自适应：内容自然高 + 可见卡片填满视口

- `EditorGeometry::content_height` 仍记录自然内容底边；`card.h=max(natural_body_h, height−doc_top−PAGE_TOP)`。顶部 Hero、三节相对位置与按钮高度不拉伸；多出的高度全部给第 03 节模型文本域与右侧拉取卡片，两者等高增长，状态与底部说明仍锚在拉取卡片内部底端。页脚底边始终等于可见卡片底边。
- 常规 1000×720、1252×920、1920×1040 视口均 `max_scroll=0`。实测（逻辑 px）：

| 视口 | `content_height` 自然底边 | 可见卡片/页脚底边 | 模型文本域与拉取卡片高 | 其中自然下限/视口增量 |
|---|---:|---:|---:|---|
| 1000×720 | 615.24 | **712.0** | **236.76** | 140 + 96.76 |
| 1252×920 | 721.69 | **912.0** | **366.31** | 176 + 190.31 |
| 1920×1040 | 726.40 | **1032.0** | **481.60** | 176 + 305.60 |

- 动态状态增高页脚或说明时，卡片底边不动，弹性目录区吸收变化但不低于编辑下限；正常英/中新建、编辑与列出的拉取状态仍在自然高度内，保留既有真实 GDI 回归。极端长动态文案仍在常规尺寸优先保行动信息并限行。
- 小屏/高缩放使工作区连原生标题栏加 720 逻辑高都放不下时，最小拖动外框取工作区大小；编辑页不再强行截字假装适配：若动态文字收到最低行数仍放不下固定表单，则保留自然文案，允许滚轮与 PageUp/PageDown/Home/End 滚动整页（原生多行模型框仍自行处理内部滚轮）。滚到底时页脚底边为 `height−PAGE_TOP`，保存/取消可命中；恢复足够高度后 `edit_scroll` 自动归零。控制器与纯几何均有回归测试。

### D.4 实机验证（隔离假数据沙箱，release）

- 三块实机显示器/缩放：主屏 3120×2080@200%（工作区底 1984）、副屏 2560×1440@125%、第三屏 3840×2160@150%。最终 release 启动物理外框 **2530×1911**、客户区2504×1840、DPI192（逻辑1252×920）。程序化移动（与拖动跨屏经过同一组 DWM/DPI 消息）实测：到副屏 **1581×1194**、客户区1563×1147、DPI120；回主屏 **2530×1910**；到第三屏 **1898×1433**、客户区1876×1377、DPI144；再回主屏 **2531×1911**。差异仅系统建议矩形的 ±1 物理 px 舍入，逻辑尺寸约1252×920，不随往返次数累积。连续30次快速跨三屏移动全部在超时内响应（30/30，0 超时），停稳后外框在随后1秒保持不变。原生最大化占满主屏工作区，还原精确回到2530×1910，最小化/恢复位置尺寸一致。
- 隔离沙箱中的 EN/ZH 主界面、语言切换、英文新增供应商界面、125% 副屏与更矮的 1400×1000 原生缩放均实际截图检查：原生标题栏/边框由 DWM 绘制，客户区无旧的伪标题/第二层边框/透明洞；新增页顶部表单紧凑，底部保存栏贴窗口底，文本域与拉取面板一起占据全部余量。原生光标/焦点边框、语言弹层与子控件位置正常。
- 证据 PNG 位于被忽略的 `tmp/native-release-shots/`（最终 release 构建后重新采集；仅假供应商与假 Key，不进入仓库/zip）。

### D.5 最终自动验证计数

- `cargo check --locked --all-targets`：成功，无警告。
- `cargo test --locked --lib`：**182 passed, 1 failed**；唯一失败为已知环境差异 `i18n::tests::prefs_round_trip_invalid_and_missing`（`left: ZhCn, right: En`）。删除旧外壳同时删除了其自带测试，数量较附录 C 的188减少6。
- `cargo test --locked --bin ClaudeSwitch -- --test-threads=1`：**122 passed, 1 failed, 1 ignored**；唯一失败为未改动 `ui::paint::tests::translucent_text_and_tracked_text_handle_negative_and_offscreen_coordinates`（既有 `got 89`）。曾观察到并行运行时既有 `canvas_renders_presents_and_releases_gdi_resources` 偶发 GDI 计数干扰，单独/串行通过；新测试不触碰真实桌面配置或网络。新增覆盖：标准工具栏布局、编辑页三档填满/页脚贴底/动态状态吸收、受限视口整页滚动与控制器滚轮/翻页/恢复、`effective_scale` 精确 DPI 比例。
- `cargo test --locked --test cli_acceptance -- --test-threads=1`：**4 passed**；`cargo test --locked --test lead_acceptance`：**3 passed**。CLI/服务安全语义未改。
- `cargo build --release --locked`：退出码0，产出 `target/release/ClaudeSwitch.exe`（962048字节）与 `target/release/ClaudeSwitchCli.exe`（719872字节）。不涉及版本号变更，不自动提交；便携 zip 仅在提交/发版时重新生成。

## 附录 E：设置、无工具条、原始响应、结构目录与解析抗锯齿（2026-12-20 增量）

本附录记录用户审阅紧凑版后批准的新契约。正文 §1–§4 与附录 C/D 保留为原型及上一阶段的历史依据；与本节冲突的旧描述（客户区顶部工具行、Hero 环境变量前缀、底部测试按钮、编辑页右侧拉取卡片、GDI+ 矢量提交）以本节为准。实现仍保持 `view.rs` 的唯一几何 → `view_*.rs` 只画 → `ui.rs` 控制器的边界。

### E.1 设置与默认值

- 工作台标题栏左侧是完整标题，紧接着 Soft 胶囊「设置」（齿轮矢量图标），「新增供应商」仍在最右；两者同高/同圆角/同阴影 token。几何给 18px Semibold 逐字 GDI 标题预留含 DPI hinting 的宽度，宽窗口下「供应商与模型」和「Providers & Models」都必须完整，不得被截成省略号或压到按钮下面。
- 图标 `Icon::Settings` 是第 23 枚矢量图标。设置弹窗 `SettingsGeometry` 宽 560 逻辑 px、三行分组控件各 54px：语言下拉框（右侧实时弹出原语言菜单）、「登录时自动启动」拨钮、「隐藏密钥」拨钮；下方同一行左侧「检查更新」按钮、右侧内联结果图标+最多两行文字；底部版本号与 Primary「完成」。×、Esc、完成均可关闭；关闭/退出会取消并回收在途更新线程。
- `prefs.json` 仅存 `language`、`mask_keys`（serde 缺省 true）与 `autostart_default_applied`（缺省 false）。旧版只有 `language` 的文件读入后隐藏密钥仍默认开。实时自启状态不进 prefs。
- 新配置默认开启自启：首次运行按 `default_autostart_action` 决策——已将默认落定则无事；注册表读不到则稍后重试；已启用或 Windows 明确停用（含 `StartupApproved` 记录）则保留；只有确认未启用且无用户停用记录才调用一次 `enable_current`，成功后写标记并回读。关闭行为及清理不变。该默认决策有纯函数单测；任何 GUI 沙箱必须预置已落定标记，禁止对真实注册表验证默认写入。

### E.2 更新检查

- `src/update.rs` 不新增依赖。只由点击触发 `GET https://api.github.com/repos/tiny-andr/claude-switch/releases/latest`；HTTPS、15 秒、1 MiB、不跟随重定向、不发任何 Key/凭据，解析最新稳定 Release 的语义版本并与 `CARGO_PKG_VERSION` 比较；Release 跳转链接只接受同仓库。
- `UpdateStatus` 区分可更新、已最新、无 Release、取消、超时、网络、HTTP 状态、限流、响应无效/过大/输入无效。GUI 在按钮右侧以成功/信息/警告/错误 tone 显示内联结果或旋转忙碌态；无自动下载、安装、后台轮询。CLI 无此命令，帮助与输出契约未改。

### E.3 去工具条与全局圆角抗锯齿

- 不再调用客户区旧工具行绘制；主页面从原生标题栏下方 `PAGE_TOP=S8` 直接开始，Hero 与工作台保持紧凑间距；编辑页 `doc_top=PAGE_TOP`。原生 EDIT 可占满客户区高度，整页滚动仍仅在受限矮视口兜底。
- `paint.rs` 移除 GDI+ 矢量栅格化，改为自有 CPU 解析覆盖率：圆角矩形填充/描边/裁剪、圆、椭圆、环、渐变、线段圆帽与折线连接均按像素覆盖面积混合 alpha，再以 GDI 提交像素与 ClearType 文字。覆盖计算不依赖 GDI+ 抗锯齿质量或显示缩放取整。
- 回归：在 100%/125%/150%/200% 与独立 24×24 超采样参考比较圆角填充/描边/裁剪、圆填充/圆环对称、圆裁剪渐变连续性；最大覆盖率误差约 0.024，平均 ≤0.0009（内部线性/感知通道说明见测试）。光栅化性能不在自动化测试中承诺；以 release 实机响应为准。

### E.4 Hero 值与固定右侧复制

- Hero 的认证行只显示 Auth Key 的**值**，不显示 `ANTHROPIC_AUTH_TOKEN =` / `ANTHROPIC_API_KEY =`；有 token 用 token，否则用 api_key，均无则未设置。隐藏密钥开启时显示 `mask_key`（已有 token 沿用其打码规则），关闭时显示完整原值；连接档案里的已保存 Key 同步遵守同一偏好，编辑框仍保持既有掩码/密码焦点规则。
- Base URL 与认证 Key 各占固定右对齐的一行，标签列之后是可伸缩值列，最右是固定宽度复制按钮胶囊（宽度取 Copy/Copied 较宽者，状态变化不推挤值列）。值超宽只在自身矩形内以省略号收尾，绝不覆盖/挤掉按钮；按钮深色半透底，hover/pressed/disabled/focus 齐备。
- 点复制读取完整底层字符串（检测到的当前配置地址或原始 token/key，不是打码文本、不是界面省略号文本）写剪贴板。成功仅在所点按钮上显示绿色对勾 + 「已复制」保持 1.5 秒，同一计时器互斥更新 Base/Key，不弹成功 toast；失败才走错误 toast。控制器测试覆盖显示值随偏好切换而复制源不变；隔离 release 实测关闭打码后复制到剪贴板的假 token 为完整 36 字符原值，按钮原地变绿，无额外 toast。

### E.5 单模型检测与原始响应模态

- 底部操作台永久移除测试按钮，只保留 Undo/Apply 与既有三行状态；没有多选检测。主界面在可见 Models 行上右键（`WM_RBUTTONDOWN/UP`）先单选中该行，再在指针附近弹出 `ContextMenuGeometry`：小圆角浮层，唯一动作带 Key 图标与「测试所选模型」，锚点及面板夹在当前客户区安全边距内。点击动作、Enter/Space 执行该行；Esc/点外部/滚轮收起，不串到旧选择。
- 打开即建 `TestResultVm` 并模态显示 Provider/模型副标题、进行中/取消中状态；完成后给 HTTP 状态、耗时、tone 与既有简短诊断。`TestResultGeometry` 最大 720×520，随客户区收缩；底部进行中显示取消动作，结束显示 Primary 关闭。Esc 进行中取消、结束关闭；方向键/PageUp/PageDown/Home/End 与滚轮滚动原始正文。
- `netcheck::KeyCheckResult.raw_http: Option<RawHttpResponse>` 保存实际 HTTP 状态、正文与截断标志。HTTP 200 与所有非 200 状态都附真实正文；非 200 仍保留原分类/tone，不因有正文改成成功。传输失败/取消没有 HTTP 体则 `None`，弹窗只显示传输诊断。GUI 原始正文上限 64 KiB（UTF-8 字符边界截断并标注），网络读取上限仍 1 MiB。原始正文不重排 JSON、不美化、不摘要；只在视口内按宽折行、保留换行/缩进/制表，滚动显示。模态只展示，不写日志/库/CLI。
- `max_tokens` 语义：请求示例上限 32 限制的是**输出 token**，不是字符数；英文/中文/符号的 token 数与可见字符数不可直接等同，返回超过 32 字符合法。达到上限时上游通常仍返回合法 HTTP 200 Anthropic `message`（`stop_reason:"max_tokens"`），这正是截断而非失败的信号。`parse_message_reply` 的成功条件仍是 message 对象、content 为非空数组；新增回归用超过 32 字符的合成回复与 `stop_reason:"max_tokens"` 确认判为可用。15 秒请求超时保留（用户接受路由排队可能耗时）；界面可取消。CLI 摘要/JSON 不输出原始正文，契约未改。
- 回归确认 HTTP 200 原始正文逐字保留、429 错误体逐字保留且分类不变、摘要仍不泄露正文、`max_tokens` 可用。隔离 release 用手工回环假上游实际看到：200 绿色弹窗原样 JSON 至 `usage.output_tokens: 32`，键盘翻页显示余下右花括号；429 琥珀弹窗显示真实 `rate_limit_error` 原文；`.invalid` 无 HTTP 时只显示传输诊断。未向任何真实供应商发送请求。

### E.6 通栏模型目录与结构化目录

- 字段宽度全部铺满卡片内容列。拉取按钮行在模型区下方：Outline「拉取模型列表」（拉取中变取消/正在取消并禁用）、成功后 Soft「改为文本编辑」/「返回列表」、其右为既有状态图标+文案与建议模型兜底；说明在下方。剩余高度只扩大 `g.models`；不再画右侧 aside。默认 1252×920 与1000×720都保持页脚贴底、整卡可见，自然底边由 GDI 断言。
- 只有成功且过滤后保留的拉取才 `init_catalog`：按接口顺序保存 fetched、默认全选；原生多行 EDIT 持有规范文本，视觉模式下隐藏但值仍在，勾选/取消通过 `write_catalog_to_models_edit` 回写换行分隔的原始 ID。取消/失败/空结果不替换目录或文本；再次成功拉取重置目录、清查询与折叠。
- 标题「Model IDs…/模型 ID…」下是圆角框：顶部 44px 头部内嵌搜索框（放大镜、placeholder/query/caret、右侧可见范围已选计数与有查询时的清除 ×），下方 1px 分隔线和裁剪视口。每个分组标题 30px：折叠/展开箭头、组名、数量；每个模型行 28px：自定义方形复选框（accent 填充 + 对勾）与等宽 ID。组标题和行 hover/pressed 不同暖色底，禁用时整体淡化；活动滚动条是视口右侧 3px 圆头滑块，真实内容高/视口/滑块位置由 `CatalogGeometry` 计算。
- 搜索对可见 ID 做大小写不敏感子串过滤；查询非空时只显示匹配项、临时忽略折叠让命中全部可见，计数只算可见组/可见已选；无匹配显示本地化空态。清除/退格/实时输入更新；当前自绘搜索处理 ASCII/Unicode `WM_CHAR`，未实现中文输入法组合窗（可用英文子串或改文本编辑）。关闭查询后原折叠状态恢复。
- 分组故意保守：含显式 `namespace/id` 用 namespace；否则已知家族（Claude、GPT、OpenAI o-series、Gemini、DeepSeek、Qwen、Llama、Mistral、Grok、GLM、Kimi、Doubao、MiniMax、Phi、Command、Sonar、ERNIE、Yi）在名称等于家族名或后缀为分隔符/版本数字时归组（如 `qwen3-coder-plus`→Qwen，`yield-model` 不误入 Yi）；未知统一「其他模型」。这是显示层启发式，不改保存的 ID，也不承诺上游命名空间语义；第一版供用户实机审阅后再决定是否调整规则。
- 滚轮在目录区域按每格三行滚动并夹紧 `[0,max_scroll]`，不带动整页；搜索框聚焦时方向键/PageUp/PageDown/Home/End同样滚动。控制器回归直接断言默认1252×920上映射指针(599,521)一格=84px、上下夹紧、`edit_scroll`不动、`qwen3` 归入 Qwen；release 实机键盘翻页实际滚到 Gemini/DeepSeek 后续组；`WM_MOUSEWHEEL` 消息路径另用带临时诊断的 debug 实例（诊断代码已移除）校正跨 DPI 合成坐标后确认 `catalog.scroll` 由 0→84→168，最终 release 的清洗代码与控制器回归见下。
- 「改为文本编辑」无损显示底层多行 EDIT（选中集合同步写回，取消勾选的 ID 确实不在文本中）；手动增删改后「返回列表」重新解析去重：fetch 内 ID 还原勾选/顺序，未知自定义 ID 作为 extras 保留并勾选、按同一规则显示在分组中，不静默丢弃。实机用假上游49个模型验证折叠/重排、取消勾选计数48/49、错误拼写空态、正确搜索亚组、清空恢复、手动追加 `my-manual-model` 后返回列表保留为 Other models 且可搜索。取消编辑不写库。

### E.7 本轮最终验证（2026-12-20）

- `cargo check --locked --all-targets`：成功，无警告；`git diff --check`：成功。
- `cargo test --locked --lib`：**199 passed, 1 failed**；唯一失败为既有已知环境差异 `i18n::tests::prefs_round_trip_invalid_and_missing`（ZhCn/En 回退）。包含新增 `update` 模块、`KeyCheckResult.raw_http` 成功/非200原文、`max_tokens` 可用、`UiPrefs` 旧文件打码默认等。非 Windows 的 `update`/ureq 分支本机未编译运行。
- `cargo test --locked --bin ClaudeSwitch -- --test-threads=1`：**134 passed, 1 failed, 1 ignored**。唯一失败为既有基线 `ui::paint::tests::translucent_text_and_tracked_text_handle_negative_and_offscreen_coordinates`（`got 89`，本轮未改该 GDI 半透明文字路径）；忽略项是需显式触发的真实剪贴板测试。包含 view 32项、view_editor 全量、paint 圆角新测试、设置/默认自启纯决策、打码/复制源、目录滚轮控制器回归。
- `cargo test --locked --test cli_acceptance -- --test-threads=1`：**4 passed**；`cargo test --locked --test lead_acceptance`：**3 passed**。CLI 契约未改。
- `cargo build --release --locked`：退出码0（最终时间/哈希见交付报告），同时产出 GUI 与 CLI。隔离 `tmp/compact-visual/` 沙箱只含假 Key/假库，`prefs.json` 预置自启默认已处理；通过 release GUI 实际查看主界面中/英、设置默认开打码、语言切换持久化、关闭打码、Hero复制内联反馈与过期、中文旧标题截断修复、右键单选菜单。以仅监听 `127.0.0.1` 的临时假上游查看拉取目录、折叠、取消勾选、搜索/清空、文本回退、手动 ID 保留、真实纵向滚动，以及弹窗原始 HTTP 200/429。设置里的「检查更新」由测试者主动点击一次真实 GitHub 公共 API，按钮先显示 Checking…，随后绿色内联「You're up to date (1.1.0)」。这些开发脚本、导出夹具和截图均在忽略目录，不进入仓库或便携包；本轮没有提交、推送或重新生成 zip。

## 附录 F：设置响应、按钮宽度与目录收尾（2026-12-20 增量，优先于前文）

用户验收确认附录 E 的其余项目通过后，只针对以下四项做聚焦修改；不改变品牌色、字号层级、布局骨架、原生窗口外壳或既有安全不变量。

### F.1 设置悬停延迟：保留式合成

- 根因不是语言列表自身慢，而是旧 `UiState::paint` 每次 `WM_PAINT` 都新建 `Canvas` 并 `render_frame` 全窗 CPU 重画：设置打开时，每个鼠标移动仍重画被遮罩的主页（背景 24 层椭圆、Hero 64 层椭圆、圆角裁剪、文字）、整屏压暗、四层弹窗投影与全部控件。指针事件每次占满一帧，后续高亮只能排队追赶。
- 现在 `UiState` 保留一块与设备像素同尺寸的前台 `Canvas`，并为设置场景分层：`settings_backdrop` 是中性指针状态的压暗主页（及可能存在的 toast），`settings_baseline` 是遮罩之上带中性 hover 的设置弹窗/语言菜单底图。打开弹窗或任何可见状态变化仍走 `invalidate()`，下一帧重建底图；仅切换“改为文本编辑/返回列表”、定时更新检查的 spinner 这类不改主页的弹层变化走 `invalidate_overlay_only()`，复用已压暗的主页。
- `on_mouse_move` 在设置和已展开的语言列表中只调用 `invalidate_hover_move(old)`：记录旧、新高亮控件的并集矩形（向外 4px），不触发全窗重建。下一帧 `paint_settings_retained` 从 `settings_baseline` 用 `Canvas::copy_rect_from` 恢复这些逻辑矩形，再对这些矩形 `push_clip` 后调用**同一个** `paint_settings_surface` / `paint_language_menu`。恢复旧区域不会带回旧高亮；新区域按实时 hover/pressed、焦点与字体由原绘制器重新合成。圆角、ClearType、投影、裁剪与无障碍命中均没有第二套实现。
- `paint_settings` 仍是“压暗+弹窗”的完整入口（测试/独立调用）；控制器复用不含遮罩的 `paint_settings_surface`。`Canvas` 新增 `copy_all_from` / `copy_rect_from`，在拷贝前 flush 双方 GDI 批处理，整像素外扩夹紧；不新增 crate、不换 GDI+、不把设置改成位图控件。
- 隔离的 release 微基准（同一测试进程，逻辑 1252×920、200% DPI，设备 2504×1840；`paint_settings_retained` 含 CPU 合成，不含系统呈现等待）：旧的全窗路径主页单次约 96ms、整屏压暗约 13ms、设置叠层约 40ms，每次高亮约 140ms；修改后首次建立分层约 150ms，打开语言列表的 overlay-only 重建约 42.5ms，设置控件间悬停约 **1.1–3.8ms**，语言列表七个条目间移动约 **5.1–6.2ms**。这些是开发机测量值，不是所有硬件的帧率承诺；回归以像素等价与事件路径为准。
- 新增控制器回归 `retained_settings_compositing_matches_full_repaint_for_hover_press_and_menu`：在 125% DPI 下逐个比较保留帧与正常 `render_frame` 的整帧像素，覆盖初始、六个设置控件 hover、语言列表全部条目、移出、按下某语言项、关闭菜单、纯弹层动画重建；全部 0 像素差异，并断言普通 hover 不设 `repaint_full`、损坏矩形保持局部。`profile_*` 临时计时探针已移除。

### F.2 「检查更新」按钮文字溢出

- 根因是 `settings_layout` 用 `upd_idle.max(upd_busy)` 取宽度，其中 `.max` 是字符串字典序：英文空格排在 `i` 前，因此选中的是较窄的 `Checking…`，而不是实际空闲文案 `Check for updates`；按钮估算宽度过小，文字越过右侧描边。
- 改为分别用与绘制一致的参数（刷新图标 18、图标间距 8、Medium 14、左右 padding 16）计算空闲与忙碌宽度后取数值最大，再保留 148px 下限。纯几何回归 `settings_update_button_reserves_the_wider_idle_or_busy_label` 用真实 GDI 字宽在 EN/简体中文、1000/1252/1920 宽与 100%/125%/150%/175%/200% 缩放下断言两种标签、图标及左右最小内边距都落在按钮与面板内。

### F.3 OpenCode Go 检测 400 `MissingSessionID`

- 事实依据：[OpenCode Go 官方文档](https://opencode.ai/docs/console/go/) 要求对推理请求用 `x-opencode-session` 发送稳定的会话标识，并说明网关识别 Claude Code 的原生会话头。因此 Claude Code 聊天可用，并不等于无会话的裸 `POST /v1/messages` 也应成功；截图中的 400 是网关路由校验，不是 Key 或 `deepseek-v4.1-flash` 失效。
- **首次返工仍报 400 的根因（已用用户明确授权的真实配置复现并修正）：** 第一版只匹配了 `/inference/go/v1/messages`，但本机真实供应商 `opencode go`（id=2，`deepseek-v4.1-flash`，`ApiKey`）以及 `src/templates.rs` 的内置模板保存的是更长的官方 Claude 专用前缀 `https://opencode.ai/inference/go/anthropic`，实际请求路径为 `/inference/go/anthropic/v1/messages`，因此没有命中判定、仍未发送会话头。修正为只在 HTTPS 主机 `opencode.ai`（ASCII 不区分大小写）且路径恰为 `/inference/go/v1/messages` **或** `/inference/go/anthropic/v1/messages` 时追加 `x-opencode-session: <uuid>`；`/inference/anthropic`、`/inference/zen`、同前缀其他子路径、相似域名及模型 GET 仍排除。UUID 为 RFC 4122 v4；Windows 用系统首选随机源 `BCryptGenRandom`，不可用或非 Windows 时退回标准库随机键控 hasher + 时间/进程/原子序号，并清楚标注它是路由元数据而非认证凭据。每次独立探测生成新标识，不持久化、不写日志、不进入结果摘要，随 `PreparedRequest` 头缓冲一起清零；认证头、Bearer/ApiKey 选择、15 秒、正文上限、重定向策略都不变。
- 该头不加给其他供应商、普通 Anthropic 兼容网关、`/inference/anthropic`（Zen）、相似主机/路径或模型列表 GET。现有 WinHTTP/ureq agent 本来就标识 `ClaudeSwitch/<version> netcheck`，不伪装成原生 Claude Code 或通用 SDK。GUI 与 CLI 都经同一 `netcheck` 入口，CLI 的 JSON/摘要契约不变。
- 纯构造单测对两个官方 Base（各含大写主机/尾斜杠归一化，长前缀含实际 `.../go/anthropic`）检查实际路径、UUIDv4 格式、每次不同、认证头和负载 `model=deepseek-v4.1-flash, max_tokens=32`，并检查 Zen、非 Go 路径、相似域名与 HTTP 不带此头；回环传输测试确认普通供应商捕获的请求没有该头。自动测试仍全部使用假 Key、不访问外网。
- **真实配置实测（经用户本轮明确授权，仅测 `opencode go`，未测其他未充值供应商）：** 首次通过 CLI `check --provider 2 --json` 复现 HTTP 400。读取真实库时只查看 id=2 的非秘密字段（名称、Base URL、认证方式、模型），Key 仅在进程内存中供认证，未打印或落盘。对真实官方端点手动发送带 `x-opencode-session` 的同一最小请求得到 HTTP 200，正文为 Anthropic `message`（含 thinking 与 text 块、`stop_reason:"max_tokens"`），确认长前缀需要同一头且 UUID 形式被接受。修正路径判定并重建最终 release 后，再次只对 id=2 运行 `ClaudeSwitchCli.exe check --provider 2 --json`：退出码 **0**，`usable:true`、`http_status:200`、`elapsed_ms:2083`，摘要「Key 可用：模型已正常回应（HTTP 200，2083 ms）」。CLI 与 GUI 共用该请求构造，本轮未对其他供应商发请求、未应用或修改真实 Claude 配置/供应商库。

### F.4 编辑页「取消全选」与移除多余保存提醒

- `EditorGeometry.catalog_deselect_btn: Option<Rect>` 在结构化目录存在且非文本模式时出现，顺序为 **拉取模型列表 → 取消全选 → 改为文本编辑 / 返回列表 → 可选推荐模型 → 状态**。Soft 次按钮沿用编辑页既有圆角/字体/焦点环 token；英文 `Deselect all`，简体中文 `取消全选`。文本模式回归原生多行编辑，不显示该按钮也不留空槽。1000×720 起三种宽度与中英文均由几何/命中回归检查不相交、不越出工具栏。
- 点击 `Hit::CatalogDeselectAll` 调用 `deselect_all_catalog_models`：清空整个 `selected`（包括被搜索隐藏、或在文本中手动添加后勾选的条目），经 `write_catalog_to_models_edit` 把规范多行 EDIT 同步为空串；`fetched`、`extras`、搜索、滚动位置和拉取结果均保留，所有已拉取行以未勾选状态继续显示，可再逐项勾选。0 项已选或忙碌时按钮仍在但禁用；键盘焦点从已禁用的取消全选归还目录搜索，Tab 顺序不包含禁用的它。控制器回归用 36 个假模型、搜索过滤、额外手动条目及部分选择验证清空、幂等、保留与禁用/焦点归还。
- `editor.fetch_success` 双语只保留 `{summary}`，不再追加“点击‘保存供应商’后才会写入供应商库。”/“Save provider to keep this list.”；过滤成功的 `editor.fetch_success_filtered` 同步去掉尾部的保存提示，只报告保留数量。失败/取消/空结果仍说明模型列表未改动及可采取的下一步；常驻页脚 `editor.note`（仅保存到本工具供应商库、不改 Claude 配置）保留，以免混淆“保存供应商”与“应用到 Claude”。拉取运行中/结束的输入锁定行为不变。

### F.5 本轮验证与交付状态

- 静态：`cargo check --locked --all-targets` 成功且无警告；`git diff --check` 成功。
- 自动：`cargo test --locked --lib` **200 passed, 1 failed**（既有 `i18n::tests::prefs_round_trip_invalid_and_missing`：ZhCn/En 回退）；新增 OpenCode Go 头纯构造回归在内均通过。`cargo test --locked --bin ClaudeSwitch -- --test-threads=1` **138 passed, 1 failed, 1 ignored**（唯一失败为既有 `ui::paint::tests::translucent_text_and_tracked_text_handle_negative_and_offscreen_coordinates`，`got 89`；忽略为需显式触发、会改剪贴板的 `clipboard::tests::clipboard_round_trip_and_restore`）；新增更新按钮真字宽、目录几何/命中、取消全选控制器、保留帧整像素对照四项均通过。`cargo test --locked --test cli_acceptance -- --test-threads=1` **4 passed**；`cargo test --locked --test lead_acceptance` **3 passed**。
- Release：用户手动退出正在运行的旧版后，`cargo build --release --locked` 退出码 0；附录 G 修正真实 Go 路径后已再次成功构建并替换为最终产物。最终 `target/release/ClaudeSwitch.exe` 1,063,424 字节，构建时间 2026-12-20 08:23:21，SHA-256 `86F805039EB002B7DF8ADE7AE7DA5EEEF613B4F7ABFEC13171745BD63E16B6D8`；`target/release/ClaudeSwitchCli.exe` 722,944 字节，构建时间 2026-12-20 08:23:14，SHA-256 `14DD8054ED42F696AD392EB9D567D22F985E732A466A215373299C738E6F6C37`。此前旧进程锁住 exe 时的一次构建尝试按规则未强杀进程；用户确认退出后全新构建成功。F.6 的 OpenCode 路径修正只改 `src/netcheck.rs` 及回归，不触及 F.1–F.4 已验证的绘制/控制器代码；最终 release 的真实 Go 检查结果见附录 G。
- 用上述最终 release 在忽略的 `tmp/compact-visual/` 假数据沙箱实看（`prefs.json` 已预置 `autostart_default_applied:true`，假钥匙/假库；未使用真实供应商凭据或改写真实 Claude 配置）。设置页在 200% DPI 下英文「Check for updates」图标与文字完整落在描边内且左右留白充足；点开语言列表，依次把窗口消息指针移到简体中文、Español、Français、Deutsch 行，最终只有活动项 English 的焦点浅底和 Deutsch 的 hover 浅底，旧 hover 行无残留、无残影。界面语言仍是 English、偏好文件未被测试改写。
- 同一 release 进入 Add provider，仅在隔离表单填入假名称/假 Key 与回环 `http://127.0.0.1:18741`，点击拉取由临时只监听回环的假上游返回 49 个模型：目录下方实际显示 **Fetch models｜Deselect all｜Edit as text**，状态只显示「已拉取 49 个模型（1 页，HTTP 200，13 ms）」，没有“保存供应商后才写入”提醒，页脚常驻范围说明仍在。点击 Deselect all 后实际变为 **0 of 49 selected**、所有可见复选框清空、按钮仍在原位并禁用、状态结果不变；点击 **Edit as text** 后原生多行框为空（只见占位示例与起始光标），返回按钮占据释放位置且不显示取消全选。该测试表单未保存，只访问回环 mock；验证后关闭了本代理启动的 release 进程与 mock。
- 追加返工见下节 F.6：首次交付未命中真实 Go 路径，用户授权真实配置后定位并修正，最终 release 已用真实 id=2 返回 HTTP 200。没有提交、推送或重新生成便携 zip；`dist/` 中旧 zip 不含本轮改动。

## 附录 G：OpenCode Go 真实长前缀路径修正（2026-12-20 追加）

- 用户反馈首次交付仍报 HTTP 400，并明确授权直接使用本机真实配置测试，但只准测 `opencode go`（其他供应商没有余额）。只读列出真实库确认 id=2 名称为 `opencode go`、模型 `deepseek-v4.1-flash`；仅在内存中读取其非秘密端点和认证字段定位到 `base_url=https://opencode.ai/inference/go/anthropic`、`auth=api_key`。
- 根因是 F.3 的路径判定过窄：官方内置模板的 Base 带 `/anthropic`，应请求 `/inference/go/anthropic/v1/messages`。`netcheck::is_opencode_go_messages` 改为同时接受两个官方 Go Messages 路径；发送的仍是每次新生成的 UUIDv4 `x-opencode-session`，不改认证、模型、`max_tokens`、超时或输出契约。纯构造回归新增真实长前缀（带/不带尾斜杠）、`openai`/`anthropic-other` 等负例。
- 真实测试：修复前 CLI provider 2 退出码 5、HTTP 400；对真实端点手动带 UUID 会话头的最小请求返回 HTTP 200；最终重建后 `ClaudeSwitchCli.exe check --provider 2 --json` 退出码 0、`usable:true`、`http_status:200`、`elapsed_ms:2083`。GUI 与 CLI 共用 `netcheck::prepare_request`，没有为 GUI 另写网络逻辑。只测试授权供应商，真实 Key 未出现在任何命令输出或文件中；未修改真实库或 Claude 设置。

## 附录 H：只重绘局部像素的动效（2026-12-20，方案 A 实装记录）

### H.1 取舍与实现

- 首轮全窗口快照交叉淡化已撤回：它每个 tick 先重建整帧再逐像素混合整块 200% DPI 位图，主界面悬停也会重启整窗淡化；设置保留合成器在淡化期间被绕过。最终代码没有 `blend_from`、整窗淡化、悬停/选择淡化、编辑页转场、菜单缩放或滚轮缓停；这些交互恢复即时状态更新。主界面普通状态整帧重绘仍是 CPU/GDI 的基线成本，不属于动效帧。
- `src/ui/motion.rs` 只保留纯时钟原语：`cubic-bezier(.2,0,0,1)`、180 ms 开关位移、240 ms / 8 px Toast 入场、可中断并从当前屏幕值反向的 `ToggleTween`、尊重 `SPI_GETCLIENTAREAANIMATION` 的 `MotionState`。`WM_SETTINGCHANGE` 重新读取 Windows「显示动画」；关闭后无位移/淡入，直接显示最终开/关与 Toast，真实进度、忙碌旋转、成功与错误反馈不删。
- **开关**：`view_settings::paint_settings_surface_with_fx` 在同一 Canvas 内按 `t` 插值旋钮位置和轨道颜色；静止时 `t` 等于真实布尔值，像素与旧绘制一致。设置指针按下、松开与悬停都走已有 `settings_baseline` 的小矩形损坏路径，不再为按下态整窗重建。点击开关只把该 pill 加入 `pending_damage`，不调用 `invalidate()`；从旧基线恢复后以实时 fx 覆盖不透明轨道和旋钮，因此 tween 可立即开始。反向点击从飞行中的位置继续。停止后只做一次普通整帧重建，让弹窗背后压暗页（例如刚重新打码的密钥文本）与中性基线跟上真实偏好；这次收尾不属于活动位移帧。无动画偏好或无法动画时直接整帧显示目标。
- **Toast**：`Toast.entrance` 仅在真实窗口且没有更高层弹层覆盖时启用。第一次绘制把完整页面画到 `toast_underlay`（不画 toast），再在 `toast_layer` 中只恢复其目标矩形并绘制不透明 Toast；后续每个 tick 仅对 Toast 自己带阴影/位移余量的矩形做 `Canvas::blend_rect_from`（只混合局部设备像素，保留目标 alpha 字节），其余像素逐字节等于 underlay。为避免首次同步页面重绘吃掉整个 240 ms，生产路径在 underlay 与 cache 就绪后才置零入场时钟；状态变化导致的重画不会重启进行中的时钟。进度 1 时直接拷回精确目标像素，结果与静止整帧逐像素相同，并释放两块临时层。设置弹窗盖住 Toast 时不启动底层动画，关闭后按静态通知显示。
- **时钟**：仍只有一个 `TIMER_ANIM_ID`。只有局部 tween / Toast 入场时以 15 ms 请求 + `timeBeginPeriod(1)` 运行，停止或 `Drop` 时 `timeEndPeriod(1)` 归还；无局部动效时系统默认精度。既有忙碌旋转保持 33 ms 节拍。空闲不排队重绘。

### H.2 200% DPI 实测（release、非 debug）

- 环境与真实性：最终结构的 release 用临时内存缓冲探针记录 `WM_TIMER` 到达时间与每次 `WM_PAINT` 的开始/持续时间；探针只在 UI 线程写内存、空闲后由后台线程落盘，交付前已全部移除并重新构建，最终 exe 不含标记。沙箱 `prefs.json` 预置 `autostart_default_applied:true`，只用假供应商、假 Key；窗口 DPI 192，物理客户区 2504×1840。实际用窗口消息打开设置、点击「隐藏密钥」与主界面「刷新」；未点击会改真实注册表的开机自启开关，未调用真实配置 apply/undo/import/export 或在线检测。
- 基线成本（不是动画帧）：该机 release 整帧 CPU 重绘约 100–180 ms（启动首页 112–181 ms，打开设置/回到主页约 112–162 ms，系统繁忙时略有上浮）。首版把 toggle 的首次点击也走整帧重建，153 ms 重建结束后只剩 2–3 个局部帧；现已去掉这条错误路径。
- 开关（最终 15 ms 节拍的一次完整记录）：点击后首帧在 +2.08 ms 开始，局部重绘 12 帧覆盖 0–178 ms 的活动位移；帧起始间隔 15.12–17.99 ms，均值 **16.18 ms**、中位 **16.13 ms**，单帧绘制 3.77–6.28 ms（中位 **4.88 ms**；同轮第二个 tick 曾有一次 14.13 ms 系统抖动，仍小于 16.7 ms）。另一轮重复的局部帧均值 15.42 ms、中位 15.58 ms、最大 18.54 ms，绘制中位 4.54 ms、最大 6.05 ms；两轮均无整窗重建或整帧混合进入活动 tick。位移结束后的一次性偏好收尾重建单独发生，不插入上述活动帧。改前同机默认时钟曾出现 31–32 ms 的成对跳帧；缩短请求为 15 ms 并仅在活动期间提升精度后实测 tick 连续稳定在约 15.6 ms。
- Toast（修正后最终时钟逻辑）：首次按下发刷新时的一次性整帧 + underlay 缓存耗时 **111.52 ms**；从入队时钟起随后自动记录 **17 个局部帧**（16 个 tween 帧 + 1 个最终精确帧），覆盖 **240.86 ms**。局部绘制 5.44–8.52 ms，中位 **6.45 ms**；相邻起点间隔首两个为 8.60 / 13.40 ms（定时器相位 + 首个淡入），其后 14.49–16.69 ms，全部间隔中位 **15.46 ms**、均值 **15.05 ms**。没有重画页面或整窗混合，入场完成后两块 scratch 释放。
- 最终未插探针的 release 在沙箱复核：设置内把「隐藏密钥」关→开，停稳后背景压暗页从旧明文刷新回打码；主页点刷新可见底部「已刷新。」Toast；动画与 4.2 秒自动收起后，1 秒采样进程 CPU 时间增量 **0 ms**。CUA 截图工具单次调用含约 1 秒取图开销，只用于最终状态/可见性核对，不拿截图间隔冒充实测帧间隔。

### H.3 验证与交付

- `cargo check --locked --all-targets` 成功且无警告；`git diff --check` 退出码 0。新增 `motion.rs` 的 6 个时钟/中断/无障碍单测、`paint::tests::blend_rect_from_*` 局部合成不越界与保留 alpha、`ui::tests::settings_toggle_tick_*` 的 200% DPI 局部像素差异/完整 off 基线对照、`ui::tests::toast_entrance_*` 的 underlay 复用/外部零变化/最终与整帧逐像素一致均通过；既有设置保留合成整像素回归继续通过。
- `cargo test --locked --no-fail-fast -- --test-threads=1` 真实结果：库 **200 passed, 1 failed**（既有中文环境 `i18n::tests::prefs_round_trip_invalid_and_missing` 回退语言断言）；GUI **147 passed, 1 failed, 1 ignored**（唯一失败为既有 `ui::paint::tests::translucent_text_and_tracked_text_handle_negative_and_offscreen_coordinates`，未放宽断言；忽略项为会改剪贴板的显式往返）；`cli_acceptance` **4 passed**；`lead_acceptance` **3 passed**；CLI 二进制单测 target 0 项。总退出码因两项已知基线失败为 101，本次新增用例无失败。
- `cargo build --release --locked` 退出码 **0**。最终 `target/release/ClaudeSwitch.exe` **1,072,128 字节**，构建时间 **2026-12-20 09:40:10**，SHA-256 `6E712B6C7A1C66BDFD8469920CD12BBF2B4252DFA71A3206F91610A7CCEA364F`；`target/release/ClaudeSwitchCli.exe` **722,944 字节**，构建时间 **2026-12-20 09:26:54**，SHA-256 `BFCDBD33494A5A83E4B63F3959617FF750B8A85EF15EE2B8AEB61A2EFBFC8499`。两者均确认不含临时探针标记。改动文件：`Cargo.toml`（仅启用已锁定 `windows-sys` 的 `Win32_Media` 特性以调用 `timeBeginPeriod/timeEndPeriod`，未增 crate/未改锁文件）、`src/ui.rs`、`src/ui/motion.rs`（新）、`src/ui/paint.rs`、`src/ui/view_settings.rs`、`README.md`、`README.zh-CN.md` 与本规范。未提交、未推送，因此未生成新 zip；`dist/` 旧包不含本次改动。





## 附录 I：矩形圆角的连续曲率轮廓（Apple 风格公开重建，2026-12-20）

### I.1 依据与取舍

- 依据 `research/apple-continuous-corners-research-report.md`（§2–§5、§7.2）：Apple 的「连续曲率」圆角不是四分之一圆，也不是 Lamé 超椭圆，而是每个角由三段三次贝塞尔组成的样条。直边的起始段前三个控制点共线，因此以零曲率接入被拉长的肩部；中段曲率略高于同半径圆弧，再对称切出。按公开导出路径重建，每个角沿相邻直边占据 `E·r = 1.528665·r`，内部 `S1→S2`／`S2→S3` 接合处存在约 `2.45°` 的切线小台阶，所以本仓库称其为「连续曲率样式」或「Apple 风格公开重建」，不宣称它是 Apple 私有光栅器，也不宣称严格 G²。
- 只采用公开重建常量：`E=1.528665`、`A=1.08849296`、`B=0.86840694`、`D=0.63149379`、`I=0.07491139`、`N=0.16905956`、`Q=0.37282383`。代码内注明来源为报告 §4.2；没有为「看起来更圆」改成超椭圆或纯圆弧，也没有引入网络、字体、图片或新 crate。
- 只改变矢量轮廓的几何与阴影带的留白；色板、字体、字号、圆角半径 token（24/16/13/…/999）、控件矩形与命中几何、原生窗口外壳、动效、文案与所有安全不变量全部保持。

### I.2 光栅化实现（`src/ui/paint.rs`）

- 新增 `CornerStyle::{Continuous, Circular}`：`fill_round_rect`、`stroke_round_rect`、`push_round_clip` 默认解析为 `Continuous`；对应 `*_styled(..., CornerStyle)` 可显式指定样式。`continuous_corner_reach(r)` 暴露 `E·r`，供需要给圆角留白的视图复用同一常量。
- **宽松条件**：设半径已 clamp 到 `min(w,h)/2`，仅当 `w ≥ 2E·r` 且 `h ≥ 2E·r`（约 `r ≤ min(w,h)/3.05733`）时采用三段贝塞尔；否则自动退回同半径 `Circular`。因此胶囊/药丸/拨钮轨道（`r = h/2`）、高 38 半径 16 的按钮、半径 13 高 38 的输入框、`r=8` 高 24 的模型行等紧几何完全不变；Hero/工作台/编辑卡片/设置与结果弹窗、大面板与足够宽松的菜单/行等自动统一为连续曲率。报告 §4.4 的三类紧致几何分支未被盲目套用常量。
- 轮廓在设备坐标（f64）构造：以右上角模板的 `(u,v)` 经正交基映射 `C + r·(u·back + v·forward)` 旋转/镜像到四角，顺时针依次为右上、右下、左下、左上，相邻角之间以直边相连。每段三次贝塞尔在**设备空间**用 de Casteljau 中点分割自适应细分，控制点到弦的距离均不超过 `0.01` 设备像素才落点；高 DPI 与大半径自动加密，小半径合并为少量线段，不产生重复顶点。
- **内描边**：风格只对外轮廓解析一次，内孔 `(r−width, w−2·width, h−2·width)` 强制与外轮廓同风格、反向绕行做外减内；若外轮廓退回圆弧，内孔必为圆弧；若外轮廓宽松，可证内孔同样满足宽松条件。避免外圈圆弧、内圈连续曲率造成环宽不均。
- **裁剪**：`push_round_clip` 的矢量掩码调用同一 `rounded_rect_polygon`，所以纯色填充、水平渐变、圆角裁剪叠加与直接描边/填充共享同一轮廓；GDI `HRGN` 仍由系统 `CreateRoundRectRgn` 生成以约束不透明/半透明文字，它只是圆弧近似，不参与矢量像素合形，贴边文字若进入亚像素差异区仍受系统整数区域约束（既有行为边界）。
- 既有圆形 `fill_circle`/`stroke_circle`/`stroke_ellipse`、细线 SDF、文字 ClearType 与局部动效缓存路径均未改；保留合成测试继续以整帧像素对照验证缓存与重绘一致。

### I.3 卡片阴影与轮廓同形（`src/ui/view_main.rs`、`src/ui/view_editor.rs`）

- 主界面 Hero/工作台与编辑卡片的 `draw_card_shadow`／`paint_card_shadow` 仍只绘制底缘可见的窄带。旧窄带高度为 `rad + dy`，`fill_round_rect` 的半径 clamp 实际生效的可见半径是 `min(rad, (rad+dy)/2)`；本次保留这一可见半径与各层 `(dy, inset, alpha)`，不改变阴影分布与浓度。
- 连续曲率的底缘从阴影底边向上占据 `E·r`，且整条矩形轮廓上下两角都成立需要高度至少 `2E·r`。因此把阴影带顶抬到 `bottom + dy − 2E·visible_r`（另加 `0.01` 逻辑 px 吸收 f32 舍入）。多出的高度位于不透明卡片背后，不可见；可见的底缘与卡片本体采用同一连续轮廓。设置、Toast、Modal、语言/模板菜单等整面板阴影复用默认连续样式，与各自面板同形。

### I.4 自动化验证

- 新增 `ui::paint::tests::continuous_corner_outline_matches_published_geometry_and_tight_shapes_fall_back`：宽松临界两侧判定、胶囊/紧矩形与显式圆弧逐点一致、`r=0` 四顶点、切点精确在 `E·r`、S2 对角中点 `(D+3Q+3N+I)/8 ≈ 0.29150692r`、全部顶点在包围盒内、顺时针凸转向叉积不反号、有向面积为正、分数坐标与极小半径合法。
- 新增 `ui::paint::tests::continuous_round_rect_fill_stroke_alpha_and_clip_match_area_reference_at_all_scales`：在 100%/125%/150%/200% 下用**独立参考**（测试内单独抄录报告常量 + 均匀参数 Bernstein 高密采样表 + 每像素 24×24 中点超采样，不复用产品的常量/细分/面积积分）对照实心填充、圆角裁剪填充、内描边、半透明填充（浅/深底）。同时断言默认 API 等于显式 `Continuous`、结果明显不同于同夹具 `Circular`、四角镜像灰度逐点一致（±1 级）、覆盖率达到与既有圆弧相同的误差带并具有足够多的中间覆盖率级数。既有圆弧参考、渐变裁剪、圆/环、GDI 泄漏与局部合成测试继续通过。
- 真实结果（本机，`cargo test --locked` 系列）：GUI 测试目标 **149 passed, 1 failed, 1 ignored**——唯一失败仍是既有基线 `ui::paint::tests::translucent_text_and_tracked_text_handle_negative_and_offscreen_coordinates`（`got 89`，未改该 GDI 半透明路径，未放宽断言）；忽略项为需显式触发、会改剪贴板的既有测试。库测试 **200 passed, 1 failed**——唯一失败仍是既有中文系统语言回退断言 `i18n::tests::prefs_round_trip_invalid_and_missing`（`left: ZhCn, right: En`）。本次新增两项全部通过，余下 147 项既有 GUI 用例全部通过，无新增失败。

### I.5 构建、实机复核与交付状态

- 环境：正在运行的旧 `target/release/ClaudeSwitch.exe`（PID 29496）先由用户手动退出，未终止用户进程。随后 `cargo build --release --locked` 退出码 **0**（`tmp/corner-release-build.log`）。最终 `target/release/ClaudeSwitch.exe` **1,075,712 字节**，构建时间 **2026-12-20 10:00:49**，SHA-256 `4A85D5CD3676CDBF0353D63BB18FBCE3FAB49A1EF58940F7CEAA52B18418EB9B`；`target/release/ClaudeSwitchCli.exe` 存在且可运行，**722,944 字节**，构建时间 **2026-12-20 09:26:54**，SHA-256 `BFCDBD33494A5A83E4B63F3959617FF750B8A85EF15EE2B8AEB61A2EFBFC8499`（本轮未改库/CLI 源码，cargo 复用与 HEAD 一致的已锁定产物）。`cargo check --locked --all-targets` 成功无警告；`git diff --check` 退出码 0。CLI 验收 `cargo test --locked --test cli_acceptance -- --test-threads=1` **4 passed**；`lead_acceptance` **3 passed**（在用户退出 GUI、互斥体空闲后执行）。本轮未执行 `git commit`/`git push`，因此按约定不生成新的便携 zip；`dist/` 旧包不含本次改动。
- 实机隔离复核（仅假供应商、假 Key、假库；沙箱 `prefs.json` 预置 `"autostart_default_applied": true`，未触碰真实供应商库、Claude 配置、剪贴板或真实开机自启开关）：在 2530×1911 物理外框 / DPI 192（逻辑 1252×920）的 release 窗口实际打开并检查主界面、设置弹窗、新增供应商编辑页与「从模板开始」下拉弹层。新增截图位于被忽略的 `tmp/corner-shots/`：`main-new-zh.png`、`settings-new-zh.png`、`editor-new-zh.png`、`template-menu-new-zh.png`；放大检查 Hero、工作台、设置面板、编辑卡片与模板菜单的四角，均无毛刺、漏底、彩边或自交；可见的 Hero/工作台底缘阴影随连续轮廓柔和收尾，设置分组里的拨钮/语言下拉、按钮与原生输入框继续保持圆弧/胶囊形。截图工具为 `tmp/window-shot.ps1`，验证进程为本次启动的沙箱实例并在结束后关闭。
- 前后像素对照：把未修改的 `994334c`（HEAD）在忽略目录的临时 git worktree 中单独构建成旧 release，用同一份假数据沙箱、同一窗口尺寸和同一截图参数采集 `tmp/corner-shots/main-old-zh.png`；对照脚本 `tmp/diff-old-new.ps1` 与差异掩码 `tmp/corner-shots/diff-mask.png`。整窗 2530×1911 中扣除与形状无关的悬停行状态和页脚动态会话 PID 文本后，仅 **1,854** 个物理像素发生变化，全部落在 Hero/工作台的外轮廓与底部阴影、以及当前选中的供应商行的圆角与 AA 边缘（其中 y<340 的 Hero 区域 566 个，其余 1,288 个）；其余正文、图标、直线边、圆形控件与布局 0 差异，证明优化只作用于圆角几何，没有移动或改色任何内容。对照用的临时 worktree、旧构建与旧沙箱已删除。
- 未包含/未改变：原生标题栏与窗口外框圆角仍由 Windows/DWM 绘制（本次只优化应用自绘的矩形圆角）；未引入新 crate、未改版本号、未改任何 CLI 契约或写入安全语义。`research/` 报告保持原文未改。

**版本说明（2026-12-20，v1.1.1）：** 以上为圆角改动初次验证时的 1.1.0 构建记录；随后代码已提交为 `9e40487`，并按发版流程将 `Cargo.toml`、`Cargo.lock`、`resources/app.manifest`、`docs/cli.md` 的版本升至 1.1.1，重新构建 GUI 与 CLI 并生成 `dist/ClaudeSwitch-v1.1.1-win-x64.zip`。1.1.1 的最终产物哈希与发布说明以对应的 GitHub Release 附件和校验值为准。

## 附录 J：设置里的出站代理（2026-12-21 增量，优先于前文）

本附录记录设置弹窗新增「使用代理」卡片后的当前几何、绘制与交互；前文关于设置弹窗高度、控件数量或保留式合成覆盖范围的描述，以本附录为准。

### J.1 范围与默认值

- 归属：代理只作用于 ClaudeSwitch 自身发起的在线请求（GUI 的 Key 检测、模型列表拉取、更新检查、测试代理、合并进来的「工具」面板 `latest` 版本元数据查询，以及 CLI 的 `models` / `check` 和需要查询更新的 `tools status`）。官方 Claude Code 安装器是用户显式点击后另行启动的 Anthropic PowerShell 进程，它自行联网，不经应用内代理也不获得保存的代理凭据。不配置 Claude Code，不向 `settings.json` 写代理环境变量，不改变系统代理或其他程序。
- 默认值：`enabled = true`、`ProxyScheme::Http`、`127.0.0.1:7897`、用户名和密码均为空。7897 是本机常见的本地混合端口；选择 HTTP 默认值是因为 Clash/Mihomo 等本地混合端口同时接受 HTTP 与 SOCKS5。GUI 首次启动且没有 `proxy.dat` 时立即保存这份默认值。
- 两种协议：SOCKS5（RFC 1928，可选 RFC 1929 用户名/密码）与 HTTP 代理（明文 `http://` 目标走前向代理，`https://` 目标走 CONNECT 隧道，可选 Basic 认证）。WinHTTP 不支持 SOCKS5，因此显式代理在 Windows 也统一使用 `ureq 2.12` + `rustls` + `socks`；无代理/旧接口的 WinHTTP 路径保持不变。
- 开启即显式：只走用户填写的代理，包含本地目标在内不回退环境变量或 Windows 系统代理；关闭即直连，不验证残留字段。不支持 IPv6 字面量代理地址、到代理本身的 TLS（`https://` 代理协议）、GSSAPI、Negotiate/NTLM。

### J.2 几何、排版与视觉

- `src/ui/view.rs`：`SETTINGS_H = 640`（原 352），新增 `SETTINGS_PROXY_CARD_H = 282`、`SETTINGS_PROXY_FIELD_H = 36`。`settings_layout(width, height, proxy_enabled)` 是绘制、命中、原生子控件定位的唯一几何来源；代理关闭时卡片只保留 60px 高的标题行（`SETTINGS_PROXY_CARD_COLLAPSED_H`），弹窗总高收为 418px（`SETTINGS_H_COLLAPSED`），顶边保持锚定，底部和后续控件整体上移，详见 J.6。展开态布局：
  - 原通用偏好组（语言、登录自启、隐藏密钥）位置不变；代理卡片在其下方 12px，宽同通用组。卡片内边距 16px，内容宽 480px。
  - 标题行沿用 `row_label` 的 14px Medium 标题 + 11.5px MUTED 描述；右侧 `40×22` 拨钮右边缘与上方两个拨钮右对齐（距卡片右 12px）。标题区底部有 1px `BORDER_SOFT` 分隔线。
  - 协议分段控件：一整条凹陷轨道内两个等宽 `240×32` 分段，文案 `SOCKS5` / `HTTP / HTTPS`。选中段用白色面 + 暖色点缀描边；悬停/按下用暖色状态；选中且聚焦时焦点环画在选中段上。禁用时轨道、选中面与文字一并褪色。
  - 第一行：`Proxy address` 输入框 `358×36` + 间距 10px + `Port` 输入框 `112×36`；第二行：`Username (optional)` 与 `Password (optional)` 各 `235×36`，间距 10px。标签为 11.5px Medium，启用 MUTED，禁用进一步减淡。
  - 「Test proxy / Testing…」按钮位于左下，高 34px，宽取空闲/忙碌两文案估算的较大值且不小于 104px；右侧 10px 起是内联结果区，宽约 356px，最多两行 12px Medium，行高 18px，左侧 16px 状态图标。成功用 `CheckCircle` + Success 色，其余按 Tone 取 Info 图标与对应文字色；忙碌时按钮内画旋转指示器，结果区显示「正在测试…」。
  - 「Check for updates」在代理卡片下方 14px，结果仍在其右侧；版本号与 Done 仍在底部，互不重叠。窗口宽度低至约 1000 逻辑像素、对话框宽度由 560 收缩时仍保持不溢出。
- `src/ui/view_settings.rs`：`paint_proxy_card`、`paint_proxy_input`、`paint_proxy_scheme_button` 均复用既有 token、`draw_button`、`icons::draw`、`paint_toggle`，无新增主题色/字体层级。输入框自绘底座：圆角 10、`INPUT_BG` 填充；未聚焦启用为 `BORDER` 1px，聚焦时外扩 3px 的 `FOCUS_RING` 3.5px 光晕 + `ACCENT` 1.5px 边框，禁用为 `BORDER_SOFT` 1px。真实文字、光标、选区、IME 和密码圆点由四个原生 EDIT 子控件绘制，位置来自 `native_edit_rect(0, rect)`（水平内缩、22.5px 单行文本带在 36px 内垂直居中），背景/文字色仍由 `WM_CTLCOLOREDIT` 统一提供，禁用态用 MUTED。
- `src/ui/motion.rs`：`ToggleKind::{Autostart, Mask, Proxy}`，`SettingsFx { autostart, mask, proxy }`；代理拨钮与既有拨钮共用 180ms 局部像素补间、按压/反向和减少动画偏好。局部损伤矩形只有 40×22 拨钮外扩 4px，不重画整窗。

### J.3 控制器、焦点与持久化

- 原生子控件：`src/ui.rs` 新增四个隐藏/按需显示的原生 `EDIT`（地址、端口、用户名、密码；密码带 `ES_PASSWORD`，各自长度上限 253/5/255/255 字符）。`sync_proxy_children` 只在设置打开、主页、无模态/测试结果/语言菜单时把它们放到绘制好的底座内并置于上方；关闭设置、切换语言菜单等立即隐藏；关闭代理时随下方填写区一起收起（J.6）。原生文字是编辑中的规范值：`EN_CHANGE` 写入内存状态；测试前、关闭设置前再整体从控件同步一次。
- 持久化：`proxy.dat` 位于 `state.dat` 同目录。Windows 上整个 JSON 载荷（含可选用户名、密码）经 CurrentUser DPAPI 加密，使用独立附加熵 `claude-switch.proxy.dpapi.v1`，外层 `CLSWPRX1` 魔数 + 版本；Linux 无 DPAPI，写 0600 明文 JSON。保存走 `vault::write_atomic`，加载校验文件大小、版本、字段长度及解密/完整性。`prefs.json` 结构不变，不含任何代理字段或密码。`ProxyConfig`/`ValidatedProxy` 的 `Debug` 对密码打码；传输临时字符串与明文缓冲区用 `zeroize` 清零；任何状态文本只含固定模板与耗时/HTTP 状态，不含主机凭据或底层错误原文。
- 输入与校验：地址接受主机名/IPv4（去首尾空白，拒绝 scheme、路径、嵌入端口、冒号/IPv6、空串、控制字符）；端口必须 1..65535；用户名密码同时为空或同时非空，各 ≤255 字节且无控制字符；用户名不允许 `:`、`@`、`/`（ureq 2.x 内联代理串与 Basic user-id 的限制），密码允许 `@`、`:` 等普通可打印字符。开关保存后的端口仅在草稿为合法数字时更新；非法草稿保留在输入框等待修正，不写入非法配置、不联网。
- 焦点：`SETTINGS_FOCUS_*` 扩为 12 个索引（语言、自启、掩码、代理开关、协议分段、地址、端口、用户名、密码、测试、更新、完成）。Tab/Shift+Tab 走同一视觉顺序，关闭代理时跳过其字段、协议与测试。原生输入框内普通字符、光标与选区键、Ctrl+A/C/V 交给 EDIT；Esc 关闭设置并保存，Tab 循环焦点，Enter 等价于点击「测试代理」。鼠标点击底座内边距也把焦点交给对应 EDIT；点击自绘控件会把焦点收回父窗口，避免继续输入误改隐藏的代理字段。`focus_rect` 对协议分段返回整条轨道范围（焦点环随选中段落在其中一半）。
- 测试：`proxy::test_proxy` 固定请求 `https://api.github.com/zen`，15 秒总预算、匿名 HTTPS GET；先本地校验，非法配置直接显示对应中文字段错误，不建线程。通过后后台线程执行，UI 线程用 100ms 定时器轮询；任何完整 HTTP 响应记为成功并报告状态码与毫秒数；HTTP 407、SOCKS5 认证被拒（`PermissionDenied` / authentication failed / no acceptable auth）为认证失败；超时为 Timeout；连接/DNS/隧道失败为 Unreachable。修改任意字段、切换协议、关闭开关、关闭设置或销毁窗口都会置取消标志、停轮询并丢弃旧结果；后台线程有界 15 秒，不触碰 UI 句柄，结算通过互斥槽交回 UI 线程。
- 更新检查与 GUI Key/模型动作均克隆当前 `ProxyConfig` 到各自后台线程，调用同一套共享传输函数，不再直接调用旧无代理入口。更新检查新增 `ProxyAuth` / `ProxyInvalid` 两种内联状态。显式 HTTP 代理访问明文 HTTP 目标时，Basic `Proxy-Authorization` 由 `proxy::plain_http_proxy_authorization` 只在发往代理的请求上附加；HTTPS CONNECT 与 SOCKS5 凭据只进各自握手/隧道，绝不进入上游请求。失效的配置在发请求前拒绝（GUI `InvalidInput`，更新 `ProxyInvalid`）。

### J.4 保留式合成修正

- 新增代理控件全部接入 `settings_hover_damage`：拨钮、SOCKS5 段、HTTP 段、Test 按钮。悬停移动仍只从底图恢复旧/新局部矩形并重绘；选择 HTTP 整段 hover 的损伤约 248×40 逻辑像素，仍在卡片内。Test 忙碌/结果通过 `invalidate_overlay_only` 重建弹窗，复用压暗页面缓存。
- 补测时发现并修正两个旧保留式路径边界：①按下自绘控件时若焦点索引变化，原焦点环会残留在未损伤区域；现在 `on_lbutton_down` 识别 `focus_changed` 并做一次真实重建，而不是局部损伤。②重建底图时此前只暂时移除 hover，没有移除 pressed，若在按下与抬起之间重建，底图会记住按下色；现在底图同时按中性 hover/pressed 绘制，重建后把当前 hover 与 pressed 各自所在矩形加入局部实时叠绘。这样短按、按住重绘、抬起后恢复都由同一 `paint_settings_surface_with_fx` 实时状态决定。
- `retained_settings_compositing_matches_full_repaint_for_hover_press_and_menu` 在 125% DPI 下扩展覆盖代理拨钮、两个协议分段、Test 的 hover、按下 SOCKS5 段、带成功结果的 overlay-only 重建与清除结果；逐像素与完整 `render_frame` 比较，全部 0 差异。另有 `proxy_controls_persist_choices_validate_before_testing_and_render_results` 覆盖关闭即保存/禁用从属控件、重新启用切到 SOCKS5 后保存、半填凭据本地拒绝不启动线程、六种测试结果到文案/Tone 的映射；`settings_dialog_is_compact_grouped_and_every_control_is_reachable` 覆盖新矩形全部在卡片内、协议/测试禁用与忙碌命中、焦点环范围。

### J.5 验证与交付记录（2026-12-21）

- 自动化（锁定依赖，顺序执行避免真实 CLI 进程互抢同一命名互斥体；`cargo test --locked --no-fail-fast -- --test-threads=1`）：库单测 **209 passed, 1 failed**（唯一失败为既有基线 `i18n::tests::prefs_round_trip_invalid_and_missing`：中文系统返回 ZhCn，断言 En）；GUI 二进制 **150 passed, 1 failed, 1 ignored**（唯一失败为既有基线 `ui::paint::tests::translucent_text_and_tracked_text_handle_negative_and_offscreen_coordinates`，`got 89`；忽略项为既有剪贴板测试）；真实进程 `cli_acceptance` **4 passed**；`lead_acceptance` **3 passed**；新增 `proxy_transport` **7 passed**；doc-tests 0。新增代理单测覆盖默认值、校验、凭据脱敏/明文头规则、禁用直连、DPAPI 往返/无临时残留/不落明文、损坏或截断拒绝、取消与零预算不联网。默认并行跑 `cli_acceptance` 时多个真实子进程会互报 `APP_BUSY`，串行 `--test-threads=1` 全部通过，与代理改动无关。
- 回环端到端（`tests/proxy_transport.rs`，只用临时回环 socket 与假凭据）：真实 SOCKS5 服务端校验 RFC 1929 用户名/密码，Key 检测、模型列表、更新检查、测试代理全部经隧道成功且上游看不到代理头；SOCKS5 与 HTTP 代理的无认证模式可用；HTTP 前向代理 Basic 认证下 Key 检测/测试成功，密码含 `@` 与 `:` 可用，`Proxy-Authorization` 只到代理、不到源站；错误 HTTP/SOCKS 凭据映射认证失败且摘要/CLI 输出不含假密码；非法配置在联网前拒绝、关闭代理直连；拒绝连接的端口两种协议均为 Unreachable；只 accept 不应答的静默代理在调用预算内为 Timeout。CLI 控制器单测验证真实保存的 `proxy.dat` 被 `models`/`check` 读取、明文 HTTP 前向请求带代理认证且目标为 absolute-form、损坏文件返回 `STATE_ERROR` 不直连。
- 实网连通性（用户提供并明确可用的局域网 SOCKS5 与 HTTP 代理，同一地址端口，无需认证；仅匿名探测，不涉及供应商 Key）：两种协议调用正式 `proxy::test_proxy` 均得到 `Reachable { http_status: 200 }`，耗时约 567ms（SOCKS5）与 507ms（HTTP）；同一配置的 `update::check_latest_with_proxy` 均得到 `UpToDate`、HTTP 200，约 530ms / 519ms。临时探针未留在仓库。
- 界面验证：在隔离临时库的 100% DPI headless `render_frame` 中实际渲染并通过图像工具检查了启用（选中 HTTP、地址框焦点环、成功结果）与关闭（控件褪色、认证失败内联提示）两种设置画面；卡片完整位于 560×640 弹窗内，层级、间距、描边与底部按钮无重叠。临时预览脚本与 BMP/PNG 已删除。由于正式启动路径会 `sync_current_exe` 改写本机真实自启项，未直接启动 release GUI，也未把 headless 画布预览冒充原生子控件截图；原生 EDIT 样式/定位沿用已有编辑页管线并由几何与消息测试覆盖。
- 交付：`cargo build --release --locked` 退出码 **0**（2026-12-21 10:03），`target/release/ClaudeSwitch.exe` 2,348,544 字节、`ClaudeSwitchCli.exe` 1,968,128 字节；`ClaudeSwitchCli.exe --version` 输出 1.1.1。引入显式代理传输后两个 exe 体积增大（rustls/ureq/socks 编入），没有新增常驻线程或服务；代理测试线程仅在用户触发期间存在且最长 15 秒。未递增版本号，未生成新 zip（按约定 zip 仅在提交/发版时生成），未提交或推送。

### J.6 关闭代理时收起下方填写区（2026-12-21 用户反馈追加，覆盖 J.2/J.3/J.4/J.5 中关于禁用态的旧描述）

- 交互变更：代理开关为关闭时，卡片只显示标题、说明与关闭态拨钮；分隔线、协议分段、地址/端口、用户名/密码、「测试代理」、旧测试结果全部不绘制。原生 EDIT 子控件同时隐藏，不保留禁用但可见的空输入框，也不能被命中、Tab 聚焦或通过底座内边距拿焦点。保存的 host/port/scheme/凭据不删除，重新开启后原样回显；测试结果与进行中的测试在关闭时已取消并清除。
- 几何：`settings_layout(width, height, proxy_enabled)` 显式接收展开状态。展开态 `SETTINGS_H = 640`、`SETTINGS_PROXY_CARD_H = 282` 与此前完全一致；关闭态卡片高 `SETTINGS_PROXY_CARD_COLLAPSED_H = 60`（标题 y+8..+27、描述 y+27..+43、34px 内容上下留白均衡），弹窗总高 `SETTINGS_H_COLLAPSED = 418`，`SettingsGeometry.proxy_expanded = false`，卡片内所有详情矩形置为 `Rect::default()`。弹窗宽度与顶边不变（顶边始终按展开高度居中计算），所以拨钮留在指针下不动；只收起底边，更新按钮、更新结果、版本号与 Done 整体上移 222px（视口足够时），间距关系不变。视口高度仅 480/600 时折叠态 418px 的弹窗仍完整位于工作区。
- 绘制与状态：`paint_proxy_card` 在画出标题行和拨钮后，遇到 `!g.proxy_expanded` 直接返回，不存在第二套折叠控件；`SettingsGeometry::hit_with_proxy` 只在 `proxy_enabled && proxy_expanded` 时命中协议/测试，`focus_rect` 对六个被收起的焦点索引返回 `None`。原展开位置折叠后可能自然落到可见的「检查更新」等控件上，但绝不会命中隐藏详情。`sync_proxy_children` 的显示条件加入 `proxy.enabled`，收起即 `ShowWindow(SW_HIDE)`。`on_proxy_enable_clicked` 若发现逻辑焦点仍在即将隐藏的协议/测试索引则归位到代理开关；无论落盘成功与否都先同步原生子控件。落盘沿用关闭也保存实际开关值，不覆盖凭据。
- 动效与保留式合成：展开状态改变使弹窗几何变化，代理开关切换走一次完整 `invalidate()` 重建底图和折叠/展开后的布局；拨钮 180ms 补间仍保留，重建底图为目标关闭态，存活的补间只在拨钮小矩形内实时叠绘。后续 tick 只损伤 40×22 拨钮外扩 4px 的局部区域，压暗主页缓存复用，不逐帧重画整窗；停稳后的画面与普通 `render_frame` 完全一致。
- 新增/加强的自动化：`proxy_off_collapses_every_detail_control_and_folds_following_rows_up` 在 1000/1252/1920 宽及 480/600 矮视口检查关闭态高度、顶边锚定、拨钮/通用组不动、详情矩形为空、隐藏控件不获得命中或焦点、更新/版本/完成按钮精确上移、重新展开与原几何完全相等；`proxy_controls_persist_choices_validate_before_testing_and_render_results` 增加关闭时焦点从隐藏输入框归位、geometry 收起再展开、持久化开关值；`retained_settings_compositing_matches_full_repaint_for_hover_press_and_menu` 追加真实切换关闭、折叠后更新/完成/拨钮 hover、鼠标停在旧地址位置不复活隐藏高亮、再次开启，全部与完整重绘 0 像素差；`collapsed_proxy_toggle_animates_locally_and_matches_settled_frame` 验证折叠态拨钮从旧 ON 位置出发的起始/中途帧只改拨钮矩形内像素、不重建压暗页、结束帧等于 settled 重绘。
- 视觉复核：隔离临时库 100% DPI headless 渲染关闭态并转 PNG 目检：仅剩标题/关闭态拨钮的 60px 卡片、上移的 Check for updates、版本号与 Done 布局均衡，旧密码/失败提示完全不显示；临时渲染测试与图片已删除。原生子控件在折叠态为隐藏状态，由上述显示条件与几何单测覆盖。
- 最终自动化（`cargo test --locked --no-fail-fast -- --test-threads=1`）：库单测 **209 passed, 1 failed**；GUI **152 passed, 1 failed, 1 ignored**（新增两项均通过；失败/忽略仍只是附录 J.5 所列两项既有基线）；`cli_acceptance` **4 passed**；`lead_acceptance` **3 passed**；`proxy_transport` **7 passed**；doc-tests 0。代理传输实现本轮未改，上一轮实网两协议探测结果仍适用。
- 最终 release：`cargo build --release --locked` 退出码 **0**（2026-12-21 10:16:34），`target/release/ClaudeSwitch.exe` 2,348,544 字节，SHA-256 `A89C64028A0845CC43C8FD32055347DEB97C8D35A4550D39B46A159DE2B52BCC`；`ClaudeSwitchCli.exe` 保持 1,968,128 字节、时间 10:03:06，SHA-256 `D54418084A410F294E4FCD017103320EB9FFBFC88DE67A34C3FCA998DD1FD7EA`（本轮仅 GUI 变更，CLI 产物未变）。未改版本号、未提交、未推送、未生成 zip。

### J.7 开关的焦点环改为仅键盘可见（2026-12-21 用户截图反馈追加）

- 反馈：截图里「登录时自动启动」「隐藏密钥」两个开启态拨钮看起来比第三个关闭态拨钮小。实测用户截图（536×200 原始 PNG）：前两行开启态均为 `40×22`，主填充 `#9B5B32` 各 504 像素，完全一致；第三行关闭态轨道同为 `40×22`、主填充 `MUTED #7A6D63` 也是 504 像素，但外围多了一圈由 `argb(150, ACCENT)` 合成到卡片底色的焦点环 `#C29A7D`，可视包围盒变成 `44×26`。原因是鼠标点击自绘控件后仍保留并绘制了焦点环，不是三个开关的几何尺寸不同，也不是错觉：只有被最后点击的那个自绘控件会额外外扩上下左右各 2px。
- 处理：`UiState` 新增 `settings_focus_visible`（`SettingsVm.focus_visible`），设置内自绘控件采用 focus-visible 语义。打开对话框保持原有初始焦点显示；用鼠标在自绘控件上按下或点击空白处时置 `false`，若此前有环则走完整重建清掉旧环；原生 EDIT 获得焦点（鼠标或键盘）始终为 `true`，保留输入框的聚焦边框/光标反馈。Tab、Shift+Tab、方向键循环焦点以及 Enter/Space 键盘激活都会置 `true` 并重建，键盘用户仍能看到 4px 外扩的清晰焦点环。`paint_settings_surface_with_fx` / `paint_proxy_card` 仅在 `focus_visible` 为真时把焦点索引交给各控件的 focused 状态；不新增第二套开关或位图。
- 观感：指针点击后，开启态和关闭态拨钮都以相同的 `40×22` 胶囊轮廓呈现；关闭态只是用较中性的 `MUTED` 和左侧白色旋钮表达状态。独立 headless 渲染真实鼠标按下/抬起路径后的关闭态，量得可见轮廓 `40×22`、`MUTED` 主填充 504 像素，与开启态主填充面积一致，无残留环。键盘聚焦时仍存在有意外扩的焦点环，这是可访问性状态而非常规尺寸。
- 顺带修正：为验证键盘路径，发现 `settings_focusable` 在折叠态仍包含已隐藏的协议分段，且自绘控件的 Shift+Tab 忽略反向标志。现在关闭代理时 Tab 顺序只保留语言、自启、掩码、代理总开关、更新检查、完成；自绘控件 Shift+Tab 正确反向循环，原生 EDIT 分支保持原行为。
- 自动化：新增 `pointer_focused_toggle_keeps_track_size_and_keyboard_focus_reveals_ring`，经真实 `on_mouse_move/on_lbutton_down/on_lbutton_up` 路径确认指针焦点 `focus_visible=false`、关闭后轨道不位移；随后 Tab、Shift+Tab 回到同一开关，逐像素比较仅拨钮外 3px 内的环像素不同，轨道内部像素相同；再置回指针态帧完全一致，Space 键盘激活重新显示焦点环。`proxy_controls_persist_choices_validate_before_testing_and_render_results` 增加折叠态精确 Tab 列表断言。本轮 GUI 单测 **153 passed, 1 failed, 1 ignored**，两项失败/忽略仍为既有基线；库单测 209 passed, 1 failed，`lead_acceptance` 3 passed、`proxy_transport` 7 passed。
- 最终重建（2026-12-21 10:30）：用户退出正在运行的 release GUI 后，`cargo build --release --locked` 退出码 **0**；`target/release/ClaudeSwitch.exe` 2,348,544 字节、时间 10:30:58、SHA-256 `62B94EF4EAAE854E3949B0D126AA75448099D167D3F7F5287924FE69EE73EFF3`；`ClaudeSwitchCli.exe` 保持 1,968,128 字节、时间 10:03:06、SHA-256 `D54418084A410F294E4FCD017103320EB9FFBFC88DE67A34C3FCA998DD1FD7EA`（本轮仅 GUI 改动）。锁释放后重跑 `cargo test --locked --test cli_acceptance -- --test-threads=1`：**4 passed**。未改版本号、未提交、未生成 zip。

### K. 「启动时候立刻缩小到托盘」与日常常驻托盘（2026-12-21，含用户反馈修正）

- 交互与从属关系：设置通用组为四行，顺序是语言、登录时自动启动、**启动时候立刻缩小到托盘**、隐藏密钥；新行紧贴「登录时自动启动」下方，拨钮同为 `40×22` 且右缘对齐。新配置和不含该字段的旧 `prefs.json` 都默认勾选。它只决定「带登录启动标记的这一次启动是否隐藏」，唯一判据是 `should_start_in_tray(launched_by_autostart, minimize_to_tray, autostart_on) = launched_by_autostart && minimize_to_tray && autostart_on`。手动双击/资源管理器/终端启动没有标记，`launched_by_autostart=false`，即使自启与偏好都开也正常显示主窗口；带标记启动但未勾选或注册表自启关闭时也显示窗口。早期实现只按后两项判断、导致双击 exe 被直接隐藏，已废弃。说明文案同步改为中文「随系统登录自启时直接在托盘运行，不弹出主窗口」、英文 “At sign-in, stay in the tray without opening a window”，明确它只影响登录自启；`i18n::tests::settings_tray_description_and_disabled_reason_fit_the_row_label_column` 按 11.5px 字体估算宽度验证两种语言的说明与禁用原因在最窄 332px 标签列内留有余量，不会被省略号截断。
- 置灰态：关闭上方「登录时自动启动」或在任务管理器/系统设置停用它后，读回的 `autostart_on=false` 立即令本行置灰。标题由 `FG` 褪为 `mix(MUTED, group_bg, 190)`，说明由 `MUTED` 褪为 `mix(MUTED, group_bg, 140)` 并改为原因提示（中文「先开启上方的『登录时自动启动』」，英文 “Turn on Launch at sign-in above to use this”）；拨钮改用 `TOGGLE_DISABLED_ON = mix(MUTED, SURFACE_WARM, 130)` / `TOGGLE_DISABLED_OFF = mix(MUTED, SURFACE_WARM, 55)` 与白色旋钮，无强调色、悬停、按下或焦点环。置灰行保留上次保存的勾选位置，不响应指针命中、不进入 Tab 顺序、键盘激活为空操作，也不会改写偏好；重新开启开机自启后原选择恢复可交互。关闭自启时 `on_autostart_clicked` 以一次完整失效重建对话框，自启拨钮的 180 ms 补间仍在重建后的实时 fx 叠层中完成；新拨钮 `ToggleKind::Tray` / `SettingsFx::tray` 在可用时与其它开关走同一局部补间与损伤路径。置灰只是从属关系，不影响日常托盘是否存在。
- 几何（覆盖早期「三行、`SETTINGS_H=640`」描述）：`SETTINGS_ROW_COUNT=4`、`SETTINGS_ROW_H=54`、`SETTINGS_H=694`、`SETTINGS_H_COLLAPSED=472`（收起代理上移 222px、顶边锚定）。`SettingsGeometry.rows` 为 `[Rect; 4]`，新增 `tray_toggle`；代理卡片、更新按钮、版本号与完成按钮整体下移 54px，内部间距不变。展开态弹窗在 1000×720 最小客户区内完整（顶 13、底 707）；折叠态在可用高度足够时完整显示。焦点索引新增 `SETTINGS_FOCUS_TRAY=2`，其后各项顺延，`SETTINGS_FOCUS_COUNT=13`；`SettingsGeometry::hit_with_state(..., tray_enabled)` 与 `focus_rect_with_tray` 接收自启状态，旧 `hit_with_proxy` / `focus_rect` 保留并默认托盘行可用。进入设置时 `on_autostart_clicked`/悬停仍从注册表读回实时状态；无窗口的 headless 夹具 `refresh_autostart_state` 在 `hwnd` 为空时直接返回，不接触真实注册表。
- 存储：`prefs.json` 新增非敏感布尔字段 `minimize_to_tray`（serde 缺省 `true`），由 `UiPrefs` 读写；它只保存登录自启时是否隐藏的偏好，不控制日常托盘是否存在，也不保存自启开关实时状态。`UiState.minimize_to_tray` 在首帧前由 `prefs.json` 装载，默认 `true`。
- 登录启动标记（`src/autostart.rs`）：新增 `LAUNCH_FLAG="--autostart"`、`args_request_autostart`、`launch_command_for_path`。`Run\ClaudeSwitch` 的值改为 `"<带引号的 exe 绝对路径>" --autostart`；`current_exe_command()` 供 `enable_current()` 与每次 GUI 启动的 `sync_current_exe()` 使用带标记格式。`run_ui` 用 `std::env::args_os().skip(1)` 检查精确参数，不信任可执行文件名或前缀匹配；用户手动运行没有参数。移动路径或从旧版升级（旧值没有标记）时，首次运行新版会原地改成带标记命令，保留任务管理器/系统设置写入的停用决定；关闭自启仍删除 `Run` 与同名 `StartupApproved`。`Run` 上限仍为 260 个 UTF-16 单元，` --autostart` 占 12 个，因此带引号路径本身最多 248 个单元；单元测试覆盖格式、长度边界、精确参数解析、旧值升级与隔离临时注册表的启用/停用往返。
- 日常常驻托盘（`src/ui/tray.rs` 与 `UiState`）：启用 `windows-sys` 的 `Win32_UI_Shell` 特性，无新 crate、无第二个窗口、无线程、无服务。`run_ui` 每次 GUI 启动都在 `init_autostart()`/几何初始化后调用 `TrayIcon::install(hwnd, hinst, t("app.title"))`，与是否登录启动、两个开关如何设置无关；图标用应用自身 `app.ico` 的小图标，`NIM_ADD` 成功才持有 `TrayIcon`。仅当 `state.tray.is_some()` 且三项启动判据全真时首帧保持隐藏（窗口创建时没有 `WS_VISIBLE`，不显示也不闪现）；`NIM_ADD` 失败时正常 `ShowWindow`，`tray=None` 使 `WM_CLOSE` 继续走真正退出，绝不出现没有入口的隐藏进程。图标在窗口可见、系统最小化、隐藏于托盘时都保留，`restore_from_tray` 不再 `take()` 图标。
- 托盘回调修复：第一轮曾请求 `NOTIFYICON_VERSION_4` 并只按 `wParam==NIN_SELECT/…` 分类，但真实鼠标点击由 Explorer 以默认 legacy 形状送达——鼠标消息在 `lParam`、`wParam` 不可靠——导致普通点击无效；当时仅注入 v4 `wParam` 的探针掩盖了问题。现在移除 `NIM_SETVERSION` 版本请求，保持默认 legacy 回调：`tray_event` 先独立于 `wParam` 检查 `lParam` 的 `WM_LBUTTONUP`/`WM_LBUTTONDBLCLK`（打开/前置）与 `WM_RBUTTONUP`/`WM_CONTEXTMENU`（菜单）；仅当 `lParam` 不是鼠标消息时，才把 `wParam` 低字的 `NIN_SELECT`/`NIN_KEYSELECT`/`WM_CONTEXTMENU` 当作兼容提示。悬停、按下、移动、滚轮和无关消息返回 `None`；单测对 `wParam` 为 0、图标 id、任意坐标值都验证左键/双击/右键分类一致。右键用 `CreatePopupMenu`/`TrackPopupMenuEx` 原生菜单，默认项为「打开主界面 / Open ClaudeSwitch」，下方为「退出 / Exit」；`TaskbarCreated` 是运行期注册的一次性消息，Explorer 重启后无论窗口可见、最小化或隐藏都重新 `NIM_ADD`。`WM_DESTROY` 与 `UiState::drop` 幂等移除图标，`TrayIcon::drop` 释放私有 `HICON`。
- 打开/前置与关闭语义：`tray_reveal(visible, iconic)` 是纯函数——已最小化（含隐藏且最小化）→ `SW_RESTORE`；隐藏且未最小化 → 先失效重绘、`SW_SHOW`、`UpdateWindow`；已可见 → 只前置，不改变大小、位置或最大化状态。恢复后调用 `activate_main_window`：先查 `GetForegroundWindow`/`SetForegroundWindow`，若任务栏或其它进程仍占前台，则临时 `AttachThreadInput(foreground_thread, own_thread, TRUE)` + `BringWindowToTop` + `SetForegroundWindow`，随后必定解除附加，必要时以 `SwitchToThisWindow` 兜底；只裸调 `SetForegroundWindow` 在真实点击时会被前台锁拒绝，故保留这条实测补强。`hide_in_tray` 只 `ShowWindow(SW_HIDE)`，不销毁窗口、不摘图标、不清设置页或编辑草稿、不停止计时器和后台回收。`close_disposition(tray_installed, exit_requested)` 也是纯函数：`WM_CLOSE`（标题栏 ×、Alt+F4、任务栏关闭）在 `tray.is_some() && !exit_requested` 时只隐藏，否则交 `DefWindowProcW` 真正销毁；最小化按钮与 Win+↓ 不被拦截，保持系统原生最小化到任务栏。`exit_from_tray` 只由托盘菜单「退出」调用：置 `exit_requested=true`、立即移除并释放图标、再 `PostMessageW(WM_CLOSE)` 走正常清理。`WM_QUERYENDSESSION` 置 `exit_requested=true` 并返回 1，`WM_ENDSESSION(FALSE)` 时复位，确保注销/关机不被关闭到托盘拦截；若会话结束被取消则恢复日常行为。`WM_RESTORE_FROM_TRAY=WM_APP+0x71` 仍由 `instance::activate_existing_window` 在第二实例发现主窗口隐藏时发送，现走同一恢复路径但保留图标；第二实例退出码 0。
- 单测与样式：`autostart` 新增/更新 4 项相关测试；`i18n::tests::ui_prefs_default_mask_on_for_legacy_files_and_round_trip_without_autostart_state` 验证旧文件缺省勾选、磁盘键名与往返；`ui::tray::tests` 三项覆盖 legacy/兼容回调分类、无关消息与 `TaskbarCreated` 稳定；`ui::tests::startup_hides_only_for_marked_sign_in_launch_with_preference_and_autostart_on` 穷举三参真值表（含手动启动在任意偏好组合下永不隐藏）；`daily_tray_restore_and_close_semantics_are_independent_of_startup_preferences` 覆盖全部 visible/iconic 组合与关闭/退出/无图标回退矩阵；`tray_toggle_is_checked_by_default_persists_and_is_inert_when_autostart_is_off` 走真实鼠标/键盘控制器路径验证默认、持久化、置灰不可点/不可聚焦/不改写及重新启用；`tray_toggle_renders_accent_when_enabled_and_greyed_when_autostart_is_off` 在 100% DPI 离屏渲染逐像素断言启用/置灰拨钮的强调、静音、两种禁用轨道、无悬停高亮且禁用拨钮内无强调色；`view::tests` 更新四行几何、命中、焦点与 720 最小高度，`retained_settings_compositing...` 追加托盘行悬停的保留式合成对照。设置相关 headless 夹具不接触真实注册表；第一轮人工复核的中/英文、启用/两种禁用离屏帧四行布局与下方控件无重叠仍然适用，最终文案仅缩短了本行说明并用上述宽度测试锁定。
- 最终自动化（`cargo test --locked --no-fail-fast -- --test-threads=1`，2026-12-21 最终源码）：库单测 **214 项中 213 passed、1 failed**，唯一失败是既有中文系统基线 `i18n::tests::prefs_round_trip_invalid_and_missing`（回退 `ZhCn` 而断言 `En`）；GUI 二进制 **162 项中 160 passed、1 failed、1 ignored**，失败是既有绘制基线 `ui::paint::tests::translucent_text_and_tracked_text_handle_negative_and_offscreen_coordinates`（`got 89`），忽略项为既有剪贴板用例；本轮新增/重命名的启动判据、关闭/恢复矩阵、托盘回调与文案宽度测试全部通过。`cli_acceptance` **4 passed**、`lead_acceptance` **3 passed**、`proxy_transport` **7 passed**、doc-tests 0。`cargo test` 退出码因此为 101，仅由上述两项既有失败造成。测试期间旧进程占用互斥体曾令 `cli_acceptance` 4 项返回 `APP_BUSY`；用户明确授权结束旧进程后，干净重跑为 4 passed。
- 最终 release 物理输入实测（2026-12-21，针对下方哈希的最终 `target/release/ClaudeSwitch.exe`）：用 `pwsh 7` 探针为每个场景预置独立 `tmp/probe/sandbox/<case>`，仅把子进程的 `LOCALAPPDATA`/`APPDATA`/`USERPROFILE`/`HOME`/`CLAUDE_CONFIG_DIR` 指向沙箱，`prefs.json` 预置 `autostart_default_applied:true`、`mask_keys:true`、相应 `minimize_to_tray` 与语言，沙箱内只有空 `{"env":{}}` 配置，无真实供应商/密钥。启动、点击、关闭全部是最终 release 的真实进程与真实窗口：通过系统鼠标输入（`SetCursorPos`+`mouse_event`）点击 Explorer 通知区、主窗口标题栏关闭按钮与原生弹出菜单；用 `Shell_NotifyIconGetRect` 验证图标真实存在，`EnumWindows` 按进程/类名取主窗口与 `#32768` 菜单，核对 `IsWindowVisible`/`IsIconic`/`GetForegroundWindow`/`GetWindowRect` 与进程退出码。四个场景共 **23 项断言全部 PASS**：
  - **A 手动双击语义（无参数，`minimize_to_tray:true`，Run 已启用）**：启动即 `Visible=true`；真实左键点托盘后仍可见且把主窗口带到前台（即使它原本已被其他窗口盖住），图标保留；真实点击标题栏 × 后进程存活、`Visible=false`、图标仍可查询；真实左键点托盘重新显示并前置，窗口矩形与隐藏前逐值相同，图标仍保留；真实右键点托盘弹出原生菜单（158×59px，位置随图标），真实左键点菜单底部「退出」后进程以退出码 0 结束。最终截图确认恢复后的主界面与带「打开主界面」「退出」的菜单。
  - **B 带 `--autostart` 且偏好开启、Run 启用**：启动后 `Visible=false`、进程存活、真实图标存在；真实左键点托盘后显示并前置，图标保留；真实点 × 再次隐藏且不退出；直接启动第二个 `ClaudeSwitch.exe`（无参数）退出码 0，隐藏的主实例被恢复并前置，图标仍在；对主窗口执行原生 `SW_MINIMIZE` 后 `Iconic=true`、进程与图标仍在，真实左键点托盘恢复为 `Iconic=false`、可见并前置，图标仍保留；真实右键→点击「退出」进程退出码 0。
  - **C 带 `--autostart` 但 `minimize_to_tray:false`、Run 启用**：启动即显示主窗口且仍有日常托盘；真实点 × 隐藏但存活，图标在；真实左键点托盘重新显示并前置；真实右键→「退出」退出码 0。证明托盘和关闭到托盘不依赖启动偏好。
  - **D 无参数手动启动、`minimize_to_tray:false`、英文界面**：启动即可见并带托盘；真实右键弹出英文菜单（217×59px）→点「Exit」退出码 0。
- 真实环境边界：探针运行在共享桌面，其他程序的窗口/托盘图标会同时进出；最终这一轮探针有两次注入点击落在图标重排/焦点切换的间隙，按新取得的稳定图标矩形重试后同一点击路径成功（A 的右键菜单第 2 次尝试、B 的首个隐藏窗口左键第 2 次尝试），其余全部首次命中。应用侧不依赖重试逻辑：最终多轮真实左键/右键/菜单点击均实际进入 legacy 回调并成功。真实 `HKCU\...\Run\ClaudeSwitch` 在修复前是用户原有的无标记值；第一次启动新版 release 时由产品自身的 `sync_current_exe()` 正常校准为 `"H:\Project\claude-switch\target\release\ClaudeSwitch.exe" --autostart`，探针前后均为该值，`StartupApproved` 同名值保持不存在。除这次产品自身的正常校准外，没有为了测试改写、停用或删除真实启动项；`autostart_on=false`（含任务管理器停用）下的启动/关闭行为由纯函数真值表与合成快照单测覆盖，没有在真实注册表上伪造停用。未实际模拟 Explorer 崩溃重启与 `NIM_ADD` 失败；对应 `TaskbarCreated` 重登记和安装失败回退分支由实现审阅/纯函数覆盖，真实右键菜单选择、前台激活、关闭隐藏、第二实例恢复和退出已由上面最终进程验证。探针脚本、日志、沙箱与 PNG 全部位于被忽略的 `tmp/`，收尾已删除；本机最终没有运行中的 ClaudeSwitch 进程。
- 交付：最终 `cargo build --release --locked` 退出码 **0**（2026-12-21 12:17 完成）。`target/release/ClaudeSwitch.exe` **2,361,856** 字节，最后写入 2026-12-21 12:17:01，SHA-256 `06DFD31D6E6A69A2863BA2452494B46B391DD89FFD8D885522EB1291A6056ED6`；`target/release/ClaudeSwitchCli.exe` **1,972,224** 字节，最后写入 2026-12-21 12:16:56，SHA-256 `57BF2A2B33EFE1601E3683693AAD60CA345378D2FBBC9DA8011E614F2FDAF5E1`。`Cargo.toml`/`Cargo.lock` 未改版本（1.1.1），`Cargo.lock` 未变；`README.md`、`README.zh-CN.md` 与本附录已同步登录标记、日常托盘、关闭/退出、prefs、注册表值与限制。未执行 `git add`/`commit`/`push`，未生成新 zip（本次未发版或提交，`dist/` 保持原样）；所有改动留在工作区。
## 附录 L：工具按钮与 Claude Code 工具面板（2026-12-21 增量，优先于前文）

### L.1 入口与面板

- 主界面工作台标题行按 `[标题] [设置] [工具] … [新增供应商]` 排列。`工具`（英文 `Tools`）是紧贴「设置」右侧的 Soft 胶囊，与设置共用 18px 图标、14px/18px 间距、16px 圆角、相同高度和禁用/悬停/按下/焦点态；新增 `Icon::Tools` 工具箱矢量字形。几何由 `MainGeometry::new` 统一计算并写入 `tools_btn`，最小宽度仍按 1000×720 验证；主界面 Tab 顺序在 Settings 后增加 Tools，Enter/Space 打开，Esc 不参与。
- 工具面板是加宽的居中 Surface 圆角弹窗（半径 24 与设置一致，暖白卡片 + 连续曲率轮廓，不新增颜色/字体 token）。只注册一个工具时收起左列，工作区占满 800 逻辑像素宽；从第二个工具起面板宽 920，左列 240 + 间距 20，右侧工作区宽 612。外框高度固定 540（仅受更小视口约束），检测、安装、已安装、失败之间只重排内部内容，不让整窗上下跳。标题区为工具箱图标、标题、右侧幽灵关闭按钮；右侧工作区是一张暖白卡片：头部为 48px 工具图标块、17.5px 半粗工具名、说明、右侧语义状态胶囊；下方用细分隔线分隔内容，页脚在主按钮/次按钮区。所有尺寸在 `tools_layout` 以逻辑像素计算，绘制和命中共用。
- 工具身份是「Claude Code 安装器」（英文 `Claude Code Installer`），面板标题仍是容器「工具 / Tools」，副标题说明安装、检测并定位本机 Claude Code CLI。「工具」是容器，卡片才代表一个具体工具；不把整个面板改名为安装器。
- 左侧导航不是下拉菜单：`ToolsVm::catalog` 按展示顺序登记工具，每项渲染成独立圆角小卡片（240×68，间隔 8，顶部标题「本机工具 / Local tools」）：36px 图标块、工具名、带语义色小圆点的一行状态摘要（已安装时带版本，例如「已安装 · 2.1.353」；其余复用状态短标签）。选中卡片用暖米底 + 强调色描边和强调色图标块（白色工具箱字形）；未选中为浅暖底，悬停/按下只加深底色。焦点环采用输入模态感知（`UiState.tools_focus_visible`）：键盘打开工具、Tab/方向键或 Enter/Space 操作时显示强调色焦点环；指针按下即退出该模态，未选中的工具卡不再残留旧焦点外框。点击工具时逻辑焦点同步到该工具，后续 Tab 从当前选中卡进入其工作区，而不是跳回上方未选中的安装器。固定高度内从上往下最多完整显示 5 张卡片；当前只登记 Claude Code 一项，因此真实界面只显示收起左列的单工具形态。未来新增工具只需在目录里追加一项并提供其详情状态，左列自动出现；第六项起需要为左列补滚动，当前规格不伪造占位工具。
- 图标块在扫描/安装中显示与全局时钟同步的旋转环；刚安装完为成功色浅底 + 勾选；日常已安装与其余状态为暖米底 + 强调色工具箱（已安装由绿色状态胶囊和更新结论表达，不再叠加第三处绿色）。状态胶囊随阶段变化：正在检测/正在安装（信息色）、未安装/不支持（中性）、已安装/安装完成（绿色）、未完成/不可用（警告色）。`src/ui/view_tools.rs` 只读取 VM/几何并绘制，不管理状态、不 present。

### L.2 状态、交互与文案

- **正在检测**：简短查找说明与旋转环；不发更新请求。检测完成前无按钮；Esc 可放弃等待，迟到的扫描结果被忽略。
- **未安装**：说明官方原生版、仅当前用户、无需 Node.js 或管理员权限；浅底信息盒两行分别写明来源（Anthropic 官方安装程序 · `latest`）与位置/用户 PATH；页脚 Soft「关闭」+ Accent「安装 Claude Code」。
- **正在安装**：标题显示正在运行官方安装器，正文提示可能数分钟无输出、保持窗口打开、开始后不能取消；图标与状态胶囊同时旋转。没有取消或关闭目标，WM_CLOSE/Esc 在官方安装线程运行期间不关闭窗口；安装线程结束后以新扫描结果的绿色已安装态收尾，不能把旧状态当作完成。
- **已安装**：工作区首个信息行把「当前版本」标签、本地 `claude.exe --version` 返回的版本值（19px 等宽半粗，仍是这行主角）与右对齐的来源说明（官方原生/npm/其他，12px 弱文字，不做胶囊）放在同一基线上：`当前版本 2.1.353 … 来源：npm 安装`。标签与版本间留 12px，版本列与来源至少留 16px 并按可用宽度省略，二者不重叠。下方是二进制路径标签和等宽浅底盒：最多三行；换行优先落在 `\`、`/`（或空格）之后，不把 `claude-code` 这类目录/包名从中间劈开，只有单个片段本身宽过整列时才按字符硬折；完整路径始终保留，布局与绘制共用 `tools_path_wrap`。盒右侧为带图标的「复制路径」Outline 按钮；点击写系统剪贴板的是完整真实二进制路径，不是 npm 启动器外壳，也不受打码偏好影响。按钮 1.5 秒内原地显示对勾「已复制」，宽度不随文案变化，路径不回流；失败不显示成功。
- **版本更新区**：作为工作区下部的状态带贴近卡片底部（与底边保留 22px 呼吸空间），与上方路径/提示之间以细分隔线区隔；上方是图标+结论与右侧「重新检查」Outline 按钮，下方是较弱的说明。检查中为旋转环 +「正在检查更新…」，按钮禁用且不进入焦点；已是最新用成功色勾；发现新版本用 Accent 上箭头 +「发现新版本 vX」并注明「仅提示，不会执行更新」；失败/离线/非法响应用警告色 +「无法确认是否有更新」和本地化原因（超时/网络/HTTP 状态码/无效响应）。检查线程只在有健康版本时由打开面板或点击重新检查触发，关闭面板取消并等待；不会下载、安装或调用 `claude update`。
- **已安装但原生不在用户 PATH**：路径下方增加警告色图标 + 提示，新终端的 `claude` 可能找不到；页脚变为 Soft「关闭」+ Accent「添加到 PATH」，点击调用同一后端幂等补登记当前用户 PATH，不重跑安装器。成功后绿色提示打开新终端使用。
- **刚完成安装**：绿色状态「安装完成」、图标勾选、成功提示；若本次确实追加了 PATH，提示打开新终端。更新结果仍须等新版本的实际复查，不能用旧安装的元数据冒充。
- **安装失败**：正常字号错误说明不显示安装器原始输出，状态「未完成」；可重试错误（启动失败、安装器非零退出、PATH 登记失败、复核失败）为 Soft「关闭」+ Accent「重新安装/重试安装」。PATH 登记失败后重试若已复核到健康原生二进制，只补 PATH。扫描线程失败为不可重试的「完成」。不支持的平台只显示说明与「完成」。
- **不可用安装**：显示原因与已发现的实际二进制路径（等宽浅盒），同样不展示原始探测输出。官方原生残留可显式点「修复安装」重跑官方安装器；npm/其他来源只报告，绝不并排安装或覆盖，只提供「完成」。
- 未安装、检测、安装中、失败、不可用等非已安装状态的内容块在分隔线以下的可用区域内垂直居中，已安装则按「元数据 → 路径 → 可选提示 → 底部更新状态带」组织。焦点顺序仅包含当前可用目标：左列可见工具卡（仅多工具时）→ 已安装的复制路径 → 重新检查（非检查中）→ 页脚主操作；有主/次按钮时先主操作后关闭；仅完成时只有完成。Tab/Right/Down 与 Shift+Tab/Left/Up 循环，Enter/Space 激活当前焦点；鼠标点击/悬停/按下使用相同几何。`tools_focus` 随状态转换复位并经 `clamp_tools_focus` 防止越过隐藏目标。焦点环与悬停只画目标本身；已安装中的原生 EDIT 等背景控件仍不可达。
- 工具目录切换由 `Hit::ToolsItem(index)` 表示，卡片整块可点；`UiState::tools_selected` 记住选中索引（当前只有一项，打开时归零），安装线程提交后不可切换离开其工作区。悬停/按下工具卡也只重绘旧、新卡片的局部矩形。
- 新增文案全部同时加入 `i18n.rs` 的英文与简体中文表，其余语言按现有规则回退；版本号、路径、来源名不进入翻译硬编码。没有登录按钮或自动登录行为。

### L.3 合成与资源

- `render_frame` 仍为唯一完整画面来源；工具面板打开时互斥设置、右键菜单、原生编辑层与测试结果；工具打开期间主界面编辑/删除/新增等键鼠快捷入口仍按原 enabled 规则禁用。模态期间滚轮、右键不会落到背后的工作台。
- 工具面板复用设置弹窗确立的保留式合成：`tools_backdrop` 仅存压暗的主页面（开关悬停/按下已中和），`tools_baseline` 存无悬停/按下的中性弹窗合成，`frame_surface` 仍为可复用的呈现帧。指针移动从 baseline 恢复旧/新高亮矩形再只裁剪重绘工具 overlay；不调用另一套控件绘制。关闭面板立即释放前两份额外整帧缓存；不引入位图资源或常驻服务。
- 轮询用独立 80ms `TIMER_TOOLS_ID` 回收后台结果，动画沿用共享 `TIMER_ANIM_ID`；只有真实安装/扫描/查询线程或指针局部动效存在时才运行。忙碌旋转时若仅工具 overlay 需要更新，走 `invalidate_overlay_only` 复用 `tools_backdrop`，只重建上层，不整页重画。状态真正变化才重建缓存。后台线程使用 catch_unwind 防止 panic 留下永久安装态；Drop 取消并回收版本查询，等待已提交安装线程，不 detached 泄漏句柄。
- 验证：`ui::view::tests::tools_*` 覆盖两种语言、1000×720/1252×920/1920×1040 的单/双列面板尺寸、固定高度、版本与来源同排不碰撞、各阶段内容矩形都在工作区内、长路径按目录边界折行、目录卡片向下堆叠与整卡命中/焦点顺序；`ui::view_tools::tests::paints_every_tools_state_in_both_languages` 与 `paints_catalog_rail_cards_and_interaction_states_in_both_languages` 用真实 GDI 绘制所有阶段、选中/悬停/按下/焦点与五张合成目录卡（仅测试夹具，不进入产品界面）；`ui::tests::tools_vm_distinguishes_*` 覆盖目录卡片名称/状态摘要/语义色、状态/更新真相/PATH 修复/损坏分类/不可关闭安装中；`ui::tests::retained_tools_compositing_*` 逐像素对照全量重绘并证明局部悬停/按下不重建压暗页缓存；`ui::icons::tests::*` 覆盖新图标。真实 Windows 11 干净 VM 的控制台验收（非自动化测试）验证了未安装→官方安装→复核→已安装、复制路径剪贴板与重新检查旋转状态，并独立核对注册表原值保留 `REG_EXPAND_SZ` 变量。

## 附录 M：Claude 配置注入器与只读 settings.json 查看窗（2026-12-21 增量，优先于前文与附录 L）

### M.1 工具目录与共享外壳

- `ToolsVm::catalog` 现在真实登记两项：索引 0「Claude Code 安装器 / Claude Code Installer」，索引 1「Claude 配置注入器 / Claude Config Injector」。`make_tools_vm` 始终生成两项；左栏因此真实显示，不再依赖测试占位卡。旧的 `ToolsVm { injector: None, .. }` 合成夹具仍走单工具 800 宽布局，便于继续回归安装器；真实双击程序永远看到双卡。
- 工具外框逻辑高度由 540 增至 **680**，多工具宽 920→**968**；1000×720 最小支持窗口下外框仍有 16px 水平边距、20px 上下边距。左栏 240、间距 20，右侧暖白工作区 660 宽（内容 `cw=612`）。固定高度让两个工具及安装器的安装中/已安装态共用稳定外壳；注入器的工作区卡片延伸至面板底部，拥有自己的卡片内操作栏，不使用安装器的外置页脚。最多完整显示五张 68px 工具卡的上限保持不变；当前两项均完整可见。
- 注入器卡选中时图标块为强调色底 + 白色 `Icon::Sliders`，未选中为暖底 + 强调色滑杆；状态摘要由加密库归属**与实时读盘结果**共同决定：读盘失败为「读取失败」警告色，有托管项为「已托管 · N 项 / Managed · N」（若某些托管项被外部修改则警告色），无托管项为「未注入 / Not injected」中性色。安装线程进行中仍禁止切换工具。

### M.2 封闭预设（`src/inject.rs` + `src/ui/view.rs`）

| 行 | 标题（中 / 英） | 精确位置 | 下拉可选项（友好名称旁始终显示实际写入串） |
|---|---|---|---|
| 0 | 自动压缩窗口 / Auto-compact window | `env.CLAUDE_CODE_AUTO_COMPACT_WINDOW` | 不注入；`200K · "200000"`、`400K · "400000"`、`600K · "600000"`、`800K · "800000"`、`1M · "1000000"` |
| 1 | Artifacts 发布 / Artifacts publishing | `env.CLAUDE_CODE_DISABLE_ARTIFACT` | 不注入；`禁用 Artifacts · "1"` / `Disable Artifacts · "1"` |
| 2 | 默认权限模式 / Default permission mode | `permissions.defaultMode` | 不注入（跟随 Claude）；`"default"`、`"acceptEdits"`、`"plan"`、`"auto"`、`"dontAsk"`；`"bypassPermissions"` 显示为 `"bypassPermissions" · 全部权限（高风险）` / `"bypassPermissions" · Full access (high risk)` |
| 3 | 非必要流量 / Nonessential traffic | `env.CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC` | 不注入；`禁用非必要流量 · "1"` / `Disable nonessential traffic · "1"` |

- 只有上表，没有其它预设、自动探测出的建议或自由输入框。`InjectorField::accepts` 是唯一白名单；GUI 只能从 `allowed()` 选值，服务与计划层再校验一遍，模型完整性校验拒绝被篡改的 `written`。自动压缩写纯数字字符串（不是 `400k` 后缀），只是压缩阈值；Artifacts 与非必要流量只提供写入 `"1"` 或完全不注入，没有 `false/true`/`"0"` 选项，因为这两个变量非空即生效，只有取消设置才恢复。
- **默认与未托管**：首次打开或字段无归属记录时一律显示「不注入」，不因为打开面板或切换工具而写入。默认模式的默认档是「不注入（跟随 Claude）」；若用户要显式选择安全预设，选 `"default"`（标准确认），不会自动选中 `"default"` 或 `"bypassPermissions"`。已有外部值（例如文件里本来就是 `"acceptEdits"`）不会自动认领；状态写「文件现值：… · 外部写入，未接管」。用户显式选择与现值相同的预设时不是无操作：该字段可单独接管，记录归属与 `original=Some(existing)`，不重写文件；若同值的是 `bypassPermissions`，接管仍需单独的高风险确认。只有选择不同值才需要接管替换确认。
- 行底状态与两列内容分离：状态点 + 文案独占控件下一行、接近整行可用宽度（`cw-24`），不再挤在右侧下拉控件下方。托管且磁盘值等于上次写入、原值不同 → 绿色 `已注入 · 注入前：…`；已托管且原值本就等于当前值（含显式接管已有同值）→ 绿色 `已托管 · 当前值与注入前相同：…`；托管但磁盘不同 → 警告 `已被外部修改 · 上次注入：…`；未托管缺失 → 各类中性「未设置 · …」；未托管非字符串 → 警告不可接管。可识别的预设值在状态里同样经过 `injector_value_label`，同时给出友好名称和准确的原始 JSON 串（如 `"bypassPermissions" · 全部权限（高风险）`）；任意外部字符串仍用准确转义引号。状态行仍以 `text_ellipsis` 防溢出，但悬停任意状态行会绘制自绘悬浮提示，完整显示该行解释；提示按真实 GDI 宽度折行，深色气泡 + 阴影位于卡片内最上层、不进入键盘焦点也不是点击动作，离开时从保留基线恢复。常规固定状态一至两行，极端超长外部值达到卡片可用行数上限时末行以省略号收尾，完整原文可在只读窗核对。

### M.3 交互、风险确认与消息

- 每行是 72px 高浅色圆角块：左侧 13.5px 半粗标题、下一行 10.5px 等宽精确 JSON 路径（最长 `env.CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC` 在 100%/125%/150%/175%/200% 缩放下均完整）；右侧 300×32 自绘下拉控件（当前选择 + 向下箭头图标，打开时强调色描边）。控件和左侧信息下方留给全宽状态行。英文/中文最长闭集标签 `"bypassPermissions" · Full access (high risk)` / `"bypassPermissions" · 全部权限（高风险）` 在控件和弹出列表里都完整；选中项用强调色、暖底与对勾，文字保持 Medium 而非更宽的 Semibold，避免最长标签被裁切。没有通用下拉框架复写：命中、焦点与绘制共用 `InjectorGeometry`。
- 下拉列表是浮层，选中当前值打勾。普通预设 25px 行高、上下 3px 内边距；权限菜单七项总高 181px，可在控件下方完整落在工作区卡片及卡片内操作栏之上，不覆盖头部或操作按钮；其它行同理，空间不足时才向上翻转，始终夹在卡片内。打开时仅该行选项进入焦点序列，Tab/Shift+Tab/方向键循环、Enter/Space 选择、Esc 只关列表；点击面板其它位置为 `ToolsInjectDismiss`，只关列表不改值。鼠标离开列表的局部重绘按选项矩形恢复基线。
- 任何暂存选择只改 `tools_inject_staged`，直到点 Accent「应用更改 / Apply changes」。只要暂存了可执行动作按钮就启用，支持只选一项：包括无归属字段选了与磁盘相同的值（显式接管）、已托管字段选不同预设，或已托管字段选了恢复。只有全是未托管的不注入、或所选值已与当前托管写入完全相同而无事可做时禁用。卡片内上下文文案优先级：后端错误（红）→ 外部修改冲突（警告）→ pending 阻塞（警告）→ 暂存 `bypassPermissions` 高风险（危险色）→ 暂存接管不同外部值（警告）→ 最近成功提示（绿）→ 常驻范围说明（弱）。后端仍以稳定中文诊断供 CLI/测试；GUI 在展示前用 `injector_error_text` 本地化常规的会话 guard 拦截：忙时把提取出的 PID 列表填入 `inject.error.session_busy`，无法确认空闲时用 `inject.error.session_unknown`，pending 阻塞复用 `inject.warn.pending`，中英各用对应文案；其他罕见 I/O/配置错误保留原文以便诊断。主界面 guard 状态同样不在英文界面混入中文诊断：英文/回退语言在 Unknown 时用本地化概述，中文保留详细原因。成功后按实际结果给出「已应用 N 项更改」「已恢复注入前的值」「已接管并记住当前值…无需改写」「已解除托管。文件本来就是注入前的值，settings.json 无需改写」或「已更新注入记录；settings.json 无需改写」；只有真正改过文件的恢复才提示新会话生效。只写四项、其它不动、新开 Claude 会话生效在常驻说明里直接写明。
- 点击应用且暂存包含需确认的 `bypassPermissions` 和/或替换外部不同值时，不立即写盘：弹出现有确认模态，标题「确认应用这些注入设置？ / Apply these injector settings?」，说明跳过权限确认的风险和/或接管会先记住原值；默认焦点 0 是取消，Esc/取消绝不写。确认按钮在含 bypass 时为 Danger 样式并传 `allow_bypass=true`；接管不同值传 `allow_takeover=true`。尚无归属的 `bypassPermissions` 即使已等于磁盘值也传 `allow_bypass=true`，不能借同值接管绕过高风险确认；安全值的同值接管不需要危险弹窗。两个标志由 UI 按实时观测与归属计算，后端还会再次拒绝未带标志的请求。
- 每项「恢复注入前的值」就是该行 `None` 选项：已托管时控件显示该文案，应用即只还原这一项。注入器操作栏在卡片内部底端、提示文案下方，由细分隔线隔开：左侧「查看 settings.json」为 Outline + 锁图标；右侧「全部恢复 / Restore all」与 Accent「应用更改 / Apply changes」。三者都只属于注入器卡片，`ToolsGeometry` 的安装器外部 `primary_btn/secondary_btn/done_btn` 在注入器态为空。全部恢复仅当至少一个托管项且无 pending 时可用，一键把全部暂存置 `None` 并执行同一事务；原值等于当前写入时（包括显式接管已有同值后恢复），只解除归属、更新加密元数据，不写 settings。查看按钮始终可打开只读窗（即使文件缺失也在窗内显示读取错误）。

### M.4 写入、归属与恢复（后端）

- `InjectorMeta`（`entries: Vec<InjectorOwnership>{field,written,original}`, `created_env`, `created_permissions`）以 `#[serde(default)]` 存在加密 `AppData.injector`，旧库无缝加载。`written` 仅允许白名单值；`original` 是本工具第一次接管/写入该字段之前，磁盘上的原字符串或 `None`（当时缺失），包括用户手动设置的外部值；它不是 Claude 出厂或内置默认。显式接管一个尚无归属、但已有同值的字段时记录 `written=target`、`original=Some(existing)`，两者相等且无需写文件；恢复该字段即删除这条归属记录，值原样留在磁盘。更新预设只改 `written`，保留最初的 `original`。非字符串外部值从不接管，也没有 original 非字符串的恢复路径。
- `settings::inspect_injector` 每次读盘解析，返回四个 `InjectorValue::{Absent,Text,Unsupported}`；`settings::plan_injector` 先验证选择、归属，再读盘逐项比对。任何托管项磁盘值不等于 `written` 即整体冲突错误，不产生任何编辑；尚无归属的外部不同值只有在 `allow_takeover` 才能替换并记录 `original=Some(existing)`；尚无归属但已等于目标值时可直接接管，只新增归属、不产生字节编辑；尚无归属的 `bypassPermissions` 无论同值或替换均须 `allow_bypass`（已是本工具写入的同值不重复要求）。计划返回完整替换字节、`InjectorChange{before,after}` 与新的 `next_meta`，最后重新解析、验证结构并逐项断言最终值。
- 字节编辑只针对四个字段：env 已有字符串只替换值 token，缺失则向现有 env 对象末尾插入 `"KEY":"value"`（无 env 对象则向根末尾插入新对象并记 `created_env`）；`permissions.defaultMode` 同理，缺失的权限对象才记 `created_permissions`。恢复为 `None` 时删对应成员；若容器仅剩这一项、由本工具创建且本工具不再拥有其中任何字段，则删除整个根成员，否则保留已有空容器/其它 allow、deny、hooks 等。原文件已有 env/permissions 且其它成员未动时，注入后全部恢复能回到原始字节。
- `AppService::update_injector`：先拒绝 provider/injector 任何 pending → 第一次真实会话 guard → `plan_injector` → `original == replacement`（显式接管同值、恢复从未改值的归属等）时在 idle 检查后只保存加密库的新元数据并返回空变更列表，不写 settings、不建 pending、不需要第二次 guard；否则把 `PendingOperation::InjectorApply{record,next_meta}`（全为 None 的恢复用 `InjectorRestore`，恢复语义相同）连同原元数据写入 DPAPI 库 → 第二次 guard → `apply_injector_plan`（重读校验原字节、拒绝符号链接/重解析点、临时文件写入同步、再次核对后原子重命名）→ 成功才把 `next_meta` 与清 pending 保存到库。实际写字节的事务仍需两次 guard、加密 pending 与原子替换；任一步失败按现有 `clear_pending_and_save`/`join_cleanup_error` 语义报告，不打印选择值或原文；成功日志只记字段 id。供应商历史与上次供应商撤销记录完全不动；provider 与 injector 互相被对方 pending 阻塞。
- 启动 `recover_pending` 对两个注入 pending 变体用 `settings::locate_injector` 逐项对照实际值：全为 After 才安装 `next_meta` 并清 pending；全为 Before 清 pending、保留旧元；Mixed/读失败保留 pending 阻止以后写入并在 notices 警告。绝不靠旧快照猜磁盘状态。后端注入器新路径只提供 GUI；CLI 既有命令契约不变，但会通过共享 vault/pending 安全地尊重注入待完成事务。

### M.5 独立只读 settings.json 窗口

- 点击「查看 settings.json」时调用 `settings::read_settings_text(path)`：最多 16 MiB，读取原始字节，仅剥离 UTF-8 BOM 以便显示，保留 CRLF、缩进、未知字段及所有秘密原文；不做 JSON 重排、不打码。缺失/非 UTF-8/过大作为事实错误显示在窗内，复制禁用。原文以 `Arc<String>` 存在 `UiState.tools_reader`；打开时缓存原始行数 `line_count`（复制反馈重绘不再逐次扫描整份文本），仅绘制期间短借克隆 `Arc`。不缓存到其它状态、不写日志/库；关闭即释放这份原文引用。
- 这是工具页上方第二层独立弹窗：先保留绘制工具页，再整窗压暗并绘制 840×640（受视口约束）的暖白圆角 Surface；头部 44px 图标块、20px 半粗 `settings.json`、其下等宽弱色完整文件路径；右上角幽灵 ×。警告条写明「只读全览，原始内容不打码 · 拖选文字后按 Ctrl+C 复制所选 · 可能含 API Key 等敏感信息；不能修改文件。」（英文表同步），中英在 100%–200% DPI 实测宽度均完整。左下角只显示缓存行数/字节数/原样显示的元信息。空文件或读取错误仍由 Canvas 绘制对应提示，复制按钮禁用且不进入焦点；成功复制只把完整原始文本写入剪贴板并原地显示对勾「已复制 / Copied」1.5 秒，由既有 `TIMER_COPY_ID` 复位；失败在警告条显示通用本地化错误。
- **正文是真正的原生只读多行 EDIT。** 程序启动时创建 `h_reader`（`ID_READER_EDIT`，初始隐藏），样式 `WS_CHILD | WS_VSCROLL | ES_LEFT | ES_MULTILINE | ES_READONLY | ES_AUTOVSCROLL | ES_NOHIDESEL | ES_WANTRETURN`，复用缩放后的 Consolas 13px 字体、12px 左右边距、`EM_SETLIMITTEXT(0)` 解除 32K 默认限制；`WM_CTLCOLOREDIT/STATIC` 对它与自绘视区使用同一暖底与前景色。成功读取且非空的 `SettingsReaderVm.native_text=true` 时，`sync_children` 按 `reader_child_device_rect`（`view` 内缩 8 逻辑 px，按当前 DPI floor/ceil）把控件放到圆角视区内部并显示；空/错误/关窗则隐藏。窗口尺寸和 `WM_DPICHANGED` 更新其位置和字体；`Drop` 释放专用画刷。
- 原生控件负责光标、鼠标拖选（系统蓝色真实选区高亮）、Ctrl+A、Ctrl+C 复制选区、方向键/Home/End/PgUp/PgDn、滚轮和右侧滚动条，滚动与选择不再经过 Canvas。`handle_pre_key` 仅在原生文本获得焦点时截获 Esc 关闭，其余按键（尤其 Ctrl+C）交回 EDIT；滚轮若落在文字外侧但仍在面板内，父层只转发 `EM_LINESCROLL`，不失效重绘父画布。`native_text=true` 时 `settings_reader_layout` 不再调用 `raw_visual_lines`，`paint_reader_surface` 不再调用会遍历全文的 `paragraph`；父层重绘只有外框/提示/按钮的轻量操作。旧的 Canvas 折行绘制仅在无原生窗口的纯单测或原生控件不可用的回退中运行，此时保持原自绘滚动/键盘语义。
- 显示缓冲单独构造并 `Zeroizing`：只为显示把孤立 CR/LF 规范成 Windows EDIT 所需 CRLF，把字面 NUL 显示为 `␀` 防止原生字符串提前截断；非 BMP 字符按 UTF-16 代理对写入。通过 `WM_SETTEXT` 交给控件后清空撤销缓冲并回到开头；关闭时先 `SetWindowTextW(h_reader, "")`、清撤销/选区、隐藏并恢复父窗口焦点，再丢弃 `Arc<String>`。**复制全部**始终复制未经规范化的完整原始字符串；鼠标选区的 Ctrl+C 得到屏幕上显示的所选文字（Windows 剪贴板文本用 CRLF）。
- 命中修复：父窗口 `on_mouse_move`、`on_lbutton_down` 与 `on_lbutton_up` 统一走 `hit_at`，只读窗存在时由 `settings_reader_layout` 最优先返回顶部 ×（`ReaderClose`）与页脚「复制全部 / Copy all」。旧实现移动/按下误用下层 `tools_layout`，导致 × 收不到悬停/按下/松开而无法关闭、按钮只能靠键盘；现由真实指针事件测试固定。原生正文区接收自己的鼠标事件，以 EDIT 选区响应；窗口绘制的按钮仍严格只有 × 与复制全部，不新增编辑/保存/外部打开入口，`ES_READONLY` 阻止一切修改。只读窗打开时下层工具页、安装器、侧栏和注入器按钮都不可达；关闭只回注入器，不关闭 Tools。

### M.6 验证覆盖

- 后端（库测试）：`inject::tests::*` 覆盖固定白名单/拒绝自由值/重复缺失/篡改元数据；`service::tests::injector_*` 用系统临时目录与注入 guard 验证精确原始字符串、更新保原值、全量恢复回原始字节、只裁剪自建且空的容器、接管需确认、bypass 需确认、外部冲突整笔拒绝、provider pending 阻塞，以及 InjectorApply 的 Before/After 恢复与 Mixed 保持阻塞。`injector_explicit_existing_values_are_adopted_without_rewriting_and_restore_relinquishes` 专门覆盖单项已有同值显式接管：只新增所选字段归属、原文件字节不变、无 pending、恢复仅解除归属；未确认的同值 bypass 拒绝、带 `allow_bypass` 才接管。
- 前端（GUI 单元测试）：`ui::view_tools::tests::injector_workspace_paints_rows_and_floating_closed_presets_in_both_languages` 对中英、所有打开行、最小窗口与 HiDPI 用真实 GDI 绘制并核对列表不越出卡片/页脚；`read_only_settings_reader_geometry_and_paint_expose_only_copy_and_close` 覆盖原文/空/读取失败/已复制与滚动几何；`ui::tests::injector_controller_stages_only_closed_presets_and_never_writes_without_confirmation` 验证真实双卡目录、默认不注入、选项暂存、取消确认不写、高风险/接管分流和 Esc 只关列表；`injector_controller_enables_apply_for_one_existing_value_and_keeps_bypass_guarded` 用「多个字段已存在外部值、只选一个已有同值」的真实形态验证启用 Apply、按钮位于卡片内、暂存不写盘、同值 bypass 仍弹高风险确认且取消不留归属；`injector_success_notices_distinguish_file_edits_from_ownership_only_changes` 区分真实写盘、同值接管与只解除托管的成功文案；`reader_controller_*` 验证精确原文、只读命中、滚动、关窗释放与缺文件错误态。`injector_labels_fit_and_status_hover_paints_a_full_tooltip_inside_the_card` 在 100%/125%/150%/175%/200% DPI 下用真实 GDI 宽度核对所有选项（Regular/Medium）、原始路径与按钮含图标的内容，并逐像素验证状态悬停绘出完整气泡；`retained_injector_tooltip_matches_full_repaint_and_vanishes_on_leave` 验证保留式合成：悬停只在安全内部区域局部重绘、按下状态文字无动作、离开逐像素恢复中性基线且不产生幽灵提示。`tools_pointer_click_clears_keyboard_ring_from_unselected_tool_and_keyboard_restores_it` 以真实鼠标移动/按下/松开切到下方注入器，核对未选中安装器不再有焦点外框、逻辑焦点随选中卡更新，空格/Tab 等键盘操作再恢复焦点环且不会跳回旧卡；`injector_session_guard_errors_follow_the_active_language` 核对中英文忙/未知/PID 列表/ pending 及未知错误透传，`guard_status_line_distinguishes_empty_idle_busy_and_unknown` 核对主界面英文 Unknown 不含中文诊断而中文保留细节。真实 GDI 离屏快照（临时文件已清理，不入库）按 125% 缩放人工检查了中英空闲、单项暂存接管、已托管冲突（含恢复按钮）与浮动权限菜单；据此修复了中文查看按钮、125% 下最长原始路径及选中项字重导致的裁切，并确认操作栏位于注入器卡片内、状态悬浮提示完整。
- 只读预览的回归：`reader_controller_opens_exact_raw_text_read_only_and_releases_it_on_close` 现在通过真实 `on_mouse_move`/`on_lbutton_down`/`on_lbutton_up` 指针事件验证复制全部可悬停/按下、拖出取消不会复制，× 可按下并在松开时关闭回到注入器；`native_reader_encoding_geometry_and_native_fast_path_are_bounded` 覆盖 CRLF/NUL/代理对的显示编码、原生布局对 5MB 单行文本不做折行测量且 `content_h=max_scroll=0`、原生子矩形在各 DPI 下位于圆角视区内、回退路径仍可滚动。`reader_warning_hint_and_copy_all_label_fit_real_gdi_widths` 在 100%/125%/150%/175%/200% DPI、中英两语言量真实 GDI 宽度确保拖选/Ctrl+C 提示和按钮不截断。真实 Windows GUI 隔离沙箱（debug 构建，假配置全在 `tmp/gui-sandbox`，已删除，不读真实用户配置）实测：打开 23,831 字节/251 行预览可显示原生正文与滚动条，连续投递 40 个 WM_MOUSEWHEEL 后 `EM_GETFIRSTVISIBLELINE` 到 160 且画面滚到 LINE_152 附近；鼠标拖选出现蓝色真实选区，对控件执行复制得到所选片段（非全文），随后按哈希校验已还原原系统剪贴板；点击右上 × 回到注入器，子控件文本长度归零且隐藏；重新打开后 Esc 也能关闭。

## 附录 N：模型配置导出（2026-12-21 增量，优先于前文与附录 M）

### N.1 工具目录、几何与界面

- 工具目录真实登记三项：0 安装器、1 配置注入器、2「模型配置导出 / Model Config Export」，使用新矢量 `Icon::Export`（托盘 + 向上箭头，`icons::ALL_ICONS` 共 25 个）。`ToolsVm.export: Option<ExportVm>` 只含纯数据（供应商数、是否已填密码、busy/覆盖确认/可导出、摘要与上下文的语气和文案），不含路径或密码；`ExportGeometry` 只含矩形、按钮与行数。没有新增大弹窗或设置项：第三张轨道卡选中后，沿用注入器的整高工作区卡片、头部 48px 图标块、标题/副标题、右上状态胶囊、分隔线和卡片内底部操作栏。
- 保持附录 M 的工具外框尺寸（最小 1000×720 下 968×680）。内容从上到下是「导出路径」标签 + 单行原生路径 EDIT + 右侧 Outline「浏览… / Browse…」按钮、「ZIP 密码」标签 + 右对齐可选提示「留空则不加密」+ 单行原生密码 EDIT（`ES_PASSWORD`，只画遮蔽圆点）、结果消息行、细分隔线、右下主按钮「导出 / Overwrite and export / Exporting…」。表单节奏收紧为分隔线→路径标签 16px、输入框上间距 28px（标签与框净隙 8px）、路径底→密码标签 18px、密码底→结果 14px、结果区→分隔线至少留 8px。其余空间全部交给结果区。路径与密码使用 `INPUT_BG` 底盘、10px 圆角、聚焦 accent 描边与外扩焦点环，沿用既有输入框语言。
- 焦点顺序为轨道卡 → 路径 → 浏览 → 密码 → 导出，Tab/Shift+Tab 循环，Enter/Space 激活，Esc 关闭；直接点原生字段会把焦点映射到对应的自绘聚焦态。正在导出时路径、浏览、密码、导出（显示「正在导出…」并保持全色）及关闭/切换全部锁定，键盘焦点序列为空，后台线程结束后恢复。离开导出卡或关闭工具即清空草稿、确认态、提示与密码；密码编辑时旧的 `String` 先清零再替换。

### N.2 导出路径：文本 + 原生保存对话框

- 进入导出卡默认填入 `%USERPROFILE%\Documents\ClaudeSwitch-export.zip`。用户可直接编辑该路径，或点 **浏览…**：`ui.rs::on_tools_export_browse_clicked` 调用 `comdlg32!GetSaveFileNameW`（`windows-sys` feature `Win32_UI_Controls_Dialogs`），主窗口作为 owner，`OFN_EXPLORER | OFN_PATHMUSTEXIST | OFN_NOCHANGEDIR | OFN_HIDEREADONLY | OFN_DONTADDTORECENT`，不改变进程当前目录，不加 `OFN_OVERWRITEPROMPT`（覆盖由卡片自己的两步确认负责）。过滤器为中英本地化的「ZIP 压缩包 (*.zip) / ZIP archive (*.zip)」，默认扩展名 `zip`，标题本地化为「选择导出位置 / Choose export location」。
- 对话框预填当前文件名，并优先从草稿当前所在的既有目录打开；草稿父目录不存在或为空时退回用户的 Documents，再退回用户目录。缓冲区是 32,768 个 UTF-16 单元；取消返回 0，不改状态、不清已确认或结果；接受则把对话框写回的完整路径（UTF-16 转回 Rust `String`）写进草稿，并 `SetWindowTextW` 同步到原生路径框，随后清除过期的覆盖确认/提示。选择只填字段，不触发导出或任何文件写入。
- 路径规范化由共享 `export::resolve_target_path` 完成：去掉首尾空白与一对外层引号；空或内嵌 NUL 报错；已存在目录或以分隔符结尾则追加 `ClaudeSwitch-export.zip`；末段扩展名不是 `.zip`（忽略大小写）则追加 `.zip`。导出时目标若为目录拒绝替换。有效范围覆盖 Windows Unicode：中文及任意非 ASCII 目录、文件名、带空格名称与中文密码全程保持 UTF-16/UTF-8 原样，不经过 ANSI 代码页，不转码、不降级成占位符；GUI 同时显示成功/错误本地化文案，不回显密钥。

### N.3 ZIP 后端与写盘（`src/export.rs` + `src/ui.rs`）

- 核查发现 CLI 只有 `ClaudeSwitchCli export --out <FILE> [--force]` 的明文 `providers.json`，并没有任何 ZIP 或密码功能；因此本次除 UI 外新增共享库 `src/export.rs`（CLI 命令与契约本次不改）。`encode_visible` 生成的 JSON 字段与可见性规则和 CLI 一致：schema 1、全部已保存供应商、`providers.json` 美化 JSON + 换行；只含导出用途字段（名称、Base URL、认证方式、API Key、模型、默认模型、可选 models URL），不含内部 id、历史、pending、Claude 设置或代理偏好。
- 依赖只增两个用途明确的归档/压缩库，不引入 GUI 框架或异步运行时：`zip 2.6.1`（`default-features=false`，仅 `aes-crypto`、`deflate-flate2`、`flate2`）与 `flate2 1.1`（`rust_backend`）。归档唯一入口 `providers.json`，DEFLATE 压缩，Unix 权限位 0600；密码为 `None`/空串时不加密，写普通可读 ZIP；非空密码使用 `with_aes_encryption(AesMode::Aes256, secret)`，得到 WinZip AES-256。错误密码、不带密码读取加密条目都会失败。
- 导出只由显式点击（或焦点在导出按钮上的 Enter/Space）触发；无供应商时按钮禁用且不产生文件；路径无效、是目录或权限不足映射为本地化错误，不启动线程。后台线程 `claude-tools-export` 负责编码、压缩、加密与原子写；密码、明文 JSON 与归档字节使用 `Zeroizing` 缓冲，工作线程结束即回收，不写日志/库/CLI 输出。目录不存在时递归创建；先写同目录独占临时文件、写入并 `sync_all`，再次核对目标存在性后原子改名，失败则清理临时文件，目录绝不会被文件替换。
- 覆盖确认是可失效的两步动作：目标已存在时第一次点击不写文件，仅记 `tools_export_armed = Some(target)`，摘要胶囊与消息变为琥珀「确认覆盖？」/「… 已存在，再次点击将覆盖原文件」，主按钮变 Danger 红底「覆盖并导出」；再次点击且目标仍匹配才传 `overwrite=true`，后台在改名前的检查仍会拒绝竞态出现的目标。编辑路径或密码、切换离开、成功后都清除确认；取消或关闭不写盘。正在导出时 `tools_jobs_pending`/`WM_CLOSE`/切换守卫阻止关闭或切换，完成后只回收自己的后台线程。

### N.4 结果消息、颜色语义与不截断

- `make_export_vm` 实时计算：空库摘要「暂无可导出配置」中性 + 琥珀说明先添加供应商；有配置且空闲摘要「供应商 · N」中性，未加密提示为琥珀警示「压缩包内的 API Key 为明文，设置密码后才会加密」，检测到非空密码变为绿色「将使用 AES-256 加密压缩包；密码不会被保存」；导出中蓝色「导出中… / 正在生成压缩包…」；覆盖确认琥珀；失败红色；成功摘要「已导出」。未加密成功仍是成功（摘要绿、轨道点绿），但结果行明确用琥珀警示图标与文字重申归档未加密；加密成功为绿色对勾。轨道第三张卡的摘要/色调始终与卡片右上胶囊同步。
- **截断修复：** 早期结果文案包含完整保存路径，且 `ExportVm.message` 只按 `est_lines(...)+1` 预留固定 19px 行高。真实 GDI 对中英混排/相同大写字母的字宽、以及 `wrap_lines` 在空格处优先断行，都可能比估算多出行，`paragraph` 于是把末尾显示成省略号。现在成功结果只报归档文件名（`已导出 N 个供应商配置到 <name>，压缩包已使用 AES-256 加密 / 压缩包未加密。`，英文同表），完整路径仍在路径输入框和实际归档位置可核对；覆盖确认与错误也只带文件名或本地化原因。几何上结果区改为弹性整条可用车道：`message_lines = floor((sep_y - 8 - message_top) / 19)`（收紧后最小窗口可用 10 行），`ExportVm.message` 的所有行都交给该区域，不再按估算裁剪；普通提示只画实际行数，不显示空框。真实 GDI 断言覆盖英文/简体中文、100%–200% DPI、1000×720 与 1252×920@150%，并加入 255 字符上限的最宽大写拉丁文件名与 251 个中文字符 + `.zip` 的极端结果，均完整容纳并清空底部操作栏。

### N.5 验证记录

- 后端（库）：`cargo test --locked --lib export::tests` → **6 passed**：JSON schema/不泄内部字段；AES-256 往返、错误/缺失密码拒绝；空密码生成未加密 ZIP；路径 trim/目录/非 zip 扩展名规范化；原子覆盖、拒绝未确认覆盖、失败无临时残留；目录不被文件替换。
- 前端单测：`cargo test --locked --bin ClaudeSwitch export_` → **6 passed**：`export_workspace_paints_all_states_and_exposes_only_live_controls` 用真实 GDI 离屏绘制中英所有状态/两种窗口与缩放，检查 Browse 与路径框同高、留净隙不重叠、卡片内边界、可点命中、busy 全不可用；`export_labels_buttons_and_messages_fit_real_gdi_widths` 用真实字宽核查标签、提示、Browse、提交按钮和最坏文件名折行；`export_controller_is_empty_inert_without_providers_and_reports_invalid_drafts` 验证空库禁用、空路径报错、无文件、输入变化撤回过期提示与离开清空；`export_controller_keyboard_walks_rail_fields_and_submit_and_blocks_closing_while_busy` 验证含 Browse 的 Tab/Shift+Tab、Enter 真导出、进行中拒绝关闭/切换/Esc；`export_controller_confirms_overwrite_and_writes_plain_and_aes_archives_end_to_end` 用假 Key 验证明文 ZIP、两步覆盖、编辑撤回确认、AES-256 错误密码拒绝/正确密码读回、0600 单条目、无临时残留与关闭清零；`export_controller_handles_chinese_folders_names_and_passwords` 使用 `导出备份\季度配置\供应商配置 导出` 并以中文密码「假密码-咖啡工坊-AES256-勿用」真实加解密 `中文供应商` 的假 Key，验证无扩展名自动补 `.zip`、中文加密成功消息、错误密码/无密码拒绝且无临时残留。
- 全量：`cargo test --locked --no-fail-fast -- --test-threads=1` → 库单测 **244 passed, 1 failed**（仅已知中文 Windows 基线 `i18n::tests::prefs_round_trip_invalid_and_missing`，`left: ZhCn, right: En`）；GUI **190 passed, 1 failed, 1 ignored**（仅已知基线 `ui::paint::tests::translucent_text_and_tracked_text_handle_negative_and_offscreen_coordinates`，`got 89`）；`proxy_transport` **8 passed**、`lead_acceptance` **3 passed**；`cli_acceptance` **0 passed, 4 failed**，四条均为真实 CLI 子进程收到 `APP_BUSY`（退出码 3），原因是用户正在运行的 `target/release/ClaudeSwitch.exe`（PID 11100）持有单写者互斥体；未终止该进程。经用户从托盘退出旧实例后，单独复跑 `cargo test --locked --test cli_acceptance -- --test-threads=1` → **4 passed, 0 failed**。doc-tests 0。新增/改动的导出用例全部通过；两处失败均为 `AGENTS.md` 已记录的既有环境/绘制基线。
- 真实桌面 GUI 探针（仅本地 debug 副本，单独互斥体名与隔离 `profile`/`LOCALAPPDATA`，假供应商与假密码，绝不读真实配置；探针、沙箱与输出已清理）：中文界面工具页出现第三张「模型配置导出 · 供应商 · 2」卡，选中后原生路径 EDIT 预填默认路径，Browse 按钮与路径框同行且不重叠。点 **浏览…** 实开 Windows 原生「选择导出位置」对话框：标题、`ZIP 压缩包 (*.zip)` 过滤器、预填 `ClaudeSwitch-export.zip`、位于隔离 profile 的 Documents 均正确；在原生文件名框填入 `…\cs-gui-probe\中文导出目录\模型配置-导出-测试.zip` 并点「保存」，主界面原生路径框回填同一完整中文路径。原生密码框输入中文假密码显示圆点，提示变绿为 AES-256；点导出后轨道摘要与胶囊为绿色「已导出」，结果行完整显示「已导出 2 个供应商配置到 模型配置-导出-测试.zip，压缩包已使用 AES-256 加密。」。对真实输出文件用 `zip 2.6.1` 校验：1 个条目 `providers.json`、`encrypted=true`、Unix 模式 `100600`、错误密码被拒绝、中文密码成功解出 schema 1 的两个供应商（含 `中文供应商` 的中文名称）且无内部 id。随后在最终间距版本上用真实 GUI 导出长中文文件名 `ClaudeSwitch-季度配置备份-示例组织-供应商全量导出-20261221.zip`（未加密），截图确认结果自动折为两行并完整结束于「压缩包未加密。」，无省略号、不压底部按钮，琥珀提醒与绿色「已导出」摘要同时可见。
- 沙箱首次打开对话框时，精简 profile 缺少 `Desktop` 触发系统的「位置不可用」提示；确认后对话框正常落在 Documents，真实用户 profile 不会缺此目录，这不是产品提示。系统级 release：首次构建因用户运行中的旧 GUI 锁定 `target/release/ClaudeSwitch.exe` 而失败（退出码 101，`拒绝访问 (os error 5)`）；用户退出旧实例后执行 `cargo build --release --locked` 成功（退出码 0），生成最终 `ClaudeSwitch.exe`（2,817,024 字节，2026-12-21 23:45:29）与 `ClaudeSwitchCli.exe`（2,162,688 字节，2026-12-21 23:40:40）。实机交互验证使用的是最终 UI 源码的隔离 debug 副本；未对真实用户配置、真实供应商库或真实启动项执行导出/写入。

## 附录 O：同一工具内的模型配置导入（2026-12-22 增量，优先于附录 N 的标题与导出专属布局）

### O.1 入口、模式切换与视觉

- 需求是「同一个 tool 中里面新增导入功能」：不新增第四张卡、弹窗或设置项。第三张轨道卡升级为 **模型配置导入导出 / Config Import & Export**，副标题说明可从 ZIP 导入或导出已保存配置；工具目录仍为三项。`ExportVm` 增加 `mode: TransferMode::{Export,Import}`（默认 `Export`），继续承载两个方向共用的 `busy/can_export/password_set/summary/message` 及语调；`make_export_vm` 在 Import 时转给 `make_import_vm`。没有路径、密码或真实密钥进入视图模型。
- 头部仍是注入器沿用的整高卡片与 48px 图标块。图标随方向镜像：`Icon::Export` 是箭头向上出托盘，新 `Icon::Import` 是向下入托盘（`icons::ALL_ICONS` 共 26 个，几何缓存长度直接取 `ALL_ICONS.len()`；实机探针曾发现缓存仍写死 25 导致 Import 图标为空白，已修复并以图标单测和实机复核）。图标块右侧的标题/副标题仍自有宽度；卡片右上改为纵向右对齐的一组：上方两段式 **导出 | 导入**，下方状态胶囊。分段控件沿用设置代理方案选择器的语言：暖色凹底、选中段为带 accent 描边的 Surface 小块 + Semibold，未选中段 Medium，各自支持悬停、按下、键盘焦点环；忙碌时整体降淡且不可点。标题/副标题的可用宽度由 `min(mode_track.x, status_pill.x)` 界定，两段等宽，100%–200% DPI 中英文字真实 GDI 宽度均有断言。
- 两个方向共用同一套表单几何（附录 N.1 的间距继续保持）：标签 + 单行路径原生 EDIT + 同行 Outline「浏览…」、密码标签 + 右侧提示、遮蔽圆点密码 EDIT、结果消息、细线、右下唯一主按钮。导出文案保持原样；导入标签为「导入文件」「ZIP 密码」，提示「加密 ZIP 必填 · 明文文件留空」，主按钮「导入 / 正在导入… / Import / Importing…」，不再出现「覆盖并导出」。第三张轨道卡的图标与摘要/圆点跟随当前方向，并与右上胶囊同步。

### O.2 导入状态与结果颜色

- `make_import_vm` 不要求库已有供应商：空闲中性「等待导入 / Ready to import」，无路径时中性说明可选本工具的 ZIP 或 CLI 的 `providers.json`；路径有效时仍保持中性摘要，但说明变为 Info「新供应商会加入…相同跳过…同名不同钥改名保留」。后台运行中摘要蓝色「导入中…」、说明蓝色读取校验提示；失败摘要红「导入失败」+ 对应本地化原因红。成功摘要绿「已导入」；真正解密的加密 ZIP 成功说明用绿色对勾；ZIP 未加密或来源是 CLI 明文 JSON 时，成功摘要仍为绿，但结果说明保持琥珀警示「来源 ZIP 未加密 / 来源为明文 JSON」。这是为了在导入完成后仍明确提示凭据是明文传来的，不把「成功」误读成「来源已加密」。消息沿用附录 N.4 的弹性整条车道完整折行，不省略；视/绘测试覆盖两方向多状态、中英两语言、100%–200% DPI。
- 失败原因由 `ui::import_error_text` 把 `ImportError` 一一映射到中英表：空/非法路径、找不到、不是文件、权限、过大、读取失败、无效 JSON/schema 版本、第 N 项配置无效/默认模型无效或不在模型列表、合并失败、ZIP 解密失败、密码缺失、密码错误或归档损坏、不支持的压缩/加密方式、无效 ZIP 结构、本地库保存失败。只显示粗分类或从 1 开始的位置，不回显密钥、路径内容、密码、底层错误串。

### O.3 控制器、原生子窗口、焦点与打开对话框

- 四个原生 EDIT：导出 path/pass 仍为 144/145，导入为新 146/147。可见、矩形、启用缓存扩为四项；`sync_export_children` 只显示当前方向的 path/password 两个，禁用非当前对。`active_transfer_edits`、`tools_export_native_focus`、`on_tools_export_field_clicked`、EN_SETFOCUS/KILLFOCUS/CHANGE、Enter 提交都按当前方向分派；导入与导出各有 `tools_import_path/password/notice` 和后台任务。真实探针的 UIA 树只出现当前方向的两个 EDIT，不出现隐藏的旧对。
- 焦点顺序为轨卡 0/1/2 → **导出段 → 导入段** → 路径 → 浏览 → 密码 → 可提交时的主按钮。Enter/Space 在模式段上切方向；原生字段聚焦时 Enter 按方向启动导入或导出，Tab 仍交给对话框循环。`transfer_busy()` 包含任一后台传输；忙碌时字段禁用、分段/浏览/主按钮/轨卡切换/关闭/Esc 全拒绝，键盘目标为空，完成后恢复。两方向各有草稿与结果：在工具内对照切换不会串用密码或覆盖确认；离开第三卡、关闭工具或重新进入时 `reset_export_draft` 把方向还原为导出、清空两边路径/结果/确认并对两边密码 `zeroize`，四个原生控件同步清空。编辑只清当前方向过期结果，不撤另一方向的覆盖确认。
- 导入的「浏览…」走 `ui.rs::on_tools_import_browse_clicked` → `comdlg32!GetOpenFileNameW`，owner 为主窗口，flag 为 `OFN_EXPLORER | OFN_FILEMUSTEXIST | OFN_PATHMUSTEXIST | OFN_NOCHANGEDIR | OFN_HIDEREADONLY | OFN_DONTADDTORECENT`。标题本地化「选择要导入的文件 / Choose a file to import」，过滤器「配置归档 (*.zip; *.json)」，不设默认扩展名。起始目录优先草稿父目录（存在时），否则 Documents→用户目录；只有草稿指向已存在文件才预填文件名。取消不清草稿；选中只把 UTF-16 对话框缓冲的完整路径写进导入路径框并清旧提示，不开始导入，不改变当前目录。原生保存对话框与导出逻辑未改。

### O.4 后台读取、格式边界与服务层合并

- 点击导入后先同步原生文本、`resolve_import_path`（去空白与一对外层引号，拒绝空/NUL）；立即参数错误不启线程。密码用 `Zeroizing<String>` 克隆进 `claude-tools-import` 工作线程，`catch_unwind(load_import_document)` 把密文读入有界缓冲、解密、解压、严格解析为 `ImportDocument { entries, format, encrypted }`，panic 归为无效归档。回 UI 线程的 `poll_import_job` 回收 job，在工具仍打开时调用 `AppService::import_providers`；工作线程与结果结构不实现日志/调试打印秘密。
- `src/export.rs` 导入路径：文件必须普通、元数据长度不超过 `MAX_IMPORT_BYTES = 16 MiB`；读取 `.take(MAX+1)` 后再核对实际长度。ZIP 以 magic（`PK\x03\x04`/`PK\x05\x06`/`PK\x07\x08`）识别；`.zip` 扩展但无 magic 直接 `InvalidArchive`；其它内容交给 schema 1 JSON。ZIP 必须恰好一个非目录条目 `providers.json`，声明未压缩尺寸与实测解压输出都受 16 MiB 限制。未加密条目直接解压；加密条目必须有非空密码（否则 `PasswordRequired`），经 `by_index_decrypt` + WinZip AES-256 校验读取，错误密码或损坏认证归 `WrongPassword`（界面提示二者可能）。明文 ZIP/JSON 即便留下非空密码也忽略它并报告 `encrypted=false`，因此不会误报绿色加密成功。读取、解密或解压后的临时 JSON 用 `Zeroizing` 缓冲。
- JSON 文档是导出同形的 `schema` 与 `providers`（schema 1）；`ImportFile/ImportProvider` 均 `deny_unknown_fields`，未知/缺失字段、非 1 版本、语法错误整笔拒绝。`ImportEntry` 不实现 Debug/Clone 且不派生 Serialize。`merge_imported` 是 GUI 与 CLI 共用的规则：在库副本上逐项 `validate_provider_draft`；可选 `default_model` 去空白后必须非空、无控制字符且出现在模型列表，若不在首位则移到首位；名称、规范化后 Base URL、认证方式与 Key 全部相同则计 skipped；同名同 Base URL 但不同凭据计 renamed 并取下一个未占用 `name (2)`/`(3)`…（名称总长不超 80）；其余计 imported 追加。校验或合并任一项失败返回带位置/原因的 `ImportError`，克隆被丢弃；不会出现前几项已保存。`src/cli.rs` 已改为调用共享 `parse_import_json`/`merge_imported`，`import_error_to_cli` 保留旧英文错误与 `docs/cli.md` 契约，CLI 命令本身仍只读明文 JSON，不新增 ZIP/密码参数。
- `AppService::import_providers` 只在 `imported > 0` 时对克隆库做一次既有加密 `vault.save`，成功后才替换内存 `self.data`；`imported == 0` 不重写库文件。它不写 Claude `settings.json`、不调用会话 guard、不改切换历史/pending/注入器记录、不联网。日志只写 `imported/skipped/renamed` 计数（保存失败写脱敏 WARN）；实测沙箱日志无假 Key、无密码标记。

### O.5 验证记录（2026-12-22）

- 库：`cargo test --locked --lib export::tests` → **11 passed**（原 6 个导出/写盘测试 + 5 个导入测试）：普通/加密 ZIP 与 CLI JSON 解码为同形条目；错误/缺失密码拒绝且不回显；严格结构/大小/未知字段/invalid default/全量校验与 CLI 改名幂等；错误分类不泄 Key、单条目与多条目 ZIP 拒绝；中文路径读取及上限。全量库单测 **249 passed, 1 failed**，唯一失败为 AGENTS 记录的既有基线 `i18n::tests::prefs_round_trip_invalid_and_missing`（`left: ZhCn`）。
- GUI 单测：`export_workspace_paints_all_states_and_exposes_only_live_controls` 与 `export_labels_buttons_and_messages_fit_real_gdi_widths` 扩展到两个方向；`export_controller_keyboard_walks_rail_fields_and_submit_and_blocks_closing_while_busy` 更新为新的焦点序；新增 `transfer_controller_keyboard_switches_modes_and_directions_keep_separate_results`；新增 `import_controller_decrypts_own_export_with_chinese_paths_and_locks_workspace_while_busy`（控制器真实导出中文路径 AES 归档→删库→分方向提交→空路径/空密码/错密码不写库→正确密码导入并重开加密库读回→设置文件与历史不变→离开清零）；新增 `import_controller_applies_merge_rules_warns_on_plaintext_and_never_partially_saves`（组合批次计数 2/1/1 与 `Work (2)`、普通 ZIP 残留密码仍琥珀、CLI JSON 琥珀、重复导入跳过且库字节不变、第二项无效整批不写入）。图标 20 项全过。全量 GUI 单测 **193 passed, 1 failed, 1 ignored**，唯一失败为已知 `ui::paint::tests::translucent_text_and_tracked_text_handle_negative_and_offscreen_coordinates`（`got 89`）。`lead_acceptance` **3 passed**，`proxy_transport` **8 passed**。
- 全量首次在用户 GUI 运行中执行时 `cli_acceptance` **0 passed, 4 failed**，四条均在真实子进程收到 `APP_BUSY`（用户 `target/release/ClaudeSwitch.exe` PID 30692 持有共享互斥体，未终止）；退出后复跑与 release 交付结果见 O.6。
- 真实桌面探针：仅本地 debug 副本，单独互斥体，探针副本内禁用真实 Run 值同步，隔离 `USERPROFILE/LOCALAPPDATA/APPDATA`、预置 `autostart_default_applied: true` 与中文界面、只用假供应商与假密码。实测第三卡显示「模型配置导入导出」及导出默认态；点「导入」后图标、标签、提示、禁用主按钮与头像轨道摘要正确。点「浏览…」实开原生「选择要导入的文件」，确认为 `配置归档 (*.zip; *.json)`，用 UIA 填入中文样本目录的 `加密配置 归档.zip` 后只在路径框回填完整中文路径，不自动导入；密码框显示圆点。错误假密码提交后摘要在红「导入失败」+红结果说明；重新输入正确密码立即清错，再提交出现绿色「已导入」与完整「已导入 2 项，跳过 1 项，重命名 1 项。加密归档已解密并写入供应商库。」，后台主界面供应商列表同步从 1 项变 3 项（`导入节点` 与改名保留的 `导入节点 (2)`）。继续经同一界面选旧版明文 ZIP（残留假密码）得琥珀「来源 ZIP 未加密」；选 CLI 明文 JSON 得琥珀「来源为明文 JSON」，列表到 5 项；重复导入同一 JSON 得「已导入 0 项，跳过 1 项，重命名 0 项」。点回导出看到自己独立的草稿/密码与供应商 5；保留原密码为空、设导出假密码后点击导出得到绿色「已导出 5 个供应商配置到 ClaudeSwitch-export.zip，压缩包已使用 AES-256 加密。」再切回导入，导入路径、遮蔽密码与上次琥珀结果仍在；切到另一轨卡再回第三卡，导出恢复默认路径、空密码、供应商 5，导入草稿与结果已清且原生树只剩导出两个 EDIT。全程未触碰真实用户库/配置/启动项；探针进程、隔离目录与样本已清理。

### O.6 最终构建与交付状态

- 用户退出旧实例后（PID 30692 不再存在），`cargo build --release --locked` **退出码 0**：`target/release/ClaudeSwitch.exe` 2,897,920 字节、2026-12-22 00:31:55，SHA-256 `CAD8A27B0ACE734F5450CF17197E04D1D390C7666174904FEDE51C1E8945C30C`；`target/release/ClaudeSwitchCli.exe` 2,163,712 字节、2026-12-22 00:28:54，SHA-256 `F6AC3BA79914BC8871988904BD1717EF52DBB64E13B3D8BA7B8B7296F63E0153`。独占锁释放后复跑 `cargo test --locked --test cli_acceptance -- --test-threads=1` → **4 passed, 0 failed**（含真实 CLI 导出/导入往返）。
- 本轮未获提交授权，未执行任何 git 暂存/提交/推送，因此也未重新生成便携 zip；`dist/` 里现有的 `ClaudeSwitch-v1.1.1-win-x64.zip` 仍是 2026-12-21 17:15:16 的旧构建，不含本次导入功能。改动全部保留在工作区，新的可执行文件以 `target/release/` 两份产物为准。

## 附录 P：导出默认文件名时间戳化（2026-12-22 增量，覆盖附录 N/O 的固定默认名）

### P.1 范围、格式与解析

- 用户要求导出 ZIP 自动命名采用 `ClaudeSwitch-export-时间戳.zip`，精确到秒；澄清后确认：**时间戳用本地时间 `YYYYMMDD-HHMMSS`**（例 `ClaudeSwitch-export-20261222-013045.zip`），**只改 GUI，CLI 维持现有的 `--out` 必填明文 JSON 契约**，所以 `src/cli.rs`、`docs/cli.md` 和 CLI 测试期望不改。`src/export.rs` 去除固定 `DEFAULT_ARCHIVE_FILE = "ClaudeSwitch-export.zip"`，改为 `ARCHIVE_FILE_PREFIX = "ClaudeSwitch-export-"`、`ARCHIVE_FILE_SUFFIX = ".zip"` 与 `archive_file_name(timestamp)`；`current_export_timestamp()` 在 Windows 调 `GetLocalTime`（本地时区/夏令时、24 小时制），非 Windows 库构建用 UTC 回退仅为跨平台可编译，Linux CLI 不调用命名助手。`default_archive_file_name()` 每次调用取当前秒。`is_default_archive_file_name` 严格核对前缀/后缀、数字位置与真实日历（闰年、月长、时分秒范围）。
- GUI `default_export_path()` 在进入第三卡时生成 `%USERPROFILE%\Documents\ClaudeSwitch-export-YYYYMMDD-HHMMSS.zip`；仍只填草稿，不创建文件。`resolve_target_path` 遇到已有目录或以分隔符结尾的输入时，追加刚生成的当前秒时间戳文件名；显式文件名只保留原有扩展名补全规则，绝不改成时间戳名。原生保存对话框的候选/默认文件名来自同一路径，用户输入或在对话框选定的自定义名保持原样，支持中文。

### P.2 控制器：冻结、轮换与通知

- `UiState.tools_export_auto_path: Option<String>` 只记录“尚未被用户改写的自动建议”。进入第三卡设为默认路径；原生路径 EDIT 的用户编辑若与已记录建议不同就清掉标记；保存对话框采用其它名字时同样清除。`on_export_control_changed(ID_EXPORT_PATH)` 仅在原生文本确实不同于控制器状态时才清旧提示/确认，因此程序化回填或轮换触发的 `EN_CHANGE` 不会抹掉刚发布的成功消息。
- 点击导出解析目标后、做存在性检查与启动工作线程之前，把解析后的完整路径冻结回 `tools_export_path` 和原生路径框。尤其只输入目录或以分隔符结尾时，此刻生成的时间戳文件名立即显示为实际目标；后续覆盖确认、竞态重查与后台写盘都使用同一个字符串，不会跨秒重新取名。未改动的默认建议导出成功后，`poll_export_job` 调 `rotate_export_default_after_success`：仅当 `tools_export_auto_path`、当前草稿和实际写出的路径仍完全相同，才在同一文件夹建议 `next_default_archive_file_name(上次文件名)`。若本地秒已前进直接取当前秒；若同一秒内连续导出或墙钟回拨，就把上次的 `YYYYMMDD-HHMMSS` 加一秒（完整进位到分/时/日/月/年及闰年），无需等待或休眠。成功消息仍只报刚写出的旧文件名，输入框则展示下一次自动建议；显式自定义名不轮换，目录自动命名后已冻结的路径也不再改写。明文琥珀结果、加密绿色结果、覆盖确认和忙碌锁定语义均未改变。

### P.3 验证记录（2026-12-22）

- 库：`cargo test --locked --lib export::tests` → **12 passed**；新增 `timestamp_archive_names_are_local_second_precision_and_advance_cleanly` 核对当前本地秒生成格式、非法日期/字段拒绝、秒/分/时/日/月/年与闰年进位、同秒轮换必不重复；目录解析测试同时验证确定性生成名与公开解析器返回合法时间戳名，显式名/扩展名规则保持。
- GUI：`cargo test --locked --bin ClaudeSwitch export_` → **8 passed**，含新增 `export_controller_timestamps_default_suggestions_rotate_and_keep_explicit_names`：默认名为本地时间戳并位于 Documents、真实导出后建议前进且不预建下一文件、同秒第二次导出直接成功、成功消息保留刚写旧名、中文显式名保持原样、仅目录目标冻结成时间戳完整路径并只生成一个归档无临时残留。原有覆盖确认、AES/普通 ZIP、中文路径、导入往返、真实 GDI 多状态/多 DPI 宽度测试全过。
- 全量（旧实例已停，无 `APP_BUSY`）：`cargo test --locked --no-fail-fast -- --test-threads=1` → 库 **250 passed, 1 failed**（仅既有 `i18n::tests::prefs_round_trip_invalid_and_missing`，`left: ZhCn`）；GUI **194 passed, 1 failed, 1 ignored**（仅既有 `translucent_text_and_tracked_text_handle_negative_and_offscreen_coordinates`，`got 89`）；`cli_acceptance` **4 passed**、`lead_acceptance` **3 passed**、`proxy_transport` **8 passed**。CLI 导出/导入真实子进程往返保持通过。
- 真实桌面探针（仅本地 debug 副本、单独互斥体、副本内不触碰真实 Run 值、隔离 profile/假供应商，已清理）：本地时间 00:55 左右打开第三卡，UIA 读到原生路径框完整值 `…\gui-probe-ts-sandbox\profile\Documents\ClaudeSwitch-export-20261222-005456.zip`。点击一次得到绿色摘要/胶囊与琥珀明文提醒，结果完整显示实际写入名 `…ClaudeSwitch-export-20261222-005456.zip`，而原生路径框与控制器已轮换为 `…ClaudeSwitch-export-20261222-005517.zip`，通知未因程序化更新消失。立即第二次点击直接写出第二个文件（无覆盖确认），结果为 `…005517.zip`，字段轮换为 `…005530.zip`。通过原生路径框改成中文自定义名 `…\Documents\自定义备份 保留名.zip` 后旧结果立即清空，导出成功消息显示该中文文件名，再次读取字段仍是完全相同的自定义路径。仅填沙箱 `…\Documents\目录自动命名\` 后点击导出，原生字段冻结为 `…\目录自动命名\ClaudeSwitch-export-20261222-005714.zip`，结果同名，目录下实际只有这一个归档。沙箱 Documents 实测文件为 `ClaudeSwitch-export-20261222-005456.zip`、`ClaudeSwitch-export-20261222-005517.zip`、`自定义备份 保留名.zip` 及上述子目录归档，日志不含假 Key；未对真实用户库/Documents 执行导出。

### P.4 最终构建与交付状态

- 按用户「下次直接杀」的授权，在确认路径为 `H:\Project\claude-switch\target\release\ClaudeSwitch.exe` 后结束了旧构建实例（PID 29464）；未触碰其他进程。`cargo build --release --locked` **退出码 0**：`target/release/ClaudeSwitch.exe` 2,901,504 字节、2026-12-22 01:02:32，SHA-256 `0C565EDAC06947869EF46D73882AE191A2438609F2C4942A1382B0B358592E64`；`target/release/ClaudeSwitchCli.exe` 2,163,712 字节、2026-12-22 01:02:23，SHA-256 `62AD98A4F636541317BA6743192A08F6A3A065234CD87F6DF5C41A0537674E89`。本轮仍未暂存/提交/推送，`dist/ClaudeSwitch-v1.1.1-win-x64.zip` 仍是 2026-12-21 17:15:16 的旧包，不含本轮或导入改动；新可执行文件以 `target/release/` 为准。

## 附录 Q：传输结果胶囊移至底部主按钮左侧（2026-12-22 增量，覆盖附录 N/O 的右上胶囊位置）

### Q.1 布局与交互

- 用户要求把配置导入导出工具的「Exported / 已导出」提示挪到底部 Export 按钮的左边。只改 `ui::view` 的 `tools_layout` 传输分支与 `ui::view_tools::paint_export`；`ExportVm`、`summary/summary_tone`、文案表、控制器、原生 EDIT、后台导出/导入任务均未改。导出的说明行（含明文警示或加密确认、文件名与完整折行）仍在密码框下方原处。
- 头部右上只保留两段式 **导出 | 导入** 轨道，不再为胶囊预留第二行：`mode_track.y = tile.cy() - 15.0`（高 30，与 48px 图标块垂直居中），仍右对齐卡片内容右边。标题/副标题可用宽度只由 `mode_track.x` 界定，不再被状态胶囊牵制。
- 底部操作栏先确定 `submit_btn`，再把 `ToolsGeometry::status_pill` 放在 `action_y + (footer_h - 24.0) / 2.0`（与主按钮同排、垂直居中），右缘为 `submit.x - 12.0`。胶囊宽度仍按原公式 `max(tools_button_width(summary, …, min 66), est_width(summary, 12.5).ceil() + 26.0)`，仅在超出按钮左侧可用车道时才收窄，极端长文案由既有 `text_ellipsis` 省略。绿色「Exported / 已导出」与「Imported / 已导入」、中性空闲摘要、蓝色进行中、琥珀「Overwrite? / 确认覆盖？」、红色失败以及导入的「Ready to import / 等待导入」等所有摘要状态共用这个槽位；它是纯状态展示，不可点击、不进入焦点顺序。导入与导出共用同一几何，因此两个方向的胶囊一起移动；轨道第三张卡的摘要与色调、底部主按钮位置与语义均不变。

### Q.2 验证记录（2026-12-22）

- 前端单测：`cargo test --locked --bin ClaudeSwitch export_` → **8 passed, 0 failed**（189 filtered out）。`export_workspace_paints_all_states_and_exposes_only_live_controls` 在中英两语言、1000×720@100% 与 1252×920@150%、导出/导入全部状态上新增断言：胶囊高 24、位于分隔线以下与主按钮同排且垂直居中、距主按钮至少 8px、留在卡片 24px 内边距之内、不再出现在分隔线上方的头部，且非忙碌时点击胶囊中心不命中任何控件；同时断言模式轨道中心与图标块中心重合、不越过分隔线、为标题保留最小车道、胶囊位于分隔线下方。`export_labels_buttons_and_messages_fit_real_gdi_widths` 在 100%–200% 五档缩放下用真实 GDI 字宽核对所有摘要的胶囊宽度及内边距、底栏位置、居中、与主按钮的 12px 间距和卡片内边界；标题/副标题车道改按 `mode_track.x` 校验。既有真实 GDI 离屏绘制覆盖全部状态与悬停/按下/焦点组合，无 panic。
- 全量：`cargo test --locked --no-fail-fast -- --test-threads=1`（退出码 101，仅两处 AGENTS.md 已记录的基线失败）→ 库 **264 passed, 1 failed**（`i18n::tests::prefs_round_trip_invalid_and_missing`，`left: ZhCn, right: En`）；GUI **195 passed, 1 failed, 1 ignored**（`ui::paint::tests::translucent_text_and_tracked_text_handle_negative_and_offscreen_coordinates`，`got 89`）；`cli_acceptance` **4 passed**、`lead_acceptance` **3 passed**、`proxy_transport` **8 passed**。本轮改动涉及的导出/导入视绘与控制器用例全部通过。
- 真实桌面探针（release exe，隔离 `LOCALAPPDATA/USERPROFILE/APPDATA/TEMP/CLAUDE_CONFIG_DIR` 沙箱，预置 `autostart_default_applied: true`，只用 CLI 写入两个假供应商与假 Key，真实 `PrintWindow` 截取客户区，进程与沙箱已清理）：英文界面打开「Tools → Config Import & Export」，初始中性胶囊「Providers · 2」位于底栏 Export 按钮左侧；点击 Export 在沙箱 Documents 真实写出 `ClaudeSwitch-export-20261222-022214.zip`，绿色「Exported」胶囊紧邻 Export 按钮左侧并垂直居中，密码框下完整保留琥珀色「Exported 2 provider(s) to … The archive is not encrypted.」。切到 Import 后图标/标签/提示随方向切换，中性「Ready to import」胶囊位于同一底栏槽位、淡色禁用「Import」按钮左侧。头部只剩与图标块居中的 Export | Import 分段控件。全过程未读写真实用户库/设置/Documents。
- 交付状态：构建前按用户既有授权结束了占用 release 的旧 GUI 实例；`cargo build --release --locked` **退出码 0**：`target/release/ClaudeSwitch.exe` 3,057,152 字节、2026-12-22 02:21:32，SHA-256 `BE54320B4678FA8B504B8D73CA8DD04148F6967C1E1BA775AA2D3747D142006B`；`target/release/ClaudeSwitchCli.exe` 2,304,000 字节、2026-12-22 01:54:34，SHA-256 `331667A5C26F48A2E865573B1000084DB910CC2AF5DF5CDB9917CCD74362BAEB`（CLI 源码本轮未改，cargo 判为最新）。未暂存/提交/推送，未重新生成便携 zip；改动留在工作区，可运行产物以 `target/release/` 为准。
