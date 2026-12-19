# Compact UX Design — ClaudeSwitch (Café UI)

**Type:** executable design proposal (documentation only; no application code changed in this task)  
**Date:** 2026-12-20  
**Branch:** `docs/compact-ux-design`, cut from `feat/builtin-provider-templates` at `ea33c5b`  
**Language:** English, with the exact English and Simplified Chinese (`zh-CN`) UI strings from `src/i18n.rs`

> **Scope contract.** This plan only changes size and density (spacing, padding, control heights, selected type sizes/leading, column proportions, list/card density, toolbar and form rhythm) and EN/ZH microcopy. It does **not** change page composition, block order, navigation, interaction semantics, colors, shadows, gradients, radii, icon shapes, data, validation, persistence, network behavior, guards, or the CLI. All colors in `src/ui/theme.rs` stay unchanged. The recommended package keeps the editor model textarea at its current height (see §5).

---

## 1. Method, evidence and limits

### 1.1 CodeGraph was initialized and used first

`codegraph` was not on `PATH`. I ran the published CLI without adding a project dependency or changing `Cargo.toml`:

```text
npx -y @colbymchenry/codegraph@1.6.7 init
→ Initialized in D:\Project\claude-switch
→ Indexed 32 files
→ 2,286 nodes, 13,007 edges in 3.9s
→ exit 0
```

`codegraph status` reported 32 files (31 with symbols): 862 functions, 438 methods, 326 variables, 230 imports, 227 enum members, 128 structs, 39 enums. `.codegraph/` contains its own `.gitignore` (`*`, `!.gitignore`); the generated database is local-only and is not part of this deliverable.

`codegraph explore "UI view layout geometry design tokens Theme spacing typography MainVm EditorVm ModalGeometry ToastVm"` surfaced the ownership chain (`MainVm`: 23 callers; `EditorVm`: 16 callers; geometry in `src/ui/view.rs`; painters in `view_*.rs`). `codegraph files` confirmed the Rust module map. After that I read the actual `//!` comments and production code in `src/ui/theme.rs`, `view.rs`, `view_main.rs`, `view_editor.rs`, `view_caption.rs`, `view_common.rs`, `view_overlay.rs`, the view-model builders and transient-copy call sites in `src/ui.rs`, the two copy tables in `src/i18n.rs`, and the summary producers in `src/netcheck.rs`. Line references below are to that baseline.

### 1.2 How `/impeccable` was used

`impeccable` **is available** as a user-level skill at `C:\Users\qq904\.claude\skills\impeccable` (it is not stored in this repository). I invoked it for this task and ran its required context command from the repo root:

```text
C:/Users/qq904/.claude/skills/impeccable/scripts/impeccable.cmd context
→ NO_PRODUCT_MD: No PRODUCT.md or visual authority found.
→ RESOLVED_CONTEXT: {"projectRoot":"D:\\Project\\claude-switch","hasVisualImplementation":false}
```

It is usable here as a **design-reasoning lens, not as an automated UI engine**. It targets frontend/browser surfaces; ClaudeSwitch is native Win32 with custom `Canvas` painting (GDI+ vectors + GDI ClearType text), with no DOM, CSS, dev server or browser preview. I therefore did not use its `live`, `generate`, browser screenshot, HTML/CSS rewrite or `new-work` paths and did not create a `PRODUCT.md`/`DESIGN.md`. I applied its available playbooks to this proposal:

- `reference/shape.md` — states job, audience, outcome, boundaries and open decisions before implementation; respected the explicit brief (keep structure and palette, documentation only) instead of proposing a new visual world.
- `reference/distill.md` — audit complexity, remove repeated information/decorative chrome, say no to low-value cuts, document what was removed and why.
- `reference/clarify.md` — one fact per state; persistent labels are not replaced by placeholders; routine success is brief; errors keep what failed, consequence and recovery; destructive/required/irreversible meaning is preserved.

The visual authority for this task is the repository itself: `AGENTS.md`, `docs/ui-design-spec.md`, `docs/screenshot.png` (visual reference only) and the implemented values in `src/ui/*`. Where the old spec and current code differ, **code wins**.

### 1.3 How the numbers were obtained

All “current” values are read from implemented constants and formulas, not from the design mock-up. “Compact” values are a deterministic prediction: I re-implemented `est_width`, `est_lines`, `button_width`, `MainGeometry::new`, `EditorGeometry::layout`, `details_body_height` and `modal_layout` arithmetic in a scratch script under ignored `tmp/` and fed them the real EN/ZH tables. This model reproduces the existing tests' ZH checkpoints (`hero.h ≈ 117.495`, dense card bottom `≈ 700` at 1000×720). It is still a **predicted** result: real GDI glyph widths can differ by a line, so §9 makes real-render measurement a release gate. No release build or test suite was run for this documentation-only task.

Baseline scenario unless stated otherwise: English (numbers also checked against `zh-CN`); detected config has a one-line primary model, one-line Base URL and auth, **four optional slots**, no hero warning; idle guard, no previous switch, key check not yet run; lists are artificially populated to measure viewport capacity. Editor scenario: **new provider**, idle, no validation error, template available. Sizes are logical px at 100% scaling; the same logical geometry is DPI-scaled by `Canvas`.

---

## 2. Current interface: what the code actually builds

### 2.1 Rendering architecture and component hierarchy

ClaudeSwitch has **two pages and overlays**, not a web router. `UiState.page` is `PAGE_MAIN = 0` or `PAGE_EDIT = 1` (`src/ui.rs:100`).

```text
UiState (controller: state, hit testing, timers, native EDIT children)
├─ PAGE_MAIN  MainVm + MainGeometry::new()  → view_main::paint_main()
│  ├─ Hero summary (draw_hero_backdrop, paint_refresh_button, optional slots)
│  ├─ Workbench card: header + Providers | Models | Connection profile + command deck
│  └─ empty states are states of those columns, not separate pages
├─ PAGE_EDIT  EditorVm + EditorGeometry::new() → view_editor::paint_editor()
│  ├─ new provider OR edit existing provider (same page, conditional copy/copy-key button)
│  ├─ hero title + template trigger (new only); 3 numbered sections + fetch aside + footer
│  ├─ 5 native EDIT children over painted frames; key/models use STATIC placeholder overlays
│  └─ TemplateMenuLayout overlay (new only; paints over form, hides native EDITs)
└─ overlays painted by ui::render_frame(): toast → modal → caption strip → language menu
   ├─ ToastVm        toast_layout()      → view_overlay::paint_toast()
   ├─ ModalVm        modal_layout()      → view_overlay::paint_modal_dim/paint_modal()
   ├─ CaptionButtons/i18n::caption_layout → view_caption::paint_caption()
   └─ LanguageMenuLayout → view_caption::paint_language_menu()
```

Reuse and coupling that matter for compaction:

- `view.rs` is the single source of view-model data, geometry, hit rectangles and focus rectangles; `view_*.rs` only paints those rectangles; `ui.rs` owns events. `theme.rs` owns color tokens and nominal type/radius tokens.
- `view_common::draw_button` is shared by main Add/Edit/Delete/Undo/Test and editor Fetch/Cancel/Save/modal buttons. Each caller passes its own `font_size`, `icon_size`, `gap`, `pad_x`, `radius`; those numbers are repeated in geometry (`btn_width(...)`) and painting (`draw_button(...)`). This duplication already caused past drift (comments at `view.rs:1343` about the 44px copy button pushing the Key row down).
- `view_common::{draw_focus_ring, draw_hero_backdrop, draw_dot}`, `paint::{Canvas, Font, Family, Weight}`, `icons::draw` are shared. `view_editor::draw_input_frame`, `view_main::paint_apply_button` and `view_overlay` are specialized.
- Copy is centralized in `i18n::{t, tf, tnf}` (`TABLE_EN` at `src/i18n.rs:293`, `TABLE_ZH_CN` at `:741`; other locale tables are empty and fall back to English). `view_editor.rs` still hard-codes `SECTION_NUMS = ["01","02","03"]` only. Runtime summaries from `netcheck.rs` are injected through `{summary}` and are not in the tables.

### 2.2 Page skeleton and baseline geometry

**Main page** — `MainGeometry::new` (`src/ui/view.rs:683`). Fixed glass caption, then fluid full-width content with no 1180 cap; workbench grid stretches vertically to fill the window and the remaining height becomes list viewport.

```text
y=0    caption strip 38 (fixed; frost repainted above scrolling content)
y=48   Hero card (dark, radius 24): eyebrow row / big model + Base URL & auth / optional slots
       HERO_GAP 12
       Workbench card (radius 24): WB_HEAD_H 60 (title+subtitle left, Add provider right)
         column header zone 36 high, then 3 columns divided by 1px BORDER_SOFT lines
         Provider column | Model column | Details column; footer actions under provider list
         command deck DECK_H 86: 3 status lines left; Undo / Test / Apply right
BOTTOM_PAD 12
```

Measured baseline from the formulas (EN, 4 slots; `zh-CN` gives identical heights and row counts):

| Quantity (logical px) | Default 1252×920 | Minimum 1000×720 | Wide 1920×1040 |
|---|---:|---:|---:|
| `app_x`, `app_w` | 16, 1220 | 16, 968 | 16, 1888 |
| Hero `y`, `h` | 48, 135.00 | 48, 135.00 | 48, 135.32 |
| Hero model font (`hero_model_font`) | 31.72 | 25.17 | 36.00 |
| `HERO_PAD_X`; inner width | 32; 1156 | 32; 904 | 32; 1824 |
| Workbench top; grid top | 195; 256 | 195; 256 | 195.32; 256.32 |
| `avail_grid_h`; actual `grid_h` | 565; 565 | 365; 365 | 684.68; 684.68 |
| Column widths P / M / D | 243.60 / 292.32 / 682.08 | 220 / 250 / 496 | 300 / 420 / 1166 |
| Provider row width (`col.w−48`) | 195.60 | 172.00 | 252.00 |
| Model row width (`col.w−44`) | 248.32 | 206.00 | 376.00 |
| Details body width (`col.w−52`) | 630.08 | 444.00 | 1114.00 |
| Provider list viewport; full rows visible | 465; **9** | 265; **5** | 584.68; **11** |
| Model list viewport; full rows visible | 513; **16** | 313; **10** | 632.68; **20** |
| Deck top; page scroll | 821; 0 | 621; 0 | 941.00; 0 |

If the detected config has no optional slots, baseline Hero is `84` high; default shows 10 provider rows / 18 model rows, minimum shows 6 / 11. The four-slot case is the realistic documented screenshot state and the basis for the headline gains.

At default the columns are 20% / 24% / remainder with caps: provider `.20` clamped `220..300`; models `.24` clamped `250..420`; details gets everything else. In the captured state Providers shows 4 rows, Models 1 row and Details many lines, yet the workbench still gives Details ~56% of the grid. At minimum width the provider column is at its 220 floor and models at 250.

**Editor page** — `EditorGeometry::new/layout` (`src/ui/view.rs:1206`, `:1240`). One full-width card under the caption, no page scroll at supported sizes. It already has an adaptive vertical mode: `room = clamp((height − 720)/(880 − 720), 0, 1)`, so 720 uses “dense” endpoints, 880+ uses “roomy” endpoints, and values interpolate. At the default 920 it is fully roomy.

```text
card y=48
  dark Hero: eyebrow "Providers & Models · Edit details" / title 22–30px adaptive / lead paragraph
             template trigger at top-right, new provider only
  section 01 Connection:   left rail number+title+description | right: Name+Base URL row, Models URL row
  ──────────────────────── 1px BORDER_SOFT
  section 02 Credentials:  left rail                        | right: Authentication select + API Key
  ──────────────────────── 1px BORDER_SOFT
  section 03 Model catalog:left rail                        | right: Model IDs textarea + Fetch aside card
  footer (tinted): error (optional) + shield note left; Cancel Ghost + Save Primary right
```

Baseline editor constants and rendered values (`view.rs`, `view_editor.rs`, `ui.rs`):

| Concern | Baseline implemented value |
|---|---|
| Outer / card | `PAGE_PAD_X 16`, `PAGE_TOP 10`, card radius `CARD_RADIUS 24`, `EDITOR_HERO_PAD_X 32`, `EDITOR_BODY_PAD_X 32` (geometry uses literal `+32` / `−64`) |
| Form grid | `SECTION_HEAD_W 184`, `SECTION_GAP 28`, fields width = `inner_w − 184 − 28`; name/URL gap `16`; auth/key gap `16`; textarea/aside gap `16` |
| Hero | title `22` dense → `clamp(24, width×0.021, 30)` roomy; title LH ×1.27; lead `13.5/21.6`, max width `EDITOR_LEAD_MAX_W 620`; vertical pads dense→roomy: top `6→17`, after eyebrow `4→8`, before lead `3→5`, bottom `7→15` |
| Section rail | number row 16.5 + margin 4 → h3 top `+20.5`, h3 `17 Semibold / 23.8`, gap `5`, desc `12.5 Regular / 20.625`, `MUTED`; width `184` |
| Fields | label `13 Medium / 19.5`; `label_to_input` `22→24.5`; `input_to_hint` `2→4`; `field_row_gap` `8→13`; `INPUT_H 44`; radius `13`; native single-line EDIT height `22.5`, vertical inset `1`, horizontal inset `15`; multiline inset `12/15` |
| Hints | `12 Regular / 18.6`; Name hint line(s), URL hint, Models URL hint; Key hint FG2 and state-dependent |
| Section pads | sec1 top/bottom `17/15` roomy, `7/6` dense; sec2/3 `15/15` roomy, `6/6` dense |
| Fetch aside | width `clamp(fields_w×0.26, 240, 360)`; `aside_pad 15→8`; status gap `13→8`; caption gap `12→8`; Fetch button `44`; status `13 Regular / 21.84`; caption `11.5 Regular / 17.825`; suggested button `34`; default status `editor.fetch_idle` is non-empty from opening; `TEXTAREA_H 176` roomy, minimum `140` dense; `models` height = `max(aside_content, textarea_min)` so textarea and aside share height |
| Copy button | `COPY_BTN_H 24`, `12 Medium`, icon `14`, gap `6`, sits in the Key label row; editing only |
| Template trigger/menu | trigger `240–340 × 44`, radius paint `13`; menu pad `6`, header `26`, item `36`, max height `432`, item text `13.5`, header `11` |
| Footer | tinted `mix(BG,SURFACE,184)`; `footer_pad_y 12→4`; minimum content `46`; Save `46` high / Cancel `44`; errors `13 Medium /20.15 DANGER_TEXT`; note `12 Regular /19.2 MUTED` with 14px shield; error and note share left column, buttons right |
| Auto-fit guard | `EditorGeometry::new` first lays out naturally. If `max_scroll>0`, it reduces lines in order caption → title → status → error, never below one line, and returns the fitted layout. Painters apply `max_lines` with ellipsis. This is **truncation, not scrolling** in normal windows. |

**Important baseline finding (code-derived).** English new-provider idle copy is already too tall for the “roomy” frame:

| State | Natural card bottom (incl. top offset) | Window height | What `EditorGeometry::new` does |
|---|---:|---:|---|
| EN new idle, 1252×920 | **943.99** (`max_scroll 23.99`) | 920 | reduces caption 2→1 line and status 3→2 lines; returns fitted bottom 904.33. The last caption/status line is ellipsized even at the default size. |
| EN new idle, 1000×720 | **821.63** (`max_scroll 101.63`) | 720 | reduces caption to 1 and status 3→1 (saves 61.505 total); still returns fitted layout with bottom 760.13, `max_scroll 40.13`. There is no further reducible line. Wheel scrolling is ignored on the editor (`ui.rs:1979`). |
| ZH new idle, 1252×920 | 840.70 | 920 | fits naturally; this is why existing tests using a Chinese `sample_editor_vm()` pass at 920. |
| ZH new idle, 1000×720 | 699.75 | 720 | fits naturally. |

The model matches the test's ZH numbers; still reproduce EN in the running app and add EN fixtures in implementation. The direction is unambiguous: the editor's vertical budget is consumed by explanatory copy and roomy controls, not by the data-entry task.

**Caption** — `CaptionButtons::new` delegates to `i18n::caption_layout` (`src/i18n.rs:1492`); `paint_caption` draws it. Strip height `38`; brand tile `20×20` at x=14, gap9; title `12.5 Medium`; window buttons `44×30`, right inset `8`, vertically centered (top `4`). Language capsule `h 26`, full name ≥820px, short code 700–819, hidden <700; autostart toggle same height on its left, track `26×14`, knob Ø10, inset2, gap6, label `12.5 Medium`; both hidden with language selector. Tab/menus: language menu pad `6`, item height `30`, font `13 Medium/Regular`, panel min width `160`. Caption is already dense and carries window drag/hit semantics; recommend **no metric change**.

**Overlays** — `src/ui/view.rs:1580–1692`, `view_overlay.rs`. Modal: max width `464`, pad `26`; icon tile `44×44` radius14; title `18 Semibold / 26`; body `13.5 Regular / 22`, never line-clamped; buttons `44` high, radius16, label14; gaps `22` above and below button row. Toast: max width `780`, body `13.5 Regular / 21.6`, computed `h=24+2+lines×21.6` (single line 47.6), bottom offset `24`, close hit square `44×44`; background `FG`, radius16. Both are already compact relative to web dialogs; copy redundancy is the larger issue.

### 2.3 Token reality: names exist, coupling does not

`src/ui/theme.rs` contains:

- **Colors actually consumed**: `BG FFFBF6EE`, `SURFACE FFFDF8`, `SURFACE_WARM F1E3CF`, `FG 201914`, `FG2 4C4037`, `MUTED 7A6D63`, `META/BORDER/BORDER_SOFT`, `ACCENT 9B5B32` + hover/active/soft/focus, semantic `SUCCESS/WARN/DANGER` + readable text variants, current-row sage tokens, hero ring/text/muted, apply progress/success, `PANEL_SHADOW`, etc. These produce the “Café / 咖啡工坊” identity and are **frozen**.
- **Nominal type scale** `theme::text`: `XS 12`, `SM 14`, `BASE 17`, `LG 20`, `XL 28`, `XXL 42`, `XXXL 64`.
- **Nominal radius scale** `theme::radius`: `SM 10`, `MD 16`, `LG 24`, `PILL 999`.
- **Nominal grid** `CONTAINER_MAX 1180`, `GUTTER 36` — legacy: geometry comments explicitly say full-width fluid with no 1180 cap.

A cross-reference of `src/ui/` outside `theme.rs` finds **zero uses** of `text::…`, `radius::…`, `CONTAINER_MAX`, or `GUTTER`. Painters and geometry use raw literals (`44.0`, `24.0`, `16.0`, `13.0`, `12.5`, …). Even the same `16` radius is repeated as button radius, radius literal and input-specific `13`. `theme.rs` is therefore a color token system today, not yet a density system. That is the first thing the compact plan fixes; otherwise every future spacing change requires editing geometry and painters in lockstep.

Actual effective type roles (not the unused nominal scale):

| Role / location | Current logical type |
|---|---|
| Caption / language / autostart | title `12.5 Medium`; selector/toggle `12.5 Medium`; icons 16 inside controls |
| Main Hero | eyebrow `11.5 Medium` tracking 1.05; pill `10.5 Medium`; Refresh `13 Medium`; model `hero_model_font` clamp `24–36` Display (31.72 at default), LH ×1.12; detail labels `11 Medium`, values `11.5 Mono`, row 18; slots heading `12 Medium`, hint `10.5 Regular`, key `10 Mono`, value `11.5 Mono` |
| Workbench header / columns | title `20 Semibold` LH25.65; subtitle `13 Regular` LH19.5; Add `14 Medium`; column headers `12 Medium` tracking .875, counts `11.5 Mono`; provider name `13 Regular`, meta/badge `11`, avatar initial `12 Medium`; model ID `12.5 Mono`; details: label “Name” `11 Regular` tracking .88, name `19 Medium` LH25.65, dt labels `11 Medium` tracking .66, dd `13.5 Regular` LH20.925, code `12 Mono` LH19.2, id chip `11 Mono`, compatible tag `11 Medium` |
| Command deck | status lines `12.5` LH19.375 (primary guard Medium, others Regular); button labels `14 Medium` |
| Editor | eyebrow `11.5 Medium` tracking1.25, pill `11 Medium`/tracking.88; title `22→roomy 24–30 Semibold`; lead `13.5 Regular/21.6`; rail number `11 Mono Medium`, h3 `17 Semibold/23.8`, desc `12.5 Regular/20.625`; field label `13 Medium/19.5`; hints `12 Regular/18.6`; input/select/fetch button `14`; copy `12 Medium`; error `13 Medium/20.15`; footer note `12 Regular/19.2`; footer buttons `14 Medium` |
| Overlays | modal title `18 Semibold/26`, body `13.5 Regular/22`, button `14 Medium`; toast `13.5 Regular/21.6`; template group `11 Semibold`, items `13.5 Regular/Medium`; language menu `13` |

Actual component heights/spacing summary: caption `38`; Add `40`; ghost Edit/Delete `32` in a `40` action band; provider slot `48` with painted `42`, avatar `26`; model slot `28` with painted `26`; deck `86`, Apply `42`, Undo/Test `40`; editor inputs/select/fetch/trigger `44`, Copy `24`, Save `46`, Cancel `44`, modal buttons `44`, toast close hit `44`. Small paddings range from `2` to `17`; structural values are spread across `view.rs`, `view_main.rs`, `view_editor.rs`, `view_overlay.rs` and `ui.rs`.

---

## 3. Compact design rules and proposed density tokens

### 3.1 Rules

1. **Density is won from padding, stacked helper rows, control chrome and repeated copy — not from shrinking data text.** Provider names stay 13px, model IDs 12.5px mono, editor labels 13px, hints ≥12px, status/body copy ≥12.5px, primary title sizes unchanged. No body/data text drops below the already-small caption sizes (10.5–11px).
2. **One spacing hierarchy:** page inset 16 → main hero / editor card inner inset 24 → workbench column/header inset 16 → content gaps 8/10/12. The previous mix of 32 outer padding and 20–28 column insets is replaced by a predictable ladder.
3. **One control-height system:** 24 inline copy pill (unchanged) → 32 existing ghost actions → 36 compact secondary buttons → 38 inputs/selects/primary CTAs. Textarea stays 176 roomy / ≥140 dense. Action buttons never go below the existing 32px Edit/Delete target; dense list rows keep the already-sub‑32px list-item convention (models were already 28px). No icon or focus ring is removed.
4. **Keep the focal hierarchy.** The large model name (24–36px) and editor title (22–30px) remain. Workbench title drops only one step to 18px because its subtitle disappears. Brand radius 24 / button radius16 / input radius13, hero gradient, warm shadows, sage Current state and terracotta accent are unchanged.
5. **Every size has one owner.** Geometry and painting both read the new tokens. `view.rs` constants may remain as named aliases so call sites stay readable, but their values come from `theme`. Geometry tests assert relationships, not duplicated magic numbers.
6. **No density preference, no new mode.** This is a single improved default. The editor keeps its existing 720–880 continuous adaptation because native resize already depends on it.

### 3.2 Proposed non-color tokens (new; add to `src/ui/theme.rs`)

```rust
/// Proposed compact spacing ramp (logical px). Values below 8 are also used for
/// small optical rhythm; 1–3px glyph centering nudges may stay local.
pub mod space {
    pub const S2: f32 = 2.0;   pub const S4: f32 = 4.0;
    pub const S6: f32 = 6.0;   pub const S8: f32 = 8.0;
    pub const S10: f32 = 10.0; pub const S12: f32 = 12.0;
    pub const S16: f32 = 16.0; pub const S20: f32 = 20.0;
    pub const S24: f32 = 24.0;
}

/// Proposed shared component metrics. Both layout and paint read these.
pub mod control {
    pub const ROW_PROVIDER: f32 = 42.0;      // clickable slot; was 48
    pub const ROW_PROVIDER_BG: f32 = 38.0;   // painted capsule; was 42
    pub const ROW_MODEL: f32 = 26.0;         // was 28
    pub const ROW_MODEL_BG: f32 = 24.0;      // was 26
    pub const AVATAR: f32 = 24.0;            // was 26
    pub const LIST_GAP: f32 = 2.0;           // was 3
    pub const INPUT: f32 = 38.0;             // native EDIT frame + select + template trigger; was 44
    pub const BUTTON_COMPACT: f32 = 32.0;    // Edit/Delete, already 32
    pub const BUTTON: f32 = 36.0;            // Add, Undo/Test, Fetch, modal, Cancel; was 40/44/44
    pub const BUTTON_PRIMARY: f32 = 38.0;    // Apply, Save; was 42/46
    pub const COPY: f32 = 24.0;              // unchanged
    pub const WORKBENCH_INSET: f32 = 16.0;   // replaces 20/22/24/28 column literals
}
```

Typography is component-semantic rather than a multiplier: add `const WORKBENCH_TITLE_PX: f32 = 18.0`, `WORKBENCH_TITLE_LH: f32 = 23.0`, `MODAL_TITLE_PX: f32 = 17.0`, `MODAL_TITLE_LH: f32 = 23.0`, `MODAL_BODY_LH: f32 = 20.5` beside the respective painters or in `theme`. Radius tokens already exist (`theme::radius::MD=16`, `LG=24`); migrate raw `16.0`/`24.0` where they mean those roles and add `INPUT_RADIUS=13` if desired. Existing `theme::text`, `theme::radius`, `CONTAINER_MAX`, `GUTTER` can remain exported for compatibility; this plan does not delete public items.

**Single-source migration map**

| Token/value | Current literal(s) to replace | Files |
|---|---|---|
| `space::S8/S12/S16/S24`, `control::WORKBENCH_INSET` | WB/column x+20/22/24, widths −44/−48/−52; header right−24; deck right−24; hero/editor outer `32`; gaps `12/13/15/17` listed in §4–5 | `view.rs`, `view_main.rs`, `view_editor.rs` |
| `control::LIST_GAP/ROW_PROVIDER(_BG)/AVATAR` | `LIST_GAP 3`, `PROVIDER_ROW_H 48`, painter `row.cy()-21`/height42, avatar `26`, offsets `+8/+9/+21.5` | `view.rs:411–419`, `view_main.rs:721–853`, `ui.rs` wheel/focus uses constants |
| `control::ROW_MODEL(_BG)` | `MODEL_ROW_H 28`, painter `cy()-13`/height26 | `view.rs`, `view_main.rs:891–958` |
| `control::INPUT` | `INPUT_H 44` plus ~12 hard-coded `44.0` in editor layout/paint; native single-line centering already uses `(r.h−h)/2`; template trigger height | `view.rs:1111`, layout `:1240–1531`, `view_editor.rs:999/1013` metadata, `paint_template_trigger`, `ui.rs:native_edit_rect` (no logic change) |
| `control::BUTTON/BUTTON_PRIMARY` | Apply42 / Test/Undo40 / Add40 / fetch44 / modal44 / Cancel44 / Save46; paint radius and pad untouched | `view.rs` geometry, `view_main.rs:603/1245/1279/1300`, `view_editor.rs:986/1013/1193/1217`, `view_overlay.rs:98` |
| `WORKBENCH_TITLE_*`, `MODAL_*` | title20/LH25.65; modal18/26, body LH22 | `view_main.rs:566`, `view.rs:1584–1587`, `view_overlay.rs:70–85` |

**Enforcement:** both geometry and painter must refer to the same token; add a geometry test that asserts painted constants indirectly through exported geometry (`g.apply_btn.h == control::BUTTON_PRIMARY`, `g.name.h == control::INPUT`, etc.) and a screenshot smoke test per DPI.

---

## 4. Main page: compact changes, values and expected gain

### 4.1 Vertical rhythm and Hero

| Item | Actual now | Proposed | Basis |
|---|---:|---:|---|
| `PAGE_TOP` | 10 | 8 | token ramp; lifts both cards 2px |
| `HERO_GAP` | 12 | 8 | gap between hero and workbench |
| `BOTTOM_PAD` | 12 | 8 | outer bottom rhythm |
| `PAGE_PAD_X` | 16 | **16** | already compact; unchanged |
| `HERO_PAD_X` | 32 | 24 | matches card radius scale; inner width +16px |
| `HERO_PAD_TOP` / `HERO_PAD_BOTTOM` | 12 / 12 | 10 / 10 | token ramp |
| `HERO_EYEBROW_H` / gap | 16 / 4 | **16 / 4** | tiny already; unchanged |
| `HERO_COL_GAP` | 28 | 24 | horizontal only |
| `HERO_STACK_GAP` | 7 | 6 | rare `<960` stacked only; optional consistency |
| `HERO_SLOTS_GAP` | 18 | 16 | four slots still one row; columns wider |
| `HERO_SLOTS_DIVIDER_GAP` + `HERO_SLOTS_TOP_GAP` | 10 + 8 = 18 | 8 + 6 = 14 | less dead air around hairline |
| `HERO_SLOT_H` | 33 | **33** | two-line mono micro-label; do not squeeze glyphs |
| `HERO_MIN_H` | 84 | 80 | derived content determines actual height |
| `hero_model_font` | `clamp(24, app_w×.026, 36)` | **unchanged** | visual anchor/hierarchy, not the bottleneck |

Hero with four slots: **135 → 127px** (−8, −5.9%). Without slots: ~84.3 → 80.3px. The 16px extra inner width also gives each of four slots `253.25px` at default vs `247.75px` (EN; ZH 256/250.5) and moves model-information split gaps from 28 to 24 while keeping 52% left width. `paint_hero_content` must replace its literal `hero.x + 32.0` with `HERO_PAD_X`; `hero_eyebrow_metrics`, refresh placement and right-side detail x follow. No color/backdrop/ring changes.

### 4.2 Workbench header and column insets

- Delete `main.subtitle` (copy detail C01). With one title line, `WB_HEAD_H 60→44`, title `20→18px / LH 25.65→23`, still `Weight::Semibold`, tracking may stay `.095em`. One baseline-aligned title + right CTA; no new control.
- Add provider button: height `40→36`, `control::BUTTON`, radius/label weight unchanged; width computed from `btn_width` with the same paint args. In `paint_wb_head`/geometry align right inset to `WORKBENCH_INSET=16` (was24) and title x to header inner inset16 (was `head.x+27`; resulting left is ~15–17px from card edge, use one literal). Keep disabled/hover/pressed/focus logic untouched.
- Column insets: providers/models/details header, list, rows and actions all use **16px** horizontal inset (baseline mix: providers rows24, models rows22, details left24/right28, deck24/28). Column header top inset `12→8`, header height stays20, gap to list `6→4`; list top offset `36→32` (`COL_HEAD_TOP 8 + COL_HEAD_H 20 + COL_HEAD_GAP 4`). This is 4px tighter header zone per column.
- Provider actions band below list: top gap `8→6`, band `40→36`, 32px Edit/Delete buttons centered (`+2` instead of `+4`), bottom `12→8`. Token-derived `PROV_CHROME_H = 32 + 4 + 6 + 36 + 8 = 86` (baseline `100`). Delete `main.double_click_hint` so wider columns do not resurrect a redundant hint; Edit button stays.
- Model column fixed chrome: `32 + 4 + 8 = 44` (baseline `52`, bottom pad 8). Details: head top8/h20, body starts at `col.y+32` (was38), widths `col.w−32`; natural chrome `8+20+4+8 = 40` (baseline50). In `view_main.rs`, replace hard-coded header/shadow positions accordingly; `draw_column_header` fonts stay12/11.5.

### 4.3 Grid proportions, row density and painted geometry

| Item | Actual now | Proposed | Notes |
|---|---:|---:|---|
| Provider column width | `clamp(grid_w×.20, 220, 300)` | `clamp(grid_w×.22, 224, 300)` | more room for names/meta |
| Models column width | `clamp(grid_w×.24, 250, 420)` | `clamp(grid_w×.26, 260, 420)` | long model IDs remain single-line more often |
| Details column | remainder | remainder | default 633.36, minimum 482, wide 1166 |
| Provider slot height | 48 | **42** | row rect grows closer to painted capsule; still two lines |
| Provider painted capsule | 42 (`row.cy()−21`) | **38** (`row.cy()−19`) | radius 11 remains valid; background colors/states unchanged |
| Provider avatar | 26×26 at `row.x+8` | **24×24** at `row.x+8` | radius8, font12 remain; monogram centers via existing VAlign |
| Provider text | name rect `bg.y+3,h18` 13px; sub at `bg.y+21.5`, pill h18 11px; meta h15 11px | name `bg.y+1,h18` 13px; sub `bg.y+19`; Current pill **h17** 11px; meta same15 high at `bg.y+20.5` | fonts stay; only boxes/offsets move; pill vertical padding still ≥2.5px |
| Avatar-name gap / trailing reserve | `av.right()+9`; check diameter16 at right−17 | same | icon hit/logic untouched |
| `LIST_GAP` | 3 | **2** | both lists |
| Provider effective pitch | 51 | **44** (−13.7%) | slot42 + gap2 |
| Model slot height | 28 | **26** | single-line mono 12.5 unchanged |
| Model painted capsule | 26 (`row.cy()−13`) | **24** (`row.cy()−12`) | radius8, indicator Ø14/ring unchanged |
| Model effective pitch | 31 | **28** (−9.7%) | slot26+gap2 |
| Row horizontal widths | provider `col.w−48`, model `col.w−44` | both `col.w−32` | 16px side inset |
| Empty state | `EMPTY_STATE_H 132`, icon24, title13/20.15, body12/18.6 | **unchanged** | empty states are not density bottlenecks; do not shrink |

No change to selection logic, hover/pressed colors, disabled opacity `.42`, Current badge sage palette, scroll-to-row behavior or wheel input. `scroll_to_row` uses the new `PROV_ROW_H/MODEL_ROW_H` and `LIST_GAP` automatically; `ui.rs` wheel deltas (60/48px) are input steps and may stay as-is. Focus rectangles come from row rects.

### 4.4 Command deck

- `DECK_H 86→72`. Status block stays three lines (guard / last switch / key check) at `12.5px` but leading tightens `19.375→18.6` and line gap `4→3`: stack `66.125→61.8px`, centered. Geometry `deck_status` height `66→62`, left x `deck.x+16` (was+28); painter `text_x=sx+15+8` unchanged. Status width grows because buttons shrink/move; ellipsis behavior stays.
- Buttons right inset `24→16`; inter-button gap `8→6`. Primary Apply `42→38` (`control::BUTTON_PRIMARY`), Undo/Test `40→36` (`control::BUTTON`). Width formulas keep existing label/icon/font14/pad/gap; heights only change. `paint_apply_idle`, `_progress`, `_success` keep radius16, gradient, sheen, check icon, colors; their rect comes from geometry so animation remains correct. Undo stays Ghost, Test Outline/Soft cancel states unchanged, Apply disabled opacity unchanged. Deck background `mix(BG,SURFACE,184)` unchanged.
- Result: deck region −14px; its content still centered with 5.1px around the status stack and 17px above/below a 38px primary button.

### 4.5 Main page: predicted geometry and density gain

Assumptions from §1.3. Values are computed with the same formulas using proposed tokens; horizontal paddings/control heights feed the geometry exactly as listed.

| Quantity | Default now → compact | Minimum now → compact | Wide now → compact |
|---|---:|---:|---:|
| Hero `h` (4 slots) | 135 → **127** | 135 → **127** | 135.32 → **127.32** |
| Workbench card top | 195 → **182** | 195 → **182** | 195.32 → **182.32** |
| Grid top | 256 → **226** | 256 → **226** | 256.32 → **226.32** |
| Grid height (`avail_grid_h`) | 565 → **613** (+48) | 365 → **413** (+48) | 684.68 → **732.68** (+48) |
| Provider / Model / Details widths | 243.60/292.32/682.08 → **267.96/316.68/633.36** | 220/250/496 → **224/260/482** | 300/420/1166 → **300/420/1166** |
| Provider row width | 195.60 → **235.96** (+40.36, +20.6%) | 172 → **192** (+20, +11.6%) | 252 → **268** (+16, +6.3%) |
| Model row width | 248.32 → **284.68** (+36.36, +14.6%) | 206 → **228** (+22, +10.7%) | 376 → **388** (+12, +3.2%) |
| Details body width | 630.08 → **601.36** (−28.72, −4.6%) | 444 → **450** (+6, +1.4%) | 1114 → **1134** (+20, +1.8%) |
| Provider viewport; **fully visible rows** | 465; **9 → 12** | 265; **5 → 7** | 584.68; **11 → 14** |
| Model viewport; **fully visible rows** | 513; **16 → 20** | 313; **10 → 13** | 632.68; **20 → 24** |
| Deck top | 821 → **839** | 621 → **639** | 941 → **959** |

> Deck-top correction: compact grid starts higher and is taller. `deck_y = grid_top_y + grid_h`: default `226 + 613 = 839` vs baseline `821` — the deck is **lower** in absolute y because the workbench uses more of the window height for rows; its own height is 14px smaller and it still ends at `911` vs baseline `907`, leaving `BOTTOM_PAD 8` to 920. Minimum `226+413=639`, ends711, +1 border+8=720. Wide `226.32+732.68=959`, ends1031, +1+8=1040. Content still fits exactly without page scroll.

**First-screen capacity gain under the stated scenario:** default Providers **9 → 12 rows (+3, +33.3%)**, Models **16 → 20 (+4, +25.0%)**. At minimum size Providers **5 → 7 (+2, +40%)**, Models **10 → 13 (+3, +30%)**. Without optional slots the baseline is higher: default **10 provider / 18 model rows** and minimum **6 / 11**. The compact hero is then 80px high and grid available height is660 default /460 minimum, predicting default **13 / 22** and minimum **8 / 15**. So across the zero-slot and four-slot cases the honest range is default providers **9–10 → 12–13 (+3)** and models **16–18 → 20–22 (+4)**; minimum providers **5–6 → 7–8 (+2–3)** and models **10–11 → 13–15 (+3–4)**. ZH returns the same counts. These are viewport capacities, not a claim that a typical library has that many entries; when lists are shorter the extra height simply becomes breathing room around the existing content.

**Details width trade-off:** the ratio change intentionally takes ~73px from the widest column and redistributes it to the two interactive lists. Because inset reduction gives back 20px, the net default details body loses only 28.72px. At minimum width the details body actually gains 6px. Long custom Messages URLs may wrap earlier at default; this is a product/QA decision (R1). If any real URL regresses, keep insets but revert ratios to 20/24; row-density gains are unaffected.

---

## 5. Editor page: compact changes, values and expected gain

The editor is where the biggest waste sits: hero copy, three description paragraphs, always-on idle status, over-explanatory hints and 44–46px controls. All changes below are dimensions or microcopy; the same three sections stay in the same order with the same labels/controls, native EDIT behavior, network calls, validation and save semantics.

### 5.1 Shell, hero and form rhythm

| Concern | Actual now (dense 720 → roomy 880+) | Proposed (dense → roomy) | Reason / effect |
|---|---|---|---|
| Card top | `CAPTION_STRIP_H + PAGE_TOP = 48` | **46** (`PAGE_TOP=8`) | shared page token |
| Inner x / width | `+32` / `−64` raw | **`EDITOR_HERO_PAD_X=24`, `EDITOR_BODY_PAD_X=24`** → inner +16px | use constants, not raw literals |
| Rail + gap | `SECTION_HEAD_W 184`, `SECTION_GAP 28` → 212px overhead | **160 + 24 = 184px** overhead | descriptions deleted; titles fit; fields +28px from rail, plus inner +16 = **+44px fields width** |
| Hero lead (`editor.lead`) | 2 lines EN default & dense; 1 line ZH; `13.5/21.6`, max620 | **removed** | duplicates footer promise; title + numbered sections suffice |
| `hero_pad_top` | 6 → 17 | **6 → 12** | smaller top air |
| `hero_gap_after_eyebrow` | 4 → 8 | **4 → 6** | tighter title cluster |
| `hero_gap_before_lead` / lead height | 3 → 5 + lines×21.6 | **removed** | no lead geometry |
| `hero_pad_bottom` | 7 → 15 | **6 → 10** | tighter bottom air |
| Title font / weight | 22 dense; roomy `clamp(24,width×.021,30)` Semibold; LH×1.27 | **unchanged** | strongest page anchor; at1252 =26.29px |
| Eyebrow + pill | 17.5 row; `11.5 Medium` / `11 Medium`; still drawn | **unchanged in recommended target** | optional removal discussed in §7/R4, not counted in gains |
| Template trigger | `240–340×44`, y=hero top+pad_top+mix(8,12) | same width logic, **height 38 (`INPUT_H`)**, y rule unchanged | matches input/select height; relative to hero top it spans y24..62 inside height78.89 at default and y14..52 inside height61.44 dense, so it stays inside the shorter hero |

`EditorGeometry::layout` must stop estimating lead lines, remove `EDITOR_LEAD_*` participation in `hero_h`, and `paint_hero_copy` must stop drawing the lead paragraph and computing `lead_lines`. `t("editor.lead")` left in the table only if some test still references it; otherwise remove EN+ZH entries together. Eyebrow, pill, title drawing order unchanged.

### 5.2 Section rails, fields and controls

| Item | Actual now | Proposed | Notes |
|---|---:|---:|---|
| Section descriptions | 3 paragraphs `12.5/20.625` in left rail; geometry `head_height = 20.5 + 23.8 + 5 + lines×20.625` | **removed**; rail height = 44.3 (number row + h3 only) | EN rail currently estimates 3+5+4 = **12 lines** at default; ZH 2+3+3 = 8. `draw_section_head` stops after h3; geometry uses constant derived from same tokens |
| Section 1 pad top / bottom | 7→17 / 6→15 | **6→14 / 6→12** | `mix_room(dense,roomy)` endpoints |
| Section 2/3 pad top / bottom | 6→15 / 6→15 | **6→12 / 6→12** | same |
| `label_to_input` | 22 → 24.5 | **22 → 24** | label box19.5 + ~4.5 gap; labels/inputs align |
| `input_to_hint` | 2 → 4 | **2 → 3** | hint stays attached to its field |
| `field_row_gap` | 8 → 13 | **6 → 10** | gap between Base URL row and Models URL row |
| `INPUT_H` | 44 | **38** | name, URL, models URL, auth select, Key; radius13 stays; `INPUT_BG` and focus glow unchanged |
| Native single-line EDIT | height22.5, vertically centered in frame, inset x15 | same child height/pad; parent frame38 → centered with 7.75px above/below | `native_edit_rect` already derives from `r.h`; verify floored device coords at 125%/150% |
| Native multiline models | parent height = layout height; insets y12/x15 | parent height still ≥176 roomy / ≥140 dense (**not lowered**) | editing canvas protected; actual default becomes176 vs baseline200 only because verbose idle aside no longer stretches it |
| Copy button | h24, label row centered, font12, icon14,gap6 | **unchanged** | already compact; editing only |
| Field label / hint type | label13 Medium/19.5; hint12 Regular/18.6 | **unchanged** | keeps form readable |
| Fetch aside width | `clamp(fields_w×.26,240,360)` | same formula, new fields width → default245.44→**256.88**, min240 unchanged, wide360 | |
| `aside_pad` | 8 → 15 | **8 → 12** | |
| `aside_status_gap` | 8 → 13 | **6 → 10** | |
| `aside_caption_gap` | 8 → 12 | **8 → 10** | |
| Fetch button | h44, Outline (Soft while fetching), text14 | **h36 (`control::BUTTON`)**, same styles/icons/colors | `paint_models_aside` and `g.fetch_btn` share token |
| Status text | `13 Regular /21.84`; rect packed actual lines; idle always non-empty | same type; **idle renders no status block**; loading/result states unchanged semantics | see E-copy; geometry treats empty status as 0 lines |
| Caption | `11.5 Regular /17.825` FG2, bottom-aligned | same type; compact dynamic copy | predicted EN stays 2→2 lines at both sizes for the empty-base `{Base URL}` placeholder (fewer characters, but still wraps); ZH improves 2→1 at both sizes. A real longer URL token may still wrap; that is acceptable. |
| Suggested models button | Outline, icon Check16, text13, height34 in caption slot | **unchanged** | fallback state still replaces caption; no new stacking |
| Copy / fetch / fallback interactions | enabled flags from VM, focus rings | **unchanged** | no behavioral change |
| Footer pad y | 4 → 12 | **4 → 10** | |
| Footer min content height | 46 | **38** | max(errors+note, 38) |
| Save provider button | Primary, Check18, label14, radius16, h46 | **h38 (`control::BUTTON_PRIMARY`)**, width formula unchanged | only accent primary on page stays |
| Cancel button | Ghost, label14, radius16, h44 | **h36 (`control::BUTTON`)** | width formula unchanged |
| Error / note type | error 13 Medium/20.15 DANGER_TEXT + Alert16; note12/19.2 MUTED + Shield14 | **unchanged** | errors keep priority; text rewriting shortens |
| Auto-fit guard | `EditorLineLimits` iterative reduce | **keep unchanged** as safety net for pathological input | acceptance: normal idle copy must fit naturally without invoking reductions |

`paint_editor`, `paint_fields`, `paint_auth_select`, `paint_copy_button`, `paint_models_aside`, `paint_footer` need the literal `44.0`/`46.0` heights and padding constants replaced with tokens; geometry formulas currently spell `44.0` twelve times plus `fetch 44`; replace all with `INPUT_H`/`BUTTON`. Color tokens `INPUT_BG = mix(BG,SURFACE,122)`, focus ring, aside bg `mix(SURFACE_WARM,SURFACE,122)`, footer tint stay identical.

### 5.3 Field widths actually gained at default / minimum

EN values from the geometry model (ZH uses same widths; only button widths differ):

| Field/region | 1252 wide now → compact | 1000 wide now → compact |
|---|---:|---:|
| Inner content width | 1156 → **1172** | 904 → **920** |
| Fields column `fields_w` | 944 → **988** (+44) | 692 → **736** (+44) |
| Name input width | 269.12 → **281.88** | 230 → **230** (floor keeps intended single-line placeholder) |
| Base URL input width | 658.88 → **690.12** | 446 → **490** |
| API Key input width | 664 → **708** | 412 → **456** |
| Auth select width | 264 → **264** | 264 → **264** |
| Models textarea (`fetch_w`) | 682.56 → **715.12** | 436 → **480** |
| Fetch aside width | 245.44 → **256.88** | 240 → **240** |

Auth width stays capped at264 because its longest label is short; the extra space goes to the Key input. Name width formula is kept (`min_name_w=230` when row≥416); only available width increases.

### 5.4 Editor: predicted before/after and why the page becomes readable again

| Region (EN, new idle) | 1252×920 now natural → compact | 1000×720 now natural → compact |
|---|---:|---:|
| Hero incl. title/lead | 139.09 → **78.89** (−60.20) | 108.64 → **61.44** (−47.20) |
| Section 01 Connection | 245.80 → **203.20** (−42.60) | 231.40 → **179.20** (−52.20) |
| Section 02 Credentials | 182.43 → **107.60** (−74.83) | 164.43 → **92.60** (−71.83) |
| Section 03 Model catalog | 254.67 → **224.00** (−30.67) | 211.17 → **174.00** (−37.17) |
| Footer | 71 → **59** (−12) | 55 → **47** (−8) |
| 3 one-pixel section rules + card top | 3 + 48/46 | 3 + 48/46 |
| **Natural bottom of card (`doc_top + card.h`) / viewport** | **943.99 → 721.69** in 920 (−222.30, −23.5%) | **821.63 → 603.24** in 720 (−218.39, −26.6%) |
| **Bottom slack without truncation** | −23.99 → **+198.31** | −101.63 → **+116.76** |

ZH predicted idle bottom: 1252 **840.70 → 721.69** (−119.01, −14.2%); 1000 **699.75 → 603.24** (−96.51, −13.8%). Wide 1920×1040: EN 908.25 → **726.40** (−181.85, −20.0%); ZH 843.08 → **726.40** (−116.68, −13.8%). All predicted with zero clipping and `max_scroll=0`. Both languages now share the same outer silhouette because static copy no longer drives height.

Why each section drops (EN default): S01 loses two-line Name hint, shortens Models URL hint to one line, reduces 44→38 inputs and vertical gaps; S02 baseline was **held open by the 5-line credentials description (152.43 rail height)** while fields only needed91.10 — deleting rail copy lets fields define 107.60; S03 baseline aside content200.17 exceeded textarea176 because idle status alone added78.52; no idle status + compact aside chrome leaves textarea176 as the minimum driver → section224. Footer shortens by eight-pixel buttons and two-line padding.

**Dynamic states check (predicted).** With compact type unchanged, model the aside at default status width204.88 / dense196. Using representative runtime summary `已拉取 24 个模型（1 页，HTTP 200，312 ms）` (the core's own format) and proposed strings:

| State | Lines predicted (default / dense) | Aside height growth above textarea floor (default / dense) | Fits naturally? |
|---|---:|---:|---|
| Idle (no status) | 0 / 0 | 0 / 0 | yes, both |
| Fetching (`editor.fetch_running`) | 2 / 2 | 0 / +5.33 | yes |
| Success (`editor.fetch_success`) | 3 / 3 | +5.17 / +27.17 | yes |
| Filtered success | 4 / 5 | +27.01 / +70.85 | yes |
| Failed (timeout summary + suffix) | 5 / 5 | +48.85 / +70.85 | yes |
| No confirmed models (`editor.fetch_no_confirmed`) | 6 / 6 | +70.69 / +92.69 | yes: default bottom ≈792.4 <920; minimum worst predicted ≈695.93 <720 (≈24px margin) |

Growth is `aside_content − textarea_floor`; for example filtered default is 203.01 − 176 = +27.01. These are estimates from the same estimator; the dense no-confirmed case is the tightest normal state and gets an explicit real-GDI test. Extreme generated errors still rely on the existing guard, not on deleting safety copy. Note the `{summary}` inside is produced by `netcheck.rs` as fixed Chinese even in the English UI today; shortening that shared core string is a separate decision (R8), so these counts keep it unchanged.

---

## 6. Copy audit: remove, condense, and what must stay

All strings below come from `TABLE_EN` / `TABLE_ZH_CN`. Counts are Unicode code points in the static template, before runtime interpolation; EN/ZH = `before→after`. Chinese code-point count is not pixel width. “Delete” means remove from the rendered UI (and remove the EN+ZH table entry if no non-rendered caller keeps needing it); it does not remove any control or capability. For dangerous/required notices, the criterion is not length but whether every fact needed for informed consent survives.

### 6.1 Delete from the UI — original → gone

| ID / priority | Key & surface | Original EN | Original ZH | Chars EN / ZH | Why it can go; how the user still understands |
|---|---|---|---|---|---|
| C01 **P0** | `main.subtitle` · workbench header second line | `Choose a provider and model, then test or apply to Claude.` | `选择供应商与模型，再检测或应用到 Claude。` | 58→0 / 24→0 | Restates the column contents and the visible deck buttons `Test selected key`, `Apply selected model to Claude`. Removing it lets the header become one line. |
| C02 **P0** | `main.double_click_hint` · right of Edit/Delete | `Double-click to edit` | `双击可编辑` | 20→0 / 5→0 | Optional shortcut; dedicated Edit button with pencil is always visible. Hint was already hidden under 70px remaining width. Shortcut still works. |
| C03 **P1** | `details.label.name` · above provider name in details | `Name` | `名称` | 4→0 / 2→0 | The large 19px provider name directly under “Connection profile” is self-identifying. Removes one dt row; no data removed. |
| C04 **P0** | `editor.lead` · dark editor hero | `Update connection info and model catalog. Saving only writes to this tool's provider library and never changes Claude configuration.` | `更新连接信息与模型目录。保存只写入本工具的供应商库，不会改动 Claude 配置。` | 132→0 / 41→0 | First sentence restates title + sections; second duplicates the footer promise near Save. Title, sections and rewritten footer note make scope clear. |
| C05 **P0** | `editor.section1.desc` · rail 01 | `Give the provider a name and enter the compatible endpoint that Claude Code will use.` | `给供应商起个名字，并填写 Claude Code 要访问的兼容地址。` | 85→0 / 34→0 | Restates labels Provider name/Base URL; URL hint already explains `/v1/messages`. |
| C06 **P1** | `editor.section2.desc` · rail 02 | `Choose an authentication mode and enter the matching credentials according to the provider's Anthropic-compatible docs.` | `按供应商的 Anthropic 兼容文档，选择认证方式并填写对应凭据。` | 119→0 / 35→0 | Auth select labels already name both modes and header names; key hint states required/masked. This is generic advice, not a required warning. Support may opt to keep one short line at zero predicted height cost (R3). |
| C07 **P0** | `editor.section3.desc` · rail 03 | `Maintain the list manually or fetch it from the provider's API. The first model becomes this provider's default.` | `手动维护，或从供应商接口拉取列表。第一行模型将作为该供应商的默认选择。` | 112→0 / 35→0 | Label `editor.label.models` already states “one per line; first is default”; Fetch button and placeholder show the two input methods. |
| C08 **P0** | `editor.name.hint` · under Provider name | `Used to distinguish providers; stored locally only.` | `用于区分不同供应商，仅保存在本地。` | 51→0 / 17→0 | Label + example placeholder explain the field; footer states local-only storage. Frees one/two hint lines and 18.6–37.2px of layout. |
| C09 **P0** | `ph.key` · create Key cue/placeholder | `Paste API Key or Token` | `粘贴 API Key 或 Token` | 22→0 / 18→0 | Persistent label `API Key` + required/masked hint already say what to enter. Editing state shows the existing masked value, so placeholder only appeared on create. |
| C10 **P0** | `ph.models_url` · optional Models URL placeholder | `Leave blank to use /v1/models from the main Base URL` | `留空则沿用主 Base URL 的 /v1/models` | 52→0 / 28→0 | The fetch caption beneath the Fetch button already states what an empty field requests with the real base URL token; label says optional. Example placeholders for Name/URL/Models stay. |
| C11 **P0** | `editor.fetch_idle` · aside status before any fetch | `Click the button to request the model catalog using the current connection info.` | `点击按钮后，才会按当前连接信息请求模型目录。` | 80→0 / 22→0 | It only describes the adjacent `Fetch models` button and existing caption; showing no status until an operation starts is clearer. Remove idle status text, keep the idle flag for internal state and language resync; status appears when running/result exists. |
| C12 **P1** | `editor.fetch_cancelling_wait` · status while cancelling | `Cancelling fetch, please wait…` | `正在取消拉取，请稍候…` | 30→0 / 11→0 | The Fetch button itself changes to disabled `Cancelling…` (`editor.fetch_cancelling`) with spinner feedback. Clear/omit the old info status instead of repeating it below. Failure/cancel-result remains. |
| C13 **P2** | `toast.key_copied` · success toast on copy | `API key copied to clipboard.` | `已复制 API Key 到剪贴板。` | 28→0 / 17→0 | Direct manipulation already turns the clicked button green with the success palette and label `Copied` / `已复制` for `COPY_MS=1500` (the Copy icon stays). Toast duplicates it for 4.2s. Failure toasts (`toast.copy_failed*`) stay. Product may keep this as optional confirmation; no geometry gain. |

**Deferred deletions not included in the totals or layout target:** `editor.eyebrow` (`Providers & Models` / `供应商与模型`, 28 EN chars) plus `editor.eyebrow_pill` (`Edit details` / `资料编辑`) repeat the main heading/title context and the pill “Edit details” also appears on Add. Removing the whole eyebrow row is technically possible and would save another ~21–23px of hero height, but weakens the existing Café editorial rhythm and requires moving the template trigger; treat as a separate product/design decision (R4). Do not silently drop it as part of a density refactor.

### 6.2 Condense and deduplicate — main page / shared status

| Key & surface | Before EN → After EN | Before ZH → After ZH | Chars EN / ZH | Rationale |
|---|---|---|---|---|
| `status.guard_idle_no_process` · deck line 1 | `Running Claude sessions: idle (no running Claude session detected)` → `Claude sessions: none running · safe to switch` | `运行中 Claude 会话：空闲（未检测到正在运行的 Claude 会话）` → `Claude 会话：未运行 · 可切换` | 66→46 / 37→19 | “Running … no running” repetition removed; still states no session and safe to switch. |
| `status.guard_idle_sessions.one` / `.other` | `Running Claude sessions: idle ({n} session not replying, PID {pids}); safe to switch or undo.` → `Claude sessions: idle ({n} not replying, PID {pids}) · safe to switch or undo.` (other: same with `{n} not replying`) | `运行中 Claude 会话：空闲（{n} 个会话均未在回复，PID {pids}）；可切换或撤销。` → `Claude 会话：空闲（{n} 个未在回复，PID {pids}）· 可切换或撤销。` | 93/94→78; 49→43 | Keeps idle-but-alive distinction, count, PIDs and both safe actions. Both plural entries updated; placeholders unchanged. |
| `status.guard_busy_sessions` | `Running Claude sessions: replying/busy (PID {pids}); wait for the current reply to finish before switching or undoing.` → `Claude sessions: busy (PID {pids}) · finish or interrupt the reply before switching or undoing.` | `运行中 Claude 会话：正在回复/忙碌中（PID {pids}）；请等当前回复结束后再切换或撤销。` → `Claude 会话：忙碌（PID {pids}）· 结束或中断当前回复后再切换或撤销。` | 118→95 / 51→43 | Keeps blocking reason/PIDs and both recovery choices; removes doubled “replying/busy”. Safety meaning unchanged. |
| `status.guard_unknown_detail` | `Running Claude sessions: unable to confirm idle ({detail}); switching and undo will be refused.` → `Claude sessions: idle unconfirmed ({detail}) · switching and undo blocked.` | `运行中 Claude 会话：无法确认是否空闲（{detail}）；切换与撤销会被拒绝。` → `Claude 会话：无法确认空闲（{detail}）· 已禁用切换与撤销。` | 95→74 / 43→37 | Keeps uncertainty, detail, and the refusal/blocked consequence. Embedded `status.guard_unknown_process` kept as diagnostic. |
| `status.last_switch_none` · deck line 2 | `Last switch: none (nothing to undo)` → `Last switch: none` | `上次切换：无（没有可撤销的切换）` → `上次切换：无` | 35→17 / 16→6 | Parenthetical restates disabled Undo button. |
| `status.check_idle` · deck line 3 | `Key check: not run yet. Select a provider and model, then click "Test selected key".` → `Key check: not run yet.` | `Key 检测：尚未检测。选择供应商与模型后点击“测试所选 Key”。` → `Key 检测：尚未进行。` | 84→23 / 34→12 | Icon `Key` + text already say check not run; the deck button right there gives the action. |
| `toast.refreshed` | `Refreshed: re-read Claude configuration, provider library, and running session status.` → `Refreshed.` | `已刷新：重新读取 Claude 配置、供应商库与运行中会话状态。` → `已刷新。` | 86→10 / 32→4 | Routine success should be brief; refreshed lists/hero visibly update. |
| `toast.undo_success` | `Undid last switch ({provider} / {model}). Previous configuration restored. Please start a new Claude session.` → `Undid last switch ({provider} / {model}); previous config restored. Start a new Claude session.` | `已撤销上次切换（{provider} / {model}）。已恢复到切换前的配置。请新开 Claude 会话。` → `已撤销上次切换（{provider} / {model}），之前的配置已恢复。请新开 Claude 会话。` | 109→95 / 55→53 | Keeps what was undone, restored state and the required “new session” consequence; removes repeated subjects. |

**Kept deliberately on main/shared:** `btn.apply` (`Apply selected model to Claude`), `btn.test_key`, `btn.undo`, `btn.add_provider`, `btn.save_provider`, `btn.refresh`, `status.guard_unknown_process`, `status.last_switch`, `status.check_running` (discloses that a minimal `hi` request is sent and the 15s timeout), `status.check_prefix` / `status.check_prev_prefix` (stale-result guard is essential), `status.check_cancelling`, `status.check_result`, `hero.optional_slots_hint` (`Replaced when set` is only four words and explains conditional replacement), all `hero.warning.*`, both `tag.read_only` occurrences (Hero = config is read-only; details = connection profile is read-only; different scopes), `provider.current_badge` (active config is distinct from the warm selected row), `provider.models_count.*`, `details.models_url_unset`, `details.openai_compatible`, `auth.bearer`, `auth.api_key`. Toast `toast.key_usable`, `toast.autostart_on/off`, `toast.provider_saved/deleted`, `toast.check_cancelled` are short routine outcomes; async completion/key usability and registry-persisted autostart benefit from salient confirmation and are not removed. `toast.autostart_off` is already compact in ZH; leave it rather than trade meaning for two characters.

### 6.3 Condense and deduplicate — editor copy

| Key & surface | Before EN → After EN | Before ZH → After ZH | Chars EN / ZH | Rationale |
|---|---|---|---|---|
| `editor.note` · footer near Save (single canonical storage statement) | `Fetched results only fill the editor fields; saving only updates this tool's provider library and never changes Claude configuration.` → `Saves to this tool's provider library only — Claude config is unchanged.` | `拉取结果只填入当前编辑框；保存只会更新本工具的供应商库，不会修改 Claude 配置。` → `仅保存到本工具的供应商库，不会改动 Claude 配置。` | 133→72 / 43→28 | First clause belongs to fetch status (already explained there); keeps the substantive “not Claude config” promise at the decision point. One line in EN/ZH at both target widths by predicted width (was 2 EN lines at dense). |
| `editor.models_url.hint` | `Can be a base URL (e.g. https://api.minimax.cn/v1) or a full /v1/models URL; used only by this tool to fetch the model catalog, never written to Claude configuration.` → `Base URL or full /v1/models URL; only used here to fetch models, never written to Claude config.` | `可填基址（如 https://api.minimax.cn/v1）或完整 /v1/models；只用于本工具拉取模型目录，不会写入 Claude 配置。` → `可填基址或完整 /v1/models 地址；仅用于本工具拉取列表，不会写入 Claude 配置。` | 166→96 / 76→48 | Keeps accepted formats, single purpose, and “not written to Claude config”; drops redundant example and “model catalog” wordiness. Geometry lines: EN 1→1 at default but 2→1 at minimum; ZH 1→1. |
| `editor.key_hint.new` · required field | `Required: paste your API key. The field is masked and never shows plain text.` → `Required · input is masked.` | `必填：请粘贴 API Key；输入框为密码样式，不会显示明文。` → `必填 · 输入内容会隐藏。` | 77→27 / 31→13 | Required and masking survive; persistent label + (removed) placeholder made “Paste your API key” redundant. Predicted EN dense 2→1 line, default1→1, ZH1→1. |
| `editor.key_hint.existing` | `Leave blank to keep the existing key` | `留空保留现有 Key` | unchanged | Already concise and important editing rule. |
| `editor.fetch_caption.new` · empty URL default | `When no models URL is set, requests {token}/v1/models by default.` → `If empty, requests {token}/v1/models.` | `未填写模型列表地址时，默认请求 {token}/v1/models。` → `留空时请求 {token}/v1/models。` | 65→37 / 34→24 | Same default rule anchored under Fetch; shorter; keeps `{token}`. |
| `editor.fetch_caption.editing` | `Using main Base URL: will request {token}/v1/models, paging up to 20 pages automatically.` → `Uses main Base URL: {token}/v1/models (up to 20 pages).` | `沿用主 Base URL：将请求 {token}/v1/models，自动翻页最多 20 页。` → `沿用主 Base URL：{token}/v1/models（最多 20 页）。` | 89→55 / 47→40 | Keeps base inheritance, path, and pagination cap; removes future-tense filler. Real token length still determines wrap. |
| `editor.fetch_caption_custom` | `Custom models URL set: will request /models under that URL.` → `Custom models URL: requests /models under it.` | `已单独设置模型列表地址：将请求该地址下的 /models。` → `已设模型列表地址：请求该地址下的 /models。` | 59→45 / 29→25 | Same endpoint behaviour in fewer words. |
| `editor.fetch_running` · status while fetching | `Fetching model list… (up to 15 seconds; you can click "Cancel fetch"; fields and save are temporarily locked)` → `Fetching models… up to 15 s. Inputs and Save are locked.` | `正在拉取模型列表…（最多等待 15 秒；可点击“取消拉取”，期间输入框和保存暂时锁定）` → `正在拉取模型…最多 15 秒；输入与保存已锁定。` | 109→56 / 43→24 | Button already says `Cancel fetch`; status keeps operation, timeout, temporary lock. Predicted EN 2 lines both sizes instead of long block. |
| `editor.fetch_success` · generic success | `{summary} replaced the model list on the left; it is written to the provider library only after you click "Save provider".` → `{summary} Save provider to keep this list.` | `{summary} 已替换左侧模型列表；点击“保存供应商”后才会写入供应商库。` → `{summary} 点击“保存供应商”后才会写入供应商库。` | 122→42 / 39→29 | The list visibly changed; tells the user the list is not yet kept and which button commits it. Keeps `{summary}` once. |
| `editor.fetch_success_filtered` · template partial filter | `{summary} Kept {kept} of {total} models that this template confirms support Anthropic Messages; they replaced the list on the left. Review them, then click “Save provider”.` → `{summary} Kept {kept}/{total} models confirmed for Anthropic Messages. Review, then Save provider.` | `{summary} 已按模板筛选出 {kept}/{total} 个确认支持 Anthropic Messages 的模型，并替换左侧列表；请检查后点击“保存供应商”。` → `{summary} 已筛选出 {kept}/{total} 个确认支持 Anthropic Messages 的模型；检查后点击“保存供应商”。` | 172→98 / 84→72 | Keeps template-based filtering, ratio, Anthropic Messages qualification, review + Save. `{kept}`,`{total}`,`{summary}` intact. |
| `editor.fetch_no_confirmed` · filter leaves nothing | `{summary} None of the {total} fetched models is confirmed by this template to support Anthropic Messages, so the list on the left was not changed. Use the suggested models or edit manually.` → `{summary} This template confirms none of the {total} models for Anthropic Messages. Models unchanged; use suggested models or edit manually.` | `{summary} 拉取到的 {total} 个模型中，没有模板确认支持 Anthropic Messages 的模型，左侧列表未改动；可填入下方推荐模型或手动填写。` → `{summary} 模板未确认这 {total} 个模型支持 Anthropic Messages；模型列表未改动，可填入推荐模型或手动填写。` | 189→140 / 83→71 | Keeps why filtered/unchanged and both recovery paths. Still the longest status; dense EN predicted6 lines; see §5.4 and R5. |
| `editor.fetch_empty` | `{summary} The list on the left was not changed; retry later or continue editing manually.` → `{summary} Models unchanged. Retry later or enter them manually.` | `{summary} 左侧列表未改动；可稍后重试或继续手动填写。` → `{summary} 模型列表未改动；可稍后重试或手动填写。` | 89→63 / 31→29 | Keeps unchanged + retry/manual choices; “left” implied by layout. |
| `editor.fetch_cancelled` | `{summary} The list on the left was not changed.` → `{summary} Models unchanged.` | `{summary} 左侧列表未改动。` → `{summary} 模型列表未改动。` | 47→27 / 18→18 | Cancellation result and unchanged state survive; ZH wording clarified without length change. |
| `editor.fetch_failed` | `{summary} The list on the left was not changed; adjust and retry or continue editing manually.` → `{summary} Models unchanged. Adjust and retry, or edit manually.` | `{summary} 左侧列表未改动；可修改后重试或继续手动填写。` → `{summary} 模型列表未改动；请调整后重试或手动填写。` | 94→63 / 32→30 | Keeps failure leaves list untouched + three actions; root reason remains in `{summary}`. |

**Kept as-is in editor copy:** fetch-family buttons/labels (`editor.fetch_models`, `editor.fetch_cancel`, `editor.fetch_cancelling`), `editor.fetch_failed_reason`, `editor.use_suggested_models`, `editor.title.*`, `editor.label.name`, `editor.label.models_url` (compatibility/optional info still useful), `editor.label.models`, `field.*`, `auth.*`, `ph.name`, `ph.url`, `ph.models` (example/format, not instruction duplication), `editor.fetch_caption_default` (fallback limits 1 MiB/15s; only used when VM caption blank), `btn.copy_key`/`btn.copied`, `btn.save_provider`, `btn.cancel`, and all rare spawn/panic/missing-provider reasons. The template trigger placeholder `Start from a template…` / `从模板开始（可选）…` is already short; ZH “（可选）” is slightly verbose but harmless and not worth a translation churn alone (optional polish, not counted).

### 6.4 Condense and deduplicate — destructive / blocked dialogs (meaning preserved)

| Key & surface | Before EN → After EN | Before ZH → After ZH | Chars EN / ZH | What is preserved / why safe |
|---|---|---|---|---|
| `modal.delete.message.one` / `.other` · destructive confirmation body | `Delete provider "{name}"?` + newline + `Its {n} model configuration(s) will also be removed and cannot be recovered.` + blank line + `This only modifies this tool's encrypted provider library and does not change Claude configuration.` → `"{name}" and its {n} model configuration(s) will be removed and cannot be recovered.` + blank line + `Only this tool's encrypted provider library changes; Claude configuration is not touched.` | `确定要删除供应商「{name}」吗？` + `将同时删除它的 {n} 个模型配置，且无法恢复。` + `此操作只修改本工具的加密供应商库，不会修改 Claude 配置。` → `将永久删除「{name}」及其 {n} 个模型配置，且无法恢复。` + `仅修改本工具的加密供应商库，不会改动 Claude 配置。` | 200/201→172/173; 77→63 | Removes only the repeated question because the dialog title `Delete provider?` / `确认删除供应商` and Danger button already ask it. **Keeps** exact provider name, model count (singular/plural), what is deleted, irreversibility “cannot be recovered”, and scope “only this tool's encrypted library, not Claude config”. Title and buttons unchanged. `.one`/`.other` still driven by existing `tnf` plural logic. |
| `modal.apply_failed.session_busy` · blocked apply body | `No configuration was written.` + newline + `A Claude session is active; please interrupt it or wait for the active Claude session.` → `No configuration was written. Interrupt the active Claude session or wait for its reply to finish, then retry.` | `未写入任何配置，` + newline + `claude会话活动中，请中断或等待当前活动的claude会话。` → `未写入任何配置。请中断当前 Claude 会话，或等它完成回复后重试。` | 116→110 / 41→35 | Keeps the critical “no configuration was written” guarantee, cause, both remedies (interrupt or wait), and adds explicit retry; also fixes awkward duplicated wording/lowercase `claude`. Two lines still forced by width prediction; title `Failed to apply configuration` unchanged. |

**Dangerous / recovery copy explicitly retained, not truncated for density:** `modal.delete.title`, `btn.delete`, `btn.cancel` (Danger styling and focus default untouched); `modal.template_overwrite.title` and long `modal.template_overwrite.message` remain verbatim — the latter enumerates every replaced field (provider name, Base URL, auth mode, models URL) and cleared field (API Key, model list, fetch status) plus “Saved providers are not changed”; do not compress that factual list. `modal.apply_failed.title`, `err.apply_failed_generic`, `err.apply_aborted`, `err.apply_spawn_failed`, `modal.undo_failed(_title)`, `modal.save_failed.title`, `editor.save_failed`, `editor.save_missing_provider`, `toast.undo_success` (new-session warning retained), `status.guard_busy*`/`unknown*` consequences, `editor.error.key_required`, `editor.url.hint` (`Do not end with /v1; Claude Code appends /v1/messages.`), `editor.key_hint.existing`, `hero.warning.pending/read_failed/no_config/invalid_config`, `editor.fetch_failed_reason`, `toast.copy_failed*`, `toast.autostart_failed` all remain. Overlay geometry for modal is independent of copy and described next.

### 6.5 Aggregate copy effect and non-visible strings

- Over the rows marked for deletion/rewrite above (excluding deferred eyebrow and leaving `toast.autostart_off`/most retained text untouched), static template characters fall **EN 3501 → 1792 (−48.8%)**, **ZH-CN 1440 → 872 (−39.4%)**. This counts menu/label/error/status templates once each, including two plural variants; it excludes runtime names, URLs, PIDs and `{summary}` payload in both before and after. It is a measure of text removed from the interface definition, not a claim that every screen is half as wordy. The large wins are the three editor hooks (hero lead, rail descriptions, idle status) that were occupying multi-line layout blocks.
- **Not visible copy — do not credit or touch as density wins:** `MainVm.guard_badge` is populated in `ui.rs` from `status.guard_idle/busy/unknown`, but `view_main.rs` never reads it (caption badge was removed). `MainVm.provider_count_text` / `model_count_text` are populated but painting recomputes counts through `tnf`; `summary.*`, `details.summary_template`, `details.models_url_compat`, `hero.slots_summary_header` are referenced only by helper/tests (`build_config_summary`, `build_provider_details`, `describe_slot_models`), not painted by the GUI. They are harmless legacy and can be cleaned separately, not presented as compact UX improvements. `.one/.other` count keys flagged “unused” by a naive search are used dynamically through `tnf`; do not delete them.
- **CLI is not a target.** `docs/cli.md`, `src/cli.rs`, JSON keys/error codes and human CLI summaries stay unchanged. Core `netcheck.rs` summaries stay unchanged in this plan.

### 6.6 Overlay metrics (same colors, same meaning)

**Modal is the only overlay whose geometry changes.** It already avoids truncation; compaction makes it lighter without hiding content.

| Token / region | Now | Proposed | Where |
|---|---:|---:|---|
| panel max width | 464 | **464** | `MODAL_MAX_W`; don't narrow (would increase wraps) |
| panel pad | 26 | **22** | `modal_layout`, `paint_modal` inner x/width `p.w−2×pad`; corners24 unchanged |
| icon tile | 44×44, glyph21 at +11.5 | **40×40**, glyph21 at +9.5; gap to title effectively `44+14=58` → `40+12=52` | `paint_modal` `g.icon`; `paint_modal` icon offset; geometry `icon_h` |
| title | 18 Semibold / LH26 | **17 Semibold / LH23**, trailing title gap `8→6` | `MODAL_TITLE_PX/LH`, `paint_modal`, `modal_layout` |
| body | 13.5 Regular / LH22 | **13.5 Regular / LH20.5** | `MODAL_BODY_PX/LH`, `modal_message_lines` uses the new LH for height |
| buttons | h44, 14 Medium, radius16, top gap22/bottom22 | **h36**, same font/radius/horizontal pad and widths, top gap **18**/bottom **18** | `modal_layout`, `paint_modal` `draw_button` height comes from rect; `BUTTON` token |

Resulting geometry: `old h = 180 + 26×titleLines + 22×bodyLines`; `new h = 152 + 23×titleLines + 20.5×bodyLines` (title gap folded). Using `modal_message_lines` conservative estimator: generic single-line title/body **228 → 195.5px (−32.5)**; delete confirmation EN with rewritten body 6→5 lines **338 → 277.5px (−60.5, −17.9%)**; ZH delete **294 → 236.5 (−57.5, −19.6%)**; EN session-busy **272 → 236.5 (−35.5)**; ZH **250 → 216 (−34)**; unchanged template-overwrite copy alone shrinks **338 → 298 (−40, −11.8%)** purely from metrics. All bodies still paint unlimited lines (`usize::MAX`); vertical placement remains centered `((height−h)/2).round().max(8)`. Colors for dim `argb(133,FG)`, icon tile, danger mix, `SURFACE`, borders are untouched.

**Toast:** keep metrics unchanged (`TOAST_MAX_W 780`, font13.5/21.6, padding, radius16, close hit44, bottom24, dark `FG` surface). It is already the densest surface; shortening `toast.refreshed`/`undo_success` reduces reading time but expected height stays single- or few-line; shrinking feedback text/target has poor risk-to-reward. **Language menu** (`pad6`, item30, min width160) and **template menu** (`pad6`, header26, item36, max432, radius16, item text13.5) are already dense, stateful tab/arrow-key targets and are unchanged. **Caption** unchanged (§2.2). 

---

## 7. Prioritized change list by surface

Priorities are risk-weighted: **P0** = high-value, low ambiguity, do first; **P1** = coordinated geometry/copy or product-sign-off, still recommended; **P2** = optional polish/defer, not required for the headline gains.

### 7.1 Main page (`src/ui/view.rs`, `view_main.rs`, `i18n.rs`, `theme.rs`)

| ID | Priority | Concrete change | Expected gain / dependency |
|---|---|---|---|
| M01 | P0 | Add `theme::{space, control}` density tokens and typography constants; alias existing `PROVIDER_ROW_H/MODEL_ROW_H/...`; freeze color module | Single adjustment point; prerequisite for M02–M10/E01–E09 |
| M02 | P0 | Delete `main.subtitle`; `WB_HEAD_H 60→44`; title 20/25.65→18/23; add right inset24→16; Add button40→36 | Header −16px; gives rows +16px viewport; less scanning |
| M03 | P0 | Unify workbench column insets to16 (from 20/22/24/28); header top12→8, list top36→32; provider actions band tighten | +12 to +40px row width; provider chrome100→86, model chrome52→44, details50→40; combined with M02 + M08 gives viewport +62/+62/+105 |
| M04 | P1 | Rebalance widths `.20/.24` clamps `220/250..` → `.22/.26` clamps `224/260..`; test long URLs | Provider +24.36px, Models +36.54px at default; details −73.2 column width but only −28.72 body after M03; revert ratios only if URL QA fails |
| M05 | P0 | Provider rows: slot48→42, capsule42→38, avatar26→24, internal offsets per §4.3; `LIST_GAP 3→2`; keep fonts | Pitch51→44; provider viewport +62; full rows9→12 default,5→7 min |
| M06 | P0 | Model rows: slot28→26, capsule26→24; same list gap token; keep mono12.5 and indicators | Pitch31→28; full rows16→20 default,10→13 min |
| M07 | P1 | Delete `details.label.name` painted label and its geometry term; update `details_body_height` | Details content −17.5px; less redundant labeling; no row-count dependency |
| M08 | P0 | Deck: height86→72; Apply42→38; Undo/Test40→36; right inset24→16; gaps8→6; status LH19.375→18.6, gap4→3; update apply paint pad references if height-coupled | Deck height −14px feeds grid viewport (+48 total from outer rhythm+M02+M08); appearance/progress unchanged |
| M09 | P0 | Delete `main.double_click_hint` from painter | Removes copy that would otherwise reappear more often in wider columns |
| M10 | P1 | Main/shared copy rewrites §6.2 (deck lines, guard lines, toast refreshed/undo); optional C13 copy toast removal | Shortens widest status lines, avoids ellipses at minimum; `toast.key_copied` removal only if product approves |

### 7.2 Editor page (`src/ui/view.rs`, `view_editor.rs`, `ui.rs`, `i18n.rs`)

| ID | Priority | Concrete change | Expected gain / dependency |
|---|---|---|---|
| E01 | P0 | Add/edit geometry use `EDITOR_HERO_PAD_X/BODY_PAD_X 32→24`; rail `184→160`, gap `28→24` | Inner +16px, fields +44px at every width |
| E02 | P0 | Delete `editor.lead` from table/paint/geometry; retune hero pads `6→17/…` to `6→12`, gap to `4→6`, bottom `7→15`→`6→10`; title font untouched | Hero EN default139.09→78.89 (−60.2); dense108.64→61.44 (−47.2). Biggest single editor win |
| E03 | P0 | Delete three section descriptions; rail renders number+h3 only; geometry head constant44.3 derived from tokens | EN default removes 12 estimated description lines; S02 height182.43→107.60 (fields become driver); S01/S03 shrink with copy/metrics |
| E04 | P0 | Inputs/select/template trigger `44→38`; label gap 24.5→24, hint gap4→3; field row gap `8→13`→`6→10`; section pads per §5.2; native EDIT stays centered; textarea floor **unchanged176/140** | Each field row −8px across gaps/controls; S01 EN default245.8→203.2; native text behavior untouched |
| E05 | P0 | Delete/rewrite editor copy per C04–C12, E-table: name hint removed, models URL hint condensed, Key required hint shortened, placeholders removed from UI, footer note canonical; geometry removes name-hint height and uses new copy lines | Makes EN/ZH fit and removes helper noise; `ph.key`/`ph.models_url` cue-banner/overlay wiring must be cleared without affecting native text or password masking |
| E06 | P0 | Fetch aside: button44→36; pads15→12, status gap13→10, caption gap12→8; suppress idle status (`fetch_status_idle` stays internal; render empty until running/result); condensed running/success/filtered/etc.; clear status on cancel instead of `fetch_cancelling_wait` | Idle baseline aside200.17→text area176; all normal active states fit per §5.4; network/fetch logic unchanged |
| E07 | P0 | Footer: Save46→38, Cancel44→36, pad12→10, min content46→38; keep error/note type, shield, button labels/width; shortened note | Footer71→59 default; 2-line EN note dense becomes1; error priority intact |
| E08 | P1 | Modal tokens/copy §6.6 and delete/session-busy rewrite | Confirmation height −57 to −60px; generic modal −~33px; all facts preserved |
| E09 | P2 | Optional `toast.key_copied` removal (C13), optional modal title/save-error dedup beyond measured scope, optional ZH template placeholder trim | Low/neutral density gain; product may decline |
| E10 | P2→defer | Do **not** remove editor eyebrow/pill in this pass; do not shrink textarea below176/140, title sizes, hint/body type, section numbers | Preserves hierarchy/edit comfort; see R4 |

### 7.3 Caption, toast, menus, cross-cutting

| ID | Priority | Change | Notes |
|---|---|---|---|
| X01 | P0 | Update `src/i18n.rs` EN+ZH together for every accepted string; keep placeholder sets identical (`{n}`, `{pids}`, `{detail}`, `{provider}`, `{model}`, `{summary}`, `{kept}`, `{total}`, `{name}`, `{token}`) | `every_en_key_exists_in_zh_cn_and_no_duplicates` and placeholder parity tests must stay green |
| X02 | P0 | Update geometry/painter literals to tokens; add/adjust tests listed §10; update `docs/ui-design-spec.md` numeric section and READMEs only if user-visible behavior descriptions change | Code hygiene / single source; no new crate/GUI framework |
| X03 | P1 | Modal metrics + copy (E08) | Colors unchanged |
| X04 | P2 | Keep toast/caption/menus metrics; optionally shorten copy not yet covered only with product approval | Avoid change for change's sake |
| X05 | Later | Structured/localized GUI formatting of `netcheck` summaries using existing status/http/elapsed fields at presentation layer; do not alter core/CLI without contract review | Out of scope of first compact pass; see R8 |

---

## 8. Execution order and file touch map (for the later implementation)

This document itself changes no application code. When the team implements it:

1. **Freeze evidence.** Capture EN and ZH the two pages + delete/template/error modals at 1252×920, 1000×720, 1920×1040 (add 1000×760/800/850 for interpolation). Save under ignored `tmp/`, not git. Confirm the baseline EN editor truncation in the real app; add a failing geometry/GDI expectation for it.
2. **Tokens first (`theme.rs`, `view.rs`).** Add non-color tokens; make geometry read them. Do not rename/delete color constants. Add unit assertions tying exported geometry to tokens before touching pixels.
3. **Copy table and view-model wiring (`i18n.rs`, `ui.rs`, `view_editor.rs`).** Apply accepted rows EN+ZH. Remove UI display of `editor.fetch_idle` (empty status on open/template/language resync while idle flag remains), `fetch_cancelling_wait` call, key placeholder overlay content, models_url cue; leave all state transitions, timers, masking, network, validation untouched. Keep `t()` calls compiling or delete symmetric keys only when no callers remain.
4. **Main geometry + painter together (`view.rs`, `view_main.rs`).** M01–M09 in one commit-sized change so hit rects and paint never diverge; update apply-success smoke fixtures.
5. **Editor geometry + painter + native EDIT sync (`view.rs`, `view_editor.rs`, `ui.rs` `native_edit_rect`/`sync_children` only as required by token heights).** E01–E07; verify child rects at every DPI, focus, clipping and placeholder overlays. Keep `EditorLineLimits` safety net.
6. **Modal metrics + accepted copy, optional polish (R decisions).** Re-shoot.
7. **Docs/tests/build.** Update `docs/ui-design-spec.md` numeric baseline for the new default (or add a short compact addendum), and README EN/ZH only for user-visible wording/behavior changes such as removed hints; keep both READMEs consistent. Run full tests and release build per `AGENTS.md` only when code is actually changed. Do not commit/push without explicit instruction; if committing, generate the portable zip as required.

No production edits are expected outside `src/ui/theme.rs`, `src/ui/view.rs`, `src/ui/view_main.rs`, `src/ui/view_editor.rs`, `src/ui/view_overlay.rs`, `src/ui.rs` (presentation wiring), `src/i18n.rs`, UI tests, design docs. Do **not** edit `model.rs`, `settings.rs`, `vault.rs`, `service.rs`, `guard.rs`, `netcheck.rs`, `autostart.rs`, `cli.rs`, `docs/cli.md` for this UX pass.

---

## 9. Risks, trade-offs and decisions still needed

| ID | Risk / open question | Evidence and impact | Recommendation / owner |
|---|---|---|---|
| R1 | **Details column narrower at default** under `.22/.26` | Details body 630.08→601.36px (−4.6%); long custom URLs/messages endpoint may wrap one line earlier and increase details height. At minimum it gains6px; wide gains20px. | P1 product+QA. Verify longest real provider URLs and mixed ZH/EN names; if any important value wraps more, revert only ratios to `.20/.24` (keep insets). Row counts unchanged. |
| R2 | **Smaller controls affect accessibility/hit comfort** | Inputs44→38, primary buttons42/46→38, secondary40/44→36, modal44→36, rows capsule42→38/26→24. Hit rects remain ≥32px for actions and42/26 for rows; all scaled up physically by DPI. Still less generous for motor impairments/touch. | Product/accessibility sign-off. Keep focus rings, icon sizes, hit rect = painted slot; never go below32 for clickable controls. If 38 feels tight on real hardware, use40 for `BUTTON_PRIMARY` only; predicted fit still has ample slack. |
| R3 | **Deleting section‑2 credential guidance may increase support questions** | It advised matching provider docs; labels only name modes. Rail height is not the driver of S02 once copy is removed. | Low risk technically; product/support decide. Safe fallback: keep one short line under `Credentials`, e.g. `Match your provider’s Anthropic-compatible docs.` / `请按供应商的 Anthropic 兼容文档选择。` It fits under current rail height (predicted ≤83.6px fields driver) so headline gains stand. |
| R4 | **Optional editor eyebrow removal** | Would save ~21–23px more hero height but drops continuity cue and requires repositioning trigger; “Edit details” pill reads oddly on Add. Not in recommended numbers. | Defer unless product explicitly wants maximum compactness. |
| R5 | **Real GDI line wrapping / residual overflow in active fetch states** | Predictions use estimator; idle fit has large slack, but dense EN `fetch_no_confirmed` worst normal state predicted bottom695.93 leaves only24.07px in720. Actual font widths can add a line; shared `{summary}` is verbose. | Must verify in real GDI at1000×720 EN+ZH for running/success/filtered/no_confirmed/failure, both `{summary}` Chinese and any future localized version. If tight: shorten suffix further or allow status area to keep growing while retaining auto-fit for extreme input. Keep textarea≥140. |
| R6 | **Baseline EN editor finding must be reproduced** | Derived from the geometry model that matches ZH test checkpoints, but the committed screenshot shows only the main page and GDI widths may differ by a line. Either way the natural budget is already exhausted at default and negative at minimum. | UI/QA reproduce first; regression test EN new/edit at default/min. Proposed fixes don't depend on whether baseline truncates at default or only minimum. |
| R7 | **Translations / placeholders drift** | Many strings follow two placeholder-bearing status templates; dropping `{kept}`/`{pids}` etc would break interpolation and tests. ZH lengths don't equal EN. | Update both tables together; keep placeholder parity tests; have a Chinese-native review for tone (especially delete/session copy). Other locales remain empty fallback EN. |
| R8 | **Runtime summaries are hard-coded Chinese and verbose, even in EN UI** | `netcheck.rs` `summary` strings like `已拉取 {} 个模型（{pages} 页，HTTP 200，{ms} ms）` are displayed verbatim in EN GUI through `{summary}`; errors can be very long. | Do not change shared core strings in this styling pass: CLI uses same structs and tests may assert substrings. Later add a presentation-layer formatter using existing typed status/http/elapsed fields + i18n; needs CLI/output contract review. This is a separate localization/architecture issue, not a reason to silently trim GUI safety suffixes further. |
| R9 | **Over-compression / “everything looks cramped”** | Numbers leave breathing room but the warm Café identity relies on generous cards. | Design review side-by-side screenshots, especially editor hero with no lead, compact modal, dense list states. Keep title typography, whitespace hierarchy and unchanged radii/colors. If one surface feels tight, restore spacing one token step at a time rather than shrinking text; small gap restorations do not reduce the predicted row counts, which come mainly from row pitch and header/deck height. |
| R10 | **Auto-fit hides truncation in tests** | `EditorGeometry::new` returns fitted layout; asserting only `max_scroll==0` can pass while lines are ellipsized. Existing tests mostly ZH. | Add natural-layout/line-limit assertions in EN+ZH, or expose/test limits; real-GDI `measure_paragraph` ≤ reserved rect tests per §10. Keep truncation only for pathological user input. |
| R11 | **Optional toast/copy/dialog dedup changes confirmation salience** | Removing `toast.key_copied` leaves inline green `Copied`1.5s; async/error confirmations intentionally kept. Some users may rely on toast position; no geometry benefit. | P2 product decision; if any doubt keep it. Do not strip routine success toasts for async operations. |
| R12 | **Token migration can desync geometry/painter** | Today literals repeated; painters already consume geometry rects, but manual offsets (e.g. `row.cy()-21`, `hero.x+32`) are duplicated. | Single tokens, replace both; test exported geometry vs constants; screenshots at DPI100/125/150/200. Keep public legacy constants as aliases if other code/tests reference names. |
| R13 | **Row density vs wheel steps** | Pitch decreases but wheel deltas stay60/48px; one notch scrolls slightly more rows (provider 1.18→1.36 rows, model1.55→1.71). Not harmful but changes feel. | Keep input deltas unchanged by default (no behavior change). If QA finds overscroll, adjust wheel delta as a separate approved interaction tweak, not hidden in styling. |
| R14 | **Copy deletion scope vs structure** | Removing labels/hints can be perceived as structure change (e.g. Name label, editor lead). No control/page/block removed. | Product sign-off on C03/C06/C13 and deferred C-eyebrow; all preserve task understanding. If any rejected, geometry still fits with small slack adjustments. |

**Explicitly not recommended:** changing any palette/status color or accent; flattening gradients/shadows/glass; removing sage Current badge or read-only pills; shrinking hero model/editor title typography; shrinking empty-state icon/title; reducing input text/password masking or hint fonts below12; hiding errors/validation for density; removing editor auto-fit guard; adding a “compact mode” setting (would add preference/state for negligible benefit); changing CLI/network/core logic. Also do not shave the last one or two pixels from the 2-line micro labels in Hero — the gain is negligible compared with copy/padding changes.

---

## 10. Acceptance and verification plan

**Visual (after implementation, both EN and ZH; 1252×920, 1000×720, 1920×1040; optional 1000×760/800/850 and high DPI):**

- Main: header single-line title + Add CTA; same warm palette/hierarchy; four-slot hero intact with no overlap; rows show two-line provider content and mono model IDs without clipping at new capsule heights; Current selected combinations (selected+current, hover, pressed, disabled) still readable; edges/ellipsis for long names/IDs/model names; details no overflow; deck status lines not ellipsized in normal idle/typical guard states and all three buttons fully visible. Under populated fixture default capacity ≥12 provider/≥20 model; min ≥7/≥13.
- Editor new + edit existing: EN & ZH natural idle layout fully visible with **no ellipsis** and no page scroll; title/template trigger don't collide; each section heading + fields no overlap; native EDIT text vertically centered in38px frames at100/125/150/200%; password mask and placeholder layers correct; Key copy chip still within label row; textarea not below176(default)/140(dense) and usable; fetch running & typical result statuses visible without truncation; footer note and errors readable, Save/Cancel clickable (hit centers equal rect centers).
- Modals: delete copy fits and buttons inside window; template-overwrite factual text unchanged; session-busy line breaks readable; no danger truncation. Toast/caption/menus visually unchanged.
- Scope diff: no color-token diff; no changes in non-UI modules/CLI; no navigation/page/order changes.

**Automated (existing + new; run in implementation, not claimed here):**

- Existing `cargo test --locked` suite; known environment failure `i18n::tests::prefs_round_trip_invalid_and_missing` on this Chinese Windows remains the documented baseline, report honestly. For doc-only branch none executed.
- Update geometry tests whose old magic numbers intentionally change: `view::tests::{content_is_fluid_full_width, workbench_columns_sum_to_container_and_fill_height, minimum_track_size_keeps_main_actions_visible, editor_is_fluid_full_width, editor_sections_stack_without_overlap, auth_and_api_key_fields_share_baseline_and_copy_button_stays_in_label_row, editor_fits_fixed_height_without_page_scroll_and_keeps_actions_clickable}`; smoke/paint tests in `view_main.rs`/`view_editor.rs`; `i18n` table tests. Replace hard-coded44/hero117.495 with token-derived expectations.
- Add parameterized EN+ZH editor fit test for new/edit at720,760,800,850,900,920,1040 asserting natural layout not reduced for normal copy (not only final `max_scroll==0`) and GDI measured text heights within rects for title, hints, statuses, caption, note, errors; include `fetch_no_confirmed` dense EN case and real summary samples.
- Add main rows/capacity test using tokens: provider pitch44, model pitch28; predicted viewport rows; hit/focus rects equal painted capsule centers; scroll clamp remains. Keep/extend offscreen HiDPI smoke tests.
- i18n: EN/ZH key parity, placeholder sets, no duplicate keys, removed keys no dangling `t()` calls; snapshot confirmed dangerous copy contains name/count/irrecoverable/scope or no-written/cause/remedy semantics.
- Performance: no new rendering layers; smaller geometry only. Optional smoke frame timing unchanged, not a gate.
- Final delivery report (future code task): release built via `cargo build --release --locked`, both exes, fresh `dist/ClaudeSwitch-v<version>-win-x64.zip` only if committing per `AGENTS.md`.

---

## 11. One-screen executive summary

| Surface | Current problem evidenced by code | Compact move | Predicted result |
|---|---|---|---|
| Design system | Colors tokenized; density/typography tokens unused, dozens of raw literals duplicated geometry/painter | New non-color spacing/control tokens read by both sides; colors untouched | One place to tune density; no drift |
| Main desktop default/min | Hero135px; header60 with redundant subtitle; roomy insets; rows48/28, pitch51/31; deck86 | Trim vertical rhythm/hero gaps, delete subtitle+header line, unify16 inset, row42/26+gap2, deck72, buttons36/38 | Header/card rhythm tighter; default viewport rows **9→12 providers,16→20 models**; min **5→7,10→13**; row names get +36–40px width default |
| Editor | Hero lead + rail descriptions + idle status consume vertical budget; EN already 24px over natural default and 102px over at min; controls44–46 | Remove duplicated copy, one canonical storage note, compact spacing/controls38, drop always-idle status, condense dynamic statuses; keep textarea176/140 | Natural bottom **EN944→722 default (−23.5%),822→603 min (−26.6%)**; no truncation; ZH also shrinks; fields column and Key input gain44px default/min; footer/actions fit with slack |
| Overlays | Modal tall due to padding/44px buttons and repeated questions | Metrics22/40/36 + delete question dedup; toast/menus already dense left alone | Delete dialog −18–20%; generic modal ~−33px; facts preserved |
| Copy | 187 EN/ZH keys; repeated promises/labels/instructions; only some are actually painted | Delete/rewrite lists §6; keep all safety/required/destructive facts, error reasons, recovery | Static characters in edited rows EN−48.8%, ZH−39.4%; reading load and wrapping both drop |

**Branch/language assumption, one sentence:** I named the branch `docs/compact-ux-design` (English, cut from the current `feat/builtin-provider-templates`) and wrote the proposal in English with verbatim EN/中文 UI strings so both locale tables are directly actionable; `/impeccable` is available as a user-level skill and was used for its shape/distill/clarify design lenses, but not as a browser/rendering engine because this is a native Win32 GDI+ app.

---

## 12. Implementation record — 2026-12-20

Sections 1–11 are the design study and its pre-implementation predictions. This section records what the first implementation actually does and where real measurement differed. The detailed numeric addendum is also in `docs/ui-design-spec.md` Appendix C.

### 12.1 Scope delivered

- Added `theme::space`, `theme::control`, workbench-title tokens and modal typography tokens to `src/ui/theme.rs`; migrated geometry and the matching painters in `view.rs`, `view_main.rs`, `view_editor.rs`, `view_overlay.rs`, and native child wiring in `ui.rs`. No color constant, gradient, icon, corner-radius role, page order, control, shortcut, validation, network or persistence logic changed.
- Implemented P0/P1 items M01–M10 (C13 optional included) and E01–E08/E10. E09 chosen: remove the redundant copy-success toast while retaining the inline green button feedback and all failure toasts. Deferred: editor eyebrow/pill removal, textarea reduction, menu/caption changes, core `netcheck` summary localization.
- Updated EN and ZH-CN entries for every accepted copy change (187 keys each); removed 13 deleted keys from both. Kept modal template-overwrite and all required/masking/destructive/busy/recovery text. Added automated tests for removed/retained meanings and actual dangerous-dialog facts.
- Updated `docs/ui-design-spec.md` Appendix C, `README.md`, and `README.zh-CN.md`.

### 12.2 Geometry measured after implementation

The main-page geometry model matched all predicted target values in §4.5. Default four-slot viewport shows 12 providers / 20 models, minimum shows 7 / 13, wide shows 14 / 24; without optional slots default is 13 / 22 and minimum 8 / 15. Measured editor natural bottoms for both languages and new/edit idle states: default **721.69**, minimum **615.24**, wide **726.40** — all natural, without invoking `EditorLineLimits`. Dense textarea is 140px and default is 176px; idle card silhouette is identical in EN/ZH. The minimum natural bottom differs from the report's 603.24 forecast by +12px, with 104.76px still available below it; the implementation regression pins the measured value.

### 12.3 Real GDI findings that changed the plan slightly

The estimator used by pure geometry was optimistic for some normal copy. Real GDI+ offscreen measurement found caption/status text could require one more line than estimated, so the first implementation alone would have ellipsized normal text even while the card looked to fit. The fix remains presentation-only:

- Reserve status wrapping using 88% of the estimated available width; reserve caption wrapping with 78%. For edit-existing captions containing a real Base URL, cap the estimate width at 220px so the URL wraps into the three lines observed even in the wide 336px caption column. No state or copy is removed by this estimate; the existing auto-fit guard remains untouched for pathological input.
- The more conservative estimate revealed that the originally proposed EN `editor.fetch_no_confirmed` was seven real GDI lines at 1000×720 with the fallback button, making natural bottom exceed 720 once all lines were honestly reserved. Per R5 its English suffix was shortened to: `{summary} This template confirms 0 of {total} models for Anthropic Messages. Models unchanged; use suggested or edit manually.` It still tells the user the template rejected the fetched models, the list is unchanged, and both recovery actions. ZH already measures five lines and keeps its wording.
- Measured worst normal active state is EN new `no_confirmed` at 1000×720: six GDI lines, status rect131.04px, aside232.69px, natural bottom **707.93px**, margin **12.07px**. ZH uses six reserved lines for five measured lines and also bottoms at707.93. Worst edit-existing state measured is EN failed/empty at **703.92px**; ZH failed also703.92. Default-size worst is EN new `no_confirmed` at792.38 <920. All listed running/success/empty/filtered/no_confirmed/failed states, and ordinary EN/ZH hints/captions/notes/errors, now fit naturally with GDI-measured copy heights inside reserved rects. This supersedes the optimistic 695.93 / 24.07px forecast; margins are smaller, so the GDI test is the release gate for future copy or font changes.
- The core `{summary}` strings remain fixed Chinese even in the English GUI (R8); the stress fixtures use those real formats, so the margins include that existing verbosity rather than assuming an English summary.

### 12.4 Verification snapshot

- `cargo test --locked --lib`: **187 passed, 1 failed** — only the documented environment-dependent `i18n::tests::prefs_round_trip_invalid_and_missing` (`left: ZhCn, right: En`).
- `cargo test --locked --bin ClaudeSwitch -- --test-threads=1`: **126 passed, 1 failed, 1 ignored**. The sole failure is `ui::paint::tests::translucent_text_and_tracked_text_handle_negative_and_offscreen_coordinates` in untouched `paint.rs`; an isolated export of unmodified HEAD failed the same assertion (`got 89`) on this machine, so it is pre-existing rather than introduced by compact UX. All new geometry, GDI measurement, copy, offscreen paint and controller tests pass.
- `cargo test --locked --test cli_acceptance -- --test-threads=1`: **4 passed**. Parallel `--tests` execution produced `APP_BUSY` for sibling CLI cases because they share the production named mutex; serial execution passed without weakening the lock.
- `cargo test --locked --test lead_acceptance`: **3 passed**. Release build and desktop visual smoke results are recorded in the delivery report for this implementation; this research document itself is not a substitute for real-DPI visual sign-off (especially R1 details width, R2 control comfort, and the tight R5 active-fetch margin).

### 12.5 Read-only review follow-up

After the first release build and real-DPI smoke check, an independent read-only subagent reviewed the uncommitted diff. Three actionable issues were confirmed and corrected before the final release build; none required changing colors, copy safety promises, validation, persistence, or network code.

- **Long provider name under the ID chip (main details).** Once the old `Name` overline was removed, the 19px name started at `body.y` at full body width, while the opaque ID chip still occupied the same vertical band at top-right. A long name could enter the chip and have its first-line glyphs painted over. `details_headline_name_width(body_w, chip_w)` now reserves `chip_w + S12`, so names wrap before the chip at every details-column width. A new measured-wrap regression covers long CJK/Latin names at multiple widths. Normal short names are unchanged.
- **Stale toast beside the green copy confirmation.** Dropping the success toast removed the side effect that used to replace any previous toast. A prior error such as `Copy failed…`, or an informational toast, could remain visible alongside the green `Copied` button. `show_copy_success()` now hides any existing toast and cancels its timer before showing inline success. New controller-state coverage seeds Error/Warning/Info/Success toasts and asserts none survives; it does not touch the real clipboard.
- **Test-only global language mutation.** The first GDI tests used `i18n::set_lang` guarded by a private mutex; unrelated parallel tests could still observe the temporary language/font. Added thread-local, RAII-scoped `i18n::with_lang(lang, …)` and moved both GDI tests to it. Production language switching still uses the global `set_lang`. A pure test verifies the override is invisible to other threads and restores on normal return and panic.

Final counts after these fixes: `--lib` **188 passed, 1 failed**; `--bin ClaudeSwitch` in default parallel mode **128 passed, 1 failed, 1 ignored**; the failures remain only the two baseline/environment cases recorded above. The release binaries were rebuilt after these source changes.

### 12.6 Native shell and viewport-fill follow-up — same day

The first compact release looked denser on the primary monitor but exposed real-desktop defects: repeated flicker/resize while crossing monitors, transparent/black holes in the custom shell, oversizing after returning to the primary monitor, and a large empty area below the Add Provider footer. The diagnosis was architectural, not a colour/density issue:

- **Replaced the invented window shell.** The `WS_POPUP` top-level, fake titlebar buttons and hit testing, disabled DWM non-client area, top-level region rounding, layered halo window, startup desktop-snapshot frost and comfort DPI multiplier are removed (`glass.rs`, `window_shape.rs` deleted). The top-level is now a standard `WS_OVERLAPPEDWINDOW`; DWM owns all chrome and Windows owns Per-Monitor V2 suggestions. Scale is only `dpi/96`; `WM_SIZE` only updates geometry/children and invalidates asynchronously, and `WM_DPICHANGED` adopts the system-provided physical rectangle rather than multiplying logical dimensions again. The autostart/language capsules remain right-aligned in a 38px in-client toolbar beneath the real titlebar.
- **Made the editor consume spare viewport height.** The compact pass had fixed the editor at its natural height, which was appropriate for checking copy fit but wrong for a window, exposing blank space below the footer on taller windows. `content_height` now remains the natural measurement; the visible card fills to `height−PAGE_TOP`, the footer is attached to the card bottom, and all surplus height is assigned equally to the models textarea and the fetch aside (above their existing editable floors). At 1000×720 / 1252×920 / 1920×1040 the visible footer bottom is now 712 / 912 / 1032, with models/aside heights 236.76 / 366.31 / 481.60; normal layouts still need no page scroll and the GDI copy-fit guards still pass.
- **Closed constrained-window gaps found in a second read-only audit.** The native minimum track is capped by the target monitor work area so it cannot exceed a small screen. When a constrained viewport is too short even for the compact natural form, the editor now genuinely scrolls by wheel and PageUp/PageDown/Home/End (moving native EDIT children and clipping them beneath the fixed toolbar) instead of leaving Save/Cancel unreachable; returning to adequate height resets scroll to zero. Modal and toast hit-testing now computes from the live client size instead of relying on coordinates cached during the last `WM_PAINT`, removing a resize/cross-DPI click race.
- **Final verification.** Three physical display modes were exercised at 192/120/144 DPI: release outer sizes 2530×1911 → 1581×1194 → 2530×1910 → 1898×1433 → 2531×1911, i.e. startup logical 1252×920 with only ±1 physical-pixel Windows rounding and no cumulative growth. Thirty rapid moves across the three monitors all remained responsive and settled to 1898×1433 at 144 DPI. Native maximize/restore/minimize restored the original frame. Final EN/ZH release screenshots (fake sandbox data only) and geometry are in `docs/ui-design-spec.md` Appendix D and ignored `tmp/native-release-shots/`. Final counts: `--lib` 182 passed / 1 documented environment failure; `--bin ClaudeSwitch -- --test-threads=1` 122 passed / 1 documented pre-existing paint failure / 1 ignored; CLI acceptance 4 passed; lead acceptance 3 passed. Release rebuilt successfully (GUI 962048 bytes, CLI 719872 bytes). That verification run itself did not commit or package anything; the subsequent user-requested commit packages these same release binaries and README into the local portable zip per `AGENTS.md`.