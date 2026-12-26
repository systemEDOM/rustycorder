//! Windows-only platform glue for `rustycorder-capture`.
//!
//! This module tree is the only place in this crate allowed to use `unsafe`
//! (crate root has `#![deny(unsafe_code)]`, relaxed locally here and only here;
//! docs/architecture.md §3, docs/security.md §4 and `scripts/check-arch.ps1`).
//! Every `unsafe` block carries a `// SAFETY:` comment explaining its invariant.
#![allow(unsafe_code)]

pub(crate) mod dpi;
pub(crate) mod localtime;
pub(crate) mod monitors;
pub(crate) mod screenshot;
