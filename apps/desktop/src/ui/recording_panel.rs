//! Home strips shown around the capture controls: the active recording panel (timer, stats,
//! pause/resume/stop/cancel, region pill), the failure card and the last-saved strip.

use rune::{Cursor, El, Tx, col, el, row, text};
use rustycorder_app::{RecordingState, Rect};

use super::{BtnKind, btn};
use crate::state::{AppState, Screen};
use crate::theme::{
    Palette, format_mb, format_timecode,
    metrics::{CONTROL_H, R_CARD, R_CONTROL},
    state_color, state_label, state_line, state_soft, ts,
};

/// Compact line under the timer: encoder, live fps, dropped frames and size so far.
fn stats_line(s: &AppState) -> String {
    let mut parts: Vec<String> = Vec::new();
    if let Some(encoder) = &s.snapshot.encoder {
        parts.push(encoder.clone());
    }
    if let Some(progress) = &s.progress {
        if progress.fps > 0.0 {
            parts.push(format!("{:.0} fps", progress.fps));
        }
        if progress.drop_frames > 0 {
            parts.push(format!("{} dropped", progress.drop_frames));
        }
        if progress.total_size > 0 {
            parts.push(format_mb(progress.total_size));
        }
    }
    if parts.is_empty() {
        "preparing encoder…".to_string()
    } else {
        parts.join(" · ")
    }
}

/// Mono pill naming the region a running recording targets (`640×360 region`).
fn region_pill(region: Rect, t: &Palette) -> El {
    el().key("rec-region")
        .px(8.0)
        .py(2.0)
        .radius(5.0)
        .fill(t.surface_high)
        .border(1.0, t.border)
        .child(
            text(format!("{}×{} region", region.w, region.h))
                .font(ts::MONO_SMALL)
                .color(t.text_muted),
        )
}

fn stop_button(t: &Palette) -> El {
    el().key("rec-stop")
        .role("button")
        .label("Stop recording")
        .focusable(true)
        .h(CONTROL_H)
        .px(16.0)
        .gap(8.0)
        .items_center()
        .justify_center()
        .radius(R_CONTROL)
        .fill(t.signal)
        .hover(t.ink.alpha(0.14))
        .cursor(Cursor::Pointer)
        .focus_ring(2.0, 2.0, t.focus_ring)
        .press_on_return()
        .on_press(|s: &mut AppState, tx: &mut Tx| s.stop(tx))
        .child(el().size(9.0, 9.0).radius(2.0).fill(t.ink))
        .child(text("Stop").font(ts::BUTTON).color(t.ink))
}

/// Active recording panel: state dot + label (+ region pill), timer, stats and the transport
/// controls. Replaces the capture cards while a session is live.
pub fn recording_panel(s: &AppState, t: &Palette) -> El {
    let state = s.snapshot.state;
    let color = state_color(state, t);
    let soft = state_soft(state, t);
    let can_pause = state == RecordingState::Recording;
    let can_resume = state == RecordingState::Paused;
    let can_stop = can_pause || can_resume;
    let can_cancel = matches!(
        state,
        RecordingState::Arming | RecordingState::Recording | RecordingState::Paused
    );

    let mut controls = row().gap(8.0);
    if can_pause {
        controls = controls.child(btn(
            "rec-pause",
            "Pause",
            BtnKind::Neutral,
            true,
            t,
            |s: &mut AppState, tx: &mut Tx| s.pause(tx),
        ));
    }
    if can_resume {
        controls = controls.child(btn(
            "rec-resume",
            "Resume",
            BtnKind::Focus,
            true,
            t,
            |s: &mut AppState, tx: &mut Tx| s.resume(tx),
        ));
    }
    if can_stop {
        controls = controls.child(stop_button(t));
    }

    let mut right_items: Vec<El> = Vec::new();
    if can_pause || can_resume {
        right_items.push(controls);
    }
    if can_cancel {
        right_items.push(btn(
            "rec-cancel",
            "Cancel recording",
            BtnKind::GhostDanger,
            true,
            t,
            |s: &mut AppState, tx: &mut Tx| s.cancel(tx),
        ));
    }

    let mut state_row = row()
        .items_center()
        .gap(8.0)
        .child(
            el().size(22.0, 22.0)
                .radius(11.0)
                .fill(soft)
                .center()
                .child(el().size(8.0, 8.0).radius(4.0).fill(color)),
        )
        .child(text(state_label(state)).font(ts::LABEL).color(color));
    if let Some(region) = s.started_plan.as_ref().and_then(|plan| plan.region) {
        state_row = state_row.child(region_pill(region, t));
    }

    let left = col()
        .grow(1.0)
        .min_w(0.0)
        .gap(8.0)
        .child(state_row)
        .child(
            text(format_timecode(s.snapshot.elapsed_ms))
                .font(ts::TIMER)
                .color(t.text),
        )
        .child(text(stats_line(s)).font(ts::MONO).color(t.text_muted));

    let mut top = row().w_full().items_start().gap(16.0).child(left);
    if !right_items.is_empty() {
        top = top.child(col().items_end().gap(8.0).children(right_items));
    }

    col()
        .key("rec-card")
        .w_full()
        .gap(16.0)
        .padding(24.0)
        .radius(R_CARD)
        .fill(t.surface)
        .border(1.0, state_line(state, t))
        .child(top)
        .child(
            text("Recording continues while this window is visible in this build (HUD and tray arrive next).")
                .font(ts::CAPTION)
                .color(t.text_muted),
        )
}

/// Failure card shown above the capture cards when the last session failed.
pub fn error_card(s: &AppState, t: &Palette) -> El {
    let detail =
        s.snapshot.last_error.clone().unwrap_or_else(|| {
            "The recorder stopped before the first frame was written.".to_string()
        });
    col()
        .key("rec-error")
        .w_full()
        .gap(8.0)
        .padding(20.0)
        .radius(R_CARD)
        .fill(t.surface)
        .border(1.0, t.danger_line)
        .child(
            row()
                .items_center()
                .gap(10.0)
                .child(
                    el().size(22.0, 22.0)
                        .radius(11.0)
                        .fill(t.danger_soft)
                        .center()
                        .child(text("!").font(ts::LABEL).color(t.danger)),
                )
                .child(text("Recording failed").font(ts::HEADING).color(t.text)),
        )
        .child(text(detail).font(ts::MONO).color(t.text).wrap())
        .child(
            text("Check Settings and your microphone, then try again.")
                .font(ts::CAPTION)
                .color(t.text_muted),
        )
}

/// "Last saved" strip with a shortcut to the Library.
pub fn last_saved_strip(name: &str, t: &Palette) -> El {
    let mut strip = row()
        .key("last-saved")
        .w_full()
        .items_center()
        .gap(12.0)
        .px(16.0)
        .py(10.0)
        .radius(R_CARD)
        .fill(t.surface)
        .border(1.0, t.border)
        .child(el().size(8.0, 8.0).radius(4.0).fill(t.success))
        .child(text("Last saved").font(ts::LABEL).color(t.text_muted))
        .child(
            text(name.to_string())
                .font(ts::MONO)
                .color(t.text)
                .grow(1.0)
                .min_w(0.0)
                .truncate(),
        );
    strip = strip.child(btn(
        "go-library",
        "Show in library",
        BtnKind::Neutral,
        true,
        t,
        |s: &mut AppState, _tx: &mut Tx| {
            s.go(Screen::Library);
        },
    ));
    strip
}
