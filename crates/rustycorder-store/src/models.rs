//! Row models, query filters and input validation shared by the repositories.

use rustycorder_core::AssetKind;
use serde::{Deserialize, Serialize};

use crate::error::StoreError;

/// Maximum length of a project name, in Unicode scalar values.
pub const MAX_PROJECT_NAME_CHARS: usize = 120;
/// Maximum length of an asset name, in Unicode scalar values.
pub const MAX_ASSET_NAME_CHARS: usize = 200;
/// Maximum length of a project description, in Unicode scalar values.
pub const MAX_DESCRIPTION_CHARS: usize = 2000;
/// Maximum length of a settings key, in Unicode scalar values.
pub const MAX_SETTING_KEY_CHARS: usize = 100;
/// Page size used by [`AssetFilter`] when `limit` is zero.
pub const DEFAULT_ASSET_LIMIT: u32 = 200;
/// Largest page size [`crate::Db::list_assets`] will return.
pub const MAX_ASSET_LIMIT: u32 = 1000;

/// A library project: a named grouping of assets.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Project {
    /// UUIDv7 identifier.
    pub id: String,
    /// Display name (trimmed, 1..=120 chars).
    pub name: String,
    /// Free-form description (0..=2000 chars).
    pub description: String,
    /// Creation time, UTC milliseconds.
    pub created_at_ms: i64,
    /// Last modification time, UTC milliseconds.
    pub updated_at_ms: i64,
    /// Soft-delete marker; `None` while live.
    pub deleted_at_ms: Option<i64>,
}

/// A library asset row (recording or screenshot).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Asset {
    /// UUIDv7 identifier.
    pub id: String,
    /// Owning project; `None` means a quick capture.
    pub project_id: Option<String>,
    /// Recording or screenshot.
    pub kind: AssetKind,
    /// Display name (trimmed, 1..=200 chars).
    pub name: String,
    /// Library-relative media path (forward slashes only).
    pub rel_path: String,
    /// Cache-relative thumbnail path, when generated.
    pub thumb_rel_path: Option<String>,
    /// File size in bytes.
    pub bytes: u64,
    /// Hex SHA-256 of the media file (64 characters), when hashed.
    pub sha256: Option<String>,
    /// Duration in milliseconds for recordings.
    pub duration_ms: Option<i64>,
    /// Video width in pixels.
    pub width: Option<u32>,
    /// Video height in pixels.
    pub height: Option<u32>,
    /// Frames per second.
    pub fps: Option<f64>,
    /// Video codec name (e.g. `h264`).
    pub vcodec: Option<String>,
    /// Audio codec name (e.g. `aac`), when present.
    pub acodec: Option<String>,
    /// Creation time, UTC milliseconds.
    pub created_at_ms: i64,
    /// Last modification time, UTC milliseconds.
    pub updated_at_ms: i64,
    /// Soft-delete marker; `None` while live.
    pub deleted_at_ms: Option<i64>,
}

/// The persisted non-destructive edit list of one asset.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StoredEdit {
    /// Asset the edit belongs to (primary key).
    pub asset_id: String,
    /// Monotonic revision starting at 1; used for optimistic concurrency.
    pub revision: u64,
    /// Raw EDL JSON (validated by `rustycorder-core`, stored opaquely here).
    pub edl_json: String,
    /// Last save time, UTC milliseconds.
    pub updated_at_ms: i64,
}

/// A row of the `recording_sessions` crash-recovery journal.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RecordingSessionRow {
    /// Session identifier.
    pub id: String,
    /// Planned final asset identifier.
    pub asset_id: String,
    /// Serialized capture plan JSON.
    pub plan_json: String,
    /// Library-relative working directory for segments.
    pub work_dir_rel: String,
    /// JSON array of sealed segment descriptors.
    pub segments_json: String,
    /// One of the session status values enforced by the schema.
    pub status: String,
    /// Failure detail when the session failed.
    pub error: Option<String>,
    /// Start time, UTC milliseconds.
    pub started_at_ms: i64,
    /// End time, UTC milliseconds, once finished.
    pub ended_at_ms: Option<i64>,
}

/// Restricts [`AssetFilter`] to quick captures, one project, or everything.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProjectFilter {
    /// No project condition.
    #[default]
    Any,
    /// Only assets with `project_id IS NULL` (quick captures).
    QuickOnly,
    /// Only assets belonging to the given project id.
    Project(String),
}

/// Query parameters for [`crate::Db::list_assets`] and [`crate::Db::count_assets`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AssetFilter {
    /// Project scope.
    pub project: ProjectFilter,
    /// Optional kind restriction.
    pub kind: Option<AssetKind>,
    /// Case-insensitive literal substring match on `name` (`%`, `_`, `\` are literal).
    pub search: Option<String>,
    /// Include soft-deleted assets when true.
    pub include_deleted: bool,
    /// Page size; `0` means [`DEFAULT_ASSET_LIMIT`], values above [`MAX_ASSET_LIMIT`] clamp to it.
    pub limit: u32,
    /// Rows to skip; ignored by `count_assets`.
    pub offset: u32,
}

impl Default for AssetFilter {
    fn default() -> Self {
        Self {
            project: ProjectFilter::Any,
            kind: None,
            search: None,
            include_deleted: false,
            limit: DEFAULT_ASSET_LIMIT,
            offset: 0,
        }
    }
}

/// Trims and validates a project name (1..=120 chars) and returns the trimmed form.
pub fn normalize_project_name(name: &str) -> Result<&str, StoreError> {
    let trimmed = check_name(name, MAX_PROJECT_NAME_CHARS, "project name")?;
    Ok(trimmed)
}

/// Trims and validates an asset name (1..=200 chars) and returns the trimmed form.
pub fn normalize_asset_name(name: &str) -> Result<&str, StoreError> {
    let trimmed = check_name(name, MAX_ASSET_NAME_CHARS, "asset name")?;
    Ok(trimmed)
}

fn check_name<'a>(name: &'a str, max_chars: usize, what: &str) -> Result<&'a str, StoreError> {
    let trimmed = name.trim();
    if trimmed.is_empty() {
        return Err(StoreError::InvalidInput(format!(
            "{what} must not be empty"
        )));
    }
    if trimmed.chars().count() > max_chars {
        return Err(StoreError::InvalidInput(format!(
            "{what} must be at most {max_chars} characters"
        )));
    }
    Ok(trimmed)
}

/// Validates a project description (at most 2000 chars; empty is allowed).
pub fn validate_description(description: &str) -> Result<(), StoreError> {
    if description.chars().count() > MAX_DESCRIPTION_CHARS {
        return Err(StoreError::InvalidInput(format!(
            "project description must be at most {MAX_DESCRIPTION_CHARS} characters"
        )));
    }
    Ok(())
}

/// Validates a settings key (non-blank, at most 100 chars).
pub fn validate_setting_key(key: &str) -> Result<(), StoreError> {
    if key.trim().is_empty() {
        return Err(StoreError::InvalidInput(
            "settings key must not be empty".to_owned(),
        ));
    }
    if key.chars().count() > MAX_SETTING_KEY_CHARS {
        return Err(StoreError::InvalidInput(format!(
            "settings key must be at most {MAX_SETTING_KEY_CHARS} characters"
        )));
    }
    Ok(())
}

/// Validates a library-relative path.
///
/// Rules: non-empty, forward slashes only (no `\`), no drive/stream colon (`:`),
/// no control characters, and no empty, `.` or `..` segments. Leading or trailing
/// slashes are rejected because they produce empty segments.
pub fn validate_rel_path(path: &str) -> Result<(), StoreError> {
    if path.is_empty() {
        return Err(StoreError::InvalidInput(
            "relative path must not be empty".to_owned(),
        ));
    }
    if path
        .chars()
        .any(|c| c == '\\' || c == ':' || c.is_control())
    {
        return Err(StoreError::InvalidInput(format!(
            "relative path must use forward slashes and contain no ':' or control characters: {path:?}"
        )));
    }
    for segment in path.split('/') {
        if segment.is_empty() || segment == "." || segment == ".." {
            return Err(StoreError::InvalidInput(format!(
                "relative path must not contain empty, '.' or '..' segments: {path:?}"
            )));
        }
    }
    Ok(())
}

/// Validates a 64-character SHA-256 hex digest, if present.
pub(crate) fn validate_sha256(sha256: Option<&str>) -> Result<(), StoreError> {
    if let Some(digest) = sha256
        && digest.chars().count() != 64
    {
        return Err(StoreError::InvalidInput(
            "sha256 must be exactly 64 characters".to_owned(),
        ));
    }
    Ok(())
}
