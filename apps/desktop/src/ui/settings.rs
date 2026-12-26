//! Settings — library locations, recording defaults and About.
//!
//! Every option edits `AppState::defaults` immediately; in live mode the change is persisted by
//! a coalesced worker job (`save_record_defaults`). Countdown, language, hotkeys, storage tools
//! and updates are not part of this milestone and are not rendered as dead controls.

use rune::{El, Tx, col, el, row, text};
use rustycorder_app::{EncoderPreference, Quality};

use super::{page, segmented, switch};
use crate::state::{AppState, encoder_label};
use crate::theme::{Palette, metrics::R_CARD, ts};

pub fn view(s: &AppState, t: &Palette) -> El {
    let header = col()
        .gap(6.0)
        .child(
            text("Settings")
                .key("settings-title")
                .font(ts::DISPLAY)
                .color(t.text),
        )
        .child(
            text("Defaults for new recordings. Changes are applied as you make them.")
                .font(ts::BODY)
                .color(t.text_muted),
        );
    let content = col()
        .key("settings-content")
        .w_full()
        .gap(20.0)
        .child(header)
        .child(library_card(s, t))
        .child(recording_card(s, t))
        .child(about_card(t));
    page("screen-settings", t, content)
}

fn settings_card(key: &'static str, title: &str, t: &Palette) -> El {
    col()
        .key(key)
        .w_full()
        .gap(16.0)
        .padding(20.0)
        .radius(R_CARD)
        .fill(t.surface)
        .border(1.0, t.border)
        .child(text(title.to_string()).font(ts::HEADING).color(t.text))
}

fn divider(t: &Palette) -> El {
    el().w_full().h(1.0).fill(t.border_soft)
}

fn path_row(label: &str, value: &str, t: &Palette) -> El {
    col()
        .w_full()
        .gap(3.0)
        .child(text(label.to_string()).font(ts::LABEL).color(t.text_muted))
        .child(
            text(value.to_string())
                .font(ts::MONO)
                .color(t.text)
                .truncate(),
        )
}

fn library_card(s: &AppState, t: &Palette) -> El {
    let library = if s.library_root.is_empty() {
        "Not available".to_string()
    } else {
        s.library_root.clone()
    };
    let data = if s.data_root.is_empty() {
        "Not available".to_string()
    } else {
        s.data_root.clone()
    };
    settings_card("settings-library", "Library", t)
        .child(path_row("Library folder", &library, t))
        .child(path_row("Data folder", &data, t))
        .child(
            text("Recordings, screenshots and trash live under the library folder; the local database, thumbnails and logs live under the data folder.")
                .font(ts::CAPTION)
                .color(t.text_muted)
                .wrap(),
        )
}

fn setting_row(label: &str, help: &str, control: El, t: &Palette) -> El {
    row()
        .w_full()
        .items_center()
        .gap(16.0)
        .child(
            col()
                .grow(1.0)
                .min_w(0.0)
                .gap(2.0)
                .child(text(label.to_string()).font(ts::BODY_MEDIUM).color(t.text))
                .child(
                    text(help.to_string())
                        .font(ts::CAPTION)
                        .color(t.text_muted)
                        .wrap(),
                ),
        )
        .child(control)
}

fn active_encoder_row(s: &AppState, t: &Palette) -> El {
    let (value, active) = match &s.snapshot.encoder {
        Some(encoder) => (encoder.clone(), true),
        None => ("auto".to_string(), false),
    };
    row()
        .key("active-encoder")
        .w_full()
        .items_center()
        .gap(8.0)
        .child(
            el().size(6.0, 6.0)
                .radius(3.0)
                .fill(if active { t.success } else { t.text_muted }),
        )
        .child(text("Active encoder").font(ts::LABEL).color(t.text_muted))
        .child(
            text(value)
                .font(ts::MONO)
                .color(if active { t.text } else { t.text_muted }),
        )
        .child(
            text("·  the encoder in use for the current or last session")
                .font(ts::CAPTION)
                .color(t.text_muted),
        )
}

fn recording_card(s: &AppState, t: &Palette) -> El {
    let defaults = &s.defaults;
    let fps_options = [
        ("set-fps-30", "30 fps", defaults.fps == 30),
        ("set-fps-60", "60 fps", defaults.fps == 60),
    ];
    let quality_options = [
        (
            "set-quality-high",
            "High",
            defaults.quality == Quality::High,
        ),
        (
            "set-quality-balanced",
            "Balanced",
            defaults.quality == Quality::Balanced,
        ),
        (
            "set-quality-small",
            "Small",
            defaults.quality == Quality::Small,
        ),
    ];
    let current_encoder = defaults.encoder;
    let encoders = [
        (EncoderPreference::Auto, "enc-auto"),
        (EncoderPreference::Nvenc, "enc-nvenc"),
        (EncoderPreference::Amf, "enc-amf"),
        (EncoderPreference::Qsv, "enc-qsv"),
        (EncoderPreference::Mf, "enc-mf"),
        (EncoderPreference::X264, "enc-x264"),
    ];
    let encoder_options: Vec<(&str, &str, bool)> = encoders
        .iter()
        .map(|(encoder, key)| (*key, encoder_label(*encoder), current_encoder == *encoder))
        .collect();
    let cursor_on = defaults.cursor;
    let system_audio_on = defaults.system_audio;
    settings_card("settings-recording", "Recording defaults", t)
        .child(setting_row(
            "Frame rate",
            "30 fps is lighter on the CPU; 60 fps is smoother.",
            segmented(&fps_options, t, |s: &mut AppState, tx: &mut Tx, i| {
                s.set_fps(if i == 0 { 30 } else { 60 }, tx);
            }),
            t,
        ))
        .child(setting_row(
            "Quality",
            "High keeps detail; Small makes files easier to share.",
            segmented(&quality_options, t, |s: &mut AppState, tx: &mut Tx, i| {
                let picked = match i {
                    0 => Quality::High,
                    1 => Quality::Balanced,
                    _ => Quality::Small,
                };
                s.set_quality(picked, tx);
            }),
            t,
        ))
        .child(setting_row(
            "Encoder",
            "Auto tries hardware encoders first, then falls back to x264.",
            segmented(&encoder_options, t, |s: &mut AppState, tx: &mut Tx, i| {
                let picked = match i {
                    0 => EncoderPreference::Auto,
                    1 => EncoderPreference::Nvenc,
                    2 => EncoderPreference::Amf,
                    3 => EncoderPreference::Qsv,
                    4 => EncoderPreference::Mf,
                    _ => EncoderPreference::X264,
                };
                s.set_encoder(picked, tx);
            }),
            t,
        ))
        .child(setting_row(
            "Capture cursor",
            "Includes the mouse pointer in recordings.",
            switch(
                "set-cursor",
                "Capture mouse cursor",
                cursor_on,
                t,
                |s: &mut AppState, tx: &mut Tx| {
                    let next = !s.defaults.cursor;
                    s.set_cursor(next, tx);
                },
            ),
            t,
        ))
        .child(setting_row(
            "System audio",
            "Records what your speakers play (WASAPI loopback of the default output).",
            switch(
                "set-system-audio",
                "Record system audio",
                system_audio_on,
                t,
                |s: &mut AppState, tx: &mut Tx| {
                    let next = !s.defaults.system_audio;
                    s.set_system_audio(next, tx);
                },
            ),
            t,
        ))
        .child(divider(t))
        .child(active_encoder_row(s, t))
}

fn info_row(label: &str, value: &str, t: &Palette) -> El {
    row()
        .w_full()
        .items_center()
        .justify_between()
        .gap(16.0)
        .child(
            text(label.to_string())
                .font(ts::BODY_SMALL)
                .color(t.text_muted),
        )
        .child(text(value.to_string()).font(ts::MONO).color(t.text))
}

fn about_card(t: &Palette) -> El {
    settings_card("settings-about", "About", t)
        .child(info_row("Version", "0.1.0", t))
        .child(info_row("License", "MIT OR Apache-2.0", t))
        .child(
            row()
                .items_center()
                .gap(8.0)
                .child(el().size(6.0, 6.0).radius(3.0).fill(t.success))
                .child(
                    text("Local-only: no account, no telemetry, no cloud.")
                        .font(ts::BODY_SMALL)
                        .color(t.text),
                ),
        )
        .child(
            text("Global hotkeys, tray icon, HUD and updates arrive in later milestones.")
                .font(ts::CAPTION)
                .color(t.text_muted)
                .wrap(),
        )
}
