# UI 第七轮：应用反馈、当前配置标记与刷新按钮迁移

日期：2026-12-19。范围：原生 Win32/GDI+ 界面与 `AppService::apply` 的进度/错误上报；配置写入规则、白名单与原子写机制未改。

## 1. 应用失败弹窗

### 问题

旧弹窗标题「无法应用所选模型」，正文是原始错误拼接：

- 字号大、面板内空；长技术原因被 `paragraph` 的行数上限截断成 `…`；
- 把 `claude agents --json 未返回 PID …` 这样的内部实现直接丢给用户，既看不懂也不知道该做什么。

### 现在的行为

会话保护检查（忙碌或无法确认空闲）拒绝时，弹窗固定为：

- 标题：`配置应用失败`
- 正文（两行）：
  ```
  未写入任何配置，
  claude会话活动中，请中断或等待当前活动的claude会话。
  ```

仍然使用原来的居中模态 + 红色警告三角 + 单个主按钮「知道了」，Esc / Enter / 点击遮罩按钮继续可用。

实现要点：

- `service.rs` 新增 `ApplyErrorKind::{SessionNotIdle, Other}` 与 `ApplyError { kind, message }`。只有 `guard_check_from_report` 产生的会话拒绝（第一次或第二次 guard）归为 `SessionNotIdle`，此时才使用上面面向用户的短文案。原始细节仍写入错误对象和内部日志，便于排障，但不展示在弹窗。
- 其他失败（参数/库条目找不到、配置缺失或无效、写前日志失败、写入失败、尤其是「Claude 已更新但本地历史保存失败」）归为 `Other`，保留真实原因，绝不能错误声称「未写入任何配置」。
- 换行放在第一个逗号后：`Canvas::paragraph` 对没有空格的「拉丁词+中文」会按字符硬折行，不插入换行时实测会把 `claude` 拆成 `clau` / `de`，很难看。
- 弹窗排版统一收敛为：标题 18px semibold（原 20px）、标题行距 26px；正文 13.5px regular（原 14px）、行距 22px；面板最大宽仍 464 逻辑 px，内边距 26px。删除确认弹窗共用一并受益。
- `view_overlay::paint_modal` 正文改为 `max_lines = usize::MAX`，不再追加省略号。`view::modal_message_lines` 用保守的字符宽度（ASCII 字母比实际平均更宽）预留高度；测试用真实 YaHei 字体在 1.0 / 1.25 / 1.333 / 1.5 / 1.75 倍缩放下 `measure_paragraph`，实际占用高度不超过面板预留。标题、按钮文字也检查不越界。

实拍：`target/ui-round7/modal-crop.png`（合成状态、1.333x 离屏渲染）；隔离沙箱成品截图 `target/ui-round7/live-99-final.png`。两行完整显示，无省略号，无拆词。

## 2. 应用按钮：内嵌进度条 → 绿色成功

### 交互

点击主界面「应用所选模型到 Claude」后：

1. 同一枚按钮仍在原位、仍写原动作文字；底色变为深咖啡轨道 `#4F3020`，暖琥珀填充 `#8F4F29 → #AC622E` 从左侧圆角内缘向右推进。进度未满前右侧保持深轨，文字和箭头始终白色可读。
2. 进度有两个很轻的光效，全部裁剪在按钮自身 16px 圆角内：
   - 前沿回光：尖端左侧 18px、sigma≈6px 的高斯衰减，峰值约 32/255；右侧 8px 更快衰减，避免看起来像第二条进度。
   - 缓慢流光：64px 宽的暖白 sin 包络高光带（峰值约 21/255），只扫过已填充区域，周期 1.45s。
3. 成功且进度走完后，整枚按钮变成绿色 `#2E7D55`（白字对比约 5.0:1），带绿色柔影、白色 `CheckCircle` 勾与「应用成功」。
4. 绿色停留 `APPLY_SUCCESS_HOLD_MS = 2600` ms 后自动回到普通 accent 按钮，可以再次操作。绿色期间点刷新、切换供应商/模型、新增、编辑、删除、检测、撤销等任意其他动作会提前收起旧的绿色，避免把上一动作的成功误认为对新选择的确认。绿色期间只有「应用」自身禁用。
5. 旧的底部「已切换…」「已是当前配置…」成功 Toast 全部取消，成功反馈就是按钮本身；失败仍走模态弹窗，不用 Toast。

### 真实阶段与平滑

`AppService::apply_observed(provider, model, &mut observer)` 在关键点上报 `ApplyStage`：

| 阶段 | 实际上报时机 |
| --- | --- |
| `CheckingSession` | 后台任务进入 apply，首次会话保护检查之前 |
| `Preparing` | 第一次 guard 通过，读取/校验目标配置之前 |
| `RecheckingSession` | 写前日志已落盘，第二次会话 guard 之前 |
| `Writing` | 第二次 guard 通过，原子替换 Claude 配置之前 |
| `Finalizing` | Claude 配置已经写入，正在保存本地历史/清 pending |
| `Done` | 后台线程已得到成功或失败结果（worker 写入） |

进度是**阶段反馈**，不宣称是实际写入字节百分比。目标最低值依次 0.22 / 0.38 / 0.58 / 0.76 / 0.92，Done 为 1.0；另有一条最高 0.88 的慢时钟让耗时的会话探测期间仍有缓慢前进，但后台未返回前绝不虚报 100% 或提前变绿。UI 以约 60fps（`TIMER_APPLY_ID`，16ms）用指数趋近平滑 `shown`；后台 Done 后目标锁定 1.0，收尾加快；即使写入瞬间完成也至少展示 `APPLY_MIN_PROGRESS_MS = 900` ms 进度再切绿。失败不等待进度走完，立即关闭进度态并弹窗。

进度不是用很多半透明细矩形叠出来的：那会在 DPI 取整边界出现竖条/摩尔纹。`Canvas::fill_horizontal_gradient` 新增 GDI+ 线性渐变/多色标 preset blend，进度填充、前沿高斯光、流光各自一次栅格化，渐变平滑且释放画刷。

### 后台与并发安全

- `on_apply_clicked` 把应用移到独立线程 `claude-switch-apply`，UI 线程只轮询结果并驱动动画，窗口保持响应；worker 使用与 UI 相同的 settings/vault 路径创建自己的 `AppService`，完成后把 `ApplyOutcome` 与操作后的 `AppService` 一起交还 UI，避免重新加载丢历史。
- 探测两次 guard 可能耗时数秒，不能阻塞消息循环，否则按钮内进度根本无法动。
- worker 运行期间 `enabled.refresh/add/edit/delete/undo/test/apply` 全部禁用，列表行/双击也被命中测试与处理器双重拦截；不会与后台写库并发。
- 失败时同样交还 worker 内更新后的 service（pending 清理等状态），并重新 `inspect_claude()` 更新真实配置标记；此处不额外同步调用可能很慢的 guard，失败弹窗和成功反馈立即呈现。运行中会话状态仍由用户点刷新重查。
- 窗口关闭时 `Drop for UiState` join 尚在进行的应用线程，不粗暴取消可能已进入原子写入的操作。
- 绿色停留用静态定时器，不再 60fps 空转重绘；到期前意外早醒按实际剩余毫秒重排。

证据：

- `target/ui-round7/button-states.png` 是 1.333x 离屏渲染最终应用按钮的 4% / 20% / 45% / 70% / 93% 与成功态；`04`–`09` 为对应整窗图。
- 隔离沙箱真实启动 release 成品、用客户区消息点击应用，PrintWindow 逐帧取材：`target/ui-round7/live-progress-00.png` 到 `live-progress-02.png` 可见进度从左侧逐步增长，按钮外其他写入口已变灰；约 0.4s 时真实 guard 拒绝（成品启动时底部显示无法确认空闲；无论 Busy/Unknown 都归为同一类），随即变为带遮罩的失败弹窗（`live-progress-03.png` 起，最终 `live-99-final.png`）。沙箱假配置 SHA-256 前后相同，未写入合成配置，更未读写真实 Claude 配置。
- 由于测试时本机有真实活跃 Claude 进程，成品沙箱只实测了真实失败路径；成功绿与定时收起由真实 Canvas 离屏渲染 + 确定性状态机测试 `applying_feedback_state_machine_switches_to_green_then_idle_and_shows_failure_modal` 覆盖。

## 3. 供应商列表的「当前配置」

### 设计

- 供应商行由单行 36px 改为两行 48px：第一行名称（仍 13px regular，保留原字重克制），第二行放次要信息。原本在窄列里和名称抢位置的「N 个模型」移到第二行，名称可用宽度反而基本不损失。
- **当前配置**：整行浅鼠尾草绿状态底 `#EFF6EE` + 淡绿描边，头像淡绿底/深绿字；第二行是带绿色圆点的胶囊 `#DCEFE1`，深绿文字「当前配置」。
- **浏览选中**：沿用暖咖色底、深咖头像反白字、右侧实心圆勾。两者独立：
  - 当前配置同时被选中：暖咖选中底 + 深咖头像/圆勾 + 第二行绿色「当前配置」胶囊；
  - 当前配置没有被选中：整行浅绿状态 + 绿色胶囊，右侧是未选中的空心圆环；
  - 其他行：第二行中性显示「N 个模型」。
- 模型列表的勾选仍只表示当前浏览选择，不会因为供应商是当前配置就自动给某模型打勾。

### 判定（读真实配置，不靠“上次点了哪”）

`current_provider_id(insp, visible_providers, last_applied_id)`：

1. 取 `inspect_claude()` 的 `DetectedConfig`；没有可用配置/读取失败则不标记。
2. 只考虑列表实际展示的供应商（隐藏的内部自动导入记录不参与）。
3. 标准化 Base URL 必须相等；认证方式对应字段（Bearer→`ANTHROPIC_AUTH_TOKEN`，API Key→`ANTHROPIC_API_KEY`）必须与供应商保存的 Key 完全一致；另一个认证键必须不存在（双键歧义不标记）。
4. 在上述候选中优先 `primary_model` 位于该供应商 `models` 列表里的条目（同地址同 Key 的不同模型别名可区分）。
5. 仍并列时用最近成功应用的 `last_record.provider_id`（若在候选中）决胜，否则取列表第一项。最多返回一个 ID，不会两行同时自称当前。
6. 每个 UI 状态刷新都会重新推导：启动、刷新、应用成功/失败、撤销、保存/删除、退出编辑。只改名仍匹配；库里改了地址/Key/认证而实际配置未随之更新则不再标记，直到重新应用；手动外部改配置后点刷新会校正。

实拍：`01-current-selected.png`（选中与当前重合：暖底 + 绿胶囊）；`02-current-not-selected.png`（第一行当前配置浅绿、第二行 DeepSeek 被选中暖咖，标记不跟着选择跑）；`provider-current-crop.png` 为局部放大。

## 4. 删掉右上角会话状态指示器，刷新移到 Hero

- 标题条不再画会话守护状态徽标，也不再画刷新：只保留左侧品牌图标与标题、右侧最小化/最大化/关闭。`paint_topbar` 与 `MainGeometry.session_badge` 已移除。
- `MainGeometry.refresh_btn` 现在位于主界面 Hero 的第一行（eyebrow）：紧接「— 当前 Claude 配置 [只读]」胶囊右侧约 12px，高 26px、宽至少 68px，与该行同一垂直中心，仍完全在 Hero 上边界内、高度和圆角不增加。
- 刷新改为深咖底上的半透明暖光胶囊：常态 `on_dark(19)` 底 + `on_dark(58)` 边 + 暖白字；hover / pressed 逐级提亮；键盘焦点用暖金浅焦点环；`vm.checking` 时图标位换成旋转 spinner 并禁用（原功能保留）；应用后台写入期间随其他入口一起变暗禁用。
- 编辑页没有这个 Hero，因此编辑页不再显示刷新按钮；返回主界面、保存/取消或主界面刷新按钮仍可按原逻辑更新。
- 底部命令栏的运行中会话状态文字保留（仍是用户理解“为什么被会话保护拦住”的常驻信息）；删的是右上角胶囊指示器。它与上一轮结论一致：没有新增周期轮询，仍是启动/手动刷新/离开编辑/成功变更等事件驱动。

实拍：`hero-refresh-crop.png`、`03-refresh-hover-focus.png`、以及 live 成品整窗图。成品实拍顶部右侧为空的可拖动区，仅三个窗口按钮；Hero 第一行只读胶囊右侧就是刷新按钮。

## 5. 自动化与产物

- `cargo test --locked`：库 123 passed；界面 bin 114 passed + 1 既有 `#[ignore]`（真实剪贴板往返）；集成 3 passed。无失败。
- 新增覆盖：
  - service：阶段回调顺序与「Finalizing 时配置确实已写入」、busy/unknown/第二次 guard 归类 `SessionNotIdle`、目标错误等归类 `Other`、拒绝时没有后续虚报阶段；
  - UI：失败文案只对会话拒绝替换、友好正文精确保留换行；真实配置→当前供应商匹配（Bearer/API Key、错 Key/错地址/换认证字段、双键歧义、改名、模型优先、重复别名用历史决胜、仅返回一个）；进度单调有界、未 Done 不满格、Done 后平滑到 100% 且首帧不满、最短展示/成功停留常量；确定性驱动 `poll_apply` 验证进度→绿色→定时恢复，以及失败立即弹窗且无成功 Toast；
  - Canvas：水平两色渐变插值、多色标半透明 sin 光带端点/中心/单调；
  - 视图：友好弹窗在多种真实缩放/字体下正文实际高度≤预留、文字不越界；主界面刷新按钮在 Hero eyebrow 内且在只读胶囊之后；新 apply 状态/刷新 hover/focus/checking 的离屏绘制 smoke。
- 最终 release：`cargo build --release --locked` 成功，`target\release\ClaudeSwitch.exe` 848384 字节，SHA-256 `4ef83b2aa0e93da1080c00e1b4f169287c0e249d4812757927677209e2fa2377`。
- 证据目录 `target/ui-round7/` 均为合成假数据或自绘空白背景；真实用户 settings/供应商库没有被本轮的构建、测试或沙箱探针修改。探针脚本、假 vault、临时日志已清理。`dist/ClaudeSwitch-v1.0.0-win-x64.zip` 未重新打包，仍是 round6 产物；新 exe 在 `target/release/`。