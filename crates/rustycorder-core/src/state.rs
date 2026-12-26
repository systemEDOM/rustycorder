//! Pure recording state machine.
//!
//! The supervisor thread is the only caller of [`step`]; the UI only renders
//! snapshots and emits commands. Effects tell the supervisor what to do next
//! (start a segment process, seal the current one, finalize, cancel, cleanup).

use serde::{Deserialize, Serialize};

/// Lifecycle of a recording session.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RecordingState {
    Idle,
    Arming,
    Recording,
    Paused,
    Stopping,
    Finalizing,
    Completed,
    Failed,
    Cancelled,
}

impl RecordingState {
    /// Terminal states never transition back without [`RecordingEvent::Reset`].
    pub fn is_terminal(self) -> bool {
        matches!(self, Self::Completed | Self::Failed | Self::Cancelled)
    }

    /// True while a session exists (not idle and not terminal).
    pub fn is_active(self) -> bool {
        !matches!(self, Self::Idle) && !self.is_terminal()
    }

    /// True when frames are being written to the current segment.
    pub fn is_recording(self) -> bool {
        matches!(self, Self::Recording)
    }

    /// Stable lowercase name for logs and events.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Idle => "idle",
            Self::Arming => "arming",
            Self::Recording => "recording",
            Self::Paused => "paused",
            Self::Stopping => "stopping",
            Self::Finalizing => "finalizing",
            Self::Completed => "completed",
            Self::Failed => "failed",
            Self::Cancelled => "cancelled",
        }
    }
}

/// Events accepted by the state machine.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RecordingEvent {
    /// User/API asked to start a recording.
    StartRequested,
    /// First segment process and audio pipes are running.
    Armed,
    /// Preparation failed (device, folder, FFmpeg...).
    ArmFailed,
    /// User asked to pause.
    PauseRequested,
    /// User asked to resume.
    ResumeRequested,
    /// User asked to stop.
    StopRequested,
    /// Every segment is sealed and safe to concatenate.
    SegmentsSealed,
    /// Final MP4 exists and the asset row is stored.
    Finalized,
    /// Concat/remux/probe failed.
    FinalizeFailed,
    /// Unrecoverable runtime failure while active.
    Fatal,
    /// User cancelled before finalization.
    CancelRequested,
    /// Session finalized and the machine may be reused.
    Reset,
}

/// Side effects the supervisor executes after an accepted transition.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Effect {
    /// Spawn the FFmpeg segment process for the next segment index.
    StartSegment,
    /// Stop the current FFmpeg process cleanly and seal its segment.
    SealSegment,
    /// Concatenate segments and remux the final MP4.
    Finalize,
    /// Abort in-flight work and discard the partial session.
    Cancel,
    /// Stop children/pipes and keep whatever sealed segments exist.
    Cleanup,
}

/// Rejected transition; never a panic.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("invalid recording transition: {state:?} + {event:?}")]
pub struct TransitionError {
    pub state: RecordingState,
    pub event: RecordingEvent,
}

/// Applies one event. Pure and exhaustive; invalid pairs return an error.
pub fn step(
    state: RecordingState,
    event: RecordingEvent,
) -> Result<(RecordingState, Vec<Effect>), TransitionError> {
    use Effect::{Cancel, Cleanup, Finalize, SealSegment, StartSegment};
    use RecordingEvent as E;
    use RecordingState as S;

    let next = match (state, event) {
        (S::Idle, E::StartRequested) => (S::Arming, vec![]),
        (S::Arming, E::Armed) => (S::Recording, vec![StartSegment]),
        (S::Arming, E::ArmFailed) => (S::Failed, vec![Cleanup]),

        (S::Recording, E::PauseRequested) => (S::Paused, vec![SealSegment]),
        (S::Paused, E::ResumeRequested) => (S::Recording, vec![StartSegment]),

        (S::Recording, E::StopRequested) => (S::Stopping, vec![SealSegment]),
        (S::Paused, E::StopRequested) => (S::Stopping, vec![]),

        (S::Stopping, E::SegmentsSealed) => (S::Finalizing, vec![Finalize]),
        (S::Finalizing, E::Finalized) => (S::Completed, vec![]),
        (S::Finalizing, E::FinalizeFailed) => (S::Failed, vec![]),

        (S::Arming | S::Recording | S::Paused | S::Stopping, E::Fatal) => {
            (S::Failed, vec![Cleanup])
        }

        (
            S::Arming | S::Recording | S::Paused | S::Stopping | S::Finalizing,
            E::CancelRequested,
        ) => (S::Cancelled, vec![Cancel]),

        (S::Completed | S::Failed | S::Cancelled, E::Reset) => (S::Idle, vec![]),

        _ => return Err(TransitionError { state, event }),
    };
    Ok(next)
}
