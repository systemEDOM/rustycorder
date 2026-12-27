//! Parser tests: `-progress pipe:1` fixtures and ffprobe JSON fixtures.

use rustycorder_media::{
    MediaError, ProbeInfo, ProbeStream, ProgressParser, ProgressState, parse_probe_json,
};

/// Real `-progress pipe:1` output captured from FFmpeg 9.0.2 on this host
/// (`libx264`, lavfi testsrc2, 1.3 s, `-re`), two blocks with `progress=continue`
/// then `progress=end`.
const PROGRESS_REAL_TWO_BLOCKS: &str = "\
frame=27
fps=0.00
stream_0_0_q=23.0
bitrate=   5.1kbits/s
total_size=577
out_time_us=900000
out_time_ms=900000
out_time=00:00:00.900000
dup_frames=0
drop_frames=0
speed=1.71x
progress=continue
frame=39
fps=0.00
stream_0_0_q=-1.0
bitrate= 354.3kbits/s
total_size=57572
out_time_us=1300000
out_time_ms=1300000
out_time=00:00:01.300000
dup_frames=0
drop_frames=0
speed=1.67x
progress=end
";

/// Real FFmpeg 9.0.2 output where the output is `-f null -`: `bitrate=N/A`,
/// `total_size=N/A`, a leading space in `speed= 1.7x`, and `fps=40.66` later.
const PROGRESS_REAL_NA_FIELDS: &str = "\
frame=26
fps=0.00
stream_0_0_q=23.0
bitrate=N/A
total_size=N/A
out_time_us=866667
out_time_ms=866667
out_time=00:00:00.866667
dup_frames=0
drop_frames=0
speed= 1.7x
progress=continue
frame=42
fps=40.66
stream_0_0_q=23.0
bitrate=N/A
total_size=N/A
out_time_us=1400000
out_time_ms=1400000
out_time=00:00:01.400000
dup_frames=0
drop_frames=0
speed=1.36x
progress=continue
frame=60
fps=40.50
stream_0_0_q=-1.0
bitrate=N/A
total_size=N/A
out_time_us=2000000
out_time_ms=2000000
out_time=00:00:02.000000
dup_frames=0
drop_frames=0
speed=1.35x
progress=end
";

fn feed_all(text: &str) -> Vec<ProgressState> {
    let mut parser = ProgressParser::new();
    let states = parser.feed(text);
    // A trailing partial line must not exist in these fixtures.
    assert!(parser.feed("").is_empty());
    states
}

#[test]
fn progress_parser_real_fixture_two_blocks() {
    let states = feed_all(PROGRESS_REAL_TWO_BLOCKS);
    assert_eq!(
        states,
        vec![
            ProgressState {
                frame: 27,
                out_time_us: 900_000,
                speed: Some(1.71),
                total_size: 577,
                ..ProgressState::default()
            },
            ProgressState {
                frame: 39,
                out_time_us: 1_300_000,
                speed: Some(1.67),
                total_size: 57_572,
                done: true,
                ..ProgressState::default()
            },
        ]
    );
}

#[test]
fn progress_parser_real_fixture_with_na_fields() {
    let states = feed_all(PROGRESS_REAL_NA_FIELDS);
    assert_eq!(
        states,
        vec![
            ProgressState {
                frame: 26,
                out_time_us: 866_667,
                speed: Some(1.7),
                ..ProgressState::default()
            },
            ProgressState {
                frame: 42,
                fps: 40.66,
                out_time_us: 1_400_000,
                speed: Some(1.36),
                ..ProgressState::default()
            },
            ProgressState {
                frame: 60,
                fps: 40.50,
                out_time_us: 2_000_000,
                speed: Some(1.35),
                done: true,
                ..ProgressState::default()
            },
        ]
    );
}

#[test]
fn progress_parser_handles_every_two_chunk_split() {
    let expected = feed_all(PROGRESS_REAL_TWO_BLOCKS);
    // ASCII fixture: every byte index is a valid char boundary.
    for split in 0..=PROGRESS_REAL_TWO_BLOCKS.len() {
        let mut parser = ProgressParser::new();
        let mut states = parser.feed(&PROGRESS_REAL_TWO_BLOCKS[..split]);
        states.extend(parser.feed(&PROGRESS_REAL_TWO_BLOCKS[split..]));
        assert_eq!(states, expected, "split at byte {split}");
    }
}

#[test]
fn progress_parser_handles_one_char_at_a_time_and_empty_feeds() {
    let expected = feed_all(PROGRESS_REAL_NA_FIELDS);
    let mut parser = ProgressParser::new();
    let mut states = Vec::new();
    for ch in PROGRESS_REAL_NA_FIELDS.chars() {
        let chunk = ch.to_string();
        states.extend(parser.feed(&chunk));
        states.extend(parser.feed(""));
    }
    assert_eq!(states, expected);
}

#[test]
fn progress_parser_does_not_emit_partial_trailing_block() {
    let mut parser = ProgressParser::new();
    assert!(parser.feed("frame=10\nfps=30.0\nspeed=1.5x").is_empty());
    let states = parser.feed("\nprogress=continue\n");
    assert_eq!(
        states,
        vec![ProgressState {
            frame: 10,
            fps: 30.0,
            speed: Some(1.5),
            ..ProgressState::default()
        }]
    );
    // The next block starts clean: keys that are absent fall back to defaults.
    let states = parser.feed("frame=20\nprogress=end\n");
    assert_eq!(
        states,
        vec![ProgressState {
            frame: 20,
            done: true,
            ..ProgressState::default()
        }]
    );
}

#[test]
fn progress_parser_tolerates_na_negative_out_time_and_resets_between_blocks() {
    let fixture = "\
frame=0
fps=N/A
stream_0_0_q=-1.0
bitrate=N/A
total_size=N/A
out_time_us=-577014
out_time_ms=-577014
out_time=-00:00:00.577014
dup_frames=0
drop_frames=2
speed=N/A
progress=continue
frame=15
fps=29.97
total_size=4096
out_time_us=500000
dup_frames=1
drop_frames=0
speed=2.5x
progress=end
";
    let states = feed_all(fixture);
    assert_eq!(
        states,
        vec![
            // Negative out_time_us is preserved (callers clamp); fps=N/A -> 0.0,
            // speed=N/A -> None, total_size=N/A -> 0.
            ProgressState {
                out_time_us: -577_014,
                drop_frames: 2,
                ..ProgressState::default()
            },
            // drop_frames is 0 again here (reset), dup_frames/fps updated.
            ProgressState {
                frame: 15,
                fps: 29.97,
                out_time_us: 500_000,
                drop_frames: 0,
                dup_frames: 1,
                speed: Some(2.5),
                total_size: 4096,
                done: true,
            },
        ]
    );
}

#[test]
fn progress_parser_accepts_crlf_and_ignores_unknown_or_malformed_lines() {
    let fixture = PROGRESS_REAL_TWO_BLOCKS.replace('\n', "\r\n");
    let mut polluted = String::from("garbage line without equals\n=empty-key\nprogress=weird\n");
    polluted.push_str(&fixture);
    polluted.push_str("progress=continue\nprogress=end\n");
    let states = feed_all(&polluted);
    let mut expected = feed_all(PROGRESS_REAL_TWO_BLOCKS);
    // The extra "progress=continue" opens an empty block that "progress=end"
    // closes, so an all-default final state is emitted as well.
    expected.push(ProgressState::default());
    expected.push(ProgressState {
        done: true,
        ..ProgressState::default()
    });
    assert_eq!(states, expected);
}

#[test]
fn progress_parser_speed_and_fps_variants() {
    let fixture = "\
frame=5
fps=29.97
speed=0.987x
progress=continue
frame=6
fps=30
speed=12.5X
progress=continue
frame=7
fps=N/A
speed=0.0x
progress=end
";
    let states = feed_all(fixture);
    assert_eq!(states[0].speed, Some(0.987));
    assert_eq!(states[0].fps, 29.97);
    assert_eq!(states[1].speed, Some(12.5));
    assert_eq!(states[1].fps, 30.0);
    assert_eq!(states[2].speed, Some(0.0));
    assert_eq!(states[2].fps, 0.0);
    assert!(states[2].done);
}

/// Real `ffprobe -v error -print_format json -show_format -show_streams`
/// output captured from ffprobe 9.0.2 on this host for a 0.4 s testsrc2 +
/// sine Matroska file (160x90 h264 30/1 + aac 48 kHz stereo).
const PROBE_REAL_FIXTURE: &str = r#"{
    "streams": [
        {
            "index": 0,
            "codec_name": "h264",
            "codec_long_name": "H.264 / AVC / MPEG-4 AVC / MPEG-4 part 10",
            "profile": "Constrained Baseline",
            "codec_type": "video",
            "codec_tag_string": "[0][0][0][0]",
            "codec_tag": "0x0000",
            "width": 160,
            "height": 90,
            "coded_width": 160,
            "coded_height": 90,
            "has_b_frames": 0,
            "pix_fmt": "yuv420p",
            "level": 11,
            "r_frame_rate": "30/1",
            "avg_frame_rate": "30/1",
            "time_base": "1/1000",
            "start_pts": 0,
            "start_time": "0.000000",
            "extradata_size": 39,
            "disposition": {
                "default": 0,
                "dub": 0,
                "original": 0
            },
            "tags": {
                "ENCODER": "Lavc63.1.102 libx264",
                "DURATION": "00:00:00.400000000"
            }
        },
        {
            "index": 1,
            "codec_name": "aac",
            "codec_long_name": "AAC (Advanced Audio Coding)",
            "profile": "LC",
            "codec_type": "audio",
            "sample_fmt": "fltp",
            "sample_rate": "48000",
            "channels": 2,
            "channel_layout": "stereo",
            "initial_padding": 1024,
            "r_frame_rate": "0/0",
            "avg_frame_rate": "0/0",
            "time_base": "1/1000",
            "start_pts": 0,
            "start_time": "0.000000",
            "extradata_size": 5,
            "tags": {
                "ENCODER": "Lavc63.1.102 aac",
                "DURATION": "00:00:00.421000000"
            }
        }
    ],
    "format": {
        "filename": "fixture.mkv",
        "nb_streams": 2,
        "nb_programs": 0,
        "format_name": "matroska,webm",
        "format_long_name": "Matroska / WebM",
        "start_time": "0.000000",
        "duration": "0.421000",
        "size": "26043",
        "bit_rate": "494878",
        "probe_score": 100,
        "tags": {
            "ENCODER": "Lavf63.1.102"
        }
    }
}"#;

#[test]
fn probe_json_parses_real_ffprobe_fixture() {
    let info = parse_probe_json(PROBE_REAL_FIXTURE).expect("fixture must parse");
    assert_eq!(
        info,
        ProbeInfo {
            duration_ms: 421,
            format_name: Some("matroska,webm".to_string()),
            size_bytes: Some(26_043),
            streams: vec![
                ProbeStream {
                    index: 0,
                    codec_type: "video".to_string(),
                    codec_name: Some("h264".to_string()),
                    width: Some(160),
                    height: Some(90),
                    avg_frame_rate: Some("30/1".to_string()),
                    r_frame_rate: Some("30/1".to_string()),
                    sample_rate: None,
                    channels: None,
                },
                ProbeStream {
                    index: 1,
                    codec_type: "audio".to_string(),
                    codec_name: Some("aac".to_string()),
                    width: None,
                    height: None,
                    avg_frame_rate: Some("0/0".to_string()),
                    r_frame_rate: Some("0/0".to_string()),
                    sample_rate: Some(48_000),
                    channels: Some(2),
                },
            ],
        }
    );
}

#[test]
fn probe_json_rounds_duration_and_accepts_numeric_or_missing_optional_fields() {
    let info = parse_probe_json(
        r#"{
            "format": {"duration": "1.2346", "size": 1234, "format_name": "mov,mp4,m4a,3gp,3g2,mj2"},
            "streams": [
                {"index": 0, "codec_type": "video", "codec_name": "h264", "width": 640, "height": 360, "avg_frame_rate": "30/1", "sample_rate": "N/A", "channels": 2}
            ]
        }"#,
    )
    .expect("valid json");
    assert_eq!(info.duration_ms, 1235);
    assert_eq!(info.size_bytes, Some(1234));
    assert_eq!(info.format_name.as_deref(), Some("mov,mp4,m4a,3gp,3g2,mj2"));
    assert_eq!(info.streams.len(), 1);
    assert_eq!(info.streams[0].width, Some(640));
    assert_eq!(info.streams[0].height, Some(360));
    assert_eq!(info.streams[0].sample_rate, None);
    assert_eq!(info.streams[0].channels, Some(2));

    let minimal = parse_probe_json(r#"{"format": {"duration": "0.0004"}}"#).expect("minimal");
    assert_eq!(minimal.duration_ms, 0);
    assert_eq!(minimal.format_name, None);
    assert_eq!(minimal.size_bytes, None);
    assert!(minimal.streams.is_empty());

    let rounding = parse_probe_json(r#"{"format": {"duration": "2.5006"}}"#).expect("rounding");
    assert_eq!(rounding.duration_ms, 2501);
    let rounding_down =
        parse_probe_json(r#"{"format": {"duration": "2.5004"}}"#).expect("rounding");
    assert_eq!(rounding_down.duration_ms, 2500);
}

#[test]
fn probe_json_rejects_malformed_or_incomplete_documents() {
    let cases = [
        "{not json",
        "",
        "[]",
        r#""text""#,
        r#"{"streams": []}"#,
        r#"{"format": {}}"#,
        r#"{"format": {"duration": null}}"#,
        r#"{"format": {"duration": "N/A"}}"#,
        r#"{"format": {"duration": 1.5}}"#,
        r#"{"format": {"duration": "-1.0"}}"#,
        r#"{"format": {"duration": "NaN"}}"#,
        r#"{"format": {"duration": "1.0"}, "streams": {}}"#,
        r#"{"format": {"duration": "1.0"}, "streams": [42]}"#,
        r#"{"format": {"duration": "1.0"}, "streams": [{"codec_type": "video"}]}"#,
        r#"{"format": {"duration": "1.0"}, "streams": [{"index": 0}]}"#,
        r#"{"format": {"duration": "1.0"}, "streams": [{"index": -1, "codec_type": "video"}]}"#,
    ];
    for json in cases {
        let err = parse_probe_json(json).expect_err("document must be rejected");
        assert!(
            matches!(err, MediaError::Probe(_)),
            "unexpected error for {json:?}: {err}"
        );
    }
}
