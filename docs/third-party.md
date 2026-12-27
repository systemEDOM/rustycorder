# Third-party components and licenses — RustyCorder

RustyCorder's own source is dual-licensed **MIT OR Apache-2.0** (see `LICENSE-MIT`, `LICENSE-APACHE`).
This file records the third-party components that ship with, or are required by, the app.

## FFmpeg (external executable — never linked)

- **Role:** the media engine sidecar. RustyCorder resolves `ffmpeg.exe` + `ffprobe.exe` in this order:
  bundled `ffmpeg\` next to the executable → `ffmpeg.path` setting → `PATH`. It requires FFmpeg **9 or
  newer** (minimum enforced at runtime; `gfxcapture` filter + hardware encoder ladder verified on 9.0.2).
- **How it is used:** spawned as separate child processes inside a Windows Job Object with argument
  vectors (never a shell). `libav*` is never linked into our binaries, so our source license is unaffected;
  the bundled FFmpeg binaries keep their own license and notice obligations.
- **Validated development build (M0-S1):** `ffmpeg 9.0.2-full_build-www.gyan.dev`
  (`--enable-gpl --enable-libx264 --enable-nvenc --enable-amf --enable-libvpl --enable-mediafoundation`),
  GPLv3 because GPL components such as x264 are enabled. Source and corresponding-source downloads:
  https://ffmpeg.org/download.html and https://www.gyan.dev/ffmpeg/builds/.
- **What v0.1 packages:** `scripts/package-windows.ps1` bundles the FFmpeg 9+ found via `-FfmpegDir` or
  `PATH` unmodified into `ffmpeg\ffmpeg.exe` + `ffmpeg\ffprobe.exe`, writes the exact version and SHA-256
  of both binaries to `dist\ffmpeg-info.txt` (and prints them), and ships `licenses/FFMPEG-NOTICE.txt`
  with license/source information. The portable ZIP and installer include those files.
- **LGPL alternative (documented, not bundled by default):** users may point the app (Settings /
  `ffmpeg.path`) to any LGPL FFmpeg 9+ build with hardware encoders + `h264_mf` (ADR-0006/0008). If a
  future release switches the bundled build to LGPL, this file and the notice must be updated (S5 gate).
- **Encoders on the reference host:** `h264_nvenc`, `h264_amf`, `h264_mf`, `libx264` work; `h264_qsv`
  fails on this AMD/NVIDIA host and is skipped by the runtime probe ladder. `aac` is the audio encoder.

## Fonts

| Font | Weights bundled | License | Files |
|---|---|---|---|
| Montserrat | Regular, Medium, SemiBold, Bold | SIL Open Font License 1.1 | `apps/desktop/assets/fonts/Montserrat-*.ttf` + `OFL-Montserrat.txt` (unmodified upstream v7.222 from the RustyTerm brand kit) |
| JetBrains Mono | Medium, Bold | SIL Open Font License 1.1 | `apps/desktop/assets/fonts/JetBrainsMono-*.ttf` + `OFL-JetBrainsMono.txt` |

The OFL license texts travel with the portable ZIP and installer under `licenses/`. Rune's built-in Inter
fallbacks and unused weights are not linked (Rune is built with `default-features = false` / `embedded-fonts`
off); the brand artwork in `branding/` is original RustyCorder work (MIT OR Apache-2.0, inspired by the
RustyTerm "Navy & Azure" family and omsoft.com.mx's deep-blue palette; no third-party trademark is included).

## UI framework

- **Rune** (`https://github.com/anomalyco/rune`, MIT) — pinned in `apps/desktop/Cargo.toml` to a reviewed
  `dev` commit `fe9b5cfd5409a32d66958d3ecad4645197ae2c75` (ADR-0002, ADR-0005). Its full crate tree is in
  `Cargo.lock` and checked by `cargo deny`.

## Rust crates

Direct dependencies are listed in the workspace `Cargo.toml` files and locked in `Cargo.lock`. License
allowlist and source policy live in `deny.toml` (MIT, Apache-2.0, BSD, ISC, Zlib, MPL-2.0, OFL-1.1,
Unicode-3.0, BSL-1.0, CC0-1.0, …). `cargo deny check` + `cargo audit` are the gates; advisories and
licenses are triaged per ADR-0005.

## Notices for redistributors

- Keep the MIT/Apache license texts, `OFL-JetBrainsMono.txt` and the FFmpeg notice together with any
  binary redistribution.
- If you replace the bundled FFmpeg, update `licenses/FFMPEG-NOTICE.txt` and `ffmpeg-info.txt` to reflect
  the actual build and its source/license.
