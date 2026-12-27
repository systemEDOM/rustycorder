#![forbid(unsafe_code)]
//! Application services and orchestration for RustyCorder.
//!
//! This crate is UI-framework-free: the Rune desktop app and the headless CLI both drive the same
//! [`AppService`], [`events::EventQueue`] and [`paths::AppPaths`]. Workers run on plain threads
//! and report through bounded channels/events; no async runtime is used.

pub mod audio_pipe;
pub mod cli;
pub mod editor;
pub mod error;
pub mod events;
pub mod journal;
pub mod library;
pub mod paths;
pub mod reconciler;
pub mod segment;
pub mod service;
pub mod settings;
pub mod supervisor;

pub use editor::{EditorDocument, ExportedAsset};
pub use error::AppError;
pub use events::{
    AppEvent, EVENT_QUEUE_CAP, EventQueue, RecordingProgress, RecordingSnapshot, ToastLevel,
};
pub use paths::{APP_DIR_NAME, AppPaths, ENV_DATA_DIR, LIBRARY_DIR_NAME, PORTABLE_MARKER};
pub use service::{AppService, RecordingHandle, SavedScreenshot};
pub use settings::{
    GeneralSettings, KEY_FFMPEG_PATH, KEY_GENERAL, KEY_LIBRARY_ROOT, KEY_RECORD_DEFAULTS,
    MicChoice, RecordDefaults,
};
pub use supervisor::TestSource;

// Additive re-exports for the Rune desktop UI (`apps/desktop` may depend only on
// `rustycorder-core`, `rustycorder-app` and `rune`, so the view-models it renders are surfaced here).
pub use rustycorder_capture::{
    AudioDevice, LocalStamp, MonitorRef, ScreenImage, capture_monitor, local_now,
};
pub use rustycorder_core::capture::clamp_even_region;
pub use rustycorder_core::{
    AssetKind, AudioPlan, CameraSource, CapturePlan, Edl, EdlError, EdlSource, EncoderPreference,
    NormRect, OutputPrefs, Overlay, OverlayKind, Quality, RecordingState, Rect, TimeRange, Volume,
};
pub use rustycorder_store::{
    Asset, AssetFilter, BundleSummary, ExportRow, ImportDisposition, ImportPlan, ImportReport,
    PlannedAsset, PlannedProject, Project, ProjectFilter, StoredEdit,
};
