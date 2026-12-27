//! Data-directory resolution for RustyCorder.
//!
//! - Installed: `%LOCALAPPDATA%\RustyCorder\` for DB, thumbnails and logs; the default library root is
//!   `%USERPROFILE%\Videos\RustyCorder` (user-configurable in settings).
//! - Portable: when `portable.txt` exists beside the executable, or a writable `data\` folder sits beside it,
//!   everything lives under `<exe_dir>\data\` (default library `<data>\library`).
//! - `RUSTYCORDER_DATA_DIR` overrides the data dir for tests/dev only (never for production flows).

use std::path::{Path, PathBuf};

/// Folder name used under `%LOCALAPPDATA%`.
pub const APP_DIR_NAME: &str = "RustyCorder";
/// Environment override for the data dir (tests and headless tools only).
pub const ENV_DATA_DIR: &str = "RUSTYCORDER_DATA_DIR";
/// Marker file that forces portable mode when placed beside the executable.
pub const PORTABLE_MARKER: &str = "portable.txt";
/// Library folder name under the data dir (portable) or user profile (installed).
pub const LIBRARY_DIR_NAME: &str = "RustyCorder";

/// Resolved data locations. All paths are absolute after [`AppPaths::discover`] or are rooted at the
/// directory passed to [`AppPaths::at`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppPaths {
    /// Data root: SQLite DB, thumbnails cache and logs.
    pub root: PathBuf,
    /// True when running from a portable folder (`portable.txt` / `data\` beside the exe).
    pub portable: bool,
    /// SQLite database file.
    pub db_path: PathBuf,
    /// Cache folder for library thumbnails (regenerable).
    pub thumbnails_dir: PathBuf,
    /// Log folder.
    pub logs_dir: PathBuf,
    /// Library root used when the setting `library.root` has not been stored yet.
    pub default_library_root: PathBuf,
}

impl AppPaths {
    /// Paths rooted at an explicit data directory (tests, `RUSTYCORDER_DATA_DIR`, headless `--data-dir`).
    /// The default library root is `<root>/library`.
    pub fn at(root: impl Into<PathBuf>) -> Self {
        let root = root.into();
        Self {
            db_path: root.join("rustycorder.db"),
            thumbnails_dir: root.join("thumbnails"),
            logs_dir: root.join("logs"),
            default_library_root: root.join("library"),
            portable: false,
            root,
        }
    }

    /// Discovers paths from environment and the running executable (see module docs).
    pub fn discover() -> Self {
        if let Some(dir) = std::env::var_os(ENV_DATA_DIR).filter(|v| !v.is_empty()) {
            return Self::at(PathBuf::from(dir));
        }
        let exe_dir = std::env::current_exe()
            .ok()
            .and_then(|p| p.parent().map(Path::to_path_buf));
        let local_app_data = std::env::var_os("LOCALAPPDATA")
            .filter(|v| !v.is_empty())
            .map(PathBuf::from);
        let user_profile = std::env::var_os("USERPROFILE")
            .filter(|v| !v.is_empty())
            .map(PathBuf::from);
        Self::discover_from(
            exe_dir.as_deref(),
            local_app_data.as_deref(),
            user_profile.as_deref(),
        )
    }

    /// Pure discovery used by [`AppPaths::discover`] and unit tests.
    pub fn discover_from(
        exe_dir: Option<&Path>,
        local_app_data: Option<&Path>,
        user_profile: Option<&Path>,
    ) -> Self {
        if let Some(dir) = exe_dir {
            let marker = dir.join(PORTABLE_MARKER);
            let data_dir = dir.join("data");
            let portable = marker.is_file() || (data_dir.is_dir() && is_writable_dir(&data_dir));
            if portable {
                let root = data_dir;
                return Self {
                    db_path: root.join("rustycorder.db"),
                    thumbnails_dir: root.join("thumbnails"),
                    logs_dir: root.join("logs"),
                    default_library_root: root.join("library"),
                    portable: true,
                    root,
                };
            }
        }
        let root = local_app_data
            .map(|base| base.join(APP_DIR_NAME))
            .or_else(|| user_profile.map(|p| p.join("AppData").join("Local").join(APP_DIR_NAME)))
            .unwrap_or_else(|| PathBuf::from(".").join(APP_DIR_NAME));
        let default_library_root = user_profile
            .map(|p| p.join("Videos").join(LIBRARY_DIR_NAME))
            .unwrap_or_else(|| root.join("library"));
        Self {
            db_path: root.join("rustycorder.db"),
            thumbnails_dir: root.join("thumbnails"),
            logs_dir: root.join("logs"),
            default_library_root,
            portable: false,
            root,
        }
    }

    /// Creates the data folders (root, thumbnails, logs) if missing.
    pub fn ensure_dirs(&self) -> std::io::Result<()> {
        std::fs::create_dir_all(&self.root)?;
        std::fs::create_dir_all(&self.thumbnails_dir)?;
        std::fs::create_dir_all(&self.logs_dir)?;
        Ok(())
    }
}

/// Checks whether a directory accepts a new file (used to decide portable mode).
fn is_writable_dir(dir: &Path) -> bool {
    let probe = dir.join(format!(".write-probe-{}", std::process::id()));
    match std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&probe)
    {
        Ok(_) => {
            let _ = std::fs::remove_file(&probe);
            true
        }
        Err(_) => false,
    }
}
