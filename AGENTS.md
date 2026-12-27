# AGENTS.md

面向在本仓库工作的编码代理。细节契约在模块 `//!` 注释、`docs/cli.md`、`docs/test-hooks.md` 与 `docs/ui-design-spec.md`。

## 交付门

- 改动会影响程序行为、源码或资源后，收尾前在仓库根执行 `cargo build --release --locked`，确认退出码 0；失败就修好，或如实说明没有可用的新程序。
- 构建前确认没有正在运行的 `ClaudeSwitch.exe`。被占用时请用户退出，不要终止用户的进程。
- 未经用户本轮明确同意，不执行 `git add`、`git commit`、`git push`。获得提交授权时，提交前执行 `installer\build.ps1`（先 release 构建，再编译 Inno Setup 安装器），最终报告写明 release 结果、安装器路径/大小/SHA-256/生成时间、测试真实结果（含失败）。
- 发版必须把最终 Windows 安装器 exe、最终 Linux x64 CLI 归档（`ClaudeSwitch-v<version>-linux-x64.tar.gz`，真实的 gzip 压缩 tar 包，内含模式 0755、静态链接 x86_64 musl 的 `ClaudeSwitch` ELF）与 `latest.json` 上传到同一个 Release，三项缺一不可，不能因本机缺少 Linux 工具链而省略；Linux 归档由 `installer/build-linux.ps1` 真实重编 `x86_64-unknown-linux-musl` 目标后生成，不得给裸 ELF 改名或伪装成 `.AppImage`/`.deb`。`dist/latest.json` 的 `assets` 同时列出 `windows-x64`（最终 Windows exe）和 `linux-x64`（最终 tar.gz），各自的 `name`/`url`/`size`/`sha256` 必须对应该最终产物；生成后不再改产物。Windows 自升级只选择 `windows-x64` 的 exe，忽略 Linux 条目。不要生成或上传便携 zip。清单格式与拒绝规则以 `src/upgrade.rs` 为准。
- Windows 安装器产物名固定为 `<产品名称>-v<版本号>-<平台>-<架构>.exe`（当前即 `ClaudeSwitch-v<version>-win-x64.exe`）；Linux CLI 归档按同一骨架命名为 `<产品名称>-v<版本号>-linux-x64.tar.gz`（当前即 `ClaudeSwitch-v<version>-linux-x64.tar.gz`），不再发布无扩展名裸 ELF。产品名称、发布者、项目 URL、Windows/Linux 平台与架构标签、Linux 真实归档扩展名和清单平台标识只在 `release-identity.json` 定义，版本号只在 `Cargo.toml` 定义；`installer/build.ps1`、`installer/build-linux.ps1`、Inno 脚本、`build.rs`、`src/upgrade.rs` 的命名/更新校验/下载 URL、UI 与 `dist/latest.json` 的 `name`/`url` 全部从这两个来源派生，不得另写一套命名常量；文件名里的 `v` 不进入版本元数据或清单 `version` 字段。
- Inno 脚本的 `AppVersion` 与全部身份 define 都没有硬编码回退：缺任何 `/D` 由预处理器 `#error` 直接拒绝。只能经 `installer/build.ps1` 编译，它总是把 `Cargo.toml [package]` 的版本作为 `/DAppVersion=<version>`、把 `release-identity.json` 的产品/可执行文件名/发布者/URL/平台/架构作为 `/D` 参数传入；不要直接调用 `ISCC.exe` 绕过。
- 版本号只随发版递增，并保持一致；安装器打包内容、自升级握手、测试钩子开关等固定约束由 `tests/agent_contract.rs`、`src/upgrade.rs` 等测试锁定，改相关文件时跑对应测试，不要放宽断言。
- 绝不对真实用户库或真实 `%LOCALAPPDATA%\ClaudeSwitch\updates` 触发安装/自升级。手动验收安装器用 `/DIR=` 与隔离的 `LOCALAPPDATA` 沙箱，结束卸载并清理测试登记。

## 测试入口

```powershell
cargo test --locked
cargo build --release --locked
```

- 完整 `cargo test --locked` / `cargo test --lib` 会执行开机自启注册表与 CLI/GUI 沙箱进程测试；在正在运行 Claude Code 的本机不要跑全量或 `--lib`，只运行纯读仓库的 `cargo test --locked --test agent_contract` 与精确过滤的纯函数单测（如 `upgrade::tests`），其余套件在验证结果里如实写“因本机隔离风险未运行”，不要声称全绿。
- `tests/cli_acceptance.rs` 启动真实 CLI 进程，与 GUI 共用会话级单写者锁；先请用户退出正在运行的 `ClaudeSwitch.exe`（含 debug 实例），不要为测试杀进程或放宽锁。多个用例并行会互抢同一把会话锁而得到 `APP_BUSY`，单独复跑用 `cargo test --locked --test cli_acceptance -- --test-threads=1`。
- 带 `test-hooks` 的构建必须设置隔离输出目录，禁止写默认 `target`；契约和完整验证命令见 `docs/test-hooks.md`。GUI 黑盒测试只走 `--test-mode` 的沙箱回环控制面，不对真实运行的进程启用测试模式、发测试消息或杀用户进程。
- 当前中文 Windows 有两项已知基线失败，不要误报为本次改动引入，也不要为变绿放宽断言：`i18n::tests::prefs_round_trip_invalid_and_missing`（系统语言回退 `ZhCn` 与断言 `En` 不符）和 `ui::paint::tests::translucent_text_and_tracked_text_handle_negative_and_offscreen_coordinates`（半透明负坐标文字裁剪，实际 `got 89`）。

## 安全与数据不变量

- 写 Claude 配置只走 `settings::plan_*` + `apply_plan` 与 `AppService`；供应商切换仅改白名单 env/模型槽位，保留其余内容与格式，不整体重写 JSON。写入直接进行，不检测 Claude 是否在运行，不写 `""` 占位或墓碑；保留 `pending` 写前日志、历史、崩溃恢复、幂等 apply、只恢复上次所改字段的 undo，以及 Key 信任登记的 best-effort 失败语义。不要绕过或放宽。
- 上下文声明：已核实窗口 ≥1,000,000 token 时，写入各模型槽位的 ID 统一追加 `[1m]`（已有则不重复），且不写 `CLAUDE_CODE_MAX_CONTEXT_TOKENS`；低于 1M 的已核实窗口保留原 ID 并写数字键。`current` 判定忽略该后缀。`InjectorField::AutoCompactWindow` 仅为旧库/旧 pending 记录保留变体，不在 `ALL` 中，不显示、不校验通过、不写入；文件中已有的 `CLAUDE_CODE_AUTO_COMPACT_WINDOW` 在普通更新中原样保留；旧版本遗留的该项归属记录仍计入已托管，用户执行「全部恢复」时按记录还原为原值（缺失则删除）并释放归属。
- 配置注入器只接受 `src/inject.rs` 列出的封闭预设（当前五项：禁用 Artifacts、默认权限模式、禁用非必要流量、隐藏 AI 署名、禁用自动升级），不能扩成任意键值编辑器。`HideAttribution` 是唯一的对象值预设，只能整体写固定三成员 `attribution` 对象，按规范 JSON 语义比较外部值与记忆原值，不合并成员；其余预设只写列出的字面字符串。接管不同值须确认；GUI 选择 `bypassPermissions`（新写或同值接管）直接写入、不再弹确认，CLI `injector apply` 仍须 `--allow-bypass-permissions` 显式确认；有归属字段被外部修改时整笔拒绝。同值显式接管可只记归属不写文件；`original` 是第一次接管前磁盘值或缺失，后续更新不改它。只读查看窗原文与复制内容只留 GUI 内存，不写日志/库/错误；关闭先清空隐藏原生控件再释放。关闭只读窗只复制所选，`Copy all` 复制未经规范化的完整原文。CLI `injector status/apply/restore` 是同一注入器的脚本入口，只能使用 `ALL` 的封闭选项（`--takeover` / `--allow-bypass-permissions` 仅是明确确认，不是任意键值绕过），同样直接写入、共用 pending/归属/恢复；`status` 只回显允许的预设值或 `null`，拒绝接管、类型错误等错误输出只含固定分类，不得回显外部现有值、配置原文、Key 或库内容。
- 任何 stdout、stderr、错误、日志都不得出现明文 Key、配置原文、认证头或代理密码；唯一例外是用户显式生成的明文导出文件。导出/导入归档与解压缓冲、代理/导出密码用 `Zeroizing`，不要写仓库或日志。GUI 默认打码；关闭打码只影响显示与已保存 Key 回显，复制源始终是完整原值。上游原始响应 `raw_http` 只留 GUI 内存供弹窗显示（读取上限 1 MiB、展示前 64 KiB、保留真实 HTTP 状态），不写盘/日志/CLI，也不当可信 HTML/Markdown。新增错误路径不要依赖 `redact` 兜底。
- 在线请求只由用户主动操作触发；GUI 与 CLI 共用 `netcheck`/`update`/`tools`/`proxy` 传输，不分叉、不新增后台自动检测。代理偏好启用时只走显式 SOCKS5/HTTP 代理（含本地目标），关闭直连；无效配置不发请求；代理凭据只交给代理。OpenCode Go 的 `x-opencode-session` 仅按 `netcheck::prepare_request` 的官方端点精确判定附加，不扩到其他主机/路径/模型列表，不持久化、不记录、不进 `raw_http`。更新检查只报告不下载；Claude Code 官方安装器的 PowerShell 子进程自行联网，不经应用内代理。
- `state.dat` Windows 必须 DPAPI 加密、Linux `0600`；`proxy.dat` 同等保护密码且不进导出；供应商库/代理偏好用原子替换与完整性校验。GUI 与 CLI 共用同一单写者锁，测试不得关闭生产锁。
- 开机自启只写当前用户 HKCU，实时状态只从注册表读回；不把实时状态写进 `prefs.json`。关闭时同时清理 `Run` 与同名 `StartupApproved`。测试只能用隔离临时注册表键并清理。**启动沙箱 GUI 做截图/手工验证前，必须把沙箱 `prefs.json` 预置 `"autostart_default_applied": true`（以及所需 `language`/`mask_keys`），否则首次运行会写用户真实 Run 启动项。**
- 自动化测试不访问真实网络、真实 `%USERPROFILE%\.claude`/`.claude.json`、真实供应商库或启动项；用系统临时目录、合成 profile/vault、进程内回环 `TcpListener`。不要为手工验证对真实 Claude 配置执行 apply/undo/import/export，除非用户明确要求。

## 界面与协作文档

- GUI 是纯 Win32 原生自绘。保持 `view.rs`（几何唯一来源）→ `view_*.rs`（只画）→ `ui.rs`（控制器/事件）边界；几何尽量纯函数并配单测。不要恢复已移除的网页原型、客户区旧工具条、底部测试按钮、多选检测、编辑页右侧拉取卡片、自绘窗口按钮/异形顶层区/halo 窗口或每控件位图绕过。视觉 token 在 `src/ui/theme.rs`，设计判断见 `docs/ui-design-spec.md`；不擅自改品牌色、字体层级或标准原生外壳。
- 界面新增或修改文案时，同时在 `src/i18n.rs` 的 `TABLE_EN` 与 `TABLE_ZH_CN` 加稳定 key；不要在绘制代码写只有单一语言的用户可见句子（`view_editor.rs` 少量既沿固定标签除外）。CLI 摘要/错误仍以固定中文模板为主，不套 GUI 表。
- 模板是编译期静态数据，运行时不得联网；更新清单带可追溯来源并审阅 diff。模板选择只预填新增表单，不保存供应商、不覆盖已有手工内容（需确认）；编辑已有供应商不显示模板选择器。
- 先读相关模块 `//!` 注释与契约再改。保持小而聚焦。工作区可能有他人未提交改动：不要 `git reset --hard`、`git checkout -- .`、`git stash` 或整文件覆盖；只动任务相关文件并保留既有改动。
- 用户可见行为变化同步 `README.md` 与 `README.zh-CN.md`；CLI 契约变化同步 `docs/cli.md`；界面变化对照 `docs/ui-design-spec.md` 并列出自动化/实机验证结果。开发脚本与截图放被忽略的 `tmp/`，不提交。最终回复用简体中文，如实列改动文件、验证命令与真实结果（含已知失败或未执行项）。
