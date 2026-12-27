# Changelog

All notable changes to RustyCorder are documented in this file. The format follows
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/) and this project adheres to
[Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

### Added

- Repository seed: workspace, domain model (`rustycorder-core`), architecture and product docs, agent
  policies and skills.
- `rustycorder-store`: SQLite schema 0001, migrations, repositories, atomic file write.
- `rustycorder-media`: FFmpeg/FFprobe locator (≥ 9), encoder probe ladder, pure argv builders
  (`gfxcapture`/`ddagrab`/`lavfi`, concat, finalize, probe), progress/probe parsers, Job Object guarded
  children, finalize orchestration.
- `rustycorder-capture`: DXGI/EnumDisplayMonitors monitor list, GDI screenshots + PNG, WASAPI microphone
  and system-audio loopback capture, local time.
- `rustycorder-app`: recording supervisor (segments, pause/resume, stop→MP4 faststart, journal, startup
  reconciler, cancel), audio pipes, typed settings, library/project service, headless CLI (`probe`,
  `record`, `shot`, `library`), event queue with waker.
- `apps/desktop`: Rune UI alpha — Home/Quick capture with recording panel, Library (search/filter/reveal/
  delete), Projects, Settings, toasts, demo scenes, 15 headless tests, deterministic snapshots.
- Packaging: portable ZIP + per-user Inno Setup installer with bundled FFmpeg 9, SHA-256 manifest and
  third-party notices; `scripts/bench.ps1`; CI/security workflows; ADR-0008 (gfxcapture) and ADR-0009
  (Job Object unsafe exception in media).
- **Alpha 2:** `.rcproj` bundle export/import (store `bundle` module: project + library scope, validated
  preview, transactional apply, zip-slip/bomb/entry guards; Projects UI preview dialog + project export +
  backup export); non-destructive editor (EDL `open_editor`/`save_edit` with optimistic revisions,
  `preview_frame`, `export_args`/`export_edit` with stream-copy fast path and filter-graph re-encode for
  cuts/crop/camera overlay/volume, `exports` history, CLI `export`); Rune Editor screen (timeline with
  keep segments, trim/split/remove/reset, undo/redo, crop/camera/audio inspector, frame preview, export
  busy/success strip); in-window freeze region picker for region screenshots and region recording;
  screenshot clipboard copy; system-audio toggle (Home + Settings); exports repository.
- **Alpha 3:** "Navy & Azure" brand identity (`branding/` kit: original capture-loop mark, navy-squircle
  app icon PNG/ICO, lockups, brand guide, tokens, generator); always-navy sidebar with the mark,
  `RustyCorder by OmSoft` and a small `omsoft.com.mx` footer link; OS-following Noche/Día content themes
  (`Palette::new(cx.system_dark())`); Montserrat 400–700 replaces Inter, JetBrains Mono trimmed to 500/700;
  `set_app_icon` window/taskbar icon + `build.rs` `.rsrc` exe icon + installer `SetupIconFile`; lean Rune
  feature set with `tooling`/devtools only in debug/test builds (`--no-default-features` release); release
  `opt-level = "s"`; GPU-first boot (`CpuFirst::Off`, no `cpu-boot`); supervisor blocks on `recv()` when
  idle (20 wakeups/s → 0) and recording ticks stop cloning snapshots; zero-copy region crop from borrowed
  RGBA; `scripts/bench-ui.ps1` benchmark harness; exe **46.05 → 27.49 MiB (−40.3 %)**; `dist/` rebuilt
  (27.5 MiB exe, 182.4 MiB ZIP, 125.0 MiB installer).
- **Promo video:** `branding/video/rustycorder-promo.mp4` — 27.85 s, 1920×1080@60, English voiceover
  (`en-US-GuyNeural`) + original 112 BPM score with a driving rhythm section, mixed/mastered in Bloodshot
  (`MixGraph`) at −14 LUFS / −1.8 dBTP; poster, README, film source, generators and voice WAVs under
  `branding/video/`; not compiled or bundled.
- **RustyCorder rename + first public release:** visible brand `Rustycorder` → **`RustyCorder`** (UI,
  brand kit/wordmarks, snapshots, docs, promo video v3; technical ids, repo slug, exe and artifact
  filenames stay lowercase); sidebar `RustyTerm family` line removed (footer keeps `omsoft.com.mx`); rail
  232 → 240 pt; default data/library dirs renamed to `%LOCALAPPDATA%\RustyCorder` / `Videos\RustyCorder`;
  `LICENSE-MIT` copyright → `RustyCorder contributors`; repo published at
  `github.com/systemEDOM/rustycorder`; first pre-release `v0.1.0-alpha` with rebuilt installer/ZIP/exe
  and `SHA256SUMS.txt`.

[Unreleased]: https://github.com/systemEDOM/rustycorder/commits/main
