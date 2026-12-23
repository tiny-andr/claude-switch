//! Tools panel (Claude Code installer and status), painted above the dimmed main page.
//! Geometry and state live in `view.rs`; this module only paints.

use super::icons::{self, Icon};
use super::paint::{wrap_lines, Canvas, Family, Font, HAlign, VAlign, Weight};
use super::theme::*;
use super::view::*;
use super::view_common::{draw_button, draw_focus_ring, BtnState};
use claude_switch::i18n::{t, tf};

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

/// Draw the pre-wrapped path lines from the exact same `tools_path_wrap` result the layout
/// measured. Lines beyond the box are impossible for real paths; if a synthetic path exceeds
/// the cap the last visible line degrades to an ellipsis instead of overflowing.
fn paint_path_lines(c: &mut Canvas, path: &str, r: Rect, color: u32, max_lines: usize) {
    let font = Font::new(Family::Mono, 12.0, Weight::Regular);
    let lines = tools_path_wrap(path, r.w);
    for (i, line) in lines.iter().take(max_lines).enumerate() {
        let rect = Rect::new(r.x, r.y + i as f32 * 18.0, r.w, 18.0);
        if i + 1 == max_lines && lines.len() > max_lines {
            c.text_ellipsis(&format!("{line}…"), rect, font, color, HAlign::Left, VAlign::Top);
        } else {
            c.text(line, rect, font, color, HAlign::Left, VAlign::Top);
        }
    }
}

/// Left-hand tool cards, top to bottom. Only drawn when a second tool is registered; each
/// card carries its own state dot, and the selected card gets the accent tile.
fn paint_tool_rail(c: &mut Canvas, vm: &ToolsVm, g: &ToolsGeometry) {
    if let Some(r) = g.rail_title {
        c.text(t("tools.rail.title"), r, body(12.0, Weight::Medium), MUTED, HAlign::Left, VAlign::Middle);
    }
    let active = vm.active_index();
    for (i, (item, r)) in vm.catalog.iter().zip(g.rail_items.iter()).enumerate() {
        let selected = i == active;
        let hover = vm.hover == Some(Hit::ToolsItem(i));
        let pressed = vm.pressed == Some(Hit::ToolsItem(i));
        let focused = g.focused_hit(vm) == Some(Hit::ToolsItem(i));
        let (bg, border) = if selected {
            if pressed {
                (WARM_ACTIVE, mix(ACCENT, BORDER, 110))
            } else if hover {
                (mix(SURFACE_WARM, SURFACE, 205), mix(ACCENT, BORDER, 110))
            } else {
                (mix(SURFACE_WARM, SURFACE, 185), mix(ACCENT, BORDER, 95))
            }
        } else if pressed {
            (mix(SURFACE_WARM, SURFACE, 190), BORDER)
        } else if hover {
            (mix(SURFACE_WARM, SURFACE, 120), BORDER)
        } else {
            (mix(SURFACE_WARM, SURFACE, 72), BORDER_SOFT)
        };
        c.fill_round_rect(*r, 14.0, bg);
        c.stroke_round_rect(*r, 14.0, border, 1.0);

        let tile = Rect::new(r.x + 12.0, r.cy() - 18.0, 36.0, 36.0);
        let tile_bg = if selected {
            ACCENT
        } else if pressed || hover {
            mix(SURFACE_WARM, SURFACE, 185)
        } else {
            mix(SURFACE_WARM, SURFACE, 140)
        };
        c.fill_round_rect(tile, 11.0, tile_bg);
        let rail_icon = match i {
            1 => Icon::Sliders,
            2 => match vm.export.as_ref().map(|e| e.mode) {
                Some(TransferMode::Import) => Icon::Import,
                _ => Icon::Export,
            },
            _ => Icon::Tools,
        };
        icons::draw(c, rail_icon, Rect::new(tile.cx() - 9.0, tile.cy() - 9.0, 18.0, 18.0), if selected { ACCENT_ON } else { ACCENT }, 1.8);

        let tx = tile.right() + 10.0;
        let tw = (r.right() - 12.0 - tx).max(40.0);
        c.text_ellipsis(&item.name, Rect::new(tx, r.y + 13.0, tw, 20.0), body(13.5, Weight::Semibold), if selected { FG } else { FG2 }, HAlign::Left, VAlign::Middle);
        // Tone lives in the small dot; the summary text stays quieter than the tool name.
        c.fill_circle(tx + 3.0, r.y + 44.0, 3.0, item.tone.icon());
        c.text_ellipsis(&item.summary, Rect::new(tx + 12.0, r.y + 35.0, (tw - 12.0).max(20.0), 18.0), body(11.5, Weight::Regular), if selected { FG2 } else { MUTED }, HAlign::Left, VAlign::Middle);
        if focused {
            draw_focus_ring(c, *r, 14.0, argb(150, ACCENT));
        }
    }
}

/// Complete Tools overlay (scrim + dialog), for standalone callers and tests.
pub fn paint_tools(c: &mut Canvas, vm: &ToolsVm, g: &ToolsGeometry, width: f32, height: f32) {
    super::view_overlay::paint_modal_dim(c, width, height);
    paint_tools_surface(c, vm, g);
}

/// Dialog pixels only; the controller composites this above a cached dimmed page.
pub fn paint_tools_surface(c: &mut Canvas, vm: &ToolsVm, g: &ToolsGeometry) {
    let p = g.panel;
    shadow(c, p, 24.0, 4);
    c.fill_round_rect(p, 24.0, SURFACE);
    c.stroke_round_rect(p, 24.0, BORDER_SOFT, 1.0);

    icons::draw(c, Icon::Tools, g.icon, ACCENT, 1.8);
    c.text(t("tools.title"), Rect::new(g.icon.right() + 9.0, g.title_y, 280.0, 24.0), body(18.0, Weight::Semibold), FG, HAlign::Left, VAlign::Middle);

    // Quiet ghost close button; disabled while a scan/install is in flight.
    let close_hover = g.close_enabled && vm.hover == Some(Hit::ToolsClose);
    let close_pressed = g.close_enabled && vm.pressed == Some(Hit::ToolsClose);
    if close_hover || close_pressed {
        c.fill_round_rect(g.close_btn, 10.0, if close_pressed { WARM_ACTIVE } else { SURFACE_WARM });
    }
    let close_col = if !g.close_enabled { apply_muted(MUTED) } else if close_hover { FG } else { MUTED };
    icons::draw(c, Icon::X, Rect::new(g.close_btn.cx() - 8.0, g.close_btn.cy() - 8.0, 16.0, 16.0), close_col, 1.8);

    paint_tool_rail(c, vm, g);

    let card_bg = mix(SURFACE_WARM, SURFACE, 92);
    let card = g.card;
    c.fill_round_rect(card, 16.0, card_bg);
    c.stroke_round_rect(card, 16.0, BORDER_SOFT, 1.0);

    if vm.selected == 1 {
        if let (Some(inj), Some(ig)) = (vm.injector.as_ref(), g.injector.as_ref()) {
            paint_injector(c, vm, g, ig, inj, card_bg);
            return;
        }
    }
    if vm.selected == 2 {
        if let (Some(exp), Some(eg)) = (vm.export.as_ref(), g.export.as_ref()) {
            paint_export(c, vm, g, eg, exp);
            return;
        }
    }

    // Tool tile: spinner while working; the check tint is reserved for a just-finished install.
    // A healthy install is already announced by the green status pill and update line.
    let just_installed = matches!(&vm.phase, ToolsPhase::Installed(v) if v.just_installed);
    let busy = matches!(vm.phase, ToolsPhase::Scanning | ToolsPhase::Installing);
    let tile_bg = if just_installed { CURRENT_PILL_BG } else { mix(SURFACE_WARM, SURFACE, 165) };
    let tile_icon = if just_installed { CURRENT_TEXT } else { ACCENT };
    c.fill_round_rect(g.tile, 14.0, tile_bg);
    if busy {
        icons::draw_spinner(c, Rect::new(g.tile.cx() - 10.0, g.tile.cy() - 10.0, 20.0, 20.0), ACCENT, 1.9, vm.spin_angle);
    } else if just_installed {
        icons::draw(c, Icon::CheckCircle, Rect::new(g.tile.cx() - 12.0, g.tile.cy() - 12.0, 24.0, 24.0), tile_icon, 1.8);
    } else {
        icons::draw(c, Icon::Tools, Rect::new(g.tile.cx() - 12.0, g.tile.cy() - 12.0, 24.0, 24.0), tile_icon, 1.8);
    }

    let pill = g.status_pill;
    let (pill_bg, pill_border, pill_fg) = match &vm.phase {
        ToolsPhase::Scanning | ToolsPhase::Installing => (SURFACE_WARM, BORDER_SOFT, INFO_TEXT),
        ToolsPhase::Installed(_) => (CURRENT_PILL_BG, CURRENT_PILL_BORDER, CURRENT_TEXT),
        ToolsPhase::InstallFailed(_) | ToolsPhase::Broken(_) => (mix(WARN, SURFACE, 30), mix(WARN, SURFACE, 80), WARN_TEXT),
        ToolsPhase::NotInstalled | ToolsPhase::Unsupported => (mix(SURFACE_WARM, SURFACE, 150), BORDER_SOFT, FG2),
    };
    c.fill_round_rect(pill, pill.h / 2.0, pill_bg);
    c.stroke_round_rect(pill, pill.h / 2.0, pill_border, 1.0);
    c.text(tools_status_label(&vm.phase), pill, body(12.5, Weight::Medium), pill_fg, HAlign::Center, VAlign::Middle);

    let active_tool = vm.active_tool();
    let name = active_tool.map(|t| t.name.as_str()).unwrap_or_else(|| t("tools.name"));
    let tagline = active_tool.map(|t| t.tagline.as_str()).unwrap_or_else(|| t("tools.tagline"));
    let name_w = (g.status_pill.x - 12.0 - (g.tile.right() + 14.0)).max(80.0);
    c.text_ellipsis(name, Rect::new(g.tile.right() + 14.0, g.name_y, name_w, 24.0), body(17.5, Weight::Semibold), FG, HAlign::Left, VAlign::Middle);
    c.text_ellipsis(tagline, Rect::new(g.tile.right() + 14.0, g.tagline_y, name_w, 19.0), body(12.5, Weight::Regular), MUTED, HAlign::Left, VAlign::Middle);

    let cx = card.x + 24.0;
    let cw = card.w - 48.0;
    c.fill_rect(Rect::new(cx, g.divider_y, cw, 1.0), BORDER_SOFT);

    match &vm.phase {
        ToolsPhase::Scanning | ToolsPhase::Unsupported => {
            if let Some(r) = g.body {
                let text = if matches!(vm.phase, ToolsPhase::Scanning) { t("tools.scanning.body") } else { t("tools.unsupported.body") };
                c.paragraph(text, r.x, r.y, r.w, body(13.5, Weight::Regular), FG2, 21.0, 4);
            }
        }
        ToolsPhase::NotInstalled => {
            if let Some(r) = g.body {
                c.paragraph(t("tools.not_installed.body"), r.x, r.y, r.w, body(13.5, Weight::Regular), FG2, 21.0, 4);
            }
            if let Some(ib) = g.info_box {
                c.fill_round_rect(ib, 12.0, mix(SURFACE_WARM, SURFACE, 78));
                c.stroke_round_rect(ib, 12.0, BORDER_SOFT, 1.0);
            }
            if let Some(r) = g.info_line1 {
                c.paragraph(t("tools.not_installed.info_source"), r.x, r.y, r.w, body(12.5, Weight::Regular), FG2, 18.0, 2);
            }
            if let Some(r) = g.info_line2 {
                c.paragraph(t("tools.not_installed.info_location"), r.x, r.y, r.w, body(12.5, Weight::Regular), MUTED, 18.0, 3);
            }
        }
        ToolsPhase::Installing => {
            if let Some(r) = g.body {
                c.paragraph(t("tools.installing.title"), r.x, r.y, r.w, body(14.0, Weight::Medium), FG, 22.0, 2);
            }
            if let Some(r) = g.detail {
                let detail = format!("{}\n{}", t("tools.installing.body"), t("tools.installing.no_cancel"));
                c.paragraph(&detail, r.x, r.y, r.w, body(12.5, Weight::Regular), MUTED, 19.0, 6);
            }
        }
        ToolsPhase::InstallFailed(f) | ToolsPhase::Broken(f) => {
            let broken = matches!(vm.phase, ToolsPhase::Broken(_));
            if let Some(r) = g.body {
                c.paragraph(&f.message, r.x, r.y, r.w, body(13.5, Weight::Regular), if broken { DANGER_TEXT } else { FG2 }, 21.0, 4);
            }
            if let (Some(path), Some(ib), Some(r)) = (f.binary_path.as_deref(), g.info_box, g.info_line1) {
                c.fill_round_rect(ib, 12.0, mix(SURFACE_WARM, SURFACE, 72));
                c.stroke_round_rect(ib, 12.0, BORDER_SOFT, 1.0);
                paint_path_lines(c, path, r, FG2, TOOLS_PATH_MAX_LINES);
            }
        }
        ToolsPhase::Installed(inst) => paint_installed(c, vm, g, inst, card_bg, cx),
    }

    paint_footer(c, vm, g);
}

fn tone_text(tone: Tone) -> u32 {
    match tone {
        Tone::Neutral => MUTED,
        Tone::Info => INFO_TEXT,
        Tone::Success => SUCCESS_TEXT,
        Tone::Warning => WARN_TEXT,
        Tone::Error => DANGER_TEXT,
    }
}

/// Workspace for the settings injector: five closed dropdown rows followed by a scope /
/// warning / result line. The dropdown list paints last so it can float above neighbouring
/// rows; its geometry comes from the same `InjectorGeometry` used for hit testing.
fn paint_injector(c: &mut Canvas, vm: &ToolsVm, g: &ToolsGeometry, ig: &InjectorGeometry, inj: &InjectorVm, card_bg: u32) {
    let card = g.card;
    let tile_bg = mix(SURFACE_WARM, SURFACE, 165);
    c.fill_round_rect(g.tile, 14.0, tile_bg);
    icons::draw(c, Icon::Sliders, Rect::new(g.tile.cx() - 12.0, g.tile.cy() - 12.0, 24.0, 24.0), ACCENT, 1.8);
    let pill = g.status_pill;
    let (pill_bg, pill_border, pill_fg) = match inj.summary_tone {
        Tone::Success => (CURRENT_PILL_BG, CURRENT_PILL_BORDER, CURRENT_TEXT),
        Tone::Warning | Tone::Error => (mix(WARN, SURFACE, 30), mix(WARN, SURFACE, 80), WARN_TEXT),
        Tone::Info => (mix(SURFACE_WARM, SURFACE, 150), BORDER_SOFT, INFO_TEXT),
        Tone::Neutral => (mix(SURFACE_WARM, SURFACE, 150), BORDER_SOFT, FG2),
    };
    c.fill_round_rect(pill, pill.h / 2.0, pill_bg);
    c.stroke_round_rect(pill, pill.h / 2.0, pill_border, 1.0);
    c.text_ellipsis(&inj.summary, pill, body(12.5, Weight::Medium), pill_fg, HAlign::Center, VAlign::Middle);

    let active_tool = vm.active_tool();
    let name = active_tool.map(|t| t.name.as_str()).unwrap_or("");
    let tagline = active_tool.map(|t| t.tagline.as_str()).unwrap_or("");
    let name_w = (g.status_pill.x - 12.0 - (g.tile.right() + 14.0)).max(80.0);
    c.text_ellipsis(name, Rect::new(g.tile.right() + 14.0, g.name_y, name_w, 24.0), body(17.5, Weight::Semibold), FG, HAlign::Left, VAlign::Middle);
    c.text_ellipsis(tagline, Rect::new(g.tile.right() + 14.0, g.tagline_y, name_w, 19.0), body(12.5, Weight::Regular), MUTED, HAlign::Left, VAlign::Middle);

    let cx = card.x + 24.0;
    let cw = card.w - 48.0;
    c.fill_rect(Rect::new(cx, g.divider_y, cw, 1.0), BORDER_SOFT);

    let focused = g.focused_hit(vm);
    let dropdown_open = inj.open_row.is_some();
    for (i, (row, rg)) in inj.rows.iter().zip(ig.rows.iter()).enumerate() {
        let is_open = inj.open_row == Some(i);
        let row_bg = if is_open { mix(SURFACE_WARM, SURFACE, 112) } else { mix(SURFACE_WARM, SURFACE, 46) };
        c.fill_round_rect(rg.row, 12.0, row_bg);
        c.stroke_round_rect(rg.row, 12.0, if is_open { mix(ACCENT, BORDER, 120) } else { BORDER_SOFT }, 1.0);
        c.text_ellipsis(&row.title, rg.title, body(13.5, Weight::Semibold), FG, HAlign::Left, VAlign::Middle);
        c.text_ellipsis(&row.raw_path, rg.raw_path, Font::new(Family::Mono, 10.5, Weight::Regular), MUTED, HAlign::Left, VAlign::Middle);

        // Closed dropdown control: friendly label plus the exact raw string from the mapping.
        let sel = rg.select;
        let hover = vm.hover == Some(Hit::ToolsInjectOpen(i));
        let pressed = vm.pressed == Some(Hit::ToolsInjectOpen(i));
        let sel_bg = if is_open || pressed { WARM_ACTIVE } else if hover { SURFACE_WARM } else { SURFACE };
        let sel_border = if is_open || hover { mix(ACCENT, BORDER, 125) } else { BORDER };
        c.fill_round_rect(sel, 9.0, sel_bg);
        c.stroke_round_rect(sel, 9.0, sel_border, 1.0);
        let label = injector_option_label(row.field, row.staged.as_deref(), row.owned.is_some());
        let label_col = if row.staged.is_some() { FG } else { FG2 };
        c.text_ellipsis(&label, Rect::new(sel.x + 10.0, sel.y, sel.w - 38.0, sel.h), body(12.5, if row.staged.is_some() { Weight::Medium } else { Weight::Regular }), label_col, HAlign::Left, VAlign::Middle);
        icons::draw(c, Icon::ChevronDown, Rect::new(sel.right() - 26.0, sel.cy() - 8.0, 16.0, 16.0), if is_open { ACCENT } else { MUTED }, 1.8);
        if !dropdown_open && focused == Some(Hit::ToolsInjectOpen(i)) {
            draw_focus_ring(c, sel, 9.0, argb(150, ACCENT));
        }

        // Live ownership / conflict status, never inferred from our own previous paint.
        let col = tone_text(row.tone);
        c.fill_circle(rg.status.x + 4.0, rg.status.cy(), 2.8, row.tone.icon());
        c.text_ellipsis(&row.status, Rect::new(rg.status.x + 13.0, rg.status.y, rg.status.w - 13.0, rg.status.h), body(11.5, Weight::Regular), col, HAlign::Left, VAlign::Middle);
    }

    if let Some(hr) = ig.hint {
        c.paragraph(&inj.message, hr.x, hr.y, hr.w, body(12.0, if inj.message_tone == Tone::Error || inj.message_tone == Tone::Success { Weight::Medium } else { Weight::Regular }), tone_text(inj.message_tone), 18.0, ig.hint_lines.max(1));
    }

    // Floating closed-preset list: painted above rows and footer, only while open.
    if let (Some(row), Some(panel)) = (inj.open_row.and_then(|i| inj.rows.get(i)), ig.options_panel) {
        shadow(c, panel, 11.0, 3);
        c.fill_round_rect(panel, 11.0, SURFACE);
        c.stroke_round_rect(panel, 11.0, BORDER, 1.0);
        for (k, raw_idx) in ig.option_indices.iter().enumerate() {
            let Some(r) = ig.options.get(k) else { continue; };
            let candidate = if *raw_idx == 0 { None } else { row.field.allowed().get(*raw_idx - 1).copied() };
            let selected = row.staged.as_deref() == candidate;
            let hit = Hit::ToolsInjectOption(inj.open_row.unwrap_or(0), *raw_idx);
            let hover = vm.hover == Some(hit);
            let pressed = vm.pressed == Some(hit);
            if hover || pressed || selected {
                c.fill_round_rect(*r, 7.0, if pressed { WARM_ACTIVE } else if hover { SURFACE_WARM } else { mix(SURFACE_WARM, SURFACE, 105) });
            }
            let label = injector_option_label(row.field, candidate, row.owned.is_some());
            // Selection already reads through accent colour, warm fill and the check mark.
            // Keep the heavier semibold weight off this densest lane: the longest closed label
            // (the raw bypassPermissions string plus its high-risk wording) otherwise clips.
            c.text_ellipsis(&label, Rect::new(r.x + 10.0, r.y, r.w - 38.0, r.h), body(12.5, if selected { Weight::Medium } else { Weight::Regular }), if selected { ACCENT } else { FG }, HAlign::Left, VAlign::Middle);
            if selected {
                icons::draw(c, Icon::Check, Rect::new(r.right() - 24.0, r.cy() - 8.0, 16.0, 16.0), ACCENT, 1.8);
            }
            if focused == Some(hit) {
                draw_focus_ring(c, *r, 7.0, argb(150, ACCENT));
            }
        }
    }

    // Workspace-local action bar: viewer on the left; restore-all and primary apply on the
    // right. It belongs to this injector card only and sits above the installer-style footer.
    let _ = card_bg;
    if let Some(r) = ig.apply_btn {
        let sep = Rect::new(cx, r.y - 16.0, cw, 1.0);
        c.fill_rect(sep, BORDER_SOFT);
    }
    if let Some(r) = ig.viewer_btn {
        let st = BtnState::under(SURFACE)
            .hover(vm.hover == Some(Hit::ToolsInjectViewer) && !dropdown_open)
            .pressed(vm.pressed == Some(Hit::ToolsInjectViewer) && !dropdown_open)
            .focused(focused == Some(Hit::ToolsInjectViewer));
        draw_button(c, r, ButtonStyle::Outline, Some(Icon::Lock), t("inject.action.viewer"), 13.5, 16.0, 7.0, 14.0, 16.0, &st);
    }
    if let Some(r) = ig.restore_btn {
        let enabled = inj.can_restore_all && !dropdown_open;
        let st = BtnState::under(SURFACE)
            .disabled(!enabled)
            .hover(enabled && vm.hover == Some(Hit::ToolsInjectRestoreAll))
            .pressed(enabled && vm.pressed == Some(Hit::ToolsInjectRestoreAll))
            .focused(focused == Some(Hit::ToolsInjectRestoreAll));
        draw_button(c, r, ButtonStyle::Outline, None, t("inject.action.restore"), 14.0, 18.0, 8.0, 16.0, 16.0, &st);
    }
    if let Some(r) = ig.apply_btn {
        let enabled = inj.can_apply && !dropdown_open;
        let st = BtnState::under(SURFACE)
            .disabled(!enabled)
            .hover(enabled && vm.hover == Some(Hit::ToolsInjectApply))
            .pressed(enabled && vm.pressed == Some(Hit::ToolsInjectApply))
            .focused(focused == Some(Hit::ToolsInjectApply));
        draw_button(c, r, ButtonStyle::Primary, None, t("inject.action.apply"), 14.0, 18.0, 8.0, 18.0, 16.0, &st);
    }

    // Full status explanation on hover. The status lane already uses most of a row; when a
    // translation or a long on-disk value still exceeds it, this native-painted tooltip wraps
    // the complete sentence above neighbouring rows. It is transient and never takes focus.
    if !dropdown_open {
        if let Some(Hit::ToolsInjectInfo(i)) = vm.hover {
            if let (Some(row), Some(rg)) = (inj.rows.get(i), ig.rows.get(i)) {
                let font = body(12.5, Weight::Regular);
                let max_w = (cw - 16.0).max(120.0);
                let pad_x = 12.0f32;
                let pad_y = 8.0f32;
                let line_h = 18.0f32;
                // Keep the bubble inside the card. Regular status strings take one or two lines;
                // only pathological external values can hit the cap, and the last line then ends
                // in an ellipsis instead of spilling outside the workspace.
                let below = rg.row.bottom() + 5.0;
                let room = (card.bottom() - 8.0 - below - pad_y * 2.0).max(line_h);
                let max_lines = ((room / line_h).floor() as usize).max(1);
                let mut measure = |s: &str| c.text_width(s, font);
                let mut lines = wrap_lines(&row.status, max_w - pad_x * 2.0, usize::MAX, &mut measure);
                let clipped = lines.len() > max_lines;
                lines.truncate(max_lines);
                let mut text_w = lines.iter().map(|s| c.text_width(s, font)).fold(0.0f32, f32::max);
                if clipped {
                    if let Some(last) = lines.last_mut() {
                        while !last.is_empty() && c.text_width(&format!("{last}…"), font) > max_w - pad_x * 2.0 {
                            last.pop();
                        }
                        last.push('…');
                        text_w = text_w.max(c.text_width(last, font));
                    }
                }
                let tip = Rect::new(rg.status.x, below, (text_w.ceil() + pad_x * 2.0).min(max_w), lines.len() as f32 * line_h + pad_y * 2.0);
                shadow(c, tip, 9.0, 3);
                c.fill_round_rect(tip, 9.0, FG);
                c.stroke_round_rect(tip, 9.0, FG, 1.0);
                for (k, line) in lines.iter().enumerate() {
                    let line_rect = Rect::new(tip.x + pad_x, tip.y + pad_y + k as f32 * line_h, tip.w - pad_x * 2.0, line_h);
                    c.text(line, line_rect, font, SURFACE, HAlign::Left, VAlign::Middle);
                }
            }
        }
    }
}

/// Painted chassis behind a compact native EDIT: warm input fill, rounded border and the
/// shared accent glow while focused. The native child paints only the text line on top.
fn paint_export_input(c: &mut Canvas, r: Rect, focused: bool, enabled: bool) {
    let radius = 10.0;
    if focused {
        let glow = Rect::new(r.x - 3.0, r.y - 3.0, r.w + 6.0, r.h + 6.0);
        c.stroke_round_rect(glow, radius + 3.0, FOCUS_RING, 3.5);
    }
    c.fill_round_rect(r, radius, super::view_editor::INPUT_BG);
    if focused {
        c.stroke_round_rect(r, radius, ACCENT, 1.5);
    } else if enabled {
        c.stroke_round_rect(r, radius, BORDER, 1.0);
    } else {
        c.stroke_round_rect(r, radius, BORDER_SOFT, 1.0);
    }
}

/// One segment of the header's recessed Export | Import switch. Mirrors the Settings scheme
/// selector: selected segment is a raised Surface pill with accent semibold text, the other
/// stays quiet Medium text. Both segments are real buttons with their own hover/focus ring.
fn paint_transfer_mode_button(c: &mut Canvas, r: Rect, label: &str, selected: bool, hover: bool, pressed: bool, focused: bool, enabled: bool) {
    let radius = 9.0;
    let face = r.inset(1.0, 1.0);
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
        c.fill_round_rect(face, radius, fill);
        c.stroke_round_rect(face, radius, if enabled { mix(ACCENT, BORDER, 110) } else { BORDER_SOFT }, 1.0);
    } else if enabled && (hover || pressed) {
        c.fill_round_rect(face, radius, if pressed { mix(SURFACE_WARM, WARM_ACTIVE, 150) } else { mix(SURFACE_WARM, SURFACE, 170) });
    }
    let color = if !enabled {
        mix(MUTED, SURFACE_WARM, 120)
    } else if selected {
        ACCENT_ACTIVE
    } else {
        FG2
    };
    c.text(label, r, body(13.0, if selected { Weight::Semibold } else { Weight::Medium }), color, HAlign::Center, VAlign::Middle);
    if focused && enabled {
        draw_focus_ring(c, face, radius, argb(140, ACCENT));
    }
}

/// Model-config transfer workspace (export and import share one form): header with the mode
/// switch, two quiet fields (path + optional ZIP password), one contextual guidance/result
/// lane, and a bottom action bar carrying the outcome pill just left of the primary button.
/// Native EDIT children render the field text; it is never copied into the paint snapshot.
fn paint_export(c: &mut Canvas, vm: &ToolsVm, g: &ToolsGeometry, eg: &ExportGeometry, exp: &ExportVm) {
    let card = g.card;
    let enabled = !exp.busy;
    let focused = g.focused_hit(vm);
    let importing = exp.mode == TransferMode::Import;
    c.fill_round_rect(g.tile, 14.0, mix(SURFACE_WARM, SURFACE, 165));
    icons::draw(c, if importing { Icon::Import } else { Icon::Export }, Rect::new(g.tile.cx() - 12.0, g.tile.cy() - 12.0, 24.0, 24.0), ACCENT, 1.8);

    // Export | Import switch in one recessed track; the header's only right-hand control.
    let track = eg.mode_track;
    c.fill_round_rect(track, 10.0, if enabled { mix(SURFACE_WARM, SURFACE, 122) } else { mix(SURFACE_WARM, SURFACE, 70) });
    for (hit, rect, key, selected) in [
        (Hit::ToolsExportModeExport, eg.mode_export_btn, "export.mode.export", !importing),
        (Hit::ToolsExportModeImport, eg.mode_import_btn, "export.mode.import", importing),
    ] {
        paint_transfer_mode_button(
            c,
            rect,
            t(key),
            selected,
            enabled && vm.hover == Some(hit),
            enabled && vm.pressed == Some(hit),
            enabled && focused == Some(hit),
            enabled,
        );
    }

    let active_tool = vm.active_tool();
    let name = active_tool.map(|t| t.name.as_str()).unwrap_or("");
    let tagline = active_tool.map(|t| t.tagline.as_str()).unwrap_or("");
    // Only the mode switch occupies the header's right side, so its left edge bounds the
    // title/tagline lane. The outcome pill sits on the action bar below and never narrows it.
    let controls_left = eg.mode_track.x;
    let name_w = (controls_left - 12.0 - (g.tile.right() + 14.0)).max(80.0);
    c.text_ellipsis(name, Rect::new(g.tile.right() + 14.0, g.name_y, name_w, 24.0), body(17.5, Weight::Semibold), FG, HAlign::Left, VAlign::Middle);
    c.text_ellipsis(tagline, Rect::new(g.tile.right() + 14.0, g.tagline_y, name_w, 19.0), body(12.5, Weight::Regular), MUTED, HAlign::Left, VAlign::Middle);

    let cx = card.x + 24.0;
    let cw = card.w - 48.0;
    c.fill_rect(Rect::new(cx, g.divider_y, cw, 1.0), BORDER_SOFT);

    let label_col = |on: bool| if on { FG } else { apply_muted(FG) };
    let path_label_key = if importing { "import.field.path" } else { "export.field.path" };
    let hint_key = if importing { "import.field.password_hint" } else { "export.field.password_hint" };
    c.text_ellipsis(t(path_label_key), eg.path_label, body(13.0, Weight::Semibold), label_col(enabled), HAlign::Left, VAlign::Middle);
    c.text_ellipsis(t("export.field.password"), eg.password_label, body(13.0, Weight::Semibold), label_col(enabled), HAlign::Left, VAlign::Middle);
    c.text_ellipsis(t(hint_key), eg.password_hint, body(12.0, Weight::Regular), if enabled { MUTED } else { apply_muted(MUTED) }, HAlign::Right, VAlign::Middle);

    paint_export_input(c, eg.path_input, focused == Some(Hit::ToolsExportPath), enabled);
    paint_export_input(c, eg.password_input, focused == Some(Hit::ToolsExportPassword), enabled);
    if let Some(r) = eg.browse_btn {
        let st = BtnState::under(SURFACE)
            .disabled(!enabled)
            .hover(enabled && vm.hover == Some(Hit::ToolsExportBrowse))
            .pressed(enabled && vm.pressed == Some(Hit::ToolsExportBrowse))
            .focused(enabled && focused == Some(Hit::ToolsExportBrowse));
        draw_button(c, r, ButtonStyle::Outline, None, t("export.action.browse"), 13.0, 16.0, 6.0, 14.0, 10.0, &st);
    }

    let r = eg.message;
    let (icon, color) = match exp.message_tone {
        Tone::Success => (Icon::CheckCircle, SUCCESS_TEXT),
        Tone::Warning => (Icon::Alert, WARN_TEXT),
        Tone::Error => (Icon::Alert, DANGER_TEXT),
        Tone::Info => (Icon::Info, INFO_TEXT),
        Tone::Neutral => (Icon::Info, MUTED),
    };
    icons::draw(c, icon, Rect::new(r.x, r.y + 2.0, 15.0, 15.0), color, 1.8);
    c.paragraph(&exp.message, r.x + 23.0, r.y, (r.w - 23.0).max(80.0), body(12.5, Weight::Medium), color, 19.0, eg.message_lines.max(1));

    if let Some(sep) = eg.action_sep {
        c.fill_rect(sep, BORDER_SOFT);
    }
    // Outcome pill sits on the action bar directly left of the primary button (both export and
    // import share this slot), centred on the button's height so short labels read as one bar.
    let pill = g.status_pill;
    let (pill_bg, pill_border, pill_fg) = match exp.summary_tone {
        Tone::Success => (CURRENT_PILL_BG, CURRENT_PILL_BORDER, CURRENT_TEXT),
        Tone::Warning => (mix(WARN, SURFACE, 30), mix(WARN, SURFACE, 80), WARN_TEXT),
        Tone::Error => (mix(DANGER, SURFACE, 24), mix(DANGER, SURFACE, 80), DANGER_TEXT),
        Tone::Info => (mix(SURFACE_WARM, SURFACE, 150), BORDER_SOFT, INFO_TEXT),
        Tone::Neutral => (mix(SURFACE_WARM, SURFACE, 150), BORDER_SOFT, FG2),
    };
    c.fill_round_rect(pill, pill.h / 2.0, pill_bg);
    c.stroke_round_rect(pill, pill.h / 2.0, pill_border, 1.0);
    c.text_ellipsis(&exp.summary, pill, body(12.5, Weight::Medium), pill_fg, HAlign::Center, VAlign::Middle);
    if let Some(r) = eg.submit_btn {
        let armed = !importing && exp.overwrite_armed && exp.can_export;
        let style = if armed { ButtonStyle::Danger } else { ButtonStyle::Primary };
        let label = if importing {
            if exp.busy { t("import.action.importing") } else { t("import.action.import") }
        } else if exp.busy {
            t("export.action.exporting")
        } else if armed {
            t("export.action.overwrite")
        } else {
            t("export.action.export")
        };
        // Busy keeps full-strength color so the in-progress label stays legible; the hit target
        // is absent while busy, so it cannot be activated again.
        let st = BtnState::under(SURFACE)
            .disabled(!exp.can_export && !exp.busy)
            .hover(exp.can_export && vm.hover == Some(Hit::ToolsExportSubmit))
            .pressed(exp.can_export && vm.pressed == Some(Hit::ToolsExportSubmit))
            .focused(exp.can_export && focused == Some(Hit::ToolsExportSubmit));
        draw_button(c, r, style, None, label, 14.0, 18.0, 8.0, 18.0, 8.0, &st);
    }
}

fn paint_reader_surface(c: &mut Canvas, vm: &ToolsVm, reader: &SettingsReaderVm, g: &SettingsReaderGeometry) {
    let p = g.panel;
    shadow(c, p, 24.0, 4);
    c.fill_round_rect(p, 24.0, SURFACE);
    c.stroke_round_rect(p, 24.0, BORDER_SOFT, 1.0);

    c.fill_round_rect(g.tile, 13.0, mix(SURFACE_WARM, SURFACE, 165));
    icons::draw(c, Icon::Sliders, Rect::new(g.tile.cx() - 11.0, g.tile.cy() - 11.0, 22.0, 22.0), ACCENT, 1.8);
    c.text("settings.json", Rect::new(g.tile.right() + 13.0, g.title_y, 440.0, 27.0), body(20.0, Weight::Semibold), FG, HAlign::Left, VAlign::Middle);
    // One quiet path line below the title; the warning strip directly underneath states
// that this is a read-only, unmasked view, so no third header line competes for space.
    c.text_ellipsis(&reader.path, Rect::new(g.tile.right() + 13.0, g.path_y + 1.0, (g.close_btn.x - 16.0 - (g.tile.right() + 13.0)).max(80.0), 17.0), Font::new(Family::Mono, 11.0, Weight::Regular), MUTED, HAlign::Left, VAlign::Middle);

    let xh = vm.hover == Some(Hit::ReaderClose);
    let xp = vm.pressed == Some(Hit::ReaderClose);
    if xh || xp {
        c.fill_round_rect(g.close_btn, 10.0, if xp { WARM_ACTIVE } else { SURFACE_WARM });
    }
    icons::draw(c, Icon::X, Rect::new(g.close_btn.cx() - 8.0, g.close_btn.cy() - 8.0, 16.0, 16.0), if xh { FG } else { MUTED }, 1.8);

    let wb = g.warning_box;
    let copy_failed = reader.copy_error.is_some();
    c.fill_round_rect(wb, 10.0, if copy_failed && !reader.copied { mix(DANGER, SURFACE, 20) } else { mix(WARN, SURFACE, 24) });
    c.stroke_round_rect(wb, 10.0, if copy_failed && !reader.copied { mix(DANGER, SURFACE, 78) } else { mix(WARN, SURFACE, 78) }, 1.0);
    let warning_col = if copy_failed && !reader.copied { DANGER_TEXT } else { WARN_TEXT };
    icons::draw(c, Icon::Alert, Rect::new(wb.x + 12.0, wb.cy() - 8.0, 16.0, 16.0), warning_col, 1.8);
    let warning_text = if copy_failed && !reader.copied { reader.copy_error.as_deref().unwrap_or("") } else { t("reader.warning") };
    c.text_ellipsis(warning_text, Rect::new(wb.x + 36.0, wb.y, wb.w - 48.0, wb.h), body(12.0, Weight::Medium), warning_col, HAlign::Left, VAlign::Middle);

    let vr = g.view;
    c.fill_round_rect(vr, 12.0, mix(SURFACE_WARM, SURFACE, 58));
    c.stroke_round_rect(vr, 12.0, BORDER_SOFT, 1.0);
    c.push_round_clip(vr.inset(1.0, 1.0), 11.0);
    if let Some(err) = reader.load_error.as_deref() {
        icons::draw(c, Icon::Alert, Rect::new(vr.x + 20.0, vr.y + 20.0, 18.0, 18.0), DANGER_TEXT, 1.8);
        c.paragraph(err, vr.x + 48.0, vr.y + 18.0, vr.w - 68.0, body(13.0, Weight::Regular), DANGER_TEXT, 21.0, 6);
    } else if reader.text.is_empty() {
        c.text(t("reader.empty"), Rect::new(vr.x + 18.0, vr.y + 14.0, vr.w - 36.0, 20.0), Font::new(Family::Mono, 12.0, Weight::Regular), MUTED, HAlign::Left, VAlign::Top);
    } else if reader.native_text {
        // The native read-only EDIT child sits above this painted viewport with the same
        // background. Nothing from the (possibly multi-megabyte) raw body goes through the
        // CPU paragraph rasterizer while that control is active.
    } else {
        c.paragraph(&reader.text, vr.x + 16.0, vr.y + 12.0 - g.scroll, vr.w - 32.0, Font::new(Family::Mono, 12.0, Weight::Regular), FG, g.line_h, usize::MAX);
    }
    c.pop_clip();
    if g.max_scroll > 0.0 && !reader.native_text {
        let track = Rect::new(vr.right() - 10.0, vr.y + 10.0, 4.0, vr.h - 20.0);
        c.fill_round_rect(track, 2.0, BORDER_SOFT);
        let thumb_h = (vr.h / g.content_h.max(1.0) * track.h).clamp(32.0, track.h);
        let thumb_y = track.y + (g.scroll / g.max_scroll) * (track.h - thumb_h);
        c.fill_round_rect(Rect::new(track.x, thumb_y, track.w, thumb_h), 2.0, mix(MUTED, BORDER, 100));
    }

    let lines = if reader.line_count > 0 { reader.line_count } else { reader.text.lines().count() };
    let meta = tf("reader.meta", &[("lines", &lines.to_string()), ("bytes", &reader.text.len().to_string())]);
    let meta = if g.max_scroll > 0.0 { format!("{meta}  ·  {}", t("reader.scroll_hint")) } else { meta };
    c.text_ellipsis(&meta, Rect::new(vr.x + 1.0, g.meta_y, (g.copy_btn.x - 18.0 - (vr.x + 1.0)).max(80.0), 18.0), body(12.0, Weight::Regular), MUTED, HAlign::Left, VAlign::Middle);
    let cst = BtnState::under(SURFACE)
        .disabled(!g.copy_enabled)
        .hover(g.copy_enabled && vm.hover == Some(Hit::ReaderCopyAll))
        .pressed(g.copy_enabled && vm.pressed == Some(Hit::ReaderCopyAll))
        .focused(false);
    let label = if reader.copied { t("reader.copied") } else { t("reader.copy") };
    draw_button(c, g.copy_btn, ButtonStyle::Primary, Some(if reader.copied { Icon::Check } else { Icon::Copy }), label, 14.0, 17.0, 7.0, 16.0, 16.0, &cst);
}

/// Complete topmost read-only reader, including its dimming scrim, for standalone callers.
pub fn paint_reader(c: &mut Canvas, vm: &ToolsVm, reader: &SettingsReaderVm, g: &SettingsReaderGeometry, width: f32, height: f32) {
    super::view_overlay::paint_modal_dim(c, width, height);
    paint_reader_surface(c, vm, reader, g);
}

fn apply_muted(col: u32) -> u32 {
    mix(col, SURFACE, 95)
}

fn paint_footer(c: &mut Canvas, vm: &ToolsVm, g: &ToolsGeometry) {
    let focused = g.focused_hit(vm);
    if let Some(r) = g.primary_btn {
        let st = BtnState::under(SURFACE)
            .hover(vm.hover == Some(Hit::ToolsPrimary))
            .pressed(vm.pressed == Some(Hit::ToolsPrimary))
            .focused(focused == Some(Hit::ToolsPrimary));
        let label = match &vm.phase {
            ToolsPhase::InstallFailed(_) => t("tools.retry.button"),
            ToolsPhase::Installed(inst) if inst.path_repair => t("tools.path.add"),
            ToolsPhase::Broken(f) if f.retryable => t("tools.repair.button"),
            _ => t("tools.install.button"),
        };
        draw_button(c, r, ButtonStyle::Primary, None, label, 14.0, 18.0, 8.0, 20.0, 16.0, &st);
    }
    if let Some(r) = g.secondary_btn {
        let st = BtnState::under(SURFACE)
            .hover(vm.hover == Some(Hit::ToolsDone))
            .pressed(vm.pressed == Some(Hit::ToolsDone))
            .focused(focused == Some(Hit::ToolsDone));
        draw_button(c, r, ButtonStyle::Soft, None, t("tools.close"), 14.0, 18.0, 8.0, 16.0, 16.0, &st);
    }
    if let Some(r) = g.done_btn {
        let st = BtnState::under(SURFACE)
            .hover(vm.hover == Some(Hit::ToolsDone))
            .pressed(vm.pressed == Some(Hit::ToolsDone))
            .focused(focused == Some(Hit::ToolsDone));
        draw_button(c, r, ButtonStyle::Primary, None, t("tools.done"), 14.0, 18.0, 8.0, 16.0, 16.0, &st);
    }
}

fn paint_installed(c: &mut Canvas, vm: &ToolsVm, g: &ToolsGeometry, inst: &ToolsInstalledVm, card_bg: u32, cx: f32) {
    if let Some(r) = g.version_label {
        c.text(t("tools.version.label"), r, body(12.0, Weight::Medium), MUTED, HAlign::Left, VAlign::Middle);
    }
    if let Some(r) = g.version_value {
        c.text_ellipsis(&inst.version, r, Font::new(Family::Mono, 19.0, Weight::Semibold), FG, HAlign::Left, VAlign::Middle);
    }
    if let Some(r) = g.source_label {
        let source = tf("tools.source_label", &[("source", &inst.source_label)]);
        c.text_ellipsis(&source, r, body(12.0, Weight::Regular), MUTED, HAlign::Right, VAlign::Middle);
    }
    if let Some(r) = g.path_label {
        c.text(t("tools.path.label"), r, body(12.0, Weight::Medium), MUTED, HAlign::Left, VAlign::Middle);
    }
    let path_bg = mix(SURFACE_WARM, SURFACE, 70);
    if let Some(pb) = g.path_box {
        c.fill_round_rect(pb, 12.0, path_bg);
        c.stroke_round_rect(pb, 12.0, BORDER_SOFT, 1.0);
    }
    if let Some(r) = g.path_text {
        paint_path_lines(c, &inst.binary_path, r, FG, TOOLS_PATH_MAX_LINES);
    }
    if let Some(r) = g.copy_btn {
        let st = BtnState::under(path_bg)
            .hover(vm.hover == Some(Hit::ToolsCopyPath))
            .pressed(vm.pressed == Some(Hit::ToolsCopyPath))
            .focused(g.focused_hit(vm) == Some(Hit::ToolsCopyPath));
        let label = if vm.copied { t("tools.path.copied") } else { t("tools.path.copy") };
        draw_button(c, r, ButtonStyle::Outline, Some(if vm.copied { Icon::Check } else { Icon::Copy }), label, 13.0, 16.0, 6.0, 12.0, 16.0, &st);
    }
    if let (Some(r), Some((note, tone))) = (g.note, inst.note.as_ref()) {
        let (icon, color) = match tone {
            Tone::Success => (Icon::CheckCircle, SUCCESS_TEXT),
            Tone::Warning => (Icon::Alert, WARN_TEXT),
            Tone::Error => (Icon::Alert, DANGER_TEXT),
            Tone::Info => (Icon::Info, INFO_TEXT),
            Tone::Neutral => (Icon::Info, MUTED),
        };
        icons::draw(c, icon, Rect::new(r.x, r.y + 2.0, 15.0, 15.0), color, 1.8);
        c.paragraph(note, r.x + 23.0, r.y, r.w - 23.0, body(12.0, Weight::Medium), color, 18.0, g.note_lines.max(1));
    }
    if let Some(sep) = g.update_sep {
        c.fill_rect(sep, BORDER_SOFT);
    }
    if let Some(row) = g.update_row {
        let icon_r = Rect::new(cx, row.cy() - 8.0, 17.0, 17.0);
        let (label, color) = match &inst.update {
            ToolsUpdateVm::Checking => {
                icons::draw_spinner(c, icon_r, ACCENT, 1.8, vm.spin_angle);
                (t("tools.update.checking").to_string(), FG2)
            }
            ToolsUpdateVm::UpToDate { .. } => {
                icons::draw(c, Icon::CheckCircle, icon_r, SUCCESS_TEXT, 1.8);
                (t("tools.update.current").to_string(), SUCCESS_TEXT)
            }
            ToolsUpdateVm::Available { latest } => {
                icons::draw(c, Icon::ArrowUp, icon_r, ACCENT, 1.8);
                (tf("tools.update.available", &[("version", latest)]), ACCENT)
            }
            ToolsUpdateVm::Unknown { .. } => {
                icons::draw(c, Icon::Alert, icon_r, WARN_TEXT, 1.8);
                (t("tools.update.unknown").to_string(), WARN_TEXT)
            }
        };
        c.text_ellipsis(&label, row, body(13.5, Weight::Medium), color, HAlign::Left, VAlign::Middle);
    }
    if let Some(r) = g.update_detail {
        let detail = match &inst.update {
            ToolsUpdateVm::Checking => t("tools.update.detail.checking").to_string(),
            ToolsUpdateVm::UpToDate { .. } => tf("tools.update.detail.up_to_date", &[("version", &inst.version)]),
            ToolsUpdateVm::Available { .. } => tf("tools.update.detail.available", &[("version", &inst.version)]),
            ToolsUpdateVm::Unknown { detail } => detail.clone(),
        };
        c.paragraph(&detail, r.x, r.y, r.w, body(12.5, Weight::Regular), MUTED, 19.0, g.update_detail_lines.max(1));
    }
    if let Some(r) = g.refresh_btn {
        let busy = matches!(inst.update, ToolsUpdateVm::Checking);
        let st = BtnState::under(card_bg)
            .disabled(busy)
            .hover(vm.hover == Some(Hit::ToolsRefresh))
            .pressed(vm.pressed == Some(Hit::ToolsRefresh))
            .focused(g.focused_hit(vm) == Some(Hit::ToolsRefresh));
        draw_button(c, r, ButtonStyle::Outline, Some(Icon::Refresh), t("tools.update.recheck"), 13.0, 15.0, 6.0, 12.0, 16.0, &st);
    }
    }

#[cfg(test)]
mod tests {
    use super::*;
    use claude_switch::i18n::{self, Lang};

    fn installed() -> ToolsInstalledVm {
        ToolsInstalledVm {
            version: "2.1.353".into(),
            binary_path: r"C:\Users\alice\AppData\Local\Programs\Claude\一个很长的测试目录\claude.exe".into(),
            source_label: t("tools.source.native").into(),
            update: ToolsUpdateVm::UpToDate { latest: "2.1.353".into() },
            note: Some((t("tools.note.multiple").into(), Tone::Info)),
            just_installed: false,
            path_repair: false,
        }
    }

    /// Every Tools state paints through real GDI at the smallest supported window, a HiDPI
    /// size, and both shipped languages. Geometry and hit testing are asserted separately.
    #[test]
    fn paints_every_tools_state_in_both_languages() {
        for lang in [Lang::En, Lang::ZhCn] {
            i18n::with_lang(lang, || {
                let mut checking = installed();
                checking.update = ToolsUpdateVm::Checking;
                let mut available = installed();
                available.update = ToolsUpdateVm::Available { latest: "2.2.0".into() };
                let mut unknown = installed();
                unknown.update = ToolsUpdateVm::Unknown { detail: t("tools.update.reason.timeout").into() };
                let mut fresh = installed();
                fresh.just_installed = true;
                fresh.note = Some((t("tools.note.install_complete_path").into(), Tone::Success));
                let mut repair = installed();
                repair.path_repair = true;
                repair.note = Some((t("tools.note.path_missing").into(), Tone::Warning));
                let states = vec![
                    ToolsVm { phase: ToolsPhase::Scanning, spin_angle: 42.0, ..Default::default() },
                    ToolsVm { phase: ToolsPhase::Unsupported, ..Default::default() },
                    ToolsVm { phase: ToolsPhase::NotInstalled, hover: Some(Hit::ToolsPrimary), pressed: Some(Hit::ToolsPrimary), focus: Some(0), ..Default::default() },
                    ToolsVm { phase: ToolsPhase::Installing, spin_angle: 126.0, ..Default::default() },
                    ToolsVm { phase: ToolsPhase::Installed(installed()), copied: true, hover: Some(Hit::ToolsRefresh), focus: Some(1), ..Default::default() },
                    ToolsVm { phase: ToolsPhase::Installed(checking), ..Default::default() },
                    ToolsVm { phase: ToolsPhase::Installed(available), focus: Some(2), ..Default::default() },
                    ToolsVm { phase: ToolsPhase::Installed(unknown), ..Default::default() },
                    ToolsVm { phase: ToolsPhase::Installed(fresh), ..Default::default() },
                    ToolsVm { phase: ToolsPhase::Installed(repair), focus: Some(2), ..Default::default() },
                    ToolsVm { phase: ToolsPhase::InstallFailed(ToolsFailureVm { message: t("tools.error.verify").into(), binary_path: None, retryable: true }), hover: Some(Hit::ToolsPrimary), ..Default::default() },
                    ToolsVm { phase: ToolsPhase::Broken(ToolsFailureVm { message: t("tools.error.broken").into(), binary_path: Some(r"C:\missing\claude.exe".into()), retryable: false }), ..Default::default() },
                    ToolsVm { phase: ToolsPhase::Broken(ToolsFailureVm { message: t("tools.error.broken_native").into(), binary_path: Some(r"C:\Users\alice\.local\bin\claude.exe".into()), retryable: true }), ..Default::default() },
                ];
                for vm in &states {
                    for (w, h, scale) in [(1000.0f32, 720.0f32, 1.0f32), (1252.0, 920.0, 1.5)] {
                        let g = tools_layout(w, h, vm);
                        let mut c = Canvas::new((w * scale) as i32, (h * scale) as i32, scale);
                        c.clear(BG);
                        paint_tools(&mut c, vm, &g, w, h);
                    }
                }
            });
        }
    }

    /// With two or more registered tools the rail paints every card, its semantic dot, and the
    /// selected/hover/focus treatments at the smallest supported window and at HiDPI. The real
    /// catalog still has one entry (which hides the rail); this synthetic catalog verifies the
    /// shared layout is ready for the next tool without inventing a product in the UI.
    #[test]
    fn paints_catalog_rail_cards_and_interaction_states_in_both_languages() {
        for lang in [Lang::En, Lang::ZhCn] {
            i18n::with_lang(lang, || {
                let catalog = vec![
                    ToolCatalogItemVm { name: t("tools.name").into(), tagline: t("tools.tagline").into(), summary: t("tools.item.installed").replace("{version}", "2.1.353"), tone: Tone::Success },
                    ToolCatalogItemVm { name: "Second tool".into(), tagline: "Another local utility".into(), summary: t("tools.status.not_installed").into(), tone: Tone::Neutral },
                    ToolCatalogItemVm { name: "A longer third tool name".into(), tagline: "Wraps safely".into(), summary: t("tools.status.scanning").into(), tone: Tone::Info },
                    ToolCatalogItemVm { name: "Fourth tool".into(), tagline: "Needs attention".into(), summary: t("tools.status.failed").into(), tone: Tone::Warning },
                    ToolCatalogItemVm { name: "Fifth tool".into(), tagline: "Fifth workspace".into(), summary: t("tools.status.broken").into(), tone: Tone::Error },
                ];
                for selected in 0..catalog.len() {
                    for (hover, pressed, focus) in [
                        (None, None, None),
                        (Some(Hit::ToolsItem(selected)), None, None),
                        (None, Some(Hit::ToolsItem(selected)), None),
                        (Some(Hit::ToolsItem((selected + 1) % catalog.len())), None, Some(0)),
                    ] {
                        let vm = ToolsVm {
                            catalog: catalog.clone(),
                            selected,
                            phase: ToolsPhase::Installed(installed()),
                            hover,
                            pressed,
                            focus,
                            ..Default::default()
                        };
                        for (w, h, scale) in [(1000.0f32, 720.0f32, 1.0f32), (1252.0, 920.0, 1.5)] {
                            let g = tools_layout(w, h, &vm);
                            assert_eq!(g.rail_items.len(), catalog.len());
                            let mut c = Canvas::new((w * scale) as i32, (h * scale) as i32, scale);
                            c.clear(BG);
                            paint_tools(&mut c, &vm, &g, w, h);
                        }
                    }
                }
                // The single-tool surface also paints through the catalog-backed VM the controller uses.
                let one = ToolsVm { catalog: catalog[..1].to_vec(), selected: 0, phase: ToolsPhase::Installed(installed()), ..Default::default() };
                let g = tools_layout(1000.0, 720.0, &one);
                assert!(g.rail_items.is_empty());
                let mut c = Canvas::new(1000, 720, 1.0);
                c.clear(BG);
                paint_tools(&mut c, &one, &g, 1000.0, 720.0);
            });
        }
    }

    fn sample_injector_vm(open_row: Option<usize>) -> InjectorVm {
        use claude_switch::inject::{InjectorField as F, InjectorOwnership, InjectorValue};
        let owned = InjectorOwnership { field: F::DisableArtifact, written: "1".into(), original: None };
        let mut rows = Vec::new();
        for field in F::ALL {
            let is_owned = field == F::DisableArtifact;
            let title = match field {
                F::DisableArtifact => "inject.field.artifact",
                F::DefaultMode => "inject.field.mode",
                F::DisableNonessentialTraffic => "inject.field.traffic",
                F::HideAttribution => "inject.field.attribution",
                F::DisableAutoUpdater => "inject.field.autoupdater",
                F::AutoCompactWindow => "inject.field.compact",
            };
            let (observed, staged) = if is_owned {
                (InjectorValue::Text("1".into()), Some("1".into()))
            } else if field == F::DisableNonessentialTraffic {
                (InjectorValue::Text("0".into()), Some("0".into()))
            } else if field == F::HideAttribution {
                let hidden = claude_switch::inject::HIDDEN_ATTRIBUTION_JSON;
                (InjectorValue::Object(hidden.into()), Some(hidden.into()))
            } else if field == F::DisableAutoUpdater {
                (InjectorValue::Text("0".into()), None)
            } else {
                (InjectorValue::Text("default".into()), None)
            };
            rows.push(InjectorRowVm {
                field,
                title: t(title).into(),
                raw_path: field.json_path().into(),
                observed,
                owned: is_owned.then(|| owned.clone()),
                staged,
                status: if is_owned { t("inject.status.injected_absent").into() } else { tf("inject.status.external", &[("value", "\"on disk\"")]) },
                tone: if is_owned { Tone::Success } else { Tone::Info },
            });
        }
        InjectorVm {
            rows,
            open_row,
            summary: tf("tools.inject.summary.active", &[("count", "1")]),
            summary_tone: Tone::Success,
            dirty: true,
            can_apply: true,
            has_owned: true,
            can_restore_all: true,
            message: t("inject.hint.scope").into(),
            message_tone: Tone::Neutral,
        }
    }

    fn sample_injector_tools(inj: InjectorVm) -> ToolsVm {
        let mut vm = ToolsVm { selected: 1, injector: Some(inj), ..Default::default() };
        vm.catalog = vec![
            ToolCatalogItemVm { name: t("tools.name").into(), tagline: t("tools.tagline").into(), summary: t("tools.status.installed").into(), tone: Tone::Success },
            ToolCatalogItemVm { name: t("tools.inject.name").into(), tagline: t("tools.inject.tagline").into(), summary: vm.injector.as_ref().unwrap().summary.clone(), tone: vm.injector.as_ref().unwrap().summary_tone },
        ];
        vm
    }

    /// Every closed selector (including the seven-option permission list) is reachable and
    /// stays inside the dialog at the minimum window and HiDPI, in both shipped languages.
    #[test]
    fn injector_workspace_paints_rows_and_floating_closed_presets_in_both_languages() {
        use claude_switch::i18n::Lang;
        for lang in [Lang::En, Lang::ZhCn] {
            i18n::with_lang(lang, || {
                for open in [None, Some(0), Some(1), Some(2), Some(3), Some(4)] {
                    let inj = sample_injector_vm(open);
                    let mut vm = sample_injector_tools(inj.clone());
                    if let Some(row) = open {
                        vm.focus = Some(row);
                        vm.hover = Some(Hit::ToolsInjectOption(row, if row == 1 { 2 } else { 0 }));
                    } else {
                        vm.hover = Some(Hit::ToolsInjectOpen(2));
                        vm.pressed = Some(Hit::ToolsInjectApply);
                        vm.focus = Some(4);
                    }
                    for (w, h, scale) in [(1000.0f32, 720.0f32, 1.0f32), (1252.0, 920.0, 1.5)] {
                        let g = tools_layout(w, h, &vm);
                        let ig = g.injector.as_ref().expect("injector geometry");
                        assert_eq!(ig.rows.len(), 5);
                        for (i, rg) in ig.rows.iter().enumerate() {
                            assert!(rg.row.x >= g.card.x && rg.row.right() <= g.card.right() && rg.row.y >= g.divider_y && rg.row.bottom() <= g.card.bottom(), "{lang:?} {open:?}: row {i} inside card");
                            assert!(rg.select.x >= rg.row.x && rg.select.right() <= rg.row.right() && rg.select.y >= rg.row.y && rg.select.bottom() <= rg.row.bottom());
                            assert!(rg.title.right() <= rg.select.x && rg.raw_path.right() <= rg.select.x);
                        }
                        let hr = ig.hint.unwrap();
                        assert!(hr.y > ig.rows[4].row.bottom() && hr.bottom() <= g.card.bottom() + 0.01, "{lang:?} {open:?}: hint clears rows and stays in card");
                        assert!(ig.viewer_btn.is_some() && ig.restore_btn.is_some() && ig.apply_btn.is_some());
                        // Injector actions are part of this card only, below its explanation and
                        // well clear of the dropdown lists. No installer-style outer footer exists.
                        assert_eq!((g.primary_btn, g.secondary_btn, g.done_btn), (None, None, None));
                        for b in [ig.viewer_btn.unwrap(), ig.restore_btn.unwrap(), ig.apply_btn.unwrap()] {
                            assert!(b.x >= g.card.x && b.right() <= g.card.right() && b.y > hr.bottom() && b.bottom() <= g.card.bottom() - 8.0 + 0.01, "{lang:?} {open:?}: action {b:?} belongs inside the injector card {card:?}", card = g.card);
                            assert!(b.y > g.divider_y, "actions live beneath the injector rows, not above them");
                        }
                        if let Some(row) = open {
                            let panel = ig.options_panel.expect("open list");
                            let count = 1 + inj.rows[row].field.allowed().len();
                            assert_eq!(ig.options.len(), count);
                            assert!(panel.x >= g.card.x && panel.right() <= g.card.right() && panel.y >= g.card.y + 8.0 && panel.bottom() <= g.card.bottom() - 8.0 + 0.01, "{lang:?} row {row}: list stays inside the workspace card and never covers footer actions {panel:?}");
                            assert!(panel.bottom() <= ig.apply_btn.unwrap().y - 8.0, "open list clears the footer");
                            for (k, r) in ig.options.iter().enumerate() {
                                assert!(r.y >= panel.y && r.bottom() <= panel.bottom() + 0.01);
                                assert_eq!(g.hit(r.cx(), r.cy(), &vm), Some(Hit::ToolsInjectOption(row, k)), "{lang:?} row {row}: option {k} clickable");
                            }
                            let targets = g.focus_targets(&vm);
                            assert_eq!(targets.len(), count, "open selector traps keyboard focus inside its options");
                            // Clicking an unrelated point dismisses rather than activating the row below.
                            assert_eq!(g.hit(g.panel.x + 3.0, g.panel.y + 3.0, &vm), Some(Hit::ToolsInjectDismiss));
                        } else {
                            assert!(ig.options.is_empty() && ig.options_panel.is_none());
                            let targets = g.focus_targets(&vm);
                            assert_eq!(targets.iter().map(|t| t.0).collect::<Vec<_>>(), vec![
                                Hit::ToolsItem(0), Hit::ToolsItem(1),
                                Hit::ToolsInjectOpen(0), Hit::ToolsInjectOpen(1), Hit::ToolsInjectOpen(2),
                                Hit::ToolsInjectOpen(3), Hit::ToolsInjectOpen(4),
                                Hit::ToolsInjectApply, Hit::ToolsInjectRestoreAll, Hit::ToolsInjectViewer,
                            ]);
                            for (hit, r) in &targets {
                                assert_eq!(g.hit(r.cx(), r.cy(), &vm), Some(*hit));
                            }
                        }
                        let mut c = Canvas::new((w * scale) as i32, (h * scale) as i32, scale);
                        c.clear(BG);
                        paint_tools(&mut c, &vm, &g, w, h);
                    }
                }
                // Every friendly label carries its exact raw JSON string. The retired
                // compact-window field has no friendly label: any leftover value shows raw.
                assert_eq!(injector_value_label(claude_switch::inject::InjectorField::AutoCompactWindow, "400000"), "400000");
                assert!(injector_value_label(claude_switch::inject::InjectorField::DisableArtifact, "1").contains("\"1\""));
                assert!(injector_value_label(claude_switch::inject::InjectorField::DisableNonessentialTraffic, "1").contains("\"1\""));
                assert!(injector_value_label(claude_switch::inject::InjectorField::DisableAutoUpdater, "1").contains("\"1\""));
                assert!(injector_value_label(claude_switch::inject::InjectorField::HideAttribution, claude_switch::inject::HIDDEN_ATTRIBUTION_JSON).contains("AI"));
                for raw in ["default", "acceptEdits", "plan", "auto", "dontAsk", "bypassPermissions"] {
                    assert!(injector_value_label(claude_switch::inject::InjectorField::DefaultMode, raw).contains(&format!("\"{raw}\"")));
                }
            });
        }
    }

    /// Every closed label and popup option (including both risk wordings for the raw
    /// bypassPermissions value) fits its real GDI text lane in both languages. A status line
    /// that still overflows gets a native tooltip with the complete explanation, and that
    /// hover-only target never becomes a click action or keyboard stop.
    #[test]
    fn injector_labels_fit_and_status_hover_paints_a_full_tooltip_inside_the_card() {
        use claude_switch::i18n::Lang;
        use claude_switch::inject::InjectorField as F;
        for lang in [Lang::En, Lang::ZhCn] {
            i18n::with_lang(lang, || {
                let inj = sample_injector_vm(None);
                let vm = sample_injector_tools(inj.clone());
                let g = tools_layout(1000.0, 720.0, &vm);
                let ig = g.injector.as_ref().unwrap();
                // GDI advances round per device pixel, so logical widths vary by DPI. Keep the
                // lanes safe at every supported scale, for regular and medium option text.
                for scale in [1.0f32, 1.25, 1.5, 1.75, 2.0] {
                    let mut probe = Canvas::new(10, 10, scale);
                    for (i, field) in F::ALL.iter().enumerate() {
                        let raw_w = probe.text_width(&inj.rows[i].raw_path, Font::new(Family::Mono, 10.5, Weight::Regular));
                        assert!(raw_w <= ig.rows[i].raw_path.w + 0.01, "{lang:?} @{scale} raw path {}: {raw_w:.1}px in {:.1}px", inj.rows[i].raw_path, ig.rows[i].raw_path.w);
                        for owned in [false, true] {
                            for candidate in std::iter::once(None).chain(field.allowed().iter().copied().map(Some)) {
                                let label = injector_option_label(*field, candidate, owned);
                                for weight in [Weight::Regular, Weight::Medium] {
                                    let w = probe.text_width(&label, body(12.5, weight));
                                    assert!(w <= ig.rows[i].select.w - 38.0 + 0.01, "{lang:?} @{scale} closed {} {candidate:?} owned={owned} {weight:?}: {w:.1}px in {:.1}px: {label}", field.id(), ig.rows[i].select.w - 38.0);
                                    // Popup rows are 8 px narrower than the control and reserve the same icon lane.
                                    assert!(w <= ig.rows[i].select.w - 8.0 - 38.0 + 0.01, "{lang:?} @{scale} option {} {candidate:?} owned={owned} {weight:?}: {w:.1}px is clipped in the popup: {label}", field.id());
                                }
                            }
                        }
                    }
                    // Buttons centre the icon, gap and real GDI text run. Leave breathing room
                    // beyond its trailing 4 px text slab so no translation touches the border.
                    for (key, font_size, icon_size, gap, rect) in [
                        ("inject.action.apply", 14.0, None, 8.0, ig.apply_btn.unwrap()),
                        ("inject.action.restore", 14.0, None, 8.0, ig.restore_btn.unwrap()),
                        ("inject.action.viewer", 13.5, Some(16.0), 7.0, ig.viewer_btn.unwrap()),
                    ] {
                        let text_w = probe.text_width(t(key), body(font_size, Weight::Medium));
                        let content_w = text_w + icon_size.map_or(0.0, |i| i + gap);
                        assert!(content_w + 16.0 <= rect.w + 0.01, "{lang:?} @{scale} {key}: content {content_w:.1}px needs more room than {:.1}px button", rect.w);
                    }
                }
                let bypass = injector_value_label(F::DefaultMode, "bypassPermissions");
                assert!(bypass.contains("\"bypassPermissions\""));
                assert!(bypass.contains(if lang == Lang::ZhCn { "全部权限（高风险）" } else { "Full access (high risk)" }));

                // A verbose but realistic status wraps across the full card width.
                let mut inj = sample_injector_vm(None);
                let field = F::DefaultMode;
                let verbose = tf("inject.status.external", &[("value", &injector_value_label(field, "bypassPermissions"))]);
                inj.rows[1].status = verbose.clone();
                inj.rows[1].tone = Tone::Info;
                let mut vm = sample_injector_tools(inj);
                vm.focus = Some(0);
                let (w, h) = (1000.0f32, 720.0f32);
                let g = tools_layout(w, h, &vm);
                let ig = g.injector.as_ref().unwrap();
                let status = ig.rows[1].status;
                assert!(status.w > 560.0, "status gets its own almost-full-width lane");
                assert_eq!(g.hit(status.x + 2.0, status.cy(), &vm), Some(Hit::ToolsInjectInfo(1)));
                let targets = g.focus_targets(&vm);
                assert!(targets.iter().all(|(hit, _)| !matches!(hit, Hit::ToolsInjectInfo(_))), "explanation is hover-only, never a keyboard/click action");
                assert_eq!(g.focused_hit(&vm), Some(Hit::ToolsItem(0)), "focus order is unchanged");

                let mut neutral = Canvas::new(w as i32, h as i32, 1.0);
                neutral.clear(BG);
                paint_tools(&mut neutral, &vm, &g, w, h);
                vm.hover = Some(Hit::ToolsInjectInfo(1));
                let mut hovered = Canvas::new(w as i32, h as i32, 1.0);
                hovered.clear(BG);
                paint_tools(&mut hovered, &vm, &g, w, h);
                let mut bounds: Option<(i32, i32, i32, i32)> = None;
                let mut changed = 0usize;
                for y in 0..h as i32 {
                    for x in 0..w as i32 {
                        let idx = (y * w as i32 + x) as usize;
                        if neutral.pixels()[idx] != hovered.pixels()[idx] {
                            changed += 1;
                            bounds = Some(match bounds {
                                None => (x, y, x, y),
                                Some((x0, y0, x1, y1)) => (x0.min(x), y0.min(y), x1.max(x), y1.max(y)),
                            });
                        }
                    }
                }
                let (x0, y0, x1, y1) = bounds.expect("hover paints the tooltip");
                assert!(changed > 300, "{lang:?}: tooltip has visible body text");
                assert!(x0 as f32 >= g.card.x && x1 as f32 + 1.0 <= g.card.right(), "{lang:?}: tooltip horizontally inside card: {bounds:?} in {:?}", g.card);
                assert!(y0 as f32 >= status.bottom() && y1 as f32 + 1.0 <= g.card.bottom(), "{lang:?}: tooltip clears its status and stays inside card: {bounds:?}");
                assert!((x1 - x0) > 300 && (y1 - y0) >= 30, "{lang:?}: verbose explanation is rendered as a readable bubble wide enough for its text: {bounds:?}");
            });
        }
    }

    /// The warning strip carries the selection/Ctrl+C discovery hint and Copy all keeps a real
    /// GDI icon+label fit at every supported DPI, in both languages.
    #[test]
    fn reader_warning_hint_and_copy_all_label_fit_real_gdi_widths() {
        for lang in [Lang::En, Lang::ZhCn] {
            i18n::with_lang(lang, || {
                let vm = SettingsReaderVm { text: std::sync::Arc::new("x".into()), native_text: true, ..Default::default() };
                let g = settings_reader_layout(1252.0, 920.0, &vm);
                for scale in [1.0f32, 1.25, 1.5, 1.75, 2.0] {
                    let mut c = Canvas::new(10, 10, scale);
                    let hint = t("reader.warning");
                    let hint_w = c.text_width(hint, body(12.0, Weight::Medium));
                    assert!(hint_w <= g.warning_box.w - 48.0 + 0.01, "{lang:?} @{scale}: hint {hint_w:.1}px exceeds {:?}: {hint}", g.warning_box.w - 48.0);
                    for key in ["reader.copy", "reader.copied"] {
                        let label = t(key);
                        let content = c.text_width(label, body(14.0, Weight::Medium)) + 17.0 + 7.0;
                        assert!(content + 16.0 <= g.copy_btn.w + 0.01, "{lang:?} @{scale}: {key} content {content:.1}px exceeds button {:.1}px", g.copy_btn.w);
                    }
                }
            });
        }
    }

    /// Reader shows the raw text as-is in a scrimmed dedicated surface with only Copy all
    /// and X as controls; long content scrolls and error/empty states still paint.
    #[test]
    fn read_only_settings_reader_geometry_and_paint_expose_only_copy_and_close() {
        use claude_switch::i18n::Lang;
        use std::sync::Arc;
        let raw = format!("{{\r\n  \"env\": {{\r\n    \"ANTHROPIC_AUTH_TOKEN\": \"sk-ant-test-not-real-0123456789\"\r\n  }},\r\n  \"note\": \"{}\"\r\n}}\r\n", "long-value-".repeat(180));
        for lang in [Lang::En, Lang::ZhCn] {
            i18n::with_lang(lang, || {
                for (text, error, copied) in [
                    (raw.clone(), None, false),
                    ("".to_string(), None, false),
                    ("".to_string(), Some("未找到 Claude 配置文件（C:\\sandbox\\settings.json）。".to_string()), false),
                    (raw.clone(), None, true),
                ] {
                    let line_count = text.lines().count();
                    let reader = SettingsReaderVm {
                        path: r"C:\Users\alice\.claude\settings.json".into(),
                        text: Arc::new(text),
                        load_error: error,
                        copy_error: None,
                        native_text: false,
                        line_count,
                        scroll: 1_000_000.0,
                        copied,
                        hover: Some(Hit::ReaderCopyAll),
                        pressed: None,
                    };
                    let vm = ToolsVm {
                        catalog: vec![],
                        selected: 1,
                        injector: Some(sample_injector_vm(None)),
                        reader: Some(reader),
                        hover: Some(Hit::ReaderCopyAll),
                        ..Default::default()
                    };
                    let mut inj = vm.clone();
                    inj.catalog = sample_injector_tools(sample_injector_vm(None)).catalog;
                    for (w, h, scale) in [(1000.0f32, 720.0f32, 1.0f32), (1252.0, 920.0, 1.5)] {
                        let rg = settings_reader_layout(w, h, inj.reader.as_ref().unwrap());
                        assert!(rg.panel.x >= 0.0 && rg.panel.right() <= w && rg.panel.y >= 8.0 && rg.panel.bottom() <= h - 8.0);
                        assert!(rg.warning_box.y > rg.path_y && rg.view.y > rg.warning_box.bottom());
                        assert!(rg.view.bottom() <= rg.copy_btn.y && rg.copy_btn.right() <= rg.panel.right() - 24.0 + 0.01);
                        let rvm = inj.reader.as_ref().unwrap();
                        assert_eq!(rg.hit(rg.copy_btn.cx(), rg.copy_btn.cy(), rvm), rg.copy_enabled.then_some(Hit::ReaderCopyAll));
                        assert_eq!(rg.hit(rg.close_btn.cx(), rg.close_btn.cy(), rvm), Some(Hit::ReaderClose));
                        assert_eq!(rg.hit(rg.view.cx(), rg.view.cy(), rvm), None, "the text surface itself is inert");
                        let expected = if rg.copy_enabled { vec![Hit::ReaderCopyAll, Hit::ReaderClose] } else { vec![Hit::ReaderClose] };
                        assert_eq!(rg.focus_targets(rvm), expected);
                        if rvm.load_error.is_some() {
                            assert_eq!(rg.scroll, 0.0);
                        } else if rvm.text.lines().count() > 5 {
                            assert!(rg.max_scroll > 0.0 && (rg.scroll - rg.max_scroll).abs() < 0.01, "scroll clamps to the bottom");
                        }
                        let mut c = Canvas::new((w * scale) as i32, (h * scale) as i32, scale);
                        c.clear(BG);
                        paint_tools(&mut c, &vm, &tools_layout(w, h, &vm), w, h);
                        paint_reader(&mut c, &vm, rvm, &rg, w, h);
                    }
                }
            });
        }
    }


    fn sample_export_tools(exp: ExportVm) -> ToolsVm {
        let summary = exp.summary.clone();
        let tone = exp.summary_tone;
        ToolsVm {
            catalog: vec![
                ToolCatalogItemVm { name: t("tools.name").into(), tagline: t("tools.tagline").into(), summary: t("tools.status.installed").into(), tone: Tone::Success },
                ToolCatalogItemVm { name: t("tools.inject.name").into(), tagline: t("tools.inject.tagline").into(), summary: t("tools.inject.summary.idle").into(), tone: Tone::Neutral },
                ToolCatalogItemVm { name: t("tools.export.name").into(), tagline: t("tools.export.tagline").into(), summary, tone },
            ],
            selected: 2,
            injector: None,
            export: Some(exp),
            ..Default::default()
        }
    }

    fn sample_export_states() -> Vec<ExportVm> {
        let name = "ClaudeSwitch-export-20261222-013045.zip";
        let long_name = "ClaudeSwitch-quarterly-backup-for-the-example-organisation-20261221.zip";
        // NTFS allows a 255-unit file name; neither edge case may push the result under the bar.
        let widest_cjk = format!("{}.zip", "配".repeat(251));
        let widest_ascii = format!("{}.zip", "W".repeat(251));
        let base = ExportVm {
            mode: TransferMode::Export,
            provider_count: 2,
            password_set: false,
            busy: false,
            overwrite_armed: false,
            can_export: true,
            summary: tf("export.summary.providers", &[("count", "2")]),
            summary_tone: Tone::Neutral,
            message: t("export.notice.unencrypted").into(),
            message_tone: Tone::Warning,
        };
        vec![
            base.clone(),
            ExportVm { password_set: true, message: t("export.notice.encrypted").into(), message_tone: Tone::Success, ..base.clone() },
            ExportVm { overwrite_armed: true, summary: t("export.summary.confirm").into(), summary_tone: Tone::Warning, message: tf("export.confirm.overwrite", &[("name", "ClaudeSwitch-export-20261222-013045.zip")]), message_tone: Tone::Warning, ..base.clone() },
            ExportVm { busy: true, can_export: false, summary: t("export.summary.busy").into(), summary_tone: Tone::Info, message: t("export.notice.busy").into(), message_tone: Tone::Info, ..base.clone() },
            ExportVm { summary: t("export.summary.success").into(), summary_tone: Tone::Success, password_set: true, message: tf("export.success.encrypted", &[("count", "2"), ("name", name)]), message_tone: Tone::Success, ..base.clone() },
            ExportVm { summary: t("export.summary.success").into(), summary_tone: Tone::Success, message: tf("export.success.plain", &[("count", "2"), ("name", long_name)]), message_tone: Tone::Warning, ..base.clone() },
            ExportVm { summary: t("export.summary.success").into(), summary_tone: Tone::Success, message: tf("export.success.plain", &[("count", "12"), ("name", "ClaudeSwitch-季度配置备份-示例组织-供应商全量导出-20261221.zip")]), message_tone: Tone::Warning, ..base.clone() },
            ExportVm { summary: t("export.summary.failed").into(), summary_tone: Tone::Error, message: tf("export.error.exists", &[("name", "ClaudeSwitch-季度配置备份-示例组织-供应商全量导出-20261221.zip")]), message_tone: Tone::Error, ..base.clone() },
            ExportVm { summary: t("export.summary.success").into(), summary_tone: Tone::Success, message: tf("export.success.plain", &[("count", "12"), ("name", &widest_cjk)]), message_tone: Tone::Warning, ..base.clone() },
            ExportVm { summary: t("export.summary.success").into(), summary_tone: Tone::Success, password_set: true, message: tf("export.success.encrypted", &[("count", "12"), ("name", &widest_ascii)]), message_tone: Tone::Success, ..base.clone() },
            ExportVm { summary: t("export.summary.failed").into(), summary_tone: Tone::Error, message: t("export.error.write").into(), message_tone: Tone::Error, ..base.clone() },
            ExportVm { provider_count: 0, can_export: false, summary: t("export.summary.empty").into(), summary_tone: Tone::Neutral, message: t("export.notice.no_providers").into(), message_tone: Tone::Warning, ..base },
        ]
    }

    fn sample_import_states() -> Vec<ExportVm> {
        let counts = [("imported", "2"), ("skipped", "1"), ("renamed", "1")];
        let base = ExportVm {
            mode: TransferMode::Import,
            provider_count: 2,
            password_set: false,
            busy: false,
            overwrite_armed: false,
            can_export: false,
            summary: t("import.summary.ready").into(),
            summary_tone: Tone::Neutral,
            message: t("import.notice.pick").into(),
            message_tone: Tone::Neutral,
        };
        vec![
            base.clone(),
            ExportVm { can_export: true, password_set: true, message: t("import.notice.ready").into(), message_tone: Tone::Info, ..base.clone() },
            ExportVm { busy: true, password_set: true, summary: t("import.summary.busy").into(), summary_tone: Tone::Info, message: t("import.notice.busy").into(), message_tone: Tone::Info, ..base.clone() },
            ExportVm { summary: t("import.summary.success").into(), summary_tone: Tone::Success, password_set: true, message: tf("import.success.encrypted", &counts), message_tone: Tone::Success, ..base.clone() },
            ExportVm { summary: t("import.summary.success").into(), summary_tone: Tone::Success, password_set: true, message: tf("import.success.plain_zip", &counts), message_tone: Tone::Warning, ..base.clone() },
            ExportVm { summary: t("import.summary.success").into(), summary_tone: Tone::Success, password_set: false, message: tf("import.success.json", &counts), message_tone: Tone::Warning, ..base.clone() },
            ExportVm { summary: t("import.summary.failed").into(), summary_tone: Tone::Error, message: t("import.error.password_required").into(), message_tone: Tone::Error, ..base.clone() },
            ExportVm { summary: t("import.summary.failed").into(), summary_tone: Tone::Error, password_set: true, message: t("import.error.wrong_password").into(), message_tone: Tone::Error, ..base.clone() },
            ExportVm { summary: t("import.summary.failed").into(), summary_tone: Tone::Error, message: tf("import.error.invalid_provider", &[("position", "2")]), message_tone: Tone::Error, ..base },
        ]
    }

    /// Both directions of the transfer workspace paint every state in both languages at the
    /// minimum window and HiDPI. Its mode switch, two fields and single action stay inside the
    /// shared card, every enabled control is clickable, disabled/busy states drop out of the
    /// focus order, and the rail paints the third tool with the direction's tray icon.
    #[test]
    fn export_workspace_paints_all_states_and_exposes_only_live_controls() {
        use claude_switch::i18n::Lang;
        for lang in [Lang::En, Lang::ZhCn] {
            i18n::with_lang(lang, || {
                let states: Vec<ExportVm> = sample_export_states().into_iter().chain(sample_import_states()).collect();
                for (state_index, exp) in states.into_iter().enumerate() {
                    for (w, h, scale) in [(1000.0f32, 720.0f32, 1.0f32), (1252.0, 920.0, 1.5)] {
                        let mut vm = sample_export_tools(exp.clone());
                        let g = tools_layout(w, h, &vm);
                        let eg = g.export.as_ref().expect("export geometry for third tool");
                        assert!(g.injector.is_none());
                        assert_eq!(g.rail_items.len(), 3);
                        assert_eq!(g.close_enabled, !exp.busy);
                        for (name, r) in [("path label", eg.path_label), ("path input", eg.path_input), ("password label", eg.password_label), ("password hint", eg.password_hint), ("password input", eg.password_input), ("message", eg.message)] {
                            assert!(r.x >= g.card.x && r.right() <= g.card.right() && r.y >= g.divider_y && r.bottom() <= g.card.bottom(), "{lang:?} state {state_index}: {name} outside card: {r:?} in {:?}", g.card);
                        }
                        let sep = eg.action_sep.expect("action separator");
                        let submit = eg.submit_btn.expect("export button");
                        assert!(eg.path_label.bottom() < eg.path_input.y && eg.path_input.bottom() < eg.password_label.y);
                        assert!(eg.password_label.bottom() < eg.password_input.y);
                        assert!(eg.password_input.bottom() < eg.message.y);
                        assert!(eg.message.bottom() < sep.y, "{lang:?} state {state_index}: message clears the action bar");
                        assert!(sep.y > eg.message.y && submit.y > sep.y && submit.bottom() <= g.card.bottom() - 8.0 + 0.01);
                        assert!(submit.x >= g.card.x + 24.0 && submit.right() <= g.card.right() - 24.0 + 0.01);

                        // The outcome pill lives on the bottom action bar, directly left of the
                        // primary button: same row, vertically centred, a real gap before the
                        // button, inside the card, and absent from the header above the divider.
                        let pill = g.status_pill;
                        assert_eq!(pill.h, 24.0);
                        assert!(pill.y > sep.y && pill.bottom() <= submit.bottom(), "{lang:?} state {state_index}: pill sits on the action bar below the separator");
                        assert!((pill.cy() - submit.cy()).abs() < 0.01, "{lang:?} state {state_index}: pill is vertically centred on the primary button");
                        assert!(pill.x >= g.card.x + 24.0 - 0.01, "{lang:?} state {state_index}: pill stays inside the card padding");
                        assert!(pill.right() + 8.0 <= submit.x, "{lang:?} state {state_index}: pill clears the primary button by a real gap");
                        assert!(pill.bottom() <= g.card.bottom() - 8.0 + 0.01, "{lang:?} state {state_index}: pill stays inside the card");
                        assert!(!(pill.y < g.divider_y), "{lang:?} state {state_index}: the header above the divider no longer hosts the pill");
                        // Purely informational: clicking it hits no control.
                        if !exp.busy {
                            assert_eq!(g.hit(pill.cx(), pill.cy(), &vm), None, "{lang:?} state {state_index}: status pill is not a control");
                        }

                        let targets = g.focus_targets(&vm);
                        let hits: Vec<Hit> = targets.iter().map(|(hit, _)| *hit).collect();
                        if exp.busy {
                            assert!(hits.is_empty(), "exporting locks every control, including inert rail cards");
                        } else {
                            let mut expected = vec![
                                Hit::ToolsItem(0), Hit::ToolsItem(1), Hit::ToolsItem(2),
                                Hit::ToolsExportModeExport, Hit::ToolsExportModeImport,
                                Hit::ToolsExportPath, Hit::ToolsExportBrowse, Hit::ToolsExportPassword,
                            ];
                            if exp.can_export { expected.push(Hit::ToolsExportSubmit); }
                            assert_eq!(hits, expected, "{lang:?} state {state_index} {:?}", exp.mode);
                            for (hit, r) in &targets {
                                assert_eq!(g.hit(r.cx(), r.cy(), &vm), Some(*hit), "{lang:?} state {state_index}: {hit:?} is clickable");
                            }
                        }
                        // Browse sits beside the path field, inside the card, with a real gap so a
                        // click can never fall between the two controls.
                        let browse = eg.browse_btn.expect("browse button beside the path field");
                        assert_eq!(browse.y, eg.path_input.y);
                        assert_eq!(browse.h, eg.path_input.h);
                        assert!(browse.x >= eg.path_input.right() + 8.0, "{lang:?} state {state_index}: path field clears Browse");
                        assert!(browse.right() <= g.card.right() - 24.0 + 0.01);
                        if exp.busy {
                            assert_eq!(g.hit(browse.cx(), browse.cy(), &vm), None, "Browse is inert while exporting");
                        } else {
                            assert_eq!(g.hit(browse.cx(), browse.cy(), &vm), Some(Hit::ToolsExportBrowse));
                        }
                        if exp.can_export {
                            assert_eq!(g.hit(submit.cx(), submit.cy(), &vm), Some(Hit::ToolsExportSubmit));
                            assert_eq!(g.hit(eg.path_input.cx(), eg.path_input.cy(), &vm), Some(Hit::ToolsExportPath));
                            assert_eq!(g.hit(eg.password_input.cx(), eg.password_input.cy(), &vm), Some(Hit::ToolsExportPassword));
                            vm.hover = Some(Hit::ToolsExportSubmit);
                            vm.pressed = Some(Hit::ToolsExportSubmit);
                        } else {
                            assert_eq!(g.hit(submit.cx(), submit.cy(), &vm), None, "{lang:?} state {state_index}: disabled/exporting button is inert");
                        }
                        if !exp.busy {
                            // Segment geometry: two equal halves in one track, the header's only
                            // right-hand control, vertically centred on the icon tile and clear
                            // of both the divider below and the title/tagline lane on its left.
                            assert_eq!(eg.mode_track, Rect::new(eg.mode_export_btn.x, eg.mode_export_btn.y, eg.mode_export_btn.w + eg.mode_import_btn.w, eg.mode_export_btn.h));
                            assert_eq!(eg.mode_export_btn.right(), eg.mode_import_btn.x);
                            assert_eq!(eg.mode_export_btn.w, eg.mode_import_btn.w);
                            assert!(eg.mode_track.y >= g.card.y && eg.mode_track.right() <= g.card.right() - 24.0 + 0.01);
                            assert!((eg.mode_track.cy() - g.tile.cy()).abs() < 0.01, "mode switch centres on the header tile now that the pill moved to the action bar");
                            assert!(eg.mode_track.bottom() < g.divider_y, "mode switch stays within the header");
                            assert!(g.status_pill.y > g.divider_y, "the outcome pill no longer sits beneath the mode switch");
                            assert!(eg.mode_track.x >= g.tile.right() + 14.0 + 80.0 + 12.0, "mode switch leaves the minimum title lane clear");
                            assert_eq!(g.hit(eg.mode_export_btn.cx(), eg.mode_export_btn.cy(), &vm), Some(Hit::ToolsExportModeExport));
                            assert_eq!(g.hit(eg.mode_import_btn.cx(), eg.mode_import_btn.cy(), &vm), Some(Hit::ToolsExportModeImport));
                            vm.hover = Some(Hit::ToolsExportBrowse);
                            vm.pressed = Some(Hit::ToolsExportBrowse);
                            vm.focus = targets.iter().position(|(h, _)| *h == Hit::ToolsExportBrowse);
                            let mut c = Canvas::new((w * scale) as i32, (h * scale) as i32, scale);
                            c.clear(BG);
                            paint_tools(&mut c, &vm, &g, w, h);
                        }
                        vm.focus = if targets.is_empty() { None } else { Some(state_index % targets.len()) };
                        let mut c = Canvas::new((w * scale) as i32, (h * scale) as i32, scale);
                        c.clear(BG);
                        paint_tools(&mut c, &vm, &g, w, h);
                    }
                }
            });
        }
    }

    /// Real GDI advances must fit the labels, helper and all three button captions at every
    /// shipped scale; every contextual message wraps within the lines the layout reserved.
    #[test]
    fn export_labels_buttons_and_messages_fit_real_gdi_widths() {
        use claude_switch::i18n::Lang;
        for lang in [Lang::En, Lang::ZhCn] {
            i18n::with_lang(lang, || {
                let states: Vec<ExportVm> = sample_export_states().into_iter().chain(sample_import_states()).collect();
                let vm = sample_export_tools(states[1].clone());
                let g = tools_layout(1000.0, 720.0, &vm);
                let eg = g.export.as_ref().unwrap();
                let submit = eg.submit_btn.unwrap();
                for scale in [1.0f32, 1.25, 1.5, 1.75, 2.0] {
                    let mut probe = Canvas::new(10, 10, scale);
                    for (key, size, weight, lane) in [
                        ("export.field.path", 13.0, Weight::Semibold, eg.path_label.w),
                        ("import.field.path", 13.0, Weight::Semibold, eg.path_label.w),
                        ("export.field.password", 13.0, Weight::Semibold, eg.password_label.w),
                        ("export.field.password_hint", 12.0, Weight::Regular, eg.password_hint.w),
                        ("import.field.password_hint", 12.0, Weight::Regular, eg.password_hint.w),
                    ] {
                        let width = probe.text_width(t(key), body(size, weight));
                        assert!(width <= lane + 0.01, "{lang:?} @{scale} {key}: {width:.1}px exceeds {lane:.1}px");
                    }
                    for key in ["export.action.export", "export.action.overwrite", "export.action.exporting", "import.action.import", "import.action.importing"] {
                        let width = probe.text_width(t(key), body(14.0, Weight::Medium));
                        assert!(width + 36.0 <= submit.w + 0.01, "{lang:?} @{scale} {key}: {width:.1}px + padding exceeds button {:.1}px", submit.w);
                    }
                    // Header: title, tagline and both mode captions. The outcome pill moved to
                    // the action bar, so only the mode switch bounds the header lane.
                    let lane_left = eg.mode_track.x;
                    let header_w = (lane_left - 12.0 - (g.tile.right() + 14.0)).max(80.0);
                    let title_w = probe.text_width(t("tools.export.name"), body(17.5, Weight::Semibold));
                    let tagline_w = probe.text_width(t("tools.export.tagline"), body(12.5, Weight::Regular));
                    assert!(title_w <= header_w + 0.01, "{lang:?} @{scale}: title {title_w:.1}px exceeds header lane {header_w:.1}px");
                    assert!(tagline_w <= header_w + 0.01, "{lang:?} @{scale}: tagline {tagline_w:.1}px exceeds header lane {header_w:.1}px");
                    let rail = g.rail_items[2];
                    let rail_w = (rail.right() - 12.0 - (rail.x + 12.0 + 36.0 + 10.0)).max(40.0);
                    let rail_title_w = probe.text_width(t("tools.export.name"), body(13.5, Weight::Semibold));
                    assert!(rail_title_w <= rail_w + 0.01, "{lang:?} @{scale}: rail title {rail_title_w:.1}px exceeds {rail_w:.1}px");
                    for key in ["export.mode.export", "export.mode.import"] {
                        // Either caption is Semibold while selected; check the heavier advance.
                        let width = probe.text_width(t(key), body(13.0, Weight::Semibold));
                        assert!(width + 16.0 <= eg.mode_import_btn.w + 0.01, "{lang:?} @{scale} {key}: {width:.1}px exceeds mode segment {:.1}px", eg.mode_import_btn.w);
                    }
                    for exp in &states {
                        let width = probe.text_width(&exp.summary, body(12.5, Weight::Medium));
                        let g = tools_layout(1000.0, 720.0, &sample_export_tools(exp.clone()));
                        let pill = g.status_pill;
                        let submit = g.export.as_ref().unwrap().submit_btn.unwrap();
                        assert!(width + 16.0 <= pill.w + 0.01, "{lang:?} @{scale}: status '{}' {width:.1}px exceeds pill {:.1}px", exp.summary, pill.w);
                        assert!(pill.y > g.export.as_ref().unwrap().action_sep.unwrap().y && pill.bottom() <= submit.bottom(), "{lang:?} @{scale}: status '{}' sits on the bottom action bar", exp.summary);
                        assert!(pill.right() + 12.0 <= submit.x + 0.01, "{lang:?} @{scale}: status '{}' leaves room before the primary button", exp.summary);
                        assert!((pill.cy() - submit.cy()).abs() < 0.01, "{lang:?} @{scale}: status '{}' is centred on the primary button", exp.summary);
                        assert!(pill.x >= g.card.x + 24.0 - 0.01, "{lang:?} @{scale}: status '{}' stays inside the card", exp.summary);
                    }
                    let browse = eg.browse_btn.expect("browse button");
                    let browse_w = probe.text_width(t("export.action.browse"), body(13.0, Weight::Medium));
                    assert!(browse_w + 28.0 <= browse.w + 0.01, "{lang:?} @{scale}: Browse caption {browse_w:.1}px + padding exceeds button {:.1}px", browse.w);
                    assert!(browse.right() <= eg.path_input.x || eg.path_input.right() <= browse.x, "Browse and path field never overlap");
                    assert!(eg.path_input.w >= 180.0, "{lang:?} @{scale}: path field keeps a usable width beside Browse ({:.1}px)", eg.path_input.w);
                    let msg_w = (eg.message.w - 23.0).max(80.0);
                    for (i, exp) in states.iter().enumerate() {
                        let font = body(12.5, Weight::Medium);
                        let mut measure = |line: &str| probe.text_width(line, font);
                        let lines = wrap_lines(&exp.message, msg_w, usize::MAX, &mut measure).len();
                        let g = tools_layout(1000.0, 720.0, &sample_export_tools(exp.clone()));
                        let lane = g.export.as_ref().unwrap();
                        assert!(lines <= lane.message_lines, "{lang:?} @{scale} state {i} {:?}: message needs {lines} GDI lines, layout reserved {}", exp.mode, lane.message_lines);
                        assert!(lane.message.bottom() < lane.action_sep.unwrap().y, "{lang:?} @{scale} state {i} {:?}: wrapped message clears action bar", exp.mode);
                    }
                }
            });
        }
    }


}
