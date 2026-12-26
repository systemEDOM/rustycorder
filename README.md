# Rustycorder

**Local-first screen recorder, screenshot tool and lightweight video editor for Windows.** The fast,
low-resource alternative to OBS Studio + ShareX for everyday capture: one hotkey for a screenshot or a
screen recording (full monitor or region), microphone optional, projects optional, no account, no backend,
no telemetry.

> **Status: alpha 2 (v0.1 in progress).** The recording engine (FFmpeg 9 sidecar, hardware encoders,
> pause/resume segments, WASAPI microphone + system-audio loopback, crash recovery, SQLite library),
> the Rune desktop UI with **region freeze picker, screenshot clipboard copy, projects, editor
> (trim/cut, crop, camera placement, volume, frame preview, export)**, **`.rcproj` bundle export/import**
> and the headless CLI are implemented and tested on Windows 11 — see [`PLAN.md`](PLAN.md) for the board
> + evidence. Tray icon, global hotkeys, recording HUD, per-display OS overlays, webcam recording and
> auto-update (M6) are the remaining milestones.

![Rustycorder home](docs/assets/home.png)
![Rustycorder library](docs/assets/library.png)
![Rustycorder editor](docs/assets/editor-trimmed.png)
![Rustycorder bundle import](docs/assets/import-preview.png)

*(Screenshots are deterministic headless renders of demo scenes with synthetic data.)*

## Features available now (alpha, this build)

- **Quick record** — monitor, full screen, or a region picked in a freeze-frame selector (drag a rectangle
  over the frozen monitor, `Enter` confirms, `Esc` cancels); microphone (`default`/device/no audio) and
  system-audio loopback via WASAPI; hardware encoder ladder (NVENC → AMF → QSV → MF → x264); pause/resume as
  crash-safe MKV segments; finalize to H.264/AAC MP4 (faststart) into the SQLite library; interrupted
  sessions are recovered at startup.
- **Quick screenshots** — full monitor / virtual desktop, or a cropped region; PNG saved to the library and
  copied to the clipboard in one step (`Screenshot saved · copied to clipboard`).
- **Library** — virtualized rows, name search, kind filter, reveal in Explorer, delete to trash, live
  refresh, and **Edit** on recordings to open the editor.
- **Editor (non-destructive EDL)** — timeline with keep intervals (trim start/end, split, remove section,
  reset), undo/redo, frame-at-playhead preview, crop presets, camera overlay corner/size/visible, microphone
  and system volume, output name, export to a new MP4 asset (stream-copy fast path for simple trims;
  filter-graph re-encode for cuts/crop/overlay/volume) with export history in SQLite.
- **Projects & `.rcproj` bundles** — create/delete projects; export a project (or the whole library backup)
  as a `.rcproj` ZIP (`manifest.json` + `data/export.json` + content-addressed media); import with a
  validated preview (New / Already present / Conflicts renamed) and transactional apply.
- **Settings** — recording defaults (fps, quality, encoder preference, cursor, system audio) persisted in
  SQLite.
- **Headless CLI** (`rustycorder --headless …`): `probe`, `record`, `shot`, `library`, `export` — JSON
  output, isolated profiles via `--data-dir`, used by CI, benchmarks and scripts.
- **Still landing (see PLAN.md):** tray icon + global hotkeys + recording HUD, per-display overlay
  picker, webcam recording/PiP, lazy thumbnails, 60 s A/V-sync + 4K/moving-content benchmarks, light
  theme/i18n, release signing and the M6 self-updater.

## Stack

Rust 1.101 (edition 2024) · [Rune](https://github.com/anomalyco/rune) UI (pinned, gated) · FFmpeg 9 sidecar
(never linked) · SQLite via bundled `rusqlite` · Windows 10/11 x64 first.

## Build (development)

```powershell
. .\scripts\dev-env.ps1      # refresh PATH if tools were installed after this shell opened
rustup show                  # 1.101.0 (rustfmt + clippy)
just --list
just verify                  # fmt-check, clippy, architecture check, tests, doctests
cargo run -p rustycorder     # launches the Rune UI (first build is heavy: Rune is large)
```

Development needs Rust 1.101 (MSVC or GNU host toolchain) and, for media/recording features, FFmpeg 9.x and
FFprobe on `PATH` (the app resolves bundled → setting → PATH). Tests use synthetic `lavfi` media and temp
dirs only — they never read your real library.

## Documentation

- [`PLAN.md`](PLAN.md) — phases, task cards, acceptance criteria and verification evidence.
- [`AGENTS.md`](AGENTS.md) — repository rules for contributors and AI agents.
- [`docs/architecture.md`](docs/architecture.md) — crates, threads, recording/audio pipeline, UI boundary.
- [`docs/data-formats.md`](docs/data-formats.md) — SQLite schema, EDL v1, bundles `.rcproj`, import rules.
- [`docs/performance.md`](docs/performance.md) and [`docs/benchmarks.md`](docs/benchmarks.md) — budgets and measurements.
- [`docs/testing.md`](docs/testing.md) — test layers, verification matrix, manual smoke checklist.
- [`docs/security.md`](docs/security.md) — threat model, privacy, supply chain, agent policy.
- [`docs/ux-spec.md`](docs/ux-spec.md) — screens, flows, shortcuts, tokens.
- [`docs/learning.md`](docs/learning.md) — owner's Rust path and glossary (Spanish).
- [`docs/adr/`](docs/adr/) — architecture decision records.
- [`docs/third-party.md`](docs/third-party.md) — bundled third-party binaries and licenses.

## License

Licensed under either of **MIT** ([LICENSE-MIT](LICENSE-MIT)) or **Apache-2.0** ([LICENSE-APACHE](LICENSE-APACHE))
at your option. FFmpeg is distributed as a separate executable under its own license (see
`docs/third-party.md`).
