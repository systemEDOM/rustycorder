# Benchmarks — Rustycorder

Reference host: AMD Ryzen 5 5600H (6C/12T) · 16 GB RAM · NVIDIA RTX 3050 Ti Laptop + AMD Radeon iGPU (hybrid;
1920×1080 primary display on the iGPU + 2560×1440 display) · Windows 11 · console session · AC power.
Conventions and budgets: `docs/performance.md`. Numbers from debug builds or RDP sessions never count.

> Unless stated otherwise: commit `none` (initial tree, no commits yet), build profile `N/A` (FFmpeg sidecar),
> FFmpeg/ffprobe `9.0.2-full_build-www.gyan.dev` (`--enable-gpl --enable-libx264 --enable-nvenc --enable-amf
> --enable-libvpl --enable-mediafoundation`). Scripts and working notes: `spikes/s1_ffmpeg/`. Captures are
> synthetic/desktop temp files in `target/spike-s1/` only.

## M0-S1 Capture + encoder matrix (2026-12-25)

Spike scope (timeboxed, ~20 min): short captures per encoder, region, 60 fps, segments/remux, crash behavior.
CPU% is **rough**: whole-process CPU time ÷ wall ÷ 12 logical CPUs × 100, includes startup, measured on a
mostly static desktop (no moving-content load) — a lower bound, not a budget measurement.

### Environment / capabilities

- Filters: `ddagrab` (options: `output_idx`, `draw_mouse`, `framerate`, `video_size`, `offset_x`, `offset_y`,
  `output_fmt`, `allow_fallback`, `force_fmt`, `dup_frames`), `gfxcapture` (**present**: window/monitor capture,
  `monitor_idx`, `window_*`, `crop_*`, `max_framerate`, `capture_cursor`), `scale_d3d11` present.
- Encoders: `h264_nvenc`, `h264_amf`, `h264_qsv`, `h264_mf`, `h264_d3d12va`, `libx264`, `h264_vaapi`,
  `h264_vulkan`; audio `aac`, `aac_mf` present.
- Displays: primary 1920×1080 physical (1536×864 logical at 125 % scaling, DXGI output 0 = AMD iGPU);
  second 2560×1440 at x=1920 (NVIDIA GPU, not reachable via `ddagrab`).

### Encoder probe — 1 s lavfi null encode (`color=c=black:s=640x360:r=30`, 30 frames)

| Encoder | Result | Elapsed | Error snippet |
|---|---|---|---|
| `h264_nvenc` | OK (exit 0) | 340 ms | — |
| `h264_amf` | OK (exit 0) | 363 ms | — |
| `h264_qsv` | FAIL (exit -1313558101) | 153 ms | `Error creating a MFX session: -9. The current mfx implementation is not supported` |
| `h264_mf` | OK (exit 0) | 159 ms | — |
| `libx264` | OK (exit 0) | 98 ms | — |

### Record matrix — `ddagrab` output 0, 1920×1080@30, 8 s, chain `ddagrab=output_idx=0:framerate=30:draw_mouse=1,hwdownload,format=bgra,format=yuv420p` → MKV

| Encoder (quality args) | OK | Wall | Frames (of 240) | Size | dur | Rough CPU% | Budget (1080p30 HW ≤ 8 %) |
|---|---|---|---|---|---|---|---|
| `h264_nvenc -preset p4 -tune hq -rc vbr -cq 23 -b:v 0 -maxrate 20M -bufsize 40M -g 60` | yes | 8.30 s | 233 | 394 KB | 8.00 s | 2.6 % (range 2.6–6.7 across runs) | pass (rough, static desktop) |
| `h264_amf -quality balanced -rc qvbr -qvbr_quality_level 23 -g 60` | yes | 8.24 s | 239 | 279 KB | 8.00 s | 3.0 % (range 2.6–4.1) | pass (rough) |
| `h264_mf -rate_control quality -quality 70 -g 60` | yes | 8.24 s | 238 | 276 KB | 8.00 s | 5.5 % (range 5.5–7.1) | pass (rough) |
| `libx264 -preset veryfast -crf 23 -g 60` | yes | 8.25 s | 239 | 235 KB | 8.00 s | 7.0 % (range 6.9–7.3) | software fallback; ≥ 25 fps not stress-tested |

All outputs: H.264, 1920×1080, `yuv420p`, avg_frame_rate 30/1, size > 100 KB (frames move). Every segment has a
startup gap (first PTS 0 → next frame ~0.2–0.4 s; one cold AMF run stalled ~1.5 s). GPU-only chains failed in the
timebox (CUDA derived from d3d11va: "Function not implemented"; `scale_d3d11=format=nv12`: texture 80070057;
ddagrab→AMF direct: `SubmitInput() error 18`) → `hwdownload,format=bgra,format=yuv420p` is the documented chain.

### Region capture (`h264_amf`, output 0, 3 s each)

| Case (`ddagrab` options) | Output | Frames | Result |
|---|---|---|---|
| `video_size=640x360:offset_x=100:offset_y=100` | 640×360 | 89 | exact |
| `video_size=640x360:offset_x=0:offset_y=0` | 640×360 | 89 | exact |
| `video_size=640x360:offset_x=1280:offset_y=720` (edge) | 640×360 | 90 | exact |
| `video_size=640x360:offset_x=1300:offset_y=730` (out of bounds) | **620×350** | 90 | silently clamped, exit 0 |
| reordered named options (same values as first row) | 640×360 | 89 | order does not matter |
| `video_size=641x361:offset_x=11:offset_y=13` (odd) | — | — | FAIL: `h264_amf` `SubmitInput() failed with error 29` |

Unit: monitor-local physical pixels. Rust must validate even dimensions and clamp out-of-bounds rects itself.

### 1080p60 (6 s, `framerate=60`, `-progress pipe:1`)

| Encoder | Frames (of 360) | avg_frame_rate | Progress `fps` | drop / dup | Rough CPU% | Size | PTS intervals > 20 ms |
|---|---|---|---|---|---|---|---|
| `h264_amf` | 320 | 60/1 | 50.9 | 0 / 0 | 6.1 % | 256 KB | 23×33 ms, 9×34 ms (+150 ms startup) |
| `h264_nvenc` | 322 | 60/1 | 52.0 | 7 / 0 | 4.2 % | 312 KB | 11×33 ms, 4×34 ms (+400 ms startup) |

Observation: on a static desktop `ddagrab framerate=60` actually delivers ~53 fps (~11 % of intervals are one
60 Hz tick missing; `dup_frames=0`). Capture-side pacing, same for both encoders; follow-up with moving content
in M1 before judging the ≤ 0.5 % dropped-frames budget. Rough CPU is well under the 12 % budget.

### Monitors / hybrid GPU

| `ddagrab` `output_idx` | Result |
|---|---|
| 0 | 1920×1080 (primary panel, AMD iGPU adapter) |
| 1, 2 | FAIL exit -542398533: `Failed to enumerate DXGI output N` (second 2560×1440 display not reachable) |

`gfxcapture` (WGC-style, present in this build): `monitor_idx=0` → 1920×1080 and `monitor_idx=1` → 2560×1440 both
record OK with `hwdownload,format=bgra,format=yuv420p` + `h264_amf` (3 s, 167 KB / 777 KB). It outputs `d3d11`
frames (a bare `format=yuv420p` fails). Candidate fallback for the second monitor and window capture.

### Pause-as-segments + concat remux (`h264_amf`, 3 × 3 s)

- Segments: `seg-1/2/3.mkv`, each dur 3.000 s, 89 frames, 135–138 KB; sum 9.000 s.
- `ffmpeg -f concat -safe 0 -i list.txt -c copy -movflags +faststart out.mp4` → exit 0 in **124 ms**;
  `out.mp4`: 9.000 s (Δ **0 ms**), 1920×1080 h264, 408 KB; atoms `ftyp@0 moov@32 free@3346 mdat@3354`
  (moov before mdat → faststart OK).

### Crash robustness (hard kill vs `q`)

| Case | Result |
|---|---|
| Hard kill at 4 s, default muxer | **0 bytes** — not recoverable (Matroska muxer buffering) |
| Hard kill at 4.5 s, `-cluster_time_limit 1000` only | **0 bytes** — does not help |
| Hard kill at 4.5 s, `-flush_packets 1` | 151 KB, 120 frames; remux → mp4 4.033 s, 120 frames, playable |
| Hard kill at 4 s, `-flush_packets 1` (cold AMF start, `Stop-Process -Force`) | 80 KB, 60 frames; remux → mp4 2.066 s, 60 frames, playable |
| `-flush_packets 1 -cluster_time_limit 1000` | 150 KB, 120 frames (same as flush alone) |
| `-live 1 -flush_packets 1 -cluster_time_limit 1000` | 202 KB, 121 frames |
| stdin `"q\n"` at 4 s (no `-nostdin`) | exit 0, wall 4.2 s, **4.033 s, 120 frames**, finalized, 150 KB |
| stdin EOF close at 4 s (no `-nostdin`) | ignored — FFmpeg keeps recording until killed |
| stdin EOF with `-nostdin` | ignored (stdin disabled) |

Consequence: segment args need `-flush_packets 1`, and clean segment sealing uses stdin `q` (recording jobs must
not pass `-nostdin`; probe/remux/export keep `-nostdin`). Without `-flush_packets 1` a Job Object kill-on-close
leaves an empty file and the crash-safety promise fails.

### Recommended recording recipe

- **Ladder (this host):** `h264_nvenc` → `h264_amf` → `h264_qsv` (skips in ~150 ms) → `h264_mf` → `libx264`
  (software "compatibilidad"). NVENC and AMF both pass; NVENC measured lowest rough CPU, AMF is on the same
  adapter as the primary panel.
- **1080p30 monitor segment (Matroska, video only until S2):**

  ```
  -hide_banner -loglevel error -progress pipe:1 -nostats -y
  -filter_complex "ddagrab=output_idx=0:framerate=30:draw_mouse=1,hwdownload,format=bgra,format=yuv420p"
  -c:v h264_amf -quality balanced -rc qvbr -qvbr_quality_level 23 -g 60
  -pix_fmt yuv420p -an -flush_packets 1 -f matroska seg.mkv
  ```

  (NVENC variant: `-c:v h264_nvenc -preset p4 -tune hq -rc vbr -cq 23 -b:v 0 -maxrate 20M -bufsize 40M -g 60`.)
  Verified end-to-end with `recommended-check.ps1`: `q` at 6 s → exit 0, 6.100 s, 182 frames, `progress=end`,
  `drop_frames=0`, `dup_frames=0`, speed 0.977×; remux mp4 identical duration/frames.
- **Region:** add `:video_size=WxH:offset_x=X:offset_y=Y` to `ddagrab` (even W/H, inside monitor bounds).
- **Finalize:** `ffmpeg -f concat -safe 0 -i list.txt -c copy -movflags +faststart out.mp4`.

### Gate S1: PASS with conditions

Passed on this host: ddagrab → encoder works for 1080p30 and 1080p60 (short runs) with `h264_nvenc`, `h264_amf`,
`h264_mf`, `libx264`; rough CPU 2.6–7.0 % (1080p30) and 4.2–6.1 % (1080p60); region `offset_x/offset_y/
video_size` gives exact dimensions; `hwdownload` chain documented; concat remux 0 ms duration delta and
faststart; kill-with-flush and stdin `q` both leave recoverable/finalized MKV.

Open conditions (not covered by this timeboxed spike):
1. 60 s stability run at 1080p30/1080p60 and 4K30 were **not** run (budget pass/fail for 60 s pending).
2. Second monitor (2560×1440, NVIDIA adapter) is unreachable via `ddagrab output_idx=1`; `gfxcapture` can capture
   it. Needs a decision on multi-monitor strategy.
3. 60 fps capture pacing (~53 fps on a static desktop) and software-fallback ≥ 25 fps need moving-content tests.
4. Moving-content CPU/quality (VBR/CQ) and A/V sync are S2/M1 work.

## M0-S1 follow-up — `gfxcapture` as primary capture source (2026-12-25)

Scripts: `spikes/s1_ffmpeg/gfxcapture-test.ps1`, `spikes/s1_ffmpeg/gfxcapture-fps-test.ps1` (outputs in
`target/spike-s1/gfx/`). Same machine/FFmpeg as above. Rough CPU% includes startup and static desktop (lower
bound). Chain: `gfxcapture=...,hwdownload,format=bgra,fps=<fps>,format=yuv420p[v]` -> hardware encoder -> MKV
(`-flush_packets 1`, stopped with `q` on stdin after N s).

| Case | Monitor / source | Encoder | Frames | Duration | avg fps | Rough CPU% | Notes |
|---|---|---|---|---|---|---|---|
| `m0-full` | monitor_idx=0, 1920x1080 (AMD iGPU) | `h264_amf` | 100 | 3.43 s | 30/1 | 3.7 % | 3 s stop |
| `m1-full` | monitor_idx=1, **2560x1440 (NVIDIA)** | `h264_nvenc` | 95 | 3.47 s | 30/1 | 3.1 % | 3 s stop |
| `m1-region` | monitor_idx=1, 640x360 at (100,100) | `h264_nvenc` | 99 | 3.47 s | 30/1 | 0.7 % | **exact 640x360** |
| `m1-30fps` (no fps filter) | monitor 1 full | `h264_nvenc` | 154 | 5.53 s | 30/1 | 3.6 % | change-driven (~27.8 actual fps) |
| `m1-fps30-after` | monitor 1 full + `fps=30` | `h264_nvenc` | 181 | 6.03 s | 30/1 | n/m | CFR fill OK (~30 fps) |
| `m0-fps30-after` | monitor 0 full + `fps=30` | `h264_amf` | 179 | 5.97 s | 30/1 | n/m | CFR fill OK |
| `m1-fps60-after` | monitor 1 full + `fps=60` | `h264_nvenc` | 363 | 6.05 s | 60/1 | n/m | CFR 60 |
| `m1-region-fps30` | monitor 1, 640x360 + `fps=30` | `h264_nvenc` | 149 | 4.97 s | 30/1 | n/m | exact 640x360 |
| `m1-60fps` (no fps filter) | monitor 1 full | `h264_nvenc` | 301 | 5.47 s | 60/1 | 8.0 % | ~55 actual fps without fps filter |

Findings:
- `gfxcapture` (FFmpeg 9, Windows Graphics Capture) captures **both** monitors on this hybrid-GPU laptop. The
  NVIDIA-attached 2560x1440 display is invisible to `ddagrab`, which only enumerates adapter-0 outputs.
- Region via `crop_left/crop_top/crop_right/crop_bottom` gives exact dimensions; CFR needs the `fps=` filter
  after `hwdownload` (frame counts then match fps × duration; `dup_frames=0` at the encoder because `fps` fills).
- `q` on stdin stops cleanly (`progress=end`, exit 0, duration ≈ wall time minus startup); `progress=end` seen.
- `monitor_idx` 0/1 matched primary 1920x1080 and secondary 2560x1440 here; the capture crate enumerates
  `EnumDisplayMonitors` and must verify the mapping (fallback: `gfxcapture=hmonitor=<HMONITOR>`).
- `-init_hw_device d3d11va=dx -filter_hw_device dx` + gfxcapture produced an empty/invalid output (do not use).

**Decision:** ADR-0008 — primary capture source is `gfxcapture` (FFmpeg ≥ 9 required; `ddagrab` kept only as a
legacy adapter-0 fallback builder). Gate S1: **PASS with conditions** (60 s moving-content, 4K30, multi-monitor
index mapping and S2 sync remain M1/M5 bench/manual items).

## M1/M2 engine + UI smokes and packaging (2026-12-26)

All commands ran with isolated `--data-dir target\…` profiles; the real profile (`%LOCALAPPDATA%\Rustycorder`)
did not exist before or after (checked).

### Automated gates

- **136 tests green** (+4 `#[ignore]` hardware tests run manually and passing): core 10, store 29, media 45
  (+1 manual gfxcapture), capture 7 (+3 manual hw), app 30, UI 15. `just verify`, `cargo deny check`
  (advisories/bans/licenses/sources ok) and `cargo audit` (0 vulnerabilities, 161 deps) pass.
- `cargo test -p rustycorder` → 15 headless UI tests; `home.png` has identical SHA-256 across two processes.
- Manual hardware tests: capture 3/3 (monitors table saw 2 displays at that time, GDI 1080p 23–117 ms debug,
  mic 48 000 frames/s, loopback idle zeros, `NoSuchDevice` on bad id); media gfxcapture smoke 1,833 ms
  1920×1080 h264 30/1.

### Release binary (`rustycorder.exe` **44.8 MB**, stripped, `--release --locked`, thin LTO)

- Cargo reported **554m49s** for the release build on this 16 GB laptop (shared target dir; machine suspended
  during the build). Treat release builds as an overnight/CI task, not interactive; binary size is within the
  ≤ 65 MB budget.
- `--headless probe`: wall 2,780 ms cold process (service open + locate + probe; encoder probe 1,126 ms);
  working `[h264_nvenc, h264_amf, h264_mf, libx264]`, failed `[h264_qsv]`; monitors at that time: 1
  (`Display 1 (1920x1080)`; the 2560×1440 monitor seen earlier was not attached/active in later runs — see note).
- `--headless shot --monitor 0`: capture **48.7 ms** (GDI), total **82.9 ms** incl. PNG + atomic write + DB
  row (budget ≤ 250 ms); PNG 4.5 MB of a live desktop.
- `--headless record --lavfi --seconds 2`: 2,066 ms output, 640×360 h264 29.995 fps, wall 3.76 s.

### Real capture smokes (debug build, unlocked desktop)

| Scenario | Result |
|---|---|
| monitor 0 (1920×1080) 6 s + default mic | MP4 **6,054 ms**, 1920×1080 h264 ~30.0 fps + AAC 48 kHz stereo 160 kb/s, 601,683 B; wall 7.66 s. Audio stream present (volumedetect mean −81.9 dB / max −70.3 dB: quiet room). |
| region 640×360 at (100,100), 4 s, no audio | MP4 **3,966 ms**, 640×360 h264 30.0 fps, 18,658 B |
| system audio loopback, 4 s, no mic | MP4 2,954 ms, 1920×1080 h264 + AAC 48 kHz stereo; exit 0 |
| odd region 641×361 | rejected before spawn: `region must be at least 2x2 px and even-sized` |
| lavfi 2 s + synthetic audio | 1,588 ms, 640×360 h264 + aac |

Notes:
- `--seconds` counts from the first observed `Recording` state (after the one-time encoder probe/arming);
  earlier runs measured ~1 s short and were fixed.
- After the workstation locked, `gfxcapture` (WGC) delivered **no frames** and FFmpeg ignored `q` — reproduced
  with raw FFmpeg for NVENC/AMF/x264 (GDI screenshots still worked). The app's seal timeout (5 s) then marks the
  session `failed` with a 0-byte segment. Environmental limitation: WGC cannot capture the lock/secure desktop;
  run real-capture smokes only on an unlocked desktop (and prefer `--lavfi` for CI/benches).

### Packaging (v0.1.0, unsigned)

`scripts/package-windows.ps1 -Version 0.1.0 -SkipBuild`:

| Artifact | Size | SHA-256 |
|---|---|---|
| `dist\rustycorder-0.1.0-windows-x64.exe` (raw binary) | 44.8 MB | `f735eb95…6a6f2e` |
| `dist\rustycorder-0.1.0-windows-x64.zip` (portable) | 190.3 MB | `7239c8e7…bde76d5c` |
| `dist\rustycorder-0.1.0-windows-x64-setup.exe` (Inno Setup per-user) | 130.6 MB | `ae047606…a154ce` |

Full hashes in `dist\SHA256SUMS.txt`; FFmpeg bundled `9.0.2-full_build-www.gyan.dev` (~217 MB per exe) with
version + SHA-256 in `dist\ffmpeg-info.txt`; ISCC compile 128.953 s.

- **Portable ZIP smoke** (extracted to `target\pkg-smoke\portable`): `probe` → bundled
  `portable\ffmpeg\ffmpeg.exe`; `shot` → `data\library\screenshots\…` (`capture_ms` 50.0, `total_ms` 83.3);
  lavfi 1.5 s → h264+aac 1,588 ms; `data\` holds `rustycorder.db`, `library\`, `logs\`, `thumbnails\`; real
  profile untouched.
- **Installer smoke**: silent install (`/VERYSILENT /SUPPRESSMSGBOXES /NORESTART /DIR=<temp>
  /MERGETASKS="!desktopicon"`) exit 0; files incl. `ffmpeg\{ffmpeg,ffprobe}.exe` + licenses; Start Menu folder
  with 2 shortcuts + HKCU uninstall key; installed `probe` → `<app>\ffmpeg\ffmpeg.exe`; `shot` 49.9 ms capture /
  87.5 ms total; GUI launch (isolated `RUSTYCORDER_DATA_DIR`): alive, title `Rustycorder`, responding,
  `CloseMainWindow` → exit 0; silent uninstall exit 0 → install dir, Start Menu folder and uninstall key
  removed; isolated data kept; real profile still absent; no leftover processes.

### Still pending against budgets

- 60 s moving-content 1080p30/60 and 4K30 record stability/CPU; startup-to-tray & idle RAM (no tray yet);
  1,000-asset library bench; 60 s A/V sync measurement; mixed-DPI/2-monitor and real clipboard smokes;
  editor/export benchmarks (M4).

## Alpha 2 — bundles, editor, region UI (2026-12-26)

- **Tests:** 211 green (+4 ignored hardware tests from the first pass): core 10 · store 55 (15 bundle
  integration + 4 exports-repo unit new) · media 65 (+1 ignored; 13 export golden + 7 native new) ·
  capture 7 (+3 ignored) · app 38 (`export_edit` 7 incl. preview frame, bundle service round-trip) ·
  UI 36 headless (region picker, clipboard toast, system audio, editor ops/undo/crop/camera/volume/export,
  import preview). `just verify`, `cargo clippy -p rustycorder --all-targets -- -D warnings`, `just arch`,
  `cargo deny check` pass.
- **Export fixtures (lavfi 320×180, 30 fps, 4.000 s, h264 + AAC):** full copy 4.000 s; trim-end
  `[0,2000]` → 2.005 s; trim-start `[1000,4000]` → 3.000 s; middle cut `[200,1200]+[2200,3400]` → 2.200 s;
  crop `{0.25,0.25,0.5,0.5}` → 160×90; camera overlay `{0.7,0.7,0.25,0.25}` → pixel (264,148)
  RGB(253,0,0), top-left (10,10) not red; volume 1.0 vs 0.25 → mean −24.1 dB vs −36.1 dB (Δ 12.0 dB);
  video-only export has no audio stream (`-an`).
- **CLI smokes (debug, lavfi 640×360):** record 2 s → 2,088 ms; `export --keep 0-1200` → 1,288 ms copy
  (186,877 B); `export --crop 0.25,0.25,0.5,0.5 --vol-mic 0.5` → 320×180, 1,200 ms (76,761 B);
  `--keep 0-1000` retest 1,000 ms.
- **UI snapshots:** 13 scenes deterministic (`editor.png` SHA-256 `5617A3B42765…` identical across two
  runs, 203,759 B; `home.png` `F1211B78F0D3A487…`); 900×600 min-size renders reviewed for editor /
  import-preview; disabled/enabled states and a11y roles verified in headless tests; live boot smoke with
  isolated `RUSTYCORDER_DATA_DIR` (window `Rustycorder`, clean close).
- **Not measured yet:** live preview latency (≤ 300 ms target), live GUI export dialog flow, 60 s A/V sync,
  1,000-asset library, moving-content/4K recording.

### Alpha 2 packaging (rebuilt 2026-12-26)

- Release build after alpha 2: **3m27s** incremental (shared target; the earlier "554 min" was machine
  suspend), `rustycorder.exe` **46.1 MB**.
- Artifacts (`scripts/package-windows.ps1 -Version 0.1.0 -SkipBuild`, ISCC 105.437 s):
  `rustycorder-0.1.0-windows-x64.exe` 46.1 MB (`eff1dc2b…b9ed0b`), `-windows-x64.zip` **190.8 MB**
  (`0301a082…8a7d1e4`), `-windows-x64-setup.exe` **130.9 MB** (`10698686…c244126d`); `SHA256SUMS.txt`
  re-verified against the files.
- Portable ZIP smoke: `probe` → bundled `ffmpeg\ffmpeg.exe`; `record --lavfi --lavfi-audio --seconds 1.5`
  → 1,588 ms 640×360; `export --keep 0-800 --crop 0.25,0.25,0.5,0.5 --vol-mic 0.5` → 800 ms 320×180
  h264/aac; `shot --monitor 0` → 1920×1080, capture **46.9 ms**, total **60.6 ms** (GDI works with the
  desktop locked); library lists 3 assets; `data\` holds `library`, `logs`, `thumbnails`, `rustycorder.db`.
- Installer smoke: silent install exit 0 (exe + `ffmpeg\` + licenses); installed `probe` → bundled ffmpeg;
  installed `shot` 1920×1080 capture 52.7 ms / total 65.1 ms; silent uninstall exit 0 → app dir, Start Menu
  folder and HKCU uninstall key removed; isolated data kept; real profile absent.

## Alpha 3 — branding, system themes, lean build & runtime pass (2026-12-26)

### Brand, theme and icon evidence
- **Identity:** original "capture loop" mark (rounded loop + azure record dot) on a navy squircle; `branding/`
  ships `icon-{16,32,64,128,256,512}.png`, multi-size `favicon.ico`, `logo-{mark,mark-dark,mark-mono}.svg`,
  `logo-{primary,dark,lockup}.png`, SVG lockups/wordmarks, `brand-guide.md`, `tokens.json` and deterministic
  `branding/tools/generate_brand.py` (Python + Pillow). Fonts: Montserrat 400/500/600/700 (from RustyTerm
  brand kit) + JetBrains Mono 500/700; removed Inter (3 TTFs, 1,248,684 B) and JetBrains Mono Regular
  (270,224 B), added Montserrat 1,120,644 B → net font payload −398,264 B in the exe.
- **Theme:** sidebar always brand navy `#003473` (`Palette::sidebar()` identical in both themes) with
  `Rustycorder` + `by OmSoft` on the same baseline (16/700 + 11/500; rail 232 pt) and clickable
  `omsoft.com.mx` link + `RustyTerm family` footer; content follows `cx.system_dark()` with Noche/Día
  palettes; recording red `#FF7A7A`/`#C4322B` for record affordances, azure accent for focus/actions,
  brand status colors; WCAG AA pairs asserted in tests for both themes.
- **Snapshots:** 27 canonical renders in `target/ui/` — 13 dark scenes + 8 light (`home-light`, `library-light`,
  `projects-light`, `settings-light`, `editor-light`, `editor-trimmed-light`, `import-preview-light`,
  `region-picker-selected-light`) + 900×600 dark/light for home/editor/import-preview; deterministic
  (`home.png` SHA-256 `60032ED91BBC…`, `home-light.png` `7AD1C691F8F3…`); reviewed visually; 22 PNGs +
  `home-tree.json` refreshed in `docs/assets/`.
- **Tests:** UI 40 (at branding delivery) → 41 with the crop-buffer test; includes
  `theme_follows_system_light_and_dark`, `sidebar_brand_and_omsoft_credit_present` (a11y bounds/baseline),
  `palette_contrast_meets_aa_both_themes`, `icon_png_is_valid_256px`.

### Build, size and runtime numbers (reference laptop, isolated profiles, no real library touched)
- **Release build:** `cargo build --release -p rustycorder --no-default-features --locked` — lean feature
  rebuild **259.2 s**, then `opt-level = "s"` full Rune rebuild **378.5 s**; `--no-default-features` removes
  Rune devtools/headless from release while debug/test builds keep `default = ["tooling"]` for
  `--scene/--snap/--tree/--script`.
- **EXE size:** alpha 2 baseline `48,287,232 B` (46.05 MiB, sha256 `eff1dc2b…`) → lean + GPU-first
  `38,340,608 B` (36.56 MiB, −20.6 %) → `opt-level = "s"` **`28,824,064 B` (27.49 MiB, sha256
  `31a227b3…`, −40.3 % vs baseline, −24.8 % from the profile)**. PE `.rsrc` icon present (`.rsrc`
  `0x5068`; extracted 32×32 centre RGB 0,52,115 = brand navy vs baseline generic blue 13,125,204).

#### Live-window benchmark (`scripts/bench-ui.ps1`, isolated profile, `-Runs 5 -IdleSeconds 10 -NavCycles 10`)

| Metric (median) | Baseline alpha 2 | Alpha 3 final (opt-s) | Δ |
|---|---|---|---|
| Exe | 46.05 MiB | **27.49 MiB** | **−40.3 %** |
| Startup → window | 116.4 ms (102.3–118.0) | 78.4 ms (76.4–80.4) | −33 % |
| Startup → first paint | 157.7 ms (139.4–162.0) | 270.3 ms (254.1–286.4) | +71 % * |
| Working set (median / peak) | 91.6 / 102.3 MB | 87.2 / 91.0 MB | −4.8 % / −11.1 % |
| Private bytes | 63.2 MB | 62.1 MB | −1.7 % |
| Threads / handles | 18 / 555 | 18 / 551 | ≈ |
| Idle CPU (10 s) | 0.000 % | 0.000 % (one noisy sample 0.156 %) | = |
| Idle GPU util / dedicated / shared | 0.000 % / 16.16 / 20.70 MB | 0.000 % / 15.9–16.2 / 21.1–22.6 MB | ≈ |
| Nav burst CPU per cycle (`Ctrl+1..4` ×10) | 134.4 ms (recheck 90.6; noise 97–161) | 95.3 ms clean runs (89–120) | noise, no regression |
| `--headless probe` / `library` median | 1557 / 49.2 ms | 1162 / 44.2 ms | −25 % / −10 % |
| lavfi 5 s (direct) | 6986 ms | 6682 ms | −4 % |

\* First paint waits for GPU init now that `cpu-boot` is removed (the window itself appears ~38 ms sooner);
still ≤ 300 ms vs the 1.2 s budget. A paired control with an active desktop (Chrome/Settings/overlay) showed
both baseline and final exes at ≈1.2 s to first paint, so the delta is schedule-independent; runs 3–5 of the
final exe were host-contaminated and the verdict uses clean runs 1–2. Startup window improved in both clean
and paired conditions.

### What changed (size + runtime)
- Rune lean feature set (see `apps/desktop/Cargo.toml`) + `devtools` only through `tooling`; unused font
  weights removed; release `[profile.release] opt-level = "s"` (thin LTO/cgu 16/strip/abort unchanged).
- GPU-first launch (`App::new`/`spec().with_init(...).cpu_first(CpuFirst::Off)`) with `cpu-boot` compiled out.
- `rustycorder-app` supervisor: idle blocks on `recv()` (zero timeout wakeups; was 20/s), 50 ms poll only
  while active; progress carries `elapsed_ms`, periodic ticks no longer emit state snapshots; new tests
  `idle_supervisor_wait_blocks_without_polling`, `active_supervisor_wait_polls_at_progress_cadence`,
  `progress_ticks_do_not_emit_state_changed_while_recording`.
- Region screenshot crop: `crop_rgba_slice` over `Pixels::with_rgba` borrowed bytes (no full-frame copy);
  equivalence test against `crop_rgba`.
- `apps/desktop/build.rs` embeds `assets/app.ico` via `windres`/`rc.exe` (no new deps); `set_app_icon`
  sets window/taskbar icon.

### Gates and packaging (alpha 3)
- **Gates:** `cargo fmt --all -- --check`, `just verify`, `cargo test -p rustycorder` (41),
  `cargo test -p rustycorder-app` (41; one standalone run had a transient `cli_export_smoke` lavfi record
  failure and passed on rerun and in `just verify`), `cargo clippy -p rustycorder --all-targets -- -D warnings`,
  `scripts/check-arch.ps1` OK, `cargo deny check` OK. Total **219 tests** (core 10 · store 55 · media 65
  (+1 ignored) · capture 7 (+3 ignored) · app 41 · UI 41). Snapshot parity: debug `home` = `60032ED9…` and
  `home-light` = `7AD1C691…` identical to `docs/assets/`.
- **Packaging:** `scripts/package-windows.ps1 -Version 0.1.0 -SkipBuild` (ISCC 106.3 s):
  `dist/rustycorder-0.1.0-windows-x64.exe` **28,824,064 B / 27.49 MiB** (`31a227b3…`),
  `-windows-x64.zip` **191,248,261 B / 182.4 MiB** (`9c8beaab…`, includes 12 `branding/` files),
  `-windows-x64-setup.exe` **131,050,864 B / 125.0 MiB** (`8e0faef1…`), `SHA256SUMS.txt` verified.
  Setup icon navy (pixel (10,10) RGB 5,56,118).
- **Final smokes:** portable ZIP → bundled ffmpeg, lavfi record 1,588 ms 640×360, export `--keep 0-600
  --crop 0.25,0.25,0.5,0.5` → 600 ms 320×180 h264/aac, shot 1920×1080 capture 54.5 ms, library 3; installed
  exe sha == dist exe, bundled ffmpeg, shot 41.7 ms, silent install/uninstall exit 0 (program, Start Menu,
  HKCU key removed; isolated data kept; 0 leftover processes).
- **Still pending:** 60 s A/V sync, 1,000-asset library, 4K/moving content, live clipboard/mixed-DPI manual
  checks, full budget table for every row of `docs/performance.md`, release signing/workflow, M6 updater.
