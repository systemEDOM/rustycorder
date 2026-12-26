# ADR-0001 — Baseline: local-first, Windows-first, no async runtime, dual license

- **Status:** Accepted
- **Date:** 2026-12-25
- **Related:** `docs/architecture.md`, ADR-0002, ADR-0003, ADR-0004, ADR-0005

## Context

Rustycorder is a new open-source project: a screen recorder, screenshot tool and lightweight editor for
Windows, built almost entirely by AI coding agents and steered by an owner who is new to Rust. The closest
products are OBS Studio (powerful, heavy, project/scene-oriented) and ShareX (quick capture, Windows-first),
plus Midulive-style simple recorders. The product must feel instant for "just record my screen" or "just grab
a screenshot", stay light on CPU/RAM, work fully offline, and remain easy to review by a non-expert owner.

Key forces:

- **Performance** (low idle footprint, hardware encoding, no streaming overhead) is a headline feature.
- **Agent-maintained codebase:** explicit, shallow boundaries and simple concurrency beat clever abstractions.
- **Single maintainer, Windows-only dev host** (Windows 11, Rust 1.101 GNU host, FFmpeg 9.0.2 installed);
  macOS/Linux are explicitly post-1.0.
- **Local-only product:** no backend, accounts or cloud; persistence is SQLite plus files on disk.

## Decision

1. **Language/platform:** Rust (edition 2024, toolchain pinned to 1.101.0), Windows 10/11 x64 first. The core,
   store, media and app crates stay OS-agnostic so macOS/Linux backends can be added later without a rewrite.
2. **Product shape:** a single desktop binary `rustycorder` with a tray-first, hotkey-driven quick-capture flow
   and an on-demand main window; a library of assets; optional projects; a non-destructive editor; portable ZIP
   and per-user installer distribution.
3. **No backend, no network at runtime:** SQLite + files on disk only. The single exception is the opt-in
   self-updater in M6, which contacts GitHub Releases over HTTPS.
4. **Concurrency model:** threads + channels + bounded queues, explicit pure state machines, blocking I/O on
   worker threads. **No async runtime (no Tokio)** in v1. Revisit only if a future feature cannot be expressed
   cleanly with threads.
5. **FFmpeg is an external sidecar process** (ADR-0003); our code is never linked against libav*.
6. **Safety posture:** `#![forbid(unsafe_code)]` in every crate except `rustycorder-capture/src/win/`
   (documented `unsafe` blocks with `SAFETY` comments); no panics for user errors.
7. **License:** dual **MIT OR Apache-2.0** (compatible with Rune's MIT license). Docs and code in English;
   owner-facing summaries in Spanish.
8. **Distribution:** portable ZIP + per-user Inno Setup installer, no admin rights, no services/drivers
   (ADR-0006).
9. **Scope guardrails:** `PLAN.md` → “Not v1” lists what is explicitly out of scope (multi-track NLE, streaming,
   plugins, cloud, auto-update in v0.1, …).

## Consequences

### Positive
- A very small dependency and runtime surface; fast startup and low memory are achievable.
- Agents get simple, testable building blocks (pure core, worker threads, channels) and a single source of
  truth per concern.
- Cross-platform remains a backend exercise, not a rewrite.

### Negative / costs
- No async ecosystem conveniences; parallel job orchestration must be written explicitly (bounded channels,
  cancellation flags, per-class worker slots).
- Windows-only for v0.1 limits the initial contributor base (accepted).
- FFmpeg sidecar licensing/distribution needs care (ADR-0006).

## Alternatives considered

| Alternative | Why not |
|---|---|
| Tauri/Electron/WebView UI | Adds a web runtime and memory overhead, contradicts the low-resource goal; Rune gives native GPU UI + headless verification (ADR-0002) |
| Tokio everywhere | Extra concepts, runtime and dependencies for a local desktop app; harder for agents and a beginner owner to review |
| Cross-platform first (macOS/Linux) | Capture/audio/camera differ radically per OS; Windows-first delivers value sooner |
| Single binary linking FFmpeg | GPL/LGPL implications and build complexity; sidecar keeps the app MIT/Apache and lets users swap FFmpeg |
| Making projects mandatory (OBS-style) | Contradicts the “one-click quick capture” principle |
