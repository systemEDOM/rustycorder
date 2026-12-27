#![forbid(unsafe_code)]
//! Pure domain types for RustyCorder. No I/O, no OS APIs, no UI.
//!
//! Everything in this crate is deterministic and testable without hardware:
//! identifiers, time, monitor/capture plans, the recording state machine and
//! the non-destructive edit list (EDL v1).

pub mod assets;
pub mod capture;
pub mod edl;
pub mod ids;
pub mod state;
pub mod time;

pub use assets::AssetKind;
pub use capture::{
    AudioPlan, CameraPlan, CapturePlan, EncoderPreference, MonitorRef, PlanError, Quality, Rect,
};
pub use edl::{
    CameraSource, Edl, EdlError, EdlSource, NormRect, OutputPrefs, Overlay, OverlayKind, TimeRange,
    Volume,
};
pub use ids::{is_valid_id, new_id};
pub use state::{Effect, RecordingEvent, RecordingState, TransitionError, step};
pub use time::{LocalStamp, now_ms};
