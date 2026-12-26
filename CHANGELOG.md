# Changelog

All notable changes to Rustycorder are documented in this file. The format follows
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

[Unreleased]: https://github.com/systemEDOM/rustycorder/commits/main
