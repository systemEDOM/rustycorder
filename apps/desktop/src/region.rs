//! Freeze-first region picker: picker state, pure pixel geometry and local transitions.
//!
//! The frozen frame is shown fit-to-window; pointer positions travel in element points and are
//! mapped onto image pixels, which for a real capture are monitor-local physical pixels at 1:1
//! (`capture_monitor` returns the monitor at its physical size). Everything that touches the
//! service or the screen runs on worker threads in [`crate::bridge`]; this module only mutates
//! state, so demo mode, scenes and headless tests exercise the exact live transitions.

use rune::{LiveRegion, Phase, Pixels, Tx};
use rustycorder_app::{MonitorRef, Rect, ScreenImage, ToastLevel};

use crate::bridge;
use crate::demo;
use crate::state::{AppState, Screen};

/// What the picker does with the confirmed rectangle.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum RegionIntent {
    /// Crop the frozen frame and save it as a screenshot.
    Screenshot,
    /// Start a recording whose region is the confirmed rectangle.
    Record,
}

/// Smallest selection kept on pointer release: a drag whose pixel rect is below this in either
/// axis counts as "no selection" (and clears any previous one).
pub const MIN_RELEASE_PX: u32 = 4;
/// Smallest region any capture accepts.
pub const MIN_REGION_PX: u32 = 2;

/// A finite, strictly positive length in points (NaN and infinities are not usable sizes).
fn is_usable(v: f32) -> bool {
    v.is_finite() && v > 0.0
}

/// Fits an image of `img_w × img_h` pixels inside an `avail_w × avail_h` box of points while
/// preserving its aspect ratio (letterbox or pillarbox). Returns the drawn size in points.
#[must_use]
pub fn fit_size(img_w: u32, img_h: u32, avail_w: f32, avail_h: f32) -> (f32, f32) {
    if img_w == 0 || img_h == 0 || !is_usable(avail_w) || !is_usable(avail_h) {
        return (0.0, 0.0);
    }
    let scale = (avail_w / img_w as f32).min(avail_h / img_h as f32);
    (img_w as f32 * scale, img_h as f32 * scale)
}

/// Continuous image-pixel position under a pointer at `(x, y)` in element points, given an
/// image element of `(elem_w, elem_h)` points that shows the whole frame. Out-of-bounds and
/// non-finite coordinates clamp to the image edges, so a drag that leaves the picture still
/// ends on the nearest edge.
#[must_use]
pub fn pointer_to_image(
    img_w: u32,
    img_h: u32,
    elem_w: f32,
    elem_h: f32,
    x: f32,
    y: f32,
) -> (f32, f32) {
    if img_w == 0 || img_h == 0 || !is_usable(elem_w) || !is_usable(elem_h) {
        return (0.0, 0.0);
    }
    let max_x = img_w as f32;
    let max_y = img_h as f32;
    let px = if x.is_finite() {
        (x / elem_w * max_x).clamp(0.0, max_x)
    } else {
        0.0
    };
    let py = if y.is_finite() {
        (y / elem_h * max_y).clamp(0.0, max_y)
    } else {
        0.0
    };
    (px, py)
}

/// Integer pixel rect spanned by a drag between two image-space points. The result is clamped
/// to the image and normalized, so dragging in any of the four directions yields the same rect.
#[must_use]
pub fn rect_from_drag(img_w: u32, img_h: u32, a: (f32, f32), b: (f32, f32)) -> Rect {
    let max_x = img_w as f32;
    let max_y = img_h as f32;
    let edge = |v: f32, max: f32| -> i32 {
        if v.is_finite() {
            v.max(0.0).min(max).round() as i32
        } else {
            0
        }
    };
    let x0 = edge(a.0.min(b.0), max_x);
    let x1 = edge(a.0.max(b.0), max_x);
    let y0 = edge(a.1.min(b.1), max_y);
    let y1 = edge(a.1.max(b.1), max_y);
    Rect::new(x0, y0, (x1 - x0).max(0) as u32, (y1 - y0).max(0) as u32)
}

/// Selection committed when the pointer is released, or `None` when either side is smaller than
/// [`MIN_RELEASE_PX`] (a click or an accidental twitch counts as no selection).
#[must_use]
pub fn released_selection(
    img_w: u32,
    img_h: u32,
    anchor: (f32, f32),
    current: (f32, f32),
) -> Option<Rect> {
    let rect = rect_from_drag(img_w, img_h, anchor, current);
    (rect.w >= MIN_RELEASE_PX && rect.h >= MIN_RELEASE_PX).then_some(rect)
}

/// Rounds odd dimensions down to even (encoders reject odd sizes); `None` when the result would
/// be smaller than [`MIN_REGION_PX`].
#[must_use]
pub fn even_region(rect: Rect) -> Option<Rect> {
    let w = rect.w & !1;
    let h = rect.h & !1;
    (w >= MIN_REGION_PX && h >= MIN_REGION_PX).then_some(Rect::new(rect.x, rect.y, w, h))
}

/// The rect a confirm of `intent` captures from an `img_w × img_h` frame: screenshots keep the
/// exact pixels (≥ 2×2); recordings need even dimensions (rounded down) and at least 2×2.
/// Anything outside the frame or smaller than 2×2 is rejected (`None`).
#[must_use]
pub fn confirm_rect(selection: Rect, intent: RegionIntent, img_w: u32, img_h: u32) -> Option<Rect> {
    if selection.x < 0
        || selection.y < 0
        || selection.w < MIN_REGION_PX
        || selection.h < MIN_REGION_PX
    {
        return None;
    }
    let right = i64::from(selection.x) + i64::from(selection.w);
    let bottom = i64::from(selection.y) + i64::from(selection.h);
    if right > i64::from(img_w) || bottom > i64::from(img_h) {
        return None;
    }
    match intent {
        RegionIntent::Screenshot => Some(selection),
        RegionIntent::Record => even_region(selection),
    }
}

/// State of the open region picker: where the frozen frame came from, its display handle, the
/// drag in progress and the committed selection.
pub struct RegionPicker {
    /// Monitor the frozen frame was captured from (region recording targets it).
    pub monitor: MonitorRef,
    pub intent: RegionIntent,
    /// Frozen frame size in image pixels (= monitor-local physical pixels at 1:1).
    pub width: u32,
    pub height: u32,
    /// Display handle of the frozen frame, shared with the view (cheap to clone).
    pub pixels: Pixels,
    /// Committed or in-progress selection in image pixels.
    pub selection: Option<Rect>,
    /// Drag anchor in image pixels while the pointer is down.
    pub anchor: Option<(f32, f32)>,
    /// Selection to restore if the drag is cancelled mid-gesture.
    pub before_drag: Option<Rect>,
}

impl RegionPicker {
    /// Builds the picker around a frozen frame (`rgba` moves into the display handle).
    #[must_use]
    pub fn new(monitor: MonitorRef, intent: RegionIntent, image: ScreenImage) -> Self {
        Self {
            monitor,
            intent,
            width: image.width,
            height: image.height,
            pixels: Pixels::from_rgba(image.width, image.height, image.rgba),
            selection: None,
            anchor: None,
            before_drag: None,
        }
    }

    /// Rect that confirming would capture (`None` while the selection is missing or invalid).
    #[must_use]
    pub fn confirm_rect(&self) -> Option<Rect> {
        confirm_rect(self.selection?, self.intent, self.width, self.height)
    }

    /// Rect highlighted in the picker. Recordings snap to the even dimensions that will actually
    /// be captured, so the overlay and its `W × H px` label show exactly what gets recorded.
    #[must_use]
    pub fn display_rect(&self) -> Option<Rect> {
        let selection = self.selection?;
        if selection.w == 0 || selection.h == 0 {
            return None;
        }
        match self.intent {
            RegionIntent::Screenshot => Some(selection),
            RegionIntent::Record => even_region(selection).or(Some(selection)),
        }
    }
}

impl AppState {
    // ----- Region picker --------------------------------------------------------------------

    /// Opens the region picker for `intent`: live mode freezes the selected monitor on a worker
    /// thread (`capture_monitor`), demo mode synthesizes the frozen frame in-process.
    pub fn begin_region_capture(&mut self, intent: RegionIntent, tx: &mut Tx) {
        if self.picker.is_some() || self.region_pending {
            return;
        }
        let Some(monitor) = self.selected_monitor().cloned() else {
            self.error_toast("No monitor available to capture a region", tx);
            return;
        };
        if self.service.is_some() {
            if bridge::spawn_region_frame(self, monitor, intent) {
                self.region_pending = true;
            } else {
                self.error_toast("Couldn't start the region capture worker", tx);
            }
            return;
        }
        if !self.demo {
            return;
        }
        let image = demo::picker_image();
        self.picker = Some(RegionPicker::new(monitor, intent, image));
    }

    /// Applies a frozen frame captured by the worker thread and opens the picker on it.
    pub fn open_region_picker(
        &mut self,
        image: ScreenImage,
        monitor: MonitorRef,
        intent: RegionIntent,
    ) {
        self.region_pending = false;
        self.picker = Some(RegionPicker::new(monitor, intent, image));
    }

    /// The worker could not freeze the monitor: report it and stay on the current screen.
    pub fn region_picker_failed(&mut self, reason: &str, tx: &mut Tx) {
        self.region_pending = false;
        let message = format!("Region capture failed: {reason}");
        self.push_toast(ToastLevel::Error, message.clone());
        tx.announce(message, LiveRegion::Assertive);
    }

    /// Esc / Cancel: closes the picker and returns to Home without capturing anything.
    pub fn cancel_region_picker(&mut self, tx: &mut Tx) {
        if self.picker.take().is_some() {
            self.screen = Screen::Home;
            self.region_pending = false;
            tx.announce("Region selection cancelled", LiveRegion::Polite);
        }
    }

    /// Confirm / Enter: captures the selected region as a screenshot or starts recording it.
    /// Without a valid selection this does nothing (the Confirm button is disabled too).
    pub fn confirm_region_picker(&mut self, tx: &mut Tx) {
        let Some(rect) = self.picker.as_ref().and_then(RegionPicker::confirm_rect) else {
            return;
        };
        let Some(picker) = self.picker.take() else {
            return;
        };
        self.screen = Screen::Home;
        match picker.intent {
            RegionIntent::Screenshot => self.capture_region_screenshot(picker, rect, tx),
            RegionIntent::Record => self.start_recording_in(Some((picker.monitor, rect)), tx),
        }
    }

    /// Pointer drag on the frozen image (`El::on_drag`): Down anchors, Move previews, Up commits
    /// (a release smaller than [`MIN_RELEASE_PX`] clears the selection; a cancelled gesture
    /// restores the selection from before the press).
    pub fn picker_drag(
        &mut self,
        phase: Phase,
        x: f32,
        y: f32,
        elem_w: f32,
        elem_h: f32,
        cancelled: bool,
    ) {
        let Some(p) = self.picker.as_mut() else {
            return;
        };
        let current = pointer_to_image(p.width, p.height, elem_w, elem_h, x, y);
        match phase {
            Phase::Down => {
                p.before_drag = p.selection;
                p.anchor = Some(current);
                p.selection = Some(rect_from_drag(p.width, p.height, current, current));
            }
            Phase::Move => {
                let anchor = p.anchor.unwrap_or(current);
                p.selection = Some(rect_from_drag(p.width, p.height, anchor, current));
            }
            Phase::Up => {
                if let Some(anchor) = p.anchor.take() {
                    if cancelled {
                        p.selection = p.before_drag.take();
                    } else {
                        p.before_drag = None;
                        p.selection = released_selection(p.width, p.height, anchor, current);
                    }
                }
            }
        }
    }

    /// Region screenshot: crop the frozen frame, then save and copy it.
    fn capture_region_screenshot(&mut self, picker: RegionPicker, rect: Rect, tx: &mut Tx) {
        if self.service.is_some() {
            if !bridge::spawn_region_screenshot(
                self,
                picker.pixels,
                picker.width,
                picker.height,
                rect,
            ) {
                self.error_toast("Couldn't start the screenshot worker", tx);
            }
            return;
        }
        if !self.demo {
            return;
        }
        self.demo_seq += 1;
        let asset = demo::new_screenshot_asset(self.demo_seq, rect.w, rect.h);
        let name = asset.name.clone();
        self.library.insert(0, asset);
        self.last_saved = Some(name);
        // Demo mode never touches the OS clipboard; the copy is simulated as successful.
        self.screenshot_saved_toast(true, tx);
    }
}
