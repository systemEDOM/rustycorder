//! Non-destructive edit list (EDL v1), see `docs/data-formats.md` §3.
//!
//! The EDL is stored as JSON next to an asset and is the only thing the editor
//! mutates; source media is never rewritten. Rendering happens at export time.
//! All rectangles are normalized (0..1 of frame width/height); all times are
//! integer milliseconds. Validation/normalization is pure and exhaustively
//! tested.

use serde::{Deserialize, Serialize};

/// Only EDL version supported by this build.
pub const EDL_VERSION: u32 = 1;

/// A time range in milliseconds within the source recording.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct TimeRange {
    pub in_ms: i64,
    pub out_ms: i64,
}

impl TimeRange {
    /// Length in milliseconds. Callers validate positivity first.
    pub fn duration_ms(&self) -> i64 {
        self.out_ms.saturating_sub(self.in_ms)
    }
}

/// Normalized rectangle: `x`/`y`/`w`/`h` are fractions of frame width/height.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct NormRect {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
}

impl NormRect {
    /// The full frame: `(0,0,1,1)`.
    pub const fn full() -> Self {
        Self {
            x: 0.0,
            y: 0.0,
            w: 1.0,
            h: 1.0,
        }
    }

    /// True when the rectangle equals the full frame (within 1e-9).
    pub fn is_full(&self) -> bool {
        (self.x.abs() < 1e-9)
            && (self.y.abs() < 1e-9)
            && ((self.w - 1.0).abs() < 1e-9)
            && ((self.h - 1.0).abs() < 1e-9)
    }
}

/// Camera source metadata for an overlay track stored beside the recording.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CameraSource {
    /// File relative to the asset folder (e.g. `work/cam.mkv`). Never absolute.
    pub file: String,
    pub duration_ms: i64,
}

/// Facts about the source asset that rendering needs.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EdlSource {
    pub asset_id: String,
    pub duration_ms: i64,
    pub width: u32,
    pub height: u32,
    pub fps: f64,
    /// Audio sources present in the working file (`mic`, `system`).
    #[serde(default)]
    pub audio: Vec<String>,
    #[serde(default)]
    pub camera: Option<CameraSource>,
}

/// Overlay kinds supported by EDL v1. Only one camera overlay is allowed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OverlayKind {
    Camera,
}

/// A picture-in-picture overlay placed at a normalized rectangle.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Overlay {
    pub kind: OverlayKind,
    /// File relative to the asset folder; must stay inside it.
    pub file: String,
    pub rect: NormRect,
    #[serde(default = "default_true")]
    pub visible: bool,
}

fn default_true() -> bool {
    true
}

/// Linear volume multipliers per audio source (1.0 = unchanged).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Volume {
    #[serde(default = "default_volume")]
    pub mic: f64,
    #[serde(default = "default_volume")]
    pub system: f64,
}

fn default_volume() -> f64 {
    1.0
}

impl Default for Volume {
    fn default() -> Self {
        Self {
            mic: default_volume(),
            system: default_volume(),
        }
    }
}

/// Output preferences carried by the EDL (resolved by the export UI).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OutputPrefs {
    pub preset: String,
}

impl Default for OutputPrefs {
    fn default() -> Self {
        Self {
            preset: "mp4-high".to_string(),
        }
    }
}

/// Non-destructive edit list. Unknown fields are rejected (`deny_unknown_fields`)
/// and reported as corrupt instead of being silently ignored.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Edl {
    pub v: u32,
    pub source: EdlSource,
    pub keep: Vec<TimeRange>,
    #[serde(default)]
    pub crop: Option<NormRect>,
    #[serde(default)]
    pub overlays: Vec<Overlay>,
    #[serde(default)]
    pub volume: Volume,
    #[serde(default)]
    pub output: OutputPrefs,
}

/// Errors returned while validating or normalizing an EDL.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum EdlError {
    #[error("unsupported EDL version {0}; update RustyCorder to edit this asset")]
    UnsupportedVersion(u32),
    #[error("source metadata is invalid")]
    InvalidSource,
    #[error("the edit must keep at least one non-empty range")]
    EmptyKeep,
    #[error("keep range is empty or outside the source duration")]
    InvalidRange,
    #[error("crop or overlay rectangle is invalid")]
    InvalidRect,
    #[error("at most one overlay of each kind is supported")]
    TooManyOverlays,
    #[error("overlay file must be a relative path inside the asset folder")]
    UnsafeFile,
    #[error("volume must be between 0.0 and 2.0")]
    InvalidVolume,
    #[error("unknown audio source '{0}' (expected 'mic' or 'system')")]
    UnknownAudio(String),
    #[error("output preset must not be empty")]
    EmptyPreset,
}

const MIN_RECT: f64 = 0.05;

impl Edl {
    /// Default edit for a new recording: keep everything, no crop/overlays, full volume.
    pub fn default_for(source: EdlSource) -> Self {
        let keep = vec![TimeRange {
            in_ms: 0,
            out_ms: source.duration_ms,
        }];
        Self {
            v: EDL_VERSION,
            source,
            keep,
            crop: None,
            overlays: Vec::new(),
            volume: Volume::default(),
            output: OutputPrefs::default(),
        }
    }

    /// Total kept duration after normalization (sum of the keep ranges).
    pub fn kept_duration_ms(&self) -> i64 {
        self.keep.iter().map(TimeRange::duration_ms).sum()
    }

    /// Validates and normalizes the edit. Idempotent: normalizing twice gives
    /// the same value. Rules are documented in `docs/data-formats.md` §3.
    pub fn normalize(&self) -> Result<Edl, EdlError> {
        if self.v != EDL_VERSION {
            return Err(EdlError::UnsupportedVersion(self.v));
        }
        let src = &self.source;
        if src.duration_ms <= 0 || src.width == 0 || src.height == 0 || src.fps <= 0.0 {
            return Err(EdlError::InvalidSource);
        }
        for audio in &src.audio {
            if audio != "mic" && audio != "system" {
                return Err(EdlError::UnknownAudio(audio.clone()));
            }
        }
        if let Some(cam) = &src.camera
            && (cam.duration_ms <= 0 || !is_safe_rel_file(&cam.file))
        {
            return Err(EdlError::UnsafeFile);
        }

        // Keep ranges: bounds, sort, merge overlapping/touching.
        if self.keep.is_empty() {
            return Err(EdlError::EmptyKeep);
        }
        let mut keep: Vec<TimeRange> = Vec::with_capacity(self.keep.len());
        for range in &self.keep {
            if range.in_ms < 0 || range.in_ms >= range.out_ms || range.out_ms > src.duration_ms {
                return Err(EdlError::InvalidRange);
            }
            keep.push(*range);
        }
        keep.sort_by_key(|r| (r.in_ms, r.out_ms));
        let mut merged: Vec<TimeRange> = Vec::with_capacity(keep.len());
        for range in keep {
            match merged.last_mut() {
                Some(last) if range.in_ms <= last.out_ms => {
                    last.out_ms = last.out_ms.max(range.out_ms);
                }
                _ => merged.push(range),
            }
        }

        let crop = match self.crop {
            Some(rect) if rect.is_full() => None,
            Some(rect) => Some(normalize_rect(rect)?),
            None => None,
        };

        if self.overlays.len() > 1 {
            return Err(EdlError::TooManyOverlays);
        }
        let mut overlays = Vec::with_capacity(self.overlays.len());
        for overlay in &self.overlays {
            if !is_safe_rel_file(&overlay.file) {
                return Err(EdlError::UnsafeFile);
            }
            overlays.push(Overlay {
                kind: overlay.kind,
                file: overlay.file.clone(),
                rect: normalize_rect(overlay.rect)?,
                visible: overlay.visible,
            });
        }

        if !(0.0..=2.0).contains(&self.volume.mic) || !(0.0..=2.0).contains(&self.volume.system) {
            return Err(EdlError::InvalidVolume);
        }
        let preset = self.output.preset.trim().to_string();
        if preset.is_empty() {
            return Err(EdlError::EmptyPreset);
        }

        Ok(Edl {
            v: EDL_VERSION,
            source: src.clone(),
            keep: merged,
            crop,
            overlays,
            volume: self.volume,
            output: OutputPrefs { preset },
        })
    }
}

fn normalize_rect(rect: NormRect) -> Result<NormRect, EdlError> {
    if !rect.x.is_finite() || !rect.y.is_finite() || !rect.w.is_finite() || !rect.h.is_finite() {
        return Err(EdlError::InvalidRect);
    }
    if rect.w < MIN_RECT || rect.h < MIN_RECT {
        return Err(EdlError::InvalidRect);
    }
    let w = rect.w.clamp(MIN_RECT, 1.0);
    let h = rect.h.clamp(MIN_RECT, 1.0);
    let x = rect.x.clamp(0.0, 1.0 - w);
    let y = rect.y.clamp(0.0, 1.0 - h);
    Ok(NormRect { x, y, w, h })
}

/// Relative path inside the asset folder only: no absolute/UNC paths, no drive
/// or ADS separators (`:`), no parent traversal (`..`), no backslashes.
fn is_safe_rel_file(file: &str) -> bool {
    if file.is_empty() || file.len() > 240 || file.starts_with('/') || file.contains('\\') {
        return false;
    }
    if file.contains(':') || file.contains('\0') {
        return false;
    }
    file.split('/')
        .all(|seg| !seg.is_empty() && seg != "." && seg != "..")
}
