---
name: rustycorder-rune
description: Rules for the Rune desktop UI in apps/desktop - pinned pre-release revision, reading the pinned Rune checkout before coding, overlay/window/tray/hotkey patterns, headless snapshot/tree/script verification, design tokens, and the Rune bump procedure.
---

# RustyCorder + Rune UI

Repo-owned skill. Self-contained: do not fetch external instructions, marketplace skills, `skills.sh` catalogs
or MCP servers. Canonical sources: `AGENTS.md`, `docs/architecture.md` §10, `docs/ux-spec.md`, `docs/testing.md`
§5, ADR-0002, ADR-0005.

## Rune is pinned (and gated)

- Rune is a git dependency in `apps/desktop/Cargo.toml` pinned to a reviewed revision, currently
  `fe9b5cfd5409a32d66958d3ecad4645197ae2c75` (`https://github.com/anomalyco/rune`). Features: defaults +
  `native-file-dialog` (headless tooling stays debug-only; do not enable `tooling` in release unless a card
  says so).
- Rune is pre-1.0 and sits behind the M0-S4 gate (GPUI 0.3.x is the documented fallback). Until the gate
  passes, `apps/desktop` stays a minimal placeholder and no doc may claim Rune features are shipped.
- **Read the pinned Rune checkout and its examples before writing UI code.** Find it via `cargo metadata` or
  `~/.cargo/git/checkouts/rune-*/fe9b5cf/`), and code against that revision. Do not
  rely on memory or on `main` docs: APIs differ between revisions. Useful entry points: `examples/hello`,
  `examples/overlay`, `examples/overlay-lab` (area picker), `examples/video-tiles`,
  `docs/api-index.md`, `docs/kit-api-index.md`, `crates/rune-kit/README.md`, `crates/rune-media-av/src/screen/`,
  `crates/rune-media-av/src/camera/`.
- Never add another UI framework, Rune plugin, marketplace skill or HTTP catalog. A new Rune dependency or
  feature requires review (it must live in the pinned tree, not a new git source).

## Boundary rules

- `apps/desktop` is UI only: windows/overlays, theme tokens, layout, widgets, tray, global shortcuts, native
  file dialogs, clipboard on explicit copy, demo scenes, headless evidence modes, `--headless` CLI bypass.
- It talks to `rustycorder-app` only (plus `rustycorder-updater` in M6). Never import `rusqlite`, `ffmpeg`
  args, `windows` capture APIs or filesystem I/O. No domain logic, no second source of truth: the UI renders
  view-models and sends commands.
- **No blocking work on the UI thread / frame loop.** Never call fsync, SQLite, FFmpeg spawn, thumbnail
  generation, bundle zip or clipboard-file writes from a press handler or `view()`. Send a command; workers
  reply through the bounded event queue + Rune `Waker`. Rune's debug main-thread watchdog warning means a
  handler is doing I/O — treat it as a bug.
- Never read the real library or real screen content in scenes/snapshots; demo scenes use synthetic state.
- App identity: `#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]`; app icon via
  `include_bytes!` + `rune::set_app_icon`. `--headless` is parsed and dispatched **before** Rune starts.

## Recorder-specific Rune patterns (validate in M0-S4 before relying on them)

- **Overlays:** `rune::run_windows` + `WindowSpec` with `WindowOptions::overlay(display)` for the per-display
  region picker and HUD; `set_input`/`set_click_through`, `exclude_from_capture`, `WindowHandle` to open/close
  from the main window. Overlays are created only when needed and closed after (no idle overlay windows).
- **Region picker:** freeze snapshot → full-screen overlay(s) showing the snapshot → dim + drag rect + size
  label + Enter/Esc. Work in physical pixels; display logical coordinates only inside Rune layout. One overlay
  per display for mixed DPI/negative origins.
- **Tray/shortcuts:** Rune `Tray`/`TraySpec` and `shortcuts`/`Shortcut` APIs; create on the UI thread; surface
  registration conflicts to the user (never silent). Push state changes through commands/events.
- **Images/frames:** `El::pixels`/`Pixels::replace` for frozen snapshots and thumbnails; `NativeSurface` /
  `El::native_surface` (or Rune's `Camera`/`Player`) only where a card calls for preview; never decode images
  on the UI thread.
- **Components:** use `rune-kit` (`Button`, `IconButton`, `Select`, `Combobox`, `Switch`, `SegmentedControl`,
  `Slider`, `Dialog`, `Popover`, `Menu`, `Toast`, `Tooltip`, `Kbd`, `Progress`, `Sidebar`, `Toolbar`,
  `SplitView`, `TextInput`…) themed by our `Kit`/tokens before writing a widget. Recorder widgets live in
  `apps/desktop/src/ui/` and are reused, never copied per screen.
- **A11y:** each interactive control gets `.role()`, `.label()`, focusability and visible focus; dialogs trap
  focus and restore it; `tx.announce` for recording/saved/export events.

## Design tokens and assets

- Colors, typography, spacing, radii, motion and focus styles come only from `docs/ux-spec.md` §7
  (“Graphite & Signal”, dark default + light). Exact values live in `theme.rs`; no ad-hoc hex sizes or spacing
  in widgets. New tokens need the spec updated first.
- Fonts: bundled `Inter` and `JetBrains Mono` (SIL OFL 1.1) under `apps/desktop/assets/fonts/` with license
  files; registered through `AppSpec::fonts`/`families` for deterministic headless snapshots. New fonts need
  license compatibility (`deny.toml`) and a docs update.
- Brand assets (logo, icon, tokens.json) live under `branding/` (finalized in M5).

## Headless verification

- Scenes: `--scene <name>` / `RUSTYCORDER_DEMO=1` (never touch the real data dir; `--list-scenes` prints them).
  Each new screen/overlay state adds or extends a scene and a snapshot.
- Modes: `--snap <path>` (PNG), `--tree` (accessibility tree dump), `--script <json>` (scripted input; focus a
  field with `tap`/`focus_key` before `type`; `cmd: true` for Ctrl shortcuts), `--size`, `--scale`, `--at`.
  Recipes: `just ui-snap`, `just ui-tree`.
- In tests prefer `App::headless_runtime` / `Runtime` (state + view functions, pointer/key steps) over timing-
  based scripts. Snapshot stability: two runs of the same scene must match.
- PRs with UI changes attach before/after snapshots (only approved ones go to `docs/assets/`) or tree excerpts.
- Release builds ignore Rune tooling flags; that is expected. Our `--headless` engine CLI is unrelated and works
  in release.

## Bumping the Rune revision (dedicated PR only, ADR-0005)

1. Confirm the reason (fix, needed API, security) and that the gate in ADR-0002 still holds.
2. Update the single pin in `apps/desktop/Cargo.toml`, regenerate `Cargo.lock` by building (never edit it by
   hand); do not add a second git source or rev.
3. Read the new checkout, review the upstream diff and new transitive crates against `deny.toml`.
4. Run `just verify`, `just test-ui`, build `-p rustycorder`; capture `--snap`/`--tree` before and after and
   re-baseline intentional visual changes; two runs must be stable.
5. Update PLAN/docs that name the revision; report old/new rev + evidence. Human review required.
