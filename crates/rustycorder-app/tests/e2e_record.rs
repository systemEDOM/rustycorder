//! End-to-end app tests with the real FFmpeg sidecar and the paced synthetic `lavfi` source.
//!
//! These tests never touch the real library, real monitors or real audio devices: data lives in
//! temp dirs and the supervisor's test source replaces `gfxcapture`. They cover the state
//! machine through the real threads, pause/resume as segments, finalize/concat, the journal,
//! the startup reconciler and the headless CLI.

use std::fs;
use std::path::Path;
use std::time::{Duration, Instant};

use rustycorder_app::events::{AppEvent, RecordingSnapshot, ToastLevel};
use rustycorder_app::paths::AppPaths;
use rustycorder_app::service::AppService;
use rustycorder_app::{TestSource, cli};
use rustycorder_core::{
    AssetKind, AudioPlan, CapturePlan, EncoderPreference, MonitorRef, Quality, RecordingState,
};
use rustycorder_media::{
    Encoder, FfmpegSearch, FfmpegTools, SegmentSource, SegmentSpec, run_probe, segment_args,
    spawn_guarded,
};
use rustycorder_store::{Db, RecordingSessionRow};
use serde_json::Value;

fn synthetic_monitor() -> MonitorRef {
    MonitorRef {
        id: r"\\.\DISPLAY-TEST".to_string(),
        display_index: 0,
        dxgi_adapter: 0,
        dxgi_output: 0,
        name: "Test monitor".to_string(),
        x: 0,
        y: 0,
        width: 1920,
        height: 1080,
        primary: true,
    }
}

fn lavfi_plan(name: &str) -> CapturePlan {
    let mut plan = CapturePlan::monitor(synthetic_monitor());
    plan.fps = 30;
    plan.cursor = false;
    plan.audio = AudioPlan::default();
    plan.encoder = EncoderPreference::Auto;
    plan.quality = Quality::Small;
    plan.output_name = Some(name.to_string());
    plan
}

fn test_source() -> TestSource {
    TestSource {
        width: 640,
        height: 360,
        realtime: true,
        with_audio: true,
    }
}

/// Drains events (collecting them) until `pred` holds or `timeout` elapses.
fn wait_until(
    service: &AppService,
    timeout: Duration,
    mut pred: impl FnMut(&RecordingSnapshot, &[AppEvent]) -> bool,
) -> Vec<AppEvent> {
    let start = Instant::now();
    let mut events = Vec::new();
    let mut chunk = Vec::new();
    loop {
        chunk.clear();
        let _ = service
            .events()
            .wait_timeout(&mut chunk, Duration::from_millis(50));
        events.append(&mut chunk);
        let snapshot = service.snapshot();
        if pred(&snapshot, &events) {
            return events;
        }
        if start.elapsed() > timeout {
            let tail: Vec<&AppEvent> = events.iter().rev().take(6).collect();
            panic!(
                "timed out after {timeout:?} waiting: state={:?} last_error={:?} recent_events={tail:?}",
                snapshot.state, snapshot.last_error
            );
        }
    }
}

fn has_finalized(events: &[AppEvent]) -> Option<(String, std::path::PathBuf)> {
    events.iter().find_map(|event| match event {
        AppEvent::RecordingFinalized { asset_id, path } => Some((asset_id.clone(), path.clone())),
        _ => None,
    })
}

fn locate_tools() -> FfmpegTools {
    FfmpegTools::locate(&FfmpegSearch::default()).expect("FFmpeg 9.x on PATH is required for tests")
}

#[test]
fn lavfi_recording_pause_resume_stop_finalizes_runnable_mp4() {
    let dir = tempfile::tempdir().unwrap();
    let paths = AppPaths::at(dir.path());
    let service = AppService::open(paths.clone()).expect("open service");
    let mut all_events = Vec::new();

    let handle = service
        .start_recording(lavfi_plan("Lavfi test"), Some(test_source()))
        .expect("start recording");
    all_events.extend(wait_until(&service, Duration::from_secs(40), |s, _| {
        s.state == RecordingState::Recording || s.state == RecordingState::Failed
    }));
    assert_eq!(
        service.snapshot().state,
        RecordingState::Recording,
        "arming failed: {:?}",
        service.snapshot().last_error
    );

    let work_dir = service
        .library_root()
        .join("recordings")
        .join(&handle.asset_id)
        .join("work");
    let seg = |n: u32| work_dir.join(format!("seg-{n:04}.mkv"));

    // Segment 1 + pause #1. `Paused` is published on the state transition; the segment is
    // recorded a moment later when sealing finishes, so wait for the sealed segment too.
    std::thread::sleep(Duration::from_millis(700));
    service.pause_recording().expect("pause #1");
    all_events.extend(wait_until(&service, Duration::from_secs(20), |s, _| {
        s.state == RecordingState::Paused && s.segments == 1
    }));
    assert!(seg(1).is_file(), "segment 1 must exist after pause");
    assert!(fs::metadata(seg(1)).unwrap().len() > 0);
    assert!(service.snapshot().elapsed_ms >= 300);

    // Resume + segment 2 + pause #2.
    std::thread::sleep(Duration::from_millis(200));
    service.resume_recording().expect("resume #1");
    all_events.extend(wait_until(&service, Duration::from_secs(20), |s, _| {
        s.state == RecordingState::Recording
    }));
    std::thread::sleep(Duration::from_millis(600));
    service.pause_recording().expect("pause #2");
    all_events.extend(wait_until(&service, Duration::from_secs(20), |s, _| {
        s.state == RecordingState::Paused && s.segments == 2
    }));
    assert!(seg(2).is_file(), "segment 2 must exist after pause #2");

    // Resume + segment 3 + stop -> concat/remux.
    std::thread::sleep(Duration::from_millis(200));
    service.resume_recording().expect("resume #2");
    all_events.extend(wait_until(&service, Duration::from_secs(20), |s, _| {
        s.state == RecordingState::Recording
    }));
    std::thread::sleep(Duration::from_millis(600));
    service.stop_recording().expect("stop");
    let finish_events = wait_until(&service, Duration::from_secs(40), |s, events| {
        has_finalized(events).is_some() || s.state == RecordingState::Failed
    });
    all_events.extend(finish_events);
    assert!(
        service.snapshot().state != RecordingState::Failed,
        "finalize failed: {:?}",
        service.snapshot().last_error
    );
    let (final_asset_id, final_path) =
        has_finalized(&all_events).expect("RecordingFinalized event must be emitted");
    assert_eq!(final_asset_id, handle.asset_id);
    assert!(seg(3).is_file(), "third segment must exist");
    assert!(
        final_path.is_file(),
        "final MP4 must exist at {final_path:?}"
    );

    // Library row.
    let asset = service
        .get_asset(&handle.asset_id)
        .expect("db read")
        .expect("asset row");
    assert_eq!(asset.kind, AssetKind::Recording);
    assert_eq!(asset.name, "Lavfi test");
    assert_eq!(asset.width, Some(640));
    assert_eq!(asset.height, Some(360));
    assert_eq!(asset.vcodec.as_deref(), Some("h264"));
    assert_eq!(asset.acodec.as_deref(), Some("aac"));
    assert_eq!(asset.fps.map(|f| f.round()), Some(30.0));
    assert_eq!(asset.sha256.as_deref().map(str::len), Some(64));
    let duration = asset.duration_ms.expect("duration");
    assert!(
        (900..=7000).contains(&duration),
        "unexpected duration {duration} ms"
    );
    assert_eq!(asset.bytes, fs::metadata(&final_path).unwrap().len());
    assert_eq!(
        final_path,
        service.asset_abs_path(&asset).expect("asset path")
    );
    assert!(
        asset
            .rel_path
            .starts_with(&format!("recordings/{}/", handle.asset_id))
    );
    assert!(asset.rel_path.ends_with(".mp4"));

    // Real ffprobe facts of the finalized MP4.
    let tools = locate_tools();
    let probe = run_probe(&tools, &final_path, Duration::from_secs(20)).expect("probe final mp4");
    assert!(
        (probe.duration_ms - duration).abs() <= 100,
        "probe {probe:?}"
    );
    let video = probe
        .streams
        .iter()
        .find(|s| s.codec_type == "video")
        .expect("video stream");
    assert_eq!(video.codec_name.as_deref(), Some("h264"));
    assert_eq!((video.width, video.height), (Some(640), Some(360)));
    let audio = probe
        .streams
        .iter()
        .find(|s| s.codec_type == "audio")
        .expect("audio stream");
    assert_eq!(audio.codec_name.as_deref(), Some("aac"));
    // Faststart: moov atom before mdat in the first bytes of the file.
    let head = fs::read(&final_path).unwrap();
    let head = &head[..head.len().min(64 * 1024)];
    let find = |needle: &[u8]| head.windows(needle.len()).position(|w| w == needle);
    let (moov, mdat) = (find(b"moov"), find(b"mdat"));
    assert!(
        moov.is_some() && mdat.is_some() && moov < mdat,
        "moov must precede mdat for faststart (moov={moov:?} mdat={mdat:?})"
    );

    // Progress events were emitted.
    assert!(
        all_events
            .iter()
            .any(|e| matches!(e, AppEvent::RecordingProgress(_))),
        "expected RecordingProgress events"
    );
    assert!(
        all_events
            .iter()
            .any(|e| matches!(e, AppEvent::RecordingFinalized { .. }))
    );

    // Journal session is completed with 3 sealed segments.
    let db = Db::open(&paths.db_path).expect("reopen db");
    let session = db
        .get_session(&handle.session_id)
        .expect("read session")
        .expect("session row");
    assert_eq!(session.status, "completed");
    let segments: Vec<Value> = serde_json::from_str(&session.segments_json).unwrap();
    assert_eq!(segments.len(), 3);
    assert!(db.list_open_sessions().unwrap().is_empty());
    drop(db);

    // Supervisor returned to idle after the terminal state.
    wait_until(&service, Duration::from_secs(5), |s, _| {
        s.state == RecordingState::Idle
    });
    service.shutdown();
}

#[test]
fn cancel_discards_partial_recording() {
    let dir = tempfile::tempdir().unwrap();
    let paths = AppPaths::at(dir.path());
    let service = AppService::open(paths.clone()).expect("open service");
    let handle = service
        .start_recording(lavfi_plan("Cancel me"), Some(test_source()))
        .expect("start");
    wait_until(&service, Duration::from_secs(40), |s, _| {
        s.state == RecordingState::Recording
    });
    std::thread::sleep(Duration::from_millis(300));
    service.cancel_recording().expect("cancel");
    wait_until(&service, Duration::from_secs(20), |s, _| {
        s.state == RecordingState::Idle
    });
    assert!(service.get_asset(&handle.asset_id).unwrap().is_none());
    let folder = service
        .library_root()
        .join("recordings")
        .join(&handle.asset_id);
    assert!(!folder.exists(), "cancelled work folder must be removed");
    let db = Db::open(&paths.db_path).unwrap();
    let session = db.get_session(&handle.session_id).unwrap().unwrap();
    assert_eq!(session.status, "failed");
    assert_eq!(session.error.as_deref(), Some("cancelled"));
    drop(db);
    service.shutdown();
}

fn render_lavfi_segment(ffmpeg: &Path, out: &Path) {
    let spec = SegmentSpec {
        source: SegmentSource::Lavfi {
            width: 320,
            height: 180,
            fps: 30,
            duration_s: 0.8,
            with_audio: false,
            realtime: false,
        },
        fps: 30,
        cursor: false,
        encoder: Encoder::X264,
        quality: Quality::Small,
        audio_pipes: Vec::new(),
        output: out.to_path_buf(),
    };
    let args = segment_args(&spec).expect("segment args");
    let mut child = spawn_guarded(ffmpeg, &args, false).expect("spawn ffmpeg");
    let status = child
        .wait_timeout(Duration::from_secs(30))
        .expect("wait ffmpeg")
        .expect("ffmpeg exited");
    assert!(status.success(), "ffmpeg segment failed: {status}");
}

#[test]
fn reconcile_recovers_interrupted_session_and_marks_broken_one_failed() {
    let dir = tempfile::tempdir().unwrap();
    let paths = AppPaths::at(dir.path());
    paths.ensure_dirs().unwrap();
    let library = paths.default_library_root.clone();
    let tools = locate_tools();

    // --- A recoverable interrupted session: two sealed MKV segments, journal says "recording".
    let asset_id = rustycorder_core::new_id();
    let session_id = rustycorder_core::new_id();
    let work_rel = format!("recordings/{asset_id}/work");
    let work_dir = library.join("recordings").join(&asset_id).join("work");
    fs::create_dir_all(&work_dir).unwrap();
    render_lavfi_segment(&tools.ffmpeg, &work_dir.join("seg-0001.mkv"));
    render_lavfi_segment(&tools.ffmpeg, &work_dir.join("seg-0002.mkv"));
    let plan = lavfi_plan("Recovered test");
    let plan_json = serde_json::json!({
        "v": 1,
        "plan": plan,
        "asset_name": "Recovered test",
        "final_file_name": "Recovered test.mp4",
        "audio_streams": 0,
    })
    .to_string();

    // --- A broken session with no segments at all.
    let broken_asset = rustycorder_core::new_id();
    let broken_session = rustycorder_core::new_id();
    let broken_work_rel = format!("recordings/{broken_asset}/work");
    fs::create_dir_all(library.join("recordings").join(&broken_asset).join("work")).unwrap();

    {
        let mut db = Db::open(&paths.db_path).unwrap();
        db.start_session(&RecordingSessionRow {
            id: session_id.clone(),
            asset_id: asset_id.clone(),
            plan_json,
            work_dir_rel: work_rel,
            segments_json: "[]".to_string(),
            status: "recording".to_string(),
            error: None,
            started_at_ms: rustycorder_core::now_ms() - 60_000,
            ended_at_ms: None,
        })
        .unwrap();
        db.start_session(&RecordingSessionRow {
            id: broken_session.clone(),
            asset_id: broken_asset.clone(),
            plan_json: "{}".to_string(),
            work_dir_rel: broken_work_rel,
            segments_json: "[]".to_string(),
            status: "recording".to_string(),
            error: None,
            started_at_ms: rustycorder_core::now_ms() - 30_000,
            ended_at_ms: None,
        })
        .unwrap();
    }

    // --- Open the service: reconcile runs before the UI would see the library.
    let service = AppService::open(paths.clone()).expect("open service");
    let mut events = Vec::new();
    service.events().try_drain(&mut events);

    assert!(
        events.iter().any(|e| matches!(
            e,
            AppEvent::Toast { level: ToastLevel::Success, message } if message.contains("Recovered an interrupted recording")
        )),
        "expected success toast, got {events:?}"
    );
    assert!(
        events.iter().any(|e| matches!(
            e,
            AppEvent::Toast { level: ToastLevel::Warning, message } if message.contains("Could not recover")
        )),
        "expected warning toast for the broken session, got {events:?}"
    );
    assert!(events.iter().any(|e| matches!(e, AppEvent::LibraryChanged)));

    // Recovered asset.
    let asset = service
        .get_asset(&asset_id)
        .expect("db read")
        .expect("recovered asset row");
    assert_eq!(asset.name, "Recovered test");
    assert_eq!(asset.kind, AssetKind::Recording);
    assert_eq!((asset.width, asset.height), (Some(320), Some(180)));
    assert_eq!(asset.fps.map(|f| f.round()), Some(30.0));
    assert_eq!(asset.vcodec.as_deref(), Some("h264"));
    let duration = asset.duration_ms.expect("duration");
    assert!(
        (1000..=2600).contains(&duration),
        "unexpected recovered duration {duration}"
    );
    let final_path = service.asset_abs_path(&asset).unwrap();
    assert!(
        final_path.is_file(),
        "recovered MP4 must exist at {final_path:?}"
    );
    assert!(asset.rel_path.ends_with("Recovered test.mp4"));
    assert_eq!(fs::metadata(&final_path).unwrap().len(), asset.bytes);
    assert!(work_dir.join("seg-0001.mkv").is_file());
    assert!(!work_dir.join("recovered.part.mp4").exists());

    // Broken session has no asset.
    assert!(service.get_asset(&broken_asset).unwrap().is_none());

    let db = Db::open(&paths.db_path).unwrap();
    let recovered = db.get_session(&session_id).unwrap().unwrap();
    assert_eq!(recovered.status, "recovered");
    assert!(recovered.ended_at_ms.is_some());
    let broken = db.get_session(&broken_session).unwrap().unwrap();
    assert_eq!(broken.status, "failed");
    assert!(
        broken
            .error
            .as_deref()
            .unwrap_or_default()
            .contains("no usable segments")
    );
    assert!(db.list_open_sessions().unwrap().is_empty());
    drop(db);

    // Reopening again must not duplicate anything.
    drop(service);
    let service = AppService::open(paths.clone()).expect("reopen service");
    assert!(service.list_assets(&Default::default()).unwrap().len() == 1);
    service.shutdown();
}

#[test]
fn cli_lavfi_record_then_library_lists_it() {
    let dir = tempfile::tempdir().unwrap();
    let data_dir = dir.path().join("profile");
    let out = dir.path().join("copy").join("cli.mp4");
    let stats = dir.path().join("copy").join("stats.json");

    let code = cli::run(&[
        "record".into(),
        "--lavfi".into(),
        "--lavfi-audio".into(),
        "--seconds".into(),
        "1.0".into(),
        "--name".into(),
        "CLI test".into(),
        "--out".into(),
        out.to_string_lossy().into_owned(),
        "--stats".into(),
        stats.to_string_lossy().into_owned(),
        "--data-dir".into(),
        data_dir.to_string_lossy().into_owned(),
    ]);
    assert_eq!(code, 0, "record command must succeed");
    assert!(out.is_file(), "copied MP4 must exist");
    let stats_json: Value = serde_json::from_slice(&fs::read(&stats).unwrap()).unwrap();
    assert_eq!(stats_json["name"], "CLI test");
    assert_eq!(stats_json["width"], 640);
    assert_eq!(stats_json["height"], 360);
    assert_eq!(stats_json["vcodec"], "h264");
    assert_eq!(stats_json["acodec"], "aac");
    assert!(stats_json["duration_ms"].as_i64().unwrap() >= 500);

    // The library command lists the recorded asset from the same isolated profile.
    let code = cli::run(&[
        "library".into(),
        "--data-dir".into(),
        data_dir.to_string_lossy().into_owned(),
    ]);
    assert_eq!(code, 0);
    let db = Db::open(&data_dir.join("rustycorder.db")).unwrap();
    let assets = db.list_assets(&Default::default()).unwrap();
    assert_eq!(assets.len(), 1);
    assert_eq!(assets[0].name, "CLI test");
    assert_eq!(assets[0].kind, AssetKind::Recording);
    drop(db);

    // Probe works without touching the real profile when given a data dir.
    let code = cli::run(&[
        "probe".into(),
        "--data-dir".into(),
        dir.path()
            .join("probe-profile")
            .to_string_lossy()
            .into_owned(),
    ]);
    assert_eq!(code, 0);
}

/// Periodic progress ticks must not clone a full snapshot into `StateChanged`: while the
/// recording stays in `Recording` with no commands, only `RecordingProgress` events are emitted
/// (with monotonically increasing `elapsed_ms`), and the shared snapshot still tracks elapsed.
#[test]
fn progress_ticks_do_not_emit_state_changed_while_recording() {
    let dir = tempfile::tempdir().unwrap();
    let service = AppService::open(AppPaths::at(dir.path())).expect("open service");
    let _handle = service
        .start_recording(lavfi_plan("Tick test"), Some(test_source()))
        .expect("start recording");
    let _ = wait_until(&service, Duration::from_secs(40), |s, _| {
        s.state == RecordingState::Recording || s.state == RecordingState::Failed
    });
    assert_eq!(
        service.snapshot().state,
        RecordingState::Recording,
        "arming failed: {:?}",
        service.snapshot().last_error
    );
    // Let the Recording transition event land, then discard everything queued so far.
    std::thread::sleep(Duration::from_millis(150));
    let mut stale = Vec::new();
    service.events().try_drain(&mut stale);

    // No commands for ~4 progress periods: only RecordingProgress may arrive.
    let started = Instant::now();
    let mut events = Vec::new();
    let mut chunk = Vec::new();
    while started.elapsed() < Duration::from_millis(1100) {
        chunk.clear();
        let _ = service
            .events()
            .wait_timeout(&mut chunk, Duration::from_millis(50));
        events.append(&mut chunk);
    }
    let progress: Vec<u64> = events
        .iter()
        .filter_map(|event| match event {
            AppEvent::RecordingProgress(p) => Some(p.elapsed_ms),
            _ => None,
        })
        .collect();
    assert!(
        progress.len() >= 2,
        "expected periodic RecordingProgress ticks, got {events:?}"
    );
    assert!(
        progress.windows(2).all(|pair| pair[1] >= pair[0]),
        "progress elapsed_ms must be monotonic: {progress:?}"
    );
    let last = *progress.last().unwrap();
    assert!(
        service.snapshot().elapsed_ms >= last,
        "shared snapshot elapsed_ms ({}) must track the latest tick ({last})",
        service.snapshot().elapsed_ms
    );
    assert!(
        !events
            .iter()
            .any(|event| matches!(event, AppEvent::StateChanged(_))),
        "progress ticks must not emit full StateChanged snapshots: {events:?}"
    );

    service.stop_recording().expect("stop");
    let _ = wait_until(&service, Duration::from_secs(40), |s, events| {
        has_finalized(events).is_some() || s.state == RecordingState::Failed
    });
    assert_ne!(
        service.snapshot().state,
        RecordingState::Failed,
        "finalize failed: {:?}",
        service.snapshot().last_error
    );
}
