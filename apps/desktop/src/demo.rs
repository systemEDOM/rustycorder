//! Deterministic demo fixtures and named scenes (`--scene <name>`, `RUSTYCORDER_DEMO=1`).
//!
//! Demo mode never opens `AppService`, never touches SQLite or the filesystem and never reads
//! the real library: every value below is synthetic and fixed so snapshots and tests are
//! reproducible byte for byte. No clocks are consulted.

use rune::TextEdit;
use rustycorder_app::{
    Asset, AssetKind, AudioDevice, MonitorRef, Project, RecordDefaults, RecordingProgress,
    RecordingSnapshot, RecordingState,
};

use crate::state::{AppState, KindFilter, Screen};

/// Fixed synthetic "now" for demo timestamps (never read from the system clock).
pub const DEMO_NOW_MS: i64 = 1_797_000_000_000;

/// Synthetic library root shown on the Settings screen in demo mode.
const DEMO_LIBRARY_ROOT: &str = r"C:\Users\demo\Videos\Rustycorder";
/// Synthetic data folder shown on the Settings screen in demo mode.
const DEMO_DATA_ROOT: &str = r"C:\Users\demo\AppData\Local\Rustycorder";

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
    }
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
];
