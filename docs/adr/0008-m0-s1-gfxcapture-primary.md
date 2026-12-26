# ADR-0008 — M0-S1 outcome: `gfxcapture` primary capture source, FFmpeg 9 required

- **Status:** Accepted (records the S1 gate outcome and refines ADR-0003 §1/§7)
- **Date:** 2026-12-25
- **Related:** ADR-0003, `docs/benchmarks.md` §M0-S1, `docs/architecture.md` §6, `PLAN.md` M0-S1
- **Does not edit ADR-0003**: this ADR supersedes only the capture-source details below.

## Context

ADR-0003 chose the FFmpeg sidecar with `ddagrab` as the default candidate, gated by the M0-S1 spike. S1 ran on
the reference host (Windows 11, Ryzen 5 5600H, RTX 3050 Ti + Radeon iGPU, FFmpeg 9.0.2 full build) with the
results recorded in `docs/benchmarks.md`.

Key findings:

1. `ddagrab` only enumerates the outputs of DXGI adapter 0. The primary 1920x1080 display (AMD iGPU) works; the
   secondary 2560x1440 display attached to the NVIDIA GPU fails with "Failed to enumerate DXGI output".
2. FFmpeg 9's `gfxcapture` filter (Windows Graphics Capture) captures **both** monitors, supports `monitor_idx`,
   `capture_cursor`, `display_border` (default false) and region via `crop_left/top/right/bottom`; with
   `hwdownload,format=bgra,fps=<fps>,format=yuv420p` it produces exact-size, CFR output that hardware encoders
   accept at 3-8 % rough CPU (static desktop, includes startup).
3. GPU-only chains (`ddagrab`→AMF, CUDA derived devices, `scale_d3d11`) failed in the timebox; the
   `hwdownload → format=bgra → fps → format=yuv420p` path is the documented supported chain on this host.
4. Crash safety: a hard-killed FFmpeg recording leaves a **0-byte** MKV unless `-flush_packets 1` is passed;
   with it, the file is playable/remuxable up to the last flushed frame. Clean stop works by writing `q\n` to
   stdin (so recording jobs must **not** pass `-nostdin`); stdin EOF alone does not stop FFmpeg.
5. Encoder ladder on this host: `h264_nvenc` (340 ms probe) → `h264_amf` (363 ms) → `h264_qsv` (fails) →
   `h264_mf` (159 ms) → `libx264` (98 ms). Odd region dimensions break AMF (error 29); out-of-bounds regions
   are silently clamped by ddagrab, so Rust must validate even sizes and bounds before invoking FFmpeg.
6. `gfxcapture` without an `fps` filter delivers change-driven frames (~53-55 fps at a 60 fps cap on a static
   desktop); adding `fps=<fps>` after `hwdownload` yields CFR (`avg_frame_rate=30/1`, frame counts within one of
   fps × duration).

## Decision

1. **Primary capture source:** `gfxcapture` with `monitor_idx = MonitorRef::display_index` (0-based
   `EnumDisplayMonitors` order), `max_framerate=<fps>`, `capture_cursor=<0|1>`, optional region as
   `crop_left=x:crop_top=y:crop_right=W-(x+w):crop_bottom=H-(y+h)`, followed by
   `hwdownload,format=bgra,fps=<fps>,format=yuv420p[v]` and `-map "[v]"`.
   `MonitorRef` carries `display_index` plus `dxgi_adapter/dxgi_output` (for diagnostics/fallback).
2. **Require FFmpeg major ≥ 9** (`MIN_FFMPEG_MAJOR = 9`); a user-supplied older FFmpeg is rejected with a clear
   message. `ddagrab` is kept only as an argument-builder variant for future/legacy fallback (adapter-0 outputs
   only), not the default.
3. **Stop protocol:** recording jobs get stdin piped (never `-nostdin`), supervisor sends `q\n` and closes
   stdin, waits (timeout ~5 s) then terminates the Job Object on failure. `-flush_packets 1` is always present
   for recording/output segments.
4. **Encoder ladder and quality mapping** as validated: `Auto → nvenc → amf → qsv → mf → x264` (probe each
   with a 1 s null encode, cache); quality args per encoder (NVENC p4/cq 23-30 with maxrate; AMF qvbr 23-30;
   QSV global_quality; MF quality 70/60/50; x264 veryfast crf 23/26/30) with `-g <2×fps>`.
5. **Validation in Rust before spawn:** region even dimensions ≥ 2 px and inside the monitor (core
   `CapturePlan::validate`), no silent clamping.
6. **Finalize:** concat demuxer `-c copy` + `-movflags +faststart` (0 ms duration delta in S1); multi-audio
   working files get `amix` on the audio streams only with video stream-copied.

## Consequences

- Multi-monitor screen recording works on hybrid-GPU laptops (the common case for this host and many gaming
  laptops); `gfxcapture` also opens the door to window capture later without changing the pipeline shape.
- Capture frames traverse CPU (`hwdownload` + pixel format conversion) instead of a GPU-only chain; measured
  rough CPU is still low on a static desktop, but moving-content and 4K numbers must be validated in M1/M5
  bench (open items below).
- WGC behavior (permission-less, own-window exclusion via WDA_EXCLUDEFROMCAPTURE, cursor toggle, no `ddagrab`
  yellow border; `display_border=false`) fits the product.

## Open conditions carried into M1/M5

- 60 s stability runs at 1080p30/1080p60 with **moving content** (fps/drops/CPU) and 4K30 measurement.
- Verify `monitor_idx` ↔ `EnumDisplayMonitors` mapping on multi-monitor/mixed-DPI layouts (smoke test); use
  `gfxcapture=hmonitor=<HMONITOR>` if the index order ever mismatches.
- A/V sync (S2) and pause-as-segments (S3) remain as specified in ADR-0003.
