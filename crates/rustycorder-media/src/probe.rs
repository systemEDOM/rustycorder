//! `ffprobe` JSON parsing and guarded probing.
//!
//! `run_probe` invokes `tools.ffprobe` with [`crate::args::probe_args`] through
//! the guarded process runner and parses the JSON on stdout into a small,
//! typed [`ProbeInfo`] (durations in milliseconds, codecs, dimensions, frame
//! rate and audio layout).

use std::path::Path;
use std::time::Duration;

use serde_json::{Map, Value};

use crate::args::probe_args;
use crate::error::MediaError;
use crate::process::{run_capture, stderr_tail};
use crate::tools::FfmpegTools;

/// ffprobe metadata for one media file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProbeInfo {
    /// Container duration in milliseconds (rounded from ffprobe's seconds).
    pub duration_ms: i64,
    /// Comma-separated container format names (`matroska,webm`, `mov,mp4,...`).
    pub format_name: Option<String>,
    /// File size in bytes when ffprobe reported one.
    pub size_bytes: Option<u64>,
    /// Streams in ffprobe order.
    pub streams: Vec<ProbeStream>,
}

/// One stream entry from ffprobe JSON.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProbeStream {
    /// Stream index inside the container.
    pub index: u32,
    /// `video`, `audio`, `subtitle`, ...
    pub codec_type: String,
    /// Codec short name (`h264`, `aac`, ...).
    pub codec_name: Option<String>,
    /// Coded width for video streams.
    pub width: Option<u32>,
    /// Coded height for video streams.
    pub height: Option<u32>,
    /// Average frame rate as ffprobe reports it (`30/1`, `0/0`).
    pub avg_frame_rate: Option<String>,
    /// Nominal ("real base") frame rate as ffprobe reports it (`30/1`, `0/0`). For our
    /// constant-frame-rate recordings this is stable even when a paused/resumed concat makes the
    /// average drift slightly.
    pub r_frame_rate: Option<String>,
    /// Sample rate in Hz for audio streams.
    pub sample_rate: Option<u32>,
    /// Channel count for audio streams.
    pub channels: Option<u32>,
}

/// Parses `ffprobe -print_format json -show_format -show_streams` output.
///
/// `format.duration` is required and must be a non-negative finite number of
/// seconds; it is rounded to milliseconds. Missing optional fields (format
/// name, size, stream codecs/dimensions) become `None`.
pub fn parse_probe_json(json: &str) -> Result<ProbeInfo, MediaError> {
    let root: Value = serde_json::from_str(json)
        .map_err(|err| MediaError::Probe(format!("invalid ffprobe JSON: {err}")))?;
    let object = root
        .as_object()
        .ok_or_else(|| MediaError::Probe("top-level JSON value is not an object".into()))?;

    let format = object
        .get("format")
        .and_then(Value::as_object)
        .ok_or_else(|| MediaError::Probe("missing format object".into()))?;

    let duration_ms = parse_duration_ms(format)?;
    let format_name = format
        .get("format_name")
        .and_then(Value::as_str)
        .map(str::to_owned);
    let size_bytes = value_to_u64(format.get("size"));

    let streams = match object.get("streams") {
        None | Some(Value::Null) => Vec::new(),
        Some(Value::Array(items)) => items
            .iter()
            .enumerate()
            .map(|(position, item)| parse_stream(item, position))
            .collect::<Result<Vec<_>, _>>()?,
        Some(_) => return Err(MediaError::Probe("streams is not an array".into())),
    };

    Ok(ProbeInfo {
        duration_ms,
        format_name,
        size_bytes,
        streams,
    })
}

fn parse_duration_ms(format: &Map<String, Value>) -> Result<i64, MediaError> {
    let raw = format
        .get("duration")
        .ok_or_else(|| MediaError::Probe("missing format.duration".into()))?;
    let text = raw
        .as_str()
        .ok_or_else(|| MediaError::Probe("format.duration is not a string".into()))?;
    let seconds: f64 = text
        .trim()
        .parse()
        .map_err(|_| MediaError::Probe(format!("invalid format.duration {text:?}")))?;
    if !seconds.is_finite() || !(0.0..=9.0e15).contains(&seconds) {
        return Err(MediaError::Probe(format!(
            "invalid format.duration {text:?}"
        )));
    }
    Ok((seconds * 1000.0).round() as i64)
}

fn parse_stream(item: &Value, position: usize) -> Result<ProbeStream, MediaError> {
    let stream_error = |message: &str| MediaError::Probe(format!("streams[{position}]: {message}"));
    let object = item
        .as_object()
        .ok_or_else(|| stream_error("entry is not an object"))?;
    let index = value_to_u64(object.get("index"))
        .and_then(|value| u32::try_from(value).ok())
        .ok_or_else(|| stream_error("missing or invalid index"))?;
    let codec_type = object
        .get("codec_type")
        .and_then(Value::as_str)
        .ok_or_else(|| stream_error("missing codec_type"))?
        .to_owned();
    Ok(ProbeStream {
        index,
        codec_type,
        codec_name: object
            .get("codec_name")
            .and_then(Value::as_str)
            .map(str::to_owned),
        width: value_to_u64(object.get("width")).and_then(|value| u32::try_from(value).ok()),
        height: value_to_u64(object.get("height")).and_then(|value| u32::try_from(value).ok()),
        avg_frame_rate: object
            .get("avg_frame_rate")
            .and_then(Value::as_str)
            .map(str::to_owned),
        r_frame_rate: object
            .get("r_frame_rate")
            .and_then(Value::as_str)
            .map(str::to_owned),
        sample_rate: value_to_u64(object.get("sample_rate"))
            .and_then(|value| u32::try_from(value).ok()),
        channels: value_to_u64(object.get("channels")).and_then(|value| u32::try_from(value).ok()),
    })
}

/// Accepts both JSON numbers and numeric strings (ffprobe mixes both).
fn value_to_u64(value: Option<&Value>) -> Option<u64> {
    match value? {
        Value::Number(number) => number.as_u64(),
        Value::String(text) => text.trim().parse::<u64>().ok(),
        _ => None,
    }
}

/// Runs `ffprobe` on `input` through the guarded runner and parses its JSON.
pub fn run_probe(
    tools: &FfmpegTools,
    input: &Path,
    timeout: Duration,
) -> Result<ProbeInfo, MediaError> {
    let output = run_capture(&tools.ffprobe, &probe_args(input), timeout)?;
    if !output.status.success() {
        return Err(MediaError::ProcessFailed {
            code: output.status.code(),
            stderr_tail: stderr_tail(&output.stderr),
        });
    }
    let stdout = String::from_utf8_lossy(&output.stdout);
    parse_probe_json(&stdout)
}
