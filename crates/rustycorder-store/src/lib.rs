#![forbid(unsafe_code)]
//! SQLite library store for RustyCorder.
//!
//! Owns the single `rusqlite::Connection` behind [`Db`]: embedded migrations
//! (`migrations/0001_init.sql`, guarded by `PRAGMA user_version`), repositories
//! for projects, assets, edits, settings and the recording-session journal, the
//! atomic file helper and `.rcproj` bundle export/import. Reads take `&self`,
//! writes take `&mut self`; no method spawns processes or touches the UI.

pub mod assets;
pub mod bundle;
pub mod db;
pub mod edits;
pub mod error;
pub mod exports;
pub mod fsutil;
pub mod migrations;
pub mod models;
pub mod projects;
pub mod sessions;
pub mod settings;

pub use bundle::{
    BUNDLE_FORMAT, BUNDLE_FORMAT_VERSION, BundleSummary, ImportDisposition, ImportPlan,
    ImportReport, PlannedAsset, PlannedProject, export_library_bundle, export_project_bundle,
    import_bundle, probe_bundle,
};
pub use db::Db;
pub use error::StoreError;
pub use exports::{ExportRow, MAX_PRESET_CHARS as MAX_EXPORT_PRESET_CHARS};
pub use fsutil::atomic_write;
pub use migrations::{MIGRATION_0001_INIT, MIGRATION_LIST, SUPPORTED_SCHEMA_VERSION};
pub use models::{
    Asset, AssetFilter, DEFAULT_ASSET_LIMIT, MAX_ASSET_LIMIT, MAX_ASSET_NAME_CHARS,
    MAX_DESCRIPTION_CHARS, MAX_PROJECT_NAME_CHARS, MAX_SETTING_KEY_CHARS, Project, ProjectFilter,
    RecordingSessionRow, StoredEdit,
};
