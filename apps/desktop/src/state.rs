//! UI state, view-model data and local transitions.
//!
//! Handlers in this module never do blocking I/O: live work is handed to worker threads in
//! [`crate::bridge`] and results are applied in `poll`; demo mode only mutates this state.

use std::sync::Arc;

use rune::{LiveRegion, TextEdit, Tx, Waker};
use rustycorder_app::{
    AppService, Asset, AssetKind, AudioDevice, AudioPlan, CapturePlan, MicChoice, MonitorRef,
    Project, RecordDefaults, RecordingProgress, RecordingSnapshot, RecordingState, Rect,
    ToastLevel,
};

use crate::actions::mic_plan;
pub use crate::actions::{
    encoder_label, monitor_display, monitor_short_name, quality_label, short_error,
};
use crate::bridge::{self, Jobs};
use crate::bundles::ImportFlow;
use crate::demo;
use crate::editor::EditorSession;
use crate::region::RegionPicker;

/// Screens reachable from the sidebar, plus the full-window Editor.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Screen {
    Home,
    Library,
    Projects,
    Settings,
    /// Full-window editor for one recording (`AppState::editor` holds the session).
    Editor,
}

/// Kind filter of the Library toolbar.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum KindFilter {
    All,
    Recordings,
    Screenshots,
}

/// Transient bottom-right message owned by the UI (not by the service).
pub struct Toast {
    pub id: u64,
    pub level: ToastLevel,
    pub message: String,
    /// Frame clock (`poll` seconds) at which this toast disappears.
    pub expires_at: f64,
}

/// How long a toast stays on screen.
pub const TOAST_SECONDS: f64 = 4.0;
/// Most toasts kept at once; a burst drops the oldest so the stack stays bounded.
pub const MAX_TOASTS: usize = 4;
/// Library page size requested from the service.
pub const LIBRARY_LIMIT: u32 = 500;

/// What `main` opened before Rune started.
pub enum Boot {
    Demo,
    Live(Arc<AppService>),
    Failed(String),
}

/// Complete UI state. One source of truth for every screen; the service is the source of truth
/// for recordings, library rows and settings in live mode.
pub struct AppState {
    /// True in demo scenes (`--scene`, `RUSTYCORDER_DEMO`): synthetic data, no service, no I/O.
    pub demo: bool,
    pub screen: Screen,
    /// `None` in demo mode or when opening the service failed (see `boot_error`).
    pub service: Option<Arc<AppService>>,
    /// Startup failure shown as a banner screen instead of the normal content.
    pub boot_error: Option<String>,
    /// Rune's waker, captured once in `AppSpec::setup`; worker threads call it to wake the loop.
    pub waker: Option<Waker>,
    /// Worker job channel; present only in live mode after `setup`.
    pub jobs: Option<Jobs>,
    pub snapshot: RecordingSnapshot,
    pub progress: Option<RecordingProgress>,
    pub defaults: RecordDefaults,
    pub monitors: Vec<MonitorRef>,
    pub selected_monitor: usize,
    pub microphones: Vec<AudioDevice>,
    pub library: Vec<Asset>,
    /// False until the first live library load completes (demo scenes start loaded).
    pub library_loaded: bool,
    /// True while an assets job is in flight; `library_dirty` queues one follow-up reload.
    pub library_busy: bool,
    pub library_dirty: bool,
    pub projects: Vec<Project>,
    pub library_root: String,
    pub data_root: String,
    /// Library search field (filters the loaded rows client-side).
    pub search: TextEdit,
    pub filter: KindFilter,
    /// Bumped by field handlers so derived views (filtered rows, button enabled state) rebuild.
    pub rev: u64,
    pub project_name: TextEdit,
    pub project_desc: TextEdit,
    /// File name of the last finalized recording or saved screenshot, shown on Home.
    pub last_saved: Option<String>,
    pub toasts: Vec<Toast>,
    /// Last frame clock seen by `poll` (seconds).
    pub now: f64,
    pub next_toast_id: u64,
    /// Counter that keeps synthetic demo asset ids/names unique within a session.
    pub demo_seq: u32,
    /// Settings saves are serialized: one job in flight, `defaults_dirty` coalesces follow-ups.
    pub defaults_busy: bool,
    pub defaults_dirty: bool,
    /// Open region picker (full-window overlay over Home); `None` when not picking a region.
    pub picker: Option<RegionPicker>,
    /// True while the live worker is freezing the selected monitor for the picker.
    pub region_pending: bool,
    /// Plan of the last recording started from the UI: feeds the panel's region summary and lets
    /// tests inspect exactly what was requested (monitor, region, audio).
    pub started_plan: Option<CapturePlan>,
    /// Open editor session (working EDL, preview, undo/redo, export state); `None` when closed.
    pub editor: Option<EditorSession>,
    /// Asset id of an `open_editor` job in flight (prevents double opens in live mode).
    pub editor_opening: Option<String>,
    /// Import preview waiting for Confirm/Cancel (live after `probe_bundle`, or the demo flow).
    pub import_flow: Option<ImportFlow>,
    /// True while a bundle export/probe job runs (disables the Projects bundle buttons).
    pub bundle_busy: bool,
}

impl AppState {
    /// Initial state for live, failed and demo boots.
    #[must_use]
    pub fn boot(boot: Boot) -> Self {
        match boot {
            Boot::Demo => demo::home(),
            Boot::Failed(message) => {
                let mut s = demo::blank();
                s.demo = false;
                s.boot_error = Some(message);
                s
            }
            Boot::Live(svc) => {
                let mut s = demo::blank();
                s.demo = false;
                s.library_root = svc.library_root().to_string_lossy().into_owned();
                s.data_root = svc.paths().root.to_string_lossy().into_owned();
                s.snapshot = svc.snapshot();
                s.service = Some(svc);
                s
            }
        }
    }

    // ----- Toasts ---------------------------------------------------------------------------

    /// Pushes a toast that expires [`TOAST_SECONDS`] after the last frame clock.
    pub fn push_toast(&mut self, level: ToastLevel, message: impl Into<String>) {
        if self.toasts.len() >= MAX_TOASTS {
            self.toasts.remove(0);
        }
        let id = self.next_toast_id;
        self.next_toast_id += 1;
        self.toasts.push(Toast {
            id,
            level,
            message: message.into(),
            expires_at: self.now + TOAST_SECONDS,
        });
    }

    /// Error toast plus an assertive screen-reader announcement.
    pub fn error_toast(&mut self, message: &str, tx: &mut Tx) {
        self.push_toast(ToastLevel::Error, message.to_string());
        tx.announce(message.to_string(), LiveRegion::Assertive);
    }

    /// Marks derived views dirty (search fields, project name enabling Create).
    pub fn bump(&mut self) {
        self.rev = self.rev.wrapping_add(1);
    }

    pub fn go(&mut self, screen: Screen) {
        self.screen = screen;
    }

    // ----- Derived view-model ---------------------------------------------------------------

    /// True while a recording session is active (Arming … Finalizing).
    pub fn recording_active(&self) -> bool {
        self.snapshot.state.is_active()
    }

    /// True when the last session failed (shown as an error card; capture stays available).
    pub fn recording_failed(&self) -> bool {
        self.snapshot.state == RecordingState::Failed
    }

    /// The monitor the Home screen targets.
    pub fn selected_monitor(&self) -> Option<&MonitorRef> {
        self.monitors
            .get(self.selected_monitor)
            .or_else(|| self.monitors.first())
    }

    /// Display string of the selected monitor (`Display 1 · 2560×1440`).
    pub fn monitor_value(&self) -> String {
        match self.selected_monitor() {
            Some(m) => {
                let index = self.monitors.iter().position(|x| x.id == m.id).unwrap_or(0);
                monitor_display(m, index)
            }
            None => "No monitor found".to_string(),
        }
    }

    /// Short monitor name for card copy (`Display 1`).
    pub fn monitor_short(&self) -> String {
        match self.selected_monitor() {
            Some(m) => {
                let index = self.monitors.iter().position(|x| x.id == m.id).unwrap_or(0);
                monitor_short_name(m, index)
            }
            None => "No monitor".to_string(),
        }
    }

    /// Microphone choices in cycle order: no audio, system default, then each device.
    pub fn mic_options(&self) -> Vec<(MicChoice, String)> {
        let mut options = vec![
            (MicChoice::None, "No audio".to_string()),
            (MicChoice::Default, "Default microphone".to_string()),
        ];
        for device in &self.microphones {
            options.push((MicChoice::Device(device.id.clone()), device.name.clone()));
        }
        options
    }

    /// Label of the currently selected microphone choice.
    pub fn mic_value(&self) -> String {
        let options = self.mic_options();
        options
            .iter()
            .find(|(choice, _)| *choice == self.defaults.mic)
            .or_else(|| options.get(1))
            .map(|(_, label)| label.clone())
            .unwrap_or_else(|| "Default microphone".to_string())
    }

    /// Short microphone copy for the Record card (`default mic`, `no audio`, device name).
    pub fn mic_short(&self) -> String {
        match &self.defaults.mic {
            MicChoice::None => "no audio".to_string(),
            MicChoice::Default => "default mic".to_string(),
            MicChoice::Device(id) => self
                .microphones
                .iter()
                .find(|d| &d.id == id)
                .map(|d| d.name.clone())
                .unwrap_or_else(|| "selected mic".to_string()),
        }
    }

    /// Audio summary of the Record card: the microphone plus system audio when it is on.
    pub fn audio_short(&self) -> String {
        let mic = self.mic_short();
        match (self.defaults.system_audio, mic.as_str()) {
            (true, "no audio") => "system audio".to_string(),
            (true, _) => format!("{mic} + system audio"),
            (false, _) => mic,
        }
    }

    /// Indices into `library` that pass the kind filter and the name search (newest first).
    pub fn filtered_indices(&self) -> Vec<usize> {
        let needle = self.search.text.trim().to_lowercase();
        self.library
            .iter()
            .enumerate()
            .filter(|(_, asset)| {
                let kind_ok = match self.filter {
                    KindFilter::All => true,
                    KindFilter::Recordings => asset.kind == AssetKind::Recording,
                    KindFilter::Screenshots => asset.kind == AssetKind::Screenshot,
                };
                let search_ok = needle.is_empty() || asset.name.to_lowercase().contains(&needle);
                kind_ok && search_ok
            })
            .map(|(index, _)| index)
            .collect()
    }

    // ----- Recording ------------------------------------------------------------------------

    /// Builds the capture plan for `monitor` (whole screen when `region` is `None`) from the
    /// current quick options: frame rate, quality, encoder, cursor, microphone and system audio.
    #[must_use]
    pub fn capture_plan(&self, monitor: MonitorRef, region: Option<Rect>) -> CapturePlan {
        let mut plan = CapturePlan::monitor(monitor);
        plan.fps = self.defaults.fps;
        plan.cursor = self.defaults.cursor;
        plan.quality = self.defaults.quality;
        plan.encoder = self.defaults.encoder;
        plan.region = region;
        plan.output_name = None;
        plan.audio = AudioPlan {
            mic: mic_plan(&self.defaults.mic),
            system: self.defaults.system_audio,
        };
        plan
    }

    /// Starts a recording of the selected monitor with the current quick options.
    pub fn start_recording(&mut self, tx: &mut Tx) {
        self.start_recording_in(None, tx);
    }

    /// Starts a recording of the selected monitor, or of `region` on `monitor` when given (the
    /// confirmed rectangle comes from the region picker, already even-sized by the caller).
    pub fn start_recording_in(&mut self, region: Option<(MonitorRef, Rect)>, tx: &mut Tx) {
        let target = match region {
            Some((monitor, rect)) => Some((monitor, Some(rect))),
            None => self.selected_monitor().cloned().map(|m| (m, None)),
        };
        let Some((monitor, rect)) = target else {
            self.error_toast("No monitor available to record", tx);
            return;
        };
        let plan = self.capture_plan(monitor, rect);
        self.started_plan = Some(plan.clone());
        if let Some(svc) = self.service.clone() {
            match svc.start_recording(plan, None) {
                Ok(_) => {
                    self.progress = None;
                    tx.announce("Recording started", LiveRegion::Polite);
                }
                Err(err) => self.error_toast(&short_error(&err), tx),
            }
            return;
        }
        if !self.demo {
            return;
        }
        self.demo_seq += 1;
        let with_mic = !matches!(self.defaults.mic, MicChoice::None);
        let name = demo::new_recording_asset(self.demo_seq, 30_000, with_mic).name;
        self.snapshot = RecordingSnapshot {
            state: RecordingState::Recording,
            session_id: Some(format!("demo-session-{}", self.demo_seq)),
            started_at_ms: Some(demo::DEMO_NOW_MS),
            elapsed_ms: 0,
            encoder: Some("h264_amf".to_string()),
            mic: with_mic,
            system_audio: self.defaults.system_audio,
            segments: 1,
            output_name: Some(name),
            last_error: None,
        };
        self.progress = Some(RecordingProgress {
            elapsed_ms: 0,
            fps: 0.0,
            drop_frames: 0,
            dup_frames: 0,
            total_size: 0,
            segment_index: 0,
        });
        tx.announce("Recording started", LiveRegion::Polite);
    }

    /// Pauses the active recording.
    pub fn pause(&mut self, tx: &mut Tx) {
        if let Some(svc) = self.service.clone() {
            match svc.pause_recording() {
                Ok(()) => tx.announce("Recording paused", LiveRegion::Polite),
                Err(err) => self.error_toast(&short_error(&err), tx),
            }
            return;
        }
        if self.demo && self.snapshot.state == RecordingState::Recording {
            self.snapshot.state = RecordingState::Paused;
            tx.announce("Recording paused", LiveRegion::Polite);
        }
    }

    /// Resumes a paused recording.
    pub fn resume(&mut self, tx: &mut Tx) {
        if let Some(svc) = self.service.clone() {
            match svc.resume_recording() {
                Ok(()) => tx.announce("Recording resumed", LiveRegion::Polite),
                Err(err) => self.error_toast(&short_error(&err), tx),
            }
            return;
        }
        if self.demo && self.snapshot.state == RecordingState::Paused {
            self.snapshot.state = RecordingState::Recording;
            tx.announce("Recording resumed", LiveRegion::Polite);
        }
    }

    /// Stops the recording; the service finalizes it and reports `RecordingFinalized`.
    pub fn stop(&mut self, tx: &mut Tx) {
        if let Some(svc) = self.service.clone() {
            match svc.stop_recording() {
                Ok(()) => tx.announce("Stopping recording", LiveRegion::Polite),
                Err(err) => self.error_toast(&short_error(&err), tx),
            }
            return;
        }
        if self.demo
            && matches!(
                self.snapshot.state,
                RecordingState::Recording | RecordingState::Paused
            )
        {
            let duration = if self.snapshot.elapsed_ms > 0 {
                self.snapshot.elapsed_ms as i64
            } else {
                30_000
            };
            let asset = demo::new_recording_asset(self.demo_seq, duration, self.snapshot.mic);
            let name = asset.name.clone();
            self.library.insert(0, asset);
            self.demo_idle();
            self.last_saved = Some(name.clone());
            let message = format!("Recording saved: {name}");
            self.push_toast(ToastLevel::Success, message.clone());
            tx.announce(message, LiveRegion::Polite);
        }
    }

    /// Cancels the recording, discarding its working files.
    pub fn cancel(&mut self, tx: &mut Tx) {
        if let Some(svc) = self.service.clone() {
            match svc.cancel_recording() {
                Ok(()) => tx.announce("Recording cancelled", LiveRegion::Polite),
                Err(err) => self.error_toast(&short_error(&err), tx),
            }
            return;
        }
        if self.demo && self.snapshot.state.is_active() {
            self.demo_idle();
            self.push_toast(ToastLevel::Info, "Recording cancelled");
            tx.announce("Recording cancelled", LiveRegion::Polite);
        }
    }

    fn demo_idle(&mut self) {
        self.snapshot = RecordingSnapshot::idle();
        self.progress = None;
    }

    /// Captures the selected monitor and saves a PNG (worker thread in live mode).
    pub fn take_screenshot(&mut self, tx: &mut Tx) {
        if self.service.is_some() {
            if !bridge::spawn_screenshot(self) {
                self.error_toast("Couldn't start the screenshot worker", tx);
            }
            return;
        }
        if !self.demo {
            return;
        }
        let Some(monitor) = self.selected_monitor().cloned() else {
            self.error_toast("No monitor available for the screenshot", tx);
            return;
        };
        self.demo_seq += 1;
        let asset = demo::new_screenshot_asset(self.demo_seq, monitor.width, monitor.height);
        let name = asset.name.clone();
        self.library.insert(0, asset);
        self.last_saved = Some(name);
        // Demo mode never touches the OS clipboard; the copy is simulated as successful.
        self.screenshot_saved_toast(true, tx);
    }

    // ----- Screenshot result ----------------------------------------------------------------

    /// Single combined toast and announcement once a screenshot has been saved (`copied` is the
    /// clipboard outcome, simulated as successful in demo mode). One toast instead of two keeps
    /// the stack quiet when several captures land in a row.
    pub fn screenshot_saved_toast(&mut self, copied: bool, tx: &mut Tx) {
        if copied {
            self.push_toast(
                ToastLevel::Success,
                "Screenshot saved · copied to clipboard",
            );
            tx.announce(
                "Screenshot saved and copied to clipboard",
                LiveRegion::Polite,
            );
        } else {
            let message = "Screenshot saved (clipboard copy failed)";
            self.push_toast(ToastLevel::Warning, message);
            tx.announce(message, LiveRegion::Polite);
        }
    }
}
