//! Real FFmpeg/FFprobe integration tests (Windows host with FFmpeg >= 9).
//!
//! These tests fail loudly when FFmpeg is missing: the app requires the
//! sidecar, and CI/local hosts are expected to have it on `PATH`
//! (`. .\scripts\dev-env.ps1`). All media is synthetic `lavfi` output written
//! to temp dirs; the user's library is never touched.

#![cfg(windows)]

use std::ffi::OsString;
use std::fs;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, ExitStatus};
use std::thread;
use std::time::{Duration, Instant};

use rustycorder_core::{EncoderPreference, Quality};
use rustycorder_media::{
    Encoder, FfmpegSearch, FfmpegTools, GuardedChild, MIN_FFMPEG_MAJOR, MediaError, ProgressParser,
    SegmentSource, SegmentSpec, concat_list_file, finalize_recording, ladder, probe_all,
    resolve_encoder, run_capture, run_probe, segment_args, spawn_guarded,
};

fn locate_tools() -> FfmpegTools {
    FfmpegTools::locate(&FfmpegSearch::default()).unwrap_or_else(|err| {
        panic!(
            "FFmpeg >= {MIN_FFMPEG_MAJOR} (ffmpeg.exe + ffprobe.exe) must be available \
             (run `. .\\scripts\\dev-env.ps1` first): {err}"
        );
    })
}

fn read_pipe<R: Read + Send + 'static>(pipe: R) -> thread::JoinHandle<Vec<u8>> {
    thread::spawn(move || {
        let mut pipe = pipe;
        let mut buffer = Vec::new();
        let _ = pipe.read_to_end(&mut buffer);
        buffer
    })
}

/// Drains stdout/stderr on threads while waiting for the child, so a chatty
/// process can never block on a full pipe.
fn collect_output(
    mut child: GuardedChild,
    timeout: Duration,
) -> (ExitStatus, String, String, Duration) {
    let started = Instant::now();
    let stdout_handle = child.take_stdout().map(read_pipe);
    let stderr_handle = child.take_stderr().map(read_pipe);
    let Some(status) = child.wait_timeout(timeout).expect("wait_timeout failed") else {
        let _ = child.kill();
        panic!("child did not finish within {timeout:?}");
    };
    let elapsed = started.elapsed();
    let stdout = stdout_handle
        .map(|handle| String::from_utf8_lossy(&handle.join().unwrap_or_default()).into_owned())
        .unwrap_or_default();
    let stderr = stderr_handle
        .map(|handle| String::from_utf8_lossy(&handle.join().unwrap_or_default()).into_owned())
        .unwrap_or_default();
    (status, stdout, stderr, elapsed)
}

fn lavfi_spec(output: &Path, with_audio: bool) -> SegmentSpec {
    SegmentSpec {
        source: SegmentSource::Lavfi {
            width: 320,
            height: 180,
            fps: 30,
            duration_s: 1.0,
            with_audio,
            realtime: false,
        },
        fps: 30,
        cursor: false,
        encoder: Encoder::X264,
        quality: Quality::Balanced,
        audio_pipes: Vec::new(),
        output: output.to_path_buf(),
    }
}

fn render_lavfi_segment(tools: &FfmpegTools, output: &Path) {
    let args = segment_args(&lavfi_spec(output, false)).expect("segment args");
    let child = spawn_guarded(&tools.ffmpeg, &args, true).expect("spawn ffmpeg");
    let (status, stdout, stderr, _) = collect_output(child, Duration::from_secs(15));
    assert!(
        status.success(),
        "segment {} failed ({status:?}): {stderr}",
        output.display()
    );
    assert!(stderr.trim().is_empty(), "segment stderr: {stderr}");
    let mut parser = ProgressParser::new();
    let states = parser.feed(&stdout);
    assert!(
        states.last().is_some_and(|state| state.done),
        "progress missing progress=end: {stdout}"
    );
}

/// Parses top-level MP4 box headers (`size` + fourcc) to verify atom order.
fn top_level_atoms(bytes: &[u8]) -> Vec<String> {
    let mut atoms = Vec::new();
    let mut offset = 0usize;
    while offset + 8 <= bytes.len() {
        let size32 = u32::from_be_bytes([
            bytes[offset],
            bytes[offset + 1],
            bytes[offset + 2],
            bytes[offset + 3],
        ]) as usize;
        let kind = String::from_utf8_lossy(&bytes[offset + 4..offset + 8]).into_owned();
        atoms.push(kind);
        let size = if size32 == 1 {
            if offset + 16 > bytes.len() {
                break;
            }
            let mut large = [0u8; 8];
            large.copy_from_slice(&bytes[offset + 8..offset + 16]);
            u64::from_be_bytes(large) as usize
        } else if size32 == 0 {
            bytes.len() - offset
        } else {
            size32
        };
        if size < 8 {
            break;
        }
        offset += size;
    }
    atoms
}

fn assert_faststart(bytes: &[u8]) -> Vec<String> {
    let atoms = top_level_atoms(bytes);
    let moov = atoms.iter().position(|atom| atom == "moov");
    let mdat = atoms.iter().position(|atom| atom == "mdat");
    assert!(
        atoms.first().map(String::as_str) == Some("ftyp"),
        "unexpected MP4 atoms: {atoms:?}"
    );
    assert!(
        matches!((moov, mdat), (Some(m), Some(d)) if m < d),
        "faststart violated (moov must precede mdat): {atoms:?}"
    );
    atoms
}

#[test]
fn locates_ffmpeg_and_ffprobe_at_least_major_9() {
    let tools = locate_tools();
    println!(
        "located ffmpeg {} (major {}) at {} / {}",
        tools.version,
        tools.major,
        tools.ffmpeg.display(),
        tools.ffprobe.display()
    );
    assert!(tools.major >= MIN_FFMPEG_MAJOR);
    assert!(tools.version.starts_with(&tools.major.to_string()));
    assert!(tools.ffmpeg.is_file());
    assert!(tools.ffprobe.is_file());
    assert_eq!(tools.ffmpeg.parent(), tools.ffprobe.parent());
}

#[test]
fn locate_supports_bundled_dir_and_override_forms() {
    let base = locate_tools();
    let parent = base.ffmpeg.parent().expect("ffmpeg parent").to_path_buf();

    let via_bundled = FfmpegTools::locate(&FfmpegSearch {
        bundled_dir: Some(parent.clone()),
        override_path: None,
    })
    .expect("bundled directory candidate");
    assert_eq!(via_bundled, base);

    let via_override_file = FfmpegTools::locate(&FfmpegSearch {
        bundled_dir: None,
        override_path: Some(base.ffmpeg.clone()),
    })
    .expect("override path to ffmpeg.exe");
    assert_eq!(via_override_file, base);

    let via_override_dir = FfmpegTools::locate(&FfmpegSearch {
        bundled_dir: None,
        override_path: Some(parent),
    })
    .expect("override directory");
    assert_eq!(via_override_dir, base);

    // A missing bundled directory falls through to the override candidate.
    let scratch = tempfile::tempdir().expect("tempdir");
    let fallback = FfmpegTools::locate(&FfmpegSearch {
        bundled_dir: Some(scratch.path().join("not-shipped")),
        override_path: Some(base.ffmpeg.clone()),
    })
    .expect("fallback to override");
    assert_eq!(fallback, base);
}

#[test]
fn probe_all_finds_at_least_one_working_encoder() {
    let tools = locate_tools();
    let matrix = probe_all(&tools);
    println!(
        "encoder probe: working={:?} failed={:?} attempted_ms={}",
        matrix.working, matrix.failed, matrix.attempted_ms
    );
    assert_eq!(matrix.working.len() + matrix.failed.len(), 5);
    assert!(
        !matrix.working.is_empty(),
        "no working encoder found; failures: {:?}",
        matrix.failed
    );
    let expected_working: Vec<Encoder> = ladder(EncoderPreference::Auto)
        .into_iter()
        .filter(|encoder| matrix.working.contains(encoder))
        .collect();
    assert_eq!(matrix.working, expected_working);
    for (encoder, reason) in &matrix.failed {
        assert!(!reason.is_empty(), "{encoder:?} failure has no reason");
    }

    let resolved = resolve_encoder(EncoderPreference::Auto, &matrix).expect("auto resolves");
    assert!(matrix.working.contains(&resolved));

    let pairs = [
        (EncoderPreference::Nvenc, Encoder::Nvenc),
        (EncoderPreference::Amf, Encoder::Amf),
        (EncoderPreference::Qsv, Encoder::Qsv),
        (EncoderPreference::Mf, Encoder::Mf),
        (EncoderPreference::X264, Encoder::X264),
    ];
    for (pref, encoder) in pairs {
        if matrix.working.contains(&encoder) {
            assert_eq!(resolve_encoder(pref, &matrix).ok(), Some(encoder));
        }
    }
}

#[test]
fn lavfi_segment_end_to_end_with_audio() {
    let tools = locate_tools();
    let dir = tempfile::tempdir().expect("tempdir");
    let output = dir.path().join("lavfi.mkv");
    let spec = SegmentSpec {
        source: SegmentSource::Lavfi {
            width: 640,
            height: 360,
            fps: 30,
            duration_s: 1.0,
            with_audio: true,
            realtime: false,
        },
        fps: 30,
        cursor: false,
        encoder: Encoder::X264,
        quality: Quality::Balanced,
        audio_pipes: Vec::new(),
        output: output.clone(),
    };
    let args = segment_args(&spec).expect("segment args");
    let child = spawn_guarded(&tools.ffmpeg, &args, true).expect("spawn ffmpeg");
    let (status, stdout, stderr, elapsed) = collect_output(child, Duration::from_secs(15));
    assert!(status.success(), "ffmpeg failed ({status:?}): {stderr}");
    assert!(elapsed <= Duration::from_secs(15));
    assert!(stderr.trim().is_empty(), "unexpected stderr: {stderr}");

    let mut parser = ProgressParser::new();
    let states = parser.feed(&stdout);
    let last = states
        .last()
        .unwrap_or_else(|| panic!("no progress blocks in stdout: {stdout:?}"));
    assert!(last.done, "last block should be progress=end: {stdout}");
    assert!(last.frame > 0, "frame count should advance: {last:?}");
    assert!(
        last.out_time_us >= 900_000,
        "out_time_us={}",
        last.out_time_us
    );

    let info = run_probe(&tools, &output, Duration::from_secs(15)).expect("probe segment");
    println!("lavfi segment probe: {info:?}");
    assert!(
        (700..=1400).contains(&info.duration_ms),
        "duration_ms={} outside 700..=1400",
        info.duration_ms
    );
    assert_eq!(info.format_name.as_deref(), Some("matroska,webm"));
    assert!(info.size_bytes.is_some_and(|size| size > 1_000));

    let video: Vec<_> = info
        .streams
        .iter()
        .filter(|stream| stream.codec_type == "video")
        .collect();
    let audio: Vec<_> = info
        .streams
        .iter()
        .filter(|stream| stream.codec_type == "audio")
        .collect();
    assert_eq!(video.len(), 1);
    assert_eq!(audio.len(), 1);
    assert_eq!(video[0].codec_name.as_deref(), Some("h264"));
    assert_eq!(video[0].width, Some(640));
    assert_eq!(video[0].height, Some(360));
    assert_eq!(video[0].avg_frame_rate.as_deref(), Some("30/1"));
    assert_eq!(audio[0].codec_name.as_deref(), Some("aac"));
    assert_eq!(audio[0].sample_rate, Some(48_000));
    assert_eq!(audio[0].channels, Some(2));
}

#[test]
fn concat_and_finalize_three_video_segments_to_faststart_mp4() {
    let tools = locate_tools();
    let dir = tempfile::tempdir().expect("tempdir");
    let mut segments: Vec<PathBuf> = Vec::new();
    for index in 1..=3 {
        let path = dir.path().join(format!("seg-{index:04}.mkv"));
        render_lavfi_segment(&tools, &path);
        segments.push(path);
    }

    let list_path = dir.path().join("list.txt");
    let list = concat_list_file(&segments).expect("concat list");
    assert_eq!(list.lines().count(), 3);
    fs::write(&list_path, list).expect("write list file");

    let output = dir.path().join("out.mp4");
    let elapsed = finalize_recording(&tools, &list_path, &output, 1, Duration::from_secs(30))
        .expect("finalize recording");
    println!("finalize of 3x1s segments took {elapsed:?}");

    let info = run_probe(&tools, &output, Duration::from_secs(15)).expect("probe mp4");
    println!("final mp4 probe: {info:?}");
    assert!(
        (2_600..=3_500).contains(&info.duration_ms),
        "duration_ms={} outside 2600..=3500",
        info.duration_ms
    );
    let video: Vec<_> = info
        .streams
        .iter()
        .filter(|stream| stream.codec_type == "video")
        .collect();
    let audio: Vec<_> = info
        .streams
        .iter()
        .filter(|stream| stream.codec_type == "audio")
        .collect();
    assert_eq!(video.len(), 1);
    assert_eq!(audio.len(), 0);
    assert_eq!(video[0].codec_name.as_deref(), Some("h264"));
    assert_eq!(video[0].width, Some(320));
    assert_eq!(video[0].height, Some(180));
    assert!(
        info.format_name
            .as_deref()
            .is_some_and(|name| name.contains("mp4")),
        "format_name={:?}",
        info.format_name
    );

    let bytes = fs::read(&output).expect("read mp4");
    let atoms = assert_faststart(&bytes);
    println!("mp4 atoms: {atoms:?}");
}

#[test]
fn finalize_mixes_two_audio_streams_into_one_aac_track() {
    let tools = locate_tools();
    let dir = tempfile::tempdir().expect("tempdir");
    let source = dir.path().join("two-audio.mkv");

    // Synthetic fixture: one video + two audio tracks in a single MKV.
    let mut args: Vec<OsString> = [
        "-nostdin",
        "-hide_banner",
        "-loglevel",
        "error",
        "-y",
        "-f",
        "lavfi",
        "-i",
        "testsrc2=size=320x180:rate=30:duration=1",
        "-f",
        "lavfi",
        "-i",
        "sine=frequency=440:sample_rate=48000:duration=1",
        "-f",
        "lavfi",
        "-i",
        "sine=frequency=880:sample_rate=48000:duration=1",
        "-map",
        "0:v:0",
        "-map",
        "1:a:0",
        "-map",
        "2:a:0",
        "-c:v",
        "libx264",
        "-preset",
        "veryfast",
        "-pix_fmt",
        "yuv420p",
        "-c:a",
        "aac",
        "-b:a",
        "128k",
        "-ac",
        "2",
        "-flush_packets",
        "1",
        "-f",
        "matroska",
    ]
    .map(OsString::from)
    .to_vec();
    args.push(source.as_os_str().to_os_string());
    let rendered = run_capture(&tools.ffmpeg, &args, Duration::from_secs(20)).expect("render");
    assert!(
        rendered.status.success(),
        "fixture render failed: {}",
        String::from_utf8_lossy(&rendered.stderr)
    );
    let source_info = run_probe(&tools, &source, Duration::from_secs(15)).expect("probe source");
    assert_eq!(
        source_info
            .streams
            .iter()
            .filter(|stream| stream.codec_type == "audio")
            .count(),
        2
    );

    let list_path = dir.path().join("list.txt");
    fs::write(
        &list_path,
        concat_list_file(std::slice::from_ref(&source)).expect("concat list"),
    )
    .expect("write list");
    let output = dir.path().join("mixed.mp4");
    finalize_recording(&tools, &list_path, &output, 2, Duration::from_secs(30))
        .expect("finalize with two audio streams");

    let info = run_probe(&tools, &output, Duration::from_secs(15)).expect("probe mixed mp4");
    println!("mixed mp4 probe: {info:?}");
    let video: Vec<_> = info
        .streams
        .iter()
        .filter(|stream| stream.codec_type == "video")
        .collect();
    let audio: Vec<_> = info
        .streams
        .iter()
        .filter(|stream| stream.codec_type == "audio")
        .collect();
    assert_eq!(video.len(), 1);
    assert_eq!(audio.len(), 1);
    assert_eq!(video[0].codec_name.as_deref(), Some("h264"));
    assert_eq!(audio[0].codec_name.as_deref(), Some("aac"));
    assert_eq!(audio[0].sample_rate, Some(48_000));
    assert_eq!(audio[0].channels, Some(2));
    assert!(
        (600..=1_600).contains(&info.duration_ms),
        "duration_ms={} outside 600..=1600",
        info.duration_ms
    );
    let bytes = fs::read(&output).expect("read mixed mp4");
    assert_faststart(&bytes);
}

/// Checks the OS process table (locale-independent CSV parsing) for `pid`.
fn process_is_alive(pid: u32) -> bool {
    let output = Command::new("tasklist")
        .args(["/NH", "/FO", "CSV"])
        .output()
        .expect("run tasklist");
    let text = String::from_utf8_lossy(&output.stdout);
    text.lines().any(|line| {
        line.split(',')
            .nth(1)
            .map(|field| field.trim().trim_matches('"'))
            == Some(pid.to_string().as_str())
    })
}

fn long_recording_args(output: &Path) -> Vec<OsString> {
    let mut args: Vec<OsString> = [
        "-hide_banner",
        "-loglevel",
        "error",
        "-y",
        // `-re` paces the infinite synthetic source at real time so the test
        // stays light on CPU/disk while it waits for the guard.
        "-re",
        "-f",
        "lavfi",
        "-i",
        "testsrc2=size=320x240:rate=30",
        "-c:v",
        "libx264",
        "-preset",
        "ultrafast",
        "-pix_fmt",
        "yuv420p",
        "-flush_packets",
        "1",
        "-f",
        "matroska",
    ]
    .map(OsString::from)
    .to_vec();
    args.push(output.as_os_str().to_os_string());
    args
}

/// Waits until the long-running recording has flushed bytes to `output`.
fn wait_until_recording(child: &mut GuardedChild, output: &Path) {
    let started = Instant::now();
    loop {
        if let Some(status) = child.try_wait().expect("try_wait") {
            panic!("long recording exited early with {status:?}");
        }
        if fs::metadata(output).is_ok_and(|meta| meta.len() > 0) {
            return;
        }
        assert!(
            started.elapsed() < Duration::from_secs(10),
            "recording did not write any bytes within 10 s"
        );
        thread::sleep(Duration::from_millis(50));
    }
}

#[test]
fn guarded_child_kill_reaps_process_and_wait_timeout_reports_running() {
    let tools = locate_tools();
    let dir = tempfile::tempdir().expect("tempdir");
    let output = dir.path().join("long-kill.mkv");
    let args = long_recording_args(&output);

    let mut child = spawn_guarded(&tools.ffmpeg, &args, true).expect("spawn ffmpeg");
    let pid = child.id();
    wait_until_recording(&mut child, &output);
    assert!(process_is_alive(pid), "ffmpeg {pid} should be running");

    // wait_timeout on a running child reports None and leaves it running.
    assert!(
        child
            .wait_timeout(Duration::from_millis(120))
            .expect("wait_timeout")
            .is_none()
    );
    assert!(
        process_is_alive(pid),
        "wait_timeout must not kill the child"
    );

    child.kill().expect("kill");
    let status = child
        .wait_timeout(Duration::from_secs(5))
        .expect("wait after kill")
        .expect("killed child should exit within 5 s");
    assert!(
        !status.success(),
        "killed ffmpeg should not report success: {status:?}"
    );
    assert!(
        !process_is_alive(pid),
        "ffmpeg {pid} still alive after kill"
    );
    // `-flush_packets 1` means the hard-killed segment still has bytes.
    assert!(
        fs::metadata(&output).is_ok_and(|meta| meta.len() > 0),
        "flushed MKV segment should not be empty"
    );
    // Dropping an already-finished guard is harmless.
    drop(child);
}

#[test]
fn dropping_guarded_child_kills_process() {
    let tools = locate_tools();
    let dir = tempfile::tempdir().expect("tempdir");
    let output = dir.path().join("long-drop.mkv");
    let args = long_recording_args(&output);

    let mut child = spawn_guarded(&tools.ffmpeg, &args, true).expect("spawn ffmpeg");
    let pid = child.id();
    wait_until_recording(&mut child, &output);
    assert!(process_is_alive(pid), "ffmpeg {pid} should be running");

    drop(child);
    let deadline = Instant::now() + Duration::from_secs(5);
    while process_is_alive(pid) {
        assert!(
            Instant::now() < deadline,
            "ffmpeg {pid} still alive 5 s after dropping its guard"
        );
        thread::sleep(Duration::from_millis(50));
    }
}

#[test]
fn run_capture_times_out_and_kills_infinite_encode() {
    let tools = locate_tools();
    let args: Vec<OsString> = [
        "-nostdin",
        "-hide_banner",
        "-loglevel",
        "error",
        "-f",
        "lavfi",
        "-i",
        "testsrc2=size=320x240:rate=30",
        "-c:v",
        "libx264",
        "-preset",
        "ultrafast",
        "-f",
        "null",
        "-",
    ]
    .map(OsString::from)
    .to_vec();
    let started = Instant::now();
    let err = run_capture(&tools.ffmpeg, &args, Duration::from_millis(400))
        .expect_err("infinite encode must time out");
    let elapsed = started.elapsed();
    match err {
        MediaError::Timeout { what, ms } => {
            assert!(what.ends_with("ffmpeg.exe"), "what={what:?}");
            assert_eq!(ms, 400);
        }
        other => panic!("expected Timeout, got {other}"),
    }
    assert!(
        elapsed >= Duration::from_millis(380),
        "too early: {elapsed:?}"
    );
    assert!(elapsed < Duration::from_secs(10), "too slow: {elapsed:?}");
}

#[test]
fn run_probe_maps_missing_file_to_process_failed() {
    let tools = locate_tools();
    let dir = tempfile::tempdir().expect("tempdir");
    let missing = dir.path().join("does-not-exist.mkv");
    let err =
        run_probe(&tools, &missing, Duration::from_secs(10)).expect_err("missing input must fail");
    match err {
        MediaError::ProcessFailed { code, stderr_tail } => {
            assert!(code.is_some(), "process should exit with a code");
            assert!(
                !stderr_tail.is_empty(),
                "stderr tail should explain the failure"
            );
            assert!(
                stderr_tail.len() <= 2048,
                "stderr tail exceeds 2 KiB: {} bytes",
                stderr_tail.len()
            );
        }
        other => panic!("expected ProcessFailed, got {other}"),
    }
}

/// Manual smoke test: real desktop capture through `gfxcapture` (needs an
/// interactive desktop session, cannot run unattended). Run explicitly with
/// `cargo test -p rustycorder-media --test native -- --ignored manual_gfxcapture`.
#[test]
#[ignore = "manual smoke: opens a real gfxcapture desktop capture (FFmpeg 9)"]
fn manual_gfxcapture_segment_smoke() {
    let tools = locate_tools();
    let dir = tempfile::tempdir().expect("tempdir");
    let output = dir.path().join("gfx-smoke.mkv");
    let spec = SegmentSpec {
        source: SegmentSource::GfxCapture {
            monitor_idx: 0,
            monitor_width: 1920,
            monitor_height: 1080,
            region: None,
        },
        fps: 30,
        cursor: true,
        encoder: Encoder::X264,
        quality: Quality::Balanced,
        audio_pipes: Vec::new(),
        output: output.clone(),
    };
    let args = segment_args(&spec).expect("segment args");
    let mut child = spawn_guarded(&tools.ffmpeg, &args, true).expect("spawn ffmpeg");
    let stdout_handle = child.take_stdout().map(read_pipe);
    let stderr_handle = child.take_stderr().map(read_pipe);

    thread::sleep(Duration::from_millis(1800));
    let mut stdin = child.take_stdin().expect("piped stdin");
    stdin.write_all(b"q\n").expect("send q to ffmpeg");
    drop(stdin);

    let status = child
        .wait_timeout(Duration::from_secs(10))
        .expect("wait after q")
        .expect("ffmpeg did not stop within 10 s after q");
    let stdout = stdout_handle
        .map(|handle| String::from_utf8_lossy(&handle.join().unwrap_or_default()).into_owned())
        .unwrap_or_default();
    let stderr = stderr_handle
        .map(|handle| String::from_utf8_lossy(&handle.join().unwrap_or_default()).into_owned())
        .unwrap_or_default();
    assert!(status.success(), "gfxcapture failed ({status:?}): {stderr}");
    assert!(stderr.trim().is_empty(), "unexpected stderr: {stderr}");

    let mut parser = ProgressParser::new();
    let states = parser.feed(&stdout);
    assert!(
        states.last().is_some_and(|state| state.done),
        "progress missing progress=end: {stdout}"
    );

    let info = run_probe(&tools, &output, Duration::from_secs(15)).expect("probe segment");
    println!("gfxcapture smoke probe: {info:?}");
    assert!(
        (500..=4_000).contains(&info.duration_ms),
        "duration_ms={} outside 500..=4000",
        info.duration_ms
    );
    let video: Vec<_> = info
        .streams
        .iter()
        .filter(|stream| stream.codec_type == "video")
        .collect();
    assert_eq!(video.len(), 1);
    assert_eq!(video[0].codec_name.as_deref(), Some("h264"));
}
