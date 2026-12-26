//! Error values for every fallible operation in the media layer.
//!
//! User and environment problems (missing FFmpeg, a process that fails, a
//! timeout) are values returned to the caller, never panics.

use std::io;

/// Errors returned by `rustycorder-media`.
#[derive(Debug, thiserror::Error)]
pub enum MediaError {
    /// No candidate directory yielded a usable `ffmpeg` binary.
    #[error("ffmpeg not found (searched: {})", searched.join("; "))]
    FfmpegNotFound {
        /// Human-readable list of every location/pair that was tried.
        searched: Vec<String>,
    },
    /// A binary was found, but its major version is below the required minimum.
    #[error("ffmpeg {found} is too old; require major version >= {minimum}")]
    FfmpegTooOld {
        /// Version that was found (for example `7.1.1`).
        found: String,
        /// Minimum accepted major version ([`crate::MIN_FFMPEG_MAJOR`]).
        minimum: u32,
    },
    /// `ffmpeg` was found but the sibling `ffprobe` binary is missing.
    #[error("ffprobe not found beside the selected ffmpeg")]
    FfprobeNotFound,
    /// Spawning a child process failed (missing file, permissions, ...).
    #[error("failed to spawn {program}: {source}")]
    Spawn {
        /// Program that could not be started.
        program: String,
        /// Underlying OS error.
        source: io::Error,
    },
    /// Generic I/O error (reading pipes, stdin writes, ...).
    #[error(transparent)]
    Io(#[from] io::Error),
    /// A guarded child process exceeded its time budget and was killed.
    #[error("timed out after {ms} ms: {what}")]
    Timeout {
        /// What was being run (program name/path).
        what: String,
        /// Time budget that elapsed, in milliseconds.
        ms: u64,
    },
    /// A child process exited with a non-zero status (or was terminated).
    #[error("process failed (exit code {:?}): {stderr_tail}", code.map_or_else(|| "none/signal".to_string(), |c| c.to_string()))]
    ProcessFailed {
        /// Exit code when the OS reported one.
        code: Option<i32>,
        /// Last at most 2 KiB of stderr, lossily decoded and trimmed.
        stderr_tail: String,
    },
    /// Caller supplied arguments that cannot form a valid FFmpeg invocation.
    #[error("invalid input: {0}")]
    InvalidInput(String),
    /// `ffprobe` JSON could not be parsed into a [`crate::ProbeInfo`].
    #[error("probe failed: {0}")]
    Probe(String),
    /// Windows Job Object operation failed.
    #[error("job object error: {0}")]
    JobObject(String),
    /// No encoder in the requested ladder is known to work.
    #[error("no working H.264 encoder found")]
    NoWorkingEncoder,
}
