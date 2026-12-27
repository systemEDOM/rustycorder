//! Recording supervisor thread: owns the `RecordingState` machine, FFmpeg segments and the
//! journal. The UI/service only send [`SupervisorCommand`]s and read [`RecordingSnapshot`]s.
//!
//! Pause/resume is implemented as segment sealing and restart (ADR-0003/0008): pause sends
//! `q\n` to FFmpeg's stdin, waits for a clean exit, stops the audio pipes and records the sealed
//! segment in the journal; resume starts a fresh segment; stop seals, concatenates with stream
//! copy + `faststart`, probes, moves the MP4 into the library, inserts the asset row and marks
//! the journal session completed.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, RecvTimeoutError};
use std::time::{Duration, Instant};

use rustycorder_core::{AssetKind, CapturePlan, RecordingEvent, RecordingState, step};
use rustycorder_media::{
    Encoder, EncoderMatrix, FfmpegTools, ProbeInfo, concat_list_file, finalize_recording,
    resolve_encoder, run_probe,
};
use rustycorder_store::{Asset, RecordingSessionRow};

use crate::audio_pipe::AudioSource;
use crate::error::AppError;
use crate::events::{AppEvent, RecordingProgress, RecordingSnapshot, ToastLevel};
use crate::journal::{JOURNAL_VERSION, JournalPlan, JournalSegment, segments_to_json};
use crate::library::*;
use crate::segment::{
    LiveSegment, SegmentMsg, abort_live, seal_segment, spawn_segment, stderr_tail_of,
};
use crate::service::{Inner, lock};

/// Minimum interval between progress/elapsed emissions (≤ 4 Hz).
pub(crate) const PROGRESS_EMIT_INTERVAL: Duration = Duration::from_millis(250);
/// Supervisor wake-up cadence while a recording is live (drains FFmpeg progress and detects
/// unexpected exits). Idle blocks on the command channel with no timeout: zero periodic wakeups.
const ACTIVE_POLL_TIMEOUT: Duration = Duration::from_millis(50);
/// Timeout for finalize (concat + remux) of a recording.
pub(crate) const FINALIZE_TIMEOUT: Duration = Duration::from_secs(180);
/// Timeout for probing the final file.
pub(crate) const PROBE_TIMEOUT: Duration = Duration::from_secs(30);

/// Synthetic test source used by E2E tests/CLI instead of real `gfxcapture` capture.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TestSource {
    pub width: u32,
    pub height: u32,
    /// Pace the synthetic inputs in real time (`realtime` filter + `-re`).
    pub realtime: bool,
    /// Include a synthetic 440 Hz stereo audio track in each segment.
    pub with_audio: bool,
}

/// A validated start request handed to the supervisor thread.
#[derive(Debug, Clone)]
pub(crate) struct StartRequest {
    pub plan: CapturePlan,
    pub asset_id: String,
    pub asset_name: String,
    pub session_id: String,
    pub now_ms: i64,
    pub test_source: Option<TestSource>,
}

/// Commands accepted by the supervisor thread.
pub(crate) enum SupervisorCommand {
    Start(Box<StartRequest>),
    Pause,
    Resume,
    Stop,
    Cancel,
    Shutdown,
}

/// Everything about an in-flight recording session (supervisor-owned).
struct Active {
    request: StartRequest,
    encoder: Encoder,
    audio_sources: Vec<AudioSource>,
    work_dir: PathBuf,
    final_path: PathBuf,
    rel_final: String,
    audio_streams: u32,
    segments: Vec<JournalSegment>,
    live: Option<LiveSegment>,
    accumulated_ms: u64,
}

pub(crate) struct Supervisor {
    inner: Arc<Inner>,
    active: Option<Active>,
    last_emit: Option<Instant>,
}

/// Blocks for the next supervisor command (or a poll tick while a recording is live).
///
/// Idle (`active == false`): blocks on the channel until a command arrives or every sender is
/// dropped — no timeout, so an idle app performs zero supervisor wakeups. Active: waits at most
/// [`ACTIVE_POLL_TIMEOUT`] and returns `None` on timeout so the caller can drain FFmpeg progress
/// and notice unexpected exits. A disconnected channel maps to `Shutdown` in both states.
fn recv_command(rx: &Receiver<SupervisorCommand>, active: bool) -> Option<SupervisorCommand> {
    if active {
        match rx.recv_timeout(ACTIVE_POLL_TIMEOUT) {
            Ok(command) => Some(command),
            Err(RecvTimeoutError::Timeout) => None,
            Err(RecvTimeoutError::Disconnected) => Some(SupervisorCommand::Shutdown),
        }
    } else {
        Some(rx.recv().unwrap_or(SupervisorCommand::Shutdown))
    }
}

/// Thread entry point: runs until `Shutdown` or until the command channel closes.
pub(crate) fn run(inner: Arc<Inner>, rx: Receiver<SupervisorCommand>) {
    let mut supervisor = Supervisor {
        inner,
        active: None,
        last_emit: None,
    };
    loop {
        if let Some(command) = recv_command(&rx, supervisor.active.is_some())
            && !supervisor.handle(command)
        {
            break;
        }
        supervisor.poll_live();
    }
}

impl Supervisor {
    fn state(&self) -> RecordingState {
        lock(&self.inner.snapshot).state
    }

    /// Updates the shared snapshot and emits `StateChanged` with the new value.
    fn update_snapshot(&self, f: impl FnOnce(&mut RecordingSnapshot)) {
        let snap = {
            let mut guard = lock(&self.inner.snapshot);
            f(&mut guard);
            guard.clone()
        };
        self.inner.events.push(AppEvent::StateChanged(snap));
    }

    /// Applies one pure state-machine event, publishing the new state.
    fn transition(&mut self, event: RecordingEvent) -> Result<RecordingState, AppError> {
        let (next, _effects) = {
            let snap = lock(&self.inner.snapshot);
            step(snap.state, event).map_err(|e| AppError::InvalidState(e.to_string()))?
        };
        self.update_snapshot(|s| s.state = next);
        Ok(next)
    }

    fn journal_update(&self, session_id: &str, segments_json: &str, status: &str) {
        let mut db = lock(&self.inner.db);
        let _ = db.update_session_segments(
            session_id,
            segments_json,
            status,
            rustycorder_core::now_ms(),
        );
    }

    fn journal_finish(&self, session_id: &str, status: &str, error: Option<&str>) {
        let mut db = lock(&self.inner.db);
        let _ = db.finish_session(session_id, status, error, rustycorder_core::now_ms());
    }

    fn toast(&self, level: ToastLevel, message: impl Into<String>) {
        self.inner.events.push(AppEvent::Toast {
            level,
            message: message.into(),
        });
    }

    /// Returns false when the supervisor loop should exit.
    fn handle(&mut self, command: SupervisorCommand) -> bool {
        match command {
            SupervisorCommand::Start(req) => self.handle_start(*req),
            SupervisorCommand::Pause => self.handle_pause(),
            SupervisorCommand::Resume => self.handle_resume(),
            SupervisorCommand::Stop => self.handle_stop(),
            SupervisorCommand::Cancel => self.handle_cancel(),
            SupervisorCommand::Shutdown => {
                let state = self.state();
                if matches!(state, RecordingState::Recording | RecordingState::Paused) {
                    self.handle_stop();
                }
                if let Some(mut active) = self.active.take() {
                    if let Some(live) = active.live.take() {
                        let _ = abort_live(live);
                    }
                    self.journal_finish(&active.request.session_id, "failed", Some("shutdown"));
                }
                return false;
            }
        }
        true
    }

    // ----- Start -------------------------------------------------------------------------

    fn handle_start(&mut self, req: StartRequest) {
        if self.active.is_some() || self.state().is_active() {
            self.toast(ToastLevel::Warning, "A recording is already in progress");
            return;
        }
        // Clear any previous terminal snapshot (e.g. Failed) before starting a new session.
        self.update_snapshot(|s| *s = RecordingSnapshot::idle());
        if let Err(e) = self.transition(RecordingEvent::StartRequested) {
            self.update_snapshot(|s| s.last_error = Some(e.to_string()));
            return;
        }
        self.update_snapshot(|s| {
            s.session_id = Some(req.session_id.clone());
            s.started_at_ms = Some(req.now_ms);
            s.output_name = Some(req.asset_name.clone());
            s.mic = req.plan.audio.mic.is_some();
            s.system_audio = req.plan.audio.system;
        });
        let active = match self.prepare(&req) {
            Ok(active) => active,
            Err(reason) => {
                self.fail_start(&req, reason);
                return;
            }
        };
        let tools = match self.inner.tools() {
            Ok(tools) => tools,
            Err(e) => {
                self.fail_start(&req, format!("FFmpeg unavailable: {e}"));
                return;
            }
        };
        match spawn_segment(
            &tools,
            &req,
            active.encoder,
            &active.audio_sources,
            &active.work_dir,
            1,
        ) {
            Ok(live) => {
                let mut active = active;
                active.live = Some(live);
                if let Err(e) = self.transition(RecordingEvent::Armed) {
                    if let Some(live) = active.live.take() {
                        let _ = abort_live(live);
                    }
                    let reason = e.to_string();
                    self.journal_finish(&req.session_id, "failed", Some(&reason));
                    self.update_snapshot(|s| {
                        s.state = RecordingState::Failed;
                        s.last_error = Some(reason.clone());
                    });
                    self.toast(
                        ToastLevel::Error,
                        format!("Recording could not start: {reason}"),
                    );
                    return;
                }
                self.journal_update(&req.session_id, "[]", "recording");
                self.active = Some(active);
                self.last_emit = Some(Instant::now());
            }
            Err(reason) => self.fail_start(&req, reason),
        }
    }

    /// Resolves the encoder, creates folders/journal, computes audio sources and final paths.
    fn prepare(&mut self, req: &StartRequest) -> Result<Active, String> {
        req.plan
            .validate()
            .map_err(|e| format!("invalid capture plan: {e}"))?;
        let library_root = self.inner.library_root();
        let work_dir = library_root
            .join(RECORDINGS_DIR)
            .join(&req.asset_id)
            .join(WORK_DIR);
        fs::create_dir_all(&work_dir)
            .map_err(|e| format!("cannot create work folder {}: {e}", work_dir.display()))?;

        let matrix: EncoderMatrix = self
            .inner
            .encoder_matrix()
            .map_err(|e| format!("encoder probe failed: {e}"))?;
        let encoder = resolve_encoder(req.plan.encoder, &matrix)
            .map_err(|_| format!("no working encoder found (working: {:?})", matrix.working))?;

        let audio_sources = if req.test_source.is_some() {
            Vec::new()
        } else {
            let mut sources = Vec::new();
            if let Some(mic) = &req.plan.audio.mic {
                if mic == "default" {
                    sources.push(AudioSource::Mic(None));
                } else {
                    sources.push(AudioSource::Mic(Some(mic.clone())));
                }
            }
            if req.plan.audio.system {
                sources.push(AudioSource::System);
            }
            sources
        };
        let test_audio = req.test_source.as_ref().is_some_and(|t| t.with_audio);
        let audio_streams = if test_audio {
            1
        } else {
            audio_sources.len() as u32
        };

        let final_file_name = format!("{}.mp4", recording_file_stem(&req.asset_name));
        let rel_final = recording_video_rel(&req.asset_id, &final_file_name);
        let final_path =
            resolve_in_library(&library_root, &rel_final).map_err(|e| e.to_string())?;

        let journal = JournalPlan {
            v: JOURNAL_VERSION,
            plan: req.plan.clone(),
            asset_name: req.asset_name.clone(),
            final_file_name,
            audio_streams,
        };
        {
            let mut db = lock(&self.inner.db);
            db.start_session(&RecordingSessionRow {
                id: req.session_id.clone(),
                asset_id: req.asset_id.clone(),
                plan_json: journal.to_json(),
                work_dir_rel: recording_work_dir_rel(&req.asset_id),
                segments_json: "[]".to_string(),
                status: "arming".to_string(),
                error: None,
                started_at_ms: req.now_ms,
                ended_at_ms: None,
            })
            .map_err(|e| format!("cannot write recording journal: {e}"))?;
        }
        self.update_snapshot(|s| s.encoder = Some(encoder.as_str().to_string()));
        Ok(Active {
            request: req.clone(),
            encoder,
            audio_sources,
            work_dir,
            final_path,
            rel_final,
            audio_streams,
            segments: Vec::new(),
            live: None,
            accumulated_ms: 0,
        })
    }

    /// Fails while still in `Arming` (`ArmFailed` → `Failed`).
    fn fail_start(&mut self, req: &StartRequest, reason: String) {
        self.journal_finish(&req.session_id, "failed", Some(&reason));
        let _ = self.transition(RecordingEvent::ArmFailed);
        self.update_snapshot(|s| {
            s.state = RecordingState::Failed;
            s.last_error = Some(reason.clone());
        });
        self.toast(
            ToastLevel::Error,
            format!("Recording could not start: {reason}"),
        );
        self.active = None;
    }

    // ----- Pause / resume ----------------------------------------------------------------

    fn handle_pause(&mut self) {
        if self.state() != RecordingState::Recording {
            return;
        }
        if self.transition(RecordingEvent::PauseRequested).is_err() {
            return;
        }
        let Some(live) = self.active.as_mut().and_then(|a| a.live.take()) else {
            self.fail_runtime("no active segment to pause".to_string());
            return;
        };
        let tools = match self.inner.tools() {
            Ok(tools) => tools,
            Err(e) => {
                let tail = abort_live(live);
                self.fail_runtime(format!("FFmpeg unavailable while pausing: {e} {tail}"));
                return;
            }
        };
        match seal_segment(&tools, live) {
            Ok(meta) => {
                let (session_id, seg_json, elapsed, count) = {
                    let Some(active) = self.active.as_mut() else {
                        return;
                    };
                    active.accumulated_ms = active
                        .accumulated_ms
                        .saturating_add(meta.duration_ms.max(0) as u64);
                    active.segments.push(meta);
                    (
                        active.request.session_id.clone(),
                        segments_to_json(&active.segments),
                        active.accumulated_ms,
                        active.segments.len() as u32,
                    )
                };
                self.journal_update(&session_id, &seg_json, "paused");
                self.update_snapshot(|s| {
                    s.elapsed_ms = elapsed;
                    s.segments = count;
                });
                self.last_emit = None;
            }
            Err(reason) => self.fail_runtime(format!("could not pause cleanly: {reason}")),
        }
    }

    fn handle_resume(&mut self) {
        if self.state() != RecordingState::Paused || self.active.is_none() {
            return;
        }
        let (req, encoder, audio_sources, work_dir, next_index) = {
            let Some(active) = self.active.as_ref() else {
                return;
            };
            (
                active.request.clone(),
                active.encoder,
                active.audio_sources.clone(),
                active.work_dir.clone(),
                active.segments.last().map(|s| s.index).unwrap_or(0) + 1,
            )
        };
        if self.transition(RecordingEvent::ResumeRequested).is_err() {
            return;
        }
        let tools = match self.inner.tools() {
            Ok(tools) => tools,
            Err(e) => {
                self.fail_runtime(format!("FFmpeg unavailable while resuming: {e}"));
                return;
            }
        };
        match spawn_segment(&tools, &req, encoder, &audio_sources, &work_dir, next_index) {
            Ok(live) => {
                let (session_id, seg_json) = {
                    let Some(active) = self.active.as_mut() else {
                        let tail = abort_live(live);
                        self.fail_runtime(format!(
                            "recording state was lost while resuming {tail}"
                        ));
                        return;
                    };
                    active.live = Some(live);
                    (
                        active.request.session_id.clone(),
                        segments_to_json(&active.segments),
                    )
                };
                self.journal_update(&session_id, &seg_json, "recording");
                self.last_emit = Some(Instant::now());
                let elapsed = self.active.as_ref().map(|a| a.accumulated_ms).unwrap_or(0);
                self.update_snapshot(|s| s.elapsed_ms = elapsed);
            }
            Err(reason) => self.fail_runtime(format!("could not resume recording: {reason}")),
        }
    }

    // ----- Stop / finalize ---------------------------------------------------------------

    fn handle_stop(&mut self) {
        match self.state() {
            RecordingState::Recording => {
                if self.transition(RecordingEvent::StopRequested).is_err() {
                    return;
                }
                let live = self.active.as_mut().and_then(|a| a.live.take());
                if let Some(live) = live {
                    let tools = match self.inner.tools() {
                        Ok(tools) => tools,
                        Err(e) => {
                            let tail = abort_live(live);
                            self.fail_runtime(format!(
                                "FFmpeg unavailable while stopping: {e} {tail}"
                            ));
                            return;
                        }
                    };
                    match seal_segment(&tools, live) {
                        Ok(meta) => {
                            if let Some(active) = self.active.as_mut() {
                                active.accumulated_ms = active
                                    .accumulated_ms
                                    .saturating_add(meta.duration_ms.max(0) as u64);
                                active.segments.push(meta);
                            }
                        }
                        Err(reason) => {
                            self.fail_runtime(format!("could not stop cleanly: {reason}"));
                            return;
                        }
                    }
                }
            }
            RecordingState::Paused => {
                if self.transition(RecordingEvent::StopRequested).is_err() {
                    return;
                }
            }
            _ => return,
        }
        self.finalize_active();
    }

    fn finalize_active(&mut self) {
        if self.transition(RecordingEvent::SegmentsSealed).is_err() {
            return;
        }
        let Some(active) = self.active.take() else {
            return;
        };
        let session_id = active.request.session_id.clone();
        // Record the last sealed segment (the one sealed by Stop) before finalizing.
        self.journal_update(
            &session_id,
            &segments_to_json(&active.segments),
            "finalizing",
        );
        match self.run_finalize(&active) {
            Ok(asset) => {
                self.journal_finish(&session_id, "completed", None);
                let _ = self.transition(RecordingEvent::Finalized);
                let elapsed = active.accumulated_ms;
                let count = active.segments.len() as u32;
                self.update_snapshot(|s| {
                    s.elapsed_ms = elapsed;
                    s.segments = count;
                });
                self.inner.events.push(AppEvent::RecordingFinalized {
                    asset_id: asset.id.clone(),
                    path: active.final_path.clone(),
                });
                self.inner.events.push(AppEvent::LibraryChanged);
                self.toast(
                    ToastLevel::Success,
                    format!("Recording saved: {}", active.request.asset_name),
                );
                let _ = self.transition(RecordingEvent::Reset);
                self.update_snapshot(|s| *s = RecordingSnapshot::idle());
                self.last_emit = None;
            }
            Err(reason) => self.fail_finalize(&session_id, reason),
        }
    }

    /// Concatenates sealed segments, probes the MP4, moves it into the library and inserts the row.
    fn run_finalize(&self, active: &Active) -> Result<Asset, String> {
        if active.segments.is_empty() {
            return Err("no segments were recorded".to_string());
        }
        let tools: FfmpegTools = self
            .inner
            .tools()
            .map_err(|e| format!("FFmpeg unavailable: {e}"))?;
        // The concat demuxer resolves relative entries against the list file's own folder, so
        // entries MUST be absolute even when the library/data dir was given as a relative path.
        let mut paths: Vec<PathBuf> = Vec::with_capacity(active.segments.len());
        for segment in &active.segments {
            let path = active.work_dir.join(&segment.file);
            if !path.is_file() {
                return Err(format!("segment is missing: {}", path.display()));
            }
            let absolute = std::path::absolute(&path)
                .map_err(|e| format!("cannot absolutize segment path {}: {e}", path.display()))?;
            paths.push(absolute);
        }
        let list = concat_list_file(&paths).map_err(|e| format!("concat list: {e}"))?;
        let list_path = active.work_dir.join(CONCAT_LIST_NAME);
        fs::write(&list_path, list).map_err(|e| format!("write concat list: {e}"))?;

        let temp_out = active.work_dir.join("final.part.mp4");
        let _ = fs::remove_file(&temp_out);
        finalize_recording(
            &tools,
            &list_path,
            &temp_out,
            active.audio_streams,
            FINALIZE_TIMEOUT,
        )
        .map_err(|e| format!("finalize: {e}"))?;

        let probe = run_probe(&tools, &temp_out, PROBE_TIMEOUT)
            .map_err(|e| format!("probe final file: {e}"))?;
        let bytes = fs::metadata(&temp_out)
            .map(|m| m.len())
            .map_err(|e| format!("final file metadata: {e}"))?;
        let sha = sha256_file(&temp_out).map_err(|e| format!("hash final file: {e}"))?;
        if let Some(parent) = active.final_path.parent() {
            fs::create_dir_all(parent).map_err(|e| format!("create recordings folder: {e}"))?;
        }
        fs::rename(&temp_out, &active.final_path)
            .map_err(|e| format!("move final recording into the library: {e}"))?;

        let facts = probe_facts(&probe);
        let now = rustycorder_core::now_ms();
        let asset = Asset {
            id: active.request.asset_id.clone(),
            project_id: None,
            kind: AssetKind::Recording,
            name: active.request.asset_name.clone(),
            rel_path: active.rel_final.clone(),
            thumb_rel_path: None,
            bytes,
            sha256: Some(sha),
            duration_ms: Some(probe.duration_ms.max(0)),
            width: facts.width,
            height: facts.height,
            fps: facts.fps,
            vcodec: facts.vcodec,
            acodec: facts.acodec,
            created_at_ms: active.request.now_ms,
            updated_at_ms: now,
            deleted_at_ms: None,
        };
        {
            let mut db = lock(&self.inner.db);
            db.insert_asset(&asset)
                .map_err(|e| format!("save library row: {e}"))?;
        }
        Ok(asset)
    }

    fn fail_finalize(&mut self, session_id: &str, reason: String) {
        self.journal_finish(session_id, "failed", Some(&reason));
        let _ = self.transition(RecordingEvent::FinalizeFailed);
        self.update_snapshot(|s| s.last_error = Some(reason.clone()));
        self.toast(
            ToastLevel::Error,
            format!("Recording could not be saved: {reason}"),
        );
        self.last_emit = None;
    }

    /// Fatal error while active (`Recording`/`Paused`/`Stopping` → `Failed`): keeps sealed
    /// segments and the work folder for diagnosis/recovery.
    fn fail_runtime(&mut self, reason: String) {
        if let Some(mut active) = self.active.take() {
            if let Some(live) = active.live.take() {
                let _ = abort_live(live);
            }
            self.journal_finish(&active.request.session_id, "failed", Some(&reason));
        }
        let _ = self.transition(RecordingEvent::Fatal);
        self.update_snapshot(|s| s.last_error = Some(reason.clone()));
        self.toast(ToastLevel::Error, format!("Recording failed: {reason}"));
        self.last_emit = None;
    }

    // ----- Cancel ------------------------------------------------------------------------

    fn handle_cancel(&mut self) {
        if !self.state().is_active() {
            return;
        }
        if self.transition(RecordingEvent::CancelRequested).is_err() {
            return;
        }
        if let Some(mut active) = self.active.take() {
            if let Some(live) = active.live.take() {
                let _ = abort_live(live);
            }
            // Remove the whole `recordings/<asset-id>/` folder (work dir and any partial files).
            if let Some(asset_dir) = active.work_dir.parent() {
                let _ = fs::remove_dir_all(asset_dir);
            } else {
                let _ = fs::remove_dir_all(&active.work_dir);
            }
            self.journal_finish(&active.request.session_id, "failed", Some("cancelled"));
        }
        self.toast(ToastLevel::Info, "Recording cancelled");
        if self.transition(RecordingEvent::Reset).is_ok() {
            self.update_snapshot(|s| *s = RecordingSnapshot::idle());
        }
        self.last_emit = None;
    }

    // ----- Live progress / unexpected exits ----------------------------------------------

    /// Drains progress messages and detects unexpected FFmpeg exits. Called after every command
    /// and at least every 50 ms while a recording is active; the idle loop blocks on the command
    /// channel and never polls.
    fn poll_live(&mut self) {
        let (last_progress, exited, accumulated, seg_index) = {
            let Some(active) = self.active.as_mut() else {
                return;
            };
            let accumulated = active.accumulated_ms;
            let seg_index = active.segments.len() as u32 + 1;
            let Some(live) = active.live.as_mut() else {
                return;
            };
            let mut last_progress = None;
            while let Ok(message) = live.progress_rx.try_recv() {
                if let SegmentMsg::Progress(state) = message {
                    last_progress = Some(state);
                }
            }
            let exited = match live.child.try_wait() {
                Ok(Some(status)) => {
                    let tail = stderr_tail_of(&live.stderr_buf);
                    Some((status.success(), format!("{status}"), tail))
                }
                Ok(None) => None,
                Err(e) => Some((false, format!("wait error: {e}"), String::new())),
            };
            (last_progress, exited, accumulated, seg_index)
        };

        if let Some((success, status_text, tail)) = exited {
            if self.state() == RecordingState::Recording {
                let live = self.active.as_mut().and_then(|a| a.live.take());
                if let Some(live) = live {
                    let _ = abort_live(live);
                }
                let sep = if tail.is_empty() {
                    String::new()
                } else {
                    format!(": {tail}")
                };
                let reason = if success {
                    format!("FFmpeg stopped unexpectedly ({status_text}){sep}")
                } else {
                    format!("FFmpeg exited unexpectedly ({status_text}){sep}")
                };
                self.fail_runtime(reason);
            }
            return;
        }

        if let Some(state) = last_progress {
            let live_ms = if state.out_time_us > 0 {
                (state.out_time_us / 1000) as u64
            } else {
                0
            };
            let elapsed = accumulated.saturating_add(live_ms);
            let due = self
                .last_emit
                .map(|t| t.elapsed() >= PROGRESS_EMIT_INTERVAL)
                .unwrap_or(true);
            if due {
                self.last_emit = Some(Instant::now());
                // `RecordingProgress` carries `elapsed_ms`; the UI timer advances from that event,
                // so the periodic tick updates the shared snapshot without emitting a full
                // `StateChanged` clone. Real state transitions still emit `StateChanged`.
                lock(&self.inner.snapshot).elapsed_ms = elapsed;
                self.inner
                    .events
                    .push(AppEvent::RecordingProgress(RecordingProgress {
                        elapsed_ms: elapsed,
                        fps: state.fps.max(0.0),
                        drop_frames: state.drop_frames,
                        dup_frames: state.dup_frames,
                        total_size: state.total_size,
                        segment_index: seg_index,
                    }));
            }
        }
    }
}

/// Library metadata extracted from a probed media file.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ProbeFacts {
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub fps: Option<f64>,
    pub vcodec: Option<String>,
    pub acodec: Option<String>,
}

/// Extracts the library metadata from a probed file. Pure and unit-tested.
pub(crate) fn probe_facts(probe: &ProbeInfo) -> ProbeFacts {
    let video = probe.streams.iter().find(|s| s.codec_type == "video");
    let audio = probe.streams.iter().find(|s| s.codec_type == "audio");
    ProbeFacts {
        width: video.and_then(|s| s.width),
        height: video.and_then(|s| s.height),
        // Prefer the nominal ("real base") rate: paused/resumed recordings are constant frame
        // rate, while ffprobe's average rate can drift a frame below it after a segment concat.
        fps: video.and_then(|s| {
            s.r_frame_rate
                .as_deref()
                .and_then(parse_frame_rate)
                .or_else(|| s.avg_frame_rate.as_deref().and_then(parse_frame_rate))
        }),
        vcodec: video.and_then(|s| s.codec_name.clone()),
        acodec: audio.and_then(|s| s.codec_name.clone()),
    }
}

/// Parses FFprobe's rational frame rate (`"30/1"`, `"30000/1001"`, `"0/0"` → `None`).
pub(crate) fn parse_frame_rate(raw: &str) -> Option<f64> {
    let raw = raw.trim();
    if raw.is_empty() {
        return None;
    }
    let value = if let Some((num, den)) = raw.split_once('/') {
        let num: f64 = num.trim().parse().ok()?;
        let den: f64 = den.trim().parse().ok()?;
        if den == 0.0 || num <= 0.0 {
            return None;
        }
        num / den
    } else {
        raw.parse::<f64>().ok()?
    };
    (value.is_finite() && value > 0.0 && value < 1000.0).then_some(value)
}

/// Builds an [`Asset`]-compatible work path helper used by tests of this module.
#[allow(dead_code)]
pub(crate) fn recording_folder(root: &Path, asset_id: &str) -> PathBuf {
    root.join(RECORDINGS_DIR).join(asset_id)
}

#[cfg(test)]
mod tests {
    use super::*;
    use rustycorder_media::{ProbeInfo, ProbeStream};

    fn stream(codec_type: &str, codec: &str) -> ProbeStream {
        ProbeStream {
            index: 0,
            codec_type: codec_type.to_string(),
            codec_name: Some(codec.to_string()),
            width: None,
            height: None,
            avg_frame_rate: None,
            r_frame_rate: None,
            sample_rate: None,
            channels: None,
        }
    }

    #[test]
    fn idle_supervisor_wait_blocks_without_polling() {
        let (tx, rx) = std::sync::mpsc::channel::<SupervisorCommand>();
        let worker = std::thread::spawn(move || {
            let mut wakeups = 0u32;
            loop {
                match recv_command(&rx, false) {
                    Some(SupervisorCommand::Shutdown) => break,
                    Some(_) | None => wakeups += 1,
                }
            }
            wakeups
        });
        // Stay idle for several active-poll periods: a polling idle loop would rack up timeouts.
        std::thread::sleep(ACTIVE_POLL_TIMEOUT * 4);
        tx.send(SupervisorCommand::Shutdown)
            .expect("send shutdown to idle supervisor wait");
        assert_eq!(
            worker.join().expect("join idle supervisor wait"),
            0,
            "idle supervisor wait must block on recv() without polling"
        );
    }

    #[test]
    fn active_supervisor_wait_polls_at_progress_cadence() {
        let (tx, rx) = std::sync::mpsc::channel::<SupervisorCommand>();
        let started = Instant::now();
        assert!(
            recv_command(&rx, true).is_none(),
            "active wait returns a timeout tick so progress can be drained"
        );
        assert!(started.elapsed() >= ACTIVE_POLL_TIMEOUT);
        tx.send(SupervisorCommand::Pause).expect("send pause");
        assert!(matches!(
            recv_command(&rx, true),
            Some(SupervisorCommand::Pause)
        ));
        drop(tx);
        assert!(matches!(
            recv_command(&rx, true),
            Some(SupervisorCommand::Shutdown)
        ));
        assert!(matches!(
            recv_command(&rx, false),
            Some(SupervisorCommand::Shutdown)
        ));
        let (tx2, rx2) = std::sync::mpsc::channel::<SupervisorCommand>();
        drop(tx2);
        assert!(matches!(
            recv_command(&rx2, false),
            Some(SupervisorCommand::Shutdown)
        ));
    }

    #[test]
    fn frame_rate_parsing() {
        assert_eq!(parse_frame_rate("30/1"), Some(30.0));
        assert!((parse_frame_rate("30000/1001").unwrap() - 29.97).abs() < 0.01);
        assert_eq!(parse_frame_rate("60"), Some(60.0));
        assert_eq!(parse_frame_rate("0/0"), None);
        assert_eq!(parse_frame_rate("30/0"), None);
        assert_eq!(parse_frame_rate("NaN"), None);
        assert_eq!(parse_frame_rate(""), None);
    }

    #[test]
    fn probe_facts_extracts_video_and_audio_metadata() {
        let mut video = stream("video", "h264");
        video.width = Some(1920);
        video.height = Some(1080);
        video.avg_frame_rate = Some("30/1".to_string());
        video.r_frame_rate = Some("30/1".to_string());
        let audio = stream("audio", "aac");
        let probe = ProbeInfo {
            duration_ms: 1500,
            format_name: Some("matroska,webm".to_string()),
            size_bytes: Some(1234),
            streams: vec![video, audio],
        };
        let facts = probe_facts(&probe);
        assert_eq!(facts.width, Some(1920));
        assert_eq!(facts.height, Some(1080));
        assert_eq!(facts.fps, Some(30.0));
        assert_eq!(facts.vcodec.as_deref(), Some("h264"));
        assert_eq!(facts.acodec.as_deref(), Some("aac"));
    }

    #[test]
    fn probe_facts_prefers_nominal_frame_rate_and_falls_back_to_average() {
        let mut video = stream("video", "h264");
        video.avg_frame_rate = Some("29/1".to_string());
        video.r_frame_rate = Some("30/1".to_string());
        let mut probe = ProbeInfo {
            duration_ms: 1000,
            format_name: None,
            size_bytes: None,
            streams: vec![video.clone()],
        };
        assert_eq!(probe_facts(&probe).fps, Some(30.0));

        // Unusable r_frame_rate values fall back to the average rate.
        for unusable in [Some("0/0"), Some("NaN"), None] {
            video.r_frame_rate = unusable.map(str::to_string);
            probe.streams = vec![video.clone()];
            assert_eq!(probe_facts(&probe).fps, Some(29.0));
        }
    }
}
