//! Library folder layout, default asset names and file-name safety helpers.
//!
//! Layout (library-relative, forward slashes; see `docs/data-formats.md` §1):
//! `recordings/<asset-id>/<slug>.mp4`, `recordings/<asset-id>/work/seg-0001.mkv` (working files
//! kept for edits/recovery), `screenshots/Screenshot_YYYY-MM-DD_HH-MM-SS.png`, `trash/<asset-id>/…`.
//! Names derive from the asset id or a sanitized display name, never from raw user input.

use std::path::{Component, Path, PathBuf};

use rustycorder_core::LocalStamp;
use sha2::{Digest, Sha256};

use crate::error::AppError;

/// Folder for recordings (one sub-folder per asset id).
pub const RECORDINGS_DIR: &str = "recordings";
/// Folder for screenshots.
pub const SCREENSHOTS_DIR: &str = "screenshots";
/// Folder for soft-deleted files awaiting purge.
pub const TRASH_DIR: &str = "trash";
/// Sub-folder holding working files (segments, webcam track, concat list).
pub const WORK_DIR: &str = "work";

const MAX_STEM_CHARS: usize = 80;
const RESERVED_STEMS: &[&str] = &[
    "CON", "PRN", "AUX", "NUL", "COM1", "COM2", "COM3", "COM4", "COM5", "COM6", "COM7", "COM8",
    "COM9", "LPT1", "LPT2", "LPT3", "LPT4", "LPT5", "LPT6", "LPT7", "LPT8", "LPT9",
];

/// Default display name for a new recording (also its library title).
pub fn default_recording_name(stamp: &LocalStamp) -> String {
    format!("Recording {}", stamp.display())
}

/// Default display name for a new screenshot.
pub fn default_screenshot_name(stamp: &LocalStamp) -> String {
    format!("Screenshot {}", stamp.display())
}

/// Safe file stem for a recording's final MP4: sanitize the asset name; never empty, never a
/// Windows reserved device name, at most 80 characters.
pub fn recording_file_stem(asset_name: &str) -> String {
    sanitize_stem(asset_name, "recording")
}

/// Screenshot file stem `Screenshot_YYYY-MM-DD_HH-MM-SS`.
pub fn screenshot_file_stem(stamp: &LocalStamp) -> String {
    format!("Screenshot_{}", stamp.file_stamp())
}

/// Sanitizes arbitrary text into a Windows-safe file stem.
pub fn sanitize_stem(input: &str, fallback: &str) -> String {
    let mut out = String::with_capacity(input.len().min(MAX_STEM_CHARS));
    for ch in input.chars() {
        if out.chars().count() >= MAX_STEM_CHARS {
            break;
        }
        let bad =
            ch.is_control() || matches!(ch, '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*');
        out.push(if bad { '_' } else { ch });
    }
    let trimmed = out.trim().trim_end_matches(['.', ' ']).trim();
    let mut candidate = if trimmed.is_empty() {
        fallback.to_string()
    } else {
        trimmed.to_string()
    };
    let upper = candidate.to_ascii_uppercase();
    if RESERVED_STEMS.contains(&upper.as_str()) {
        candidate.insert(0, '_');
    }
    candidate
}

/// Library-relative working folder of a recording: `recordings/<id>/work`.
pub fn recording_work_dir_rel(asset_id: &str) -> String {
    format!("{RECORDINGS_DIR}/{asset_id}/{WORK_DIR}")
}

/// Library-relative final MP4 path: `recordings/<id>/<slug>.mp4`.
pub fn recording_final_rel(asset_id: &str, asset_name: &str) -> String {
    format!(
        "{RECORDINGS_DIR}/{asset_id}/{}.mp4",
        recording_file_stem(asset_name)
    )
}

/// Library-relative path of the final MP4 inside the asset folder with an explicit file name
/// (used when the asset is renamed and the file is renamed alongside).
pub fn recording_video_rel(asset_id: &str, file_name: &str) -> String {
    format!("{RECORDINGS_DIR}/{asset_id}/{file_name}")
}

/// File name of segment `index` (1-based) inside the work folder.
pub fn segment_file_name(index: u32) -> String {
    format!("seg-{index:04}.mkv")
}

/// File name of the concat list inside the work folder.
pub const CONCAT_LIST_NAME: &str = "concat.txt";

/// File name of the optional webcam track inside the work folder.
pub const CAMERA_TRACK_NAME: &str = "cam.mkv";

/// Library-relative screenshot path for a stamp, avoiding collisions with existing files
/// (`Screenshot_….png`, then `…-2.png`, `…-3.png`, …). `exists` receives the candidate
/// library-relative path.
pub fn unique_screenshot_rel(stamp: &LocalStamp, mut exists: impl FnMut(&str) -> bool) -> String {
    let stem = screenshot_file_stem(stamp);
    let first = format!("{SCREENSHOTS_DIR}/{stem}.png");
    if !exists(&first) {
        return first;
    }
    for n in 2..=u32::MAX {
        let candidate = format!("{SCREENSHOTS_DIR}/{stem}-{n}.png");
        if !exists(&candidate) {
            return candidate;
        }
    }
    unreachable!("u32 counter exhausted")
}

/// Joins a library-relative path onto the library root, rejecting absolute paths, drive/-UNC
/// prefixes, `:` (alternate data streams), backslashes, empty/`.`/`..` segments and NUL.
pub fn resolve_in_library(library_root: &Path, rel: &str) -> Result<PathBuf, AppError> {
    if !is_safe_rel_path(rel) {
        return Err(AppError::InvalidInput(format!(
            "unsafe library-relative path: {rel:?}"
        )));
    }
    let mut path = library_root.to_path_buf();
    for segment in rel.split('/') {
        path.push(segment);
    }
    Ok(path)
}

/// Validation rule for library-relative paths (also used by bundle import and the store).
pub fn is_safe_rel_path(rel: &str) -> bool {
    if rel.is_empty() || rel.len() > 512 || rel.starts_with('/') || rel.contains('\\') {
        return false;
    }
    if rel.contains(':') || rel.contains('\0') {
        return false;
    }
    rel.split('/')
        .all(|seg| !seg.is_empty() && seg != "." && seg != "..")
}

/// True when `path` is strictly inside `root` after lexical normalization (no symlink resolution).
pub fn is_within(root: &Path, path: &Path) -> bool {
    fn normalize(path: &Path) -> Option<PathBuf> {
        let mut out = PathBuf::new();
        for comp in path.components() {
            match comp {
                Component::CurDir => {}
                Component::ParentDir => {
                    if !out.pop() {
                        return None;
                    }
                }
                other => out.push(other.as_os_str()),
            }
        }
        Some(out)
    }
    let (Some(root_n), Some(path_n)) = (normalize(root), normalize(path)) else {
        return false;
    };
    match path_n.strip_prefix(&root_n) {
        Ok(rel) => {
            let rel = rel.to_string_lossy().replace('\\', "/");
            !rel.is_empty() && is_safe_rel_path(&rel)
        }
        Err(_) => false,
    }
}

/// Crops a straight RGBA image to `(x, y, w, h)` in image pixels. Bounds are validated; the
/// result is a new tightly packed RGBA buffer.
pub fn crop_rgba(
    image: &rustycorder_capture::ScreenImage,
    x: u32,
    y: u32,
    w: u32,
    h: u32,
) -> Result<rustycorder_capture::ScreenImage, AppError> {
    use rustycorder_capture::ScreenImage;
    if w == 0 || h == 0 || w > 32768 || h > 32768 {
        return Err(AppError::InvalidInput(format!("invalid crop size {w}x{h}")));
    }
    let right = u64::from(x) + u64::from(w);
    let bottom = u64::from(y) + u64::from(h);
    if right > u64::from(image.width) || bottom > u64::from(image.height) {
        return Err(AppError::InvalidInput(format!(
            "crop {w}x{h}+{x}+{y} exceeds image {}x{}",
            image.width, image.height
        )));
    }
    let stride = usize::try_from(image.width)
        .ok()
        .and_then(|v| v.checked_mul(4))
        .ok_or_else(|| AppError::InvalidInput("image width overflow".into()))?;
    let expected = stride
        .checked_mul(image.height as usize)
        .ok_or_else(|| AppError::InvalidInput("image size overflow".into()))?;
    if image.rgba.len() != expected {
        return Err(AppError::InvalidInput("image buffer size mismatch".into()));
    }
    let row_bytes = w as usize * 4;
    let mut out = Vec::with_capacity(row_bytes * h as usize);
    for row in y..y + h {
        let start = row as usize * stride + x as usize * 4;
        out.extend_from_slice(&image.rgba[start..start + row_bytes]);
    }
    Ok(ScreenImage {
        width: w,
        height: h,
        rgba: out,
    })
}

/// Computes the lowercase SHA-256 of a file (streamed, no full-file buffer).
pub fn sha256_file(path: &Path) -> Result<String, AppError> {
    use std::io::Read;
    let mut file = std::fs::File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 64 * 1024];
    loop {
        let n = file.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    let digest = hasher.finalize();
    let mut hex = String::with_capacity(64);
    for byte in digest {
        use std::fmt::Write as _;
        let _ = write!(&mut hex, "{byte:02x}");
    }
    Ok(hex)
}

/// SHA-256 of a byte slice as lowercase hex.
pub fn sha256_hex(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    let mut hex = String::with_capacity(64);
    for byte in digest {
        use std::fmt::Write as _;
        let _ = write!(&mut hex, "{byte:02x}");
    }
    hex
}
