# M0-S1 — FFmpeg capture + encoder spike (2026-12-25)

Spike scripts + results for the recording pipeline on the reference host. Outputs are written to
`target/spike-s1/` (gitignored, temporary; never copy screen captures elsewhere).
Full numbers and pass/fail tables live in `docs/benchmarks.md` §"M0-S1 Capture + encoder matrix".

Host: AMD Ryzen 5 5600H (6C/12T) · 16 GB · RTX 3050 Ti Laptop + AMD Radeon iGPU (hybrid) · Windows 11 console
session · FFmpeg/ffprobe `9.0.2-full_build-www.gyan.dev`.

## Scripts

| Script | Purpose |
|---|---|
| `common.ps1` | Dot-sourced helpers: `Invoke-Proc` (bounded, captures out/err), `Invoke-Record` (polls CPU time, optional timed stdin or kill), `Get-VideoFacts` (ffprobe with `-count_frames`), `Get-FfprobeJson`. |
| `probe-encoders.ps1` | 1 s lavfi null-encode probe per encoder → `probe.csv`. |
| `record-matrix.ps1` | 8 s ddagrab 1080p30 capture per encoder → `mon-<enc>.mkv`, `mon-matrix.csv` (incl. rough CPU%). |
| `region-test.ps1` | Region `video_size`/`offset_x`/`offset_y` cases incl. edge, out-of-bounds, odd size → `region-*.mkv/csv`. |
| `fps60-test.ps1` | 6 s 1080p60 capture, `-progress pipe:1`, PTS gap analysis → `mon60-*.mkv`, `fps60.csv`. |
| `segments-remux.ps1` | 3×3 s segments → concat `-c copy` +faststart MP4, atom order check → `seg-*.mkv`, `out.mp4`. |
| `crash-test.ps1` | Hard kill (`Stop-Process -Force`), stdin `q`, stdin EOF, EOF with `-nostdin` → `kill*.mkv`, `graceful-*.mkv`. |
| `crash-flush-test.ps1` | Which MKV muxer flags keep a hard-killed file recoverable → `kill-*.mkv`, `kill-flush.csv`. |
| `monitors-test.ps1` | `output_idx` 0/1/2 mapping + hybrid GPU behaviour → `out<idx>-<enc>.mkv`, `monitors.csv`. |
| `gpu-chain-test.ps1` | Timeboxed GPU-only chain attempts (NVENC CUDA / AMF D3D11). |
| `recommended-check.ps1` | End-to-end validation of the recommended segment argv with `-progress pipe:1` + stdin `q` stop. |

Run from the repo root, e.g. `./spikes/s1_ffmpeg/record-matrix.ps1`. Do not run two capture scripts in
parallel: only one `ddagrab` consumer per output at a time, and `Stop-Process -Name ffmpeg` kills every FFmpeg.

## Recommended recipe (proven)

Monitor segment, 1080p30, Matroska (no audio yet; audio inputs come in S2):

```
ffmpeg -hide_banner -loglevel error -progress pipe:1 -nostats -y
  -filter_complex "ddagrab=output_idx=0:framerate=30:draw_mouse=1,hwdownload,format=bgra,format=yuv420p"
  -c:v h264_amf -quality balanced -rc qvbr -qvbr_quality_level 23 -g 60
  -pix_fmt yuv420p -an -flush_packets 1 -f matroska <seg.mkv>
```

Region override (monitor-local physical pixels, 3 s test at 640×360):

```
  -filter_complex "ddagrab=output_idx=0:framerate=30:draw_mouse=1:video_size=640x360:offset_x=100:offset_y=100,hwdownload,format=bgra,format=yuv420p"
```

- `video_size`/`offset_x`/`offset_y` are named options; argument order does not matter.
- **Odd** `video_size` (e.g. 641×361) makes `h264_amf` fail (`SubmitInput() failed with error 29`). Validate/round
  region w/h to even in Rust.
- **Out-of-bounds** regions are silently clamped by ddagrab (1300,730 + 640×360 → 620×350, exit 0). Rust must
  clamp/validate against the monitor's physical size.
- Stop a segment cleanly by writing `"q\n"` to stdin (do **not** pass `-nostdin` for recording jobs; stdin is our
  own pipe). `-nostdin` stays for probe/remux/export jobs.
- Always pass `-flush_packets 1` on segments: without it a hard kill leaves a **0-byte** MKV.
- `-progress pipe:1` emits `frame`, `fps`, `drop_frames`, `dup_frames`, `out_time_us`, `total_size`, `speed`,
  `progress=continue|end`; parse key=value lines until `progress=end` (verified in `recommended-check.ps1`).

Encoder alternatives on the same chain (all verified 1080p30):

| Encoder | Args |
|---|---|
| `h264_nvenc` | `-c:v h264_nvenc -preset p4 -tune hq -rc vbr -cq 23 -b:v 0 -maxrate 20M -bufsize 40M -g 60 -pix_fmt yuv420p` |
| `h264_amf` | `-c:v h264_amf -quality balanced -rc qvbr -qvbr_quality_level 23 -g 60 -pix_fmt yuv420p` |
| `h264_mf` | `-c:v h264_mf -rate_control quality -quality 70 -g 60 -pix_fmt yuv420p` |
| `libx264` | `-c:v libx264 -preset veryfast -crf 23 -g 60 -pix_fmt yuv420p` |

`h264_qsv` fails the probe on this host (no Intel GPU); the ladder skips it in ~150 ms.

Concat + remux (pause-as-segments finalize):

```
ffmpeg -hide_banner -loglevel error -y -f concat -safe 0 -i list.txt -c copy -movflags +faststart out.mp4
```

`list.txt`: `file 'seg-1.mkv'` / `file 'seg-2.mkv'` / `file 'seg-3.mkv'` (in the segment directory). Measured
output duration 9.000 s = sum of 3×3.000 s (Δ 0 ms); atoms `ftyp moov free mdat` → faststart OK; remux 124 ms
for 9 s (stream copy).

## Findings

1. **Ladder probes:** `h264_nvenc` OK (340 ms), `h264_amf` OK (363 ms), `h264_qsv` FAIL (MFX session -9),
   `h264_mf` OK (159 ms), `libx264` OK (98 ms). Keep ADR-0003 ladder order; on this host nvenc and amf are within
   noise of each other (2.6 % vs 3.0 % rough CPU at 1080p30 on a static desktop).
2. **Working chain is `hwdownload,format=bgra,format=yuv420p`.** All four working encoders accept it with
   `-pix_fmt yuv420p`. GPU-only variants tried and failed in the timebox:
   `-init_hw_device d3d11va=dx -init_hw_device cuda=cu@dx` → "Function not implemented";
   `scale_d3d11=format=nv12` → "Could not create the texture (80070057)"; ddagrab→`h264_amf` direct →
   `SubmitInput() failed with error 18`. Document `hwdownload` as the supported chain.
3. **Hybrid GPU / monitor mapping:** `ddagrab` only sees `output_idx=0` (1920×1080, primary panel on the AMD
   iGPU; physical pixels, 125 % scaling → 1536×864 logical). `output_idx=1` and `2` fail with
   `Failed to enumerate DXGI output N` (exit -542398533), even though Windows reports a second 2560×1440 display
   on the NVIDIA GPU. `ddagrab` cannot capture the second monitor on this host.
   `gfxcapture` **exists** in this build and captures both (`monitor_idx=0` → 1920×1080, `monitor_idx=1` →
   2560×1440; outputs d3d11 hw frames, needs `hwdownload,format=bgra`); candidate fallback for multi-adapter /
   window capture, not the default.
4. **Startup gap:** every segment starts with frame PTS 0, then ~0.2–0.4 s to the next frame (DDA + encoder
   init); a cold first AMF run stalled ~1.5 s once. Frames/s reflect it (e.g. 239/240 in 8 s).
5. **60 fps:** ddagrab `framerate=60` averaged ~53 fps on a static desktop (320–322 frames in 6 s, `dup_frames=0`,
   ~11 % of intervals are 33–34 ms, no encoder drops on AMF, 7 on NVENC). Capture-side pacing observation; CPU
   rose to 6.1 % (AMF) / 4.2 % (NVENC) — within the 12 % budget headroom. Needs a follow-up with motion in M1.
6. **Crash safety needs `-flush_packets 1`.** Default Matroska muxer buffering leaves a **0-byte** file after a
   4 s hard kill; `-cluster_time_limit 1000` alone does not help; `-flush_packets 1` leaves 120 frames / 151 KB
   after a 4.5 s kill, remuxable to a 4.033 s playable MP4. `q` on stdin gives a clean finalized segment
   (exit 0, 4.033 s, 120 frames). Stdin EOF does **not** stop FFmpeg (with or without `-nostdin`).
7. **CPU caveat:** all CPU% numbers are rough (whole-process CPU time ÷ wall ÷ 12 logical CPUs × 100, includes
   startup) on a mostly static desktop; treat as lower bounds, not the moving-content budget numbers.
8. **gfxcapture pixel format:** raw `gfxcapture,…,format=yuv420p` fails (`d3d11` frames must be downloaded first
   with `hwdownload,format=bgra`).
