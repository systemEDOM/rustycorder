//! Embedded, append-only schema migrations.
//!
//! `0001_init.sql` mirrors the DDL in `docs/data-formats.md` §2.1. Shipped
//! migrations are never edited; new schema versions append a new file.

use rusqlite_migration::{M, Migrations};

/// Newest schema version this build can open (`PRAGMA user_version`).
pub const SUPPORTED_SCHEMA_VERSION: u32 = 1;

/// Initial schema, copied verbatim from `docs/data-formats.md` §2.1.
pub const MIGRATION_0001_INIT: &str = include_str!("migrations/0001_init.sql");

/// Ordered migration list; index + 1 is the schema version each step produces.
pub static MIGRATION_LIST: &[M<'static>] = &[M::up(MIGRATION_0001_INIT)];

/// Builds the migration runner from the embedded static list.
pub fn migrations() -> Migrations<'static> {
    Migrations::from_slice(MIGRATION_LIST)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn migration_list_matches_supported_version() {
        assert_eq!(SUPPORTED_SCHEMA_VERSION as usize, MIGRATION_LIST.len());
        assert_eq!(SUPPORTED_SCHEMA_VERSION, 1);
    }

    #[test]
    fn migration_definitions_are_valid() {
        migrations()
            .validate()
            .expect("embedded migrations are valid");
    }
}
