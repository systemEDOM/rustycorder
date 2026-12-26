# PLAN — Rustycorder v0.1 (MVP)

> Operational source of truth. One task = one small PR. Only mark `[x]` with verification evidence (command + result).
> Status: `[ ]` todo · `[~]` in progress · `[x]` done · `[!]` blocked · `[-]` dropped
> Keep **one card in progress** at a time. If a card grows past ~2 h of agent work or ~400 changed lines, split it.

## Current state
- **Target:** v0.1.0 — "capture that feels instant": quick screenshot + quick screen recording (monitor or region, mic optional, pause/resume), project-less library, projects, webcam PiP, system audio, simple editor (trim/cut, crop, webcam placement, volume), portable ZIP + per-user installer.
- **Stack:** Rust 1.101 (edition 2024) · crates `rustycorder-{core,store,media,capture,app}` + `apps/desktop` (bin `rustycorder`, Rune UI) · Rune pinned `fe9b5cfd5409a32d66958d3ecad4645197ae2c75` (gated) · FFmpeg 9.x sidecar · SQLite via `rusqlite` (bundled).
- **Dev host:** Windows 11, Ryzen 5 5600H (6c/12t), 16 GB RAM, RTX 3050 Ti + Radeon iGPU, Rust 1.101 GNU host, FFmpeg 9.0.2 (`ddagrab`, `h264_nvenc`, `h264_qsv`, `h264_amf`, `libx264`, `aac`, `libopus`). Reference machine for `docs/benchmarks.md`.
- **Now:** M0 + M1 engine complete; **M2 alpha UI** implemented (Home/Quick capture, Library, Projects, Settings, toasts, 15 headless tests, deterministic snaps) and **v0.1.0 packaging** (portable ZIP + per-user Inno installer) smoke-tested; **136 tests green** (+4 manual hardware tests passed).
- **Next:** M2-04 freeze region picker, M2-08 tray + global hotkeys + recording HUD, clipboard copy, lazy thumbnails; then M3 (webcam PiP, system-audio mixing UI, `.rcproj` bundles) → M4 editor → M5 release hygiene (signing, README) → M6 updater.

## Definition of Done (every card)
1. Code + tests for the change type (`docs/testing.md` verification matrix).
2. Evidence recorded in this file: `Evidence: <command> → <result>` (test counts, ffprobe facts, snapshot path, bench numbers).
3. Docs updated in the same PR if behavior, schema, format, command or UX changed; new decision → new ADR.
4. `just verify` green (fmt, clippy `-D warnings`, nextest, doctests, deny, arch).
5. Report ends with **“Para ti (Rust)”** — 3–6 Spanish lines: what changed, how to try it, one concept to learn.

## Not v1 (say NO; revisit only via a new plan)
- Multi-track NLE timelines, keyframes, transitions, titles/effects/stickers library; live streaming; virtual camera; cloud sync/sharing/upload destinations.
- Plugin system, scripting, multi-window workspace layouts, themes/marketplace.
- Mobile/web, Linux/macOS native backends before Phase 6 (architecture must not block them).
- Real-time video playback/scrubbing inside the editor (filmstrip + frame preview first; Rune `Player` playback is a measured stretch only).
- In-process/pure-Rust encoders and native D3D11 encoders (revisit only if FFmpeg sidecar fails a gate).
- OCR, scrolling capture, annotation editor, GIF export, keystroke overlay, mouse-click effects.
- Auto-update in v0.1 (M6, design frozen in ADR-0007).
- Capturing exclusive-fullscreen/anti-cheat games or DRM/protected content; document as unsupported.
- Importing arbitrary third-party media into the library (only our own recordings/screenshots and our bundles).
- Tokio/async runtime; `unsafe` outside `rustycorder-capture/src/win/` and `rustycorder-media/src/win/` (Job Object only, ADR-0009).

---

## M0 — Foundations, tooling and de-risking spikes

- [x] **M0-01 Repo + workspace scaffold** — git repo on `main`; `.gitignore`; `rust-toolchain.toml` (1.101.0 + clippy/rustfmt); `rustfmt.toml`; `.cargo/config.toml`; workspace `Cargo.toml` (resolver 3, edition 2024, rust-version 1.101, MIT OR Apache-2.0, `default-members` = 5 library crates, `apps/desktop` excluded, workspace lints `unsafe_code = "forbid"`, release thin-LTO/cg16/strip/abort); crates `rustycorder-{core,store,media,capture,app}` + `apps/desktop`; `justfile`; `scripts/{dev-env,verify,check-arch}.ps1` (check-arch: dependency allowlists, Rune pin, unsafe only in `capture/src/win` + `media/src/win`).
  - **Evidence:** `just arch` → `check-arch: OK (6 manifests checked)`; `just verify` green; `Cargo.lock` committed (seeded from sibling RustyTerm so Rune + shared crates keep resolved versions).
- [x] **M0-02 Seed docs, policy and agent guardrails** — README, AGENTS.md, PLAN.md, `docs/{architecture,data-formats,ux-spec,performance,testing,security,learning,third-party}.md`, `docs/adr/0001..0009`, licenses, CHANGELOG/CONTRIBUTING/SECURITY/CODE_OF_CONDUCT, `deny.toml` (allowlist incl. OFL-1.1 + 0BSD; allow-git only `https://github.com/anomalyco/rune`), `.opencode/opencode.jsonc` (42 permission rules; skill allowlist = 3 repo skills + harness) + `.opencode/skills/rustycorder-{qa,rune,media}/SKILL.md`, `.github/` (PR template, issue templates, dependabot, CI).
  - **Evidence:** `cargo deny check` → `advisories ok, bans ok, licenses ok, sources ok`; `cargo audit` → no vulnerabilities (161 deps); `opencode.jsonc` parses; skills in config match `.opencode/skills`.
- [~] **M0-03 CI baseline** — `.github/workflows/ci.yml` (lint / test / ui jobs), `security.yml` (weekly cargo-deny + cargo-audit) and `dependabot.yml` written; `release.yml` + signing pending (M5/M6); not yet run on GitHub (no remote yet). Local equivalents of every CI step are green (`just verify`, `cargo deny check`, `cargo audit`).

### Spikes (time-boxed; throwaway code under `spikes/`, excluded from the workspace; findings → `docs/benchmarks.md` + ADR decision records)

- [x] **M0-S1 Capture + encoder matrix** — Evidence: `docs/benchmarks.md` (matrix + gfxcapture follow-up), `spikes/s1_ffmpeg/` (scripts + README), ADR-0008.
  - Probe: `h264_nvenc` OK 340 ms · `h264_amf` OK 363 ms · `h264_qsv` FAIL (MFX -9) · `h264_mf` OK 159 ms · `libx264` OK 98 ms.
  - `ddagrab` only reaches adapter-0 outputs (1920×1080 AMD iGPU works; the NVIDIA-attached 2560×1440 display is invisible). **`gfxcapture` captures both monitors**, region via `crop_*` gives exact 640×360, CFR via `fps=<fps>` after `hwdownload` (30/1 and 60/1). Rough CPU (static desktop, incl. startup): 1080p30 2.6–7.0 %; 1440p30 3.6 %; 1440p30 region 0.7 %; 1440p60 8.0 %.
  - Crash safety: hard kill without `-flush_packets 1` → 0-byte MKV; with it → 120 frames playable. stdin `q` → exit 0, `progress=end`. Concat 3×3.000 s → 9.000 s, remux 124 ms, `ftyp/moov/free/mdat` (faststart).
- [~] **M0-S2 Audio pipeline + sync** — WASAPI mic + loopback (48 kHz stereo f32 via `EventsShared{autoconvert:true}`), loopback idle delivers zeroed packets without hanging, `interprocess` named pipe → FFmpeg AAC verified in the platform spike (2.021 s MKV, 768 000 PCM bytes); supervisor E2E with synthetic AAC passes. **Pending:** real mic/loopback A/V sync measurement (< 50 ms / 10 min) in the manual smoke; 44.1 kHz endpoint untested (autoconvert assumed).
- [x] **M0-S3 Pause-as-segments + crash safety** — Evidence: `cargo test -p rustycorder-app --test e2e_record` → 3 segments with 2 pauses → playable MP4 (h264 640×360 + aac, faststart `moov < mdat`, duration & probe facts, journal session completed with 3 segments); reconciler test recovers two orphan segments into `Recovered test.mp4` and marks a segment-less session failed; media native test + platform spike prove Job Object kill-on-close reaps FFmpeg (no orphan PIDs). Manual app-kill smoke still pending (M2-09).
- [~] **M0-S4 Rune gate (go/no-go)** — **Proceed with Rune** (first pass): pinned Rune builds on this host in 3m43s reusing sibling artifacts (`CARGO_TARGET_DIR=rustyterm\target`), native window opens (`MainWindowTitle='Rustycorder'`), `--snap` deterministic (identical SHA-256 on re-run), `--tree` + `--script` + `headless_runtime` tests work. G1 build PASS (local GNU; MSVC CI pending); G2 partial (window/fonts; mixed-DPI manual pending); G3 text input manual pending; G4/G5 overlays/tray/hotkeys APIs located in the pinned checkout (`App::overlay`/`OverlaySpec`, `Tray`, `shortcuts`), exercised in the next UI pass (M2-04/M2-08); G6 PASS; G7 licenses pass via `cargo deny`; G8 no runtime network.
- [x] **M0-S5 FFmpeg distribution** — Evidence: `docs/third-party.md`, `scripts/package-windows.ps1`, ADR-0006/0008. Decision: v0.1 bundles the validated `ffmpeg 9.0.2-full_build-www.gyan.dev` (GPLv3 build incl. `libx264` fallback + hardware ladder) unmodified under `ffmpeg\`; resolution bundled → `ffmpeg.path` setting → PATH; runtime requires major ≥ 9; packaging records bundled binary version + SHA-256 (`dist\ffmpeg-info.txt`) and ships `licenses/FFMPEG-NOTICE.txt`; LGPL build users can point the setting to their own FFmpeg.

---

## M1 — Recording engine (headless, UI-agnostic)

- [x] **M1-01 Core domain** (`rustycorder-core`) — UUIDv7 ids, `now_ms`/`LocalStamp`, `Rect`/`MonitorRef` (display_index + dxgi adapter/output + physical bounds), `CapturePlan` with validate + `clamp_even_region`, `RecordingState` machine (`step` exhaustive table, 22 accepted transitions), `Edl` v1 with normalization + strict serde (`deny_unknown_fields`), `AssetKind`, thiserror errors.
  - **Evidence:** `cargo test -p rustycorder-core` → 10 domain tests passed (incl. full transition matrix valid+invalid, EDL round-trip/clamp/reject table); clippy clean; zero I/O deps.
- [x] **M1-02 Store** (`rustycorder-store`) — `Db::open`/`open_in_memory` with WAL (file), `synchronous=NORMAL`, `foreign_keys=ON`, `busy_timeout=5000`, `user_version` guard (`SchemaTooNew` untouched); migration `0001_init.sql` verbatim from docs; repositories for projects, assets (filters/search escaping/pagination), edits (optimistic revision), settings, sessions; `atomic_write`; DB checkpoint on drop.
  - **Evidence:** `cargo test -p rustycorder-store` → 29 passed (11 unit + 18 integration incl. WAL pragmas, SchemaTooNew, project soft-delete returning assets to quick captures, search `% _ \` escaping, revision conflicts, session lifecycle, atomic write).
- [x] **M1-03 Capture primitives** (`rustycorder-capture`, unsafe only in `src/win/`) — PerMonitorV2 DPI, monitors via `EnumDisplayMonitors` joined with DXGI `(adapter, output)` by device name, GDI screenshot (BitBlt + GetDIBits → RGBA), PNG encode (`Compression::Fast`), WASAPI mic + loopback (`EventsShared` autoconvert 48 kHz stereo f32, bounded buffers, stop handshake), `local_now`.
  - **Evidence:** `cargo test -p rustycorder-capture` → 7 passed (+3 ignored manual). `cargo test -p rustycorder-capture -- --ignored --test-threads=1` → 3 passed (monitors table: 0 `\\.\DISPLAY1` 1920×1080 primary, 1 `\\.\DISPLAY3` 2560×1440; GDI capture 1080p 23–117 ms, virtual 4480×1440 335 ms debug; mic 48 000 frames/s, loopback 33 280 frames/0.69 s idle zeros, `NoSuchDevice` on bad id).
- [x] **M1-04 Media core** (`rustycorder-media`) — FFmpeg/FFprobe locator (bundled → override → PATH, major ≥ 9), `parse_ffmpeg_version`; `Encoder` ladder + quality args + `probe_all`/`resolve_encoder`; pure `Vec<OsString>` builders `segment_args` (GfxCapture/Ddagrab/Lavfi incl. paced `realtime` test source + audio pipes), `concat_list_file`, `finalize_args` (amix for 2+ audio streams), `probe_args`; `ProgressParser` + `ProgressState`; ffprobe JSON parser/runner; `GuardedChild`/`spawn_guarded`/`run_capture` in Job Object (unsafe only in `src/win/`, ADR-0009); `finalize_recording`; `-flush_packets 1`, stdin `q` stop, `-nostdin` only non-recording jobs.
  - **Evidence:** `cargo test -p rustycorder-media` → 45 passed, 1 ignored (3 unit + 21 golden argv + 11 parser + 10 native incl. probe_all nvenc/amf/mf/x264, Lavfi 1021 ms h264+aac, concat 3000 ms faststart, amix 1024 ms, kill/drop reaped). Manual: `--ignored` gfxcapture smoke → 1833 ms 1920×1080 h264 30/1 OK.
- [~] **M1-05 Audio capture + pipes** — `rustycorder-capture` WASAPI sources + app `audio_pipe` (`AudioPipe::start/pipe_path/wait_connected(_or)/stop`, nonblocking accept with condvar stop, f32le streaming inside the WASAPI sink, handshake errors as values). **Pending:** real microphone → pipe → AAC end-to-end manual smoke (needs CLI/UI); level meters deferred to M3 UI. Unit tests: pipe paths + f32/logic pieces; E2E synthetic audio via Lavfi sine passes.
- [~] **M1-06 Recording supervisor** (`rustycorder-app`) — supervisor thread + state machine + segments/pause/resume/stop/finalize/probe/asset row/journal/reconciler/cancel; `AppService` facade + `EventQueue` with coalescing + waker callback + `Drop` shutdown; headless `--headless` CLI (probe/record/shot/library) implemented in app crate. **Evidence:** `cargo test -p rustycorder-app --test e2e_record` → 4 passed (3-segment+2-pause recording → MP4 h264/aac faststart + DB row + journal completed; cancel discards; reconciler recovers 2 segments + marks broken session failed; CLI lavfi record + library + probe). `cargo test -p rustycorder-app` → unit/integration: 11 lib + 9 app_units + 6 library + 4 e2e. **Pending:** real `gfxcapture` + mic smoke via the `--headless` binary once `apps/desktop` routes it (in progress).
- [~] **M1-07 Headless screenshot CLI** — `cmd_shot` implemented (`--monitor N | --all | --rect x,y,w,h`, `--out`), `save_screenshot` (PNG + atomic write + sha256 + asset row + `ScreenshotSaved`/`LibraryChanged`), naming with collision suffixes, unit tests. **Pending:** run on this host through the binary (in progress with M2 UI wiring); clipboard copy is deferred to the UI flow.

---

## M2 — MVP UX on Rune → v0.1.0-alpha (in progress)

- [~] **M2-01 Rune shell** (`apps/desktop`) — `AppSpec` boot (1120×720, min 900×600), release `windows_subsystem="windows"`, bundled fonts Inter + JetBrains Mono (assets/fonts + OFL), dark "Graphite & Signal" tokens (`Color::srgb_u8`), sidebar (Home/Library/Projects/Settings + status chip), `--headless` bypass before Rune starts, demo mode + 8 scenes (never touches real data), Ctrl+1..4 navigation. **Deferred:** tray / hide-on-close, app icon, single instance.
  - **Evidence:** `cargo test -p rustycorder` → 15 passed; snaps `target/ui/{home,home-recording,home-paused,home-failed,library,library-empty,projects,settings}.png` (`home.png` 159,474 B, identical SHA-256 on two separate runs); `--tree target/ui/home.json` 78 KB with `button` roles/labels; live smoke with `RUSTYCORDER_DATA_DIR=target/ui-smoke-data` → `MainWindowTitle='Rustycorder'`, opens and closes cleanly, no writes outside the isolated dir; approved demo snaps copied to `docs/assets/`.
- [x] **M2-02 App bridge + toasts** — `EventQueue::set_waker` (UI installs Rune's waker; invoked without holding queue locks), per-frame `try_drain`, worker jobs on one shared mpsc + waker, coalesced `StateChanged`/`RecordingProgress`, settings-save coalescing, asset reload debounce, 4 s toasts (`wake_after(500 ms)` while visible, max 4), errors mapped to toast copy.
  - **Evidence:** `cargo test -p rustycorder` 15 headless (incl. `toasts_expire_after_four_seconds`, `demo_recording_flow`) + `cargo test -p rustycorder-app --test app_units` (waker called on every push, bounded queue coalescing) pass.
- [~] **M2-03 Home / Quick capture** — active cards Record screen (`record-primary`) + Take screenshot (`screenshot-primary`); monitor picker (`pick-monitor`), mic picker (`pick-mic`: Default / No audio / devices), fps 30/60, quality, quick options persist to `record.defaults`; recording panel (`rec-card`): state, mono timer, encoder/fps/size stats, Pause/Resume/Stop/Cancel, failed card with cause, last-saved strip. **Deferred:** region buttons, countdown, HUD overlay, tray, hide-window-during-recording (window stays visible in alpha so Stop is reachable), global shortcuts.
  - **Evidence:** demo tests `demo_recording_flow`, `demo_recording_cancel_discards_without_an_asset`, `recording_scenes_render_panel_timer_and_stats`, `failed_state_shows_error`, `quick_options_cycle_and_update_state`; live headless smokes: real monitor 0 + default mic for 6 s → 1920×1080 h264 ≈30 fps + AAC 48 kHz stereo, duration 6054 ms; lavfi, region, system-audio runs recorded in `docs/benchmarks.md` §M2 smoke.
- [ ] **M2-04 Freeze-region picker** — overlay per display showing the frozen snapshot, drag rect, dim, Enter/Esc; returns monitor-local physical px for region record/screenshot/editor crop. **Pending** next UI pass (Rune overlay APIs located in M0-S4 cheat-sheet; CLI `--region` recording already works).
- [~] **M2-05 Screenshot flow** — worker thread GDI capture → PNG → atomic write → library row → `ScreenshotSaved`/`LibraryChanged` events → toast; CLI/menu `shot` (`--monitor`, `--all`, `--rect`, `--out`). **Deferred:** clipboard copy (Rune `copy_image`), hotkeys, region screenshot (needs M2-04), annotation.
  - **Evidence:** `--headless shot --monitor 0` → 1920×1080 PNG 407,683 B (capture 168.7 ms in debug; release example 23.4 ms GDI + 3.5 ms PNG), library lists the assets; unit tests for PNG encode + naming collisions; demo test `demo_screenshot_adds_asset`.
- [~] **M2-06 Library** — virtualized rows (`virtual_rows`), name search, kind segmented filter, Refresh, Reveal in Explorer (worker thread), Delete → soft-delete + files moved to `trash/` (worker), empty + no-match states. **Deferred:** thumbnails (lazy FFmpeg-generated), date grouping, rename, export video, open/edit, move-to-project, 1,000-asset perf check.
  - **Evidence:** snaps `library.png` / `library-empty.png`; tests `library_filter_and_empty_state`, `library_search_filters_by_name`, `demo_delete_asset_moves_to_trash`; trash move verified by test; 1,000-asset bench pending.
- [~] **M2-07 Settings** — recording defaults (fps 30/60, quality, encoder preference auto/nvenc/amf/qsv/mf/x264, cursor switch) persisted via worker jobs; shows library root, active encoder, version/license/privacy note. **Deferred:** library folder picker, audio/hotkeys/countdown sections, light theme, storage tools, updates (M6).
  - **Evidence:** `settings.png`; test `settings_toggles_update_state`; `RecordDefaults` save/load + clamp tests in app; live save path in `bridge.rs` (worker + coalescing).
- [ ] **M2-08 Hotkeys + tray + notifications** — global shortcuts (defaults Ctrl+Shift+R/P/S/A; conflicts surfaced), tray menu with live state, balloons. Rune APIs located (`Tray`, `shortcuts`) — **pending** next UI pass.
- [~] **M2-09 Reliability polish** — startup reconciler + Success/Warning toasts (unit + E2E), cancel removes the asset folder and marks the journal failed, clean shutdown (stop/finalize + close channel), `-flush_packets 1` + Job Object. **Deferred:** own-window capture exclusion (needs overlays), log file writer, UI kill-test, disk-full copy.
  - **Evidence:** `reconcile_recovers_interrupted_session_and_marks_broken_one_failed`, `cancel_discards_partial_recording`, media/capture kill/drop tests, real smoke outputs.
- [~] **M2-10 MVP verification → `v0.1.0-alpha`** — automated gates green (136 tests + 4 ignored hardware tests passed locally); manual smokes done for real screenshot, real record monitor 0 + mic, region record, system-audio loopback, portable/installer smoke (see evidence log). Full checklist still pending (clipboard, mixed-DPI/2nd monitor, 60 s A/V sync, 1,000-asset, UI kill-test) → **not tagged**.

---

## M3 — Projects, webcam, system audio, bundles

- [ ] **M3-01 Projects** — project CRUD (name, description, created/updated), sidebar list, project view (assets + default preset + export/import bundle), move asset to/from project; quick captures stay `project_id NULL` under “Capturas rápidas”.
  - **Done when:** store + UI tests; snapshots; deleting a project never deletes media (asks / moves assets to quick captures).
- [ ] **M3-02 Recording presets** — named presets (fps, quality, encoder preference, mic/system audio, webcam on/off + corner/size, countdown); builtin defaults (1080p30, 1080p60, 4K30); used by quick record and projects.
  - **Done when:** presets round-trip in DB; quick record uses selected preset; snapshot.
- [ ] **M3-03 Webcam preview + device list** — Rune `Camera` (Media Foundation, default feature `windows-media`) for device list + live preview in capture screen; explicit off by default; privacy indicator; graceful permission/absence errors.
  - **Done when:** preview works on this host with a real or absent camera; error snapshot when none; no camera opened unless toggled.
- [ ] **M3-04 Webcam in recordings** — record webcam as a second aligned asset (`cam` track) and burn PiP into the recording via FFmpeg `overlay` during finalize (position/size from preset, corner presets), or keep separate for editor (M4) when "editar después" is chosen; measure CPU.
  - **Done when:** recording with webcam on this host produces playable MP4 with PiP at chosen corner; ffprobe facts + CPU delta recorded; job-object/crash behavior verified.
- [ ] **M3-05 System audio (loopback)** — WASAPI loopback capture as second PCM pipe → second audio track in working MKV; finalize mixes mic + system (amix, headroom) into one AAC track for the shareable MP4; toggle + levels in capture screen; idle-silence handling.
  - **Done when:** 60 s test tone + mic fixture: both audible in export, A/V drift < 50 ms, system-only and mic-only paths pass; loopback silence when nothing plays doesn't stall or bloat output.
- [ ] **M3-06 Bundles `.rcproj` (export/import)** — ZIP: `manifest.json`, `data/export.json`, `media/<sha256>.<ext>`, `thumbnails/…`; export project or library scope as background job (progress, cancel); import wizard: pick file → validate → preview (X new, Y already present, Z conflicts) → apply in one transaction; ID remap for collisions, dedupe by sha256, never overwrite; hard zip-slip/bomb/entry-count/ratio guards; tests with crafted malicious archives.
  - **Done when:** round-trip on a clean temp profile reproduces project/assets/edits byte-identically (media sha256 equal); malicious-archive test suite passes; format documented in `docs/data-formats.md`.
- [ ] **M3-07 Library backup/restore** — export full library bundle; restore into empty profile; document manual restore steps (`VACUUM INTO` snapshot + media folder) for power users.
  - **Done when:** backup → wipe temp profile → restore test passes; README/docs updated.

---

## M4 — Editor v1 (non-destructive EDL)

- [ ] **M4-01 Editor model + store** — open asset → `Edl` (default = full keep, webcam overlay from preset, volumes 1.0); edits row autosave (debounced, revision-checked); undo/redo stack in app layer; EDL normalization rules (merge/sort/clamp keeps, reject empty).
  - **Done when:** unit tests for every EDL validation/normalization rule; autosave/reload round-trip; stale-revision update rejected safely.
- [ ] **M4-02 Timeline UI** — filmstrip (FFmpeg thumbnails, cached), trim handles, split at playhead, delete range, undo/redo, zoom, keyboard shortcuts; playhead scrubbing with frame preview (debounced job, cancellable).
  - **Done when:** scripted UI tests for trim/split/delete/undo; snapshot; preview frame appears ≤ 300 ms after scrub idle (cached) on this host.
- [ ] **M4-03 Export pipeline (EDL → FFmpeg)** — pure arg builder + filter graph (trim/atrim/concat/crop/overlay/volume/amix); stream-copy fast path when EDL only trims leading/trailing on a single clip (verify container compatibility; fall back to re-encode otherwise); export job queue (progress, cancel, errors), output MP4 faststart → library asset + `exports` row.
  - **Done when:** golden arg tests; synthetic fixture export → ffprobe assertions (duration ±50 ms, streams, resolution, crop dims, overlay rect sample, volume); trim-only fast path proven stream-copy via ffprobe/bitstream check.
- [ ] **M4-04 Editor screen wiring** — timeline + preview + inspector (crop, webcam placement/visibility, volumes, output preset) + Export dialog (name, preset, destination) + progress/cancel + result actions (open, folder, copy path); editor entry from library item and after stopping a recording (optional "Editar").
  - **Done when:** headless E2E: open clipped asset → trim → export → new asset listed; manual smoke on a real recording; snapshots.
- [ ] **M4-05 Editor polish** — unsaved-change guard, export queue drawer, "Exporting…" tray progress, CPU-friendly preview throttling, error messages for unsupported EDL combinations.
  - **Done when:** error snapshots; queue persisted across screen changes; no preview jobs while hidden.

---

## M5 — Packaging, performance pass, release v0.1.0

- [x] **M5-01 Portable ZIP + per-user installer** — `scripts/package-windows.ps1` (now `-TargetDir`/`CARGO_TARGET_DIR` aware, bundles verified FFmpeg 9 + LICENSE/notice, records `dist\ffmpeg-info.txt`, writes `SHA256SUMS.txt`), `installers/windows/rustycorder.iss` (`PrivilegesRequired=lowest`, `{localappdata}\Programs\Rustycorder`, Start Menu, optional desktop icon, never touches user data). `.rcproj` association and tray link come with M3/M2-08.
  - **Evidence (2026-12-26):** `dist\rustycorder-0.1.0-windows-x64.exe` 44.8 MB, `-windows-x64.zip` 190.3 MB, `-windows-x64-setup.exe` 130.6 MB (ISCC 128.953 s) + `SHA256SUMS.txt`; portable ZIP extracted to clean folder: probe uses bundled `ffmpeg\`, shot → `data\library\screenshots` (83.3 ms total), lavfi record h264+aac OK, real profile absent before/after; silent install exit 0 → bundled ffmpeg resolved by `probe`, shot 87.5 ms, GUI alive/title `Rustycorder`/CloseMainWindow exit 0, silent uninstall exit 0 → program/Start Menu/registry removed, isolated data kept; details in `docs/benchmarks.md` §M1/M2 smokes.
- [ ] **M5-02 Data dirs + portable mode** — `AppPaths::discover()`: installed → `%LOCALAPPDATA%\Rustycorder` (db, cache, logs) + library root (default `%USERPROFILE%\Videos\Rustycorder`, user-configurable); portable (marker `portable.txt` or `data/` beside exe, writable check) → `<exe_dir>\data\` with library inside; `RUSTYCORDER_DATA_DIR` override for tests/agents only.
  - **Done when:** unit tests on temp dirs; portable run from a USB-like folder creates everything beside the exe; installed run never writes into Program Files.
- [ ] **M5-03 Performance pass + baseline** — run `just bench` on this host (release build, AC power), fix regressions, record final budgets table in `docs/benchmarks.md` with machine/date/build hash; check binary sizes, cold/warm startup, idle RSS/CPU, record CPU/drops, screenshot latency, stop→finalize, library queries; add a nightly/manual `bench` workflow (workflow_dispatch).
  - **Done when:** every budget in `docs/performance.md` has measured value + pass/fail or documented exception approved by owner.
- [ ] **M5-04 UX polish, accessibility, Spanish strings** — onboarding/first-run (choose library folder, hotkeys tour), empty states, focus/kbd navigation, roles/labels/a11y tree for all interactive controls, lightweight EN/ES strings (settings toggle, default system), consistent copy.
  - **Done when:** `--tree` shows named roles for main flows; keyboard-only run-through of record/screenshot/edit; ES snapshot set.
- [ ] **M5-05 Release hygiene + v0.1.0** — README (hero, features, screenshots from demo scenes, install, portable, shortcuts, build from source), CHANGELOG 0.1.0, third-party notices, SECURITY/CONTRIBUTING final; clean-profile smoke of both artifacts; human tags `v0.1.0` and publishes GitHub Release (assets + `SHA256SUMS.txt` + build provenance attestation).
  - **Done when:** release artifacts downloadable and pass smoke; release notes list known limitations.

---

## M6 — Post-v1: self-updater (design frozen in ADR-0007)

> Port the proven `rustyterm-updater` design from sibling RustyTerm (read its `crates/rustyterm-updater/README.md` and ADR-0010 before coding; reuse its tests/state-machine approach, do not blindly copy product strings).
- [ ] **M6-01 `rustycorder-updater` leaf crate** — GitHub Releases latest check (24 h throttle, persisted `updater-state.json`), strict semver `Version`, assets `rustycorder-<ver>-windows-x64.exe` + `SHA256SUMS.txt` + `SHA256SUMS.txt.sig` (64 raw Ed25519 bytes over exact checksum bytes), new product keypair embedded in `verify.rs`, URLs restricted to `https://github.com/<owner>/rustycorder/releases/download/`, system `curl.exe` behind `HttpTransport` (tests use fake transport), SHA-256 constant-time verify, `ensure_writable`, `stage_update`, `apply_staged` (same-dir rename, retries, rollback, failed-version guard), `apply_on_startup`, `confirm_healthy`, `restart_into`. `#![forbid(unsafe_code)]`; only `ed25519-dalek`, `serde`, `serde_json`, `sha2`, `thiserror`.
  - **Done when:** updater test suite (fake transport + fake exe) covers tamper, rollback, failed-version retry, stale cleanup, throttle, URL/asset rejection.
- [ ] **M6-02 Release signing + publish wiring** — `scripts/sign-release.mjs`, release workflow environment `release` + `UPDATE_SIGNING_KEY` secret (human-managed), publish raw exe payload + signed checksums + notes; release checklist includes updater smoke on a real previous version.
  - **Done when:** two consecutive versions can update end-to-end on a clean VM/host (manual evidence).
- [ ] **M6-03 Updater in the app** — startup `apply_on_startup` before Rune; `confirm_healthy` after DB opens + first window shows; Settings → Updates section (version, status, Check, Download, Restart now, notes, toggles); worker thread + waker; never auto-restart (block while recording, exporting or with open modal; confirm dialog); read-only install → manual download.
  - **Done when:** UI tests with fake transport; `--tree`/snaps; recording-in-progress restart blocked test.
- [ ] **M6-04 (stretch) FFmpeg sidecar updates** — optional second verified file in staging (`ffmpeg.exe.new` + hash in meta) or reinstall-only policy; ADR-0007 amendment before coding.
  - **Done when:** decided; implemented only if ADR accepted.

## M7 — Later roadmap (unplanned; needs a new plan)
Window recording (WGC via `windows-capture`/Rune) · live preview before recording · optional in-app playback via Rune `Player` · screenshot annotation/blur · scrolling capture · GPU export pipeline (full hardware frames end-to-end) · keystroke/mouse overlay · `--region` capture across monitors · per-app audio capture (Win 11 process loopback) · macOS (ScreenCaptureKit) and Linux (PipeWire/portal) backends · CLI packaging (`winget`, Scoop) · signing (SignPath/Azure) to remove SmartScreen warnings.

## Decision log
| ADR | Topic | Status |
|---|---|---|
| 0001 | Baseline: local-first, Windows-first, Rust 2024, no async, dual license | Accepted |
| 0002 | UI: Rune pinned + gate, GPUI 0.3.x fallback | Accepted with gate (result → M0-S4) |
| 0003 | Recording pipeline: FFmpeg sidecar + WASAPI PCM pipes + segments + encoder ladder | Accepted with gate (result → M0-S1..S3) |
| 0004 | Storage: SQLite (rusqlite bundled) + files on disk + EDL JSON + `.rcproj` bundles | Accepted |
| 0005 | Supply chain, Rune pinning and agent tooling policy | Accepted |
| 0006 | Packaging/distribution + FFmpeg build choice | Accepted with gate (result → M0-S5) |
| 0007 | Self-updater (post-v1, port of rustyterm-updater) | Proposed (M6) |
| 0008 | M0-S1 outcome: `gfxcapture` primary capture source, FFmpeg ≥ 9, stdin `q` + `-flush_packets 1` | Accepted |
| 0009 | Minimal `unsafe` Job Object wrapper allowed in `rustycorder-media/src/win/` | Accepted |

## Delivery log (2026-12-25/26)

- **Engine (M0/M1)**: `rustycorder-{core,store,media,capture,app}` implemented and tested; 121 non-UI tests.
- **UI (M2 alpha)**: Rune app (Home/Quick capture, Library, Projects, Settings, toasts, jobs bridge, demo scenes); 15 headless tests; deterministic snaps copied to `docs/assets/`; live window + installed GUI smoke pass.
- **Packaging (M5-01)**: `dist/` v0.1.0 artifacts (44.8 MB exe, 190.3 MB portable ZIP, 130.6 MB per-user installer) smoke-tested in clean directories; full numbers in `docs/benchmarks.md` §M1/M2.
- **Bugs found and fixed by the smokes**: concat list entries must be absolute (relative `--data-dir` broke finalize); `--seconds` now counts from actual `Recording` start; the journal records the final Stop-sealed segment before completing; cancel removes the whole asset folder.
- **Environment notes**: a 2nd 2560×1440 display was present during M0-S1/early capture tests but not attached later; a locked desktop stalls WGC (`gfxcapture`) even with raw FFmpeg (app seals with timeout → Failed, GDI shots still work); the release build on this 16 GB laptop took extremely long (cargo reported ~9 h incl. machine suspend) — schedule release builds in CI/off-hours.
- **Not yet done**: M0-S2 60 s A/V-sync measurement; M0-S4 G4/G5 in-app (overlays/tray); M2-04 freeze region picker, M2-08 tray/hotkeys/HUD, clipboard copy, lazy thumbnails; M3 webcam PiP, system-audio mixing UI, `.rcproj` bundles; M4 editor; M5 signing/release workflow; M6 updater (ADR-0007).
