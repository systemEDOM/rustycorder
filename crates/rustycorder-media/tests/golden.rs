//! Pure golden tests: exact argv shapes, ladders, crop math and version parsing.

use std::ffi::OsString;
use std::path::{Path, PathBuf};

use rustycorder_core::{EncoderPreference, Quality, Rect};
use rustycorder_media::{
    CropMargins, Encoder, EncoderMatrix, MediaError, SegmentSource, SegmentSpec, concat_list_file,
    crop_margins, encoder_probe_args, finalize_args, ladder, parse_ffmpeg_version, probe_args,
    quality_args, resolve_encoder, segment_args,
};

fn argv(args: &[OsString]) -> Vec<String> {
    args.iter()
        .map(|arg| arg.to_string_lossy().into_owned())
        .collect()
}

fn has_window(args: &[String], needle: &[&str]) -> bool {
    args.windows(needle.len())
        .any(|window| window.iter().map(String::as_str).eq(needle.iter().copied()))
}

const REAL_FFMPEG_9: &str = "ffmpeg version 9.0.2-full_build-www.gyan.dev Copyright (c) 2000-2026 the FFmpeg developers\nbuilt with gcc 16.2.0 (Rev3, Built by MSYS2 project)\nconfiguration: --enable-gpl --enable-version3\n";
const REAL_FFMPEG_7: &str = "ffmpeg version 7.1.1-essentials_build-www.gyan.dev Copyright (c) 2000-2024 the FFmpeg developers\nbuilt with gcc 14.2.0\n";
const REAL_FFPROBE_9: &str = "ffprobe version 9.0.2-full_build-www.gyan.dev Copyright (c) 2007-2026 the FFmpeg developers\nbuilt with gcc 16.2.0 (Rev3, Built by MSYS2 project)\n";

#[test]
fn parses_real_ffmpeg_version_lines() {
    assert_eq!(
        parse_ffmpeg_version(REAL_FFMPEG_9),
        Some(("9.0.2".to_string(), 9))
    );
    assert_eq!(
        parse_ffmpeg_version(REAL_FFMPEG_7),
        Some(("7.1.1".to_string(), 7))
    );
    assert_eq!(
        parse_ffmpeg_version(REAL_FFPROBE_9),
        Some(("9.0.2".to_string(), 9))
    );
    assert_eq!(
        parse_ffmpeg_version("ffmpeg version 10.1.2-custom\r\n"),
        Some(("10.1.2".to_string(), 10))
    );
    assert_eq!(
        parse_ffmpeg_version("ffmpeg version 8.0"),
        Some(("8.0".to_string(), 8))
    );
}

#[test]
fn version_parsing_rejects_git_and_non_numeric_builds() {
    assert_eq!(parse_ffmpeg_version(""), None);
    assert_eq!(parse_ffmpeg_version("   \n"), None);
    assert_eq!(
        parse_ffmpeg_version("ffmpeg version n7.1 Copyright (c) 2000-2024"),
        None
    );
    assert_eq!(
        parse_ffmpeg_version("ffmpeg version git-2024-01-01-abc123 Copyright"),
        None
    );
    assert_eq!(
        parse_ffmpeg_version("ffmpeg version N-116297-g1234abcd Copyright"),
        None
    );
    assert_eq!(parse_ffmpeg_version("ffprobe 9.0.2-full_build"), None);
    assert_eq!(parse_ffmpeg_version("ffmpeg version 9..1"), None);
    assert_eq!(parse_ffmpeg_version("ffmpeg version 9.0."), None);
    assert_eq!(parse_ffmpeg_version("ffmpeg version -9.0.2"), None);
    assert_eq!(parse_ffmpeg_version("error: not ffmpeg at all"), None);
}

#[test]
fn ladder_orders_auto_and_specific_preferences() {
    use Encoder::{Amf, Mf, Nvenc, Qsv, X264};
    assert_eq!(ladder(EncoderPreference::Auto), [Nvenc, Amf, Qsv, Mf, X264]);
    assert_eq!(
        ladder(EncoderPreference::Nvenc),
        [Nvenc, Amf, Qsv, Mf, X264]
    );
    assert_eq!(ladder(EncoderPreference::Amf), [Amf, Nvenc, Qsv, Mf, X264]);
    assert_eq!(ladder(EncoderPreference::Qsv), [Qsv, Nvenc, Amf, Mf, X264]);
    assert_eq!(ladder(EncoderPreference::Mf), [Mf, Nvenc, Amf, Qsv, X264]);
    assert_eq!(ladder(EncoderPreference::X264), [X264, Nvenc, Amf, Qsv, Mf]);

    for encoder in Encoder::ALL {
        let names = [encoder.ffmpeg_name(), encoder.as_str()];
        assert_eq!(Encoder::from_name(names[0]), Some(encoder));
        assert_eq!(Encoder::from_name(names[1]), Some(encoder));
        assert_eq!(encoder.to_string(), names[0]);
    }
    assert_eq!(Encoder::from_name("h264_unknown"), None);
    assert_eq!(Encoder::from_name(""), None);
}

#[test]
fn quality_args_golden_for_every_encoder_and_quality() {
    use Encoder::{Amf, Mf, Nvenc, Qsv, X264};
    use Quality::{Balanced, High, Small};

    let cases: [(Encoder, Quality, &[&str]); 15] = [
        (
            Nvenc,
            High,
            &[
                "-preset", "p4", "-tune", "hq", "-rc", "vbr", "-cq", "23", "-b:v", "0", "-maxrate",
                "20M", "-bufsize", "40M",
            ],
        ),
        (
            Nvenc,
            Balanced,
            &[
                "-preset", "p4", "-tune", "hq", "-rc", "vbr", "-cq", "26", "-b:v", "0", "-maxrate",
                "12M", "-bufsize", "24M",
            ],
        ),
        (
            Nvenc,
            Small,
            &[
                "-preset", "p4", "-tune", "hq", "-rc", "vbr", "-cq", "30", "-b:v", "0", "-maxrate",
                "6M", "-bufsize", "12M",
            ],
        ),
        (
            Amf,
            High,
            &[
                "-quality",
                "balanced",
                "-rc",
                "qvbr",
                "-qvbr_quality_level",
                "23",
            ],
        ),
        (
            Amf,
            Balanced,
            &[
                "-quality",
                "balanced",
                "-rc",
                "qvbr",
                "-qvbr_quality_level",
                "26",
            ],
        ),
        (
            Amf,
            Small,
            &[
                "-quality",
                "balanced",
                "-rc",
                "qvbr",
                "-qvbr_quality_level",
                "30",
            ],
        ),
        (Qsv, High, &["-preset", "medium", "-global_quality", "23"]),
        (
            Qsv,
            Balanced,
            &["-preset", "medium", "-global_quality", "26"],
        ),
        (Qsv, Small, &["-preset", "medium", "-global_quality", "30"]),
        (Mf, High, &["-rate_control", "quality", "-quality", "70"]),
        (
            Mf,
            Balanced,
            &["-rate_control", "quality", "-quality", "60"],
        ),
        (Mf, Small, &["-rate_control", "quality", "-quality", "50"]),
        (X264, High, &["-preset", "veryfast", "-crf", "23"]),
        (X264, Balanced, &["-preset", "veryfast", "-crf", "26"]),
        (X264, Small, &["-preset", "veryfast", "-crf", "30"]),
    ];

    for (encoder, quality, expected) in cases {
        assert_eq!(
            argv(&quality_args(encoder, quality)),
            expected.to_vec(),
            "quality args mismatch for {encoder:?} / {quality:?}"
        );
    }
}

#[test]
fn encoder_probe_args_are_golden() {
    use Encoder::{Amf, Mf, Nvenc, Qsv, X264};
    let cases = [
        (Nvenc, "h264_nvenc"),
        (Amf, "h264_amf"),
        (Qsv, "h264_qsv"),
        (Mf, "h264_mf"),
        (X264, "libx264"),
    ];
    for (encoder, name) in cases {
        assert_eq!(
            argv(&encoder_probe_args(encoder)),
            [
                "-nostdin",
                "-hide_banner",
                "-loglevel",
                "error",
                "-f",
                "lavfi",
                "-i",
                "color=c=black:s=640x360:r=30",
                "-frames:v",
                "30",
                "-c:v",
                name,
                "-f",
                "null",
                "-",
            ]
        );
    }
}

#[test]
fn resolve_encoder_prefers_requested_then_ladder_order() {
    let matrix = EncoderMatrix {
        working: vec![Encoder::Mf, Encoder::X264],
        failed: vec![
            (Encoder::Nvenc, "no gpu".into()),
            (Encoder::Amf, "no gpu".into()),
            (Encoder::Qsv, "no gpu".into()),
        ],
        attempted_ms: 123,
    };
    let resolved = |pref| resolve_encoder(pref, &matrix).ok();
    assert_eq!(resolved(EncoderPreference::Auto), Some(Encoder::Mf));
    assert_eq!(resolved(EncoderPreference::X264), Some(Encoder::X264));
    // Requested encoder failed -> fall back to the first working one in ladder order.
    assert_eq!(resolved(EncoderPreference::Nvenc), Some(Encoder::Mf));

    let matrix = EncoderMatrix {
        working: vec![Encoder::Amf, Encoder::X264],
        failed: vec![],
        attempted_ms: 0,
    };
    // ladder(Qsv) = [Qsv, Nvenc, Amf, Mf, X264] -> Amf wins over X264.
    assert_eq!(
        resolve_encoder(EncoderPreference::Qsv, &matrix).ok(),
        Some(Encoder::Amf)
    );

    let empty = EncoderMatrix::default();
    assert!(matches!(
        resolve_encoder(EncoderPreference::Auto, &empty),
        Err(MediaError::NoWorkingEncoder)
    ));
}

#[test]
fn crop_margins_math() {
    assert_eq!(
        crop_margins(2560, 1440, Rect::new(100, 100, 640, 360)).expect("valid region"),
        CropMargins {
            left: 100,
            top: 100,
            right: 1820,
            bottom: 980,
        }
    );
    assert_eq!(
        crop_margins(1920, 1080, Rect::new(1280, 720, 640, 360)).expect("edge region"),
        CropMargins {
            left: 1280,
            top: 720,
            right: 0,
            bottom: 0,
        }
    );
    assert_eq!(
        crop_margins(1920, 1080, Rect::new(0, 0, 1920, 1080)).expect("full region"),
        CropMargins {
            left: 0,
            top: 0,
            right: 0,
            bottom: 0,
        }
    );
}

#[test]
fn crop_margins_rejects_invalid_regions() {
    let invalid = [
        (0, 1080, Rect::new(0, 0, 100, 100)),
        (1920, 0, Rect::new(0, 0, 100, 100)),
        (1920, 1080, Rect::new(0, 0, 0, 100)),
        (1920, 1080, Rect::new(0, 0, 101, 100)),
        (1920, 1080, Rect::new(0, 0, 100, 99)),
        (1920, 1080, Rect::new(-2, 0, 100, 100)),
        (1920, 1080, Rect::new(0, -2, 100, 100)),
        (1920, 1080, Rect::new(1300, 730, 640, 360)),
        (1920, 1080, Rect::new(1822, 0, 100, 100)),
        (1920, 1080, Rect::new(0, 982, 100, 100)),
    ];
    for (width, height, region) in invalid {
        let err = crop_margins(width, height, region).expect_err("region should be rejected");
        assert!(
            matches!(err, MediaError::InvalidInput(_)),
            "unexpected error: {err}"
        );
    }
}

const OUT_MKV: &str = r"C:\work\seg-0001.mkv";

#[test]
fn segment_args_gfxcapture_no_region_no_audio_golden() {
    let spec = SegmentSpec {
        source: SegmentSource::GfxCapture {
            monitor_idx: 0,
            monitor_width: 1920,
            monitor_height: 1080,
            region: None,
        },
        fps: 30,
        cursor: true,
        encoder: Encoder::Nvenc,
        quality: Quality::High,
        audio_pipes: Vec::new(),
        output: PathBuf::from(OUT_MKV),
    };
    let args = segment_args(&spec).expect("valid spec");
    assert_eq!(
        argv(&args),
        [
            "-hide_banner",
            "-loglevel",
            "error",
            "-progress",
            "pipe:1",
            "-nostats",
            "-y",
            "-filter_complex",
            "gfxcapture=monitor_idx=0:max_framerate=30:capture_cursor=1,hwdownload,format=bgra,fps=30,format=yuv420p[v]",
            "-map",
            "[v]",
            "-c:v",
            "h264_nvenc",
            "-preset",
            "p4",
            "-tune",
            "hq",
            "-rc",
            "vbr",
            "-cq",
            "23",
            "-b:v",
            "0",
            "-maxrate",
            "20M",
            "-bufsize",
            "40M",
            "-pix_fmt",
            "yuv420p",
            "-g",
            "60",
            "-an",
            "-flush_packets",
            "1",
            "-f",
            "matroska",
            OUT_MKV,
        ]
    );
    // Recording jobs must NOT disable stdin: it is how we send "q\n" to stop.
    assert!(!argv(&args).iter().any(|arg| arg == "-nostdin"));
}

#[test]
fn segment_args_gfxcapture_region_two_audio_pipes_golden() {
    let mic = r"\\.\pipe\rustycorder-sess-mic";
    let system = r"\\.\pipe\rustycorder-sess-system";
    let spec = SegmentSpec {
        source: SegmentSource::GfxCapture {
            monitor_idx: 1,
            monitor_width: 2560,
            monitor_height: 1440,
            region: Some(Rect::new(100, 100, 640, 360)),
        },
        fps: 30,
        cursor: false,
        encoder: Encoder::Amf,
        quality: Quality::Balanced,
        audio_pipes: vec![mic.to_string(), system.to_string()],
        output: PathBuf::from(r"C:\work\seg-0002.mkv"),
    };
    let args = segment_args(&spec).expect("valid spec");
    assert_eq!(
        argv(&args),
        [
            "-hide_banner",
            "-loglevel",
            "error",
            "-progress",
            "pipe:1",
            "-nostats",
            "-y",
            "-filter_complex",
            "gfxcapture=monitor_idx=1:max_framerate=30:capture_cursor=0:crop_left=100:crop_top=100:crop_right=1820:crop_bottom=980,hwdownload,format=bgra,fps=30,format=yuv420p[v]",
            "-f",
            "f32le",
            "-ar",
            "48000",
            "-ac",
            "2",
            "-i",
            mic,
            "-f",
            "f32le",
            "-ar",
            "48000",
            "-ac",
            "2",
            "-i",
            system,
            "-map",
            "[v]",
            "-map",
            "0:a:0",
            "-map",
            "1:a:0",
            "-c:v",
            "h264_amf",
            "-quality",
            "balanced",
            "-rc",
            "qvbr",
            "-qvbr_quality_level",
            "26",
            "-pix_fmt",
            "yuv420p",
            "-g",
            "60",
            "-c:a",
            "aac",
            "-b:a",
            "160k",
            "-ac",
            "2",
            "-flush_packets",
            "1",
            "-f",
            "matroska",
            r"C:\work\seg-0002.mkv",
        ]
    );
}

#[test]
fn segment_args_gfxcapture_one_audio_pipe_60fps_golden() {
    let mic = r"\\.\pipe\rustycorder-sess-mic";
    let spec = SegmentSpec {
        source: SegmentSource::GfxCapture {
            monitor_idx: 0,
            monitor_width: 1920,
            monitor_height: 1080,
            region: None,
        },
        fps: 60,
        cursor: true,
        encoder: Encoder::X264,
        quality: Quality::Small,
        audio_pipes: vec![mic.to_string()],
        output: PathBuf::from(OUT_MKV),
    };
    let args = segment_args(&spec).expect("valid spec");
    assert_eq!(
        argv(&args),
        [
            "-hide_banner",
            "-loglevel",
            "error",
            "-progress",
            "pipe:1",
            "-nostats",
            "-y",
            "-filter_complex",
            "gfxcapture=monitor_idx=0:max_framerate=60:capture_cursor=1,hwdownload,format=bgra,fps=60,format=yuv420p[v]",
            "-f",
            "f32le",
            "-ar",
            "48000",
            "-ac",
            "2",
            "-i",
            mic,
            "-map",
            "[v]",
            "-map",
            "0:a:0",
            "-c:v",
            "libx264",
            "-preset",
            "veryfast",
            "-crf",
            "30",
            "-pix_fmt",
            "yuv420p",
            "-g",
            "120",
            "-c:a",
            "aac",
            "-b:a",
            "160k",
            "-ac",
            "2",
            "-flush_packets",
            "1",
            "-f",
            "matroska",
            OUT_MKV,
        ]
    );
}

#[test]
fn segment_args_lavfi_with_audio_golden() {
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
        output: PathBuf::from("lavfi.mkv"),
    };
    let args = segment_args(&spec).expect("valid spec");
    assert_eq!(
        argv(&args),
        [
            "-hide_banner",
            "-loglevel",
            "error",
            "-progress",
            "pipe:1",
            "-nostats",
            "-y",
            "-filter_complex",
            "testsrc2=size=640x360:rate=30:duration=1,format=yuv420p[v]",
            "-f",
            "lavfi",
            "-i",
            "sine=frequency=440:sample_rate=48000:duration=1",
            "-map",
            "[v]",
            "-map",
            "0:a:0",
            "-c:v",
            "libx264",
            "-preset",
            "veryfast",
            "-crf",
            "26",
            "-pix_fmt",
            "yuv420p",
            "-g",
            "60",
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
            "lavfi.mkv",
        ]
    );
}

#[test]
fn segment_args_lavfi_without_audio_uses_source_fps_golden() {
    let spec = SegmentSpec {
        source: SegmentSource::Lavfi {
            width: 320,
            height: 240,
            fps: 24,
            duration_s: 1.5,
            with_audio: false,
            realtime: false,
        },
        // For Lavfi the source's fps drives both the graph and the GOP size.
        fps: 30,
        cursor: true,
        encoder: Encoder::Mf,
        quality: Quality::Small,
        audio_pipes: Vec::new(),
        output: PathBuf::from("lavfi-silent.mkv"),
    };
    let args = segment_args(&spec).expect("valid spec");
    assert_eq!(
        argv(&args),
        [
            "-hide_banner",
            "-loglevel",
            "error",
            "-progress",
            "pipe:1",
            "-nostats",
            "-y",
            "-filter_complex",
            "testsrc2=size=320x240:rate=24:duration=1.5,format=yuv420p[v]",
            "-map",
            "[v]",
            "-c:v",
            "h264_mf",
            "-rate_control",
            "quality",
            "-quality",
            "50",
            "-pix_fmt",
            "yuv420p",
            "-g",
            "48",
            "-an",
            "-flush_packets",
            "1",
            "-f",
            "matroska",
            "lavfi-silent.mkv",
        ]
    );
}

#[test]
fn segment_args_lavfi_with_sine_and_pipe_keeps_input_order_golden() {
    let mic = r"\\.\pipe\rustycorder-sess-mic";
    let spec = SegmentSpec {
        source: SegmentSource::Lavfi {
            width: 160,
            height: 90,
            fps: 30,
            duration_s: 0.5,
            with_audio: true,
            realtime: false,
        },
        fps: 30,
        cursor: false,
        encoder: Encoder::X264,
        quality: Quality::Balanced,
        audio_pipes: vec![mic.to_string()],
        output: PathBuf::from("both.mkv"),
    };
    let args = argv(&segment_args(&spec).expect("valid spec"));
    // Sine is input 0, the pipe is input 1; maps follow all inputs.
    let sine_input = args
        .iter()
        .position(|arg| arg == "sine=frequency=440:sample_rate=48000:duration=0.5")
        .expect("sine input present");
    let pipe_input = args
        .iter()
        .position(|arg| arg == mic)
        .expect("pipe input present");
    let video_map = args
        .iter()
        .position(|arg| arg == "[v]")
        .expect("video map present");
    assert!(sine_input < pipe_input);
    assert!(pipe_input < video_map);
    assert_eq!(
        &args[video_map - 1..video_map + 7],
        [
            "-map", "[v]", "-map", "0:a:0", "-map", "1:a:0", "-c:v", "libx264"
        ]
    );
    assert!(has_window(
        &args,
        &["-c:a", "aac", "-b:a", "160k", "-ac", "2"]
    ));
}

#[test]
fn segment_args_ddagrab_region_golden() {
    let spec = SegmentSpec {
        source: SegmentSource::Ddagrab {
            dxgi_output: 0,
            monitor_width: 1920,
            monitor_height: 1080,
            region: Some(Rect::new(1280, 720, 640, 360)),
        },
        fps: 60,
        cursor: true,
        encoder: Encoder::Mf,
        quality: Quality::High,
        audio_pipes: Vec::new(),
        output: PathBuf::from("ddagrab.mkv"),
    };
    let args = segment_args(&spec).expect("valid spec");
    assert_eq!(
        argv(&args),
        [
            "-hide_banner",
            "-loglevel",
            "error",
            "-progress",
            "pipe:1",
            "-nostats",
            "-y",
            "-filter_complex",
            "ddagrab=output_idx=0:framerate=60:draw_mouse=1:video_size=640x360:offset_x=1280:offset_y=720,hwdownload,format=bgra,format=yuv420p[v]",
            "-map",
            "[v]",
            "-c:v",
            "h264_mf",
            "-rate_control",
            "quality",
            "-quality",
            "70",
            "-pix_fmt",
            "yuv420p",
            "-g",
            "120",
            "-an",
            "-flush_packets",
            "1",
            "-f",
            "matroska",
            "ddagrab.mkv",
        ]
    );
}

#[test]
fn segment_args_ddagrab_full_monitor_golden() {
    let spec = SegmentSpec {
        source: SegmentSource::Ddagrab {
            dxgi_output: 1,
            monitor_width: 2560,
            monitor_height: 1440,
            region: None,
        },
        fps: 30,
        cursor: false,
        encoder: Encoder::Qsv,
        quality: Quality::High,
        audio_pipes: Vec::new(),
        output: PathBuf::from("ddagrab-full.mkv"),
    };
    let args = segment_args(&spec).expect("valid spec");
    assert_eq!(
        argv(&args),
        [
            "-hide_banner",
            "-loglevel",
            "error",
            "-progress",
            "pipe:1",
            "-nostats",
            "-y",
            "-filter_complex",
            "ddagrab=output_idx=1:framerate=30:draw_mouse=0,hwdownload,format=bgra,format=yuv420p[v]",
            "-map",
            "[v]",
            "-c:v",
            "h264_qsv",
            "-preset",
            "medium",
            "-global_quality",
            "23",
            "-pix_fmt",
            "yuv420p",
            "-g",
            "60",
            "-an",
            "-flush_packets",
            "1",
            "-f",
            "matroska",
            "ddagrab-full.mkv",
        ]
    );
}

fn base_spec() -> SegmentSpec {
    SegmentSpec {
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
        output: PathBuf::from("seg.mkv"),
    }
}

#[test]
fn segment_args_rejects_invalid_specs() {
    let mut spec = base_spec();
    spec.audio_pipes = vec!["a".into(), "b".into(), "c".into()];
    assert!(matches!(
        segment_args(&spec),
        Err(MediaError::InvalidInput(_))
    ));

    for bad_pipe in ["", "   ", "pipe\0name"] {
        let mut spec = base_spec();
        spec.audio_pipes = vec![bad_pipe.to_string()];
        assert!(
            matches!(segment_args(&spec), Err(MediaError::InvalidInput(_))),
            "pipe {bad_pipe:?} should be rejected"
        );
    }

    let mut spec = base_spec();
    spec.output = PathBuf::new();
    assert!(matches!(
        segment_args(&spec),
        Err(MediaError::InvalidInput(_))
    ));

    let mut spec = base_spec();
    spec.fps = 0;
    assert!(matches!(
        segment_args(&spec),
        Err(MediaError::InvalidInput(_))
    ));

    let mut spec = base_spec();
    spec.source = SegmentSource::GfxCapture {
        monitor_idx: 0,
        monitor_width: 1920,
        monitor_height: 1080,
        region: Some(Rect::new(100, 100, 641, 360)),
    };
    assert!(matches!(
        segment_args(&spec),
        Err(MediaError::InvalidInput(_))
    ));

    let mut spec = base_spec();
    spec.source = SegmentSource::Ddagrab {
        dxgi_output: 0,
        monitor_width: 1920,
        monitor_height: 1080,
        region: Some(Rect::new(1900, 0, 100, 100)),
    };
    assert!(matches!(
        segment_args(&spec),
        Err(MediaError::InvalidInput(_))
    ));

    for (duration, width) in [(0.0, 640), (f64::NAN, 640), (f64::INFINITY, 640), (1.0, 0)] {
        let mut spec = base_spec();
        spec.source = SegmentSource::Lavfi {
            width,
            height: 360,
            fps: 30,
            duration_s: duration,
            with_audio: false,
            realtime: false,
        };
        assert!(
            matches!(segment_args(&spec), Err(MediaError::InvalidInput(_))),
            "duration {duration}, width {width} should be rejected"
        );
    }
}

#[test]
fn concat_list_escapes_and_normalizes_paths() {
    let list = concat_list_file(&[
        PathBuf::from(r"C:\a\b.mkv"),
        PathBuf::from(r"C:\a\seg-0002.mkv"),
    ])
    .expect("valid segments");
    assert_eq!(list, "file 'C:/a/b.mkv'\nfile 'C:/a/seg-0002.mkv'\n");

    let quoted = concat_list_file(&[PathBuf::from(r"C:\work\it's.mkv")]).expect("valid path");
    assert_eq!(quoted, "file 'C:/work/it'\\''s.mkv'\n");

    let two_quotes = concat_list_file(&[PathBuf::from("D:/a'b'c.mkv")]).expect("valid path");
    assert_eq!(two_quotes, "file 'D:/a'\\''b'\\''c.mkv'\n");
}

#[test]
fn concat_list_rejects_empty_and_line_breaks() {
    assert!(matches!(
        concat_list_file(&[]),
        Err(MediaError::InvalidInput(_))
    ));
    for bad in ["C:\\a\\b\nc.mkv", "C:\\a\\b\rc.mkv", "line1\nline2"] {
        let err = concat_list_file(&[PathBuf::from(bad)]).expect_err("line break must fail");
        assert!(matches!(err, MediaError::InvalidInput(_)));
    }
}

fn strings(items: &[&str]) -> Vec<String> {
    items.iter().map(|item| (*item).to_string()).collect()
}

#[test]
fn finalize_args_golden_for_0_1_2_3_audio_streams() {
    let list = Path::new(r"C:\work\list.txt");
    let out = Path::new(r"C:\work\out.mp4");
    let list_text = r"C:\work\list.txt";
    let out_text = r"C:\work\out.mp4";

    let plain = strings(&[
        "-nostdin",
        "-hide_banner",
        "-loglevel",
        "error",
        "-y",
        "-f",
        "concat",
        "-safe",
        "0",
        "-i",
        list_text,
        "-c",
        "copy",
        "-movflags",
        "+faststart",
        out_text,
    ]);
    assert_eq!(argv(&finalize_args(list, out, 0)), plain);
    assert_eq!(argv(&finalize_args(list, out, 1)), plain);

    let mixed = |graph: &str| -> Vec<String> {
        let mut expected = strings(&[
            "-nostdin",
            "-hide_banner",
            "-loglevel",
            "error",
            "-y",
            "-f",
            "concat",
            "-safe",
            "0",
            "-i",
            list_text,
            "-filter_complex",
        ]);
        expected.push(graph.to_string());
        expected.extend(strings(&[
            "-map",
            "0:v:0",
            "-map",
            "[a]",
            "-c:v",
            "copy",
            "-c:a",
            "aac",
            "-b:a",
            "160k",
            "-movflags",
            "+faststart",
            out_text,
        ]));
        expected
    };
    assert_eq!(
        argv(&finalize_args(list, out, 2)),
        mixed("[0:a:0][0:a:1]amix=inputs=2:normalize=0[a]")
    );
    assert_eq!(
        argv(&finalize_args(list, out, 3)),
        mixed("[0:a:0][0:a:1][0:a:2]amix=inputs=3:normalize=0[a]")
    );
}

#[test]
fn probe_args_are_golden_and_keep_spaces_in_one_element() {
    let input = Path::new(r"C:\media\my clip.mkv");
    let args = probe_args(input);
    assert_eq!(
        argv(&args),
        [
            "-v",
            "error",
            "-print_format",
            "json",
            "-show_format",
            "-show_streams",
            r"C:\media\my clip.mkv",
        ]
    );
    assert_eq!(
        args.last().map(OsString::as_os_str),
        Some(input.as_os_str())
    );
}
