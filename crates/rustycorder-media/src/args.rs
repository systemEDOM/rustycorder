//! Pure FFmpeg/FFprobe argument builders and the concat list writer.
//!
//! Every builder returns argv entries as `Vec<OsString>` **without** the
//! program path: the caller passes `tools.ffmpeg` (or `tools.ffprobe`) to
//! `Command::new(program).args(args)`. Arguments are never joined into a
//! shell string; dynamic values (pipe names, output paths) are separate argv
//! entries. The exact argv shapes below are golden-tested and match the
//! recipes validated in M0-S1 and FFmpeg 9.
//!
//! Recording segments deliberately do **not** include `-nostdin`: stdin is our
//! own pipe and receives `"q\n"` for a clean stop. Probe and finalize jobs run
//! with a null stdin and keep `-nostdin`.

use std::ffi::OsString;
use std::path::{Path, PathBuf};

use rustycorder_core::{Quality, Rect};

use crate::encoder::{Encoder, quality_args};
use crate::error::MediaError;

/// Maximum number of PCM audio inputs (mic + system loopback).
pub const MAX_AUDIO_PIPES: usize = 2;

/// Crop margins relative to a monitor, consumed by `gfxcapture`'s `crop_*`
/// options (all in monitor-local physical pixels).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CropMargins {
    /// Pixels removed from the left edge (`region.x`).
    pub left: u32,
    /// Pixels removed from the top edge (`region.y`).
    pub top: u32,
    /// Pixels removed from the right edge (`monitor_width - (x + w)`).
    pub right: u32,
    /// Pixels removed from the bottom edge (`monitor_height - (y + h)`).
    pub bottom: u32,
}

/// Converts a validated monitor-local region into `gfxcapture` crop margins.
///
/// Core validates plans before recording; this defensive check still rejects
/// empty/odd rectangles and anything outside the monitor so a malformed region
/// can never underflow the margin math or make an encoder fail later.
pub fn crop_margins(
    monitor_width: u32,
    monitor_height: u32,
    region: Rect,
) -> Result<CropMargins, MediaError> {
    if monitor_width == 0 || monitor_height == 0 {
        return Err(MediaError::InvalidInput(
            "monitor dimensions must be non-zero".into(),
        ));
    }
    if region.x < 0 || region.y < 0 {
        return Err(MediaError::InvalidInput(format!(
            "region origin ({}, {}) lies outside the monitor",
            region.x, region.y
        )));
    }
    if region.w == 0 || region.h == 0 || region.w % 2 != 0 || region.h % 2 != 0 {
        return Err(MediaError::InvalidInput(format!(
            "region size {}x{} must be non-zero and even",
            region.w, region.h
        )));
    }
    let x = u64::try_from(region.x).unwrap_or(u64::MAX);
    let y = u64::try_from(region.y).unwrap_or(u64::MAX);
    let right_edge = x.saturating_add(u64::from(region.w));
    let bottom_edge = y.saturating_add(u64::from(region.h));
    if right_edge > u64::from(monitor_width) || bottom_edge > u64::from(monitor_height) {
        return Err(MediaError::InvalidInput(format!(
            "region {},{} {}x{} lies outside the {}x{} monitor",
            region.x, region.y, region.w, region.h, monitor_width, monitor_height
        )));
    }
    // The bounds above guarantee the subtractions are non-negative and fit u32.
    let right = u32::try_from(u64::from(monitor_width) - right_edge).unwrap_or(0);
    let bottom = u32::try_from(u64::from(monitor_height) - bottom_edge).unwrap_or(0);
    Ok(CropMargins {
        left: region.x.unsigned_abs(),
        top: region.y.unsigned_abs(),
        right,
        bottom,
    })
}

/// Video source of one recording segment.
#[derive(Debug, Clone, PartialEq)]
pub enum SegmentSource {
    /// Primary path: FFmpeg 9 `gfxcapture` (Windows Graphics Capture), works on
    /// every monitor including hybrid-GPU laptops. `monitor_idx` is
    /// `MonitorRef::display_index`; `region` is monitor-local physical pixels.
    GfxCapture {
        /// 0-based `EnumDisplayMonitors` index (`gfxcapture=monitor_idx=`).
        monitor_idx: u32,
        /// Full monitor width in physical pixels (used for crop math).
        monitor_width: u32,
        /// Full monitor height in physical pixels (used for crop math).
        monitor_height: u32,
        /// Optional monitor-local region to crop to.
        region: Option<Rect>,
    },
    /// DXGI Desktop Duplication fallback (`ddagrab`); kept as a builder for
    /// tests/future use because it only reaches adapter-0 outputs.
    Ddagrab {
        /// DXGI output index within adapter 0 (`ddagrab=output_idx=`).
        dxgi_output: u32,
        /// Full monitor width in physical pixels (region bounds check).
        monitor_width: u32,
        /// Full monitor height in physical pixels (region bounds check).
        monitor_height: u32,
        /// Optional monitor-local region (`video_size`/`offset_x`/`offset_y`).
        region: Option<Rect>,
    },
    /// Synthetic `lavfi` test source (`testsrc2` + optional 440 Hz sine).
    Lavfi {
        /// Frame width in pixels.
        width: u32,
        /// Frame height in pixels.
        height: u32,
        /// Frame rate; also used for the segment GOP size.
        fps: u32,
        /// Clip duration in seconds.
        duration_s: f64,
        /// Add a synthetic 440 Hz stereo 48 kHz sine audio track.
        with_audio: bool,
        /// Pace the synthetic inputs in real time so the process keeps running until it is
        /// sealed/stopped (`realtime` video filter + `-re` on the sine input). Used by E2E tests
        /// that exercise pause/resume and crash recovery; normal fixtures pass `false`.
        realtime: bool,
    },
}

/// Everything needed to build the FFmpeg argv for one recording segment.
#[derive(Debug, Clone, PartialEq)]
pub struct SegmentSpec {
    /// Video source (capture or synthetic).
    pub source: SegmentSource,
    /// Capture frame rate for `GfxCapture`/`Ddagrab` (for `Lavfi`, the
    /// source's own `fps` drives both the graph and the GOP size).
    pub fps: u32,
    /// Draw the mouse cursor (`GfxCapture`/`Ddagrab`).
    pub cursor: bool,
    /// Video encoder chosen from the probed ladder.
    pub encoder: Encoder,
    /// Quality preset bucket.
    pub quality: Quality,
    /// PCM s16/f32 pipe paths such as `\\.\pipe\rustycorder-<session>-mic`
    /// (at most two; names are generated by the app, never user input).
    pub audio_pipes: Vec<String>,
    /// Working segment file (Matroska `.mkv`).
    pub output: PathBuf,
}

/// Builds the full FFmpeg argv for one recording segment (program path not
/// included; pass `tools.ffmpeg` to the process runner).
///
/// Layout: global flags → `-filter_complex <graph[v]>` → audio inputs →
/// `-map [v]` + `-map <idx>:a:0` per audio input → video codec + quality +
/// `-pix_fmt yuv420p -g <fps*2>` → audio codec (or `-an`) →
/// `-flush_packets 1 -f matroska <output>`.
pub fn segment_args(spec: &SegmentSpec) -> Result<Vec<OsString>, MediaError> {
    if spec.output.as_os_str().is_empty() {
        return Err(MediaError::InvalidInput(
            "segment output path must not be empty".into(),
        ));
    }
    if spec.audio_pipes.len() > MAX_AUDIO_PIPES {
        return Err(MediaError::InvalidInput(format!(
            "at most {MAX_AUDIO_PIPES} audio pipes are supported, got {}",
            spec.audio_pipes.len()
        )));
    }
    for pipe in &spec.audio_pipes {
        if pipe.trim().is_empty() {
            return Err(MediaError::InvalidInput(
                "audio pipe name must not be empty".into(),
            ));
        }
        if pipe.contains('\0') {
            return Err(MediaError::InvalidInput(
                "audio pipe name must not contain NUL".into(),
            ));
        }
    }

    let (graph, fps) = build_video_graph(spec)?;
    let gop = fps
        .checked_mul(2)
        .ok_or_else(|| MediaError::InvalidInput(format!("fps {fps} is too large")))?;

    let mut args: Vec<OsString> = [
        "-hide_banner",
        "-loglevel",
        "error",
        "-progress",
        "pipe:1",
        "-nostats",
        "-y",
        "-filter_complex",
        graph.as_str(),
    ]
    .map(OsString::from)
    .to_vec();

    // Inputs are numbered in command-line order; `-map` is an output option and
    // therefore must come after every `-i`.
    let mut next_input: u32 = 0;
    let mut audio_maps: Vec<u32> = Vec::new();

    let lavfi_audio = match &spec.source {
        SegmentSource::Lavfi {
            duration_s,
            with_audio: true,
            realtime,
            ..
        } => Some((*duration_s, *realtime)),
        _ => None,
    };
    if let Some((duration_s, realtime)) = lavfi_audio {
        let sine = format!("sine=frequency=440:sample_rate=48000:duration={duration_s}");
        if realtime {
            args.push(OsString::from("-re"));
        }
        args.extend(["-f", "lavfi", "-i", sine.as_str()].map(OsString::from));
        audio_maps.push(next_input);
        next_input += 1;
    }
    for pipe in &spec.audio_pipes {
        args.extend(
            [
                "-f",
                "f32le",
                "-ar",
                "48000",
                "-ac",
                "2",
                "-i",
                pipe.as_str(),
            ]
            .map(OsString::from),
        );
        audio_maps.push(next_input);
        next_input += 1;
    }

    args.extend(["-map", "[v]"].map(OsString::from));
    for input_index in &audio_maps {
        args.push(OsString::from("-map"));
        args.push(OsString::from(format!("{input_index}:a:0")));
    }

    args.push(OsString::from("-c:v"));
    args.push(OsString::from(spec.encoder.ffmpeg_name()));
    args.extend(quality_args(spec.encoder, spec.quality));
    args.extend(
        ["-pix_fmt", "yuv420p", "-g", gop.to_string().as_str()]
            .map(OsString::from)
            .to_vec(),
    );

    if audio_maps.is_empty() {
        args.push(OsString::from("-an"));
    } else if lavfi_audio.is_some() && spec.audio_pipes.is_empty() {
        // Synthetic test audio is stereo 48 kHz sine; 128 kbps is plenty.
        args.extend(["-c:a", "aac", "-b:a", "128k", "-ac", "2"].map(OsString::from));
    } else {
        args.extend(["-c:a", "aac", "-b:a", "160k", "-ac", "2"].map(OsString::from));
    }

    args.extend(["-flush_packets", "1", "-f", "matroska"].map(OsString::from));
    args.push(spec.output.as_os_str().to_os_string());
    Ok(args)
}

/// Builds the `[v]` filter graph and returns it with the effective frame rate.
fn build_video_graph(spec: &SegmentSpec) -> Result<(String, u32), MediaError> {
    match &spec.source {
        SegmentSource::GfxCapture {
            monitor_idx,
            monitor_width,
            monitor_height,
            region,
        } => {
            if *monitor_width == 0 || *monitor_height == 0 {
                return Err(MediaError::InvalidInput(
                    "monitor dimensions must be non-zero".into(),
                ));
            }
            let fps = validate_fps(spec.fps)?;
            let cursor = u8::from(spec.cursor);
            let mut graph = format!(
                "gfxcapture=monitor_idx={monitor_idx}:max_framerate={fps}:capture_cursor={cursor}"
            );
            if let Some(region) = region {
                let crop = crop_margins(*monitor_width, *monitor_height, *region)?;
                graph.push_str(&format!(
                    ":crop_left={}:crop_top={}:crop_right={}:crop_bottom={}",
                    crop.left, crop.top, crop.right, crop.bottom
                ));
            }
            graph.push_str(&format!(
                ",hwdownload,format=bgra,fps={fps},format=yuv420p[v]"
            ));
            Ok((graph, fps))
        }
        SegmentSource::Ddagrab {
            dxgi_output,
            monitor_width,
            monitor_height,
            region,
        } => {
            if *monitor_width == 0 || *monitor_height == 0 {
                return Err(MediaError::InvalidInput(
                    "monitor dimensions must be non-zero".into(),
                ));
            }
            let fps = validate_fps(spec.fps)?;
            let cursor = u8::from(spec.cursor);
            let mut graph =
                format!("ddagrab=output_idx={dxgi_output}:framerate={fps}:draw_mouse={cursor}");
            if let Some(region) = region {
                // Run the same bounds/even check as gfxcapture; ddagrab would
                // otherwise silently clamp or fail inside the encoder.
                crop_margins(*monitor_width, *monitor_height, *region)?;
                graph.push_str(&format!(
                    ":video_size={}x{}:offset_x={}:offset_y={}",
                    region.w, region.h, region.x, region.y
                ));
            }
            graph.push_str(",hwdownload,format=bgra,format=yuv420p[v]");
            Ok((graph, fps))
        }
        SegmentSource::Lavfi {
            width,
            height,
            fps,
            duration_s,
            realtime,
            ..
        } => {
            if *width == 0 || *height == 0 {
                return Err(MediaError::InvalidInput(
                    "lavfi size must be non-zero".into(),
                ));
            }
            let fps = validate_fps(*fps)?;
            if !duration_s.is_finite() || *duration_s <= 0.0 {
                return Err(MediaError::InvalidInput(format!(
                    "lavfi duration must be a positive number of seconds, got {duration_s}"
                )));
            }
            let pacing = if *realtime { ",realtime" } else { "" };
            let graph = format!(
                "testsrc2=size={width}x{height}:rate={fps}:duration={duration_s}{pacing},format=yuv420p[v]"
            );
            Ok((graph, fps))
        }
    }
}

fn validate_fps(fps: u32) -> Result<u32, MediaError> {
    if fps == 0 || fps > 1000 {
        return Err(MediaError::InvalidInput(format!(
            "fps must be between 1 and 1000, got {fps}"
        )));
    }
    Ok(fps)
}

/// Renders the FFmpeg concat demuxer list file contents for `segments`.
///
/// Each path becomes `file '<path>'` on its own line with backslashes converted
/// to forward slashes and single quotes escaped as `'\''`. Paths containing
/// newlines or carriage returns are rejected (they cannot be represented in
/// the line-oriented list format); an empty list is rejected as well.
pub fn concat_list_file(segments: &[PathBuf]) -> Result<String, MediaError> {
    if segments.is_empty() {
        return Err(MediaError::InvalidInput(
            "concat list requires at least one segment".into(),
        ));
    }
    let mut list = String::new();
    for segment in segments {
        let Some(raw) = segment.to_str() else {
            return Err(MediaError::InvalidInput(format!(
                "segment path is not valid UTF-8: {}",
                segment.display()
            )));
        };
        if raw.contains('\n') || raw.contains('\r') {
            return Err(MediaError::InvalidInput(format!(
                "segment path contains a line break and cannot be listed: {raw:?}"
            )));
        }
        // Convert separators first so the backslash in the `'\''` escape below
        // is not turned into a slash.
        let slashes = raw.replace('\\', "/");
        let escaped = slashes.replace('\'', "'\\''");
        list.push_str("file '");
        list.push_str(&escaped);
        list.push_str("'\n");
    }
    Ok(list)
}

/// Builds the FFmpeg argv that concatenates the segments in `list_file` and
/// remuxes them into a faststart MP4 (program path not included).
///
/// * `audio_streams` 0 or 1: plain `-c copy` (video is never re-encoded).
/// * `audio_streams` 2 or more: video is stream-copied and all audio streams of
///   the concatenated input are mixed with `amix=inputs=N:normalize=0` into a
///   single AAC 160 kbps stereo track.
pub fn finalize_args(list_file: &Path, output_mp4: &Path, audio_streams: u32) -> Vec<OsString> {
    let mut args: Vec<OsString> = [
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
    ]
    .map(OsString::from)
    .to_vec();
    args.push(list_file.as_os_str().to_os_string());

    if audio_streams >= 2 {
        let mut graph = String::new();
        for index in 0..audio_streams {
            graph.push_str(&format!("[0:a:{index}]"));
        }
        graph.push_str(&format!("amix=inputs={audio_streams}:normalize=0[a]"));
        args.extend(
            [
                "-filter_complex",
                graph.as_str(),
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
            ]
            .map(OsString::from),
        );
    } else {
        args.extend(["-c", "copy", "-movflags", "+faststart"].map(OsString::from));
    }

    args.push(output_mp4.as_os_str().to_os_string());
    args
}

/// Args for `ffprobe` (program path not included; pass `tools.ffprobe`).
///
/// Produces JSON on stdout containing format and stream metadata.
pub fn probe_args(input: &Path) -> Vec<OsString> {
    let mut args: Vec<OsString> = [
        "-v",
        "error",
        "-print_format",
        "json",
        "-show_format",
        "-show_streams",
    ]
    .map(OsString::from)
    .to_vec();
    args.push(input.as_os_str().to_os_string());
    args
}
