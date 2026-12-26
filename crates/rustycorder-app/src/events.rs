//! Application events and the bounded, coalescing event queue that wakes the UI.
//!
//! Workers push [`AppEvent`]s into [`EventQueue`]; the UI drains them once per frame after Rune's waker
//! wakes it. Progress and state events coalesce in place so a slow consumer never accumulates stale
//! samples. The queue is bounded ([`EVENT_QUEUE_CAP`]) and never blocks producers.

use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::{Arc, Condvar, Mutex};
use std::time::Duration;

use rustycorder_core::RecordingState;

/// Callback stored in the queue to wake the UI loop (Rune's `Waker` has this exact shape).
pub type EventWaker = Arc<dyn Fn() + Send + Sync>;

fn lock_or_recover<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Maximum pending events; further distinct events drop the oldest entry.
pub const EVENT_QUEUE_CAP: usize = 256;

/// Point-in-time recording state for the UI. `elapsed_ms` excludes paused time.
#[derive(Debug, Clone, PartialEq)]
pub struct RecordingSnapshot {
    pub state: RecordingState,
    pub session_id: Option<String>,
    pub started_at_ms: Option<i64>,
    pub elapsed_ms: u64,
    /// FFmpeg encoder name resolved for this session (e.g. `h264_amf`).
    pub encoder: Option<String>,
    pub mic: bool,
    pub system_audio: bool,
    pub segments: u32,
    pub output_name: Option<String>,
    pub last_error: Option<String>,
}

impl RecordingSnapshot {
    /// Idle snapshot with no session.
    pub fn idle() -> Self {
        Self {
            state: RecordingState::Idle,
            session_id: None,
            started_at_ms: None,
            elapsed_ms: 0,
            encoder: None,
            mic: false,
            system_audio: false,
            segments: 0,
            output_name: None,
            last_error: None,
        }
    }
}

/// Throttled live progress from the active FFmpeg segment (≤ 4 Hz), including the accumulated
/// `elapsed_ms` (excludes paused time) that drives the UI recording timer.
#[derive(Debug, Clone, PartialEq)]
pub struct RecordingProgress {
    pub elapsed_ms: u64,
    pub fps: f64,
    pub drop_frames: u64,
    pub dup_frames: u64,
    pub total_size: u64,
    pub segment_index: u32,
}

/// Severity for user-facing messages.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ToastLevel {
    Info,
    Success,
    Warning,
    Error,
}

/// Events delivered from workers to the UI.
#[derive(Debug, Clone, PartialEq)]
pub enum AppEvent {
    /// Recording state changed (coalesced: latest wins). Elapsed-time ticks are not sent as
    /// snapshots; they travel in [`AppEvent::RecordingProgress`].
    StateChanged(RecordingSnapshot),
    /// Progress sample from the encoder (coalesced: latest wins); carries `elapsed_ms` for the
    /// UI timer, so periodic ticks never clone a full snapshot.
    RecordingProgress(RecordingProgress),
    /// Final MP4 exists and the library row was written.
    RecordingFinalized { asset_id: String, path: PathBuf },
    /// A screenshot was saved to the library.
    ScreenshotSaved { asset_id: String, path: PathBuf },
    /// The library contents changed (insert/rename/delete/project move).
    LibraryChanged,
    /// Short user-facing message.
    Toast { level: ToastLevel, message: String },
}

impl AppEvent {
    /// True when `self` supersedes `other` as the single pending event of its kind.
    fn coalesces_with(&self, other: &AppEvent) -> bool {
        matches!(
            (self, other),
            (AppEvent::StateChanged(_), AppEvent::StateChanged(_))
                | (
                    AppEvent::RecordingProgress(_),
                    AppEvent::RecordingProgress(_)
                )
        )
    }
}

/// Bounded, coalescing event queue plus an optional UI waker invoked after every push.
#[derive(Default)]
pub struct EventQueue {
    inner: Mutex<VecDeque<AppEvent>>,
    ready: Condvar,
    waker: Mutex<Option<EventWaker>>,
}

impl std::fmt::Debug for EventQueue {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("EventQueue")
            .field("pending", &self.len())
            .finish_non_exhaustive()
    }
}

impl EventQueue {
    /// Creates an empty queue.
    pub fn new() -> Self {
        Self::default()
    }

    /// Installs (or clears) the callback invoked after every [`EventQueue::push`]. The UI stores
    /// Rune's waker here so worker events repaint the frame loop; `push` never holds the queue
    /// lock while calling it.
    pub fn set_waker(&self, waker: Option<EventWaker>) {
        *lock_or_recover(&self.waker) = waker;
    }

    /// Pushes an event without blocking. Coalescible events replace a pending event of the same
    /// kind; when the queue is full, the oldest event is dropped to make room. The waker (when
    /// installed) is invoked after the queue lock is released.
    pub fn push(&self, event: AppEvent) {
        {
            let mut queue = lock_or_recover(&self.inner);
            if let Some(slot) = queue
                .iter_mut()
                .find(|pending| event.coalesces_with(pending))
            {
                *slot = event;
            } else {
                if queue.len() >= EVENT_QUEUE_CAP {
                    queue.pop_front();
                }
                queue.push_back(event);
            }
        }
        let waker = lock_or_recover(&self.waker).clone();
        if let Some(waker) = waker {
            waker();
        }
        self.ready.notify_all();
    }

    /// Moves all pending events into `out` (appending) without blocking.
    pub fn try_drain(&self, out: &mut Vec<AppEvent>) -> usize {
        let mut queue = lock_or_recover(&self.inner);
        let count = queue.len();
        out.extend(queue.drain(..));
        count
    }

    /// Waits up to `timeout` for an event, then moves all pending events into `out` (appending).
    pub fn wait_timeout(&self, out: &mut Vec<AppEvent>, timeout: Duration) -> usize {
        let mut queue = lock_or_recover(&self.inner);
        if queue.is_empty() {
            match self.ready.wait_timeout(queue, timeout) {
                Ok((guard, _)) => queue = guard,
                Err(poisoned) => queue = poisoned.into_inner().0,
            }
        }
        let count = queue.len();
        out.extend(queue.drain(..));
        count
    }

    /// Number of pending events.
    pub fn len(&self) -> usize {
        lock_or_recover(&self.inner).len()
    }

    /// True when no events are pending.
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}
