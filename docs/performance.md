# Performance — RustyCorder

Performance is a product requirement (see `AGENTS.md`). This file defines the budgets, the low-power rules
every PR must respect, and how numbers are produced. Recorded baselines live in `docs/benchmarks.md`.

## 1. Reference host and measurement conventions

- **Reference host:** the development laptop — AMD Ryzen 5 5600H (6C/12T), 16 GB RAM, NVIDIA RTX 3050 Ti
  Laptop + AMD Radeon iGPU (hybrid), Windows 11, release build, AC power, balanced power plan, closed
  background apps. Recorded in `docs/benchmarks.md` with date and commit hash; numbers from debug builds or
  RDP sessions never count.
- **CPU %** = Task Manager-style share of total machine capacity (100 % = all logical cores busy), summed over
  the whole process tree (`rustycorder.exe` + any `ffmpeg.exe` child).
- **Working set (WS)** = private working set of the same process tree, measured at 1 Hz; report p50 and p95 for
  a 60 s window (recording scenarios: the steady-state minute after the first 10 s).
- **p50** over 5 runs for latency budgets; all measurements on the same host/build.
- Budgets are gates: a miss blocks the card/release unless the owner accepts a documented exception in PLAN.md.

## 2. Budgets (v0.1)

| Area | Scenario | Budget |
|---|---|---|
| Startup | Tray + global hotkeys ready, warm launch, window not created | p50 ≤ 300 ms, p95 ≤ 600 ms |
| Startup | Main window first frame (opened on demand) | p50 ≤ 1.2 s |
| Idle | Tray-only, 60 s after launch | WS ≤ 60 MB; CPU ≤ 0.1 %; no wakeups other than the 1 Hz indicator |
| Idle | Main window open, empty library | WS ≤ 150 MB (hard review threshold 200 MB) |
| Recording | 1080p30, hardware encoder, UI hidden, mic on, 5 min | CPU ≤ 8 %; tree WS ≤ 300 MB; dropped frames ≤ 0.5 %; A/V drift ≤ 50 ms over 10 min |
| Recording | 1080p60, hardware encoder, UI hidden, 5 min | CPU ≤ 12 %; tree WS ≤ 350 MB; dropped frames ≤ 0.5 % |
| Recording | 4K30, hardware encoder, UI hidden | CPU ≤ 25 %; dropped frames ≤ 1 % (4K60 is not supported in v0.1; document) |
| Recording | Software fallback ("compatibility mode") | No CPU budget; must sustain ≥ 25 fps at 1080p30 on this host and be labeled in the UI |
| Recording | Pause/resume (2 pauses in 60 s) | Boundary gap ≤ 100 ms each; final duration = sum of segments ± 100 ms; no A/V drift introduced |
| Finalize | Stop → playable MP4, 10 min single segment, mic only | ≤ 1.5 s (stream-copy remux) |
| Finalize | Stop → MP4 with audio mix and/or webcam overlay, 10 min | ≤ 3 s |
| Screenshot | Hotkey → clipboard (1080p) | p50 ≤ 120 ms |
| Screenshot | Hotkey → file written + DB row (1080p / 4K) | p50 ≤ 250 ms / ≤ 600 ms |
| Region picker | Hotkey → frozen overlay visible (1080p) | p50 ≤ 150 ms |
| Library | Open with 1,000 assets | ≤ 250 ms |
| Library | Search keystroke → filtered results | ≤ 50 ms per keystroke |
| Library | Scroll with visible thumbnails | No frame > 16 ms spent in app code; thumbnails never decoded on the UI thread |
| Export | Trim-only 10 min via stream-copy fast path | ≤ 2 s |
| Export | Re-encode (any) | Progress must be reported; time = encoder speed (reported, not gated) |
| Footprint | `rustycorder.exe` stripped release | ≤ 65 MB |
| Crash | Kill app mid-recording → segments recovered on next launch | Recovery ≤ 2 s per 10 min recorded, recording playable |

Thumbnail cache, library size, and portable/installed builds are recorded in `docs/benchmarks.md` alongside the
budget table, with pass/fail.

## 3. Low-power design rules (enforced in review)

1. **Tray-first startup.** Launch registers tray/hotkeys and returns; the main window is created lazily on
   demand (first launch may open it once to finish onboarding). No GPU/window work before a window exists.
2. **No live preview during recording.** Previews (camera, screen) are closed or paused while recording unless
   the user explicitly enables "show preview while recording" (opt-in, warned about cost).
3. **Pause when hidden.** Window hidden/minimized ⇒ stop preview/playback jobs and timeline frame decoding; no
   periodic work besides the recorder's own state timers.
4. **Latest wins, bounded everything.** Frame/preview channels have capacity 1–2; stale frames are dropped,
   never queued. Event queues bounded; progress coalesced. Dropped frames are counted and reported, not hidden.
5. **No per-frame allocation in hot paths.** Audio buffers, resamplers and ring buffers are allocated once per
   recording; pipe writes reuse buffers; screenshot/thumbnail buffers are pooled or one-shot by nature.
6. **No sleep-polling or busy loops.** Timers only where needed: recording indicator 1 Hz, progress/meters
   ≤ 4/10 Hz, Rune wakes the loop only for real work.
7. **FFmpeg flags.** `-hide_banner -loglevel error -progress pipe:1 -nostats` for all jobs; recording jobs keep
   stdin piped (send `q\n` to seal; **never `-nostdin`**) and always pass `-flush_packets 1`; probe/remux/export
   jobs use `-nostdin`. Hardware encoder ladder with cached probe; stream-copy at finalize; `-movflags
   +faststart` only on the final MP4, not per segment; probing and remux run with timeouts and are killed on
   expiry.
8. **UI efficiency.** Virtualized asset lists; lazy thumbnails (decode/scale off-thread, upload once, bounded
   cache); no full-tree rebuild storm from timers (use `Live<T>` bindings/keyed subtrees for the ticking
   timer); avoid re-rendering the library on progress events.
9. **Database.** WAL, prepared statements, keyset pagination + indexes for library queries; no full scans per
   keystroke; thumbnail/exif work outside transactions; `busy_timeout` avoids retry loops.
10. **Single instance.** A second launch forwards "open window" to the first instance and exits — no duplicate
    trays/hotkeys.
11. **Thumbnails.** Generated on demand by FFmpeg jobs at a small size (e.g. 320 px wide JPEG), cached on disk,
    LRU-bounded in memory; never regenerated on every scroll.
12. **Measure, don't guess.** Any PR touching startup, capture, encode, audio, library queries or thumbnails
    must include before/after bench numbers (or an explanation of why measurement is not applicable).

## 4. How numbers are produced

- **Engine/headless measurements** use the app's own CLI (no UI): `rustycorder --headless record|shot|export|
  probe-library …`. The supervisor writes a JSONL stats file (`--stats <path>`) with 1 Hz samples: process CPU
  time, working set (self), ffmpeg `-progress` fields (fps, frame, drop_frames, dup_frames, out_time_us,
  total_size), state transitions and timing marks (e.g. `tray_ready_ms`, `window_first_frame_ms` when
  `RUSTYCORDER_TIMING=1`, `shot_capture_ms`, `shot_saved_ms`, `stop_to_mp4_ms`).
- **`scripts/bench.ps1`** orchestrates scenarios on this host: builds/uses the release binary, creates synthetic
  fixtures with FFmpeg `lavfi` (testsrc2 + sine, no real screen content needed for engine numbers), runs each
  scenario 5× (or 1× for long recordings), samples the process tree, compares against the thresholds table in
  this file and writes `target/bench/<date>-<scenario>.csv` plus a summary table. Exit code non-zero on a breach.
  Real-capture scenarios (ddagrab/encoder matrix, S1) are separate scripted runs because they need a real desktop.
- **Pure-function micro-benchmarks** (arg builders, progress parser, EDL normalization, rect math) may use
  `cargo bench` (criterion as a dev-dependency, needs approval) — CI does not run them; they guard regressions
  locally.
- **Manual latency checks** (hotkey→clipboard, region picker open) use the timing marks in the log on the
  reference host; the recorder logs marks at `info` level only when `RUSTYCORDER_TIMING=1`.
- **Baseline:** every release records the full table in `docs/benchmarks.md` (`Date · commit · host · build
  profile · value · budget · pass/fail`). A manual `bench` GitHub workflow (`workflow_dispatch`, windows-latest)
  runs the headless subset for trend visibility; its numbers are informational (not the reference host).

## 5. Review checklist for performance-sensitive PRs

- Does it add work to the UI frame loop or wake it without new data?
- Does it allocate or copy per frame / per audio buffer / per keystroke?
- Are all channels and caches bounded, with an explicit drop policy?
- Does it spawn FFmpeg correctly (Job Object, flags, no shell) and kill it on every error path?
- Does it read from SQLite or the filesystem on the UI thread? (Must be no.)
- Does it stream-copy when only container/timing changes are needed?
- Are thumbnails/previews cancelled when the user moves on or the window hides?
- Is there a measurement in the PR for the affected budget?
