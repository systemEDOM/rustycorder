//! Journal models stored in `recording_sessions` (`plan_json` and `segments_json`).
//!
//! The supervisor writes a [`JournalPlan`] before the first frame and appends a [`JournalSegment`]
//! for every sealed segment; the startup reconciler uses them to finalize interrupted recordings.

use rustycorder_core::CapturePlan;
use serde::{Deserialize, Serialize};

/// Version of the `plan_json` payload written by this build.
pub const JOURNAL_VERSION: u32 = 1;

/// Everything the reconciler needs to finalize a recording after a crash.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct JournalPlan {
    pub v: u32,
    pub plan: CapturePlan,
    pub asset_name: String,
    /// Final MP4 file name inside the asset's recording folder (e.g. `Recording 2026-… .mp4`).
    pub final_file_name: String,
    /// Number of audio streams the segments are expected to contain (0..=2).
    pub audio_streams: u32,
}

impl JournalPlan {
    /// Serializes for the `plan_json` column.
    pub fn to_json(&self) -> String {
        serde_json::to_string(self).unwrap_or_else(|_| "{}".to_string())
    }

    /// Parses a `plan_json` value; returns `None` for corrupt or future payloads.
    pub fn from_json(raw: &str) -> Option<Self> {
        let parsed: Self = serde_json::from_str(raw).ok()?;
        (parsed.v == JOURNAL_VERSION).then_some(parsed)
    }
}

/// One sealed segment as recorded in the journal.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct JournalSegment {
    pub index: u32,
    /// File name inside the session's `work/` folder (never a path).
    pub file: String,
    pub bytes: u64,
    pub duration_ms: i64,
}

/// Serializes segments for the `segments_json` column (never fails; empty array fallback).
pub fn segments_to_json(segments: &[JournalSegment]) -> String {
    serde_json::to_string(segments).unwrap_or_else(|_| "[]".to_string())
}

/// Parses `segments_json`; corrupt payloads yield an empty list (reconciler then scans the folder).
pub fn segments_from_json(raw: &str) -> Vec<JournalSegment> {
    serde_json::from_str(raw).unwrap_or_default()
}

/// True when `name` is a single safe file name (no separators, drive letters, NUL or dot dirs).
pub fn is_safe_file_name(name: &str) -> bool {
    if name.is_empty() || name.len() > 240 || name == "." || name == ".." {
        return false;
    }
    !name
        .chars()
        .any(|c| c.is_control() || matches!(c, '/' | '\\' | ':' | '\0'))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn journal_plan_round_trip_and_version_guard() {
        let plan = CapturePlan::monitor(rustycorder_core::MonitorRef {
            id: r"\\.\DISPLAY1".into(),
            display_index: 0,
            dxgi_adapter: 0,
            dxgi_output: 0,
            name: "Display 1 (1920x1080)".into(),
            x: 0,
            y: 0,
            width: 1920,
            height: 1080,
            primary: true,
        });
        let jp = JournalPlan {
            v: JOURNAL_VERSION,
            plan,
            asset_name: "Recording 2026-12-25 23-45-01".into(),
            final_file_name: "Recording 2026-12-25 23-45-01.mp4".into(),
            audio_streams: 1,
        };
        let json = jp.to_json();
        assert_eq!(JournalPlan::from_json(&json), Some(jp));

        let future = json.replace("\"v\":1", "\"v\":2");
        assert_eq!(JournalPlan::from_json(&future), None);
        assert_eq!(JournalPlan::from_json("not json"), None);
    }

    #[test]
    fn segment_list_round_trip_and_corrupt_fallback() {
        let segs = vec![
            JournalSegment {
                index: 1,
                file: "seg-0001.mkv".into(),
                bytes: 1024,
                duration_ms: 1500,
            },
            JournalSegment {
                index: 2,
                file: "seg-0002.mkv".into(),
                bytes: 2048,
                duration_ms: 900,
            },
        ];
        let json = segments_to_json(&segs);
        assert_eq!(segments_from_json(&json), segs);
        assert!(segments_from_json("garbage").is_empty());
        assert!(segments_from_json("{}").is_empty());
    }

    #[test]
    fn safe_file_name_rules() {
        assert!(is_safe_file_name("seg-0001.mkv"));
        assert!(is_safe_file_name("Recording 2026-12-25 23-45-01.mp4"));
        for bad in [
            "",
            ".",
            "..",
            "a/b.mkv",
            r"a\b.mkv",
            "C:evil.mkv",
            "nul\0byte",
            "line\nbreak",
        ] {
            assert!(!is_safe_file_name(bad), "must reject {bad:?}");
        }
    }
}
