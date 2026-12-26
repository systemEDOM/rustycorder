//! H.264 encoder ladder, quality presets, probe args and the encoder probe.
//!
//! The ladder order (`h264_nvenc` → `h264_amf` → `h264_qsv` → `h264_mf` →
//! `libx264`) and the per-encoder quality flags are the exact argv shapes
//! validated in M0-S1 (`docs/benchmarks.md`).

use std::ffi::OsString;
use std::time::{Duration, Instant};

use rustycorder_core::{EncoderPreference, Quality};

use crate::error::MediaError;
use crate::process::{run_capture, stderr_tail};
use crate::tools::FfmpegTools;

/// Time budget for one encoder probe (a 30-frame 640x360 null encode).
pub const PROBE_TIMEOUT: Duration = Duration::from_secs(5);

/// H.264 encoders in ladder order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Encoder {
    /// `h264_nvenc` (NVIDIA NVENC).
    Nvenc,
    /// `h264_amf` (AMD AMF).
    Amf,
    /// `h264_qsv` (Intel Quick Sync).
    Qsv,
    /// `h264_mf` (Windows Media Foundation).
    Mf,
    /// `libx264` (software compatibility fallback).
    X264,
}

impl Encoder {
    /// All encoders in canonical ladder order.
    pub const ALL: [Encoder; 5] = [
        Encoder::Nvenc,
        Encoder::Amf,
        Encoder::Qsv,
        Encoder::Mf,
        Encoder::X264,
    ];

    /// FFmpeg encoder name passed to `-c:v`.
    pub fn ffmpeg_name(self) -> &'static str {
        match self {
            Self::Nvenc => "h264_nvenc",
            Self::Amf => "h264_amf",
            Self::Qsv => "h264_qsv",
            Self::Mf => "h264_mf",
            Self::X264 => "libx264",
        }
    }

    /// Short stable identifier used in settings/cache JSON.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Nvenc => "nvenc",
            Self::Amf => "amf",
            Self::Qsv => "qsv",
            Self::Mf => "mf",
            Self::X264 => "x264",
        }
    }

    /// Parses either the short identifier (`"nvenc"`) or the FFmpeg name
    /// (`"h264_nvenc"`); returns `None` for unknown names.
    pub fn from_name(name: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|encoder| encoder.as_str() == name || encoder.ffmpeg_name() == name)
    }
}

impl std::fmt::Display for Encoder {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.ffmpeg_name())
    }
}

/// Returns the probe order for a preference: the preferred encoder first (when
/// it is not `Auto`), followed by the remaining encoders in ladder order.
pub fn ladder(pref: EncoderPreference) -> Vec<Encoder> {
    let first = match pref {
        EncoderPreference::Auto => None,
        EncoderPreference::Nvenc => Some(Encoder::Nvenc),
        EncoderPreference::Amf => Some(Encoder::Amf),
        EncoderPreference::Qsv => Some(Encoder::Qsv),
        EncoderPreference::Mf => Some(Encoder::Mf),
        EncoderPreference::X264 => Some(Encoder::X264),
    };
    let mut order = Vec::with_capacity(Encoder::ALL.len());
    if let Some(first) = first {
        order.push(first);
    }
    for encoder in Encoder::ALL {
        if Some(encoder) != first {
            order.push(encoder);
        }
    }
    order
}

fn codec_quality(quality: Quality) -> &'static str {
    match quality {
        Quality::High => "23",
        Quality::Balanced => "26",
        Quality::Small => "30",
    }
}

/// Encoder tuning flags for `(encoder, quality)` as `OsString` argv entries.
///
/// These are the flags placed between `-c:v <name>` and `-pix_fmt yuv420p -g
/// <fps*2>`; the builder adds the codec name, pixel format and GOP size.
pub fn quality_args(encoder: Encoder, quality: Quality) -> Vec<OsString> {
    let mut args: Vec<OsString> = Vec::new();
    match encoder {
        Encoder::Nvenc => {
            let (maxrate, bufsize) = match quality {
                Quality::High => ("20M", "40M"),
                Quality::Balanced => ("12M", "24M"),
                Quality::Small => ("6M", "12M"),
            };
            let parts = [
                "-preset",
                "p4",
                "-tune",
                "hq",
                "-rc",
                "vbr",
                "-cq",
                codec_quality(quality),
                "-b:v",
                "0",
                "-maxrate",
                maxrate,
                "-bufsize",
                bufsize,
            ];
            args.extend(parts.map(OsString::from));
        }
        Encoder::Amf => {
            let parts = [
                "-quality",
                "balanced",
                "-rc",
                "qvbr",
                "-qvbr_quality_level",
                codec_quality(quality),
            ];
            args.extend(parts.map(OsString::from));
        }
        Encoder::Qsv => {
            let parts = [
                "-preset",
                "medium",
                "-global_quality",
                codec_quality(quality),
            ];
            args.extend(parts.map(OsString::from));
        }
        Encoder::Mf => {
            let value = match quality {
                Quality::High => "70",
                Quality::Balanced => "60",
                Quality::Small => "50",
            };
            let parts = ["-rate_control", "quality", "-quality", value];
            args.extend(parts.map(OsString::from));
        }
        Encoder::X264 => {
            let parts = ["-preset", "veryfast", "-crf", codec_quality(quality)];
            args.extend(parts.map(OsString::from));
        }
    }
    args
}

/// Args for the 1 s null-encode probe of one encoder.
///
/// `-nostdin` is included because the probe runs with a null stdin anyway and
/// FFmpeg must never wait for interactive input.
pub fn probe_args(encoder: Encoder) -> Vec<OsString> {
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
        encoder.ffmpeg_name(),
        "-f",
        "null",
        "-",
    ]
    .map(OsString::from)
    .to_vec()
}

/// Probes one encoder with a 30-frame null encode, returning the elapsed time
/// on success. Non-zero exit and timeout are errors (never panics).
pub fn probe(
    tools: &FfmpegTools,
    encoder: Encoder,
    timeout: Duration,
) -> Result<Duration, MediaError> {
    let started = Instant::now();
    let output = run_capture(&tools.ffmpeg, &probe_args(encoder), timeout)?;
    let elapsed = started.elapsed();
    if output.status.success() {
        Ok(elapsed)
    } else {
        Err(MediaError::ProcessFailed {
            code: output.status.code(),
            stderr_tail: stderr_tail(&output.stderr),
        })
    }
}

/// Result of probing the whole ladder on this machine.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct EncoderMatrix {
    /// Encoders that passed, in ladder order.
    pub working: Vec<Encoder>,
    /// Encoders that failed with their reason (error text or stderr tail).
    pub failed: Vec<(Encoder, String)>,
    /// Total wall time spent probing, in milliseconds.
    pub attempted_ms: u64,
}

/// Probes every encoder in ladder order with [`PROBE_TIMEOUT`] per probe.
pub fn probe_all(tools: &FfmpegTools) -> EncoderMatrix {
    probe_all_with_timeout(tools, PROBE_TIMEOUT)
}

/// Same as [`probe_all`] with an explicit per-probe timeout.
pub fn probe_all_with_timeout(tools: &FfmpegTools, timeout: Duration) -> EncoderMatrix {
    let started = Instant::now();
    let mut working = Vec::new();
    let mut failed = Vec::new();
    for encoder in ladder(EncoderPreference::Auto) {
        match probe(tools, encoder, timeout) {
            Ok(_) => working.push(encoder),
            Err(err) => failed.push((encoder, err.to_string())),
        }
    }
    EncoderMatrix {
        working,
        failed,
        attempted_ms: u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX),
    }
}

/// Picks the first encoder in `ladder(pref)` that the matrix marks as working.
pub fn resolve_encoder(
    pref: EncoderPreference,
    matrix: &EncoderMatrix,
) -> Result<Encoder, MediaError> {
    ladder(pref)
        .into_iter()
        .find(|encoder| matrix.working.contains(encoder))
        .ok_or(MediaError::NoWorkingEncoder)
}
