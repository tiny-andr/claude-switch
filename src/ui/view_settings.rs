//! Settings, the model-row context menu, and the raw connection-test result.
//! These are overlays painted above the page; all geometry and state come from `view.rs`.

use super::icons::{self, Icon};
use super::motion::{self, SettingsFx};
use super::paint::{Canvas, Family, Font, HAlign, VAlign, Weight};
use super::theme::*;
use super::view::*;
use super::view_common::{draw_button, draw_focus_ring, on_dark, BtnState};
use super::view_editor::INPUT_BG;
use claude_switch::i18n::{self, t, tf};
use claude_switch::proxy::ProxyScheme;

fn body(px: f32, weight: Weight) -> Font {
    Font::new(Family::Body, px, weight)
}

fn shadow(c: &mut Canvas, p: Rect, radius: f32, layers: usize) {
    for i in 0..layers {
        let off = 5.0 + i as f32 * 4.0;
        let sh = Rect::new(p.x + 2.0, p.y + off, p.w - 4.0, p.h);
        c.fill_round_rect(sh, radius, argb(14u8.saturating_sub(i as u8 * 3), FG));
    }
}

/// Pill switch. `on` selects the semantic palette; `t` (0..=1) is the directly drawn knob
/// travel and track-colour blend. At rest `t` equals `on`, producing the settled pixels.
/// A disabled switch (`enabled == false`) ignores hover, press, focus and any tween: it keeps
/// the stored choice readable through knob position but uses neutral warm-grey tracks and
/// never shows the accent or a focus ring.
#[allow(clippy::too_many_arguments)]
fn paint_toggle(c: &mut Canvas, r: Rect, on: bool, enabled: bool, hover: bool, pressed: bool, focused: bool, t: f32) {
    let radius = r.h / 2.0;
    let knob_r = (r.h - 6.0) / 2.0;
    if !enabled {
        let track = if on { TOGGLE_DISABLED_ON } else { TOGGLE_DISABLED_OFF };
        c.fill_round_rect(r, radius, track);
        let knob_x = if on { r.right() - 3.0 - knob_r } else { r.x + 3.0 + knob_r };
        c.fill_circle(knob_x, r.cy(), knob_r, SURFACE);
        return;
    }
    let t = if t.is_finite() { t.clamp(0.0, 1.0) } else if on { 1.0 } else { 0.0 };
    let on_col = if pressed { ACCENT_ACTIVE } else if hover { ACCENT_HOVER } else { ACCENT };
    let off_col = if hover || pressed {
        if pressed { FG2 } else { mix(MUTED, FG, 70) }
    } else {
        MUTED
    };
    // `mix(a, b, pct)` returns `a` at 0% and `b` at 100%; t=0 is the off colour.
    let track = if t >= 0.999 {
        on_col
    } else if t <= 0.001 {
        off_col
    } else {
        mix(on_col, off_col, (t * 255.0).round() as u8)
    };
    c.fill_round_rect(r, radius, track);
    let x_off = r.x + 3.0 + knob_r;
    let x_on = r.right() - 3.0 - knob_r;
    let knob_x = motion::lerp(x_off, x_on, t);
    c.fill_circle(knob_x, r.cy(), knob_r, SURFACE);
    if focused {
        draw_focus_ring(c, r, radius, argb(150, ACCENT));
    }
}

fn row_label(c: &mut Canvas, row: Rect, title: &str, desc: &str, enabled: bool, under: u32) {
    // Disabled rows drop both lines below the enabled secondary ink into the warmed group
    // surface, so the greyed state reads as inactive even before comparing the switch.
    let (title_col, desc_col) = if enabled {
        (FG, MUTED)
    } else {
        (mix(MUTED, under, 190), mix(MUTED, under, 140))
    };
    c.text(title, Rect::new(row.x + 16.0, row.y + 8.0, row.w - 180.0, 19.0), body(14.0, Weight::Medium), title_col, HAlign::Left, VAlign::Middle);
    c.text_ellipsis(desc, Rect::new(row.x + 16.0, row.y + 27.0, row.w - 180.0, 16.0), body(11.5, Weight::Regular), desc_col, HAlign::Left, VAlign::Middle);
}

/// Complete Settings overlay (scrim + dialog), for standalone callers and tests.
pub fn paint_settings(c: &mut Canvas, vm: &SettingsVm, g: &SettingsGeometry, width: f32, height: f32) {
    super::view_overlay::paint_modal_dim(c, width, height);
    paint_settings_surface(c, vm, g);
}

/// Dialog pixels only, without the full-window scrim. The controller composites this above
/// its cached dimmed page and repaints only damaged control regions while the pointer moves.
pub fn paint_settings_surface(c: &mut Canvas, vm: &SettingsVm, g: &SettingsGeometry) {
    let fx = SettingsFx::settled(vm.autostart_on, vm.minimize_to_tray, vm.mask_keys, vm.proxy_enabled);
    paint_settings_surface_with_fx(c, vm, g, &fx);
}

/// Dialog pixels with direct-drawn tween values (toggle knobs in flight). The controller
/// calls this only inside tiny damaged clips above its neutral baseline; full renders use the
/// settled wrapper and therefore stay pixel-identical at rest.
pub fn paint_settings_surface_with_fx(c: &mut Canvas, vm: &SettingsVm, g: &SettingsGeometry, fx: &SettingsFx) {
    let focus = if vm.focus_visible { vm.focus } else { None };
    let p = g.panel;
    shadow(c, p, 24.0, 4);
    c.fill_round_rect(p, 24.0, SURFACE);
    c.stroke_round_rect(p, 24.0, BORDER_SOFT, 1.0);

    icons::draw(c, Icon::Settings, g.icon, ACCENT, 1.8);
    c.text(t("settings.title"), Rect::new(g.icon.right() + 9.0, g.title_y, 280.0, 24.0), body(18.0, Weight::Semibold), FG, HAlign::Left, VAlign::Middle);

    // Close: a quiet ghost icon button with a generous 32px hit target.
    let close_hover = vm.hover == Some(Hit::SettingsClose);
    if close_hover || vm.pressed == Some(Hit::SettingsClose) {
        c.fill_round_rect(g.close_btn, 10.0, if vm.pressed == Some(Hit::SettingsClose) { WARM_ACTIVE } else { SURFACE_WARM });
    }
    icons::draw(c, Icon::X, Rect::new(g.close_btn.cx() - 8.0, g.close_btn.cy() - 8.0, 16.0, 16.0), if close_hover { FG } else { MUTED }, 1.8);

    let group_bg = mix(SURFACE_WARM, SURFACE, 92);
    c.fill_round_rect(g.group, 16.0, group_bg);
    c.stroke_round_rect(g.group, 16.0, BORDER_SOFT, 1.0);
    for i in 1..g.rows.len() {
        let r = g.rows[i];
        c.fill_rect(Rect::new(r.x + 16.0, r.y - 0.5, r.w - 32.0, 1.0), BORDER_SOFT);
    }

    row_label(c, g.rows[0], t("settings.language"), t("settings.language_desc"), true, group_bg);
    row_label(c, g.rows[1], t("settings.autostart"), t("settings.autostart_desc"), true, group_bg);
    // Directly beneath its prerequisite. With autostart off the tray row stays visible but
    // greyed, explains why, ignores the pointer and leaves the Tab order.
    let tray_enabled = vm.autostart_on;
    let tray_desc = if tray_enabled {
        t("settings.minimize_to_tray_desc")
    } else {
        t("settings.minimize_to_tray_disabled")
    };
    row_label(c, g.rows[2], t("settings.minimize_to_tray"), tray_desc, tray_enabled, group_bg);
    row_label(c, g.rows[3], t("settings.mask_keys"), t("settings.mask_keys_desc"), true, group_bg);

    // Language select: same warm outlined vocabulary as editor selects.
    let lr = g.language_select;
    let lh = vm.hover == Some(Hit::SettingsLanguage);
    let lp = vm.pressed == Some(Hit::SettingsLanguage);
    let lf = focus == Some(0);
    let lbg = if lp { WARM_ACTIVE } else if lh { mix(SURFACE_WARM, SURFACE, 105) } else { SURFACE };
    c.fill_round_rect(lr, 12.0, lbg);
    c.stroke_round_rect(lr, 12.0, if lf { ACCENT } else if lh { mix(FG, BORDER, 52) } else { BORDER }, if lf { 1.5 } else { 1.0 });
    c.text_ellipsis(i18n::current_lang().native_name(), Rect::new(lr.x + 12.0, lr.y, lr.w - 44.0, lr.h), body(13.5, Weight::Medium), FG, HAlign::Left, VAlign::Middle);
    icons::draw(c, Icon::ChevronDown, Rect::new(lr.right() - 28.0, lr.cy() - 8.0, 16.0, 16.0), MUTED, 1.7);
    if lf { draw_focus_ring(c, lr, 12.0, argb(140, ACCENT)); }

    paint_toggle(c, g.autostart_toggle, vm.autostart_on, true, vm.hover == Some(Hit::SettingsAutostart), vm.pressed == Some(Hit::SettingsAutostart), focus == Some(SETTINGS_FOCUS_AUTOSTART), fx.autostart);
    paint_toggle(
        c, g.tray_toggle, vm.minimize_to_tray, tray_enabled,
        tray_enabled && vm.hover == Some(Hit::SettingsTray),
        tray_enabled && vm.pressed == Some(Hit::SettingsTray),
        tray_enabled && focus == Some(SETTINGS_FOCUS_TRAY),
        fx.tray,
    );
    paint_toggle(c, g.mask_toggle, vm.mask_keys, true, vm.hover == Some(Hit::SettingsMask), vm.pressed == Some(Hit::SettingsMask), focus == Some(SETTINGS_FOCUS_MASK), fx.mask);

    paint_proxy_card(c, vm, g, group_bg, fx.proxy);

    // Updates: first click checks and shows notes/size; when a verified-manifest release is
    // offered the same button becomes the explicit second click (Download & install).
    let ub = g.update_btn;
    let ust = BtnState::under(SURFACE).disabled(vm.update_busy).hover(vm.hover == Some(Hit::SettingsUpdate)).pressed(vm.pressed == Some(Hit::SettingsUpdate)).focused(focus == Some(SETTINGS_FOCUS_UPDATE));
    if vm.update_busy {
        draw_button(c, ub, ButtonStyle::Outline, None, "", 14.0, 18.0, 8.0, 16.0, 13.0, &ust);
        let label = &vm.update_action_text;
        let f = body(14.0, Weight::Medium);
        let tw = c.text_width(label, f);
        let start = ub.x + ((ub.w - 18.0 - 8.0 - tw) / 2.0).max(15.0);
        icons::draw_spinner(c, Rect::new(start, ub.cy() - 8.0, 16.0, 16.0), ACCENT, 1.8, vm.spin_angle);
        c.text(label, Rect::new(start + 18.0 + 8.0, ub.y, tw + 4.0, ub.h), f, FG2, HAlign::Left, VAlign::Middle);
    } else {
        let icon = if vm.update_available { Icon::Check } else { Icon::Refresh };
        draw_button(c, ub, ButtonStyle::Outline, Some(icon), &vm.update_action_text, 14.0, 18.0, 8.0, 16.0, 13.0, &ust);
    }
    if !vm.update_text.is_empty() && g.update_result.w > 20.0 {
        let col = if vm.update_busy { Tone::Info.text() } else { vm.update_tone.text() };
        let f = body(12.5, Weight::Medium);
        let lines = est_lines(&vm.update_text, g.update_result.w - 22.0, 12.5).clamp(1, 2) as f32;
        let top = g.update_result.y + (g.update_result.h - lines * 19.0) / 2.0;
        let ir = Rect::new(g.update_result.x, top + 1.0, 16.0, 16.0);
        if vm.update_tone == Tone::Success && !vm.update_busy { icons::draw(c, Icon::CheckCircle, ir, ACCENT, 1.8); } else { icons::draw(c, Icon::Info, ir, ACCENT, 1.8); }
        c.paragraph(&vm.update_text, g.update_result.x + 22.0, top, g.update_result.w - 22.0, f, col, 19.0, 2);
    }

    let version = tf("settings.version", &[("version", env!("CARGO_PKG_VERSION"))]);
    c.text(&version, g.version, body(12.0, Weight::Regular), MUTED, HAlign::Left, VAlign::Middle);

    // Launch-check opt-out: a real checkbox next to the version, independent of the manual
    // Check button. Clicking it never starts or suppresses an explicit manual check.
    if g.auto_update_check.w > 0.0 {
        let r = g.auto_update_check;
        let box_r = Rect::new(r.x, r.y + (r.h - 16.0) / 2.0, 16.0, 16.0);
        let hover = vm.hover == Some(Hit::SettingsAutoUpdate);
        let pressed = vm.pressed == Some(Hit::SettingsAutoUpdate);
        let focused = focus == Some(SETTINGS_FOCUS_AUTO_UPDATE);
        if vm.auto_update_check {
            let fill = if pressed { ACCENT_ACTIVE } else if hover { ACCENT_HOVER } else { ACCENT };
            c.fill_round_rect(box_r, 4.0, fill);
            icons::draw(c, Icon::Check, box_r.inset(2.0, 2.0), SURFACE, 2.0);
        } else {
            c.fill_round_rect(box_r, 4.0, if hover { SURFACE_WARM } else { SURFACE });
            c.stroke_round_rect(box_r, 4.0, if hover { mix(FG, BORDER, 55) } else { BORDER }, 1.0);
        }
        if focused { draw_focus_ring(c, box_r.inset(-2.0, -2.0), 6.0, argb(150, ACCENT)); }
        let label_col = if hover || pressed { FG } else { FG2 };
        c.text_ellipsis(t("settings.update.auto_check"), Rect::new(r.x + 22.0, r.y, r.w - 22.0, r.h), body(12.0, Weight::Medium), label_col, HAlign::Left, VAlign::Middle);
    }
    if vm.update_available && g.skip_update.w > 0.0 {
        let r = g.skip_update;
        let hover = vm.hover == Some(Hit::SettingsSkip);
        let pressed = vm.pressed == Some(Hit::SettingsSkip);
        let focused = focus == Some(SETTINGS_FOCUS_SKIP_UPDATE);
        let label = if vm.update_skipped { t("settings.update.unskip") } else { t("settings.update.skip") };
        let col = if pressed { ACCENT_ACTIVE } else if hover { ACCENT_HOVER } else { ACCENT };
        c.text_ellipsis(label, r, body(12.0, Weight::Medium), col, HAlign::Right, VAlign::Middle);
        if focused { draw_focus_ring(c, r, 8.0, argb(140, ACCENT)); }
    }

    let dst = BtnState::under(SURFACE).hover(vm.hover == Some(Hit::SettingsDone)).pressed(vm.pressed == Some(Hit::SettingsDone)).focused(focus == Some(SETTINGS_FOCUS_DONE));
    draw_button(c, g.done_btn, ButtonStyle::Primary, None, t("settings.done"), 14.0, 18.0, 8.0, 16.0, 16.0, &dst);
}

/// Compact field chassis shared with the native EDIT child placed inside it. The child paints
/// only the interior text line in the same `INPUT_BG`; this outer rounded frame supplies the
/// border, focus ring and padded hit area.
fn paint_proxy_input(c: &mut Canvas, r: Rect, focused: bool, enabled: bool) {
    let radius = 10.0;
    if focused {
        let glow = Rect::new(r.x - 3.0, r.y - 3.0, r.w + 6.0, r.h + 6.0);
        c.stroke_round_rect(glow, radius + 3.0, FOCUS_RING, 3.5);
    }
    c.fill_round_rect(r, radius, INPUT_BG);
    if focused {
        c.stroke_round_rect(r, radius, ACCENT, 1.5);
    } else if enabled {
        c.stroke_round_rect(r, radius, BORDER, 1.0);
    } else {
        c.stroke_round_rect(r, radius, BORDER_SOFT, 1.0);
    }
}

fn paint_proxy_scheme_button(c: &mut Canvas, r: Rect, label: &str, selected: bool, hover: bool, pressed: bool, focused: bool, enabled: bool) {
    let radius = 9.0;
    let body = r.inset(1.0, 1.0);
    if selected {
        let fill = if !enabled {
            mix(SURFACE_WARM, SURFACE, 160)
        } else if pressed {
            WARM_ACTIVE
        } else if hover {
            mix(WARM_ACTIVE, SURFACE, 70)
        } else {
            SURFACE
        };
        c.fill_round_rect(body, radius, fill);
        c.stroke_round_rect(body, radius, if enabled { mix(ACCENT, BORDER, 110) } else { BORDER_SOFT }, 1.0);
    } else if enabled && (hover || pressed) {
        c.fill_round_rect(body, radius, if pressed { mix(SURFACE_WARM, WARM_ACTIVE, 150) } else { mix(SURFACE_WARM, SURFACE, 170) });
    }
    let color = if !enabled {
        mix(MUTED, SURFACE_WARM, 120)
    } else if selected {
        ACCENT_ACTIVE
    } else {
        FG2
    };
    c.text(label, Rect::new(r.x, r.y, r.w, r.h), body_font(13.0, if selected { Weight::Semibold } else { Weight::Medium }), color, HAlign::Center, VAlign::Middle);
    if focused && selected && enabled {
        draw_focus_ring(c, body, radius, argb(140, ACCENT));
    }
}

fn paint_proxy_card(c: &mut Canvas, vm: &SettingsVm, g: &SettingsGeometry, group_bg: u32, toggle_t: f32) {
    let focus = if vm.focus_visible { vm.focus } else { None };
    let card = g.proxy_card;
    let enabled = vm.proxy_enabled;
    c.fill_round_rect(card, 16.0, group_bg);
    c.stroke_round_rect(card, 16.0, BORDER_SOFT, 1.0);

    let px = card.x + 16.0;
    let text_w = (card.w - 32.0 - 56.0).max(80.0);
    c.text(t("settings.proxy.title"), Rect::new(px, card.y + 8.0, text_w, 19.0), body(14.0, Weight::Medium), FG, HAlign::Left, VAlign::Middle);
    c.text_ellipsis(t("settings.proxy.desc"), Rect::new(px, card.y + 27.0, text_w, 16.0), body(11.5, Weight::Regular), MUTED, HAlign::Left, VAlign::Middle);
    paint_toggle(c, g.proxy_toggle, enabled, true, vm.hover == Some(Hit::SettingsProxyToggle), vm.pressed == Some(Hit::SettingsProxyToggle), focus == Some(SETTINGS_FOCUS_PROXY_ENABLE), toggle_t);
    // Collapsed: only the header row and its switch exist. No divider, scheme selector,
    // fields, test button or stale result is drawn below it.
    if !g.proxy_expanded {
        return;
    }

    c.fill_rect(Rect::new(px, card.y + 52.0, card.w - 32.0, 1.0), BORDER_SOFT);

    // Scheme segmented control: two equal segments inside one recessed track.
    let track = Rect::new(g.proxy_socks5_btn.x, g.proxy_socks5_btn.y, g.proxy_socks5_btn.w + g.proxy_http_btn.w, g.proxy_socks5_btn.h);
    c.fill_round_rect(track, 10.0, if enabled { mix(SURFACE_WARM, SURFACE, 122) } else { mix(SURFACE_WARM, SURFACE, 70) });
    let scheme_focus = focus == Some(SETTINGS_FOCUS_PROXY_SCHEME);
    paint_proxy_scheme_button(c, g.proxy_socks5_btn, t("settings.proxy.socks5"), vm.proxy_scheme == ProxyScheme::Socks5, enabled && vm.hover == Some(Hit::SettingsProxySocks5), enabled && vm.pressed == Some(Hit::SettingsProxySocks5), scheme_focus, enabled);
    paint_proxy_scheme_button(c, g.proxy_http_btn, t("settings.proxy.http"), vm.proxy_scheme == ProxyScheme::Http, enabled && vm.hover == Some(Hit::SettingsProxyHttp), enabled && vm.pressed == Some(Hit::SettingsProxyHttp), scheme_focus, enabled);

    let label_color = if enabled { MUTED } else { mix(MUTED, group_bg, 150) };
    let label_font = body(11.5, Weight::Medium);
    c.text(t("settings.proxy.host"), g.proxy_host_label, label_font, label_color, HAlign::Left, VAlign::Middle);
    c.text(t("settings.proxy.port"), g.proxy_port_label, label_font, label_color, HAlign::Left, VAlign::Middle);
    c.text(t("settings.proxy.username"), g.proxy_username_label, label_font, label_color, HAlign::Left, VAlign::Middle);
    c.text(t("settings.proxy.password"), g.proxy_password_label, label_font, label_color, HAlign::Left, VAlign::Middle);

    for (rect, focus_index) in [
        (g.proxy_host, SETTINGS_FOCUS_PROXY_HOST),
        (g.proxy_port, SETTINGS_FOCUS_PROXY_PORT),
        (g.proxy_username, SETTINGS_FOCUS_PROXY_USERNAME),
        (g.proxy_password, SETTINGS_FOCUS_PROXY_PASSWORD),
    ] {
        paint_proxy_input(c, rect, enabled && focus == Some(focus_index), enabled);
    }

    let tb = g.proxy_test_btn;
    let test_disabled = !enabled || vm.proxy_test_busy;
    let tst = BtnState::under(group_bg).disabled(test_disabled).hover(vm.hover == Some(Hit::SettingsProxyTest)).pressed(vm.pressed == Some(Hit::SettingsProxyTest)).focused(focus == Some(SETTINGS_FOCUS_PROXY_TEST));
    if vm.proxy_test_busy {
        draw_button(c, tb, ButtonStyle::Outline, None, "", 13.0, 18.0, 8.0, 16.0, 8.0, &tst);
        let label = t("settings.proxy.testing");
        let f = body(13.0, Weight::Medium);
        let tw = c.text_width(label, f);
        let start = tb.x + ((tb.w - 16.0 - 6.0 - tw) / 2.0).max(12.0);
        icons::draw_spinner(c, Rect::new(start, tb.cy() - 8.0, 16.0, 16.0), ACCENT, 1.8, vm.spin_angle);
        c.text(label, Rect::new(start + 16.0 + 6.0, tb.y, tw + 4.0, tb.h), f, FG2, HAlign::Left, VAlign::Middle);
    } else {
        draw_button(c, tb, ButtonStyle::Outline, None, t("settings.proxy.test"), 13.0, 18.0, 8.0, 16.0, 8.0, &tst);
    }
    if !vm.proxy_test_text.is_empty() && g.proxy_test_result.w > 20.0 {
        let col = if vm.proxy_test_busy { Tone::Info.text() } else { vm.proxy_test_tone.text() };
        let f = body(12.0, Weight::Medium);
        let lines = est_lines(&vm.proxy_test_text, g.proxy_test_result.w - 22.0, 12.0).clamp(1, 2) as f32;
        let top = g.proxy_test_result.y + (g.proxy_test_result.h - lines * 18.0) / 2.0;
        let ir = Rect::new(g.proxy_test_result.x, top + 1.0, 16.0, 16.0);
        if vm.proxy_test_tone == Tone::Success && !vm.proxy_test_busy {
            icons::draw(c, Icon::CheckCircle, ir, ACCENT, 1.8);
        } else {
            icons::draw(c, Icon::Info, ir, ACCENT, 1.8);
        }
        c.paragraph(&vm.proxy_test_text, g.proxy_test_result.x + 22.0, top, g.proxy_test_result.w - 22.0, f, col, 18.0, 2);
    }
}

fn body_font(px: f32, weight: Weight) -> Font {
    Font::new(Family::Body, px, weight)
}

pub fn paint_context_menu(c: &mut Canvas, g: &ContextMenuGeometry, hover: bool, pressed: bool) {
    shadow(c, g.panel, 12.0, 3);
    c.fill_round_rect(g.panel, 12.0, SURFACE);
    c.stroke_round_rect(g.panel, 12.0, BORDER, 1.0);
    if pressed || hover {
        c.fill_round_rect(g.item, 9.0, if pressed { mix(SURFACE_WARM, WARM_ACTIVE, 90) } else { mix(SURFACE_WARM, SURFACE, 150) });
    }
    let fg = if hover || pressed { FG } else { FG2 };
    icons::draw(c, Icon::Key, Rect::new(g.item.x + 10.0, g.item.cy() - 9.0, 18.0, 18.0), ACCENT, 1.8);
    c.text(t("menu.test_model"), Rect::new(g.item.x + 36.0, g.item.y, g.item.w - 46.0, g.item.h), body(13.0, Weight::Medium), fg, HAlign::Left, VAlign::Middle);
}

/// Raw-result overlay. The upstream body is drawn verbatim (wrapped only at the viewport
/// width, never JSON-pretty-printed or rewritten); vertical wheel/keys reveal all of it.
pub fn paint_test_result(c: &mut Canvas, vm: &TestResultVm, g: &TestResultGeometry, width: f32, height: f32) {
    super::view_overlay::paint_modal_dim(c, width, height);
    let p = g.panel;
    shadow(c, p, 24.0, 4);
    c.fill_round_rect(p, 24.0, SURFACE);
    c.stroke_round_rect(p, 24.0, BORDER_SOFT, 1.0);

    let ibg = if vm.running { SURFACE_WARM } else { mix(vm.tone.icon(), SURFACE, 24) };
    c.fill_round_rect(g.icon, 14.0, ibg);
    if vm.running {
        icons::draw_spinner(c, Rect::new(g.icon.x + 11.0, g.icon.y + 11.0, 18.0, 18.0), ACCENT, 1.9, vm.spin_angle);
    } else {
        icons::draw(c, toast_icon(vm.tone), Rect::new(g.icon.x + 10.0, g.icon.y + 10.0, 20.0, 20.0), vm.tone.icon(), 1.8);
    }
    let tx = g.icon.right() + 12.0;
    let tw = (p.right() - 24.0 - tx).max(80.0);
    c.text_ellipsis(if vm.running { t("test.title.running") } else { t("test.title") }, Rect::new(tx, g.title_y, tw, 25.0), body(18.0, Weight::Semibold), FG, HAlign::Left, VAlign::Middle);
    let sub = format!("{}  /  {}", vm.provider, vm.model);
    c.text_ellipsis(&sub, Rect::new(tx, g.subtitle_y, tw, 17.0), Font::new(Family::Mono, 11.5, Weight::Regular), MUTED, HAlign::Left, VAlign::Middle);

    // Protocol status strip: HTTP code + elapsed stays separate from the raw body.
    let sb = g.status_bar;
    c.fill_round_rect(sb, 12.0, if vm.running { SURFACE_WARM } else { mix(vm.tone.icon(), SURFACE, 22) });
    if vm.running {
        icons::draw_spinner(c, Rect::new(sb.x + 12.0, sb.cy() - 8.0, 16.0, 16.0), ACCENT, 1.8, vm.spin_angle);
    } else {
        icons::draw(c, toast_icon(vm.tone), Rect::new(sb.x + 12.0, sb.cy() - 8.0, 16.0, 16.0), vm.tone.icon(), 1.8);
    }
    let status_font = Font::new(Family::Mono, 12.5, Weight::Semibold);
    let status_w = c.text_width(&vm.status_line, status_font).min((sb.w - 45.0).max(40.0));
    c.text_ellipsis(&vm.status_line, Rect::new(sb.x + 36.0, sb.y, status_w + 1.0, sb.h), status_font, if vm.running { Tone::Info.text() } else { vm.tone.text() }, HAlign::Left, VAlign::Middle);
    let diag_x = sb.x + 36.0 + status_w + 14.0;
    if !vm.running && !vm.diagnostic.is_empty() && sb.right() - 12.0 - diag_x > 30.0 {
        c.text_ellipsis(&vm.diagnostic, Rect::new(diag_x, sb.y, sb.right() - 12.0 - diag_x, sb.h), body(12.5, Weight::Regular), vm.tone.text(), HAlign::Left, VAlign::Middle);
    }

    let rr = g.raw_view;
    if vm.running {
        c.text_ellipsis(if vm.cancelling { t("test.cancelling") } else { t("test.waiting") }, Rect::new(rr.x, rr.y + rr.h / 2.0 - 12.0, rr.w, 24.0), body(13.0, Weight::Regular), MUTED, HAlign::Center, VAlign::Middle);
    } else if let Some(raw) = vm.raw.as_deref() {
        c.text(t("test.raw_label"), Rect::new(rr.x + 2.0, g.raw_label_y, rr.w * 0.6, 18.0), body(12.0, Weight::Medium), FG2, HAlign::Left, VAlign::Middle);
        if g.raw_max_scroll > 0.0 {
            c.text(t("test.scroll_hint"), Rect::new(rr.x + rr.w * 0.55, g.raw_label_y, rr.w * 0.45 - 2.0, 18.0), body(11.5, Weight::Regular), MUTED, HAlign::Right, VAlign::Middle);
        }
        let box_bg = mix(SURFACE_WARM, SURFACE, 72);
        c.fill_round_rect(rr, 12.0, box_bg);
        c.stroke_round_rect(rr, 12.0, BORDER_SOFT, 1.0);
        c.push_round_clip(rr.inset(1.0, 1.0), 11.0);
        if raw.is_empty() {
            c.text(t("test.raw_empty"), Rect::new(rr.x + 14.0, rr.y + 12.0, rr.w - 28.0, 20.0), Font::new(Family::Mono, 12.0, Weight::Regular), MUTED, HAlign::Left, VAlign::Top);
        } else {
            c.paragraph(raw, rr.x + 14.0, rr.y + 12.0 - g.scroll, rr.w - 28.0, Font::new(Family::Mono, 12.0, Weight::Regular), FG, g.raw_line_h, usize::MAX);
        }
        c.pop_clip();
        if vm.raw_truncated {
            c.text_ellipsis(t("test.raw_truncated"), Rect::new(rr.x + 2.0, g.trunc_note_y, rr.w - 4.0, 16.0), body(11.5, Weight::Regular), WARN_TEXT, HAlign::Left, VAlign::Middle);
        }
    } else {
        // Transport-level failures have no upstream bytes to show; retain the factual status.
        let box_bg = mix(SURFACE_WARM, SURFACE, 100);
        c.fill_round_rect(rr, 12.0, box_bg);
        c.paragraph(&vm.diagnostic, rr.x + 16.0, rr.y + 14.0, rr.w - 32.0, body(13.0, Weight::Regular), vm.tone.text(), 21.0, 6);
    }

    let st = BtnState::under(SURFACE).hover(vm.hover == Some(Hit::TestResultButton)).pressed(vm.pressed == Some(Hit::TestResultButton)).focused(true);
    let label = if vm.running { t("btn.cancel_check") } else { t("btn.close") };
    draw_button(c, g.button, if vm.running { ButtonStyle::Soft } else { ButtonStyle::Primary }, None, label, 14.0, 18.0, 8.0, 16.0, 16.0, &st);
}

/// Warm-on-dark accent used by the hero's copied label (kept here for tests/consumers).
pub const COPY_CONFIRM: u32 = on_dark(232);