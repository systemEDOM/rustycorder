---
name: rustycorder-media
description: Rules for the FFmpeg/audio recording pipeline - safe process spawning in a Job Object, argv-only builders, ddagrab capture and encoder ladder, WASAPI PCM named pipes, pause-as-segments, untrusted media handling, and how to test and benchmark media changes.
---

# Rustycorder media pipeline (FFmpeg + WASAPI)

Repo-owned skill. Self-contained. Canonical sources: `docs/architecture.md` §6–§9, `docs/data-formats.md`,
`docs/performance.md`, `docs/security.md` §3, ADR-0003. The gate decisions from M0-S1..S5 override any detail
here once recorded.

## Non-negotiable rules

- **Never a shell.** All spawns use `std::process::Command::new(exe).args([...])`. User data (file names, device
  names, preset names) is never concatenated into an argument string. Library paths are our generated IDs.
- **Every FFmpeg/FFprobe child lives in a Windows Job Object** (`KILL_ON_JOB_CLOSE`) and is spawned with
  `CREATE_NO_WINDOW`. The wrapper (`rustycorder-media`) owns the handle, kills + waits on drop/error paths,
  and exposes the child's exit status. A child outside the job object is a bug.
- **Standard flags:** `-hide_banner -loglevel error -progress pipe:1 -nostats` for recording/export jobs
  (`-nostdin` only for probe/remux/export jobs; recording jobs keep stdin piped so the supervisor can seal the
  segment with `q\n` — never `-nostdin` on a recording). Always add `-flush_packets 1` for recording segments
  (without it a hard-killed FFmpeg leaves a 0-byte MKV). Stderr is drained and captured (bounded).
- **Untrusted/imported media inputs** (anything from a bundle or user-picked file): validated absolute path,
  `-protocol_whitelist file` as an input option, `-nostdin`; never allow `concat:`, `subfile:`, `http:`, `https:`,
  `tcp:`, `rtmp:` etc. in playlists (concat demuxer only on files we generated inside the asset folder).
- **No `unsafe`** in `rustycorder-media` outside the reviewed `src/win/` Job Object module (each block needs
  a `// SAFETY:` comment); the rest of the crate is safe code.
- **FFmpeg resolution** lives in one place: bundled `ffmpeg/` beside the exe → `settings.ffmpeg.path` → `PATH`.
  Version-check and encoder-probe once, cache result in `settings.encoder.cache`. Never silently pick a
  different binary than the resolver returned.

## Recording (ADR-0003)

- Video capture (ADR-0008, S1): **`gfxcapture` is the primary source** and requires FFmpeg major ≥ 9:
  `gfxcapture=monitor_idx=<display_index>:max_framerate=<fps>:capture_cursor=<0|1>[:crop_left=X:crop_top=Y:crop_right=W-(x+w):crop_bottom=H-(y+h)],hwdownload,format=bgra,fps=<fps>,format=yuv420p[v]`
  (`monitor_idx` = 0-based `EnumDisplayMonitors` order; region is monitor-local physical pixels, even dims
  validated in Rust). `ddagrab` is only a legacy fallback builder (adapter-0 outputs only; misses NVIDIA-attached
  monitors on hybrid laptops). Encoder ladder: `h264_nvenc → h264_amf → h264_qsv → h264_mf → libx264`, each
  probed with a ~1 s null encode (5 s timeout); cache keyed by FFmpeg version + GPU. If no hardware encoder
  works, label the session “compatibilidad” in events/UI.
- Output per segment: Matroska (`.mkv`) with H.264 (keyframe interval ~1–2 s) + AAC per audio source (mic,
  system). `+faststart` only on the final MP4 remux, never per segment.
- **Pause/resume = new segment** (seal current FFmpeg, close pipes, start a new process/pipe set on resume).
  Never suspend/resume the process. Stop = concat demuxer `-c copy` + optional audio mix (amix, headroom) +
  `-movflags +faststart` → MP4. Finalize never re-encodes video.
- **Audio** comes from Rust (`rustycorder-capture`): `wasapi` shared mode, mic + default-render loopback;
  converted to 48 kHz stereo f32 (resample only if the device differs); written to per-source named pipes
  (`\\.\pipe\rustycorder-<session>-<src>`, `interprocess`) from a dedicated writer thread with a bounded ring
  buffer; silence injected when loopback yields no packets; stop/abort closes the pipe so FFmpeg sees EOF.
  Device names never reach FFmpeg argv.
- **Progress:** parse `-progress pipe:1` key=value blocks (`frame`, `fps`, `out_time_us`, `drop_frames`,
  `dup_frames`, `speed`, `total_size`, `progress=continue|end`) with tolerant parsers + fixtures; emit
  throttled (≤ 4 Hz) `AppEvent::RecordingProgress`.
- **Journal & reconciler:** write `recording_sessions` before the first frame; update at every segment seal;
  startup reconciler adopts orphan segments (finalize to MP4 or mark recovered/failed). Never delete partial
  recordings silently.

## Building args safely (pure functions, golden-tested)

- Builders in `rustycorder-media::args` take typed inputs (`CapturePlan`, `SegmentSpec`, `ExportJob`) and
  return `Vec<OsString>`/command struct. Every change adds/extends **golden tests** with exact expected argv.
- Pure-function changes (args, parsers, EDL→filter graph) also get a real FFmpeg integration test using
  synthetic `lavfi` fixtures + `ffprobe` assertions: duration (±50–100 ms), stream count, codecs, resolution,
  crop/overlay geometry, volume levels. No committed media blobs — generate inputs in temp dirs.

## Testing the pipeline without hardware

- `LavfiTest` backend: `testsrc2`/`sine` sources through the real supervisor/state machine; used for E2E
  record, pause/concat, finalize, export, reconciler tests and bench fixtures. Deterministic within tolerances;
  never assert exact frame counts.
- Real capture (`ddagrab`, WASAPI mic/loopback, camera) is **manual smoke only** on the reference host
  (`docs/testing.md` §6). Do not open real devices in automated tests or agent sessions.
- Crash test: start a recording, kill the supervisor process (or a test-only injected failure), assert the Job
  Object reaps FFmpeg and segments are recovered on next start.
- Kill/timeout every child in test teardown; tests must not leave `ffmpeg.exe` running.

## Performance (docs/performance.md)

- Budgets are on the **release** build on the reference host, with the UI hidden: 1080p30 HW ≤ 8 % CPU,
  1080p60 HW ≤ 12 %, drops ≤ 0.5 %, A/V drift ≤ 50 ms / 10 min, stop→MP4 ≤ 1.5 s (10 min clip, mic only).
- Before/after numbers from `scripts/bench.ps1` (headless `--headless record … --stats out.jsonl`) are
  required for recording/audio/thumbnail/export changes; include encoder used, fps, drops, CPU %, WS.
- Do not add per-frame copies/allocations in Rust hot paths, extra FFmpeg processes, or synchronous work in
  the supervisor's progress path. Prefer GPU-only chains when S1 proves them; otherwise use the documented
  baseline.

## When unsure

- Check the S1–S3 evidence in `docs/benchmarks.md` and ADR-0003 first; exact flags are part of the tested
  contract. If an environment differs (no GPU, RDP, missing encoder), probe and fall back through the ladder —
  never hard-code one encoder or one GPU vendor.
- If a needed change touches the EDL/render semantics, update `docs/data-formats.md` and add golden + ffprobe
  tests in the same PR. If it changes the recording contract (segment format, pause behavior), write a new ADR
  or amend via superseding ADR — stop and ask the owner first.
