# Testing and verification — Rustycorder

No card is done until the evidence required by its change type exists. This file defines the layers, doubles,
the verification matrix and the manual smoke checklist. Evidence goes into `PLAN.md` (`Evidence: <command> →
<result>`) and into the PR template.

## 1. Test layers

| Layer | Where | What it proves | Runs in CI |
|---|---|---|---|
| L1 Unit | `#[cfg(test)]` modules / `*_tests.rs` next to code | Pure logic: state machine, EDL rules, rect math, arg builders, parsers, migrations | yes |
| L2 Integration (headless engine) | `crates/*/tests/*.rs`, `rustycorder --headless …` | Store + media + capture seams + supervisor working together with real FFmpeg on synthetic inputs (lavfi) and temp dirs | yes |
| L3 UI headless | `apps/desktop` tests + Rune `--snap/--tree/--script` against demo scenes | Screens, overlays, flows, keyboard handling, accessibility names, regressions | UI job (windows-latest) |
| L4 Manual real-hardware smoke | Reference host checklist (§6) | Real screen capture, mic, webcam, loopback, tray/hotkeys, multi-monitor DPI, installers | no — human sign-off in PLAN |
| L5 Benchmarks | `scripts/bench.ps1` + `--stats` JSONL | Budgets in `docs/performance.md` | manual pre-release (+ optional workflow) |

CI has no interactive desktop or audio devices: anything touching real WGC/DXGI/WASAPI/optical devices is L4.
Everything else must be testable without hardware. If a feature can only be tested by hand, design a seam so
its logic is still covered at L1–L3 (classifiers, pure builders, fake backends).

## 2. Test doubles and fixtures

- **`LavfiTest` recording backend** (`rustycorder-media`): FFmpeg `lavfi` sources (`testsrc2`, `sine`) behind
  the same supervisor/state machine as real capture. Used for E2E recording, pause/concat, finalize, export and
  bench fixtures. Deterministic-ish durations; assertions use tolerances (never exact frame counts where the
  encoder is free to pad).
- **Synthetic media** is generated at test time by FFmpeg into temp dirs (`testsrc2=size=320x240:rate=30`,
  `sine=frequency=440`). Never commit media blobs. `docs/assets/` only holds demo-scene screenshots (PNG).
- **Temp dirs everywhere:** every test uses `tempfile::tempdir()` and `AppPaths::at(temp)`; nothing may read
  `%LOCALAPPDATA%\Rustycorder`, `Videos\Rustycorder` or `%USERPROFILE%` real data. Tests that need a “clean
  profile” create one in a temp dir.
- **Fake time / IDs:** state machine and store tests pass explicit timestamps (`now_ms: i64`) instead of
  sleeping. Waits in tests use bounded polling with deadlines (e.g. `wait_until(2 s, cond)` every 10 ms) — no
  arbitrary `sleep(5s)`.
- **Fake transports/backends:** bundle tests build ZIPs in memory/temp; updater tests use an in-memory HTTP
  transport and a fake exe (M6); UI demo scenes use deterministic in-memory state (no DB).
- **Fixtures for DB/import:** checked-in JSON/SQL fixtures under `crates/rustycorder-store/tests/fixtures/`
  (tiny, synthetic, no private data): sample export.json, malicious zips generated procedurally in tests.
- **FFmpeg in CI:** install/restore a pinned FFmpeg 9.x on the Windows runner before L2 tests; tests that need
  `ffmpeg`/`ffprobe` skip with a clear message only when explicitly allowed (`RUSTYCORDER_SKIP_FFMPEG_TESTS=1`
  locally) — CI must never skip them.

## 3. Verification matrix (change type → required evidence)

| Change type | Minimum evidence |
|---|---|
| `rustycorder-core` domain, EDL, state machine | L1 unit tests; exhaustive transition table; EDL round-trip/normalize tests |
| `rustycorder-store` schema / migrations / repos | L1 + L2: empty→latest migration, previous-version→latest, CRUD round-trips, WAL pragma assertion, `SchemaTooNew` refusal |
| Bundle export/import | L2: round-trip on clean profile (sha256 equal), duplicate/conflict cases, crafted malicious archives (slip, bomb ratio, dup/case-collide, unknown entries, ADS, bad hash) all rejected before DB writes |
| FFmpeg arg builders / parsers | L1 golden tests (exact args for fixtures; progress/probe JSON fixtures); every new/changed filter covered by an L2 ffprobe assertion |
| Recorder / supervisor / pause / finalize | L2 E2E with `LavfiTest` (multi-segment + ffprobe facts), kill/crash recovery test, state-machine unit tests; real-capture manual smoke for hardware paths |
| Audio capture / pipes / loopback | L2 pipe→FFmpeg duration/level tests with generated PCM; L4 mic + system-audio smoke on the reference host |
| Webcam overlay / PiP | L2 export fixture with synthetic overlay asset → ffprobe + sampled pixels; L4 real camera smoke |
| Screenshots / region picker logic | L1 rect math + naming; L3 scripted picker interaction; L4 real capture + clipboard + multi-DPI |
| Rune UI screens / overlays / components | L3: `--snap` (or `cargo test -p rustycorder` headless runtime) + `--tree` excerpt with a11y names/roles + scripted interaction test for the flow; snapshots stored under `target/ui/` (only approved ones copied to `docs/assets/`) |
| Theme / tokens / fonts | L3 snapshots for affected screens (light + dark where they exist); token contrast check if colors change |
| Hotkeys / tray / hidden-window behavior | L1 mapping logic tests; L4 manual registration/conflict/tray-state smoke |
| Performance-sensitive code (startup, capture, audio, library queries, thumbnails, export) | L5 before/after numbers from `scripts/bench.ps1` for the affected scenario(s) + explanation if not measurable |
| Packaging / installers / sidecars | scripted clean-dir smoke: portable ZIP in a temp dir (`--headless shot`, `record` with lavfi, config path check); silent install → launch → uninstall keeps library; `SHA256SUMS.txt` verified |
| Docs / agent config / CI | link check, `opencode.jsonc` parses, `cargo deny check`, CI dry run on the PR |
| Dependency add/update | ADR entry + owner approval; `cargo deny check` clean; `just audit` reviewed; binary size delta noted |
| Rune revision bump | dedicated PR only (ADR-0005): old/new rev + upstream summary, `just verify`, UI job green, snap/tree stability on two runs |

## 4. Commands and gates

| Command | What it runs |
|---|---|
| `just fmt` / `just fmt-check` | `cargo fmt --all` / `--check` |
| `just check` | `cargo check --all-targets` (default members = library crates only; UI: `cargo check -p rustycorder`) |
| `just clippy` | `cargo clippy --all-targets -- -D warnings` on default members; UI lint via `just clippy-ui` (`cargo clippy -p rustycorder --all-targets -- -D warnings`) |
| `just test` | `cargo nextest run` + `cargo test --doc` (default members, includes L2) |
| `just test-ui` | `cargo nextest run -p rustycorder` (headless UI/demo tests) |
| `just arch` | `scripts/check-arch.ps1` — dependency direction, Rune pin, unsafe policy |
| `just deny` | `cargo deny check` (licenses, bans, sources, advisories) |
| `just audit` | `cargo audit` (manual/scheduled) |
| `just verify` | `fmt-check` + `clippy` + `arch` + `test` + `deny` (fast local gate; UI job is separate because of Rune build time) |
| `just ui` / `just build` | `cargo run -p rustycorder` (debug, Rune devtools/`tooling` on) / `cargo build --release -p rustycorder --no-default-features` (lean release: Rune without devtools, ~20 % smaller exe) |
| `just ui-snap [args]` / `just ui-tree` | debug-only Rune tooling against a demo scene |
| `just bench` | `scripts/bench.ps1` (release build, reference host) |
| `just package` | `scripts/package-windows.ps1 -Version <ver>` → `dist/` (ZIP, installer, SHA256SUMS) |

`just verify` must pass before every report. UI changes additionally require `just test-ui` and fresh
headless evidence. `just bench` and `just package` are required at the cards that name them and before release.
`scripts/bench-ui.ps1` measures the live release window (startup to window/first paint, idle working set /
private bytes / CPU / GPU counters, `Ctrl+1..4` navigation burst) against an isolated profile without touching
the real library; `scripts/bench.ps1` covers the headless engine scenarios. Release builds always use
`--no-default-features` (Rune devtools/`tooling` is a debug/test feature); debug `--scene/--snap/--tree/--script`
remains available.

## 5. UI headless modes (Rune)

- Scenes are synthetic states selected with `--scene <name>` / `RUSTYCORDER_DEMO=1` (never touch the real data
  dir; `--list-scenes` prints them). Suggested seed scenes: `home`, `home-recording`, `home-paused`,
  `home-no-mic`, `library-empty`, `library-mixed`, `library-loading`, `projects`, `project-detail`, `editor`,
  `editor-exporting`, `settings`, `settings-hotkeys`, `region-picker`, `hud`, `import-preview`, `toasts-error`,
  `onboarding`.
- `--snap target/ui/<scene>.png` renders deterministically; `--tree` dumps the accessibility tree (labels,
  roles, focus); `--script file.json` drives pointer/keyboard input (focus a field with `tap`/`focus_key`
  before `type`; use `cmd: true` for Ctrl shortcuts). `--size WxH` / `--scale` test other layouts.
- Prefer `App::headless_runtime` / `Runtime` tests for interactions (no timing flakiness) and keep `--script`
  for evidence runs. Snapshot stability: rendering the same scene twice must produce identical output.
- Accessibility: every interactive control needs `.role()`, `.label()`, focusability and visible focus.
- UI evidence never shows real desktop content: use demo scenes only.

## 6. Manual smoke checklist (real hardware, release gate — human sign-off in PLAN)

Run on the reference host (and once on a clean profile / clean VM for packaging). Record date, build, result.

1. **Fresh portable:** unzip into an empty folder → run → onboarding → tray icon + hotkeys active; no write
   outside the portable folder (`portable.txt` path); `data\` and `library\` created there.
2. **Quick screenshot (full):** `Ctrl+Shift+S` → file appears in library, clipboard has the image, toast shown;
   latency feels instant; monitor at cursor used in multi-monitor setups.
3. **Screenshot region:** `Ctrl+Shift+A` → frozen overlay, dim + size label, Esc cancels, Enter/drag confirms;
   overlay UI is NOT in the saved PNG; test 100 % and 150 % scaling and a monitor with negative coordinates.
4. **Quick record (monitor):** `Ctrl+Shift+R` → countdown → HUD appears and is excluded from the recording;
   window hides (default); pause/resume twice; stop → MP4 plays in Windows Media Player / VLC; audio in sync
   (clap test or spoken count); file listed in library with duration + thumbnail.
5. **Region record:** select a region on a secondary monitor → recording dimensions match the selection.
6. **Mic choices:** record with each mic and with "Sin audio"; device unplug during recording surfaces an
   error or continues gracefully (documented behavior); no mic selected never blocks video.
7. **System audio (M3+):** record system-only, mic-only and both; all audible; levels correct; no drift.
8. **Webcam (M3+):** preview toggles camera only when enabled; PiP appears at chosen corner/size in the MP4;
   absent/busy camera gives a clear message.
9. **Crash recovery:** kill `rustycorder.exe` (Task Manager) mid-recording → no orphan `ffmpeg.exe` remains →
   relaunch → recovered recording toast → file playable.
10. **Library at scale:** 1,000-asset synthetic profile → open/search/scroll feel instant; thumbnails load
    progressively; delete → trash → empty trash.
11. **Projects + bundles (M3+):** create project, move assets, export `.rcproj`, import in a clean profile →
    identical media (sha256) and edits; importing the same file twice dedupes; a hand-crafted bad bundle is
    rejected cleanly.
12. **Editor (M4+):** trim/cut/split, crop, webcam placement, volumes → export → ffprobe + playback confirm
    result; cancel mid-export leaves no `.part`; editor reopens with saved EDL.
13. **Settings + hotkeys:** rebind a hotkey, confirm conflict error when another app owns it, restart restores
    settings; changing library folder keeps assets reachable.
14. **Installed build:** silent install → launch → tray/hotkeys → record → silent uninstall keeps library →
    reinstall finds library again. No console window flashes on launch.
15. **No network:** with the network disconnected everything above still works (updater M6 is the only optional
    network feature and must be off/degraded cleanly).
16. **Clean logs:** `logs\rustycorder.log` contains no screen content, no full paths with user names, no
    secrets/device serials.

## 7. CI (GitHub Actions, `windows-latest`)

- **`ci.yml` → `lint` job:** fmt check, clippy on workspace crates (`-D warnings`), `cargo deny check`,
  `scripts/check-arch.ps1`, docs link check. Fast (no Rune build).
- **`ci.yml` → `test` job:** `cargo nextest run` + doctests on default-member crates; installs pinned FFmpeg
  (cached) for L2 tests; temp dirs only.
- **`ci.yml` → `ui` job:** `cargo nextest run -p rustycorder` + build the binary (Rune build is heavy: cache
  `~/.cargo` and `target`, use the release-thin profile for the release check, keep debug for tests). Runs on
  PRs that touch `apps/desktop`, shared crates, `Cargo.lock` or when no path filter matches at least one job
  (or simply always on `main` + UI paths).
- **`security.yml`:** weekly `cargo deny check advisories` + `cargo audit`.
- **`bench.yml` (optional, `workflow_dispatch`):** headless subset of `scripts/bench.ps1` for trends
  (informational).
- **`release.yml` (M5/M6):** tag → version == `Cargo.toml` → build → package ZIP/installer → `SHA256SUMS.txt`
  → GitHub Release (environment `release` with reviewer; signing added in M6).
- Third-party actions in release/signing workflows pinned by full SHA; `persist-credentials: false`;
  least-privilege `permissions`.

## 8. Rules against flakiness and bad tests

- No `sleep`-based assertions; use bounded polling with deadlines and explicit failure messages.
- No tests depending on wall-clock date/time zones (inject `now_ms`, use UTC).
- No tests reading the network, the real library, real devices or `git` state.
- Snapshot tests must be deterministic: fixed viewport, fixed fonts (bundled), fixed scene data, no animations
  in flight (`--at` / settle frame), run twice in CI when snapshots change.
- A failing test is fixed or the feature is not done — never `#[ignore]`d silently; ignore requires a comment
  with the tracking card id.
- If a card cannot be verified automatically (hardware), it must list the exact manual steps and expected
  observations, and the owner must sign them off in PLAN.md.
