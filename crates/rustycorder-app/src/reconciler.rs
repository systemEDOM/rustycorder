//! Startup reconciler: adopts interrupted recording sessions from the journal.
//!
//! A crash (or power loss) can leave `recording_sessions` rows in a non-terminal status with
//! playable MKV segments in the work folder (FFmpeg flushes packets; the Job Object reaps the
//! child). Before the UI shows the library, [`reconcile`] concatenates the usable segments of
//! each open session into an MP4 in the library, records the asset row, and marks the session
//! `recovered`. Sessions with nothing usable are marked `failed` with the reason; their work
//! folders are kept for inspection.

use std::fs;
use std::path::PathBuf;
use std::sync::Arc;

use rustycorder_core::{AssetKind, now_ms};
use rustycorder_media::{FfmpegTools, concat_list_file, finalize_recording, run_probe};
use rustycorder_store::{Asset, RecordingSessionRow};

use crate::journal::{JournalPlan, is_safe_file_name, segments_from_json};
use crate::library::*;
use crate::service::{Inner, lock};
use crate::supervisor::{FINALIZE_TIMEOUT, PROBE_TIMEOUT, probe_facts};

/// An asset recovered from an interrupted recording.
#[derive(Debug, Clone, PartialEq)]
pub struct RecoveredAsset {
    pub asset_id: String,
    pub name: String,
    pub path: PathBuf,
}

/// Result of reconciling the journal at startup.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct RecoveryReport {
    pub recovered: Vec<RecoveredAsset>,
    /// `(session id, reason)` pairs for sessions that could not be recovered.
    pub failed: Vec<(String, String)>,
}

/// Reconciles every open session in the journal. Never fails startup; problems are reported.
pub(crate) fn reconcile(inner: &Arc<Inner>) -> RecoveryReport {
    let mut report = RecoveryReport::default();
    let sessions = {
        let db = lock(&inner.db);
        match db.list_open_sessions() {
            Ok(sessions) => sessions,
            Err(_) => return report,
        }
    };
    if sessions.is_empty() {
        return report;
    }
    let tools = match inner.tools() {
        Ok(tools) => tools,
        Err(e) => {
            let reason = format!("FFmpeg unavailable: {e}");
            for session in &sessions {
                finish_failed(inner, &session.id, &reason);
                report.failed.push((session.id.clone(), reason.clone()));
            }
            return report;
        }
    };
    for session in &sessions {
        match recover_session(inner, &tools, session) {
            Ok(asset) => {
                let _ = lock(&inner.db).finish_session(&session.id, "recovered", None, now_ms());
                report.recovered.push(asset);
            }
            Err(reason) => {
                finish_failed(inner, &session.id, &reason);
                report.failed.push((session.id.clone(), reason));
            }
        }
    }
    report
}

fn finish_failed(inner: &Arc<Inner>, session_id: &str, reason: &str) {
    let _ = lock(&inner.db).finish_session(session_id, "failed", Some(reason), now_ms());
}

fn recover_session(
    inner: &Arc<Inner>,
    tools: &FfmpegTools,
    session: &RecordingSessionRow,
) -> Result<RecoveredAsset, String> {
    let root = inner.library_root();
    let work_dir = resolve_in_library(&root, &session.work_dir_rel)
        .map_err(|e| format!("journal work folder is invalid: {e}"))?;
    if !work_dir.is_dir() {
        return Err(format!("work folder is missing: {}", session.work_dir_rel));
    }

    let journal = JournalPlan::from_json(&session.plan_json);
    let (asset_name, final_file_name, audio_streams, plan_fps) = match &journal {
        Some(plan) => (
            plan.asset_name.clone(),
            plan.final_file_name.clone(),
            plan.audio_streams,
            Some(f64::from(plan.plan.fps)),
        ),
        None => (
            "Recovered recording".to_string(),
            "Recovered recording.mp4".to_string(),
            0,
            None,
        ),
    };

    let mut segment_paths: Vec<PathBuf> = segments_from_json(&session.segments_json)
        .into_iter()
        .filter(|s| is_safe_file_name(&s.file))
        .map(|s| work_dir.join(&s.file))
        .filter(|p| fs::metadata(p).map(|m| m.len() > 0).unwrap_or(false))
        .collect();
    if segment_paths.is_empty() {
        // Journal may not have been updated after a crash; scan the work folder for segments.
        let mut scanned: Vec<PathBuf> = fs::read_dir(&work_dir)
            .map(|entries| {
                entries
                    .filter_map(|entry| entry.ok())
                    .map(|entry| entry.path())
                    .filter(|path| {
                        let name = path
                            .file_name()
                            .and_then(|n| n.to_str())
                            .unwrap_or_default();
                        name.starts_with("seg-")
                            && name.ends_with(".mkv")
                            && fs::metadata(path).map(|m| m.len() > 0).unwrap_or(false)
                    })
                    .collect()
            })
            .unwrap_or_default();
        scanned.sort();
        segment_paths = scanned;
    }
    if segment_paths.is_empty() {
        return Err("no usable segments were found in the work folder".to_string());
    }

    // Concat entries must be absolute: FFmpeg resolves relative entries against the list file's
    // folder, which would duplicate a relative data/library path (e.g. `--data-dir target\...`).
    let absolute_segments: Vec<PathBuf> = segment_paths
        .iter()
        .map(|path| std::path::absolute(path).map_err(|e| format!("absolutize segment path: {e}")))
        .collect::<Result<_, _>>()?;
    let list = concat_list_file(&absolute_segments).map_err(|e| format!("concat list: {e}"))?;
    let list_path = work_dir.join(CONCAT_LIST_NAME);
    fs::write(&list_path, list).map_err(|e| format!("write concat list: {e}"))?;

    let temp_out = work_dir.join("recovered.part.mp4");
    let _ = fs::remove_file(&temp_out);
    finalize_recording(
        tools,
        &list_path,
        &temp_out,
        audio_streams,
        FINALIZE_TIMEOUT,
    )
    .map_err(|e| format!("finalize: {e}"))?;

    let probe = run_probe(tools, &temp_out, PROBE_TIMEOUT)
        .map_err(|e| format!("probe recovered file: {e}"))?;
    let bytes = fs::metadata(&temp_out)
        .map(|m| m.len())
        .map_err(|e| format!("recovered file metadata: {e}"))?;
    let sha = sha256_file(&temp_out).map_err(|e| format!("hash recovered file: {e}"))?;

    let base_name = if is_safe_file_name(&final_file_name)
        && final_file_name.to_ascii_lowercase().ends_with(".mp4")
    {
        final_file_name
    } else {
        format!("{}.mp4", recording_file_stem(&asset_name))
    };
    let rel_final = unique_recovery_rel(&root, &session.asset_id, &base_name);
    let final_abs = resolve_in_library(&root, &rel_final).map_err(|e| e.to_string())?;
    if let Some(parent) = final_abs.parent() {
        fs::create_dir_all(parent).map_err(|e| format!("create recordings folder: {e}"))?;
    }
    fs::rename(&temp_out, &final_abs).map_err(|e| format!("move recovered file: {e}"))?;

    let facts = probe_facts(&probe);
    let now = now_ms();
    {
        let mut db = lock(&inner.db);
        if db
            .get_asset(&session.asset_id)
            .map_err(|e| format!("lookup recovered asset: {e}"))?
            .is_none()
        {
            let asset = Asset {
                id: session.asset_id.clone(),
                project_id: None,
                kind: AssetKind::Recording,
                name: asset_name.clone(),
                rel_path: rel_final.clone(),
                thumb_rel_path: None,
                bytes,
                sha256: Some(sha),
                duration_ms: Some(probe.duration_ms.max(0)),
                width: facts.width,
                height: facts.height,
                // Prefer the journaled plan rate; probe fallback only when the plan was corrupt.
                fps: plan_fps.or(facts.fps),
                vcodec: facts.vcodec,
                acodec: facts.acodec,
                created_at_ms: session.started_at_ms,
                updated_at_ms: now,
                deleted_at_ms: None,
            };
            db.insert_asset(&asset)
                .map_err(|e| format!("save recovered asset: {e}"))?;
        }
    }
    Ok(RecoveredAsset {
        asset_id: session.asset_id.clone(),
        name: asset_name,
        path: final_abs,
    })
}

/// Picks a free final MP4 path inside the asset's folder: `base`, then `<stem>-recoveredN.mp4`.
fn unique_recovery_rel(root: &std::path::Path, asset_id: &str, base_name: &str) -> String {
    let first = recording_video_rel(asset_id, base_name);
    if resolve_in_library(root, &first)
        .map(|p| !p.exists())
        .unwrap_or(false)
    {
        return first;
    }
    let stem = base_name
        .strip_suffix(".mp4")
        .or_else(|| base_name.strip_suffix(".MP4"))
        .unwrap_or(base_name);
    for n in 2..1000 {
        let alt = format!("{stem}-recovered{n}.mp4");
        let candidate = recording_video_rel(asset_id, &alt);
        if resolve_in_library(root, &candidate)
            .map(|p| !p.exists())
            .unwrap_or(false)
        {
            return candidate;
        }
    }
    first
}
