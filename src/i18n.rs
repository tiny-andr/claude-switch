//! Phase 1 localization infrastructure.
//!
//! - Seven target locales: English (default / source language), Simplified Chinese,
//!   Spanish, French, German, Japanese, and Brazilian Portuguese.
//! - English and zh-CN tables are complete; the remaining five tables are empty and
//!   transparently fall back to English.
//! - Lookup is a small static `&[(&str, &str)]` scan (no external crate). Tables use
//!   stable identifier keys, never the English text itself.
//! - Simple `{name}` placeholder interpolation plus a plural helper keyed by
//!   `<base>.one` / `<base>.other` (zh-CN/ja use a single form stored under both keys).
//! - Active language lives in an [`AtomicU8`] so UI code can re-render immediately.
//! - Preferences live in `prefs.json` next to the vault (`state.dat`), never inside
//!   the vault and never exported/imported.

use std::cell::Cell;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU8, Ordering};

use serde::{Deserialize, Serialize};

// ---------------------------------------------------------------------------
// Language enum
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[repr(u8)]
pub enum Lang {
    En = 0,
    ZhCn = 1,
    Es = 2,
    Fr = 3,
    De = 4,
    Ja = 5,
    PtBr = 6,
}

impl Lang {
    pub const ALL: [Lang; 7] = [
        Lang::En,
        Lang::ZhCn,
        Lang::Es,
        Lang::Fr,
        Lang::De,
        Lang::Ja,
        Lang::PtBr,
    ];

    /// Native display name shown in the language selector and popup menu.
    pub fn native_name(self) -> &'static str {
        match self {
            Lang::En => "English",
            Lang::ZhCn => "简体中文",
            Lang::Es => "Español",
            Lang::Fr => "Français",
            Lang::De => "Deutsch",
            Lang::Ja => "日本語",
            Lang::PtBr => "Português (Brasil)",
        }
    }

    /// Short code for narrow caption layouts.
    pub fn short_code(self) -> &'static str {
        match self {
            Lang::En => "EN",
            Lang::ZhCn => "中",
            Lang::Es => "ES",
            Lang::Fr => "FR",
            Lang::De => "DE",
            Lang::Ja => "JA",
            Lang::PtBr => "PT",
        }
    }

    /// Stable code used in `prefs.json` and locale matching.
    pub fn code(self) -> &'static str {
        match self {
            Lang::En => "en",
            Lang::ZhCn => "zh-CN",
            Lang::Es => "es",
            Lang::Fr => "fr",
            Lang::De => "de",
            Lang::Ja => "ja",
            Lang::PtBr => "pt-BR",
        }
    }

    pub fn from_code(code: &str) -> Option<Lang> {
        let lower = code.trim().replace('_', "-").to_ascii_lowercase();
        match lower.as_str() {
            "en" | "en-us" | "en-gb" => Some(Lang::En),
            "zh-cn" | "zh-hans" | "zh-sg" => Some(Lang::ZhCn),
            "zh" | "zh-tw" | "zh-hk" | "zh-hant" => Some(Lang::ZhCn),
            "es" | "es-es" | "es-mx" => Some(Lang::Es),
            "fr" | "fr-fr" | "fr-ca" => Some(Lang::Fr),
            "de" | "de-de" | "de-at" | "de-ch" => Some(Lang::De),
            "ja" | "ja-jp" => Some(Lang::Ja),
            "pt-br" | "pt" | "pt-pt" => Some(Lang::PtBr),
            _ => None,
        }
    }

    pub fn index(self) -> usize {
        self as usize
    }

    /// zh-CN and ja do not distinguish singular/plural forms.
    pub fn uses_single_plural(self) -> bool {
        matches!(self, Lang::ZhCn | Lang::Ja)
    }

    /// Body font family for this locale.
    pub fn body_font(self) -> BodyFont {
        match self {
            Lang::ZhCn => BodyFont::YaHeiUi,
            Lang::Ja => BodyFont::YuGothicUi,
            Lang::En | Lang::Es | Lang::Fr | Lang::De | Lang::PtBr => BodyFont::SegoeUi,
        }
    }

    pub fn table(self) -> &'static [(&'static str, &'static str)] {
        match self {
            Lang::En => TABLE_EN,
            Lang::ZhCn => TABLE_ZH_CN,
            Lang::Es => TABLE_ES,
            Lang::Fr => TABLE_FR,
            Lang::De => TABLE_DE,
            Lang::Ja => TABLE_JA,
            Lang::PtBr => TABLE_PT_BR,
        }
    }
}

impl Default for Lang {
    fn default() -> Self {
        Lang::En
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum BodyFont {
    SegoeUi,
    YaHeiUi,
    YuGothicUi,
}

impl BodyFont {
    pub fn face_name(self) -> &'static str {
        match self {
            BodyFont::SegoeUi => "Segoe UI",
            BodyFont::YaHeiUi => "Microsoft YaHei UI",
            BodyFont::YuGothicUi => "Yu Gothic UI",
        }
    }
}

/// Pure font-family selection per locale (tested on every platform).
pub fn body_font_family(lang: Lang) -> &'static str {
    lang.body_font().face_name()
}

// ---------------------------------------------------------------------------
// Active language global
// ---------------------------------------------------------------------------

static CURRENT_LANG: AtomicU8 = AtomicU8::new(Lang::En as u8);

thread_local! {
    /// 当前线程临时的语言覆盖；只由 [`with_lang`] 的 RAII 守卫写入，不改变其他线程。
    static SCOPED_LANG: Cell<Option<Lang>> = const { Cell::new(None) };
}

struct ScopedLangRestore(Option<Lang>);

impl Drop for ScopedLangRestore {
    fn drop(&mut self) {
        SCOPED_LANG.with(|scope| scope.set(self.0));
    }
}

pub fn current_lang() -> Lang {
    if let Some(lang) = SCOPED_LANG.with(Cell::get) {
        return lang;
    }
    match CURRENT_LANG.load(Ordering::SeqCst) {
        1 => Lang::ZhCn,
        2 => Lang::Es,
        3 => Lang::Fr,
        4 => Lang::De,
        5 => Lang::Ja,
        6 => Lang::PtBr,
        _ => Lang::En,
    }
}

pub fn set_lang(lang: Lang) {
    CURRENT_LANG.store(lang as u8, Ordering::SeqCst);
}

/// 仅在当前线程、本次调用期间把活动语言覆盖为 `lang`，返回或 panic 时都会恢复。
/// 用于按显式语言渲染/测量（例如 GDI 对中英文的真实字宽检查），不会像 [`set_lang`]
/// 那样改变全进程的活动语言；界面切语言仍须调用 [`set_lang`] 触发整窗刷新。
pub fn with_lang<R>(lang: Lang, render: impl FnOnce() -> R) -> R {
    let previous = SCOPED_LANG.with(|scope| scope.replace(Some(lang)));
    let _restore = ScopedLangRestore(previous);
    render()
}

// ---------------------------------------------------------------------------
// Lookup / interpolation / plural
// ---------------------------------------------------------------------------

fn lookup_in(table: &'static [(&'static str, &'static str)], key: &str) -> Option<&'static str> {
    table
        .iter()
        .find(|(k, _)| *k == key)
        .map(|(_, value)| *value)
}

/// Look up `key` for an explicit locale; falls back to English, then to the key.
pub fn t_for(lang: Lang, key: &'static str) -> &'static str {
    lookup_in(lang.table(), key)
        .or_else(|| lookup_in(TABLE_EN, key))
        .unwrap_or(key)
}

/// Look up `key` in the active locale.
pub fn t(key: &'static str) -> &'static str {
    t_for(current_lang(), key)
}

/// Replace `{name}` placeholders in `template` with the matching argument value.
/// Unknown or malformed placeholders are left untouched. Replacement values are
/// never re-scanned, so a value containing braces is safe.
pub fn interpolate(template: &str, args: &[(&str, &str)]) -> String {
    if args.is_empty() || !template.contains('{') {
        return template.to_string();
    }
    let mut out = String::with_capacity(template.len() + 8);
    let bytes = template.as_bytes();
    let mut i = 0usize;
    while i < bytes.len() {
        if bytes[i] == b'{' {
            if let Some(rel_end) = template[i + 1..].find('}') {
                let end = i + 1 + rel_end;
                let name = &template[i + 1..end];
                if let Some((_, value)) = args.iter().find(|(k, _)| *k == name) {
                    out.push_str(value);
                    i = end + 1;
                    continue;
                }
            }
        }
        let ch = template[i..].chars().next().unwrap();
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

pub fn tf_for(lang: Lang, key: &'static str, args: &[(&str, &str)]) -> String {
    interpolate(t_for(lang, key), args)
}

/// Localized window title including the crate version.
pub fn window_title() -> String {
    format!("{} v{}", t("app.title"), env!("CARGO_PKG_VERSION"))
}

pub fn tf(key: &'static str, args: &[(&str, &str)]) -> String {
    interpolate(t(key), args)
}

/// Plural form lookup for a count. Tables store `<base>.one` and `<base>.other`;
/// zh-CN/ja always use `.other` (both entries hold the same single form there).
pub fn tn_for(lang: Lang, base: &'static str, n: usize) -> &'static str {
    let suffix = if lang.uses_single_plural() || n != 1 {
        ".other"
    } else {
        ".one"
    };
    let key = format!("{base}{suffix}");
    t_for_dynamic(lang, &key)
}

fn t_for_dynamic(lang: Lang, key: &str) -> &'static str {
    lookup_in(lang.table(), key)
        .or_else(|| lookup_in(TABLE_EN, key))
        .unwrap_or_else(|| {
            // All keys in the tables are &'static str; dynamic plural keys always exist.
            // If one is missing, fall back to the base key handed to tn() by the caller
            // only through the static key path, so a missing entry returns a stable "".
            ""
        })
}

pub fn tn(base: &'static str, n: usize) -> &'static str {
    tn_for(current_lang(), base, n)
}

/// Plural lookup + interpolation with `{n}` automatically supplied.
pub fn tnf_for(lang: Lang, base: &'static str, n: usize, args: &[(&str, &str)]) -> String {
    let template = tn_for(lang, base, n);
    let n_str = n.to_string();
    let mut all: Vec<(&str, &str)> = Vec::with_capacity(args.len() + 1);
    all.push(("n", n_str.as_str()));
    all.extend_from_slice(args);
    interpolate(template, &all)
}

pub fn tnf(base: &'static str, n: usize, args: &[(&str, &str)]) -> String {
    tnf_for(current_lang(), base, n, args)
}

// ---------------------------------------------------------------------------
// String tables
// ---------------------------------------------------------------------------

pub const TABLE_EN: &[(&str, &str)] = &[
    // Application / startup
    ("app.title", "Claude Model Switcher"),
    (
        "start.already_running",
        "Another ClaudeSwitch window or ClaudeSwitchCli command is already running. Please wait for it to finish and try again.",
    ),
    (
        "err.lock_failed",
        "Claude Model Switcher could not start:\nCould not create the application lock ({err}).",
    ),
    ("err.start_failed", "Claude Model Switcher could not start:\n{err}"),
    ("err.init_service", "Failed to initialize service: {e}"),
    ("err.create_window", "Could not create the main window"),
    // Buttons
    ("btn.refresh", "Refresh"),
    ("btn.add_provider", "Add provider"),
    ("btn.edit", "Edit"),
    ("btn.delete", "Delete"),
    ("btn.apply", "Apply selected model to Claude"),
    ("btn.apply_success", "Applied"),
    ("btn.cancel_check", "Cancel check"),
    ("btn.test_key", "Test selected key"),
    ("btn.settings", "Settings"),
    ("btn.tools", "Tools"),
    ("btn.copy", "Copy"),
    ("btn.close", "Close"),
    ("btn.undo", "Undo last switch"),
    ("btn.save_provider", "Save provider"),
    ("btn.cancel", "Cancel"),
    ("btn.copied", "Copied"),
    ("btn.copy_key", "Copy key"),
    ("btn.got_it", "Got it"),
    // Caption controls
    ("caption.autostart", "Autostart"),
    // Settings dialog
    ("settings.title", "Settings"),
    ("settings.language", "Language"),
    ("settings.language_desc", "Interface display language"),
    ("settings.autostart", "Launch at sign-in"),
    ("settings.autostart_desc", "Start automatically for this Windows user"),
    ("settings.minimize_to_tray", "Minimize to tray on start"),
    ("settings.minimize_to_tray_desc", "At sign-in, stay in the tray without opening a window"),
    ("settings.minimize_to_tray_disabled", "Turn on Launch at sign-in above to use this"),
    ("tray.open", "Show main window"),
    ("tray.tools", "Open Tools panel"),
    ("tray.exit", "Exit"),
    ("tray.no_providers", "No providers saved"),
    ("tray.no_models", "No models"),
    ("tray.checking_update", "Checking for updates…"),
    ("tray.update_busy", "An update check or download is already in progress."),
    ("tray.busy", "Another operation is in progress. Try switching again when it finishes."),
    ("tray.apply.missing", "That provider or model is no longer available."),
    ("tray.apply.failed", "Switch failed: {reason}"),
    ("tray.apply.failed_target", "Could not switch to {model}: {reason}"),
    ("tray.apply.success", "Switched to {provider} · {model}. New Claude Code sessions will use this configuration."),
    ("tray.apply.already", "Claude Code is already using {provider} · {model}."),
    ("tray.tools.edit_busy", "Save or cancel the provider you are editing before opening Tools."),
    ("settings.mask_keys", "Mask keys"),
    ("settings.mask_keys_desc", "Hide keys on screen; Copy still copies the full value"),
    ("settings.proxy.title", "Use proxy"),
    ("settings.proxy.desc", "For key checks, model lists, and update checks"),
    ("settings.proxy.socks5", "SOCKS5"),
    ("settings.proxy.http", "HTTP / HTTPS"),
    ("settings.proxy.host", "Proxy address"),
    ("settings.proxy.port", "Port"),
    ("settings.proxy.username", "Username (optional)"),
    ("settings.proxy.password", "Password (optional)"),
    ("settings.proxy.test", "Test proxy"),
    ("settings.proxy.testing", "Testing…"),
    ("settings.proxy.reachable", "Connected via proxy · HTTP {status} · {ms} ms"),
    ("settings.proxy.auth_failed", "Proxy authentication failed. Check the username and password."),
    ("settings.proxy.timeout", "Proxy test timed out. Check the address and port."),
    ("settings.proxy.unreachable", "Could not reach the proxy. Check that it is running and the address and port are correct."),
    ("settings.proxy.failed", "Proxy test failed. Check the proxy settings and network."),
    ("settings.proxy.error.host_empty", "Enter a proxy address."),
    ("settings.proxy.error.host_invalid", "Enter a valid proxy host name or IPv4 address."),
    ("settings.proxy.error.port", "Port must be between 1 and 65535."),
    ("settings.proxy.error.credentials_partial", "Enter both username and password, or leave both blank."),
    ("settings.proxy.error.credentials_invalid", "The proxy username or password contains unsupported characters."),
    ("settings.proxy.error.credentials_long", "Username and password can each be at most 255 bytes."),
    ("settings.proxy.save_failed", "Could not save proxy settings."),
    ("settings.proxy.load_failed", "Could not load saved proxy settings. Local defaults are in use."),
    ("settings.proxy.cancelled", "Proxy test cancelled."),
    ("settings.update.proxy_auth", "Proxy authentication failed. Check the proxy username and password."),
    ("settings.update.proxy_invalid", "Proxy settings are invalid. Test the proxy in Settings."),
    ("settings.check_updates", "Check for updates"),
    ("settings.checking_updates", "Checking…"),
    ("settings.version", "Version {version}"),
    ("settings.update.available", "v{version} is available"),
    ("settings.update.current", "You're up to date ({version})"),
    ("settings.update.failed", "Couldn't check for updates"),
    ("settings.update.network", "Could not reach GitHub. Check your connection and try again."),
    ("settings.update.timeout", "GitHub did not respond in time. Try again."),
    ("settings.update.rate_limited", "GitHub's request limit was reached. Try again later."),
    ("settings.update.http", "GitHub returned HTTP {status}."),
    ("settings.update.invalid", "GitHub returned an unexpected response."),
    ("settings.update.too_large", "GitHub's response was too large."),
    ("settings.update.cancelled", "Update check cancelled."),
    ("settings.update.available_size", "v{version} is available · {size} MB"),
    ("settings.update.install", "Download & install"),
    ("settings.update.downloading", "Downloading… {percent}%"),
    ("settings.update.restarting", "Verified. Restarting to finish the update…"),
    ("settings.update.auto_check", "Check at startup"),
    ("settings.update.skip", "Skip this version"),
    ("settings.update.unskip", "Offer again"),
    ("settings.update.skipped", "Skipped v{version}. You can still check manually."),
    ("settings.update.not_installable", "v{version} is available, but this release has no installable Windows x64 package."),
    ("settings.update.auto_notice", "New version v{version} is available. Open Settings to upgrade."),
    ("settings.update.download.network", "Could not reach the update server. Check your connection and try again."),
    ("settings.update.download.timeout", "The update download timed out. Try again."),
    ("settings.update.download.http", "The update download returned HTTP {status}."),
    ("settings.update.download.corrupt", "The downloaded update failed SHA-256 verification and was discarded. Nothing was installed."),
    ("settings.update.download.size", "The downloaded update size did not match the manifest and was discarded. Nothing was installed."),
    ("settings.update.download.invalid", "The update package is invalid or cannot be installed. Nothing was installed."),
    ("settings.update.download.io", "Could not save the update. Check free disk space and folder permissions."),
    ("settings.update.download.cancelled", "Update download cancelled."),
    ("settings.update.download.start_failed", "Could not start the updater. Try again."),
    ("settings.update.helper_failed", "The update could not be installed. The previous version was kept; ClaudeSwitch will try to reopen it. If it does not appear, start it again."),
    ("settings.update.restart_failed", "The update was installed, but ClaudeSwitch could not restart. Start it again to use the new version."),
    ("settings.done", "Done"),

    // Tools panel — official Claude Code installer / local status / latest update hint.
    ("tools.title", "Tools"),
    ("tools.name", "Claude Code Installer"),
    ("tools.tagline", "Install, check, and locate the local Claude Code CLI"),
    ("tools.rail.title", "Local tools"),
    ("tools.item.installed", "Installed · {version}"),
    ("tools.status.scanning", "Checking…"),
    ("tools.status.unsupported", "Unsupported"),
    ("tools.status.not_installed", "Not installed"),
    ("tools.status.installing", "Installing…"),
    ("tools.status.installed", "Installed"),
    ("tools.status.just_installed", "Installed"),
    ("tools.status.failed", "Not completed"),
    ("tools.status.broken", "Unavailable"),
    ("tools.scanning.body", "Looking for an existing Claude Code installation and its executable."),
    ("tools.unsupported.body", "Installing and checking Claude Code is available on Windows only."),
    ("tools.not_installed.body", "Install the official native version for this Windows user. No Node.js or administrator rights are needed."),
    ("tools.not_installed.info_source", "Source: Anthropic's official installer · latest channel"),
    ("tools.not_installed.info_location", "Installs to %USERPROFILE%\\.local\\bin and adds it to your user PATH if needed."),
    ("tools.install.button", "Install Claude Code"),
    ("tools.retry.button", "Retry installation"),
    ("tools.repair.button", "Repair installation"),
    ("tools.path.add", "Add to PATH"),
    ("tools.done", "Done"),
    ("tools.close", "Close"),
    ("tools.installing.title", "Running Anthropic's official installer…"),
    ("tools.installing.body", "Downloading and verifying may take several minutes and may show no output. Keep this window open."),
    ("tools.installing.no_cancel", "Installation cannot be cancelled once it starts."),
    ("tools.version.label", "Installed version"),
    ("tools.source_label", "Source: {source}"),
    ("tools.source.native", "official native install"),
    ("tools.source.npm", "npm installation"),
    ("tools.source.other", "other installation"),
    ("tools.path.label", "Binary path"),
    ("tools.path.copy", "Copy path"),
    ("tools.path.copied", "Copied"),
    ("tools.note.install_complete_path", "Installation complete. Open a new terminal to use claude."),
    ("tools.note.install_complete", "Installation complete. Claude Code is ready in your terminal."),
    ("tools.note.path_missing", "Installed, but the bin directory is not on your user PATH. New terminals may not find claude."),
    ("tools.note.multiple", "Multiple Claude Code installations were found. This is the one your PATH uses first."),
    ("tools.update.label", "Version updates"),
    ("tools.update.checking", "Checking for updates…"),
    ("tools.update.current", "Up to date"),
    ("tools.update.available", "Update available: v{version}"),
    ("tools.update.unknown", "Unable to check for updates"),
    ("tools.update.detail.checking", "Official latest channel"),
    ("tools.update.detail.up_to_date", "Official latest channel: {version}"),
    ("tools.update.detail.available", "Installed {version} · notification only, no update is performed"),
    ("tools.update.reason.timeout", "The official service did not respond in time. Try again later."),
    ("tools.update.reason.network", "Could not reach the official service. Check your network or proxy."),
    ("tools.update.reason.http", "The official service returned HTTP {status}. Try again later."),
    ("tools.update.reason.invalid", "The official service returned an unrecognized version."),
    ("tools.update.reason.other", "The update check did not complete. Try again later."),
    ("tools.update.recheck", "Recheck"),
    ("tools.error.existing_unusable", "A Claude Code installation was found but could not run. Nothing was installed or overwritten."),
    ("tools.error.powershell_missing", "Windows PowerShell 5.1 is required to run the official installer, but it was not found."),
    ("tools.error.launch_failed", "Could not start the official installer. Check whether system policy or security software blocks PowerShell, then retry."),
    ("tools.error.installer_failed", "The official installer did not finish successfully (exit code {code}). Check your network or proxy, then retry."),
    ("tools.error.installer_failed_unknown", "The official installer did not finish successfully. Check your network or proxy, then retry."),
    ("tools.error.path_update", "Claude Code was installed, but its bin directory could not be added to your user PATH. Check permissions on your user environment and retry."),
    ("tools.error.verify", "The installer finished, but a working Claude Code binary could not be verified. Security software may still be scanning it; wait a moment and retry."),
    ("tools.error.scan_failed", "Could not read the local Claude Code status. Close and reopen Tools to try again."),
    ("tools.error.broken", "Claude Code was found on this computer, but it could not be started successfully. Nothing was changed; fix or remove that installation, then check again."),
    ("tools.error.broken_native", "The official native installation was found but could not be started. Retry to repair it with Anthropic's installer."),
    // Settings injector (closed presets) and read-only settings viewer
    ("tools.inject.name", "Claude Config Injector"),
    ("tools.inject.tagline", "Reversible presets for Claude Code settings.json"),
    ("tools.inject.summary.active", "Managed · {count}"),
    ("tools.inject.summary.idle", "Not injected"),
    ("tools.inject.summary.error", "Unreadable"),
    ("inject.field.compact", "Auto-compact window"),
    ("inject.field.artifact", "Artifacts publishing"),
    ("inject.field.mode", "Default permission mode"),
    ("inject.field.traffic", "Nonessential traffic"),
    ("inject.option.none", "Do not inject"),
    ("inject.option.none_mode", "Do not inject (follow Claude)"),
    ("inject.option.restore", "Restore pre-injection value"),
    ("inject.value.200000", "200K · \"200000\""),
    ("inject.value.400000", "400K · \"400000\""),
    ("inject.value.600000", "600K · \"600000\""),
    ("inject.value.800000", "800K · \"800000\""),
    ("inject.value.1000000", "1M · \"1000000\""),
    ("inject.value.artifact1", "Disable Artifacts · \"1\""),
    ("inject.value.traffic1", "Disable nonessential traffic · \"1\""),
    ("inject.value.default", "\"default\" · Standard prompts"),
    ("inject.value.acceptedits", "\"acceptEdits\" · Accept edits"),
    ("inject.value.plan", "\"plan\" · Plan mode"),
    ("inject.value.auto", "\"auto\" · Auto mode"),
    ("inject.value.dontask", "\"dontAsk\" · Don't ask"),
    ("inject.value.bypasspermissions", "\"bypassPermissions\" · Full access (high risk)"),
    ("inject.status.injected_absent", "Injected · before: not set"),
    ("inject.status.injected_before", "Injected · before: {value}"),
    ("inject.status.adopted", "Managed · current equals saved original: {value}"),
    ("inject.status.conflict", "Changed externally · was {value}"),
    ("inject.status.external", "On disk: {value} · external"),
    ("inject.status.unsupported", "Existing value is not a string"),
    ("inject.status.absent.compact", "Not set · automatic"),
    ("inject.status.absent.artifact", "Not set · default behavior"),
    ("inject.status.absent.mode", "Not set · follows Claude"),
    ("inject.status.absent.traffic", "Not set · normal operation"),
    ("inject.hint.scope", "Only these four fields are written; everything else stays untouched. Start a new Claude Code session to apply."),
    ("inject.warn.bypass", "bypassPermissions skips most permission prompts and safety checks. Use it only when you accept that risk; the original value can be restored here."),
    ("inject.warn.takeover", "Applying will replace a value already present in settings.json. The original is saved first and can be restored."),
    ("inject.warn.conflict", "A managed field was changed externally. Nothing is overwritten automatically; review it first, then restore or choose again."),
    ("inject.warn.pending", "A previous write is still awaiting verification. Injecting and restoring are disabled until it is resolved; restart the app to recheck."),
    ("inject.error.session_busy", "Claude Code is replying or running a task (PID {pids}). Nothing was written; wait until it finishes, then apply or restore again."),
    ("inject.error.session_unknown", "Could not confirm that Claude Code sessions are idle, so nothing was written. Wait a moment and retry; if it still fails, close any Claude sessions you do not need."),
    ("inject.notice.applied", "Applied {count} change(s). Start a new Claude Code session to use them."),
    ("inject.notice.adopted", "Managed. The file already has this value, so it was not rewritten; restoring will return this field to its pre-injection value."),
    ("inject.notice.recorded", "Injector records updated. settings.json did not need to be rewritten."),
    ("inject.notice.restored", "Restored the pre-injection values. Start a new Claude Code session to use them."),
    ("inject.notice.released", "Ownership released. settings.json already matched the saved pre-injection value and did not need to be rewritten."),
    ("inject.confirm.title", "Apply these injector settings?"),
    ("inject.confirm.button", "Apply anyway"),
    ("inject.action.apply", "Apply changes"),
    ("inject.action.restore", "Restore all"),
    ("inject.action.viewer", "View settings.json"),
    ("reader.warning", "Read-only raw file, unmasked · Drag to select; Ctrl+C copies selection · May contain API keys; cannot edit."),
    ("reader.copy", "Copy all"),
    ("reader.copied", "Copied"),
    ("reader.empty", "(empty file)"),
    ("reader.copy_failed", "Could not copy to the clipboard. Another app may be using it; try again."),
    ("reader.meta", "{lines} lines · {bytes} bytes · shown as-is"),
    ("reader.scroll_hint", "Scroll to read · Esc closes"),
    // Model-config transfer tool: export to / import from ZIP (optional AES-256 password) or JSON
    ("tools.export.name", "Config Import & Export"),
    ("tools.export.tagline", "Import from or export to a ZIP archive"),
    ("export.mode.export", "Export"),
    ("export.mode.import", "Import"),
    ("import.summary.ready", "Ready to import"),
    ("import.summary.busy", "Importing…"),
    ("import.summary.success", "Imported"),
    ("import.summary.failed", "Import failed"),
    ("import.field.path", "Import file"),
    ("import.field.password_hint", "Required for encrypted ZIPs · leave blank for plain files"),
    ("import.notice.pick", "Choose an exported ZIP archive or providers.json. Encrypted ZIPs also need the password used at export."),
    ("import.notice.ready", "New providers are added to your library. Identical entries are skipped; same-name entries with a different key are kept under a numbered name."),
    ("import.notice.busy", "Reading and checking the file. Nothing is saved until every entry is valid."),
    ("import.action.import", "Import"),
    ("import.action.importing", "Importing…"),
    ("import.dialog.title", "Choose a file to import"),
    ("import.dialog.filter", "Config archives (*.zip; *.json)"),
    ("import.success.encrypted", "Imported {imported}, skipped {skipped}, renamed {renamed}. The encrypted archive was decrypted into your provider vault."),
    ("import.success.plain_zip", "Imported {imported}, skipped {skipped}, renamed {renamed}. The source ZIP was not encrypted."),
    ("import.success.json", "Imported {imported}, skipped {skipped}, renamed {renamed}. The source was plaintext JSON."),
    ("import.error.empty_path", "Choose a ZIP archive or providers.json to import."),
    ("import.error.invalid_path", "That import path is not valid."),
    ("import.error.not_found", "The file was not found. Check the path and try again."),
    ("import.error.not_file", "Choose a file, not a folder."),
    ("import.error.permission", "Cannot read this file. Check its permissions or whether another program has it locked."),
    ("import.error.too_large", "This file is too large to import. The limit is 16 MB."),
    ("import.error.read", "Could not read the file. Nothing was imported."),
    ("import.error.invalid_json", "This is not a valid providers.json export (schema 1). Nothing was imported."),
    ("import.error.schema", "Unsupported export schema version {found}. Only version 1 is accepted."),
    ("import.error.invalid_provider", "Provider entry {position} is invalid. Nothing was imported."),
    ("import.error.invalid_default", "Provider entry {position} has an invalid default model. Nothing was imported."),
    ("import.error.default_not_listed", "Provider entry {position} names a default model that is not in its model list. Nothing was imported."),
    ("import.error.not_saved", "Could not merge the imported providers into the local vault. Nothing was imported."),
    ("import.error.password_required", "This archive is encrypted. Enter its ZIP password."),
    ("import.error.wrong_password", "The password is incorrect, or the encrypted archive is damaged. Nothing was imported."),
    ("import.error.unsupported_archive", "This archive uses an unsupported compression or encryption method."),
    ("import.error.invalid_archive", "This is not a valid export ZIP. It must contain exactly one providers.json. Nothing was imported."),
    ("import.error.vault", "Could not save to the local provider vault. Nothing was imported."),
    ("export.summary.providers", "Providers · {count}"),
    ("export.summary.empty", "Nothing to export"),
    ("export.summary.busy", "Exporting…"),
    ("export.summary.success", "Exported"),
    ("export.summary.failed", "Export failed"),
    ("export.summary.confirm", "Overwrite?"),
    ("export.field.path", "Export path"),
    ("export.field.password", "ZIP password"),
    ("export.field.password_hint", "Optional · leave blank for no encryption"),
    ("export.notice.no_providers", "There are no saved providers to export yet. Add a provider first."),
    ("export.notice.busy", "Creating the archive…"),
    ("export.notice.unencrypted", "API keys inside the archive stay in plaintext unless you set a password."),
    ("export.notice.encrypted", "The archive will be encrypted with AES-256. The password is never saved."),
    ("export.confirm.overwrite", "{name} already exists. Click again to overwrite it."),
    ("export.action.browse", "Browse…"),
    ("export.dialog.title", "Choose export location"),
    ("export.dialog.filter", "ZIP archive (*.zip)"),
    ("export.action.export", "Export"),
    ("export.action.overwrite", "Overwrite and export"),
    ("export.action.exporting", "Exporting…"),
    ("export.success.encrypted", "Exported {count} provider(s) to {name}. The archive is AES-256 encrypted."),
    ("export.success.plain", "Exported {count} provider(s) to {name}. The archive is not encrypted."),
    ("export.error.empty_path", "Enter an export path."),
    ("export.error.invalid_path", "That export path is not valid. Enter a file path with a file name."),
    ("export.error.exists", "{name} already exists. Change the path or confirm overwrite."),
    ("export.error.permission", "Cannot write there. Check the folder permissions, or choose another location."),
    ("export.error.create_dir", "Could not create the export folder. Check the path and try again."),
    ("export.error.write", "Could not write the archive. Make sure the file is not open elsewhere and the disk has free space, then retry."),
    ("export.error.encode", "Could not prepare the export. No file was written."),
    ("export.error.archive", "Could not build the archive. No file was written; please retry."),
    // Connection test context menu and raw response dialog
    ("menu.test_model", "Test selected model"),
    ("test.title.running", "Testing connection…"),
    ("test.title", "Connection test"),
    ("test.subtitle", "Raw response from the provider"),
    ("test.waiting", "Waiting for the provider to respond…"),
    ("test.cancelling", "Cancelling…"),
    ("test.http_status", "HTTP {status} · {elapsed} ms"),
    ("test.no_http", "No HTTP response · {elapsed} ms"),
    ("test.raw_label", "Response body (raw)"),
    ("test.raw_empty", "(empty response body)"),
    ("test.raw_truncated", "Response body shortened for display."),
    ("test.scroll_hint", "Scroll for more"),
    // Common tags / values / fields
    // Fetched model catalog
    ("catalog.search_placeholder", "Search models…"),
    ("catalog.edit_text", "Edit as text"),
    ("catalog.show_list", "Back to list"),
    ("catalog.deselect_all", "Deselect all"),
    ("catalog.selection_count", "{selected} of {total} selected"),
    ("catalog.group.other", "Other models"),
    ("catalog.group.manual", "Added manually"),
    ("catalog.no_matches", "No models match “{query}”"),
    ("catalog.expand", "Expand group"),
    ("catalog.collapse", "Collapse group"),
    ("tag.read_only", "Read-only"),
    ("value.unset", "Not set"),
    ("field.base_url", "Base URL"),
    ("field.api_key", "API Key"),
    ("field.auth_mode", "Authentication"),
    ("field.messages_endpoint", "Messages endpoint"),
    ("field.model_count", "Models"),
    ("field.models_url", "Models URL"),
    ("list.separator", ", "),
    ("list.semicolon_separator", "; "),
    // Hero
    ("hero.current_config", "Current Claude config"),
    ("hero.auth_key", "Auth key"),
    ("hero.optional_slots", "Optional slots"),
    ("hero.optional_slots_hint", "Replaced when set"),
    ("hero.auth_token_only", "ANTHROPIC_AUTH_TOKEN = {token}"),
    ("hero.auth_api_key_only", "ANTHROPIC_API_KEY = {key}"),
    (
        "hero.auth_both_ambiguous",
        "ANTHROPIC_AUTH_TOKEN = {token}; ANTHROPIC_API_KEY = {key} (both set, ambiguous)",
    ),
    (
        "hero.slots_summary_header",
        "Optional slots (replaced only when set):",
    ),
    (
        "hero.warning.pending",
        "An unfinished switch record exists: switching and undo are paused. Check your Claude configuration first.",
    ),
    (
        "hero.warning.read_failed",
        "Failed to read Claude configuration: {err}",
    ),
    (
        "hero.warning.no_config",
        "No Claude configuration detected yet. Complete Claude setup first; provider management is unaffected.",
    ),
    (
        "hero.warning.invalid_config",
        "No usable configuration detected: required fields are missing or malformed. Check your Claude configuration.",
    ),
    // Status lines
    ("status.guard_idle", "Session idle · safe to switch"),
    ("status.guard_busy", "Session busy · read-only"),
    ("status.guard_unknown", "Status uncertain · read-only"),
    ("status.check_cancelling", "Key check: cancelling…"),
    (
        "status.check_running",
        "Key check: running… (sending hi, 15s timeout) — {provider} / {model}",
    ),
    ("status.check_prefix", "Key check: "),
    (
        "status.check_prev_prefix",
        "Last check (not current selection): ",
    ),
    ("status.check_result", "{summary} ({provider} / {model})"),
    (
        "status.check_idle",
        "Key check: not run yet.",
    ),
    (
        "status.last_switch",
        "Last switch: {provider} / {model} ({time})",
    ),
    (
        "status.last_switch_none",
        "Last switch: none",
    ),
    (
        "status.guard_idle_no_process",
        "Claude sessions: none running · safe to switch",
    ),
    (
        "status.guard_idle_sessions.one",
        "Claude sessions: idle ({n} not replying, PID {pids}) · safe to switch or undo.",
    ),
    (
        "status.guard_idle_sessions.other",
        "Claude sessions: idle ({n} not replying, PID {pids}) · safe to switch or undo.",
    ),
    (
        "status.guard_busy_sessions",
        "Claude sessions: busy (PID {pids}) · finish or interrupt the reply before switching or undoing.",
    ),
    (
        "status.guard_unknown_process",
        "Process or session status is unreliable",
    ),
    (
        "status.guard_unknown_detail",
        "Claude sessions: idle unconfirmed ({detail}) · switching and undo blocked.",
    ),
    // Main page
    ("main.title", "Providers & Models"),
    ("main.providers_header", "Providers"),
    ("main.providers_count.one", "{n} provider"),
    ("main.providers_count.other", "{n} providers"),
    ("main.empty_providers_title", "No providers yet"),
    (
        "main.empty_providers_body",
        "Click \"Add provider\"\nto create your first provider.",
    ),
    ("main.models_header", "Models"),
    ("main.models_count.one", "{n} model"),
    ("main.models_count.other", "{n} models"),
    ("main.models_empty_wait_title", "Select a provider"),
    (
        "main.models_empty_wait_body",
        "The model list updates with the selected provider.",
    ),
    ("main.models_empty_title", "No models yet"),
    (
        "main.models_empty_body",
        "Click \"Edit\" to enter model IDs manually or fetch them.",
    ),
    ("main.details_title", "Connection profile"),
    ("main.details_empty_title", "No provider selected"),
    (
        "main.details_empty_body",
        "Click \"Add provider\" to get started.",
    ),
    ("details.provider_id", "Provider ID · {id}"),
    ("details.openai_compatible", "OpenAI-compatible"),
    (
        "details.models_url_unset",
        "Not set (uses main Base URL's /v1/models)",
    ),
    (
        "details.models_url_compat",
        "{url}/models (OpenAI-compatible)",
    ),
    (
        "details.summary_template",
        "Provider ID: {id}\r\nName: {name}\r\nBase URL: {base_url}\r\nModels URL: {models_url}\r\nAuth mode: {auth}\r\nAPI Key: {key}\r\nModels: {count}\r\nMessages endpoint: {messages}",
    ),
    // Provider rows
    ("provider.current_badge", "Current"),
    ("provider.models_count.one", "{n} model"),
    ("provider.models_count.other", "{n} models"),
    // Editor
    ("editor.eyebrow", "Providers & Models"),
    ("editor.eyebrow_pill", "Edit details"),
    ("editor.section1.title", "Connection"),
    ("editor.section2.title", "Credentials"),
    ("editor.section3.title", "Model catalog"),
    ("editor.label.name", "Provider name"),
    (
        "editor.label.models_url",
        "Models URL (OpenAI-compatible, optional)",
    ),
    (
        "editor.label.models",
        "Model IDs (one per line; first is default)",
    ),
    ("auth.bearer", "Bearer auth (AUTH_TOKEN)"),
    ("auth.api_key", "API Key auth (x-api-key)"),
    (
        "editor.url.hint",
        "Do not end with /v1; Claude Code appends /v1/messages.",
    ),
    (
        "editor.models_url.hint",
        "Base URL or full /v1/models URL; only used here to fetch models, never written to Claude config.",
    ),
    (
        "editor.note",
        "Saves to this tool's provider library only — Claude config is unchanged.",
    ),
    (
        "editor.fetch_caption_default",
        "Reads at most 1 MiB per response and waits up to 15 seconds.",
    ),
    (
        "editor.fetch_caption_custom",
        "Custom models URL: requests /models under it.",
    ),
    (
        "editor.fetch_caption.editing",
        "Uses main Base URL: {token}/v1/models (up to 20 pages).",
    ),
    (
        "editor.fetch_caption.new",
        "If empty, requests {token}/v1/models.",
    ),
    (
        "editor.key_hint.new",
        "Required · input is masked.",
    ),
    (
        "editor.key_hint.existing",
        "Leave blank to keep the existing key",
    ),
    ("editor.title.new", "Add provider"),
    ("editor.title.edit", "Edit provider: {name}"),
    ("editor.unsaved_provider", "(unsaved provider)"),
    (
        "editor.error.key_required",
        "API Key / Token is required. Please enter a key.",
    ),
    ("ph.name", "e.g. Main workspace"),
    ("ph.url", "https://api.example.com/anthropic"),
    (
        "ph.models",
        "claude-opus-5-5\r\nclaude-sonnet-5-5\r\nclaude-haiku-5-5",
    ),
    ("editor.fetch_cancelling", "Cancelling…"),
    ("editor.fetch_cancel", "Cancel fetch"),
    ("editor.fetch_models", "Fetch models"),
    (
        "editor.fetch_missing_provider",
        "Could not fetch: this provider no longer exists.",
    ),
    ("editor.fetch_failed_reason", "Could not fetch: {reason}"),
    (
        "editor.fetch_thread_panicked",
        "The fetch thread terminated unexpectedly. Please retry.",
    ),
    (
        "editor.fetch_running",
        "Fetching models… up to 15 s. Inputs and Save are locked.",
    ),
    (
        "editor.fetch_spawn_failed",
        "Could not start fetch thread: {e}",
    ),
    (
        "editor.fetch_success",
        "{summary}",
    ),
    (
        "editor.fetch_empty",
        "{summary} Models unchanged. Retry later or enter them manually.",
    ),
    (
        "editor.fetch_cancelled",
        "{summary} Models unchanged.",
    ),
    (
        "editor.fetch_failed",
        "{summary} Models unchanged. Adjust and retry, or edit manually.",
    ),
    ("editor.template.placeholder", "Start from a template…"),
    ("editor.template.group.vendor", "MODEL PROVIDERS"),
    ("editor.template.group.plan", "CODING & TOKEN PLANS"),
    ("editor.template.group.gateway", "CLOUD & GATEWAYS"),
    ("editor.use_suggested_models", "Use {n} suggested models"),
    (
        "editor.suggested_applied",
        "Filled {n} suggested models.",
    ),
    (
        "editor.fetch_success_filtered",
        "{summary} Kept {kept}/{total} models confirmed for Anthropic Messages.",
    ),
    (
        "editor.fetch_no_confirmed",
        "{summary} This template confirms 0 of {total} models for Anthropic Messages. Models unchanged; use suggested or edit manually.",
    ),
    ("modal.template_overwrite.title", "Use the “{name}” template?"),
    (
        "modal.template_overwrite.message",
        "This form already has information. Applying the template will replace the provider name, Base URL, authentication mode and models URL, and clear the API Key, model list and fetch status.\n\nSaved providers are not changed.",
    ),
    ("btn.use_template", "Use template"),
    (
        "editor.save_missing_provider",
        "Save failed: this provider no longer exists.",
    ),
    ("editor.save_failed", "Save failed: {e}"),
    // Toasts / modals
    ("toast.provider_saved", "Provider saved: {name}"),
    ("modal.save_failed.title", "Unable to save provider"),
    (
        "toast.select_provider_model",
        "Select a provider and model first.",
    ),
    (
        "toast.select_model_for_check",
        "Select a model to test first.",
    ),
    ("toast.provider_missing", "The selected provider does not exist."),
    (
        "editor.check_thread_panicked",
        "The check thread terminated unexpectedly. Please retry.",
    ),
    (
        "toast.check_spawn_failed",
        "Could not start check thread: {e}",
    ),
    ("toast.check_cancelled", "Key check cancelled."),
    (
        "toast.key_usable",
        "Key usable: {provider} / {model} responded normally.",
    ),
    (
        "toast.select_model_for_apply",
        "Select a model to apply first.",
    ),
    (
        "err.open_store",
        "Could not open local configuration storage: {err}",
    ),
    (
        "err.apply_aborted",
        "The apply process terminated unexpectedly. Please retry.",
    ),
    (
        "err.apply_spawn_failed",
        "Could not start apply task, please retry: {e}",
    ),
    ("err.apply_failed_generic", "Apply failed"),
    (
        "toast.undo_success",
        "Undid last switch ({provider} / {model}); previous config restored. Start a new Claude session.",
    ),
    ("modal.undo_failed", "Undo failed: {e}"),
    ("modal.undo_failed_title", "Unable to undo last switch"),
    ("modal.apply_failed.title", "Failed to apply configuration"),
    (
        "modal.apply_failed.session_busy",
        "No configuration was written. Interrupt the active Claude session or wait for its reply to finish, then retry.",
    ),
    ("modal.delete.title", "Delete provider?"),
    (
        "modal.delete.message.one",
        "\"{name}\" and its {n} model configuration will be removed and cannot be recovered.\n\nOnly this tool's encrypted provider library changes; Claude configuration is not touched.",
    ),
    (
        "modal.delete.message.other",
        "\"{name}\" and its {n} model configurations will be removed and cannot be recovered.\n\nOnly this tool's encrypted provider library changes; Claude configuration is not touched.",
    ),
    (
        "toast.refreshed",
        "Refreshed.",
    ),
    (
        "toast.copy_missing_provider",
        "Copy failed: this provider no longer exists.",
    ),
    (
        "toast.copy_failed_clipboard",
        "Copy failed: cannot access the clipboard.",
    ),
    ("toast.copy_failed", "Copy failed: {reason}"),
    ("toast.provider_deleted", "Provider deleted: {name}"),
    ("modal.delete_failed.title", "Failed to delete provider"),
    ("modal.delete_failed", "Delete failed: {e}"),
    // Autostart toggle (Windows logon)
    ("toast.autostart_on", "Autostart enabled."),
    (
        "toast.autostart_off",
        "Autostart disabled. The startup entry has been removed.",
    ),
    ("toast.autostart_failed", "Could not update autostart: {err}"),
    // Summary helpers
    (
        "summary.pending",
        "⚠ An unfinished switch record exists; switching and undo are paused. Check Claude configuration first.\n",
    ),
    (
        "summary.config_missing",
        "Claude configuration file not found",
    ),
    (
        "summary.config_incomplete",
        "Required fields are missing or the structure is incomplete",
    ),
    ("summary.base_url", "Base URL: {value}"),
    ("summary.auth_key", "Auth key: {value}"),
    ("summary.primary_model", "Primary model: {value}"),
    (
        "summary.invalid_config",
        "No usable configuration detected: {reason}",
    ),
];

pub const TABLE_ZH_CN: &[(&str, &str)] = &[
    // Application / startup
    ("app.title", "Claude 模型切换器"),
    (
        "start.already_running",
        "另一个 ClaudeSwitch 窗口或 ClaudeSwitchCli 命令正在运行，请等待其完成后重试。",
    ),
    (
        "err.lock_failed",
        "Claude 模型切换器无法启动：\n无法创建程序运行锁（{err}）",
    ),
    ("err.start_failed", "Claude 模型切换器无法启动：\n{err}"),
    ("err.init_service", "初始化服务失败：{e}"),
    ("err.create_window", "无法创建主窗口"),
    // Buttons
    ("btn.refresh", "刷新"),
    ("btn.add_provider", "新增供应商"),
    ("btn.edit", "编辑"),
    ("btn.delete", "删除"),
    ("btn.apply", "应用所选模型到 Claude"),
    ("btn.apply_success", "应用成功"),
    ("btn.cancel_check", "取消检测"),
    ("btn.test_key", "测试所选 Key"),
    ("btn.settings", "设置"),
    ("btn.tools", "工具"),
    ("btn.copy", "复制"),
    ("btn.close", "关闭"),
    ("btn.undo", "撤销上次切换"),
    ("btn.save_provider", "保存供应商"),
    ("btn.cancel", "取消"),
    ("btn.copied", "已复制"),
    ("btn.copy_key", "复制 Key"),
    ("btn.got_it", "知道了"),
    // Caption controls
    ("caption.autostart", "开机自启"),
    // Settings dialog
    ("settings.title", "设置"),
    ("settings.language", "语言"),
    ("settings.language_desc", "界面显示语言"),
    ("settings.autostart", "登录时自动启动"),
    ("settings.autostart_desc", "登录 Windows 后自动启动本程序"),
    ("settings.minimize_to_tray", "启动时候立刻缩小到托盘"),
    ("settings.minimize_to_tray_desc", "随系统登录自启时直接在托盘运行，不弹出主窗口"),
    ("settings.minimize_to_tray_disabled", "先开启上方的「登录时自动启动」"),
    ("tray.open", "显示主界面"),
    ("tray.tools", "进入工具面板"),
    ("tray.exit", "退出"),
    ("tray.no_providers", "暂无已保存的供应商"),
    ("tray.no_models", "没有可用模型"),
    ("tray.checking_update", "正在检查更新…"),
    ("tray.update_busy", "正在检查或下载更新，请稍候。"),
    ("tray.busy", "正在执行其他操作，请稍候再切换。"),
    ("tray.apply.missing", "所选供应商或模型已不存在。"),
    ("tray.apply.failed", "切换失败：{reason}"),
    ("tray.apply.failed_target", "无法切换到 {model}：{reason}"),
    ("tray.apply.success", "已切换到 {provider} · {model}，新开的 Claude Code 会话生效。"),
    ("tray.apply.already", "当前已经在用 {provider} · {model}。"),
    ("tray.tools.edit_busy", "请先保存或取消正在编辑的供应商，再打开工具面板。"),
    ("settings.mask_keys", "隐藏密钥"),
    ("settings.mask_keys_desc", "在界面上打码；复制仍取得完整内容"),
    ("settings.proxy.title", "使用代理"),
    ("settings.proxy.desc", "用于 Key 检测、模型列表与更新检查"),
    ("settings.proxy.socks5", "SOCKS5"),
    ("settings.proxy.http", "HTTP / HTTPS"),
    ("settings.proxy.host", "代理地址"),
    ("settings.proxy.port", "端口"),
    ("settings.proxy.username", "用户名（可选）"),
    ("settings.proxy.password", "密码（可选）"),
    ("settings.proxy.test", "测试代理"),
    ("settings.proxy.testing", "正在测试…"),
    ("settings.proxy.reachable", "代理连接成功 · HTTP {status} · {ms} ms"),
    ("settings.proxy.auth_failed", "代理认证失败，请检查用户名和密码。"),
    ("settings.proxy.timeout", "代理测试超时，请检查代理地址和端口。"),
    ("settings.proxy.unreachable", "无法连接代理，请检查代理是否已启动、地址和端口是否正确。"),
    ("settings.proxy.failed", "代理测试失败，请检查代理设置和网络。"),
    ("settings.proxy.error.host_empty", "请输入代理地址。"),
    ("settings.proxy.error.host_invalid", "请输入有效的代理主机名或 IPv4 地址。"),
    ("settings.proxy.error.port", "端口必须在 1 到 65535 之间。"),
    ("settings.proxy.error.credentials_partial", "用户名和密码请同时填写，或同时留空。"),
    ("settings.proxy.error.credentials_invalid", "代理用户名或密码包含不支持的字符。"),
    ("settings.proxy.error.credentials_long", "用户名和密码各不能超过 255 字节。"),
    ("settings.proxy.save_failed", "无法保存代理设置。"),
    ("settings.proxy.load_failed", "无法读取已保存的代理设置，当前使用本地默认值。"),
    ("settings.proxy.cancelled", "已取消代理测试。"),
    ("settings.update.proxy_auth", "代理认证失败，请检查代理用户名和密码。"),
    ("settings.update.proxy_invalid", "代理设置无效，请在设置中测试代理。"),
    ("settings.check_updates", "检查更新"),
    ("settings.checking_updates", "正在检查…"),
    ("settings.version", "版本 {version}"),
    ("settings.update.available", "发现新版本 v{version}"),
    ("settings.update.current", "已是最新版本（{version}）"),
    ("settings.update.failed", "检查更新失败"),
    ("settings.update.network", "无法连接 GitHub，请检查网络后重试。"),
    ("settings.update.timeout", "GitHub 响应超时，请稍后重试。"),
    ("settings.update.rate_limited", "GitHub 请求次数受限，请稍后再试。"),
    ("settings.update.http", "GitHub 返回 HTTP {status}。"),
    ("settings.update.invalid", "GitHub 返回了无法识别的响应。"),
    ("settings.update.too_large", "GitHub 返回的内容过大。"),
    ("settings.update.cancelled", "已取消检查更新。"),
    ("settings.update.available_size", "发现新版本 v{version} · {size} MB"),
    ("settings.update.install", "下载并升级"),
    ("settings.update.downloading", "正在下载… {percent}%"),
    ("settings.update.restarting", "校验通过，正在重启以完成升级…"),
    ("settings.update.auto_check", "启动时检查更新"),
    ("settings.update.skip", "跳过此版本"),
    ("settings.update.unskip", "恢复提示"),
    ("settings.update.skipped", "已跳过 v{version}，仍可手动检查更新。"),
    ("settings.update.not_installable", "发现新版本 v{version}，但此版本没有可安装的 Windows x64 安装包。"),
    ("settings.update.auto_notice", "发现新版本 v{version}，可在设置中升级。"),
    ("settings.update.download.network", "无法连接更新服务器，请检查网络后重试。"),
    ("settings.update.download.timeout", "下载更新超时，请重试。"),
    ("settings.update.download.http", "下载更新时服务器返回 HTTP {status}。"),
    ("settings.update.download.corrupt", "下载的更新包未通过 SHA-256 校验，已丢弃，未安装。"),
    ("settings.update.download.size", "下载的更新包大小与清单不符，已丢弃，未安装。"),
    ("settings.update.download.invalid", "更新包无效或无法安装，未安装任何文件。"),
    ("settings.update.download.io", "无法保存更新文件，请检查磁盘空间和目录写入权限。"),
    ("settings.update.download.cancelled", "已取消下载更新。"),
    ("settings.update.download.start_failed", "无法启动更新程序，请重试。"),
    ("settings.update.helper_failed", "更新未能安装，已保留原版本，正在尝试重新打开。如果没有出现窗口，请重新启动 ClaudeSwitch。"),
    ("settings.update.restart_failed", "更新已安装，但无法自动重启。请重新启动 ClaudeSwitch 使用新版本。"),
    ("settings.done", "完成"),

    ("tools.title", "工具"),
    ("tools.name", "Claude Code 安装器"),
    ("tools.tagline", "安装、检测并定位本机 Claude Code CLI"),
    ("tools.rail.title", "本机工具"),
    ("tools.item.installed", "已安装 · {version}"),
    ("tools.status.scanning", "正在检测…"),
    ("tools.status.unsupported", "不支持"),
    ("tools.status.not_installed", "未安装"),
    ("tools.status.installing", "正在安装…"),
    ("tools.status.installed", "已安装"),
    ("tools.status.just_installed", "安装完成"),
    ("tools.status.failed", "未完成"),
    ("tools.status.broken", "不可用"),
    ("tools.scanning.body", "正在查找本机已有的 Claude Code 安装及其可执行文件。"),
    ("tools.unsupported.body", "Claude Code 的安装与状态检测仅支持 Windows。"),
    ("tools.not_installed.body", "为当前 Windows 用户安装官方原生版本，无需 Node.js 或管理员权限。"),
    ("tools.not_installed.info_source", "安装来源：Anthropic 官方安装程序 · latest 默认通道"),
    ("tools.not_installed.info_location", "安装到 %USERPROFILE%\\.local\\bin；如需要会加入当前用户 PATH。"),
    ("tools.install.button", "安装 Claude Code"),
    ("tools.retry.button", "重试安装"),
    ("tools.repair.button", "修复安装"),
    ("tools.path.add", "添加到 PATH"),
    ("tools.done", "完成"),
    ("tools.close", "关闭"),
    ("tools.installing.title", "正在运行 Anthropic 官方安装程序…"),
    ("tools.installing.body", "下载和校验可能需要几分钟，期间可能没有输出。请保持窗口打开。"),
    ("tools.installing.no_cancel", "安装开始后无法取消。"),
    ("tools.version.label", "当前版本"),
    ("tools.source_label", "来源：{source}"),
    ("tools.source.native", "官方原生安装"),
    ("tools.source.npm", "npm 安装"),
    ("tools.source.other", "其他来源"),
    ("tools.path.label", "二进制路径"),
    ("tools.path.copy", "复制路径"),
    ("tools.path.copied", "已复制"),
    ("tools.note.install_complete_path", "安装完成。打开新的终端即可使用 claude。"),
    ("tools.note.install_complete", "安装完成，现在可以在终端中使用 Claude Code。"),
    ("tools.note.path_missing", "已安装，但安装目录不在当前用户 PATH 中；新开的终端可能找不到 claude。"),
    ("tools.note.multiple", "检测到多份 Claude Code 安装，这里是当前 PATH 优先使用的一份。"),
    ("tools.update.label", "版本更新"),
    ("tools.update.checking", "正在检查更新…"),
    ("tools.update.current", "已是最新版本"),
    ("tools.update.available", "发现新版本 v{version}"),
    ("tools.update.unknown", "无法确认是否有更新"),
    ("tools.update.detail.checking", "官方 latest 默认通道"),
    ("tools.update.detail.up_to_date", "官方 latest 通道：{version}"),
    ("tools.update.detail.available", "当前已安装 {version} · 仅提示，不会执行更新"),
    ("tools.update.reason.timeout", "官方服务响应超时，请稍后重试。"),
    ("tools.update.reason.network", "无法连接官方服务，请检查网络或代理。"),
    ("tools.update.reason.http", "官方服务返回 HTTP {status}，请稍后重试。"),
    ("tools.update.reason.invalid", "官方服务返回了无法识别的版本信息。"),
    ("tools.update.reason.other", "更新检查未完成，请稍后重试。"),
    ("tools.update.recheck", "重新检查"),
    ("tools.error.existing_unusable", "检测到一份无法运行的 Claude Code；本次未安装，也未覆盖任何文件。"),
    ("tools.error.powershell_missing", "找不到运行官方安装程序所需的 Windows PowerShell 5.1。"),
    ("tools.error.launch_failed", "无法启动官方安装程序。请检查系统策略或安全软件是否阻止了 PowerShell，然后重试。"),
    ("tools.error.installer_failed", "官方安装程序未成功完成（退出码 {code}）。请检查网络或代理后重试。"),
    ("tools.error.installer_failed_unknown", "官方安装程序未成功完成。请检查网络或代理后重试。"),
    ("tools.error.path_update", "Claude Code 已安装，但未能把安装目录加入当前用户 PATH。请检查用户环境权限后重试。"),
    ("tools.error.verify", "官方安装程序已结束，但未能验证可用的 Claude Code。安全软件可能仍在扫描，请稍候重试。"),
    ("tools.error.scan_failed", "无法读取本机 Claude Code 状态。请关闭工具面板后重新打开。"),
    ("tools.error.broken", "检测到本机已有 Claude Code，但无法正常运行。本次没有改动它；请修复或移除这份安装后重新检测。"),
    ("tools.error.broken_native", "检测到官方原生安装，但无法正常运行。点击「修复安装」可通过 Anthropic 官方安装程序修复。"),
    // Settings injector (closed presets) and read-only settings viewer
    ("tools.inject.name", "Claude 配置注入器"),
    ("tools.inject.tagline", "可恢复的 Claude Code settings.json 预设"),
    ("tools.inject.summary.active", "已托管 · {count} 项"),
    ("tools.inject.summary.idle", "未注入"),
    ("tools.inject.summary.error", "读取失败"),
    ("inject.field.compact", "自动压缩窗口"),
    ("inject.field.artifact", "Artifacts 发布"),
    ("inject.field.mode", "默认权限模式"),
    ("inject.field.traffic", "非必要流量"),
    ("inject.option.none", "不注入"),
    ("inject.option.none_mode", "不注入（跟随 Claude）"),
    ("inject.option.restore", "恢复注入前的值"),
    ("inject.value.200000", "200K · \"200000\""),
    ("inject.value.400000", "400K · \"400000\""),
    ("inject.value.600000", "600K · \"600000\""),
    ("inject.value.800000", "800K · \"800000\""),
    ("inject.value.1000000", "1M · \"1000000\""),
    ("inject.value.artifact1", "禁用 Artifacts · \"1\""),
    ("inject.value.traffic1", "禁用非必要流量 · \"1\""),
    ("inject.value.default", "\"default\" · 标准确认"),
    ("inject.value.acceptedits", "\"acceptEdits\" · 自动接受编辑"),
    ("inject.value.plan", "\"plan\" · 计划模式"),
    ("inject.value.auto", "\"auto\" · 自动模式"),
    ("inject.value.dontask", "\"dontAsk\" · 不再询问"),
    ("inject.value.bypasspermissions", "\"bypassPermissions\" · 全部权限（高风险）"),
    ("inject.status.injected_absent", "已注入 · 注入前未设置"),
    ("inject.status.injected_before", "已注入 · 注入前：{value}"),
    ("inject.status.adopted", "已托管 · 当前值与注入前相同：{value}"),
    ("inject.status.conflict", "已被外部修改 · 上次注入：{value}"),
    ("inject.status.external", "文件现值：{value} · 外部写入，未接管"),
    ("inject.status.unsupported", "现有值不是字符串，无法接管"),
    ("inject.status.absent.compact", "未设置 · 由 Claude 自动决定"),
    ("inject.status.absent.artifact", "未设置 · 保持默认"),
    ("inject.status.absent.mode", "未设置 · 跟随 Claude"),
    ("inject.status.absent.traffic", "未设置 · 正常运行"),
    ("inject.hint.scope", "只写入这四项，其余内容保持原样。新开 Claude Code 会话后生效。"),
    ("inject.warn.bypass", "bypassPermissions：会跳过大部分权限确认和安全检查，请确认你了解风险；之后可在这里恢复注入前的值。"),
    ("inject.warn.takeover", "应用后会替换 settings.json 中已有的值；本工具会先记住原值，之后可恢复。"),
    ("inject.warn.conflict", "有已托管的字段被外部修改，本工具不会自动覆盖；请先核对后再恢复或重新选择。"),
    ("inject.warn.pending", "上一次写入仍待核对，核对完成前不能继续注入或恢复；请重启应用重新检查。"),
    ("inject.error.session_busy", "检测到 Claude Code 会话正在回复或执行任务（PID {pids}）。本次未写入；请等当前回复或任务结束后再应用或恢复。"),
    ("inject.error.session_unknown", "无法确认 Claude Code 会话是否空闲，本次未写入。请稍后重试；若仍失败，请先关闭不需要的 Claude 会话。"),
    ("inject.notice.applied", "已应用 {count} 项更改。新开 Claude Code 会话后生效。"),
    ("inject.notice.adopted", "已接管并记住当前值。文件原本就是所选值，无需改写；恢复时会交还注入前的状态。"),
    ("inject.notice.recorded", "已更新注入记录；settings.json 无需改写。"),
    ("inject.notice.restored", "已恢复注入前的值。新开 Claude Code 会话后生效。"),
    ("inject.notice.released", "已解除托管。文件本来就是注入前的值，settings.json 无需改写。"),
    ("inject.confirm.title", "确认应用这些注入设置？"),
    ("inject.confirm.button", "确认应用"),
    ("inject.action.apply", "应用更改"),
    ("inject.action.restore", "全部恢复"),
    ("inject.action.viewer", "查看 settings.json"),
    ("reader.warning", "只读全览，原始内容不打码 · 拖选文字后按 Ctrl+C 复制所选 · 可能含 API Key 等敏感信息；不能修改文件。"),
    ("reader.copy", "复制全部"),
    ("reader.copied", "已复制"),
    ("reader.empty", "（文件为空）"),
    ("reader.copy_failed", "无法写入剪贴板，可能正被其他程序占用，请稍后重试。"),
    ("reader.meta", "{lines} 行 · {bytes} 字节 · 原样显示"),
    ("reader.scroll_hint", "滚动阅读 · Esc 关闭"),
    // 模型配置导入导出工具（ZIP 可选 AES-256 密码，或 CLI 明文 JSON）
    ("tools.export.name", "模型配置导入导出"),
    ("tools.export.tagline", "从 ZIP 归档导入，或导出已保存的配置"),
    ("export.mode.export", "导出"),
    ("export.mode.import", "导入"),
    ("import.summary.ready", "等待导入"),
    ("import.summary.busy", "导入中…"),
    ("import.summary.success", "已导入"),
    ("import.summary.failed", "导入失败"),
    ("import.field.path", "导入文件"),
    ("import.field.password_hint", "加密 ZIP 必填 · 明文文件留空"),
    ("import.notice.pick", "选择导出的 ZIP 归档或 providers.json；加密的 ZIP 还需填写导出时设置的密码。"),
    ("import.notice.ready", "新供应商会加入本地库；完全相同的条目跳过，同名但密钥不同的条目会自动改名保留。"),
    ("import.notice.busy", "正在读取并校验文件，全部条目有效后才会写入供应商库。"),
    ("import.action.import", "导入"),
    ("import.action.importing", "正在导入…"),
    ("import.dialog.title", "选择要导入的文件"),
    ("import.dialog.filter", "配置归档 (*.zip; *.json)"),
    ("import.success.encrypted", "已导入 {imported} 项，跳过 {skipped} 项，重命名 {renamed} 项。加密归档已解密并写入供应商库。"),
    ("import.success.plain_zip", "已导入 {imported} 项，跳过 {skipped} 项，重命名 {renamed} 项。来源 ZIP 未加密。"),
    ("import.success.json", "已导入 {imported} 项，跳过 {skipped} 项，重命名 {renamed} 项。来源为明文 JSON。"),
    ("import.error.empty_path", "请选择要导入的 ZIP 归档或 providers.json。"),
    ("import.error.invalid_path", "导入路径无效。"),
    ("import.error.not_found", "找不到该文件，请检查路径后重试。"),
    ("import.error.not_file", "请选择文件，而不是文件夹。"),
    ("import.error.permission", "无法读取该文件，请检查访问权限或文件是否被其他程序占用。"),
    ("import.error.too_large", "文件超过 16 MB 的导入上限。"),
    ("import.error.read", "读取文件失败，未导入任何内容。"),
    ("import.error.invalid_json", "这不是有效的 providers.json 导出文件（schema 1），未导入任何内容。"),
    ("import.error.schema", "不支持的导出格式版本 {found}，仅接受版本 1。"),
    ("import.error.invalid_provider", "第 {position} 项供应商配置无效，未导入任何内容。"),
    ("import.error.invalid_default", "第 {position} 项的默认模型无效，未导入任何内容。"),
    ("import.error.default_not_listed", "第 {position} 项的默认模型不在其模型列表中，未导入任何内容。"),
    ("import.error.not_saved", "无法把导入的供应商合并到本地库，未导入任何内容。"),
    ("import.error.password_required", "该归档已加密，请输入 ZIP 密码。"),
    ("import.error.wrong_password", "密码不正确，或加密归档已损坏，未导入任何内容。"),
    ("import.error.unsupported_archive", "归档使用了不支持的压缩或加密方式。"),
    ("import.error.invalid_archive", "这不是有效的导出 ZIP：归档必须且只能包含一个 providers.json，未导入任何内容。"),
    ("import.error.vault", "无法写入本地供应商库，未导入任何内容。"),
    ("export.summary.providers", "供应商 · {count}"),
    ("export.summary.empty", "暂无可导出配置"),
    ("export.summary.busy", "导出中…"),
    ("export.summary.success", "已导出"),
    ("export.summary.failed", "导出失败"),
    ("export.summary.confirm", "确认覆盖？"),
    ("export.field.path", "导出路径"),
    ("export.field.password", "ZIP 密码"),
    ("export.field.password_hint", "可选 · 留空则不加密"),
    ("export.notice.no_providers", "还没有可导出的供应商配置，请先添加供应商。"),
    ("export.notice.busy", "正在生成压缩包…"),
    ("export.notice.unencrypted", "压缩包内的 API Key 为明文，设置密码后才会加密。"),
    ("export.notice.encrypted", "将使用 AES-256 加密压缩包；密码不会被保存。"),
    ("export.confirm.overwrite", "{name} 已存在，再次点击将覆盖原文件。"),
    ("export.action.browse", "浏览…"),
    ("export.dialog.title", "选择导出位置"),
    ("export.dialog.filter", "ZIP 压缩包 (*.zip)"),
    ("export.action.export", "导出"),
    ("export.action.overwrite", "覆盖并导出"),
    ("export.action.exporting", "正在导出…"),
    ("export.success.encrypted", "已导出 {count} 个供应商配置到 {name}，压缩包已使用 AES-256 加密。"),
    ("export.success.plain", "已导出 {count} 个供应商配置到 {name}，压缩包未加密。"),
    ("export.error.empty_path", "请输入导出路径。"),
    ("export.error.invalid_path", "导出路径无效，请输入包含文件名的完整路径。"),
    ("export.error.exists", "{name} 已存在，请更换路径或确认覆盖。"),
    ("export.error.permission", "无法写入该位置，请检查文件夹权限或换一个位置。"),
    ("export.error.create_dir", "无法创建导出文件夹，请检查路径后重试。"),
    ("export.error.write", "无法写入压缩包，请确认文件未被其他程序占用且磁盘空间充足后重试。"),
    ("export.error.encode", "无法生成导出内容，未写入任何文件。"),
    ("export.error.archive", "无法生成压缩包，未写入任何文件，请重试。"),
    // Connection test context menu and raw response dialog
    ("menu.test_model", "测试所选模型"),
    ("test.title.running", "正在测试连接…"),
    ("test.title", "连接测试"),
    ("test.subtitle", "来自供应商的原始响应"),
    ("test.waiting", "正在等待供应商响应…"),
    ("test.cancelling", "正在取消…"),
    ("test.http_status", "HTTP {status} · {elapsed} ms"),
    ("test.no_http", "无 HTTP 响应 · {elapsed} ms"),
    ("test.raw_label", "响应正文（原始内容）"),
    ("test.raw_empty", "（响应正文为空）"),
    ("test.raw_truncated", "响应正文过长，显示内容已截短。"),
    ("test.scroll_hint", "滚动查看更多"),
    // Common tags / values / fields
    // Fetched model catalog
    ("catalog.search_placeholder", "搜索模型…"),
    ("catalog.edit_text", "以文本编辑"),
    ("catalog.show_list", "返回列表"),
    ("catalog.deselect_all", "取消全选"),
    ("catalog.selection_count", "已选 {selected}/{total}"),
    ("catalog.group.other", "其他模型"),
    ("catalog.group.manual", "手动添加"),
    ("catalog.no_matches", "没有匹配“{query}”的模型"),
    ("catalog.expand", "展开分组"),
    ("catalog.collapse", "折叠分组"),
    ("tag.read_only", "只读"),
    ("value.unset", "未设置"),
    ("field.base_url", "Base URL"),
    ("field.api_key", "API Key"),
    ("field.auth_mode", "认证方式"),
    ("field.messages_endpoint", "Messages 端点"),
    ("field.model_count", "模型数"),
    ("field.models_url", "模型列表地址"),
    ("list.separator", "、"),
    ("list.semicolon_separator", "；"),
    // Hero
    ("hero.current_config", "当前 Claude 配置"),
    ("hero.auth_key", "认证 Key"),
    ("hero.optional_slots", "可选槽位"),
    ("hero.optional_slots_hint", "已设置才同步替换"),
    ("hero.auth_token_only", "ANTHROPIC_AUTH_TOKEN = {token}"),
    ("hero.auth_api_key_only", "ANTHROPIC_API_KEY = {key}"),
    (
        "hero.auth_both_ambiguous",
        "ANTHROPIC_AUTH_TOKEN = {token}；ANTHROPIC_API_KEY = {key}（同时设置，有歧义）",
    ),
    (
        "hero.slots_summary_header",
        "可选槽位（已设置才同步替换）：",
    ),
    (
        "hero.warning.pending",
        "有未完成的切换记录：切换与撤销已暂停，请先检查 Claude 配置。",
    ),
    (
        "hero.warning.read_failed",
        "读取 Claude 配置失败：{err}",
    ),
    (
        "hero.warning.no_config",
        "尚未检测到 Claude 配置：请先完成 Claude 初始化配置；供应商管理不受影响。",
    ),
    (
        "hero.warning.invalid_config",
        "未检测到可用配置：缺少必要字段或结构不完整，请检查 Claude 配置。",
    ),
    // Status lines
    ("status.guard_idle", "会话空闲 · 可切换"),
    ("status.guard_busy", "会话忙碌 · 暂不可写入"),
    ("status.guard_unknown", "状态待确认 · 暂不可写入"),
    ("status.check_cancelling", "Key 检测：正在取消…"),
    (
        "status.check_running",
        "Key 检测：检测中…（发送 hi，超时 15 秒）— {provider} / {model}",
    ),
    ("status.check_prefix", "Key 检测："),
    (
        "status.check_prev_prefix",
        "上次检测（非当前选择）：",
    ),
    ("status.check_result", "{summary}（{provider} / {model}）"),
    (
        "status.check_idle",
        "Key 检测：尚未进行。",
    ),
    (
        "status.last_switch",
        "上次切换：{provider} / {model}（{time}）",
    ),
    (
        "status.last_switch_none",
        "上次切换：无",
    ),
    (
        "status.guard_idle_no_process",
        "Claude 会话：未运行 · 可切换",
    ),
    (
        "status.guard_idle_sessions.one",
        "Claude 会话：空闲（{n} 个未在回复，PID {pids}）· 可切换或撤销。",
    ),
    (
        "status.guard_idle_sessions.other",
        "Claude 会话：空闲（{n} 个未在回复，PID {pids}）· 可切换或撤销。",
    ),
    (
        "status.guard_busy_sessions",
        "Claude 会话：忙碌（PID {pids}）· 结束或中断当前回复后再切换或撤销。",
    ),
    (
        "status.guard_unknown_process",
        "进程或会话状态不可信",
    ),
    (
        "status.guard_unknown_detail",
        "Claude 会话：无法确认空闲（{detail}）· 已禁用切换与撤销。",
    ),
    // Main page
    ("main.title", "供应商与模型"),
    ("main.providers_header", "供应商列表"),
    ("main.providers_count.one", "{n} 家"),
    ("main.providers_count.other", "{n} 家"),
    ("main.empty_providers_title", "还没有供应商"),
    (
        "main.empty_providers_body",
        "点击“新增供应商”\n创建第一个供应商。",
    ),
    ("main.models_header", "模型列表"),
    ("main.models_count.one", "{n} 个"),
    ("main.models_count.other", "{n} 个"),
    ("main.models_empty_wait_title", "等待选择供应商"),
    (
        "main.models_empty_wait_body",
        "模型列表会随所选供应商更新。",
    ),
    ("main.models_empty_title", "还没有模型"),
    (
        "main.models_empty_body",
        "可在“编辑”中手动填写或拉取模型 ID。",
    ),
    ("main.details_title", "连接档案"),
    ("main.details_empty_title", "未选择供应商"),
    (
        "main.details_empty_body",
        "可点击“新增供应商”开始创建。",
    ),
    ("details.provider_id", "供应商 ID · {id}"),
    ("details.openai_compatible", "OpenAI 兼容"),
    (
        "details.models_url_unset",
        "未单独设置（沿用主 Base URL 的 /v1/models）",
    ),
    (
        "details.models_url_compat",
        "{url}/models（OpenAI 兼容）",
    ),
    (
        "details.summary_template",
        "供应商 ID：{id}\r\n名称：{name}\r\nBase URL：{base_url}\r\n模型列表地址：{models_url}\r\n认证方式：{auth}\r\nAPI Key：{key}\r\n模型数：{count}\r\nMessages 端点：{messages}",
    ),
    // Provider rows
    ("provider.current_badge", "当前配置"),
    ("provider.models_count.one", "{n} 个模型"),
    ("provider.models_count.other", "{n} 个模型"),
    // Editor
    ("editor.eyebrow", "供应商与模型"),
    ("editor.eyebrow_pill", "资料编辑"),
    ("editor.section1.title", "连接信息"),
    ("editor.section2.title", "认证凭据"),
    ("editor.section3.title", "模型目录"),
    ("editor.label.name", "供应商名称"),
    (
        "editor.label.models_url",
        "模型列表地址（OpenAI 兼容，可选）",
    ),
    (
        "editor.label.models",
        "模型 ID（每行一个；第一行为默认选择）",
    ),
    ("auth.bearer", "Bearer 认证（AUTH_TOKEN）"),
    ("auth.api_key", "API Key 认证（x-api-key）"),
    (
        "editor.url.hint",
        "勿以 /v1 结尾；Claude Code 会追加 /v1/messages。",
    ),
    (
        "editor.models_url.hint",
        "可填基址或完整 /v1/models 地址；仅用于本工具拉取列表，不会写入 Claude 配置。",
    ),
    (
        "editor.note",
        "仅保存到本工具的供应商库，不会改动 Claude 配置。",
    ),
    (
        "editor.fetch_caption_default",
        "单次响应最多读取 1 MiB，最长等待 15 秒。",
    ),
    (
        "editor.fetch_caption_custom",
        "已设模型列表地址：请求该地址下的 /models。",
    ),
    (
        "editor.fetch_caption.editing",
        "沿用主 Base URL：{token}/v1/models（最多 20 页）。",
    ),
    (
        "editor.fetch_caption.new",
        "留空时请求 {token}/v1/models。",
    ),
    (
        "editor.key_hint.new",
        "必填 · 输入内容会隐藏。",
    ),
    (
        "editor.key_hint.existing",
        "留空保留现有 Key",
    ),
    ("editor.title.new", "新增供应商"),
    ("editor.title.edit", "编辑供应商：{name}"),
    ("editor.unsaved_provider", "（未保存供应商）"),
    (
        "editor.error.key_required",
        "API Key / Token 不能为空，请先填写 Key。",
    ),
    ("ph.name", "例如：主力工作台"),
    ("ph.url", "https://api.example.com/anthropic"),
    (
        "ph.models",
        "claude-opus-5-5\r\nclaude-sonnet-5-5\r\nclaude-haiku-5-5",
    ),
    ("editor.fetch_cancelling", "正在取消…"),
    ("editor.fetch_cancel", "取消拉取"),
    ("editor.fetch_models", "拉取模型列表"),
    (
        "editor.fetch_missing_provider",
        "无法拉取：该供应商已不存在。",
    ),
    ("editor.fetch_failed_reason", "无法拉取：{reason}"),
    (
        "editor.fetch_thread_panicked",
        "拉取线程异常终止，请重试",
    ),
    (
        "editor.fetch_running",
        "正在拉取模型…最多 15 秒；输入与保存已锁定。",
    ),
    (
        "editor.fetch_spawn_failed",
        "无法启动拉取线程：{e}",
    ),
    (
        "editor.fetch_success",
        "{summary}",
    ),
    (
        "editor.fetch_empty",
        "{summary} 模型列表未改动；可稍后重试或继续手动填写。",
    ),
    (
        "editor.fetch_cancelled",
        "{summary} 模型列表未改动。",
    ),
    (
        "editor.fetch_failed",
        "{summary} 模型列表未改动；请调整后重试或继续手动填写。",
    ),
    ("editor.template.placeholder", "从模板开始（可选）…"),
    ("editor.template.group.vendor", "模型厂商"),
    ("editor.template.group.plan", "编程与 Token 套餐"),
    ("editor.template.group.gateway", "云平台与网关"),
    ("editor.use_suggested_models", "填入 {n} 个推荐模型"),
    (
        "editor.suggested_applied",
        "已填入 {n} 个推荐模型。",
    ),
    (
        "editor.fetch_success_filtered",
        "{summary} 已筛选出 {kept}/{total} 个确认支持 Anthropic Messages 的模型。",
    ),
    (
        "editor.fetch_no_confirmed",
        "{summary} 模板未确认这 {total} 个模型支持 Anthropic Messages；模型列表未改动，可填入推荐模型或手动填写。",
    ),
    ("modal.template_overwrite.title", "使用“{name}”模板？"),
    (
        "modal.template_overwrite.message",
        "表单中已有内容。使用模板会替换供应商名称、Base URL、认证方式和模型列表地址，并清空 API Key、模型列表与拉取状态。\n\n已保存的供应商不受影响。",
    ),
    ("btn.use_template", "使用模板"),
    (
        "editor.save_missing_provider",
        "保存失败：该供应商已不存在。",
    ),
    ("editor.save_failed", "保存失败：{e}"),
    // Toasts / modals
    ("toast.provider_saved", "已保存供应商：{name}"),
    ("modal.save_failed.title", "无法保存供应商"),
    (
        "toast.select_provider_model",
        "请先选择供应商与模型。",
    ),
    (
        "toast.select_model_for_check",
        "请先选择要检测的模型。",
    ),
    ("toast.provider_missing", "所选供应商不存在。"),
    (
        "editor.check_thread_panicked",
        "检测线程异常终止，请重试",
    ),
    (
        "toast.check_spawn_failed",
        "无法启动检测线程：{e}",
    ),
    ("toast.check_cancelled", "已取消 Key 检测。"),
    (
        "toast.key_usable",
        "Key 可用：{provider} / {model} 已正常回应。",
    ),
    (
        "toast.select_model_for_apply",
        "请先选择要应用的模型。",
    ),
    (
        "err.open_store",
        "无法打开本地配置存储：{err}",
    ),
    (
        "err.apply_aborted",
        "应用过程异常终止，请重试。",
    ),
    (
        "err.apply_spawn_failed",
        "无法启动应用任务，请重试：{e}",
    ),
    ("err.apply_failed_generic", "应用失败"),
    (
        "toast.undo_success",
        "已撤销上次切换（{provider} / {model}），之前的配置已恢复。请新开 Claude 会话。",
    ),
    ("modal.undo_failed", "撤销失败：{e}"),
    ("modal.undo_failed_title", "无法撤销上次切换"),
    ("modal.apply_failed.title", "配置应用失败"),
    (
        "modal.apply_failed.session_busy",
        "未写入任何配置。请中断当前 Claude 会话，或等它完成回复后重试。",
    ),
    ("modal.delete.title", "确认删除供应商"),
    (
        "modal.delete.message.one",
        "将永久删除「{name}」及其 {n} 个模型配置，且无法恢复。\n\n仅修改本工具的加密供应商库，不会改动 Claude 配置。",
    ),
    (
        "modal.delete.message.other",
        "将永久删除「{name}」及其 {n} 个模型配置，且无法恢复。\n\n仅修改本工具的加密供应商库，不会改动 Claude 配置。",
    ),
    (
        "toast.refreshed",
        "已刷新。",
    ),
    (
        "toast.copy_missing_provider",
        "复制失败：该供应商已不存在。",
    ),
    (
        "toast.copy_failed_clipboard",
        "复制失败：无法访问剪贴板。",
    ),
    ("toast.copy_failed", "复制失败：{reason}"),
    ("toast.provider_deleted", "已删除供应商：{name}"),
    ("modal.delete_failed.title", "删除供应商失败"),
    ("modal.delete_failed", "删除失败：{e}"),
    // Autostart toggle (Windows logon)
    ("toast.autostart_on", "已开启开机自启。"),
    (
        "toast.autostart_off",
        "已关闭开机自启，启动项已清理。",
    ),
    ("toast.autostart_failed", "无法更新开机自启：{err}"),
    // Summary helpers
    (
        "summary.pending",
        "⚠ 有未完成的切换记录，切换与撤销已暂停；请先检查 Claude 配置。\n",
    ),
    (
        "summary.config_missing",
        "未找到 Claude 配置文件",
    ),
    (
        "summary.config_incomplete",
        "缺少必需字段或结构不完整",
    ),
    ("summary.base_url", "Base URL：{value}"),
    ("summary.auth_key", "认证 Key：{value}"),
    ("summary.primary_model", "主模型：{value}"),
    ("summary.invalid_config", "未检测到可用配置：{reason}"),
];

// Phase 2 fills these; empty tables fall back to English.
pub const TABLE_ES: &[(&str, &str)] = &[];
pub const TABLE_FR: &[(&str, &str)] = &[];
pub const TABLE_DE: &[(&str, &str)] = &[];
pub const TABLE_JA: &[(&str, &str)] = &[];
pub const TABLE_PT_BR: &[(&str, &str)] = &[];

// ---------------------------------------------------------------------------
// Preferences + system language
// ---------------------------------------------------------------------------

fn default_mask_keys() -> bool {
    true
}

/// Opt-out default: a new or upgraded installation starts hidden in the tray. The option is
/// only honoured while autostart is actually enabled in the registry.
fn default_minimize_to_tray() -> bool {
    true
}

/// Upgrade checks at launch are on by default; the user may turn them off without losing the
/// manual Check for updates action.
fn default_auto_update_check() -> bool {
    true
}

#[derive(Serialize, Deserialize)]
struct PrefsFile {
    language: String,
    /// Older preference files had only a language. Masking is the safe default when absent.
    #[serde(default = "default_mask_keys")]
    mask_keys: bool,
    /// One-time migration marker for the GUI's default-on autostart preference. This is not
    /// a mirror of registry state: the registry remains the only source of the current toggle.
    #[serde(default)]
    autostart_default_applied: bool,
    /// User's choice for the subordinate "minimize to tray on start" switch. Missing in older
    /// files means the default-on value. Greyed out (and ignored at startup) while autostart is off.
    #[serde(default = "default_minimize_to_tray")]
    minimize_to_tray: bool,
    /// Proactive upgrade manifest check at each launch. Absent in older files means on.
    #[serde(default = "default_auto_update_check")]
    auto_update_check: bool,
    /// Exact normalized manifest version the user asked not to be offered automatically again,
    /// or `None`. A newer version is offered normally; manual checks still show skipped versions.
    #[serde(default)]
    skipped_update_version: Option<String>,
}

/// Non-secret GUI preferences persisted next to the vault.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UiPrefs {
    pub mask_keys: bool,
    pub autostart_default_applied: bool,
    pub minimize_to_tray: bool,
    pub auto_update_check: bool,
    pub skipped_update_version: Option<String>,
}

impl Default for UiPrefs {
    fn default() -> Self {
        Self {
            mask_keys: true,
            autostart_default_applied: false,
            minimize_to_tray: true,
            auto_update_check: true,
            skipped_update_version: None,
        }
    }
}

impl UiPrefs {
    pub fn from_json(json: &str) -> Self {
        serde_json::from_str::<PrefsFile>(json)
            .map(|p| Self {
                mask_keys: p.mask_keys,
                autostart_default_applied: p.autostart_default_applied,
                minimize_to_tray: p.minimize_to_tray,
                auto_update_check: p.auto_update_check,
                skipped_update_version: p.skipped_update_version,
            })
            .unwrap_or_default()
    }

    pub fn load(path: &Path) -> Self {
        fs::read_to_string(path)
            .ok()
            .map(|s| Self::from_json(&s))
            .unwrap_or_default()
    }
}

/// Atomically persist language plus the GUI preferences. Unknown future fields are
/// intentionally not preserved (the file has always been owned by this application).
pub fn save_prefs(path: &Path, lang: Lang, prefs: &UiPrefs) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent).map_err(|e| format!("create prefs dir: {e}"))?;
        }
    }
    let json = serde_json::to_string(&PrefsFile {
        language: lang.code().to_string(),
        mask_keys: prefs.mask_keys,
        autostart_default_applied: prefs.autostart_default_applied,
        minimize_to_tray: prefs.minimize_to_tray,
        auto_update_check: prefs.auto_update_check,
        skipped_update_version: prefs.skipped_update_version.clone(),
    })
    .map_err(|e| format!("serialize prefs: {e}"))?;
    let tmp = path.with_extension("json.tmp");
    fs::write(&tmp, json.as_bytes()).map_err(|e| format!("write prefs: {e}"))?;
    if let Err(e) = fs::rename(&tmp, path) {
        let _ = fs::remove_file(&tmp);
        return Err(format!("replace prefs: {e}"));
    }
    Ok(())
}

/// `prefs.json` lives next to the vault (`state.dat`).
pub fn prefs_path_for_vault(vault_path: &Path) -> PathBuf {
    vault_path
        .parent()
        .map(|p| p.join("prefs.json"))
        .unwrap_or_else(|| PathBuf::from("prefs.json"))
}

/// Parse `{"language":"..."}`. Missing or invalid content returns `None`.
pub fn parse_prefs(json: &str) -> Option<Lang> {
    let file: PrefsFile = serde_json::from_str(json).ok()?;
    match file.language.as_str() {
        "en" => Some(Lang::En),
        "zh-CN" => Some(Lang::ZhCn),
        "es" => Some(Lang::Es),
        "fr" => Some(Lang::Fr),
        "de" => Some(Lang::De),
        "ja" => Some(Lang::Ja),
        "pt-BR" => Some(Lang::PtBr),
        _ => None,
    }
}

pub fn load_prefs_file(path: &Path) -> Option<Lang> {
    let text = fs::read_to_string(path).ok()?;
    parse_prefs(&text)
}

/// Persist the language choice atomically (write temp file, then rename).
/// Never panics; returns `Err` on I/O failures so callers can ignore it.
pub fn save_prefs_file(path: &Path, lang: Lang) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent).map_err(|e| format!("create prefs dir: {e}"))?;
        }
    }
    let json = serde_json::to_string(&PrefsFile {
        language: lang.code().to_string(),
        mask_keys: true,
        autostart_default_applied: false,
        minimize_to_tray: true,
        auto_update_check: true,
        skipped_update_version: None,
    })
    .map_err(|e| format!("serialize prefs: {e}"))?;
    let tmp = path.with_extension("json.tmp");
    fs::write(&tmp, json.as_bytes()).map_err(|e| format!("write prefs: {e}"))?;
    if let Err(e) = fs::rename(&tmp, path) {
        let _ = fs::remove_file(&tmp);
        return Err(format!("replace prefs: {e}"));
    }
    Ok(())
}

/// Map a system locale tag (BCP-47-ish) to one of the seven target locales.
/// Unrecognized locales fall back to English.
pub fn lang_from_locale(tag: &str) -> Lang {
    let lower = tag.trim().replace('_', "-").to_ascii_lowercase();
    if lower == "zh" || lower.starts_with("zh-") {
        Lang::ZhCn
    } else if lower == "ja" || lower.starts_with("ja-") {
        Lang::Ja
    } else if lower == "es" || lower.starts_with("es-") {
        Lang::Es
    } else if lower == "fr" || lower.starts_with("fr-") {
        Lang::Fr
    } else if lower == "de" || lower.starts_with("de-") {
        Lang::De
    } else if lower == "pt" || lower.starts_with("pt-") {
        // Only pt-BR is shipped; map any Portuguese locale to it.
        Lang::PtBr
    } else {
        Lang::En
    }
}

/// Map a Windows LANGID (primary language id in the low 10 bits) to a locale.
pub fn lang_from_langid(langid: u16) -> Lang {
    match langid & 0x03FF {
        0x04 => Lang::ZhCn, // LANG_CHINESE (any sublanguage)
        0x11 => Lang::Ja,   // LANG_JAPANESE
        0x0A => Lang::Es,   // LANG_SPANISH
        0x0C => Lang::Fr,   // LANG_FRENCH
        0x07 => Lang::De,   // LANG_GERMAN
        0x16 => Lang::PtBr, // LANG_PORTUGUESE
        _ => Lang::En,
    }
}

/// Resolve the OS UI language. Windows uses `GetUserDefaultUILanguage`; other
/// platforms fall back to English (the GUI only runs on Windows).
pub fn system_language() -> Lang {
    #[cfg(windows)]
    {
        let id = unsafe {
            windows_sys::Win32::Globalization::GetUserDefaultUILanguage()
        };
        lang_from_langid(id)
    }
    #[cfg(not(windows))]
    {
        Lang::En
    }
}

/// Load `prefs.json` beside `vault_path`; missing/invalid falls back to the system UI language.
pub fn load_language_for_vault(vault_path: &Path) -> Lang {
    load_prefs_file(&prefs_path_for_vault(vault_path)).unwrap_or_else(system_language)
}

pub fn init_language_for_vault(vault_path: &Path) -> Lang {
    let lang = load_language_for_vault(vault_path);
    set_lang(lang);
    lang
}

/// Load language at startup using the default vault directory. Used before the
/// first window/frame so the caption/title bar uses the selected language.
pub fn init_default_language() -> Lang {
    let lang = match crate::vault::default_vault_path() {
        Ok(vault_path) => load_language_for_vault(&vault_path),
        Err(_) => system_language(),
    };
    set_lang(lang);
    lang
}

// ---------------------------------------------------------------------------
// Pure text measurement + caption language selector / popup geometry
// ---------------------------------------------------------------------------

#[inline]
fn is_wide(c: char) -> bool {
    let u = c as u32;
    u >= 0x2E80 || (0x2018..=0x201F).contains(&u) || u == 0x2026 || u == 0x2014
}

/// Rough single-line text width estimate (logical px), shared by layout geometry.
pub fn estimate_text_width(s: &str, size: f32) -> f32 {
    let mut w = 0.0f32;
    for c in s.chars() {
        w += match c {
            ' ' => 0.30,
            'i' | 'l' | 'I' | '!' | '.' | ',' | ':' | ';' | '\'' | '|' | '`' => 0.30,
            'j' | 't' | 'f' | 'r' | '(' | ')' | '[' | ']' | '-' | '/' | '\\' => 0.40,
            'm' | 'w' | 'M' | 'W' => 0.85,
            'A'..='Z' => 0.66,
            '0'..='9' => 0.58,
            c if is_wide(c) => 1.0,
            c if c.is_ascii() => 0.56,
            _ => 0.62,
        } * size;
    }
    w
}

/// Button width estimation shared by geometry and tests.
pub fn button_width(label: &str, icon: Option<f32>, pad_x: f32, font: f32, gap: f32) -> f32 {
    let text = estimate_text_width(label, font).ceil();
    let icon_w = icon.map(|i| i + gap).unwrap_or(0.0);
    (text + icon_w + pad_x * 2.0 + 2.0).ceil()
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RectF {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl RectF {
    pub const fn new(x: f32, y: f32, w: f32, h: f32) -> Self {
        Self { x, y, w, h }
    }
    pub fn right(&self) -> f32 {
        self.x + self.w
    }
    pub fn bottom(&self) -> f32 {
        self.y + self.h
    }
    pub fn cx(&self) -> f32 {
        self.x + self.w / 2.0
    }
    pub fn cy(&self) -> f32 {
        self.y + self.h / 2.0
    }
    pub fn contains(&self, px: f32, py: f32) -> bool {
        px >= self.x && px <= self.right() && py >= self.y && py <= self.bottom()
    }
}

pub const CAPTION_STRIP_H: f32 = 38.0;
pub const LANGUAGE_SELECTOR_H: f32 = 26.0;
pub const LANGUAGE_SELECTOR_GAP: f32 = 8.0;
pub const LANGUAGE_SELECTOR_FONT: f32 = 12.5;
pub const LANGUAGE_SELECTOR_FULL_MIN_W: f32 = 820.0;
pub const LANGUAGE_SELECTOR_HIDE_BELOW: f32 = 700.0;

/// 标题条上的开机自启开关：与语言选择器同高、同行，位于其左侧。
/// 胶囊内依次是迷你拨动开关、标签文字；尺寸常量由几何与绘制层共用。
pub const AUTOSTART_FONT: f32 = 12.5;
pub const AUTOSTART_PAD_LEFT: f32 = 10.0;
pub const AUTOSTART_PAD_RIGHT: f32 = 10.0;
pub const AUTOSTART_TRACK_W: f32 = 26.0;
pub const AUTOSTART_TRACK_H: f32 = 14.0;
pub const AUTOSTART_TRACK_GAP: f32 = 6.0;
/// 拨动轨道与圆钮之间的留白（圆钮半径 = (轨道高 - 2×留白) / 2 = 5）。
pub const AUTOSTART_KNOB_INSET: f32 = 2.0;
pub const AUTOSTART_KNOB_RADIUS: f32 = (AUTOSTART_TRACK_H - 2.0 * AUTOSTART_KNOB_INSET) / 2.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SelectorMode {
    Full,
    Short,
    Hidden,
}

/// Degrade full native name → short code → hidden as caption width shrinks.
pub fn language_selector_mode(window_w: f32) -> SelectorMode {
    if window_w < LANGUAGE_SELECTOR_HIDE_BELOW {
        SelectorMode::Hidden
    } else if window_w < LANGUAGE_SELECTOR_FULL_MIN_W {
        SelectorMode::Short
    } else {
        SelectorMode::Full
    }
}

pub fn language_selector_label(lang: Lang, mode: SelectorMode) -> Option<&'static str> {
    match mode {
        SelectorMode::Full => Some(lang.native_name()),
        SelectorMode::Short => Some(lang.short_code()),
        SelectorMode::Hidden => None,
    }
}

/// Width of the caption language capsule derived from its measured label.
pub fn language_selector_width_for(lang: Lang, mode: SelectorMode) -> f32 {
    let Some(label) = language_selector_label(lang, mode) else {
        return 0.0;
    };
    let text = estimate_text_width(label, LANGUAGE_SELECTOR_FONT).ceil();
    // left pad 10 + text + gap 6 + chevron 10 + right pad 10
    (10.0 + text + 6.0 + 10.0 + 10.0).ceil().max(44.0)
}

pub fn language_selector_width(lang: Lang, window_w: f32) -> f32 {
    language_selector_width_for(lang, language_selector_mode(window_w))
}

/// Width of the caption autostart toggle capsule derived from its localized label.
pub fn autostart_width_for(lang: Lang) -> f32 {
    let label = t_for(lang, "caption.autostart");
    let text = estimate_text_width(label, AUTOSTART_FONT).ceil();
    // left pad + track + gap + text + right pad, plus 2px slack like button_width.
    (AUTOSTART_PAD_LEFT + AUTOSTART_TRACK_W + AUTOSTART_TRACK_GAP + text + AUTOSTART_PAD_RIGHT).ceil()
        + 2.0
}

/// Refresh capsule width used by the main page Hero eyebrow.
pub fn caption_refresh_width_for(lang: Lang) -> f32 {
    button_width(t_for(lang, "btn.refresh"), Some(16.0), 12.0, 13.0, 6.0).max(68.0)
}

/// 标准原生标题栏之下，客户区顶部工具行的右侧控件。
/// 窗口最小化/最大化/关闭已交还 DWM 的非客户区，不再为它们预留右侧 132px。
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ToolbarLayout {
    pub language: Option<RectF>,
    pub autostart: Option<RectF>,
}

/// 客户区工具行：只包含语言选择器与开机自启开关，右缘留 16px，与主界面内边距一致。
pub fn toolbar_layout(window_w: f32, lang: Lang) -> ToolbarLayout {
    let width = window_w.max(0.0);
    let mode = language_selector_mode(width);
    let language = if mode == SelectorMode::Hidden {
        None
    } else {
        let w = language_selector_width_for(lang, mode);
        let y = ((CAPTION_STRIP_H - LANGUAGE_SELECTOR_H) / 2.0).round();
        Some(RectF::new(width - 16.0 - w, y, w, LANGUAGE_SELECTOR_H))
    };
    let autostart = language.map(|sel| {
        let w = autostart_width_for(lang);
        RectF::new(sel.x - LANGUAGE_SELECTOR_GAP - w, sel.y, w, sel.h)
    });
    ToolbarLayout { language, autostart }
}

/// Selector rect for the current window width / locale, if visible.
pub fn language_selector_rect(window_w: f32, lang: Lang) -> Option<RectF> {
    toolbar_layout(window_w, lang).language
}

pub const LANG_MENU_PAD: f32 = 6.0;
pub const LANG_MENU_ITEM_H: f32 = 30.0;
pub const LANG_MENU_SIDE_PAD: f32 = 12.0;
pub const LANG_MENU_CHECK_W: f32 = 18.0;
pub const LANG_MENU_GAP: f32 = 8.0;
pub const LANG_MENU_FONT: f32 = 13.0;

#[derive(Clone, Debug, PartialEq)]
pub struct LanguageMenuLayout {
    pub panel: RectF,
    pub items: Vec<RectF>,
}

impl LanguageMenuLayout {
    pub fn item_at(&self, x: f32, y: f32) -> Option<usize> {
        self.items.iter().position(|r| r.contains(x, y))
    }
    pub fn contains(&self, x: f32, y: f32) -> bool {
        self.panel.contains(x, y)
    }
}

/// Popup menu geometry anchored under the caption language selector.
/// Painted item rects and hit-test rects are the same list.
pub fn language_menu_layout(window_w: f32, window_h: f32, selector: RectF) -> LanguageMenuLayout {
    let max_name_w = Lang::ALL
        .iter()
        .map(|l| estimate_text_width(l.native_name(), LANG_MENU_FONT).ceil())
        .fold(0.0f32, f32::max);
    let panel_w = (LANG_MENU_SIDE_PAD
        + LANG_MENU_CHECK_W
        + LANG_MENU_GAP
        + max_name_w
        + LANG_MENU_SIDE_PAD)
        .max(160.0);
    let panel_h =
        LANG_MENU_PAD * 2.0 + Lang::ALL.len() as f32 * LANG_MENU_ITEM_H;

    let max_x = (window_w - panel_w - 4.0).max(4.0);
    let x = (selector.right() - panel_w).clamp(4.0, max_x);
    let below = selector.bottom() + 4.0;
    let y = if below + panel_h <= window_h - 4.0 || below < 4.0 {
        below
    } else {
        (selector.y - 4.0 - panel_h).max(4.0)
    };
    let panel = RectF::new(x, y, panel_w, panel_h);
    let mut items = Vec::with_capacity(Lang::ALL.len());
    for i in 0..Lang::ALL.len() {
        items.push(RectF::new(
            panel.x + LANG_MENU_PAD,
            panel.y + LANG_MENU_PAD + i as f32 * LANG_MENU_ITEM_H,
            panel.w - LANG_MENU_PAD * 2.0,
            LANG_MENU_ITEM_H,
        ));
    }
    LanguageMenuLayout { panel, items }
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::{HashMap, HashSet};

    fn placeholders(s: &str) -> Vec<String> {
        let mut out = Vec::new();
        let bytes = s.as_bytes();
        let mut i = 0usize;
        while i < bytes.len() {
            if bytes[i] == b'{' {
                if let Some(rel) = s[i + 1..].find('}') {
                    let end = i + 1 + rel;
                    let name = &s[i + 1..end];
                    if !name.is_empty()
                        && name
                            .chars()
                            .all(|c| c.is_ascii_alphanumeric() || c == '_')
                    {
                        out.push(name.to_string());
                    }
                    i = end + 1;
                    continue;
                }
            }
            i += 1;
        }
        out.sort();
        out
    }

    #[test]
    fn every_en_key_exists_in_zh_cn_and_no_duplicates() {
        let en = TABLE_EN;
        let zh: HashMap<&str, &str> = TABLE_ZH_CN.iter().copied().collect();
        assert_eq!(zh.len(), TABLE_ZH_CN.len(), "duplicate keys in zh-CN table");
        let en_set: HashSet<&str> = en.iter().map(|(k, _)| *k).collect();
        assert_eq!(en_set.len(), en.len(), "duplicate keys in English table");
        for (key, _) in en {
            assert!(zh.contains_key(key), "missing zh-CN key: {key}");
        }
        for (key, _) in TABLE_ZH_CN {
            assert!(en_set.contains(key), "zh-CN key not in en: {key}");
        }
        // Every key is a stable identifier, not English prose.
        for (key, _) in en {
            assert!(
                key.chars().all(|c| c.is_ascii_lowercase() || c == '.' || c == '_' || c == '-' || c.is_ascii_digit()),
                "key must be an identifier: {key}"
            );
        }
    }

    #[test]
    fn placeholder_sets_match_between_en_and_zh_cn() {
        let zh: HashMap<&str, &str> = TABLE_ZH_CN.iter().copied().collect();
        for (key, en_text) in TABLE_EN {
            let zh_text = zh.get(key).unwrap_or_else(|| panic!("missing zh-CN key: {key}"));
            let en_ph = placeholders(en_text);
            let zh_ph = placeholders(zh_text);
            assert_eq!(en_ph, zh_ph, "placeholder mismatch for key {key}");
        }
    }

    #[test]
    fn other_locales_fall_back_to_english_without_failing() {
        for lang in [Lang::Es, Lang::Fr, Lang::De, Lang::Ja, Lang::PtBr] {
            let en_apply = lookup_in(TABLE_EN, "btn.apply").unwrap();
            assert_eq!(t_for(lang, "btn.apply"), en_apply);
            assert_eq!(t_for(lang, "missing.key"), "missing.key");
        }
    }

    #[test]
    fn interpolation_and_plural_helpers_work() {
        assert_eq!(
            interpolate("Edit provider: {name}", &[("name", "Demo")]),
            "Edit provider: Demo"
        );
        assert_eq!(
            interpolate("base {x} and {y}", &[("x", "{Base URL}"), ("y", "ok")]),
            "base {Base URL} and ok"
        );
        assert_eq!(interpolate("{unknown}", &[("x", "1")]), "{unknown}");

        // English: one vs n. zh-CN / ja: single form.
        assert_eq!(tn_for(Lang::En, "provider.models_count", 1), "{n} model");
        assert_eq!(tn_for(Lang::En, "provider.models_count", 2), "{n} models");
        assert_eq!(
            tnf_for(Lang::En, "provider.models_count", 3, &[]),
            "3 models"
        );
        assert_eq!(
            tnf_for(Lang::ZhCn, "provider.models_count", 1, &[]),
            "1 个模型"
        );
        assert_eq!(
            tnf_for(Lang::ZhCn, "provider.models_count", 3, &[]),
            "3 个模型"
        );
        assert_eq!(
            tnf_for(Lang::Ja, "provider.models_count", 1, &[]),
            "1 models"
        );
        // Delete message combines plural + named argument.
        assert_eq!(
            tnf_for(
                Lang::En,
                "modal.delete.message",
                1,
                &[("name", "Demo")]
            ),
            "\"Demo\" and its 1 model configuration will be removed and cannot be recovered.\n\nOnly this tool's encrypted provider library changes; Claude configuration is not touched."
        );
        let plural = tnf_for(Lang::En, "modal.delete.message", 2, &[("name", "Demo")]);
        assert!(plural.contains("\"Demo\" and its 2 model configurations will be removed"));
        assert!(plural.contains("cannot be recovered"));
        assert!(plural.contains("encrypted provider library"));
        assert!(plural.contains("Claude configuration is not touched"));
        let zh = tnf_for(Lang::ZhCn, "modal.delete.message", 2, &[("name", "Demo")]);
        assert!(zh.contains("将永久删除「Demo」及其 2 个模型配置，且无法恢复"));
        assert!(zh.contains("仅修改本工具的加密供应商库，不会改动 Claude 配置"));
    }

    #[test]
    fn zh_cn_table_matches_legacy_chinese_for_representative_keys() {
        assert_eq!(t_for(Lang::ZhCn, "app.title"), "Claude 模型切换器");
        assert_eq!(t_for(Lang::ZhCn, "btn.apply"), "应用所选模型到 Claude");
        assert_eq!(t_for(Lang::ZhCn, "status.guard_idle"), "会话空闲 · 可切换");
        assert_eq!(
            t_for(Lang::ZhCn, "editor.key_hint.new"),
            "必填 · 输入内容会隐藏。"
        );
        assert_eq!(t_for(Lang::En, "editor.key_hint.new"), "Required · input is masked.");
        assert_eq!(t_for(Lang::En, "editor.note"), "Saves to this tool's provider library only — Claude config is unchanged.");
        assert_eq!(t_for(Lang::ZhCn, "editor.note"), "仅保存到本工具的供应商库，不会改动 Claude 配置。");
    }

    #[test]
    fn compact_copy_removes_only_redundant_entries_and_keeps_safety_text() {
        let retired = [
            "main.subtitle", "main.double_click_hint", "details.label.name", "editor.lead",
            "editor.section1.desc", "editor.section2.desc", "editor.section3.desc", "editor.name.hint",
            "ph.key", "ph.models_url", "editor.fetch_idle", "editor.fetch_cancelling_wait", "toast.key_copied",
        ];
        for key in retired {
            assert!(lookup_in(TABLE_EN, key).is_none(), "retired EN key still present: {key}");
            assert!(lookup_in(TABLE_ZH_CN, key).is_none(), "retired ZH key still present: {key}");
        }
        // 精简不等于删除必要信息：凭据必填/遮罩、URL 限制、保存范围、忙碌阻塞原因与恢复动作仍在。
        for (lang, fragments) in [
            (Lang::En, vec!["Required · input is masked.", "Do not end with /v1", "Claude config is unchanged", "switching and undo blocked", "finish or interrupt the reply"]),
            (Lang::ZhCn, vec!["必填 · 输入内容会隐藏。", "勿以 /v1 结尾", "不会改动 Claude 配置", "已禁用切换与撤销", "结束或中断当前回复"]),
        ] {
            let all = lang.table().iter().map(|(_, v)| *v).collect::<Vec<_>>().join("\n");
            for fragment in fragments {
                assert!(all.contains(fragment), "{lang:?} missing retained meaning: {fragment}");
            }
        }
        let overwrite = lookup_in(TABLE_EN, "modal.template_overwrite.message").unwrap();
        for fact in ["provider name", "Base URL", "authentication mode", "models URL", "API Key", "model list", "fetch status", "Saved providers are not changed"] {
            assert!(overwrite.contains(fact), "template overwrite lost fact: {fact}");
        }
        let busy = lookup_in(TABLE_EN, "modal.apply_failed.session_busy").unwrap();
        for fact in ["No configuration was written", "Interrupt", "wait", "retry"] {
            assert!(busy.contains(fact), "session busy lost fact: {fact}");
        }
    }

    #[test]
    fn locale_and_langid_mapping() {
        assert_eq!(lang_from_locale("zh-CN"), Lang::ZhCn);
        assert_eq!(lang_from_locale("zh-TW"), Lang::ZhCn);
        assert_eq!(lang_from_locale("zh-Hans"), Lang::ZhCn);
        assert_eq!(lang_from_locale("zh"), Lang::ZhCn);
        assert_eq!(lang_from_locale("ja-JP"), Lang::Ja);
        assert_eq!(lang_from_locale("ja"), Lang::Ja);
        assert_eq!(lang_from_locale("es-MX"), Lang::Es);
        assert_eq!(lang_from_locale("fr-CA"), Lang::Fr);
        assert_eq!(lang_from_locale("de-AT"), Lang::De);
        assert_eq!(lang_from_locale("pt-BR"), Lang::PtBr);
        assert_eq!(lang_from_locale("pt-PT"), Lang::PtBr);
        assert_eq!(lang_from_locale("pt"), Lang::PtBr);
        assert_eq!(lang_from_locale("ru-RU"), Lang::En);
        assert_eq!(lang_from_locale(""), Lang::En);

        assert_eq!(lang_from_langid(0x0804), Lang::ZhCn); // zh-CN
        assert_eq!(lang_from_langid(0x0411), Lang::Ja); // ja-JP
        assert_eq!(lang_from_langid(0x0C0A), Lang::Es); // es-ES
        assert_eq!(lang_from_langid(0x040C), Lang::Fr); // fr-FR
        assert_eq!(lang_from_langid(0x0407), Lang::De); // de-DE
        assert_eq!(lang_from_langid(0x0416), Lang::PtBr); // pt-BR
        assert_eq!(lang_from_langid(0x0419), Lang::En); // ru-RU
    }

    #[test]
    fn prefs_round_trip_invalid_and_missing() {
        let dir = std::env::temp_dir().join(format!(
            "claude-switch-prefs-test-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir_all(&dir).unwrap();
        let vault = dir.join("state.dat");
        let prefs = prefs_path_for_vault(&vault);
        assert_eq!(prefs, dir.join("prefs.json"));
        assert_eq!(load_prefs_file(&prefs), None);
        for lang in Lang::ALL {
            save_prefs_file(&prefs, lang).unwrap();
            let text = fs::read_to_string(&prefs).unwrap();
            assert!(text.contains(lang.code()));
            assert_eq!(load_prefs_file(&prefs), Some(lang));
            assert_eq!(load_language_for_vault(&vault), lang);
        }
        // Invalid / unknown code -> None (and vault loader falls back to default En here).
        fs::write(&prefs, "{not json").unwrap();
        assert_eq!(parse_prefs("{not json"), None);
        assert_eq!(load_prefs_file(&prefs), None);
        assert_eq!(load_language_for_vault(&vault), Lang::En);
        fs::write(&prefs, "{\"language\":\"xx\"}").unwrap();
        assert_eq!(parse_prefs("{\"language\":\"xx\"}"), None);
        assert_eq!(load_prefs_file(&prefs), None);
        // Never panics on failure to write.
        let bad = dir.join("prefs.json").join("nested");
        assert!(save_prefs_file(&bad, Lang::De).is_err());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn font_family_is_chosen_per_language() {
        assert_eq!(body_font_family(Lang::En), "Segoe UI");
        assert_eq!(body_font_family(Lang::Es), "Segoe UI");
        assert_eq!(body_font_family(Lang::Fr), "Segoe UI");
        assert_eq!(body_font_family(Lang::De), "Segoe UI");
        assert_eq!(body_font_family(Lang::PtBr), "Segoe UI");
        assert_eq!(body_font_family(Lang::ZhCn), "Microsoft YaHei UI");
        assert_eq!(body_font_family(Lang::Ja), "Yu Gothic UI");
    }

    #[test]
    fn scoped_language_override_is_thread_local_and_restores_on_return_and_panic() {
        let before = current_lang();
        let other_thread_saw = with_lang(Lang::ZhCn, || {
            assert_eq!(current_lang(), Lang::ZhCn);
            assert_eq!(t("btn.refresh"), t_for(Lang::ZhCn, "btn.refresh"));
            std::thread::scope(|scope| scope.spawn(current_lang).join().unwrap())
        });
        assert_eq!(other_thread_saw, before, "线程内的语言覆盖不得泄漏到并行线程");
        assert_eq!(current_lang(), before);

        let panicked = std::panic::catch_unwind(|| {
            with_lang(Lang::Ja, || {
                assert_eq!(current_lang(), Lang::Ja);
                panic!("fixture panic must still restore the scope");
            })
        });
        assert!(panicked.is_err());
        assert_eq!(current_lang(), before, "作用域即使因 panic 退出也必须恢复语言");
    }

    #[test]
    fn language_selector_degrades_name_to_code_to_hidden() {
        assert_eq!(language_selector_mode(1280.0), SelectorMode::Full);
        assert_eq!(language_selector_mode(1000.0), SelectorMode::Full);
        assert_eq!(language_selector_mode(820.0), SelectorMode::Full);
        assert_eq!(language_selector_mode(819.9), SelectorMode::Short);
        assert_eq!(language_selector_mode(700.0), SelectorMode::Short);
        assert_eq!(language_selector_mode(699.9), SelectorMode::Hidden);
        assert_eq!(language_selector_mode(300.0), SelectorMode::Hidden);

        // Width is measured from text, so longer native names are wider than short codes.
        let full_en = language_selector_width_for(Lang::En, SelectorMode::Full);
        let short_en = language_selector_width_for(Lang::En, SelectorMode::Short);
        let full_pt = language_selector_width_for(Lang::PtBr, SelectorMode::Full);
        let short_zh = language_selector_width_for(Lang::ZhCn, SelectorMode::Short);
        assert!(full_en > short_en);
        assert!(full_pt > full_en);
        assert!(short_zh > 0.0 && short_zh < full_en);
        assert_eq!(language_selector_width_for(Lang::En, SelectorMode::Hidden), 0.0);
        assert!(language_selector_rect(699.0, Lang::En).is_none());
        assert!(language_selector_rect(700.0, Lang::En).is_some());
        assert!(language_selector_rect(1280.0, Lang::En).is_some());
    }

    #[test]
    fn toolbar_layout_is_right_anchored_and_never_overlaps() {
        for lang in Lang::ALL {
            for width in [700.0f32, 820.0, 1000.0, 1280.0, 1920.0] {
                let g = toolbar_layout(width, lang);
                let sel = g.language.expect("selector visible at >= 700");
                // 客户区工具行贴右内边距对齐，不再为原生窗口按钮预留伪命中区。
                assert!(
                    ((sel.right()) - (width - 16.0)).abs() < 0.01,
                    "{lang:?}@{width}: selector must anchor to the content inset"
                );
                assert!(sel.y >= 0.0 && sel.bottom() <= CAPTION_STRIP_H + 0.01);
                let toggle = g
                    .autostart
                    .expect("autostart switch visible alongside language selector");
                assert!(
                    toggle.right() <= sel.x - LANGUAGE_SELECTOR_GAP + 0.01,
                    "{lang:?}@{width}: autostart switch must sit left of language selector"
                );
                assert!(toggle.x >= 0.0, "{lang:?}@{width}: autostart pushed off-left");
                assert!(toggle.y >= 0.0 && toggle.bottom() <= CAPTION_STRIP_H + 0.01);
                assert!(
                    ((toggle.y) - sel.y).abs() < 0.01 && ((toggle.h) - sel.h).abs() < 0.01,
                    "{lang:?}@{width}: autostart switch must share the selector's row"
                );
            }
            for width in [0.0f32, 300.0, 600.0, LANGUAGE_SELECTOR_HIDE_BELOW - 0.1] {
                let hidden = toolbar_layout(width, lang);
                assert!(hidden.language.is_none());
                assert!(hidden.autostart.is_none());
            }
            // At minimum track width the selector uses the full native name.
            let min = toolbar_layout(1000.0, lang);
            let sel = min.language.unwrap();
            assert!(
                ((sel.w) - language_selector_width_for(lang, SelectorMode::Full)).abs() < 0.01
            );
        }
        // Localized toggle labels: geometry leaves room for the whole label, not an ellipsis.
        assert_eq!(t_for(Lang::En, "caption.autostart"), "Autostart");
        assert_eq!(t_for(Lang::ZhCn, "caption.autostart"), "开机自启");
        for lang in Lang::ALL {
            let label = t_for(lang, "caption.autostart");
            let text = estimate_text_width(label, AUTOSTART_FONT).ceil();
            let needed = AUTOSTART_PAD_LEFT + AUTOSTART_TRACK_W + AUTOSTART_TRACK_GAP + text + AUTOSTART_PAD_RIGHT;
            assert!(autostart_width_for(lang) >= needed, "{lang:?}: toggle label clipped");
        }
    }

    #[test]
    fn settings_tray_description_and_disabled_reason_fit_the_row_label_column() {
        // Settings row at its narrowest fixed dialog width: 560 panel - 2×24 padding - 180
        // reserved for the inline controls. `row_label` ellipsizes at this width, and the
        // tray hint must never lose the word "sign-in" to an ellipsis.
        const AVAILABLE: f32 = 560.0 - 48.0 - 180.0;
        for lang in Lang::ALL {
            for key in [
                "settings.minimize_to_tray_desc",
                "settings.minimize_to_tray_disabled",
            ] {
                let copy = t_for(lang, key);
                let width = estimate_text_width(copy, 11.5);
                assert!(
                    width <= AVAILABLE - 8.0,
                    "{lang:?} {key}: estimated {width:.1}px leaves no comfortable margin in {AVAILABLE}px: {copy}"
                );
            }
        }
    }

    #[test]
    fn language_menu_items_match_hit_test_and_stay_in_window() {
        for lang in Lang::ALL {
            for width in [1000.0f32, 1280.0, 1920.0] {
                let selector = language_selector_rect(width, lang).unwrap();
                let menu = language_menu_layout(width, 900.0, selector);
                assert_eq!(menu.items.len(), Lang::ALL.len());
                assert!(menu.panel.x >= 0.0 && menu.panel.right() <= width + 0.01);
                assert!(menu.panel.y >= selector.bottom());
                assert!(menu.panel.bottom() <= 900.0);
                for (i, item) in menu.items.iter().enumerate() {
                    let cx = item.x + item.w / 2.0;
                    let cy = item.y + item.h / 2.0;
                    assert_eq!(menu.item_at(cx, cy), Some(i));
                    assert!(menu.contains(cx, cy));
                    assert!(item.x >= menu.panel.x && item.right() <= menu.panel.right() + 0.01);
                    if i > 0 {
                        assert!(menu.items[i - 1].bottom() <= item.y + 0.01);
                    }
                }
                assert_eq!(menu.item_at(menu.panel.x - 5.0, menu.panel.y - 5.0), None);
                // Item index maps to the same locale list painted by the UI.
                assert_eq!(Lang::ALL[menu.item_at(
                    menu.items[Lang::ALL.len() - 1].x + 1.0,
                    menu.items[Lang::ALL.len() - 1].y + 1.0
                )
                .unwrap()], Lang::PtBr);
            }
        }
        // Tiny window: panel still clamps inside the window width.
        let selector = RectF::new(550.0, 6.0, 80.0, 26.0);
        let menu = language_menu_layout(640.0, 480.0, selector);
        assert!(menu.panel.x >= 0.0 && menu.panel.right() <= 640.0 + 0.01);
        assert!(menu.panel.y >= 0.0 && menu.panel.bottom() <= 480.0 + 0.01);
    }

    #[test]
    fn fixed_buttons_fit_minimum_window_widths_numerically() {
        // Main deck at 1000 logical px: app_w = 968, deck inner right margin 24, buttons gap 8.
        let deck_right = 1000.0 - 16.0 - 24.0;
        for lang in Lang::ALL {
            let apply_w = button_width(t_for(lang, "btn.apply"), Some(18.0), 20.0, 14.0, 8.0).max(120.0);
            let test_w = button_width(
                t_for(lang, "btn.test_key"),
                Some(18.0),
                14.0,
                14.0,
                8.0,
            )
            .max(100.0);
            let undo_w = button_width(
                t_for(lang, "btn.undo"),
                Some(18.0),
                14.0,
                14.0,
                8.0,
            )
            .max(120.0);
            let total = apply_w + test_w + undo_w + 16.0;
            let undo_x = deck_right - total;
            let status_x = 16.0 + 1.0 + 28.0;
            assert!(
                undo_x - 22.0 - status_x >= 80.0,
                "{lang:?}: deck status squeezed below 80px (undo_x={undo_x})"
            );
            // Editor footer at 1000: inner_w = 904.
            let save_w = button_width(
                t_for(lang, "btn.save_provider"),
                Some(18.0),
                20.0,
                14.0,
                8.0,
            )
            .max(120.0);
            let cancel_w =
                button_width(t_for(lang, "btn.cancel"), None, 16.0, 14.0, 8.0).max(62.0);
            assert!(cancel_w + 8.0 + save_w + 24.0 + 100.0 <= 904.0);
            // Editor fixed label column / copy capsule.
            assert!(language_selector_width(lang, 1000.0) > 0.0);
            assert!(caption_refresh_width_for(lang) <= 120.0);
        }
    }
    #[test]
    fn ui_prefs_default_mask_on_for_legacy_files_and_round_trip_without_autostart_state() {
        let legacy = r#"{"language":"en"}"#;
        let p = UiPrefs::from_json(legacy);
        assert!(p.mask_keys, "older prefs without the field must mask keys");
        assert!(!p.autostart_default_applied);
        assert!(p.minimize_to_tray, "older prefs without the tray field adopt the default-on choice");
        assert!(UiPrefs::from_json("{broken").minimize_to_tray);
        assert!(p.auto_update_check, "older prefs adopt proactive launch checks by default");
        assert_eq!(p.skipped_update_version, None);
        let broken = UiPrefs::from_json("{broken");
        assert!(broken.auto_update_check && broken.skipped_update_version.is_none());
        let dir = std::env::temp_dir().join(format!("claude-switch-ui-prefs-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let path = dir.join("prefs.json");
        let chosen = UiPrefs { mask_keys: false, autostart_default_applied: true, minimize_to_tray: false, auto_update_check: false, skipped_update_version: Some("1.2.3".into()) };
        save_prefs(&path, Lang::ZhCn, &chosen).unwrap();
        assert_eq!(UiPrefs::load(&path), chosen);
        assert_eq!(load_prefs_file(&path), Some(Lang::ZhCn));
        let disk = fs::read_to_string(&path).unwrap();
        assert!(!disk.contains("registered") && !disk.contains("enabled"), "prefs must not mirror live registry state");
        // The key name is part of the on-disk preference file.
        assert!(disk.contains(r#""minimize_to_tray":false"#), "{disk}");
        assert!(disk.contains(r#""auto_update_check":false"#), "{disk}");
        assert!(disk.contains(r#""skipped_update_version":"1.2.3""#), "{disk}");
        let _ = fs::remove_dir_all(&dir);
    }

}