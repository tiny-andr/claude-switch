//! Semantic control IDs, UI state snapshot and action dispatch for the test control surface.
//!
//! The policy is fail-closed: every control ID is explicitly allowed or blocked. Unknown IDs
//! and controls without an explicit policy entry return `E_TEST_BLOCKED` with the
//! `not_allowed` detail before any handler can run.

use std::sync::atomic::{AtomicU64, Ordering};

use serde_json::{json, Map, Value};

use super::super::*;

static SEQ: AtomicU64 = AtomicU64::new(0);

#[derive(Debug, Clone)]
pub struct TestError {
    pub status: u16,
    pub code: &'static str,
    pub message: &'static str,
    pub detail: Option<&'static str>,
}

impl TestError {
    pub fn new(status: u16, code: &'static str, message: &'static str, detail: Option<&'static str>) -> Self {
        Self { status, code, message, detail }
    }
    pub fn bad_request() -> Self {
        Self::new(400, "E_BAD_REQUEST", "bad request", None)
    }
    pub fn blocked(detail: &'static str) -> Self {
        Self::new(409, "E_TEST_BLOCKED", "blocked in test mode", Some(detail))
    }
    pub fn unavailable(detail: &'static str) -> Self {
        Self::new(409, "E_TARGET_UNAVAILABLE", "target unavailable", Some(detail))
    }
    pub fn invalid_value() -> Self {
        Self::new(422, "E_INVALID_VALUE", "invalid value", None)
    }
    pub fn internal() -> Self {
        Self::new(500, "E_INTERNAL", "internal error", None)
    }
    pub fn ui_timeout() -> Self {
        Self::new(503, "E_UI_TIMEOUT", "ui thread timeout", None)
    }
    pub fn envelope(&self) -> Value {
        let mut err = Map::new();
        err.insert("code".into(), Value::String(self.code.into()));
        err.insert("message".into(), Value::String(self.message.into()));
        if let Some(d) = self.detail {
            err.insert("detail".into(), Value::String(d.into()));
        }
        json!({ "ok": false, "schema": 1, "error": Value::Object(err) })
    }
}

fn next_seq() -> u64 {
    SEQ.fetch_add(1, Ordering::SeqCst) + 1
}

fn current_seq() -> u64 {
    SEQ.load(Ordering::SeqCst)
}

#[cfg(test)]
pub(crate) fn reset_seq_for_tests() {
    SEQ.store(0, Ordering::SeqCst);
}

fn push_control(
    out: &mut Vec<Value>,
    id: String,
    role: &str,
    enabled: bool,
    selected: bool,
    label: Option<String>,
) {
    let mut obj = Map::new();
    obj.insert("id".into(), Value::String(id));
    obj.insert("role".into(), Value::String(role.into()));
    obj.insert("enabled".into(), Value::Bool(enabled));
    obj.insert("selected".into(), Value::Bool(selected));
    if let Some(label) = label {
        obj.insert("label".into(), Value::String(label));
    }
    out.push(Value::Object(obj));
}

fn has_control(out: &[Value], id: &str) -> bool {
    out.iter()
        .any(|v| v.get("id").and_then(Value::as_str) == Some(id))
}

fn modal_action_kind(action: &ModalAction) -> &'static str {
    match action {
        ModalAction::DeleteProvider(_) => "delete_provider",
        ModalAction::TemplateConfirm(_) => "template_confirm",
        ModalAction::InjectorConfirm { .. } => "injector_confirm",
        ModalAction::Error => "error",
    }
}

fn modal_intent(action: &ModalAction, index: usize) -> &'static str {
    match action {
        ModalAction::DeleteProvider(_)
        | ModalAction::TemplateConfirm(_)
        | ModalAction::InjectorConfirm { .. } => match index {
            0 => "cancel",
            1 => "confirm",
            _ => "close",
        },
        ModalAction::Error => "close",
    }
}

fn modal_json(state: &UiState) -> Value {
    let Some(modal) = state.modal.as_ref() else {
        return Value::Null;
    };
    let mut buttons = Vec::new();
    for (i, _) in modal.vm.buttons.iter().enumerate() {
        buttons.push(json!({
            "id": format!("modal.button.{i}"),
            "intent": modal_intent(&modal.action, i),
            "enabled": true,
        }));
    }
    json!({
        "kind": modal_action_kind(&modal.action),
        "danger": modal.vm.danger,
        "buttons": buttons,
    })
}

fn main_controls(state: &UiState, controls: &mut Vec<Value>) {
    let vm = state.make_main_vm();
    let en = &vm.enabled;
    push_control(controls, "main.refresh".into(), "button", en.refresh, false, None);
    push_control(controls, "main.add".into(), "button", en.add, false, None);
    push_control(controls, "main.edit".into(), "button", en.edit, false, None);
    push_control(controls, "main.delete".into(), "button", en.delete, false, None);
    push_control(controls, "main.undo".into(), "button", en.undo, false, None);
    push_control(controls, "main.apply".into(), "button", en.apply, false, None);
    push_control(controls, "main.settings".into(), "button", en.settings, false, None);
    push_control(controls, "main.tools".into(), "button", en.tools, false, None);
    push_control(controls, "main.copy.base_url".into(), "button", vm.hero.can_copy_base, false, None);
    push_control(controls, "main.copy.auth_key".into(), "button", vm.hero.can_copy_key, false, None);
    let rows_enabled = !(vm.checking || vm.applying);
    for (i, row) in vm.providers.iter().enumerate() {
        push_control(
            controls,
            format!("main.provider.{i}"),
            "row",
            rows_enabled,
            vm.selected_provider == Some(i),
            Some(row.name.clone()),
        );
    }
    for (i, model) in vm.models.iter().enumerate() {
        push_control(
            controls,
            format!("main.model.{i}"),
            "row",
            rows_enabled,
            vm.selected_model == Some(i),
            Some(model.clone()),
        );
    }
    if state.ctx_menu.is_some() {
        push_control(controls, "main.context.test".into(), "button", true, false, None);
    }
    if state.toast.is_some() {
        push_control(controls, "main.toast.close".into(), "button", true, false, None);
    }
}

fn editor_controls(state: &UiState, controls: &mut Vec<Value>) {
    let vm = state.make_editor_vm();
    let en = &vm.enabled;
    // Template menu popup takes hit priority over the editor page.
    if state.tpl_menu_open {
        for i in 0..templates::all().len() {
            push_control(
                controls,
                format!("editor.template.item.{i}"),
                "button",
                true,
                false,
                None,
            );
        }
        push_control(controls, "editor.template.select".into(), "button", true, false, None);
        return;
    }
    let Some(geo) = state.edit_geo.as_ref() else {
        return;
    };
    // Structured catalog controls.
    if let (Some(cat), Some(cvm)) = (geo.catalog.as_ref(), vm.catalog.as_ref()) {
        for (i, row) in cat.rows.iter().enumerate() {
            if row.rect.bottom() > cat.viewport.y && row.rect.y < cat.viewport.bottom() {
                push_control(
                    controls,
                    format!("editor.catalog.item.{i}"),
                    "row",
                    cvm.enabled,
                    false,
                    None,
                );
            }
        }
        push_control(controls, "editor.catalog.search".into(), "input", cvm.enabled, false, None);
        if !cvm.query.is_empty() {
            push_control(controls, "editor.catalog.clear".into(), "button", cvm.enabled, false, None);
        }
        if geo.catalog_deselect_btn.is_some() {
            push_control(
                controls,
                "editor.catalog.deselect_all".into(),
                "button",
                en.fetch && cvm.enabled && cvm.selected > 0,
                false,
                None,
            );
        }
        if geo.catalog_toggle_btn.is_some() {
            push_control(controls, "editor.catalog.toggle_text".into(), "button", en.auth, false, None);
        }
    } else if geo.catalog_toggle_btn.is_some() {
        push_control(controls, "editor.catalog.toggle_text".into(), "button", en.auth, false, None);
    }
    push_control(controls, "editor.auth".into(), "button", en.auth, false, None);
    if vm.editing && en.copy {
        push_control(controls, "editor.copy_key".into(), "button", true, false, None);
    }
    push_control(controls, "editor.fetch".into(), "button", en.fetch, false, None);
    if vm.suggested_models_label.as_deref().is_some_and(|s| !s.trim().is_empty()) {
        push_control(controls, "editor.use_suggested".into(), "button", en.fetch, false, None);
    }
    if !vm.editing && vm.template_enabled {
        push_control(controls, "editor.template.select".into(), "button", true, false, None);
    }
    push_control(controls, "editor.cancel".into(), "button", en.cancel, false, None);
    push_control(controls, "editor.save".into(), "button", en.save, false, None);
}

fn settings_controls(state: &UiState, controls: &mut Vec<Value>) {
    let vm = state.make_settings_vm();
    let g = settings_layout(state.client_w, state.client_h, state.proxy.enabled);
    push_control(controls, "settings.language".into(), "button", true, false, None);
    push_control(controls, "settings.autostart".into(), "switch", true, false, None);
    push_control(controls, "settings.tray".into(), "switch", vm.autostart_on, false, None);
    push_control(controls, "settings.mask".into(), "switch", true, false, None);
    push_control(controls, "settings.proxy.toggle".into(), "switch", true, false, None);
    if vm.proxy_enabled {
        push_control(controls, "settings.proxy.socks5".into(), "button", true, false, None);
        push_control(controls, "settings.proxy.http".into(), "button", true, false, None);
        push_control(controls, "settings.proxy.test".into(), "button", !vm.proxy_test_busy, false, None);
    }
    if g.auto_update_check.w > 0.0 {
        push_control(controls, "settings.auto_update".into(), "checkbox", true, false, None);
    }
    if state.settings_skip_visible() {
        push_control(controls, "settings.skip".into(), "button", true, false, None);
    }
    push_control(controls, "settings.update".into(), "button", !vm.update_busy, false, None);
    push_control(controls, "settings.close".into(), "button", true, false, None);
}

fn hit_to_tool_id(hit: Hit) -> Option<String> {
    Some(match hit {
        Hit::ToolsItem(i) => format!("tools.item.{i}"),
        Hit::ToolsClose | Hit::ToolsDone => "tools.close".to_string(),
        Hit::ToolsCopyPath => "tools.copy_path".to_string(),
        Hit::ToolsRefresh => "tools.refresh".to_string(),
        Hit::ToolsPrimary => "tools.primary".to_string(),
        Hit::ToolsInjectOpen(r) => format!("tools.inject.open.{r}"),
        Hit::ToolsInjectOption(r, o) => format!("tools.inject.option.{r}.{o}"),
        Hit::ToolsInjectDismiss => "tools.inject.dismiss".to_string(),
        Hit::ToolsInjectApply => "tools.inject.apply".to_string(),
        Hit::ToolsInjectRestoreAll => "tools.inject.restore_all".to_string(),
        Hit::ToolsInjectViewer => "tools.inject.viewer".to_string(),
        Hit::ToolsExportModeExport => "tools.export.mode.export".to_string(),
        Hit::ToolsExportModeImport => "tools.export.mode.import".to_string(),
        Hit::ToolsExportPath => "tools.export.path".to_string(),
        Hit::ToolsExportBrowse => "tools.export.browse".to_string(),
        Hit::ToolsExportPassword => "tools.export.password".to_string(),
        Hit::ToolsExportSubmit => "tools.export.submit".to_string(),
        Hit::ReaderCopyAll => "tools.reader.copy_all".to_string(),
        Hit::ReaderClose => "tools.reader.close".to_string(),
        _ => return None,
    })
}

fn tools_controls(state: &UiState, controls: &mut Vec<Value>) {
    if let Some(reader) = state.tools_reader.as_ref() {
        let rg = settings_reader_layout(state.client_w, state.client_h, reader);
        push_control(controls, "tools.reader.copy_all".into(), "button", rg.copy_enabled, false, None);
        push_control(controls, "tools.reader.close".into(), "button", true, false, None);
        return;
    }
    let vm = state.make_tools_vm();
    let g = tools_layout(state.client_w, state.client_h, &vm);
    for (hit, _) in g.focus_targets(&vm) {
        if let Some(id) = hit_to_tool_id(hit) {
            if !has_control(controls, &id) {
                push_control(controls, id, "button", true, false, None);
            }
        }
    }
    if g.close_enabled {
        if !has_control(controls, "tools.close") {
            push_control(controls, "tools.close".into(), "button", true, false, None);
        }
    }
    let active = vm.active_index();
    if active == 2 {
        if let Some(eg) = g.export.as_ref() {
            let busy = vm.export.as_ref().is_some_and(|e| e.busy);
            if !has_control(controls, "tools.export.mode.export") {
                push_control(controls, "tools.export.mode.export".into(), "button", !busy, false, None);
            }
            if !has_control(controls, "tools.export.mode.import") {
                push_control(controls, "tools.export.mode.import".into(), "button", !busy, false, None);
            }
            if !has_control(controls, "tools.export.path") {
                push_control(controls, "tools.export.path".into(), "input", !busy, false, None);
            }
            if !has_control(controls, "tools.export.password") {
                push_control(controls, "tools.export.password".into(), "input", !busy, false, None);
            }
            if eg.submit_btn.is_some() && !has_control(controls, "tools.export.submit") {
                let can = vm.export.as_ref().is_some_and(|e| e.can_export);
                push_control(controls, "tools.export.submit".into(), "button", can, false, None);
            }
        }
    } else if active == 1 {
        if let Some(inj) = g.injector.as_ref() {
            if inj.apply_btn.is_some() && !has_control(controls, "tools.inject.apply") {
                let can = vm.injector.as_ref().is_some_and(|i| i.can_apply);
                push_control(controls, "tools.inject.apply".into(), "button", can, false, None);
            }
            if inj.restore_btn.is_some() && !has_control(controls, "tools.inject.restore_all") {
                let can = vm.injector.as_ref().is_some_and(|i| i.can_restore_all);
                push_control(controls, "tools.inject.restore_all".into(), "button", can, false, None);
            }
        }
    }
}

fn collect_controls(state: &UiState) -> Vec<Value> {
    let mut controls = Vec::new();
    if state.lang_menu_open {
        for i in 0..Lang::ALL.len() {
            push_control(
                &mut controls,
                format!("settings.language.item.{i}"),
                "button",
                true,
                false,
                None,
            );
        }
        if state.settings_open {
            push_control(&mut controls, "settings.language".into(), "button", true, false, None);
        }
        return controls;
    }
    if let Some(modal) = state.modal.as_ref() {
        for (i, _) in modal.vm.buttons.iter().enumerate() {
            push_control(
                &mut controls,
                format!("modal.button.{i}"),
                "button",
                true,
                false,
                None,
            );
        }
        return controls;
    }
    if state.test_result.is_some() {
        push_control(&mut controls, "test_result.button".into(), "button", true, false, None);
        return controls;
    }
    if state.tools_open {
        tools_controls(state, &mut controls);
        return controls;
    }
    if state.settings_open {
        settings_controls(state, &mut controls);
        return controls;
    }
    if state.ctx_menu.is_some() {
        push_control(&mut controls, "main.context.test".into(), "button", true, false, None);
        return controls;
    }
    if state.page == PAGE_MAIN {
        main_controls(state, &mut controls);
    } else {
        editor_controls(state, &mut controls);
    }
    controls
}

fn push_field(
    out: &mut Vec<Value>,
    id: &str,
    value: Option<String>,
    sensitive: bool,
    filled: bool,
    enabled: bool,
    read_only: bool,
) {
    let mut obj = Map::new();
    obj.insert("id".into(), Value::String(id.into()));
    obj.insert(
        "value".into(),
        match value {
            Some(v) if !sensitive => Value::String(v),
            _ => Value::Null,
        },
    );
    obj.insert("sensitive".into(), Value::Bool(sensitive));
    obj.insert("filled".into(), Value::Bool(filled));
    obj.insert("enabled".into(), Value::Bool(enabled));
    obj.insert("read_only".into(), Value::Bool(read_only));
    out.push(Value::Object(obj));
}

fn text_filled(text: &str) -> bool {
    !text.is_empty()
}

fn collect_fields(state: &UiState) -> Vec<Value> {
    let mut fields = Vec::new();
    let edit_context = state.page == PAGE_EDIT
        && state.modal.is_none()
        && !state.lang_menu_open
        && !state.tpl_menu_open
        && state.settings_open == false
        && state.tools_open == false
        && state.test_result.is_none();
    if edit_context && state.edit_geo.is_some() {
        let busy = state.check.is_some() || state.fetch.is_some();
        let editable = !busy;
        let name = read_edit(state.h_name);
        let url = read_edit(state.h_url);
        let models_url = read_edit(state.h_models_url);
        let key = read_edit(state.h_key);
        push_field(&mut fields, "editor.field.name", Some(name.clone()), false, text_filled(&name), editable, false);
        push_field(&mut fields, "editor.field.base_url", Some(url.clone()), false, text_filled(&url), editable, false);
        push_field(&mut fields, "editor.field.models_url", Some(models_url.clone()), false, text_filled(&models_url), editable, false);
        push_field(&mut fields, "editor.field.key", None, true, text_filled(&key), editable, false);
        let catalog_visual = state
            .edit_geo
            .as_ref()
            .is_some_and(|g| g.catalog.is_some())
            && state.catalog.as_ref().is_some_and(|c| !c.text_mode);
        if !catalog_visual {
            let models = read_edit(state.h_models);
            push_field(&mut fields, "editor.field.models", Some(models.clone()), false, text_filled(&models), editable, false);
        }
        if let Some(st) = state.catalog.as_ref().filter(|c| !c.text_mode) {
            let enabled = state.check.is_none() && state.fetch.is_none();
            push_field(
                &mut fields,
                "editor.catalog.query",
                Some(st.query.clone()),
                false,
                text_filled(&st.query),
                enabled,
                false,
            );
        }
    }
    if state.settings_open && state.modal.is_none() && !state.lang_menu_open && state.proxy.enabled {
        let host = read_edit(state.h_proxy_host);
        let port = read_edit(state.h_proxy_port);
        let user = read_edit(state.h_proxy_user);
        let pass = read_edit(state.h_proxy_pass);
        push_field(&mut fields, "settings.proxy.host", Some(host.clone()), false, text_filled(&host), true, false);
        push_field(&mut fields, "settings.proxy.port", Some(port.clone()), false, text_filled(&port), true, false);
        push_field(&mut fields, "settings.proxy.user", Some(user.clone()), false, text_filled(&user), true, false);
        push_field(&mut fields, "settings.proxy.pass", None, true, text_filled(&pass), true, false);
    }
    if state.tools_open && state.modal.is_none() && !state.lang_menu_open {
        if let Some(reader) = state.tools_reader.as_ref() {
            let filled = reader.load_error.is_none() && !reader.text.is_empty();
            push_field(&mut fields, "tools.reader.text", None, true, filled, true, true);
        } else {
            let active = state.tools_selected.min(2);
            if active == 2 && !state.transfer_busy() {
                match state.tools_export_mode {
                    TransferMode::Export => {
                        let path = read_edit(state.h_export_path);
                        let pass = read_edit(state.h_export_pass);
                        push_field(&mut fields, "tools.export.path", Some(path.clone()), false, text_filled(&path), true, false);
                        push_field(&mut fields, "tools.export.password", None, true, text_filled(&pass), true, false);
                    }
                    TransferMode::Import => {
                        let path = read_edit(state.h_import_path);
                        let pass = read_edit(state.h_import_pass);
                        push_field(&mut fields, "tools.import.path", Some(path.clone()), false, text_filled(&path), true, false);
                        push_field(&mut fields, "tools.import.password", None, true, text_filled(&pass), true, false);
                    }
                }
            }
        }
    }
    fields
}

fn collect_status(state: &UiState) -> Value {
    let toast = state
        .toast
        .as_ref()
        .map(|t| Value::String(t.vm.text.clone()))
        .unwrap_or(Value::Null);
    let editor_error = state
        .edit_error
        .as_ref()
        .map(|s| Value::String(s.clone()))
        .unwrap_or(Value::Null);
    let fetch = if state.fetch_status.trim().is_empty() {
        Value::Null
    } else {
        Value::String(state.fetch_status.clone())
    };
    let test_result = state
        .test_result
        .as_ref()
        .map(|vm| {
            let line = if vm.diagnostic.trim().is_empty() || vm.diagnostic.trim() == vm.status_line.trim() {
                vm.status_line.clone()
            } else {
                format!("{} {}", vm.status_line, vm.diagnostic)
            };
            Value::String(line)
        })
        .unwrap_or(Value::Null);
    json!({
        "toast": toast,
        "editor_error": editor_error,
        "fetch": fetch,
        "test_result": test_result,
    })
}

/// Read-only semantic snapshot served by `GET /v1/state`. Runs on the UI thread.
pub(super) fn state_snapshot(state: &UiState) -> Result<Value, TestError> {
    let page = if state.page == PAGE_EDIT { "edit" } else { "main" };
    let catalog_open = state.catalog.as_ref().is_some_and(|c| !c.text_mode);
    let flags = json!({
        "settings_open": state.settings_open,
        "tools_open": state.tools_open,
        "reader_open": state.tools_reader.is_some(),
        "test_result_open": state.test_result.is_some(),
        "modal_open": state.modal.is_some(),
        "lang_menu_open": state.lang_menu_open,
        "template_menu_open": state.tpl_menu_open,
        "ctx_menu_open": state.ctx_menu.is_some(),
        "catalog_open": catalog_open,
    });
    let busy = json!({
        "applying": state.applying(),
        "checking": state.check.is_some(),
        "fetching": state.fetch.is_some(),
        "updating": state.update_in_flight.is_some(),
        "proxy_testing": state.proxy_test_in_flight.is_some(),
        "tools": state.tools_busy(),
        "transfer": state.transfer_busy(),
    });
    Ok(json!({
        "ok": true,
        "schema": 1,
        "seq": current_seq(),
        "page": page,
        "flags": flags,
        "busy": busy,
        "modal": modal_json(state),
        "controls": collect_controls(state),
        "fields": collect_fields(state),
        "status": collect_status(state),
    }))
}

fn object<'a>(body: &'a Value) -> Result<&'a Map<String, Value>, TestError> {
    body.as_object().ok_or_else(TestError::bad_request)
}

fn require_schema(body: &Map<String, Value>) -> Result<(), TestError> {
    match body.get("schema") {
        Some(Value::Number(n)) if n.as_u64() == Some(1) => Ok(()),
        _ => Err(TestError::bad_request()),
    }
}

#[derive(Clone, Copy)]
enum Policy {
    Allow,
    Block(&'static str),
}

/// Parse a stable v1 control ID into its existing `Hit`. Returns `None` for unknown IDs.
fn parse_click_target(id: &str) -> Option<Hit> {
    let fixed = match id {
        "main.refresh" => Some(Hit::Refresh),
        "main.add" => Some(Hit::AddProvider),
        "main.edit" => Some(Hit::EditProvider),
        "main.delete" => Some(Hit::DeleteProvider),
        "main.undo" => Some(Hit::Undo),
        "main.apply" => Some(Hit::Apply),
        "main.copy.base_url" => Some(Hit::CopyBaseUrl),
        "main.copy.auth_key" => Some(Hit::CopyAuthKey),
        "main.context.test" => Some(Hit::ContextTest),
        "main.settings" => Some(Hit::Settings),
        "main.tools" => Some(Hit::Tools),
        "main.toast.close" => Some(Hit::ToastClose),
        "editor.auth" => Some(Hit::AuthSelect),
        "editor.copy_key" => Some(Hit::CopyKey),
        "editor.fetch" => Some(Hit::FetchModels),
        "editor.use_suggested" => Some(Hit::UseSuggestedModels),
        "editor.template.select" => Some(Hit::TemplateSelect),
        "editor.catalog.search" => Some(Hit::CatalogSearch),
        "editor.catalog.clear" => Some(Hit::CatalogClear),
        "editor.catalog.toggle_text" => Some(Hit::CatalogToggleText),
        "editor.catalog.deselect_all" => Some(Hit::CatalogDeselectAll),
        "editor.cancel" => Some(Hit::CancelEdit),
        "editor.save" => Some(Hit::Save),
        "settings.language" => Some(Hit::SettingsLanguage),
        "settings.autostart" => Some(Hit::SettingsAutostart),
        "settings.tray" => Some(Hit::SettingsTray),
        "settings.mask" => Some(Hit::SettingsMask),
        "settings.proxy.toggle" => Some(Hit::SettingsProxyToggle),
        "settings.proxy.socks5" => Some(Hit::SettingsProxySocks5),
        "settings.proxy.http" => Some(Hit::SettingsProxyHttp),
        "settings.proxy.test" => Some(Hit::SettingsProxyTest),
        "settings.update" => Some(Hit::SettingsUpdate),
        "settings.auto_update" => Some(Hit::SettingsAutoUpdate),
        "settings.skip" => Some(Hit::SettingsSkip),
        "settings.close" => Some(Hit::SettingsClose),
        "tools.copy_path" => Some(Hit::ToolsCopyPath),
        "tools.refresh" => Some(Hit::ToolsRefresh),
        "tools.primary" => Some(Hit::ToolsPrimary),
        "tools.close" => Some(Hit::ToolsClose),
        "tools.inject.dismiss" => Some(Hit::ToolsInjectDismiss),
        "tools.inject.apply" => Some(Hit::ToolsInjectApply),
        "tools.inject.restore_all" => Some(Hit::ToolsInjectRestoreAll),
        "tools.inject.viewer" => Some(Hit::ToolsInjectViewer),
        "tools.export.mode.export" => Some(Hit::ToolsExportModeExport),
        "tools.export.mode.import" => Some(Hit::ToolsExportModeImport),
        "tools.export.path" => Some(Hit::ToolsExportPath),
        "tools.export.browse" => Some(Hit::ToolsExportBrowse),
        "tools.export.password" => Some(Hit::ToolsExportPassword),
        "tools.export.submit" => Some(Hit::ToolsExportSubmit),
        "tools.reader.copy_all" => Some(Hit::ReaderCopyAll),
        "tools.reader.close" => Some(Hit::ReaderClose),
        "test_result.button" => Some(Hit::TestResultButton),
        _ => None,
    };
    if let Some(hit) = fixed {
        return Some(hit);
    }
    if let Some(rest) = id.strip_prefix("main.provider.") {
        return rest.parse::<usize>().ok().map(Hit::ProviderRow);
    }
    if let Some(rest) = id.strip_prefix("main.model.") {
        return rest.parse::<usize>().ok().map(Hit::ModelRow);
    }
    if let Some(rest) = id.strip_prefix("editor.template.item.") {
        return rest.parse::<usize>().ok().map(Hit::TemplateItem);
    }
    if let Some(rest) = id.strip_prefix("editor.catalog.item.") {
        return rest.parse::<usize>().ok().map(Hit::CatalogItem);
    }
    if let Some(rest) = id.strip_prefix("settings.language.item.") {
        return rest.parse::<usize>().ok().map(Hit::LanguageItem);
    }
    if let Some(rest) = id.strip_prefix("tools.item.") {
        return rest.parse::<usize>().ok().map(Hit::ToolsItem);
    }
    if let Some(rest) = id.strip_prefix("tools.inject.open.") {
        return rest.parse::<usize>().ok().map(Hit::ToolsInjectOpen);
    }
    if let Some(rest) = id.strip_prefix("tools.inject.option.") {
        let mut parts = rest.split('.');
        let row = parts.next()?.parse::<usize>().ok()?;
        let option = parts.next()?.parse::<usize>().ok()?;
        if parts.next().is_some() {
            return None;
        }
        return Some(Hit::ToolsInjectOption(row, option));
    }
    if let Some(rest) = id.strip_prefix("modal.button.") {
        return rest.parse::<usize>().ok().map(Hit::ModalButton);
    }
    None
}

fn is_loopback_url(url: &str) -> bool {
    let trimmed = url.trim();
    let Some((scheme, rest)) = trimmed.split_once("://") else {
        return false;
    };
    if !(scheme.eq_ignore_ascii_case("http") || scheme.eq_ignore_ascii_case("https")) {
        return false;
    }
    let Some(authority) = rest.split(['/', '?', '#']).next() else {
        return false;
    };
    if authority.is_empty() || authority.contains('@') {
        return false;
    }
    let host = if let Some(after_bracket) = authority.strip_prefix('[') {
        match after_bracket.split_once(']') {
            Some((h, tail)) => {
                if !tail.is_empty() && !tail.starts_with(':') {
                    return false;
                }
                format!("[{}]", h.to_ascii_lowercase())
            }
            None => return false,
        }
    } else {
        authority.split(':').next().unwrap_or("").to_ascii_lowercase()
    };
    matches!(host.as_str(), "127.0.0.1" | "localhost" | "[::1]")
}

fn editor_targets_loopback(state: &UiState) -> bool {
    let base = read_edit(state.h_url);
    let models = read_edit(state.h_models_url);
    is_loopback_url(&base) && (models.trim().is_empty() || is_loopback_url(&models))
}

fn selected_provider_loopback(state: &UiState) -> bool {
    state
        .selected_provider
        .and_then(|id| state.service.provider(id))
        .map(|p| {
            is_loopback_url(&p.base_url)
                && p.models_url
                    .as_deref()
                    .map_or(true, |u| u.trim().is_empty() || is_loopback_url(u))
        })
        .unwrap_or(false)
}

fn path_within_sandbox_files(raw: &str) -> bool {
    let Some(root) = super::sandbox_root() else {
        return false;
    };
    let raw = raw.trim();
    if raw.is_empty() || raw.contains('\0') {
        return false;
    }
    let path = std::path::Path::new(raw);
    if !path.is_absolute() {
        return false;
    }
    if path
        .components()
        .any(|c| matches!(c, std::path::Component::ParentDir))
    {
        return false;
    }
    let files = std::fs::canonicalize(root.join("files"))
        .unwrap_or_else(|_| root.join("files"));
    let resolved = if path.exists() {
        match std::fs::canonicalize(path) {
            Ok(p) => p,
            Err(_) => return false,
        }
    } else {
        let Some(name) = path.file_name() else {
            return false;
        };
        let Some(parent) = path.parent() else {
            return false;
        };
        let Ok(canon_parent) = std::fs::canonicalize(parent) else {
            return false;
        };
        canon_parent.join(name)
    };
    let resolved_text = resolved.to_string_lossy().replace('/', "\\").to_ascii_lowercase();
    let mut files_text = files.to_string_lossy().replace('/', "\\").to_ascii_lowercase();
    while files_text.ends_with('\\') && files_text.len() > 3 {
        files_text.pop();
    }
    resolved_text.starts_with(&format!("{files_text}\\"))
}

fn export_target_inside_sandbox(state: &UiState) -> bool {
    let raw = match state.tools_export_mode {
        TransferMode::Export => read_edit(state.h_export_path),
        TransferMode::Import => read_edit(state.h_import_path),
    };
    path_within_sandbox_files(&raw)
}

fn policy_for(state: &UiState, hit: Hit) -> Policy {
    match hit {
        // In-memory navigation, sandbox-only preferences and explicit safe UI actions.
        Hit::Refresh
        | Hit::AddProvider
        | Hit::EditProvider
        | Hit::DeleteProvider
        | Hit::CancelEdit
        | Hit::Save
        | Hit::AuthSelect
        | Hit::UseSuggestedModels
        | Hit::Settings
        | Hit::SettingsClose
        | Hit::SettingsDone
        | Hit::SettingsLanguage
        | Hit::LanguageItem(_)
        | Hit::SettingsTray
        | Hit::SettingsMask
        | Hit::SettingsProxyToggle
        | Hit::SettingsProxySocks5
        | Hit::SettingsProxyHttp
        | Hit::SettingsAutoUpdate
        | Hit::SettingsSkip
        | Hit::Tools
        | Hit::ToolsClose
        | Hit::ToolsDone
        | Hit::ToolsItem(_)
        | Hit::ToolsCopyPath
        | Hit::ToolsRefresh
        | Hit::ToolsInjectOpen(_)
        | Hit::ToolsInjectOption(_, _)
        | Hit::ToolsInjectDismiss
        | Hit::ToolsInjectApply
        | Hit::ToolsInjectRestoreAll
        | Hit::ToolsInjectViewer
        | Hit::ToolsExportModeExport
        | Hit::ToolsExportModeImport
        | Hit::ToolsExportPath
        | Hit::ToolsExportPassword
        | Hit::ReaderCopyAll
        | Hit::ReaderClose
        | Hit::ModalButton(_)
        | Hit::ProviderRow(_)
        | Hit::ModelRow(_)
        | Hit::TemplateSelect
        | Hit::CatalogSearch
        | Hit::CatalogClear
        | Hit::CatalogToggleText
        | Hit::CatalogItem(_)
        | Hit::ToastClose => Policy::Allow,
        Hit::SettingsAutostart => Policy::Block("autostart"),
        Hit::SettingsUpdate => Policy::Block("update"),
        Hit::SettingsProxyTest => Policy::Block("network"),
        Hit::ToolsPrimary => Policy::Block("install"),
        Hit::ToolsExportBrowse => Policy::Block("file_dialog"),
        Hit::ToolsExportSubmit => {
            if export_target_inside_sandbox(state) {
                Policy::Allow
            } else {
                Policy::Block("outside_sandbox")
            }
        }
        Hit::FetchModels => {
            if editor_targets_loopback(state) {
                Policy::Allow
            } else {
                Policy::Block("network")
            }
        }
        Hit::ContextTest | Hit::TestResultButton => {
            if selected_provider_loopback(state) {
                Policy::Allow
            } else {
                Policy::Block("network")
            }
        }
        _ => Policy::Block("not_allowed"),
    }
}

fn find_control_enabled(controls: &[Value], id: &str) -> Option<bool> {
    controls
        .iter()
        .find(|c| c.get("id").and_then(Value::as_str) == Some(id))
        .map(|c| c.get("enabled").and_then(Value::as_bool).unwrap_or(false))
}

fn find_field_value<'a>(fields: &'a [Value], id: &str) -> Option<&'a Value> {
    fields
        .iter()
        .find(|f| f.get("id").and_then(Value::as_str) == Some(id))
}

fn apply_set_text(state: &mut UiState, target: &str, value: &str) {
    use windows_sys::Win32::UI::WindowsAndMessaging::SetWindowTextW;
    let wide = Zeroizing::new(to_wide(value));
    match target {
        "editor.field.name" => unsafe { SetWindowTextW(state.h_name, wide.as_ptr()); },
        "editor.field.base_url" => unsafe { SetWindowTextW(state.h_url, wide.as_ptr()); },
        "editor.field.models_url" => unsafe { SetWindowTextW(state.h_models_url, wide.as_ptr()); },
        "editor.field.key" => {
            // Mirror focusing the key field before typing: clears any masked existing-key
            // placeholder and switches the native edit back to accepting a fresh key.
            state.on_key_edit_focused();
            unsafe { SetWindowTextW(state.h_key, wide.as_ptr()); }
        }
        "editor.field.models" => unsafe { SetWindowTextW(state.h_models, wide.as_ptr()); },
        "editor.catalog.query" => {
            if let Some(st) = state.catalog.as_mut() {
                st.query = value.to_string();
                st.scroll = 0.0;
            }
            state.on_catalog_search_changed();
        }
        "settings.proxy.host" => {
            unsafe { SetWindowTextW(state.h_proxy_host, wide.as_ptr()) };
            state.on_proxy_control_changed(ID_PROXY_HOST);
        }
        "settings.proxy.port" => {
            unsafe { SetWindowTextW(state.h_proxy_port, wide.as_ptr()) };
            state.on_proxy_control_changed(ID_PROXY_PORT);
        }
        "settings.proxy.user" => {
            unsafe { SetWindowTextW(state.h_proxy_user, wide.as_ptr()) };
            state.on_proxy_control_changed(ID_PROXY_USER);
        }
        "settings.proxy.pass" => {
            unsafe { SetWindowTextW(state.h_proxy_pass, wide.as_ptr()) };
            state.on_proxy_control_changed(ID_PROXY_PASS);
        }
        "tools.export.path" => {
            unsafe { SetWindowTextW(state.h_export_path, wide.as_ptr()) };
            state.on_export_control_changed(ID_EXPORT_PATH);
        }
        "tools.export.password" => {
            unsafe { SetWindowTextW(state.h_export_pass, wide.as_ptr()) };
            state.on_export_control_changed(ID_EXPORT_PASS);
        }
        "tools.import.path" => {
            unsafe { SetWindowTextW(state.h_import_path, wide.as_ptr()) };
            state.on_export_control_changed(ID_IMPORT_PATH);
        }
        "tools.import.password" => {
            unsafe { SetWindowTextW(state.h_import_pass, wide.as_ptr()) };
            state.on_export_control_changed(ID_IMPORT_PASS);
        }
        _ => {}
    }
    state.invalidate();
}

fn is_known_field_id(id: &str) -> bool {
    matches!(
        id,
        "editor.field.name"
            | "editor.field.base_url"
            | "editor.field.models_url"
            | "editor.field.key"
            | "editor.field.models"
            | "editor.catalog.query"
            | "settings.proxy.host"
            | "settings.proxy.port"
            | "settings.proxy.user"
            | "settings.proxy.pass"
            | "tools.export.path"
            | "tools.export.password"
            | "tools.import.path"
            | "tools.import.password"
            | "tools.reader.text"
    )
}

/// `POST /v1/actions` dispatcher. Runs on the UI thread; every accepted action request
/// increments `seq` even when the target is unavailable or blocked.
pub(super) fn handle_action(state: &mut UiState, body: &Value) -> Result<Value, TestError> {
    let obj = object(body)?;
    require_schema(obj)?;
    let action = obj
        .get("action")
        .and_then(Value::as_str)
        .ok_or_else(TestError::bad_request)?;
    match action {
        "click" => {
            let target = obj
                .get("target")
                .and_then(Value::as_str)
                .ok_or_else(TestError::bad_request)?;
            if target.is_empty() {
                return Err(TestError::bad_request());
            }
            let seq = next_seq();
            let Some(hit) = parse_click_target(target) else {
                return Err(TestError::blocked("not_allowed"));
            };
            let controls = collect_controls(state);
            match find_control_enabled(&controls, target) {
                Some(true) => {}
                availability => {
                    // Explicitly classified dangerous controls keep their stable block
                    // reason even when the current layout does not render them (for
                    // example tools.primary on a machine where Claude Code is already
                    // installed). Unclassified controls fail as unavailable here.
                    if let Policy::Block(reason) = policy_for(state, hit) {
                        if reason != "not_allowed" {
                            return Err(TestError::blocked(reason));
                        }
                    }
                    return Err(match availability {
                        None => TestError::unavailable("missing"),
                        Some(_) => TestError::unavailable("disabled"),
                    });
                }
            }
            if let Policy::Block(reason) = policy_for(state, hit) {
                return Err(TestError::blocked(reason));
            }
            state.dispatch_hit(hit, false);
            state.invalidate();
            Ok(json!({
                "ok": true,
                "schema": 1,
                "seq": seq,
                "action": "click",
                "target": target,
            }))
        }
        "set_text" => {
            let target = obj
                .get("target")
                .and_then(Value::as_str)
                .ok_or_else(TestError::bad_request)?;
            if target.is_empty() {
                return Err(TestError::bad_request());
            }
            let value = match obj.get("value") {
                Some(Value::String(s)) => s,
                _ => return Err(TestError::invalid_value()),
            };
            if value.contains('\0') || value.encode_utf16().count() > 65536 {
                return Err(TestError::invalid_value());
            }
            let seq = next_seq();
            if !is_known_field_id(target) {
                return Err(TestError::blocked("not_allowed"));
            }
            let fields = collect_fields(state);
            let Some(field) = find_field_value(&fields, target) else {
                return Err(TestError::unavailable("missing"));
            };
            if field.get("read_only").and_then(Value::as_bool) == Some(true) {
                return Err(TestError::unavailable("read_only"));
            }
            if field.get("enabled").and_then(Value::as_bool) != Some(true) {
                return Err(TestError::unavailable("disabled"));
            }
            apply_set_text(state, target, value);
            Ok(json!({
                "ok": true,
                "schema": 1,
                "seq": seq,
                "action": "set_text",
                "target": target,
                "filled": true,
            }))
        }
        _ => Err(TestError::bad_request()),
    }
}

