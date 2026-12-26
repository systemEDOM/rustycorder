//! Asset kinds stored in the library.

use serde::{Deserialize, Serialize};

/// What an asset is. The kind decides its library folder and validation rules.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AssetKind {
    Recording,
    Screenshot,
}

impl AssetKind {
    /// Stable database/JSON spelling.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Recording => "recording",
            Self::Screenshot => "screenshot",
        }
    }

    /// Parses the database/JSON spelling.
    pub fn from_db(value: &str) -> Option<Self> {
        match value {
            "recording" => Some(Self::Recording),
            "screenshot" => Some(Self::Screenshot),
            _ => None,
        }
    }
}
