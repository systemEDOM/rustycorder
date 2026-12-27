# ADR-0002 — UI stack: Rune pinned (gated), GPUI 0.3.x as fallback

- **Status:** Accepted with gate — pending the M0-S4 spike on the Windows dev host. Not final until the gate result is recorded in `PLAN.md`.
- **Date:** 2026-12-25
- **Related:** `docs/architecture.md` §10, `docs/ux-spec.md`, ADR-0005, `PLAN.md` M0-S4

## Context

RustyCorder needs a native Windows UI that can:

- render a fast, custom-designed app (own tokens, bundled fonts, dark default + light theme) at 60/120 Hz;
- show many thumbnails (library grid), images (frozen screen snapshots) and live/static video-ish surfaces
  (camera preview, frame-at-playhead) without jank;
- open **special windows**: a transparent/borderless full-screen **region picker** on a monitor (possibly across
  monitors with mixed DPI and negative origins), a small **always-on-top recording HUD**, and optionally a
  countdown; and **exclude those windows from capture** so they never appear in screenshots/recordings;
- integrate with Windows desktop features: **tray icon**, **global hotkeys**, native file dialogs, clipboard
  images, single instance, notifications;
- expose accessibility (UI Automation) and support real text input (IME included);
- be verifiable by agents: headless screenshots (PNG), accessibility tree dumps, scripted input and headless
  tests, deterministic across runs;
- keep a small, auditable dependency tree under a license compatible with MIT OR Apache-2.0.

The owner prefers **Rune** (`github.com/anomalyco/rune`), the native GPU-rendered Rust UI framework used by
OpenCode (Rune) desktop. It is pre-release: consumed as a git dependency pinned to a full commit SHA of `dev`
(`fe9b5cfd5409a32d66958d3ecad4645197ae2c75`, the same revision already validated on this machine by sibling
project RustyTerm). Its API and feature set change between revisions; it does not accept pull requests.
**GPUI 0.3.x** (Zed's GPU UI toolkit, crates.io, Apache-2.0) is the explicit fallback; it is more mature but
less complete for this app's OS surface (no first-party overlays/click-through/capture-exclusion, tray, global
hotkeys or screen capture; those would come from the `windows` crate).

## Decision

1. **Rune is the intended UI framework for `apps/desktop`, pinned to the revision above, conditional on the
   M0-S4 gate.**
2. **All product logic is UI-framework-free.** `rustycorder-app` and below never depend on Rune or any UI
   type; `apps/desktop` is the only crate allowed to depend on `rune`. Swapping frameworks rewrites
   `apps/desktop` only.
3. **Gate M0-S4 (time-boxed spike on this Windows host):** Rune is adopted only if all of the following hold:

   | # | Gate criterion |
   |---|---|
   | G1 | Builds with Rust 1.101 on the project toolchain (GNU host locally, MSVC in CI) and the pinned rev resolves reproducibly from the committed `Cargo.lock` |
   | G2 | Native window with crisp bundled fonts at 100 %, 125 %, 150 % DPI; dark + light tokens |
   | G3 | Text input works: typing, selection, clipboard, IME/dead keys, focus traversal; keyboard shortcuts (Ctrl+…) work |
   | G4 | **Overlays:** per-display overlay window(s) with a frozen full-screen snapshot can host the region picker (drag rect, dim, Enter/Esc, physical-pixel output) across a multi-monitor mixed-DPI layout including a negative-origin monitor; HUD-style always-on-top overlay with clickable input regions works; own windows can be excluded from capture (`exclude_from_capture` / `WDA_EXCLUDEFROMCAPTURE`) |
   | G5 | **Desktop shell:** tray icon with state-dependent menu works; global shortcuts register, fire into the Rune loop and report conflicts; native file dialogs, clipboard image copy and single-instance handoff work |
   | G6 | **Media surfaces:** an RGBA image buffer (frozen snapshot) and a local JPEG/PNG (thumbnail) render correctly; a `NativeSurface`/`Pixels` path for camera preview and frame-at-playhead is usable (or a documented fallback exists) |
   | G7 | **Headless verification:** `--snap` (PNG), `--tree` (accessibility tree) and `--script` (scripted input) work on our scenes; a `headless_runtime` test drives an interaction; output is stable across two runs |
   | G8 | License MIT is compatible; `cargo-deny` passes on the Rune dependency tree; no network at runtime; idle memory/startup stay within `docs/performance.md` budgets (or a documented exception) |

4. **If any criterion fails, or the spike exceeds its box without a clear pass, the UI is implemented on
   GPUI 0.3.x + `windows`-crate integrations instead**, under the same gates; `docs/architecture.md` §10 and
   `PLAN.md` M2 cards are updated, and a superseding ADR records the fallback. No app-layer rewrite is needed
   (point 2).
5. **Rune usage rules** (also in `.opencode/skills/rustycorder-rune`): read the pinned checkout and its
   examples before coding (APIs differ from `main`); use `rune-kit` components before building new ones; keep
   tokens in `theme.rs`; enable only reviewed Rune features (`native-file-dialog` at minimum, `windows-media`
   is default); debug builds may use Rune tooling — release builds do not (our own `--headless` engine CLI is
   independent of Rune). Bumps happen only in dedicated PRs per ADR-0005.

## Consequences

### Positive
- The preferred stack is used where it fits, with explicit testable adoption criteria for a pre-1.0 dependency.
- Rune already ships the recorder's OS surface (overlays, tray, global shortcuts, WGC screen capture, camera,
  WASAPI, native surfaces, file dialogs) and agent-friendly headless tooling — exactly what a GPU framework
  without them (GPUI) would force us to rebuild with `windows` FFI.
- The fallback is bounded: only `apps/desktop` changes.

### Negative / costs
- Rune is young (~2 months at the pin) and changes quickly: upgrades can break `apps/desktop` and need a
  reviewed bump; 547+ open issues; recent security/UB audit wave in FFI code.
- Rune is a large git dependency: long clean builds, memory-hungry debug builds (16 GB dev host — tune
  profiles, never `cargo clean` casually). No PRs upstream: bugs are worked around, not patched in place.
- If GPUI is chosen instead, the team must build overlay/tray/hotkey/capture glue with the `windows` crate and
  loses Rune's headless CLI tooling (tests would rely on GPUI's `TestAppContext`/gpui-kit tests).

## Alternatives considered

| Alternative | Why not chosen |
|---|---|
| Rune without a gate | Commits the product to a dev revision without proving overlays/tray/hotkeys/headless on Windows |
| GPUI 0.3.x directly | Viable and more mature, but weaker OS surface for this app and no CLI snapshot/tree tooling; kept as the explicit fallback |
| egui / Tauri / Electron | egui weaker for custom high-polish UI; Tauri/Electron add a web runtime and memory overhead — against the low-resource goal |
| Win32 + Direct2D hand-written UI | Too much platform work and not portable later |

## Gate outcome record

To be filled in `PLAN.md` M0-S4: pass with Rune, or fall back to GPUI 0.3.x, with evidence commands and date.
If the gate fails, this ADR is superseded by a new ADR rather than edited.
