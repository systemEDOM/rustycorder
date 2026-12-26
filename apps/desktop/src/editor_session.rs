//! Editor working session: [`EditorSession`] (working EDL, undo/redo, preview and save
//! bookkeeping), the [`SaveState`] chip states and the decoded [`PreviewFrame`] handle.
//!
//! The pure rules it builds on (keep ops, presets, geometry, timeline mapping, naming) live in
//! `editor.rs`; nothing here touches the service or the filesystem.

use rune::{Pixels, TextEdit};
use rustycorder_app::{
    EditorDocument, Edl, EdlSource, ExportedAsset, NormRect, Overlay, OverlayKind, ScreenImage,
    TimeRange,
};

use crate::editor::{
    CameraCorner, CropPreset, DEFAULT_CAMERA_SIZE_INDEX, PREVIEW_DEBOUNCE_MS, UNDO_CAP,
    camera_size_index, camera_size_value, corner_rect, export_output_name, kept_ms, output_dims,
    remove_at, reset_keep, split_at, trim_end_at, trim_start_at,
};

// ----- Session ------------------------------------------------------------------------------

/// Status shown by the `ed-status` chip.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum SaveState {
    /// Nothing edited yet (and nothing stored).
    Clean,
    /// Working edit differs from the stored/base snapshot.
    Dirty,
    /// A save is in flight (export or leaving the editor).
    Saving,
    /// Working edit matches the last saved snapshot.
    Saved,
    /// A save collided with a newer stored revision; edits remain local.
    Conflict,
}

impl SaveState {
    #[must_use]
    pub fn label(self) -> &'static str {
        match self {
            Self::Clean => "All changes saved",
            Self::Dirty => "Unsaved changes",
            Self::Saving => "Saving…",
            Self::Saved => "Saved",
            Self::Conflict => "Saved conflict — export still uses your edits",
        }
    }
}

/// A decoded preview frame ready to paint (RGBA8, source frame size).
pub struct PreviewFrame {
    pub width: u32,
    pub height: u32,
    pub pixels: Pixels,
}

impl PreviewFrame {
    /// Wraps one decoded RGBA frame as a displayable handle.
    #[must_use]
    pub fn from_image(image: ScreenImage) -> Self {
        Self {
            width: image.width,
            height: image.height,
            pixels: Pixels::from_rgba(image.width, image.height, image.rgba),
        }
    }
}

/// Everything the editor screen renders and mutates for one recording.
pub struct EditorSession {
    pub asset_id: String,
    pub asset_name: String,
    /// Stored edit revision (`None` until the first save).
    pub doc_revision: Option<u64>,
    /// Working copy of the edit list.
    pub edl: Edl,
    pub source: EdlSource,
    pub has_camera: bool,
    pub audio_tracks: u8,
    /// Playhead on the source timeline (`0..=duration_ms`).
    pub playhead_ms: u64,
    pub preview: Option<PreviewFrame>,
    pub preview_loading: bool,
    /// Source time of the frame currently shown.
    pub preview_at_ms: Option<u64>,
    /// Source time of the preview job in flight (at most one).
    pub preview_inflight_ms: Option<u64>,
    /// Frame-clock milliseconds at which the next preview job becomes due.
    pub preview_due_ms: Option<u64>,
    pub preview_error: Option<String>,
    /// Optional output name typed in the header (`""` = default name).
    pub name: TextEdit,
    /// Last saved (or initial) EDL; `edl != baseline` means dirty.
    pub baseline: Edl,
    pub saved_once: bool,
    /// A save step is in flight.
    pub saving: bool,
    /// The last save collided with a newer stored revision.
    pub conflict: bool,
    pub undo: Vec<Edl>,
    pub redo: Vec<Edl>,
    pub export_busy: bool,
    pub last_export: Option<ExportedAsset>,
}

impl EditorSession {
    /// Builds a session from the document returned by `open_editor` (or the demo fixture).
    #[must_use]
    pub fn from_document(doc: EditorDocument, now_ms: u64) -> Self {
        let source = doc.edl.source.clone();
        let baseline = doc.edl.clone();
        Self {
            asset_id: doc.asset_id,
            asset_name: doc.asset_name,
            doc_revision: doc.revision,
            edl: doc.edl,
            source,
            has_camera: doc.has_camera,
            audio_tracks: doc.audio_tracks,
            playhead_ms: 0,
            preview: None,
            preview_loading: true,
            preview_at_ms: None,
            preview_inflight_ms: None,
            preview_due_ms: Some(now_ms),
            preview_error: None,
            name: TextEdit::new(""),
            baseline,
            saved_once: doc.revision.is_some(),
            saving: false,
            conflict: false,
            undo: Vec::new(),
            redo: Vec::new(),
            export_busy: false,
            last_export: None,
        }
    }

    #[must_use]
    pub fn duration_ms(&self) -> i64 {
        self.source.duration_ms.max(0)
    }

    /// True when the working EDL differs from the last saved/initial snapshot.
    #[must_use]
    pub fn dirty(&self) -> bool {
        self.edl != self.baseline
    }

    /// Chip state derived from dirty/saving/conflict/saved-once flags.
    #[must_use]
    pub fn save_state(&self) -> SaveState {
        if self.dirty() {
            if self.saving {
                SaveState::Saving
            } else if self.conflict {
                SaveState::Conflict
            } else {
                SaveState::Dirty
            }
        } else if self.saved_once {
            SaveState::Saved
        } else {
            SaveState::Clean
        }
    }

    #[must_use]
    pub fn kept_ms(&self) -> i64 {
        kept_ms(&self.edl.keep)
    }

    #[must_use]
    pub fn output_dims(&self) -> (u32, u32) {
        output_dims(&self.source, self.edl.crop)
    }

    #[must_use]
    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }

    #[must_use]
    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }

    /// Name the exported asset will get (typed name or `<source> (edited)`).
    #[must_use]
    pub fn export_name(&self) -> String {
        export_output_name(&self.asset_name, &self.name.text)
    }

    /// Camera overlay entry if one exists (visible or not).
    #[must_use]
    pub fn camera_overlay(&self) -> Option<&Overlay> {
        self.edl
            .overlays
            .iter()
            .find(|overlay| overlay.kind == OverlayKind::Camera)
    }

    /// True when a camera overlay exists and is visible (it will be rendered on export).
    #[must_use]
    pub fn camera_active(&self) -> bool {
        self.camera_overlay().is_some_and(|overlay| overlay.visible)
    }

    /// Corner shown as selected: derived from the overlay, defaulting to bottom-right.
    #[must_use]
    pub fn selected_corner(&self) -> CameraCorner {
        self.camera_overlay()
            .map(|overlay| CameraCorner::from_rect(overlay.rect))
            .unwrap_or(CameraCorner::BottomRight)
    }

    /// Size preset shown as selected: derived from the overlay, defaulting to 25 %.
    #[must_use]
    pub fn selected_size_index(&self) -> usize {
        self.camera_overlay()
            .map(|overlay| camera_size_index(overlay.rect))
            .unwrap_or(DEFAULT_CAMERA_SIZE_INDEX)
    }

    /// True when the camera inspector should offer controls (track present in the source).
    #[must_use]
    pub fn camera_available(&self) -> bool {
        self.has_camera && self.source.camera.is_some()
    }

    fn mark_changed(&mut self, now_ms: u64) {
        self.preview_loading = true;
        self.preview_due_ms = Some(now_ms.saturating_add(PREVIEW_DEBOUNCE_MS));
    }

    fn push_undo(&mut self) {
        if self.undo.len() >= UNDO_CAP {
            self.undo.remove(0);
        }
        self.undo.push(self.edl.clone());
        self.redo.clear();
    }

    /// Replaces the working EDL, recording one undo step. Identical edits are ignored.
    pub fn edit(&mut self, next: Edl, now_ms: u64) -> bool {
        if next == self.edl {
            return false;
        }
        self.push_undo();
        self.edl = next;
        self.mark_changed(now_ms);
        true
    }

    /// Restores the previous EDL snapshot; returns false when the undo stack is empty.
    pub fn undo(&mut self, now_ms: u64) -> bool {
        let Some(previous) = self.undo.pop() else {
            return false;
        };
        self.redo.push(std::mem::replace(&mut self.edl, previous));
        self.mark_changed(now_ms);
        true
    }

    /// Re-applies an undone EDL snapshot; returns false when the redo stack is empty.
    pub fn redo(&mut self, now_ms: u64) -> bool {
        let Some(next) = self.redo.pop() else {
            return false;
        };
        self.undo.push(std::mem::replace(&mut self.edl, next));
        self.mark_changed(now_ms);
        true
    }

    /// Moves the playhead (clamped to the source duration) and schedules a preview refresh.
    pub fn set_playhead(&mut self, ms: u64, now_ms: u64) -> bool {
        let ms = ms.min(self.duration_ms() as u64);
        if ms == self.playhead_ms {
            return false;
        }
        self.playhead_ms = ms;
        self.mark_changed(now_ms);
        true
    }

    // ----- Inspector edits ------------------------------------------------------------------

    /// Sets the crop preset (no-op when it is already selected).
    pub fn set_crop(&mut self, preset: CropPreset, now_ms: u64) -> bool {
        let mut next = self.edl.clone();
        next.crop = preset.rect();
        self.edit(next, now_ms)
    }

    /// Builds `self.edl` with the single camera overlay replaced by `(rect, visible)`.
    fn with_camera(&self, rect: NormRect, visible: bool) -> Option<Edl> {
        let file = self.source.camera.as_ref()?.file.clone();
        let mut next = self.edl.clone();
        next.overlays
            .retain(|overlay| overlay.kind != OverlayKind::Camera);
        next.overlays.push(Overlay {
            kind: OverlayKind::Camera,
            file,
            rect,
            visible,
        });
        Some(next)
    }

    /// Turns the camera overlay on (creating it at the default corner/size when absent) or off
    /// (keeping the existing entry so corner/size choices survive).
    pub fn set_camera_visible(&mut self, on: bool, now_ms: u64) -> bool {
        if !self.camera_available() {
            return false;
        }
        if self.camera_overlay().is_none() {
            if !on {
                return false;
            }
            let rect = corner_rect(
                self.selected_corner(),
                camera_size_value(self.selected_size_index()),
            );
            let Some(next) = self.with_camera(rect, true) else {
                return false;
            };
            return self.edit(next, now_ms);
        }
        let mut next = self.edl.clone();
        for overlay in &mut next.overlays {
            if overlay.kind == OverlayKind::Camera {
                overlay.visible = on;
            }
        }
        self.edit(next, now_ms)
    }

    fn place_camera(&mut self, rect: NormRect, now_ms: u64) -> bool {
        let Some(next) = self.with_camera(rect, true) else {
            return false;
        };
        self.edit(next, now_ms)
    }

    /// Places the camera at `corner` with the currently selected size, turning it on.
    pub fn set_camera_corner(&mut self, corner: CameraCorner, now_ms: u64) -> bool {
        let size = camera_size_value(self.selected_size_index());
        self.place_camera(corner_rect(corner, size), now_ms)
    }

    /// Sets the camera size preset at the currently selected corner, turning it on.
    pub fn set_camera_size(&mut self, index: usize, now_ms: u64) -> bool {
        let corner = self.selected_corner();
        self.place_camera(corner_rect(corner, camera_size_value(index)), now_ms)
    }

    /// Sets the microphone (`system == false`) or system-audio gain (0.0 ..= 2.0).
    pub fn set_volume(&mut self, system: bool, gain: f64, now_ms: u64) -> bool {
        if !gain.is_finite() {
            return false;
        }
        let gain = gain.clamp(0.0, 2.0);
        let mut next = self.edl.clone();
        if system {
            next.volume.system = gain;
        } else {
            next.volume.mic = gain;
        }
        self.edit(next, now_ms)
    }

    // ----- Timeline edits -------------------------------------------------------------------

    fn with_keep(&mut self, keep: Option<Vec<TimeRange>>, now_ms: u64) -> bool {
        let Some(keep) = keep else {
            return false;
        };
        let mut next = self.edl.clone();
        next.keep = keep;
        self.edit(next, now_ms)
    }

    pub fn split_here(&mut self, now_ms: u64) -> bool {
        let keep = split_at(&self.edl.keep, self.playhead_ms as i64);
        self.with_keep(keep, now_ms)
    }

    pub fn trim_start_here(&mut self, now_ms: u64) -> bool {
        let keep = trim_start_at(&self.edl.keep, self.playhead_ms as i64);
        self.with_keep(keep, now_ms)
    }

    pub fn trim_end_here(&mut self, now_ms: u64) -> bool {
        let keep = trim_end_at(&self.edl.keep, self.playhead_ms as i64);
        self.with_keep(keep, now_ms)
    }

    pub fn remove_here(&mut self, now_ms: u64) -> bool {
        let keep = remove_at(&self.edl.keep, self.playhead_ms as i64);
        self.with_keep(keep, now_ms)
    }

    pub fn reset_keep_here(&mut self, now_ms: u64) -> bool {
        let keep = reset_keep(&self.edl.keep, self.duration_ms());
        self.with_keep(keep, now_ms)
    }

    #[must_use]
    pub fn can_split(&self) -> bool {
        split_at(&self.edl.keep, self.playhead_ms as i64).is_some()
    }

    #[must_use]
    pub fn can_trim_start(&self) -> bool {
        trim_start_at(&self.edl.keep, self.playhead_ms as i64).is_some()
    }

    #[must_use]
    pub fn can_trim_end(&self) -> bool {
        trim_end_at(&self.edl.keep, self.playhead_ms as i64).is_some()
    }

    #[must_use]
    pub fn can_remove(&self) -> bool {
        remove_at(&self.edl.keep, self.playhead_ms as i64).is_some()
    }

    #[must_use]
    pub fn can_reset(&self) -> bool {
        reset_keep(&self.edl.keep, self.duration_ms()).is_some()
    }
}
