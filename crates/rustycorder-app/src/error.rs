//! Application-level error type. Libraries return typed errors; this is the single enum the
//! service, headless CLI and UI map to user-facing messages.

use rustycorder_capture::CaptureError;
use rustycorder_core::{EdlError, PlanError};
use rustycorder_media::MediaError;
use rustycorder_store::StoreError;

/// Everything that can go wrong in an app use case.
#[derive(Debug, thiserror::Error)]
pub enum AppError {
    #[error(transparent)]
    Store(#[from] StoreError),
    #[error(transparent)]
    Media(#[from] MediaError),
    #[error(transparent)]
    Capture(#[from] CaptureError),
    #[error(transparent)]
    Plan(#[from] PlanError),
    #[error(transparent)]
    Edl(#[from] EdlError),
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
    #[error("invalid input: {0}")]
    InvalidInput(String),
    #[error("a recording is already active")]
    RecordingActive,
    #[error("no recording is active")]
    NoRecording,
    #[error("invalid recording state: {0}")]
    InvalidState(String),
    #[error("recording finalize failed: {0}")]
    Finalize(String),
    #[error("no working encoder is available (tried: {0})")]
    NoEncoder(String),
    #[error("the file for asset {0} is missing")]
    MissingFile(String),
    #[error("recording worker stopped unexpectedly: {0}")]
    Worker(String),
    #[error(transparent)]
    Json(#[from] serde_json::Error),
}
