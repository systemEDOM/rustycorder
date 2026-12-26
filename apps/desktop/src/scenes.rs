//! Deterministic demo fixtures for the editor and bundle-import scenes, plus the synthetic
//! preview-frame pattern. Pure math only: no clocks, no filesystem, no service.

use std::path::PathBuf;

use rustycorder_app::{
    Asset, AssetKind, CameraSource, EditorDocument, Edl, EdlSource, ImportDisposition, ImportPlan,
    Overlay, OverlayKind, PlannedAsset, PlannedProject, ScreenImage, TimeRange,
};

use crate::bundles::ImportFlow;
use crate::demo;
use crate::editor::{CameraCorner, CropPreset, corner_rect};
use crate::state::{AppState, Screen};

/// Asset id of the demo recording used by the editor scenes (45 s, 1920×1080, 30 fps).
pub const DEMO_EDITOR_ASSET: &str = "demo-rec-2";
/// Width of the synthetic editor preview frames (about 0.9 MB of RGBA, not 8 MB).
pub const FRAME_W: u32 = 640;
/// Height of the synthetic editor preview frames.
pub const FRAME_H: u32 = 360;

/// Builds the synthetic `open_editor` document for a demo recording asset.
///
/// `demo-rec-2` ("Editing tips for the docs", 45 s, 1920×1080, 30 fps) is the camera-enabled
/// showcase: one `mic` audio track and a camera track at `work/cam.mkv`. The other demo
/// recordings have no camera track and exercise the camera-less inspector state.
#[must_use]
pub fn demo_editor_document(asset: &Asset) -> Option<EditorDocument> {
    if asset.kind != AssetKind::Recording || asset.deleted_at_ms.is_some() {
        return None;
    }
    let duration_ms = asset.duration_ms.filter(|duration| *duration > 0)?;
    let width = asset.width?;
    let height = asset.height?;
    let fps = asset
        .fps
        .filter(|fps| fps.is_finite() && *fps > 0.0)
        .unwrap_or(30.0);
    let has_camera = asset.id == DEMO_EDITOR_ASSET;
    let source = EdlSource {
        asset_id: asset.id.clone(),
        duration_ms,
        width,
        height,
        fps,
        audio: vec!["mic".to_string()],
        camera: has_camera.then(|| CameraSource {
            file: "work/cam.mkv".to_string(),
            duration_ms,
        }),
    };
    let edl = Edl::default_for(source);
    Some(EditorDocument {
        asset_id: asset.id.clone(),
        asset_name: asset.name.clone(),
        revision: None,
        edl,
        has_camera,
        audio_tracks: 1,
    })
}

/// Opens the editor in demo mode for `asset_id` (no service, no jobs). Returns false when the
/// asset is unknown or is not a recording.
pub fn open_demo_editor(s: &mut AppState, asset_id: &str) -> bool {
    let Some(asset) = s.library.iter().find(|asset| asset.id == asset_id).cloned() else {
        return false;
    };
    let Some(doc) = demo_editor_document(&asset) else {
        return false;
    };
    s.enter_editor(doc);
    true
}

// ----- Synthetic preview frame --------------------------------------------------------------

fn in_rect(x: u32, y: u32, rect: (u32, u32, u32, u32)) -> bool {
    x >= rect.0 && x < rect.0 + rect.2 && y >= rect.1 && y < rect.1 + rect.3
}

/// Deterministic 640×360 RGBA preview frame for the demo editor: a graphite-to-slate desktop
/// with a mock window, a bar-chart panel whose bars wobble with the playhead fraction, and a
/// signal-coloured progress bar with a white knob. A stable per-asset tint keeps different
/// demo recordings visually distinct. Pure math; identical output on every run.
#[must_use]
pub fn editor_frame(asset_id: &str, playhead_ms: u64, duration_ms: u64) -> ScreenImage {
    let (w, h) = (FRAME_W, FRAME_H);
    let mut rgba = vec![0u8; (w * h * 4) as usize];
    let fraction = if duration_ms == 0 {
        0.0
    } else {
        (playhead_ms.min(duration_ms) as f32 / duration_ms as f32).clamp(0.0, 1.0)
    };
    let seed = asset_id.bytes().fold(0u32, |acc, byte| {
        acc.wrapping_mul(31).wrapping_add(u32::from(byte))
    }) % 25;
    let tint = seed as f32 / 12.0 - 1.0;

    const WINDOW: (u32, u32, u32, u32) = (46, 40, 344, 228);
    const PANEL: (u32, u32, u32, u32) = (412, 62, 176, 170);
    const BAR: (u32, u32, u32, u32) = (64, 300, 512, 10);
    const LINE_WIDTHS: [f32; 6] = [0.82, 0.64, 0.74, 0.52, 0.70, 0.40];
    const BAR_BASE: [f32; 5] = [0.42, 0.68, 0.52, 0.82, 0.60];
    let fill_w = (fraction * BAR.2 as f32).round() as u32;
    let knob_x = BAR.0 + fill_w.clamp(6, BAR.2 - 6);
    let knob_y = BAR.1 + BAR.3 / 2;

    for y in 0..h {
        let v = y as f32 / (h - 1) as f32;
        for x in 0..w {
            let u = x as f32 / (w - 1) as f32;
            // Diagonal graphite -> slate backdrop with a soft top-left glow.
            let mut r = 17.0 + 14.0 * u + 6.0 * v + 5.0 * tint;
            let mut g = 22.0 + 18.0 * u + 10.0 * v;
            let mut b = 31.0 + 26.0 * u + 16.0 * v - 4.0 * tint;
            let glow = (1.0 - ((u - 0.18).powi(2) + (v - 0.12).powi(2)).sqrt() / 0.55).max(0.0);
            let glow = glow * glow;
            r += 26.0 * glow;
            g += 34.0 * glow;
            b += 46.0 * glow;

            if in_rect(x, y, WINDOW) {
                let lx = x - WINDOW.0;
                let ly = y - WINDOW.1;
                if lx < 3 || ly < 3 || lx >= WINDOW.2 - 3 || ly >= WINDOW.3 - 3 {
                    // Raised window frame.
                    r = 56.0 + 8.0 * tint;
                    g = 68.0;
                    b = 88.0;
                } else if ly < 30 {
                    r = 34.0 + 9.0 * tint;
                    g = 43.0;
                    b = 58.0;
                } else {
                    r = 24.0 + 3.0 * tint;
                    g = 31.0;
                    b = 43.0;
                    if ly >= 42 && (ly - 42) % 26 < 8 {
                        let row = ((ly - 42) / 26) as usize;
                        if row < LINE_WIDTHS.len()
                            && lx >= 22
                            && lx < 22 + (WINDOW.2 as f32 * LINE_WIDTHS[row]) as u32
                        {
                            r = 52.0;
                            g = 66.0;
                            b = 86.0;
                        }
                    }
                }
                // Title-bar dots: signal, warning and focus.
                if (11..19).contains(&ly) {
                    if (14..24).contains(&lx) {
                        r = 255.0;
                        g = 106.0;
                        b = 94.0;
                    } else if (30..40).contains(&lx) {
                        r = 245.0;
                        g = 184.0;
                        b = 77.0;
                    } else if (46..56).contains(&lx) {
                        r = 90.0;
                        g = 169.0;
                        b = 255.0;
                    }
                }
            }

            if in_rect(x, y, PANEL) {
                let lx = x - PANEL.0;
                let ly = y - PANEL.1;
                if lx < 2 || ly < 2 || lx >= PANEL.2 - 2 || ly >= PANEL.3 - 2 {
                    r = 48.0;
                    g = 60.0;
                    b = 78.0;
                } else {
                    r = 22.0 + 3.0 * tint;
                    g = 29.0;
                    b = 41.0;
                    let slot = (PANEL.2 - 28) / 5;
                    if ly >= 26 && lx >= 14 && (lx - 14) % slot < slot - 8 {
                        let index = ((lx - 14) / slot).min(4) as usize;
                        let phase = fraction * std::f32::consts::TAU + index as f32 * 0.9;
                        let level = (BAR_BASE[index] + phase.sin() * 0.16).clamp(0.15, 0.92);
                        let chart_h = PANEL.3 - 26 - 16;
                        let top = PANEL.3 - 16 - (chart_h as f32 * level) as u32;
                        if ly >= top && ly < PANEL.3 - 16 {
                            let k = index as f32 / 4.0;
                            r = 255.0 - 26.0 * k;
                            g = 96.0 + 30.0 * k;
                            b = 82.0 + 22.0 * k;
                        } else if ly >= PANEL.3 - 16 {
                            r = 58.0;
                            g = 72.0;
                            b = 94.0;
                        }
                    }
                }
            }

            if in_rect(x, y, BAR) {
                let lx = x - BAR.0;
                if lx < fill_w {
                    let t = lx as f32 / BAR.2 as f32;
                    r = 255.0 - 18.0 * t;
                    g = 90.0 + 10.0 * t;
                    b = 78.0 + 6.0 * t;
                } else {
                    r = 42.0;
                    g = 52.0;
                    b = 68.0;
                }
            }

            // White playhead knob riding the progress bar.
            let dx = x as i32 - knob_x as i32;
            let dy = y as i32 - knob_y as i32;
            if dx * dx + dy * dy <= 64 {
                r = 240.0;
                g = 244.0;
                b = 249.0;
            }

            let i = ((y * w + x) * 4) as usize;
            rgba[i] = r.clamp(0.0, 255.0) as u8;
            rgba[i + 1] = g.clamp(0.0, 255.0) as u8;
            rgba[i + 2] = b.clamp(0.0, 255.0) as u8;
            rgba[i + 3] = 255;
        }
    }
    ScreenImage {
        width: w,
        height: h,
        rgba,
    }
}

// ----- Bundle import fixture ----------------------------------------------------------------

fn planned_asset(
    source_id: &str,
    name: &str,
    kind: AssetKind,
    media: &str,
    bytes: u64,
    sha256: &str,
    disposition: ImportDisposition,
) -> PlannedAsset {
    PlannedAsset {
        source_id: source_id.to_string(),
        name: name.to_string(),
        kind,
        media: media.to_string(),
        bytes,
        sha256: Some(sha256.to_string()),
        disposition,
    }
}

/// Synthetic import preview used by the `import-preview` scene and by demo-mode imports:
/// one project with two new assets, one duplicate and one conflict-renamed asset.
#[must_use]
pub fn demo_import_flow() -> ImportFlow {
    ImportFlow {
        path: PathBuf::from(crate::bundles::DEMO_BUNDLE_FILE),
        plan: ImportPlan {
            bundle_id: "0193b7c2-4a1e-7c3f-9a55-2d6f8e10c4b1".to_string(),
            scope: "project".to_string(),
            app_version: "0.1.0".to_string(),
            exported_at: "2026-12-25T18:03:22Z".to_string(),
            projects: vec![PlannedProject {
                source_id: "demo-import-proj".to_string(),
                name: "Imported demo project".to_string(),
                disposition: ImportDisposition::New,
            }],
            assets: vec![
                planned_asset(
                    "demo-import-1",
                    "Onboarding walkthrough (cut)",
                    AssetKind::Recording,
                    "media/1a2b3c4d5e6f.mp4",
                    18_400_000,
                    "1a2b3c4d5e6f",
                    ImportDisposition::New,
                ),
                planned_asset(
                    "demo-import-2",
                    "Settings panel",
                    AssetKind::Screenshot,
                    "media/4d5e6f7a8b9c.png",
                    1_240_000,
                    "4d5e6f7a8b9c",
                    ImportDisposition::New,
                ),
                planned_asset(
                    "demo-import-3",
                    "Shared intro",
                    AssetKind::Recording,
                    "media/7a8b9c0d1e2f.mp4",
                    9_800_000,
                    "7a8b9c0d1e2f",
                    ImportDisposition::AlreadyPresent,
                ),
                planned_asset(
                    "demo-import-4",
                    "Client onboarding walkthrough",
                    AssetKind::Recording,
                    "media/0d1e2f3a4b5c.mp4",
                    42_000_000,
                    "0d1e2f3a4b5c",
                    ImportDisposition::ConflictRenamed,
                ),
            ],
            edits: 1,
            presets: 0,
            warnings: vec!["1 asset already in the library will be skipped".to_string()],
        },
        busy: false,
    }
}

// ----- Scenes -------------------------------------------------------------------------------

fn editor_state(playhead_ms: u64) -> AppState {
    let mut state = demo::home();
    open_demo_editor(&mut state, DEMO_EDITOR_ASSET);
    if let Some(ed) = state.editor.as_mut() {
        ed.playhead_ms = playhead_ms;
    }
    state.refresh_demo_preview();
    state
}

/// Editor on the camera-enabled 45 s demo recording with a clean edit, playhead at 12.3 s.
pub fn scene_editor(s: &mut AppState) {
    *s = editor_state(12_300);
}

/// Editor with a representative edit: two keep ranges (0–15 s, 30–45 s), centre-50 % crop,
/// camera on at top-left 15 %, mic at 75 %, playhead at 6.5 s.
pub fn scene_editor_trimmed(s: &mut AppState) {
    let mut state = editor_state(6_500);
    if let Some(ed) = state.editor.as_mut() {
        let mut edl = ed.edl.clone();
        edl.keep = vec![
            TimeRange {
                in_ms: 0,
                out_ms: 15_000,
            },
            TimeRange {
                in_ms: 30_000,
                out_ms: 45_000,
            },
        ];
        edl.crop = CropPreset::Center50.rect();
        edl.overlays = vec![Overlay {
            kind: OverlayKind::Camera,
            file: "work/cam.mkv".to_string(),
            rect: corner_rect(CameraCorner::TopLeft, 0.15),
            visible: true,
        }];
        edl.volume.mic = 0.75;
        ed.baseline = edl.clone();
        ed.edl = edl;
        ed.saved_once = true;
        ed.preview_loading = false;
    }
    state.refresh_demo_preview();
    *s = state;
}

/// Projects screen with the synthetic import preview open.
pub fn scene_import_preview(s: &mut AppState) {
    let mut state = demo::home();
    state.screen = Screen::Projects;
    state.import_flow = Some(demo_import_flow());
    *s = state;
}
