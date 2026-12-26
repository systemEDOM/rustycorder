//! Editor model and pure helpers: keep-list operations, crop/camera/audio presets, output
//! geometry, timeline mapping, export naming and the save-outcome type.
//!
//! Nothing here performs I/O or touches the service: the working session lives in
//! `editor_session.rs` (re-exported here), live jobs live in `jobs.rs`, results are applied in
//! `bridge.rs`/`editor_flow.rs` and demo mode mutates sessions directly. Keeping every rule
//! pure lets headless tests cover the edge cases without a window.

use rustycorder_app::{AppError, Edl, EdlSource, NormRect, TimeRange};

pub use crate::editor_session::{EditorSession, PreviewFrame, SaveState};

/// Maximum number of undo snapshots kept; the oldest is dropped beyond this.
pub const UNDO_CAP: usize = 30;
/// Debounce between the last scrub/edit and the preview frame job.
pub const PREVIEW_DEBOUNCE_MS: u64 = 120;
/// Margin (fraction of the frame) between a corner camera preset and the frame edge.
pub const CAMERA_MARGIN: f64 = 0.02;
/// Characters allowed in an exported asset name (mirrors the backend cap).
pub const MAX_ASSET_NAME_CHARS: usize = 200;
/// Suffix appended to the source name when no output name is typed.
pub const EDITED_SUFFIX: &str = " (edited)";
/// Horizontal inset (points) of the timeline's time axis from its element edges.
pub const TIMELINE_PAD: f32 = 12.0;

// ----- Crop presets -------------------------------------------------------------------------

/// Crop presets offered by the inspector (`None`, centre 80 %, centre 50 %).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum CropPreset {
    None,
    Center80,
    Center50,
}

impl CropPreset {
    /// All presets in display order.
    pub const ALL: [Self; 3] = [Self::None, Self::Center80, Self::Center50];

    #[must_use]
    pub fn key(self) -> &'static str {
        match self {
            Self::None => "ed-crop-none",
            Self::Center80 => "ed-crop-80",
            Self::Center50 => "ed-crop-50",
        }
    }

    #[must_use]
    pub fn label(self) -> &'static str {
        match self {
            Self::None => "None",
            Self::Center80 => "Center 80%",
            Self::Center50 => "Center 50%",
        }
    }

    /// Normalized crop rectangle (`None` = full frame).
    #[must_use]
    pub fn rect(self) -> Option<NormRect> {
        match self {
            Self::None => None,
            Self::Center80 => Some(NormRect {
                x: 0.1,
                y: 0.1,
                w: 0.8,
                h: 0.8,
            }),
            Self::Center50 => Some(NormRect {
                x: 0.25,
                y: 0.25,
                w: 0.5,
                h: 0.5,
            }),
        }
    }
}

/// Rectangles equal within float tolerance.
#[must_use]
pub fn rect_close(a: NormRect, b: NormRect) -> bool {
    (a.x - b.x).abs() < 1e-6
        && (a.y - b.y).abs() < 1e-6
        && (a.w - b.w).abs() < 1e-6
        && (a.h - b.h).abs() < 1e-6
}

/// True when `crop` is the given preset (a full-frame crop counts as `None`).
#[must_use]
pub fn crop_preset_matches(crop: Option<NormRect>, preset: CropPreset) -> bool {
    match (crop.filter(|rect| !rect.is_full()), preset.rect()) {
        (None, None) => true,
        (Some(a), Some(b)) => rect_close(a, b),
        _ => false,
    }
}

// ----- Camera presets -----------------------------------------------------------------------

/// Corner placement of the camera overlay.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum CameraCorner {
    TopLeft,
    TopRight,
    BottomLeft,
    BottomRight,
}

impl CameraCorner {
    /// All corners in display order.
    pub const ALL: [Self; 4] = [
        Self::TopLeft,
        Self::TopRight,
        Self::BottomLeft,
        Self::BottomRight,
    ];

    #[must_use]
    pub fn key(self) -> &'static str {
        match self {
            Self::TopLeft => "ed-cam-tl",
            Self::TopRight => "ed-cam-tr",
            Self::BottomLeft => "ed-cam-bl",
            Self::BottomRight => "ed-cam-br",
        }
    }

    /// Compact segment label.
    #[must_use]
    pub fn short(self) -> &'static str {
        match self {
            Self::TopLeft => "TL",
            Self::TopRight => "TR",
            Self::BottomLeft => "BL",
            Self::BottomRight => "BR",
        }
    }

    /// Spoken label for the corner.
    #[must_use]
    pub fn label(self) -> &'static str {
        match self {
            Self::TopLeft => "Top left",
            Self::TopRight => "Top right",
            Self::BottomLeft => "Bottom left",
            Self::BottomRight => "Bottom right",
        }
    }

    #[must_use]
    pub fn is_left(self) -> bool {
        matches!(self, Self::TopLeft | Self::BottomLeft)
    }

    #[must_use]
    pub fn is_top(self) -> bool {
        matches!(self, Self::TopLeft | Self::TopRight)
    }

    /// Nearest corner of a normalized rectangle (the rectangle's centre decides each axis).
    #[must_use]
    pub fn from_rect(rect: NormRect) -> Self {
        let left = rect.x + rect.w / 2.0 < 0.5;
        let top = rect.y + rect.h / 2.0 < 0.5;
        match (top, left) {
            (true, true) => Self::TopLeft,
            (true, false) => Self::TopRight,
            (false, true) => Self::BottomLeft,
            (false, false) => Self::BottomRight,
        }
    }
}

/// Camera size presets as `(fraction of the output frame, key, visible label)`.
pub const CAMERA_SIZES: [(f64, &str, &str); 3] = [
    (0.15, "ed-cam-s", "S"),
    (0.25, "ed-cam-m", "M"),
    (0.35, "ed-cam-l", "L"),
];
/// Default camera size index (25 %).
pub const DEFAULT_CAMERA_SIZE_INDEX: usize = 1;

/// Size fraction of preset `index` (falls back to the default for unknown indexes).
#[must_use]
pub fn camera_size_value(index: usize) -> f64 {
    CAMERA_SIZES
        .get(index)
        .map(|(size, _, _)| *size)
        .unwrap_or(CAMERA_SIZES[DEFAULT_CAMERA_SIZE_INDEX].0)
}

/// Normalized rectangle of a camera overlay at `corner` with `size` (fraction of the frame),
/// keeping [`CAMERA_MARGIN`] to the two nearest edges. Always inside the frame and at least
/// 0.05 wide, so it passes EDL validation for any preset.
#[must_use]
pub fn corner_rect(corner: CameraCorner, size: f64) -> NormRect {
    let size = if size.is_finite() {
        size.clamp(0.05, 1.0 - 2.0 * CAMERA_MARGIN)
    } else {
        CAMERA_SIZES[DEFAULT_CAMERA_SIZE_INDEX].0
    };
    let x = if corner.is_left() {
        CAMERA_MARGIN
    } else {
        1.0 - CAMERA_MARGIN - size
    };
    let y = if corner.is_top() {
        CAMERA_MARGIN
    } else {
        1.0 - CAMERA_MARGIN - size
    };
    NormRect {
        x,
        y,
        w: size,
        h: size,
    }
}

/// Preset index matching `rect` within tolerance (nearest default when custom).
#[must_use]
pub fn camera_size_index(rect: NormRect) -> usize {
    CAMERA_SIZES
        .iter()
        .position(|(size, _, _)| (rect.w - size).abs() < 1e-6 && (rect.h - size).abs() < 1e-6)
        .unwrap_or(DEFAULT_CAMERA_SIZE_INDEX)
}

// ----- Audio levels -------------------------------------------------------------------------

/// Volume presets as `(key suffix, linear gain, visible label)`.
pub const AUDIO_LEVELS: [(&str, f64, &str); 5] = [
    ("100", 1.0, "100%"),
    ("75", 0.75, "75%"),
    ("50", 0.5, "50%"),
    ("25", 0.25, "25%"),
    ("0", 0.0, "Mute"),
];

/// True when `value` equals the preset gain within float tolerance.
#[must_use]
pub fn audio_level_matches(value: f64, gain: f64) -> bool {
    (value - gain).abs() < 1e-6
}

// ----- Keep-list operations -----------------------------------------------------------------

/// Whole clip: one keep interval covering `[0, duration_ms]`.
#[must_use]
pub fn full_keep(duration_ms: i64) -> Vec<TimeRange> {
    vec![TimeRange {
        in_ms: 0,
        out_ms: duration_ms.max(0),
    }]
}

/// Total kept duration of `keep` in milliseconds.
#[must_use]
pub fn kept_ms(keep: &[TimeRange]) -> i64 {
    keep.iter()
        .map(|range| range.out_ms.saturating_sub(range.in_ms).max(0))
        .sum()
}

/// True when `keep` is exactly the untouched full clip.
#[must_use]
pub fn keep_is_full(keep: &[TimeRange], duration_ms: i64) -> bool {
    keep.len() == 1 && keep[0].in_ms == 0 && keep[0].out_ms == duration_ms.max(0)
}

/// Splits the interval that strictly contains `at_ms` (`in < at < out`) into two touching
/// intervals. `None` when the playhead sits on a boundary, in a gap or outside every interval.
#[must_use]
pub fn split_at(keep: &[TimeRange], at_ms: i64) -> Option<Vec<TimeRange>> {
    let index = keep
        .iter()
        .position(|range| range.in_ms < at_ms && at_ms < range.out_ms)?;
    let range = keep[index];
    let mut next = Vec::with_capacity(keep.len() + 1);
    next.extend_from_slice(&keep[..index]);
    next.push(TimeRange {
        in_ms: range.in_ms,
        out_ms: at_ms,
    });
    next.push(TimeRange {
        in_ms: at_ms,
        out_ms: range.out_ms,
    });
    next.extend_from_slice(&keep[index + 1..]);
    Some(next)
}

/// Drops everything before `at_ms`: intervals ending at or before the playhead are removed and
/// an interval straddling it starts at the playhead. Disabled (`None`) when nothing is kept
/// before the playhead or nothing would remain.
#[must_use]
pub fn trim_start_at(keep: &[TimeRange], at_ms: i64) -> Option<Vec<TimeRange>> {
    if keep.first().is_none_or(|first| first.in_ms >= at_ms) {
        return None;
    }
    let mut next: Vec<TimeRange> = keep
        .iter()
        .filter(|range| range.out_ms > at_ms)
        .copied()
        .collect();
    let first = next.first_mut()?;
    if first.in_ms < at_ms {
        first.in_ms = at_ms;
    }
    Some(next)
}

/// Mirrors [`trim_start_at`]: drops everything after `at_ms` and an interval straddling the
/// playhead ends there. Disabled (`None`) when nothing is kept after the playhead.
#[must_use]
pub fn trim_end_at(keep: &[TimeRange], at_ms: i64) -> Option<Vec<TimeRange>> {
    if keep.last().is_none_or(|last| last.out_ms <= at_ms) {
        return None;
    }
    let mut next: Vec<TimeRange> = keep
        .iter()
        .filter(|range| range.in_ms < at_ms)
        .copied()
        .collect();
    let last = next.last_mut()?;
    if last.out_ms > at_ms {
        last.out_ms = at_ms;
    }
    Some(next)
}

/// Removes the interval containing the playhead (`in <= at < out`). Disabled (`None`) when the
/// playhead is outside every interval or when removing would leave nothing kept.
#[must_use]
pub fn remove_at(keep: &[TimeRange], at_ms: i64) -> Option<Vec<TimeRange>> {
    let index = keep
        .iter()
        .position(|range| range.in_ms <= at_ms && at_ms < range.out_ms)?;
    if keep.len() <= 1 {
        return None;
    }
    let mut next = keep.to_vec();
    next.remove(index);
    Some(next)
}

/// Resets the keep list to the whole clip. Disabled (`None`) when it already is the whole clip.
#[must_use]
pub fn reset_keep(keep: &[TimeRange], duration_ms: i64) -> Option<Vec<TimeRange>> {
    if keep_is_full(keep, duration_ms) {
        None
    } else {
        Some(full_keep(duration_ms))
    }
}

// ----- Output geometry and timeline mapping ------------------------------------------------

/// Mirrors FFmpeg's `trunc(iw*<factor>/2)*2` for a known source dimension (never below 2).
#[must_use]
pub fn even_scaled(size: u32, factor: f64) -> u32 {
    let scaled = (f64::from(size) * factor / 2.0).trunc() * 2.0;
    if scaled.is_finite() && scaled >= 2.0 {
        scaled as u32
    } else {
        2
    }
}

/// Output frame size after the crop preset (`crop` = `None` keeps the source size).
#[must_use]
pub fn output_dims(source: &EdlSource, crop: Option<NormRect>) -> (u32, u32) {
    match crop {
        Some(rect) if !rect.is_full() => (
            even_scaled(source.width, rect.w),
            even_scaled(source.height, rect.h),
        ),
        _ => (source.width, source.height),
    }
}

/// X coordinate (points from the timeline's left edge) of `ms` on a timeline of `width` points
/// spanning `[0, duration_ms]`; the axis is inset by [`TIMELINE_PAD`] on both sides.
#[must_use]
pub fn ms_to_timeline_x(ms: u64, width: f32, duration_ms: u64) -> f32 {
    if duration_ms == 0 || !width.is_finite() || width <= 2.0 * TIMELINE_PAD {
        return TIMELINE_PAD;
    }
    let fraction = ((ms as f64) / (duration_ms as f64)).clamp(0.0, 1.0) as f32;
    TIMELINE_PAD + fraction * (width - 2.0 * TIMELINE_PAD)
}

/// Playhead time in milliseconds under a pointer at `x` points on a timeline of `width`
/// points; clamped to `[0, duration_ms]`. Inverse of [`ms_to_timeline_x`].
#[must_use]
pub fn timeline_x_to_ms(x: f32, width: f32, duration_ms: u64) -> u64 {
    if duration_ms == 0 || !width.is_finite() || width <= 2.0 * TIMELINE_PAD {
        return 0;
    }
    let usable = width - 2.0 * TIMELINE_PAD;
    let fraction = if x.is_finite() {
        ((x - TIMELINE_PAD) / usable).clamp(0.0, 1.0)
    } else {
        0.0
    };
    ((f64::from(fraction)) * (duration_ms as f64)).round() as u64
}

// ----- Export naming and save outcomes ------------------------------------------------------

/// Output asset name: the trimmed custom name, or `<source> (edited)` within the backend cap.
#[must_use]
pub fn export_output_name(source_name: &str, custom: &str) -> String {
    let cap = |text: &str| -> String {
        let capped: String = text.chars().take(MAX_ASSET_NAME_CHARS).collect();
        capped.trim_end().to_string()
    };
    let custom = custom.trim();
    if !custom.is_empty() {
        return cap(custom);
    }
    let budget = MAX_ASSET_NAME_CHARS.saturating_sub(EDITED_SUFFIX.chars().count());
    let base: String = source_name.chars().take(budget).collect();
    cap(&format!("{base}{EDITED_SUFFIX}"))
}

/// Outcome of the edit-save step that precedes an export (or runs on leaving the editor).
#[derive(Clone, Debug, PartialEq)]
pub enum EditSave {
    /// No save was needed (nothing was dirty).
    NotNeeded,
    /// Saved: the revision moved to `revision` and `edl` is now the stored snapshot.
    Saved { revision: u64, edl: Box<Edl> },
    /// The stored edit moved on (stale `doc_revision`); the local edit stays unsaved.
    Conflict,
    /// Saving failed for another reason.
    Failed(String),
}

/// True when a service error is a stale-revision conflict.
///
/// `apps/desktop` may only depend on `rustycorder-app` (not `rustycorder-store`), so the
/// store's `RevisionConflict` variant is recognised through its `Display`/`Debug` text.
#[must_use]
pub fn is_revision_conflict(err: &AppError) -> bool {
    match err {
        AppError::Store(inner) => {
            inner.to_string().starts_with("edit revision conflict")
                || format!("{inner:?}").starts_with("RevisionConflict")
        }
        _ => false,
    }
}
