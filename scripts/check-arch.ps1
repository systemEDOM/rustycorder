# RustyCorder architecture guardrails.
#
# Best-effort static checks (NOT a sandbox):
#  - dependency direction and allowlists per crate (docs/architecture.md §3)
#  - single Rune pin, only in apps/desktop, full 40-hex rev from the Rune repo
#  - unsafe policy: no `unsafe` outside crates/rustycorder-capture/src/win
#
# Run from anywhere: powershell -NoProfile -ExecutionPolicy Bypass -File scripts/check-arch.ps1
$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
$errors = [System.Collections.Generic.List[string]]::new()

$allowed = @{
    'rustycorder-core'    = @('serde', 'uuid', 'thiserror')
    'rustycorder-store'   = @('rustycorder-core', 'rusqlite', 'rusqlite_migration', 'serde', 'serde_json', 'sha2', 'tempfile', 'thiserror', 'uuid', 'zip')
    'rustycorder-media'   = @('rustycorder-core', 'serde', 'serde_json', 'thiserror', 'windows')
    'rustycorder-capture' = @('rustycorder-core', 'serde', 'thiserror', 'png', 'wasapi', 'windows', 'interprocess')
    'rustycorder-app'     = @('rustycorder-core', 'rustycorder-store', 'rustycorder-media', 'rustycorder-capture', 'serde', 'serde_json', 'thiserror', 'uuid', 'sha2', 'interprocess', 'png')
    'rustycorder'         = @('rustycorder-core', 'rustycorder-app', 'rune')
}
$allowedDev = @('tempfile', 'serde_json', 'rustycorder-core', 'rustycorder-store', 'rustycorder-media', 'rustycorder-capture', 'rustycorder-app')
$banned = @('tokio', 'async-std', 'smol', 'reqwest', 'ureq', 'hyper', 'sqlx', 'rune', 'rusqlite', 'wasapi', 'windows', 'png', 'interprocess', 'rune-kit', 'gpui')

$manifestFiles = @()
$manifestFiles += Get-ChildItem (Join-Path $root 'crates') -Directory | ForEach-Object {
    $m = Join-Path $_.FullName 'Cargo.toml'
    if (Test-Path $m) { $m }
}
$appManifest = Join-Path $root 'apps\desktop\Cargo.toml'
if (Test-Path $appManifest) { $manifestFiles += $appManifest }

function Get-PackageName([string]$path, [string]$text) {
    $m = [regex]::Match($text, '(?m)^\s*name\s*=\s*"([^"]+)"')
    if (-not $m.Success) { throw "no package name in $path" }
    return $m.Groups[1].Value
}

foreach ($file in $manifestFiles) {
    $rel = $file.Substring($root.Length + 1)
    $text = Get-Content -Raw -LiteralPath $file
    $pkg = Get-PackageName $file $text
    if (-not $allowed.ContainsKey($pkg)) {
        $errors.Add("${rel}: package '$pkg' has no dependency allowlist entry in scripts/check-arch.ps1")
        continue
    }

    $section = ''
    $lineNo = 0
    foreach ($raw in ($text -split "`r?`n")) {
        $lineNo++
        $line = $raw.Trim()
        if ($line -match '^\[(.+)\]\s*$') { $section = $Matches[1].Trim(); continue }
        if ($line -match '^#' -or $line -eq '') { continue }
        if ($section -notmatch 'dependencies$') { continue }
        $dm = [regex]::Match($line, '^([A-Za-z0-9_-]+)\s*=')
        if (-not $dm.Success) { continue }
        $dep = $dm.Groups[1].Value
        if ($dep -eq 'rustycorder' -and $pkg -eq 'rustycorder') { continue } # package name line cannot reach here
        $isDev = $section -match 'dev-dependencies$'
        $isBuild = $section -match 'build-dependencies$'
        if ($isBuild) { $errors.Add("${rel}:${lineNo}: build-dependencies are not allowed ('$dep')"); continue }
        if ($isDev) {
            if ($allowedDev -notcontains $dep) { $errors.Add("${rel}:${lineNo}: dev-dependency '$dep' not in dev allowlist") }
            continue
        }
        if ($allowed[$pkg] -notcontains $dep) {
            $errors.Add("${rel}:${lineNo}: dependency '$dep' is not allowed for '$pkg' (docs/architecture.md §3)")
        }
        if ($banned -contains $dep -and $allowed[$pkg] -notcontains $dep) {
            $errors.Add("${rel}:${lineNo}: banned dependency '$dep'")
        }
        if ($dep -eq 'rune' -and $pkg -ne 'rustycorder') {
            $errors.Add("${rel}:${lineNo}: 'rune' may only be declared in apps/desktop")
        }
    }

    if ($pkg -ne 'rustycorder') {
        if ($text -match 'anomalyco/rune') { $errors.Add("${rel}: only apps/desktop may reference the Rune git repository") }
    } else {
        $pin = [regex]::Match($text, 'rune\s*=\s*\{[^}]*git\s*=\s*"https://github\.com/anomalyco/rune"[^}]*rev\s*=\s*"([0-9a-f]{40})"[^}]*\}')
        if (-not $pin.Success) {
            $errors.Add(${rel} + ": 'rune' must be pinned with git = 'https://github.com/anomalyco/rune' and a full 40-hex rev")
        }
        if ($text -match 'rune\s*=\s*\{[^}]*(branch|tag)\s*=') {
            $errors.Add("${rel}: 'rune' must be pinned by rev, never branch/tag")
        }
    }

    if ($pkg -in @('rustycorder-capture', 'rustycorder-media')) {
        if ($text -notmatch 'unsafe_code\s*=\s*"deny"') {
            $errors.Add(${rel} + ": $pkg must declare [lints.rust] unsafe_code = 'deny'")
        }
    } else {
        if ($text -match 'unsafe_code\s*=') {
            $errors.Add(${rel} + ': crates other than rustycorder-capture must inherit workspace unsafe_code = "forbid"')
        }
    }
}

# unsafe keyword scan in workspace sources (capture/src/win is the only allowed place).
$srcRoots = @()
$srcRoots += Get-ChildItem (Join-Path $root 'crates') -Directory | ForEach-Object { Join-Path $_.FullName 'src' }
$srcRoots += Join-Path $root 'apps\desktop\src'
$unsafePattern = '^\s*(?:pub(?:\([^)]*\))?\s+)?(?:unsafe\s+(?:fn|impl|trait|extern|\{)|(?:let|static)\s+[^=]*=\s*unsafe\s*\{|#\[allow\([^)]*unsafe_code)'
foreach ($dir in $srcRoots) {
    if (-not (Test-Path $dir)) { continue }
    Get-ChildItem $dir -Recurse -Filter *.rs -File | ForEach-Object {
        $rel = $_.FullName.Substring($root.Length + 1) -replace '\\', '/'
        $allowedUnsafe = ($rel -like 'crates/rustycorder-capture/src/win/*') -or ($rel -like 'crates/rustycorder-media/src/win/*')
        $n = 0
        foreach ($raw in (Get-Content -LiteralPath $_.FullName)) {
            $n++
            if ($raw.TrimStart().StartsWith('//')) { continue }
            if ($raw -match 'unsafe_code') { continue }
            if ($raw -match $unsafePattern) {
                if (-not $allowedUnsafe) {
                    $errors.Add("${rel}:${n}: unsafe code outside crates/rustycorder-capture/src/win/")
                } elseif ($raw -notmatch '#\[allow\(unsafe_code\)\]' -and $raw -notmatch 'unsafe_code') {
                    # In src/win each unsafe block must be preceded by a // SAFETY: comment.
                    $lines = Get-Content -LiteralPath $_.FullName
                    $ctx = ($lines[[Math]::Max(0, $n - 4)..($n - 1)] -join "`n")
                    if ($ctx -notmatch 'SAFETY:') {
                        $errors.Add("${rel}:${n}: unsafe block in src/win without a preceding // SAFETY: comment")
                    }
                }
            }
        }
    }
}

if ($errors.Count -gt 0) {
    Write-Host "check-arch: FAILED ($($errors.Count) problem(s))" -ForegroundColor Red
    $errors | ForEach-Object { Write-Host "  - $_" }
    exit 1
}
Write-Host "check-arch: OK ($($manifestFiles.Count) manifests checked)"
exit 0
