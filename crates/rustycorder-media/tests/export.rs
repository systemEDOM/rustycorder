//! Native E2E tests for EDL export rendering through the real guarded FFmpeg
//! runner and ffprobe.
//!
//! Every fixture is generated at test time with `lavfi` into a temp directory;
//! no real screen content, real library files or committed media are used.
//! Requires FFmpeg >= 9 on `PATH` (see `. .\scripts\dev-env.ps1`).

#![cfg(windows)]

use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Output;
use std::time::Duration;

use rustycorder_core::{
    Edl, EdlSource, NormRect, Overlay, OverlayKind, Quality, TimeRange, Volume, new_id,
};
use rustycorder_media::{
    Encoder, ExportSpec, FfmpegSearch, FfmpegTools, MediaError, ProbeInfo, export_args,
    run_capture, run_export, run_probe,
};

const EXPORT_TIMEOUT: Duration = Duration::from_secs(60);
const FIXTURE_TIMEOUT: Duration = Duration::from_secs(30);

fn locate_tools() -> FfmpegTools {
    FfmpegTools::locate(&FfmpegSearch::default()).unwrap_or_else(|err| {
        panic!(
            "FFmpeg >= 9 (ffmpeg.exe + ffprobe.exe) must be available on PATH \
             (run `. .\\scripts\\dev-env.ps1` first): {err}"
        )
    })
}

fn run_ffmpeg(tools: &FfmpegTools, args: &[String], timeout: Duration) -> Output {
    let args: Vec<OsString> = args.iter().map(OsString::from).collect();
    run_capture(&tools.ffmpeg, &args, timeout).expect("run ffmpeg")
}

fn strings(items: &[&str]) -> Vec<String> {
    items.iter().map(|item| (*item).to_string()).collect()
}

/// 320x180 @ 30 fps `testsrc2` clip of `duration_s` seconds, with a 440 Hz
/// stereo 48 kHz sine track when `with_audio` is true.
fn render_source(tools: &FfmpegTools, path: &Path, duration_s: f64, with_audio: bool) {
    let duration = format!("{duration_s}");
    let mut args = strings(&[
        "-hide_banner",
        "-nostdin",
        "-loglevel",
        "error",
        "-y",
        "-f",
        "lavfi",
        "-i",
    ]);
    args.push(format!("testsrc2=size=320x180:rate=30:duration={duration}"));
    if with_audio {
        args.extend(strings(&["-f", "lavfi", "-i"]));
        args.push(format!(
            "sine=frequency=440:sample_rate=48000:duration={duration}"
        ));
    }
    args.extend(strings(&["-map", "0:v:0"]));
    if with_audio {
        args.extend(strings(&["-map", "1:a:0"]));
    }
    args.extend(strings(&[
        "-c:v",
        "libx264",
        "-preset",
        "ultrafast",
        "-pix_fmt",
        "yuv420p",
        "-g",
        "30",
    ]));
    if with_audio {
        args.extend(strings(&["-c:a", "aac", "-b:a", "128k", "-ac", "2"]));
    }
    args.extend(strings(&["-movflags", "+faststart"]));
    args.push(path.to_string_lossy().into_owned());
    let output = run_ffmpeg(tools, &args, FIXTURE_TIMEOUT);
    assert!(
        output.status.success(),
        "fixture {} failed: {}",
        path.display(),
        String::from_utf8_lossy(&output.stderr)
    );
}

/// 100x60 @ 30 fps solid red camera fixture.
fn render_camera(tools: &FfmpegTools, path: &Path, duration_s: f64) {
    let mut args = strings(&[
        "-hide_banner",
        "-nostdin",
        "-loglevel",
        "error",
        "-y",
        "-f",
        "lavfi",
        "-i",
    ]);
    args.push(format!(
        "color=c=red:size=100x60:rate=30:duration={duration_s}"
    ));
    args.extend(strings(&[
        "-c:v",
        "libx264",
        "-preset",
        "ultrafast",
        "-pix_fmt",
        "yuv420p",
    ]));
    args.push(path.to_string_lossy().into_owned());
    let output = run_ffmpeg(tools, &args, FIXTURE_TIMEOUT);
    assert!(
        output.status.success(),
        "camera fixture {} failed: {}",
        path.display(),
        String::from_utf8_lossy(&output.stderr)
    );
}

fn edl_with_audio(duration_ms: i64) -> Edl {
    Edl::default_for(EdlSource {
        asset_id: new_id(),
        duration_ms,
        width: 320,
        height: 180,
        fps: 30.0,
        audio: vec!["mic".to_owned()],
        camera: None,
    })
}

fn edl_video_only(duration_ms: i64) -> Edl {
    Edl::default_for(EdlSource {
        asset_id: new_id(),
        duration_ms,
        width: 320,
        height: 180,
        fps: 30.0,
        audio: Vec::new(),
        camera: None,
    })
}

struct Render<'a> {
    tools: &'a FfmpegTools,
    source: &'a Path,
    camera: Option<&'a Path>,
    output: &'a Path,
    audio_tracks: u8,
}

impl Render<'_> {
    fn run(&self, edl: &Edl) -> Duration {
        let spec = ExportSpec {
            edl,
            source: self.source,
            camera: self.camera,
            output: self.output,
            encoder: Encoder::X264,
            quality: Quality::Balanced,
            audio_tracks: self.audio_tracks,
        };
        run_export(self.tools, &spec, EXPORT_TIMEOUT)
            .unwrap_or_else(|err| panic!("export to {} failed: {err}", self.output.display()))
    }

    fn args(&self, edl: &Edl) -> Vec<String> {
        let spec = ExportSpec {
            edl,
            source: self.source,
            camera: self.camera,
            output: self.output,
            encoder: Encoder::X264,
            quality: Quality::Balanced,
            audio_tracks: self.audio_tracks,
        };
        export_args(&spec)
            .expect("valid export args")
            .iter()
            .map(|arg| arg.to_string_lossy().into_owned())
            .collect()
    }
}

fn probe(tools: &FfmpegTools, path: &Path) -> ProbeInfo {
    run_probe(tools, path, Duration::from_secs(30))
        .unwrap_or_else(|err| panic!("probe {} failed: {err}", path.display()))
}

fn video_streams(info: &ProbeInfo) -> Vec<&rustycorder_media::ProbeStream> {
    info.streams
        .iter()
        .filter(|stream| stream.codec_type == "video")
        .collect()
}

fn audio_streams(info: &ProbeInfo) -> Vec<&rustycorder_media::ProbeStream> {
    info.streams
        .iter()
        .filter(|stream| stream.codec_type == "audio")
        .collect()
}

fn assert_h264_aac(info: &ProbeInfo, width: u32, height: u32) {
    let video = video_streams(info);
    assert_eq!(video.len(), 1, "expected one video stream: {info:?}");
    assert_eq!(video[0].codec_name.as_deref(), Some("h264"));
    assert_eq!(
        (video[0].width, video[0].height),
        (Some(width), Some(height))
    );
    let audio = audio_streams(info);
    assert_eq!(audio.len(), 1, "expected one audio stream: {info:?}");
    assert_eq!(audio[0].codec_name.as_deref(), Some("aac"));
    assert_eq!(audio[0].sample_rate, Some(48_000));
    assert_eq!(audio[0].channels, Some(2));
}

fn assert_near(actual: i64, expected: i64, tolerance: i64, what: &str) {
    assert!(
        (actual - expected).abs() <= tolerance,
        "{what}: got {actual} ms, expected {expected} ± {tolerance} ms"
    );
}

/// Top-level `moov` must precede `mdat` for a faststart MP4.
fn assert_faststart(path: &Path) {
    let bytes = fs::read(path).expect("read mp4");
    let head = &bytes[..bytes.len().min(64 * 1024)];
    let find = |needle: &[u8]| {
        head.windows(needle.len())
            .position(|window| window == needle)
    };
    let (moov, mdat) = (find(b"moov"), find(b"mdat"));
    assert!(
        moov.is_some() && mdat.is_some() && moov < mdat,
        "faststart violated for {} (moov={moov:?}, mdat={mdat:?})",
        path.display()
    );
}

fn contains_window(args: &[String], needle: &[&str]) -> bool {
    args.windows(needle.len())
        .any(|window| window.iter().map(String::as_str).eq(needle.iter().copied()))
}

fn pixel(rgb: &[u8], width: usize, x: usize, y: usize) -> (u8, u8, u8) {
    let offset = (y * width + x) * 3;
    (rgb[offset], rgb[offset + 1], rgb[offset + 2])
}

fn is_red(rgb: (u8, u8, u8)) -> bool {
    rgb.0 > 170 && rgb.1 < 90 && rgb.2 < 90
}

fn parse_mean_volume(stderr: &str) -> Option<f64> {
    stderr.lines().find_map(|line| {
        let (_, rest) = line.split_once("mean_volume:")?;
        rest.split_whitespace().next()?.parse::<f64>().ok()
    })
}

fn mean_volume(tools: &FfmpegTools, path: &Path) -> f64 {
    let args = strings(&[
        "-hide_banner",
        "-nostats",
        "-i",
        &path.to_string_lossy(),
        "-vn",
        "-af",
        "volumedetect",
        "-f",
        "null",
        "-",
    ]);
    let output = run_ffmpeg(tools, &args, Duration::from_secs(30));
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        output.status.success(),
        "volumedetect failed for {}: {stderr}",
        path.display()
    );
    parse_mean_volume(&stderr).unwrap_or_else(|| panic!("no mean_volume in stderr: {stderr}"))
}

fn fixture_source(tools: &FfmpegTools, dir: &Path) -> PathBuf {
    let source = dir.join("source.mp4");
    render_source(tools, &source, 4.0, true);
    source
}

#[test]
fn copy_fast_path_full_trim_end_and_trim_start() {
    let tools = locate_tools();
    let dir = tempfile::tempdir().expect("tempdir");
    let source = fixture_source(&tools, dir.path());
    let source_bytes = fs::read(&source).expect("read source");
    let source_probe = probe(&tools, &source);
    assert_eq!(
        video_streams(&source_probe)[0].codec_name.as_deref(),
        Some("h264")
    );
    assert_eq!(
        audio_streams(&source_probe)[0].codec_name.as_deref(),
        Some("aac")
    );

    // (a) Full copy: duration 4.0 s, h264 + aac, faststart.
    let full_out = dir.path().join("full.mp4");
    let full = edl_with_audio(4_000);
    let render = Render {
        tools: &tools,
        source: &source,
        camera: None,
        output: &full_out,
        audio_tracks: 1,
    };
    let full_args = render.args(&full);
    assert!(contains_window(&full_args, &["-map", "0", "-c", "copy"]));
    assert!(!contains_window(&full_args, &["-c:v"]));
    render.run(&full);
    let info = probe(&tools, &full_out);
    assert_near(info.duration_ms, 4_000, 100, "full copy duration");
    assert_h264_aac(&info, 320, 180);
    assert_faststart(&full_out);
    println!(
        "copy full: duration_ms={} 320x180 h264+aac",
        info.duration_ms
    );

    // (b1) Trim end to [0, 2000] via stream copy (`-t 2.000`).
    let trim_end_out = dir.path().join("trim-end.mp4");
    let mut trim_end = full.clone();
    trim_end.keep = vec![TimeRange {
        in_ms: 0,
        out_ms: 2_000,
    }];
    let render_end = Render {
        tools: &tools,
        source: &source,
        camera: None,
        output: &trim_end_out,
        audio_tracks: 1,
    };
    let end_args = render_end.args(&trim_end);
    assert!(
        contains_window(&end_args, &["-c", "copy"]),
        "trim-end must use stream copy: {end_args:?}"
    );
    assert!(contains_window(&end_args, &["-t", "2.000"]));
    assert!(!end_args.iter().any(|arg| arg == "-ss"));
    render_end.run(&trim_end);
    let info = probe(&tools, &trim_end_out);
    assert_near(info.duration_ms, 2_000, 200, "trim-end duration");
    assert_h264_aac(&info, 320, 180);
    println!("copy trim-end [0,2000]: duration_ms={}", info.duration_ms);

    // (b2) Trim start to [1000, 4000] via stream copy (`-ss 1.000`).
    let trim_start_out = dir.path().join("trim-start.mp4");
    let mut trim_start = full.clone();
    trim_start.keep = vec![TimeRange {
        in_ms: 1_000,
        out_ms: 4_000,
    }];
    let render_start = Render {
        tools: &tools,
        source: &source,
        camera: None,
        output: &trim_start_out,
        audio_tracks: 1,
    };
    let start_args = render_start.args(&trim_start);
    assert!(
        contains_window(&start_args, &["-c", "copy"]),
        "trim-start must use stream copy: {start_args:?}"
    );
    assert!(contains_window(&start_args, &["-ss", "1.000"]));
    assert!(!start_args.iter().any(|arg| arg == "-t"));
    render_start.run(&trim_start);
    let info = probe(&tools, &trim_start_out);
    assert_near(info.duration_ms, 3_000, 200, "trim-start duration");
    assert_h264_aac(&info, 320, 180);
    println!(
        "copy trim-start [1000,4000]: duration_ms={}",
        info.duration_ms
    );

    // The source fixture is never rewritten by exports.
    assert_eq!(fs::read(&source).expect("read source after"), source_bytes);
}

#[test]
fn middle_cut_reencodes_and_concats_two_keep_intervals() {
    let tools = locate_tools();
    let dir = tempfile::tempdir().expect("tempdir");
    let source = fixture_source(&tools, dir.path());
    let output = dir.path().join("cut.mp4");
    let mut edit = edl_with_audio(4_000);
    edit.keep = vec![
        TimeRange {
            in_ms: 200,
            out_ms: 1_200,
        },
        TimeRange {
            in_ms: 2_200,
            out_ms: 3_400,
        },
    ];
    let render = Render {
        tools: &tools,
        source: &source,
        camera: None,
        output: &output,
        audio_tracks: 1,
    };
    let args = render.args(&edit);
    assert!(!contains_window(&args, &["-c", "copy"]));
    let graph = &args[args
        .iter()
        .position(|arg| arg == "-filter_complex")
        .expect("graph")
        + 1];
    assert!(graph.contains("concat=n=2:v=1:a=0[vcat]"), "{graph}");
    assert!(graph.contains("concat=n=2:v=0:a=1[a0c]"), "{graph}");

    render.run(&edit);
    let info = probe(&tools, &output);
    assert_near(info.duration_ms, 2_200, 300, "middle cut duration");
    assert_h264_aac(&info, 320, 180);
    assert_faststart(&output);
    println!(
        "re-encode cut [200,1200]+[2200,3400]: duration_ms={} 320x180 h264+aac",
        info.duration_ms
    );
}

#[test]
fn crop_outputs_exact_even_dimensions() {
    let tools = locate_tools();
    let dir = tempfile::tempdir().expect("tempdir");
    let source = fixture_source(&tools, dir.path());
    let output = dir.path().join("crop.mp4");
    let mut edit = edl_with_audio(4_000);
    edit.crop = Some(NormRect {
        x: 0.25,
        y: 0.25,
        w: 0.5,
        h: 0.5,
    });
    let render = Render {
        tools: &tools,
        source: &source,
        camera: None,
        output: &output,
        audio_tracks: 1,
    };
    let args = render.args(&edit);
    let graph = &args[args
        .iter()
        .position(|arg| arg == "-filter_complex")
        .expect("graph")
        + 1];
    assert!(
        graph.contains(
            "crop=trunc(iw*0.5/2)*2:trunc(ih*0.5/2)*2:trunc(iw*0.25/2)*2:trunc(ih*0.25/2)*2[vcrop]"
        ),
        "{graph}"
    );
    assert!(contains_window(&args, &["-map", "[vcrop]"]));

    render.run(&edit);
    let info = probe(&tools, &output);
    assert_near(info.duration_ms, 4_000, 250, "crop duration");
    assert_h264_aac(&info, 160, 90);
    assert_faststart(&output);
    println!(
        "crop 0.25,0.25,0.5,0.5: duration_ms={} 160x90 h264+aac",
        info.duration_ms
    );
}

#[test]
fn overlay_camera_draws_red_pixels_inside_the_normalized_rect() {
    let tools = locate_tools();
    let dir = tempfile::tempdir().expect("tempdir");
    let source = fixture_source(&tools, dir.path());
    let camera = dir.path().join("cam.mp4");
    render_camera(&tools, &camera, 4.0);
    let output = dir.path().join("overlay.mp4");
    let mut edit = edl_with_audio(4_000);
    edit.overlays = vec![Overlay {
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
    let render = Render {
        tools: &tools,
        source: &source,
        camera: Some(&camera),
        output: &output,
        audio_tracks: 1,
    };
    let args = render.args(&edit);
    assert!(contains_window(
        &args,
        &[
            "-i",
            &source.to_string_lossy(),
            "-i",
            &camera.to_string_lossy()
        ]
    ));
    let graph = &args[args
        .iter()
        .position(|arg| arg == "-filter_complex")
        .expect("graph")
        + 1];
    assert!(
        graph.contains("scale=trunc(320*0.25/2)*2:trunc(180*0.25/2)*2[cam]"),
        "{graph}"
    );
    assert!(
        graph.contains("overlay=x=trunc(W*0.7):y=trunc(H*0.7):eof_action=pass[vout]"),
        "{graph}"
    );
    assert!(contains_window(&args, &["-map", "[vout]"]));

    render.run(&edit);
    let info = probe(&tools, &output);
    assert_near(info.duration_ms, 4_000, 250, "overlay duration");
    assert_h264_aac(&info, 320, 180);
    println!(
        "overlay camera 0.7,0.7,0.25,0.25: duration_ms={} 320x180 h264+aac",
        info.duration_ms
    );

    // Extract one RGB24 frame at t=1.0 s and inspect pixels. The overlay rect
    // normalizes to x=224..303, y=126..169 (80x44 even-scaled camera).
    let frame_args = strings(&[
        "-hide_banner",
        "-nostdin",
        "-loglevel",
        "error",
        "-ss",
        "1.000",
        "-i",
        &output.to_string_lossy(),
        "-frames:v",
        "1",
        "-f",
        "rawvideo",
        "-pix_fmt",
        "rgb24",
        "-",
    ]);
    let frame = run_ffmpeg(&tools, &frame_args, FIXTURE_TIMEOUT);
    assert!(
        frame.status.success(),
        "frame extraction failed: {}",
        String::from_utf8_lossy(&frame.stderr)
    );
    assert_eq!(
        frame.stdout.len(),
        320 * 180 * 3,
        "unexpected raw frame size (stderr: {})",
        String::from_utf8_lossy(&frame.stderr)
    );
    let center = pixel(&frame.stdout, 320, 264, 148);
    println!("overlay sample (264,148) = {center:?}");
    assert!(
        is_red(center),
        "overlay center pixel should be predominantly red, got {center:?}"
    );
    let corner = pixel(&frame.stdout, 320, 10, 10);
    println!("top-left sample (10,10) = {corner:?}");
    assert!(
        !is_red(corner),
        "top-left pixel must not be camera red, got {corner:?}"
    );
}

#[test]
fn volume_filter_changes_mean_volume_by_about_twelve_db() {
    let tools = locate_tools();
    let dir = tempfile::tempdir().expect("tempdir");
    let source = fixture_source(&tools, dir.path());
    let unit_out = dir.path().join("gain-1.mp4");
    let quarter_out = dir.path().join("gain-025.mp4");

    // A crop forces the re-encode path in both exports so the only difference
    // is the microphone gain (1.0 vs 0.25).
    let mut unit_edit = edl_with_audio(4_000);
    unit_edit.crop = Some(NormRect {
        x: 0.25,
        y: 0.25,
        w: 0.5,
        h: 0.5,
    });
    unit_edit.volume = Volume {
        mic: 1.0,
        system: 1.0,
    };
    let mut quarter_edit = unit_edit.clone();
    quarter_edit.volume = Volume {
        mic: 0.25,
        system: 1.0,
    };

    let unit_render = Render {
        tools: &tools,
        source: &source,
        camera: None,
        output: &unit_out,
        audio_tracks: 1,
    };
    let unit_args = unit_render.args(&unit_edit);
    let unit_graph = &unit_args[unit_args
        .iter()
        .position(|arg| arg == "-filter_complex")
        .expect("graph")
        + 1];
    assert!(!unit_graph.contains("volume="), "{unit_graph}");
    unit_render.run(&unit_edit);

    let quarter_render = Render {
        tools: &tools,
        source: &source,
        camera: None,
        output: &quarter_out,
        audio_tracks: 1,
    };
    let quarter_args = quarter_render.args(&quarter_edit);
    let quarter_graph = &quarter_args[quarter_args
        .iter()
        .position(|arg| arg == "-filter_complex")
        .expect("graph")
        + 1];
    assert!(
        quarter_graph.contains("[a0c]volume=0.250[a0out]"),
        "{quarter_graph}"
    );
    assert!(contains_window(&quarter_args, &["-map", "[a0out]"]));
    quarter_render.run(&quarter_edit);

    for out in [&unit_out, &quarter_out] {
        let info = probe(&tools, out);
        assert_h264_aac(&info, 160, 90);
    }

    let unit_mean = mean_volume(&tools, &unit_out);
    let quarter_mean = mean_volume(&tools, &quarter_out);
    let delta = unit_mean - quarter_mean;
    println!(
        "mean_volume: gain 1.0 = {unit_mean} dB, gain 0.25 = {quarter_mean} dB, delta = {delta} dB"
    );
    assert!(
        (delta - 12.0).abs() <= 3.0,
        "expected ~12 dB attenuation (20*log10(4)), got {delta} dB (unit={unit_mean}, quarter={quarter_mean})"
    );
}

#[test]
fn video_only_source_export_has_no_audio_stream_and_uses_an() {
    let tools = locate_tools();
    let dir = tempfile::tempdir().expect("tempdir");
    let source = dir.path().join("video_only.mp4");
    render_source(&tools, &source, 4.0, false);
    let source_info = probe(&tools, &source);
    assert!(audio_streams(&source_info).is_empty());
    let output = dir.path().join("silent.mp4");
    let mut edit = edl_video_only(4_000);
    edit.crop = Some(NormRect {
        x: 0.25,
        y: 0.25,
        w: 0.5,
        h: 0.5,
    });
    let render = Render {
        tools: &tools,
        source: &source,
        camera: None,
        output: &output,
        audio_tracks: 0,
    };
    let args = render.args(&edit);
    assert!(args.iter().any(|arg| arg == "-an"), "missing -an: {args:?}");
    assert!(!contains_window(&args, &["-c:a"]));
    assert!(!contains_window(&args, &["-map", "[a0c]"]));

    render.run(&edit);
    let info = probe(&tools, &output);
    assert_near(info.duration_ms, 4_000, 250, "video-only duration");
    println!(
        "video-only crop: duration_ms={} streams={}",
        info.duration_ms,
        info.streams.len()
    );
    assert!(
        audio_streams(&info).is_empty(),
        "output must have no audio: {info:?}"
    );
    let video = video_streams(&info);
    assert_eq!(video.len(), 1);
    assert_eq!(video[0].codec_name.as_deref(), Some("h264"));
    assert_eq!((video[0].width, video[0].height), (Some(160), Some(90)));
}

#[test]
fn missing_camera_is_fine_without_a_visible_overlay() {
    let tools = locate_tools();
    let dir = tempfile::tempdir().expect("tempdir");
    let source = fixture_source(&tools, dir.path());
    let missing_camera = dir.path().join("does-not-exist.mp4");
    assert!(!missing_camera.exists());

    // Re-encode path without any camera input.
    let crop_out = dir.path().join("no-camera-crop.mp4");
    let mut crop_edit = edl_with_audio(4_000);
    crop_edit.crop = Some(NormRect {
        x: 0.25,
        y: 0.25,
        w: 0.5,
        h: 0.5,
    });
    let crop_render = Render {
        tools: &tools,
        source: &source,
        camera: None,
        output: &crop_out,
        audio_tracks: 1,
    };
    crop_render.run(&crop_edit);
    let info = probe(&tools, &crop_out);
    assert_h264_aac(&info, 160, 90);
    assert_near(info.duration_ms, 4_000, 250, "crop duration without camera");

    // Fast path with camera = None (missing path is not touched).
    let copy_out = dir.path().join("no-camera-copy.mp4");
    let copy_edit = edl_with_audio(4_000);
    let copy_render = Render {
        tools: &tools,
        source: &source,
        camera: None,
        output: &copy_out,
        audio_tracks: 1,
    };
    copy_render.run(&copy_edit);
    let info = probe(&tools, &copy_out);
    assert_h264_aac(&info, 320, 180);

    // A visible overlay without a camera path is rejected before spawning.
    let mut bad = edl_with_audio(4_000);
    bad.overlays = vec![Overlay {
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
    let spec = ExportSpec {
        edl: &bad,
        source: &source,
        camera: None,
        output: &copy_out,
        encoder: Encoder::X264,
        quality: Quality::Balanced,
        audio_tracks: 1,
    };
    let err =
        run_export(&tools, &spec, EXPORT_TIMEOUT).expect_err("visible overlay requires camera");
    assert!(
        matches!(err, MediaError::InvalidInput(_)),
        "unexpected error: {err}"
    );
}
