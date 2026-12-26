//! Region picker overlay (full-window): top bar with title, monitor and hint; the frozen frame
//! fit-to-window; a dim layer over everything outside the selection; a 2 px signal border with
//! a `W × H px` label; Confirm / Cancel actions.
//!
//! Layout is in view points. The image element is sized to the fitted rectangle, so its local
//! pointer coordinates map linearly onto image pixels (`crate::region::pointer_to_image`).

use rune::{Cursor, Cx, Drag, El, Tx, col, el, row, text};
use rustycorder_app::Rect;

use super::{BtnKind, badge, btn, frame_tile};
use crate::actions::monitor_display;
use crate::region::{RegionIntent, RegionPicker, fit_size};
use crate::state::AppState;
use crate::theme::{
    Palette,
    metrics::{R_CARD, R_CONTROL},
    ts,
};

/// Height of the picker top bar; the stage below it gets the rest of the window.
const TOP_BAR_H: f32 = 72.0;
/// Breathing room between the window edges and the fitted frozen frame.
const STAGE_PAD: f32 = 24.0;
/// Horizontal padding inside the size-label pill.
const LABEL_PAD: f32 = 16.0;
/// Approximate advance of one JetBrains Mono glyph at 12 px (used to keep the pill on-image).
const LABEL_CHAR_W: f32 = 7.4;

pub fn view(s: &AppState, cx: &mut Cx<AppState>, picker: &RegionPicker, t: &Palette) -> El {
    let (win_w, win_h) = cx.window_size();
    let avail_w = (win_w - 2.0 * STAGE_PAD).max(1.0);
    let avail_h = (win_h - TOP_BAR_H - 2.0 * STAGE_PAD).max(1.0);
    let (fw, fh) = fit_size(picker.width, picker.height, avail_w, avail_h);
    col()
        .key("screen-region")
        .w_full()
        .h_full()
        .fill(t.bg)
        .child(top_bar(s, picker, t))
        .child(
            col()
                .key("region-stage")
                .w_full()
                .grow(1.0)
                .min_h(0.0)
                .center()
                .child(frozen_frame(picker, fw.max(1.0), fh.max(1.0), t)),
        )
}

/// Badge tag + primary action label for each picker intent.
fn intent_copy(intent: RegionIntent) -> (&'static str, &'static str) {
    match intent {
        RegionIntent::Screenshot => ("SCREENSHOT", "Capture region"),
        RegionIntent::Record => ("RECORDING", "Start recording"),
    }
}

/// `Display 1 · 2560×1440` of the monitor the frozen frame came from.
fn monitor_line(s: &AppState, picker: &RegionPicker) -> String {
    let index = s
        .monitors
        .iter()
        .position(|m| m.id == picker.monitor.id)
        .unwrap_or(0);
    monitor_display(&picker.monitor, index)
}

fn top_bar(s: &AppState, picker: &RegionPicker, t: &Palette) -> El {
    let (tag, confirm_label) = intent_copy(picker.intent);
    let (accent, soft, kind) = match picker.intent {
        RegionIntent::Screenshot => (t.focus_text, t.focus_soft, BtnKind::Focus),
        RegionIntent::Record => (t.signal, t.signal_soft, BtnKind::Signal),
    };
    let valid = picker.confirm_rect().is_some();
    row()
        .key("region-topbar")
        .w_full()
        .h(TOP_BAR_H)
        .min_h(TOP_BAR_H)
        .px(24.0)
        .gap(14.0)
        .items_center()
        .fill(t.surface)
        .border_sides([0.0, 0.0, 0.0, 1.0], t.border)
        .child(frame_tile(accent, soft, 36.0))
        .child(
            col()
                .grow(1.0)
                .min_w(0.0)
                .gap(3.0)
                .child(
                    row()
                        .items_center()
                        .gap(10.0)
                        .child(
                            text("Select a region")
                                .key("region-title")
                                .font(ts::TITLE)
                                .color(t.text),
                        )
                        .child(badge(tag, accent, soft))
                        .child(
                            el().px(8.0)
                                .py(3.0)
                                .radius(5.0)
                                .fill(t.bg)
                                .border(1.0, t.border)
                                .child(
                                    text(monitor_line(s, picker))
                                        .font(ts::MONO_SMALL)
                                        .color(t.text_muted),
                                ),
                        ),
                )
                .child(
                    text("Drag to select · Enter to confirm · Esc to cancel")
                        .key("region-hint")
                        .font(ts::CAPTION)
                        .color(t.text_muted),
                ),
        )
        .child(btn(
            "region-cancel",
            "Cancel",
            BtnKind::Neutral,
            true,
            t,
            |s: &mut AppState, tx: &mut Tx| s.cancel_region_picker(tx),
        ))
        .child(btn(
            "region-confirm",
            confirm_label,
            kind,
            valid,
            t,
            |s: &mut AppState, tx: &mut Tx| s.confirm_region_picker(tx),
        ))
}

/// The frozen frame with its dim layer, selection border, size label or empty-state hint.
fn frozen_frame(picker: &RegionPicker, fw: f32, fh: f32, t: &Palette) -> El {
    let mut frame = el()
        .key("region-image")
        .role("img")
        .label(format!(
            "Frozen screen frame, {} × {} pixels. Drag to select a region.",
            picker.width, picker.height
        ))
        .size(fw, fh)
        .radius(R_CARD)
        .pixels(&picker.pixels)
        .cursor(Cursor::Crosshair)
        .on_drag(|s: &mut AppState, d: &mut Drag, _tx: &mut Tx| {
            s.picker_drag(d.phase, d.x, d.y, d.w, d.h, d.cancelled());
        });
    let scale_x = if picker.width == 0 {
        0.0
    } else {
        fw / picker.width as f32
    };
    let scale_y = if picker.height == 0 {
        0.0
    } else {
        fh / picker.height as f32
    };
    match picker.display_rect() {
        None => {
            // Before the first drag the whole frame is dimmed softly (nothing is highlighted
            // yet); once a selection exists the area outside it gets the full scrim.
            frame = frame
                .child(
                    el().key("region-dim")
                        .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
                        .fill(t.scrim_soft),
                )
                .child(empty_hint(t));
        }
        Some(sel) => {
            frame = frame
                .child(dim_outside(sel, fw, fh, scale_x, scale_y, t))
                .child(
                    el().key("region-selection")
                        .pin(
                            Some(sel.x as f32 * scale_x),
                            Some(sel.y as f32 * scale_y),
                            None,
                            None,
                        )
                        .size(sel.w as f32 * scale_x, sel.h as f32 * scale_y)
                        .radius(2.0)
                        .border(2.0, t.signal),
                )
                .child(size_label(sel, fw, scale_x, scale_y, t));
        }
    }
    frame
}

/// Four rectangles covering the image outside `sel`, leaving the selected area bright.
fn dim_outside(sel: Rect, fw: f32, fh: f32, scale_x: f32, scale_y: f32, t: &Palette) -> El {
    let x = sel.x as f32 * scale_x;
    let y = sel.y as f32 * scale_y;
    let w = (sel.w as f32 * scale_x).min(fw - x).max(0.0);
    let h = (sel.h as f32 * scale_y).min(fh - y).max(0.0);
    let top = y;
    let bottom = (fh - y - h).max(0.0);
    let left = x;
    let right = (fw - x - w).max(0.0);
    let mut layer = el()
        .key("region-dim-layer")
        .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0));
    if top > 0.0 {
        layer = layer.child(
            el().key("region-dim-top")
                .pin(Some(0.0), Some(0.0), Some(0.0), None)
                .h(top)
                .fill(t.scrim),
        );
    }
    if bottom > 0.0 {
        layer = layer.child(
            el().key("region-dim-bottom")
                .pin(Some(0.0), None, Some(0.0), Some(0.0))
                .h(bottom)
                .fill(t.scrim),
        );
    }
    if left > 0.0 {
        layer = layer.child(
            el().key("region-dim-left")
                .pin(Some(0.0), Some(y), None, None)
                .w(left)
                .h(h)
                .fill(t.scrim),
        );
    }
    if right > 0.0 {
        layer = layer.child(
            el().key("region-dim-right")
                .pin(None, Some(y), Some(0.0), None)
                .w(right)
                .h(h)
                .fill(t.scrim),
        );
    }
    layer
}

/// `640 × 360 px` pill sitting just above the selection's top-left corner (inside it when the
/// selection touches the top edge), kept within the image horizontally.
fn size_label(sel: Rect, fw: f32, scale_x: f32, scale_y: f32, t: &Palette) -> El {
    let label = format!("{} × {} px", sel.w, sel.h);
    let est_w = LABEL_PAD + LABEL_CHAR_W * label.chars().count() as f32;
    let x = (sel.x as f32 * scale_x).min((fw - est_w).max(0.0)).max(0.0);
    let y = sel.y as f32 * scale_y;
    let label_y = if y >= 30.0 { y - 28.0 } else { y + 8.0 };
    el().key("region-size-label")
        .pin(Some(x), Some(label_y), None, None)
        .px(8.0)
        .py(4.0)
        .radius(R_CONTROL)
        .fill(t.surface_high)
        .border(1.0, t.signal_line)
        .shadow(6.0, 14.0, t.shadow)
        .child(text(label).font(ts::MONO).color(t.text))
}

/// Centered hint shown over the dimmed frame while there is no selection yet.
fn empty_hint(t: &Palette) -> El {
    el().key("region-empty")
        .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
        .center()
        .child(
            col()
                .items_center()
                .gap(4.0)
                .px(20.0)
                .py(14.0)
                .radius(R_CARD)
                .fill(t.surface)
                .border(1.0, t.border)
                .shadow(12.0, 28.0, t.shadow)
                .child(
                    text("Drag to select a region")
                        .font(ts::HEADING)
                        .color(t.text),
                )
                .child(
                    text("Press on the frozen screen and drag out the area you want.")
                        .font(ts::CAPTION)
                        .color(t.text_muted),
                ),
        )
}
