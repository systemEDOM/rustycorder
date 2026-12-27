param(
    [string]$Exe = "",
    [int]$LavfiSeconds = 5,
    [int]$RealSeconds = 8,
    [switch]$IncludeReal,
    [switch]$SkipLavfi
)

# Headless benchmark/smoke harness for RustyCorder (docs/performance.md §4).
# Runs the release binary with --headless in an isolated data profile (target\bench) and records
# the JSON summaries + wall times to target\bench\results.csv. It never touches the real profile.
#
# Usage (from the repo root, after `. .\scripts\dev-env.ps1` and a release build):
#   powershell -NoProfile -ExecutionPolicy Bypass -File scripts/bench.ps1 -IncludeReal
#
# Without -IncludeReal the real screen/microphone is never opened (safe on CI/unattended hosts).

$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
Set-Location $root

if (-not $Exe) {
    $targetDir = if ($env:CARGO_TARGET_DIR) { $env:CARGO_TARGET_DIR } else { Join-Path $root 'target' }
    $Exe = Join-Path $targetDir 'release\rustycorder.exe'
}
if (-not (Test-Path -LiteralPath $Exe)) { throw "release binary not found: $Exe (run `cargo build --release -p rustycorder --no-default-features` or `just build` first)" }

$benchDir = Join-Path $root 'target\bench'
New-Item -ItemType Directory -Force -Path $benchDir | Out-Null
$csv = Join-Path $benchDir 'results.csv'
if (-not (Test-Path -LiteralPath $csv)) {
    'scenario,ok,wall_ms,requested_seconds,duration_ms,width,height,fps,vcodec,acodec,bytes' | Set-Content -LiteralPath $csv -Encoding ascii
}

function Invoke-Headless {
    param([string]$Scenario, [string[]]$Arguments, [string]$DataDir)
    $sw = [System.Diagnostics.Stopwatch]::StartNew()
    $old = $env:RUSTYCORDER_DATA_DIR
    $env:RUSTYCORDER_DATA_DIR = $DataDir
    try {
        $output = & $Exe --headless @Arguments 2>$null
        $code = $LASTEXITCODE
    } finally {
        if ($null -eq $old) { Remove-Item Env:RUSTYCORDER_DATA_DIR -ErrorAction SilentlyContinue } else { $env:RUSTYCORDER_DATA_DIR = $old }
    }
    $sw.Stop()
    $json = $null
    if ($output) {
        $text = ($output | Select-Object -Last 1)
        try { $json = $text | ConvertFrom-Json } catch { $json = $null }
    }
    $ok = ($code -eq 0)
    $row = if ($json) {
        [pscustomobject]@{
            scenario = $Scenario; ok = $ok; wall_ms = [int]$sw.ElapsedMilliseconds
            requested_seconds = $json.requested_seconds; duration_ms = $json.duration_ms; width = $json.width
            height = $json.height; fps = $json.fps; vcodec = $json.vcodec; acodec = $json.acodec; bytes = $json.bytes
        }
    } else {
        [pscustomobject]@{ scenario = $Scenario; ok = $ok; wall_ms = [int]$sw.ElapsedMilliseconds }
    }
    $row | ConvertTo-Csv -NoTypeInformation | Select-Object -Skip 1 | Add-Content -LiteralPath $csv -Encoding ascii
    Write-Host ("[{0}] ok={1} wall={2} ms {3}" -f $Scenario, $ok, $sw.ElapsedMilliseconds, $(if ($json) { "dur=$($json.duration_ms)ms $($json.width)x$($json.height) $($json.vcodec)/$($json.acodec) bytes=$($json.bytes)" } else { '' }))
    if (-not $ok) { Write-Warning "scenario $Scenario failed (exit $code)" }
}

$stamp = Get-Date -Format 'yyyyMMdd-HHmmss'
if (-not $SkipLavfi) {
    $data = Join-Path $benchDir "lavfi-$stamp"
    Invoke-Headless 'lavfi-640x360-30fps-aac' @('record', '--lavfi', '--lavfi-audio', '--seconds', "$LavfiSeconds", '--out', (Join-Path $benchDir "lavfi-$stamp.mp4"), '--data-dir', $data) $data
    Invoke-Headless 'shot? (skipped in lavfi mode)' @('library', '--data-dir', $data) $data
}
if ($IncludeReal) {
    $data = Join-Path $benchDir "real-$stamp"
    Invoke-Headless "real-monitor0-${RealSeconds}s-mic-default" @('record', '--monitor', '0', '--seconds', "$RealSeconds", '--mic', 'default', '--out', (Join-Path $benchDir "real-$stamp.mp4"), '--data-dir', $data) $data
    $shotData = Join-Path $benchDir "shot-$stamp"
    Invoke-Headless 'shot-monitor0' @('shot', '--monitor', '0', '--out', (Join-Path $benchDir "shot-$stamp.png"), '--data-dir', $shotData) $shotData
}
Write-Host "Results appended to $csv"
