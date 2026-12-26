# gfxcapture follow-up spike (FFmpeg 9.0.2): both monitors, region crop, fps, CPU.
# Usage: powershell -NoProfile -ExecutionPolicy Bypass -File spikes/s1_ffmpeg/gfxcapture-test.ps1
$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent (Split-Path -Parent $PSScriptRoot)
$out = Join-Path $root 'target\spike-s1\gfx'
New-Item -ItemType Directory -Force -Path $out | Out-Null

function Invoke-Capture {
    param([string]$Name, [string]$FilterIn, [string]$Encoder, [int]$Seconds = 5, [string]$ExtraIn = '')
    $file = Join-Path $out "$Name.mkv"
    Remove-Item -Force -ErrorAction SilentlyContinue $file
    $ExtraOut = '-pix_fmt yuv420p'
    $argsLine = "-hide_banner -loglevel error -y $ExtraIn -filter_complex `"$FilterIn,hwdownload,format=bgra,format=yuv420p`" -c:v $Encoder $ExtraOut -an -flush_packets 1 -f matroska `"$file`""
    $psi = [System.Diagnostics.ProcessStartInfo]::new()
    $psi.FileName = 'ffmpeg'
    $psi.Arguments = $argsLine
    $psi.UseShellExecute = $false
    $psi.RedirectStandardInput = $true
    $psi.RedirectStandardOutput = $true
    $psi.RedirectStandardError = $true
    $psi.CreateNoWindow = $true
    $p = [System.Diagnostics.Process]::new()
    $p.StartInfo = $psi
    $cpu0 = $null
    $sw = [System.Diagnostics.Stopwatch]::StartNew()
    [void]$p.Start()
    $outTask = $p.StandardOutput.ReadToEndAsync()
    $errTask = $p.StandardError.ReadToEndAsync()
    Start-Sleep -Milliseconds 400
    if (-not $p.HasExited) { try { $cpu0 = $p.TotalProcessorTime } catch {} }
    Start-Sleep -Seconds $Seconds
    $cpuSec = $null
    if (-not $p.HasExited) {
        try { $cpuSec = ($p.TotalProcessorTime - $cpu0).TotalSeconds } catch {}
        $p.StandardInput.WriteLine('q')
        $p.StandardInput.Close()
        if (-not $p.WaitForExit(8000)) { $p.Kill(); $p.WaitForExit(3000) }
    }
    $sw.Stop()
    $exit = $p.ExitCode
    $err = $errTask.GetAwaiter().GetResult().Trim()
    $stdout = $outTask.GetAwaiter().GetResult()
    $facts = ''
    if (Test-Path $file) {
        $bytes = (Get-Item $file).Length
        $pj = & ffprobe -v error -select_streams v:0 -count_frames -show_entries stream=codec_name,width,height,avg_frame_rate,nb_read_frames -show_entries format=duration -of json $file | ConvertFrom-Json
        $s = $pj.streams[0]
        $lastFps = ($stdout -split "`n" | Where-Object { $_ -match '^fps=' } | Select-Object -Last 1)
        $drops = ($stdout -split "`n" | Where-Object { $_ -match '^drop_frames=' } | Select-Object -Last 1)
        $facts = "size=$([math]::Round($bytes/1KB))KB codec=$($s.codec_name) $($s.width)x$($s.height) $($s.avg_frame_rate) frames=$($s.nb_read_frames) dur=$($pj.format.duration) $lastFps $drops"
    }
    $cpuPct = if ($cpuSec -ne $null) { [math]::Round($cpuSec / $sw.Elapsed.TotalSeconds / 12 * 100, 1) } else { 'n/a' }
    Write-Host ("[{0}] exit={1} wall={2:n1}s cpu~{3}% {4}" -f $Name, $exit, $sw.Elapsed.TotalSeconds, $cpuPct, $facts)
    if ($err) { Write-Host ("   stderr: " + ($err -split "`n" | Select-Object -First 2 -join ' | ')) }
}

# Monitor probes (1 s quick, region + full)
Invoke-Capture 'm0-full' 'gfxcapture=monitor_idx=0:max_framerate=30:capture_cursor=1' 'h264_amf -quality balanced -rc qvbr -qvbr_quality_level 23 -g 60' 3
Invoke-Capture 'm1-full' 'gfxcapture=monitor_idx=1:max_framerate=30:capture_cursor=1' 'h264_nvenc -preset p4 -tune hq -rc vbr -cq 23 -b:v 0 -maxrate 20M -bufsize 40M -g 60' 3
# Region on monitor 1 (2560x1440): 640x360 at (100,100) => crop_left=100 crop_top=100 crop_right=2560-740=1820 crop_bottom=1440-460=980
Invoke-Capture 'm1-region' 'gfxcapture=monitor_idx=1:max_framerate=30:capture_cursor=1:crop_left=100:crop_top=100:crop_right=1820:crop_bottom=980' 'h264_nvenc -preset p4 -tune hq -rc vbr -cq 23 -b:v 0 -maxrate 20M -bufsize 40M -g 60' 3
# 30 fps full monitor 1 (5 s) + 60 fps
$script:ExtraOut = '-pix_fmt yuv420p'
Invoke-Capture 'm1-30fps' 'gfxcapture=monitor_idx=1:max_framerate=30:capture_cursor=1' 'h264_nvenc -preset p4 -tune hq -rc vbr -cq 23 -b:v 0 -maxrate 20M -bufsize 40M -g 60' 5
Invoke-Capture 'm1-60fps' 'gfxcapture=monitor_idx=1:max_framerate=60:capture_cursor=1' 'h264_nvenc -preset p4 -tune hq -rc vbr -cq 23 -b:v 0 -maxrate 20M -bufsize 40M -g 120' 5
# Monitor 0 (iGPU, AMF) 30 fps
Invoke-Capture 'm0-30fps' 'gfxcapture=monitor_idx=0:max_framerate=30:capture_cursor=1' 'h264_amf -quality balanced -rc qvbr -qvbr_quality_level 23 -g 60' 5
# Explicit D3D11 device variant on monitor 1
Invoke-Capture 'm1-hwdev' 'gfxcapture=monitor_idx=1:max_framerate=30:capture_cursor=1' 'h264_nvenc -preset p4 -tune hq -rc vbr -cq 23 -b:v 0 -maxrate 20M -bufsize 40M -g 60' 3 '-init_hw_device d3d11va=dx -filter_hw_device dx'
# Check whether monitor_idx=-2 (default) picks cursor monitor or errors
Invoke-Capture 'm-default' 'gfxcapture=max_framerate=30' 'h264_mf -rate_control quality -quality 70 -g 60' 3
