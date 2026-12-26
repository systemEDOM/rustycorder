//! Windows-only platform glue: the Job Object wrapper used by guarded children.
//!
//! This module tree is the only place in `rustycorder-media` allowed to use
//! `unsafe` (crate root has `#![deny(unsafe_code)]`, relaxed locally here and
//! only here; docs/architecture.md §3 and `scripts/check-arch.ps1`). Every
//! `unsafe` block carries a `// SAFETY:` comment explaining its invariant.
#![allow(unsafe_code)]

pub(crate) mod job;
