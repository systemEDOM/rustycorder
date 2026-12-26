//! Time-ordered identifiers (UUIDv7) and wall-clock helpers.

/// Creates a new UUIDv7 identifier as a lowercase hyphenated string.
///
/// The UUIDv7 timestamp prefix keeps ids created close in time sortable, which
/// makes deterministic exports and debugging easier without a database.
pub fn new_id() -> String {
    uuid::Uuid::now_v7().to_string()
}

/// Returns true when `value` parses as a UUID (any version).
pub fn is_valid_id(value: &str) -> bool {
    uuid::Uuid::parse_str(value).is_ok()
}
