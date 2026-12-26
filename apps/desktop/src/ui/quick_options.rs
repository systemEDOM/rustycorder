//! Home quick options: monitor, microphone, system audio, frame rate and quality. Each control
//! edits `AppState::defaults` in place (live mode persists through the coalesced defaults job).

use rune::tok::motion;
use rune::{Cursor, El, Tx, col, el, row, text};
use rustycorder_app::Quality;

use super::{picker, segmented};
use crate::state::AppState;
use crate::theme::{
    Palette,
    metrics::{CONTROL_H, R_CARD, R_CONTROL},
    ts,
};

pub fn quick_options(s: &AppState, t: &Palette) -> El {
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
    // On narrow windows the segmented pair wraps below the audio pickers as one unit.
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
        .child(system_audio_chip(s.defaults.system_audio, t))
        .child(presets)
}

/// Quick-options toggle for system audio: a field-shaped switch with an explicit `On` / `Off`
/// readout, matching the pickers beside it. Clicking anywhere on the control flips the default.
fn system_audio_chip(on: bool, t: &Palette) -> El {
    let state = if on { "On" } else { "Off" };
    let track = el()
        .size(34.0, 20.0)
        .radius(10.0)
        .fill(if on { t.focus } else { t.bg })
        .border(1.0, if on { t.focus } else { t.border })
        .child(
            el().size(14.0, 14.0)
                .radius(7.0)
                .fill(if on { t.ink_dark } else { t.text_muted })
                .absolute(if on { 17.0 } else { 3.0 }, 3.0)
                .motion(motion::SNAPPY),
        );
    col()
        .w(132.0)
        .gap(6.0)
        .child(
            row()
                .w_full()
                .items_center()
                .justify_between()
                .gap(8.0)
                .child(text("System audio").font(ts::LABEL).color(t.text_muted))
                .child(text(state).font(ts::CAPTION_MEDIUM).color(if on {
                    t.focus_text
                } else {
                    t.text_muted
                })),
        )
        .child(
            el().key("system-audio")
                .role("switch")
                .label("System audio")
                .checked(on)
                .a11y_value(state)
                .focusable(true)
                .w_full()
                .h(CONTROL_H)
                .px(11.0)
                .gap(10.0)
                .items_center()
                .radius(R_CONTROL)
                .fill(t.surface_high)
                .border(1.0, if on { t.focus_line } else { t.border })
                .hover(t.press)
                .cursor(Cursor::Pointer)
                .focus_ring(2.0, 2.0, t.focus_ring)
                .press_on_return()
                .on_press(|s: &mut AppState, tx: &mut Tx| {
                    let next = !s.defaults.system_audio;
                    s.set_system_audio(next, tx);
                })
                .child(track)
                .child(text(state).font(ts::BODY_MEDIUM).color(if on {
                    t.text
                } else {
                    t.text_muted
                })),
        )
}
