//! Pure EDL v1 → FFmpeg export argument builder and guarded export runner.
//!
//! # Semantics (alpha)
//!
//! The EDL is normalized first ([`Edl::normalize`]); invalid EDLs, more than two
//! audio tracks, or a visible camera overlay without a camera input path are
//! returned as [`MediaError::InvalidInput`].
//!
//! **Fast path (stream copy).** When the normalized EDL has no crop, no visible
//! camera overlay, unchanged volumes (`mic == 1.0 && system == 1.0`) and exactly
//! one keep interval (full clip, trim at the start, trim at the end, or both),
//! FFmpeg copies every stream (`-map 0 -c copy`) into a faststart MP4. Trimming
//! uses input seeking (`-ss`) and/or `-t`, so cuts are **keyframe-accurate** for
//! the start trim: FFmpeg discards frames before the first keyframe at or after
//! the requested time and timestamps are rebased accordingly. No filter graph
//! runs on this path.
//!
//! **Re-encode path (everything else).** One `-filter_complex` graph renders
//! the edit:
//!
//! - Video `[0:v:0]`: trimmed per keep interval (`trim,setpts`), concatenated
//!   (`split` + `concat` when there are several intervals), optionally cropped
//!   (`crop=trunc(iw*w/2)*2:...`), optionally overlaid with the camera input
//!   `[1:v:0]` scaled to the normalized overlay rect of the (post-crop) output
//!   frame and positioned with `overlay=x=trunc(W*x):y=trunc(H*y):eof_action=pass`.
//! - Audio `[0:a:<n>]` for each actual audio stream (`0..=2`): trimmed and
//!   concatenated with `asplit`/`atrim`/`concat` exactly like video, then
//!   multiplied with `volume=<gain>` when the gain differs from `1.0` by more
//!   than `1e-9`. With one audio track the gain is `volume.mic`; with two,
//!   stream 0 uses `volume.mic` and stream 1 uses `volume.system`.
//! - Output: `[v]` from the last video label actually emitted (no dangling
//!   relabel), one `-map` per audio track, the chosen encoder + quality args,
//!   `-pix_fmt yuv420p -g <round(fps).clamp(1,120)*2>`, AAC 160k stereo (or
//!   `-an` when `audio_tracks == 0`) and `-movflags +faststart`.
//!
//! Times are formatted as seconds with three decimals; gains likewise. Normalized
//! rectangle factors use plain decimal formatting (for example `0.25`).
//!
//! **Camera timing limitation (alpha).** The camera input is rebased to start
//! at zero once (`setpts=PTS-STARTPTS`) and is *not* re-trimmed or re-split per
//! keep interval: it plays from the beginning of the camera file across the
//! concatenated output, and `eof_action=pass` lets the main video continue
//! without the overlay once the camera file ends. Synchronizing the camera to
//! non-contiguous cuts is a follow-up (M4-05/editor polish).
//!
//! **Overlay geometry note.** The camera is scaled relative to the output frame
//! dimensions (`source.width/height`, or the post-crop dimensions when a crop is
//! active) so the normalized overlay rect is a fraction of the rendered frame;
//! scaling by the camera input's own `iw`/`ih` would make the PiP size depend on
//! the webcam resolution rather than the recording layout.

use std::ffi::OsString;
use std::path::Path;
use std::time::{Duration, Instant};

use rustycorder_core::{Edl, Overlay, OverlayKind, Quality};

use crate::encoder::{Encoder, quality_args};
use crate::error::MediaError;
use crate::process::{run_capture, stderr_tail};
use crate::tools::FfmpegTools;

/// Everything needed to render one EDL into a shareable MP4.
#[derive(Debug, Clone)]
pub struct ExportSpec<'a> {
    /// Edit list; normalized internally via [`Edl::normalize`].
    pub edl: &'a Edl,
    /// Source recording (library-confined, validated absolute path).
    pub source: &'a Path,
    /// Camera track used iff the normalized EDL has a visible camera overlay.
    pub camera: Option<&'a Path>,
    /// Destination MP4 written by FFmpeg (callers write to a temp path first).
    pub output: &'a Path,
    /// H.264 encoder used on the re-encode path.
    pub encoder: Encoder,
    /// Quality bucket mapped to per-encoder flags.
    pub quality: Quality,
    /// Actual audio streams present in `source` (0, 1 or 2).
    pub audio_tracks: u8,
}

fn format_secs(ms: i64) -> String {
    format!("{:.3}", ms as f64 / 1000.0)
}

fn format_gain(gain: f64) -> String {
    let gain = if gain == 0.0 { 0.0 } else { gain };
    format!("{gain:.3}")
}

/// Plain decimal formatting for normalized rectangle factors; normalizes `-0.0`.
fn format_factor(value: f64) -> String {
    let value = if value == 0.0 { 0.0 } else { value };
    format!("{value}")
}

/// Mirrors FFmpeg's `trunc(iw*<factor>/2)*2` for a known source dimension.
fn even_scaled(size: u32, factor: f64) -> u32 {
    let scaled = (f64::from(size) * factor / 2.0).trunc() * 2.0;
    if scaled.is_finite() && scaled >= 2.0 {
        scaled as u32
    } else {
        2
    }
}

fn visible_camera_overlay(edl: &Edl) -> Option<&Overlay> {
    edl.overlays
        .iter()
        .find(|overlay| overlay.kind == OverlayKind::Camera && overlay.visible)
}

/// Builds the FFmpeg argv for one export (program path not included; pass
/// `tools.ffmpeg` to the guarded runner).
///
/// The result is deterministic and side-effect free; see the module docs for
/// the fast-path and filter-graph semantics.
pub fn export_args(spec: &ExportSpec) -> Result<Vec<OsString>, MediaError> {
    let edl = spec
        .edl
        .normalize()
        .map_err(|err| MediaError::InvalidInput(err.to_string()))?;
    if spec.audio_tracks > 2 {
        return Err(MediaError::InvalidInput(format!(
            "at most 2 audio tracks are supported, got {}",
            spec.audio_tracks
        )));
    }
    if spec.source.as_os_str().is_empty() {
        return Err(MediaError::InvalidInput(
            "export source path must not be empty".into(),
        ));
    }
    if spec.output.as_os_str().is_empty() {
        return Err(MediaError::InvalidInput(
            "export output path must not be empty".into(),
        ));
    }
    if let Some(camera) = spec.camera
        && camera.as_os_str().is_empty()
    {
        return Err(MediaError::InvalidInput(
            "export camera path must not be empty".into(),
        ));
    }
    if !edl.source.fps.is_finite() || edl.source.fps <= 0.0 {
        return Err(MediaError::InvalidInput(format!(
            "source fps must be a positive finite number, got {}",
            edl.source.fps
        )));
    }

    let overlay = visible_camera_overlay(&edl);
    let camera_input: Option<&Path> = match (overlay, spec.camera) {
        (Some(_), Some(camera)) => Some(camera),
        (Some(_), None) => {
            return Err(MediaError::InvalidInput(
                "a visible camera overlay requires a camera input path".into(),
            ));
        }
        (None, _) => None,
    };

    // Fast path: stream copy when only leading/trailing trimming applies.
    let audio_unchanged = edl.volume.mic == 1.0 && edl.volume.system == 1.0;
    if edl.crop.is_none() && overlay.is_none() && audio_unchanged && edl.keep.len() == 1 {
        let range = edl.keep[0];
        let mut args: Vec<OsString> = ["-hide_banner", "-nostdin", "-loglevel", "error", "-y"]
            .map(OsString::from)
            .to_vec();
        if range.in_ms > 0 {
            args.push(OsString::from("-ss"));
            args.push(OsString::from(format_secs(range.in_ms)));
        }
        args.push(OsString::from("-i"));
        args.push(spec.source.as_os_str().to_os_string());
        if range.out_ms < edl.source.duration_ms {
            args.push(OsString::from("-t"));
            args.push(OsString::from(format_secs(range.duration_ms())));
        }
        args.extend(
            ["-map", "0", "-c", "copy", "-movflags", "+faststart"]
                .map(OsString::from)
                .to_vec(),
        );
        args.push(spec.output.as_os_str().to_os_string());
        return Ok(args);
    }

    // Re-encode path: build the single filter graph.
    let keep_count = edl.keep.len();
    let mut chains: Vec<String> = Vec::new();

    if keep_count == 1 {
        let range = edl.keep[0];
        chains.push(format!(
            "[0:v:0]trim=start={}:end={},setpts=PTS-STARTPTS[vcat]",
            format_secs(range.in_ms),
            format_secs(range.out_ms)
        ));
    } else {
        let split_outputs: String = (0..keep_count).map(|i| format!("[v{i}]")).collect();
        chains.push(format!("[0:v:0]split={keep_count}{split_outputs}"));
        for (i, range) in edl.keep.iter().enumerate() {
            chains.push(format!(
                "[v{i}]trim=start={}:end={},setpts=PTS-STARTPTS[vp{i}]",
                format_secs(range.in_ms),
                format_secs(range.out_ms)
            ));
        }
        let concat_inputs: String = (0..keep_count).map(|i| format!("[vp{i}]")).collect();
        chains.push(format!(
            "{concat_inputs}concat=n={keep_count}:v=1:a=0[vcat]"
        ));
    }
    let mut video_label = "vcat".to_owned();
    let mut canvas_width = edl.source.width;
    let mut canvas_height = edl.source.height;

    if let Some(rect) = edl.crop
        && !rect.is_full()
    {
        chains.push(format!(
            "[{video_label}]crop=trunc(iw*{w}/2)*2:trunc(ih*{h}/2)*2:trunc(iw*{x}/2)*2:trunc(ih*{y}/2)*2[vcrop]",
            w = format_factor(rect.w),
            h = format_factor(rect.h),
            x = format_factor(rect.x),
            y = format_factor(rect.y),
        ));
        video_label = "vcrop".to_owned();
        canvas_width = even_scaled(edl.source.width, rect.w);
        canvas_height = even_scaled(edl.source.height, rect.h);
    }

    if let Some(overlay) = overlay
        && camera_input.is_some()
    {
        let rect = overlay.rect;
        chains.push(format!(
            "[1:v:0]setpts=PTS-STARTPTS,scale=trunc({cw}*{w}/2)*2:trunc({ch}*{h}/2)*2[cam]",
            cw = canvas_width,
            ch = canvas_height,
            w = format_factor(rect.w),
            h = format_factor(rect.h),
        ));
        chains.push(format!(
            "[{video_label}][cam]overlay=x=trunc(W*{x}):y=trunc(H*{y}):eof_action=pass[vout]",
            x = format_factor(rect.x),
            y = format_factor(rect.y),
        ));
        video_label = "vout".to_owned();
    }

    let mut audio_maps: Vec<String> = Vec::with_capacity(usize::from(spec.audio_tracks));
    for track in 0..spec.audio_tracks {
        let gain = if spec.audio_tracks == 1 || track == 0 {
            edl.volume.mic
        } else {
            edl.volume.system
        };
        if keep_count == 1 {
            let range = edl.keep[0];
            chains.push(format!(
                "[0:a:{track}]atrim=start={}:end={},asetpts=PTS-STARTPTS[a{track}c]",
                format_secs(range.in_ms),
                format_secs(range.out_ms)
            ));
        } else {
            let split_outputs: String =
                (0..keep_count).map(|i| format!("[a{track}s{i}]")).collect();
            chains.push(format!("[0:a:{track}]asplit={keep_count}{split_outputs}"));
            for (i, range) in edl.keep.iter().enumerate() {
                chains.push(format!(
                    "[a{track}s{i}]atrim=start={}:end={},asetpts=PTS-STARTPTS[ap{track}{i}]",
                    format_secs(range.in_ms),
                    format_secs(range.out_ms)
                ));
            }
            let concat_inputs: String =
                (0..keep_count).map(|i| format!("[ap{track}{i}]")).collect();
            chains.push(format!(
                "{concat_inputs}concat=n={keep_count}:v=0:a=1[a{track}c]"
            ));
        }
        if (gain - 1.0).abs() > 1e-9 {
            chains.push(format!(
                "[a{track}c]volume={}[a{track}out]",
                format_gain(gain)
            ));
            audio_maps.push(format!("[a{track}out]"));
        } else {
            audio_maps.push(format!("[a{track}c]"));
        }
    }

    let gop = (edl.source.fps.round().clamp(1.0, 120.0) as u32) * 2;

    let mut args: Vec<OsString> = ["-hide_banner", "-nostdin", "-loglevel", "error", "-y"]
        .map(OsString::from)
        .to_vec();
    args.push(OsString::from("-i"));
    args.push(spec.source.as_os_str().to_os_string());
    if let Some(camera) = camera_input {
        args.push(OsString::from("-i"));
        args.push(camera.as_os_str().to_os_string());
    }
    args.push(OsString::from("-filter_complex"));
    args.push(OsString::from(chains.join(";")));
    args.push(OsString::from("-map"));
    args.push(OsString::from(format!("[{video_label}]")));
    for label in &audio_maps {
        args.push(OsString::from("-map"));
        args.push(OsString::from(label.as_str()));
    }
    args.push(OsString::from("-c:v"));
    args.push(OsString::from(spec.encoder.ffmpeg_name()));
    args.extend(quality_args(spec.encoder, spec.quality));
    args.extend(["-pix_fmt", "yuv420p"].map(OsString::from));
    args.push(OsString::from("-g"));
    args.push(OsString::from(gop.to_string()));
    if spec.audio_tracks == 0 {
        args.push(OsString::from("-an"));
    } else {
        args.extend(["-c:a", "aac", "-b:a", "160k", "-ac", "2"].map(OsString::from));
    }
    args.extend(["-movflags", "+faststart"].map(OsString::from));
    args.push(spec.output.as_os_str().to_os_string());
    Ok(args)
}

/// Renders `spec` with `tools.ffmpeg` inside the guarded runner (Job Object,
/// `-nostdin`, `CREATE_NO_WINDOW`) and returns the elapsed wall time.
///
/// A non-zero exit becomes [`MediaError::ProcessFailed`] with a bounded stderr
/// tail; callers own temp-file cleanup on error.
pub fn run_export(
    tools: &FfmpegTools,
    spec: &ExportSpec,
    timeout: Duration,
) -> Result<Duration, MediaError> {
    let started = Instant::now();
    let args = export_args(spec)?;
    let output = run_capture(&tools.ffmpeg, &args, timeout)?;
    if !output.status.success() {
        return Err(MediaError::ProcessFailed {
            code: output.status.code(),
            stderr_tail: stderr_tail(&output.stderr),
        });
    }
    Ok(started.elapsed())
}

/// Builds FFmpeg argv that decodes exactly one RGBA frame of `source` at `at_ms` and writes
/// the raw bytes (`width * height * 4`, straight RGBA8) to stdout.
///
/// Used by the editor for the frame-at-playhead preview (`-ss` before `-i` seeks by keyframe
/// and then decodes forward; `-f rawvideo -` writes the frame to stdout, never to disk). The
/// caller knows the expected dimensions from the asset metadata and validates the byte count.
pub fn preview_frame_args(source: &Path, at_ms: i64) -> Vec<OsString> {
    let seconds = at_ms.max(0) as f64 / 1000.0;
    let seek = format!("{seconds:.3}");
    let input = source.as_os_str().to_os_string();
    vec![
        OsString::from("-hide_banner"),
        OsString::from("-nostdin"),
        OsString::from("-loglevel"),
        OsString::from("error"),
        OsString::from("-ss"),
        OsString::from(seek),
        OsString::from("-i"),
        input,
        OsString::from("-frames:v"),
        OsString::from("1"),
        OsString::from("-f"),
        OsString::from("rawvideo"),
        OsString::from("-pix_fmt"),
        OsString::from("rgba"),
        OsString::from("-"),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use rustycorder_core::{EdlSource, NormRect, TimeRange, Volume};

    const SOURCE: &str = r"C:\media\source.mp4";
    const CAMERA: &str = r"C:\media\work\cam.mkv";
    const OUTPUT: &str = r"C:\out\clip.mp4";

    fn source_info(audio: &[&str]) -> EdlSource {
        EdlSource {
            asset_id: "asset-1".to_owned(),
            duration_ms: 4_000,
            width: 320,
            height: 180,
            fps: 30.0,
            audio: audio.iter().map(|name| (*name).to_owned()).collect(),
            camera: None,
        }
    }

    fn edl(audio: &[&str]) -> Edl {
        Edl::default_for(source_info(audio))
    }

    fn spec<'a>(
        edl: &'a Edl,
        camera: Option<&'a Path>,
        encoder: Encoder,
        quality: Quality,
        audio_tracks: u8,
    ) -> ExportSpec<'a> {
        ExportSpec {
            edl,
            source: Path::new(SOURCE),
            camera,
            output: Path::new(OUTPUT),
            encoder,
            quality,
            audio_tracks,
        }
    }

    fn argv(args: &[OsString]) -> Vec<String> {
        args.iter()
            .map(|arg| arg.to_string_lossy().into_owned())
            .collect()
    }

    fn strings(items: &[&str]) -> Vec<String> {
        items.iter().map(|item| (*item).to_string()).collect()
    }

    fn camera_overlay(x: f64, y: f64, w: f64, h: f64, visible: bool) -> Overlay {
        Overlay {
            kind: OverlayKind::Camera,
            file: "work/cam.mkv".to_owned(),
            rect: NormRect { x, y, w, h },
            visible,
        }
    }

    fn two_keep_edl() -> Edl {
        let mut edit = edl(&["mic", "system"]);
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
        edit
    }

    #[test]
    fn fast_path_full_and_trims_golden() {
        let edit = edl(&["mic"]);
        let full =
            argv(&export_args(&spec(&edit, None, Encoder::X264, Quality::Balanced, 1)).unwrap());
        assert_eq!(
            full,
            strings(&[
                "-hide_banner",
                "-nostdin",
                "-loglevel",
                "error",
                "-y",
                "-i",
                SOURCE,
                "-map",
                "0",
                "-c",
                "copy",
                "-movflags",
                "+faststart",
                OUTPUT,
            ])
        );

        // Trim start only: `-ss` before `-i`, no `-t`.
        let mut trim_start = edit.clone();
        trim_start.keep = vec![TimeRange {
            in_ms: 1_000,
            out_ms: 4_000,
        }];
        assert_eq!(
            argv(
                &export_args(&spec(
                    &trim_start,
                    None,
                    Encoder::X264,
                    Quality::Balanced,
                    1
                ))
                .unwrap()
            ),
            strings(&[
                "-hide_banner",
                "-nostdin",
                "-loglevel",
                "error",
                "-y",
                "-ss",
                "1.000",
                "-i",
                SOURCE,
                "-map",
                "0",
                "-c",
                "copy",
                "-movflags",
                "+faststart",
                OUTPUT,
            ])
        );

        // Trim end only: no `-ss`, `-t` after `-i`.
        let mut trim_end = edit.clone();
        trim_end.keep = vec![TimeRange {
            in_ms: 0,
            out_ms: 2_500,
        }];
        assert_eq!(
            argv(
                &export_args(&spec(&trim_end, None, Encoder::X264, Quality::Balanced, 1)).unwrap()
            ),
            strings(&[
                "-hide_banner",
                "-nostdin",
                "-loglevel",
                "error",
                "-y",
                "-i",
                SOURCE,
                "-t",
                "2.500",
                "-map",
                "0",
                "-c",
                "copy",
                "-movflags",
                "+faststart",
                OUTPUT,
            ])
        );

        // Trim both ends: `-ss` uses the in point, `-t` the kept duration.
        let mut both = edit.clone();
        both.keep = vec![TimeRange {
            in_ms: 1_000,
            out_ms: 2_500,
        }];
        assert_eq!(
            argv(&export_args(&spec(&both, None, Encoder::X264, Quality::Balanced, 1)).unwrap()),
            strings(&[
                "-hide_banner",
                "-nostdin",
                "-loglevel",
                "error",
                "-y",
                "-ss",
                "1.000",
                "-i",
                SOURCE,
                "-t",
                "1.500",
                "-map",
                "0",
                "-c",
                "copy",
                "-movflags",
                "+faststart",
                OUTPUT,
            ])
        );

        // No audio still takes the copy path (`-map 0` copies video only).
        let silent = edl(&[]);
        assert_eq!(
            argv(&export_args(&spec(&silent, None, Encoder::X264, Quality::Balanced, 0)).unwrap()),
            full
        );
    }

    #[test]
    fn fast_path_ignores_unused_camera_and_invisible_overlay() {
        let mut edit = edl(&["mic"]);
        edit.overlays = vec![camera_overlay(0.7, 0.7, 0.25, 0.25, false)];
        let args =
            argv(&export_args(&spec(&edit, None, Encoder::X264, Quality::Balanced, 1)).unwrap());
        assert_eq!(
            args,
            strings(&[
                "-hide_banner",
                "-nostdin",
                "-loglevel",
                "error",
                "-y",
                "-i",
                SOURCE,
                "-map",
                "0",
                "-c",
                "copy",
                "-movflags",
                "+faststart",
                OUTPUT,
            ])
        );
        // A camera path supplied with no visible overlay is ignored too.
        let with_camera = argv(
            &export_args(&spec(
                &edl(&["mic"]),
                Some(Path::new(CAMERA)),
                Encoder::X264,
                Quality::Balanced,
                1,
            ))
            .unwrap(),
        );
        assert_eq!(with_camera, args);
    }

    #[test]
    fn crop_only_reencode_golden() {
        let mut edit = edl(&["mic"]);
        edit.crop = Some(NormRect {
            x: 0.25,
            y: 0.25,
            w: 0.5,
            h: 0.5,
        });
        let args =
            argv(&export_args(&spec(&edit, None, Encoder::X264, Quality::Balanced, 1)).unwrap());
        assert_eq!(
            args,
            strings(&[
                "-hide_banner",
                "-nostdin",
                "-loglevel",
                "error",
                "-y",
                "-i",
                SOURCE,
                "-filter_complex",
                "[0:v:0]trim=start=0.000:end=4.000,setpts=PTS-STARTPTS[vcat];[vcat]crop=trunc(iw*0.5/2)*2:trunc(ih*0.5/2)*2:trunc(iw*0.25/2)*2:trunc(ih*0.25/2)*2[vcrop];[0:a:0]atrim=start=0.000:end=4.000,asetpts=PTS-STARTPTS[a0c]",
                "-map",
                "[vcrop]",
                "-map",
                "[a0c]",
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
                "160k",
                "-ac",
                "2",
                "-movflags",
                "+faststart",
                OUTPUT,
            ])
        );
    }

    #[test]
    fn volume_only_reencode_golden() {
        let mut edit = edl(&["mic"]);
        edit.volume = Volume {
            mic: 0.5,
            system: 1.0,
        };
        let args =
            argv(&export_args(&spec(&edit, None, Encoder::X264, Quality::Balanced, 1)).unwrap());
        assert_eq!(
            args,
            strings(&[
                "-hide_banner",
                "-nostdin",
                "-loglevel",
                "error",
                "-y",
                "-i",
                SOURCE,
                "-filter_complex",
                "[0:v:0]trim=start=0.000:end=4.000,setpts=PTS-STARTPTS[vcat];[0:a:0]atrim=start=0.000:end=4.000,asetpts=PTS-STARTPTS[a0c];[a0c]volume=0.500[a0out]",
                "-map",
                "[vcat]",
                "-map",
                "[a0out]",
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
                "160k",
                "-ac",
                "2",
                "-movflags",
                "+faststart",
                OUTPUT,
            ])
        );
    }

    #[test]
    fn multi_keep_two_audio_tracks_with_gains_golden() {
        let mut edit = two_keep_edl();
        edit.volume = Volume {
            mic: 0.5,
            system: 2.0,
        };
        let args =
            argv(&export_args(&spec(&edit, None, Encoder::X264, Quality::Balanced, 2)).unwrap());
        assert_eq!(
            args,
            strings(&[
                "-hide_banner",
                "-nostdin",
                "-loglevel",
                "error",
                "-y",
                "-i",
                SOURCE,
                "-filter_complex",
                "[0:v:0]split=2[v0][v1];[v0]trim=start=0.200:end=1.200,setpts=PTS-STARTPTS[vp0];[v1]trim=start=2.200:end=3.400,setpts=PTS-STARTPTS[vp1];[vp0][vp1]concat=n=2:v=1:a=0[vcat];[0:a:0]asplit=2[a0s0][a0s1];[a0s0]atrim=start=0.200:end=1.200,asetpts=PTS-STARTPTS[ap00];[a0s1]atrim=start=2.200:end=3.400,asetpts=PTS-STARTPTS[ap01];[ap00][ap01]concat=n=2:v=0:a=1[a0c];[a0c]volume=0.500[a0out];[0:a:1]asplit=2[a1s0][a1s1];[a1s0]atrim=start=0.200:end=1.200,asetpts=PTS-STARTPTS[ap10];[a1s1]atrim=start=2.200:end=3.400,asetpts=PTS-STARTPTS[ap11];[ap10][ap11]concat=n=2:v=0:a=1[a1c];[a1c]volume=2.000[a1out]",
                "-map",
                "[vcat]",
                "-map",
                "[a0out]",
                "-map",
                "[a1out]",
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
                "160k",
                "-ac",
                "2",
                "-movflags",
                "+faststart",
                OUTPUT,
            ])
        );
    }

    #[test]
    fn multi_keep_two_audio_unit_gains_map_concat_labels_directly() {
        let edit = two_keep_edl();
        let args =
            argv(&export_args(&spec(&edit, None, Encoder::X264, Quality::Balanced, 2)).unwrap());
        let graph = &args[args.iter().position(|a| a == "-filter_complex").unwrap() + 1];
        assert!(graph.contains("concat=n=2:v=1:a=0[vcat]"));
        assert!(graph.ends_with("concat=n=2:v=0:a=1[a1c]"));
        assert!(!graph.contains("volume="));
        // `[vcat]` is the final video label (no dangling relabel); audio maps use `[aNc]`.
        let maps: Vec<&String> = args
            .iter()
            .enumerate()
            .filter(|(i, _)| i.checked_sub(1).is_some_and(|prev| args[prev] == "-map"))
            .map(|(_, a)| a)
            .collect();
        assert_eq!(maps, vec!["[vcat]", "[a0c]", "[a1c]"]);
    }

    #[test]
    fn mute_gain_uses_zero_volume_filter() {
        let mut edit = edl(&["mic"]);
        edit.volume = Volume {
            mic: 0.0,
            system: 1.0,
        };
        let args =
            argv(&export_args(&spec(&edit, None, Encoder::X264, Quality::Balanced, 1)).unwrap());
        let graph = &args[args.iter().position(|a| a == "-filter_complex").unwrap() + 1];
        assert!(graph.ends_with("[a0c]volume=0.000[a0out]"), "graph={graph}");
        assert!(args.windows(2).any(|w| w == ["-map", "[a0out]"]));
    }

    #[test]
    fn overlay_math_golden_without_crop() {
        let mut edit = edl(&["mic"]);
        edit.overlays = vec![camera_overlay(0.7, 0.7, 0.25, 0.25, true)];
        let args = argv(
            &export_args(&spec(
                &edit,
                Some(Path::new(CAMERA)),
                Encoder::X264,
                Quality::Balanced,
                1,
            ))
            .unwrap(),
        );
        assert_eq!(
            args,
            strings(&[
                "-hide_banner",
                "-nostdin",
                "-loglevel",
                "error",
                "-y",
                "-i",
                SOURCE,
                "-i",
                CAMERA,
                "-filter_complex",
                "[0:v:0]trim=start=0.000:end=4.000,setpts=PTS-STARTPTS[vcat];[1:v:0]setpts=PTS-STARTPTS,scale=trunc(320*0.25/2)*2:trunc(180*0.25/2)*2[cam];[vcat][cam]overlay=x=trunc(W*0.7):y=trunc(H*0.7):eof_action=pass[vout];[0:a:0]atrim=start=0.000:end=4.000,asetpts=PTS-STARTPTS[a0c]",
                "-map",
                "[vout]",
                "-map",
                "[a0c]",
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
                "160k",
                "-ac",
                "2",
                "-movflags",
                "+faststart",
                OUTPUT,
            ])
        );
    }

    #[test]
    fn crop_and_overlay_chain_golden_with_volume() {
        let mut edit = edl(&["mic"]);
        edit.crop = Some(NormRect {
            x: 0.25,
            y: 0.25,
            w: 0.5,
            h: 0.5,
        });
        edit.overlays = vec![camera_overlay(0.7, 0.7, 0.25, 0.25, true)];
        edit.volume = Volume {
            mic: 0.5,
            system: 1.0,
        };
        let args = argv(
            &export_args(&spec(
                &edit,
                Some(Path::new(CAMERA)),
                Encoder::X264,
                Quality::Balanced,
                1,
            ))
            .unwrap(),
        );
        assert_eq!(
            args,
            strings(&[
                "-hide_banner",
                "-nostdin",
                "-loglevel",
                "error",
                "-y",
                "-i",
                SOURCE,
                "-i",
                CAMERA,
                "-filter_complex",
                "[0:v:0]trim=start=0.000:end=4.000,setpts=PTS-STARTPTS[vcat];[vcat]crop=trunc(iw*0.5/2)*2:trunc(ih*0.5/2)*2:trunc(iw*0.25/2)*2:trunc(ih*0.25/2)*2[vcrop];[1:v:0]setpts=PTS-STARTPTS,scale=trunc(160*0.25/2)*2:trunc(90*0.25/2)*2[cam];[vcrop][cam]overlay=x=trunc(W*0.7):y=trunc(H*0.7):eof_action=pass[vout];[0:a:0]atrim=start=0.000:end=4.000,asetpts=PTS-STARTPTS[a0c];[a0c]volume=0.500[a0out]",
                "-map",
                "[vout]",
                "-map",
                "[a0out]",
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
                "160k",
                "-ac",
                "2",
                "-movflags",
                "+faststart",
                OUTPUT,
            ])
        );
    }

    #[test]
    fn audio_tracks_zero_reencode_uses_an_golden() {
        let edit = two_keep_edl();
        let args =
            argv(&export_args(&spec(&edit, None, Encoder::X264, Quality::Balanced, 0)).unwrap());
        assert_eq!(
            args,
            strings(&[
                "-hide_banner",
                "-nostdin",
                "-loglevel",
                "error",
                "-y",
                "-i",
                SOURCE,
                "-filter_complex",
                "[0:v:0]split=2[v0][v1];[v0]trim=start=0.200:end=1.200,setpts=PTS-STARTPTS[vp0];[v1]trim=start=2.200:end=3.400,setpts=PTS-STARTPTS[vp1];[vp0][vp1]concat=n=2:v=1:a=0[vcat]",
                "-map",
                "[vcat]",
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
                "-an",
                "-movflags",
                "+faststart",
                OUTPUT,
            ])
        );
    }

    #[test]
    fn encoder_quality_and_gop_follow_source_fps() {
        let mut slow_motion = edl(&["mic"]);
        slow_motion.source.fps = 29.97;
        slow_motion.crop = Some(NormRect {
            x: 0.0,
            y: 0.0,
            w: 0.5,
            h: 0.5,
        });
        let values = argv(
            &export_args(&spec(&slow_motion, None, Encoder::X264, Quality::Small, 0)).unwrap(),
        );
        let joined = values.join(" ");
        assert!(
            joined.contains("-c:v libx264 -preset veryfast -crf 30"),
            "{joined}"
        );
        assert!(
            joined.contains("-g 60"),
            "fps 29.97 rounds to 30 -> gop 60: {joined}"
        );
        assert!(joined.contains("-an"));
        assert!(joined.ends_with(OUTPUT), "{joined}");
    }

    #[test]
    fn normalizes_edl_before_building_args() {
        let mut raw = two_keep_edl();
        raw.volume = Volume {
            mic: 0.5,
            system: 2.0,
        };
        // Unsorted, overlapping and touching ranges with a full-frame crop and
        // out-of-bounds overlay rect: normalize must merge/sort/clamp first.
        raw.keep = vec![
            TimeRange {
                in_ms: 2_200,
                out_ms: 3_400,
            },
            TimeRange {
                in_ms: 200,
                out_ms: 1_000,
            },
            TimeRange {
                in_ms: 800,
                out_ms: 1_200,
            },
        ];
        raw.crop = Some(NormRect::full());
        raw.overlays = vec![camera_overlay(0.95, 0.95, 0.25, 0.25, true)];
        let mut expected = raw.clone();
        expected.keep = vec![
            TimeRange {
                in_ms: 200,
                out_ms: 1_200,
            },
            TimeRange {
                in_ms: 2_200,
                out_ms: 3_400,
            },
        ];
        expected.crop = None;
        expected.overlays[0].rect = NormRect {
            x: 0.75,
            y: 0.75,
            w: 0.25,
            h: 0.25,
        };
        let raw_args = export_args(&spec(
            &raw,
            Some(Path::new(CAMERA)),
            Encoder::X264,
            Quality::Balanced,
            2,
        ))
        .unwrap();
        let expected_args = export_args(&spec(
            &expected,
            Some(Path::new(CAMERA)),
            Encoder::X264,
            Quality::Balanced,
            2,
        ))
        .unwrap();
        assert_eq!(argv(&raw_args), argv(&expected_args));
        let joined = argv(&raw_args).join(" ");
        assert!(
            joined.contains("overlay=x=trunc(W*0.75):y=trunc(H*0.75)"),
            "{joined}"
        );
        // Full-frame crop was normalized to None, so no `[vcrop]` relabel.
        assert!(!joined.contains("[vcrop]"), "{joined}");
    }

    #[test]
    fn rejects_invalid_inputs() {
        let edit = edl(&["mic"]);

        // Invalid EDL: empty keep.
        let mut empty = edit.clone();
        empty.keep.clear();
        assert!(matches!(
            export_args(&spec(&empty, None, Encoder::X264, Quality::Balanced, 1)),
            Err(MediaError::InvalidInput(_))
        ));

        // Invalid EDL: unsupported version from a newer build.
        let mut future = edit.clone();
        future.v = 2;
        assert!(matches!(
            export_args(&spec(&future, None, Encoder::X264, Quality::Balanced, 1)),
            Err(MediaError::InvalidInput(_))
        ));

        // Invalid EDL: range beyond duration, tiny crop, out-of-range volume, unsafe overlay file.
        let mut out_of_range = edit.clone();
        out_of_range.keep = vec![TimeRange {
            in_ms: 0,
            out_ms: 4_001,
        }];
        assert!(matches!(
            export_args(&spec(
                &out_of_range,
                None,
                Encoder::X264,
                Quality::Balanced,
                1
            )),
            Err(MediaError::InvalidInput(_))
        ));
        let mut tiny_crop = edit.clone();
        tiny_crop.crop = Some(NormRect {
            x: 0.0,
            y: 0.0,
            w: 0.01,
            h: 0.5,
        });
        assert!(matches!(
            export_args(&spec(&tiny_crop, None, Encoder::X264, Quality::Balanced, 1)),
            Err(MediaError::InvalidInput(_))
        ));
        let mut loud = edit.clone();
        loud.volume.mic = 2.5;
        assert!(matches!(
            export_args(&spec(&loud, None, Encoder::X264, Quality::Balanced, 1)),
            Err(MediaError::InvalidInput(_))
        ));
        let mut unsafe_overlay = edit.clone();
        unsafe_overlay.overlays = vec![Overlay {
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
        assert!(matches!(
            export_args(&spec(
                &unsafe_overlay,
                Some(Path::new(CAMERA)),
                Encoder::X264,
                Quality::Balanced,
                1,
            )),
            Err(MediaError::InvalidInput(_))
        ));

        // Audio tracks > 2.
        assert!(matches!(
            export_args(&spec(&edit, None, Encoder::X264, Quality::Balanced, 3)),
            Err(MediaError::InvalidInput(_))
        ));

        // Visible camera overlay without a camera path.
        let mut with_overlay = edit.clone();
        with_overlay.overlays = vec![camera_overlay(0.7, 0.7, 0.25, 0.25, true)];
        assert!(matches!(
            export_args(&spec(
                &with_overlay,
                None,
                Encoder::X264,
                Quality::Balanced,
                1
            )),
            Err(MediaError::InvalidInput(_))
        ));

        // Empty paths and non-finite fps are rejected.
        let empty_output = ExportSpec {
            edl: &edit,
            source: Path::new(SOURCE),
            camera: None,
            output: Path::new(""),
            encoder: Encoder::X264,
            quality: Quality::Balanced,
            audio_tracks: 1,
        };
        assert!(matches!(
            export_args(&empty_output),
            Err(MediaError::InvalidInput(_))
        ));
        let empty_source = ExportSpec {
            edl: &edit,
            source: Path::new(""),
            camera: None,
            output: Path::new(OUTPUT),
            encoder: Encoder::X264,
            quality: Quality::Balanced,
            audio_tracks: 1,
        };
        assert!(matches!(
            export_args(&empty_source),
            Err(MediaError::InvalidInput(_))
        ));
        let mut nan_fps = edit.clone();
        nan_fps.source.fps = f64::NAN;
        nan_fps.crop = Some(NormRect {
            x: 0.0,
            y: 0.0,
            w: 0.5,
            h: 0.5,
        });
        assert!(matches!(
            export_args(&spec(&nan_fps, None, Encoder::X264, Quality::Balanced, 1)),
            Err(MediaError::InvalidInput(_))
        ));
    }
}
