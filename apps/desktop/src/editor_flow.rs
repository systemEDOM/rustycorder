//! Editor transitions on `AppState`: opening (live worker job or demo fixture), inspector and
//! timeline edits, preview scheduling, export and leaving the editor. Handlers never block:
//! live work goes through `bridge`/`jobs`, demo mode only mutates state.

use std::time::Duration;

use rune::{LiveRegion, Phase, Tx};
use rustycorder_app::{Asset, AssetKind, EditorDocument, ExportedAsset, ScreenImage, ToastLevel};

use crate::bridge;
use crate::editor::{
    CameraCorner, CropPreset, EditSave, EditorSession, PreviewFrame, timeline_x_to_ms,
};
use crate::state::{AppState, Screen};

/// Retry delay after a preview job returned a stale frame (playhead moved while decoding).
const STALE_PREVIEW_RETRY_MS: u64 = 40;

impl AppState {
    /// Frame clock in whole milliseconds (demo tests drive it with `frame(dt)`).
    pub(crate) fn editor_now_ms(&self) -> u64 {
        (self.now.max(0.0) * 1000.0).round() as u64
    }

    // ----- Opening / leaving ------------------------------------------------------------------

    /// Library "Edit" action: worker job in live mode, synthetic document in demo mode.
    pub fn open_editor_for(&mut self, asset_id: String, tx: &mut Tx) {
        if self.editor.is_some() {
            return;
        }
        if self.service.is_some() {
            if self.editor_opening.is_some() {
                return;
            }
            if bridge::spawn_open_editor(self, asset_id.clone()) {
                self.editor_opening = Some(asset_id);
            } else {
                self.error_toast("Couldn't start the editor worker", tx);
            }
            return;
        }
        if !self.demo {
            return;
        }
        let Some(asset) = self
            .library
            .iter()
            .find(|asset| asset.id == asset_id)
            .cloned()
        else {
            self.error_toast(
                "Couldn't open the editor: that recording no longer exists",
                tx,
            );
            return;
        };
        let Some(doc) = crate::scenes::demo_editor_document(&asset) else {
            self.error_toast(
                "Couldn't open the editor: only recordings can be edited",
                tx,
            );
            return;
        };
        self.enter_editor(doc);
        tx.announce("Editor opened", LiveRegion::Polite);
    }

    /// Installs a fresh editor session for `doc` and switches to the editor screen.
    pub fn enter_editor(&mut self, doc: EditorDocument) {
        let now_ms = self.editor_now_ms();
        self.editor = Some(EditorSession::from_document(doc, now_ms));
        self.editor_opening = None;
        self.screen = Screen::Editor;
        self.refresh_demo_preview();
    }

    /// Applies a finished `open_editor` job.
    pub(crate) fn finish_open_editor(
        &mut self,
        asset_id: &str,
        result: Result<Box<EditorDocument>, String>,
        tx: &mut Tx,
    ) {
        self.editor_opening = None;
        match result {
            Ok(doc) if doc.asset_id == asset_id => {
                self.enter_editor(*doc);
                tx.announce("Editor opened", LiveRegion::Polite);
            }
            Ok(_) => {}
            Err(err) => self.error_toast(&format!("Couldn't open the editor: {err}"), tx),
        }
    }

    /// `ed-back` / Esc / `ed-open-library`: returns to the Library. A dirty edit is saved in the
    /// background in live mode (skipped while an export job is already saving it); demo mode
    /// simply closes the editor.
    pub fn editor_back(&mut self, tx: &mut Tx) {
        let Some(ed) = self.editor.as_ref() else {
            return;
        };
        if self.service.is_some() && ed.dirty() && !ed.export_busy {
            let asset_id = ed.asset_id.clone();
            let revision = ed.doc_revision;
            let edl = ed.edl.clone();
            if !bridge::spawn_editor_save(self, asset_id, revision, edl) {
                self.push_toast(
                    ToastLevel::Warning,
                    "Couldn't save the edit: no worker available",
                );
            }
        }
        self.editor = None;
        self.screen = Screen::Library;
        self.bump();
        tx.announce("Editor closed", LiveRegion::Polite);
    }

    // ----- Preview ----------------------------------------------------------------------------

    /// Regenerates the synthetic preview frame immediately (demo mode only; live uses jobs).
    pub(crate) fn refresh_demo_preview(&mut self) {
        if !self.demo {
            return;
        }
        let Some(ed) = self.editor.as_mut() else {
            return;
        };
        let duration = ed.duration_ms().max(0) as u64;
        let frame = crate::scenes::editor_frame(&ed.asset_id, ed.playhead_ms, duration);
        ed.preview_at_ms = Some(ed.playhead_ms);
        ed.preview = Some(PreviewFrame::from_image(frame));
        ed.preview_loading = false;
        ed.preview_due_ms = None;
        ed.preview_inflight_ms = None;
        ed.preview_error = None;
    }

    /// Per-frame preview scheduler (live mode): spawns the debounced frame job when due, at
    /// most one in flight. Schedules a coarse wake while the debounce is still waiting.
    pub(crate) fn editor_tick(&mut self, tx: &mut Tx) {
        if self.service.is_none() {
            return;
        }
        let Some(ed) = self.editor.as_ref() else {
            return;
        };
        if ed.preview_inflight_ms.is_some() {
            return;
        }
        let Some(due) = ed.preview_due_ms else {
            return;
        };
        let now_ms = self.editor_now_ms();
        if due > now_ms {
            tx.wake_after(Duration::from_millis((due - now_ms).min(500)));
            return;
        }
        let asset_id = ed.asset_id.clone();
        let at_ms = ed.playhead_ms;
        if bridge::spawn_editor_preview(self, asset_id, at_ms) {
            if let Some(ed) = self.editor.as_mut() {
                ed.preview_inflight_ms = Some(at_ms);
                ed.preview_due_ms = None;
            }
        } else if let Some(ed) = self.editor.as_mut() {
            ed.preview_due_ms = None;
            ed.preview_loading = false;
            ed.preview_error = Some("Couldn't start the preview worker".to_string());
        }
    }

    /// Applies a finished preview job; stale frames (playhead moved) schedule a fresh one.
    pub(crate) fn finish_editor_preview(
        &mut self,
        asset_id: &str,
        at_ms: u64,
        result: Result<ScreenImage, String>,
    ) {
        let now_ms = self.editor_now_ms();
        let Some(ed) = self.editor.as_mut() else {
            return;
        };
        ed.preview_inflight_ms = None;
        if ed.asset_id != asset_id {
            return;
        }
        if at_ms != ed.playhead_ms {
            let retry = now_ms.saturating_add(STALE_PREVIEW_RETRY_MS);
            ed.preview_due_ms = Some(ed.preview_due_ms.map_or(retry, |due| due.min(retry)));
            ed.preview_loading = true;
            return;
        }
        match result {
            Ok(image) => {
                ed.preview = Some(PreviewFrame::from_image(image));
                ed.preview_at_ms = Some(at_ms);
                ed.preview_error = None;
                ed.preview_loading = ed.preview_due_ms.is_some();
            }
            Err(err) => {
                ed.preview_error = Some(err);
                ed.preview_loading = false;
            }
        }
    }

    // ----- Edits ------------------------------------------------------------------------------

    fn editor_mutate(&mut self, mutate: impl FnOnce(&mut EditorSession, u64) -> bool) {
        let now_ms = self.editor_now_ms();
        let changed = match self.editor.as_mut() {
            Some(ed) => mutate(ed, now_ms),
            None => false,
        };
        if changed {
            self.refresh_demo_preview();
        }
    }

    pub fn editor_undo(&mut self) {
        self.editor_mutate(|ed, now| ed.undo(now));
    }

    pub fn editor_redo(&mut self) {
        self.editor_mutate(|ed, now| ed.redo(now));
    }

    pub fn editor_set_crop(&mut self, preset: CropPreset) {
        self.editor_mutate(|ed, now| ed.set_crop(preset, now));
    }

    pub fn editor_toggle_camera(&mut self) {
        self.editor_mutate(|ed, now| {
            let next = !ed.camera_active();
            ed.set_camera_visible(next, now)
        });
    }

    pub fn editor_set_camera_corner(&mut self, corner: CameraCorner) {
        self.editor_mutate(|ed, now| ed.set_camera_corner(corner, now));
    }

    pub fn editor_set_camera_size(&mut self, index: usize) {
        self.editor_mutate(|ed, now| ed.set_camera_size(index, now));
    }

    pub fn editor_set_volume(&mut self, system: bool, gain: f64) {
        self.editor_mutate(|ed, now| ed.set_volume(system, gain, now));
    }

    pub fn editor_split(&mut self) {
        self.editor_mutate(|ed, now| ed.split_here(now));
    }

    pub fn editor_trim_start(&mut self) {
        self.editor_mutate(|ed, now| ed.trim_start_here(now));
    }

    pub fn editor_trim_end(&mut self) {
        self.editor_mutate(|ed, now| ed.trim_end_here(now));
    }

    pub fn editor_remove(&mut self) {
        self.editor_mutate(|ed, now| ed.remove_here(now));
    }

    pub fn editor_reset(&mut self) {
        self.editor_mutate(|ed, now| ed.reset_keep_here(now));
    }

    /// Pointer drag on the timeline (`El::on_drag`): Down and Move scrub the playhead; Up ends
    /// the gesture. `x` is local to a timeline `elem_w` points wide.
    pub fn editor_timeline_drag(&mut self, phase: Phase, x: f32, elem_w: f32) {
        if phase == Phase::Up {
            return;
        }
        let now_ms = self.editor_now_ms();
        let changed = match self.editor.as_mut() {
            Some(ed) => {
                let duration = ed.duration_ms().max(0) as u64;
                let ms = timeline_x_to_ms(x, elem_w, duration);
                ed.set_playhead(ms, now_ms)
            }
            None => false,
        };
        if changed {
            self.refresh_demo_preview();
        }
    }

    // ----- Export -----------------------------------------------------------------------------

    /// `ed-export`: saves the dirty edit first (live), then exports a new library asset.
    pub fn editor_export(&mut self, tx: &mut Tx) {
        let Some(ed) = self.editor.as_ref() else {
            return;
        };
        if ed.export_busy {
            return;
        }
        if self.service.is_some() {
            let asset_id = ed.asset_id.clone();
            let revision = ed.doc_revision;
            let edl = ed.edl.clone();
            let dirty = ed.dirty();
            let custom = ed.name.text.trim().to_string();
            let output_name = (!custom.is_empty()).then_some(custom);
            if let Some(ed) = self.editor.as_mut() {
                ed.export_busy = true;
                ed.saving = dirty;
            }
            if !bridge::spawn_editor_export(self, asset_id, revision, edl, output_name, dirty) {
                if let Some(ed) = self.editor.as_mut() {
                    ed.export_busy = false;
                    ed.saving = false;
                }
                self.error_toast("Couldn't start the export worker", tx);
            }
            return;
        }
        if self.demo {
            self.editor_export_demo(tx);
        }
    }

    /// Demo export: adds the edited recording to the synthetic library immediately.
    fn editor_export_demo(&mut self, tx: &mut Tx) {
        let Some(ed) = self.editor.as_ref() else {
            return;
        };
        let kept = ed.kept_ms().max(0);
        let name = ed.export_name();
        let (width, height) = ed.output_dims();
        let audio_tracks = ed.audio_tracks;
        let fps = ed.source.fps;
        let source_id = ed.asset_id.clone();
        let edl_snapshot = ed.edl.clone();
        self.demo_seq += 1;
        let seq = self.demo_seq;
        let id = format!("demo-new-edit-{seq}");
        let project_id = self
            .library
            .iter()
            .find(|asset| asset.id == source_id)
            .and_then(|asset| asset.project_id.clone());
        let bytes = 4_200_000 + (kept as u64 / 1000) * 280_000;
        let stamp = crate::demo::DEMO_NOW_MS + i64::from(seq);
        let asset = Asset {
            id: id.clone(),
            project_id,
            kind: AssetKind::Recording,
            name: name.clone(),
            rel_path: format!("recordings/{id}/video.mp4"),
            thumb_rel_path: None,
            bytes,
            sha256: None,
            duration_ms: Some(kept),
            width: Some(width),
            height: Some(height),
            fps: Some(fps),
            vcodec: Some("h264".to_string()),
            acodec: (audio_tracks > 0).then(|| "aac".to_string()),
            created_at_ms: stamp,
            updated_at_ms: stamp,
            deleted_at_ms: None,
        };
        let path = std::path::PathBuf::from(format!(
            "C:\\Users\\demo\\Videos\\RustyCorder\\recordings\\{id}\\{name}.mp4"
        ));
        let exported = ExportedAsset {
            asset: asset.clone(),
            export_id: format!("demo-export-{seq}"),
            path,
        };
        self.library.insert(0, asset);
        if let Some(ed) = self.editor.as_mut() {
            ed.export_busy = false;
            ed.saving = false;
            ed.conflict = false;
            ed.baseline = edl_snapshot;
            ed.saved_once = true;
            ed.last_export = Some(exported);
        }
        let message = format!("Exported \"{name}\"");
        self.push_toast(ToastLevel::Success, message.clone());
        tx.announce(message, LiveRegion::Polite);
        self.bump();
    }

    /// Applies the outcome of a background edit save (`ed-back`), updating the open session (if
    /// any) and warning when the save collided or failed.
    pub(crate) fn finish_editor_saved(&mut self, asset_id: &str, result: EditSave, tx: &mut Tx) {
        if let Some(ed) = self.editor.as_mut()
            && ed.asset_id == asset_id
        {
            ed.saving = false;
            apply_save_outcome(ed, &result);
        }
        match result {
            EditSave::Saved { .. } | EditSave::NotNeeded => {}
            EditSave::Conflict => {
                let message = "Edit not saved: the recording changed elsewhere".to_string();
                self.push_toast(ToastLevel::Warning, message.clone());
                tx.announce(message, LiveRegion::Polite);
            }
            EditSave::Failed(err) => {
                let message = format!("Couldn't save the edit: {err}");
                self.push_toast(ToastLevel::Error, message.clone());
                tx.announce(message, LiveRegion::Assertive);
            }
        }
    }

    /// Applies a finished export job (save step + render) and toasts the outcome. The toast is
    /// shown even when the editor was closed while the render ran.
    pub(crate) fn finish_editor_export(
        &mut self,
        asset_id: String,
        result: Result<Box<ExportedAsset>, String>,
        saved: EditSave,
        tx: &mut Tx,
    ) {
        let conflicted = matches!(saved, EditSave::Conflict);
        if let Some(ed) = self.editor.as_mut()
            && ed.asset_id == asset_id
        {
            ed.export_busy = false;
            ed.saving = false;
            apply_save_outcome(ed, &saved);
            if let Ok(exported) = &result {
                ed.last_export = Some(exported.as_ref().clone());
            }
        }
        match result {
            Ok(exported) => {
                let mut message = format!("Exported \"{}\"", exported.asset.name);
                if conflicted {
                    message.push_str(" · edit not saved (conflict)");
                }
                self.push_toast(ToastLevel::Success, message.clone());
                tx.announce(message, LiveRegion::Polite);
            }
            Err(err) => {
                let message = format!("Export failed: {err}");
                self.push_toast(ToastLevel::Error, message.clone());
                tx.announce(message, LiveRegion::Assertive);
            }
        }
    }
}

/// Updates the session's revision/baseline/conflict flags from a save outcome.
fn apply_save_outcome(session: &mut EditorSession, saved: &EditSave) {
    match saved {
        EditSave::Saved { revision, edl } => {
            session.doc_revision = Some(*revision);
            session.baseline = edl.as_ref().clone();
            session.saved_once = true;
            session.conflict = false;
        }
        EditSave::Conflict => session.conflict = true,
        EditSave::Failed(_) | EditSave::NotNeeded => {}
    }
}
