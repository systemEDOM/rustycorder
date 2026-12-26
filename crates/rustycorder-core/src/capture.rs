//! Capture planning types shared by the UI, the app service and the media layer.
//!
//! All geometry below the UI is in **physical pixels**. A monitor carries its
//! virtual-desktop origin (which may be negative); a `region` is always
//! monitor-local physical pixels.

use serde::{Deserialize, Serialize};

/// Physical pixel rectangle. `x`/`y` are signed (virtual desktops can start at
/// negative coordinates); `w`/`h` are unsigned so empty sizes are impossible.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Rect {
    pub x: i32,
    pub y: i32,
    pub w: u32,
    pub h: u32,
}

impl Rect {
    /// Builds a rectangle; callers validate bounds where relevant.
    pub const fn new(x: i32, y: i32, w: u32, h: u32) -> Self {
        Self { x, y, w, h }
    }
}

/// A display output as reported by the capture layer.
///
/// `display_index` is the 0-based `EnumDisplayMonitors` order that FFmpeg's
/// `gfxcapture=monitor_idx=` uses (works on every GPU in hybrid laptops).
/// `dxgi_adapter`/`dxgi_output` identify the DXGI output for the `ddagrab`
/// fallback (only adapter 0's outputs are reachable there).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MonitorRef {
    /// Device name from the OS (`\\.\DISPLAY1`).
    pub id: String,
    /// 0-based EnumDisplayMonitors order (`gfxcapture=monitor_idx=N`).
    #[serde(default)]
    pub display_index: u32,
    /// DXGI adapter index (ddagrab fallback).
    #[serde(default)]
    pub dxgi_adapter: u32,
    /// DXGI output index within the adapter (ddagrab fallback).
    #[serde(default)]
    pub dxgi_output: u32,
    /// Human-friendly name for the UI (falls back to `id` when unknown).
    pub name: String,
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
    pub primary: bool,
}

/// Audio sources for a recording. `None` means "no microphone".
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct AudioPlan {
    /// Opaque device id (WASAPI endpoint id); `None` = no microphone.
    pub mic: Option<String>,
    /// Record system audio via WASAPI loopback of the default render device (M3).
    #[serde(default)]
    pub system: bool,
}

/// Webcam plan (M3). Kept in the model now so plans stay forward-compatible.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CameraPlan {
    pub device_id: String,
    pub width: u32,
    pub height: u32,
    pub fps: u32,
}

/// Which encoder the user prefers. `Auto` walks the probed hardware ladder.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EncoderPreference {
    Auto,
    Nvenc,
    Amf,
    Qsv,
    Mf,
    X264,
}

/// Quality preset bucket; the media layer maps it to encoder options.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Quality {
    High,
    Balanced,
    Small,
}

impl Quality {
    /// Canonical file-name independent label.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::High => "high",
            Self::Balanced => "balanced",
            Self::Small => "small",
        }
    }
}

/// Errors returned when validating a capture plan before starting a recording.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum PlanError {
    #[error("monitor dimensions must be non-zero")]
    InvalidMonitor,
    #[error("fps must be between 10 and 120")]
    InvalidFps,
    #[error("region must be at least 2x2 px and even-sized")]
    RegionNotEven,
    #[error("region lies outside the monitor")]
    RegionOutOfBounds,
    #[error("camera settings are invalid")]
    InvalidCamera,
    #[error("microphone device id is empty")]
    EmptyMicId,
}

/// A validated intent to record. OS- and UI-agnostic.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CapturePlan {
    pub monitor: MonitorRef,
    /// Monitor-local physical pixels; `None` = the whole monitor.
    #[serde(default)]
    pub region: Option<Rect>,
    pub fps: u32,
    #[serde(default = "default_true")]
    pub cursor: bool,
    #[serde(default)]
    pub audio: AudioPlan,
    #[serde(default)]
    pub camera: Option<CameraPlan>,
    #[serde(default = "default_encoder")]
    pub encoder: EncoderPreference,
    #[serde(default = "default_quality")]
    pub quality: Quality,
    /// Optional user-facing title used for the library asset name.
    #[serde(default)]
    pub output_name: Option<String>,
}

fn default_true() -> bool {
    true
}

fn default_encoder() -> EncoderPreference {
    EncoderPreference::Auto
}

fn default_quality() -> Quality {
    Quality::Balanced
}

impl CapturePlan {
    /// Plan for the whole monitor at 30 fps with no audio, chosen automatically.
    pub fn monitor(monitor: MonitorRef) -> Self {
        Self {
            monitor,
            region: None,
            fps: 30,
            cursor: true,
            audio: AudioPlan::default(),
            camera: None,
            encoder: EncoderPreference::Auto,
            quality: Quality::Balanced,
            output_name: None,
        }
    }

    /// Validates the plan; all errors are returned as values.
    pub fn validate(&self) -> Result<(), PlanError> {
        if self.monitor.width == 0 || self.monitor.height == 0 {
            return Err(PlanError::InvalidMonitor);
        }
        if !(10..=120).contains(&self.fps) {
            return Err(PlanError::InvalidFps);
        }
        if let Some(mic) = &self.audio.mic
            && mic.trim().is_empty()
        {
            return Err(PlanError::EmptyMicId);
        }
        if let Some(region) = self.region {
            if region.w < 2 || region.h < 2 || region.w % 2 != 0 || region.h % 2 != 0 {
                return Err(PlanError::RegionNotEven);
            }
            if region.x < 0 || region.y < 0 {
                return Err(PlanError::RegionOutOfBounds);
            }
            let right = i64::from(region.x) + i64::from(region.w);
            let bottom = i64::from(region.y) + i64::from(region.h);
            if right > i64::from(self.monitor.width) || bottom > i64::from(self.monitor.height) {
                return Err(PlanError::RegionOutOfBounds);
            }
        }
        if let Some(cam) = &self.camera {
            let ok = cam.width >= 160
                && cam.height >= 120
                && cam.width % 2 == 0
                && cam.height % 2 == 0
                && (1..=120).contains(&cam.fps)
                && !cam.device_id.trim().is_empty();
            if !ok {
                return Err(PlanError::InvalidCamera);
            }
        }
        Ok(())
    }

    /// Returns the effective capture rectangle in monitor-local pixels.
    pub fn effective_region(&self) -> Rect {
        self.region.unwrap_or(Rect {
            x: 0,
            y: 0,
            w: self.monitor.width,
            h: self.monitor.height,
        })
    }
}

/// Clamps `region` to `monitor` bounds and shrinks odd dimensions to even ones.
///
/// Returns `None` when nothing at least 2x2 px remains inside the monitor.
pub fn clamp_even_region(monitor: &MonitorRef, region: Rect) -> Option<Rect> {
    if monitor.width < 2 || monitor.height < 2 {
        return None;
    }
    let max_w = i64::from(monitor.width);
    let max_h = i64::from(monitor.height);
    let x = i64::from(region.x).clamp(0, max_w - 2);
    let y = i64::from(region.y).clamp(0, max_h - 2);
    let right = (i64::from(region.x) + i64::from(region.w)).clamp(x + 2, max_w);
    let bottom = (i64::from(region.y) + i64::from(region.h)).clamp(y + 2, max_h);
    let w = ((right - x) as u64 & !1).max(2);
    let h = ((bottom - y) as u64 & !1).max(2);
    Some(Rect {
        x: x as i32,
        y: y as i32,
        w: w.min(u64::from(u32::MAX)) as u32,
        h: h.min(u64::from(u32::MAX)) as u32,
    })
}
