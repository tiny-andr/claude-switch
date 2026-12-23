# ClaudeSwitch 测试钩子契约（`--test-mode`，v1 / schema 1）

> 适用范围：Windows GUI `ClaudeSwitch.exe`。`test-hooks` feature 默认关闭（`default = []`），
> 带 feature 时必须同时显式传 `--test-mode`，且只绑定 `127.0.0.1`、强制沙箱、默认拒绝。
> **非 Windows 不编译 GUI 钩子**：Linux/macOS 上 `src/ui/test_hook` 整体被
> `#[cfg(all(windows, feature = "test-hooks"))]` 排除，只做 `cargo check --locked --features test-hooks`
> 验证库与 CLI 不受影响，不提供任何控制端点。

## 1. 编译与门禁

- `Cargo.toml` 只有 `[features] default = []` 与空的 `test-hooks = []`，不新增依赖、不改 `Cargo.lock`。
- feature 关闭时 `ClaudeSwitch.exe --test-mode` 立即退出码 `2`，不创建窗口、不读环境变量、不写任何文件。
- 生产 release 构建（`cargo build --release --locked`）不编译测试钩子代码。
- **绝对不要**在默认 `target` 下跑带 feature 的构建，否则 `target/release/ClaudeSwitch.exe`
  可能带钩子。带 feature 的命令必须显式设置：

```powershell
$env:CARGO_TARGET_DIR = (Join-Path $PWD 'tmp\test-hooks-target')
cargo test --locked --features test-hooks --test gui_test_hook -- --test-threads=1
cargo test --locked --features test-hooks --test gui_hook_gate
cargo test --locked --test gui_hook_gate          # feature 关闭门
Remove-Item Env:CARGO_TARGET_DIR
```

带 feature 的构建只出现在隔离 `CARGO_TARGET_DIR`；发布前用默认 feature 重新执行
`cargo build --release --locked` 与 `.\installer\build.ps1`。

已知中文 Windows 基线失败（与本功能无关，不要为变绿改产品行为或断言）：
`i18n::tests::prefs_round_trip_invalid_and_missing` 与
`ui::paint::tests::translucent_text_and_tracked_text_handle_negative_and_offscreen_coordinates`。

## 2. 启动门、环境变量与退出码

| 项 | 契约 |
|---|---|
| 参数 | 只允许 `ClaudeSwitch.exe --test-mode`；带任何其它参数按用法错误退出 `2`。`--test-mode` 门禁优先于生产入口分派。无 `--test-mode` 时：无参数或带登录自启标记 `--autostart` 启动 GUI，其余任何参数交给同一个 exe 的命令行入口（`ClaudeSwitch.exe <command>`，见 `docs/cli.md`），不再由 GUI 静默忽略未知参数。 |
| `CLAUDE_SWITCH_TEST_ROOT` | 必填。已存在目录的绝对路径；拒绝含 `..` 的路径；规范化后不得是盘符根（`C:\`）。所有数据限定其下。 |
| `CLAUDE_SWITCH_TEST_TOKEN` | 必填。32–128 位，仅 `[A-Za-z0-9_-]`；只从环境变量读取，不写文件/日志/响应。 |
| `CLAUDE_SWITCH_TEST_PORT` | 可选。缺省或 `0` 由系统分配；否则十进制 `1024..=65535`。始终只绑定 `127.0.0.1`。 |
| 启动顺序 | 环境/路径校验 → 创建沙箱子目录并预置 `proxy.dat`（enabled=false）→ 取独立互斥体 `Local\ClaudeSwitch.TestInstance.<fnv64(lowercase(canonical_root))>` → 清旧 `data\test-control.json` → 构造沙箱 `AppService` → 隐藏创建主窗口（不 `ShowWindow`、不 `UpdateWindow`、不装托盘、不 `init_autostart`、不 `begin_update_check`、不 `cleanup_stale_updates`、不调用 `init_default_language`）→ 绑定回环监听并起 HTTP 线程 → 原子写 ready 文件 → 消息循环。 |
| 退出码 | `0` 正常退出；`2` 参数/环境变量非法（缺 root/token、短 token、端口非法、额外参数）；`3` 同沙箱已有测试实例（`ERROR_ALREADY_EXISTS`）；`4` 沙箱路径校验失败（含 `..`、规范化失败、盘符根）；`5` 窗口/服务启动失败。 |

沙箱路径：

- `<root>\data\state.dat`（DPAPI 库）、`<root>\data\prefs.json`、`<root>\data\proxy.dat`、
  `<root>\data\claude-switch.log`、`<root>\data\test-control.json`
- `<root>\home\.claude\settings.json`、`<root>\home\.claude.json`
- `<root>\files\`（导入导出唯一允许目录）
- 进程环境变量 `USERPROFILE`/`LOCALAPPDATA`/`APPDATA`/`HOME` 不用于推断沙箱；测试模式不读写真实配置、真实库、HKCU `Run` 启动项、真实升级目录或外网。

`data\test-control.json` 形状（不含令牌，退出时删除，被强杀后下次启动覆盖）：

```json
{"schema":1,"pid":1234,"port":54321,"started_unix_ms":1766300000000}
```

## 3. HTTP 规则

- 仅 `HTTP/1.1`、每连接一个请求、响应带 `Connection: close`；不支持 `Transfer-Encoding`（拒绝 400）。
- 请求行 ≤ 8 KiB、头部 ≤ 16 KiB、正文 ≤ 1 MiB，超出 `413 E_TOO_LARGE`。
- 必须带 `Host: 127.0.0.1:<实际端口>`，不匹配缺失 → `403 E_FORBIDDEN`；带任何 `Origin` → `403 E_FORBIDDEN`；
  不返回任何 CORS 头。
- 必须带 `Authorization: Bearer <token>`（常量时间比较）；缺失/错误 → `401 E_UNAUTHORIZED`。
- 成功信封 `{"ok":true,"schema":1,...}`；失败信封
  `{"ok":false,"schema":1,"error":{"code":"E_*","message":"固定英文短句","detail":"可选枚举"}}`。
- 每个请求/响应体 `schema` 非 `1` → `400 E_BAD_REQUEST`。新增可选字段/控件 ID 属兼容变更；改语义、
  删除/重命名 ID、改错误码需 `/v2` + `schema:2`。
- `GET /v1/state`、`POST /v1/actions` 在 UI 线程执行完成后返回；后台任务不等待，客户端轮询
  `busy.*`。UI 线程 2000ms 未消费命令返回 `503 E_UI_TIMEOUT`（结果未知，先查 `/v1/state`，不要盲目重发）。
- HTTP 线程与桥不打印任何内容；请求体、`Authorization`、敏感 `value`、令牌不进日志/错误/ready 文件。

### 路由

| 方法与路径 | 请求 JSON | 成功响应 |
|---|---|---|
| `GET /v1/health` | 无 | `{"ok":true,"schema":1,"mode":"test","pid":1234,"version":"1.2.2"}` |
| `GET /v1/state` | 无 | 语义快照（见下） |
| `POST /v1/actions` | `{"schema":1,"action":"click","target":"main.add"}` | `{"ok":true,"schema":1,"seq":1,"action":"click","target":"main.add"}` |
| `POST /v1/actions` | `{"schema":1,"action":"set_text","target":"editor.field.name","value":"Work"}` | `{"ok":true,"schema":1,"seq":2,"action":"set_text","target":"editor.field.name","filled":true}` |
| `POST /v1/shutdown` | `{}` 或空正文 | `{"ok":true,"schema":1,"shutting_down":true}`，响应写完后投递优雅退出 |
| 其它路径 / 方法 | — | `404 E_NOT_FOUND` / `405 E_METHOD_NOT_ALLOWED` |

### 错误码与 HTTP 状态

| code | HTTP | 触发 |
|---|---|---|
| `E_UNAUTHORIZED` | 401 | 缺失/错误 Bearer token |
| `E_FORBIDDEN` | 403 | `Host` 不匹配或带 `Origin` |
| `E_NOT_FOUND` | 404 | 未知路径 |
| `E_METHOD_NOT_ALLOWED` | 405 | 路径与方法不匹配 |
| `E_BAD_REQUEST` | 400 | 请求行/JSON 非法、`schema != 1`、未知 action、目标类型错误 |
| `E_TOO_LARGE` | 413 | 请求行/头/正文超限 |
| `E_TARGET_UNAVAILABLE` | 409 | 目标不在当前快照（`detail:"missing"`）、未启用（`"disabled"`）、只读（`"read_only"`） |
| `E_TEST_BLOCKED` | 409 | 策略阻止，`detail` 为 `autostart/update/network/install/file_dialog/outside_sandbox/not_allowed` |
| `E_INVALID_VALUE` | 422 | `value` 非字符串、含 NUL、超过 65536 个 UTF-16 单元 |
| `E_INTERNAL` | 500 | 服务内部错误（不暴露路径/秘密） |
| `E_UI_TIMEOUT` | 503 | 2000ms 内 UI 线程未应答或正在退出 |

## 4. `GET /v1/state` 响应（示例）

```json
{"ok":true,"schema":1,"seq":7,"page":"main",
 "flags":{"settings_open":false,"tools_open":false,"reader_open":false,"test_result_open":false,"modal_open":false,"lang_menu_open":false,"template_menu_open":false,"ctx_menu_open":false,"catalog_open":false},
 "busy":{"applying":false,"checking":false,"fetching":false,"updating":false,"proxy_testing":false,"tools":false,"transfer":false},
 "modal":null,
 "controls":[
   {"id":"main.add","role":"button","enabled":true,"selected":false},
   {"id":"main.provider.0","role":"row","enabled":true,"selected":true,"label":"Work"}
 ],
 "fields":[
   {"id":"editor.field.key","value":null,"sensitive":true,"filled":true,"enabled":true,"read_only":false}
 ],
 "status":{"toast":null,"editor_error":null,"fetch":null,"test_result":null}}
```

- `page` 为 `"main"` 或 `"edit"`；`flags`/`busy` 是现有控制器状态/后台线程的只读映射。
- `controls` 按 `hit_at` 的上下文优先级列出当前界面控件（含 `enabled:false` 控制）；`label` 只给数据行
  （供应商名/模型 ID），不返回本地化按钮文案。
- `fields` 只列当前可见输入域；敏感字段（`editor.field.key`、`settings.proxy.pass`、
  `tools.export.password`、`tools.import.password`、`tools.reader.text`）永远
  `value:null, sensitive:true`，`tools.reader.text` 另带 `read_only:true`。
- `status` 文本来自已脱敏产品层；`fetch` 是新增的兼容字段，暴露编辑页拉取状态，便于等待
  `busy.fetching==false` 后断言非空。
- `modal` 非空形状：`{"kind":"delete_provider|template_confirm|injector_confirm|error","danger":false,"buttons":[{"id":"modal.button.0","intent":"cancel","enabled":true},{"id":"modal.button.1","intent":"confirm","enabled":true}]}`；
  `Error` 弹窗按钮 `intent` 为 `close`。

## 5. 稳定控件 ID（v1）

| ID | 现有 `Hit` |
|---|---|
| `main.refresh` / `main.add` / `main.edit` / `main.delete` / `main.undo` / `main.apply` | `Refresh` / `AddProvider` / `EditProvider` / `DeleteProvider` / `Undo` / `Apply` |
| `main.provider.<i>` / `main.model.<i>` | `ProviderRow(i)` / `ModelRow(i)` |
| `main.copy.base_url` / `main.copy.auth_key` / `main.context.test` | `CopyBaseUrl` / `CopyAuthKey` / `ContextTest` |
| `main.settings` / `main.tools` / `main.toast.close` | `Settings` / `Tools` / `ToastClose` |
| `editor.auth` / `editor.copy_key` / `editor.fetch` / `editor.use_suggested` | `AuthSelect` / `CopyKey` / `FetchModels` / `UseSuggestedModels` |
| `editor.template.select` / `editor.template.item.<i>` | `TemplateSelect` / `TemplateItem(i)` |
| `editor.catalog.search` / `editor.catalog.clear` / `editor.catalog.toggle_text` / `editor.catalog.deselect_all` / `editor.catalog.item.<i>` | `CatalogSearch` / `CatalogClear` / `CatalogToggleText` / `CatalogDeselectAll` / `CatalogItem(i)` |
| `editor.cancel` / `editor.save` | `CancelEdit` / `Save` |
| `settings.language` / `settings.language.item.<i>` | `SettingsLanguage` / `LanguageItem(i)` |
| `settings.autostart` / `settings.tray` / `settings.mask` | `SettingsAutostart` / `SettingsTray` / `SettingsMask` |
| `settings.proxy.toggle` / `settings.proxy.socks5` / `settings.proxy.http` / `settings.proxy.test` | `SettingsProxyToggle` / `SettingsProxySocks5` / `SettingsProxyHttp` / `SettingsProxyTest` |
| `settings.update` / `settings.auto_update` / `settings.skip` / `settings.close` | `SettingsUpdate` / `SettingsAutoUpdate` / `SettingsSkip` / `SettingsClose|SettingsDone` |
| `tools.item.<i>` / `tools.copy_path` / `tools.refresh` / `tools.primary` / `tools.close` | `ToolsItem(i)` / `ToolsCopyPath` / `ToolsRefresh` / `ToolsPrimary` / `ToolsClose|ToolsDone` |
| `tools.inject.open.<r>` / `tools.inject.option.<r>.<o>` / `tools.inject.dismiss` / `tools.inject.apply` / `tools.inject.restore_all` / `tools.inject.viewer` | `ToolsInjectOpen(r)` / `ToolsInjectOption(r,o)` / `ToolsInjectDismiss` / `ToolsInjectApply` / `ToolsInjectRestoreAll` / `ToolsInjectViewer` |
| `tools.export.mode.export` / `tools.export.mode.import` / `tools.export.path` / `tools.export.browse` / `tools.export.password` / `tools.export.submit` | `ToolsExportModeExport` / `ToolsExportModeImport` / `ToolsExportPath` / `ToolsExportBrowse` / `ToolsExportPassword` / `ToolsExportSubmit` |
| `tools.reader.copy_all` / `tools.reader.close` / `test_result.button` | `ReaderCopyAll` / `ReaderClose` / `TestResultButton` |
| `modal.button.<i>` | `ModalButton(i)` |

未列出的旧 caption/遗留变体（`Test`、`InjectInfo`、旧 `Language`/`Autostart` 等）不暴露。

### 输入字段 ID 与 `set_text`

| 字段 ID | 敏感 | `set_text` 行为 |
|---|---|---|
| `editor.field.name` / `editor.field.base_url` / `editor.field.models_url` | 否 | 编辑页可见启用时写原生 `EDIT`（`SetWindowTextW`） |
| `editor.field.key` | **是** | 先执行 `on_key_edit_focused()` 清除既有打码占位，再写原生 `EDIT`；永不可读 |
| `editor.field.models` | 否 | 仅原生多行模型 EDIT 可见启用时（无结构化目录或文本模式）允许 |
| `editor.catalog.query` | 否 | 写 `catalog.query` 并调用 `on_catalog_search_changed()` |
| `settings.proxy.host` / `.port` / `.user` | 否 | 设置弹窗打开且代理启用时写原生 `EDIT` 并调用 `on_proxy_control_changed(id)` |
| `settings.proxy.pass` | **是** | 同上；密码只进沙箱 `proxy.dat`，不写日志/错误 |
| `tools.export.path` / `tools.import.path` | 否 | 工具面板对应模式可见启用时写原生 `EDIT` 并调用 `on_export_control_changed(id)` |
| `tools.export.password` / `tools.import.password` | **是** | 同上；密码只用于当前导出/导入 |
| `tools.reader.text` | **是** | 禁止写入，返回 `409 E_TARGET_UNAVAILABLE`、`detail:"read_only"` |

统一约束：`value` 必须是 JSON 字符串、不含 `\0`、≤ 65536 个 UTF-16 单元，否则 `422 E_INVALID_VALUE`；
未知字段 ID → `409 E_TEST_BLOCKED detail:"not_allowed"`；已知字段当前不可用/只读 → `409 E_TARGET_UNAVAILABLE`。
成功响应只返回 `filled:true`，不回显值（尤其敏感字段）。

## 6. 策略（fail-closed）

- 默认拒绝：未知 ID → `E_TEST_BLOCKED detail:"not_allowed"`；未在允许表的目标一律阻止。
- 永久阻止：`settings.autostart` → `autostart`；`settings.update` → `update`；
  `settings.proxy.test` → `network`；`tools.primary` → `install`；
  `tools.export.browse` → `file_dialog`；`tools.export.submit` 路径规范化后不在
  `<root>\files\` 内 → `outside_sandbox`。
- 网络类：`editor.fetch`、`main.context.test`、`test_result.button` 的目标主机必须是字面回环
  （`127.0.0.1`、`localhost`、`[::1]`，仅 `http`/`https`），否则 `network`；回环目标允许进入后台并轮询 `busy`。
- 自启、更新、代理测试、Claude Code 安装、文件选择框、非回环联网与沙箱外写盘在测试模式下永远
  不会进入对应处理函数；测试启动期跳过托盘、`init_autostart`、`begin_update_check`、
  `cleanup_stale_updates` 与任何 Claude 进程/会话扫描，
  打开工具面板也不发起真实外部 release 检查。
- 已显式分类的危险控件即使当前布局未渲染（例如机器已安装 Claude Code 时 `tools.primary`
  不显示）也优先返回稳定的阻止原因，避免自动化误判。
- 语义点击走 `dispatch_hit(hit, false)`：绕过 450ms 双击判定、不更新 `last_click`、不注入鼠标/键盘消息、
  不移动光标、不抢前台、不调用 `GetCursorPos` 做命中；输入用原生 `EDIT` 句柄 `SetWindowTextW`。

## 7. 验证命令

```powershell
cargo test --locked --test gui_hook_gate
$env:CARGO_TARGET_DIR = (Join-Path $PWD 'tmp\test-hooks-target')
cargo test --locked --features test-hooks --test gui_hook_gate
cargo test --locked --features test-hooks --test gui_test_hook -- --test-threads=1
Remove-Item Env:CARGO_TARGET_DIR
cargo test --locked
cargo build --release --locked
```

- `gui_test_hook` 只在交互式 Windows 会话运行（需要隐藏窗口站）；每进程独立 `CLAUDE_SWITCH_TEST_ROOT`、
  独立互斥体、独立端口、`--test-threads=1`。
- 默认发布门禁：`cargo metadata` 中 `default` 为空数组，`test-hooks` 只在 `features` 键；
  生产 `ClaudeSwitch.exe --test-mode` 退出 2 且不生成 ready 文件。
- 安装器（`.\installer\build.ps1`，需 Inno Setup 6.5+）不在自动化测试内生成。
