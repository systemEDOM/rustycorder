//! Unit tests for paths and the event queue (no hardware, no FFmpeg).

use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use rustycorder_app::events::{
    AppEvent, EVENT_QUEUE_CAP, EventQueue, RecordingProgress, RecordingSnapshot, ToastLevel,
};
use rustycorder_app::paths::{AppPaths, PORTABLE_MARKER};
use rustycorder_core::{RecordingState, new_id};

#[test]
fn installed_defaults_use_localappdata_and_videos() {
    let paths = AppPaths::discover_from(
        Some(Path::new(r"C:\Program Files\Rustycorder")),
        Some(Path::new(r"C:\Users\ana\AppData\Local")),
        Some(Path::new(r"C:\Users\ana")),
    );
    assert!(!paths.portable);
    assert_eq!(
        paths.root,
        std::path::PathBuf::from(r"C:\Users\ana\AppData\Local\Rustycorder")
    );
    assert_eq!(
        paths.db_path,
        std::path::PathBuf::from(r"C:\Users\ana\AppData\Local\Rustycorder\rustycorder.db")
    );
    assert_eq!(
        paths.default_library_root,
        std::path::PathBuf::from(r"C:\Users\ana\Videos\Rustycorder")
    );
    assert_eq!(
        paths.thumbnails_dir,
        std::path::PathBuf::from(r"C:\Users\ana\AppData\Local\Rustycorder\thumbnails")
    );
    assert_eq!(
        paths.logs_dir,
        std::path::PathBuf::from(r"C:\Users\ana\AppData\Local\Rustycorder\logs")
    );
}

#[test]
fn portable_marker_switches_data_and_library_beside_exe() {
    let exe_dir = tempfile::tempdir().unwrap();
    std::fs::write(exe_dir.path().join(PORTABLE_MARKER), b"").unwrap();
    let paths = AppPaths::discover_from(
        Some(exe_dir.path()),
        Some(Path::new(r"C:\Users\ana\AppData\Local")),
        Some(Path::new(r"C:\Users\ana")),
    );
    assert!(paths.portable);
    assert_eq!(paths.root, exe_dir.path().join("data"));
    assert_eq!(
        paths.db_path,
        exe_dir.path().join("data").join("rustycorder.db")
    );
    assert_eq!(
        paths.default_library_root,
        exe_dir.path().join("data").join("library")
    );
}

#[test]
fn writable_data_dir_beside_exe_is_portable_without_marker() {
    let exe_dir = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(exe_dir.path().join("data")).unwrap();
    let paths = AppPaths::discover_from(Some(exe_dir.path()), None, None);
    assert!(paths.portable);
    assert_eq!(paths.root, exe_dir.path().join("data"));
}

#[test]
fn at_root_uses_root_library_and_ensures_dirs() {
    let dir = tempfile::tempdir().unwrap();
    let paths = AppPaths::at(dir.path());
    assert_eq!(paths.default_library_root, dir.path().join("library"));
    paths.ensure_dirs().unwrap();
    assert!(paths.root.is_dir());
    assert!(paths.thumbnails_dir.is_dir());
    assert!(paths.logs_dir.is_dir());
}

#[test]
fn event_queue_coalesces_latest_progress_and_state() {
    let queue = EventQueue::new();
    for i in 0..10_u64 {
        queue.push(AppEvent::RecordingProgress(RecordingProgress {
            elapsed_ms: i * 100,
            fps: 30.0,
            drop_frames: 0,
            dup_frames: 0,
            total_size: i,
            segment_index: 1,
        }));
        queue.push(AppEvent::StateChanged(RecordingSnapshot {
            elapsed_ms: i * 100,
            ..RecordingSnapshot::idle()
        }));
    }
    queue.push(AppEvent::LibraryChanged);
    assert_eq!(queue.len(), 3);

    let mut drained = Vec::new();
    assert_eq!(queue.try_drain(&mut drained), 3);
    assert!(queue.is_empty());
    match &drained[0] {
        AppEvent::RecordingProgress(p) => assert_eq!(p.elapsed_ms, 900),
        other => panic!("unexpected first event: {other:?}"),
    }
    match &drained[1] {
        AppEvent::StateChanged(s) => assert_eq!(s.elapsed_ms, 900),
        other => panic!("unexpected second event: {other:?}"),
    }
    assert_eq!(drained[2], AppEvent::LibraryChanged);
}

#[test]
fn event_queue_is_bounded_and_drops_oldest_distinct_events() {
    let queue = EventQueue::new();
    for i in 0..EVENT_QUEUE_CAP + 25 {
        queue.push(AppEvent::Toast {
            level: ToastLevel::Info,
            message: format!("toast {i}"),
        });
    }
    assert_eq!(queue.len(), EVENT_QUEUE_CAP);
    let mut drained = Vec::new();
    queue.try_drain(&mut drained);
    assert_eq!(drained.len(), EVENT_QUEUE_CAP);
    // Oldest 25 toasts were dropped; the first kept one is "toast 25".
    assert_eq!(
        drained[0],
        AppEvent::Toast {
            level: ToastLevel::Info,
            message: "toast 25".into()
        }
    );
}

#[test]
fn event_queue_wait_timeout_returns_when_woken_or_times_out() {
    let queue = Arc::new(EventQueue::new());
    let start = Instant::now();
    let mut out = Vec::new();
    assert_eq!(queue.wait_timeout(&mut out, Duration::from_millis(30)), 0);
    assert!(start.elapsed() >= Duration::from_millis(20));
    assert!(out.is_empty());

    let producer = Arc::clone(&queue);
    let handle = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(40));
        producer.push(AppEvent::Toast {
            level: ToastLevel::Success,
            message: "done".into(),
        });
    });
    let start = Instant::now();
    let count = queue.wait_timeout(&mut out, Duration::from_secs(2));
    assert_eq!(count, 1);
    assert!(start.elapsed() < Duration::from_secs(1));
    handle.join().unwrap();
    assert!(matches!(out[0], AppEvent::Toast { .. }));
}

#[test]
fn event_queue_waker_is_called_on_every_push_and_can_be_cleared() {
    let queue = EventQueue::new();
    let calls = Arc::new(AtomicUsize::new(0));
    let counter = Arc::clone(&calls);
    queue.set_waker(Some(Arc::new(move || {
        counter.fetch_add(1, Ordering::SeqCst);
    })));
    queue.push(AppEvent::LibraryChanged);
    queue.push(AppEvent::LibraryChanged);
    assert_eq!(calls.load(Ordering::SeqCst), 2);
    // Clearing the waker stops notifications; the existing waker was cloned out safely.
    queue.set_waker(None);
    queue.push(AppEvent::LibraryChanged);
    assert_eq!(calls.load(Ordering::SeqCst), 2);
    // LibraryChanged is a distinct notification event (not coalesced): all three are kept.
    let mut drained = Vec::new();
    assert_eq!(queue.try_drain(&mut drained), 3);
    assert!(
        drained
            .iter()
            .all(|event| event == &AppEvent::LibraryChanged)
    );
    assert!(queue.is_empty());
}

#[test]
fn snapshot_idle_and_terminal_state_serialization_contracts() {
    let idle = RecordingSnapshot::idle();
    assert_eq!(idle.state, RecordingState::Idle);
    assert_eq!(idle.elapsed_ms, 0);
    // IDs are UUIDs; toast/id fields are plain strings so the UI never parses them.
    assert!(rustycorder_core::is_valid_id(&new_id()));
}
