//! Bundle entry-name rules, media extension families and safe target file stems.

use rustycorder_core::AssetKind;

use crate::error::StoreError;

/// Video extensions allowed for recording media, in both bundle and library.
pub(crate) const VIDEO_EXTS: [&str; 4] = ["mp4", "mkv", "webm", "mov"];
/// Image extensions allowed for screenshot media.
pub(crate) const IMAGE_EXTS: [&str; 4] = ["png", "jpg", "jpeg", "webp"];
/// Longest ZIP entry name accepted, in bytes.
pub(crate) const MAX_ENTRY_NAME_BYTES: usize = 512;
/// Longest file stem produced by [`sanitize_stem`], in characters.
const MAX_STEM_CHARS: usize = 80;
const WINDOWS_FORBIDDEN_CHARS: [char; 9] = ['<', '>', ':', '"', '/', '\\', '|', '?', '*'];
const RESERVED_DEVICE_NAMES: [&str; 22] = [
    "CON", "PRN", "AUX", "NUL", "COM1", "COM2", "COM3", "COM4", "COM5", "COM6", "COM7", "COM8",
    "COM9", "LPT1", "LPT2", "LPT3", "LPT4", "LPT5", "LPT6", "LPT7", "LPT8", "LPT9",
];

/// True when `value` is exactly 64 lowercase hexadecimal characters.
pub(crate) fn is_lower_hex_64(value: &str) -> bool {
    value.len() == 64
        && value
            .bytes()
            .all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

/// Lowercase hexadecimal encoding of `bytes` (no `hex` crate needed).
pub(crate) fn hex_encode(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for &byte in bytes {
        out.push(char::from(HEX[usize::from(byte >> 4)]));
        out.push(char::from(HEX[usize::from(byte & 0x0f)]));
    }
    out
}

/// True when `ext` (lowercase, no dot) belongs to either media family.
pub(crate) fn is_allowed_media_ext(ext: &str) -> bool {
    VIDEO_EXTS.contains(&ext) || IMAGE_EXTS.contains(&ext)
}

/// True when `ext` is a valid media extension for an asset of `kind`.
pub(crate) fn ext_matches_kind(kind: AssetKind, ext: &str) -> bool {
    match kind {
        AssetKind::Recording => VIDEO_EXTS.contains(&ext),
        AssetKind::Screenshot => IMAGE_EXTS.contains(&ext),
    }
}

/// Parses `media/<64 lowercase hex>.<allowed ext>`.
pub(crate) fn parse_media_path(path: &str) -> Option<(&str, &str)> {
    let rest = path.strip_prefix("media/")?;
    let (hash, ext) = rest.split_once('.')?;
    (is_lower_hex_64(hash) && is_allowed_media_ext(ext)).then_some((hash, ext))
}

/// Parses `thumbnails/<64 lowercase hex>.jpg` (cache entries; validated, never extracted).
pub(crate) fn parse_thumbnail_path(path: &str) -> Option<&str> {
    let hash = path.strip_prefix("thumbnails/")?.strip_suffix(".jpg")?;
    is_lower_hex_64(hash).then_some(hash)
}

/// Entry kind derived from an already path-validated entry name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum EntryKind {
    Manifest,
    Export,
    Media { hash: String, ext: String },
    Thumbnail,
}

/// Classifies an entry name against the v1 allowlist; `None` means `unexpected_entry`.
pub(crate) fn classify_entry_name(name: &str) -> Option<EntryKind> {
    match name {
        "manifest.json" => Some(EntryKind::Manifest),
        "data/export.json" => Some(EntryKind::Export),
        other => {
            if let Some((hash, ext)) = parse_media_path(other) {
                Some(EntryKind::Media {
                    hash: hash.to_owned(),
                    ext: ext.to_owned(),
                })
            } else if parse_thumbnail_path(other).is_some() {
                Some(EntryKind::Thumbnail)
            } else {
                None
            }
        }
    }
}

/// Validates a raw ZIP entry name as a relative, forward-slash-only, traversal-free path.
///
/// Rejects non-UTF-8 names, leading `/`, backslashes, `:` (drive/ADS), control
/// characters (including NUL), empty/`.`/`..` segments and names over 512 bytes.
pub(crate) fn check_entry_name(raw: &[u8]) -> Result<&str, StoreError> {
    let name = std::str::from_utf8(raw)
        .map_err(|_| StoreError::bundle("zip_slip", "entry name is not valid UTF-8"))?;
    if name.is_empty() || name.len() > MAX_ENTRY_NAME_BYTES {
        return Err(StoreError::bundle(
            "zip_slip",
            format!(
                "entry name length {} is outside 1..={MAX_ENTRY_NAME_BYTES}",
                name.len()
            ),
        ));
    }
    if name.starts_with('/') {
        return Err(StoreError::bundle(
            "zip_slip",
            format!("entry name '{name}' is absolute"),
        ));
    }
    if name.contains('\\') || name.contains(':') {
        return Err(StoreError::bundle(
            "zip_slip",
            format!("entry name '{name}' contains a backslash or ':'"),
        ));
    }
    if name.chars().any(char::is_control) {
        return Err(StoreError::bundle(
            "zip_slip",
            format!("entry name '{name:?}' contains control characters"),
        ));
    }
    for segment in name.split('/') {
        if segment.is_empty() || segment == "." || segment == ".." {
            return Err(StoreError::bundle(
                "zip_slip",
                format!("entry name '{name}' contains an empty, '.' or '..' segment"),
            ));
        }
    }
    Ok(name)
}

/// Turns an untrusted display name into a safe single Windows file stem.
///
/// Replaces `<>:"/\|?*` and control characters with `_`, trims trailing dots
/// and spaces, prefixes `_` when the base name is a reserved DOS device
/// (`CON`, `PRN`, `AUX`, `NUL`, `COM1-9`, `LPT1-9`), truncates to 80 chars and
/// falls back to `fallback` (`"recording"` / `"screenshot"`) when nothing is left.
pub(crate) fn sanitize_stem(name: &str, fallback: &str) -> String {
    let mut cleaned: String = name
        .chars()
        .map(|c| {
            if c.is_control() || WINDOWS_FORBIDDEN_CHARS.contains(&c) {
                '_'
            } else {
                c
            }
        })
        .collect();
    trim_trailing_dots_and_spaces(&mut cleaned);
    if cleaned.is_empty() {
        return fallback.to_owned();
    }
    if is_reserved_device_name(&cleaned) {
        cleaned.insert(0, '_');
    }
    let mut capped: String = cleaned.chars().take(MAX_STEM_CHARS).collect();
    trim_trailing_dots_and_spaces(&mut capped);
    if capped.is_empty() {
        fallback.to_owned()
    } else {
        capped
    }
}

fn trim_trailing_dots_and_spaces(value: &mut String) {
    let keep = value.trim_end_matches([' ', '.']).len();
    value.truncate(keep);
}

fn is_reserved_device_name(stem: &str) -> bool {
    let base = stem.split('.').next().unwrap_or("").trim_end_matches(' ');
    RESERVED_DEVICE_NAMES.contains(&base.to_ascii_uppercase().as_str())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sanitize_stem_neutralizes_unsafe_names() {
        assert_eq!(sanitize_stem("Grabación 1", "recording"), "Grabación 1");
        assert_eq!(
            sanitize_stem("a<b>c:d\"e/f\\g|h?i*j", "recording"),
            "a_b_c_d_e_f_g_h_i_j"
        );
        assert_eq!(sanitize_stem("clip...  ", "recording"), "clip");
        assert_eq!(sanitize_stem("...", "recording"), "recording");
        assert_eq!(sanitize_stem("   ", "screenshot"), "screenshot");
        assert_eq!(sanitize_stem("", "screenshot"), "screenshot");
        assert_eq!(sanitize_stem("a\u{0007}b\nc\0d", "screenshot"), "a_b_c_d");
        assert_eq!(sanitize_stem(".hidden", "screenshot"), ".hidden");
    }

    #[test]
    fn sanitize_stem_avoids_reserved_windows_device_names() {
        assert_eq!(sanitize_stem("CON", "recording"), "_CON");
        assert_eq!(sanitize_stem("con", "recording"), "_con");
        assert_eq!(sanitize_stem("PRN", "recording"), "_PRN");
        assert_eq!(sanitize_stem("AUX", "recording"), "_AUX");
        assert_eq!(sanitize_stem("NUL.txt", "recording"), "_NUL.txt");
        assert_eq!(sanitize_stem("COM1.notes", "recording"), "_COM1.notes");
        assert_eq!(sanitize_stem("LPT9", "recording"), "_LPT9");
        assert_eq!(sanitize_stem("COM0", "recording"), "COM0");
        assert_eq!(sanitize_stem("CONSOLE", "recording"), "CONSOLE");
    }

    #[test]
    fn sanitize_stem_caps_length_and_trims_exposed_dots() {
        let long = sanitize_stem(&"x".repeat(120), "recording");
        assert_eq!(long.chars().count(), 80);
        assert_eq!(long, "x".repeat(80));

        let with_dots = sanitize_stem(&format!("{}...", "a".repeat(78)), "recording");
        assert_eq!(with_dots, "a".repeat(78));

        let unicode = sanitize_stem(&"ñ".repeat(90), "screenshot");
        assert_eq!(unicode.chars().count(), 80);
    }

    #[test]
    fn entry_name_checks_and_classification() {
        for bad in [
            &b""[..],
            b"/abs.mp4",
            b"../evil.mkv",
            b"a/../b",
            b"a/./b",
            b"a//b",
            b"a\\b",
            b"a:b",
            b"a\0b",
            b"a\nb",
            b"trailing/",
        ] {
            let err = check_entry_name(bad).expect_err("unsafe name must be rejected");
            assert!(
                matches!(
                    err,
                    StoreError::Bundle {
                        code: "zip_slip",
                        ..
                    }
                ),
                "unexpected error for {bad:?}: {err:?}"
            );
        }
        assert!(check_entry_name(&[0xff, 0xfe]).is_err());
        let too_long = "a".repeat(MAX_ENTRY_NAME_BYTES + 1);
        assert!(check_entry_name(too_long.as_bytes()).is_err());

        assert_eq!(
            check_entry_name(b"data/export.json").unwrap(),
            "data/export.json"
        );
        let hex = "a".repeat(64);
        assert!(matches!(
            classify_entry_name(&format!("media/{hex}.mp4")),
            Some(EntryKind::Media { .. })
        ));
        assert!(matches!(
            classify_entry_name(&format!("thumbnails/{hex}.jpg")),
            Some(EntryKind::Thumbnail)
        ));
        assert!(classify_entry_name(&format!("media/{}.mp4", hex.to_uppercase())).is_none());
        assert!(classify_entry_name(&format!("media/{}.exe", "a".repeat(64))).is_none());
        assert!(classify_entry_name(&format!("media/{}.mp4", "a".repeat(63))).is_none());
        assert!(classify_entry_name("extra.txt").is_none());
        assert_eq!(hex_encode(&[0x00, 0x0f, 0xa5, 0xff]), "000fa5ff");
    }
}
