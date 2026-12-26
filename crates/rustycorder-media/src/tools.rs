//! Locating and version-checking the FFmpeg/FFprobe sidecar binaries.
//!
//! Resolution order (docs/architecture.md §11): bundled `ffmpeg/` beside the
//! app → user-configured override path → `PATH`. Each candidate must contain
//! both `ffmpeg.exe` and `ffprobe.exe` in the same directory and both must
//! report a major version of at least [`MIN_FFMPEG_MAJOR`]. The app never
//! silently falls back to a different binary than the one returned here.

use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};
use std::time::Duration;

use crate::error::MediaError;
use crate::process::run_capture;

/// Minimum FFmpeg major version required by the capture/encode recipes
/// (`gfxcapture`, verified on 9.0.2).
pub const MIN_FFMPEG_MAJOR: u32 = 9;

/// Time budget for a single `-version` call.
const VERSION_TIMEOUT: Duration = Duration::from_secs(5);

const FFMPEG_EXE: &str = "ffmpeg.exe";
const FFPROBE_EXE: &str = "ffprobe.exe";

/// A located, version-checked FFmpeg + FFprobe pair.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FfmpegTools {
    /// Absolute or PATH-resolved path to `ffmpeg.exe`.
    pub ffmpeg: PathBuf,
    /// Path to the sibling `ffprobe.exe` from the same candidate directory.
    pub ffprobe: PathBuf,
    /// Numeric version without build suffix (for example `9.0.2`).
    pub version: String,
    /// Major version parsed from the first line of `ffmpeg -version`.
    pub major: u32,
}

/// Inputs for [`FfmpegTools::locate`] besides `PATH`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FfmpegSearch {
    /// Directory shipped with the app that should contain both binaries.
    pub bundled_dir: Option<PathBuf>,
    /// User-configured path: either a directory containing both binaries or a
    /// path to `ffmpeg.exe` (whose sibling `ffprobe.exe` is used).
    pub override_path: Option<PathBuf>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Candidate {
    origin: &'static str,
    ffmpeg: PathBuf,
    ffprobe: PathBuf,
}

impl Candidate {
    fn label(&self) -> String {
        format!("{} {}", self.origin, self.ffmpeg.display())
    }
}

/// Parses the first line of `ffmpeg -version` / `ffprobe -version`.
///
/// Accepts `ffmpeg version <x.y[.z]>[-suffix] ...` (and the `ffprobe` variant)
/// and returns the numeric version without the build suffix plus its major
/// number. Date/git builds whose version token is not numeric (`n7.1`,
/// `git-2024-...`, `N-116297-...`) return `None`.
pub fn parse_ffmpeg_version(output: &str) -> Option<(String, u32)> {
    let first_line = output.lines().next()?.trim();
    let mut tokens = first_line.split_whitespace();
    let program = tokens.next()?;
    if program != "ffmpeg" && program != "ffprobe" {
        return None;
    }
    if tokens.next()? != "version" {
        return None;
    }
    let raw = tokens.next()?;
    // gyan.dev/essentials builds append a build suffix after a dash:
    // `9.0.2-full_build-www.gyan.dev` -> `9.0.2`.
    let numeric = raw.split('-').next()?;
    let mut parts = numeric.split('.');
    let major_text = parts.next()?;
    let mut all_valid = !major_text.is_empty() && major_text.bytes().all(|b| b.is_ascii_digit());
    for part in parts {
        if part.is_empty() || !part.bytes().all(|b| b.is_ascii_digit()) {
            all_valid = false;
            break;
        }
    }
    if !all_valid {
        return None;
    }
    let major = major_text.parse::<u32>().ok()?;
    Some((numeric.to_string(), major))
}

impl FfmpegTools {
    /// Finds the first candidate pair that exists, responds and meets
    /// [`MIN_FFMPEG_MAJOR`] for both binaries.
    ///
    /// Errors are values: [`MediaError::FfmpegTooOld`] wins when an existing
    /// candidate is too old but nothing usable was found, then
    /// [`MediaError::FfprobeNotFound`] when a usable `ffmpeg` lacked its sibling
    /// `ffprobe`, otherwise [`MediaError::FfmpegNotFound`] with every location
    /// that was tried.
    pub fn locate(search: &FfmpegSearch) -> Result<Self, MediaError> {
        let path_var = std::env::var_os("PATH");
        let candidates = candidate_pairs(search, path_var.as_deref());

        let mut searched = Vec::with_capacity(candidates.len());
        let mut too_old: Option<String> = None;
        let mut missing_probe = false;

        for candidate in candidates {
            searched.push(candidate.label());
            if !candidate.ffmpeg.is_file() {
                continue;
            }
            let Some((version, major)) = probe_version(&candidate.ffmpeg) else {
                continue;
            };
            if major < MIN_FFMPEG_MAJOR {
                too_old.get_or_insert(version);
                continue;
            }
            if !candidate.ffprobe.is_file() {
                missing_probe = true;
                continue;
            }
            let Some((probe_version, probe_major)) = probe_version(&candidate.ffprobe) else {
                continue;
            };
            if probe_major < MIN_FFMPEG_MAJOR {
                too_old.get_or_insert(probe_version);
                continue;
            }
            return Ok(Self {
                ffmpeg: candidate.ffmpeg,
                ffprobe: candidate.ffprobe,
                version,
                major,
            });
        }

        if let Some(found) = too_old {
            return Err(MediaError::FfmpegTooOld {
                found,
                minimum: MIN_FFMPEG_MAJOR,
            });
        }
        if missing_probe {
            return Err(MediaError::FfprobeNotFound);
        }
        Err(MediaError::FfmpegNotFound { searched })
    }
}

/// Runs `<binary> -version` and parses the first line.
fn probe_version(binary: &Path) -> Option<(String, u32)> {
    let output = run_capture(binary, &[OsString::from("-version")], VERSION_TIMEOUT).ok()?;
    if !output.status.success() {
        return None;
    }
    let stdout = String::from_utf8_lossy(&output.stdout);
    parse_ffmpeg_version(&stdout)
}

/// Builds the ordered candidate list: bundled → override → every `PATH` entry.
fn candidate_pairs(search: &FfmpegSearch, path_var: Option<&OsStr>) -> Vec<Candidate> {
    let mut candidates = Vec::new();
    if let Some(dir) = &search.bundled_dir {
        candidates.push(Candidate {
            origin: "bundled",
            ffmpeg: dir.join(FFMPEG_EXE),
            ffprobe: dir.join(FFPROBE_EXE),
        });
    }
    if let Some(path) = &search.override_path {
        let (ffmpeg, ffprobe) = override_pair(path);
        candidates.push(Candidate {
            origin: "override",
            ffmpeg,
            ffprobe,
        });
    }
    if let Some(path_var) = path_var {
        for dir in std::env::split_paths(path_var) {
            if dir.as_os_str().is_empty() {
                continue;
            }
            candidates.push(Candidate {
                origin: "PATH",
                ffmpeg: dir.join(FFMPEG_EXE),
                ffprobe: dir.join(FFPROBE_EXE),
            });
        }
    }
    candidates
}

/// Resolves an override path to an `(ffmpeg, ffprobe)` pair.
///
/// A path to an existing file or to a name ending in `.exe` is treated as the
/// ffmpeg binary and looks for `ffprobe.exe` beside it; anything else is
/// treated as a directory that contains both binaries.
fn override_pair(path: &Path) -> (PathBuf, PathBuf) {
    let looks_like_binary = path.is_file()
        || (!path.is_dir()
            && path
                .extension()
                .is_some_and(|ext| ext.eq_ignore_ascii_case("exe")));
    if looks_like_binary {
        let sibling = path
            .parent()
            .filter(|parent| !parent.as_os_str().is_empty())
            .map_or_else(
                || PathBuf::from(FFPROBE_EXE),
                |parent| parent.join(FFPROBE_EXE),
            );
        (path.to_path_buf(), sibling)
    } else {
        (path.join(FFMPEG_EXE), path.join(FFPROBE_EXE))
    }
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;

    #[test]
    fn candidates_follow_bundled_override_path_order() {
        let search = FfmpegSearch {
            bundled_dir: Some(PathBuf::from(r"C:\app\ffmpeg")),
            override_path: Some(PathBuf::from(r"C:\tools\ffmpeg\ffmpeg.exe")),
        };
        let path_var = OsStr::new(r"C:\Windows\system32;C:\ffmpeg\bin");
        let candidates = candidate_pairs(&search, Some(path_var));
        assert_eq!(candidates.len(), 4);
        let pairs: Vec<(PathBuf, PathBuf)> = candidates
            .iter()
            .map(|c| (c.ffmpeg.clone(), c.ffprobe.clone()))
            .collect();
        assert_eq!(
            pairs,
            vec![
                (
                    PathBuf::from(r"C:\app\ffmpeg\ffmpeg.exe"),
                    PathBuf::from(r"C:\app\ffmpeg\ffprobe.exe"),
                ),
                (
                    PathBuf::from(r"C:\tools\ffmpeg\ffmpeg.exe"),
                    PathBuf::from(r"C:\tools\ffmpeg\ffprobe.exe"),
                ),
                (
                    PathBuf::from(r"C:\Windows\system32\ffmpeg.exe"),
                    PathBuf::from(r"C:\Windows\system32\ffprobe.exe"),
                ),
                (
                    PathBuf::from(r"C:\ffmpeg\bin\ffmpeg.exe"),
                    PathBuf::from(r"C:\ffmpeg\bin\ffprobe.exe"),
                ),
            ]
        );
        let origins: Vec<&str> = candidates.iter().map(|c| c.origin).collect();
        assert_eq!(origins, vec!["bundled", "override", "PATH", "PATH"]);
    }

    #[test]
    fn override_directory_and_missing_exe_use_directory_form() {
        assert_eq!(
            override_pair(Path::new(r"C:\tools\ffmpeg")),
            (
                PathBuf::from(r"C:\tools\ffmpeg\ffmpeg.exe"),
                PathBuf::from(r"C:\tools\ffmpeg\ffprobe.exe"),
            )
        );
        assert_eq!(
            override_pair(Path::new(r"C:\tools\ffmpeg\not-there.exe")),
            (
                PathBuf::from(r"C:\tools\ffmpeg\not-there.exe"),
                PathBuf::from(r"C:\tools\ffmpeg\ffprobe.exe"),
            )
        );
    }

    #[test]
    fn empty_path_entries_are_skipped() {
        let search = FfmpegSearch::default();
        let path_var = std::env::join_paths(["", r"C:\ffmpeg", ""]).expect("join PATH");
        let candidates = candidate_pairs(&search, Some(path_var.as_os_str()));
        assert_eq!(candidates.len(), 1);
        assert_eq!(candidates[0].ffmpeg, PathBuf::from(r"C:\ffmpeg\ffmpeg.exe"));
    }
}
