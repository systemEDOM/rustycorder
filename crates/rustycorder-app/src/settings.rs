//! Typed application settings persisted as JSON values in the `settings` table.
//!
//! Settings are read with tolerant defaults: a missing, corrupt or out-of-range value falls back to
//! the built-in default instead of failing the app. Writers validate and clamp before saving.

use std::path::{Path, PathBuf};

use rustycorder_core::{EncoderPreference, Quality};
use rustycorder_store::{Db, StoreError};
use serde::{Deserialize, Serialize};

use crate::paths::AppPaths;

/// Settings key: absolute library root folder.
pub const KEY_LIBRARY_ROOT: &str = "library.root";
/// Settings key: default recording options ([`RecordDefaults`]).
pub const KEY_RECORD_DEFAULTS: &str = "record.defaults";
/// Settings key: general UI/behaviour options ([`GeneralSettings`]).
pub const KEY_GENERAL: &str = "general";
/// Settings key: optional user override for the FFmpeg/FFprobe directory (JSON string).
pub const KEY_FFMPEG_PATH: &str = "ffmpeg.path";

/// Loads the optional FFmpeg directory override (must be absolute; ignored when invalid).
pub fn ffmpeg_path_override(db: &Db) -> Result<Option<PathBuf>, StoreError> {
    let Some(json) = db.get_setting(KEY_FFMPEG_PATH)? else {
        return Ok(None);
    };
    let Ok(raw) = serde_json::from_str::<String>(&json) else {
        return Ok(None);
    };
    let candidate = PathBuf::from(raw.trim());
    if is_absolute_library_path(&candidate) {
        Ok(Some(candidate))
    } else {
        Ok(None)
    }
}

/// Stores or clears the FFmpeg directory override (`None` removes the setting).
pub fn set_ffmpeg_path_override(
    db: &mut Db,
    dir: Option<&Path>,
    now_ms: i64,
) -> Result<(), StoreError> {
    match dir {
        Some(path) if is_absolute_library_path(path) => {
            let value = serde_json::to_string(&path.to_string_lossy().to_string())
                .map_err(|e| StoreError::InvalidInput(format!("settings JSON: {e}")))?;
            db.set_setting(KEY_FFMPEG_PATH, &value, now_ms)
        }
        Some(_) => Err(StoreError::InvalidInput(
            "ffmpeg path must be an absolute path".to_string(),
        )),
        None => {
            db.delete_setting(KEY_FFMPEG_PATH)?;
            Ok(())
        }
    }
}

/// Microphone selection for a recording.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MicChoice {
    /// Use the system default capture device.
    Default,
    /// Record without microphone ("Sin audio").
    None,
    /// A specific WASAPI endpoint id.
    Device(String),
}

/// Defaults for a new recording (quick capture preset).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RecordDefaults {
    pub fps: u32,
    pub quality: Quality,
    pub encoder: EncoderPreference,
    pub cursor: bool,
    pub countdown_s: u32,
    pub mic: MicChoice,
    pub system_audio: bool,
    pub hide_window_while_recording: bool,
}

impl Default for RecordDefaults {
    fn default() -> Self {
        Self {
            fps: 30,
            quality: Quality::Balanced,
            encoder: EncoderPreference::Auto,
            cursor: true,
            countdown_s: 3,
            mic: MicChoice::Default,
            system_audio: false,
            hide_window_while_recording: true,
        }
    }
}

impl RecordDefaults {
    /// Clamps out-of-range values to safe ranges (tolerant read and validating write).
    pub fn clamped(mut self) -> Self {
        if !(10..=120).contains(&self.fps) {
            self.fps = 30;
        }
        self.countdown_s = self.countdown_s.min(10);
        if let MicChoice::Device(id) = &self.mic
            && id.trim().is_empty()
        {
            self.mic = MicChoice::Default;
        }
        self
    }
}

/// General app behaviour.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GeneralSettings {
    /// Closing the main window hides it to the tray instead of quitting.
    pub close_to_tray: bool,
}

impl Default for GeneralSettings {
    fn default() -> Self {
        Self {
            close_to_tray: true,
        }
    }
}

/// Loads record defaults, falling back to built-in defaults for missing/corrupt values.
pub fn load_record_defaults(db: &Db) -> Result<RecordDefaults, StoreError> {
    match db.get_setting(KEY_RECORD_DEFAULTS)? {
        Some(json) => match serde_json::from_str::<RecordDefaults>(&json) {
            Ok(parsed) => Ok(parsed.clamped()),
            Err(_) => Ok(RecordDefaults::default()),
        },
        None => Ok(RecordDefaults::default()),
    }
}

/// Saves record defaults after clamping them to valid ranges.
pub fn save_record_defaults(
    db: &mut Db,
    defaults: &RecordDefaults,
    now_ms: i64,
) -> Result<(), StoreError> {
    let value = serde_json::to_string(&defaults.clone().clamped())
        .map_err(|e| StoreError::InvalidInput(format!("settings JSON: {e}")))?;
    db.set_setting(KEY_RECORD_DEFAULTS, &value, now_ms)
}

/// Loads general settings, falling back to defaults for missing/corrupt values.
pub fn load_general(db: &Db) -> Result<GeneralSettings, StoreError> {
    match db.get_setting(KEY_GENERAL)? {
        Some(json) => Ok(serde_json::from_str::<GeneralSettings>(&json)
            .unwrap_or_else(|_| GeneralSettings::default())),
        None => Ok(GeneralSettings::default()),
    }
}

/// Saves general settings.
pub fn save_general(db: &mut Db, general: &GeneralSettings, now_ms: i64) -> Result<(), StoreError> {
    let value = serde_json::to_string(general)
        .map_err(|e| StoreError::InvalidInput(format!("settings JSON: {e}")))?;
    db.set_setting(KEY_GENERAL, &value, now_ms)
}

/// Resolves the library root: stored setting when it is a usable absolute path, else the default
/// from [`AppPaths`] (installed: `Videos\RustyCorder`; portable: `<data>\library`).
pub fn resolve_library_root(db: &Db, paths: &AppPaths) -> Result<PathBuf, StoreError> {
    if let Some(json) = db.get_setting(KEY_LIBRARY_ROOT)?
        && let Ok(raw) = serde_json::from_str::<String>(&json)
    {
        let trimmed = raw.trim();
        if !trimmed.is_empty() {
            let candidate = PathBuf::from(trimmed);
            if is_absolute_library_path(&candidate) {
                return Ok(candidate);
            }
        }
    }
    Ok(paths.default_library_root.clone())
}

/// Stores the library root. Only absolute, non-empty paths are accepted.
pub fn set_library_root(db: &mut Db, root: &Path, now_ms: i64) -> Result<(), StoreError> {
    if !is_absolute_library_path(root) {
        return Err(StoreError::InvalidInput(
            "library root must be an absolute path".to_string(),
        ));
    }
    let value = serde_json::to_string(&root.to_string_lossy().to_string())
        .map_err(|e| StoreError::InvalidInput(format!("settings JSON: {e}")))?;
    db.set_setting(KEY_LIBRARY_ROOT, &value, now_ms)
}

/// True when `path` is an absolute path with a root/prefix (drive letter or UNC share).
fn is_absolute_library_path(path: &Path) -> bool {
    let raw = path.to_string_lossy();
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return false;
    }
    if path.is_absolute() {
        return true;
    }
    // On Windows, `\foo` is rooted but lacks a drive; require a prefix or UNC.
    path.components().any(|c| {
        matches!(
            c,
            std::path::Component::Prefix(_) | std::path::Component::RootDir
        )
    }) && (path.has_root() || cfg!(windows))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_paths() -> (tempfile::TempDir, AppPaths) {
        let dir = tempfile::tempdir().expect("tempdir");
        let paths = AppPaths::at(dir.path());
        (dir, paths)
    }

    #[test]
    fn defaults_apply_on_empty_db() {
        let db = Db::open_in_memory().expect("db");
        assert_eq!(
            load_record_defaults(&db).unwrap(),
            RecordDefaults::default()
        );
        assert_eq!(load_general(&db).unwrap(), GeneralSettings::default());
        let (_dir, paths) = temp_paths();
        assert_eq!(
            resolve_library_root(&db, &paths).unwrap(),
            paths.default_library_root
        );
        // Empty DB stays usable.
        assert!(db.list_settings().unwrap().is_empty());
    }

    #[test]
    fn record_defaults_round_trip_and_clamp() {
        let mut db = Db::open_in_memory().expect("db");
        let custom = RecordDefaults {
            fps: 60,
            quality: Quality::High,
            encoder: EncoderPreference::Nvenc,
            cursor: false,
            countdown_s: 0,
            mic: MicChoice::Device("mic-id-1".into()),
            system_audio: true,
            hide_window_while_recording: false,
        };
        save_record_defaults(&mut db, &custom, 100).unwrap();
        assert_eq!(load_record_defaults(&db).unwrap(), custom);

        // Out of range values are clamped on save/load.
        let wild = RecordDefaults {
            fps: 5,
            countdown_s: 999,
            mic: MicChoice::Device("   ".into()),
            ..RecordDefaults::default()
        };
        save_record_defaults(&mut db, &wild, 200).unwrap();
        let loaded = load_record_defaults(&db).unwrap();
        assert_eq!(loaded.fps, 30);
        assert_eq!(loaded.countdown_s, 10);
        assert_eq!(loaded.mic, MicChoice::Default);

        // Corrupt stored JSON falls back to defaults.
        db.set_setting(KEY_RECORD_DEFAULTS, "{\"fps\": 30}", 300)
            .unwrap();
        assert_eq!(
            load_record_defaults(&db).unwrap(),
            RecordDefaults::default()
        );
    }

    #[test]
    fn general_and_library_root_round_trip() {
        let mut db = Db::open_in_memory().expect("db");
        let (_dir, paths) = temp_paths();

        save_general(
            &mut db,
            &GeneralSettings {
                close_to_tray: false,
            },
            1,
        )
        .unwrap();
        assert!(!load_general(&db).unwrap().close_to_tray);
        // Valid JSON with the wrong shape falls back to defaults (store rejects non-JSON writes).
        db.set_setting(KEY_GENERAL, "\"not-an-object\"", 2).unwrap();
        assert_eq!(load_general(&db).unwrap(), GeneralSettings::default());

        let lib = std::env::temp_dir().join("rustycorder-test-lib");
        set_library_root(&mut db, &lib, 10).unwrap();
        assert_eq!(resolve_library_root(&db, &paths).unwrap(), lib);

        // Relative / empty values are rejected on write and ignored on read.
        assert!(set_library_root(&mut db, Path::new("relative/lib"), 11).is_err());
        assert!(set_library_root(&mut db, Path::new("  "), 11).is_err());
        db.set_setting(KEY_LIBRARY_ROOT, "\"relative/lib\"", 12)
            .unwrap();
        assert_eq!(
            resolve_library_root(&db, &paths).unwrap(),
            paths.default_library_root
        );
        db.set_setting(KEY_LIBRARY_ROOT, "\"   \"", 13).unwrap();
        assert_eq!(
            resolve_library_root(&db, &paths).unwrap(),
            paths.default_library_root
        );
        db.set_setting(KEY_LIBRARY_ROOT, "123", 14).unwrap();
        assert_eq!(
            resolve_library_root(&db, &paths).unwrap(),
            paths.default_library_root
        );
    }
}
