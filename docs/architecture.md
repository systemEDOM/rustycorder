# Architecture — RustyCorder

Status: seed architecture for v0.1. Items marked **[gate]** are confirmed by the M0 spikes; if a gate fails,
record the outcome in the ADR and update this document in the same PR. Decisions live in `docs/adr/`.

## 1. Goals and constraints

- **Local-first, Windows-first.** Single user, single machine, no backend. Everything works offline.
- **Performance is a feature.** Idle light, startup fast, recording adds as little CPU/RAM as possible
  (budgets in `docs/performance.md`). Hardware encoding is the default path when available.
- **One-click capture.** Screenshot or quick recording must never require opening the library or a project.
- **Small, auditable surface.** No async runtime, no plugin system, `unsafe` only inside
  `rustycorder-capture/src/win/`. AI agents own most code, so boundaries are explicit and machine-checked.
- **UI framework is replaceable at the edges.** Rune lives only in `apps/desktop`; all product logic is
  framework-agnostic (GPUI is the documented fallback, ADR-0002).

## 2. System overview

```
                 ┌──────────────────────────── apps/desktop (bin: rustycorder) ──────────────────────────┐
                 │  Rune UI: screens, overlays (region picker, HUD), tray, hotkeys, theme, scenes/demo   │
                 └───────────────▲───────────────────────────────────────────────┬────────────────────────┘
                       AppEvent  │ (bounded queue + Rune Waker)                  │ Commands (plain data)
                                 │                                               ▼
                 ┌──────────────────────────────── rustycorder-app ────────────────────────────────────────┐
                 │  AppService facade · RecordingSupervisor · JobQueue (thumbnails/export/import/export)    │
                 │  settings · paths · headless CLI use cases · waker bridge                                │
                 └───────┬──────────────────────────────┬───────────────────────────────┬─────────────────┘
                         │                              │                               │
             ┌───────────▼───────────┐      ┌───────────▼────────────┐      ┌───────────▼──────────────┐
             │ rustycorder-store     │      │ rustycorder-media      │      │ rustycorder-capture       │
             │ SQLite, migrations,   │      │ ffmpeg/ffprobe locate, │      │ Win32: monitors, DPI,     │
             │ repos, bundles (zip)  │      │ probe, arg builders,   │      │ screenshot, thumbnails,   │
             │ atomic file helpers   │      │ progress parse, JobObj │      │ WASAPI mic + loopback     │
             └───────────┬───────────┘      └───────────┬────────────┘      └───────────┬──────────────┘
                         └──────────────────────────────┼───────────────────────────────┘
                                                        ▼
                                  ┌──────────────────────────────────────┐
                                  │ rustycorder-core (pure domain)       │
                                  │ ids · CapturePlan · RecordingState   │
                                  │ Edl v1 · errors · normalization      │
                                  └──────────────────────────────────────┘
        Leaf (M6): rustycorder-updater → GitHub Releases only (no deps on the crates above)
        External child processes: ffmpeg.exe / ffprobe.exe (sidecar, Job Object, no shell)
```

## 3. Crates and dependency rules

| Crate | Responsibility | May depend on | Never does |
|---|---|---|---|
| `rustycorder-core` | Pure domain: IDs (UUIDv7), time, `CapturePlan`, `RecordingState` machine, `Edl`, validation, errors (`thiserror`) | std, serde, uuid, thiserror | I/O, OS APIs, DB, processes, UI |
| `rustycorder-store` | SQLite (`rusqlite` bundled), migrations, repositories, settings, bundle ZIP read/write, atomic fs helpers | core, rusqlite, rusqlite_migration, zip, sha2, serde, tempfile | spawn processes, UI, capture |
| `rustycorder-media` | FFmpeg/FFprobe: locate + version check, encoder probe, arg builders (record/concat/remux/export/shot), probe JSON, progress parser, Job Object supervision, thumbnails/timeline frames | core, serde, serde_json, windows (Job Object only) | SQLite, UI, capture, file-tree decisions |
| `rustycorder-capture` | Windows platform seam: DPI init, monitor list + DXGI index, virtual-desktop bounds, screenshot (GDI/WGC), microphone + loopback devices and PCM streams, audio resample | core, windows, wasapi, interprocess, rubato, png | FFmpeg args, DB, UI, orchestration |
| `rustycorder-app` | Use cases + orchestration: `AppService`, recording supervisor, audio pipe writers, job queues, reconciler, event queue, paths, settings, headless CLI, view-models | core, store, media, capture | Rune, UI types, direct SQL, direct ffmpeg args construction, `unsafe` |
| `apps/desktop` (bin `rustycorder`) | Rune UI only: window, screens, overlays, theme, fonts/icons, tray, global shortcuts, dialogs, clipboard, demo scenes, headless evidence modes, `--headless` bypass | app (+ updater in M6), rune | SQLite, fs I/O, ffmpeg, capture APIs, domain logic, a second source of truth |
| `rustycorder-updater` (M6) | Self-update core: release check, signature + hash verify, staging, apply-at-startup | ed25519-dalek, sha2, serde, serde_json, thiserror | anything else |

`scripts/check-arch.ps1` parses each crate's `Cargo.toml` and fails on any edge that contradicts this table, on
`rune` outside `apps/desktop`, on a second Rune git rev, and on `unsafe_code = "allow"` outside
`rustycorder-capture` and `rustycorder-media`. `just arch` runs it and is part of `just verify`.

Other workspace rules: `#![forbid(unsafe_code)]` in all crates except `rustycorder-capture` and
`rustycorder-media`, which set `#![deny(unsafe_code)]` and allow `unsafe` only under `src/win/` with `// SAFETY:`
comments (capture: Win32/WASAPI calls; media: the FFmpeg Job Object wrapper). No `async`/Tokio in v1.
`apps/desktop` is excluded from `default-members` so crate gates stay fast; the UI builds with `-p rustycorder`.

## 4. Threading and messaging model

| Thread | Owner | Work |
|---|---|---|
| UI / frame loop (main) | Rune | Render view-models, input, overlays; drain `AppEvent`s once per frame; enqueue commands. No I/O, no locks held across calls, no ffmpeg spawn, no fsync. |
| Store worker | `rustycorder-app` | Owns the single `rusqlite::Connection`. Handles query/command batches; replies with results + events. |
| Recording supervisor | `rustycorder-app` | Drives the recording state machine, spawns/awaits FFmpeg per segment, concats/remuxes on stop, writes asset rows via store, emits throttled progress. |
| Audio capture + pipe writers | `rustycorder-app` + `rustycorder-capture` | WASAPI capture callbacks → ring buffer → resample → named pipe. One writer per audio source (mic, system). |
| Job workers (one slot per class) | `rustycorder-app` | Thumbnails, probe, export renders, bundle export/import, timeline frame previews. Each has its own `mpsc` channel + cancellation flag + waker. Long jobs never share a slot with short ones. |
| Updater worker (M6) | `rustycorder-updater` | Check/download/apply; never on UI or store threads. |
| Rune/renderer internals | Rune | GPU rendering; audio/video playback if used. |

Rules:
- **Channels only** between threads. Bounded sizes: frames/preview capacity 1–2 (latest wins), UI events ≤ 256
  (coalesce/merge by key, drop-oldest only for progress), job queues per class. No unbounded queues.
- **Waker bridge:** workers push a `PendingEvent` (coalesced) into `SharedEvents`, then call Rune's `Waker`.
  The UI's `poll(s, now, tx)` drains into the view-model once per frame. Same pattern as sibling RustyTerm.
- **Coalescing:** `RecordingProgress`, `ExportProgress`, `ThumbnailReady` are "wake-up hints"; the UI re-reads
  the latest snapshot instead of replaying every sample. Progress emitters throttle to ≤ 4 Hz.
- **Cancellation:** sticky `Arc<AtomicBool>` per job class/recording; checked between chunks/segments; cancel
  always joins the worker or relies on Job Object kill (recording) — never leaves an orphan child.
- **Shutdown order:** UI stops accepting commands → supervisor stops recording (finalize or cancel) →
  cancel jobs → drop `Arc<AppService>` (closes store; checkpoint WAL) → exit. The last `Arc` must be dropped
  before any updater-driven exe swap (M6).
- **Headless mode** (`rustycorder --headless …`) runs the same `AppService` without initializing Rune;
  it is how CI and `scripts/bench.ps1` verify the engine and how power users script captures. Headless
  commands never load UI code and exit non-zero with a JSON error line on failure.

## 5. Domain model (`rustycorder-core`)

- **IDs:** UUIDv7 (`Id::new()`), time-ordered, stored as `TEXT`. Paths and FFmpeg temp names derive from IDs,
  never from user-supplied names.
- **Time:** UTC milliseconds (`i64`) for persistence; monotonic QPC/Instant for in-flight measurement.
- **`CapturePlan`** (UI- and OS-agnostic):
  ```text
  CapturePlan {
    video: VideoSource { monitor: MonitorRef { id, dxgi_output, bounds_px, scale },
                         region: Option<RectPx>,         // monitor-local physical pixels
                         fps: 30 | 60, cursor: bool },
    audio: AudioPlan  { mic: Option<DeviceRef>, system: Option<LoopbackRef> },
    camera: Option<CameraPlan { device, size, fps, overlay: OverlayRectNorm }>,
    encoder: EncoderPref { Auto | Nvenc | Amf | Qsv | Mf | X264 },
    quality: QualityPreset { ... },
  }
  ```
  UI logical coordinates are converted to **physical pixels** at the edge; every layer below the UI uses
  physical pixels with monitor-local coordinates where a monitor is known. Virtual-desktop bounds may have
  negative origins.
- **`RecordingState`** (pure state machine; transitions tested exhaustively):
  ```text
  Idle ──Start──▶ Arming ──Armed──▶ Recording ⇄ Paused ──Stop──▶ Stopping ──SegmentsSealed──▶ Finalizing ──▶ Completed | Failed
                    │                   │                                                   (Cancelled from any state before Finalizing)
                    └──Failed───────────┴──Error──▶ Failed
  ```
  `step(state, event) -> Result<(state, Vec<Effect>), TransitionError>`; effects are data (`StartSegment`,
  `SealSegment`, `SpawnConcat`, `Emit`, `WriteJournal`, …) interpreted by the supervisor. Every accepted
  transition emits an `AppEvent`.
- **`Edl` v1** (non-destructive edit list; JSON stored in `edits.edl_json`; schema in `docs/data-formats.md`):
  keep intervals, optional crop rect, optional overlays (webcam placement), per-source volumes, output preset
  name. Normalization is pure and tested; rendering happens only in `rustycorder-media` export builders.

## 6. Recording pipeline (ADR-0003)

**Chosen approach (confirmed by M0-S1, ADR-0008):** an FFmpeg sidecar captures the screen with `gfxcapture`
(Windows Graphics Capture; captures every monitor, including NVIDIA-attached displays on hybrid laptops),
encodes with the hardware encoder ladder and muxes Matroska segments, while Rust owns audio capture (WASAPI
mic + loopback) and feeds 48 kHz stereo f32 PCM through named pipes. FFmpeg never receives user-controlled
device names or arguments. Verified in `docs/benchmarks.md` (M0-S1) and the platform spike
(`spikes/platform_spike/FINDINGS.md`).

### 6.1 Start flow
1. UI sends `Command::StartRecording(CaptureRequest)` (preset + monitor/region + audio/camera choices).
2. `AppService` resolves the plan (`CapturePlan::validate`), checks: not already active, FFmpeg located +
   probed (≥ 9), monitor exists, output folder writable, encoder resolved from the cached probe ladder
   (`h264_nvenc → h264_amf → h264_qsv → h264_mf → libx264`), pushes `RecordingState::Arming`.
3. Supervisor creates a session id, inserts the `recording_sessions` journal row, creates the asset work
   folder, starts audio pipes/threads (WASAPI capture → named pipe per source), spawns FFmpeg **inside a Job
   Object** (`KILL_ON_JOB_CLOSE`) with stdin piped, and transitions to `Recording` when the first segment runs.
4. Working files: `<library>/recordings/<asset-id>/work/seg-0001.mkv` (Matroska, H.264 + AAC, keyframes
   ~1–2 s). Final shareable file: `recordings/<asset-id>/<slug>.mp4` (H.264 + AAC, faststart).

### 6.2 FFmpeg invocation (proven in M0-S1; owned by `rustycorder-media`)
```text
ffmpeg -hide_banner -loglevel error -progress pipe:1 -nostats -y \
  -filter_complex "gfxcapture=monitor_idx=<display_index>:max_framerate=<fps>:capture_cursor=<0|1>[:crop_left=X:crop_top=Y:crop_right=R:crop_bottom=B],hwdownload,format=bgra,fps=<fps>,format=yuv420p[v]" \
  -map "[v]" \
  [-f f32le -ar 48000 -ac 2 -i \\.\pipe\rustycorder-<session>-mic -map <n>:a:0] \
  [-f f32le -ar 48000 -ac 2 -i \\.\pipe\rustycorder-<session>-system -map <n>:a:0] \
  -c:v <h264_nvenc|h264_amf|h264_qsv|h264_mf|libx264> <quality args> -pix_fmt yuv420p -g <fps*2> \
  [-c:a aac -b:a 160k -ac 2] [-an] -flush_packets 1 -f matroska <work>/seg-0001.mkv
```
- `monitor_idx` is `MonitorRef::display_index` (0-based `EnumDisplayMonitors` order). A region is expressed
  with `crop_left=x`, `crop_top=y`, `crop_right=W-(x+w)`, `crop_bottom=H-(y+h)`; even dimensions and bounds are
  validated by `rustycorder-core` before arguments are built (FFmpeg silently clamps out-of-bounds regions and
  AMF rejects odd sizes). CFR requires the `fps=<fps>` filter after `hwdownload` (`avg_frame_rate` 30/1 or 60/1).
- **Recording jobs never pass `-nostdin`:** stdin stays piped so the supervisor seals a segment with `q\n`
  (clean `progress=end`, exit 0). **`-flush_packets 1` is mandatory:** a hard-killed FFmpeg without it leaves a
  0-byte MKV; with it the segment is playable up to the last flushed packet. The Job Object kill-on-close reaps
  the child on app crash; because a killed child can report exit code 0, the supervisor tracks *intended* stops.
- Encoder args, quality presets and container flags are pure `Vec<OsString>` builders with golden tests; no
  string concatenation of user data. All dynamic inputs (pipe names, paths) are generated from ids.
- Probe: each encoder gets a 1 s `lavfi` null encode (timeout 5 s); the working matrix is cached by FFmpeg
  version + GPU. `Auto` walks the ladder; a manual preference starts at that encoder. Quality mapping per
  encoder is validated in S1 (NVENC `p4`/CQ 23–30 with maxrate, AMF `qvbr` 23–30, QSV `global_quality`, MF
  `quality` 70/60/50, x264 `veryfast` CRF 23/26/30).
- `ddagrab` remains only as a legacy argument-builder variant: it only sees DXGI adapter-0 outputs, which
  misses the NVIDIA-attached display on this hybrid laptop. GPU-only chains failed in S1; the tested
  `hwdownload → bgra → fps → yuv420p` chain measured ~3–7 % rough CPU at 1080p30/1440p30 (static desktop,
  short runs). Moving-content, 60 s stability and 4K numbers are M1/M5 bench items.
- `-progress pipe:1` lines are parsed by a chunk-safe parser; the supervisor maps them to throttled
  `AppEvent::RecordingProgress` (≤ 4 Hz).
- Optional webcam (M3): second `cam.mkv` track recorded alongside and overlaid at finalize.

### 6.3 Pause / resume = segments (never suspend the process)
- **Pause:** supervisor writes `q\n` to FFmpeg's stdin and closes it, waits for a clean exit (timeout ~5 s,
  then terminates the Job Object), closes the audio pipe streams/listeners, seals the segment in the journal;
  state → `Paused`. (Verified in S1: `q` yields exit 0 and a finalized MKV with `progress=end`; stdin EOF
  alone does not stop FFmpeg.)
- **Resume:** new audio pipes + new FFmpeg process → `seg-000N.mkv`; state → `Recording`.
- **Stop:** seal current segment → `Stopping` → concat list (`file 'seg-0001.mkv' …`, forward slashes) with
  `-f concat -safe 0 -i list.txt -c copy -movflags +faststart` → optional audio mix (`amix` on audio streams
  only when both mic and system tracks exist) → MP4. Video is always stream-copied at finalize (S1: 0 ms
  duration delta, 124 ms remux).
- **Timing:** each segment restarts timestamps at zero; concat preserves per-segment duration. Pause gaps are
  not recorded (wall-clock jumps are intentional). Segment boundary tolerance ≤ 100 ms.
- **Why not suspend FFmpeg:** wallclock-driven video timestamps plus WASAPI buffers cause drift/gaps. Segments
  also give crash safety.

### 6.4 Crash safety and recovery
- Working files are MKV written with `-flush_packets 1`: playable even after a hard kill mid-write (S1: 4.5 s
  kill → 120 frames playable/remuxable).
- The FFmpeg child lives in a Job Object with `KILL_ON_JOB_CLOSE`: app crash ⇒ encoder dies, no orphan.
- `recording_sessions` journal (session id, asset id, planned paths, status, segments list) is written before
  the first frame and updated at each segment seal. On startup the **reconciler** runs before the UI shows the
  library: sessions left `recording/finalizing` have their existing segments adopted → if at least one valid
  segment exists, finalize into an MP4 (or leave MKV + mark `recovered` if concat fails) and show a
  "Recuperada una grabación interrumpida" toast; otherwise mark failed and clean temp dirs.
- Disk-full and encoder-exit errors flip the state machine to `Failed` with a reason; partial segments are kept
  and reported, never silently deleted.

### 6.5 Screenshots and region picker (one snapshot path)
- **Freeze-first region picker** (ShareX/Game-Bar style): on region request, capture a snapshot of the monitor
  under the cursor (or all monitors for "virtual desktop" mode later), then open Rune overlay window(s) that
  display the frozen image, dim outside the drag rect and show a size label; Enter/mouse-up confirms, Esc
  cancels. Output: `RectPx` in monitor-local physical pixels.
- **Region screenshot** = crop the frozen snapshot itself (screen is frozen at hotkey time, overlay UI can
  never leak into the image). **Region recording** = pass the monitor-local rect to `CapturePlan`, rendered as
  `crop_*` for `gfxcapture`.
- **Full screenshot** = GDI `BitBlt(SRCCOPY|CAPTUREBLT)` + `GetDIBits` of the monitor or virtual desktop
  (spike: 24–32 ms at 1080p, 54–67 ms at 4480×1440), encoded to PNG off the UI thread (`png` crate,
  `Compression::Fast`: 3.7 ms at 1080p), saved to the library, copied to clipboard via Rune's clipboard image
  API, DB row written by the store worker.
- **DPI:** process is PerMonitorV2 aware before any window exists; all geometry in physical pixels;
  monitor-local rect + monitor id are stored (never raw virtual-desktop coordinates alone). Mixed-DPI layouts
  and negative origins are covered by unit tests and the S4/S2-04 manual checks.

## 7. Audio (Rust) and webcam (M3)

- **Audio capture** (`rustycorder-capture`): `wasapi` 0.28 event-driven shared-mode streams. Mic device list +
  default; system audio = WASAPI loopback of the default render device (same `Direction::Capture` pipeline on
  the render endpoint). The stream is initialized directly to 48 kHz stereo f32 (`EventsShared` with
  `autoconvert: true`), so no resampling crate is needed; loopback silence arrives as zero samples and the
  timeout wait must not hang (verified in the platform spike). A supervisor thread opens the device (startup
  handshake returns errors as values), pushes interleaved f32 into the sink, and stops within ~100 ms.
- **Pipes → FFmpeg:** PCM goes to FFmpeg through `\\.\pipe\rustycorder-<session>-<src>` (`interprocess`
  byte-mode send-only pipe; FFmpeg opens it as a client with `-f f32le -ar 48000 -ac 2 -i <pipe>`). Named
  pipes are created before spawning FFmpeg; the writer drains captured samples, short writes loop, dropping the
  stream gives FFmpeg EOF. Peak/RMS meter values are computed in Rust and emitted at ≤ 10 Hz for the UI.
- **Tracks:** working MKV carries one AAC track per source (mic, system). Finalize mixes them into one AAC
  track for the shareable MP4 (amix with headroom), keeping the working file for the editor.
- **Webcam** (`Camera` plan; M3): device list + live preview use Rune's built-in `Camera` (Media Foundation,
  `windows-media`). Recording runs a second aligned capture path (initially a second FFmpeg `dshow` video
  input or Rust/nokhwa pipe — decided by the M3-04 mini-spike) to `cam.mkv`; finalize overlays it on the
  screen recording (`overlay` with position/size from preset; `cam.mkv` aligned by shared start timestamp).
  Camera is off by default, never opened unless toggled, and blocked cleanly when absent/busy.

## 8. Storage and bundles

Summary only — full schema, EDL and bundle format are in `docs/data-formats.md`.

- SQLite (WAL, `synchronous=NORMAL`, `foreign_keys=ON`, `busy_timeout=5000`) in the data dir; one writer
  connection owned by the store worker. Migrations via `rusqlite_migration`, numbered SQL files, `user_version`
  guard refuses a newer schema without touching the file. Library root (media) is user-configurable; DB stores
  relative paths + sha256 + metadata. Thumbnails are a cache under `thumbnails/` regenerated on demand.
- Tables: `projects`, `assets` (`project_id NULL` = quick capture), `edits`, `exports`, `presets`, `settings`,
  `tags`, `asset_tags`, `recording_sessions`. Soft delete via `deleted_at_ms`; files move to `trash/`.
- **Bundles `.rcproj`**: ZIP with `manifest.json`, `data/export.json`, `media/<sha256>.<ext>`, thumbnails.
  Export/import are jobs with preview-then-apply; import validates hashes and paths, remaps conflicting UUIDs,
  dedupes by sha256, never overwrites, and runs in one transaction after files are staged. Backup/restore uses
  the same format plus documented `VACUUM INTO` steps.

## 9. Editor and export pipeline (M4)

Status: alpha 2 implementation (see `PLAN.md` M4 cards for evidence and the deferred items).

- Editor edits the `Edl` only; source files are never rewritten. `open_editor` loads the stored edit (or
  `Edl::default_for(source)`), saves go through `save_edit(asset_id, expected_revision, &edl)` with optimistic
  revision checks (`StoredEdit.revision`), and the UI saves before export and when leaving the editor (an
  idle debounced autosave is not implemented yet).
- **Preview:** one frame at the playhead via `AppService::preview_frame(asset_id, at_ms)` — FFmpeg decodes a
  single `rawvideo` RGBA frame to stdout (`preview_frame_args`, `-ss` before `-i`), clamped to
  `[0, duration_ms - 100]` so the seek never lands past the last frame; the UI wraps it in `Pixels::from_rgba`
  with a 120 ms debounce, one worker job in flight, stale results dropped by playhead match. Filmstrip
  thumbnails/cached frames and cancellable preview jobs are deferred; no decoder runs inside the UI process.
- **Export:** pure `Edl + source + camera path + encoder/quality + audio_tracks -> FFmpeg argv` builder
  (`rustycorder-media::export_args`, `run_export`):
  - *Fast path (`-c copy`):* single keep interval (full, trim start, or trim end) with no crop, no visible
    camera overlay and both volumes at 1.0 → `[-ss in] -i source [-t out-in] -map 0 -c copy -movflags
    +faststart`. Keyframe-accurate (alpha).
  - *General path (one `filter_complex` graph):* per-stream `split` → `trim`/`atrim` + `setpts`/`asetpts` →
    `concat`; optional `crop=trunc(iw*w/2)*2:…`; optional camera `scale` to the normalized rect (relative to
    the output canvas, even dims) + `overlay=x=trunc(W*x):y=trunc(H*y):eof_action=pass`; per audio track
    `volume` (single track uses `volume.mic`; two tracks use `volume.mic` then `volume.system`); hardware
    encoder ladder (`Auto`) + quality args + `-g fps*2`; `-an` when no audio tracks.
  - App `export_edit` renders to `recordings/<new-id>/work/export.part.mp4`, probes it, renames to
    `recordings/<new-id>/<name>.mp4`, inserts the result Recording asset and an `exports` history row
    (`edl_sha256`, preset, FFmpeg version), then emits `LibraryChanged`. Failures remove the temp output and
    empty folders; the source asset is untouched.
  - Alpha limitations: camera overlay starts at camera t=0 and is not re-trimmed per keep interval
    (`eof_action=pass`); export is synchronous in a worker thread (no progress events or cancel yet); a
    failure inserting the `exports` row after the asset insert can leave the new asset row/file in place.
- Golden tests plus native lavfi-fixture exports assert `ffprobe` facts (duration, streams, codecs,
  resolution, crop dims, overlay pixel samples, volume deltas, `-an`) — see `docs/benchmarks.md` alpha 2.

## 10. UI architecture (`apps/desktop`, Rune)

- **Structure:** `main.rs` (boot, `AppSpec`, fonts, app icon, window subsystem attr, `--headless` bypass before
  Rune starts), `theme.rs` ("Navy & Azure" tokens → `Palette::new(cx.system_dark())` Noche/Día +
  always-navy `Palette::sidebar()`), `state.rs` (UI state + view-model), `ui/` (shared primitives,
  sidebar, screens, editor, region picker, import dialog), `bridge.rs`/`jobs.rs` (waker, event drain,
  worker jobs), `editor.rs`/`editor_session.rs`/`editor_flow.rs`, `bundles.rs`, `scenes.rs`/`demo.rs`
  (deterministic demo fixtures for snapshots), `tests.rs` headless UI tests. Brand assets (logo, icons,
  `.ico`, guide, tokens) live in `branding/`; `build.rs` embeds the Windows icon resource into the exe and
  the installer uses `branding/favicon.ico`. Release builds use lean Rune features
  (`default-features = false`, no devtools) via `--no-default-features`; debug/test builds keep the
  `tooling` feature for `--scene`, `--snap`, `--tree`, `--script`.
- **Data flow:** UI reads `AppService` snapshots into view-models on events; commands are plain enums with no
  UI types. Demo mode (`--scene`, `--list-scenes`, `RUSTYCORDER_DEMO=1`, or any Rune tooling flag) uses
  synthetic in-memory state and never touches the real data dir.
- **Windows/overlays:** main window (normal chrome, or custom title bar if S4 shows it pays off); HUD and region
  picker use Rune `App::overlay` / `WindowOptions::overlay` + `set_input` regions, with
  `exclude_from_capture` so our own UI never appears in captures. Tray (`Tray`), global shortcuts via Rune
  `shortcuts`, native file dialogs via `rune` feature `native-file-dialog`, clipboard via `Tx::copy_image` /
  `ClipboardImage`. All validated in M0-S4; fallback for any missing piece is a thin `windows`-based adapter in
  `apps/desktop/src/platform/` (never in lower crates).
- **Verification:** Rune headless tooling (`--snap`, `--tree`, `--script`) in debug builds + `headless_runtime`
  tests for interactions. Release builds omit `tooling` (debug-only flags ignored), but our own `--headless`
  engine CLI exists in all builds for benchmarks and power users.
- **No I/O on the frame loop:** pressing Record only sends a command; ffmpeg spawn, DB writes, thumbnails,
  clipboard file writes happen on workers. A slow handler triggers Rune's debug watchdog — treat that warning
  as a bug.

## 11. Runtime layout, data directories, FFmpeg resolution

- **Data dir:** installed → `%LOCALAPPDATA%\RustyCorder\` (`rustycorder.db`, `thumbnails/`, `logs/`).
  Portable → `<exe_dir>\data\` when `portable.txt` exists beside the exe or a writable `data\` folder is next to
  it (shipped with the portable ZIP). `RUSTYCORDER_DATA_DIR` overrides for tests/dev only.
- **Library root** (media): default `%USERPROFILE%\Videos\RustyCorder\` (`recordings/`, `screenshots/`,
  `trash/`), configurable in Settings, stored in `settings`. Portable default: `<data_dir>\library\`. The DB
  stores library-relative paths; moving the library is a supported job that updates paths transactionally.
- **Sidecars:** `ffmpeg.exe` + `ffprobe.exe` live in `ffmpeg/` next to the exe (portable ZIP + installer).
  Resolution order: bundled `ffmpeg/` → user-configured path in Settings → `PATH`. The chosen binary is version-
  checked (≥ pinned major) and encoder-probed once (cached).
- **Logs:** `logs/rustycorder.log`, rolling, no screen content, no file names beyond generic IDs; paths may be
  logged with the user's home redacted to `~`.

## 12. Updater hook (M6, ADR-0007)

`main()` (non-demo, non-headless) calls `updater::apply_on_startup(exe, version, state_path)` before Rune
initializes; `confirm_healthy` runs after the DB opens and the first window shows. The updater swaps only
`rustycorder.exe` in place beside its sidecars using same-directory renames and trusts only Ed25519-signed
`SHA256SUMS.txt` from `https://github.com/<owner>/rustycorder/releases/download/…`. Never auto-restart while
recording/exporting; never touch library media. Details are in ADR-0007 and the M6 cards.

## 13. Cross-platform seams (not built in v0.1)

`rustycorder-core`, `store`, `media` (arg builders parameterized per backend) and `app` are OS-agnostic.
Windows specifics are isolated in `rustycorder-capture` (+ the ffmpeg args for `ddagrab`) and in the Rune UI's
overlay/shortcut glue. A macOS backend (ScreenCaptureKit + AVFoundation args) or Linux backend (PipeWire portal
+ GStreamer/Pulse) means a new `capture` implementation and a new media arg planner — not a rewrite.

## 14. Gate outcomes (filled during M0)

| Gate | Question | Outcome |
|---|---|---|
| S1 | Capture+encoder matrix (ddagrab vs fallback, encoder ladder, region, hybrid GPU) | _pending_ |
| S2 | Audio pipes + A/V sync < 50 ms | _pending_ |
| S3 | Pause segments + crash recovery | _pending_ |
| S4 | Rune gate G1–G8 (build, DPI, overlays, tray/hotkeys, headless, memory) | _pending_ |
| S5 | FFmpeg build (LGPL vs GPL, `h264_mf`, hash, size) | _pending_ |
