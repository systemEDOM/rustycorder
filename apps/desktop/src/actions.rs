//! Quick options, library and project handlers split out of `state.rs` to keep files small.
//!
//! Same rules as `state.rs`: no blocking I/O on the UI thread; live work goes through the
//! worker spawners in `bridge.rs`, demo mode only mutates state.

use rune::{LiveRegion, TextEdit, Tx};
use rustycorder_app::{
    AppError, EncoderPreference, MicChoice, MonitorRef, Project, Quality, ToastLevel,
};

use crate::bridge;
use crate::demo;
use crate::state::{AppState, KindFilter};

impl AppState {
    // ----- Quick options and settings -------------------------------------------------------

    /// Cycles the target monitor (single monitor: no-op).
    pub fn cycle_monitor(&mut self) {
        if self.monitors.len() > 1 {
            self.selected_monitor = (self.selected_monitor + 1) % self.monitors.len();
        }
    }

    /// Cycles `No audio` -> `Default microphone` -> each device, and saves the default.
    pub fn cycle_mic(&mut self, tx: &mut Tx) {
        let options = self.mic_options();
        if options.is_empty() {
            return;
        }
        let current = options
            .iter()
            .position(|(choice, _)| *choice == self.defaults.mic)
            .unwrap_or(1);
        let next = (current + 1) % options.len();
        self.defaults.mic = options[next].0.clone();
        self.save_defaults(tx);
    }

    pub fn set_fps(&mut self, fps: u32, tx: &mut Tx) {
        if self.defaults.fps != fps {
            self.defaults.fps = fps;
            self.save_defaults(tx);
        }
    }

    pub fn set_quality(&mut self, quality: Quality, tx: &mut Tx) {
        if self.defaults.quality != quality {
            self.defaults.quality = quality;
            self.save_defaults(tx);
        }
    }

    pub fn set_encoder(&mut self, encoder: EncoderPreference, tx: &mut Tx) {
        if self.defaults.encoder != encoder {
            self.defaults.encoder = encoder;
            self.save_defaults(tx);
        }
    }

    pub fn set_cursor(&mut self, on: bool, tx: &mut Tx) {
        if self.defaults.cursor != on {
            self.defaults.cursor = on;
            self.save_defaults(tx);
        }
    }

    /// Toggles recording of system audio (WASAPI loopback of the default output) and saves the
    /// default. The next plan built by `capture_plan` carries the new flag.
    pub fn set_system_audio(&mut self, on: bool, tx: &mut Tx) {
        if self.defaults.system_audio != on {
            self.defaults.system_audio = on;
            self.save_defaults(tx);
        }
    }

    /// Persists the record defaults in live mode (coalesced worker job); demo keeps them local.
    fn save_defaults(&mut self, tx: &mut Tx) {
        if self.service.is_none() {
            return;
        }
        if !bridge::spawn_defaults_save(self) {
            self.push_toast(
                ToastLevel::Warning,
                "Couldn't save recording defaults".to_string(),
            );
            tx.announce("Couldn't save recording defaults", LiveRegion::Assertive);
        }
    }

    // ----- Library --------------------------------------------------------------------------

    /// Sets the kind filter of the Library toolbar.
    pub fn set_filter(&mut self, filter: KindFilter) {
        self.filter = filter;
        self.bump();
    }

    /// Clears the search field.
    pub fn clear_search(&mut self) {
        self.search = TextEdit::new("");
        self.bump();
    }

    /// Resets the kind filter and the search field.
    pub fn clear_filters(&mut self) {
        self.filter = KindFilter::All;
        self.search = TextEdit::new("");
        self.bump();
    }

    /// Reloads the library from the service (worker job), or re-renders in demo mode.
    pub fn refresh_library(&mut self) {
        if self.service.is_some() {
            bridge::refresh_assets(self);
        } else {
            self.bump();
        }
    }

    /// Soft-deletes an asset (to trash) via a worker job; demo removes it locally.
    pub fn delete_asset(&mut self, id: String, tx: &mut Tx) {
        if self.service.is_some() {
            if !bridge::spawn_delete_asset(self, id) {
                self.error_toast("Couldn't start the delete worker", tx);
            }
            return;
        }
        if !self.demo {
            return;
        }
        let before = self.library.len();
        self.library.retain(|asset| asset.id != id);
        if self.library.len() != before {
            self.push_toast(ToastLevel::Success, "Moved to trash");
            tx.announce("Moved to trash", LiveRegion::Polite);
        }
    }

    /// Reveals an asset in Explorer (live worker job; alpha) or explains demo mode.
    pub fn reveal_asset(&mut self, id: String, tx: &mut Tx) {
        if self.service.is_some() {
            if !bridge::spawn_reveal(self, id) {
                self.error_toast("Couldn't start the reveal worker", tx);
            }
            return;
        }
        if self.demo {
            self.push_toast(
                ToastLevel::Info,
                "Demo mode: captures are synthetic, nothing to show on disk",
            );
            tx.announce("Demo mode: nothing to show on disk", LiveRegion::Polite);
        }
    }

    // ----- Projects -------------------------------------------------------------------------

    /// Creates a project from the create row (name required, description optional).
    pub fn create_project(&mut self, tx: &mut Tx) {
        let name = self.project_name.text.trim().to_string();
        if name.is_empty() {
            return;
        }
        let description = self.project_desc.text.trim().to_string();
        if self.service.is_some() {
            if !bridge::spawn_create_project(self, name, description) {
                self.error_toast("Couldn't start the project worker", tx);
            }
            return;
        }
        if !self.demo {
            return;
        }
        self.demo_seq += 1;
        let now = demo::DEMO_NOW_MS + i64::from(self.demo_seq);
        self.projects.push(Project {
            id: format!("demo-proj-new-{}", self.demo_seq),
            name: name.clone(),
            description,
            created_at_ms: now,
            updated_at_ms: now,
            deleted_at_ms: None,
        });
        self.project_name = TextEdit::new("");
        self.project_desc = TextEdit::new("");
        let message = format!("Project created: {name}");
        self.push_toast(ToastLevel::Success, message.clone());
        tx.announce(message, LiveRegion::Polite);
    }

    /// Soft-deletes a project; its captures return to Quick captures.
    pub fn delete_project(&mut self, id: String, tx: &mut Tx) {
        if self.service.is_some() {
            if !bridge::spawn_delete_project(self, id) {
                self.error_toast("Couldn't start the project worker", tx);
            }
            return;
        }
        if !self.demo {
            return;
        }
        self.projects.retain(|project| project.id != id);
        for asset in &mut self.library {
            if asset.project_id.as_deref() == Some(id.as_str()) {
                asset.project_id = None;
            }
        }
        let message = "Project deleted; its captures returned to Quick captures";
        self.push_toast(ToastLevel::Success, message);
        tx.announce(message, LiveRegion::Polite);
    }
}

/// Maps the UI microphone choice onto the capture plan (`default` = system default endpoint).
#[must_use]
pub fn mic_plan(choice: &MicChoice) -> Option<String> {
    match choice {
        MicChoice::None => None,
        MicChoice::Default => Some("default".to_string()),
        MicChoice::Device(id) => Some(id.clone()),
    }
}

/// Display label of a monitor from live or synthetic data.
#[must_use]
pub fn monitor_display(monitor: &MonitorRef, index: usize) -> String {
    format!(
        "{} · {}×{}",
        monitor_short_name(monitor, index),
        monitor.width,
        monitor.height
    )
}

/// Short monitor name: the friendly OS name, or `Display N` when the capture layer only knows
/// the device path (`\\.\DISPLAY1`).
#[must_use]
pub fn monitor_short_name(monitor: &MonitorRef, index: usize) -> String {
    let name = monitor.name.trim();
    if name.is_empty() || name.starts_with("\\\\.\\") {
        format!("Display {}", index + 1)
    } else {
        name.to_string()
    }
}

/// Human label for a quality bucket.
#[must_use]
pub fn quality_label(quality: Quality) -> &'static str {
    match quality {
        Quality::High => "High",
        Quality::Balanced => "Balanced",
        Quality::Small => "Small",
    }
}

/// Short display name of an encoder preference (`Auto`, `NVENC`, `AMF`, `QSV`, `MF`, `x264`).
#[must_use]
pub fn encoder_label(encoder: EncoderPreference) -> &'static str {
    match encoder {
        EncoderPreference::Auto => "Auto",
        EncoderPreference::Nvenc => "NVENC",
        EncoderPreference::Amf => "AMF",
        EncoderPreference::Qsv => "QSV",
        EncoderPreference::Mf => "MF",
        EncoderPreference::X264 => "x264",
    }
}

/// Short user-facing message for service errors.
#[must_use]
pub fn short_error(err: &AppError) -> String {
    match err {
        AppError::RecordingActive => "A recording is already running".to_string(),
        AppError::NoRecording => "No recording is running".to_string(),
        AppError::NoEncoder(_) => "No working encoder found. Check FFmpeg in Settings.".to_string(),
        other => other.to_string(),
    }
}
