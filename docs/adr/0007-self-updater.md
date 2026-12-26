# ADR-0007 — Self-updater (post-v1, port of rustyterm-updater)

- **Status:** Proposed — accepted when M6 starts. Design frozen now so M5 release artifacts (asset names,
  checksums, per-user install dir) stay compatible.
- **Date:** 2026-12-25
- **Related:** `PLAN.md` M6, ADR-0006, sibling RustyTerm's self-updater (`crates/rustyterm-updater` README and
  its ADR-0010) as the reference implementation to port

## Context

Sibling project RustyTerm already ships a hardened, UI-agnostic self-updater (`rustyterm-updater`): GitHub
Releases check with 24 h throttle, Ed25519 signature over `SHA256SUMS.txt`, SHA-256 verification, staging next
to the exe, apply-on-startup with re-verification/retries/rollback and a failed-version guard, system `curl`
behind an injectable transport, `#![forbid(unsafe_code)]`, no secrets handled, tests with fake transport and fake
exe. The owner asked for Rustycorder to follow the same architecture, including an updater. Auto-update is not
needed to ship v0.1, but the release contract should be designed now so later releases can opt in without
breaking asset naming.

## Decision

1. **New leaf crate `rustycorder-updater`** (no dependencies on other workspace crates; only `ed25519-dalek`,
   `serde`, `serde_json`, `sha2`, `thiserror`), ported from `rustyterm-updater` with its contract adapted:
   - API: `GET https://api.github.com/repos/<owner>/rustycorder/releases/latest` (User-Agent
     `Rustycorder-Updater/<ver>`, response cap 2 MiB); skip drafts/prereleases; strict semver `Version` compare
     (stable > prerelease of same version; build metadata ignored; equal/older → no update).
   - Release assets: `rustycorder-<ver>-windows-x64.exe` (raw, portable exe payload), `SHA256SUMS.txt`
     (`<64 lowercase hex>  <filename>`, LF), `SHA256SUMS.txt.sig` (exactly 64 raw Ed25519 bytes over the exact
     checksum bytes). Signature is verified with the embedded public key **before** parsing checksums or
     downloading the payload; payload SHA-256 compared in constant time; API/asset URLs must be
     `https://github.com/<owner>/rustycorder/releases/download/…`; size caps (payload 256 MiB, sums 256 KiB,
     sig 64 B) and timeouts (60 s / 600 s).
   - Transport: `HttpTransport` trait + `CurlTransport` spawning `%SystemRoot%\System32\curl.exe -q --proto =https
     …` (never PATH, never a shell); tests use an in-memory fake; `RateLimited` / `Transport` errors are silent
     on automatic checks, visible on manual checks.
   - Staging: `ensure_writable(exe)` preflight → `<exe>.new.meta` + `<exe>.new.part` → `<exe>.new`; requires a
     user-writable install dir (satisfied by ADR-0006's per-user install).
   - Apply: `apply_staged` re-hashes `.new`, refuses equal/older versions, swaps by same-directory renames
     (`exe → exe.old`, `exe.new → exe`) with 50/150/400 ms retries and rollback; `apply_on_startup` never fails
     startup, skips `.new` whose version equals `state.failed_version`; `confirm_healthy` removes `.old` and
     clears `failed_version`; `restart_into` re-launches with null stdio, same args/cwd, `CREATE_NEW_PROCESS_GROUP
     | CREATE_NO_WINDOW`.
   - State: `<data_dir>\updater-state.json` `{last_checked_unix, staged_version, failed_version,
     applied_version}`, ≤ 64 KiB, corrupt → default, atomic write; `CHECK_INTERVAL_SECS = 86_400`.
2. **New product keypair:** generate a fresh Ed25519 keypair for Rustycorder (`UPDATE_SIGNING_KEY` = 32-byte seed,
   base64url, stored only in the protected GitHub `release` environment; public key hex embedded in
   `verify.rs`). Never reuse RustyTerm's key. `scripts/sign-release.mjs` signs `SHA256SUMS.txt` in CI and
   self-verifies without echoing the key.
3. **Payload scope = `rustycorder.exe` only.** Library media, DB, settings and presets are never touched.
   FFmpeg sidecars are **not** updated by this mechanism in the first version (policy: reinstall/portable ZIP
   replacement updates FFmpeg; a later amendment to this ADR may add a second verified file such as
   `ffmpeg.exe.new` with its hash in `.meta`). Pinning ffmpeg per release keeps the verified update atomic.
4. **App integration (UI + lifecycle):**
   - `main()` (not demo/headless) calls `apply_on_startup` before Rune initializes; on `Applied` → `restart_into`
     and exit. `confirm_healthy` runs after the DB opens and the first window shows (the app is functional).
   - Worker thread + waker for Check/Download (never on the UI or store threads), snapshot-style progress
     events. `confirm_healthy` must also be called before any apply.
   - **Never auto-restart.** “Restart now” is blocked while recording, exporting, importing or with unsaved
     editor changes; restart path: stop hotkeys/tray → finalize/cancel jobs → drop the last `Arc<AppService>`
     (closes SQLite, checkpoints WAL) → `apply_staged` → `restart_into` → exit. Rejection records
     `failed_version` and keeps the app usable.
   - UI: Settings → Actualizaciones (version, status, Buscar actualizaciones, Descargar, Reiniciar ahora, notes
     preview, `check_on_startup`, `auto_download`), plus a slim “update ready” strip above the status bar.
     Copy is explicit that the action is manual and shows the release notes link.
   - Read-only install dir (`ensure_writable` fails) → `ManualDownload` state with a link to the release page.
5. **Release contract:** `release.yml` publishes the raw exe, installer, portable ZIP, `SHA256SUMS.txt` and its
   signature (when M6 is enabled) from a clean tag on `main`; human reviewer environment. Release notes are
   sanitized (control chars stripped, capped 4 KiB) before display.
6. **Trust model:** compromise of the signing key or GitHub release requires a new signed app release to
   rotate the embedded public key; withdrawal of a bad release is a human action. There is no downgrade:
   only strictly newer versions apply.

## Consequences

### Positive
- Reuses a tested, reviewed design from RustyTerm instead of inventing update security under time pressure.
- Per-user writable install + single raw exe payload keep the updater simple and auditable.
- Users keep control (opt-in checks, no silent restarts, interrupted recordings never lost).

### Negative / costs
- A second repo slug/asset/key to configure and test; updates only for Windows x64 in v0.1.
- FFmpeg updates are not covered initially (reinstall or ZIP replacement), which may lag FFmpeg fixes until an
  amendment adds sidecar updates.
- Unsigned binaries (Authenticode) still trigger SmartScreen even though updates are Ed25519-verified.

## Alternatives considered

| Alternative | Why not |
|---|---|
| Auto-update in v0.1 | Adds security-sensitive surface before the recorder is stable; M6 keeps v0.1 focused |
| MSIX/Store/winsparkle/Tauri updater | Different stack/tooling; MSIX sandbox conflicts with tray/hotkeys/capture |
| Third-party updater framework | A ported, tested crate with an injectable transport is simpler and fully ours |
| Full-ZIP payload updates | Atomic multi-file swaps are harder to verify/rollback; single exe first, sidecars via amendment |
| Silent auto-restart | Risky while recording/exporting; manual “Restart now” with guards is safer |
