# Fast local gate for Rustycorder (docs/testing.md §4).
# Full gate: formatting, clippy, architecture checks, tests, doctests.
# cargo-deny runs when available; install it for the complete gate.
$ErrorActionPreference = 'Stop'
Set-Location (Split-Path -Parent $PSScriptRoot)

function Invoke-Step([string]$name, [scriptblock]$cmd) {
    Write-Host "== $name" -ForegroundColor Cyan
    & $cmd
    if ($LASTEXITCODE -ne 0) {
        Write-Host "verify: FAILED at '$name' (exit $LASTEXITCODE)" -ForegroundColor Red
        exit $LASTEXITCODE
    }
}

Invoke-Step 'fmt-check' { cargo fmt --all -- --check }
Invoke-Step 'clippy' { cargo clippy --all-targets -- -D warnings }
Invoke-Step 'arch' { & powershell -NoProfile -ExecutionPolicy Bypass -File scripts/check-arch.ps1 }
Invoke-Step 'test' { cargo test --all-targets }
Invoke-Step 'test-doc' { cargo test --doc }
if (Get-Command cargo-deny -ErrorAction SilentlyContinue) {
    Invoke-Step 'deny' { cargo deny check }
} else {
    Write-Host '== deny (SKIPPED: cargo-deny not installed; run `cargo install cargo-deny` for the full gate)' -ForegroundColor Yellow
}
Write-Host 'verify: OK' -ForegroundColor Green
