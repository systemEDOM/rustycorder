//! Deterministic demo fixtures and named scenes (`--scene <name>`, `RUSTYCORDER_DEMO=1`).
//!
//! Demo mode never opens `AppService`, never touches SQLite or the filesystem and never reads
//! the real library: every value below is synthetic and fixed so snapshots and tests are
//! reproducible byte for byte. No clocks are consulted.

use rune::TextEdit;
use rustycorder_app::{
    Asset, AssetKind, AudioDevice, MonitorRef, Project, RecordDefaults, RecordingProgress,
    RecordingSnapshot, RecordingState, Rect, ScreenImage,
};

use crate::region::{RegionIntent, RegionPicker};
use crate::state::{AppState, KindFilter, Screen};

/// Fixed synthetic "now" for demo timestamps (never read from the system clock).
pub const DEMO_NOW_MS: i64 = 1_797_000_000_000;

/// Synthetic library root shown on the Settings screen in demo mode.
const DEMO_LIBRARY_ROOT: &str = r"C:\Users\demo\Videos\RustyCorder";
/// Synthetic data folder shown on the Settings screen in demo mode.
const DEMO_DATA_ROOT: &str = r"C:\Users\demo\AppData\Local\RustyCorder";

fn monitor(index: u32, name: &str, x: i32, width: u32, height: u32, primary: bool) -> MonitorRef {
    MonitorRef {
        id: format!("\\\\.\\DISPLAY{}", index + 1),
        display_index: index,
        dxgi_adapter: 0,
        dxgi_output: index,
        name: name.to_string(),
        x,
        y: 0,
        width,
        height,
        primary,
    }
}

#[allow(clippy::too_many_arguments)]
fn recording_asset(
    id: &str,
    name: &str,
    project_id: Option<&str>,
    created_at_ms: i64,
    duration_ms: i64,
    width: u32,
    height: u32,
    bytes: u64,
    acodec: Option<&str>,
    fps: f64,
) -> Asset {
    Asset {
        id: id.to_string(),
        project_id: project_id.map(str::to_string),
        kind: AssetKind::Recording,
        name: name.to_string(),
        rel_path: format!("recordings/{id}/video.mp4"),
        thumb_rel_path: None,
        bytes,
        sha256: None,
        duration_ms: Some(duration_ms),
        width: Some(width),
        height: Some(height),
        fps: Some(fps),
        vcodec: Some("h264".to_string()),
        acodec: acodec.map(str::to_string),
        created_at_ms,
        updated_at_ms: created_at_ms,
        deleted_at_ms: None,
    }
}

fn screenshot_asset(
    id: &str,
    name: &str,
    created_at_ms: i64,
    width: u32,
    height: u32,
    bytes: u64,
) -> Asset {
    Asset {
        id: id.to_string(),
        project_id: None,
        kind: AssetKind::Screenshot,
        name: name.to_string(),
        rel_path: format!("screenshots/{id}.png"),
        thumb_rel_path: None,
        bytes,
        sha256: None,
        duration_ms: None,
        width: Some(width),
        height: Some(height),
        fps: None,
        vcodec: None,
        acodec: None,
        created_at_ms,
        updated_at_ms: created_at_ms,
        deleted_at_ms: None,
    }
}

/// Synthetic captures, newest first: three recordings (one without audio) and three screenshots.
#[must_use]
pub fn demo_assets() -> Vec<Asset> {
    vec![
        recording_asset(
            "demo-rec-1",
            "Recording 2026-12-26 10-42-18",
            Some("demo-proj-1"),
            DEMO_NOW_MS - 600_000,
            72_000,
            2560,
            1440,
            84_200_000,
            Some("aac"),
            60.0,
        ),
        screenshot_asset(
            "demo-shot-1",
            "Screenshot 2026-12-26 10-15-02",
            DEMO_NOW_MS - 1_800_000,
            2560,
            1440,
            1_840_000,
        ),
        recording_asset(
            "demo-rec-2",
            "Editing tips for the docs",
            Some("demo-proj-2"),
            DEMO_NOW_MS - 5_400_000,
            45_000,
            1920,
            1080,
            38_600_000,
            None,
            30.0,
        ),
        screenshot_asset(
            "demo-shot-2",
            "Screenshot 2026-12-25 18-03-44",
            DEMO_NOW_MS - 60_000_000,
            1920,
            1080,
            622_000,
        ),
        recording_asset(
            "demo-rec-3",
            "Recording 2026-12-24 09-12-07",
            None,
            DEMO_NOW_MS - 176_000_000,
            185_000,
            2560,
            1440,
            214_000_000,
            Some("aac"),
            60.0,
        ),
        screenshot_asset(
            "demo-shot-3",
            "Screenshot 2026-12-23 14-27-51",
            DEMO_NOW_MS - 240_000_000,
            2560,
            1440,
            2_310_000,
        ),
    ]
}

/// Two synthetic projects for the Projects screen.
#[must_use]
pub fn demo_projects() -> Vec<Project> {
    vec![
        Project {
            id: "demo-proj-1".to_string(),
            name: "Client onboarding walkthrough".to_string(),
            description: "Short product tour recorded for the new-hire handbook.".to_string(),
            created_at_ms: DEMO_NOW_MS - 86_400_000,
            updated_at_ms: DEMO_NOW_MS - 600_000,
            deleted_at_ms: None,
        },
        Project {
            id: "demo-proj-2".to_string(),
            name: "Bug repro: settings flicker".to_string(),
            description: "Captures of the settings panel flicker reported on Windows 11."
                .to_string(),
            created_at_ms: DEMO_NOW_MS - 172_800_000,
            updated_at_ms: DEMO_NOW_MS - 5_400_000,
            deleted_at_ms: None,
        },
    ]
}

/// Two synthetic displays: a primary 2560x1440 screen and a secondary 1920x1080 one.
#[must_use]
pub fn demo_monitors() -> Vec<MonitorRef> {
    vec![
        monitor(0, "Display 1", 0, 2560, 1440, true),
        monitor(1, "Display 2", 2560, 1920, 1080, false),
    ]
}

/// One synthetic microphone endpoint.
#[must_use]
pub fn demo_microphones() -> Vec<AudioDevice> {
    vec![AudioDevice {
        id: "demo-mic-1".to_string(),
        name: "Microphone (USB Audio)".to_string(),
        is_default: true,
    }]
}

/// A synthetic recording appended when the demo recording flow stops.
#[must_use]
pub fn new_recording_asset(seq: u32, duration_ms: i64, with_mic: bool) -> Asset {
    let name = format!("Recording 2026-12-26 11-{:02}-32", 5 + seq % 50);
    let bytes = 6_400_000 + (duration_ms.max(0) as u64 / 1000) * 350_000;
    recording_asset(
        &format!("demo-new-rec-{seq}"),
        &name,
        None,
        DEMO_NOW_MS + i64::from(seq),
        duration_ms,
        2560,
        1440,
        bytes,
        if with_mic { Some("aac") } else { None },
        60.0,
    )
}

/// A synthetic screenshot appended when the demo screenshot action fires.
#[must_use]
pub fn new_screenshot_asset(seq: u32, width: u32, height: u32) -> Asset {
    let name = format!("Screenshot 2026-12-26 11-{:02}-10", 6 + seq % 50);
    screenshot_asset(
        &format!("demo-new-shot-{seq}"),
        &name,
        DEMO_NOW_MS + i64::from(seq),
        width,
        height,
        1_920_000,
    )
}

/// Empty shell state used as the starting point for demo, live and failed boots.
#[must_use]
pub fn blank() -> AppState {
    AppState {
        demo: true,
        screen: Screen::Home,
        service: None,
        boot_error: None,
        waker: None,
        jobs: None,
        snapshot: RecordingSnapshot::idle(),
        progress: None,
        defaults: RecordDefaults::default(),
        monitors: Vec::new(),
        selected_monitor: 0,
        microphones: Vec::new(),
        library: Vec::new(),
        library_loaded: false,
        library_busy: false,
        library_dirty: false,
        projects: Vec::new(),
        library_root: String::new(),
        data_root: String::new(),
        search: TextEdit::new(""),
        filter: KindFilter::All,
        rev: 0,
        project_name: TextEdit::new(""),
        project_desc: TextEdit::new(""),
        last_saved: None,
        toasts: Vec::new(),
        now: 0.0,
        next_toast_id: 1,
        demo_seq: 0,
        defaults_busy: false,
        defaults_dirty: false,
        picker: None,
        region_pending: false,
        started_plan: None,
        editor: None,
        editor_opening: None,
        import_flow: None,
        bundle_busy: false,
    }
}

/// Width of the synthetic frozen monitor used by the demo region picker.
pub const PICKER_W: u32 = 1280;
/// Height of the synthetic frozen monitor used by the demo region picker.
pub const PICKER_H: u32 = 720;

/// Deterministic 1280×720 RGBA test pattern for the demo region picker: a graphite-to-slate
/// gradient with a warm signal glow, a 40 px grid (brighter every 160 px), two mock desktop
/// windows, a taskbar strip and L-shaped corner marks. Pure math, no I/O, identical every run.
#[must_use]
pub fn picker_image() -> ScreenImage {
    let (w, h) = (PICKER_W, PICKER_H);
    let mut rgba = vec![0u8; (w * h * 4) as usize];
    for y in 0..h {
        let v = y as f32 / (h - 1) as f32;
        for x in 0..w {
            let u = x as f32 / (w - 1) as f32;
            // Diagonal graphite -> slate gradient.
            let mut r = 18.0 + 26.0 * u + 8.0 * v;
            let mut g = 23.0 + 34.0 * u + 18.0 * v;
            let mut b = 34.0 + 50.0 * u + 34.0 * v;
            // Warm glow in the lower-right quadrant (reads as the signal accent).
            let (dx, dy) = (u - 0.82, v - 0.74);
            let glow = (1.0 - (dx * dx + dy * dy).sqrt() / 0.55).max(0.0);
            let glow = glow * glow;
            r += 78.0 * glow;
            g += 34.0 * glow;
            b += 24.0 * glow;
            // Two mock windows so the frozen frame reads as a desktop.
            if let Some((shade, title_bar)) = window_pixel(x, y) {
                let bar = if title_bar { 1.0 } else { 0.0 };
                r = r * 0.35 + (26.0 + 16.0 * shade + 14.0 * bar) * 0.65;
                g = g * 0.35 + (32.0 + 20.0 * shade + 17.0 * bar) * 0.65;
                b = b * 0.35 + (44.0 + 26.0 * shade + 22.0 * bar) * 0.65;
            }
            // Grid: 40 px minor lines, brighter every 160 px.
            if x % 40 == 0 || y % 40 == 0 {
                let major = x % 160 == 0 || y % 160 == 0;
                let k = if major { 0.26 } else { 0.11 };
                r += (190.0 - r) * k;
                g += (205.0 - g) * k;
                b += (230.0 - b) * k;
            }
            // Taskbar strip along the bottom edge.
            if y >= h - 44 {
                let t = 0.72;
                r = r * (1.0 - t) + 12.0 * t;
                g = g * (1.0 - t) + 15.0 * t;
                b = b * (1.0 - t) + 21.0 * t;
            }
            // Corner marks: 48 px arms, 4 px thick, 24 px inset.
            if corner_mark(x, y, w, h) {
                r = 236.0;
                g = 240.0;
                b = 246.0;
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

/// Mock desktop windows of the synthetic frozen frame: `Some((shade, title_bar))`.
fn window_pixel(x: u32, y: u32) -> Option<(f32, bool)> {
    const WINDOWS: [(u32, u32, u32, u32, f32); 2] = [
        (96, 84, 660, 470, 0.0),   // left window
        (724, 176, 468, 392, 1.0), // right window
    ];
    for (wx, wy, ww, wh, shade) in WINDOWS {
        if x >= wx && x < wx + ww && y >= wy && y < wy + wh {
            return Some((shade, y < wy + 34));
        }
    }
    None
}

/// L-shaped corner brackets: 48 px arms, 4 px thick, inset 24 px from each corner.
fn corner_mark(x: u32, y: u32, w: u32, h: u32) -> bool {
    const IN: u32 = 24;
    const ARM: u32 = 48;
    const T: u32 = 4;
    let in_left = (IN..IN + ARM).contains(&x);
    let in_right = (w - IN - ARM..w - IN).contains(&x);
    let in_top = (IN..IN + ARM).contains(&y);
    let in_bottom = (h - IN - ARM..h - IN).contains(&y);
    let h_band = (IN..IN + T).contains(&y) || (h - IN - T..h - IN).contains(&y);
    let v_band = (IN..IN + T).contains(&x) || (w - IN - T..w - IN).contains(&x);
    ((in_left || in_right) && h_band) || ((in_top || in_bottom) && v_band)
}

/// Demo state with the region picker open over Home on the synthetic frozen frame.
#[must_use]
pub fn region_picker_state(intent: RegionIntent, selection: Option<Rect>) -> AppState {
    let mut s = home();
    let picked_monitor = monitor(0, "Display 1", 0, 2560, 1440, true);
    let mut picker = RegionPicker::new(picked_monitor, intent, picker_image());
    picker.selection = selection;
    s.picker = Some(picker);
    s
}

/// Fully populated synthetic Home scene.
#[must_use]
pub fn home() -> AppState {
    let mut s = blank();
    s.demo = true;
    s.defaults = RecordDefaults::default();
    s.monitors = demo_monitors();
    s.microphones = demo_microphones();
    s.library = demo_assets();
    s.library_loaded = true;
    s.projects = demo_projects();
    s.library_root = DEMO_LIBRARY_ROOT.to_string();
    s.data_root = DEMO_DATA_ROOT.to_string();
    s
}

fn scene_home(s: &mut AppState) {
    *s = home();
}

fn scene_library(s: &mut AppState) {
    let mut n = home();
    n.screen = Screen::Library;
    *s = n;
}

fn scene_library_empty(s: &mut AppState) {
    let mut n = home();
    n.screen = Screen::Library;
    n.library.clear();
    *s = n;
}

fn scene_projects(s: &mut AppState) {
    let mut n = home();
    n.screen = Screen::Projects;
    *s = n;
}

fn scene_settings(s: &mut AppState) {
    let mut n = home();
    n.screen = Screen::Settings;
    *s = n;
}

fn demo_recording_snapshot(
    state: RecordingState,
    elapsed_ms: u64,
    segments: u32,
) -> RecordingSnapshot {
    RecordingSnapshot {
        state,
        session_id: Some("demo-session".to_string()),
        started_at_ms: Some(DEMO_NOW_MS - elapsed_ms as i64),
        elapsed_ms,
        encoder: Some("h264_amf".to_string()),
        mic: true,
        system_audio: false,
        segments,
        output_name: Some("Recording 2026-12-26 10-42-18".to_string()),
        last_error: None,
    }
}

fn scene_home_recording(s: &mut AppState) {
    let mut n = home();
    n.snapshot = demo_recording_snapshot(RecordingState::Recording, 42_000, 1);
    n.progress = Some(RecordingProgress {
        elapsed_ms: 42_000,
        fps: 60.0,
        drop_frames: 0,
        dup_frames: 0,
        total_size: 18_300_000,
        segment_index: 0,
    });
    *s = n;
}

fn scene_home_paused(s: &mut AppState) {
    let mut n = home();
    n.snapshot = demo_recording_snapshot(RecordingState::Paused, 127_000, 2);
    n.progress = Some(RecordingProgress {
        elapsed_ms: 127_000,
        fps: 60.0,
        drop_frames: 2,
        dup_frames: 0,
        total_size: 52_400_000,
        segment_index: 1,
    });
    *s = n;
}

fn scene_home_failed(s: &mut AppState) {
    let mut n = home();
    n.snapshot = RecordingSnapshot {
        state: RecordingState::Failed,
        session_id: Some("demo-session".to_string()),
        started_at_ms: Some(DEMO_NOW_MS),
        elapsed_ms: 0,
        encoder: None,
        mic: true,
        system_audio: false,
        segments: 0,
        output_name: None,
        last_error: Some(
            "FFmpeg exited with code 1: gfxcapture could not open monitor 0 (device busy)"
                .to_string(),
        ),
    };
    *s = n;
}

fn scene_region_picker(s: &mut AppState) {
    *s = region_picker_state(RegionIntent::Screenshot, None);
}

fn scene_region_picker_selected(s: &mut AppState) {
    *s = region_picker_state(RegionIntent::Record, Some(Rect::new(160, 90, 640, 360)));
}

/// Builds a fresh deterministic state for a named scene (used by headless tests).
#[cfg(test)]
#[must_use]
pub fn scene_state(name: &str) -> Option<AppState> {
    let (_, apply) = SCENES.iter().find(|(scene, _)| *scene == name)?;
    let mut state = blank();
    apply(&mut state);
    Some(state)
}

/// Named states for `--scene <name>` snapshots and headless tests. Order is the `--list-scenes`
/// order (screens first, then Home states).
/// A scene setup callback replaces the initial state with a deterministic, named state.
type SceneSetup = fn(&mut AppState);

pub const SCENES: &[(&str, SceneSetup)] = &[
    ("home", scene_home),
    ("home-recording", scene_home_recording),
    ("home-paused", scene_home_paused),
    ("home-failed", scene_home_failed),
    ("library", scene_library),
    ("library-empty", scene_library_empty),
    ("projects", scene_projects),
    ("settings", scene_settings),
    ("region-picker", scene_region_picker),
    ("region-picker-selected", scene_region_picker_selected),
    ("editor", crate::scenes::scene_editor),
    ("editor-trimmed", crate::scenes::scene_editor_trimmed),
    ("import-preview", crate::scenes::scene_import_preview),
];
