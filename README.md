# RustyCorder

**Local-first screen recorder, screenshot tool and lightweight video editor for Windows.** The fast,
low-resource alternative to OBS Studio + ShareX for everyday capture: one hotkey for a screenshot or a
screen recording (full monitor or region), microphone optional, projects optional, no account, no backend,
no telemetry.

> **Status: alpha 3 (v0.1 in progress).** The recording engine (FFmpeg 9 sidecar, hardware encoders,
> pause/resume segments, WASAPI microphone + system-audio loopback, crash recovery, SQLite library),
> the Rune desktop UI with **region freeze picker, screenshot clipboard copy, projects, editor
> (trim/cut, crop, camera placement, volume, frame preview, export)**, **`.rcproj` bundle export/import**,
> the **"Navy & Azure" brand identity** (always-navy sidebar with "RustyCorder by OmSoft", OS-following
> Noche/Día light–dark themes, Montserrat typography, original app icon/logo in [`branding/`](branding/))
> and the headless CLI are implemented and tested on Windows 11 — see [`PLAN.md`](PLAN.md) for the board
> + evidence. Tray icon, global hotkeys, recording HUD, per-display OS overlays, webcam recording and
> auto-update (M6) are the remaining milestones.

**Download (Windows x64, `v0.1.0-alpha`):** [first public release](https://github.com/systemEDOM/rustycorder/releases/tag/v0.1.0-alpha) — per-user installer, portable ZIP (FFmpeg 9 bundled) or single exe.

![RustyCorder home (dark)](docs/assets/home.png)
![RustyCorder home (light)](docs/assets/home-light.png)
![RustyCorder library](docs/assets/library.png)
![RustyCorder editor](docs/assets/editor-trimmed.png)
![RustyCorder bundle import](docs/assets/import-preview-light.png)

*(Screenshots are deterministic headless renders of demo scenes with synthetic data.)*

**Promo video (27.85 s, English voiceover + original score):** [`branding/video/rustycorder-promo.mp4`](branding/video/rustycorder-promo.mp4) — 1920×1080 at 60 fps, H.264 + AAC, 7.48 MiB. Film source, asset/voice generators and re-render steps live in [`branding/video/README.md`](branding/video/README.md); it stays under `branding/` only and is never compiled into the app or bundled in the portable ZIP/installer.

[![RustyCorder promo video](branding/video/poster.png)](branding/video/rustycorder-promo.mp4)

## Features available now (alpha, this build)

- **Brand & appearance** — original **"Navy & Azure"** identity (deep-blue, rounded-loop language inspired by
  omsoft.com.mx): the sidebar is always brand navy (`RustyCorder` + small `by OmSoft` beside the wordmark,
  small `omsoft.com.mx` footer link), while the rest of the UI follows the Windows light/dark setting
  ([`Noche`/`Día` palettes](branding/brand-guide.md)); bundled Montserrat + JetBrains Mono; app icon/window
  icon/exe/installer from `branding/`.
- **Small & fast** — release exe **27.5 MiB** (−40 % vs alpha 2) on a lean Rune build (devtools and unused
  codecs/fonts compiled out, `opt-level = "s"`), GPU-first launch, **0 % idle CPU/GPU**, zero supervisor
  wakeups at rest, and no full-frame copy for region crops. On the reference laptop: ≈78 ms to window,
  ≈270 ms to first paint, ≈87 MB working set, ≈62 MB private; measured before/after with
  [`scripts/bench-ui.ps1`](scripts/bench-ui.ps1) (tables in [`docs/benchmarks.md`](docs/benchmarks.md) §Alpha 3).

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
  picker, webcam recording/PiP, lazy thumbnails, 60 s A/V-sync + 4K/moving-content benchmarks, i18n,
  release signing and the M6 self-updater.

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
just build                   # lean release exe: cargo build --release -p rustycorder --no-default-features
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
- [`branding/brand-guide.md`](branding/brand-guide.md) — "Navy & Azure" identity: mark, icon family, palette,
  typography and theme mapping (`branding/tokens.json`, SVGs, PNGs, `.ico`).
- [`branding/video/README.md`](branding/video/README.md) — 27.85 s promo film (English voiceover + original
  score; Bloodshot source, generators and re-render steps).
- [`docs/learning.md`](docs/learning.md) — owner's Rust path and glossary (Spanish).
- [`docs/adr/`](docs/adr/) — architecture decision records.
- [`docs/third-party.md`](docs/third-party.md) — bundled third-party binaries and licenses.

## License

Licensed under either of **MIT** ([LICENSE-MIT](LICENSE-MIT)) or **Apache-2.0** ([LICENSE-APACHE](LICENSE-APACHE))
at your option. FFmpeg is distributed as a separate executable under its own license (see
`docs/third-party.md`).
