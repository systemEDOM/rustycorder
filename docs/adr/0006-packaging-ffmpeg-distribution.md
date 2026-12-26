# ADR-0006 — Packaging, distribution and FFmpeg sidecar

- **Status:** Accepted with gate — the exact FFmpeg build (LGPL vs GPL) and its hash are chosen in M0-S5.
- **Date:** 2026-12-25
- **Related:** `docs/data-formats.md` §1, `docs/architecture.md` §11, `docs/testing.md` §6, `PLAN.md` M0-S5, M5-01

## Context

Rustycorder must be both **portable** (unzip and run, data beside the exe) and **installable** (normal Windows
app for non-technical users), with no admin rights, no backend, and a predictable way to locate its FFmpeg
sidecars. The app needs FFmpeg 9.x (`ddagrab`, hardware encoders, AAC) which is a separate multi-hundred-MB
executable under LGPLv2.1+/GPLv3 depending on the build. Unsigned binaries trigger SmartScreen warnings until
reputation is earned; code-signing certificates cost money and are a later concern.

## Decision

1. **Two artifacts per release** produced by `scripts/package-windows.ps1` from a clean tag:
   - **Portable ZIP** `rustycorder-<ver>-windows-x64.zip`: `rustycorder.exe`, `ffmpeg/ffmpeg.exe`,
     `ffmpeg/ffprobe.exe`, `portable.txt`, `README.md`, `CHANGELOG.md`, `licenses/` (our MIT/Apache + FFmpeg
     license + third-party notices), `docs/` highlights.
   - **Per-user installer** `rustycorder-<ver>-windows-x64-setup.exe` built with **Inno Setup** (same approach
     as sibling RustyTerm): `PrivilegesRequired=lowest`, `DefaultDirName={localappdata}\Programs\Rustycorder`,
     Start Menu shortcut, optional desktop icon, `.rcproj` file association (per-user `HKCU`), uninstaller that
     never touches the user's library/data folders. LZMA2 compression; silent-install friendly for smoke tests.
   - `SHA256SUMS.txt` lists both artifacts (+ raw exe for the M6 updater payload).
2. **Data locations:** installed builds store DB/cache/logs in `%LOCALAPPDATA%\Rustycorder\`; the library is
   user-configurable and defaults to `%USERPROFILE%\Videos\Rustycorder\`. Portable mode (marker `portable.txt`
   beside the exe, or a writable `data\` folder beside the exe) puts DB/cache/logs in `<exe_dir>\data\` and the
   library by default in `<data_dir>\library\`. `RUSTYCORDER_DATA_DIR` overrides for tests/dev only. Rationale:
   `%LOCALAPPDATA%` is never roamed/synced (SQLite WAL is unsafe on network/OneDrive folders) and the install
   directory stays writable by the user (needed for the M6 self-update rename).
3. **FFmpeg sidecar resolution order:** bundled `ffmpeg\{ffmpeg,ffprobe}.exe` beside the exe → user-configured
   path in Settings → `PATH`. The resolved binary is version-checked (≥ pinned major) and encoder-probed; the
   UI shows which FFmpeg/encoder is in use and surfaces missing/incompatible states with a fix action.
4. **FFmpeg build choice (S5):** prefer a pinned **LGPL** 9.x build (e.g. BtbN `win64-lgpl`) if it provides
   `h264_nvenc`, `h264_amf`, `h264_qsv` and a usable `h264_mf` software fallback, because it minimizes
   redistribution obligations. If S5 shows `h264_mf` is unusable as the software fallback, bundle a pinned
   **GPL** build (e.g. gyan.dev full with `libx264`) instead and ship its license text plus a written offer /
   source link. Either way: FFmpeg is invoked as a separate executable (not linked), stays unmodified, is
   recorded in `docs/third-party.md` (version, source URL, SHA-256, size, license) and the package script
   verifies its hash before bundling. Users may always point Settings to their own FFmpeg.
5. **No auto-update in v0.1** (M6, ADR-0007). **No code signing in v0.1:** releases are unsigned and documented
   as such (SmartScreen may warn); signing (SignPath Foundation for OSS or Azure Trusted Signing) is a later
   improvement. Release artifacts include GitHub build provenance attestation and `SHA256SUMS.txt`.
6. **Release flow:** human tags `v<version>` on `main` matching `Cargo.toml` → `release.yml` (environment
   `release` with reviewer, least-privilege token) builds with MSVC on `windows-latest` → packages → smoke
   checks (portable `--headless shot`, silent install/launch/uninstall in a temp dir) → `gh release create`
   with artifacts, checksums and generated notes; the human publishes.
7. **Build profiles:** `release` = thin LTO, `codegen-units = 16`, `strip = true`, `panic = "abort"` (pragmatic
   on a 16 GB workstation; fat-LTO/PGO is a later optimization if budgets need it). A `release-quick`-style
   profile may be added for iteration. Debug builds are for development/tests only.

## Consequences

### Positive
- Users choose unzip-and-run or a normal install; both use the same runtime layout rules and FFmpeg lookup.
- Per-user install works without admin and keeps the exe writable for the future self-updater.
- FFmpeg licensing is explicit, versioned and verifiable; the app can always fall back to a user-provided build.

### Negative / costs
- Portable ZIP and installer grow by the FFmpeg binaries (roughly 80–200 MB compressed depending on the build).
- Unsigned releases will show SmartScreen warnings until signing is added.
- Two distribution formats + an installer script to keep tested (clean-directory smoke is mandatory).

## Alternatives considered

| Alternative | Why not |
|---|---|
| MSIX / Store packaging | Heavier tooling/signing requirements, sandbox restrictions for global hotkeys/tray/capture |
| Machine-wide installer requiring admin | Unnecessary privilege; complicates updates and `.iss` simplicity |
| Download FFmpeg on first run | Requires network on first use; offline-first promise broken; supply-chain/proxy variability. (Optional "descargar FFmpeg" helper is a possible later nicety.) |
| Link FFmpeg libraries | GPL/LGPL linkage complexity and build fragility; sidecar is simpler and matches the process architecture |
| Auto-update from day one | Security-sensitive feature; deferred to M6 with its own ADR and signing key (ADR-0007) |
