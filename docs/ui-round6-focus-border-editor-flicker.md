# 第六轮：焦点细线、输入框居中与对齐、编辑页缩放闪烁、任务栏图标

## 结论

| 反馈 | 根因 | 修复结果 |
| --- | --- | --- |
| 切到桌面后窗口边上出现白线，点回标题后变深色线 | `WS_THICKFRAME` 引来的 DWM 原生 1px 焦点边框，不是自绘圆角/亮沿 | 创建窗口不再带 `WS_THICKFRAME`；三种焦点状态实测边缘像素一致，无白线/灰线 |
| 守卫状态多久刷新 | 没有周期任务 | 仅启动/显式刷新及相关业务动作后更新，见后文完整清单 |
| 单行输入框文字贴顶、认证方式与 API Key 错位 | 原生单行 EDIT 顶对齐；Key 标签/复制按钮的 44px 行把整个 API Key 字段推低 22.5px | 四个单行原生 EDIT 改为居中紧凑行高；两字段标签/输入框同基线同顶边；多行模型框保持顶部对齐 |
| 打开新增供应商后缩放时闪烁、露出底下窗口 | 每个 `WM_SIZE` 都改窗口区域并异步重绘，父窗口尚未提交时原生 EDIT 子窗口已显示，出现透明空洞 | 交互式缩放期间暂不逐帧改区域/重绘外壳，每步同步提交完整父窗口画布；松手恢复圆角、霜面与投影 |
| 任务栏没有程序图标 | 窗口类加载的是系统占位图标 `IDI_APPLICATION`，没用已嵌入的 `app.ico` | 从本模块图标资源 ID 1 按系统大小图标尺寸加载，同时设置类图标和 `WM_SETICON` |

最终产物：`target\release\ClaudeSwitch.exe`，835072 字节，SHA-256 `ba6d23d60862f11eee6daeac3467f3406af6020209264657d660c72055059c89`。

## 一、原生焦点细线（`src/ui.rs`）

旧窗口样式是 `WS_POPUP | WS_THICKFRAME | WS_MINIMIZEBOX | WS_MAXIMIZEBOX | WS_CLIPCHILDREN`。圆角、亮沿和外投影由 `glass.rs` 自绘，但 Win11 仍为带 `WS_THICKFRAME` 的窗口合成一条 1px 原生焦点边框。`DWMWA_BORDER_COLOR = DWMWA_COLOR_NONE`、`DWMWA_NCRENDERING_POLICY = DISABLED`、`DWMWA_WINDOW_CORNER_PREFERENCE = DONOTROUND` 都已设置，实测仍无法消掉；它位于主窗口矩形向内约 6px，正好压在玻璃亮沿内侧。

旧产物真实屏幕取样（主窗口左上角为 (445,82)，沿上边 x=窗口左+300）：

| 状态 | y=88 的原生线像素 |
| --- | --- |
| 启动后首次激活 | 无，和霜面一致 |
| 点桌面空白失焦 | `#f4f7fc`（近白） |
| 实点标题条重新激活 | `#b4b4b4`（灰，主题不同时可为深/黑） |

修复：主窗口样式改为 `WS_POPUP | WS_MINIMIZEBOX | WS_MAXIMIZEBOX | WS_CLIPCHILDREN`，去掉 `WS_THICKFRAME`。缩放仍由 `WM_NCHITTEST` 返回 `HTLEFT/HTRIGHT/HTTOP/HTBOTTOM` 及四角代码触发，`DefWindowProcW` 对无 `WS_THICKFRAME` 的弹出窗口照样进入原生尺寸循环，并遵守 `WM_GETMINMAXINFO.ptMinTrackSize`；标题拖动、双击标题条最大化/还原、系统菜单按钮也都仍然工作。

最终 exe 真实鼠标复测，同一采样列在「激活 → 点桌面失焦 → 点标题重新激活」三种状态下均为连续的 `e3e1d7` 霜面过渡色，没有 `f4f7fc`/`b4b4b4` 独立细线。结果在 `target\ui-round6\report-focus-border.json`。

## 二、右上角会话状态何时刷新（仅核对，不改行为）

状态文字来自 `UiState.guard_rep`，由 `guard::find_running_claude()` 产生。**当前没有周期性检测，也没有固定间隔**；它不是只靠「刷新」按钮，但程序停在主界面时不会自己更新。完整触发点：

1. 启动初始化：`UiState::new` 先取一次状态；`run_ui` 建好子窗口后 `refresh_all()` 再取一次。
2. 用户真实点击标题条「刷新」→ `on_refresh_clicked()` → `refresh_all()`。
3. `leave_editor()`：保存成功、取消/返回等离开编辑页的路径。
4. 应用所选模型成功后（`on_apply_clicked`）。
5. 撤销上次切换成功后（`on_undo_clicked`）。
6. 删除供应商成功后（`delete_provider_now`）。

`on_timer` 只有这些计时器：`TIMER_CHECK_ID` / `TIMER_FETCH_ID`（检测/拉取进行中每 100ms 回收后台结果）、`TIMER_COPY_ID`（1.5s 复制提示）、`TIMER_TOAST_ID`（toast 到期）、`TIMER_ANIM_ID`（仅检测/拉取时 33ms 转圈动画）。没有 guard timer，也没有 `WM_ACTIVATE` 自动刷新。因此程序开着不动、期间 Claude 会话从空闲变忙碌或反过来，徽章会保持上一次快照，直到点击刷新或发生上述动作。若以后要做自动刷新，应另设较低频率的主界面空闲轮询，并避开交互拖拽/编辑保存过程；本轮未改变刷新模型。

## 三、输入框文字与认证凭据对齐

### 1. 原生单行 EDIT 的垂直对齐（`src/ui.rs`）

Win32 原生单行 EDIT 的文字画在客户区顶部。旧代码 `edit_inset()` 把原生 EDIT 几乎铺满 44px 高的自绘输入框（1 逻辑 px 内缩），所以真实输入的 Name / Base URL / Models URL 以及用户键入的 Key 全部贴顶。API Key 的空占位符恰好是 `SS_CENTERIMAGE` 的 STATIC 覆盖层，它看起来居中，但一开始输入就换成贴顶的原生 EDIT，因此尤其容易察觉不一致。模型 ID 是多行文本域，贴顶并由 12px 上内边距留白是正确行为，不应整体居中。

修复：

- 新增 `EDIT_SINGLE_H = 22.5` 与纯函数 `native_edit_rect(index, frame)`；四个单行 EDIT 的高度缩到约自然行高，并在 44px 外框里垂直居中。横向仍保留 15px 文本内边距。
- 多行模型 ID 仍占整个文本域，只保留 `(15, 12)` 内边距；其 Consolas 文本第一行仍在顶部留白处开始。
- `sync_children()` 用紧凑原生矩形定位/裁剪；Key/模型占位符覆盖层跟随同一矩形。
- 原生窗口变小后，上下留白仍属于可见的 44px 输入框。`on_lbutton_down` 新增 `native_edit_at(x,y)`：点到四个单行字段上下留白时，父窗口把焦点交给对应 EDIT；`WM_SETCURSOR` 在这些留白上显示 I-beam。实测六个顶/底留白点击（Name、URL、Models URL、Key）全部聚焦到正确控件。

本机有效缩放 1.333 的实测（客户端物理像素）：

| 字段 | 修复前原生 EDIT | 修复后原生 EDIT | 修复后字形墨迹中心 vs 控件中心 |
| --- | --- | --- | --- |
| 供应商名称 | top 277 / h 57 | top 290 / h 31 | 约 −3px（中日韩字面高低差）；视觉上下居中 |
| Base URL | top 277 / h 57 | top 290 / h 31 | 304.5 vs 305.5（−1px） |
| 模型列表地址 | top 416 / h 57 | top 429 / h 31 | 441.5 vs 444.5（约 −1～3px） |
| API Key | top 277 / h 57（此前在更下面，见对齐节） | top 591 / h 31 | 键入密码点中心约 605～606，框内中心约 607；空占位符中心约 608 |

修复前 URL 墨迹纵向范围 282–301，中心 291.5，比外框中心高约 14px；修复后 295–314，中心 304.5。名称/URL/模型地址占位符及真实键入文字（含密码掩码、中文供应商名）在 `03-editor-placeholders-centered.png` / `04-editor-typed-values-centered.png` 中均已居中。

### 2. 认证方式与 API Key 对齐（`src/ui/view.rs` / `view_editor.rs`）

旧 `EditorGeometry::new` 为了让 44px 高的「复制 Key」按钮与标签同一行，把 API Key 标签下移 11.5px，并把 Key 输入框放到字段区顶 +47px；认证方式输入框却在字段区顶 +24.5px。两框相差 **22.5 逻辑 px（本机约 30px）**。

修复后：

- `auth_label` 与 `key_label` 同在 `s2_fields_top_rel`，标签行高 19.5px。
- `auth` 与 `key` 同在 `s2_fields_top_rel + 24.5px`，均高 44px。实测两者框内有效区域同在物理 y≈579–635。
- 「复制 Key / 已复制」改成标签行里的 24px 高紧凑胶囊（`COPY_BTN_H`、圆角 8），只显示在编辑已有供应商时；底边在 Key 输入框顶边之上，不再占输入框的行，也不和 Key 标签重叠。
- 新增单测 `auth_and_api_key_fields_share_baseline_and_copy_button_stays_in_label_row` 与 `native_single_line_edits_are_compact_and_vertically_centered`。

## 四、编辑页交互式缩放闪烁

### 根因证据

旧实现中 `WM_SIZE` 调用 `sync_children()` 移动原生 EDIT，只 `invalidate()` 投递低优先级重绘；同时 `Glass::sync` 每个尺寸事件都执行 `SetWindowRgn(..., bRedraw=true)`，系统会重建/擦除主窗口表面。连续缩放事件快于父窗口整帧提交时，父窗口的合成表面短暂没有内容，而原生子窗口已经各自画出（尤以多行模型 EDIT 的奶油底最显眼），于是屏幕上就只剩一块奶油色矩形，其余区域透出后方窗口。主界面没有原生子窗口，所以问题不明显。

修复前真实鼠标拖下边缘的屏幕采样：95 帧中 7 帧异常（索引 10、11、14、15、17、34 附近，正常区域暗像素比例约 0.13，异常帧约 0.90；异常帧实拍只剩模型 EDIT 的奶油色矩形和后方桌面窗口）。只加同步重绘但保留每步 `SetWindowRgn` 时，仍可采到 1～2 帧异常。

### 修复（`src/ui.rs`、`src/ui/glass.rs`）

1. 非交互式状态（启动、最大化/还原、松手后恢复）才应用圆角区域，且 `SetWindowRgn(..., bRedraw=false)`，由控制器同步提交完整帧。
2. `Glass::sync` 检测到 `interactive && size_changed` 时：撤掉一次窗口区域（不擦除重绘）、隐藏分层外壳、不重算霜面/亮边、不再每步 `SetWindowRgn`。拖拽中的主窗口是原生方角但每一帧都是完整不透明的界面；标题条/内容/原生 EDIT 均实时重排。
3. 每个有效 `WM_SIZE` 在几何、子窗口、外壳状态更新后调用 `UpdateWindow(hwnd)`，立刻同步执行父窗口的 `WM_PAINT`，让新尺寸的完整帧在本轮尺寸消息内提交。外壳重活（霜面/亮沿/投影）仍推迟到松手。
4. `WM_EXITSIZEMOVE` 一次恢复圆角区域、重建最终尺寸霜面与 halo，并再次 `UpdateWindow` 提交末帧，避免松手过渡空白。

最终 exe 实测：在隔离沙箱的真实鼠标缩放下边缘 1227→960 物理高，录得 96 帧连续画面，采样暗色比例恒为 0.133、亮色 0.801，**0 帧异常/透底**；同一修复后代码的 3 次重复下边缘测试均 0 异常，最终 exe 的右边缘向内三次重复（94/96/95 帧）也均 0 异常。最大化/还原/最小化以及松手后外壳可见、34px 外扩均通过 `report-real-input.json`。聚合帧统计在 `report-editor-resize.json`，未归档包含桌面其他窗口的原始抓帧。

## 五、任务栏图标

`resources/app.ico` 有多尺寸 16/24/32/48/64/128/256 PNG 图标，`build.rs` 通过 `rc.exe` 把 `resources/app.rc`（`1 ICON "app.ico"`）链接进 exe，资源确实存在。但旧 `register_window_class` 用 `LoadIconW(NULL, 32512)` 取的是系统通用占位图标，不是程序图标。

修复：新增 `load_app_icon(hinst, cx, cy)`，用 `LoadImageW(hinst, 1 as *const u16, IMAGE_ICON, cx, cy, ...)` 从本 exe 资源加载；`register_window_class` 以 `SM_CXSMICON/SM_CYSMICON` 与 `SM_CXICON/SM_CYICON` 分别放入 `hIconSm` / `hIcon`，创建窗口后再发送 `WM_SETICON(ICON_SMALL/ICON_BIG)`。最终 exe 查询 `WM_GETICON` 的小/大图标句柄与 `GCLP_HICONSM/GCLP_HICON` 完全一致且非零；`report-real-input.json` 保存了句柄检查。仅当资源未链接的非标准构建才回退旧通用图标。

## 验证汇总

```powershell
cargo test --locked             # 121 lib + 107 bin（1 ignored 既有真剪贴板用例）+ 3 集成，全绿
cargo build --release --locked  # target\release\ClaudeSwitch.exe，835072 字节
```

最终 exe SHA-256 `ba6d23d60862f11eee6daeac3467f3406af6020209264657d660c72055059c89`。实机探针均为重定向用户目录的临时沙箱 + 合成假配置/假 Key，不读写真实 Claude 配置或真实供应商库；使用真实鼠标的探针窗口短暂置顶，结束后 `WM_CLOSE` 退出码 0，其临时目录删除。证据目录 `target\ui-round6\`：

- `report-real-input.json`：最终 exe 的窗口样式、图标句柄、标题拖动精确 Δ(+120,−40)、右/下边缘钳制到 1333×960、右下角可放大再缩回、外壳恢复、最大化铺满工作区、还原、最小化、恢复、真实点击关闭，15 项检查全 `true`。
- `report-focus-border.json`：最终 exe 激活/失焦/再激活边缘像素一致且无原生线颜色。
- `report-editor-resize.json`：最终 exe 编辑页真实缩放帧统计（96 帧、0 异常）。
- `01-main-active.png`、`02-main-at-minimum.png`、`03-editor-placeholders-centered.png`、`04-editor-typed-values-centered.png`：仅自绘客户端 PrintWindow 截图；后两张的供应商名、URL、Key 均为合成假数据。

> 交互式缩放期间外壳暂时收起且主窗口临时为方角是本次为彻底消除透底闪烁选择的折中；松手立即恢复圆角、霜面和投影。普通标题拖动不改变窗口区域，外壳仍正常可见。
