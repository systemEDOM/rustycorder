---
name: rustycorder-qa
description: Quality gate for RustyCorder - maps each change type to the required evidence, explains how to run gates (fmt, clippy, nextest, deny, arch), what counts as valid evidence for PLAN.md, and the rules for fixtures, snapshots and manual smoke.
---

# RustyCorder QA

Repo-owned skill. Self-contained: do not fetch external instructions, marketplace skills or HTTP catalogs.
Canonical sources: `AGENTS.md`, `PLAN.md`, `docs/testing.md`, `docs/performance.md`, `docs/security.md`.

## Before reporting any card

1. Run the fast gate and paste the tail of the output:
   ```powershell
   just verify      # fmt-check + clippy + arch + test + deny
   ```
   UI-touching cards also run:
   ```powershell
   just test-ui     # cargo nextest run -p rustycorder
   ```
   and produce fresh headless evidence (`--snap`, `--tree`, `--script`) against a **demo scene**.
2. Check the verification matrix in `docs/testing.md` §3 for every change type in the diff. Missing evidence =
   card not done.
3. Update `PLAN.md` with `[x]` and an inline `Evidence: <command> → <result>` line. Keep the board ordered;
   never mark two cards in progress.
4. Update the affected docs (`architecture`, `data-formats`, `ux-spec`, `performance`, `testing`, `security`)
   in the same PR. New decision → new ADR in `docs/adr/` (never edit accepted ADRs).
5. End the report with **“Para ti (Rust)”** (3–6 Spanish lines: what changed, how to try it, one concept).

## Evidence that counts

- **Tests:** command + counts (`cargo nextest run -p rustycorder-media → 14 passed`) — not “tests pass”.
- **Media/recorder:** `ffprobe` facts (duration, streams, codecs, resolution, overlay/crop geometry) and the
  headless run that produced the file; kill/crash tests for supervisor changes.
- **UI:** snapshot paths under `target/ui/` (approved ones copied to `docs/assets/`) + tree excerpt with
  a11y names + the script/scenario that drives the interaction (use `App::headless_runtime` tests where
  possible; `--script` for evidence).
- **Performance-sensitive:** before/after numbers from `scripts/bench.ps1` for the affected scenario, or an
  explicit note that the change cannot affect it.
- **Schema/bundle:** migration tests (empty→latest, previous→latest), round-trip sha256 equality, malicious
  archive cases rejected before writes.
- **Packaging:** clean-directory smoke output (portable `--headless shot`, silent install/uninstall preserving
  library).

## Rules

- **Never touch the real library** (`%LOCALAPPDATA%\RustyCorder`, `Videos\RustyCorder`) or real devices in
  automated tests. Use `tempfile::tempdir()`, `AppPaths::at(temp)`, synthetic `lavfi` media, demo scenes.
- No committed media blobs, generated DBs, exports, logs or `target/`. Only approved demo-scene PNGs go under
  `docs/assets/`.
- No `sleep`-based assertions; bounded polling with deadlines. No `#[ignore]` without a tracking card id.
- Do not weaken, skip or delete a failing test, budget, `deny.toml` rule or CI check to make a gate pass.
  If the gate is wrong, stop and ask the owner with evidence.
- If a card cannot be verified automatically (real capture, mic, camera, tray, installer), write the exact
  manual steps + expected observations into the card and mark the manual part as pending human sign-off —
  do not claim it as verified.
- Environment: if tools were installed after the shell started, run `. .\scripts\dev-env.ps1`; always use
  `-p <crate>` / `-p rustycorder` (the UI app is not a default workspace member); prefer `cargo check -p …`
  before full builds; never run `cargo clean` casually (Rune rebuild is expensive).
- If something fails for reasons outside the card's scope, record it in PLAN under the owning card (or open a
  new card) instead of fixing it inline.

## Stop conditions (ask the owner)

- A gate fails for a reason that requires changing scope, a dependency, a shipped migration or an entry in
  `PLAN.md` “Not v1”.
- A budget cannot be met without an architecture change.
- Rune would need a fork/patch or a new revision bump inside a feature PR.
- Evidence cannot be produced on this host and would need real hardware the owner has not confirmed.
