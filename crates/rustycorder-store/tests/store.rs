//! Integration tests for `rustycorder-store` against real SQLite databases in temp dirs.

use std::fs;
use std::path::Path;

use rusqlite::Connection;
use rustycorder_core::{AssetKind, is_valid_id, new_id};
use rustycorder_store::{
    Asset, AssetFilter, Db, ProjectFilter, RecordingSessionRow, SUPPORTED_SCHEMA_VERSION,
    StoreError, StoredEdit, atomic_write,
};
use tempfile::TempDir;

// ---------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------

fn sha_hex(ch: char) -> String {
    std::iter::repeat_n(ch, 64).collect()
}

fn asset(
    id: &str,
    kind: AssetKind,
    project_id: Option<&str>,
    name: &str,
    rel_path: &str,
    created_at_ms: i64,
) -> Asset {
    let is_recording = kind == AssetKind::Recording;
    Asset {
        id: id.to_owned(),
        project_id: project_id.map(str::to_owned),
        kind,
        name: name.to_owned(),
        rel_path: rel_path.to_owned(),
        thumb_rel_path: None,
        bytes: 1024,
        sha256: None,
        duration_ms: is_recording.then_some(10_000),
        width: is_recording.then_some(1920),
        height: is_recording.then_some(1080),
        fps: is_recording.then_some(30.0),
        vcodec: is_recording.then_some("h264".to_owned()),
        acodec: is_recording.then_some("aac".to_owned()),
        created_at_ms,
        updated_at_ms: created_at_ms,
        deleted_at_ms: None,
    }
}

fn filtered(edit: impl FnOnce(&mut AssetFilter)) -> AssetFilter {
    let mut filter = AssetFilter::default();
    edit(&mut filter);
    filter
}

fn asset_ids(assets: &[Asset]) -> Vec<&str> {
    assets.iter().map(|a| a.id.as_str()).collect()
}

fn project_ids(projects: &[rustycorder_store::Project]) -> Vec<&str> {
    projects.iter().map(|p| p.id.as_str()).collect()
}

fn session(id: &str, asset_id: &str, status: &str, started_at_ms: i64) -> RecordingSessionRow {
    RecordingSessionRow {
        id: id.to_owned(),
        asset_id: asset_id.to_owned(),
        plan_json: r#"{"v":1,"fps":30}"#.to_owned(),
        work_dir_rel: format!("recordings/{asset_id}/work"),
        segments_json: "[]".to_owned(),
        status: status.to_owned(),
        error: None,
        started_at_ms,
        ended_at_ms: None,
    }
}

fn assert_invalid<T: std::fmt::Debug>(result: Result<T, StoreError>) {
    match result {
        Err(StoreError::InvalidInput(_)) => {}
        other => panic!("expected InvalidInput, got {other:?}"),
    }
}

fn assert_not_found<T: std::fmt::Debug>(result: Result<T, StoreError>) {
    match result {
        Err(StoreError::NotFound(_)) => {}
        other => panic!("expected NotFound, got {other:?}"),
    }
}

fn assert_revision_conflict<T: std::fmt::Debug>(
    result: Result<T, StoreError>,
    expected_asset: &str,
    expected_rev: u64,
    actual_rev: u64,
) {
    match result {
        Err(StoreError::RevisionConflict {
            asset_id,
            expected,
            actual,
        }) => {
            assert_eq!(asset_id, expected_asset);
            assert_eq!(expected, expected_rev);
            assert_eq!(actual, actual_rev);
        }
        other => panic!("expected RevisionConflict, got {other:?}"),
    }
}

fn names_in(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(dir)
        .expect("read dir")
        .map(|entry| {
            entry
                .expect("entry")
                .file_name()
                .to_string_lossy()
                .into_owned()
        })
        .collect();
    names.sort();
    names
}

fn open_temp_db(dir: &TempDir) -> (Db, std::path::PathBuf) {
    let path = dir.path().join("rustycorder.db");
    let db = Db::open(&path).expect("open temp db");
    (db, path)
}

// ---------------------------------------------------------------------------
// Open, pragmas, migrations, guard
// ---------------------------------------------------------------------------

#[test]
fn init_migration_matches_documented_schema() {
    let docs = include_str!("../../../docs/data-formats.md").replace("\r\n", "\n");
    let section = docs
        .split("### 2.1 Schema `0001_init.sql`")
        .nth(1)
        .expect("docs schema section");
    let documented = section
        .split("```sql\n")
        .nth(1)
        .expect("sql fence open")
        .split("\n```")
        .next()
        .expect("sql fence close");
    let embedded = include_str!("../src/migrations/0001_init.sql").replace("\r\n", "\n");
    assert_eq!(embedded.trim_end_matches('\n'), documented);
    assert_eq!(SUPPORTED_SCHEMA_VERSION, 1);
}

#[test]
fn open_file_db_configures_pragmas_schema_and_tables() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("rustycorder.db");
    let db = Db::open(&path).expect("open file db");
    assert_eq!(db.schema_version().expect("schema version"), 1);
    assert_eq!(SUPPORTED_SCHEMA_VERSION, 1);

    {
        let conn = Connection::open(&path).expect("raw inspect connection");
        let mode: String = conn
            .query_row("PRAGMA journal_mode", [], |row| row.get(0))
            .expect("journal_mode");
        assert_eq!(mode.to_ascii_lowercase(), "wal");
        let version: i64 = conn
            .query_row("PRAGMA user_version", [], |row| row.get(0))
            .expect("user_version");
        assert_eq!(version, 1);

        let mut stmt = conn
            .prepare(
                "SELECT name FROM sqlite_master WHERE type = 'table' \
                 AND name NOT LIKE 'sqlite_%' ORDER BY name",
            )
            .expect("prepare tables");
        let tables: Vec<String> = stmt
            .query_map([], |row| row.get(0))
            .expect("query tables")
            .collect::<rusqlite::Result<Vec<String>>>()
            .expect("collect tables");
        assert_eq!(
            tables,
            vec![
                "asset_tags",
                "assets",
                "edits",
                "exports",
                "presets",
                "projects",
                "recording_sessions",
                "settings",
                "tags",
            ]
        );

        let mut stmt = conn
            .prepare(
                "SELECT name FROM sqlite_master WHERE type = 'index' \
                 AND name LIKE 'idx_%' ORDER BY name",
            )
            .expect("prepare indexes");
        let indexes: Vec<String> = stmt
            .query_map([], |row| row.get(0))
            .expect("query indexes")
            .collect::<rusqlite::Result<Vec<String>>>()
            .expect("collect indexes");
        assert_eq!(
            indexes,
            vec![
                "idx_assets_created",
                "idx_assets_kind",
                "idx_assets_project",
                "idx_assets_sha256",
                "idx_sessions_open",
            ]
        );
    }
    drop(db);

    // Existing database reopens without re-running migrations or losing schema.
    let reopened = Db::open(&path).expect("reopen file db");
    assert_eq!(reopened.schema_version().expect("schema version"), 1);
}

#[test]
fn reopen_file_db_preserves_all_data() {
    let dir = tempfile::tempdir().expect("tempdir");
    let asset_id = new_id();
    let (project, asset, edit, closed, open) = {
        let (mut db, _path) = open_temp_db(&dir);
        let project = db
            .create_project("Persistente", "sobrevive al cierre", 100)
            .expect("create project");
        let mut asset = asset(
            &asset_id,
            AssetKind::Recording,
            Some(&project.id),
            "Clip persistente",
            &format!("recordings/{asset_id}/clip.mp4"),
            110,
        );
        asset.sha256 = Some(sha_hex('a'));
        db.insert_asset(&asset).expect("insert asset");
        let edit = db
            .save_edit(&asset_id, None, r#"{"v":1}"#, 120)
            .expect("save edit");
        db.set_setting("library.root", r#""C:\\Videos\\Rustycorder""#, 130)
            .expect("set setting");
        let mut closed = session("s-closed", &asset_id, "recording", 140);
        closed.segments_json = r#"[{"index":1}]"#.to_owned();
        db.start_session(&closed).expect("start closed session");
        db.finish_session("s-closed", "recovered", None, 150)
            .expect("finish session");
        let open = session("s-open", &asset_id, "recording", 160);
        db.start_session(&open).expect("start open session");
        (project, asset, edit, closed, open)
    };

    let db = Db::open(&dir.path().join("rustycorder.db")).expect("reopen");
    assert_eq!(
        db.get_project(&project.id).expect("get project"),
        Some(project.clone())
    );
    assert_eq!(
        db.list_projects(false).expect("list projects"),
        vec![project]
    );
    assert_eq!(db.get_asset(&asset_id).expect("get asset"), Some(asset));
    assert_eq!(db.get_edit(&asset_id).expect("get edit"), Some(edit));
    assert_eq!(
        db.get_setting("library.root")
            .expect("get setting")
            .as_deref(),
        Some(r#""C:\\Videos\\Rustycorder""#)
    );
    let stored_closed = db
        .get_session("s-closed")
        .expect("get closed session")
        .expect("closed session exists");
    assert_eq!(stored_closed.status, "recovered");
    assert_eq!(stored_closed.ended_at_ms, Some(150));
    assert_eq!(stored_closed.segments_json, closed.segments_json);
    assert_eq!(db.list_open_sessions().expect("open sessions"), vec![open]);
}

#[test]
fn schema_too_new_is_refused_without_touching_file() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("future.db");
    {
        let conn = Connection::open(&path).expect("raw create");
        conn.execute_batch("CREATE TABLE marker (x TEXT); PRAGMA user_version = 99;")
            .expect("seed future db");
    }
    let bytes_before = fs::read(&path).expect("read before");
    let names_before = names_in(dir.path());

    let err = Db::open(&path).expect_err("newer schema must be refused");
    match &err {
        StoreError::SchemaTooNew { found, supported } => {
            assert_eq!(*found, 99);
            assert_eq!(*supported, 1);
        }
        other => panic!("expected SchemaTooNew, got {other:?}"),
    }
    assert!(err.to_string().contains("99"));

    assert_eq!(fs::read(&path).expect("read after"), bytes_before);
    assert_eq!(names_in(dir.path()), names_before);
    assert!(!dir.path().join("future.db-wal").exists());
    assert!(!dir.path().join("future.db-shm").exists());

    let conn = Connection::open(&path).expect("raw reopen");
    let version: i64 = conn
        .query_row("PRAGMA user_version", [], |row| row.get(0))
        .expect("user_version");
    assert_eq!(version, 99);
    let mode: String = conn
        .query_row("PRAGMA journal_mode", [], |row| row.get(0))
        .expect("journal_mode");
    assert_eq!(mode.to_ascii_lowercase(), "delete");
    let migrations_applied: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' AND name = 'projects'",
            [],
            |row| row.get(0),
        )
        .expect("count projects table");
    assert_eq!(migrations_applied, 0);
    let marker: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM sqlite_master WHERE name = 'marker'",
            [],
            |row| row.get(0),
        )
        .expect("marker table");
    assert_eq!(marker, 1);
}

// ---------------------------------------------------------------------------
// Projects
// ---------------------------------------------------------------------------

#[test]
fn projects_crud_ordering_and_validation() {
    let mut db = Db::open_in_memory().expect("memory db");

    let p1 = db
        .create_project("  Proyecto uno  ", "descripción", 100)
        .expect("create p1");
    assert!(is_valid_id(&p1.id));
    assert_eq!(p1.name, "Proyecto uno");
    assert_eq!(p1.description, "descripción");
    assert_eq!((p1.created_at_ms, p1.updated_at_ms), (100, 100));
    assert_eq!(p1.deleted_at_ms, None);

    let p2 = db
        .create_project("Proyecto dos", "", 200)
        .expect("create p2");
    let p3 = db
        .create_project("Proyecto tres", "d", 300)
        .expect("create p3");
    assert_eq!(
        project_ids(&db.list_projects(false).expect("list")),
        vec![&p3.id, &p2.id, &p1.id]
    );
    assert_eq!(
        project_ids(&db.list_projects(true).expect("list all")),
        vec![&p3.id, &p2.id, &p1.id]
    );

    assert_eq!(db.get_project(&p2.id).expect("get p2"), Some(p2.clone()));
    assert_eq!(
        db.get_project("missing-project").expect("get missing"),
        None
    );

    let updated = db
        .update_project(&p1.id, "  Renombrado  ", "nueva", 400)
        .expect("update p1");
    assert_eq!(updated.name, "Renombrado");
    assert_eq!(updated.description, "nueva");
    assert_eq!((updated.created_at_ms, updated.updated_at_ms), (100, 400));
    assert_eq!(updated.deleted_at_ms, None);
    assert_eq!(
        db.get_project(&p1.id).expect("get updated"),
        Some(updated.clone())
    );
    assert_eq!(
        project_ids(&db.list_projects(false).expect("list after update")),
        vec![&p1.id, &p3.id, &p2.id]
    );

    // Equal updated_at_ms falls back to id DESC.
    let p4 = db
        .create_project("Proyecto cuatro", "", 500)
        .expect("create p4");
    let p2_updated = db
        .update_project(&p2.id, "Proyecto dos bis", "", 500)
        .expect("update p2");
    let listed = db.list_projects(false).expect("list ties");
    assert_eq!(listed.len(), 4);
    let mut expected: Vec<(i64, String)> = listed
        .iter()
        .map(|p| (p.updated_at_ms, p.id.clone()))
        .collect();
    expected.sort_by(|a, b| b.cmp(a));
    let actual: Vec<(i64, String)> = listed
        .iter()
        .map(|p| (p.updated_at_ms, p.id.clone()))
        .collect();
    assert_eq!(actual, expected);
    let p2_pos = listed
        .iter()
        .position(|p| p.id == p2.id)
        .expect("p2 listed");
    let p4_pos = listed
        .iter()
        .position(|p| p.id == p4.id)
        .expect("p4 listed");
    assert_eq!(listed[p2_pos].updated_at_ms, 500);
    assert_eq!(listed[p4_pos].updated_at_ms, 500);
    assert_eq!(p2_pos < p4_pos, p2_updated.id > p4.id);

    // Name validation: trimmed, non-empty, at most 120 chars (Unicode scalar values).
    assert_invalid(db.create_project("", "d", 1));
    assert_invalid(db.create_project("   \t\n ", "d", 1));
    assert_invalid(db.create_project(&"a".repeat(121), "d", 1));
    let exact_ascii = db
        .create_project(&"a".repeat(120), "d", 1)
        .expect("120 ascii chars");
    assert_eq!(exact_ascii.name.chars().count(), 120);
    let exact_unicode = db
        .create_project(&"é".repeat(120), "d", 1)
        .expect("120 unicode chars");
    assert_eq!(exact_unicode.name.chars().count(), 120);
    assert_invalid(db.create_project(&"é".repeat(121), "d", 1));

    // Description: empty allowed, at most 2000 chars.
    assert_invalid(db.create_project("Valido", &"x".repeat(2001), 1));
    let long_desc = db
        .create_project("Valido", &"x".repeat(2000), 1)
        .expect("2000-char description");
    assert_eq!(long_desc.description.chars().count(), 2000);
    assert_invalid(db.update_project(&p1.id, "", "d", 600));
    assert_invalid(db.update_project(&p1.id, "ok", &"x".repeat(2001), 600));
    assert_eq!(db.get_project(&p1.id).expect("unchanged"), Some(updated));
    assert_not_found(db.update_project("missing-project", "x", "", 600));
}

#[test]
fn soft_delete_project_hides_it_and_moves_live_assets_to_quick_captures() {
    let mut db = Db::open_in_memory().expect("memory db");
    let project = db.create_project("P", "", 100).expect("create project");
    let other = db.create_project("Otro", "", 100).expect("create other");

    let a1 = asset(
        "a1",
        AssetKind::Recording,
        Some(&project.id),
        "Uno",
        "recordings/a1/clip.mp4",
        200,
    );
    let a2 = asset(
        "a2",
        AssetKind::Screenshot,
        Some(&project.id),
        "Dos",
        "screenshots/a2.png",
        300,
    );
    let a3 = asset(
        "a3",
        AssetKind::Screenshot,
        Some(&other.id),
        "Tres",
        "screenshots/a3.png",
        400,
    );
    let quick = asset(
        "quick",
        AssetKind::Screenshot,
        None,
        "Rápida",
        "screenshots/quick.png",
        250,
    );
    let mut deleted = asset(
        "deleted-in-project",
        AssetKind::Screenshot,
        Some(&project.id),
        "Ya eliminada",
        "screenshots/deleted.png",
        260,
    );
    deleted.deleted_at_ms = Some(150);
    deleted.updated_at_ms = 150;
    for item in [&a1, &a2, &a3, &quick, &deleted] {
        db.insert_asset(item).expect("insert asset");
    }

    assert!(
        db.soft_delete_project(&project.id, 1000)
            .expect("soft delete")
    );
    assert!(
        !db.soft_delete_project(&project.id, 1001)
            .expect("second delete")
    );
    assert!(
        !db.soft_delete_project("missing-project", 1001)
            .expect("missing delete")
    );

    let stored_project = db
        .get_project(&project.id)
        .expect("get deleted project")
        .expect("deleted project row stays");
    assert_eq!(stored_project.deleted_at_ms, Some(1000));
    assert_eq!(stored_project.updated_at_ms, 1000);
    assert_eq!(stored_project.created_at_ms, 100);
    assert_eq!(stored_project.name, "P");
    assert!(
        !project_ids(&db.list_projects(false).expect("live list")).contains(&project.id.as_str())
    );
    assert!(project_ids(&db.list_projects(true).expect("all list")).contains(&project.id.as_str()));
    assert_not_found(db.update_project(&project.id, "No", "", 1100));

    for (original, id) in [(&a1, "a1"), (&a2, "a2")] {
        let moved = db.get_asset(id).expect("get moved").expect("asset stays");
        let mut expected = original.clone();
        expected.project_id = None;
        expected.updated_at_ms = 1000;
        assert_eq!(moved, expected);
    }
    let untouched = db.get_asset(&a3.id).expect("get a3").expect("a3 stays");
    assert_eq!(untouched, a3);
    let still_deleted = db
        .get_asset("deleted-in-project")
        .expect("get deleted")
        .expect("stays");
    assert_eq!(still_deleted.project_id, Some(project.id.clone()));
    assert_eq!(still_deleted.deleted_at_ms, Some(150));
    assert_eq!(still_deleted.updated_at_ms, 150);

    let quick_assets = db
        .list_assets(&filtered(|f| f.project = ProjectFilter::QuickOnly))
        .expect("quick list");
    assert_eq!(asset_ids(&quick_assets), vec!["a2", "quick", "a1"]);
    assert_eq!(
        db.count_assets(&filtered(|f| f.project = ProjectFilter::QuickOnly))
            .expect("quick count"),
        3
    );
    let in_project = db
        .list_assets(&filtered(|f| {
            f.project = ProjectFilter::Project(project.id.clone())
        }))
        .expect("project list");
    assert!(in_project.is_empty());
    assert_eq!(
        asset_ids(
            &db.list_assets(&filtered(
                |f| f.project = ProjectFilter::Project(other.id.clone())
            ))
            .expect("other project list")
        ),
        vec!["a3"]
    );
    let with_deleted = db
        .list_assets(&filtered(|f| f.include_deleted = true))
        .expect("include deleted");
    assert!(asset_ids(&with_deleted).contains(&"deleted-in-project"));

    // A soft-deleted project cannot receive assets.
    assert_invalid(db.move_asset_to_project("a1", Some(&project.id), 1200));
    let unchanged = db.get_asset("a1").expect("get a1").expect("a1");
    assert_eq!(unchanged.project_id, None);
    assert_eq!(unchanged.updated_at_ms, 1000);
}

// ---------------------------------------------------------------------------
// Assets
// ---------------------------------------------------------------------------

#[test]
fn assets_insert_get_roundtrip_and_validation() {
    let mut db = Db::open_in_memory().expect("memory db");
    let project = db.create_project("Proyecto", "", 50).expect("project");

    let full_id = new_id();
    let full = Asset {
        id: full_id.clone(),
        project_id: Some(project.id.clone()),
        kind: AssetKind::Recording,
        name: "Grabación completa".to_owned(),
        rel_path: format!("recordings/{full_id}/clip.mp4"),
        thumb_rel_path: Some(format!("thumbnails/{full_id}.jpg")),
        bytes: 1_234_567,
        sha256: Some(sha_hex('a')),
        duration_ms: Some(61_234),
        width: Some(1920),
        height: Some(1080),
        fps: Some(59.94),
        vcodec: Some("h264".to_owned()),
        acodec: Some("aac".to_owned()),
        created_at_ms: 1000,
        updated_at_ms: 1100,
        deleted_at_ms: None,
    };
    db.insert_asset(&full).expect("insert full asset");
    assert_eq!(
        db.get_asset(&full_id).expect("get full"),
        Some(full.clone())
    );

    let shot_id = new_id();
    let shot = Asset {
        id: shot_id.clone(),
        project_id: None,
        kind: AssetKind::Screenshot,
        name: "Captura".to_owned(),
        rel_path: format!("screenshots/{shot_id}.png"),
        thumb_rel_path: None,
        bytes: 0,
        sha256: None,
        duration_ms: None,
        width: None,
        height: None,
        fps: None,
        vcodec: None,
        acodec: None,
        created_at_ms: 2000,
        updated_at_ms: 2000,
        deleted_at_ms: None,
    };
    db.insert_asset(&shot).expect("insert screenshot");
    assert_eq!(
        db.get_asset(&shot_id).expect("get shot"),
        Some(shot.clone())
    );
    assert_eq!(db.get_asset("missing-asset").expect("get missing"), None);

    // Unknown project is rejected by the foreign key.
    let mut orphan = asset(
        "orphan",
        AssetKind::Recording,
        Some("no-such-project"),
        "Huérfano",
        "recordings/orphan/clip.mp4",
        3000,
    );
    orphan.project_id = Some("no-such-project".to_owned());
    let err = db
        .insert_asset(&orphan)
        .expect_err("FK must reject unknown project");
    assert!(matches!(err, StoreError::Sqlite(_)), "unexpected: {err:?}");
    assert_eq!(db.get_asset("orphan").expect("get orphan"), None);
    assert_eq!(db.count_assets(&AssetFilter::default()).expect("count"), 2);

    // Duplicate rel_path (UNIQUE) is rejected.
    let mut duplicate = asset(
        "dup",
        AssetKind::Recording,
        None,
        "Duplicado",
        &full.rel_path,
        4000,
    );
    duplicate.project_id = None;
    assert!(matches!(
        db.insert_asset(&duplicate),
        Err(StoreError::Sqlite(_))
    ));
    assert_eq!(db.get_asset("dup").expect("get dup"), None);

    // Names are trimmed on insert.
    let trimmed = asset(
        "trimmed",
        AssetKind::Screenshot,
        None,
        "  Con espacios  ",
        "screenshots/trimmed.png",
        4100,
    );
    db.insert_asset(&trimmed).expect("insert trimmed");
    assert_eq!(
        db.get_asset("trimmed")
            .expect("get trimmed")
            .expect("row")
            .name,
        "Con espacios"
    );

    // A deleted row can be inserted as-is and fetched (visibility is a list filter).
    let mut deleted = asset(
        "already-deleted",
        AssetKind::Screenshot,
        None,
        "Eliminada",
        "screenshots/deleted.png",
        4200,
    );
    deleted.deleted_at_ms = Some(4300);
    deleted.updated_at_ms = 4300;
    db.insert_asset(&deleted).expect("insert deleted");
    assert_eq!(
        db.get_asset("already-deleted").expect("get deleted"),
        Some(deleted)
    );

    let base = asset(
        "invalid",
        AssetKind::Recording,
        None,
        "Válida",
        "recordings/invalid/clip.mp4",
        5000,
    );
    assert_eq!(db.count_assets(&AssetFilter::default()).expect("count"), 3);

    let mut bad = base.clone();
    bad.name = String::new();
    assert_invalid(db.insert_asset(&bad));
    bad.name = "   ".to_owned();
    assert_invalid(db.insert_asset(&bad));
    bad.name = "n".repeat(201);
    assert_invalid(db.insert_asset(&bad));
    let mut unicode_too_long = base.clone();
    unicode_too_long.name = "ñ".repeat(201);
    assert_invalid(db.insert_asset(&unicode_too_long));
    let mut unicode_ok = base.clone();
    unicode_ok.id = "unicode-name".to_owned();
    unicode_ok.name = "ñ".repeat(200);
    unicode_ok.rel_path = "recordings/unicode-name/clip.mp4".to_owned();
    db.insert_asset(&unicode_ok)
        .expect("200 unicode chars accepted");

    for bad_path in [
        "",
        "/abs/clip.mp4",
        "recordings\\clip.mp4",
        "../escape.mp4",
        "recordings/../clip.mp4",
        "recordings/./clip.mp4",
        "recordings//clip.mp4",
        "recordings/clip.mp4/",
        "C:/abs/clip.mp4",
        "recordings/a:b.mp4",
        "recordings/\u{0007}clip.mp4",
    ] {
        let mut bad = base.clone();
        bad.rel_path = bad_path.to_owned();
        assert_invalid(db.insert_asset(&bad));
    }
    let mut bad_thumb = base.clone();
    bad_thumb.thumb_rel_path = Some("../thumb.jpg".to_owned());
    assert_invalid(db.insert_asset(&bad_thumb));

    let mut bad_duration = base.clone();
    bad_duration.duration_ms = Some(-1);
    assert_invalid(db.insert_asset(&bad_duration));
    let mut bad_width = base.clone();
    bad_width.width = Some(0);
    assert_invalid(db.insert_asset(&bad_width));
    let mut bad_height = base.clone();
    bad_height.height = Some(0);
    assert_invalid(db.insert_asset(&bad_height));
    let mut bad_sha = base.clone();
    bad_sha.sha256 = Some("abc".to_owned());
    assert_invalid(db.insert_asset(&bad_sha));
    let mut bad_bytes = base.clone();
    bad_bytes.bytes = u64::MAX;
    assert_invalid(db.insert_asset(&bad_bytes));
    let mut bad_id = base.clone();
    bad_id.id = "  ".to_owned();
    assert_invalid(db.insert_asset(&bad_id));
    assert_eq!(
        db.get_asset("invalid").expect("invalid never inserted"),
        None
    );
    assert_eq!(db.count_assets(&AssetFilter::default()).expect("count"), 4);
}

#[test]
fn corrupt_asset_kind_is_reported_as_corrupt() {
    let dir = tempfile::tempdir().expect("tempdir");
    let asset_id = new_id();
    let (mut db, path) = open_temp_db(&dir);
    let item = asset(
        &asset_id,
        AssetKind::Recording,
        None,
        "Buena",
        &format!("recordings/{asset_id}/clip.mp4"),
        100,
    );
    db.insert_asset(&item).expect("insert");
    drop(db);

    {
        let conn = Connection::open(&path).expect("raw open");
        let blocked = conn.execute(
            "UPDATE assets SET kind = 'video' WHERE id = ?1",
            [&asset_id],
        );
        assert!(
            blocked.is_err(),
            "CHECK constraint must reject unknown kinds"
        );
        conn.pragma_update(None, "ignore_check_constraints", "ON")
            .expect("bypass checks for corruption simulation");
        let updated = conn
            .execute(
                "UPDATE assets SET kind = 'video' WHERE id = ?1",
                [&asset_id],
            )
            .expect("force unknown kind");
        assert_eq!(updated, 1);
    }

    let db = Db::open(&path).expect("reopen with corrupt row");
    match db.get_asset(&asset_id) {
        Err(StoreError::Corrupt { table, id, detail }) => {
            assert_eq!(table, "assets");
            assert_eq!(id, asset_id);
            assert!(
                detail.contains("video"),
                "detail should name the kind: {detail}"
            );
        }
        other => panic!("expected Corrupt from get_asset, got {other:?}"),
    }
    assert!(matches!(
        db.list_assets(&AssetFilter::default()),
        Err(StoreError::Corrupt { .. })
    ));
}

#[test]
fn list_assets_filters_search_ordering_and_pagination() {
    let mut db = Db::open_in_memory().expect("memory db");
    let p1 = db.create_project("Proyecto 1", "", 1).expect("p1");
    let p2 = db.create_project("Proyecto 2", "", 1).expect("p2");

    let a1 = asset(
        "a1",
        AssetKind::Recording,
        Some(&p1.id),
        r"Alpha 100% real_rate\path",
        "recordings/a1/clip.mp4",
        1000,
    );
    let a2 = asset(
        "a2",
        AssetKind::Screenshot,
        Some(&p1.id),
        "Beta 100% done",
        "screenshots/a2.png",
        2000,
    );
    let a3 = asset(
        "a3",
        AssetKind::Recording,
        None,
        "Gamma real_rate",
        "recordings/a3/clip.mp4",
        2000,
    );
    let mut a4 = asset(
        "a4",
        AssetKind::Screenshot,
        Some(&p2.id),
        "Delta 100%",
        "screenshots/a4.png",
        3000,
    );
    a4.deleted_at_ms = Some(50);
    a4.updated_at_ms = 50;
    let a5 = asset(
        "a5",
        AssetKind::Recording,
        Some(&p2.id),
        r"Epsilon 100X realYrate\path",
        "recordings/a5/clip.mp4",
        1000,
    );
    let a6 = asset(
        "a6",
        AssetKind::Screenshot,
        Some(&p2.id),
        r"Zeta 100% real_rate\path",
        "screenshots/a6.png",
        5000,
    );
    let a7 = asset(
        "a7",
        AssetKind::Recording,
        None,
        "Eta mixed Case",
        "recordings/a7/clip.mp4",
        5000,
    );
    for item in [&a4, &a2, &a7, &a1, &a5, &a6, &a3] {
        db.insert_asset(item).expect("insert");
    }

    // Defaults.
    let defaults = AssetFilter::default();
    assert_eq!(defaults.project, ProjectFilter::Any);
    assert_eq!(defaults.kind, None);
    assert_eq!(defaults.search, None);
    assert!(!defaults.include_deleted);
    assert_eq!(defaults.limit, 200);
    assert_eq!(defaults.offset, 0);

    // Default listing: live only, created_at DESC then id DESC.
    let listed = db
        .list_assets(&AssetFilter::default())
        .expect("default list");
    assert_eq!(asset_ids(&listed), vec!["a7", "a6", "a3", "a2", "a5", "a1"]);
    assert_eq!(listed[0], a7);
    assert_eq!(listed[1], a6);
    assert_eq!(db.count_assets(&AssetFilter::default()).expect("count"), 6);

    // include_deleted.
    let with_deleted = db
        .list_assets(&filtered(|f| f.include_deleted = true))
        .expect("include deleted");
    assert_eq!(
        asset_ids(&with_deleted),
        vec!["a7", "a6", "a4", "a3", "a2", "a5", "a1"]
    );
    assert_eq!(
        db.count_assets(&filtered(|f| f.include_deleted = true))
            .expect("count deleted"),
        7
    );

    // kind filter.
    let recordings = db
        .list_assets(&filtered(|f| f.kind = Some(AssetKind::Recording)))
        .expect("recordings");
    assert_eq!(asset_ids(&recordings), vec!["a7", "a3", "a5", "a1"]);
    assert_eq!(
        db.count_assets(&filtered(|f| f.kind = Some(AssetKind::Recording)))
            .expect("count recordings"),
        4
    );
    let screenshots = db
        .list_assets(&filtered(|f| f.kind = Some(AssetKind::Screenshot)))
        .expect("screenshots");
    assert_eq!(asset_ids(&screenshots), vec!["a6", "a2"]);
    let screenshots_all = db
        .list_assets(&filtered(|f| {
            f.kind = Some(AssetKind::Screenshot);
            f.include_deleted = true;
        }))
        .expect("screenshots include deleted");
    assert_eq!(asset_ids(&screenshots_all), vec!["a6", "a4", "a2"]);
    assert_eq!(
        db.count_assets(&filtered(|f| {
            f.kind = Some(AssetKind::Screenshot);
            f.include_deleted = true;
        }))
        .expect("count screenshots include deleted"),
        3
    );

    // project filters.
    let quick = db
        .list_assets(&filtered(|f| f.project = ProjectFilter::QuickOnly))
        .expect("quick");
    assert_eq!(asset_ids(&quick), vec!["a7", "a3"]);
    assert_eq!(
        db.count_assets(&filtered(|f| f.project = ProjectFilter::QuickOnly))
            .expect("count quick"),
        2
    );
    let quick_all = db
        .list_assets(&filtered(|f| {
            f.project = ProjectFilter::QuickOnly;
            f.include_deleted = true;
        }))
        .expect("quick include deleted");
    assert_eq!(asset_ids(&quick_all), vec!["a7", "a3"]);

    let project_1 = db
        .list_assets(&filtered(|f| {
            f.project = ProjectFilter::Project(p1.id.clone())
        }))
        .expect("p1");
    assert_eq!(asset_ids(&project_1), vec!["a2", "a1"]);
    assert_eq!(
        db.count_assets(&filtered(
            |f| f.project = ProjectFilter::Project(p1.id.clone())
        ))
        .expect("count p1"),
        2
    );
    let project_2 = db
        .list_assets(&filtered(|f| {
            f.project = ProjectFilter::Project(p2.id.clone())
        }))
        .expect("p2");
    assert_eq!(asset_ids(&project_2), vec!["a6", "a5"]);
    let project_2_all = db
        .list_assets(&filtered(|f| {
            f.project = ProjectFilter::Project(p2.id.clone());
            f.include_deleted = true;
        }))
        .expect("p2 include deleted");
    assert_eq!(asset_ids(&project_2_all), vec!["a6", "a4", "a5"]);
    assert_eq!(
        db.count_assets(&filtered(|f| {
            f.project = ProjectFilter::Project(p2.id.clone());
            f.include_deleted = true;
        }))
        .expect("count p2 include deleted"),
        3
    );
    let missing_project = filtered(|f| f.project = ProjectFilter::Project("missing".to_owned()));
    assert!(
        db.list_assets(&missing_project)
            .expect("missing project")
            .is_empty()
    );
    assert_eq!(db.count_assets(&missing_project).expect("missing count"), 0);

    // Literal search: %, _ and \ are not wildcards.
    let search = |term: &str| {
        db.list_assets(&filtered(|f| f.search = Some(term.to_owned())))
            .expect("search")
    };
    assert_eq!(asset_ids(&search("100%")), vec!["a6", "a2", "a1"]);
    assert_eq!(asset_ids(&search("%")), vec!["a6", "a2", "a1"]);
    assert_eq!(
        db.count_assets(&filtered(|f| f.search = Some("%".to_owned())))
            .expect("count percent"),
        3
    );
    assert_eq!(asset_ids(&search("_")), vec!["a6", "a3", "a1"]);
    assert_eq!(asset_ids(&search("\\")), vec!["a6", "a5", "a1"]);
    assert_eq!(asset_ids(&search(r"100% real_rate\path")), vec!["a6", "a1"]);
    assert_eq!(asset_ids(&search("REAL_RATE")), vec!["a6", "a3", "a1"]);
    assert_eq!(asset_ids(&search("eta")), vec!["a7", "a6", "a2"]);
    assert_eq!(
        asset_ids(&search("")),
        vec!["a7", "a6", "a3", "a2", "a5", "a1"]
    );
    assert!(search("zzz-no-match").is_empty());
    assert_eq!(
        db.count_assets(&filtered(|f| f.search = Some("zzz-no-match".to_owned())))
            .expect("count no match"),
        0
    );
    let delta_all = db
        .list_assets(&filtered(|f| {
            f.search = Some("Delta".to_owned());
            f.include_deleted = true;
        }))
        .expect("search deleted");
    assert_eq!(asset_ids(&delta_all), vec!["a4"]);
    let quick_percent = db
        .list_assets(&filtered(|f| {
            f.project = ProjectFilter::QuickOnly;
            f.search = Some("100%".to_owned());
        }))
        .expect("quick percent");
    assert!(quick_percent.is_empty());

    // Combined filters.
    let combined = db
        .list_assets(&filtered(|f| {
            f.project = ProjectFilter::Project(p1.id.clone());
            f.kind = Some(AssetKind::Screenshot);
            f.search = Some("100%".to_owned());
        }))
        .expect("combined");
    assert_eq!(asset_ids(&combined), vec!["a2"]);
    let p2_shots_all = db
        .list_assets(&filtered(|f| {
            f.project = ProjectFilter::Project(p2.id.clone());
            f.kind = Some(AssetKind::Screenshot);
            f.include_deleted = true;
        }))
        .expect("p2 shots all");
    assert_eq!(asset_ids(&p2_shots_all), vec!["a6", "a4"]);
    let quick_recordings = db
        .list_assets(&filtered(|f| {
            f.project = ProjectFilter::QuickOnly;
            f.kind = Some(AssetKind::Recording);
        }))
        .expect("quick recordings");
    assert_eq!(asset_ids(&quick_recordings), vec!["a7", "a3"]);
    let quick_shots = db
        .list_assets(&filtered(|f| {
            f.project = ProjectFilter::QuickOnly;
            f.kind = Some(AssetKind::Screenshot);
        }))
        .expect("quick screenshots");
    assert!(quick_shots.is_empty());

    // Pagination over the default live order [a7, a6, a3, a2, a5, a1].
    let page = |limit: u32, offset: u32| -> Vec<String> {
        db.list_assets(&filtered(|f| {
            f.limit = limit;
            f.offset = offset;
        }))
        .expect("page")
        .into_iter()
        .map(|a| a.id)
        .collect()
    };
    assert_eq!(page(2, 0), vec!["a7", "a6"]);
    assert_eq!(page(2, 2), vec!["a3", "a2"]);
    assert_eq!(page(2, 4), vec!["a5", "a1"]);
    assert_eq!(page(2, 6), Vec::<&str>::new());
    assert_eq!(page(1, 5), vec!["a1"]);
    assert_eq!(page(3, 1), vec!["a6", "a3", "a2"]);
    assert_eq!(page(10, 5), vec!["a1"]);
    assert_eq!(page(0, 0), vec!["a7", "a6", "a3", "a2", "a5", "a1"]);
    assert_eq!(page(0, 4), vec!["a5", "a1"]);
    assert_eq!(page(5000, 0), vec!["a7", "a6", "a3", "a2", "a5", "a1"]);
    assert_eq!(page(2, u32::MAX), Vec::<&str>::new());
    let deleted_page = db
        .list_assets(&filtered(|f| {
            f.include_deleted = true;
            f.limit = 3;
            f.offset = 1;
        }))
        .expect("deleted page");
    assert_eq!(asset_ids(&deleted_page), vec!["a6", "a4", "a3"]);

    // count_assets ignores limit and offset.
    assert_eq!(
        db.count_assets(&filtered(|f| {
            f.limit = 1;
            f.offset = 5;
        }))
        .expect("count ignores page"),
        6
    );
    assert_eq!(
        db.count_assets(&filtered(|f| {
            f.include_deleted = true;
            f.limit = 0;
            f.offset = 100;
        }))
        .expect("count ignores page with deleted"),
        7
    );
}

#[test]
fn list_assets_limit_defaults_to_200_and_clamps_to_1000() {
    let mut db = Db::open_in_memory().expect("memory db");
    for i in 0..1005u32 {
        let id = format!("bulk-{i:04}");
        let item = asset(
            &id,
            AssetKind::Screenshot,
            None,
            &format!("Captura {i}"),
            &format!("screenshots/bulk-{i:04}.png"),
            i64::from(i),
        );
        db.insert_asset(&item).expect("bulk insert");
    }

    let default_page = db.list_assets(&AssetFilter::default()).expect("default");
    assert_eq!(default_page.len(), 200);
    assert_eq!(default_page.first().expect("first").id, "bulk-1004");
    assert_eq!(default_page.first().expect("first").created_at_ms, 1004);
    assert_eq!(default_page.last().expect("last").id, "bulk-0805");
    assert_eq!(default_page.last().expect("last").created_at_ms, 805);

    let limit_zero = db
        .list_assets(&filtered(|f| f.limit = 0))
        .expect("limit zero");
    assert_eq!(limit_zero.len(), 200);

    let limit_1000 = db
        .list_assets(&filtered(|f| f.limit = 1000))
        .expect("limit 1000");
    assert_eq!(limit_1000.len(), 1000);
    assert_eq!(limit_1000.first().expect("first").id, "bulk-1004");
    assert_eq!(limit_1000.last().expect("last").id, "bulk-0005");

    let clamped = db
        .list_assets(&filtered(|f| f.limit = 5000))
        .expect("clamped");
    assert_eq!(clamped.len(), 1000);
    assert_eq!(clamped, limit_1000);
    let clamped_1001 = db
        .list_assets(&filtered(|f| f.limit = 1001))
        .expect("clamped 1001");
    assert_eq!(clamped_1001.len(), 1000);

    let tail = db
        .list_assets(&filtered(|f| {
            f.limit = 1000;
            f.offset = 1000;
        }))
        .expect("tail");
    assert_eq!(tail.len(), 5);
    assert_eq!(
        asset_ids(&tail),
        vec![
            "bulk-0004",
            "bulk-0003",
            "bulk-0002",
            "bulk-0001",
            "bulk-0000"
        ]
    );
    assert_eq!(
        db.count_assets(&filtered(|f| f.limit = 1)).expect("count"),
        1005
    );
}

#[test]
fn asset_rename_move_thumbnail_and_soft_delete() {
    let mut db = Db::open_in_memory().expect("memory db");
    let p1 = db.create_project("P1", "", 1).expect("p1");
    let p2 = db.create_project("P2", "", 1).expect("p2");
    let deleted_project = db.create_project("Borrado", "", 1).expect("pdel");
    db.soft_delete_project(&deleted_project.id, 2)
        .expect("delete pdel");

    let digest = sha_hex('b');
    let mut original = asset(
        "asset-1",
        AssetKind::Recording,
        Some(&p1.id),
        "Original",
        "recordings/asset-1/clip.mp4",
        100,
    );
    original.sha256 = Some(digest.clone());
    original.thumb_rel_path = Some("thumbnails/asset-1.jpg".to_owned());
    original.bytes = 500;
    db.insert_asset(&original).expect("insert");
    assert_eq!(
        db.find_asset_by_sha256(&digest).expect("find by sha"),
        Some(original.clone())
    );
    assert_eq!(
        db.find_asset_by_sha256(&"0".repeat(64))
            .expect("find unknown"),
        None
    );
    assert_eq!(db.find_asset_by_sha256("").expect("find empty"), None);

    // Rename (trims the name, bumps updated_at_ms, keeps everything else).
    let renamed = db
        .rename_asset("asset-1", "  Nuevo nombre  ", 200)
        .expect("rename");
    let mut expected = original.clone();
    expected.name = "Nuevo nombre".to_owned();
    expected.updated_at_ms = 200;
    assert_eq!(renamed, expected);
    assert_eq!(db.get_asset("asset-1").expect("get"), Some(renamed.clone()));
    assert_invalid(db.rename_asset("asset-1", "", 210));
    assert_invalid(db.rename_asset("asset-1", "   ", 210));
    assert_invalid(db.rename_asset("asset-1", &"n".repeat(201), 210));
    assert_not_found(db.rename_asset("missing-asset", "Nombre", 210));
    assert_eq!(
        db.get_asset("asset-1").expect("unchanged"),
        Some(renamed.clone())
    );

    // Move between projects and back to quick captures.
    let moved = db
        .move_asset_to_project("asset-1", Some(&p2.id), 300)
        .expect("move to p2");
    assert_eq!(moved.project_id.as_deref(), Some(p2.id.as_str()));
    assert_eq!(moved.updated_at_ms, 300);
    let to_quick = db
        .move_asset_to_project("asset-1", None, 400)
        .expect("move to quick");
    assert_eq!(to_quick.project_id, None);
    assert_eq!(to_quick.updated_at_ms, 400);
    assert_eq!(
        db.get_asset("asset-1")
            .expect("get")
            .expect("row")
            .project_id,
        None
    );
    let back = db
        .move_asset_to_project("asset-1", Some(&p1.id), 500)
        .expect("move back");
    assert_eq!(back.project_id.as_deref(), Some(p1.id.as_str()));
    assert_eq!(back.updated_at_ms, 500);

    assert_invalid(db.move_asset_to_project("asset-1", Some("missing-project"), 510));
    assert_invalid(db.move_asset_to_project("asset-1", Some(&deleted_project.id), 510));
    assert_not_found(db.move_asset_to_project("missing-asset", Some(&p1.id), 510));
    assert_not_found(db.move_asset_to_project("missing-asset", None, 510));
    assert_eq!(
        db.get_asset("asset-1").expect("unchanged"),
        Some(back.clone())
    );

    // Thumbnail setter.
    db.set_asset_thumbnail("asset-1", Some("thumbnails/nueva.jpg"), 600)
        .expect("set thumb");
    let with_thumb = db.get_asset("asset-1").expect("get").expect("row");
    assert_eq!(
        with_thumb.thumb_rel_path.as_deref(),
        Some("thumbnails/nueva.jpg")
    );
    assert_eq!(with_thumb.updated_at_ms, 600);
    assert_invalid(db.set_asset_thumbnail("asset-1", Some("/abs/thumb.jpg"), 610));
    assert_invalid(db.set_asset_thumbnail("asset-1", Some("..\\thumb.jpg"), 610));
    assert_not_found(db.set_asset_thumbnail("missing-asset", Some("thumbnails/x.jpg"), 610));
    assert_eq!(
        db.get_asset("asset-1")
            .expect("unchanged")
            .expect("row")
            .thumb_rel_path,
        Some("thumbnails/nueva.jpg".to_owned())
    );
    db.set_asset_thumbnail("asset-1", None, 700)
        .expect("clear thumb");
    let cleared = db.get_asset("asset-1").expect("get").expect("row");
    assert_eq!(cleared.thumb_rel_path, None);
    assert_eq!(cleared.updated_at_ms, 700);

    // Soft delete returns the updated row with deleted_at_ms set.
    let deleted = db
        .soft_delete_asset("asset-1", 800)
        .expect("soft delete")
        .expect("was live");
    let mut expected_deleted = cleared.clone();
    expected_deleted.deleted_at_ms = Some(800);
    expected_deleted.updated_at_ms = 800;
    assert_eq!(deleted, expected_deleted);
    assert_eq!(
        db.get_asset("asset-1").expect("get deleted"),
        Some(deleted.clone())
    );
    assert_eq!(
        db.soft_delete_asset("asset-1", 900).expect("second delete"),
        None
    );
    assert_eq!(
        db.soft_delete_asset("missing-asset", 900)
            .expect("missing delete"),
        None
    );
    let still = db.get_asset("asset-1").expect("get").expect("row");
    assert_eq!(still.deleted_at_ms, Some(800));
    assert_eq!(still.updated_at_ms, 800);

    assert_eq!(
        db.count_assets(&AssetFilter::default())
            .expect("live count"),
        0
    );
    assert!(
        db.list_assets(&AssetFilter::default())
            .expect("live list")
            .is_empty()
    );
    assert_eq!(
        db.count_assets(&filtered(|f| f.include_deleted = true))
            .expect("all count"),
        1
    );
    assert_eq!(
        asset_ids(
            &db.list_assets(&filtered(|f| f.include_deleted = true))
                .expect("all list")
        ),
        vec!["asset-1"]
    );
    assert_eq!(
        db.find_asset_by_sha256(&digest).expect("find deleted"),
        None
    );

    // Mutations refuse soft-deleted assets.
    assert_not_found(db.rename_asset("asset-1", "Otro", 1000));
    assert_not_found(db.move_asset_to_project("asset-1", None, 1000));
    assert_not_found(db.set_asset_thumbnail("asset-1", None, 1000));
    assert_eq!(db.get_asset("asset-1").expect("get"), Some(deleted));
}

#[test]
fn find_asset_by_sha256_returns_newest_live_asset() {
    let mut db = Db::open_in_memory().expect("memory db");
    let digest = sha_hex('c');
    for (id, created, rel) in [
        ("old", 100, "recordings/old/clip.mp4"),
        ("mid", 200, "recordings/mid/clip.mp4"),
        ("new", 300, "recordings/new/clip.mp4"),
    ] {
        let mut item = asset(id, AssetKind::Recording, None, id, rel, created);
        item.sha256 = Some(digest.clone());
        db.insert_asset(&item).expect("insert");
    }
    let mut other = asset(
        "other",
        AssetKind::Recording,
        None,
        "Otro hash",
        "recordings/other/clip.mp4",
        400,
    );
    other.sha256 = Some(sha_hex('d'));
    db.insert_asset(&other).expect("insert other");

    let found = db
        .find_asset_by_sha256(&digest)
        .expect("find")
        .expect("some");
    assert_eq!(found.id, "new");
    db.soft_delete_asset("new", 500).expect("delete new");
    let found = db
        .find_asset_by_sha256(&digest)
        .expect("find")
        .expect("some");
    assert_eq!(found.id, "mid");
    db.soft_delete_asset("mid", 510).expect("delete mid");
    let found = db
        .find_asset_by_sha256(&digest)
        .expect("find")
        .expect("some");
    assert_eq!(found.id, "old");
    db.soft_delete_asset("old", 520).expect("delete old");
    assert_eq!(db.find_asset_by_sha256(&digest).expect("find"), None);
    assert_eq!(
        db.find_asset_by_sha256(&sha_hex('d'))
            .expect("find other")
            .expect("some")
            .id,
        "other"
    );
}

// ---------------------------------------------------------------------------
// Edits
// ---------------------------------------------------------------------------

#[test]
fn edits_revision_checks_and_errors() {
    let mut db = Db::open_in_memory().expect("memory db");
    let a = asset(
        "asset-a",
        AssetKind::Recording,
        None,
        "A",
        "recordings/asset-a/clip.mp4",
        10,
    );
    let b = asset(
        "asset-b",
        AssetKind::Recording,
        None,
        "B",
        "recordings/asset-b/clip.mp4",
        10,
    );
    db.insert_asset(&a).expect("insert a");
    db.insert_asset(&b).expect("insert b");

    assert_eq!(db.get_edit("asset-a").expect("get none"), None);

    let edl_v1 = r#"{"v":1,"keep":[]}"#;
    let first = db
        .save_edit("asset-a", None, edl_v1, 100)
        .expect("create edit");
    assert_eq!(
        first,
        StoredEdit {
            asset_id: "asset-a".to_owned(),
            revision: 1,
            edl_json: edl_v1.to_owned(),
            updated_at_ms: 100,
        }
    );
    assert_eq!(
        db.get_edit("asset-a").expect("get first"),
        Some(first.clone())
    );

    // None means "create"; an existing row is never overwritten.
    assert_revision_conflict(
        db.save_edit("asset-a", None, r#"{"v":2}"#, 200),
        "asset-a",
        0,
        1,
    );
    assert_eq!(db.get_edit("asset-a").expect("unchanged"), Some(first));

    // Some(r) only succeeds on the exact stored revision and increments it.
    let second = db
        .save_edit("asset-a", Some(1), r#"{"v":2}"#, 300)
        .expect("save rev 2");
    assert_eq!(second.revision, 2);
    assert_eq!(second.edl_json, r#"{"v":2}"#);
    assert_eq!(second.updated_at_ms, 300);
    assert_eq!(
        db.get_edit("asset-a").expect("get second"),
        Some(second.clone())
    );

    assert_revision_conflict(
        db.save_edit("asset-a", Some(1), r#"{"v":3}"#, 400),
        "asset-a",
        1,
        2,
    );
    assert_eq!(
        db.get_edit("asset-a").expect("unchanged"),
        Some(second.clone())
    );

    assert_revision_conflict(
        db.save_edit("asset-a", Some(7), r#"{"v":7}"#, 500),
        "asset-a",
        7,
        2,
    );
    assert_revision_conflict(
        db.save_edit("asset-a", Some(0), r#"{"v":0}"#, 500),
        "asset-a",
        0,
        2,
    );
    assert_eq!(db.get_edit("asset-a").expect("unchanged"), Some(second));

    let third = db
        .save_edit("asset-a", Some(2), r#"{"v":3}"#, 600)
        .expect("save rev 3");
    assert_eq!(third.revision, 3);
    assert_eq!(third.updated_at_ms, 600);

    // The store is EDL-agnostic: any non-empty string is persisted as-is.
    let opaque = db
        .save_edit("asset-a", Some(3), "not json at all", 700)
        .expect("opaque payload");
    assert_eq!(opaque.revision, 4);
    assert_eq!(opaque.edl_json, "not json at all");
    assert_eq!(
        db.get_edit("asset-a").expect("get opaque"),
        Some(opaque.clone())
    );

    // Empty / blank payloads are rejected before touching the row.
    assert_invalid(db.save_edit("asset-a", Some(4), "", 800));
    assert_invalid(db.save_edit("asset-a", Some(4), "   \n\t ", 800));
    assert_invalid(db.save_edit("asset-a", None, "", 800));
    assert_invalid(db.save_edit("missing-asset", None, "", 800));
    assert_eq!(db.get_edit("asset-a").expect("unchanged"), Some(opaque));

    // Missing assets.
    assert_not_found(db.save_edit("missing-asset", None, r#"{"v":1}"#, 900));
    assert_not_found(db.save_edit("missing-asset", Some(1), r#"{"v":1}"#, 900));
    assert_eq!(db.get_edit("missing-asset").expect("get missing"), None);

    // Revisions are per asset.
    let edit_b = db
        .save_edit("asset-b", None, r#"{"b":true}"#, 1000)
        .expect("save b");
    assert_eq!(edit_b.revision, 1);
    assert_eq!(db.get_edit("asset-b").expect("get b"), Some(edit_b));
    assert_eq!(
        db.get_edit("asset-a")
            .expect("get a")
            .expect("row")
            .revision,
        4
    );
}

// ---------------------------------------------------------------------------
// Settings
// ---------------------------------------------------------------------------

#[test]
fn settings_roundtrip_validation_and_ordering() {
    let mut db = Db::open_in_memory().expect("memory db");
    assert_eq!(db.get_setting("library.root").expect("get missing"), None);
    assert_eq!(db.list_settings().expect("empty list"), Vec::new());

    let root = r#""C:\\Videos\\Rustycorder""#;
    db.set_setting("library.root", root, 100).expect("set root");
    assert_eq!(
        db.get_setting("library.root").expect("get root").as_deref(),
        Some(root)
    );
    db.set_setting("library.trash_retention_days", "30", 110)
        .expect("set retention");
    let hotkeys = r#"{"toggle_record":"Ctrl+Shift+R","pause_resume":null}"#;
    db.set_setting("hotkeys", hotkeys, 120)
        .expect("set hotkeys");
    let general_v1 = r#"{"language":"en","close_to_tray":true}"#;
    db.set_setting("general", general_v1, 130)
        .expect("set general");
    db.set_setting("onboarding.done", "false", 140)
        .expect("set bool");
    db.set_setting("weird", "null", 150).expect("set null");
    let unicode = r#""Configuración ñ""#;
    db.set_setting("unicode", unicode, 160)
        .expect("set unicode");

    let listed = db.list_settings().expect("list");
    assert_eq!(
        listed,
        vec![
            ("general".to_owned(), general_v1.to_owned()),
            ("hotkeys".to_owned(), hotkeys.to_owned()),
            ("library.root".to_owned(), root.to_owned()),
            ("library.trash_retention_days".to_owned(), "30".to_owned()),
            ("onboarding.done".to_owned(), "false".to_owned()),
            ("unicode".to_owned(), unicode.to_owned()),
            ("weird".to_owned(), "null".to_owned()),
        ]
    );

    // Overwrite keeps one row and replaces value + timestamp.
    let general_v2 = r#"{"language":"es","close_to_tray":false}"#;
    db.set_setting("general", general_v2, 200)
        .expect("overwrite");
    assert_eq!(
        db.get_setting("general").expect("get general").as_deref(),
        Some(general_v2)
    );
    let after_overwrite = db.list_settings().expect("list after overwrite");
    assert_eq!(after_overwrite.len(), 7);
    assert_eq!(
        after_overwrite[0],
        ("general".to_owned(), general_v2.to_owned())
    );

    // Every JSON value shape is accepted.
    for (key, value) in [
        ("shape.null", "null"),
        ("shape.bool", "true"),
        ("shape.number", "-12.5e3"),
        ("shape.string", "\"texto\""),
        ("shape.array", "[1,2,3]"),
        ("shape.object", "{\"v\":1}"),
    ] {
        db.set_setting(key, value, 300).expect("valid json shape");
        assert_eq!(
            db.get_setting(key).expect("get shape").as_deref(),
            Some(value)
        );
    }

    // Invalid JSON is rejected without creating or overwriting anything.
    for bad in ["", "{", "not json", "true false", "{\"a\":}", "[1,]"] {
        assert_invalid(db.set_setting("bad.key", bad, 400));
        assert_eq!(db.get_setting("bad.key").expect("still unset"), None);
        assert_invalid(db.set_setting("general", bad, 400));
        assert_eq!(
            db.get_setting("general").expect("unchanged").as_deref(),
            Some(general_v2)
        );
    }
    assert!(
        !db.list_settings()
            .expect("list")
            .iter()
            .any(|(k, _)| k == "bad.key")
    );

    // Key validation: non-blank, at most 100 chars.
    assert_invalid(db.set_setting("", "1", 500));
    assert_invalid(db.set_setting("   ", "1", 500));
    assert_invalid(db.set_setting("\t\n", "1", 500));
    let too_long = "k".repeat(101);
    assert_invalid(db.set_setting(&too_long, "1", 500));
    assert_eq!(db.get_setting(&too_long).expect("not stored"), None);
    let max_key = "k".repeat(100);
    db.set_setting(&max_key, "1", 500).expect("100-char key");
    assert_eq!(
        db.get_setting(&max_key).expect("get max key").as_deref(),
        Some("1")
    );
    // Key validation happens even if the JSON is also invalid.
    assert_invalid(db.set_setting("", "{broken", 500));

    // Delete.
    assert!(db.delete_setting("weird").expect("delete weird"));
    assert_eq!(db.get_setting("weird").expect("gone"), None);
    assert!(!db.delete_setting("weird").expect("delete again"));
    assert!(!db.delete_setting("never-set").expect("delete missing"));
    assert_eq!(db.get_setting("").expect("get empty key"), None);
    let remaining = db.list_settings().expect("list remaining");
    assert!(!remaining.iter().any(|(k, _)| k == "weird"));
    let mut keys: Vec<&str> = remaining.iter().map(|(k, _)| k.as_str()).collect();
    let sorted = {
        let mut copy = keys.clone();
        copy.sort_unstable();
        copy
    };
    assert_eq!(keys, sorted);
    keys.dedup();
    assert_eq!(keys.len(), remaining.len());
}

// ---------------------------------------------------------------------------
// Recording session journal
// ---------------------------------------------------------------------------

#[test]
fn sessions_journal_lifecycle_validation_and_reopen() {
    let dir = tempfile::tempdir().expect("tempdir");
    let asset_id = new_id();
    let (mut db, path) = open_temp_db(&dir);

    let s1 = session("session-1", &asset_id, "arming", 1000);
    db.start_session(&s1).expect("start s1");
    assert_eq!(
        db.get_session("session-1").expect("get s1"),
        Some(s1.clone())
    );
    assert_eq!(db.get_session("missing").expect("get missing"), None);
    assert_eq!(db.list_open_sessions().expect("open"), vec![s1.clone()]);

    let s2 = session("session-2", &asset_id, "recording", 1500);
    let s3 = session("session-3", &asset_id, "finalizing", 500);
    db.start_session(&s2).expect("start s2");
    db.start_session(&s3).expect("start s3");
    let ids = |rows: &[RecordingSessionRow]| -> Vec<String> {
        rows.iter().map(|s| s.id.clone()).collect()
    };
    assert_eq!(
        ids(&db.list_open_sessions().expect("open ordered")),
        vec!["session-3", "session-1", "session-2"]
    );

    let segments = r#"[{"index":1,"file":"work/seg-0001.mkv","bytes":12345,"duration_ms":4000}]"#;
    db.update_session_segments("session-1", segments, "paused", 2000)
        .expect("update segments");
    let paused = db.get_session("session-1").expect("get").expect("row");
    let mut expected_paused = s1.clone();
    expected_paused.segments_json = segments.to_owned();
    expected_paused.status = "paused".to_owned();
    assert_eq!(paused, expected_paused);

    // Invalid status or segments leave the row untouched.
    for bad_status in ["bogus", "", "Paused", "COMPLETED", "open"] {
        assert_invalid(db.update_session_segments("session-1", "[]", bad_status, 2100));
    }
    for bad_segments in ["not json", "{}", "123", "\"[]\"", "null", "[1,]"] {
        assert_invalid(db.update_session_segments("session-1", bad_segments, "paused", 2100));
    }
    assert_eq!(
        db.get_session("session-1").expect("unchanged"),
        Some(paused.clone())
    );
    assert_not_found(db.update_session_segments("missing", "[]", "paused", 2100));
    assert_invalid(db.update_session_segments("missing", "[]", "bogus", 2100));

    db.update_session_segments("session-1", "[]", "stopping", 2200)
        .expect("stopping");
    let stopping = db.get_session("session-1").expect("get").expect("row");
    assert_eq!(stopping.status, "stopping");
    assert_eq!(stopping.segments_json, "[]");
    assert_eq!(stopping.ended_at_ms, None);

    // Finish with failure keeps the error text; recovered clears it.
    db.finish_session("session-2", "failed", Some("encoder exited"), 3000)
        .expect("finish failed");
    let failed = db.get_session("session-2").expect("get").expect("row");
    assert_eq!(failed.status, "failed");
    assert_eq!(failed.error.as_deref(), Some("encoder exited"));
    assert_eq!(failed.ended_at_ms, Some(3000));
    assert_eq!(failed.started_at_ms, 1500);
    assert_eq!(failed.plan_json, s2.plan_json);
    assert_eq!(failed.work_dir_rel, s2.work_dir_rel);

    db.finish_session("session-1", "recovered", None, 4000)
        .expect("finish recovered");
    let recovered = db.get_session("session-1").expect("get").expect("row");
    assert_eq!(recovered.status, "recovered");
    assert_eq!(recovered.error, None);
    assert_eq!(recovered.ended_at_ms, Some(4000));
    assert_eq!(
        ids(&db.list_open_sessions().expect("open after finishes")),
        vec!["session-3"]
    );

    db.finish_session("session-3", "completed", None, 5000)
        .expect("finish completed");
    assert!(db.list_open_sessions().expect("all closed").is_empty());

    assert_invalid(db.finish_session("session-3", "nope", None, 5100));
    assert_not_found(db.finish_session("missing", "completed", None, 5100));
    let still_completed = db.get_session("session-3").expect("get").expect("row");
    assert_eq!(still_completed.status, "completed");
    assert_eq!(still_completed.ended_at_ms, Some(5000));

    // start_session validation.
    let mut bad = session("bad-status", &asset_id, "bogus", 6000);
    assert_invalid(db.start_session(&bad));
    assert_eq!(db.get_session("bad-status").expect("not stored"), None);
    bad = session("dup-id", &asset_id, "recording", 6000);
    bad.segments_json = "not json".to_owned();
    assert_invalid(db.start_session(&bad));
    bad.segments_json = "{}".to_owned();
    assert_invalid(db.start_session(&bad));
    assert_eq!(db.get_session("dup-id").expect("not stored"), None);
    for bad_dir in [
        "",
        "/abs/work",
        "../work",
        "recordings\\x\\work",
        "C:/work",
        "recordings//work",
    ] {
        let mut bad = session("bad-dir", &asset_id, "recording", 6000);
        bad.work_dir_rel = bad_dir.to_owned();
        assert_invalid(db.start_session(&bad));
    }
    assert_eq!(db.get_session("bad-dir").expect("not stored"), None);
    let mut empty_id = session("", &asset_id, "recording", 6000);
    assert_invalid(db.start_session(&empty_id));
    empty_id.id = "empty-asset".to_owned();
    empty_id.asset_id = "  ".to_owned();
    assert_invalid(db.start_session(&empty_id));
    let mut empty_plan = session("empty-plan", &asset_id, "recording", 6000);
    empty_plan.plan_json = "   ".to_owned();
    assert_invalid(db.start_session(&empty_plan));
    assert_eq!(db.get_session("empty-plan").expect("not stored"), None);

    // Duplicate id fails at the PRIMARY KEY constraint.
    let duplicate = session("session-1", &asset_id, "recording", 7000);
    assert!(matches!(
        db.start_session(&duplicate),
        Err(StoreError::Sqlite(_))
    ));
    assert_eq!(
        db.get_session("session-1")
            .expect("unchanged")
            .expect("row")
            .status,
        "recovered"
    );

    // Closed sessions stay closed across reopen.
    drop(db);
    let mut db = Db::open(&path).expect("reopen");
    assert!(
        db.list_open_sessions()
            .expect("open after reopen")
            .is_empty()
    );
    let s1_after = db.get_session("session-1").expect("get").expect("row");
    assert_eq!(s1_after.status, "recovered");
    assert_eq!(s1_after.ended_at_ms, Some(4000));
    assert_eq!(s1_after.segments_json, "[]");
    assert_eq!(
        db.get_session("session-2")
            .expect("get")
            .expect("row")
            .status,
        "failed"
    );

    // An open session started before reopening is still reported as open.
    let s4 = session("session-4", &asset_id, "recording", 8000);
    db.start_session(&s4).expect("start s4");
    drop(db);
    let mut db = Db::open(&path).expect("reopen with open session");
    assert_eq!(db.list_open_sessions().expect("open s4"), vec![s4]);
    db.finish_session("session-4", "completed", None, 9000)
        .expect("complete s4");
    drop(db);
    let db = Db::open(&path).expect("reopen after complete");
    assert!(db.list_open_sessions().expect("none open").is_empty());
    assert_eq!(
        db.get_session("session-4")
            .expect("get")
            .expect("row")
            .ended_at_ms,
        Some(9000)
    );
}

#[test]
fn list_open_sessions_matches_status_matrix_and_tie_break() {
    let mut db = Db::open_in_memory().expect("memory db");
    let asset_id = new_id();
    let rows = [
        ("s-recovered", "recovered", 70),
        ("s-stopping", "stopping", 200),
        ("s-completed", "completed", 50),
        ("s-arming", "arming", 500),
        ("s-finalizing", "finalizing", 300),
        ("s-failed", "failed", 60),
        ("s-paused", "paused", 400),
        ("s-recording", "recording", 100),
        ("tie-b", "recording", 600),
        ("tie-a", "paused", 600),
    ];
    for (id, status, started) in rows {
        db.start_session(&session(id, &asset_id, status, started))
            .expect("start session");
    }
    let open = db.list_open_sessions().expect("open sessions");
    let open_ids: Vec<&str> = open.iter().map(|s| s.id.as_str()).collect();
    assert_eq!(
        open_ids,
        vec![
            "s-recording",
            "s-stopping",
            "s-finalizing",
            "s-paused",
            "s-arming",
            "tie-a",
            "tie-b",
        ]
    );
    let open_statuses: Vec<&str> = open.iter().map(|s| s.status.as_str()).collect();
    for closed in ["completed", "failed", "recovered"] {
        assert!(!open_statuses.contains(&closed));
    }
    assert_eq!(open.len(), 7);
    assert_eq!(
        db.count_assets(&AssetFilter::default())
            .expect("sessions are separate"),
        0
    );
}

// ---------------------------------------------------------------------------
// Schema constraints, foreign keys, cascades
// ---------------------------------------------------------------------------

#[test]
fn schema_constraints_and_foreign_keys_are_enforced() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("fk.db");
    let asset_a = new_id();
    let asset_b = new_id();
    let p2 = {
        let mut db = Db::open(&path).expect("open");
        let p1 = db.create_project("P1", "", 1).expect("p1");
        let p2 = db.create_project("P2", "", 1).expect("p2");
        let a = asset(
            &asset_a,
            AssetKind::Recording,
            Some(&p1.id),
            "A",
            &format!("recordings/{asset_a}/clip.mp4"),
            10,
        );
        let b = asset(
            &asset_b,
            AssetKind::Recording,
            Some(&p2.id),
            "B",
            &format!("recordings/{asset_b}/clip.mp4"),
            10,
        );
        db.insert_asset(&a).expect("insert a");
        db.insert_asset(&b).expect("insert b");
        db.save_edit(&asset_a, None, r#"{"v":1}"#, 20)
            .expect("edit a");
        p2
    };

    {
        let conn = Connection::open(&path).expect("raw open");
        conn.pragma_update(None, "foreign_keys", "ON")
            .expect("fk on");

        // projects.name CHECK rejects empty names.
        let bad_project = conn.execute(
            "INSERT INTO projects (id, name, description, created_at_ms, updated_at_ms) \
             VALUES ('bad', '', '', 1, 1)",
            [],
        );
        assert!(bad_project.is_err(), "CHECK on projects.name must fire");

        // Deleting an asset cascades to its edit row.
        let deleted_asset = conn
            .execute("DELETE FROM assets WHERE id = ?1", [&asset_a])
            .expect("delete asset");
        assert_eq!(deleted_asset, 1);
        let edit_count: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM edits WHERE asset_id = ?1",
                [&asset_a],
                |row| row.get(0),
            )
            .expect("count edits");
        assert_eq!(edit_count, 0);

        // Deleting a project sets assets.project_id to NULL (never deletes the asset).
        let deleted_project = conn
            .execute("DELETE FROM projects WHERE id = ?1", [&p2.id])
            .expect("delete project");
        assert_eq!(deleted_project, 1);
        let remaining: Option<String> = conn
            .query_row(
                "SELECT project_id FROM assets WHERE id = ?1",
                [&asset_b],
                |row| row.get(0),
            )
            .expect("project ref");
        assert_eq!(remaining, None);
        let a_exists: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM assets WHERE id = ?1",
                [&asset_b],
                |row| row.get(0),
            )
            .expect("asset still exists");
        assert_eq!(a_exists, 1);

        let violations: i64 = conn
            .query_row("SELECT COUNT(*) FROM pragma_foreign_key_check", [], |row| {
                row.get(0)
            })
            .expect("fk check");
        assert_eq!(violations, 0);
    }
}

// ---------------------------------------------------------------------------
// Atomic file helper (public API)
// ---------------------------------------------------------------------------

#[test]
fn atomic_write_public_api_writes_replaces_and_cleans_up() {
    let dir = tempfile::tempdir().expect("tempdir");
    let target = dir.path().join("nested").join("archivo.bin");
    atomic_write(&target, b"primero").expect("new file");
    assert_eq!(fs::read(&target).expect("read"), b"primero");
    atomic_write(&target, b"segundo, mas largo que el anterior").expect("replace");
    assert_eq!(
        fs::read(&target).expect("read"),
        b"segundo, mas largo que el anterior"
    );
    atomic_write(&target, b"").expect("empty replace");
    assert!(fs::read(&target).expect("read").is_empty());
    let names = names_in(target.parent().expect("parent"));
    assert!(
        names.iter().all(|name| !name.ends_with(".part")),
        "leftover parts: {names:?}"
    );
}
