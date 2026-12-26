//! Editor screen (M4): header (back, title, output name, save status, undo/redo, export), the
//! frame-at-playhead stage with crop/camera guides, the keep timeline with trim/split/remove
//! operations and the inspector column (cards live in `ui/editor_inspector.rs`).
//!
//! Renders from `&EditorSession` only; every transition goes through `AppState` handlers in
//! `editor_flow.rs`. The stage and timeline geometry are computed from `cx.window_size()` so
//! the layout fits both 1120×720 and the 900×600 minimum without clipping.

use rune::{Color, Cursor, Cx, Drag, El, Tx, col, el, row, text};
use rustycorder_app::{ExportedAsset, NormRect};

use super::editor_inspector::{INSPECTOR_W, inspector};
use super::{BtnKind, btn, btn_small, field_input};
use crate::editor::{EditorSession, SaveState, ms_to_timeline_x};
use crate::region::fit_size;
use crate::state::AppState;
use crate::theme::{
    Palette,
    metrics::{R_CARD, R_CONTROL},
    ts,
};

const HEADER_H: f32 = 60.0;
const SUBBAR_H: f32 = 46.0;
const BODY_PAD: f32 = 16.0;
const COLUMN_GAP: f32 = 16.0;
const SUMMARY_H: f32 = 22.0;
const TIMELINE_H: f32 = 48.0;
const TRACK_INSET: f32 = 10.0;
const TRACK_H: f32 = 24.0;
const OPS_H: f32 = 30.0;
const STRIP_H: f32 = 44.0;
const STACK_GAP: f32 = 10.0;
const SAFETY: f32 = 6.0;

pub fn view(ed: &EditorSession, cx: &mut Cx<AppState>, t: &Palette) -> El {
    let (win_w, win_h) = cx.window_size();
    let left_w = (win_w - 2.0 * BODY_PAD - INSPECTOR_W - COLUMN_GAP).max(240.0);
    let body_h = (win_h - HEADER_H - SUBBAR_H - 2.0 * BODY_PAD).max(160.0);
    let strip_h = if ed.last_export.is_some() {
        STRIP_H + STACK_GAP
    } else {
        0.0
    };
    let avail_h =
        (body_h - SUMMARY_H - TIMELINE_H - OPS_H - 3.0 * STACK_GAP - strip_h - SAFETY).max(96.0);
    let (fit_w, fit_h) = fit_size(ed.source.width, ed.source.height, left_w, avail_h);
    let (stage_w, stage_h) = (fit_w.max(1.0), fit_h.max(1.0));

    let mut main = col()
        .key("ed-main")
        .grow(1.0)
        .min_w(0.0)
        .gap(STACK_GAP)
        .child(
            row()
                .key("ed-stage-row")
                .w_full()
                .justify_center()
                .child(stage(ed, stage_w, stage_h, t)),
        )
        .child(meta_row(ed, t))
        .child(timeline(ed, left_w, t))
        .child(ops_row(ed, t));
    if let Some(exported) = &ed.last_export {
        main = main.child(export_strip(exported, t));
    }

    col()
        .key("screen-editor")
        .w_full()
        .h_full()
        .fill(t.bg)
        .on_escape(|s: &mut AppState, tx: &mut Tx| s.editor_back(tx))
        .child(header(ed, t))
        .child(
            row()
                .key("ed-body")
                .w_full()
                .grow(1.0)
                .min_h(0.0)
                .padding(BODY_PAD)
                .gap(COLUMN_GAP)
                .items_start()
                .child(main)
                .child(inspector(ed, body_h, t)),
        )
}

// ----- Header --------------------------------------------------------------------------------

fn header(ed: &EditorSession, t: &Palette) -> El {
    let title_row = row()
        .key("ed-header-row")
        .w_full()
        .h(HEADER_H)
        .min_h(HEADER_H)
        .px(16.0)
        .gap(12.0)
        .items_center()
        .fill(t.surface)
        .border_sides([0.0, 0.0, 0.0, 1.0], t.border)
        .child(btn_small(
            "ed-back",
            "← Library",
            BtnKind::Neutral,
            true,
            t,
            |s: &mut AppState, tx: &mut Tx| s.editor_back(tx),
        ))
        .child(
            col()
                .grow(1.0)
                .min_w(0.0)
                .gap(1.0)
                .child(
                    text("Editor")
                        .key("editor-title")
                        .font(ts::TITLE)
                        .color(t.text),
                )
                .child(
                    text(ed.asset_name.clone())
                        .key("editor-asset-name")
                        .font(ts::MONO_SMALL)
                        .color(t.text_muted)
                        .truncate(),
                ),
        )
        .child(btn_small(
            "ed-undo",
            "Undo",
            BtnKind::Neutral,
            ed.can_undo(),
            t,
            |s: &mut AppState, _tx: &mut Tx| s.editor_undo(),
        ))
        .child(btn_small(
            "ed-redo",
            "Redo",
            BtnKind::Neutral,
            ed.can_redo(),
            t,
            |s: &mut AppState, _tx: &mut Tx| s.editor_redo(),
        ))
        .child(btn(
            "ed-export",
            if ed.export_busy {
                "Exporting…"
            } else {
                "Export video"
            },
            BtnKind::Focus,
            !ed.export_busy,
            t,
            |s: &mut AppState, tx: &mut Tx| s.editor_export(tx),
        ));
    col()
        .key("ed-header")
        .w_full()
        .child(title_row)
        .child(subbar(ed, t))
}

fn subbar(ed: &EditorSession, t: &Palette) -> El {
    let placeholder = format!("{} (edited)", ed.asset_name);
    let field = field_input(
        "ed-name",
        "Output name",
        &placeholder,
        &ed.name,
        |s: &mut AppState| &mut s.editor.as_mut().expect("editor is open").name,
        t,
    );
    let input_box = el()
        .key("ed-name-box")
        .grow(1.0)
        .min_w(140.0)
        .max_w(360.0)
        .h(34.0)
        .px(10.0)
        .items_center()
        .radius(R_CONTROL)
        .fill(t.bg)
        .border(1.0, t.border)
        .child(field);
    let save = ed.save_state();
    let (dot, ink) = match save {
        SaveState::Clean | SaveState::Saved => (t.success, t.text),
        SaveState::Dirty => (t.warning, t.warning),
        SaveState::Saving => (t.focus, t.focus_text),
        SaveState::Conflict => (t.danger, t.danger),
    };
    let chip = row()
        .key("ed-status")
        .role("status")
        .label(save.label())
        .h(28.0)
        .px(10.0)
        .gap(8.0)
        .items_center()
        .radius(14.0)
        .fill(t.bg)
        .border(1.0, t.border)
        .child(el().size(8.0, 8.0).radius(4.0).fill(dot))
        .child(text(save.label()).font(ts::CAPTION_MEDIUM).color(ink));
    row()
        .key("ed-subbar")
        .w_full()
        .h(SUBBAR_H)
        .min_h(SUBBAR_H)
        .px(16.0)
        .gap(10.0)
        .items_center()
        .fill(t.surface)
        .border_sides([0.0, 0.0, 0.0, 1.0], t.border)
        .child(text("Output name").font(ts::LABEL).color(t.text_muted))
        .child(input_box)
        .child(chip)
}

// ----- Stage ---------------------------------------------------------------------------------

fn stage(ed: &EditorSession, sw: f32, sh: f32, t: &Palette) -> El {
    let mut frame = el()
        .key("ed-stage")
        .role("img")
        .label(format!(
            "Source frame at {} of {}",
            clock_tenths(ed.playhead_ms),
            clock_tenths(ed.duration_ms().max(0) as u64)
        ))
        .size(sw, sh)
        .radius(R_CARD)
        .fill(t.bg)
        .border(1.0, t.border);
    let Some(preview) = &ed.preview else {
        return frame.child(placeholder(ed, t));
    };
    frame = frame.pixels(&preview.pixels);
    if let Some(crop) = ed.edl.crop.filter(|rect| !rect.is_full()) {
        frame = frame.child(guide(
            "ed-guide-crop",
            crop,
            sw,
            sh,
            2.0,
            t.focus,
            t.focus_soft,
        ));
    }
    if let Some(overlay) = ed.camera_overlay().filter(|overlay| overlay.visible) {
        // The CAM chip uses the record-red fill + its ink so it stays readable over any frame.
        frame = frame.child(
            guide(
                "ed-guide-camera",
                overlay.rect,
                sw,
                sh,
                2.0,
                t.signal,
                t.signal_soft,
            )
            .center()
            .child(
                el().px(5.0)
                    .py(1.0)
                    .radius(4.0)
                    .fill(t.signal)
                    .child(text("CAM").font(ts::MONO_BADGE).color(t.ink)),
            ),
        );
    }
    if ed.preview_loading {
        frame = frame.child(
            el().key("ed-preview-dim")
                .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
                .radius(R_CARD)
                .fill(t.scrim_soft),
        );
    }
    if let Some(chip) = overlay_chip(ed, t) {
        frame = frame.child(chip);
    }
    frame
}

/// Pinned rectangle over the stage for a crop or camera guide (fractions of the frame).
#[allow(clippy::too_many_arguments)] // One geometry helper: key, rect, stage size, stroke and colours.
fn guide(
    key: &'static str,
    rect: NormRect,
    sw: f32,
    sh: f32,
    stroke: f32,
    color: Color,
    fill: Color,
) -> El {
    let x = (rect.x as f32 * sw).clamp(0.0, sw);
    let y = (rect.y as f32 * sh).clamp(0.0, sh);
    let w = (rect.w as f32 * sw).max(2.0).min(sw - x);
    let h = (rect.h as f32 * sh).max(2.0).min(sh - y);
    el().key(key)
        .pin(Some(x), Some(y), None, None)
        .size(w, h)
        .radius(4.0)
        .fill(fill)
        .border(stroke, color)
}

fn placeholder(ed: &EditorSession, t: &Palette) -> El {
    let mut body = col()
        .key("ed-preview-empty")
        .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
        .center()
        .gap(8.0);
    if let Some(err) = &ed.preview_error {
        body = body
            .child(
                text("Preview unavailable")
                    .font(ts::BODY_SEMI)
                    .color(t.text),
            )
            .child(
                text(err.clone())
                    .font(ts::CAPTION)
                    .color(t.text_muted)
                    .wrap()
                    .max_w(360.0),
            );
    } else {
        body = body
            .child(el().size(10.0, 10.0).radius(5.0).fill(t.focus))
            .child(
                text("Loading preview…")
                    .font(ts::BODY_SMALL)
                    .color(t.text_muted),
            );
    }
    body
}

/// Small top-right chip while a fresh frame is decoding (or when the last refresh failed).
fn overlay_chip(ed: &EditorSession, t: &Palette) -> Option<El> {
    let (label, color) = if ed.preview_loading {
        ("Loading frame…", t.text)
    } else if ed.preview_error.is_some() {
        ("Frame refresh failed", t.warning)
    } else {
        return None;
    };
    Some(
        el().key("ed-preview-chip")
            .pin(None, Some(8.0), Some(8.0), None)
            .px(9.0)
            .py(3.0)
            .radius(6.0)
            .fill(t.surface_high)
            .border(1.0, t.border)
            .shadow(4.0, 10.0, t.shadow)
            .child(text(label).font(ts::CAPTION_MEDIUM).color(color)),
    )
}

// ----- Summary line --------------------------------------------------------------------------

fn meta_row(ed: &EditorSession, t: &Palette) -> El {
    row()
        .key("ed-meta")
        .w_full()
        .min_h(SUMMARY_H)
        .items_center()
        .gap(12.0)
        .child(
            text(summary_line(ed))
                .key("ed-summary")
                .font(ts::BODY_SMALL)
                .color(t.text_muted)
                .grow(1.0)
                .min_w(0.0)
                .wrap(),
        )
        .child(
            text(time_line(ed))
                .key("ed-time")
                .font(ts::MONO_SMALL)
                .color(t.text),
        )
}

fn summary_line(ed: &EditorSession) -> String {
    let kept = ed.kept_ms().max(0);
    let (out_w, out_h) = ed.output_dims();
    let codecs = if ed.audio_tracks > 0 {
        "H.264 + AAC"
    } else {
        "H.264 only"
    };
    format!(
        "Output: {:.1} s · {}×{} → {}×{} · {} fps · {}",
        kept as f64 / 1000.0,
        ed.source.width,
        ed.source.height,
        out_w,
        out_h,
        format_fps(ed.source.fps),
        codecs
    )
}

fn format_fps(fps: f64) -> String {
    if (fps - fps.round()).abs() < 0.01 {
        format!("{fps:.0}")
    } else {
        format!("{fps:.2}")
    }
}

fn time_line(ed: &EditorSession) -> String {
    format!(
        "{} / {}",
        clock_tenths(ed.playhead_ms),
        clock_tenths(ed.duration_ms().max(0) as u64)
    )
}

/// `MM:SS.t` clock with tenths (`00:12.3`).
#[must_use]
pub fn clock_tenths(ms: u64) -> String {
    let tenths = ms / 100;
    let minutes = tenths / 600;
    let seconds = (tenths % 600) as f32 / 10.0;
    format!("{minutes:02}:{seconds:04.1}")
}

// ----- Timeline ------------------------------------------------------------------------------

fn timeline(ed: &EditorSession, left_w: f32, t: &Palette) -> El {
    let duration = ed.duration_ms().max(0) as u64;
    let mut bar = el()
        .key("ed-timeline")
        .role("slider")
        .label("Timeline playhead")
        .a11y_value(time_line(ed))
        .focusable(true)
        .w_full()
        .h(TIMELINE_H)
        .radius(R_CARD)
        .fill(t.surface)
        .border(1.0, t.border)
        .cursor(Cursor::Pointer)
        .focus_ring(2.0, 2.0, t.focus_ring)
        .on_drag(|s: &mut AppState, drag: &mut Drag, _tx: &mut Tx| {
            s.editor_timeline_drag(drag.phase, drag.x, drag.w);
        });
    let track_top = (TIMELINE_H - TRACK_H) / 2.0;
    let tracks = el()
        .key("ed-track")
        .pin(Some(TRACK_INSET), Some(track_top), Some(TRACK_INSET), None)
        .h(TRACK_H)
        .radius(6.0)
        .fill(t.bg)
        .border(1.0, t.border);
    bar = bar.child(tracks);
    for (index, range) in ed.edl.keep.iter().enumerate() {
        let x0 = ms_to_timeline_x(range.in_ms.max(0) as u64, left_w, duration);
        let x1 = ms_to_timeline_x(range.out_ms.max(0) as u64, left_w, duration);
        let width = (x1 - x0).max(2.0);
        bar = bar.child(
            el().key(format!("ed-keep-{index}"))
                .pin(Some(x0), Some(track_top), None, None)
                .size(width, TRACK_H)
                .radius(5.0)
                .fill(t.signal)
                .border(1.0, t.signal_line),
        );
    }
    let px = ms_to_timeline_x(ed.playhead_ms, left_w, duration);
    bar = bar
        .child(
            el().key("ed-playhead")
                .pin(Some(px - 1.0), Some(5.0), None, None)
                .size(2.0, TIMELINE_H - 10.0)
                .radius(1.0)
                .fill(t.text),
        )
        .child(
            el().key("ed-playhead-knob")
                .pin(Some(px - 5.0), Some(1.0), None, None)
                .size(10.0, 10.0)
                .radius(5.0)
                .fill(t.text)
                .border(1.0, t.bg),
        );
    bar
}

fn ops_row(ed: &EditorSession, t: &Palette) -> El {
    row()
        .key("ed-ops")
        .w_full()
        .min_h(OPS_H)
        .gap(8.0)
        .items_center()
        .flex_wrap()
        .child(btn_small(
            "ed-trim-start",
            "Trim start",
            BtnKind::Neutral,
            ed.can_trim_start(),
            t,
            |s: &mut AppState, _tx: &mut Tx| s.editor_trim_start(),
        ))
        .child(btn_small(
            "ed-trim-end",
            "Trim end",
            BtnKind::Neutral,
            ed.can_trim_end(),
            t,
            |s: &mut AppState, _tx: &mut Tx| s.editor_trim_end(),
        ))
        .child(btn_small(
            "ed-split",
            "Split",
            BtnKind::Neutral,
            ed.can_split(),
            t,
            |s: &mut AppState, _tx: &mut Tx| s.editor_split(),
        ))
        .child(btn_small(
            "ed-remove",
            "Remove",
            BtnKind::GhostDanger,
            ed.can_remove(),
            t,
            |s: &mut AppState, _tx: &mut Tx| s.editor_remove(),
        ))
        .child(btn_small(
            "ed-reset",
            "Reset edits",
            BtnKind::Neutral,
            ed.can_reset(),
            t,
            |s: &mut AppState, _tx: &mut Tx| s.editor_reset(),
        ))
}

fn export_strip(exported: &ExportedAsset, t: &Palette) -> El {
    row()
        .key("ed-export-done")
        .w_full()
        .h(STRIP_H)
        .min_h(STRIP_H)
        .px(12.0)
        .gap(10.0)
        .items_center()
        .radius(R_CARD)
        .fill(t.surface)
        .border(1.0, t.success_line)
        .child(el().size(8.0, 8.0).radius(4.0).fill(t.success))
        .child(text("Exported").font(ts::LABEL).color(t.success))
        .child(
            text(exported.asset.name.clone())
                .font(ts::MONO)
                .color(t.text)
                .grow(1.0)
                .min_w(0.0)
                .truncate(),
        )
        .child(btn_small(
            "ed-open-library",
            "Open library",
            BtnKind::Neutral,
            true,
            t,
            |s: &mut AppState, tx: &mut Tx| s.editor_back(tx),
        ))
}
