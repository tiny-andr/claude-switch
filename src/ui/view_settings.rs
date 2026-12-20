//! Settings, the model-row context menu, and the raw connection-test result.
//! These are overlays painted above the page; all geometry and state come from `view.rs`.

use super::icons::{self, Icon};
use super::motion::{self, SettingsFx};
use super::paint::{Canvas, Family, Font, HAlign, VAlign, Weight};
use super::theme::*;
use super::view::*;
use super::view_common::{draw_button, draw_focus_ring, on_dark, BtnState};
use claude_switch::i18n::{self, t, tf};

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
fn paint_toggle(c: &mut Canvas, r: Rect, on: bool, hover: bool, pressed: bool, focused: bool, t: f32) {
    let radius = r.h / 2.0;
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
    let knob_r = (r.h - 6.0) / 2.0;
    let x_off = r.x + 3.0 + knob_r;
    let x_on = r.right() - 3.0 - knob_r;
    let knob_x = motion::lerp(x_off, x_on, t);
    c.fill_circle(knob_x, r.cy(), knob_r, SURFACE);
    if focused {
        draw_focus_ring(c, r, radius, argb(150, ACCENT));
    }
}

fn row_label(c: &mut Canvas, row: Rect, title: &str, desc: &str) {
    c.text(title, Rect::new(row.x + 16.0, row.y + 8.0, row.w - 180.0, 19.0), body(14.0, Weight::Medium), FG, HAlign::Left, VAlign::Middle);
    c.text_ellipsis(desc, Rect::new(row.x + 16.0, row.y + 27.0, row.w - 180.0, 16.0), body(11.5, Weight::Regular), MUTED, HAlign::Left, VAlign::Middle);
}

/// Complete Settings overlay (scrim + dialog), for standalone callers and tests.
pub fn paint_settings(c: &mut Canvas, vm: &SettingsVm, g: &SettingsGeometry, width: f32, height: f32) {
    super::view_overlay::paint_modal_dim(c, width, height);
    paint_settings_surface(c, vm, g);
}

/// Dialog pixels only, without the full-window scrim. The controller composites this above
/// its cached dimmed page and repaints only damaged control regions while the pointer moves.
pub fn paint_settings_surface(c: &mut Canvas, vm: &SettingsVm, g: &SettingsGeometry) {
    let fx = SettingsFx::settled(vm.autostart_on, vm.mask_keys);
    paint_settings_surface_with_fx(c, vm, g, &fx);
}

/// Dialog pixels with direct-drawn tween values (toggle knobs in flight). The controller
/// calls this only inside tiny damaged clips above its neutral baseline; full renders use the
/// settled wrapper and therefore stay pixel-identical at rest.
pub fn paint_settings_surface_with_fx(c: &mut Canvas, vm: &SettingsVm, g: &SettingsGeometry, fx: &SettingsFx) {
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
    for i in 1..3 {
        let r = g.rows[i];
        c.fill_rect(Rect::new(r.x + 16.0, r.y - 0.5, r.w - 32.0, 1.0), BORDER_SOFT);
    }

    row_label(c, g.rows[0], t("settings.language"), t("settings.language_desc"));
    row_label(c, g.rows[1], t("settings.autostart"), t("settings.autostart_desc"));
    row_label(c, g.rows[2], t("settings.mask_keys"), t("settings.mask_keys_desc"));

    // Language select: same warm outlined vocabulary as editor selects.
    let lr = g.language_select;
    let lh = vm.hover == Some(Hit::SettingsLanguage);
    let lp = vm.pressed == Some(Hit::SettingsLanguage);
    let lf = vm.focus == Some(0);
    let lbg = if lp { WARM_ACTIVE } else if lh { mix(SURFACE_WARM, SURFACE, 105) } else { SURFACE };
    c.fill_round_rect(lr, 12.0, lbg);
    c.stroke_round_rect(lr, 12.0, if lf { ACCENT } else if lh { mix(FG, BORDER, 52) } else { BORDER }, if lf { 1.5 } else { 1.0 });
    c.text_ellipsis(i18n::current_lang().native_name(), Rect::new(lr.x + 12.0, lr.y, lr.w - 44.0, lr.h), body(13.5, Weight::Medium), FG, HAlign::Left, VAlign::Middle);
    icons::draw(c, Icon::ChevronDown, Rect::new(lr.right() - 28.0, lr.cy() - 8.0, 16.0, 16.0), MUTED, 1.7);
    if lf { draw_focus_ring(c, lr, 12.0, argb(140, ACCENT)); }

    paint_toggle(c, g.autostart_toggle, vm.autostart_on, vm.hover == Some(Hit::SettingsAutostart), vm.pressed == Some(Hit::SettingsAutostart), vm.focus == Some(1), fx.autostart);
    paint_toggle(c, g.mask_toggle, vm.mask_keys, vm.hover == Some(Hit::SettingsMask), vm.pressed == Some(Hit::SettingsMask), vm.focus == Some(2), fx.mask);

    // Updates: one button, result immediately to its right.
    let ub = g.update_btn;
    let ust = BtnState::under(SURFACE).disabled(vm.update_busy).hover(vm.hover == Some(Hit::SettingsUpdate)).pressed(vm.pressed == Some(Hit::SettingsUpdate)).focused(vm.focus == Some(3));
    if vm.update_busy {
        draw_button(c, ub, ButtonStyle::Outline, None, "", 14.0, 18.0, 8.0, 16.0, 13.0, &ust);
        let label = t("settings.checking_updates");
        let f = body(14.0, Weight::Medium);
        let tw = c.text_width(label, f);
        let start = ub.x + ((ub.w - 18.0 - 8.0 - tw) / 2.0).max(15.0);
        icons::draw_spinner(c, Rect::new(start, ub.cy() - 8.0, 16.0, 16.0), ACCENT, 1.8, vm.spin_angle);
        c.text(label, Rect::new(start + 18.0 + 8.0, ub.y, tw + 4.0, ub.h), f, FG2, HAlign::Left, VAlign::Middle);
    } else {
        draw_button(c, ub, ButtonStyle::Outline, Some(Icon::Refresh), t("settings.check_updates"), 14.0, 18.0, 8.0, 16.0, 13.0, &ust);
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
    let dst = BtnState::under(SURFACE).hover(vm.hover == Some(Hit::SettingsDone)).pressed(vm.pressed == Some(Hit::SettingsDone)).focused(vm.focus == Some(4));
    draw_button(c, g.done_btn, ButtonStyle::Primary, None, t("settings.done"), 14.0, 18.0, 8.0, 16.0, 16.0, &dst);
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