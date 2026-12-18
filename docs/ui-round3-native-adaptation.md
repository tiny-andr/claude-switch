# 第三轮：原生桌面适配（细工具条 · 流体三栏 · HiDPI 舒适缩放）

本轮只做「原生桌面观感」的减法与适配，不改 Claude 配置读写、密钥安全、请求协议与设计稿的色彩/字体体系。
实现仍为纯 Win32 + GDI+ 自绘（`target\release\ClaudeSwitch.exe` 约 0.8 MB），无 Electron / WebView、无网页滚动条。

## 用户反馈 → 改动对照

| 反馈 | 改动 |
| --- | --- |
| 工具条太像网页：带了应用内品牌与说明，和系统标题栏重复 | 去掉工具条品牌与背景，**高 32px**；仅保留右对齐的会话守卫徽章与「刷新」按钮。应用名由系统标题栏显示「Claude 模型切换器」（`src/ui/view_main.rs::paint_topbar`） |
| 工作台没吃满窗口，信息密度低、列表行高太浪费 | 内容宽 = 窗口宽 − 32px（左右各 16px 呼吸边，无 1180 固定容器、不居中）；三列等高、随宽分配：供应商 20%（220–300）、模型 24%（250–420）、连接档案吃剩余。供应商行 36px 单行（首字头像 + 名称 + 模型数，宽裕时才显模型数）；模型行 28px 单行；视口随窗口高度拉伸，默认逻辑 1252×920 一屏显示 ≥10 行（`src/ui/view.rs::MainGeometry::new`、`src/ui/view_main.rs`） |
| 大屏显示器上字太小、窗口内容偏左上；滚动体验要原生 | 进程启用 **Per-Monitor V2 DPI**；有效缩放 = 系统 DPI 缩放 × 大屏舒适系数，`comfort = clamp(1920×1080 工作区为基准的几何平均, 1.0, 1.75)` 并受工作区适配约束；默认窗口在工作区居中、随缩放取值（默认逻辑 1252×920，工作区放不下时按比例收缩）；`WM_DPICHANGED` 重算缩放并重建字体。删除所有网页式假滚动条（`view_common::draw_scrollbar`、`paint_page_scrollbar` 已移除），保留滚轮/方向键，新增页面级 PageUp/PageDown/Home/End（`src/ui.rs::page_key`、`page_scroll_target`、`effective_scale`、`comfort_factor`、`run_ui`） |

编辑页同步改为通栏流体（`src/ui/view.rs::EditorGeometry::new`、`src/ui/view_editor.rs`）：卡片左右各 16px、随窗口变宽；三节左列说明约 184px，字段区伸展，右侧「拉取模型列表」卡片 240–360px（1920 宽时 360）；原生 EDIT 与占位符、聚焦环继续按几何对齐。

## 缩放公式（`src/ui.rs`）

```
dpi_scale = 系统 DPI / 96
comfort   = clamp(min(work_w / 1920, work_h / 1040), 1.0, 1.75)   // 大屏舒适系数
fit       = min(work_w * 0.94 / 1252, (work_h - 56) / 920)          // 默认窗口必须放得进工作区
scale     = clamp(min(dpi_scale * comfort, fit), 0.45, 3.5)
```

实测本机工作区 2560×1392、系统 DPI 96：`comfort = min(2560/1920, 1392/1040) = 1.333`，窗口客户区 1669×1227 物理（= 1252×920 逻辑 × 1.333），最大化时逻辑 1920×1026.8。4K@150%（工作区 3840×2088）：`comfort = 2.0`，`fit = 2.209`，最终 2.209×；较小工作区由 `fit` 自动收缩而不溢出屏外。启动用 `GetDpiForSystem`，`WM_DPICHANGED` 时改用新显示器的 DPI 重算。

## 键盘与滚动

- 指针所在列表：滚轮滚动（每格 3 行）、方向键移动（焦点不在原生输入框时）。
- 页面：滚轮滚动；PageUp / PageDown 翻一页（`max(0.85 × 视口高, 48)` 逻辑 px），Home / End 到页首 / 页尾；页面内容装得下时这些键无副作用。
- 原生 EDIT 聚焦时，上述按键全部留给输入框（Home/End 移动光标）。
- 界面**不绘制**任何网页式滚动条；这是刻意的原生选择，不是漏画。

## 验证

```powershell
cargo test --locked            # 121 lib + 89 bin（1 ignored 真网络用例）+ 3 集成，全绿
cargo build --locked --release # target\release\ClaudeSwitch.exe
python scripts\ui_round3_verify.py   # 隔离沙箱像素/几何/交互验收，产物 target\ui-round3\
python scripts\ui_interaction_acceptance.py --seed-empty-settings   # 原有交互契约回归
```

验收产物（均以最终 exe SHA-256 `042ee86f…baf0` 为准）：`target\ui-round3\report.json`（27 pass / 0 fail / 3 not_tested）与 45 张截图；`target\ui-closure\report.json`（21 pass / 0 fail / 0 not_tested，补证保存成功 toast、复制 Key、toast 手动关闭与自动消失等）与 17 张收尾截图；`target\ui-round3\lead-default*.png` 为未配置态主界面实拍；第一轮原型基准与第二轮成品截图保留在 `target\ui-ref\shots\`、`target\ui-shots\`（历史轮次）。收尾验收命令：`python scripts\ui_closure_verify.py --out target\ui-closure`。

## 已知取舍

- 几何层的字宽/行高估算用于排版预算，实际文字由 `paint.rs` 用真实字宽测量并折行/限宽/省略；Hero 模型名过长时 `view_main` 最多缩 15%（不低于 38px 逻辑）以保持单行，仍放不下再省略，不会压到右侧槽位。
- 供应商列在窄窗口（约 240 逻辑 px）时名称过长会省略，模型数徽标只在宽度足够时显示；放大或最大化后完整显示。
- 编辑页说明文字的估算行数对 CJK 偏保守，实际绘制按真实行高完整显示，仅极端长文案才按可用高度省略。

## 键盘与滚轮的健壮性（验收中发现并修复）

- **无菜单窗口不进入系统菜单模式**：单独按 Alt 或 F10 时，`DefWindowProcW` 的模态菜单循环会绕过消息泵，使 PageUp / PageDown / Home / End / Esc 等按键会被吞掉，直到用户真实点击一次窗口。修复：消息泵在分派前丢弃 Alt / F10 的 `WM_SYSKEYDOWN` / `WM_SYSKEYUP`，`wnd_proc` 同时吞掉 `WM_SYSCOMMAND` + `SC_KEYMENU`（`is_menu_activation_key`、`is_menu_activation_command`，测试 `alt_and_f10_never_enter_the_system_menu_loop`）。副作用仅为 Alt 菜单栏激活不再可用，本程序本就没有菜单。
- **列表滚动后按静止指针重算悬停**：滚轮滚动供应商 / 模型列表或页面后，几何整体位移；`on_wheel` 现在调用 `resync_hover_after_scroll(x, y)` 先重算几何再按指针位置重新 `hit_at`，避免 hover 停留在滚动前的旧行索引上（高亮随行滑走、落在别的行）。测试 `hover_must_be_recomputed_against_scrolled_rows`；端到端由 `scripts/ui_round3_verify.py` 的 `wheel.provider` / `wheel.model` 校验（下滚再滚回到顶，截图逐像素与初始一致）。
- **Toast 到点补时**：提示的 `until = now + 4200ms`，但周期 `WM_TIMER` 可能比 `until` 早到几毫秒；旧实现在 `TIMER_TOAST_ID` 到点时只是「未过期就什么都不做」，于是要等下一个完整周期才消失（实测 Apply/Undo/Save 的成功提示偶发停留约 8.1–8.4 秒，挡住下方命令栏的按钮）。现在 `on_timer` 在未到期时调用 `toast_rearm_ms(now, until)` 按剩余时间（向上取整、至少 1ms）重新 `SetTimer`，提示稳定在约 4.2 秒后消失；`hide_toast` / 手动关闭 / 新提示覆盖旧提示时都会重置定时器。测试 `early_toast_tick_rearms_for_the_remaining_time_instead_of_a_full_period`。
- 这三个修复均在 2026-12-18 第三轮验收后补充；最终 release 以 `target\release\ClaudeSwitch.exe` 为准（验收报告记录其 SHA-256）。
