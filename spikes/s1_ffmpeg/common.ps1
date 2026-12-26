# Shared helpers for the M0-S1 FFmpeg spike. Dot-source this file.
$ErrorActionPreference = 'Stop'
$RepoRoot = (Resolve-Path (Join-Path $PSScriptRoot '..\..')).Path
$OutDir = Join-Path $RepoRoot 'target\spike-s1'
New-Item -ItemType Directory -Force -Path $OutDir | Out-Null

function Invoke-Proc {
    param(
        [string]$Exe,
        [string[]]$ArgList,
        [int]$TimeoutMs = 60000,
        [string]$StdinText = $null
    )
    $psi = [System.Diagnostics.ProcessStartInfo]::new()
    $psi.FileName = $Exe
    $psi.UseShellExecute = $false
    $psi.RedirectStandardOutput = $true
    $psi.RedirectStandardError = $true
    $psi.CreateNoWindow = $true
    $psi.RedirectStandardInput = ($null -ne $StdinText)
    foreach ($a in $ArgList) { $psi.ArgumentList.Add($a) }
    $p = [System.Diagnostics.Process]::new()
    $p.StartInfo = $psi
    $sw = [System.Diagnostics.Stopwatch]::StartNew()
    [void]$p.Start()
    if ($null -ne $StdinText) {
        $p.StandardInput.Write($StdinText)
        $p.StandardInput.Flush()
    }
    $outTask = $p.StandardOutput.ReadToEndAsync()
    $errTask = $p.StandardError.ReadToEndAsync()
    $exited = $p.WaitForExit($TimeoutMs)
    if (-not $exited) {
        try { $p.Kill($true) } catch {}
        $sw.Stop()
        return [pscustomobject]@{ Exit = -999; TimedOut = $true; Ms = [math]::Round($sw.Elapsed.TotalMilliseconds); Out = ''; Err = 'TIMEOUT' }
    }
    $sw.Stop()
    return [pscustomobject]@{
        Exit = $p.ExitCode; TimedOut = $false; Ms = [math]::Round($sw.Elapsed.TotalMilliseconds)
        Out = $outTask.GetAwaiter().GetResult(); Err = $errTask.GetAwaiter().GetResult()
    }
}

function Get-FfprobeJson {
    param([string]$Path)
    $r = Invoke-Proc -Exe 'ffprobe' -ArgList @('-v', 'error', '-show_format', '-show_streams', '-of', 'json', $Path) -TimeoutMs 15000
    if ($r.Exit -ne 0) { return $null }
    return ($r.Out | ConvertFrom-Json)
}

# Runs a process to completion while polling CPU time. Supports timed stdin ("q" test) and forced kill.
function Invoke-Record {
    param(
        [string]$Exe = 'ffmpeg',
        [string[]]$ArgList,
        [int]$TimeoutMs = 120000,
        [int]$KillAfterMs = 0,
        [int]$StdinAfterMs = -1,
        [string]$StdinText = '',
        [int]$StdinCloseAfterMs = -1
    )
    $psi = [System.Diagnostics.ProcessStartInfo]::new()
    $psi.FileName = $Exe
    $psi.UseShellExecute = $false
    $psi.RedirectStandardOutput = $true
    $psi.RedirectStandardError = $true
    $psi.RedirectStandardInput = ($StdinAfterMs -ge 0 -or $StdinCloseAfterMs -ge 0)
    $psi.CreateNoWindow = $true
    foreach ($a in $ArgList) { $psi.ArgumentList.Add($a) }
    $p = [System.Diagnostics.Process]::new()
    $p.StartInfo = $psi
    $sw = [System.Diagnostics.Stopwatch]::StartNew()
    [void]$p.Start()
    $outTask = $p.StandardOutput.ReadToEndAsync()
    $errTask = $p.StandardError.ReadToEndAsync()
    $cpu = 0.0; $killed = $false; $stdinSent = $false
    $stdinClosed = $false
    while (-not $p.WaitForExit(100)) {
        try { $p.Refresh(); $cpu = [math]::Max($cpu, $p.TotalProcessorTime.TotalSeconds) } catch {}
        $ms = $sw.ElapsedMilliseconds
        if ($KillAfterMs -gt 0 -and -not $killed -and $ms -ge $KillAfterMs) {
            try { $p.Kill($true) } catch {}
            $killed = $true
        }
        if ($StdinAfterMs -ge 0 -and -not $stdinSent -and $ms -ge $StdinAfterMs) {
            try { $p.StandardInput.Write($StdinText); $p.StandardInput.Flush() } catch {}
            $stdinSent = $true
        }
        if ($StdinCloseAfterMs -ge 0 -and -not $stdinClosed -and $ms -ge $StdinCloseAfterMs) {
            try { $p.StandardInput.Close() } catch {}
            $stdinClosed = $true
        }
        if ($ms -ge $TimeoutMs) { try { $p.Kill($true) } catch {}; $killed = $true; break }
    }
    try { $p.WaitForExit() } catch {}
    $sw.Stop()
    try { $cpu = [math]::Max($cpu, $p.TotalProcessorTime.TotalSeconds) } catch {}
    return [pscustomobject]@{
        Exit = if ($killed) { -999 } else { $p.ExitCode }; Killed = $killed
        WallMs = [math]::Round($sw.Elapsed.TotalMilliseconds); CpuSec = [math]::Round($cpu, 2)
        Out = $outTask.GetAwaiter().GetResult(); Err = $errTask.GetAwaiter().GetResult()
    }
}

function Get-VideoFacts {
    # MKV streams carry no duration/nb_frames, so count decoded frames and read format duration.
    param([string]$Path)
    $r = Invoke-Proc -Exe 'ffprobe' -TimeoutMs 60000 -ArgList @(
        '-v', 'error', '-count_frames', '-select_streams', 'v:0', '-show_entries',
        'stream=codec_name,width,height,pix_fmt,avg_frame_rate,r_frame_rate,nb_read_frames:format=duration,size', '-of', 'json', $Path)
    if ($r.Exit -ne 0) { return $null }
    $j = $r.Out | ConvertFrom-Json
    $s = $j.streams[0]
    return [pscustomobject]@{
        Codec = $s.codec_name; W = $s.width; H = $s.height; Pix = $s.pix_fmt
        Dur = [math]::Round([double]$j.format.duration, 3); Frames = $s.nb_read_frames
        Rate = $s.avg_frame_rate; Bytes = [long]$j.format.size
    }
}

function Format-Bytes {
    param([long]$Bytes)
    if ($Bytes -ge 1MB) { return ('{0:N2} MB' -f ($Bytes / 1MB)) }
    return ('{0:N0} KB' -f ($Bytes / 1KB))
}
