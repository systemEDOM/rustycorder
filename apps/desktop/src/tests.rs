//! Headless UI tests: deterministic, no threads, no sleeps, no real library or data dir.
//!
//! Each test drives the real `AppSpec` through `App::headless_runtime` starting from a named
//! demo scene, clicks real controls by key and asserts on `AppState` plus the accessibility tree.

use rune::rune_json::Value;
use rune::{App, Color, Env, Key, KeyEvent, Mods, Phase, Runtime, TextEdit};
use rustycorder_app::{
    AppError, AssetKind, EdlSource, EncoderPreference, ImportDisposition, ImportPlan, ImportReport,
    MicChoice, NormRect, OverlayKind, PlannedAsset, PlannedProject, Quality, RecordingState, Rect,
    ScreenImage, TimeRange, ToastLevel,
};

use crate::bundles::{
    DispositionCounts, backup_export_message, disposition_badge, disposition_counts,
    disposition_label, disposition_summary, import_done_message, plural, project_export_file_name,
    project_export_message, sanitize_stem, short_bundle_id,
};
use crate::demo;
use crate::editor::{
    CAMERA_SIZES, CameraCorner, CropPreset, EditorSession, MAX_ASSET_NAME_CHARS, SaveState,
    TIMELINE_PAD, UNDO_CAP, camera_size_index, camera_size_value, corner_rect, crop_preset_matches,
    even_scaled, export_output_name, full_keep, is_revision_conflict, keep_is_full, kept_ms,
    ms_to_timeline_x, output_dims, rect_close, remove_at, reset_keep, split_at, timeline_x_to_ms,
    trim_end_at, trim_start_at,
};
use crate::region::{
    RegionIntent, RegionPicker, confirm_rect, even_region, fit_size, pointer_to_image,
    rect_from_drag, released_selection,
};
use crate::spec;
use crate::state::{AppState, KindFilter, Screen};
use crate::theme::{Palette, SidebarPalette};
use crate::ui::sidebar::{OMSOFT_LABEL, OMSOFT_URL};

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
    // One combined toast: saved and copied to the clipboard.
    assert!(
        rt.state
            .toasts
            .iter()
            .any(|t| t.message.starts_with("Screenshot saved") && t.message.contains("copied")),
        "expected a saved + copied toast, got {:?}",
        rt.state
            .toasts
            .iter()
            .map(|t| &t.message)
            .collect::<Vec<_>>()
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

    // System audio toggle lives beside the mic picker and flips the default in place.
    assert!(!rt.state.defaults.system_audio);
    rt.click("system-audio");
    rt.frame(7.0 * DT);
    assert!(rt.state.defaults.system_audio);
    rt.click("system-audio");
    rt.frame(8.0 * DT);
    assert!(!rt.state.defaults.system_audio);
    // The toggle changed the displayed record summary, so the card copy reflects the options.
    assert!(
        rt.state.toasts.is_empty(),
        "demo quick options stay quiet (clipboard copy is simulated)"
    );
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

    // Same system-audio default as the Home quick options, toggled from Settings.
    assert!(!rt.state.defaults.system_audio);
    rt.click("set-system-audio");
    rt.frame(5.0 * DT);
    assert!(rt.state.defaults.system_audio);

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

// ----- Region picker, system audio and clipboard toast ----------------------------------------

/// Window-point coordinates of image pixel `(px, py)` inside the fitted picker image.
fn picker_point(rt: &Runtime<AppState>, px: f32, py: f32) -> (f32, f32) {
    let (rect, _) = rt
        .presented("region-image")
        .expect("picker image is on screen");
    let picker = rt.state.picker.as_ref().expect("picker open");
    (
        rect[0] + px / picker.width as f32 * rect[2],
        rect[1] + py / picker.height as f32 * rect[3],
    )
}

/// Drags across the picker image from image pixel `from` to image pixel `to`, rendering a frame
/// between pointer steps like a real pointer stream.
fn drag_picker(rt: &mut Runtime<AppState>, from: (f32, f32), to: (f32, f32)) {
    let (x0, y0) = picker_point(rt, from.0, from.1);
    let (x1, y1) = picker_point(rt, to.0, to.1);
    rt.pointer_move(x0, y0);
    rt.frame(DT);
    rt.pointer_down(x0, y0);
    rt.frame(DT);
    rt.pointer_move((x0 + x1) / 2.0, (y0 + y1) / 2.0);
    rt.frame(DT);
    rt.pointer_move(x1, y1);
    rt.frame(DT);
    rt.pointer_up(x1, y1);
    rt.frame(DT);
}

#[test]
fn region_picker_screenshot_flow() {
    let mut rt = scene("home");
    let before = rt.state.library.len();

    rt.click("screenshot-region");
    rt.frame(DT);
    let picker = rt.state.picker.as_ref().expect("picker opens");
    assert_eq!(picker.intent, RegionIntent::Screenshot);
    assert_eq!((picker.width, picker.height), (1280, 720));
    assert!(
        rt.find("app-root").is_none(),
        "picker takes over the window"
    );
    assert!(rt.find("region-title").is_some());
    assert!(rt.find("region-image").is_some());
    assert!(
        rt.find("region-empty").is_some(),
        "empty state before any drag"
    );
    assert!(rt.find("region-selection").is_none());
    assert!(rt.find("region-confirm").is_some());
    assert!(rt.find("region-cancel").is_some());
    assert_eq!(
        picker.confirm_rect(),
        None,
        "Confirm is disabled without a selection"
    );
    let tree = tree_text(&rt);
    assert!(tree.contains("Select a region"));
    assert!(tree.contains("Drag to select · Enter to confirm · Esc to cancel"));
    assert!(
        tree.contains("Display 1 · 2560×1440"),
        "monitor name in the bar"
    );

    // Confirming without a selection does nothing.
    rt.click("region-confirm");
    rt.frame(DT);
    assert!(rt.state.picker.is_some(), "picker stays open");
    assert_eq!(rt.state.library.len(), before);

    // Drag from image pixel (160, 90) to (801, 451): 641 × 361, exact for screenshots.
    drag_picker(&mut rt, (160.0, 90.0), (801.0, 451.0));
    let picker = rt
        .state
        .picker
        .as_ref()
        .expect("picker stays open after drag");
    assert_eq!(picker.selection, Some(Rect::new(160, 90, 641, 361)));
    assert_eq!(picker.confirm_rect(), Some(Rect::new(160, 90, 641, 361)));
    assert!(rt.find("region-selection").is_some());
    assert!(rt.find("region-size-label").is_some());
    assert!(rt.find("region-empty").is_none());
    assert!(tree_text(&rt).contains("641 × 361 px"));

    rt.click("region-confirm");
    rt.frame(2.0 * DT);
    assert!(rt.state.picker.is_none(), "picker closes on confirm");
    assert_eq!(rt.state.screen, Screen::Home);
    assert!(rt.find("app-root").is_some());
    assert!(rt.find("region-image").is_none());
    assert_eq!(rt.state.library.len(), before + 1);
    let shot = &rt.state.library[0];
    assert_eq!(shot.kind, AssetKind::Screenshot);
    assert_eq!((shot.width, shot.height), (Some(641), Some(361)));
    assert!(shot.name.starts_with("Screenshot "));
    assert_eq!(rt.state.last_saved.as_deref(), Some(shot.name.as_str()));
    assert!(
        rt.state
            .toasts
            .iter()
            .any(|t| t.message == "Screenshot saved · copied to clipboard")
    );

    // Esc cancels with a selection showing: back on Home, nothing captured.
    rt.frame(5.0); // let the toast expire so the stack stays empty for the cancels below
    rt.click("screenshot-region");
    rt.frame(DT);
    drag_picker(&mut rt, (100.0, 80.0), (420.0, 300.0));
    assert!(rt.state.picker.as_ref().unwrap().confirm_rect().is_some());
    rt.key(KeyEvent::from(Key::Escape));
    rt.frame(2.0 * DT);
    assert!(rt.state.picker.is_none(), "Esc closes the picker");
    assert_eq!(rt.state.screen, Screen::Home);
    assert_eq!(rt.state.library.len(), before + 1, "Esc adds no asset");
    assert!(rt.find("record-primary").is_some(), "Home is back");

    // The Cancel button does the same.
    rt.click("screenshot-region");
    rt.frame(DT);
    drag_picker(&mut rt, (100.0, 80.0), (420.0, 300.0));
    rt.click("region-cancel");
    rt.frame(2.0 * DT);
    assert!(rt.state.picker.is_none());
    assert_eq!(rt.state.screen, Screen::Home);
    assert_eq!(rt.state.library.len(), before + 1, "Cancel adds no asset");
    assert!(rt.state.toasts.is_empty(), "cancelling stays quiet");
}

#[test]
fn region_record_starts_recording_with_region() {
    let mut rt = scene("home");
    rt.click("record-region");
    rt.frame(DT);
    let picker = rt.state.picker.as_ref().expect("picker opens");
    assert_eq!(picker.intent, RegionIntent::Record);
    assert!(rt.find("region-empty").is_some());
    assert_eq!(picker.confirm_rect(), None);
    assert!(tree_text(&rt).contains("RECORDING"));

    // 641 × 361 raw selection: recordings round both sides down to even -> 640 × 360.
    drag_picker(&mut rt, (160.0, 90.0), (801.0, 451.0));
    let picker = rt
        .state
        .picker
        .as_ref()
        .expect("picker stays open after drag");
    assert_eq!(picker.selection, Some(Rect::new(160, 90, 641, 361)));
    assert_eq!(picker.display_rect(), Some(Rect::new(160, 90, 640, 360)));
    assert_eq!(picker.confirm_rect(), Some(Rect::new(160, 90, 640, 360)));
    assert!(
        tree_text(&rt).contains("640 × 360 px"),
        "label shows the even region that will be recorded"
    );

    // Enter confirms when the selection is valid.
    rt.key(KeyEvent::from(Key::Enter));
    rt.frame(2.0 * DT);
    assert!(rt.state.picker.is_none(), "Enter closes the picker");
    assert_eq!(rt.state.screen, Screen::Home);
    assert_eq!(rt.state.snapshot.state, RecordingState::Recording);
    let plan = rt
        .state
        .started_plan
        .as_ref()
        .expect("plan stored for the session");
    assert_eq!(plan.region, Some(Rect::new(160, 90, 640, 360)));
    let region = plan.region.expect("region recorded");
    assert_eq!(
        (region.w % 2, region.h % 2),
        (0, 0),
        "recording dims stay even"
    );
    assert_eq!(plan.monitor.id, "\\\\.\\DISPLAY1");
    assert_eq!(plan.fps, rt.state.defaults.fps);
    assert_eq!(plan.encoder, rt.state.defaults.encoder);
    assert_eq!(plan.quality, rt.state.defaults.quality);
    assert_eq!(plan.audio.system, rt.state.defaults.system_audio);

    // The recording panel shows the region pill; the picker is gone.
    assert!(rt.find("rec-card").is_some());
    assert!(rt.find("rec-pause").is_some());
    assert!(rt.find("rec-stop").is_some());
    assert!(rt.find("rec-region").is_some());
    assert!(rt.find("region-image").is_none());
    assert!(tree_text(&rt).contains("640×360 region"));

    // Stopping saves one recording and the region pill leaves with the panel.
    let before = rt.state.library.len();
    rt.click("rec-stop");
    rt.frame(2.0 * DT);
    assert_eq!(rt.state.library.len(), before + 1);
    assert_eq!(rt.state.library[0].kind, AssetKind::Recording);
    assert!(rt.find("record-primary").is_some());
    assert!(rt.find("rec-region").is_none());
}

#[test]
fn region_picker_confirm_rejects_tiny_selection() {
    let mut rt = scene("home");
    let before = rt.state.library.len();
    rt.click("screenshot-region");
    rt.frame(DT);

    // A 2 × 2 px drag is below the 4 px release threshold: no selection, Confirm does nothing.
    drag_picker(&mut rt, (300.0, 200.0), (302.0, 202.0));
    let picker = rt.state.picker.as_ref().expect("picker open");
    assert_eq!(picker.selection, None, "tiny drags count as no selection");
    assert_eq!(picker.confirm_rect(), None);
    assert!(rt.find("region-selection").is_none());
    assert!(rt.find("region-empty").is_some());
    rt.click("region-confirm");
    rt.frame(DT);
    assert!(
        rt.state.picker.is_some(),
        "disabled Confirm leaves the picker open"
    );
    assert_eq!(
        rt.state.library.len(),
        before,
        "no asset from a tiny selection"
    );
    rt.key(KeyEvent::from(Key::Enter));
    rt.frame(DT);
    assert!(
        rt.state.picker.is_some(),
        "Enter without a valid selection does nothing"
    );

    // A valid selection can still be cleared by a later 1-px-wide drag.
    drag_picker(&mut rt, (200.0, 150.0), (520.0, 330.0));
    assert!(rt.state.picker.as_ref().unwrap().confirm_rect().is_some());
    drag_picker(&mut rt, (600.0, 400.0), (601.0, 430.0));
    assert_eq!(rt.state.picker.as_ref().unwrap().confirm_rect(), None);
    assert_eq!(rt.state.picker.as_ref().unwrap().selection, None);
    assert!(rt.find("region-empty").is_some());
    rt.click("region-confirm");
    rt.frame(DT);
    assert!(rt.state.picker.is_some());
    assert_eq!(rt.state.library.len(), before);

    // The same threshold applies to recording intent.
    rt.key(KeyEvent::from(Key::Escape));
    rt.frame(DT);
    rt.click("record-region");
    rt.frame(DT);
    drag_picker(&mut rt, (400.0, 300.0), (403.0, 302.0));
    let picker = rt.state.picker.as_ref().expect("record picker open");
    assert_eq!(picker.selection, None);
    assert_eq!(picker.confirm_rect(), None);
    rt.click("region-confirm");
    rt.frame(DT);
    assert_eq!(
        rt.state.snapshot.state,
        RecordingState::Idle,
        "no recording from a tiny selection"
    );
    assert!(rt.state.picker.is_some());
}

#[test]
fn system_audio_toggle_updates_defaults_and_plan() {
    let mut rt = scene("home");
    assert!(!rt.state.defaults.system_audio, "system audio defaults off");
    let tree = tree_text(&rt);
    assert!(tree.contains("System audio"), "quick option is labelled");
    assert!(tree.contains("Off"), "toggle shows its Off state");

    assert_eq!(rt.state.audio_short(), "default mic");

    rt.click("system-audio");
    rt.frame(DT);
    assert!(rt.state.defaults.system_audio, "toggle flips the default");
    let tree = tree_text(&rt);
    assert!(tree.contains("On"), "toggle shows its On state");
    assert_eq!(
        rt.state.audio_short(),
        "default mic + system audio",
        "record card summary mentions system audio"
    );

    // The recording plan built from the quick options carries the flag (and the mic choice).
    rt.click("record-primary");
    rt.frame(DT);
    assert_eq!(rt.state.snapshot.state, RecordingState::Recording);
    let plan = rt
        .state
        .started_plan
        .as_ref()
        .expect("plan stored for the session");
    assert!(plan.audio.system, "plan records system audio");
    assert_eq!(plan.audio.mic, Some("default".to_string()));
    assert_eq!(plan.region, None, "whole-monitor recording has no region");
    assert!(rt.state.snapshot.system_audio);
    assert!(rt.find("rec-card").is_some());

    rt.click("rec-stop");
    rt.frame(2.0 * DT);
    assert_eq!(rt.state.snapshot.state, RecordingState::Idle);

    // Turning it back off removes it from the next plan.
    rt.click("system-audio");
    rt.frame(3.0 * DT);
    assert!(!rt.state.defaults.system_audio);
    rt.click("record-primary");
    rt.frame(4.0 * DT);
    let plan = rt
        .state
        .started_plan
        .as_ref()
        .expect("plan stored for the session");
    assert!(!plan.audio.system, "system audio off in the next plan");
}

#[test]
fn screenshot_toast_mentions_clipboard_in_demo() {
    let mut rt = scene("home");

    rt.click("screenshot-primary");
    rt.frame(DT);
    let full = rt.state.toasts.last().expect("saved toast").message.clone();
    assert_eq!(full, "Screenshot saved · copied to clipboard");
    assert!(full.contains("copied"));
    assert_eq!(rt.state.toasts.len(), 1, "one combined toast, not two");

    // Region screenshots show the same combined toast and keep the exact crop size.
    rt.frame(5.0); // let the first toast expire so the next one is unambiguous
    assert!(rt.state.toasts.is_empty());
    rt.click("screenshot-region");
    rt.frame(DT);
    drag_picker(&mut rt, (200.0, 100.0), (520.0, 280.0));
    rt.click("region-confirm");
    rt.frame(2.0 * DT);
    assert_eq!(rt.state.toasts.len(), 1, "one combined toast, not two");
    let region = rt.state.toasts.last().expect("saved toast").message.clone();
    assert_eq!(region, "Screenshot saved · copied to clipboard");
    assert!(region.contains("copied"));
    let shot = &rt.state.library[0];
    assert_eq!((shot.width, shot.height), (Some(320), Some(180)));
}

#[test]
fn geometry_fit_letterboxes_and_pillarboxes() {
    // 16:9 frame in the 1120×720 picker stage: height-bound at 1072×576 available -> 1024×576.
    let (w, h) = fit_size(1280, 720, 1072.0, 576.0);
    assert!(
        (w - 1024.0).abs() < 0.01 && (h - 576.0).abs() < 0.01,
        "{w}×{h}"
    );
    // 900×600 window: 852×480 available -> width-bound, letterboxed vertically.
    let (w, h) = fit_size(1280, 720, 852.0, 480.0);
    assert!(
        (w - 852.0).abs() < 0.01 && (h - 479.25).abs() < 0.01,
        "{w}×{h}"
    );
    // Portrait frame in a wide box: pillarboxed, never stretched.
    let (w, h) = fit_size(1080, 1920, 800.0, 600.0);
    assert!(
        (w - 337.5).abs() < 0.01 && (h - 600.0).abs() < 0.01,
        "{w}×{h}"
    );
    assert_eq!(fit_size(0, 720, 100.0, 100.0), (0.0, 0.0));
    assert_eq!(fit_size(1280, 720, 0.0, 100.0), (0.0, 0.0));
    assert_eq!(fit_size(1280, 720, f32::NAN, 100.0), (0.0, 0.0));
}

#[test]
fn geometry_pointer_maps_to_image_pixels() {
    // 1280×720 frame drawn at 1024×576 points: the mapping is linear and exact at the edges.
    assert_eq!(
        pointer_to_image(1280, 720, 1024.0, 576.0, 0.0, 0.0),
        (0.0, 0.0)
    );
    assert_eq!(
        pointer_to_image(1280, 720, 1024.0, 576.0, 1024.0, 576.0),
        (1280.0, 720.0)
    );
    assert_eq!(
        pointer_to_image(1280, 720, 1024.0, 576.0, 512.0, 288.0),
        (640.0, 360.0)
    );
    // Pointer outside the element clamps to the image edges.
    assert_eq!(
        pointer_to_image(1280, 720, 1024.0, 576.0, -80.0, -40.0),
        (0.0, 0.0)
    );
    assert_eq!(
        pointer_to_image(1280, 720, 1024.0, 576.0, 3000.0, 2000.0),
        (1280.0, 720.0)
    );
    // Non-finite and degenerate inputs never panic or yield NaN.
    assert_eq!(
        pointer_to_image(1280, 720, 1024.0, 576.0, f32::NAN, f32::INFINITY),
        (0.0, 0.0)
    );
    assert_eq!(
        pointer_to_image(0, 720, 1024.0, 576.0, 10.0, 10.0),
        (0.0, 0.0)
    );
    assert_eq!(
        pointer_to_image(1280, 720, 0.0, 576.0, 10.0, 10.0),
        (0.0, 0.0)
    );
}

#[test]
fn geometry_drag_normalizes_every_direction_and_clamps() {
    let tl_br = rect_from_drag(1280, 720, (160.0, 90.0), (801.0, 451.0));
    assert_eq!(tl_br, Rect::new(160, 90, 641, 361));
    // All four drag directions produce the same normalized rect.
    assert_eq!(
        rect_from_drag(1280, 720, (801.0, 451.0), (160.0, 90.0)),
        tl_br
    );
    assert_eq!(
        rect_from_drag(1280, 720, (801.0, 90.0), (160.0, 451.0)),
        tl_br
    );
    assert_eq!(
        rect_from_drag(1280, 720, (160.0, 451.0), (801.0, 90.0)),
        tl_br
    );
    // Dragging outside the image clamps to its bounds.
    assert_eq!(
        rect_from_drag(1280, 720, (-40.0, -30.0), (1400.0, 900.0)),
        Rect::new(0, 0, 1280, 720)
    );
    assert_eq!(
        rect_from_drag(1280, 720, (1400.0, 900.0), (-40.0, -30.0)),
        Rect::new(0, 0, 1280, 720)
    );
    // Fractional edges round to the nearest pixel.
    assert_eq!(
        rect_from_drag(1280, 720, (100.4, 49.6), (300.6, 150.2)),
        Rect::new(100, 50, 201, 100)
    );
    // A click without movement spans nothing.
    assert_eq!(
        rect_from_drag(1280, 720, (10.0, 10.0), (10.0, 10.0)),
        Rect::new(10, 10, 0, 0)
    );
    // Non-finite points collapse to the origin instead of producing garbage.
    assert_eq!(
        rect_from_drag(1280, 720, (f32::NAN, f32::NAN), (f32::NAN, f32::NAN)),
        Rect::new(0, 0, 0, 0)
    );
}

#[test]
fn geometry_release_threshold_and_even_rounding() {
    // Release below 4 px in either axis counts as no selection.
    assert_eq!(
        released_selection(1280, 720, (100.0, 100.0), (103.0, 140.0)),
        None
    );
    assert_eq!(
        released_selection(1280, 720, (100.0, 100.0), (140.0, 103.0)),
        None
    );
    assert_eq!(
        released_selection(1280, 720, (100.0, 100.0), (102.0, 102.0)),
        None
    );
    assert_eq!(
        released_selection(1280, 720, (100.0, 100.0), (103.4, 140.0)),
        None,
        "rounds down to 3 px"
    );
    assert_eq!(
        released_selection(1280, 720, (100.0, 100.0), (104.0, 140.0)),
        Some(Rect::new(100, 100, 4, 40))
    );

    // Even rounding for recordings: odd sides round down; anything under 2×2 is rejected.
    assert_eq!(
        even_region(Rect::new(160, 90, 641, 361)),
        Some(Rect::new(160, 90, 640, 360))
    );
    assert_eq!(
        even_region(Rect::new(0, 0, 3, 3)),
        Some(Rect::new(0, 0, 2, 2))
    );
    assert_eq!(
        even_region(Rect::new(0, 0, 2, 2)),
        Some(Rect::new(0, 0, 2, 2))
    );
    assert_eq!(even_region(Rect::new(5, 5, 1, 40)), None);
    assert_eq!(even_region(Rect::new(5, 5, 10, 1)), None);

    // Confirm rules per intent.
    let odd = Rect::new(160, 90, 641, 361);
    assert_eq!(
        confirm_rect(odd, RegionIntent::Screenshot, 1280, 720),
        Some(odd)
    );
    assert_eq!(
        confirm_rect(odd, RegionIntent::Record, 1280, 720),
        Some(Rect::new(160, 90, 640, 360))
    );
    // Screenshots accept any ≥ 2×2 exact; recordings accept odd sizes after rounding down.
    assert_eq!(
        confirm_rect(Rect::new(0, 0, 2, 2), RegionIntent::Screenshot, 1280, 720),
        Some(Rect::new(0, 0, 2, 2))
    );
    assert_eq!(
        confirm_rect(Rect::new(0, 0, 3, 3), RegionIntent::Record, 1280, 720),
        Some(Rect::new(0, 0, 2, 2))
    );
    // Rejections: under 2×2, 1 px sides, negative origin, out of bounds.
    assert_eq!(
        confirm_rect(Rect::new(0, 0, 1, 10), RegionIntent::Screenshot, 1280, 720),
        None
    );
    assert_eq!(
        confirm_rect(Rect::new(0, 0, 1, 10), RegionIntent::Record, 1280, 720),
        None
    );
    assert_eq!(
        confirm_rect(Rect::new(0, 0, 10, 1), RegionIntent::Record, 1280, 720),
        None
    );
    assert_eq!(
        confirm_rect(
            Rect::new(-4, 0, 50, 50),
            RegionIntent::Screenshot,
            1280,
            720
        ),
        None
    );
    assert_eq!(
        confirm_rect(
            Rect::new(1200, 700, 81, 21),
            RegionIntent::Screenshot,
            1280,
            720
        ),
        None
    );
    assert_eq!(
        confirm_rect(
            Rect::new(1279, 0, 2, 10),
            RegionIntent::Screenshot,
            1280,
            720
        ),
        None
    );
    // A region touching the right/bottom edge exactly is valid.
    assert_eq!(
        confirm_rect(
            Rect::new(1180, 610, 100, 110),
            RegionIntent::Screenshot,
            1280,
            720
        ),
        Some(Rect::new(1180, 610, 100, 110))
    );
}

#[test]
fn picker_state_confirm_rules_per_intent() {
    // 4×4 frozen frame: enough to exercise the picker methods without a real capture.
    let tiny_image = || ScreenImage {
        width: 4,
        height: 4,
        rgba: vec![255; 4 * 4 * 4],
    };
    let picked_monitor = demo::demo_monitors().remove(0);

    let mut shot = RegionPicker::new(
        picked_monitor.clone(),
        RegionIntent::Screenshot,
        tiny_image(),
    );
    assert_eq!(shot.confirm_rect(), None, "no selection yet");
    assert_eq!(shot.display_rect(), None);
    shot.selection = Some(Rect::new(0, 0, 3, 3));
    assert_eq!(
        shot.confirm_rect(),
        Some(Rect::new(0, 0, 3, 3)),
        "screenshots crop exact pixels"
    );
    assert_eq!(shot.display_rect(), Some(Rect::new(0, 0, 3, 3)));
    shot.selection = Some(Rect::new(0, 0, 0, 10));
    assert_eq!(shot.confirm_rect(), None, "a zero side is invalid");
    assert_eq!(
        shot.display_rect(),
        None,
        "zero-width selections draw no highlight"
    );
    shot.selection = Some(Rect::new(0, 0, 1, 10));
    assert_eq!(
        shot.confirm_rect(),
        None,
        "a 1-px side is below the 2×2 minimum"
    );

    let mut rec = RegionPicker::new(picked_monitor, RegionIntent::Record, tiny_image());
    rec.selection = Some(Rect::new(1, 1, 3, 3));
    assert_eq!(
        rec.confirm_rect(),
        Some(Rect::new(1, 1, 2, 2)),
        "recordings round odd dims down to even"
    );
    assert_eq!(rec.display_rect(), Some(Rect::new(1, 1, 2, 2)));
    rec.selection = Some(Rect::new(0, 0, 1, 4));
    assert_eq!(
        rec.confirm_rect(),
        None,
        "even rounding to 0 wide is rejected"
    );
    rec.selection = Some(Rect::new(0, 0, 5, 4));
    assert_eq!(rec.confirm_rect(), None, "out of bounds is rejected");
}

#[test]
fn picker_drag_transitions_handle_cancel_and_clear() {
    // Image drawn 1:1 so element points equal image pixels.
    let mut s = demo::region_picker_state(RegionIntent::Screenshot, None);
    let (w, h) = (demo::PICKER_W as f32, demo::PICKER_H as f32);
    s.picker_drag(Phase::Down, 100.0, 80.0, w, h, false);
    s.picker_drag(Phase::Move, 420.0, 300.0, w, h, false);
    assert_eq!(
        s.picker.as_ref().unwrap().selection,
        Some(Rect::new(100, 80, 320, 220)),
        "live preview while dragging"
    );
    s.picker_drag(Phase::Up, 420.0, 300.0, w, h, false);
    assert_eq!(
        s.picker.as_ref().unwrap().confirm_rect(),
        Some(Rect::new(100, 80, 320, 220))
    );

    // A cancelled drag (Esc pressed mid-gesture) restores the previous selection.
    s.picker_drag(Phase::Down, 10.0, 10.0, w, h, false);
    s.picker_drag(Phase::Move, 60.0, 60.0, w, h, false);
    assert_eq!(
        s.picker.as_ref().unwrap().selection,
        Some(Rect::new(10, 10, 50, 50))
    );
    s.picker_drag(Phase::Up, 60.0, 60.0, w, h, true);
    assert_eq!(
        s.picker.as_ref().unwrap().confirm_rect(),
        Some(Rect::new(100, 80, 320, 220)),
        "cancelled drag restores the previous selection"
    );

    // Pointer coordinates outside the element clamp to the image edges.
    s.picker_drag(Phase::Down, -50.0, -50.0, w, h, false);
    s.picker_drag(Phase::Up, w + 400.0, h + 400.0, w, h, false);
    assert_eq!(
        s.picker.as_ref().unwrap().selection,
        Some(Rect::new(0, 0, 1280, 720))
    );

    // A click or tiny drag clears the selection and disables confirm again.
    s.picker_drag(Phase::Down, 300.0, 300.0, w, h, false);
    s.picker_drag(Phase::Up, 300.0, 300.0, w, h, false);
    assert_eq!(s.picker.as_ref().unwrap().selection, None);
    assert_eq!(s.picker.as_ref().unwrap().confirm_rect(), None);
}

// ----- Editor and bundles (M4-01..04, M3-06 UI) ----------------------------------------------

/// True when the element keyed `key` is missing or rendered disabled.
fn is_disabled(rt: &Runtime<AppState>, key: &str) -> bool {
    rt.elements()
        .into_iter()
        .find(|el| el.key.as_deref() == Some(key) && !el.exiting)
        .is_none_or(|el| el.disabled)
}

fn tree_has(rt: &Runtime<AppState>, needle: &str) -> bool {
    tree_text(rt).contains(needle)
}

fn keep(keep: &Runtime<AppState>) -> Vec<TimeRange> {
    keep.state
        .editor
        .as_ref()
        .expect("editor open")
        .edl
        .keep
        .clone()
}

fn range(in_ms: i64, out_ms: i64) -> TimeRange {
    TimeRange { in_ms, out_ms }
}

/// Moves the playhead through the state helper (exact boundary values), refreshes the demo
/// preview and renders a frame.
fn set_playhead(rt: &mut Runtime<AppState>, ms: u64) {
    rt.state
        .editor
        .as_mut()
        .expect("editor open")
        .set_playhead(ms, 0);
    rt.state.refresh_demo_preview();
    rt.invalidate();
    rt.frame(DT);
}

/// Clicks the editor timeline at `fraction` of its width (0.5 maps to exact mid-duration
/// because the time axis is inset symmetrically).
fn click_timeline(rt: &mut Runtime<AppState>, fraction: f32) {
    let (rect, _) = rt.presented("ed-timeline").expect("timeline on screen");
    let x = rect[0] + rect[2] * fraction;
    let y = rect[1] + rect[3] * 0.5;
    rt.pointer_move(x, y);
    rt.frame(DT);
    rt.pointer_down(x, y);
    rt.frame(DT);
    rt.pointer_up(x, y);
    rt.frame(DT);
}

#[test]
fn library_edit_button_only_on_recordings() {
    let mut rt = scene("library");
    assert!(rt.find("lib-edit-demo-rec-1").is_some());
    assert!(rt.find("lib-edit-demo-rec-2").is_some());
    assert!(rt.find("lib-edit-demo-rec-3").is_some());
    assert!(
        rt.find("lib-edit-demo-shot-1").is_none(),
        "screenshots have no Edit action"
    );
    assert!(rt.find("lib-edit-demo-shot-2").is_none());
    assert!(rt.find("lib-edit-demo-shot-3").is_none());

    rt.click("lib-edit-demo-rec-2");
    rt.frame(DT);
    assert_eq!(rt.state.screen, Screen::Editor);
    let ed = rt.state.editor.as_ref().expect("editor session");
    assert_eq!(ed.asset_id, "demo-rec-2");
    assert_eq!(ed.asset_name, "Editing tips for the docs");
    assert!(
        ed.has_camera,
        "the showcase demo recording has a camera track"
    );
    assert_eq!(ed.audio_tracks, 1);
    assert_eq!(ed.source.duration_ms, 45_000);
    assert!(rt.find("editor-title").is_some());
    assert!(rt.find("ed-timeline").is_some());
    assert!(rt.find("ed-export").is_some());
    assert!(
        rt.find("app-root").is_none(),
        "the editor takes the full window (no sidebar)"
    );
    let tree = tree_text(&rt);
    assert!(
        tree.contains("Editing tips for the docs"),
        "asset name is shown in the header"
    );
    assert!(
        tree.contains("Output: 45.0 s · 1920×1080 → 1920×1080 · 30 fps · H.264 + AAC"),
        "summary reflects the untouched clip"
    );
    assert!(
        tree.contains("00:00.0 / 00:45.0"),
        "playhead / duration readout"
    );
    assert!(tree.contains("All changes saved"), "fresh editor is clean");
}

#[test]
fn editor_timeline_ops_and_undo_redo() {
    let mut rt = scene("editor");
    assert_eq!(keep(&rt), vec![range(0, 45_000)]);
    assert_eq!(rt.state.editor.as_ref().unwrap().playhead_ms, 12_300);

    // Pointer scrub: clicking the timeline centre lands exactly on mid-duration (22.5 s).
    click_timeline(&mut rt, 0.5);
    assert_eq!(rt.state.editor.as_ref().unwrap().playhead_ms, 22_500);
    assert!(tree_has(&rt, "00:22.5 / 00:45.0"));

    // Dragging across the timeline moves the playhead while the pointer is held.
    let (rect, _) = rt.presented("ed-timeline").expect("timeline on screen");
    let y = rect[1] + rect[3] * 0.5;
    rt.pointer_move(rect[0] + rect[2] * 0.25, y);
    rt.frame(DT);
    rt.pointer_down(rect[0] + rect[2] * 0.25, y);
    rt.frame(DT);
    rt.pointer_move(rect[0] + rect[2] * 0.70, y);
    rt.frame(2.0 * DT);
    let dragged = rt.state.editor.as_ref().unwrap().playhead_ms;
    assert!(
        (22_500..45_000).contains(&dragged),
        "drag scrubbed to {dragged}"
    );
    rt.pointer_up(rect[0] + rect[2] * 0.70, y);
    rt.frame(3.0 * DT);

    // Split at the exact middle, then undo / redo.
    set_playhead(&mut rt, 22_500);
    assert!(!is_disabled(&rt, "ed-split"));
    rt.click("ed-split");
    rt.frame(4.0 * DT);
    assert_eq!(keep(&rt), vec![range(0, 22_500), range(22_500, 45_000)]);
    rt.click("ed-undo");
    rt.frame(5.0 * DT);
    assert_eq!(keep(&rt), vec![range(0, 45_000)]);
    rt.click("ed-redo");
    rt.frame(6.0 * DT);
    assert_eq!(keep(&rt).len(), 2);

    // Strictly inside the second half: trim start drops the first half.
    set_playhead(&mut rt, 30_000);
    assert!(!is_disabled(&rt, "ed-trim-start"));
    rt.click("ed-trim-start");
    rt.frame(7.0 * DT);
    assert_eq!(keep(&rt), vec![range(30_000, 45_000)]);
    assert!(tree_has(
        &rt,
        "Output: 15.0 s · 1920×1080 → 1920×1080 · 30 fps · H.264 + AAC"
    ));
    assert!(
        is_disabled(&rt, "ed-trim-start"),
        "nothing kept before the playhead"
    );
    assert!(
        is_disabled(&rt, "ed-trim-end"),
        "nothing kept after the playhead"
    );
    assert!(
        is_disabled(&rt, "ed-remove"),
        "removing the only interval would empty keep"
    );
    rt.click("ed-remove");
    rt.frame(DT);
    assert_eq!(keep(&rt).len(), 1, "disabled Remove does nothing");

    // Trim end at 37.5 s keeps [30 s, 37.5 s].
    set_playhead(&mut rt, 37_500);
    assert!(!is_disabled(&rt, "ed-trim-end"));
    rt.click("ed-trim-end");
    rt.frame(8.0 * DT);
    assert_eq!(keep(&rt), vec![range(30_000, 37_500)]);
    assert!(tree_has(
        &rt,
        "Output: 7.5 s · 1920×1080 → 1920×1080 · 30 fps · H.264 + AAC"
    ));
    assert!(is_disabled(&rt, "ed-trim-end"));
    assert!(
        is_disabled(&rt, "ed-remove"),
        "single interval: remove would empty keep"
    );

    // Reset restores the whole clip and disables itself.
    assert!(!is_disabled(&rt, "ed-reset"));
    rt.click("ed-reset");
    rt.frame(9.0 * DT);
    assert_eq!(keep(&rt), vec![range(0, 45_000)]);
    assert!(is_disabled(&rt, "ed-reset"));
    assert!(tree_has(
        &rt,
        "Output: 45.0 s · 1920×1080 → 1920×1080 · 30 fps · H.264 + AAC"
    ));

    // Split at 30 s, then remove the interval under the playhead (the second half).
    set_playhead(&mut rt, 30_000);
    rt.click("ed-split");
    rt.frame(10.0 * DT);
    assert_eq!(keep(&rt).len(), 2);
    assert!(!is_disabled(&rt, "ed-remove"));
    rt.click("ed-remove");
    rt.frame(11.0 * DT);
    assert_eq!(keep(&rt), vec![range(0, 30_000)]);
    assert!(tree_has(&rt, "Output: 30.0 s"));

    // Boundaries on the full clip: 0 and the very end.
    rt.click("ed-reset");
    rt.frame(12.0 * DT);
    set_playhead(&mut rt, 0);
    assert!(is_disabled(&rt, "ed-split"));
    assert!(is_disabled(&rt, "ed-trim-start"));
    assert!(
        is_disabled(&rt, "ed-trim-end"),
        "trimming at 0 keeps nothing"
    );
    assert!(is_disabled(&rt, "ed-remove"));
    set_playhead(&mut rt, 45_000);
    assert!(is_disabled(&rt, "ed-split"));
    assert!(
        is_disabled(&rt, "ed-trim-end"),
        "nothing kept after the end"
    );
    assert!(
        is_disabled(&rt, "ed-trim-start"),
        "trimming at the end keeps nothing"
    );
    assert!(
        is_disabled(&rt, "ed-remove"),
        "the playhead sits on the end boundary"
    );

    // Editor keyboard shortcuts (docs/ux-spec.md §6): S splits, Delete removes, Ctrl+Z/Ctrl+Y
    // undo/redo and Esc leaves the editor (saving the edit in live mode).
    let mut keys = scene("editor");
    set_playhead(&mut keys, 22_500);
    keys.key(KeyEvent::from(Key::Text("s".to_string())));
    keys.frame(DT);
    assert_eq!(keep(&keys).len(), 2, "S splits at the playhead");
    keys.key(KeyEvent {
        key: Key::Command('z'),
        mods: Mods::CMD,
    });
    keys.frame(2.0 * DT);
    assert_eq!(keep(&keys).len(), 1, "Ctrl+Z undoes");
    keys.key(KeyEvent {
        key: Key::Command('y'),
        mods: Mods::CMD,
    });
    keys.frame(3.0 * DT);
    assert_eq!(keep(&keys).len(), 2, "Ctrl+Y redoes");
    keys.key(KeyEvent::from(Key::Delete));
    keys.frame(4.0 * DT);
    assert_eq!(
        keep(&keys),
        vec![range(0, 22_500)],
        "Delete removes the interval at the playhead"
    );
    keys.key(KeyEvent::from(Key::Escape));
    keys.frame(5.0 * DT);
    assert_eq!(keys.state.screen, Screen::Library, "Esc leaves the editor");
    assert!(keys.state.editor.is_none());
}

#[test]
fn editor_crop_camera_volume_controls() {
    let mut rt = scene("editor");
    assert!(rt.find("ed-card-camera").is_some());
    assert!(tree_has(&rt, "Output frame: 1920×1080"));

    // Crop presets update the EDL, the readouts and the stage guide.
    rt.click("ed-crop-50");
    rt.frame(DT);
    let ed = rt.state.editor.as_ref().unwrap();
    assert_eq!(
        ed.edl.crop,
        Some(NormRect {
            x: 0.25,
            y: 0.25,
            w: 0.5,
            h: 0.5
        })
    );
    assert_eq!(ed.output_dims(), (960, 540));
    assert!(tree_has(
        &rt,
        "Output: 45.0 s · 1920×1080 → 960×540 · 30 fps · H.264 + AAC"
    ));
    assert!(tree_has(&rt, "Output frame: 960×540"));
    assert!(
        rt.find("ed-guide-crop").is_some(),
        "crop guide drawn over the preview"
    );
    rt.click("ed-crop-80");
    rt.frame(2.0 * DT);
    let ed = rt.state.editor.as_ref().unwrap();
    assert_eq!(
        ed.edl.crop,
        Some(NormRect {
            x: 0.1,
            y: 0.1,
            w: 0.8,
            h: 0.8
        })
    );
    assert_eq!(ed.output_dims(), (1536, 864));
    rt.click("ed-crop-none");
    rt.frame(3.0 * DT);
    let ed = rt.state.editor.as_ref().unwrap();
    assert_eq!(ed.edl.crop, None);
    assert_eq!(ed.output_dims(), (1920, 1080));
    assert!(rt.find("ed-guide-crop").is_none());

    // Camera: picking a corner or size creates a visible overlay; the switch toggles it.
    assert!(rt.state.editor.as_ref().unwrap().camera_overlay().is_none());
    assert!(rt.find("ed-guide-camera").is_none());
    rt.click("ed-cam-tl");
    rt.frame(4.0 * DT);
    let ed = rt.state.editor.as_ref().unwrap();
    let overlay = ed.camera_overlay().expect("camera overlay created").clone();
    assert_eq!(overlay.kind, OverlayKind::Camera);
    assert_eq!(overlay.file, "work/cam.mkv");
    assert!(overlay.visible);
    assert!(rect_close(
        overlay.rect,
        corner_rect(CameraCorner::TopLeft, 0.25)
    ));
    assert!(
        rt.find("ed-guide-camera").is_some(),
        "visible camera guide on stage"
    );
    rt.click("ed-cam-s");
    rt.frame(5.0 * DT);
    let ed = rt.state.editor.as_ref().unwrap();
    assert!(rect_close(
        ed.camera_overlay().unwrap().rect,
        corner_rect(CameraCorner::TopLeft, 0.15)
    ));
    assert!(ed.camera_overlay().unwrap().visible);
    rt.click("ed-cam-br");
    rt.frame(6.0 * DT);
    assert!(rect_close(
        rt.state
            .editor
            .as_ref()
            .unwrap()
            .camera_overlay()
            .unwrap()
            .rect,
        corner_rect(CameraCorner::BottomRight, 0.15)
    ));
    rt.click("ed-cam-l");
    rt.frame(7.0 * DT);
    assert!(rect_close(
        rt.state
            .editor
            .as_ref()
            .unwrap()
            .camera_overlay()
            .unwrap()
            .rect,
        corner_rect(CameraCorner::BottomRight, 0.35)
    ));
    // Toggling off keeps the entry (hidden) and removes the stage guide.
    rt.click("ed-cam-visible");
    rt.frame(8.0 * DT);
    let ed = rt.state.editor.as_ref().unwrap();
    assert_eq!(ed.edl.overlays.len(), 1);
    assert!(!ed.camera_overlay().unwrap().visible);
    assert!(!ed.camera_active());
    assert!(rt.find("ed-guide-camera").is_none());
    // Toggling on again keeps the corner and size choices.
    rt.click("ed-cam-visible");
    rt.frame(9.0 * DT);
    let ed = rt.state.editor.as_ref().unwrap();
    assert!(ed.camera_active());
    assert!(rect_close(
        ed.camera_overlay().unwrap().rect,
        corner_rect(CameraCorner::BottomRight, 0.35)
    ));
    assert!(rt.find("ed-guide-camera").is_some());

    // Audio: mic presets; single-track recordings show the note and no system row.
    assert!(tree_has(&rt, "1 audio track (microphone)"));
    assert!(rt.find("ed-vol-sys-50").is_none());
    rt.click("ed-vol-mic-50");
    rt.frame(10.0 * DT);
    assert_eq!(rt.state.editor.as_ref().unwrap().edl.volume.mic, 0.5);
    rt.click("ed-vol-mic-0");
    rt.frame(11.0 * DT);
    assert_eq!(rt.state.editor.as_ref().unwrap().edl.volume.mic, 0.0);
    rt.click("ed-vol-mic-100");
    rt.frame(12.0 * DT);
    assert_eq!(rt.state.editor.as_ref().unwrap().edl.volume.mic, 1.0);

    // With two audio tracks the system row appears with its own keys.
    rt.state.editor.as_mut().unwrap().audio_tracks = 2;
    rt.invalidate();
    rt.frame(13.0 * DT);
    assert!(rt.find("ed-vol-sys-50").is_some());
    assert!(rt.find("ed-audio-note").is_none());
    rt.click("ed-vol-sys-25");
    rt.frame(14.0 * DT);
    let ed = rt.state.editor.as_ref().unwrap();
    assert_eq!(ed.edl.volume.system, 0.25);
    assert_eq!(ed.edl.volume.mic, 1.0);

    // Camera-less recording: muted note, no camera controls at all.
    let mut plain = scene("library");
    plain.click("lib-edit-demo-rec-1");
    plain.frame(DT);
    assert_eq!(plain.state.screen, Screen::Editor);
    let ed = plain.state.editor.as_ref().expect("editor open");
    assert_eq!(ed.asset_id, "demo-rec-1");
    assert!(!ed.has_camera);
    assert!(plain.find("ed-cam-note").is_some());
    assert!(tree_has(&plain, "No camera track in this recording"));
    assert!(plain.find("ed-cam-visible").is_none());
    assert!(plain.find("ed-cam-tl").is_none());
    assert!(plain.find("ed-cam-s").is_none());
}

#[test]
fn editor_export_in_demo_adds_cropped_asset() {
    let mut rt = scene("library");
    let before = rt.state.library.len();
    rt.click("lib-edit-demo-rec-2");
    rt.frame(DT);
    rt.click("ed-crop-50");
    rt.frame(2.0 * DT);
    let kept = rt.state.editor.as_ref().unwrap().kept_ms();
    assert_eq!(kept, 45_000);
    rt.click("ed-export");
    rt.frame(3.0 * DT);

    assert_eq!(
        rt.state.library.len(),
        before + 1,
        "export adds one library asset"
    );
    let exported = &rt.state.library[0];
    assert_eq!(exported.name, "Editing tips for the docs (edited)");
    assert_eq!(exported.kind, AssetKind::Recording);
    assert_eq!((exported.width, exported.height), (Some(960), Some(540)));
    assert_eq!(exported.duration_ms, Some(kept));
    assert_eq!(exported.acodec.as_deref(), Some("aac"));
    assert_eq!(
        exported.project_id.as_deref(),
        Some("demo-proj-2"),
        "the export inherits the source project"
    );
    let toast = rt.state.toasts.last().expect("export toast");
    assert_eq!(toast.level, ToastLevel::Success);
    assert_eq!(
        toast.message,
        "Exported \"Editing tips for the docs (edited)\""
    );
    // Stays in the editor with the edits intact and a success strip.
    assert_eq!(rt.state.screen, Screen::Editor);
    assert!(rt.find("ed-export-done").is_some());
    assert!(rt.find("ed-open-library").is_some());
    let ed = rt.state.editor.as_ref().unwrap();
    assert!(ed.last_export.is_some());
    assert_eq!(
        ed.edl.crop,
        Some(NormRect {
            x: 0.25,
            y: 0.25,
            w: 0.5,
            h: 0.5
        })
    );
    assert!(!ed.dirty(), "the demo export records the edit as saved");
    assert_eq!(ed.save_state(), SaveState::Saved);
    assert!(tree_has(&rt, "Exported"));

    // Custom output name and a trimmed clip: duration follows kept_ms.
    rt.click("ed-name");
    rt.frame(4.0 * DT);
    type_text(&mut rt, "Cut clip");
    assert_eq!(rt.state.editor.as_ref().unwrap().name.text, "Cut clip");
    set_playhead(&mut rt, 30_000);
    rt.click("ed-trim-end");
    rt.frame(5.0 * DT);
    let kept_trimmed = rt.state.editor.as_ref().unwrap().kept_ms();
    assert_eq!(kept_trimmed, 30_000);
    rt.click("ed-export");
    rt.frame(6.0 * DT);
    assert_eq!(rt.state.library.len(), before + 2);
    assert_eq!(rt.state.library[0].name, "Cut clip");
    assert_eq!(rt.state.library[0].duration_ms, Some(30_000));
    assert_eq!(
        (rt.state.library[0].width, rt.state.library[0].height),
        (Some(960), Some(540))
    );
    assert_eq!(
        rt.state.toasts.last().unwrap().message,
        "Exported \"Cut clip\""
    );

    // Leaving via the strip returns to the Library, which lists the export first.
    rt.click("ed-open-library");
    rt.frame(7.0 * DT);
    assert_eq!(rt.state.screen, Screen::Library);
    assert!(rt.state.editor.is_none());
    assert!(rt.find("editor-title").is_none());
    assert!(rt.find("library-title").is_some());
    let new_id = rt.state.library[0].id.clone();
    assert!(rt.find(&format!("asset-{new_id}")).is_some());
    assert!(rt.find("lib-edit-demo-rec-1").is_some());
}

#[test]
fn editor_undo_redo_buttons_disabled_state() {
    let mut rt = scene("editor");
    assert!(
        is_disabled(&rt, "ed-undo"),
        "fresh editor has nothing to undo"
    );
    assert!(is_disabled(&rt, "ed-redo"));
    assert!(tree_has(&rt, "All changes saved"));

    // Clicking disabled Undo does nothing.
    let mut fresh = scene("editor");
    fresh.click("ed-undo");
    fresh.frame(DT);
    assert_eq!(fresh.state.editor.as_ref().unwrap().edl.crop, None);

    rt.click("ed-crop-50");
    rt.frame(DT);
    assert!(!is_disabled(&rt, "ed-undo"), "an edit enables Undo");
    assert!(is_disabled(&rt, "ed-redo"));
    assert!(tree_has(&rt, "Unsaved changes"));
    assert_eq!(
        rt.state.editor.as_ref().unwrap().save_state(),
        SaveState::Dirty
    );

    rt.click("ed-undo");
    rt.frame(2.0 * DT);
    let ed = rt.state.editor.as_ref().unwrap();
    assert_eq!(ed.edl.crop, None);
    assert!(ed.undo.is_empty());
    assert!(ed.can_redo());
    assert!(is_disabled(&rt, "ed-undo"));
    assert!(!is_disabled(&rt, "ed-redo"));
    assert!(
        tree_has(&rt, "All changes saved"),
        "undo back to the saved edit is clean"
    );

    rt.click("ed-redo");
    rt.frame(3.0 * DT);
    let ed = rt.state.editor.as_ref().unwrap();
    assert_eq!(
        ed.edl.crop,
        Some(NormRect {
            x: 0.25,
            y: 0.25,
            w: 0.5,
            h: 0.5
        })
    );
    assert!(is_disabled(&rt, "ed-redo"));
    assert!(!is_disabled(&rt, "ed-undo"));
    assert!(tree_has(&rt, "Unsaved changes"));
}

#[test]
fn bundle_import_preview_cancel_and_confirm() {
    let mut rt = scene("projects");
    assert_eq!(rt.state.projects.len(), 2);
    assert_eq!(rt.state.library.len(), 6);
    assert!(rt.find("bundle-import").is_some());
    assert!(rt.find("bundle-export-library").is_some());
    assert!(rt.find("project-export-demo-proj-1").is_some());
    assert!(rt.find("import-panel").is_none());

    // Import bundle opens the synthetic preview: counts, projects, assets, edits, warnings.
    rt.click("bundle-import");
    rt.frame(DT);
    assert!(rt.state.import_flow.is_some());
    assert!(rt.find("import-panel").is_some());
    let tree = tree_text(&rt);
    assert!(tree.contains("Import bundle"));
    assert!(
        tree.contains("bundle 0193b7c2 · project · app 0.1.0 · exported 2026-12-25T18:03:22Z"),
        "meta line names bundle, scope, app and export time"
    );
    assert!(tree.contains("New: 2"));
    assert!(tree.contains("Already present: 1"));
    assert!(tree.contains("Conflicts renamed: 1"));
    assert!(tree.contains("Edits: 1 · Presets: 0"));
    assert!(tree.contains("Imported demo project"));
    assert!(tree.contains("Onboarding walkthrough (cut)"));
    assert!(tree.contains("1 asset already in the library will be skipped"));
    assert!(rt.find("import-confirm").is_some());
    assert!(rt.find("import-cancel").is_some());

    // Cancel closes the preview without touching projects or the library.
    rt.click("import-cancel");
    rt.frame(2.0 * DT);
    assert!(rt.state.import_flow.is_none());
    assert!(rt.find("import-panel").is_none());
    assert_eq!(rt.state.projects.len(), 2);
    assert_eq!(rt.state.library.len(), 6);
    assert!(rt.state.toasts.is_empty(), "cancelling stays quiet");

    // Esc also cancels the preview.
    rt.click("bundle-import");
    rt.frame(3.0 * DT);
    assert!(rt.find("import-panel").is_some());
    rt.key(KeyEvent::from(Key::Escape));
    rt.frame(4.0 * DT);
    assert!(rt.state.import_flow.is_none());
    assert!(rt.find("import-panel").is_none());

    // Confirm adds the planned project and its New assets.
    rt.click("bundle-import");
    rt.frame(5.0 * DT);
    let before_library = rt.state.library.len();
    rt.click("import-confirm");
    rt.frame(6.0 * DT);
    assert!(rt.state.import_flow.is_none());
    assert!(rt.find("import-panel").is_none());
    assert_eq!(rt.state.projects.len(), 3);
    let created = rt.state.projects.last().expect("imported project").clone();
    assert_eq!(created.name, "Imported demo project");
    assert_eq!(
        rt.state.library.len(),
        before_library + 2,
        "library grows by the New assets"
    );
    let imported: Vec<_> = rt
        .state
        .library
        .iter()
        .filter(|asset| asset.project_id.as_deref() == Some(created.id.as_str()))
        .collect();
    assert_eq!(imported.len(), 2);
    assert!(imported.iter().any(|asset| {
        asset.kind == AssetKind::Recording && asset.name == "Onboarding walkthrough (cut)"
    }));
    assert!(
        imported
            .iter()
            .any(|asset| { asset.kind == AssetKind::Screenshot && asset.name == "Settings panel" })
    );
    let toast = rt.state.toasts.last().expect("import toast");
    assert_eq!(toast.level, ToastLevel::Success);
    assert_eq!(
        toast.message,
        "Imported: 1 project, 2 assets added, 1 duplicate skipped"
    );

    // The imported project row offers its own export action (demo toast, no dialog).
    let project_key = format!("project-{}", created.id);
    assert!(rt.find(&project_key).is_some());
    rt.click(&format!("project-export-{}", created.id));
    rt.frame(7.0 * DT);
    let toast = rt.state.toasts.last().expect("project export toast");
    assert_eq!(toast.level, ToastLevel::Success);
    assert_eq!(
        toast.message,
        "Exported Imported demo project: 2 assets, 0 edits → Imported demo project.rcproj"
    );

    // Header backup export.
    rt.click("bundle-export-library");
    rt.frame(8.0 * DT);
    let toast = rt.state.toasts.last().expect("backup toast");
    assert_eq!(toast.level, ToastLevel::Success);
    assert_eq!(
        toast.message,
        "Backup exported: 8 assets → rustycorder-library.rcproj"
    );

    // Fixture projects export with their own asset count.
    rt.click("project-export-demo-proj-1");
    rt.frame(9.0 * DT);
    let toast = rt
        .state
        .toasts
        .last()
        .expect("fixture project export toast");
    assert_eq!(
        toast.message,
        "Exported Client onboarding walkthrough: 1 asset, 0 edits → Client onboarding walkthrough.rcproj"
    );
    assert!(rt.state.import_flow.is_none());
}

#[test]
fn pure_keep_ops_handle_boundaries_and_gaps() {
    let full = full_keep(45_000);
    assert_eq!(full, vec![range(0, 45_000)]);
    assert_eq!(kept_ms(&full), 45_000);
    assert!(keep_is_full(&full, 45_000));
    assert_eq!(kept_ms(&[]), 0);
    assert_eq!(
        kept_ms(&[range(10, 40), range(100, 50)]),
        30,
        "negative ranges count as zero"
    );

    // Split: strictly inside an interval only.
    assert_eq!(split_at(&full, 0), None);
    assert_eq!(split_at(&full, 45_000), None);
    assert_eq!(
        split_at(&full, 10_000),
        Some(vec![range(0, 10_000), range(10_000, 45_000)])
    );
    let two = vec![range(0, 10_000), range(20_000, 45_000)];
    assert_eq!(
        split_at(&two, 10_000),
        None,
        "boundary of the first interval"
    );
    assert_eq!(split_at(&two, 15_000), None, "inside the removed gap");
    assert_eq!(
        split_at(&two, 20_000),
        None,
        "boundary of the second interval"
    );
    assert_eq!(
        split_at(&two, 30_000),
        Some(vec![
            range(0, 10_000),
            range(20_000, 30_000),
            range(30_000, 45_000)
        ])
    );
    assert_eq!(kept_ms(&two), 35_000);

    // Trim start: drops everything before the playhead.
    assert_eq!(trim_start_at(&full, 0), None, "nothing before 0");
    assert_eq!(trim_start_at(&full, 45_000), None, "nothing would remain");
    assert_eq!(
        trim_start_at(&full, 12_000),
        Some(vec![range(12_000, 45_000)])
    );
    assert_eq!(
        trim_start_at(&two, 5_000),
        Some(vec![range(5_000, 10_000), range(20_000, 45_000)])
    );
    assert_eq!(
        trim_start_at(&two, 10_000),
        Some(vec![range(20_000, 45_000)]),
        "at the first out drops it"
    );
    assert_eq!(
        trim_start_at(&two, 15_000),
        Some(vec![range(20_000, 45_000)]),
        "in the gap drops earlier intervals"
    );
    assert_eq!(
        trim_start_at(&two, 20_000),
        Some(vec![range(20_000, 45_000)]),
        "at the second in drops earlier intervals only"
    );
    assert_eq!(
        trim_start_at(&two, 30_000),
        Some(vec![range(30_000, 45_000)])
    );

    // Trim end: mirrors trim start.
    assert_eq!(trim_end_at(&full, 0), None);
    assert_eq!(trim_end_at(&full, 45_000), None);
    assert_eq!(trim_end_at(&full, 12_000), Some(vec![range(0, 12_000)]));
    assert_eq!(trim_end_at(&two, 45_000), None);
    assert_eq!(
        trim_end_at(&two, 40_000),
        Some(vec![range(0, 10_000), range(20_000, 40_000)])
    );
    assert_eq!(
        trim_end_at(&two, 20_000),
        Some(vec![range(0, 10_000)]),
        "at the second in drops later intervals"
    );
    assert_eq!(
        trim_end_at(&two, 15_000),
        Some(vec![range(0, 10_000)]),
        "in the gap drops later intervals"
    );
    assert_eq!(
        trim_end_at(&two, 10_000),
        Some(vec![range(0, 10_000)]),
        "at the first out keeps earlier intervals unchanged"
    );
    assert_eq!(trim_end_at(&two, 5_000), Some(vec![range(0, 5_000)]));

    // Remove: half-open interval containing the playhead, never empties keep.
    assert_eq!(
        remove_at(&full, 0),
        None,
        "the only interval would be removed"
    );
    assert_eq!(remove_at(&two, 15_000), None, "playhead in the gap");
    assert_eq!(
        remove_at(&two, 10_000),
        None,
        "out boundary belongs to no interval"
    );
    assert_eq!(
        remove_at(&two, 45_000),
        None,
        "playhead at the end boundary"
    );
    assert_eq!(remove_at(&two, 0), Some(vec![range(20_000, 45_000)]));
    assert_eq!(remove_at(&two, 9_999), Some(vec![range(20_000, 45_000)]));
    assert_eq!(remove_at(&two, 20_000), Some(vec![range(0, 10_000)]));
    assert_eq!(remove_at(&two, 30_000), Some(vec![range(0, 10_000)]));
    assert_eq!(remove_at(&two, 44_999), Some(vec![range(0, 10_000)]));
    // Touching pieces from a split are removable one at a time.
    let pieces = split_at(&full, 20_000).expect("split inside");
    assert_eq!(remove_at(&pieces, 20_000), Some(vec![range(0, 20_000)]));
    assert_eq!(
        remove_at(&pieces, 19_999),
        Some(vec![range(20_000, 45_000)])
    );

    // Reset only when the keep list is not already the whole clip.
    assert_eq!(reset_keep(&full, 45_000), None);
    assert_eq!(reset_keep(&two, 45_000), Some(full.clone()));
    assert!(keep_is_full(&full, 45_000));
    assert!(!keep_is_full(&two, 45_000));
    assert!(!keep_is_full(&pieces, 45_000));
}

#[test]
fn pure_editor_presets_geometry_and_timeline_mapping() {
    // Crop presets.
    assert_eq!(CropPreset::None.rect(), None);
    assert_eq!(
        CropPreset::Center80.rect(),
        Some(NormRect {
            x: 0.1,
            y: 0.1,
            w: 0.8,
            h: 0.8
        })
    );
    assert_eq!(
        CropPreset::Center50.rect(),
        Some(NormRect {
            x: 0.25,
            y: 0.25,
            w: 0.5,
            h: 0.5
        })
    );
    assert!(crop_preset_matches(None, CropPreset::None));
    assert!(
        crop_preset_matches(Some(NormRect::full()), CropPreset::None),
        "a full-frame crop counts as None"
    );
    assert!(crop_preset_matches(
        Some(NormRect {
            x: 0.25,
            y: 0.25,
            w: 0.5,
            h: 0.5
        }),
        CropPreset::Center50
    ));
    assert!(!crop_preset_matches(
        Some(NormRect {
            x: 0.25,
            y: 0.25,
            w: 0.5,
            h: 0.5
        }),
        CropPreset::Center80
    ));
    assert!(!crop_preset_matches(None, CropPreset::Center80));
    assert_eq!(
        [
            CropPreset::None.key(),
            CropPreset::Center80.key(),
            CropPreset::Center50.key()
        ],
        ["ed-crop-none", "ed-crop-80", "ed-crop-50"]
    );

    // Camera corner presets stay inside the frame with a 0.02 margin.
    for corner in CameraCorner::ALL {
        for index in 0..CAMERA_SIZES.len() {
            let rect = corner_rect(corner, camera_size_value(index));
            assert!(rect.w >= 0.05 && rect.h >= 0.05, "{corner:?} {rect:?}");
            assert!(
                rect.x >= 0.02 - 1e-9
                    && rect.y >= 0.02 - 1e-9
                    && rect.x + rect.w <= 0.98 + 1e-9
                    && rect.y + rect.h <= 0.98 + 1e-9,
                "{corner:?} {rect:?}"
            );
            assert_eq!(camera_size_index(rect), index);
            assert_eq!(CameraCorner::from_rect(rect), corner);
            match corner {
                CameraCorner::TopLeft => {
                    assert!((rect.x - 0.02).abs() < 1e-9 && (rect.y - 0.02).abs() < 1e-9);
                }
                CameraCorner::TopRight => {
                    assert!((rect.x + rect.w - 0.98).abs() < 1e-9 && (rect.y - 0.02).abs() < 1e-9);
                }
                CameraCorner::BottomLeft => {
                    assert!((rect.x - 0.02).abs() < 1e-9 && (rect.y + rect.h - 0.98).abs() < 1e-9);
                }
                CameraCorner::BottomRight => {
                    assert!(
                        (rect.x + rect.w - 0.98).abs() < 1e-9
                            && (rect.y + rect.h - 0.98).abs() < 1e-9
                    );
                }
            }
        }
    }
    assert!(rect_close(
        corner_rect(CameraCorner::BottomRight, 0.15),
        NormRect {
            x: 0.83,
            y: 0.83,
            w: 0.15,
            h: 0.15
        }
    ));
    assert!(rect_close(
        corner_rect(CameraCorner::TopRight, 0.35),
        NormRect {
            x: 0.63,
            y: 0.02,
            w: 0.35,
            h: 0.35
        }
    ));
    assert!(rect_close(
        corner_rect(CameraCorner::TopLeft, f64::NAN),
        corner_rect(CameraCorner::TopLeft, 0.25)
    ));
    assert_eq!(
        camera_size_index(NormRect {
            x: 0.3,
            y: 0.3,
            w: 0.2,
            h: 0.2
        }),
        1,
        "custom sizes fall back to the default preset"
    );

    // Output dimensions mirror FFmpeg's even truncation.
    let source = EdlSource {
        asset_id: "a".to_string(),
        duration_ms: 45_000,
        width: 1920,
        height: 1080,
        fps: 30.0,
        audio: vec!["mic".to_string()],
        camera: None,
    };
    assert_eq!(output_dims(&source, None), (1920, 1080));
    assert_eq!(output_dims(&source, Some(NormRect::full())), (1920, 1080));
    assert_eq!(
        output_dims(&source, CropPreset::Center50.rect()),
        (960, 540)
    );
    assert_eq!(
        output_dims(&source, CropPreset::Center80.rect()),
        (1536, 864)
    );
    let odd = EdlSource {
        width: 2559,
        height: 1439,
        ..source
    };
    assert_eq!(
        output_dims(
            &odd,
            Some(NormRect {
                x: 0.1,
                y: 0.1,
                w: 0.8,
                h: 0.8
            })
        ),
        (2046, 1150)
    );
    assert_eq!(even_scaled(1920, 0.35), 672);
    assert_eq!(even_scaled(1080, 0.35), 378);
    assert_eq!(even_scaled(1920, 0.15), 288);
    assert_eq!(even_scaled(1920, 0.0), 2, "never below 2 pixels");
    assert_eq!(even_scaled(5, 0.5), 2);
    assert_eq!(even_scaled(10, 0.5), 4);

    // Timeline mapping: padding-aware, clamped, non-finite safe, round-trips at the quarters.
    let width = 552.0_f32;
    for duration in [45_000_u64, 60_000, 1_500] {
        for ms in [0, duration / 4, duration / 2, duration * 3 / 4, duration] {
            let x = ms_to_timeline_x(ms, width, duration);
            assert!(
                x >= TIMELINE_PAD - 1e-3 && x <= width - TIMELINE_PAD + 1e-3,
                "{ms} ms -> {x}"
            );
            assert_eq!(
                timeline_x_to_ms(x, width, duration),
                ms,
                "round trip {ms} ms"
            );
        }
        assert!((ms_to_timeline_x(0, width, duration) - TIMELINE_PAD).abs() < 1e-6);
        assert!(
            (ms_to_timeline_x(duration, width, duration) - (width - TIMELINE_PAD)).abs() < 1e-3
        );
        assert_eq!(timeline_x_to_ms(-50.0, width, duration), 0, "clamped left");
        assert_eq!(
            timeline_x_to_ms(width + 50.0, width, duration),
            duration,
            "clamped right"
        );
        assert_eq!(timeline_x_to_ms(f32::NAN, width, duration), 0);
    }
    let x = ms_to_timeline_x(12_345, width, 45_000);
    assert!((timeline_x_to_ms(x, width, 45_000) as i64 - 12_345).abs() <= 1);
    assert_eq!(
        ms_to_timeline_x(100, 20.0, 1000),
        TIMELINE_PAD,
        "too narrow"
    );
    assert_eq!(timeline_x_to_ms(10.0, 20.0, 1000), 0, "too narrow");
    assert_eq!(timeline_x_to_ms(200.0, width, 0), 0, "zero duration");
}

fn planned(source_id: &str, disposition: ImportDisposition, kind: AssetKind) -> PlannedAsset {
    PlannedAsset {
        source_id: source_id.to_string(),
        name: source_id.to_uppercase(),
        kind,
        media: format!("media/{source_id}"),
        bytes: 10,
        sha256: None,
        disposition,
    }
}

#[test]
fn pure_bundle_counts_names_and_export_copy() {
    let plan = ImportPlan {
        bundle_id: "0193b7c2-4a1e-7c3f-9a55-2d6f8e10c4b1".to_string(),
        scope: "project".to_string(),
        app_version: "0.1.0".to_string(),
        exported_at: "2026-12-25T18:03:22Z".to_string(),
        projects: vec![PlannedProject {
            source_id: "p1".to_string(),
            name: "Imported demo project".to_string(),
            disposition: ImportDisposition::New,
        }],
        assets: vec![
            planned("a1", ImportDisposition::New, AssetKind::Recording),
            planned("a2", ImportDisposition::New, AssetKind::Screenshot),
            planned(
                "a3",
                ImportDisposition::AlreadyPresent,
                AssetKind::Recording,
            ),
            planned(
                "a4",
                ImportDisposition::ConflictRenamed,
                AssetKind::Recording,
            ),
        ],
        edits: 1,
        presets: 2,
        warnings: vec!["w".to_string()],
    };
    let counts = disposition_counts(&plan);
    assert_eq!(
        counts,
        DispositionCounts {
            new: 2,
            present: 1,
            renamed: 1
        }
    );
    assert_eq!(
        disposition_summary(counts),
        "New: 2 · Already present: 1 · Conflicts renamed: 1"
    );
    assert_eq!(disposition_label(ImportDisposition::New), "New");
    assert_eq!(
        disposition_label(ImportDisposition::AlreadyPresent),
        "Already present"
    );
    assert_eq!(
        disposition_label(ImportDisposition::ConflictRenamed),
        "Conflict, will be renamed"
    );
    assert_eq!(disposition_badge(ImportDisposition::New), "NEW");
    assert_eq!(
        disposition_badge(ImportDisposition::AlreadyPresent),
        "PRESENT"
    );
    assert_eq!(
        disposition_badge(ImportDisposition::ConflictRenamed),
        "RENAMED"
    );
    assert_eq!(short_bundle_id(&plan.bundle_id), "0193b7c2");
    assert_eq!(plural(1, "asset", "assets"), "1 asset");
    assert_eq!(plural(0, "asset", "assets"), "0 assets");
    assert_eq!(plural(3, "asset", "assets"), "3 assets");

    // Export naming: trimmed custom name, or `<source> (edited)` within the 200-char cap.
    assert_eq!(export_output_name("Source", ""), "Source (edited)");
    assert_eq!(export_output_name("Source", "   "), "Source (edited)");
    assert_eq!(export_output_name("Source", "  Cut clip  "), "Cut clip");
    let long_source = "s".repeat(250);
    let default_name = export_output_name(&long_source, "");
    assert_eq!(default_name.chars().count(), MAX_ASSET_NAME_CHARS);
    assert!(default_name.ends_with(" (edited)"));
    let long_custom = "ñ".repeat(240);
    assert_eq!(
        export_output_name("Source", &long_custom).chars().count(),
        MAX_ASSET_NAME_CHARS
    );

    // Bundle file names are ASCII-safe and never empty.
    assert_eq!(
        sanitize_stem("Client onboarding walkthrough"),
        "Client onboarding walkthrough"
    );
    assert_eq!(
        sanitize_stem("Bug repro: settings/flicker?"),
        "Bug repro- settings-flicker"
    );
    assert_eq!(sanitize_stem("  ...  "), "project");
    assert_eq!(sanitize_stem("???"), "project");
    assert_eq!(
        project_export_file_name("Client onboarding walkthrough"),
        "Client onboarding walkthrough.rcproj"
    );

    // Toast copy.
    assert_eq!(
        project_export_message("Demo", 1, 0, "Demo.rcproj"),
        "Exported Demo: 1 asset, 0 edits → Demo.rcproj"
    );
    assert_eq!(
        project_export_message("Demo", 2, 3, "Demo.rcproj"),
        "Exported Demo: 2 assets, 3 edits → Demo.rcproj"
    );
    assert_eq!(
        backup_export_message(6, "rustycorder-library.rcproj"),
        "Backup exported: 6 assets → rustycorder-library.rcproj"
    );
    let report = ImportReport {
        bundle_id: plan.bundle_id,
        scope: "project".to_string(),
        projects_added: 1,
        assets_added: 2,
        assets_deduped: 1,
        assets_renamed: 0,
        edits_imported: 1,
        presets_imported: 0,
        presets_skipped: 0,
    };
    assert_eq!(
        import_done_message(&report),
        "Imported: 1 project, 2 assets added, 1 duplicate skipped"
    );
    let with_presets = ImportReport {
        presets_skipped: 2,
        ..report
    };
    assert_eq!(
        import_done_message(&with_presets),
        "Imported: 1 project, 2 assets added, 1 duplicate skipped · 2 presets skipped"
    );

    // Revision conflicts are recognised through the app error's store text; other errors are not.
    assert!(!is_revision_conflict(&AppError::NoRecording));
    assert!(!is_revision_conflict(&AppError::InvalidInput(
        "nope".to_string()
    )));
}

#[test]
fn pure_editor_session_undo_cap_and_save_state() {
    let asset = demo::demo_assets()
        .into_iter()
        .find(|asset| asset.id == "demo-rec-2")
        .expect("demo recording");
    let doc = crate::scenes::demo_editor_document(&asset).expect("demo editor document");
    let mut ed = EditorSession::from_document(doc, 0);
    assert_eq!(ed.save_state(), SaveState::Clean);
    assert!(!ed.dirty());
    assert_eq!(ed.playhead_ms, 0);
    assert_eq!(ed.export_name(), "Editing tips for the docs (edited)");
    ed.name = TextEdit::new("Cut clip");
    assert_eq!(ed.export_name(), "Cut clip");
    assert!(!ed.dirty(), "typing an output name is not an edit");
    assert_eq!(ed.selected_corner(), CameraCorner::BottomRight);
    assert_eq!(ed.selected_size_index(), 1);
    assert!(ed.camera_available());
    assert!(!ed.camera_active());

    // No-op edits are ignored (no undo entry, no dirty flag).
    assert!(!ed.set_crop(CropPreset::None, 0));
    assert!(!ed.set_camera_visible(false, 0));
    assert!(ed.undo.is_empty());
    assert!(!ed.dirty());

    // The undo stack is capped at UNDO_CAP snapshots (an odd count leaves the volume dirty).
    for _ in 0..(UNDO_CAP + 11) {
        let next = if ed.edl.volume.mic > 0.5 { 0.5 } else { 1.0 };
        assert!(ed.set_volume(false, next, 0));
    }
    assert_eq!(ed.undo.len(), UNDO_CAP);
    assert_eq!(ed.save_state(), SaveState::Dirty);
    ed.saving = true;
    assert_eq!(ed.save_state(), SaveState::Saving);
    ed.saving = false;
    ed.conflict = true;
    assert_eq!(ed.save_state(), SaveState::Conflict);
    ed.conflict = false;
    assert_eq!(ed.save_state(), SaveState::Dirty);
    ed.baseline = ed.edl.clone();
    ed.saved_once = true;
    assert_eq!(ed.save_state(), SaveState::Saved);

    // Undo makes it dirty again; a new edit clears the redo stack.
    assert!(ed.undo(0));
    assert!(ed.can_redo());
    assert_eq!(ed.save_state(), SaveState::Dirty);
    assert!(ed.set_crop(CropPreset::Center50, 0));
    assert!(!ed.can_redo());
    while ed.undo(0) {}
    assert!(!ed.undo(0), "undo on an empty stack is a no-op");
    assert_eq!(
        ed.redo.len(),
        UNDO_CAP,
        "every undo step refilled the redo stack"
    );

    // Undo across the saved point and back again restores the clean/saved chip state.
    let mut clean = EditorSession::from_document(
        crate::scenes::demo_editor_document(&asset).expect("demo editor document"),
        0,
    );
    assert!(clean.set_crop(CropPreset::Center50, 0));
    assert_eq!(clean.save_state(), SaveState::Dirty);
    clean.baseline = clean.edl.clone();
    clean.saved_once = true;
    assert_eq!(clean.save_state(), SaveState::Saved);
    assert!(clean.undo(0));
    assert_eq!(clean.save_state(), SaveState::Dirty);
    assert!(clean.redo(0));
    assert_eq!(clean.save_state(), SaveState::Saved);

    // Volume gain is clamped to 0..=2 and non-finite values are ignored.
    let mut ed = clean;
    assert!(ed.set_volume(true, 5.0, 0));
    assert_eq!(ed.edl.volume.system, 2.0);
    assert!(ed.set_volume(true, -1.0, 0));
    assert_eq!(ed.edl.volume.system, 0.0);
    assert!(!ed.set_volume(true, f64::NAN, 0));
    assert_eq!(ed.edl.volume.system, 0.0);
}

// ----- Branding, themes and icon (Navy & Azure, Noche/Día) ----------------------------------

/// Headless runtime for a named demo scene with a chosen system appearance (true = OS dark,
/// the same switch Rune's `--theme dark|light` tooling flag flips through `Env::system_dark`).
fn scene_theme(name: &str, system_dark: bool, size: (f32, f32)) -> Runtime<AppState> {
    let state = demo::scene_state(name).expect("known demo scene");
    let mut rt = App::new(spec()).with_state(state).headless_runtime(
        size,
        Env {
            system_dark,
            scale: 1.0,
        },
    );
    rt.frame(0.0);
    rt
}

/// Exact colour identity including alpha (raw bits, so two palettes compare field by field).
fn color_key(c: Color) -> (u32, u32, u32, u32) {
    (c.r.to_bits(), c.g.to_bits(), c.b.to_bits(), c.a.to_bits())
}

/// Fill colour of the presented element keyed `key` on the last frame.
fn element_fill(rt: &Runtime<AppState>, key: &str) -> Option<Color> {
    rt.elements()
        .into_iter()
        .find(|el| el.key.as_deref() == Some(key) && !el.exiting)
        .map(|el| el.fill)
}

/// Finds a node by key in Rune's accessibility JSON (`Runtime::accessibility_json`).
fn a11y_find<'a>(v: &'a Value, key: &str) -> Option<&'a Value> {
    if v["key"] == key {
        return Some(v);
    }
    v["children"]
        .as_array()?
        .iter()
        .find_map(|child| a11y_find(child, key))
}

fn a11y_role_is(json: &Value, key: &str, role: &str) -> bool {
    a11y_find(json, key).is_some_and(|node| node["role"] == role)
}

/// Bounds `[x, y, w, h]` (window points, rounded to 0.1) of an accessibility node.
fn a11y_bounds(node: &Value) -> [f64; 4] {
    let b = node["bounds"].as_array().expect("a11y bounds array");
    assert_eq!(b.len(), 4, "bounds holds x, y, width and height");
    [
        b[0].as_f64().expect("x"),
        b[1].as_f64().expect("y"),
        b[2].as_f64().expect("w"),
        b[3].as_f64().expect("h"),
    ]
}

/// Every token of a palette in declaration order, for whole-palette equality assertions.
fn palette_keys(p: &Palette) -> Vec<(u32, u32, u32, u32)> {
    vec![
        color_key(p.bg),
        color_key(p.surface),
        color_key(p.surface_high),
        color_key(p.border),
        color_key(p.text),
        color_key(p.text_muted),
        color_key(p.signal),
        color_key(p.focus),
        color_key(p.focus_text),
        color_key(p.focus_ring),
        color_key(p.accent),
        color_key(p.success),
        color_key(p.warning),
        color_key(p.danger),
        color_key(p.ink),
        color_key(p.ink_dark),
        color_key(p.border_soft),
        color_key(p.hover),
        color_key(p.press),
        color_key(p.signal_soft),
        color_key(p.signal_line),
        color_key(p.focus_soft),
        color_key(p.focus_line),
        color_key(p.focus_select),
        color_key(p.warning_soft),
        color_key(p.warning_line),
        color_key(p.success_soft),
        color_key(p.success_line),
        color_key(p.danger_soft),
        color_key(p.danger_line),
        color_key(p.shadow),
        color_key(p.scrim),
        color_key(p.scrim_soft),
    ]
}

/// WCAG 2.x relative luminance of a Rune colour (its fields are linear sRGB components).
fn rel_lum(c: Color) -> f64 {
    (0.2126 * f64::from(c.r) + 0.7152 * f64::from(c.g) + 0.0722 * f64::from(c.b)).max(0.0)
}

/// WCAG contrast ratio between two opaque colours.
fn contrast(a: Color, b: Color) -> f64 {
    let (la, lb) = (rel_lum(a), rel_lum(b));
    (la.max(lb) + 0.05) / (la.min(lb) + 0.05)
}

/// Composites translucent `fg` over opaque `bg` in sRGB-encoded space (Rune's default blend).
fn over(fg: Color, bg: Color) -> Color {
    let a = f64::from(fg.a.clamp(0.0, 1.0));
    let enc = |v: f32| -> f64 {
        let v = f64::from(v.clamp(0.0, 1.0));
        if v <= 0.0031308 {
            12.92 * v
        } else {
            1.055 * v.powf(1.0 / 2.4) - 0.055
        }
    };
    let dec = |v: f64| -> f32 {
        let v = v.clamp(0.0, 1.0);
        (if v <= 0.04045 {
            v / 12.92
        } else {
            ((v + 0.055) / 1.055).powf(2.4)
        }) as f32
    };
    let mix = |f: f32, b: f32| dec(enc(f) * a + enc(b) * (1.0 - a));
    Color {
        r: mix(fg.r, bg.r),
        g: mix(fg.g, bg.g),
        b: mix(fg.b, bg.b),
        a: 1.0,
    }
}

#[test]
fn theme_follows_system_light_and_dark() {
    // Palette resolution: Noche vs Día differ on content surfaces and accents…
    let dark = Palette::new(true);
    let light = Palette::new(false);
    for (label, d, l) in [
        ("bg", dark.bg, light.bg),
        ("surface", dark.surface, light.surface),
        ("surface_high", dark.surface_high, light.surface_high),
        ("text", dark.text, light.text),
        ("text_muted", dark.text_muted, light.text_muted),
        ("signal", dark.signal, light.signal),
        ("focus", dark.focus, light.focus),
        ("focus_ring", dark.focus_ring, light.focus_ring),
    ] {
        assert_ne!(color_key(d), color_key(l), "{label} differs per theme");
    }
    assert!(
        rel_lum(dark.bg) < rel_lum(light.bg),
        "Noche is the dark theme, Día the light one"
    );
    // …and the convenience constructors resolve the same tokens.
    assert_eq!(
        palette_keys(&Palette::dark()),
        palette_keys(&Palette::new(true))
    );
    assert_eq!(
        palette_keys(&Palette::light()),
        palette_keys(&Palette::new(false))
    );
    // The rail is brand navy #003473 and token-identical in both themes.
    let rail_navy = color_key(Color::srgb_u8(0x00, 0x34, 0x73));
    assert_eq!(color_key(dark.sidebar().bg), rail_navy);
    assert_eq!(color_key(light.sidebar().bg), rail_navy);
    assert_eq!(
        palette_keys(&dark.sidebar()),
        palette_keys(&light.sidebar()),
        "sidebar tokens never change with the OS theme"
    );

    // The rendered app follows Env::system_dark (what Cx::system_dark() reports from the OS,
    // and what Rune's headless --theme light|dark flag sets).
    let dark_rt = scene_theme("home", true, (1120.0, 720.0));
    let light_rt = scene_theme("home", false, (1120.0, 720.0));
    // Content surfaces follow the theme: root, page and cards resolve the Noche/Día tokens.
    assert_eq!(
        element_fill(&dark_rt, "app-root").map(color_key),
        Some(color_key(dark.bg)),
        "Noche root uses the dark canvas"
    );
    assert_eq!(
        element_fill(&light_rt, "app-root").map(color_key),
        Some(color_key(light.bg)),
        "Día root uses the light canvas"
    );
    assert_eq!(
        element_fill(&dark_rt, "record-primary").map(color_key),
        Some(color_key(dark.surface)),
        "Noche card surface"
    );
    assert_eq!(
        element_fill(&light_rt, "record-primary").map(color_key),
        Some(color_key(light.surface)),
        "Día card surface is white"
    );
    assert_eq!(
        element_fill(&dark_rt, "screen-home").map(color_key),
        Some(color_key(dark.bg))
    );
    assert_eq!(
        element_fill(&light_rt, "screen-home").map(color_key),
        Some(color_key(light.bg))
    );
    // The sidebar rail is brand navy #003473 and keeps the same selected-row tokens in both.
    let rail_navy = color_key(Color::srgb_u8(0x00, 0x34, 0x73));
    let rail_wash = color_key(dark.sidebar().focus_soft);
    assert_eq!(rail_wash, color_key(light.sidebar().focus_soft));
    for (rt, label) in [(&dark_rt, "Noche"), (&light_rt, "Día")] {
        assert_eq!(
            element_fill(rt, "sidebar").map(color_key),
            Some(rail_navy),
            "{label}: sidebar rail is brand navy"
        );
        assert_eq!(
            element_fill(rt, "nav-home").map(color_key),
            Some(rail_wash),
            "{label}: selected rail row uses the azure wash"
        );
    }
    // Accessibility trees still expose the same controls in both themes.
    let dark_json = dark_rt.accessibility_json();
    let light_json = light_rt.accessibility_json();
    assert!(a11y_role_is(&dark_json, "nav-home", "button"), "dark nav");
    assert!(a11y_role_is(&light_json, "nav-home", "button"), "light nav");
    assert!(light_rt.find("nav-home").is_some() && dark_rt.find("nav-home").is_some());
    assert!(light_rt.find("brand-mark").is_some() && dark_rt.find("brand-mark").is_some());
}

#[test]
fn sidebar_brand_and_omsoft_credit_present() {
    for (system_dark, label) in [(true, "Noche"), (false, "Día")] {
        let mut rt = scene_theme("home", system_dark, (1120.0, 720.0));
        assert!(rt.find("sidebar").is_some(), "{label}: sidebar");
        assert!(rt.find("brand").is_some(), "{label}: brand header");
        assert!(rt.find("brand-mark").is_some(), "{label}: vector mark");
        assert!(rt.find("brand-line").is_some(), "{label}: brand line");
        assert!(rt.find("brand-wordmark").is_some(), "{label}: wordmark");
        assert!(
            rt.find("brand-by").is_some(),
            "{label}: by OmSoft credit beside the wordmark"
        );
        assert!(
            rt.find("brand-credit").is_some(),
            "{label}: footer credit block"
        );
        assert!(rt.find("omsoft-link").is_some(), "{label}: omsoft link");
        assert!(
            rt.find("brand-family").is_none(),
            "{label}: no family credit line in the rail"
        );
        let tree = tree_text(&rt);
        assert!(
            tree.contains("RustyCorder mark"),
            "{label}: mark has an accessible name"
        );
        assert!(
            tree.contains("RustyCorder"),
            "{label}: wordmark text in the tree"
        );
        assert!(
            tree.contains("by OmSoft"),
            "{label}: by OmSoft credit text in the header"
        );
        assert!(
            tree.contains(OMSOFT_LABEL),
            "{label}: omsoft.com.mx link text in the footer"
        );
        assert!(
            !tree.to_ascii_lowercase().contains("rustyterm"),
            "{label}: no extra family credit anywhere in the home tree"
        );
        let json = rt.accessibility_json();
        assert_eq!(json["role"], "window", "{label}: root is the window");
        assert_eq!(json["name"], "RustyCorder", "{label}: window title");
        let sidebar = a11y_find(&json, "sidebar").expect("sidebar landmark");
        assert_eq!(
            sidebar["role"], "complementary",
            "{label}: rail landmark role"
        );
        assert_eq!(sidebar["name"], "Sidebar", "{label}: rail landmark name");
        let mark = a11y_find(&json, "brand-mark").expect("brand mark node");
        assert_eq!(mark["role"], "image", "{label}: mark is an image");
        assert_eq!(mark["name"], "RustyCorder mark", "{label}: mark name");
        let wordmark = a11y_find(&json, "brand-wordmark").expect("wordmark node");
        assert_eq!(
            wordmark["name"], "RustyCorder",
            "{label}: wordmark a11y name"
        );
        let by = a11y_find(&json, "brand-by").expect("by OmSoft node");
        assert_eq!(by["role"], "label", "{label}: brand credit is a label");
        assert_eq!(by["name"], "by OmSoft", "{label}: brand credit name");
        // Owner rule: "by OmSoft" sits right beside the wordmark on the same row, never as a
        // separate footer or subline. Single-line text boxes put their baseline at y + 0.8 h.
        let [wx, wy, ww, wh] = a11y_bounds(wordmark);
        let [bx, by_y, bw, bh] = a11y_bounds(by);
        let word_baseline = wy + wh * 0.8;
        let credit_baseline = by_y + bh * 0.8;
        assert!(
            (word_baseline - credit_baseline).abs() <= 1.0,
            "{label}: credit shares the wordmark baseline ({word_baseline:.1} vs {credit_baseline:.1})"
        );
        assert!(
            by_y >= wy && by_y + bh <= wy + wh,
            "{label}: credit sits inside the wordmark's row"
        );
        let credit_gap = bx - (wx + ww);
        assert!(
            (0.0..=8.0).contains(&credit_gap),
            "{label}: credit follows the wordmark with a small gap ({credit_gap:.1})"
        );
        let [sx, _, sw, _] = a11y_bounds(sidebar);
        assert!(
            bx + bw <= sx + sw - 8.0,
            "{label}: credit fits inside the rail without clipping (ends {:.1}, rail right {:.1})",
            bx + bw,
            sx + sw
        );
        let link = a11y_find(&json, "omsoft-link").expect("footer link node");
        assert_eq!(
            link["role"], "link",
            "{label}: footer omsoft.com.mx entry is an accessible link"
        );
        assert!(
            link["name"]
                .as_str()
                .is_some_and(|n| n.contains("omsoft.com.mx")),
            "{label}: footer link name names the site"
        );
        assert!(
            a11y_find(&json, "brand-family").is_none(),
            "{label}: removed family key is gone"
        );
        // The footer link points at the omsoft.com.mx site.
        assert_eq!(OMSOFT_URL, "https://omsoft.com.mx");
        // Clicking the footer link in headless mode queues the URL without navigating the app.
        let screen_before = rt.state.screen;
        rt.click("omsoft-link");
        rt.frame(DT);
        assert_eq!(
            rt.state.screen, screen_before,
            "{label}: link never navigates the app"
        );
        assert!(rt.find("omsoft-link").is_some());
    }
}

#[test]
fn palette_contrast_meets_aa_both_themes() {
    for dark in [true, false] {
        let t = Palette::new(dark);
        let name = if dark { "Noche" } else { "Día" };
        // Body text on every content surface.
        for (label, fg) in [("text", t.text), ("text_muted", t.text_muted)] {
            for (sname, surface) in [
                ("bg", t.bg),
                ("surface", t.surface),
                ("surface_high", t.surface_high),
            ] {
                let ratio = contrast(fg, surface);
                assert!(ratio >= 4.5, "{name}: {label} on {sname} is {ratio:.2}:1");
            }
        }
        // Ink on the accent and record fills (primary and record buttons).
        let ratio = contrast(t.ink_dark, t.focus);
        assert!(ratio >= 4.5, "{name}: ink on accent fill is {ratio:.2}:1");
        let ratio = contrast(t.ink, t.signal);
        assert!(ratio >= 4.5, "{name}: ink on record red is {ratio:.2}:1");
        // Accent words and status text on surfaces and on their own soft fills (badges, chips).
        for (label, fg, soft) in [
            ("focus_text", t.focus_text, t.focus_soft),
            ("signal", t.signal, t.signal_soft),
            ("success", t.success, t.success_soft),
            ("warning", t.warning, t.warning_soft),
            ("danger", t.danger, t.danger_soft),
        ] {
            let on_surface = contrast(fg, t.surface);
            assert!(
                on_surface >= 4.5,
                "{name}: {label} on surface is {on_surface:.2}:1"
            );
            let on_soft = contrast(fg, over(soft, t.surface));
            assert!(
                on_soft >= 4.5,
                "{name}: {label} on its soft fill is {on_soft:.2}:1"
            );
        }
        let ratio = contrast(t.focus_text, t.bg);
        assert!(ratio >= 4.5, "{name}: accent words on bg is {ratio:.2}:1");
        // Focus rings and accent fills stand out from every surface (>= 3:1).
        for (sname, surface) in [
            ("bg", t.bg),
            ("surface", t.surface),
            ("surface_high", t.surface_high),
        ] {
            let ring = contrast(t.focus_ring, surface);
            assert!(ring >= 3.0, "{name}: focus ring on {sname} is {ring:.2}:1");
            let fill = contrast(t.focus, surface);
            assert!(fill >= 3.0, "{name}: accent fill on {sname} is {fill:.2}:1");
        }

        // Sidebar rail (brand navy in both themes): every pair used by the rail.
        let rail = t.sidebar();
        assert_eq!(
            color_key(rail.bg),
            color_key(Color::srgb_u8(0x00, 0x34, 0x73))
        );
        let selected = over(rail.focus_soft, rail.bg);
        for (label, fg, bg) in [
            ("rail text", rail.text, rail.bg),
            ("rail selected label", rail.text, selected),
            ("rail muted", rail.text_muted, rail.bg),
            ("rail selected muted", rail.text_muted, selected),
            ("rail accent words", rail.focus_text, rail.bg),
            ("rail selected index", rail.focus_text, selected),
            ("rail accent ink on accent", rail.ink_dark, rail.accent),
            ("rail focus ring", rail.focus_ring, rail.bg),
            ("rail recording state", rail.signal, rail.press),
            ("rail paused state", rail.warning, rail.press),
            ("rail failed state", rail.danger, rail.press),
            ("rail idle state", rail.text_muted, rail.press),
            ("rail credit link", rail.focus_text, rail.bg),
        ] {
            let ratio = contrast(fg, bg);
            assert!(ratio >= 4.5, "{name}: {label} is {ratio:.2}:1");
        }
    }
    // The rail itself is identical in both themes…
    assert_eq!(
        palette_keys(&Palette::new(true).sidebar()),
        palette_keys(&Palette::new(false).sidebar())
    );
    // …and the raw sidebar token set (branding/tokens.json → sidebar) meets AA on navy.
    let sb = SidebarPalette::new();
    let selected = over(sb.accent_soft, sb.bg);
    for (label, fg, bg) in [
        ("text on bg", sb.text, sb.bg),
        ("text_soft on bg", sb.text_soft, sb.bg),
        ("muted on bg", sb.muted, sb.bg),
        ("faint on bg", sb.faint, sb.bg),
        ("accent_text on bg", sb.accent_text, sb.bg),
        ("accent_text on selected wash", sb.accent_text, selected),
        ("muted on selected wash", sb.muted, selected),
        ("text on selected wash", sb.text, selected),
        ("accent_ink on accent", sb.accent_ink, sb.accent),
        ("focus on bg", sb.focus, sb.bg),
        ("text on press chip", sb.text, sb.press),
        ("success_text on press chip", sb.success_text, sb.press),
        ("warning_text on press chip", sb.warning_text, sb.press),
        ("danger_text on press chip", sb.danger_text, sb.press),
        ("danger (record red) on bg", sb.danger, sb.bg),
        ("faint on input_bg", sb.faint, sb.input_bg),
        ("muted on kbd_bg", sb.muted, sb.kbd_bg),
    ] {
        let ratio = contrast(fg, bg);
        assert!(ratio >= 4.5, "sidebar {label} is {ratio:.2}:1");
    }
}

#[test]
fn icon_png_is_valid_256px() {
    let png = crate::ICON_PNG;
    assert!(
        png.len() > 1024,
        "app icon is embedded ({} bytes)",
        png.len()
    );
    assert_eq!(&png[..8], b"\x89PNG\r\n\x1a\n", "PNG signature");
    assert_eq!(&png[12..16], b"IHDR", "first chunk is IHDR");
    let width = u32::from_be_bytes([png[16], png[17], png[18], png[19]]);
    let height = u32::from_be_bytes([png[20], png[21], png[22], png[23]]);
    assert_eq!(
        (width, height),
        (256, 256),
        "rune::set_app_icon gets the 256 px icon"
    );
    assert_eq!(png[24], 8, "8-bit channels");
    assert_eq!(png[25], 6, "RGBA (transparent corners)");

    // Bundled fonts: Montserrat 400/500/600/700 + JetBrains Mono 500/700 only (no dead weights).
    assert_eq!(crate::FONTS.len(), 6);
    for (index, font) in crate::FONTS.iter().enumerate() {
        assert!(font.len() > 200_000, "font {index} is a full TTF");
        assert!(
            font.starts_with(&[0x00, 0x01, 0x00, 0x00]) || &font[..4] == b"true",
            "font {index} has a TrueType/OpenType sfnt header"
        );
    }
    assert_eq!(crate::theme::FONT_SANS, "Montserrat");
    assert_eq!(crate::theme::FONT_MONO, "JetBrains Mono");
}
