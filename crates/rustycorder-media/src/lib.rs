#![deny(unsafe_code)]
//! FFmpeg/FFprobe supervision, argument builders and parsers for Rustycorder.
//!
//! This crate owns everything between a capture/edit decision and an FFmpeg
//! process: locating and version-checking the tools (`tools`), probing which
//! H.264 encoders work (`encoder`), pure argv builders (`args`), progress and
//! probe parsers (`progress`, `probe`), and guarded child processes that live
//! in a Windows Job Object with kill-on-close (`process`, `win::job`).
//!
//! It never touches SQLite, UI or OS capture APIs. Every `unsafe` block lives
//! under `src/win/` and carries a `// SAFETY:` comment (docs/architecture.md
//! §3); the rest of the crate is safe, panic-free for user/environment errors,
//! and argument builders return argv vectors rather than shell strings.

pub mod args;
pub mod encoder;
pub mod error;
pub mod export;
pub mod ops;
pub mod probe;
pub mod process;
pub mod progress;
pub mod tools;

#[cfg(windows)]
mod win;

pub use args::{
    CropMargins, MAX_AUDIO_PIPES, SegmentSource, SegmentSpec, concat_list_file, crop_margins,
    finalize_args, probe_args, segment_args,
};
pub use encoder::{
    Encoder, EncoderMatrix, PROBE_TIMEOUT, ladder, probe, probe_all, probe_all_with_timeout,
    probe_args as encoder_probe_args, quality_args, resolve_encoder,
};
pub use error::MediaError;
pub use export::{ExportSpec, export_args, preview_frame_args, run_export};
pub use ops::finalize_recording;
pub use probe::{ProbeInfo, ProbeStream, parse_probe_json, run_probe};
pub use process::{GuardedChild, run_capture, spawn_guarded};
pub use progress::{ProgressParser, ProgressState};
pub use tools::{FfmpegSearch, FfmpegTools, MIN_FFMPEG_MAJOR, parse_ffmpeg_version};
