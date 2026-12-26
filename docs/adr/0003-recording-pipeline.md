# ADR-0003 — Recording pipeline: FFmpeg sidecar + Rust WASAPI PCM + pause-as-segments

- **Status:** Accepted with gate — S1 (capture+encoder matrix), S2 (audio sync), S3 (segments/crash) decide the final details. A superseding ADR records the outcome if the default fails.
- **Date:** 2026-12-25
- **Related:** `docs/architecture.md` §6–§7, `docs/performance.md`, `PLAN.md` M0-S1..S3, M1

## Context

We need to record, with minimal CPU/RAM on Windows 10/11:

- a full monitor or a region of it (physical-pixel rect), at 30/60 fps, with the mouse cursor optional;
- a microphone (choose or none); system audio (loopback) in M3; a webcam PiP in M3;
- pause/resume; crash-safe output; and a shareable MP4 in ≤ ~1.5 s after stopping.

Options considered:

1. **Pure-Rust capture + encoder** (`windows-capture` / Rune `ScreenCapture` + `openh264`/`rav1e`/Media Foundation):
   full control but no mature pure-Rust H.264 encoder, large unsafe/platform surface, slow time-to-market.
2. **FFmpeg does everything** (capture + mic + camera via dshow, encode): least Rust code, but FFmpeg has **no
   WASAPI loopback input** in the pinned build (only dshow/gdigrab/lavfi/openal), dshow device names need fragile
   quoting, and we lose Rust-side device enumeration/meters.
3. **Hybrid (chosen):** FFmpeg performs GPU screen capture + encoding + muxing; Rust owns device enumeration
   and all audio (and later camera) capture via WASAPI, feeding raw PCM through named pipes; the app supervises
   FFmpeg as a guarded child process.

Facts verified on the dev host (FFmpeg 9.0.2): `ddagrab` exists with `output_idx`, `framerate`, `video_size`,
`offset_x`, `offset_y`, `draw_mouse`, `output_fmt` (8-bit BGRA/10-bit), `dup_frames`; encoders `h264_nvenc`,
`h264_amf`, `h264_qsv`, `h264_mf`(present in full builds; verify in S5), `libx264`, `aac`, `libopus`; input devices
`dshow`, `gdigrab`, `lavfi` (no WASAPI input). Rune's built-in `ScreenCapture` (WGC) is not used for recording
(it targets Rune's render surfaces, not encoder pipes).

## Decision

1. **FFmpeg sidecar** (pinned 9.x build, ADR-0006) does video capture (`ddagrab` → hardware encoder ladder
   `h264_nvenc → h264_amf → h264_qsv → h264_mf → libx264`; first that passes a 1 s null-encode probe, cached) and
   muxing into Matroska segments. Without a working hardware encoder the ladder falls back to software and the
   UI labels the session “modo compatibilidad”. Exact flags are owned by pure builders in `rustycorder-media`
   and proven in M0-S1.
2. **Rust owns audio** (`rustycorder-capture`): `wasapi` shared-mode capture for mic and loopback, converted to
   48 kHz stereo f32, sent over per-source named pipes (`interprocess`) to FFmpeg as raw PCM inputs. Each source
   is its own AAC track in the working MKV. On finalize, the shareable MP4 gets one mixed AAC track.
3. **One FFmpeg process per segment**, always spawned inside a Windows Job Object (`KILL_ON_JOB_CLOSE`),
   `CREATE_NO_WINDOW`, `-nostdin -hide_banner -loglevel error -progress pipe:1 -nostats`, never through a shell.
   Progress is parsed and throttled (≤ 4 Hz) into `AppEvent::RecordingProgress`.
4. **Pause/resume = segments.** Pause seals the current MKV segment and ends the process; resume starts a new
   segment/process. Stop concatenates segments with the concat demuxer (`-c copy`, same encoder settings) →
   optional audio mix → MP4 with `+faststart`. Never suspend FFmpeg: wallclock timestamps and audio buffers would
   drift. Segment boundaries are tolerated at ≤ 100 ms.
5. **Crash safety:** working files are MKV (playable after a hard kill); the `recording_sessions` journal plus a
   startup reconciler adopts/finalizes orphaned segments; the Job Object guarantees no orphan encoder.
6. **Test seam:** `RecordingBackend` trait with `FfmpegCapture` (real) and `LavfiTest` (FFmpeg `lavfi` synthetic
   source, deterministic, CI-friendly). The supervisor, state machine, builder and reconciler are identical for
   both. Benchmarks use the same headless CLI.
7. **Fallback if M0-S1 shows `ddagrab` is unreliable** on the reference hybrid-GPU host (or for window capture
   later): a `RustCapturePipe` backend captures frames with `windows-capture` 2.0.1 (WGC/DXGI) and pipes
   `rawvideo` BGRA into FFmpeg with the same encoder ladder. Same supervisor, same state machine, different
   producer. 4K60 over a CPU pipe is explicitly out of scope.
8. **Webcam (M3, separate mini-spike):** device list + preview via Rune `Camera`; recording as a second aligned
   input (FFmpeg dshow or Rust capture → pipe) to `cam.mkv`, overlaid at finalize (`overlay` filter with
   normalized position/size from the EDL/preset).
9. **Not in v0.1:** in-process encoders, native D3D11/Media Foundation pipeline, hardware-frame zero-copy
   mapping beyond what S1 proves for `ddagrab` (GPU-only chains are preferred when they work).

## Consequences

### Positive
- Hardware encoding and GPU capture without writing unsafe capture/encode code; low CPU and small Rust surface.
- FFmpeg's full filter graph gives pause/concat/remux/editor export from the same tool.
- Device handling, meters, loopback and sync live in testable Rust; audio failures are ours to fix cleanly.
- CI can test recording E2E without hardware via `LavfiTest`.

### Negative / costs
- External FFmpeg binary to pin, ship and license (ADR-0006); startup cost of spawning it (~50–150 ms).
- Two moving parts (FFmpeg child + Rust audio pipes) need careful A/V sync (S2) and failure handling.
- Raw PCM through named pipes is cheap; raw video through pipes is only a fallback.
- Encoder behavior varies by GPU/driver/RDP session — the probe ladder and clear UI labels are mandatory.

## Gate criteria (M0-S1..S3)

- **S1:** on the reference host, ddagrab → encoder writes a stable 60 s 1080p30 and 1080p60 file (and 4K30) at
  the chosen encoder with CPU/drop numbers recorded; region offsets produce exact dimensions; DXGI output index
  mapping for monitors is proven; a working`hwdownload`/GPU-only chain is documented.
- **S2:** 60 s mic + loopback through pipes → MKV with A/V offset < 50 ms; idle loopback handled; device loss
  behavior documented.
- **S3:** 2 pauses in 30 s → concat MP4 duration within ±100 ms of the sum; kill-mid-recording leaves playable
  segments and the reconciler recovers; Job Object leaves no orphan.
