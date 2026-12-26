# ADR-0009 — Allow a minimal `unsafe` Job Object wrapper in `rustycorder-media/src/win`

- **Status:** Accepted (refines ADR-0001 §6 and ADR-0005 unsafe bullet)
- **Date:** 2026-12-26
- **Related:** ADR-0001, ADR-0003, ADR-0008, `AGENTS.md`, `docs/architecture.md` §3, `scripts/check-arch.ps1`

## Context

ADR-0001/0005 confined `unsafe` to `rustycorder-capture/src/win/` (Win32/WASAPI calls). The recording
pipeline then added a requirement: every FFmpeg/FFprobe child must be spawned inside a Windows **Job
Object** with `JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE`, so an app crash always reaps the encoder (ADR-0003,
verified in the platform spike). Creating the job, assigning a spawned child's raw handle, terminating it
and closing the handle require four `windows` crate calls that are `unsafe fn` (`CreateJobObjectW`,
`SetInformationJobObject`, `AssignProcessToJobObject`, `CloseHandle`).

Those calls belong with process supervision in `rustycorder-media`; pushing them into
`rustycorder-capture` would create a wrong-direction dependency or duplicate a platform crate. No safe
wrapper crate exists in our reviewed dependency set, and adding one would enlarge the supply chain for
~60 lines of code.

## Decision

1. **`rustycorder-media` joins `rustycorder-capture` as an exception crate:** it opts out of the
   workspace `unsafe_code = "forbid"` lint and sets `[lints.rust] unsafe_code = "deny"` itself.
2. **`unsafe` is allowed only inside `crates/rustycorder-media/src/win/`** (the Job Object wrapper:
   `win/mod.rs` carries `#![allow(unsafe_code)]`; `win/job.rs` holds the FFI with a `// SAFETY:` comment
   before every block). Everywhere else in the crate is safe code.
3. `scripts/check-arch.ps1` enforces the boundary: it rejects `unsafe` in any workspace source outside
   `crates/rustycorder-capture/src/win/` and `crates/rustycorder-media/src/win/`, requires both crates to
   declare `unsafe_code = "deny"`, and requires a preceding `// SAFETY:` comment inside those win folders.
4. The wrapper keeps the unsafe surface minimal and RAII-based: `JobObject::new_kill_on_close()`,
   `assign_handle(raw_handle)`, `terminate(code)`, `Drop` closes the last handle. Callers in
   `process.rs` never write `unsafe`; they use safe methods (`GuardedChild::kill`, `Drop`, etc.).
5. Review expectation: changes inside `src/win/` get a focused safety review and a test where feasible
   (media tests assert that killed/dropped guarded children leave no `ffmpeg.exe` process behind).

## Consequences

- **Positive:** the kill-on-close guarantee stays in the crate that owns child processes; the unsafe
  surface stays a single small module (one `unsafe` module per exception crate) and remains machine
  checked; no new dependency.
- **Negative:** one more crate needs the `deny`-instead-of-`forbid` lint override and the corresponding
  documentation exceptions (AGENTS.md, architecture, security, check-arch). The policy is slightly less
  absolute ("forbid everywhere except two narrow win folders" instead of one), mitigated by the script.
- **Not changed:** `rustycorder-core`, `store`, `app`, `apps/desktop` keep `#![forbid(unsafe_code)]`.

## Outcome

Implemented in M1 (`crates/rustycorder-media/src/win/{mod.rs,job.rs}`); `just arch` and
`cargo clippy -p rustycorder-media --all-targets -- -D warnings` pass; kill-on-close behavior is verified
by the platform spike and the media `GuardedChild` tests.
