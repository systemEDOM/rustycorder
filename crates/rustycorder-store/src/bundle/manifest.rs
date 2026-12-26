//! Bundle manifest and export document schema (strict serde) plus UTC formatting.
//!
//! See `docs/data-formats.md` §5. Bundles are untrusted input, so every struct
//! is deserialized with `deny_unknown_fields`: silently ignored fields would
//! widen the format and hide mistakes between app versions.

use rustycorder_core::AssetKind;
use serde::{Deserialize, Serialize};

/// `manifest.format` value written by this build.
pub const BUNDLE_FORMAT: &str = "rustycorder-bundle";
/// Newest bundle `format_version` understood by this build.
pub const BUNDLE_FORMAT_VERSION: u32 = 1;
/// Version written in `data/export.json` (`{"v": 1, ...}`).
pub(crate) const EXPORT_DOC_VERSION: u32 = 1;
/// Scope of a bundle containing project-scoped rows.
pub(crate) const SCOPE_PROJECT: &str = "project";
/// Scope of a bundle containing the whole live library plus presets.
pub(crate) const SCOPE_LIBRARY: &str = "library";
/// Maximum length of `manifest.app_version`, in characters.
pub(crate) const MAX_APP_VERSION_CHARS: usize = 128;

/// `manifest.json` (written last in the ZIP, read/validated first on import).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Manifest {
    pub format: String,
    pub format_version: u32,
    pub bundle_id: String,
    pub scope: String,
    pub app_version: String,
    pub exported_at: String,
    pub counts: ManifestCounts,
    pub files: Vec<ManifestFile>,
}

/// Row counts advertised by the manifest (informational; recomputed from `data/export.json`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ManifestCounts {
    pub projects: u32,
    pub assets: u32,
    pub edits: u32,
    pub presets: u32,
}

/// One content-addressed media file listed by the manifest.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ManifestFile {
    pub path: String,
    pub sha256: String,
    pub bytes: u64,
    pub kind: String,
}

/// `data/export.json` (logical rows, no local paths or rowids).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ExportDoc {
    pub v: u32,
    pub projects: Vec<BundleProject>,
    pub assets: Vec<BundleAsset>,
    pub edits: Vec<BundleEdit>,
    pub presets: Vec<BundlePreset>,
}

/// Project row inside a bundle (same columns as `projects`, including `deleted_at_ms`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct BundleProject {
    pub id: String,
    pub name: String,
    pub description: String,
    pub created_at_ms: i64,
    pub updated_at_ms: i64,
    pub deleted_at_ms: Option<i64>,
}

/// Asset row inside a bundle: media is referenced content-addressed, never by local `rel_path`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct BundleAsset {
    pub id: String,
    pub project_id: Option<String>,
    pub kind: AssetKind,
    pub name: String,
    pub media: String,
    pub thumbnail: Option<String>,
    pub bytes: u64,
    pub sha256: Option<String>,
    pub duration_ms: Option<i64>,
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub fps: Option<f64>,
    pub vcodec: Option<String>,
    pub acodec: Option<String>,
    pub created_at_ms: i64,
    pub updated_at_ms: i64,
}

/// Saved edit row inside a bundle (same shape as `StoredEdit`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct BundleEdit {
    pub asset_id: String,
    pub revision: u64,
    pub edl_json: String,
    pub updated_at_ms: i64,
}

/// Preset row inside a bundle (`presets` has no soft-delete column).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct BundlePreset {
    pub id: String,
    pub kind: String,
    pub name: String,
    pub payload_json: String,
    pub builtin: bool,
    pub created_at_ms: i64,
    pub updated_at_ms: i64,
}

/// True for the two `manifest.scope` values understood by v1.
pub(crate) fn is_valid_scope(scope: &str) -> bool {
    scope == SCOPE_PROJECT || scope == SCOPE_LIBRARY
}

/// Formats Unix milliseconds as `YYYY-MM-DDTHH:MM:SSZ` (UTC, seconds truncated).
///
/// Pure civil-date conversion (Howard Hinnant's algorithm), so no `time` crate
/// or OS clock is involved; negative values (before 1970) use floor division.
pub(crate) fn format_unix_utc(unix_ms: i64) -> String {
    const MS_PER_DAY: i64 = 86_400_000;
    let days = unix_ms.div_euclid(MS_PER_DAY);
    let secs_of_day = unix_ms.rem_euclid(MS_PER_DAY) / 1000;
    let hour = secs_of_day / 3600;
    let minute = (secs_of_day % 3600) / 60;
    let second = secs_of_day % 60;
    let (year, month, day) = civil_from_days(days);
    format!("{year:04}-{month:02}-{day:02}T{hour:02}:{minute:02}:{second:02}Z")
}

/// Days since 1970-01-01 → proleptic Gregorian `(year, month, day)`.
fn civil_from_days(days: i64) -> (i64, u32, u32) {
    // Shift the epoch to 0000-03-01 so leap days fall at the end of the cycle.
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097; // [0, 146096]
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365; // [0, 399]
    let mut year = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100); // [0, 365]
    let mp = (5 * doy + 2) / 153; // [0, 11], March-based month
    let day = doy - (153 * mp + 2) / 5 + 1; // [1, 31]
    let month = if mp < 10 { mp + 3 } else { mp - 9 }; // [1, 12]
    if month <= 2 {
        year += 1;
    }
    let month = u32::try_from(month).unwrap_or(1);
    let day = u32::try_from(day).unwrap_or(1);
    (year, month, day)
}

/// Checks the `YYYY-MM-DDTHH:MM:SSZ` shape and calendar ranges loosely.
pub(crate) fn is_valid_utc_stamp(stamp: &str) -> bool {
    let bytes = stamp.as_bytes();
    if bytes.len() != 20 {
        return false;
    }
    let digit_positions = [0, 1, 2, 3, 5, 6, 8, 9, 11, 12, 14, 15, 17, 18];
    if !digit_positions.iter().all(|&i| bytes[i].is_ascii_digit()) {
        return false;
    }
    if bytes[4] != b'-'
        || bytes[7] != b'-'
        || bytes[10] != b'T'
        || bytes[13] != b':'
        || bytes[16] != b':'
        || bytes[19] != b'Z'
    {
        return false;
    }
    let field = |start: usize, end: usize| stamp[start..end].parse::<u32>().ok();
    let (Some(month), Some(day), Some(hour), Some(minute), Some(second)) = (
        field(5, 7),
        field(8, 10),
        field(11, 13),
        field(14, 16),
        field(17, 19),
    ) else {
        return false;
    };
    (1..=12).contains(&month)
        && (1..=31).contains(&day)
        && hour <= 23
        && minute <= 59
        && second <= 59
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn format_unix_utc_matches_known_instants() {
        assert_eq!(format_unix_utc(0), "1970-01-01T00:00:00Z");
        assert_eq!(format_unix_utc(999), "1970-01-01T00:00:00Z");
        assert_eq!(format_unix_utc(-1), "1969-12-31T23:59:59Z");
        assert_eq!(format_unix_utc(-1000), "1969-12-31T23:59:59Z");
        assert_eq!(format_unix_utc(-86_400_000), "1969-12-31T00:00:00Z");
        assert_eq!(
            format_unix_utc(86_400_000 + 3_723_000),
            "1970-01-02T01:02:03Z"
        );
        assert_eq!(format_unix_utc(946_684_799_000), "1999-12-31T23:59:59Z");
        assert_eq!(format_unix_utc(946_684_800_000), "2000-01-01T00:00:00Z");
        assert_eq!(format_unix_utc(951_782_400_000), "2000-02-29T00:00:00Z");
        assert_eq!(format_unix_utc(1_709_164_800_000), "2024-02-29T00:00:00Z");
        assert_eq!(
            format_unix_utc(1_709_164_800_000 + 3_661_000),
            "2024-02-29T01:01:01Z"
        );
        assert_eq!(format_unix_utc(1_798_221_802_999), "2026-12-25T18:03:22Z");
        // 2100 is not a leap year: 2100-02-28T23:59:59Z is followed by 2100-03-01.
        assert_eq!(format_unix_utc(4_107_542_399_000), "2100-02-28T23:59:59Z");
        assert_eq!(format_unix_utc(4_107_542_400_000), "2100-03-01T00:00:00Z");
        assert_eq!(format_unix_utc(1_767_225_600_000), "2026-01-01T00:00:00Z");
    }

    #[test]
    fn utc_stamp_validation_checks_shape_and_ranges() {
        assert!(is_valid_utc_stamp("2026-12-25T18:03:22Z"));
        assert!(is_valid_utc_stamp("2024-02-29T23:59:59Z"));
        for bad in [
            "",
            "2026-12-25 18:03:22Z",
            "2026-12-25T18:03:22",
            "2026-13-25T18:03:22Z",
            "2026-12-32T18:03:22Z",
            "2026-12-25T24:03:22Z",
            "2026-12-25T18:60:22Z",
            "2026-12-25T18:03:60Z",
            "2026-12-25T18:03:22+00:00",
            "abcd-12-25T18:03:22Z",
        ] {
            assert!(!is_valid_utc_stamp(bad), "{bad:?} must be rejected");
        }
    }
}
