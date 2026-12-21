//! Tools panel (Claude Code installer and status), painted above the dimmed main page.
//! Geometry and state live in `view.rs`; this module only paints.

use super::icons::{self, Icon};
use super::paint::{Canvas, Family, Font, HAlign, VAlign, Weight};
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
        icons::draw(c, Icon::Tools, Rect::new(tile.cx() - 9.0, tile.cy() - 9.0, 18.0, 18.0), if selected { ACCENT_ON } else { ACCENT }, 1.8);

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
}
