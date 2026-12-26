//! End-to-end tests for the editor backend, export pipeline and bundle
//! wrappers through [`AppService`] and the headless CLI.
//!
//! Everything runs against isolated temp profiles (`AppPaths::at(tempdir)`)
//! and synthetic `lavfi` sources (paced 320x180 / 640x360 test patterns); the
//! real library, real monitors and real audio devices are never touched.

use std::ffi::OsString;
use std::fs;
use std::time::{Duration, Instant};

use rustycorder_app::events::{AppEvent, RecordingSnapshot};
use rustycorder_app::library::{CAMERA_TRACK_NAME, sha256_file, sha256_hex};
use rustycorder_app::paths::AppPaths;
use rustycorder_app::service::AppService;
use rustycorder_app::{AppError, TestSource, cli};
use rustycorder_core::{
    AssetKind, CameraSource, CapturePlan, Edl, EdlError, MonitorRef, NormRect, Overlay,
    OverlayKind, Quality, RecordingState, TimeRange,
};
use rustycorder_media::{
    FfmpegSearch, FfmpegTools, ProbeInfo, ProbeStream, run_capture, run_probe,
};
use rustycorder_store::{AssetFilter, Db, ImportDisposition, StoreError};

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

fn test_source() -> TestSource {
    TestSource {
        width: 320,
        height: 180,
        realtime: true,
        with_audio: true,
    }
}

fn locate_tools() -> FfmpegTools {
    FfmpegTools::locate(&FfmpegSearch::default()).expect("FFmpeg 9.x on PATH is required for tests")
}

/// Drains events until `pred` holds or `timeout` elapses; panics on timeout.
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

fn has_finalized(events: &[AppEvent]) -> Option<String> {
    events.iter().find_map(|event| match event {
        AppEvent::RecordingFinalized { asset_id, .. } => Some(asset_id.clone()),
        _ => None,
    })
}

/// Records a short synthetic clip through the real supervisor pipeline and
/// returns its asset id once the finalized MP4 row is in the library.
fn record_clip(service: &AppService, name: &str, duration: Duration) -> String {
    let mut plan = CapturePlan::monitor(synthetic_monitor());
    plan.fps = 30;
    plan.cursor = false;
    plan.quality = Quality::Balanced;
    plan.output_name = Some(name.to_string());
    let handle = service
        .start_recording(plan, Some(test_source()))
        .expect("start recording");
    wait_until(service, Duration::from_secs(60), |snapshot, _| {
        matches!(
            snapshot.state,
            RecordingState::Recording | RecordingState::Failed
        )
    });
    assert_eq!(
        service.snapshot().state,
        RecordingState::Recording,
        "recording failed to arm: {:?}",
        service.snapshot().last_error
    );
    std::thread::sleep(duration);
    service.stop_recording().expect("stop recording");
    let events = wait_until(service, Duration::from_secs(60), |snapshot, events| {
        has_finalized(events).is_some() || snapshot.state == RecordingState::Failed
    });
    assert_ne!(
        service.snapshot().state,
        RecordingState::Failed,
        "finalize failed: {:?}",
        service.snapshot().last_error
    );
    assert_eq!(
        has_finalized(&events).as_deref(),
        Some(handle.asset_id.as_str()),
        "RecordingFinalized event must be emitted"
    );
    wait_until(service, Duration::from_secs(5), |snapshot, _| {
        snapshot.state == RecordingState::Idle
    });
    handle.asset_id
}

fn probe_output(tools: &FfmpegTools, path: &std::path::Path) -> ProbeInfo {
    run_probe(tools, path, Duration::from_secs(30))
        .unwrap_or_else(|err| panic!("probe {} failed: {err}", path.display()))
}

fn streams_of<'a>(info: &'a ProbeInfo, codec_type: &str) -> Vec<&'a ProbeStream> {
    info.streams
        .iter()
        .filter(|stream| stream.codec_type == codec_type)
        .collect()
}

fn assert_h264_aac(info: &ProbeInfo, width: u32, height: u32) {
    let video = streams_of(info, "video");
    assert_eq!(video.len(), 1, "expected one video stream: {info:?}");
    assert_eq!(video[0].codec_name.as_deref(), Some("h264"));
    assert_eq!(
        (video[0].width, video[0].height),
        (Some(width), Some(height))
    );
    let audio = streams_of(info, "audio");
    assert_eq!(audio.len(), 1, "expected one audio stream: {info:?}");
    assert_eq!(audio[0].codec_name.as_deref(), Some("aac"));
}

fn history_len(service: &AppService, asset_id: &str) -> usize {
    service.list_exports(asset_id).expect("list exports").len()
}

// ---------------------------------------------------------------------------
// 1. Editor model: defaults, save, revision conflicts, invalid EDL
// ---------------------------------------------------------------------------

#[test]
fn open_editor_defaults_save_and_conflicts() {
    let dir = tempfile::tempdir().expect("tempdir");
    let paths = AppPaths::at(dir.path());
    let service = AppService::open(paths.clone()).expect("open service");
    let asset_id = record_clip(&service, "Fuente", Duration::from_millis(1_200));

    let asset = service
        .get_asset(&asset_id)
        .expect("get asset")
        .expect("asset row");
    let duration = asset.duration_ms.expect("duration");
    assert!(duration > 500, "recorded duration too short: {duration}");
    assert_eq!(asset.width, Some(320));
    assert_eq!(asset.height, Some(180));
    assert_eq!(asset.vcodec.as_deref(), Some("h264"));
    assert_eq!(asset.acodec.as_deref(), Some("aac"));

    // Default document for a recording without a stored edit.
    let doc = service.open_editor(&asset_id).expect("open editor");
    assert_eq!(doc.asset_id, asset_id);
    assert_eq!(doc.asset_name, "Fuente");
    assert_eq!(doc.revision, None);
    assert_eq!(doc.audio_tracks, 1);
    assert!(!doc.has_camera);
    assert_eq!(
        doc.edl.keep,
        vec![TimeRange {
            in_ms: 0,
            out_ms: duration
        }]
    );
    assert_eq!(doc.edl.v, 1);
    assert_eq!(doc.edl.source.asset_id, asset_id);
    assert_eq!(doc.edl.source.duration_ms, duration);
    assert_eq!(doc.edl.source.width, 320);
    assert_eq!(doc.edl.source.height, 180);
    assert!(
        (doc.edl.source.fps - 30.0).abs() < 0.01,
        "fps {}",
        doc.edl.source.fps
    );
    assert_eq!(doc.edl.source.audio, vec!["mic".to_string()]);
    assert_eq!(doc.edl.source.camera, None);
    assert_eq!(doc.edl.crop, None);
    assert!(doc.edl.overlays.is_empty());
    assert_eq!(doc.edl.volume.mic, 1.0);
    assert_eq!(doc.edl.volume.system, 1.0);
    assert_eq!(doc.edl.output.preset, "mp4-high");

    // Save the first revision with a trimmed keep range.
    let trim_out = 1_000.min(duration / 2);
    let mut edit = doc.edl.clone();
    edit.keep = vec![TimeRange {
        in_ms: 0,
        out_ms: trim_out,
    }];
    let saved = service
        .save_edit(&asset_id, doc.revision, &edit)
        .expect("save revision 1");
    assert_eq!(saved.asset_id, asset_id);
    assert_eq!(saved.revision, 1);
    assert_eq!(
        saved.edl_json,
        serde_json::to_string(&edit.normalize().unwrap()).unwrap()
    );

    // Reopen: stored normalized EDL + revision 1.
    let reopened = service.open_editor(&asset_id).expect("reopen editor");
    assert_eq!(reopened.revision, Some(1));
    assert_eq!(
        reopened.edl.keep,
        vec![TimeRange {
            in_ms: 0,
            out_ms: trim_out
        }]
    );
    assert_eq!(reopened.edl, edit.normalize().unwrap());
    assert_eq!(reopened.asset_name, "Fuente");
    assert_eq!(reopened.audio_tracks, 1);
    assert!(!reopened.has_camera);

    // Some(1) -> revision 2.
    let saved2 = service
        .save_edit(&asset_id, Some(1), &reopened.edl)
        .expect("save revision 2");
    assert_eq!(saved2.revision, 2);

    // Stale Some(1) -> RevisionConflict { expected: 1, actual: 2 }.
    let stale = service
        .save_edit(&asset_id, Some(1), &edit)
        .expect_err("stale revision must conflict");
    match &stale {
        AppError::Store(StoreError::RevisionConflict {
            asset_id: conflict_asset,
            expected,
            actual,
        }) => {
            assert_eq!(conflict_asset, &asset_id);
            assert_eq!((*expected, *actual), (1, 2));
        }
        other => panic!("expected RevisionConflict(1,2), got {other:?}"),
    }

    // None means "create"; an existing row conflicts with expected 0, actual 2.
    let create_again = service
        .save_edit(&asset_id, None, &edit)
        .expect_err("second create must conflict");
    match &create_again {
        AppError::Store(StoreError::RevisionConflict {
            expected, actual, ..
        }) => {
            assert_eq!((*expected, *actual), (0, 2));
        }
        other => panic!("expected RevisionConflict(0,2), got {other:?}"),
    }

    // Invalid EDLs are rejected before touching the database.
    let mut empty_keep = reopened.edl.clone();
    empty_keep.keep.clear();
    let err = service
        .save_edit(&asset_id, Some(2), &empty_keep)
        .expect_err("empty keep must not save");
    assert!(matches!(err, AppError::Edl(EdlError::EmptyKeep)), "{err:?}");

    let mut out_of_range = reopened.edl.clone();
    out_of_range.keep = vec![TimeRange {
        in_ms: 0,
        out_ms: duration + 1,
    }];
    let err = service
        .save_edit(&asset_id, Some(2), &out_of_range)
        .expect_err("out-of-range keep must not save");
    assert!(
        matches!(err, AppError::Edl(EdlError::InvalidRange)),
        "{err:?}"
    );

    // DB is unchanged: still revision 2 with the trimmed keep.
    let after = service.open_editor(&asset_id).expect("open after errors");
    assert_eq!(after.revision, Some(2));
    assert_eq!(after.edl.keep, reopened.edl.keep);
    assert_eq!(after.edl, reopened.edl);

    // Unknown asset id and non-recording rows are rejected as invalid input.
    let missing = service
        .open_editor("no-such-asset")
        .expect_err("unknown asset must fail");
    assert!(matches!(missing, AppError::InvalidInput(_)), "{missing:?}");
    let bad_save = service
        .save_edit("no-such-asset", None, &edit)
        .expect_err("unknown asset save must fail");
    assert!(
        matches!(bad_save, AppError::InvalidInput(_)),
        "{bad_save:?}"
    );

    service.shutdown();
}

// ---------------------------------------------------------------------------
// 2. Export: trim fast path, new library asset, exports history
// ---------------------------------------------------------------------------

#[test]
fn export_trim_fast_path_creates_library_asset_and_history() {
    let dir = tempfile::tempdir().expect("tempdir");
    let paths = AppPaths::at(dir.path());
    let service = AppService::open(paths.clone()).expect("open service");
    let asset_id = record_clip(&service, "Fuente", Duration::from_millis(1_400));

    let source_before = service
        .get_asset(&asset_id)
        .expect("get source")
        .expect("source row");
    let duration = source_before.duration_ms.expect("source duration");
    let source_path = service.asset_abs_path(&source_before).expect("source path");
    let source_file_before = fs::read(&source_path).expect("read source file");

    let doc = service.open_editor(&asset_id).expect("open editor");
    let trim_out = 1_000.min(duration / 2);
    let mut edl = doc.edl.clone();
    edl.keep = vec![TimeRange {
        in_ms: 0,
        out_ms: trim_out,
    }];
    let saved = service
        .save_edit(&asset_id, doc.revision, &edl)
        .expect("save trim edit");
    assert_eq!(saved.revision, 1);

    // Clear queued events so the export's LibraryChanged is observed directly.
    let mut discarded = Vec::new();
    service.events().try_drain(&mut discarded);

    let exported = service
        .export_edit(&asset_id, &edl, Some("Cut clip"))
        .expect("export trimmed clip");
    let mut events = Vec::new();
    service.events().try_drain(&mut events);
    assert!(
        events.contains(&AppEvent::LibraryChanged),
        "expected LibraryChanged, got {events:?}"
    );
    assert!(
        !events
            .iter()
            .any(|event| matches!(event, AppEvent::Toast { .. })),
        "export_edit must not emit toasts: {events:?}"
    );

    let asset = &exported.asset;
    assert_eq!(asset.name, "Cut clip");
    assert_eq!(asset.kind, AssetKind::Recording);
    assert_eq!(asset.project_id, source_before.project_id);
    assert_eq!(
        asset.rel_path,
        format!("recordings/{}/Cut clip.mp4", asset.id)
    );
    assert_eq!(
        exported.path,
        service.asset_abs_path(asset).expect("exported path")
    );
    assert!(exported.path.is_file(), "exported MP4 missing");
    assert!(
        exported
            .path
            .starts_with(service.library_root().join("recordings"))
    );
    assert_eq!(
        asset.bytes,
        fs::metadata(&exported.path).expect("metadata").len()
    );
    let sha = sha256_file(&exported.path).expect("hash output");
    assert_eq!(sha.len(), 64);
    assert_eq!(asset.sha256.as_deref(), Some(sha.as_str()));
    let out_duration = asset.duration_ms.expect("exported duration");
    assert!(
        (out_duration - trim_out).abs() <= 250,
        "expected ~{trim_out} ms, got {out_duration} ms"
    );
    assert_eq!(asset.width, Some(320));
    assert_eq!(asset.height, Some(180));
    assert_eq!(asset.fps.map(|fps| fps.round()), Some(30.0));
    assert_eq!(asset.vcodec.as_deref(), Some("h264"));
    assert_eq!(asset.acodec.as_deref(), Some("aac"));
    assert_eq!(asset.thumb_rel_path, None);
    assert_eq!(asset.deleted_at_ms, None);
    assert!(asset.created_at_ms > 0);
    assert_eq!(asset.created_at_ms, asset.updated_at_ms);

    // Real ffprobe facts of the exported MP4.
    let tools = locate_tools();
    let info = probe_output(&tools, &exported.path);
    assert!(
        (info.duration_ms - out_duration).abs() <= 100,
        "probe {} vs row {out_duration}",
        info.duration_ms
    );
    assert_h264_aac(&info, 320, 180);

    // Source asset row and source file are untouched.
    assert_eq!(
        service.get_asset(&asset_id).expect("get source"),
        Some(source_before.clone())
    );
    assert_eq!(
        fs::read(&source_path).expect("read source again"),
        source_file_before
    );

    // Export history row.
    let exports = service.list_exports(&asset_id).expect("list exports");
    assert_eq!(exports.len(), 1);
    let row = &exports[0];
    assert_eq!(row.id, exported.export_id);
    assert_eq!(row.asset_id, asset_id);
    assert_eq!(row.result_asset_id.as_deref(), Some(asset.id.as_str()));
    assert_eq!(row.preset, "mp4-high");
    assert!(
        row.ffmpeg_version.starts_with("9."),
        "unexpected ffmpeg version {}",
        row.ffmpeg_version
    );
    let normalized_json = serde_json::to_string(&edl.normalize().unwrap()).unwrap();
    assert_eq!(row.edl_sha256, sha256_hex(normalized_json.as_bytes()));
    assert!(row.created_at_ms > 0);

    // New row is retrievable and listed alongside the source.
    assert_eq!(
        service.get_asset(&asset.id).expect("get exported"),
        Some(asset.clone())
    );
    let listed = service
        .list_assets(&AssetFilter::default())
        .expect("list assets");
    let listed_ids: Vec<&str> = listed.iter().map(|item| item.id.as_str()).collect();
    assert!(listed_ids.contains(&asset_id.as_str()));
    assert!(listed_ids.contains(&asset.id.as_str()));
    assert_eq!(listed.len(), 2);

    // Persisted in SQLite after closing the service.
    service.shutdown();
    drop(service);
    let db = Db::open(&paths.db_path).expect("reopen db");
    assert_eq!(db.list_exports(&asset_id).expect("db exports"), exports);
    assert_eq!(
        db.get_asset(&asset.id).expect("db exported asset"),
        Some(asset.clone())
    );
    drop(db);
}

// ---------------------------------------------------------------------------
// 3. Export: cut + crop + camera overlay + volume wiring
// ---------------------------------------------------------------------------

#[test]
fn export_cut_crop_camera_volume_wiring() {
    let dir = tempfile::tempdir().expect("tempdir");
    let paths = AppPaths::at(dir.path());
    let service = AppService::open(paths.clone()).expect("open service");
    let asset_id = record_clip(&service, "Fuente", Duration::from_millis(2_600));
    let source = service
        .get_asset(&asset_id)
        .expect("get asset")
        .expect("asset row");
    let duration = source.duration_ms.expect("duration");
    assert!(
        duration >= 1_800,
        "recording too short for two keep intervals: {duration} ms"
    );

    // Write a synthetic red camera track beside the recording's work files.
    let tools = locate_tools();
    let cam_path = service
        .library_root()
        .join("recordings")
        .join(&asset_id)
        .join("work")
        .join(CAMERA_TRACK_NAME);
    fs::create_dir_all(cam_path.parent().expect("cam parent")).expect("create work dir");
    let duration_s = format!("{:.3}", duration as f64 / 1000.0);
    let cam_input = format!("color=c=red:size=100x60:rate=30:duration={duration_s}");
    let cam_args: Vec<OsString> = [
        "-hide_banner",
        "-nostdin",
        "-loglevel",
        "error",
        "-y",
        "-f",
        "lavfi",
        "-i",
        cam_input.as_str(),
        "-c:v",
        "libx264",
        "-preset",
        "ultrafast",
        "-pix_fmt",
        "yuv420p",
        cam_path.to_str().expect("utf8 cam path"),
    ]
    .map(OsString::from)
    .to_vec();
    let rendered = run_capture(&tools.ffmpeg, &cam_args, Duration::from_secs(30))
        .expect("render camera fixture");
    assert!(
        rendered.status.success(),
        "camera fixture failed: {}",
        String::from_utf8_lossy(&rendered.stderr)
    );

    // open_editor now detects the camera track and exposes it in the source.
    let doc = service.open_editor(&asset_id).expect("open editor");
    assert!(doc.has_camera, "cam.mkv must be detected");
    let camera = doc
        .edl
        .source
        .camera
        .clone()
        .expect("default EDL carries camera source");
    assert_eq!(camera.file, "work/cam.mkv");
    assert_eq!(camera.duration_ms, duration);
    assert_eq!(doc.audio_tracks, 1);

    let mut edl = doc.edl.clone();
    edl.keep = vec![
        TimeRange {
            in_ms: 0,
            out_ms: 700,
        },
        TimeRange {
            in_ms: 1_000,
            out_ms: 1_700,
        },
    ];
    edl.crop = Some(NormRect {
        x: 0.25,
        y: 0.25,
        w: 0.5,
        h: 0.5,
    });
    edl.overlays = vec![Overlay {
        kind: OverlayKind::Camera,
        file: camera.file.clone(),
        rect: NormRect {
            x: 0.7,
            y: 0.7,
            w: 0.25,
            h: 0.25,
        },
        visible: true,
    }];
    edl.volume.mic = 0.5;
    let exported = service
        .export_edit(&asset_id, &edl, Some("Editado"))
        .expect("export cut+crop+camera+volume");

    // 320x180 cropped to 50% => 160x90; two 700 ms keep ranges => ~1400 ms.
    let info = probe_output(&tools, &exported.path);
    assert_h264_aac(&info, 160, 90);
    assert!(
        (info.duration_ms - 1_400).abs() <= 350,
        "expected ~1400 ms after cut, got {} ms",
        info.duration_ms
    );
    assert_eq!(exported.asset.duration_ms, Some(info.duration_ms));
    assert_eq!(exported.asset.width, Some(160));
    assert_eq!(exported.asset.height, Some(90));
    assert_eq!(exported.asset.name, "Editado");
    assert_eq!(
        exported.asset.rel_path,
        format!("recordings/{}/Editado.mp4", exported.asset.id)
    );

    let exports = service.list_exports(&asset_id).expect("list exports");
    assert_eq!(exports.len(), 1);
    assert_eq!(exports[0].id, exported.export_id);
    assert_eq!(
        exports[0].result_asset_id.as_deref(),
        Some(exported.asset.id.as_str())
    );
    assert_eq!(exports[0].preset, "mp4-high");

    // The source asset row still describes the untouched source recording.
    assert_eq!(service.get_asset(&asset_id).unwrap(), Some(source));

    service.shutdown();
}

// ---------------------------------------------------------------------------
// 4. Missing camera ignored; unsafe overlay/camera paths rejected
// ---------------------------------------------------------------------------

#[test]
fn missing_camera_is_ignored_and_unsafe_paths_are_rejected() {
    let dir = tempfile::tempdir().expect("tempdir");
    let paths = AppPaths::at(dir.path());
    let service = AppService::open(paths.clone()).expect("open service");
    let asset_id = record_clip(&service, "Fuente", Duration::from_millis(1_200));
    let asset = service
        .get_asset(&asset_id)
        .expect("get asset")
        .expect("asset row");
    let duration = asset.duration_ms.expect("duration");

    let doc = service.open_editor(&asset_id).expect("open editor");
    assert!(!doc.has_camera);
    assert_eq!(doc.edl.source.camera, None);
    assert!(
        !service
            .library_root()
            .join("recordings")
            .join(&asset_id)
            .join("work")
            .join(CAMERA_TRACK_NAME)
            .exists(),
        "test expects no cam.mkv"
    );

    // A visible camera overlay whose file does not exist is ignored instead of
    // failing the export; the stored default edit is used as-is.
    let mut edl = doc.edl.clone();
    edl.overlays = vec![Overlay {
        kind: OverlayKind::Camera,
        file: "work/cam.mkv".to_owned(),
        rect: NormRect {
            x: 0.7,
            y: 0.7,
            w: 0.25,
            h: 0.25,
        },
        visible: true,
    }];
    let exported = service
        .export_edit(&asset_id, &edl, Some("Sin camara"))
        .expect("missing camera file must not fail the export");
    let tools = locate_tools();
    let info = probe_output(&tools, &exported.path);
    assert_h264_aac(&info, 320, 180);
    assert!(
        (info.duration_ms - duration).abs() <= 300,
        "full export duration {} vs source {duration}",
        info.duration_ms
    );
    assert_eq!(exported.asset.vcodec.as_deref(), Some("h264"));
    assert_eq!(exported.asset.acodec.as_deref(), Some("aac"));

    // Unsafe overlay file (`..` traversal) is rejected before any DB/FFmpeg work.
    let assets_before = service
        .count_assets(&AssetFilter::default())
        .expect("count assets");
    let exports_before = history_len(&service, &asset_id);
    let mut unsafe_edl = doc.edl.clone();
    unsafe_edl.overlays = vec![Overlay {
        kind: OverlayKind::Camera,
        file: "../evil.mkv".to_owned(),
        rect: NormRect {
            x: 0.7,
            y: 0.7,
            w: 0.25,
            h: 0.25,
        },
        visible: true,
    }];
    let save_err = service
        .save_edit(&asset_id, doc.revision, &unsafe_edl)
        .expect_err("unsafe overlay must not save");
    assert!(
        matches!(save_err, AppError::Edl(EdlError::UnsafeFile)),
        "unexpected: {save_err:?}"
    );
    let export_err = service
        .export_edit(&asset_id, &unsafe_edl, Some("Evil"))
        .expect_err("unsafe overlay must not export");
    assert!(
        matches!(export_err, AppError::Edl(EdlError::UnsafeFile)),
        "unexpected: {export_err:?}"
    );

    // An unsafe camera source path is rejected by normalization too.
    let mut unsafe_camera = doc.edl.clone();
    unsafe_camera.source.camera = Some(CameraSource {
        file: "../evil.mkv".to_owned(),
        duration_ms: duration,
    });
    let camera_err = service
        .export_edit(&asset_id, &unsafe_camera, None)
        .expect_err("unsafe camera source must not export");
    assert!(
        matches!(camera_err, AppError::Edl(EdlError::UnsafeFile)),
        "unexpected: {camera_err:?}"
    );

    // No rows, history entries or edit revisions changed.
    assert_eq!(
        service.count_assets(&AssetFilter::default()).unwrap(),
        assets_before
    );
    assert_eq!(history_len(&service, &asset_id), exports_before);
    let reopened = service.open_editor(&asset_id).expect("reopen editor");
    assert_eq!(reopened.revision, doc.revision);
    assert!(reopened.edl.overlays.is_empty());
    assert_eq!(reopened.edl.source.camera, None);

    service.shutdown();
}

// ---------------------------------------------------------------------------
// 5. Bundle wrappers through AppService: project + library round trip
// ---------------------------------------------------------------------------

#[test]
fn bundles_via_service_round_trip() {
    let dir = tempfile::tempdir().expect("tempdir");
    let paths = AppPaths::at(dir.path());
    let service = AppService::open(paths.clone()).expect("open service");
    let asset_id = record_clip(&service, "Clase 1", Duration::from_millis(1_200));
    let source_asset = service
        .get_asset(&asset_id)
        .expect("get asset")
        .expect("asset row");
    let project = service
        .create_project("Curso", "descripcion")
        .expect("create project");
    let moved = service
        .move_asset_to_project(&asset_id, Some(&project.id))
        .expect("move asset into project");
    assert_eq!(moved.project_id.as_deref(), Some(project.id.as_str()));

    // Persist a trimmed edit so the bundle also carries edit state.
    let doc = service.open_editor(&asset_id).expect("open editor");
    let mut edl = doc.edl.clone();
    let cut = 800.min(doc.edl.source.duration_ms / 2);
    edl.keep = vec![TimeRange {
        in_ms: 0,
        out_ms: cut,
    }];
    let saved = service
        .save_edit(&asset_id, doc.revision, &edl)
        .expect("save edit before bundle export");
    assert_eq!(saved.revision, 1);
    let normalized = edl.normalize().expect("normalized edit");

    let bundle_path = dir.path().join("curso.rcproj");
    let summary = service
        .export_project_bundle(&project.id, &bundle_path)
        .expect("export project bundle");
    assert_eq!(summary.scope, "project");
    assert_eq!(summary.project_count, 1);
    assert_eq!(summary.asset_count, 1);
    assert_eq!(summary.edit_count, 1);
    assert_eq!(summary.file_count, 1);
    assert!(summary.media_bytes > 0);
    assert_eq!(summary.path, bundle_path);
    assert!(bundle_path.is_file());

    // Same-profile probe: the project id exists locally (conflict) and the
    // media sha256 is already live (already present), so nothing would be added.
    let plan = service
        .probe_bundle(&bundle_path)
        .expect("probe project bundle in same profile");
    assert_eq!(plan.scope, "project");
    assert_eq!(plan.projects.len(), 1);
    assert!(
        plan.projects
            .iter()
            .all(|item| item.disposition == ImportDisposition::ConflictRenamed)
    );
    assert_eq!(plan.assets.len(), 1);
    assert_eq!(plan.assets[0].source_id, asset_id);
    assert_eq!(
        plan.assets[0].disposition,
        ImportDisposition::AlreadyPresent
    );
    assert_eq!(plan.edits, 0);

    // Importing into the same profile dedupes by sha256 and emits LibraryChanged.
    let mut discarded = Vec::new();
    service.events().try_drain(&mut discarded);
    let report = service
        .import_bundle(&bundle_path)
        .expect("import project bundle into same profile");
    assert!(report.assets_deduped >= 1, "report: {report:?}");
    assert_eq!(report.assets_added, 0);
    let mut events = Vec::new();
    service.events().try_drain(&mut events);
    assert!(
        events.contains(&AppEvent::LibraryChanged),
        "expected LibraryChanged after import, got {events:?}"
    );
    assert_eq!(history_len(&service, &asset_id), 0);
    assert_eq!(
        service.count_assets(&AssetFilter::default()).unwrap(),
        1,
        "deduped import must not add asset rows"
    );

    // Library scope bundle (includes the recording + edit, plus projects).
    let library_bundle = dir.path().join("library.rcproj");
    let lib_summary = service
        .export_library_bundle(&library_bundle)
        .expect("export library bundle");
    assert_eq!(lib_summary.scope, "library");
    assert!(lib_summary.asset_count >= 1);
    assert!(lib_summary.file_count >= 1);
    assert_eq!(lib_summary.edit_count, 1);
    assert_eq!(lib_summary.path, library_bundle);
    assert!(library_bundle.is_file());

    // Import the library bundle into a FRESH profile.
    let fresh_dir = tempfile::tempdir().expect("fresh tempdir");
    let fresh = AppService::open(AppPaths::at(fresh_dir.path())).expect("open fresh service");

    // A clean profile sees the project bundle as entirely new.
    let project_plan = fresh
        .probe_bundle(&bundle_path)
        .expect("probe project bundle in fresh profile");
    assert_eq!(project_plan.scope, "project");
    assert_eq!(project_plan.projects.len(), 1);
    assert!(
        project_plan
            .projects
            .iter()
            .all(|item| item.disposition == ImportDisposition::New)
    );
    assert_eq!(project_plan.assets.len(), 1);
    assert_eq!(project_plan.assets[0].source_id, asset_id);
    assert!(
        project_plan
            .assets
            .iter()
            .all(|item| item.disposition == ImportDisposition::New)
    );
    assert_eq!(project_plan.edits, 1);

    let fresh_plan = fresh
        .probe_bundle(&library_bundle)
        .expect("probe library bundle in fresh profile");
    assert_eq!(fresh_plan.scope, "library");
    assert_eq!(fresh_plan.assets.len(), lib_summary.asset_count as usize);
    assert!(
        fresh_plan
            .assets
            .iter()
            .all(|item| item.disposition == ImportDisposition::New)
    );
    assert!(
        fresh_plan
            .projects
            .iter()
            .all(|item| item.disposition == ImportDisposition::New)
    );
    assert_eq!(fresh_plan.edits, 1);

    let mut fresh_events = Vec::new();
    fresh.events().try_drain(&mut fresh_events);
    let fresh_report = fresh
        .import_bundle(&library_bundle)
        .expect("import library bundle into fresh profile");
    fresh.events().try_drain(&mut fresh_events);
    assert!(
        fresh_events.contains(&AppEvent::LibraryChanged),
        "expected LibraryChanged after fresh import, got {fresh_events:?}"
    );
    assert_eq!(fresh_report.assets_added, lib_summary.asset_count);
    assert!(fresh_report.projects_added >= 1);
    assert_eq!(fresh_report.edits_imported, 1);
    assert_eq!(fresh_report.assets_deduped, 0);

    // Imported asset row, file bytes, metadata and edit match the source.
    let imported = fresh
        .get_asset(&asset_id)
        .expect("get imported asset")
        .expect("imported asset row");
    assert_eq!(imported.kind, AssetKind::Recording);
    assert_eq!(imported.name, "Clase 1");
    assert_eq!(imported.project_id.as_deref(), Some(project.id.as_str()));
    assert_eq!(imported.duration_ms, source_asset.duration_ms);
    assert_eq!(imported.width, Some(320));
    assert_eq!(imported.height, Some(180));
    assert_eq!(imported.vcodec.as_deref(), Some("h264"));
    assert_eq!(imported.acodec.as_deref(), Some("aac"));
    assert_eq!(imported.sha256, source_asset.sha256);
    let imported_path = fresh.asset_abs_path(&imported).expect("imported path");
    assert!(imported_path.is_file(), "imported media missing");
    assert_eq!(
        sha256_file(&imported_path).expect("hash imported file"),
        source_asset.sha256.clone().expect("source sha")
    );
    let imported_project = fresh
        .get_project(&project.id)
        .expect("get imported project")
        .expect("imported project row");
    assert_eq!(imported_project.name, "Curso");
    assert_eq!(imported_project.description, "descripcion");

    let imported_doc = fresh.open_editor(&asset_id).expect("open imported edit");
    assert_eq!(imported_doc.revision, Some(1));
    assert_eq!(imported_doc.edl, normalized);
    assert_eq!(imported_doc.audio_tracks, 1);
    assert!(!imported_doc.has_camera);
    assert_eq!(imported_doc.asset_name, "Clase 1");

    // Probing the bundle again now reports the asset as already present.
    let after_plan = fresh
        .probe_bundle(&library_bundle)
        .expect("probe library bundle again");
    assert!(
        after_plan
            .assets
            .iter()
            .all(|item| item.disposition == ImportDisposition::AlreadyPresent),
        "plan: {after_plan:?}"
    );
    assert_eq!(after_plan.edits, 0);
    assert!(
        after_plan
            .projects
            .iter()
            .all(|item| item.disposition == ImportDisposition::ConflictRenamed),
        "plan: {after_plan:?}"
    );

    fresh.shutdown();
    service.shutdown();
}

// ---------------------------------------------------------------------------
// 6. Headless CLI: record (lavfi) + export
// ---------------------------------------------------------------------------

#[test]
fn cli_export_smoke() {
    let dir = tempfile::tempdir().expect("tempdir");
    let data_dir = dir.path().join("profile");
    let data_arg = data_dir.to_string_lossy().into_owned();

    let code = cli::run(&[
        "record".into(),
        "--lavfi".into(),
        "--lavfi-audio".into(),
        "--seconds".into(),
        "1.5".into(),
        "--name".into(),
        "CLI source".into(),
        "--data-dir".into(),
        data_arg.clone(),
    ]);
    assert_eq!(code, 0, "record command must succeed");

    let db_path = data_dir.join("rustycorder.db");
    let (source_id, source_duration) = {
        let db = Db::open(&db_path).expect("open db");
        let assets = db
            .list_assets(&AssetFilter::default())
            .expect("list assets");
        assert_eq!(assets.len(), 1);
        (
            assets[0].id.clone(),
            assets[0].duration_ms.expect("recorded duration"),
        )
    };
    assert!(
        source_duration >= 1_000,
        "recorded duration too short: {source_duration}"
    );

    let out = dir.path().join("copy").join("cli-edit.mp4");
    let code = cli::run(&[
        "export".into(),
        "--asset".into(),
        source_id.clone(),
        "--keep".into(),
        "0-800".into(),
        "--name".into(),
        "CLI edit".into(),
        "--out".into(),
        out.to_string_lossy().into_owned(),
        "--data-dir".into(),
        data_arg.clone(),
    ]);
    assert_eq!(code, 0, "export CLI must succeed");
    assert!(out.is_file(), "exported copy must exist at {out:?}");

    let tools = locate_tools();
    let info = probe_output(&tools, &out);
    let video = streams_of(&info, "video");
    let audio = streams_of(&info, "audio");
    assert_eq!(video.len(), 1);
    assert_eq!(video[0].codec_name.as_deref(), Some("h264"));
    assert_eq!((video[0].width, video[0].height), (Some(640), Some(360)));
    assert_eq!(audio.len(), 1);
    assert_eq!(audio[0].codec_name.as_deref(), Some("aac"));
    assert!(
        (info.duration_ms - 800).abs() <= 250,
        "expected ~800 ms trimmed export, got {} ms",
        info.duration_ms
    );

    // Library now has the source + the exported recording, plus an exports row,
    // and the edit (keep 0-800) was persisted at revision 1.
    let db = Db::open(&db_path).expect("reopen db");
    let assets = db
        .list_assets(&AssetFilter::default())
        .expect("list assets after export");
    assert_eq!(assets.len(), 2, "expected source + export rows: {assets:?}");
    assert!(assets.iter().all(|item| item.kind == AssetKind::Recording));
    let edited = assets
        .iter()
        .find(|item| item.id != source_id)
        .expect("exported asset row");
    assert_eq!(edited.name, "CLI edit");
    let edited_duration = edited.duration_ms.expect("exported duration");
    assert!(
        (edited_duration - 800).abs() <= 250,
        "exported duration {edited_duration} not near 800 ms"
    );
    assert_eq!(edited.width, Some(640));
    assert_eq!(edited.height, Some(360));
    assert_eq!(edited.vcodec.as_deref(), Some("h264"));
    assert_eq!(edited.acodec.as_deref(), Some("aac"));

    let exports = db.list_exports(&source_id).expect("list exports");
    assert_eq!(exports.len(), 1);
    assert_eq!(
        exports[0].result_asset_id.as_deref(),
        Some(edited.id.as_str())
    );
    assert_eq!(exports[0].preset, "mp4-high");
    assert!(
        exports[0].ffmpeg_version.starts_with("9."),
        "ffmpeg version {}",
        exports[0].ffmpeg_version
    );
    let edit = db
        .get_edit(&source_id)
        .expect("get edit")
        .expect("edit row persisted by export");
    assert_eq!(edit.revision, 1);
    let stored: Edl = serde_json::from_str(&edit.edl_json).expect("stored EDL parses");
    assert_eq!(
        stored.keep,
        vec![TimeRange {
            in_ms: 0,
            out_ms: 800
        }]
    );
    drop(db);

    // Failing exports exit non-zero with a JSON error on stderr.
    let code = cli::run(&[
        "export".into(),
        "--asset".into(),
        "no-such-asset".into(),
        "--data-dir".into(),
        data_arg.clone(),
    ]);
    assert_ne!(code, 0, "unknown asset export must fail");
    assert_eq!(code, 1, "run errors exit with code 1");

    let code = cli::run(&[
        "export".into(),
        "--asset".into(),
        source_id.clone(),
        "--keep".into(),
        "bogus".into(),
        "--data-dir".into(),
        data_arg.clone(),
    ]);
    assert_ne!(code, 0, "malformed --keep must fail");
    let code = cli::run(&[
        "export".into(),
        "--asset".into(),
        source_id,
        "--keep".into(),
        "2000-1000".into(),
        "--data-dir".into(),
        data_arg.clone(),
    ]);
    assert_ne!(code, 0, "reversed keep range must fail");
    let code = cli::run(&["export".into(), "--data-dir".into(), data_arg]);
    assert_eq!(code, 2, "missing --asset is a usage error");
}

#[test]
fn preview_frame_renders_rgba_at_playhead() {
    let dir = tempfile::tempdir().expect("tempdir");
    let service = AppService::open(AppPaths::at(dir.path())).expect("open service");
    let asset_id = record_clip(&service, "Preview source", Duration::from_millis(1300));

    let start = service.preview_frame(&asset_id, 0).expect("frame at 0 ms");
    assert_eq!((start.width, start.height), (320, 180));
    assert_eq!(start.rgba.len(), 320 * 180 * 4);
    assert!(
        start
            .rgba
            .as_chunks::<4>()
            .0
            .iter()
            .any(|pixel| pixel[0] != 0 || pixel[1] != 0 || pixel[2] != 0),
        "decoded frame must not be all-zero"
    );

    let later = service
        .preview_frame(&asset_id, 900)
        .expect("frame at 900 ms");
    assert_eq!(later.rgba.len(), start.rgba.len());
    assert_ne!(
        later.rgba, start.rgba,
        "moving testsrc2 pattern must differ across playhead positions"
    );

    // Out-of-range playhead clamps instead of failing; unknown assets are errors.
    let clamped = service
        .preview_frame(&asset_id, 999_999)
        .expect("clamped frame");
    assert_eq!(clamped.rgba.len(), start.rgba.len());
    let missing = service
        .preview_frame("00000000-0000-7000-8000-000000000000", 0)
        .unwrap_err();
    assert!(
        matches!(missing, AppError::Store(_) | AppError::InvalidInput(_)),
        "unexpected error: {missing:?}"
    );
    service.shutdown();
}
