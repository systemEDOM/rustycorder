//! Unit tests for library naming/path helpers and hashing.

use std::path::Path;

use rustycorder_app::library::{
    CAMERA_TRACK_NAME, CONCAT_LIST_NAME, default_recording_name, default_screenshot_name,
    is_safe_rel_path, is_within, recording_file_stem, recording_final_rel, recording_work_dir_rel,
    resolve_in_library, sanitize_stem, screenshot_file_stem, segment_file_name, sha256_file,
    sha256_hex, unique_screenshot_rel,
};
use rustycorder_core::LocalStamp;

fn stamp() -> LocalStamp {
    LocalStamp {
        year: 2026,
        month: 12,
        day: 25,
        hour: 23,
        minute: 45,
        second: 1,
    }
}

#[test]
fn default_names_use_local_stamp() {
    assert_eq!(
        default_recording_name(&stamp()),
        "Recording 2026-12-25 23-45-01"
    );
    assert_eq!(
        default_screenshot_name(&stamp()),
        "Screenshot 2026-12-25 23-45-01"
    );
    assert_eq!(
        screenshot_file_stem(&stamp()),
        "Screenshot_2026-12-25_23-45-01"
    );
}

#[test]
fn sanitize_stem_handles_illegal_chars_reserved_names_and_length() {
    assert_eq!(
        sanitize_stem("Demo: clase / parte 1?", "x"),
        "Demo_ clase _ parte 1_"
    );
    assert_eq!(sanitize_stem("  ...  ", "fallback"), "fallback");
    assert_eq!(sanitize_stem("", "fallback"), "fallback");
    assert_eq!(sanitize_stem("CON", "x"), "_CON");
    assert_eq!(sanitize_stem("con", "x"), "_con");
    assert_eq!(sanitize_stem("nul", "x"), "_nul");
    assert_eq!(sanitize_stem("LPT1", "x"), "_LPT1");
    assert_eq!(sanitize_stem("normal name", "x"), "normal name");
    assert_eq!(sanitize_stem("trailing dots...", "x"), "trailing dots");
    let long = "a".repeat(200);
    let stem = sanitize_stem(&long, "x");
    assert_eq!(stem.chars().count(), 80);
    // Unicode is preserved; only illegal characters are replaced.
    assert_eq!(sanitize_stem("Grabación ñ ü", "x"), "Grabación ñ ü");
    assert_eq!(recording_file_stem("  "), "recording");
}

#[test]
fn recording_layout_paths() {
    let id = "0193f0c2-7a1e-7c3a-9b1e-2f5a6c7d8e90";
    assert_eq!(recording_work_dir_rel(id), format!("recordings/{id}/work"));
    assert_eq!(
        recording_final_rel(id, "Recording 2026-12-25 23-45-01"),
        format!("recordings/{id}/Recording 2026-12-25 23-45-01.mp4")
    );
    assert_eq!(
        recording_final_rel(id, "a/b:c*d"),
        format!("recordings/{id}/a_b_c_d.mp4")
    );
    assert_eq!(segment_file_name(1), "seg-0001.mkv");
    assert_eq!(segment_file_name(12), "seg-0012.mkv");
    assert_eq!(CONCAT_LIST_NAME, "concat.txt");
    assert_eq!(CAMERA_TRACK_NAME, "cam.mkv");
}

#[test]
fn screenshot_paths_avoid_collisions() {
    let s = stamp();
    let first = unique_screenshot_rel(&s, |_| false);
    assert_eq!(first, "screenshots/Screenshot_2026-12-25_23-45-01.png");

    let existing =
        |candidate: &str| candidate.ends_with("23-45-01.png") || candidate.ends_with("-2.png");
    let third = unique_screenshot_rel(&s, existing);
    assert_eq!(third, "screenshots/Screenshot_2026-12-25_23-45-01-3.png");
}

#[test]
fn library_paths_are_confined() {
    let root = Path::new(r"C:\Users\ana\Videos\RustyCorder");
    let joined = resolve_in_library(root, "recordings/abc/work/seg-0001.mkv").unwrap();
    assert_eq!(
        joined,
        Path::new(r"C:\Users\ana\Videos\RustyCorder\recordings\abc\work\seg-0001.mkv")
    );

    for bad in [
        "",
        "/abs/path",
        r"work\cam.mkv",
        "../outside.mkv",
        "a/../../b.mkv",
        "a/./b.mkv",
        "a//b.mkv",
        "C:/Windows/system32/x.mkv",
        "work/cam.mkv:stream",
        "nul\0byte",
    ] {
        assert!(!is_safe_rel_path(bad), "should reject {bad:?}");
        assert!(
            resolve_in_library(root, bad).is_err(),
            "should reject {bad:?}"
        );
    }
    assert!(is_safe_rel_path("screenshots/Screenshot 2026-12-25.png"));
    assert!(is_within(
        root,
        &root.join("recordings").join("a").join("x.mp4")
    ));
    assert!(!is_within(root, &root.join("..").join("other")));
    assert!(!is_within(root, Path::new(r"D:\evil.mp4")));
}

#[test]
fn hashing_matches_known_vectors() {
    assert_eq!(
        sha256_hex(b"abc"),
        "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
    );
    assert_eq!(
        sha256_hex(b""),
        "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
    );
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("hello.txt");
    std::fs::write(&file, b"abc").unwrap();
    assert_eq!(sha256_file(&file).unwrap(), sha256_hex(b"abc"));
}
