//! Integration tests for `.rcproj` bundle export/import and crafted archives.

use std::collections::{BTreeMap, HashSet};
use std::fs::{self, File};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

use rusqlite::Connection;
use rustycorder_core::{AssetKind, Edl, is_valid_id, new_id};
use rustycorder_store::{
    Asset, AssetFilter, BUNDLE_FORMAT, BUNDLE_FORMAT_VERSION, Db, ImportDisposition, ImportPlan,
    Project, StoreError, StoredEdit, export_library_bundle, export_project_bundle, import_bundle,
    probe_bundle,
};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use tempfile::TempDir;
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipArchive, ZipWriter};

// ---------------------------------------------------------------------------
// Fixtures and helpers
// ---------------------------------------------------------------------------

const EXPORT_MS: i64 = 1_798_221_802_000; // 2026-12-25T18:03:22Z
const EXPORT_STAMP: &str = "2026-12-25T18:03:22Z";

fn sha256_hex(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    digest.iter().map(|b| format!("{b:02x}")).collect()
}

fn pseudo_bytes(tag: u8, len: usize) -> Vec<u8> {
    (0..len)
        .map(|i| ((i as u32 * 37 + u32::from(tag) * 101 + 7) % 256) as u8)
        .collect()
}

struct Profile {
    dir: TempDir,
    db_path: PathBuf,
    library: PathBuf,
}

impl Profile {
    fn new() -> Self {
        let dir = tempfile::tempdir().expect("tempdir");
        let db_path = dir.path().join("rustycorder.db");
        let library = dir.path().join("library");
        fs::create_dir_all(&library).expect("create library dir");
        Self {
            dir,
            db_path,
            library,
        }
    }

    fn open(&self) -> Db {
        Db::open(&self.db_path).expect("open profile db")
    }

    fn raw(&self) -> Connection {
        Connection::open(&self.db_path).expect("open raw connection")
    }
}

fn write_library_file(library: &Path, rel_path: &str, bytes: &[u8]) {
    let target = library.join(rel_path);
    if let Some(parent) = target.parent() {
        fs::create_dir_all(parent).expect("create media dir");
    }
    fs::write(&target, bytes).expect("write media file");
}

fn make_asset(
    id: &str,
    kind: AssetKind,
    project_id: Option<&str>,
    name: &str,
    rel_path: &str,
    content: &[u8],
    created_at_ms: i64,
) -> Asset {
    let recording = kind == AssetKind::Recording;
    Asset {
        id: id.to_owned(),
        project_id: project_id.map(str::to_owned),
        kind,
        name: name.to_owned(),
        rel_path: rel_path.to_owned(),
        thumb_rel_path: None,
        bytes: content.len() as u64,
        sha256: Some(sha256_hex(content)),
        duration_ms: recording.then_some(12_345),
        width: recording.then_some(1920),
        height: recording.then_some(1080),
        fps: recording.then_some(30.0),
        vcodec: recording.then_some("h264".to_owned()),
        acodec: recording.then_some("aac".to_owned()),
        created_at_ms,
        updated_at_ms: created_at_ms + 5,
        deleted_at_ms: None,
    }
}

fn add_asset(db: &mut Db, library: &Path, asset: &Asset, content: &[u8]) {
    write_library_file(library, &asset.rel_path, content);
    db.insert_asset(asset).expect("insert fixture asset");
}

struct Sample {
    profile: Profile,
    db: Db,
    project: Project,
    recording: Asset,
    screenshot: Asset,
    rec_bytes: Vec<u8>,
    shot_bytes: Vec<u8>,
}

/// One project with one recording and one screenshot, all live.
fn sample(name: &str, tag: u8) -> Sample {
    let profile = Profile::new();
    let mut db = profile.open();
    let project = db
        .create_project(name, "descripción del proyecto", 1_000)
        .expect("create project");
    let rec_id = new_id();
    let rec_bytes = pseudo_bytes(tag, 8_192);
    let recording = make_asset(
        &rec_id,
        AssetKind::Recording,
        Some(&project.id),
        "Grabación de prueba",
        &format!("recordings/{rec_id}/clip.mp4"),
        &rec_bytes,
        1_100,
    );
    add_asset(&mut db, &profile.library, &recording, &rec_bytes);

    let shot_id = new_id();
    let shot_bytes = pseudo_bytes(tag.wrapping_add(1), 2_048);
    let screenshot = make_asset(
        &shot_id,
        AssetKind::Screenshot,
        Some(&project.id),
        "Captura de prueba",
        &format!("screenshots/{shot_id}.png"),
        &shot_bytes,
        1_200,
    );
    add_asset(&mut db, &profile.library, &screenshot, &shot_bytes);

    Sample {
        profile,
        db,
        project,
        recording,
        screenshot,
        rec_bytes,
        shot_bytes,
    }
}

/// Deliberately unnormalized EDL v1 (unsorted/touching keep ranges, rects out of bounds).
fn raw_edl(asset_id: &str) -> String {
    json!({
        "v": 1,
        "source": {
            "asset_id": asset_id,
            "duration_ms": 10_000,
            "width": 1920,
            "height": 1080,
            "fps": 30.0,
            "audio": ["mic", "system"],
            "camera": null
        },
        "keep": [{"in_ms": 5000, "out_ms": 9000}, {"in_ms": 1000, "out_ms": 5000}],
        "crop": {"x": 0.9, "y": 0.9, "w": 0.25, "h": 0.25},
        "overlays": [{
            "kind": "camera",
            "file": "work/cam.mkv",
            "rect": {"x": 0.9, "y": 0.9, "w": 0.25, "h": 0.25},
            "visible": true
        }],
        "volume": {"mic": 1.5, "system": 0.5},
        "output": {"preset": "mp4-high"}
    })
    .to_string()
}

fn normalized_edl(asset_id: &str) -> (String, Edl) {
    let edl: Edl = serde_json::from_str(&raw_edl(asset_id)).expect("raw EDL parses");
    let normalized = edl.normalize().expect("raw EDL normalizes");
    let text = serde_json::to_string(&normalized).expect("serialize normalized EDL");
    (text, normalized)
}

fn export_parts_sample(name: &str, tag: u8, with_edit: bool) -> (Sample, Vec<(String, Vec<u8>)>) {
    let mut sample = sample(name, tag);
    if with_edit {
        sample
            .db
            .save_edit(
                &sample.recording.id,
                None,
                &raw_edl(&sample.recording.id),
                1_300,
            )
            .expect("save fixture edit");
    }
    let out = sample.profile.dir.path().join("base.rcproj");
    export_project_bundle(
        &sample.db,
        &sample.profile.library,
        &sample.project.id,
        "0.1.0",
        &out,
        EXPORT_MS,
    )
    .expect("export fixture bundle");
    let parts = read_zip_parts(&out);
    (sample, parts)
}

fn insert_preset(
    profile: &Profile,
    id: &str,
    kind: &str,
    name: &str,
    payload_json: &str,
    builtin: bool,
    times: (i64, i64),
) {
    profile
        .raw()
        .execute(
            "INSERT INTO presets (id, kind, name, payload_json, builtin, created_at_ms, updated_at_ms) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            rusqlite::params![
                id,
                kind,
                name,
                payload_json,
                i64::from(builtin),
                times.0,
                times.1
            ],
        )
        .expect("insert preset");
}

fn read_zip_parts(path: &Path) -> Vec<(String, Vec<u8>)> {
    let file = File::open(path).expect("open zip");
    let mut archive = ZipArchive::new(file).expect("zip archive");
    let mut parts = Vec::new();
    for index in 0..archive.len() {
        let mut entry = archive.by_index(index).expect("zip entry");
        let name = entry.name().expect("entry name").into_owned();
        let mut data = Vec::new();
        entry.read_to_end(&mut data).expect("read zip entry");
        parts.push((name, data));
    }
    parts
}

fn stored_options() -> SimpleFileOptions {
    SimpleFileOptions::default()
        .compression_method(CompressionMethod::Stored)
        .unix_permissions(0o644)
}

fn write_parts(path: &Path, parts: &[(String, Vec<u8>)]) {
    write_parts_with_deflated(path, parts, &[]);
}

fn write_parts_with_deflated(path: &Path, parts: &[(String, Vec<u8>)], deflated: &[&str]) {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).expect("create zip parent");
    }
    let file = File::create(path).expect("create zip");
    let mut zip = ZipWriter::new(file);
    for (name, data) in parts {
        let options = if deflated.contains(&name.as_str()) {
            SimpleFileOptions::default()
                .compression_method(CompressionMethod::Deflated)
                .unix_permissions(0o644)
        } else {
            stored_options()
        };
        zip.start_file(name.as_str(), options).expect("start entry");
        zip.write_all(data).expect("write entry");
    }
    zip.finish().expect("finish zip");
}

fn write_parts_with_directory(path: &Path, parts: &[(String, Vec<u8>)], dir: &str) {
    let file = File::create(path).expect("create zip");
    let mut zip = ZipWriter::new(file);
    for (name, data) in parts {
        zip.start_file(name.as_str(), stored_options())
            .expect("start entry");
        zip.write_all(data).expect("write entry");
    }
    zip.add_directory(dir, stored_options())
        .expect("add directory");
    zip.finish().expect("finish zip");
}

fn write_parts_with_symlink(path: &Path, parts: &[(String, Vec<u8>)], link: &str, target: &str) {
    let file = File::create(path).expect("create zip");
    let mut zip = ZipWriter::new(file);
    for (name, data) in parts {
        zip.start_file(name.as_str(), stored_options())
            .expect("start entry");
        zip.write_all(data).expect("write entry");
    }
    zip.add_symlink(link, target, stored_options())
        .expect("add symlink");
    zip.finish().expect("finish zip");
}

fn write_raw_name_zip(path: &Path, raw_name: &[u8], data: &[u8]) {
    let file = File::create(path).expect("create zip");
    let mut zip = ZipWriter::new(file);
    zip.start_file_with_options(stored_options().name(raw_name))
        .expect("start raw-name entry");
    zip.write_all(data).expect("write raw-name entry");
    zip.finish().expect("finish zip");
}

/// Sets the "encrypted" general-purpose bit on every local and central header.
fn write_zip_with_encrypted_flag(path: &Path, parts: &[(String, Vec<u8>)]) {
    write_parts(path, parts);
    let mut data = fs::read(path).expect("read crafted zip");
    let mut i = 0;
    while i + 10 <= data.len() {
        let signature = &data[i..i + 4];
        if signature == b"PK\x03\x04" {
            let flags = u16::from_le_bytes([data[i + 6], data[i + 7]]) | 1;
            data[i + 6..i + 8].copy_from_slice(&flags.to_le_bytes());
        } else if signature == b"PK\x01\x02" {
            let flags = u16::from_le_bytes([data[i + 8], data[i + 9]]) | 1;
            data[i + 8..i + 10].copy_from_slice(&flags.to_le_bytes());
        }
        i += 1;
    }
    fs::write(path, data).expect("write patched zip");
}

fn manifest_value(parts: &[(String, Vec<u8>)]) -> Value {
    let raw = &parts
        .iter()
        .find(|(name, _)| name == "manifest.json")
        .expect("manifest part")
        .1;
    serde_json::from_slice(raw).expect("manifest json")
}

fn export_value(parts: &[(String, Vec<u8>)]) -> Value {
    let raw = &parts
        .iter()
        .find(|(name, _)| name == "data/export.json")
        .expect("export part")
        .1;
    serde_json::from_slice(raw).expect("export json")
}

fn set_part(parts: &mut Vec<(String, Vec<u8>)>, name: &str, data: Vec<u8>) {
    match parts.iter_mut().find(|(n, _)| n == name) {
        Some((_, existing)) => *existing = data,
        None => parts.push((name.to_owned(), data)),
    }
}

fn remove_part(parts: &mut Vec<(String, Vec<u8>)>, name: &str) {
    parts.retain(|(n, _)| n != name);
}

fn set_manifest(parts: &mut Vec<(String, Vec<u8>)>, manifest: &Value) {
    set_part(
        parts,
        "manifest.json",
        serde_json::to_vec(manifest).expect("serialize manifest"),
    );
}

fn set_export(parts: &mut Vec<(String, Vec<u8>)>, export: &Value) {
    set_part(
        parts,
        "data/export.json",
        serde_json::to_vec(export).expect("serialize export"),
    );
}

fn mutated(
    parts: &[(String, Vec<u8>)],
    change: impl FnOnce(&mut Vec<(String, Vec<u8>)>),
) -> Vec<(String, Vec<u8>)> {
    let mut copy = parts.to_vec();
    change(&mut copy);
    copy
}

fn list_tree(root: &Path) -> BTreeMap<String, Vec<u8>> {
    fn walk(root: &Path, dir: &Path, out: &mut BTreeMap<String, Vec<u8>>) {
        let Ok(entries) = fs::read_dir(dir) else {
            return;
        };
        for entry in entries {
            let entry = entry.expect("dir entry");
            let path = entry.path();
            if path.is_dir() {
                walk(root, &path, out);
            } else {
                let rel = path
                    .strip_prefix(root)
                    .expect("under root")
                    .to_string_lossy()
                    .replace('\\', "/");
                out.insert(rel, fs::read(&path).expect("read library file"));
            }
        }
    }
    let mut out = BTreeMap::new();
    walk(root, root, &mut out);
    out
}

fn list_all_paths(root: &Path) -> Vec<String> {
    fn walk(root: &Path, dir: &Path, out: &mut Vec<String>) {
        let Ok(entries) = fs::read_dir(dir) else {
            return;
        };
        for entry in entries {
            let entry = entry.expect("dir entry");
            let path = entry.path();
            let rel = path
                .strip_prefix(root)
                .expect("under root")
                .to_string_lossy()
                .replace('\\', "/");
            if path.is_dir() {
                out.push(format!("{rel}/"));
                walk(root, &path, out);
            } else {
                out.push(rel);
            }
        }
    }
    let mut out = Vec::new();
    walk(root, root, &mut out);
    out.sort();
    out
}

/// Serialized DB rows + every library file (bytes hashed) and directory.
fn state_fingerprint(db: &Db, profile: &Profile) -> String {
    let mut out = String::new();
    for project in db.list_projects(true).expect("list projects") {
        out.push_str(&format!("P:{project:?}\n"));
    }
    let filter = AssetFilter {
        include_deleted: true,
        limit: 1000,
        ..AssetFilter::default()
    };
    for asset in db.list_assets(&filter).expect("list assets") {
        out.push_str(&format!("A:{asset:?}\n"));
        out.push_str(&format!(
            "E:{:?}\n",
            db.get_edit(&asset.id).expect("get edit")
        ));
    }
    let conn = profile.raw();
    let mut stmt = conn
        .prepare(
            "SELECT id, kind, name, payload_json, builtin, created_at_ms, updated_at_ms \
             FROM presets ORDER BY id",
        )
        .expect("prepare presets");
    let rows = stmt
        .query_map([], |row| {
            Ok(format!(
                "{:?}",
                (
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?,
                    row.get::<_, String>(3)?,
                    row.get::<_, i64>(4)?,
                    row.get::<_, i64>(5)?,
                    row.get::<_, i64>(6)?
                )
            ))
        })
        .expect("query presets");
    for row in rows {
        out.push_str("PR:");
        out.push_str(&row.expect("preset row"));
        out.push('\n');
    }
    for path in list_all_paths(&profile.library) {
        out.push_str(&format!("D:{path}\n"));
    }
    for (rel, bytes) in list_tree(&profile.library) {
        out.push_str(&format!("F:{rel}:{}:{}\n", bytes.len(), sha256_hex(&bytes)));
    }
    out
}

fn assert_bundle_code(err: &StoreError, expected_code: &str) {
    match err {
        StoreError::Bundle { code, detail } => {
            assert_eq!(
                *code, expected_code,
                "unexpected bundle code (detail: {detail})"
            );
        }
        other => panic!("expected StoreError::Bundle({expected_code}), got {other:?}"),
    }
}

/// Runs both `import_bundle` and `probe_bundle` on `path`, expects the same
/// `StoreError::Bundle` code and proves DB + library are byte-for-byte unchanged.
fn assert_rejected_file(profile: &Profile, db: &mut Db, path: &Path, expected_code: &str) {
    let before = state_fingerprint(db, profile);
    let err = import_bundle(db, &profile.library, path)
        .expect_err("crafted bundle must be rejected by import_bundle");
    assert_bundle_code(&err, expected_code);
    let err = probe_bundle(db, &profile.library, path)
        .expect_err("crafted bundle must be rejected by probe_bundle");
    assert_bundle_code(&err, expected_code);
    assert_eq!(
        state_fingerprint(db, profile),
        before,
        "rejected bundle changed DB or library"
    );
}

fn assert_rejected_parts(profile: &Profile, db: &mut Db, parts: &[(String, Vec<u8>)], code: &str) {
    let path = profile.dir.path().join("crafted.rcproj");
    write_parts(&path, parts);
    assert_rejected_file(profile, db, &path, code);
    fs::remove_file(&path).expect("remove crafted bundle");
}

/// Target profile with pre-existing rows, plus valid parts to mutate.
fn negative_env() -> (Profile, Db, Vec<(String, Vec<u8>)>) {
    let (_source, parts) = export_parts_sample("Origen", 4, true);
    let profile = Profile::new();
    let mut db = profile.open();
    let project = db
        .create_project("Existente", "local", 10)
        .expect("project");
    let content = pseudo_bytes(77, 512);
    let id = new_id();
    let local = make_asset(
        &id,
        AssetKind::Screenshot,
        Some(&project.id),
        "Local",
        &format!("screenshots/{id}.png"),
        &content,
        20,
    );
    add_asset(&mut db, &profile.library, &local, &content);
    db.save_edit(&id, None, r#"{"v":1,"local":true}"#, 30)
        .expect("local edit");
    db.set_setting("general", r#"{"language":"en"}"#, 40)
        .expect("local setting");
    insert_preset(
        &profile,
        "01930000-0000-7000-8000-000000000001",
        "record",
        "Existente",
        r#"{"v":1}"#,
        true,
        (50, 50),
    );
    fs::write(profile.library.join("keep.txt"), b"keep me").expect("sentinel file");
    (profile, db, parts)
}

// ---------------------------------------------------------------------------
// Export
// ---------------------------------------------------------------------------

#[test]
fn export_project_bundle_writes_content_addressed_zip() {
    let mut sample = sample("Proyecto export", 1);
    let raw = raw_edl(&sample.recording.id);
    sample
        .db
        .save_edit(&sample.recording.id, None, &raw, 1_300)
        .expect("save edit");
    let bundle_path = sample
        .profile
        .dir
        .path()
        .join("nested")
        .join("out")
        .join("project.rcproj");
    let before_library = state_fingerprint(&sample.db, &sample.profile);

    let summary = export_project_bundle(
        &sample.db,
        &sample.profile.library,
        &sample.project.id,
        "0.1.0",
        &bundle_path,
        EXPORT_MS,
    )
    .expect("export project bundle");

    let total_media = (sample.rec_bytes.len() + sample.shot_bytes.len()) as u64;
    assert_eq!(summary.scope, "project");
    assert_eq!(summary.project_count, 1);
    assert_eq!(summary.asset_count, 2);
    assert_eq!(summary.edit_count, 1);
    assert_eq!(summary.file_count, 2);
    assert_eq!(summary.media_bytes, total_media);
    assert_eq!(summary.path, bundle_path);
    assert!(is_valid_id(&summary.bundle_id));
    assert!(bundle_path.is_file());
    assert!(
        !fs::read_dir(bundle_path.parent().expect("parent"))
            .expect("out dir")
            .any(|entry| entry
                .expect("entry")
                .file_name()
                .to_string_lossy()
                .ends_with(".part"))
    );
    assert_eq!(
        state_fingerprint(&sample.db, &sample.profile),
        before_library,
        "export must not modify DB or library"
    );

    let file = File::open(&bundle_path).expect("open bundle");
    let mut archive = ZipArchive::new(file).expect("zip archive");
    let names: Vec<String> = (0..archive.len())
        .map(|i| {
            archive
                .by_index_data(i)
                .expect("entry metadata")
                .name()
                .expect("entry name")
                .into_owned()
        })
        .collect();
    let rec_hash = sha256_hex(&sample.rec_bytes);
    let shot_hash = sha256_hex(&sample.shot_bytes);
    assert_eq!(names.first().map(String::as_str), Some("data/export.json"));
    assert_eq!(
        names.last().map(String::as_str),
        Some("manifest.json"),
        "manifest must be written last"
    );
    assert_eq!(names.len(), 4);
    assert!(names.contains(&format!("media/{rec_hash}.mp4")));
    assert!(names.contains(&format!("media/{shot_hash}.png")));

    let mut manifest_raw = String::new();
    archive
        .by_name("manifest.json")
        .expect("manifest entry")
        .read_to_string(&mut manifest_raw)
        .expect("read manifest");
    let manifest: Value = serde_json::from_str(&manifest_raw).expect("manifest json");
    assert_eq!(manifest["format"], BUNDLE_FORMAT);
    assert_eq!(manifest["format_version"], BUNDLE_FORMAT_VERSION);
    assert_eq!(manifest["bundle_id"], summary.bundle_id);
    assert_eq!(manifest["scope"], "project");
    assert_eq!(manifest["app_version"], "0.1.0");
    assert_eq!(manifest["exported_at"], EXPORT_STAMP);
    assert_eq!(
        manifest["counts"],
        json!({"projects": 1, "assets": 2, "edits": 1, "presets": 0})
    );
    let files = manifest["files"].as_array().expect("files array");
    assert_eq!(files.len(), 2);
    for entry in files {
        let path = entry["path"].as_str().expect("file path");
        assert_eq!(entry["kind"], "media");
        let sha = entry["sha256"].as_str().expect("file sha256");
        assert_eq!(sha.len(), 64);
        assert!(path.starts_with(&format!("media/{sha}.")));
        let mut bytes = Vec::new();
        archive
            .by_name(path)
            .expect("media entry")
            .read_to_end(&mut bytes)
            .expect("read media");
        assert_eq!(sha256_hex(&bytes), sha);
        assert_eq!(bytes.len() as u64, entry["bytes"].as_u64().expect("bytes"));
    }
    let mut media_bytes = Vec::new();
    archive
        .by_name(&format!("media/{rec_hash}.mp4"))
        .expect("recording entry")
        .read_to_end(&mut media_bytes)
        .expect("read recording");
    assert_eq!(media_bytes, sample.rec_bytes);
    let mut shot_read = Vec::new();
    archive
        .by_name(&format!("media/{shot_hash}.png"))
        .expect("screenshot entry")
        .read_to_end(&mut shot_read)
        .expect("read screenshot");
    assert_eq!(shot_read, sample.shot_bytes);

    let mut export_raw = String::new();
    archive
        .by_name("data/export.json")
        .expect("export entry")
        .read_to_string(&mut export_raw)
        .expect("read export");
    let export: Value = serde_json::from_str(&export_raw).expect("export json");
    assert_eq!(export["v"], 1);
    assert_eq!(export["projects"].as_array().expect("projects").len(), 1);
    assert_eq!(export["projects"][0]["id"], sample.project.id);
    assert_eq!(export["assets"].as_array().expect("assets").len(), 2);
    assert_eq!(export["edits"].as_array().expect("edits").len(), 1);
    assert_eq!(export["edits"][0]["edl_json"], raw);
    assert_eq!(export["edits"][0]["asset_id"], sample.recording.id);
    assert_eq!(export["presets"].as_array().expect("presets").len(), 0);
    let rec_json = export["assets"]
        .as_array()
        .expect("assets")
        .iter()
        .find(|asset| asset["id"] == sample.recording.id.as_str())
        .expect("recording asset json");
    assert_eq!(rec_json["media"], format!("media/{rec_hash}.mp4"));
    assert!(rec_json["thumbnail"].is_null());
    assert!(rec_json.get("rel_path").is_none());
    assert!(rec_json.get("deleted_at_ms").is_none());
    assert!(
        export["assets"]
            .as_array()
            .expect("assets")
            .iter()
            .all(|asset| asset.get("rel_path").is_none())
    );

    // No local absolute paths or local library-relative paths leak into JSON.
    let unique_dir = sample
        .profile
        .dir
        .path()
        .file_name()
        .expect("tempdir name")
        .to_string_lossy()
        .into_owned();
    let library_path = sample.profile.library.to_string_lossy().into_owned();
    let library_escaped = library_path.replace('\\', "\\\\");
    for raw_json in [&manifest_raw, &export_raw] {
        assert!(
            !raw_json.contains(&unique_dir),
            "leaks temp dir: {raw_json}"
        );
        assert!(!raw_json.contains(&library_path));
        assert!(!raw_json.contains(&library_escaped));
        assert!(!raw_json.contains(&sample.recording.rel_path));
        assert!(!raw_json.contains(&sample.screenshot.rel_path));
        assert!(!raw_json.contains("recordings/"));
        assert!(!raw_json.contains("screenshots/"));
    }
}

#[test]
fn export_library_bundle_includes_live_rows_and_excludes_deleted() {
    let profile = Profile::new();
    let mut db = profile.open();

    let p1 = db
        .create_project("Proyecto uno", "primero", 100)
        .expect("p1");
    let p2 = db.create_project("Proyecto dos", "", 200).expect("p2");
    let deleted_project = db.create_project("Borrado", "", 300).expect("pdel");

    let a1_id = new_id();
    let a1_bytes = pseudo_bytes(10, 1_500);
    let a1 = make_asset(
        &a1_id,
        AssetKind::Recording,
        Some(&p1.id),
        "Clip P1",
        &format!("recordings/{a1_id}/clip.mp4"),
        &a1_bytes,
        400,
    );
    add_asset(&mut db, &profile.library, &a1, &a1_bytes);

    let a2_id = new_id();
    let a2_bytes = pseudo_bytes(11, 900);
    let a2 = make_asset(
        &a2_id,
        AssetKind::Screenshot,
        None,
        "Captura rápida",
        &format!("screenshots/{a2_id}.png"),
        &a2_bytes,
        500,
    );
    add_asset(&mut db, &profile.library, &a2, &a2_bytes);

    let a3_id = new_id();
    let a3_bytes = pseudo_bytes(12, 700);
    let mut a3 = make_asset(
        &a3_id,
        AssetKind::Screenshot,
        Some(&p2.id),
        "Captura borrada",
        &format!("screenshots/{a3_id}.png"),
        &a3_bytes,
        600,
    );
    add_asset(&mut db, &profile.library, &a3, &a3_bytes);
    db.soft_delete_asset(&a3_id, 650).expect("delete a3");
    a3.deleted_at_ms = Some(650);

    let a4_id = new_id();
    let a4_bytes = pseudo_bytes(13, 800);
    let a4 = make_asset(
        &a4_id,
        AssetKind::Screenshot,
        Some(&p2.id),
        "Captura viva P2",
        &format!("screenshots/{a4_id}.png"),
        &a4_bytes,
        610,
    );
    add_asset(&mut db, &profile.library, &a4, &a4_bytes);
    db.save_edit(&a1_id, None, r#"{"v":1,"clip":"p1"}"#, 700)
        .expect("a1 edit");
    db.save_edit(&a4_id, None, r#"{"v":1,"shot":"p2"}"#, 710)
        .expect("a4 edit");
    // The soft-deleted asset must not contribute its edit either.
    db.save_edit(&a3_id, None, r#"{"v":1,"gone":true}"#, 720)
        .expect("a3 edit");

    db.soft_delete_project(&deleted_project.id, 800)
        .expect("delete project");

    insert_preset(
        &profile,
        "01930000-0000-7000-8000-000000000010",
        "record",
        "1080p30",
        r#"{"v":1,"fps":30}"#,
        true,
        (900, 900),
    );
    insert_preset(
        &profile,
        "01930000-0000-7000-8000-000000000011",
        "export",
        "Mi preset",
        r#"{"v":1,"container":"mp4"}"#,
        false,
        (910, 920),
    );

    let out = profile.dir.path().join("library.rcproj");
    let summary = export_library_bundle(&db, &profile.library, "0.1.0", &out, EXPORT_MS)
        .expect("export library");
    assert_eq!(summary.scope, "library");
    assert_eq!(summary.project_count, 2);
    assert_eq!(summary.asset_count, 3);
    assert_eq!(summary.edit_count, 2);
    assert_eq!(summary.file_count, 3);
    assert_eq!(
        summary.media_bytes,
        (a1_bytes.len() + a2_bytes.len() + a4_bytes.len()) as u64
    );

    let parts = read_zip_parts(&out);
    let manifest = manifest_value(&parts);
    assert_eq!(manifest["scope"], "library");
    assert_eq!(
        manifest["counts"],
        json!({"projects": 2, "assets": 3, "edits": 2, "presets": 2})
    );
    let files = manifest["files"].as_array().expect("files");
    assert_eq!(files.len(), 3);
    let listed: HashSet<&str> = files
        .iter()
        .map(|file| file["path"].as_str().expect("path"))
        .collect();
    assert!(listed.contains(&format!("media/{}.mp4", sha256_hex(&a1_bytes)).as_str()));
    assert!(listed.contains(&format!("media/{}.png", sha256_hex(&a2_bytes)).as_str()));
    assert!(listed.contains(&format!("media/{}.png", sha256_hex(&a4_bytes)).as_str()));
    assert!(!listed.contains(&format!("media/{}.png", sha256_hex(&a3_bytes)).as_str()));

    let export = export_value(&parts);
    let project_ids: Vec<&str> = export["projects"]
        .as_array()
        .expect("projects")
        .iter()
        .map(|p| p["id"].as_str().expect("project id"))
        .collect();
    let mut expected_projects = vec![p1.id.as_str(), p2.id.as_str()];
    expected_projects.sort_unstable();
    assert_eq!(project_ids, expected_projects);
    assert!(!project_ids.contains(&deleted_project.id.as_str()));

    let assets = export["assets"].as_array().expect("assets");
    let asset_ids: Vec<&str> = assets
        .iter()
        .map(|a| a["id"].as_str().expect("asset id"))
        .collect();
    let mut expected_assets = vec![a1_id.as_str(), a2_id.as_str(), a4_id.as_str()];
    expected_assets.sort_unstable();
    assert_eq!(asset_ids, expected_assets);
    assert!(!asset_ids.contains(&a3_id.as_str()));
    let quick = assets
        .iter()
        .find(|a| a["id"] == a2_id.as_str())
        .expect("quick capture exported");
    assert!(quick["project_id"].is_null());
    let in_p1 = assets
        .iter()
        .find(|a| a["id"] == a1_id.as_str())
        .expect("p1 asset exported");
    assert_eq!(in_p1["project_id"], p1.id);

    let edits = export["edits"].as_array().expect("edits");
    let edit_ids: Vec<&str> = edits
        .iter()
        .map(|e| e["asset_id"].as_str().expect("edit asset id"))
        .collect();
    let mut expected_edits = vec![a1_id.as_str(), a4_id.as_str()];
    expected_edits.sort_unstable();
    assert_eq!(edit_ids, expected_edits);

    let presets = export["presets"].as_array().expect("presets");
    assert_eq!(presets.len(), 2);
    let record_preset = presets
        .iter()
        .find(|p| p["kind"] == "record")
        .expect("record preset");
    assert_eq!(record_preset["name"], "1080p30");
    assert_eq!(record_preset["builtin"], true);
    assert_eq!(record_preset["payload_json"], r#"{"v":1,"fps":30}"#);
    let export_preset = presets
        .iter()
        .find(|p| p["kind"] == "export")
        .expect("export preset");
    assert_eq!(export_preset["builtin"], false);

    // Project scope rejects missing and soft-deleted projects without writing output.
    let missing_out = profile.dir.path().join("missing.rcproj");
    let err = export_project_bundle(
        &db,
        &profile.library,
        "01930000-0000-7000-8000-ffffffffffff",
        "0.1.0",
        &missing_out,
        EXPORT_MS,
    )
    .expect_err("missing project must fail");
    assert!(matches!(err, StoreError::NotFound(_)), "got {err:?}");
    assert!(!missing_out.exists());

    let deleted_out = profile.dir.path().join("deleted.rcproj");
    let err = export_project_bundle(
        &db,
        &profile.library,
        &deleted_project.id,
        "0.1.0",
        &deleted_out,
        EXPORT_MS,
    )
    .expect_err("deleted project must fail");
    assert!(matches!(err, StoreError::InvalidInput(_)), "got {err:?}");
    assert!(!deleted_out.exists());

    // Blank app_version is rejected before touching the destination.
    let blank_out = profile.dir.path().join("blank.rcproj");
    let err = export_library_bundle(&db, &profile.library, "   ", &blank_out, EXPORT_MS)
        .expect_err("blank app version must fail");
    assert!(matches!(err, StoreError::InvalidInput(_)), "got {err:?}");
    assert!(!blank_out.exists());
}

// ---------------------------------------------------------------------------
// Round-trip and planning
// ---------------------------------------------------------------------------

#[test]
fn round_trip_project_bundle_into_fresh_profile() {
    let mut sample = sample("Proyecto viaje", 2);
    let source_edit = sample
        .db
        .save_edit(
            &sample.recording.id,
            None,
            &raw_edl(&sample.recording.id),
            1_300,
        )
        .expect("save edit rev 1");
    // Bump to revision 2 so the bundle carries a non-default revision.
    let source_edit = sample
        .db
        .save_edit(
            &sample.recording.id,
            Some(source_edit.revision),
            &raw_edl(&sample.recording.id),
            1_400,
        )
        .expect("save edit rev 2");
    assert_eq!(source_edit.revision, 2);

    let bundle_path = sample.profile.dir.path().join("project.rcproj");
    let summary = export_project_bundle(
        &sample.db,
        &sample.profile.library,
        &sample.project.id,
        "0.1.0",
        &bundle_path,
        EXPORT_MS,
    )
    .expect("export");
    let rec_hash = sha256_hex(&sample.rec_bytes);
    let shot_hash = sha256_hex(&sample.shot_bytes);

    // Fresh target profile: empty DB and empty library directory.
    let target = Profile::new();
    let mut target_db = target.open();
    let before_probe = state_fingerprint(&target_db, &target);

    let plan = probe_bundle(&target_db, &target.library, &bundle_path).expect("probe fresh");
    assert_eq!(plan.bundle_id, summary.bundle_id);
    assert_eq!(plan.scope, "project");
    assert_eq!(plan.app_version, "0.1.0");
    assert_eq!(plan.exported_at, EXPORT_STAMP);
    assert_eq!(plan.projects.len(), 1);
    assert_eq!(plan.projects[0].source_id, sample.project.id);
    assert_eq!(plan.projects[0].name, sample.project.name);
    assert_eq!(plan.projects[0].disposition, ImportDisposition::New);
    assert_eq!(plan.assets.len(), 2);
    let planned_rec = plan
        .assets
        .iter()
        .find(|asset| asset.source_id == sample.recording.id)
        .expect("planned recording");
    assert_eq!(planned_rec.name, sample.recording.name);
    assert_eq!(planned_rec.kind, AssetKind::Recording);
    assert_eq!(planned_rec.media, format!("media/{rec_hash}.mp4"));
    assert_eq!(planned_rec.bytes, sample.rec_bytes.len() as u64);
    assert_eq!(planned_rec.sha256.as_deref(), Some(rec_hash.as_str()));
    assert_eq!(planned_rec.disposition, ImportDisposition::New);
    let planned_shot = plan
        .assets
        .iter()
        .find(|asset| asset.source_id == sample.screenshot.id)
        .expect("planned screenshot");
    assert_eq!(planned_shot.media, format!("media/{shot_hash}.png"));
    assert_eq!(planned_shot.disposition, ImportDisposition::New);
    assert_eq!(plan.edits, 1);
    assert_eq!(plan.presets, 0);
    assert!(plan.warnings.is_empty(), "warnings: {:?}", plan.warnings);

    // Probe must leave DB and library untouched (no staging leftovers either).
    assert_eq!(state_fingerprint(&target_db, &target), before_probe);
    assert_eq!(target_db.count_assets(&AssetFilter::default()).unwrap(), 0);
    assert!(target_db.list_projects(false).unwrap().is_empty());
    assert!(list_all_paths(&target.library).is_empty());

    let report = import_bundle(&mut target_db, &target.library, &bundle_path).expect("import");
    assert_eq!(report.bundle_id, summary.bundle_id);
    assert_eq!(report.scope, "project");
    assert_eq!(report.projects_added, 1);
    assert_eq!(report.assets_added, 2);
    assert_eq!(report.assets_deduped, 0);
    assert_eq!(report.assets_renamed, 0);
    assert_eq!(report.edits_imported, 1);
    assert_eq!(report.presets_imported, 0);
    assert_eq!(report.presets_skipped, 0);

    // Project row.
    let imported_project = target_db
        .get_project(&sample.project.id)
        .expect("get project")
        .expect("project row");
    assert_eq!(imported_project.name, sample.project.name);
    assert_eq!(imported_project.description, sample.project.description);
    assert_eq!(imported_project.created_at_ms, sample.project.created_at_ms);
    assert_eq!(imported_project.deleted_at_ms, None);
    assert_ne!(imported_project.updated_at_ms, sample.project.updated_at_ms);
    assert!(imported_project.updated_at_ms > 1_000_000_000_000);
    let now_ms = imported_project.updated_at_ms;

    // Asset rows: same ids, names, kinds, bytes, sha256, metadata and project link.
    for (source, content, ext, dir_prefix) in [
        (&sample.recording, &sample.rec_bytes, "mp4", "recordings"),
        (&sample.screenshot, &sample.shot_bytes, "png", "screenshots"),
    ] {
        let imported = target_db
            .get_asset(&source.id)
            .expect("get asset")
            .expect("asset row");
        assert_eq!(imported.id, source.id);
        assert_eq!(
            imported.project_id.as_deref(),
            Some(sample.project.id.as_str())
        );
        assert_eq!(imported.kind, source.kind);
        assert_eq!(imported.name, source.name);
        assert_eq!(imported.bytes, content.len() as u64);
        assert_eq!(
            imported.sha256.as_deref(),
            Some(sha256_hex(content).as_str())
        );
        assert_eq!(imported.duration_ms, source.duration_ms);
        assert_eq!(imported.width, source.width);
        assert_eq!(imported.height, source.height);
        assert_eq!(imported.fps, source.fps);
        assert_eq!(imported.vcodec, source.vcodec);
        assert_eq!(imported.acodec, source.acodec);
        assert_eq!(imported.created_at_ms, source.created_at_ms);
        assert_eq!(imported.updated_at_ms, now_ms);
        assert_eq!(imported.deleted_at_ms, None);
        assert_eq!(imported.thumb_rel_path, None);

        let rel = &imported.rel_path;
        assert!(!rel.is_empty() && !rel.starts_with('/'));
        assert!(!rel.contains('\\') && !rel.contains(':'));
        assert!(
            !rel.split('/')
                .any(|seg| seg == ".." || seg == "." || seg.is_empty())
        );
        assert!(rel.ends_with(&format!(".{ext}")));
        if dir_prefix == "recordings" {
            assert!(rel.starts_with(&format!("recordings/{}/", source.id)));
        } else {
            assert!(rel.starts_with("screenshots/"));
            assert!(!rel["screenshots/".len()..].contains('/'));
        }
        let on_disk = fs::read(target.library.join(rel)).expect("imported media exists");
        assert_eq!(&on_disk, content);
        assert_eq!(sha256_hex(&on_disk), sha256_hex(content));
    }
    let rec_rel = target_db
        .get_asset(&sample.recording.id)
        .unwrap()
        .unwrap()
        .rel_path;
    let shot_rel = target_db
        .get_asset(&sample.screenshot.id)
        .unwrap()
        .unwrap()
        .rel_path;
    assert_ne!(rec_rel, shot_rel);

    // Edit row: revision kept from the bundle, normalized EDL, updated_at = now.
    let (expected_edl_text, expected_edl) = normalized_edl(&sample.recording.id);
    assert_ne!(expected_edl_text, raw_edl(&sample.recording.id));
    assert_eq!(expected_edl.keep.len(), 1);
    assert_eq!(expected_edl.keep[0].in_ms, 1000);
    assert_eq!(expected_edl.keep[0].out_ms, 9000);
    let stored_edit = target_db
        .get_edit(&sample.recording.id)
        .expect("get edit")
        .expect("edit row");
    assert_eq!(
        stored_edit,
        StoredEdit {
            asset_id: sample.recording.id.clone(),
            revision: 2,
            edl_json: expected_edl_text.clone(),
            updated_at_ms: now_ms,
        }
    );
    let reparsed: Edl = serde_json::from_str(&stored_edit.edl_json).expect("stored EDL parses");
    assert_eq!(reparsed, expected_edl);
    assert_eq!(
        reparsed.normalize().expect("idempotent normalize"),
        expected_edl
    );
    let crop = reparsed.crop.expect("crop preserved as normalized rect");
    assert!((crop.x - 0.75).abs() < 1e-9 && (crop.y - 0.75).abs() < 1e-9);
    assert_eq!(reparsed.overlays.len(), 1);
    assert!((reparsed.overlays[0].rect.x - 0.75).abs() < 1e-9);
    assert_eq!(target_db.get_edit(&sample.screenshot.id).unwrap(), None);

    // Probing the same bundle again now reports the conflicts/dedupe.
    let second = probe_bundle(&target_db, &target.library, &bundle_path).expect("probe again");
    assert_eq!(second.projects.len(), 1);
    assert_eq!(
        second.projects[0].disposition,
        ImportDisposition::ConflictRenamed
    );
    assert_eq!(
        second.projects[0].name,
        format!("{} (imported)", sample.project.name)
    );
    assert_eq!(second.assets.len(), 2);
    assert!(
        second
            .assets
            .iter()
            .all(|asset| asset.disposition == ImportDisposition::AlreadyPresent)
    );
    assert_eq!(second.edits, 0);
    assert_eq!(second.presets, 0);
}

#[test]
fn import_into_non_empty_library_remaps_conflicts_and_dedupes_by_sha() {
    // Target library already has content (and a project whose id will collide).
    let target = Profile::new();
    let mut target_db = target.open();
    let local_project = target_db
        .create_project("Proyecto", "local", 500)
        .expect("local project");

    let rec_conflict_id = new_id();
    let local_rec_bytes = pseudo_bytes(20, 2_500);
    let local_rec = make_asset(
        &rec_conflict_id,
        AssetKind::Recording,
        Some(&local_project.id),
        "Vacaciones",
        &format!("recordings/{rec_conflict_id}/clip.mp4"),
        &local_rec_bytes,
        510,
    );
    add_asset(
        &mut target_db,
        &target.library,
        &local_rec,
        &local_rec_bytes,
    );

    let shared_shot_bytes = pseudo_bytes(30, 3_000);
    let shared_sha = sha256_hex(&shared_shot_bytes);
    let local_shot_id = new_id();
    let local_shot = make_asset(
        &local_shot_id,
        AssetKind::Screenshot,
        None,
        "Captura local",
        &format!("screenshots/{local_shot_id}.png"),
        &shared_shot_bytes,
        520,
    );
    add_asset(
        &mut target_db,
        &target.library,
        &local_shot,
        &shared_shot_bytes,
    );

    let suffixed_conflict_id = new_id();
    let local_suffixed_bytes = pseudo_bytes(40, 2_000);
    let local_suffixed = make_asset(
        &suffixed_conflict_id,
        AssetKind::Recording,
        Some(&local_project.id),
        "Ya (imported)",
        &format!("recordings/{suffixed_conflict_id}/clip.mp4"),
        &local_suffixed_bytes,
        530,
    );
    add_asset(
        &mut target_db,
        &target.library,
        &local_suffixed,
        &local_suffixed_bytes,
    );

    // Source bundle reuses the same ids (project + two assets) with different content,
    // plus one asset whose sha256 is already present locally under another id.
    let source = Profile::new();
    let mut source_db = source.open();
    let src_project = Project {
        id: local_project.id.clone(),
        name: "Proyecto".to_owned(),
        description: "desc del bundle".to_owned(),
        created_at_ms: 2_000,
        updated_at_ms: 2_100,
        deleted_at_ms: None,
    };
    source
        .raw()
        .execute(
            "INSERT INTO projects (id, name, description, created_at_ms, updated_at_ms, deleted_at_ms) \
             VALUES (?1, ?2, ?3, ?4, ?5, NULL)",
            rusqlite::params![
                src_project.id,
                src_project.name,
                src_project.description,
                src_project.created_at_ms,
                src_project.updated_at_ms
            ],
        )
        .expect("insert source project");

    let a1_bytes = pseudo_bytes(21, 2_700);
    let a1 = make_asset(
        &rec_conflict_id,
        AssetKind::Recording,
        Some(&src_project.id),
        "Vacaciones",
        &format!("recordings/{rec_conflict_id}/vacaciones.mp4"),
        &a1_bytes,
        2_200,
    );
    add_asset(&mut source_db, &source.library, &a1, &a1_bytes);
    source_db
        .save_edit(&rec_conflict_id, None, &raw_edl(&rec_conflict_id), 2_250)
        .expect("a1 edit");

    let a2_id = new_id();
    let a2 = make_asset(
        &a2_id,
        AssetKind::Screenshot,
        Some(&src_project.id),
        "Captura repetida",
        &format!("screenshots/{a2_id}.png"),
        &shared_shot_bytes,
        2_300,
    );
    add_asset(&mut source_db, &source.library, &a2, &shared_shot_bytes);
    source_db
        .save_edit(&a2_id, None, r#"{"v":1,"skipped":true}"#, 2_350)
        .expect("a2 edit");

    let a3_bytes = pseudo_bytes(22, 2_100);
    let a3 = make_asset(
        &suffixed_conflict_id,
        AssetKind::Recording,
        Some(&src_project.id),
        "Ya (imported)",
        &format!("recordings/{suffixed_conflict_id}/ya.mp4"),
        &a3_bytes,
        2_400,
    );
    add_asset(&mut source_db, &source.library, &a3, &a3_bytes);

    let bundle = source.dir.path().join("conflicts.rcproj");
    export_project_bundle(
        &source_db,
        &source.library,
        &src_project.id,
        "0.1.0",
        &bundle,
        EXPORT_MS,
    )
    .expect("export conflicts bundle");

    let files_before = list_tree(&target.library);
    let state_before = state_fingerprint(&target_db, &target);

    let plan = probe_bundle(&target_db, &target.library, &bundle).expect("probe conflicts");
    assert_eq!(
        plan.projects[0].disposition,
        ImportDisposition::ConflictRenamed
    );
    assert_eq!(plan.projects[0].name, "Proyecto (imported)");
    assert_eq!(plan.projects[0].source_id, local_project.id);
    let dispositions: BTreeMap<&str, (ImportDisposition, &str)> = plan
        .assets
        .iter()
        .map(|asset| {
            (
                asset.source_id.as_str(),
                (asset.disposition, asset.name.as_str()),
            )
        })
        .collect();
    assert_eq!(
        dispositions.get(rec_conflict_id.as_str()),
        Some(&(ImportDisposition::ConflictRenamed, "Vacaciones (imported)"))
    );
    assert_eq!(
        dispositions.get(a2_id.as_str()),
        Some(&(ImportDisposition::AlreadyPresent, "Captura repetida"))
    );
    assert_eq!(
        dispositions.get(suffixed_conflict_id.as_str()),
        Some(&(ImportDisposition::ConflictRenamed, "Ya (imported)"))
    );
    assert_eq!(plan.edits, 1, "edit of the deduped asset is not planned");
    assert_eq!(state_fingerprint(&target_db, &target), state_before);

    let report = import_bundle(&mut target_db, &target.library, &bundle).expect("import conflicts");
    assert_eq!(report.projects_added, 1);
    assert_eq!(report.assets_added, 2);
    assert_eq!(report.assets_deduped, 1);
    assert_eq!(report.assets_renamed, 2);
    assert_eq!(report.edits_imported, 1);
    assert_eq!(report.presets_imported, 0);
    assert_eq!(report.presets_skipped, 0);

    // Local rows are untouched.
    assert_eq!(
        target_db.get_project(&local_project.id).unwrap(),
        Some(local_project.clone())
    );
    assert_eq!(
        target_db.get_asset(&rec_conflict_id).unwrap(),
        Some(local_rec.clone())
    );
    assert_eq!(
        target_db.get_asset(&suffixed_conflict_id).unwrap(),
        Some(local_suffixed.clone())
    );
    assert_eq!(
        target_db.get_asset(&local_shot_id).unwrap(),
        Some(local_shot.clone())
    );

    // Project conflict → new id, " (imported)" suffix, description/created kept.
    let projects = target_db.list_projects(false).expect("projects");
    assert_eq!(projects.len(), 2);
    let new_project = projects
        .iter()
        .find(|project| project.id != local_project.id)
        .expect("renamed project");
    assert_eq!(new_project.name, "Proyecto (imported)");
    assert_eq!(new_project.description, "desc del bundle");
    assert_eq!(new_project.created_at_ms, 2_000);
    assert_eq!(new_project.deleted_at_ms, None);

    // A1: id conflict + renamed + new file + normalized edit.
    let assets = target_db
        .list_assets(&AssetFilter::default())
        .expect("assets");
    let imported_a1 = assets
        .iter()
        .find(|asset| asset.sha256.as_deref() == Some(sha256_hex(&a1_bytes).as_str()))
        .expect("renamed a1 row");
    assert_ne!(imported_a1.id, rec_conflict_id);
    assert!(is_valid_id(&imported_a1.id));
    assert_eq!(imported_a1.name, "Vacaciones (imported)");
    assert_eq!(
        imported_a1.project_id.as_deref(),
        Some(new_project.id.as_str())
    );
    assert_eq!(imported_a1.kind, AssetKind::Recording);
    assert_eq!(imported_a1.created_at_ms, a1.created_at_ms);
    assert_eq!(imported_a1.bytes, a1_bytes.len() as u64);
    assert!(
        imported_a1
            .rel_path
            .starts_with(&format!("recordings/{}/", imported_a1.id))
    );
    assert_eq!(
        fs::read(target.library.join(&imported_a1.rel_path)).expect("a1 media"),
        a1_bytes
    );
    let a1_edit = target_db
        .get_edit(&imported_a1.id)
        .expect("a1 edit")
        .expect("a1 edit row");
    assert_eq!(a1_edit.edl_json, normalized_edl(&rec_conflict_id).0);
    assert_eq!(a1_edit.revision, 1);

    // A2: same sha256 already live → AlreadyPresent: no row, no bytes, no edit.
    assert_eq!(target_db.get_asset(&a2_id).unwrap(), None);
    assert_eq!(target_db.get_edit(&a2_id).unwrap(), None);
    assert_eq!(
        target_db.find_asset_by_sha256(&shared_sha).unwrap(),
        Some(local_shot.clone())
    );
    assert_eq!(
        assets
            .iter()
            .filter(|asset| asset.sha256.as_deref() == Some(shared_sha.as_str()))
            .count(),
        1,
        "no duplicate row for already-present content"
    );
    let files_after = list_tree(&target.library);

    // A3: id conflict, name already ends with " (imported)" → not doubled.
    let imported_a3 = assets
        .iter()
        .find(|asset| asset.sha256.as_deref() == Some(sha256_hex(&a3_bytes).as_str()))
        .expect("renamed a3 row");
    assert_ne!(imported_a3.id, suffixed_conflict_id);
    assert_eq!(imported_a3.name, "Ya (imported)");
    assert_eq!(
        imported_a3.project_id.as_deref(),
        Some(new_project.id.as_str())
    );
    assert!(
        imported_a3
            .rel_path
            .starts_with(&format!("recordings/{}/", imported_a3.id))
    );
    assert_eq!(
        fs::read(target.library.join(&imported_a3.rel_path)).expect("a3 media"),
        a3_bytes
    );

    // Exactly two new files were written (A1 and A3); the deduped content was not copied.
    assert_eq!(files_after.len(), files_before.len() + 2);
    for old_path in files_before.keys() {
        assert_eq!(files_after.get(old_path), files_before.get(old_path));
    }
    let shared_files: Vec<&String> = files_after
        .iter()
        .filter(|(_, bytes)| sha256_hex(bytes) == shared_sha)
        .map(|(path, _)| path)
        .collect();
    assert_eq!(shared_files.len(), 1);
    assert_eq!(shared_files[0], &local_shot.rel_path);
}

#[test]
fn importing_same_bundle_twice_dedupes_media_presets_and_edits() {
    // Source: two projects (one with a quick capture), an edit and two presets.
    let profile = Profile::new();
    let mut db = profile.open();
    let p1 = db.create_project("Principal", "uno", 100).expect("p1");
    let p2 = db.create_project("Secundario", "", 110).expect("p2");

    let rec_id = new_id();
    let rec_bytes = pseudo_bytes(50, 4_000);
    let rec = make_asset(
        &rec_id,
        AssetKind::Recording,
        Some(&p1.id),
        "Grabación",
        &format!("recordings/{rec_id}/clip.mp4"),
        &rec_bytes,
        120,
    );
    add_asset(&mut db, &profile.library, &rec, &rec_bytes);
    db.save_edit(&rec_id, None, &raw_edl(&rec_id), 130)
        .expect("rec edit");

    let shot_id = new_id();
    let shot_bytes = pseudo_bytes(51, 1_500);
    let shot = make_asset(
        &shot_id,
        AssetKind::Screenshot,
        Some(&p2.id),
        "Captura P2",
        &format!("screenshots/{shot_id}.png"),
        &shot_bytes,
        140,
    );
    add_asset(&mut db, &profile.library, &shot, &shot_bytes);

    let quick_id = new_id();
    let quick_bytes = pseudo_bytes(52, 900);
    let quick = make_asset(
        &quick_id,
        AssetKind::Screenshot,
        None,
        "Rápida",
        &format!("screenshots/{quick_id}.png"),
        &quick_bytes,
        150,
    );
    add_asset(&mut db, &profile.library, &quick, &quick_bytes);

    let preset_rec = "01930000-0000-7000-8000-0000000000a1";
    let preset_exp = "01930000-0000-7000-8000-0000000000a2";
    insert_preset(
        &profile,
        preset_rec,
        "record",
        "Mi grabación",
        r#"{"v":1}"#,
        false,
        (160, 160),
    );
    insert_preset(
        &profile,
        preset_exp,
        "export",
        "Mi export",
        r#"{"v":1}"#,
        false,
        (170, 170),
    );

    let bundle = profile.dir.path().join("library.rcproj");
    export_library_bundle(&db, &profile.library, "0.1.0", &bundle, EXPORT_MS).expect("export");
    drop(db);

    // First import into a fresh profile.
    let target = Profile::new();
    let mut target_db = target.open();
    let first = import_bundle(&mut target_db, &target.library, &bundle).expect("first import");
    assert_eq!(first.projects_added, 2);
    assert_eq!(first.assets_added, 3);
    assert_eq!(first.assets_deduped, 0);
    assert_eq!(first.assets_renamed, 0);
    assert_eq!(first.edits_imported, 1);
    assert_eq!(first.presets_imported, 2);
    assert_eq!(first.presets_skipped, 0);

    let files_after_first = list_tree(&target.library);
    let paths_after_first = list_all_paths(&target.library);
    assert_eq!(files_after_first.len(), 3);
    let state_after_first = state_fingerprint(&target_db, &target);

    // Second run: projects conflict → re-added; assets/edits/presets dedupe.
    let plan = probe_bundle(&target_db, &target.library, &bundle).expect("probe second");
    assert_eq!(plan.projects.len(), 2);
    assert!(
        plan.projects
            .iter()
            .all(|project| project.disposition == ImportDisposition::ConflictRenamed)
    );
    assert!(
        plan.assets
            .iter()
            .all(|asset| asset.disposition == ImportDisposition::AlreadyPresent)
    );
    assert_eq!(plan.edits, 0);
    assert_eq!(plan.presets, 0);

    let second = import_bundle(&mut target_db, &target.library, &bundle).expect("second import");
    assert_eq!(second.projects_added, 2);
    assert_eq!(second.assets_added, 0);
    assert_eq!(second.assets_deduped, 3);
    assert_eq!(second.assets_renamed, 0);
    assert_eq!(second.edits_imported, 0);
    assert_eq!(second.presets_imported, 0);
    assert_eq!(second.presets_skipped, 2);

    // No new file or directory was created by the second import.
    assert_eq!(list_tree(&target.library), files_after_first);
    assert_eq!(list_all_paths(&target.library), paths_after_first);

    // DB: 4 projects, 3 assets, 1 edit, 2 presets.
    let projects = target_db.list_projects(false).expect("projects");
    assert_eq!(projects.len(), 4);
    let mut names: Vec<&str> = projects.iter().map(|p| p.name.as_str()).collect();
    names.sort_unstable();
    assert_eq!(
        names,
        vec![
            "Principal",
            "Principal (imported)",
            "Secundario",
            "Secundario (imported)"
        ]
    );
    let assets = target_db
        .list_assets(&AssetFilter::default())
        .expect("assets");
    assert_eq!(assets.len(), 3);
    let asset_ids: HashSet<&str> = assets.iter().map(|a| a.id.as_str()).collect();
    assert_eq!(
        asset_ids,
        HashSet::from([rec_id.as_str(), shot_id.as_str(), quick_id.as_str()])
    );
    assert!(target_db.get_edit(&rec_id).unwrap().is_some());
    for id in [&shot_id, &quick_id] {
        assert_eq!(target_db.get_edit(id).unwrap(), None);
    }
    let conn = target.raw();
    let preset_count: i64 = conn
        .query_row("SELECT COUNT(*) FROM presets", [], |row| row.get(0))
        .expect("preset count");
    assert_eq!(preset_count, 2);
    // Only the four new project rows changed the DB fingerprint; assets/edits/presets are intact.
    let state_after_second = state_fingerprint(&target_db, &target);
    for line in state_after_first
        .lines()
        .filter(|line| line.starts_with("A:") || line.starts_with("E:"))
    {
        assert!(
            state_after_second.contains(line),
            "asset/edit changed: {line}"
        );
    }
}

#[test]
fn import_dedupes_assets_sharing_content_within_one_bundle() {
    let profile = Profile::new();
    let mut db = profile.open();
    let project = db.create_project("Duplicados", "", 100).expect("project");
    let shared = pseudo_bytes(70, 3_000);
    let id_a = new_id();
    let id_b = new_id();
    // Assets are exported ordered by id; the lower id is imported first.
    let (first_id, second_id) = if id_a < id_b {
        (id_a, id_b)
    } else {
        (id_b, id_a)
    };
    for (id, name, file) in [
        (&first_id, "Copia A", "a.mp4"),
        (&second_id, "Copia B", "b.mp4"),
    ] {
        let asset = make_asset(
            id,
            AssetKind::Recording,
            Some(&project.id),
            name,
            &format!("recordings/{id}/{file}"),
            &shared,
            110,
        );
        add_asset(&mut db, &profile.library, &asset, &shared);
    }
    let bundle = profile.dir.path().join("dupes.rcproj");
    let summary = export_project_bundle(
        &db,
        &profile.library,
        &project.id,
        "0.1.0",
        &bundle,
        EXPORT_MS,
    )
    .expect("export duplicates");
    assert_eq!(summary.asset_count, 2);
    assert_eq!(summary.file_count, 1, "identical content is written once");
    assert_eq!(summary.media_bytes, shared.len() as u64);
    drop(db);

    let target = Profile::new();
    let mut target_db = target.open();
    let plan = probe_bundle(&target_db, &target.library, &bundle).expect("probe duplicates");
    let first_plan = plan
        .assets
        .iter()
        .find(|asset| asset.source_id == first_id)
        .expect("first planned");
    let second_plan = plan
        .assets
        .iter()
        .find(|asset| asset.source_id == second_id)
        .expect("second planned");
    assert_eq!(first_plan.disposition, ImportDisposition::New);
    assert_eq!(second_plan.disposition, ImportDisposition::AlreadyPresent);

    let report =
        import_bundle(&mut target_db, &target.library, &bundle).expect("import duplicates");
    assert_eq!(report.projects_added, 1);
    assert_eq!(report.assets_added, 1);
    assert_eq!(report.assets_deduped, 1);
    assert_eq!(report.assets_renamed, 0);
    assert!(target_db.get_asset(&first_id).unwrap().is_some());
    assert!(target_db.get_asset(&second_id).unwrap().is_none());
    assert_eq!(target_db.count_assets(&AssetFilter::default()).unwrap(), 1);
    assert_eq!(list_tree(&target.library).len(), 1);
}

// ---------------------------------------------------------------------------
// Malicious and invalid archives
// ---------------------------------------------------------------------------

#[test]
fn rejects_unsafe_entry_names_and_unexpected_entries() {
    let (profile, mut db, parts) = negative_env();
    let hex = "a".repeat(64);

    // Path traversal, absolute paths, backslashes, ADS, non-UTF-8, controls, long names.
    for bad_name in [
        "../evil.mkv".to_owned(),
        "a/../evil.mkv".to_owned(),
        "/evil.mkv".to_owned(),
        "media\\abc.mkv".to_owned(),
        "media/x:stream".to_owned(),
        "a/../b".to_owned(),
        "a/./b".to_owned(),
        "a//b".to_owned(),
        "C:/evil.mkv".to_owned(),
        "media/\u{0001}.mp4".to_owned(),
        format!("media/{}.mp4", "b".repeat(520)),
    ] {
        let crafted = mutated(&parts, |p| {
            p.push((bad_name.clone(), b"payload".to_vec()));
        });
        assert_rejected_parts(&profile, &mut db, &crafted, "zip_slip");
    }

    // Names outside the allowlist (bad hex, uppercase hex, bad extension, unknown files).
    for unexpected in [
        format!("media/{}.mp4", hex.to_uppercase()),
        format!("media/{}.mp4", "a".repeat(63)),
        format!("media/{}.mp4", "g".repeat(64)),
        format!("media/{hex}.exe"),
        format!("media/{hex}.MP4"),
        format!("media/{hex}.mp4.bak"),
        format!("thumbnails/{hex}.png"),
        format!("thumbnails/{}.jpg", "A".repeat(64)),
        "README.txt".to_owned(),
        "data/other.json".to_owned(),
        "media/.mp4".to_owned(),
    ] {
        let crafted = mutated(&parts, |p| {
            p.push((unexpected.clone(), b"x".to_vec()));
        });
        assert_rejected_parts(&profile, &mut db, &crafted, "unexpected_entry");
    }

    // Non-UTF-8 entry name.
    let path = profile.dir.path().join("non-utf8.rcproj");
    write_raw_name_zip(&path, b"media/\xff\xfe.mp4", b"data");
    assert_rejected_file(&profile, &mut db, &path, "zip_slip");
}

#[test]
fn rejects_hash_size_and_bomb_cases() {
    let (profile, mut db, parts) = negative_env();
    let media_names: Vec<String> = parts
        .iter()
        .filter(|(name, _)| name.starts_with("media/"))
        .map(|(name, _)| name.clone())
        .collect();
    assert!(!media_names.is_empty());
    let first_media = media_names[0].clone();
    let first_ext = first_media.rsplit_once('.').expect("ext").1.to_owned();

    // Content altered vs manifest/filename → hash_mismatch.
    let altered = mutated(&parts, |p| {
        if let Some((_, data)) = p.iter_mut().find(|(name, _)| name == &first_media) {
            data[0] ^= 0xff;
        }
    });
    assert_rejected_parts(&profile, &mut db, &altered, "hash_mismatch");

    // File name hash disagrees with the content (renamed entry + manifest + export path).
    let other_hash = "f".repeat(64);
    let other_name = format!("media/{other_hash}.{first_ext}");
    let renamed = mutated(&parts, |p| {
        let mut manifest = manifest_value(p);
        for file in manifest["files"].as_array_mut().expect("files") {
            if file["path"] == first_media.as_str() {
                file["path"] = json!(other_name);
                file["sha256"] = json!(other_hash);
            }
        }
        set_manifest(p, &manifest);
        let mut export = export_value(p);
        for asset in export["assets"].as_array_mut().expect("assets") {
            if asset["media"] == first_media.as_str() {
                asset["media"] = json!(other_name);
                asset["sha256"] = json!(other_hash);
            }
        }
        set_export(p, &export);
        if let Some((name, _)) = p.iter_mut().find(|(name, _)| name == &first_media) {
            *name = other_name;
        }
    });
    assert_rejected_parts(&profile, &mut db, &renamed, "hash_mismatch");

    // Manifest sha256 disagrees with its own media file name → bad_manifest.
    let manifest_sha = mutated(&parts, |p| {
        let mut manifest = manifest_value(p);
        manifest["files"][0]["sha256"] = json!("0".repeat(64));
        set_manifest(p, &manifest);
    });
    assert_rejected_parts(&profile, &mut db, &manifest_sha, "bad_manifest");

    // Manifest byte count disagrees with the ZIP entry → size_mismatch.
    let manifest_bytes = mutated(&parts, |p| {
        let mut manifest = manifest_value(p);
        let bytes = manifest["files"][0]["bytes"].as_u64().expect("bytes");
        manifest["files"][0]["bytes"] = json!(bytes + 1);
        set_manifest(p, &manifest);
    });
    assert_rejected_parts(&profile, &mut db, &manifest_bytes, "size_mismatch");

    // Export asset byte count disagrees with the verified media → size_mismatch.
    let export_bytes = mutated(&parts, |p| {
        let mut export = export_value(p);
        let bytes = export["assets"][0]["bytes"].as_u64().expect("bytes");
        export["assets"][0]["bytes"] = json!(bytes + 1);
        set_export(p, &export);
    });
    assert_rejected_parts(&profile, &mut db, &export_bytes, "size_mismatch");

    // Export asset sha256 disagrees with the verified media → hash_mismatch.
    let export_sha = mutated(&parts, |p| {
        let mut export = export_value(p);
        let current = export["assets"][0]["sha256"]
            .as_str()
            .expect("sha")
            .to_owned();
        let wrong = if current == "0".repeat(64) {
            "1".repeat(64)
        } else {
            "0".repeat(64)
        };
        export["assets"][0]["sha256"] = json!(wrong);
        set_export(p, &export);
    });
    assert_rejected_parts(&profile, &mut db, &export_sha, "hash_mismatch");

    // Unlisted extra media entry → unlisted_entry.
    let unlisted_name = format!("media/{}.{first_ext}", "e".repeat(64));
    let unlisted = mutated(&parts, |p| {
        p.push((unlisted_name.clone(), pseudo_bytes(90, 64)));
    });
    assert_rejected_parts(&profile, &mut db, &unlisted, "unlisted_entry");

    // Manifest lists a file that is missing from the ZIP → missing_entry.
    let missing = mutated(&parts, |p| {
        let mut manifest = manifest_value(p);
        manifest["files"]
            .as_array_mut()
            .expect("files")
            .push(json!({
                "path": format!("media/{}.mp4", "c".repeat(64)),
                "sha256": "c".repeat(64),
                "bytes": 10,
                "kind": "media"
            }));
        set_manifest(p, &manifest);
    });
    assert_rejected_parts(&profile, &mut db, &missing, "missing_entry");

    // Per-file declared size above 16 GiB → too_large.
    let single_too_large = mutated(&parts, |p| {
        let mut manifest = manifest_value(p);
        manifest["files"][0]["bytes"] = json!(17u64 * 1024 * 1024 * 1024);
        set_manifest(p, &manifest);
    });
    assert_rejected_parts(&profile, &mut db, &single_too_large, "too_large");

    // Total declared media above 128 GiB → too_large (checked before ZIP lookups).
    let total_too_large = mutated(&parts, |p| {
        let mut manifest = manifest_value(p);
        let files = manifest["files"].as_array_mut().expect("files");
        for index in 0..9 {
            let hash = format!("{:064x}", index + 1000);
            files.push(json!({
                "path": format!("media/{hash}.mp4"),
                "sha256": hash,
                "bytes": 15u64 * 1024 * 1024 * 1024,
                "kind": "media"
            }));
        }
        set_manifest(p, &manifest);
    });
    assert_rejected_parts(&profile, &mut db, &total_too_large, "too_large");

    // Zip bomb: a >1 MiB entry deflated to a few KB trips the 200:1 ratio guard.
    let zeros = vec![0u8; 4 * 1024 * 1024];
    let bomb_hash = sha256_hex(&zeros);
    let bomb_name = format!("media/{bomb_hash}.{first_ext}");
    let bomb_path = profile.dir.path().join("bomb.rcproj");
    let mut bomb_parts = parts.clone();
    set_part(&mut bomb_parts, &bomb_name, zeros);
    write_parts_with_deflated(&bomb_path, &bomb_parts, &[bomb_name.as_str()]);
    let mut probe_archive =
        ZipArchive::new(File::open(&bomb_path).expect("bomb zip")).expect("archive");
    let bomb_entry = probe_archive
        .by_name(&bomb_name)
        .expect("bomb entry present");
    assert!(
        (bomb_entry.compressed_size() as u128) * 200 < u128::from(bomb_entry.size()),
        "test fixture must actually compress past the ratio guard ({} -> {})",
        bomb_entry.size(),
        bomb_entry.compressed_size()
    );
    drop(bomb_entry);
    drop(probe_archive);
    assert_rejected_file(&profile, &mut db, &bomb_path, "zip_bomb");
}

#[test]
fn rejects_structural_archive_offenses() {
    let (profile, mut db, parts) = negative_env();
    let path = profile.dir.path().join("crafted.rcproj");

    // Extra non-media entry with an unknown name.
    let extra_name = mutated(&parts, |p| {
        p.push(("notes.txt".to_owned(), b"hello".to_vec()));
    });
    assert_rejected_parts(&profile, &mut db, &extra_name, "unexpected_entry");

    // Directory entry.
    write_parts_with_directory(&path, &parts, "media/");
    assert_rejected_file(&profile, &mut db, &path, "unexpected_entry");

    // Symlink entry.
    write_parts_with_symlink(
        &path,
        &parts,
        &format!("media/{}.mp4", "d".repeat(64)),
        "/etc/passwd",
    );
    assert_rejected_file(&profile, &mut db, &path, "symlink_entry");

    // Encrypted flag set on entries.
    write_zip_with_encrypted_flag(&path, &parts);
    assert_rejected_file(&profile, &mut db, &path, "encrypted_entry");

    // Case-insensitive duplicate entry name.
    let duplicate = mutated(&parts, |p| {
        p.push(("Manifest.json".to_owned(), b"{}".to_vec()));
    });
    assert_rejected_parts(&profile, &mut db, &duplicate, "duplicate_entry");

    // Duplicate path inside manifest.files.
    let duplicate_manifest = mutated(&parts, |p| {
        let mut manifest = manifest_value(p);
        let first = manifest["files"][0].clone();
        manifest["files"].as_array_mut().expect("files").push(first);
        set_manifest(p, &manifest);
    });
    assert_rejected_parts(&profile, &mut db, &duplicate_manifest, "bad_manifest");

    // Missing data/export.json.
    let no_export = mutated(&parts, |p| remove_part(p, "data/export.json"));
    assert_rejected_parts(&profile, &mut db, &no_export, "missing_entry");

    // Missing manifest.json.
    let no_manifest = mutated(&parts, |p| remove_part(p, "manifest.json"));
    assert_rejected_parts(&profile, &mut db, &no_manifest, "bad_manifest");

    // Not a ZIP / unreadable file / missing file.
    fs::write(&path, b"definitely not a zip archive").expect("write garbage");
    assert_rejected_file(&profile, &mut db, &path, "bad_zip");
    fs::remove_file(&path).expect("remove garbage");
    assert_rejected_file(&profile, &mut db, &path, "bad_zip");

    // Too many entries (20,001 > 20,000), checked before any name validation.
    let mut huge = Vec::with_capacity(20_001);
    for index in 0..20_001u32 {
        huge.push((format!("entry-{index}"), Vec::new()));
    }
    assert_rejected_parts(&profile, &mut db, &huge, "too_many_entries");
}

#[test]
fn rejects_bad_manifest_and_versions() {
    let (profile, mut db, parts) = negative_env();

    let unknown_field = mutated(&parts, |p| {
        let mut manifest = manifest_value(p);
        manifest["future_field"] = json!(true);
        set_manifest(p, &manifest);
    });
    assert_rejected_parts(&profile, &mut db, &unknown_field, "bad_manifest");

    let not_json = mutated(&parts, |p| {
        set_part(p, "manifest.json", b"{not json".to_vec())
    });
    assert_rejected_parts(&profile, &mut db, &not_json, "bad_manifest");

    let future_version = mutated(&parts, |p| {
        let mut manifest = manifest_value(p);
        manifest["format_version"] = json!(2);
        set_manifest(p, &manifest);
    });
    assert_rejected_parts(&profile, &mut db, &future_version, "unsupported_version");

    let zero_version = mutated(&parts, |p| {
        let mut manifest = manifest_value(p);
        manifest["format_version"] = json!(0);
        set_manifest(p, &manifest);
    });
    assert_rejected_parts(&profile, &mut db, &zero_version, "bad_manifest");

    let wrong_format = mutated(&parts, |p| {
        let mut manifest = manifest_value(p);
        manifest["format"] = json!("some-other-format");
        set_manifest(p, &manifest);
    });
    assert_rejected_parts(&profile, &mut db, &wrong_format, "bad_manifest");

    for (field, value, code) in [
        ("scope", json!("everything"), "bad_manifest"),
        ("bundle_id", json!("not-a-uuid"), "bad_manifest"),
        ("exported_at", json!("2026-12-25 18:03:22"), "bad_manifest"),
        ("exported_at", json!("2026-13-40T25:61:61Z"), "bad_manifest"),
        ("app_version", json!("   "), "bad_manifest"),
        ("app_version", json!("x".repeat(300)), "bad_manifest"),
    ] {
        let crafted = mutated(&parts, |p| {
            let mut manifest = manifest_value(p);
            manifest[field] = value.clone();
            set_manifest(p, &manifest);
        });
        assert_rejected_parts(&profile, &mut db, &crafted, code);
    }

    // Missing manifest field (counts.presets).
    let missing_field = mutated(&parts, |p| {
        let mut manifest = manifest_value(p);
        manifest["counts"]
            .as_object_mut()
            .expect("counts")
            .remove("presets");
        set_manifest(p, &manifest);
    });
    assert_rejected_parts(&profile, &mut db, &missing_field, "bad_manifest");

    // Manifest file kind other than "media" (even with a valid thumbnail path).
    let thumb_kind = mutated(&parts, |p| {
        let mut manifest = manifest_value(p);
        let thumb = format!("thumbnails/{}.jpg", "b".repeat(64));
        manifest["files"][0]["path"] = json!(thumb);
        manifest["files"][0]["sha256"] = json!("b".repeat(64));
        manifest["files"][0]["kind"] = json!("thumbnail");
        set_manifest(p, &manifest);
    });
    assert_rejected_parts(&profile, &mut db, &thumb_kind, "bad_manifest");

    // Unsafe path inside manifest.files is rejected as zip_slip.
    let manifest_slip = mutated(&parts, |p| {
        let mut manifest = manifest_value(p);
        manifest["files"][0]["path"] = json!("../evil.mp4");
        set_manifest(p, &manifest);
    });
    assert_rejected_parts(&profile, &mut db, &manifest_slip, "zip_slip");

    // Oversized manifest.json (> 4 MiB) → too_large.
    let mut padded = serde_json::to_vec(&manifest_value(&parts)).expect("manifest bytes");
    padded.resize(4 * 1024 * 1024 + 1, b' ');
    let oversized = mutated(&parts, |p| set_part(p, "manifest.json", padded.clone()));
    assert_rejected_parts(&profile, &mut db, &oversized, "too_large");

    // Export document version: future → unsupported_version; 0 → bad_export.
    let future_export = mutated(&parts, |p| {
        let mut export = export_value(p);
        export["v"] = json!(2);
        set_export(p, &export);
    });
    assert_rejected_parts(&profile, &mut db, &future_export, "unsupported_version");

    let zero_export = mutated(&parts, |p| {
        let mut export = export_value(p);
        export["v"] = json!(0);
        set_export(p, &export);
    });
    assert_rejected_parts(&profile, &mut db, &zero_export, "bad_export");
}

#[test]
fn rejects_bad_export_rows_and_edls() {
    let (profile, mut db, parts) = negative_env();
    let export = export_value(&parts);
    let recording_id = export["assets"]
        .as_array()
        .expect("assets")
        .iter()
        .find(|asset| asset["kind"] == "recording")
        .expect("recording asset")["id"]
        .as_str()
        .expect("id")
        .to_owned();
    let screenshot_id = export["assets"]
        .as_array()
        .expect("assets")
        .iter()
        .find(|asset| asset["kind"] == "screenshot")
        .expect("screenshot asset")["id"]
        .as_str()
        .expect("id")
        .to_owned();

    // Strict serde: unknown fields in export, asset, edit and preset rows.
    let extra_top = mutated(&parts, |p| {
        let mut export = export_value(p);
        export["extra"] = json!(1);
        set_export(p, &export);
    });
    assert_rejected_parts(&profile, &mut db, &extra_top, "bad_export");

    let asset_rel_path = mutated(&parts, |p| {
        let mut export = export_value(p);
        export["assets"][0]["rel_path"] = json!("recordings/leak/clip.mp4");
        set_export(p, &export);
    });
    assert_rejected_parts(&profile, &mut db, &asset_rel_path, "bad_export");

    let edit_extra = mutated(&parts, |p| {
        let mut export = export_value(p);
        export["edits"][0]["extra"] = json!(1);
        set_export(p, &export);
    });
    assert_rejected_parts(&profile, &mut db, &edit_extra, "bad_export");

    let preset_extra = mutated(&parts, |p| {
        let mut export = export_value(p);
        export["presets"]
            .as_array_mut()
            .expect("presets")
            .push(json!({
                "id": "01930000-0000-7000-8000-0000000000b1",
                "kind": "record",
                "name": "Preset válido",
                "payload_json": "{\"v\":1}",
                "builtin": false,
                "created_at_ms": 1,
                "updated_at_ms": 2,
                "unknown": true
            }));
        set_export(p, &export);
    });
    assert_rejected_parts(&profile, &mut db, &preset_extra, "bad_export");

    // EDL mutations on the recording edit.
    let mutate_edl = |parts: &[(String, Vec<u8>)], change: &dyn Fn(&mut Value)| {
        mutated(parts, |p| {
            let mut export = export_value(p);
            let raw = export["edits"][0]["edl_json"]
                .as_str()
                .expect("edl")
                .to_owned();
            let mut edl: Value = serde_json::from_str(&raw).expect("edl json");
            change(&mut edl);
            export["edits"][0]["edl_json"] = json!(serde_json::to_string(&edl).expect("edl text"));
            set_export(p, &export);
        })
    };

    let edl_unknown = mutate_edl(&parts, &|edl| {
        edl["unexpected"] = json!(true);
    });
    assert_rejected_parts(&profile, &mut db, &edl_unknown, "bad_export");

    let edl_v2 = mutate_edl(&parts, &|edl| {
        edl["v"] = json!(2);
    });
    assert_rejected_parts(&profile, &mut db, &edl_v2, "bad_export");

    let edl_overlay_traversal = mutate_edl(&parts, &|edl| {
        edl["overlays"][0]["file"] = json!("../x.mkv");
    });
    assert_rejected_parts(&profile, &mut db, &edl_overlay_traversal, "bad_export");

    let edl_camera_backslash = mutate_edl(&parts, &|edl| {
        edl["source"]["camera"] = json!({"file": "work\\cam.mkv", "duration_ms": 5_000});
    });
    assert_rejected_parts(&profile, &mut db, &edl_camera_backslash, "bad_export");

    let edl_bad_range = mutate_edl(&parts, &|edl| {
        edl["keep"] = json!([{"in_ms": 0, "out_ms": 99_999}]);
    });
    assert_rejected_parts(&profile, &mut db, &edl_bad_range, "bad_export");

    let edl_not_json = mutated(&parts, |p| {
        let mut export = export_value(p);
        export["edits"][0]["edl_json"] = json!("{broken");
        set_export(p, &export);
    });
    assert_rejected_parts(&profile, &mut db, &edl_not_json, "bad_export");

    // Screenshot edit must at least be valid JSON.
    let screenshot_edit_bad_json = mutated(&parts, |p| {
        let mut export = export_value(p);
        export["edits"].as_array_mut().expect("edits").push(json!({
            "asset_id": screenshot_id,
            "revision": 1,
            "edl_json": "not json at all",
            "updated_at_ms": 5
        }));
        set_export(p, &export);
    });
    assert_rejected_parts(&profile, &mut db, &screenshot_edit_bad_json, "bad_export");

    // Asset kind ↔ extension mismatch (recording pointing at the PNG media).
    let kind_mismatch = mutated(&parts, |p| {
        let mut export = export_value(p);
        let png_media = export["assets"]
            .as_array()
            .expect("assets")
            .iter()
            .find(|asset| asset["kind"] == "screenshot")
            .expect("screenshot")["media"]
            .clone();
        for asset in export["assets"].as_array_mut().expect("assets") {
            if asset["id"] == recording_id.as_str() {
                asset["media"] = png_media.clone();
            }
        }
        set_export(p, &export);
    });
    assert_rejected_parts(&profile, &mut db, &kind_mismatch, "bad_export");

    // Asset referencing media that is not in the bundle.
    let missing_media_ref = mutated(&parts, |p| {
        let mut export = export_value(p);
        export["assets"][0]["media"] = json!(format!("media/{}.mp4", "a".repeat(64)));
        set_export(p, &export);
    });
    assert_rejected_parts(&profile, &mut db, &missing_media_ref, "bad_export");

    // Invalid / duplicate ids.
    let bad_id = mutated(&parts, |p| {
        let mut export = export_value(p);
        export["assets"][0]["id"] = json!("not-a-uuid");
        set_export(p, &export);
    });
    assert_rejected_parts(&profile, &mut db, &bad_id, "bad_export");

    let duplicate_asset = mutated(&parts, |p| {
        let mut export = export_value(p);
        export["assets"][1]["id"] = json!(recording_id);
        set_export(p, &export);
    });
    assert_rejected_parts(&profile, &mut db, &duplicate_asset, "bad_export");

    let duplicate_project = mutated(&parts, |p| {
        let mut export = export_value(p);
        let clone = export["projects"][0].clone();
        export["projects"]
            .as_array_mut()
            .expect("projects")
            .push(clone);
        set_export(p, &export);
    });
    assert_rejected_parts(&profile, &mut db, &duplicate_project, "bad_export");

    // Edit referencing an unknown asset / duplicate edit for one asset.
    let orphan_edit = mutated(&parts, |p| {
        let mut export = export_value(p);
        export["edits"].as_array_mut().expect("edits").push(json!({
            "asset_id": "01930000-0000-7000-8000-0000000000c2",
            "revision": 1,
            "edl_json": "{}",
            "updated_at_ms": 1
        }));
        set_export(p, &export);
    });
    assert_rejected_parts(&profile, &mut db, &orphan_edit, "bad_export");

    let duplicate_edit = mutated(&parts, |p| {
        let mut export = export_value(p);
        let first = export["edits"][0].clone();
        export["edits"].as_array_mut().expect("edits").push(first);
        set_export(p, &export);
    });
    assert_rejected_parts(&profile, &mut db, &duplicate_edit, "bad_export");

    // Names and descriptions.
    let bad_project_name = mutated(&parts, |p| {
        let mut export = export_value(p);
        export["projects"][0]["name"] = json!("   ");
        set_export(p, &export);
    });
    assert_rejected_parts(&profile, &mut db, &bad_project_name, "bad_export");

    let long_project_name = mutated(&parts, |p| {
        let mut export = export_value(p);
        export["projects"][0]["name"] = json!("p".repeat(121));
        set_export(p, &export);
    });
    assert_rejected_parts(&profile, &mut db, &long_project_name, "bad_export");

    let long_description = mutated(&parts, |p| {
        let mut export = export_value(p);
        export["projects"][0]["description"] = json!("d".repeat(2001));
        set_export(p, &export);
    });
    assert_rejected_parts(&profile, &mut db, &long_description, "bad_export");

    let long_asset_name = mutated(&parts, |p| {
        let mut export = export_value(p);
        export["assets"][0]["name"] = json!("n".repeat(201));
        set_export(p, &export);
    });
    assert_rejected_parts(&profile, &mut db, &long_asset_name, "bad_export");

    // Project-scope bundle with zero projects.
    let no_projects = mutated(&parts, |p| {
        let mut export = export_value(p);
        export["projects"] = json!([]);
        set_export(p, &export);
    });
    assert_rejected_parts(&profile, &mut db, &no_projects, "bad_export");

    // Asset of a project bundle must belong to the exported project.
    let orphan_quick = mutated(&parts, |p| {
        let mut export = export_value(p);
        export["assets"][0]["project_id"] = Value::Null;
        set_export(p, &export);
    });
    assert_rejected_parts(&profile, &mut db, &orphan_quick, "bad_export");

    // Invalid thumbnail reference.
    let bad_thumbnail = mutated(&parts, |p| {
        let mut export = export_value(p);
        export["assets"][0]["thumbnail"] = json!("../thumb.jpg");
        set_export(p, &export);
    });
    assert_rejected_parts(&profile, &mut db, &bad_thumbnail, "bad_export");

    // Presets: bad kind, invalid payload, name too long.
    for (kind, name, payload) in [
        ("bogus", "Preset", r#"{"v":1}"#),
        ("record", "Preset", "not json"),
        ("record", "n".repeat(81).as_str(), r#"{"v":1}"#),
    ] {
        let crafted = mutated(&parts, |p| {
            let mut export = export_value(p);
            export["presets"]
                .as_array_mut()
                .expect("presets")
                .push(json!({
                    "id": "01930000-0000-7000-8000-0000000000b2",
                    "kind": kind,
                    "name": name,
                    "payload_json": payload,
                    "builtin": false,
                    "created_at_ms": 1,
                    "updated_at_ms": 2
                }));
            set_export(p, &export);
        });
        assert_rejected_parts(&profile, &mut db, &crafted, "bad_export");
    }
}

// ---------------------------------------------------------------------------
// Paths, foreign bundles, atomic export, rollback
// ---------------------------------------------------------------------------

#[test]
fn imported_paths_use_sanitized_unique_names() {
    let profile = Profile::new();
    let mut db = profile.open();
    let project = db.create_project("Rutas", "", 100).expect("project");

    let mut shot_shas: Vec<String> = Vec::new();
    for (name, tag, len) in [
        ("CON", 60u8, 300usize),
        ("vacaciones:playa?<verano>", 61, 310),
        ("Captura", 62, 320),
        ("Captura", 63, 330),
    ] {
        let id = new_id();
        let bytes = pseudo_bytes(tag, len);
        let rel = format!("screenshots/{id}.png");
        let asset = make_asset(
            &id,
            AssetKind::Screenshot,
            Some(&project.id),
            name,
            &rel,
            &bytes,
            200,
        );
        add_asset(&mut db, &profile.library, &asset, &bytes);
        shot_shas.push(sha256_hex(&bytes));
    }

    let mut rec_ids: Vec<String> = Vec::new();
    for (name, tag, len) in [
        ("CON", 64u8, 700usize),
        ("...", 65, 710),
        ("a/b:c", 66, 720),
    ] {
        let id = new_id();
        let bytes = pseudo_bytes(tag, len);
        let rel = format!("recordings/{id}/clip.mp4");
        let asset = make_asset(
            &id,
            AssetKind::Recording,
            Some(&project.id),
            name,
            &rel,
            &bytes,
            300,
        );
        add_asset(&mut db, &profile.library, &asset, &bytes);
        rec_ids.push(id);
    }

    let long_id = new_id();
    let long_bytes = pseudo_bytes(67, 730);
    let long_name = "z".repeat(200);
    let long_asset = make_asset(
        &long_id,
        AssetKind::Recording,
        Some(&project.id),
        &long_name,
        &format!("recordings/{long_id}/long.mp4"),
        &long_bytes,
        310,
    );
    add_asset(&mut db, &profile.library, &long_asset, &long_bytes);

    let bundle = profile.dir.path().join("paths.rcproj");
    export_project_bundle(
        &db,
        &profile.library,
        &project.id,
        "0.1.0",
        &bundle,
        EXPORT_MS,
    )
    .expect("export");
    drop(db);

    let target = Profile::new();
    let mut target_db = target.open();
    // Pre-existing orphan file with a colliding screenshot name forces -2/-3 suffixes.
    write_library_file(&target.library, "screenshots/Captura.png", b"orphan");
    let report = import_bundle(&mut target_db, &target.library, &bundle).expect("import");
    assert_eq!(report.assets_added, 8);
    assert_eq!(report.assets_deduped, 0);
    // Pre-existing orphan file is untouched.
    assert_eq!(
        fs::read(target.library.join("screenshots/Captura.png")).expect("orphan"),
        b"orphan"
    );

    let rel_for_sha = |sha: &str| -> String {
        target_db
            .list_assets(&AssetFilter::default())
            .expect("assets")
            .into_iter()
            .find(|asset| asset.sha256.as_deref() == Some(sha))
            .expect("asset by sha")
            .rel_path
    };
    assert_eq!(rel_for_sha(&shot_shas[0]), "screenshots/_CON.png");
    assert_eq!(
        rel_for_sha(&shot_shas[1]),
        "screenshots/vacaciones_playa__verano_.png"
    );
    let captura_paths: HashSet<String> = [rel_for_sha(&shot_shas[2]), rel_for_sha(&shot_shas[3])]
        .into_iter()
        .collect();
    assert_eq!(
        captura_paths,
        HashSet::from([
            "screenshots/Captura-2.png".to_owned(),
            "screenshots/Captura-3.png".to_owned()
        ])
    );

    let rel_of = |id: &str| -> String {
        target_db
            .get_asset(id)
            .expect("get asset")
            .expect("asset row")
            .rel_path
    };
    assert_eq!(
        rel_of(&rec_ids[0]),
        format!("recordings/{}/_CON.mp4", rec_ids[0])
    );
    assert_eq!(
        rel_of(&rec_ids[1]),
        format!("recordings/{}/recording.mp4", rec_ids[1])
    );
    assert_eq!(
        rel_of(&rec_ids[2]),
        format!("recordings/{}/a_b_c.mp4", rec_ids[2])
    );
    assert_eq!(
        rel_of(&long_id),
        format!("recordings/{long_id}/{}.mp4", "z".repeat(80))
    );

    // Every imported file exists and keeps its original bytes.
    for asset in target_db
        .list_assets(&AssetFilter::default())
        .expect("assets")
    {
        let bytes = fs::read(target.library.join(&asset.rel_path)).expect("imported file");
        assert_eq!(bytes.len() as u64, asset.bytes);
        assert_eq!(Some(sha256_hex(&bytes)), asset.sha256);
    }
}

#[test]
fn foreign_bundles_with_thumbnails_and_count_drift_are_tolerated() {
    let (source, parts) = export_parts_sample("Origen", 7, true);
    let thumb_hash = "c".repeat(64);
    let thumb_path = format!("thumbnails/{thumb_hash}.jpg");
    let thumb_bytes = b"not really a jpeg".to_vec();

    let crafted = mutated(&parts, |p| {
        p.push((thumb_path.clone(), thumb_bytes.clone()));
        // A second thumbnail not referenced by any asset is ignored too.
        p.push((format!("thumbnails/{}.jpg", "d".repeat(64)), b"x".to_vec()));
        let mut export = export_value(p);
        export["assets"][0]["thumbnail"] = json!(thumb_path);
        set_export(p, &export);
        let mut manifest = manifest_value(p);
        manifest["counts"]["projects"] = json!(99);
        manifest["counts"]["assets"] = json!(7);
        set_manifest(p, &manifest);
    });

    let target = Profile::new();
    let mut target_db = target.open();
    let bundle_path = target.dir.path().join("foreign.rcproj");
    write_parts(&bundle_path, &crafted);

    let plan = probe_bundle(&target_db, &target.library, &bundle_path).expect("probe foreign");
    assert_eq!(plan.projects.len(), 1);
    assert_eq!(plan.assets.len(), 2);
    assert_eq!(plan.edits, 1);
    assert_eq!(plan.presets, 0);
    assert_eq!(plan.warnings.len(), 2, "warnings: {:?}", plan.warnings);
    assert!(plan.warnings.iter().any(|w| w.contains("counts.projects")));
    assert!(plan.warnings.iter().any(|w| w.contains("counts.assets")));

    let report =
        import_bundle(&mut target_db, &target.library, &bundle_path).expect("import foreign");
    assert_eq!(report.projects_added, 1);
    assert_eq!(report.assets_added, 2);
    assert_eq!(report.edits_imported, 1);
    // Thumbnails are cache: never extracted, never stored in thumb_rel_path.
    assert!(
        !list_all_paths(&target.library)
            .iter()
            .any(|p| p.starts_with("thumbnails"))
    );
    for asset in target_db
        .list_assets(&AssetFilter::default())
        .expect("assets")
    {
        assert_eq!(asset.thumb_rel_path, None);
    }
    assert_eq!(
        fs::read(
            target.library.join(
                &target_db
                    .get_asset(&source.screenshot.id)
                    .unwrap()
                    .unwrap()
                    .rel_path
            )
        )
        .expect("screenshot media"),
        source.shot_bytes
    );

    // A thumbnail listed in manifest.files is not a v1 media entry → bad_manifest.
    let target2 = Profile::new();
    let mut db2 = target2.open();
    let listed_thumb = mutated(&parts, |p| {
        p.push((thumb_path.clone(), thumb_bytes.clone()));
        let mut manifest = manifest_value(p);
        manifest["files"]
            .as_array_mut()
            .expect("files")
            .push(json!({
                "path": thumb_path,
                "sha256": thumb_hash,
                "bytes": thumb_bytes.len(),
                "kind": "thumbnail"
            }));
        set_manifest(p, &manifest);
    });
    assert_rejected_parts(&target2, &mut db2, &listed_thumb, "bad_manifest");
}

#[test]
fn failed_export_leaves_no_part_and_only_overwrites_on_success() {
    let sample = sample("Proyecto roto", 8);
    let out_dir = sample.profile.dir.path().join("exports");
    let out_path = out_dir.join("proyecto.rcproj");

    // Remove one media file → export fails with missing_media naming the asset.
    let missing_file = sample.profile.library.join(&sample.screenshot.rel_path);
    fs::remove_file(&missing_file).expect("remove screenshot file");
    let err = export_project_bundle(
        &sample.db,
        &sample.profile.library,
        &sample.project.id,
        "0.1.0",
        &out_path,
        EXPORT_MS,
    )
    .expect_err("missing media must fail export");
    match &err {
        StoreError::Bundle { code, detail } => {
            assert_eq!(*code, "missing_media");
            assert!(detail.contains(&sample.screenshot.name), "detail: {detail}");
        }
        other => panic!("expected Bundle(missing_media), got {other:?}"),
    }
    assert!(
        !out_path.exists(),
        "failed export must not create the output"
    );
    let leftovers: Vec<String> = fs::read_dir(&out_dir)
        .expect("out dir")
        .map(|entry| {
            entry
                .expect("entry")
                .file_name()
                .to_string_lossy()
                .into_owned()
        })
        .collect();
    assert!(
        !leftovers.iter().any(|name| name.ends_with(".part")),
        "failed export must remove .part files: {leftovers:?}"
    );

    // Restore the file but corrupt the stored sha256 → hash_mismatch, no output/part.
    write_library_file(
        &sample.profile.library,
        &sample.screenshot.rel_path,
        &sample.shot_bytes,
    );
    sample
        .profile
        .raw()
        .execute(
            "UPDATE assets SET sha256 = ?1 WHERE id = ?2",
            rusqlite::params!["a".repeat(64), sample.recording.id],
        )
        .expect("corrupt stored sha");
    let err = export_project_bundle(
        &sample.db,
        &sample.profile.library,
        &sample.project.id,
        "0.1.0",
        &out_path,
        EXPORT_MS,
    )
    .expect_err("sha mismatch must fail export");
    assert_bundle_code(&err, "hash_mismatch");
    assert!(!out_path.exists());
    assert!(!fs::read_dir(&out_dir).expect("out dir").any(|entry| {
        entry
            .expect("entry")
            .file_name()
            .to_string_lossy()
            .ends_with(".part")
    }));

    // Restore the sha, pre-create the destination and export: overwrite happens atomically.
    sample
        .profile
        .raw()
        .execute(
            "UPDATE assets SET sha256 = ?1 WHERE id = ?2",
            rusqlite::params![sha256_hex(&sample.rec_bytes), sample.recording.id],
        )
        .expect("restore stored sha");
    fs::write(&out_path, b"old bundle bytes").expect("seed previous output");
    let before_library = list_tree(&sample.profile.library);
    let summary = export_project_bundle(
        &sample.db,
        &sample.profile.library,
        &sample.project.id,
        "0.1.0",
        &out_path,
        EXPORT_MS,
    )
    .expect("export over existing output");
    assert_eq!(summary.file_count, 2);
    assert_eq!(list_tree(&sample.profile.library), before_library);
    let leftovers: Vec<String> = fs::read_dir(&out_dir)
        .expect("out dir")
        .map(|entry| {
            entry
                .expect("entry")
                .file_name()
                .to_string_lossy()
                .into_owned()
        })
        .collect();
    assert_eq!(leftovers, vec!["proyecto.rcproj".to_owned()]);
    let file = File::open(&out_path).expect("overwritten bundle");
    let archive = ZipArchive::new(file).expect("overwritten bundle is a valid zip");
    assert_eq!(archive.len(), 4);
    let probe_target = Profile::new();
    let target_db = probe_target.open();
    let plan = probe_bundle(&target_db, &probe_target.library, &out_path).expect("probe exported");
    assert_eq!(plan.assets.len(), 2);
    assert!(
        plan.assets
            .iter()
            .all(|asset| asset.disposition == ImportDisposition::New)
    );
}

#[test]
fn import_rolls_back_and_cleans_copied_files_on_db_failure() {
    let (_source, parts) = export_parts_sample("Rollback", 9, true);
    let target = Profile::new();
    let mut target_db = target.open();
    let bundle_path = target.dir.path().join("rollback.rcproj");
    write_parts(&bundle_path, &parts);

    // Make the edits insert fail after projects and assets (and their files) were written.
    target
        .raw()
        .execute_batch(
            "CREATE TRIGGER fail_edits BEFORE INSERT ON edits \
             BEGIN SELECT RAISE(ABORT, 'simulated edit failure'); END;",
        )
        .expect("create failing trigger");
    let before = state_fingerprint(&target_db, &target);

    let err = import_bundle(&mut target_db, &target.library, &bundle_path)
        .expect_err("trigger must abort the import transaction");
    assert!(matches!(err, StoreError::Sqlite(_)), "got {err:?}");

    // Transaction rolled back completely and copied files/dirs were removed.
    assert_eq!(state_fingerprint(&target_db, &target), before);
    assert_eq!(target_db.count_assets(&AssetFilter::default()).unwrap(), 0);
    assert!(target_db.list_projects(true).unwrap().is_empty());
    assert!(list_all_paths(&target.library).is_empty());

    // Dropping the trigger lets the same bundle import cleanly.
    target
        .raw()
        .execute_batch("DROP TRIGGER fail_edits;")
        .expect("drop trigger");
    let report = import_bundle(&mut target_db, &target.library, &bundle_path)
        .expect("import after removing the trigger");
    assert_eq!(report.projects_added, 1);
    assert_eq!(report.assets_added, 2);
    assert_eq!(report.edits_imported, 1);
    assert_eq!(list_tree(&target.library).len(), 2);
    assert!(
        !list_all_paths(&target.library)
            .iter()
            .any(|path| path.contains(".tmp") || path.ends_with(".part"))
    );

    // ImportReport bundles the same metadata as the validated plan.
    let plan: ImportPlan = probe_bundle(&target_db, &target.library, &bundle_path).expect("probe");
    assert_eq!(plan.projects.len(), 1);
    assert_eq!(
        plan.projects[0].disposition,
        ImportDisposition::ConflictRenamed
    );
    assert!(
        plan.assets
            .iter()
            .all(|asset| asset.disposition == ImportDisposition::AlreadyPresent)
    );
    assert_eq!(plan.edits, 0);
}
