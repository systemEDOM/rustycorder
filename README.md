# Rustycorder

**Local-first screen recorder, screenshot tool and lightweight video editor for Windows.** The fast,
low-resource alternative to OBS Studio + ShareX for everyday capture: one hotkey for a screenshot or a
screen recording (full monitor or region), microphone optional, projects optional, no account, no backend,
no telemetry.

> **Status: alpha (v0.1 in progress).** The headless recording engine (core, SQLite library, FFmpeg
> supervisor with pause/resume segments, WASAPI microphone/system audio, GDI screenshots, crash recovery)
> and the first Rune desktop UI are implemented and tested on Windows 11 — see [`PLAN.md`](PLAN.md) for
> the board + evidence. Region capture (freeze picker), recording HUD, tray, global hotkeys, webcam, bundles
> and the editor are the next milestones; auto-update (M6) is post-v0.1.

![Rustycorder home](docs/assets/home.png)
![Rustycorder library](docs/assets/library.png)

*(Screenshots are deterministic headless renders of demo scenes with synthetic data.)*

## Features available now (alpha, this build)

- **Quick record** — picks a monitor (or a physical-pixel region via `--headless record --region`), optional
  microphone (`default`/device/`none`) and system-audio loopback via WASAPI, hardware encoder ladder
  (NVENC → AMF → QSV → MF → x264), pause/resume as crash-safe MKV segments, finalize to H.264/AAC MP4
  (faststart) and insert into the SQLite library; interrupted sessions are recovered at startup.
- **Quick screenshots** — full monitor / virtual desktop (now); region via CLI rect crop; PNG saved to the
  library and listed live. Clipboard copy and hotkeys come with the next UI pass.
- **Library** — virtualized rows, name search, kind filter, reveal in Explorer, delete to trash, live refresh.
- **Projects** — create/delete project containers (assets stay in the library; quick captures need none).
- **Settings** — recording defaults (fps, quality, encoder preference, cursor) persisted in SQLite.
- **Headless CLI** (`rustycorder --headless …`): `probe`, `record`, `shot`, `library` — JSON output, isolated
  profiles via `--data-dir`, used by CI, benchmarks and scripts.
- **Still landing (see PLAN.md):** region freeze picker overlay, recording HUD, tray icon + global hotkeys,
  webcam PiP, project bundles/import-export (`.rcproj`), the non-destructive editor, webcam/system-audio
  mixing UI, light theme/i18n, packaging installers smoke and the M6 updater.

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
