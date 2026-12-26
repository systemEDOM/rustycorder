//! Editor inspector column: Crop, Camera and Audio cards with segmented preset controls.
//!
//! Rendered inside the editor's scrollable right column (`ui/editor.rs`); every control calls an
//! `AppState` handler in `editor_flow.rs`.

use rune::{El, ScrollSpec, Tx, col, row, text};

use super::{segmented_keys, switch};
use crate::editor::{
    AUDIO_LEVELS, CAMERA_SIZES, CameraCorner, CropPreset, EditorSession, audio_level_matches,
    crop_preset_matches,
};
use crate::state::AppState;
use crate::theme::{Palette, metrics::R_CARD, ts};

/// Width of the inspector column (shared with the editor layout in `ui/editor.rs`).
pub(super) const INSPECTOR_W: f32 = 296.0;

// ----- Inspector -----------------------------------------------------------------------------

pub(super) fn inspector(ed: &EditorSession, height: f32, t: &Palette) -> El {
    col()
        .key("ed-inspector")
        .w(INSPECTOR_W)
        .min_w(INSPECTOR_W)
        .max_w(INSPECTOR_W)
        .h(height)
        .gap(10.0)
        .scroll(ScrollSpec::default())
        .child(crop_card(ed, t))
        .child(camera_card(ed, t))
        .child(audio_card(ed, t))
}

fn card(key: &'static str, title: &str, t: &Palette) -> El {
    col()
        .key(key)
        .w_full()
        .padding(12.0)
        .gap(10.0)
        .radius(R_CARD)
        .fill(t.surface)
        .border(1.0, t.border)
        .child(text(title).font(ts::HEADING).color(t.text))
}

fn crop_card(ed: &EditorSession, t: &Palette) -> El {
    let options: Vec<(String, &str, bool)> = CropPreset::ALL
        .iter()
        .map(|preset| {
            (
                preset.key().to_string(),
                preset.label(),
                crop_preset_matches(ed.edl.crop, *preset),
            )
        })
        .collect();
    let segments = segmented_keys(&options, t, |s: &mut AppState, _tx: &mut Tx, index| {
        if let Some(preset) = CropPreset::ALL.get(index) {
            s.editor_set_crop(*preset);
        }
    });
    let (w, h) = ed.output_dims();
    card("ed-card-crop", "Crop", t).child(segments).child(
        text(format!("Output frame: {w}×{h}"))
            .key("ed-crop-readout")
            .font(ts::CAPTION)
            .color(t.text_muted),
    )
}

fn camera_card(ed: &EditorSession, t: &Palette) -> El {
    let panel = card("ed-card-camera", "Camera", t);
    if !ed.camera_available() {
        return panel.child(
            text("No camera track in this recording")
                .key("ed-cam-note")
                .font(ts::BODY_SMALL)
                .color(t.text_muted)
                .wrap(),
        );
    }
    let toggle = row()
        .w_full()
        .items_center()
        .justify_between()
        .gap(8.0)
        .child(text("Overlay").font(ts::LABEL).color(t.text_muted))
        .child(switch(
            "ed-cam-visible",
            "Camera overlay visible",
            ed.camera_active(),
            t,
            |s: &mut AppState, _tx: &mut Tx| s.editor_toggle_camera(),
        ));
    let corner_options: Vec<(String, &str, bool)> = CameraCorner::ALL
        .iter()
        .map(|corner| {
            (
                corner.key().to_string(),
                corner.short(),
                ed.selected_corner() == *corner,
            )
        })
        .collect();
    let corners = row()
        .w_full()
        .items_center()
        .justify_between()
        .gap(8.0)
        .child(text("Corner").font(ts::LABEL).color(t.text_muted))
        .child(segmented_keys(
            &corner_options,
            t,
            |s: &mut AppState, _tx: &mut Tx, index| {
                if let Some(corner) = CameraCorner::ALL.get(index) {
                    s.editor_set_camera_corner(*corner);
                }
            },
        ));
    let selected_size = ed.selected_size_index();
    let size_options: Vec<(String, &str, bool)> = CAMERA_SIZES
        .iter()
        .enumerate()
        .map(|(index, (_, key, label))| ((*key).to_string(), *label, index == selected_size))
        .collect();
    let sizes = row()
        .w_full()
        .items_center()
        .justify_between()
        .gap(8.0)
        .child(text("Size").font(ts::LABEL).color(t.text_muted))
        .child(segmented_keys(
            &size_options,
            t,
            |s: &mut AppState, _tx: &mut Tx, index| s.editor_set_camera_size(index),
        ));
    panel.child(toggle).child(corners).child(sizes)
}

fn audio_card(ed: &EditorSession, t: &Palette) -> El {
    let panel = card("ed-card-audio", "Audio", t);
    if ed.audio_tracks == 0 {
        return panel.child(
            text("No audio track in this recording")
                .key("ed-audio-none")
                .font(ts::BODY_SMALL)
                .color(t.text_muted)
                .wrap(),
        );
    }
    let mut out = panel.child(
        col()
            .w_full()
            .gap(6.0)
            .child(text("Microphone").font(ts::LABEL).color(t.text_muted))
            .child(audio_segments("ed-vol-mic-", ed.edl.volume.mic, false, t)),
    );
    if ed.audio_tracks >= 2 {
        out = out.child(
            col()
                .w_full()
                .gap(6.0)
                .child(text("System audio").font(ts::LABEL).color(t.text_muted))
                .child(audio_segments("ed-vol-sys-", ed.edl.volume.system, true, t)),
        );
    } else {
        out = out.child(
            text("1 audio track (microphone)")
                .key("ed-audio-note")
                .font(ts::CAPTION)
                .color(t.text_muted),
        );
    }
    out
}

fn audio_segments(prefix: &str, value: f64, system: bool, t: &Palette) -> El {
    let options: Vec<(String, &str, bool)> = AUDIO_LEVELS
        .iter()
        .map(|(suffix, gain, label)| {
            (
                format!("{prefix}{suffix}"),
                *label,
                audio_level_matches(value, *gain),
            )
        })
        .collect();
    segmented_keys(&options, t, move |s: &mut AppState, _tx: &mut Tx, index| {
        if let Some((_, gain, _)) = AUDIO_LEVELS.get(index) {
            s.editor_set_volume(system, *gain);
        }
    })
}
