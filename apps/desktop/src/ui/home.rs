//! Home — quick capture: capture cards, quick options, the active recording panel and the
//! error / last-saved strips. Region capture, HUD, tray and global hotkeys are not part of
//! this pass, so no disabled placeholders are rendered for them.

use rune::{Cursor, El, Tx, col, el, row, text};
use rustycorder_app::{Quality, RecordingState};

use super::{BtnKind, btn, kbd, page, picker, segmented};
use crate::state::{AppState, Screen, quality_label};
use crate::theme::{
    Palette, format_mb, format_timecode,
    metrics::{CONTROL_H, R_CARD, R_CONTROL},
    state_color, state_label, state_line, state_soft, ts,
};

pub fn view(s: &AppState, t: &Palette) -> El {
    let mut content = col()
        .key("home-content")
        .w_full()
        .gap(24.0)
        .child(
            col()
                .gap(6.0)
                .child(text("Capture").font(ts::DISPLAY).color(t.text))
                .child(
                    text("Record your screen or grab a screenshot — everything lands in your library, no project needed.")
                        .font(ts::BODY)
                        .color(t.text_muted),
                ),
        );

    if s.recording_active() {
        // While a session is live the capture cards give way to the recording panel.
        content = content.child(recording_panel(s, t));
    } else {
        if s.recording_failed() {
            content = content.child(error_card(s, t));
        }
        content = content
            .child(capture_cards(s, t))
            .child(quick_options(s, t));
    }

    if let Some(name) = &s.last_saved {
        content = content.child(last_saved_strip(name, t));
    }

    content = content.child(
        text("Region capture, tray icon, recording HUD and global hotkeys arrive in the next milestone.")
            .font(ts::CAPTION)
            .color(t.text_muted),
    );

    page("screen-home", t, content)
}

// ----- Capture cards ------------------------------------------------------------------------

fn record_icon(t: &Palette) -> El {
    el().size(52.0, 52.0)
        .min_w(52.0)
        .radius(12.0)
        .fill(t.signal)
        .center()
        .child(el().size(16.0, 16.0).radius(8.0).fill(t.ink))
}

fn shot_icon(t: &Palette) -> El {
    el().size(52.0, 52.0)
        .min_w(52.0)
        .radius(12.0)
        .fill(t.surface_high)
        .border(1.0, t.border)
        .center()
        .child(
            el().size(26.0, 18.0)
                .radius(4.0)
                .border(1.5, t.focus)
                .center()
                .child(el().size(8.0, 8.0).radius(4.0).fill(t.focus)),
        )
}

fn capture_cards(s: &AppState, t: &Palette) -> El {
    let (record_sub, shot_sub) = if s.selected_monitor().is_some() {
        (
            format!(
                "Records {} · {} fps · {} · {}",
                s.monitor_short(),
                s.defaults.fps,
                quality_label(s.defaults.quality),
                s.mic_short()
            ),
            format!("Full PNG of {}, saved to your library.", s.monitor_value()),
        )
    } else {
        (
            "No display detected yet — connect a monitor and refresh.".to_string(),
            "Waiting for a display to capture.".to_string(),
        )
    };
    row()
        .key("capture-cards")
        .w_full()
        .gap(16.0)
        .child(capture_card(
            "record-primary",
            "Record screen",
            &record_sub,
            "Ctrl+Shift+R",
            record_icon(t),
            true,
            t,
            |s: &mut AppState, tx: &mut Tx| s.start_recording(tx),
        ))
        .child(capture_card(
            "screenshot-primary",
            "Take screenshot",
            &shot_sub,
            "Ctrl+Shift+S",
            shot_icon(t),
            false,
            t,
            |s: &mut AppState, tx: &mut Tx| s.take_screenshot(tx),
        ))
}

#[allow(clippy::too_many_arguments)] // One card builder: identity, copy, icon, accent and handler.
fn capture_card(
    key: &str,
    title: &str,
    subtitle: &str,
    shortcut: &str,
    icon: El,
    primary: bool,
    t: &Palette,
    on_press: impl Fn(&mut AppState, &mut Tx) + 'static,
) -> El {
    el().key(key)
        .role("button")
        .label(title)
        .focusable(true)
        .grow(1.0)
        .min_w(0.0)
        .h(152.0)
        .padding(20.0)
        .gap(16.0)
        .items_center()
        .radius(R_CARD)
        .fill(t.surface)
        .border(1.0, if primary { t.signal_line } else { t.border })
        .hover(t.hover)
        .cursor(Cursor::Pointer)
        .focus_ring(2.0, 2.0, t.focus)
        .press_on_return()
        .on_press(on_press)
        .child(icon)
        .child(
            col()
                .grow(1.0)
                .min_w(0.0)
                .gap(6.0)
                // The shortcut hint wraps under the title on narrow windows instead of clipping.
                .child(
                    row()
                        .w_full()
                        .items_center()
                        .justify_between()
                        .gap(10.0)
                        .flex_wrap()
                        .child(text(title).font(ts::TITLE).color(t.text))
                        .child(kbd(shortcut, t)),
                )
                // Two-line reservation keeps both card titles on the same baseline whether the
                // copy wraps or not.
                .child(
                    text(subtitle.to_string())
                        .font(ts::BODY_SMALL)
                        .color(t.text_muted)
                        .wrap()
                        .min_h(36.0),
                ),
        )
}

// ----- Quick options ------------------------------------------------------------------------

fn quick_options(s: &AppState, t: &Palette) -> El {
    let fps = s.defaults.fps;
    let quality = s.defaults.quality;
    let fps_options = [
        ("fps-30", "30 fps", fps == 30),
        ("fps-60", "60 fps", fps == 60),
    ];
    let quality_options = [
        ("quality-high", "High", quality == Quality::High),
        ("quality-balanced", "Balanced", quality == Quality::Balanced),
        ("quality-small", "Small", quality == Quality::Small),
    ];
    let monitor_value = s.monitor_value();
    let mic_value = s.mic_value();
    // On narrow windows the segmented pair wraps below the two pickers as one unit.
    let presets = row()
        .gap(14.0)
        .items_end()
        .child(
            col()
                .gap(6.0)
                .child(text("Frame rate").font(ts::LABEL).color(t.text_muted))
                .child(segmented(
                    &fps_options,
                    t,
                    |s: &mut AppState, tx: &mut Tx, i| {
                        s.set_fps(if i == 0 { 30 } else { 60 }, tx);
                    },
                )),
        )
        .child(
            col()
                .gap(6.0)
                .child(text("Quality").font(ts::LABEL).color(t.text_muted))
                .child(segmented(
                    &quality_options,
                    t,
                    |s: &mut AppState, tx: &mut Tx, i| {
                        let picked = match i {
                            0 => Quality::High,
                            1 => Quality::Balanced,
                            _ => Quality::Small,
                        };
                        s.set_quality(picked, tx);
                    },
                )),
        );
    row()
        .key("quick-options")
        .w_full()
        .gap(14.0)
        .items_end()
        .flex_wrap()
        .padding(16.0)
        .radius(R_CARD)
        .fill(t.surface)
        .border(1.0, t.border)
        .child(
            picker(
                "pick-monitor",
                "Monitor",
                &monitor_value,
                "Switch",
                t,
                |s: &mut AppState, _tx: &mut Tx| s.cycle_monitor(),
            )
            .min_w(200.0),
        )
        .child(
            picker(
                "pick-mic",
                "Microphone",
                &mic_value,
                "Switch",
                t,
                |s: &mut AppState, tx: &mut Tx| s.cycle_mic(tx),
            )
            .min_w(200.0),
        )
        .child(presets)
}

// ----- Recording panel ----------------------------------------------------------------------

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
        .focus_ring(2.0, 2.0, t.focus)
        .press_on_return()
        .on_press(|s: &mut AppState, tx: &mut Tx| s.stop(tx))
        .child(el().size(9.0, 9.0).radius(2.0).fill(t.ink))
        .child(text("Stop").font(ts::BUTTON).color(t.ink))
}

fn recording_panel(s: &AppState, t: &Palette) -> El {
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

    let left = col()
        .grow(1.0)
        .min_w(0.0)
        .gap(8.0)
        .child(
            row()
                .items_center()
                .gap(8.0)
                .child(
                    el().size(22.0, 22.0)
                        .radius(11.0)
                        .fill(soft)
                        .center()
                        .child(el().size(8.0, 8.0).radius(4.0).fill(color)),
                )
                .child(text(state_label(state)).font(ts::LABEL).color(color)),
        )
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

// ----- Error and last-saved strips ----------------------------------------------------------

fn error_card(s: &AppState, t: &Palette) -> El {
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

fn last_saved_strip(name: &str, t: &Palette) -> El {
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
