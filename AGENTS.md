# AGENTS.md — Rustycorder

Rustycorder is a local-first, open-source screen recorder, screenshot tool and lightweight video editor for Windows (macOS/Linux later): the fast, low-resource alternative to OBS Studio + ShareX for everyday capture. Rust 1.101 (edition 2024), Rune UI (pinned dev rev, gated; GPUI fallback), FFmpeg sidecar for encoding, SQLite for library and editing metadata. No backend, accounts, telemetry or cloud sync.

## Read first
1. `PLAN.md` — active task board, status, acceptance criteria and evidence (single operational board).
2. `docs/architecture.md` — crate boundaries, threads, recorder pipeline, UI boundary.
3. `docs/data-formats.md` — SQLite schema, EDL, bundle format, import rules.
4. `docs/ux-spec.md` — flows, shortcuts, screens, states, tokens; `branding/brand-guide.md` — "Navy & Azure" identity, app icon family, palette and theme mapping (`branding/tokens.json`; `apps/desktop/src/theme.rs` mirrors the tokens).
5. `docs/performance.md`, `docs/testing.md`, `docs/security.md` — budgets, verification matrix, threat model.
6. ADRs in `docs/adr/` (immutable; supersede with a new ADR) and any nested `AGENTS.md` in the area you touch.

## Environment (Windows dev host)
- Toolchain: `rustc`/`cargo` **1.101.0** (edition 2024) pinned by `rust-toolchain.toml` (rustfmt + clippy). Local dev host uses the GNU host toolchain (same as sibling RustyTerm, proven with Rune); CI uses MSVC on `windows-latest`.
- FFmpeg **9.0.2** is on `PATH` for development; the app never assumes PATH-only (see bundle resolution in `docs/architecture.md`).
- Shells opened before tools were installed: `. .\scripts\dev-env.ps1`.
- `apps/desktop` is **not** a default workspace member (Rune is huge): always pass `-p rustycorder`. Prefer `cargo check -p <crate>` and `cargo nextest run -p <crate>`; never run `cargo clean` casually.
- Gates (run before reporting): `just fmt-check`, `just clippy`, `just test`, `just deny`, `just arch`. UI-touching work also runs `just test-ui` and produces headless evidence. Full local gate: `just verify`. UI evidence: `just ui-snap`, `just ui-tree`. Pre-release: `just bench`, `just package`.

## Non-negotiable invariants
- **The UI is UI only.** `apps/desktop` renders view-models and sends commands through `rustycorder-app`. It never touches SQLite, the filesystem, FFmpeg, Win32 capture APIs or updater internals, and never blocks or does I/O on the frame/UI thread.
- **All I/O is off the UI thread.** SQLite, FFmpeg, files, audio and capture run in worker threads; results arrive as `AppEvent`s through bounded channels and wake the UI through Rune's waker. The UI drains events once per frame.
- **Crate boundaries never reverse:** `apps/desktop` → `rustycorder-app` → `{rustycorder-store, rustycorder-media, rustycorder-capture}` → `rustycorder-core`; `rustycorder-updater` (M6) is a leaf crate. `core` has no I/O; `store` never spawns processes; `media` never touches SQLite or UI; `capture` never builds FFmpeg args. `scripts/check-arch.ps1` enforces this and rejects `rune` outside `apps/desktop`.
- **FFmpeg is always a guarded child process.** One FFmpeg process per recording segment, spawned in a Windows Job Object (kill-on-close) with `CREATE_NO_WINDOW`, `-nostdin -hide_banner`, never through a shell. Untrusted/imported media inputs get validated paths and `-protocol_whitelist file`. Sidecar lookup: bundled → user setting → PATH, version-checked.
- **State machines are explicit and pure.** `RecordingState` transitions live in `rustycorder-core` (`step(state, event) -> Result<(next, effects), _>`) and are exhaustively tested. Invalid transitions return errors, never panic. Every state change emits an event.
- **Bounded everything.** Channels: frames capacity 1–2 (latest wins), events ≤ 256. Progress/stats throttled to ≤ 4 Hz. No unbounded `Vec` of frames, no busy loops, no `sleep`-polling.
- **Metadata in SQLite, bytes on disk.** Media files live under the library root; the DB stores relative paths, hashes and metadata. Schema changes go through numbered migrations; never edit a shipped migration. Write files atomically (temp → fsync → rename) before inserting rows; DB writes use transactions.
- **Budgets in `docs/performance.md` are requirements, not aspirations.** No live preview during recording (default), pause preview/playback when hidden, no GPU work before a window exists, stream-copy before re-encode. A change that threatens a budget needs a measurement, not an opinion.
- **Never** read or write the user's real library in tests or agent work (`%LOCALAPPDATA%\Rustycorder`, `Videos\Rustycorder`). Tests use temp dirs and synthetic fixtures (FFmpeg `lavfi`, generated JSON/SQLite). Real recordings/screenshots contain private screen content: never commit them; UI evidence uses synthetic demo scenes.
- **No network at runtime** except the opt-in updater (M6: GitHub Releases over HTTPS only). No telemetry, analytics, crash upload, accounts or cloud sync.
- **No new dependencies, MCP servers, plugins or skills without review.** Allowed skills: harness-provided skills allowlisted in `.opencode/opencode.jsonc` + repo-owned `.opencode/skills/` (`rustycorder-qa`, `rustycorder-rune`, `rustycorder-media`). Never install from `skills.sh` or any HTTP skill catalog; never fetch instructions at runtime (ADR-0005).

## Code rules
- `rustycorder-capture` and `rustycorder-media` opt out of the workspace `unsafe_code = "forbid"` lint and set `#![deny(unsafe_code)]` themselves, with `#[allow(unsafe_code)]` only inside `src/win/` modules (capture: Win32/WASAPI calls; media: the FFmpeg Job Object wrapper); every `unsafe` block is preceded by a `// SAFETY:` comment explaining the invariant, and `scripts/check-arch.ps1` rejects any other crate enabling unsafe code. Prefer safe wrappers (`windows` crate APIs, `wasapi`, `interprocess`).
- No `unwrap`/`expect` in non-test library code where an error can be returned. `thiserror` in libraries; `anyhow` only at the binary edge. User errors are values, not panics.
- File size: ≤ 400 lines soft, 600 hard for non-test `.rs` files (split by responsibility). Functions ≤ 50 lines where practical. No `use crate::*`. No `#[allow]` without a comment justifying it.
- **No async runtime.** Threads + `std::sync::mpsc` (or `crossbeam-channel` if approved by ADR) only. No `tokio`, no `async fn` in v1.
- FFmpeg args are never built by string concatenation and never passed to a shell: `Command::new(ffmpeg).args([...])` only. Filenames come from our own IDs; user-supplied names never become paths directly.
- New dependency requires owner approval + ADR entry: need, license (deny.toml allowlist), maintenance, transitive size, advisories. No wildcard versions. `Cargo.lock` is committed and never hand-edited.
- Comments explain *why*. Public items in library crates get doc comments. Logs and code are English; owner summaries are Spanish.

## Workflow
- One task card = one branch = one PR (`feat/…`, `fix/…`, `docs/…`, `chore/…`, `test/…`). Read the card and linked docs first. Stay inside its write scope; no drive-by refactors. One card in progress at a time.
- Implement the smallest complete vertical slice **with tests**. Run the verification matrix for the change type (`docs/testing.md`). Self-review the diff before reporting.
- Update docs in the same PR when behavior, schema, format, commands or UX change. Update `PLAN.md` status + evidence (command + result). Record decisions in a new ADR; never edit an accepted ADR.
- UI changes: attach/refresh headless evidence (`--snap`, `--tree`, `--script` result). Recorder/media changes: attach `ffprobe` facts and the relevant headless smoke/bench numbers (fps, drops, A/V drift). Schema/import changes: migration + round-trip tests. Packaging changes: clean-directory smoke.
- Every card/PR report ends with **“Para ti (Rust)”**: 3–6 lines in Spanish — what changed, how to try it, and one Rust/architecture concept worth learning. No jargon dumps.
- **Stop and ask the owner** when: requirements conflict; a performance budget cannot be met; a new dependency, skill or format version is needed; an import format/migration would break; Rune would need a fork/patch; or a gate cannot pass without scope creep. State what you tried and 2–3 options — never guess silently.
- Never weaken tests, budgets, CI, `deny.toml` or architecture checks to make a gate pass. Never commit secrets, captured media, generated DBs/exports or `target/`.

## PR / commits / releases
- Imperative commit summaries, optional `feat:` / `fix:` / `docs:` / `chore:` prefix. Agents may commit/push feature branches and open PRs.
- Only a human merges to `main`, tags releases, changes product scope/branding, or accepts a Rune revision bump (dedicated PR, ADR-0005).
- Human checkpoints: scope changes, new dependencies, export/import format versions, real-screen/manual smoke checks, releases and signing.

## Source-of-truth split
- `PLAN.md` = task order, status, acceptance criteria and evidence (do not duplicate elsewhere).
- `docs/architecture.md` = boundaries, data flow, invariants (not a file inventory).
- `docs/data-formats.md` = SQLite schema, EDL, bundles, import rules.
- `docs/ux-spec.md` = flows, screens, shortcuts, tokens, accessibility.
- `docs/performance.md` = budgets, low-power rules, measurement method; `docs/benchmarks.md` = recorded baselines.
- `docs/testing.md` = test layers, verification matrix, manual smoke, CI.
- `docs/security.md` = threat model, privacy, supply chain, agent permissions.
- `docs/learning.md` = owner's Rust path and glossary (Spanish).
- `docs/adr/` = decisions (append-only).
