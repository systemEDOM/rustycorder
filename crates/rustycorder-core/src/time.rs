//! Wall-clock helper. Tests pass explicit timestamps instead of calling this.

use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

/// Current UTC time in milliseconds since the Unix epoch.
///
/// Returns 0 if the system clock is before the epoch (never panics).
pub fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| i64::try_from(d.as_millis()).unwrap_or(i64::MAX))
        .unwrap_or(0)
}

/// Local wall-clock timestamp used to build user-facing names.
///
/// The OS layer (`rustycorder-capture::local_now`) fills it; formatting lives here so it is pure
/// and unit-tested. Values are not validated beyond formatting.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct LocalStamp {
    pub year: u16,
    pub month: u8,
    pub day: u8,
    pub hour: u8,
    pub minute: u8,
    pub second: u8,
}

impl LocalStamp {
    /// `YYYY-MM-DD HH-MM-SS` (used in default asset names; `:` is avoided for Windows file names).
    pub fn display(&self) -> String {
        format!(
            "{:04}-{:02}-{:02} {:02}-{:02}-{:02}",
            self.year, self.month, self.day, self.hour, self.minute, self.second
        )
    }

    /// `YYYY-MM-DD_HH-MM-SS` (used in screenshot file names).
    pub fn file_stamp(&self) -> String {
        format!(
            "{:04}-{:02}-{:02}_{:02}-{:02}-{:02}",
            self.year, self.month, self.day, self.hour, self.minute, self.second
        )
    }
}
