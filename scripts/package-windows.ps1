param(
    [string]$Version = "0.1.0",
    [string]$FfmpegDir = "",
    [string]$TargetDir = "",
    [switch]$SkipBuild,
    [switch]$SkipInstaller
)

# Builds and packages the Windows x64 release assets for Rustycorder (docs/adr/0006):
#   dist\rustycorder-<ver>-windows-x64.zip         portable ZIP (exe + ffmpeg\ + portable.txt + licenses)
#   dist\rustycorder-<ver>-windows-x64.exe         raw binary (future updater payload / single exe)
#   dist\rustycorder-<ver>-windows-x64-setup.exe   per-user Inno Setup installer (when ISCC is available)
#   dist\SHA256SUMS.txt                            checksums of the assets above
#
# FFmpeg is an external, unmodified sidecar (never linked). Resolution order when packaging:
#   -FfmpegDir <dir>  ->  ffmpeg.exe/ffprobe.exe on PATH.
# Version and SHA-256 of the bundled binaries are printed and written to dist\ffmpeg-info.txt.
#
# Usage (from the repo root, after `. .\scripts\dev-env.ps1`):
#   powershell -NoProfile -ExecutionPolicy Bypass -File scripts/package-windows.ps1 -Version 0.1.0

$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
Set-Location $root

$Version = ($Version.TrimStart('v')) -replace '\+.*$', ''
if (-not $Version) { throw "Version must not be empty" }

if (-not $SkipBuild) {
    Write-Host "Building release binary (lean Rune features, thin LTO; Rune is large, this can take a while)..."
    # --no-default-features drops the app's `tooling` default feature (Rune devtools/headless stack).
    cargo build --release --locked -p rustycorder --no-default-features
    if ($LASTEXITCODE -ne 0) { throw "cargo build --release failed" }
}

# Cargo target directory: explicit param, then CARGO_TARGET_DIR (shared artifacts), then .\target.
$targetDir = if ($TargetDir) { $TargetDir } elseif ($env:CARGO_TARGET_DIR) { $env:CARGO_TARGET_DIR } else { Join-Path $root 'target' }
$exe = Join-Path $targetDir 'release\rustycorder.exe'
if (-not (Test-Path -LiteralPath $exe)) { throw "release binary not found: $exe (run without -SkipBuild first)" }

function Resolve-Tool([string]$Name) {
    if ($FfmpegDir) {
        $candidate = Join-Path $FfmpegDir $Name
        if (Test-Path -LiteralPath $candidate) { return (Resolve-Path -LiteralPath $candidate).Path }
    }
    $cmd = Get-Command $Name -ErrorAction SilentlyContinue
    if ($cmd) { return $cmd.Source }
    throw "$Name was not found (pass -FfmpegDir <dir containing ffmpeg.exe and ffprobe.exe> or put it on PATH)"
}

$ffmpeg = Resolve-Tool 'ffmpeg.exe'
$ffprobe = Resolve-Tool 'ffprobe.exe'
$ffmpegVersionLine = (& $ffmpeg -hide_banner -version | Select-Object -First 1)
if ($LASTEXITCODE -ne 0) { throw "ffmpeg -version failed: $ffmpeg" }
if ($ffmpegVersionLine -notmatch 'ffmpeg version (\d+)') { throw "unexpected ffmpeg version output: $ffmpegVersionLine" }
$ffmpegMajor = [int]$Matches[1]
if ($ffmpegMajor -lt 9) { throw "FFmpeg 9+ is required to bundle (found: $ffmpegVersionLine)" }

function Get-Sha256Hex([string]$Path) {
    (Get-FileHash -LiteralPath $Path -Algorithm SHA256).Hash.ToLowerInvariant()
}

$dist = Join-Path $root 'dist'
$pkgRoot = Join-Path $root 'target\package'
$pkgCache = Join-Path $pkgRoot 'ffmpeg'
$stageExeDir = Join-Path $pkgRoot 'stage'
New-Item -ItemType Directory -Force -Path $dist, $pkgCache, $stageExeDir | Out-Null
Copy-Item -LiteralPath $exe (Join-Path $stageExeDir 'rustycorder.exe') -Force
Copy-Item -LiteralPath $ffmpeg (Join-Path $pkgCache 'ffmpeg.exe') -Force
Copy-Item -LiteralPath $ffprobe (Join-Path $pkgCache 'ffprobe.exe') -Force

$ffmpegInfo = @(
    "FFmpeg bundled with Rustycorder $Version (external executable, never linked)",
    "version: $ffmpegVersionLine",
    "ffmpeg.exe sha256: $(Get-Sha256Hex $ffmpeg) ($((Get-Item $ffmpeg).Length) bytes)",
    "ffprobe.exe sha256: $(Get-Sha256Hex $ffprobe) ($((Get-Item $ffprobe).Length) bytes)",
    "License/source: see licenses\FFMPEG-NOTICE.txt"
)
$utf8NoBom = New-Object System.Text.UTF8Encoding($false)
[System.IO.File]::WriteAllText((Join-Path $dist 'ffmpeg-info.txt'), (($ffmpegInfo -join "`n") + "`n"), $utf8NoBom)

$stageName = "rustycorder-$Version-windows-x64"
$stage = Join-Path $dist $stageName
$zip = Join-Path $dist "$stageName.zip"
$assetExe = Join-Path $dist "$stageName.exe"
$setup = Join-Path $dist "$stageName-setup.exe"
$sums = Join-Path $dist 'SHA256SUMS.txt'

foreach ($p in @($stage, $zip, $assetExe, $setup)) {
    if (Test-Path -LiteralPath $p) { Remove-Item -LiteralPath $p -Recurse -Force }
}

# --- Portable ZIP -------------------------------------------------------------------------
New-Item -ItemType Directory -Force -Path $stage, (Join-Path $stage 'ffmpeg'), (Join-Path $stage 'licenses'), (Join-Path $stage 'docs') | Out-Null
Copy-Item -LiteralPath $exe (Join-Path $stage 'rustycorder.exe')
Copy-Item -LiteralPath (Join-Path $pkgCache 'ffmpeg.exe') (Join-Path $stage 'ffmpeg\ffmpeg.exe') -Force
Copy-Item -LiteralPath (Join-Path $pkgCache 'ffprobe.exe') (Join-Path $stage 'ffmpeg\ffprobe.exe') -Force
# Marker: portable mode keeps DB/cache/logs and the default library beside the exe (docs/data-formats.md §1).
Set-Content -LiteralPath (Join-Path $stage 'portable.txt') -Value "Rustycorder portable mode: data lives in .\data\ beside this file." -Encoding ascii

foreach ($f in 'README.md', 'CHANGELOG.md', 'LICENSE-MIT', 'LICENSE-APACHE') {
    if (Test-Path (Join-Path $root $f)) { Copy-Item (Join-Path $root $f) $stage }
}
foreach ($f in 'architecture.md', 'data-formats.md', 'security.md', 'ux-spec.md', 'third-party.md') {
    $src = Join-Path $root "docs\$f"
    if (Test-Path $src) { Copy-Item $src (Join-Path $stage 'docs') }
}
foreach ($f in 'LICENSE-MIT', 'LICENSE-APACHE') {
    if (Test-Path (Join-Path $root $f)) { Copy-Item (Join-Path $root $f) (Join-Path $stage 'licenses') }
}
# Brand assets (guide, tokens, favicon, icon and logo families) ride along in the portable ZIP.
$brandSrc = Join-Path $root 'branding'
if (Test-Path -LiteralPath $brandSrc) {
    $brandDst = Join-Path $stage 'branding'
    New-Item -ItemType Directory -Force -Path $brandDst | Out-Null
    foreach ($pattern in 'brand-guide.md', 'tokens.json', 'favicon.ico', 'icon-*.png', 'logo-*.png') {
        Get-ChildItem -Path (Join-Path $brandSrc $pattern) -File -ErrorAction SilentlyContinue | ForEach-Object {
            Copy-Item -LiteralPath $_.FullName (Join-Path $brandDst $_.Name) -Force
        }
    }
}
$fontLicenses = Join-Path $root 'apps\desktop\assets\fonts\OFL-*.txt'
Get-ChildItem -Path $fontLicenses -ErrorAction SilentlyContinue | ForEach-Object {
    Copy-Item -LiteralPath $_.FullName (Join-Path $stage 'licenses') -Force
}
if (Test-Path (Join-Path $root 'docs\third-party.md')) {
    Copy-Item (Join-Path $root 'docs\third-party.md') (Join-Path $stage 'licenses\third-party.md') -Force
}
$ffmpegNotice = @"
FFmpeg is bundled as an unmodified, separate executable (ffmpeg\ffmpeg.exe, ffmpeg\ffprobe.exe).
It is never linked into rustycorder.exe; Rustycorder invokes it as an external process.

Bundled build: $ffmpegVersionLine
Upstream project and source: https://ffmpeg.org/  (source downloads: https://ffmpeg.org/download.html)
Build origin (gyan.dev full build): https://www.gyan.dev/ffmpeg/builds/
License of this build: GNU General Public License v3 (the full build enables GPL components such as libx264).
The corresponding source for the bundled binaries is available from the build origin and ffmpeg.org.
Anyone may instead point Rustycorder (Settings / ffmpeg.path) to a different FFmpeg 9+ build, including LGPL builds.

See docs/third-party.md for details and the exact binary hashes (dist\ffmpeg-info.txt).
"@
[System.IO.File]::WriteAllText((Join-Path $stage 'licenses\FFMPEG-NOTICE.txt'), $ffmpegNotice, $utf8NoBom)

$readmeFirst = @"
Rustycorder $Version (Windows x64, portable)
Built: $(Get-Date -Format 'yyyy-MM-dd')

Run rustycorder.exe. This folder is self-contained: the database, thumbnails, logs and the default
library live under .\data\ beside the exe (portable mode, marker portable.txt). FFmpeg 9 is bundled
in .\ffmpeg\ and used automatically (never linked, external process).
This build is unsigned (SmartScreen may warn). See docs\ and licenses\ for documentation and notices.
"@
[System.IO.File]::WriteAllText((Join-Path $stage 'README-FIRST.txt'), $readmeFirst, $utf8NoBom)

Compress-Archive -Path (Join-Path $stage '*') -DestinationPath $zip -CompressionLevel Optimal -Force
Remove-Item -LiteralPath $stage -Recurse -Force

# --- Raw release binary (future updater payload) -----------------------------------------
Copy-Item -LiteralPath $exe $assetExe -Force

# --- Per-user Inno Setup installer (optional locally, required in release CI) -------------
function Find-Iscc {
    $cmd = Get-Command 'ISCC.exe' -ErrorAction SilentlyContinue
    if ($cmd) { return $cmd.Source }
    $candidates = @()
    if ($env:USERPROFILE) {
        $candidates += (Join-Path $env:USERPROFILE 'scoop\apps\inno-setup\current\ISCC.exe')
        $candidates += (Join-Path $env:USERPROFILE 'scoop\shims\iscc.exe')
    }
    if ($env:LOCALAPPDATA) {
        $candidates += (Join-Path $env:LOCALAPPDATA 'Programs\Inno Setup 6\ISCC.exe')
        $candidates += (Join-Path $env:LOCALAPPDATA 'Programs\Inno Setup 7\ISCC.exe')
    }
    if (${env:ProgramFiles(x86)}) {
        $candidates += (Join-Path ${env:ProgramFiles(x86)} 'Inno Setup 6\ISCC.exe')
        $candidates += (Join-Path ${env:ProgramFiles(x86)} 'Inno Setup 7\ISCC.exe')
    }
    if ($env:ProgramFiles) {
        $candidates += (Join-Path $env:ProgramFiles 'Inno Setup 6\ISCC.exe')
        $candidates += (Join-Path $env:ProgramFiles 'Inno Setup 7\ISCC.exe')
    }
    foreach ($c in $candidates) {
        if ($c -and (Test-Path -LiteralPath $c)) { return $c }
    }
    return $null
}

if (-not $SkipInstaller) {
    $iscc = Find-Iscc
    if ($iscc) {
        $iss = Join-Path $root 'installers\windows\rustycorder.iss'
        if (-not (Test-Path -LiteralPath $iss)) { throw "installer script not found: $iss" }
        Write-Host "Compiling installer with $iscc ..."
        & $iscc "/DAppVersion=$Version" $iss
        if ($LASTEXITCODE -ne 0) { throw "Inno Setup compilation failed (ISCC exit code $LASTEXITCODE)" }
        if (-not (Test-Path -LiteralPath $setup)) { throw "installer was not produced: $setup" }
    } else {
        Write-Warning "ISCC.exe (Inno Setup 6+) not found; skipping $setup (install with: scoop bucket add extras; scoop install extras/inno-setup)"
    }
}

# --- Combined checksums --------------------------------------------------------------------
$assets = @($assetExe, $zip, $setup) | Where-Object { Test-Path -LiteralPath $_ } | Sort-Object { Split-Path -Leaf $_ }
$lines = foreach ($a in $assets) { "$(Get-Sha256Hex $a)  $(Split-Path -Leaf $a)" }
[System.IO.File]::WriteAllText($sums, (($lines -join "`n") + "`n"), $utf8NoBom)

Write-Host ''
Write-Host 'Packaged Windows assets:'
foreach ($a in $assets) {
    $sizeMb = [math]::Round((Get-Item -LiteralPath $a).Length / 1MB, 1)
    Write-Host ("  {0}  ({1} MB)" -f (Split-Path -Leaf $a), $sizeMb)
}
Write-Host "FFmpeg bundled: $ffmpegVersionLine"
Write-Host "Checksums: $sums"
foreach ($line in $lines) { Write-Host "  $line" }
