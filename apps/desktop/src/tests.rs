//! Headless UI tests: deterministic, no threads, no sleeps, no real library or data dir.
//!
//! Each test drives the real `AppSpec` through `App::headless_runtime` starting from a named
//! demo scene, clicks real controls by key and asserts on `AppState` plus the accessibility tree.

use rune::{App, Env, Key, KeyEvent, Mods, Runtime};
use rustycorder_app::{AssetKind, EncoderPreference, MicChoice, Quality, RecordingState};

use crate::demo;
use crate::spec;
use crate::state::{AppState, KindFilter, Screen};

/// One frame step (~60 Hz) used as the virtual clock delta between actions.
const DT: f64 = 1.0 / 60.0;

fn env() -> Env {
    Env {
        system_dark: true,
        scale: 1.0,
    }
}

/// Fresh headless runtime seeded with a named demo scene and framed once at t = 0.
fn scene(name: &str) -> Runtime<AppState> {
    let state = demo::scene_state(name).expect("known demo scene");
    let mut rt = App::new(spec())
        .with_state(state)
        .headless_runtime((1120.0, 720.0), env());
    rt.frame(0.0);
    rt
}

/// Debug dump of the accessibility tree (roles, labels, values, states).
fn tree_text(rt: &Runtime<AppState>) -> String {
    format!("{:?}", rt.accessibility_tree())
}

/// Types text one character per frame into the focused field.
fn type_text(rt: &mut Runtime<AppState>, text: &str) {
    for ch in text.chars() {
        rt.key(KeyEvent::from(Key::Text(ch.to_string())));
        rt.frame(DT);
    }
}

#[test]
fn home_scene_renders_capture_actions() {
    let rt = scene("home");
    assert!(rt.find("record-primary").is_some(), "record card");
    assert!(rt.find("screenshot-primary").is_some(), "screenshot card");
    assert!(rt.find("nav-library").is_some(), "sidebar navigation");
    assert!(rt.find("nav-settings").is_some());
    assert!(rt.find("pick-monitor").is_some());
    assert!(rt.find("pick-mic").is_some());
    assert!(rt.state.toasts.is_empty());

    let tree = tree_text(&rt);
    assert!(tree.contains("Record screen"), "a11y names the record card");
    assert!(
        tree.contains("Take screenshot"),
        "a11y names the screenshot card"
    );
    assert!(tree.contains("Library"), "a11y names the sidebar items");
    assert!(
        tree.contains("button") || tree.contains("Button"),
        "main actions expose a button role"
    );
}

#[test]
fn nav_switches_screens() {
    let mut rt = scene("home");

    rt.click("nav-library");
    rt.frame(DT);
    assert_eq!(rt.state.screen, Screen::Library);
    assert!(rt.find("library-title").is_some());
    assert!(rt.find("lib-search").is_some());

    rt.click("nav-settings");
    rt.frame(2.0 * DT);
    assert_eq!(rt.state.screen, Screen::Settings);
    assert!(rt.find("settings-title").is_some());
    assert!(rt.find("enc-nvenc").is_some());

    rt.click("nav-projects");
    rt.frame(3.0 * DT);
    assert_eq!(rt.state.screen, Screen::Projects);
    assert!(rt.find("project-create").is_some());
    assert!(rt.find("project-demo-proj-1").is_some());

    rt.click("nav-home");
    rt.frame(4.0 * DT);
    assert_eq!(rt.state.screen, Screen::Home);
    assert!(rt.find("record-primary").is_some());
}

#[test]
fn ctrl_digit_shortcuts_switch_screens() {
    let mut rt = scene("home");
    rt.key(KeyEvent {
        key: Key::Command('2'),
        mods: Mods::CMD,
    });
    rt.frame(DT);
    assert_eq!(rt.state.screen, Screen::Library);
    rt.key(KeyEvent {
        key: Key::Command('4'),
        mods: Mods::CMD,
    });
    rt.frame(2.0 * DT);
    assert_eq!(rt.state.screen, Screen::Settings);
    rt.key(KeyEvent {
        key: Key::Command('1'),
        mods: Mods::CMD,
    });
    rt.frame(3.0 * DT);
    assert_eq!(rt.state.screen, Screen::Home);
    assert!(rt.find("record-primary").is_some());
}

#[test]
fn demo_recording_flow() {
    let mut rt = scene("home");
    let before = rt.state.library.len();

    rt.click("record-primary");
    rt.frame(DT);
    assert_eq!(rt.state.snapshot.state, RecordingState::Recording);
    assert!(rt.find("rec-pause").is_some());
    assert!(rt.find("rec-stop").is_some());
    assert!(rt.find("rec-cancel").is_some());
    assert!(
        rt.find("record-primary").is_none(),
        "capture cards give way to the recording panel"
    );

    rt.click("rec-pause");
    rt.frame(2.0 * DT);
    assert_eq!(rt.state.snapshot.state, RecordingState::Paused);
    assert!(rt.find("rec-resume").is_some());
    assert!(rt.find("rec-stop").is_some());
    assert!(rt.find("rec-pause").is_none());

    rt.click("rec-resume");
    rt.frame(3.0 * DT);
    assert_eq!(rt.state.snapshot.state, RecordingState::Recording);
    assert!(rt.find("rec-pause").is_some());
    assert!(rt.find("rec-resume").is_none());

    rt.click("rec-stop");
    rt.frame(4.0 * DT);
    assert_eq!(rt.state.snapshot.state, RecordingState::Idle);
    assert_eq!(rt.state.library.len(), before + 1);
    assert_eq!(rt.state.library[0].kind, AssetKind::Recording);
    let toast = rt.state.toasts.last().expect("saved toast");
    assert!(
        toast.message.starts_with("Recording saved: "),
        "unexpected toast: {}",
        toast.message
    );
    assert!(rt.find("record-primary").is_some());
    assert!(rt.find("rec-pause").is_none());
    assert!(rt.find("go-library").is_some(), "last-saved strip appears");
}

#[test]
fn demo_recording_cancel_discards_without_an_asset() {
    let mut rt = scene("home");
    let before = rt.state.library.len();
    rt.click("record-primary");
    rt.frame(DT);
    rt.click("rec-cancel");
    rt.frame(2.0 * DT);
    assert_eq!(rt.state.snapshot.state, RecordingState::Idle);
    assert_eq!(rt.state.library.len(), before);
    assert!(
        rt.state
            .toasts
            .iter()
            .any(|t| t.message == "Recording cancelled")
    );
    assert!(rt.find("record-primary").is_some());
}

#[test]
fn demo_screenshot_adds_asset() {
    let mut rt = scene("home");
    let before = rt.state.library.len();

    rt.click("screenshot-primary");
    rt.frame(DT);
    assert_eq!(rt.state.library.len(), before + 1);
    assert_eq!(rt.state.library[0].kind, AssetKind::Screenshot);
    assert!(rt.state.library[0].name.starts_with("Screenshot "));
    assert!(rt.state.last_saved.is_some());
    assert!(
        rt.state
            .toasts
            .iter()
            .any(|t| t.message == "Screenshot saved")
    );
    assert!(rt.find("go-library").is_some());

    rt.click("go-library");
    rt.frame(2.0 * DT);
    assert_eq!(rt.state.screen, Screen::Library);
    let new_id = rt.state.library[0].id.clone();
    assert!(
        rt.find(&format!("asset-{new_id}")).is_some(),
        "new screenshot is listed first"
    );
}

#[test]
fn library_filter_and_empty_state() {
    let mut rt = scene("library");
    assert!(rt.find("library-title").is_some());
    assert!(rt.find("asset-demo-rec-1").is_some());
    assert!(rt.find("asset-demo-shot-1").is_some());
    assert_eq!(rt.state.filtered_indices().len(), 6);

    rt.click("lib-kind-screenshot");
    rt.frame(DT);
    assert_eq!(rt.state.filter, KindFilter::Screenshots);
    assert_eq!(rt.state.filtered_indices().len(), 3);
    assert!(rt.find("asset-demo-shot-1").is_some());
    assert!(
        rt.find("asset-demo-rec-1").is_none(),
        "recordings are filtered out"
    );

    rt.click("lib-kind-recording");
    rt.frame(2.0 * DT);
    assert_eq!(rt.state.filter, KindFilter::Recordings);
    assert_eq!(rt.state.filtered_indices().len(), 3);
    assert!(rt.find("asset-demo-rec-2").is_some());
    assert!(rt.find("asset-demo-shot-1").is_none());

    // Fresh runtime for the empty scene: empty state with a way back to Capture.
    let mut empty = scene("library-empty");
    assert!(empty.find("go-home").is_some());
    assert!(tree_text(&empty).contains("No captures yet"));
    assert!(empty.find("lib-refresh").is_some());
    empty.click("go-home");
    empty.frame(DT);
    assert_eq!(empty.state.screen, Screen::Home);
    assert!(empty.find("record-primary").is_some());
}

#[test]
fn library_search_filters_by_name() {
    let mut rt = scene("library");
    rt.click("lib-search");
    rt.frame(DT);
    type_text(&mut rt, "editing");
    assert_eq!(rt.state.search.text, "editing");
    assert_eq!(rt.state.filtered_indices().len(), 1);
    assert!(rt.find("asset-demo-rec-2").is_some());
    assert!(rt.find("asset-demo-rec-1").is_none());
    assert!(rt.find("lib-search-clear").is_some());

    rt.click("lib-search-clear");
    rt.frame(DT);
    assert!(rt.state.search.text.is_empty());
    assert_eq!(rt.state.filtered_indices().len(), 6);
    assert!(rt.find("lib-search-clear").is_none());
}

#[test]
fn demo_delete_asset_moves_to_trash() {
    let mut rt = scene("library");
    rt.click("lib-delete-demo-shot-3");
    rt.frame(DT);
    assert_eq!(rt.state.library.len(), 5);
    assert!(rt.find("asset-demo-shot-3").is_none());
    assert!(
        rt.state
            .toasts
            .iter()
            .any(|t| t.message == "Moved to trash")
    );
}

#[test]
fn failed_state_shows_error() {
    let rt = scene("home-failed");
    assert_eq!(rt.state.snapshot.state, RecordingState::Failed);
    assert!(rt.find("rec-error").is_some());
    let tree = tree_text(&rt);
    assert!(tree.contains("Recording failed"));
    assert!(
        tree.contains("gfxcapture could not open monitor 0"),
        "the failure reason is shown"
    );
    assert!(
        rt.find("record-primary").is_some(),
        "capture stays available after a failure"
    );
    assert!(rt.find("screenshot-primary").is_some());
}

#[test]
fn quick_options_cycle_and_update_state() {
    let mut rt = scene("home");
    assert_eq!(rt.state.defaults.fps, 30);

    rt.click("fps-60");
    rt.frame(DT);
    assert_eq!(rt.state.defaults.fps, 60);

    rt.click("quality-high");
    rt.frame(2.0 * DT);
    assert_eq!(rt.state.defaults.quality, Quality::High);

    assert_eq!(rt.state.selected_monitor, 0);
    rt.click("pick-monitor");
    rt.frame(3.0 * DT);
    assert_eq!(rt.state.selected_monitor, 1);
    rt.click("pick-monitor");
    rt.frame(4.0 * DT);
    assert_eq!(rt.state.selected_monitor, 0);

    assert_eq!(rt.state.defaults.mic, MicChoice::Default);
    rt.click("pick-mic");
    rt.frame(5.0 * DT);
    assert_eq!(
        rt.state.defaults.mic,
        MicChoice::Device("demo-mic-1".to_string())
    );
    rt.click("pick-mic");
    rt.frame(6.0 * DT);
    assert_eq!(rt.state.defaults.mic, MicChoice::None);
}

#[test]
fn settings_toggles_update_state() {
    let mut rt = scene("settings");
    assert!(rt.find("settings-title").is_some());
    assert!(rt.find("active-encoder").is_some());

    rt.click("enc-nvenc");
    rt.frame(DT);
    assert_eq!(rt.state.defaults.encoder, EncoderPreference::Nvenc);

    rt.click("set-quality-high");
    rt.frame(2.0 * DT);
    assert_eq!(rt.state.defaults.quality, Quality::High);

    rt.click("set-fps-60");
    rt.frame(3.0 * DT);
    assert_eq!(rt.state.defaults.fps, 60);

    rt.click("set-cursor");
    rt.frame(4.0 * DT);
    assert!(!rt.state.defaults.cursor);

    assert!(
        rt.state.toasts.is_empty(),
        "demo settings changes stay quiet"
    );
}

#[test]
fn demo_project_create_and_delete() {
    let mut rt = scene("projects");
    let before = rt.state.projects.len();
    assert_eq!(before, 2);
    assert!(rt.find("project-demo-proj-1").is_some());

    rt.click("project-create");
    rt.frame(DT);
    assert_eq!(
        rt.state.projects.len(),
        before,
        "disabled Create does nothing"
    );

    rt.click("project-name-input");
    rt.frame(DT);
    type_text(&mut rt, "Launch teaser");
    assert_eq!(rt.state.project_name.text, "Launch teaser");
    rt.click("project-create");
    rt.frame(DT);
    assert_eq!(rt.state.projects.len(), before + 1);
    let created = rt.state.projects.last().expect("created project");
    assert_eq!(created.name, "Launch teaser");
    assert!(rt.state.project_name.text.is_empty(), "name field resets");
    assert!(
        rt.state
            .toasts
            .iter()
            .any(|t| t.message == "Project created: Launch teaser")
    );

    let id = created.id.clone();
    rt.click(&format!("project-delete-{id}"));
    rt.frame(DT);
    assert_eq!(rt.state.projects.len(), before);
    assert!(rt.find(&format!("project-{id}")).is_none());
    assert!(
        rt.state
            .toasts
            .iter()
            .any(|t| { t.message == "Project deleted; its captures returned to Quick captures" })
    );
}

#[test]
fn recording_scenes_render_panel_timer_and_stats() {
    let recording = scene("home-recording");
    assert_eq!(recording.state.snapshot.state, RecordingState::Recording);
    assert!(recording.find("rec-pause").is_some());
    assert!(recording.find("rec-stop").is_some());
    let tree = tree_text(&recording);
    assert!(tree.contains("00:42"), "panel timer shows elapsed time");
    assert!(tree.contains("h264_amf"), "stats show the encoder");
    assert!(tree.contains("17.5 MB"), "stats show the size");

    let paused = scene("home-paused");
    assert_eq!(paused.state.snapshot.state, RecordingState::Paused);
    assert!(paused.find("rec-resume").is_some());
    assert!(paused.find("rec-pause").is_none());
    let tree = tree_text(&paused);
    assert!(tree.contains("02:07"), "paused timer keeps elapsed time");
    assert!(
        tree.contains("2 dropped"),
        "nonzero dropped frames are shown"
    );
}

#[test]
fn toasts_expire_after_four_seconds() {
    let mut rt = scene("home");
    rt.click("screenshot-primary");
    rt.frame(DT);
    assert_eq!(rt.state.toasts.len(), 1);

    rt.frame(3.5);
    assert_eq!(rt.state.toasts.len(), 1, "still visible before 4 s");

    rt.frame(5.0);
    assert!(
        rt.state.toasts.is_empty(),
        "poll expired the toast after 4 s"
    );
    assert!(rt.find("toasts").is_none());
}
