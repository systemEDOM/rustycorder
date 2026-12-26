//! Small orchestration helpers pairing argument builders with guarded runs.

use std::path::Path;
use std::time::{Duration, Instant};

use crate::args::finalize_args;
use crate::error::MediaError;
use crate::process::{run_capture, stderr_tail};
use crate::tools::FfmpegTools;

/// Concatenates the segments listed in `list_file` and remuxes them into a
/// faststart MP4 at `output_mp4` (video is stream-copied; see
/// [`finalize_args`] for how `audio_streams` changes the audio handling).
///
/// Runs `tools.ffmpeg` through the guarded runner with `timeout` for the whole
/// job. Returns the elapsed wall time on success; a non-zero exit becomes
/// [`MediaError::ProcessFailed`] with at most 2 KiB of stderr.
pub fn finalize_recording(
    tools: &FfmpegTools,
    list_file: &Path,
    output_mp4: &Path,
    audio_streams: u32,
    timeout: Duration,
) -> Result<Duration, MediaError> {
    let started = Instant::now();
    let args = finalize_args(list_file, output_mp4, audio_streams);
    let output = run_capture(&tools.ffmpeg, &args, timeout)?;
    if !output.status.success() {
        return Err(MediaError::ProcessFailed {
            code: output.status.code(),
            stderr_tail: stderr_tail(&output.stderr),
        });
    }
    Ok(started.elapsed())
}
