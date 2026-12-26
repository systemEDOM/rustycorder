# gfxcapture CFR follow-up: fps filter placement, frame counts, progress + q stop.
$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent (Split-Path -Parent $PSScriptRoot)
$out = Join-Path $root 'target\spike-s1\gfx'
New-Item -ItemType Directory -Force -Path $out | Out-Null

function Invoke-Capture {
    param([string]$Name, [string]$FilterComplex, [string]$Encoder, [int]$Seconds = 6)
    $file = Join-Path $out "$Name.mkv"
    Remove-Item -Force -ErrorAction SilentlyContinue $file
    $argsLine = "-hide_banner -loglevel error -progress pipe:1 -nostats -y -filter_complex `"$FilterComplex`" -map `"[v]`" -c:v $Encoder -pix_fmt yuv420p -g 60 -an -flush_packets 1 -f matroska `"$file`""
    $psi = [System.Diagnostics.ProcessStartInfo]::new()
    $psi.FileName = 'ffmpeg'; $psi.Arguments = $argsLine; $psi.UseShellExecute = $false
    $psi.RedirectStandardInput = $true; $psi.RedirectStandardOutput = $true; $psi.RedirectStandardError = $true; $psi.CreateNoWindow = $true
    $p = [System.Diagnostics.Process]::new(); $p.StartInfo = $psi
    $sw = [System.Diagnostics.Stopwatch]::StartNew(); [void]$p.Start()
    $outTask = $p.StandardOutput.ReadToEndAsync(); $errTask = $p.StandardError.ReadToEndAsync()
    Start-Sleep -Seconds $Seconds
    $p.StandardInput.WriteLine('q'); $p.StandardInput.Close()
    if (-not $p.WaitForExit(8000)) { $p.Kill(); $p.WaitForExit(3000) }
    $sw.Stop(); $exit = $p.ExitCode; $err = $errTask.GetAwaiter().GetResult().Trim(); $stdout = $outTask.GetAwaiter().GetResult()
    $facts = ''
    if ((Test-Path $file) -and (Get-Item $file).Length -gt 1000) {
        $pj = & ffprobe -v error -select_streams v:0 -count_frames -show_entries stream=codec_name,width,height,avg_frame_rate,nb_read_frames -show_entries format=duration -of json $file | ConvertFrom-Json
        $s = $pj.streams[0]
        $lastFps = (($stdout -split "`n" | Where-Object { $_ -match '^fps=' } | Select-Object -Last 1) -replace "`r", '')
        $dups = (($stdout -split "`n" | Where-Object { $_ -match '^dup_frames=' } | Select-Object -Last 1) -replace "`r", '')
        $drops = (($stdout -split "`n" | Where-Object { $_ -match '^drop_frames=' } | Select-Object -Last 1) -replace "`r", '')
        $progressEnd = ($stdout -match 'progress=end')
        $facts = "codec=$($s.codec_name) $($s.width)x$($s.height) avg=$($s.avg_frame_rate) frames=$($s.nb_read_frames) dur=$($pj.format.duration) $lastFps $dups $drops progress_end=$progressEnd"
    }
    Write-Host ("[{0}] exit={1} wall={2:n1}s {3}" -f $Name, $exit, $sw.Elapsed.TotalSeconds, $facts)
    if ($err) { Write-Host ("   stderr: " + ($err -split "`n" | Select-Object -First 2 -join ' | ')) }
}

$nv = '-preset p4 -tune hq -rc vbr -cq 23 -b:v 0 -maxrate 20M -bufsize 40M'
$amf = '-quality balanced -rc qvbr -qvbr_quality_level 23'
# fps after hwdownload (CPU bgra) then format yuv420p
Invoke-Capture 'm1-fps30-after' 'gfxcapture=monitor_idx=1:max_framerate=30:capture_cursor=1,hwdownload,format=bgra,fps=30,format=yuv420p[v]' "h264_nvenc $nv" 6
# fps directly on hw frames then hwdownload
Invoke-Capture 'm1-fps30-hw' 'gfxcapture=monitor_idx=1:max_framerate=30:capture_cursor=1,fps=30,hwdownload,format=bgra,format=yuv420p[v]' "h264_nvenc $nv" 6
# monitor 0 with fps after hwdownload, AMF
Invoke-Capture 'm0-fps30-after' 'gfxcapture=monitor_idx=0:max_framerate=30:capture_cursor=1,hwdownload,format=bgra,fps=30,format=yuv420p[v]' "h264_amf $amf" 6
# 60 fps monitor 1 with fps filter
Invoke-Capture 'm1-fps60-after' 'gfxcapture=monitor_idx=1:max_framerate=60:capture_cursor=1,hwdownload,format=bgra,fps=60,format=yuv420p[v]' "h264_nvenc -preset p4 -tune hq -rc vbr -cq 23 -b:v 0 -maxrate 30M -bufsize 60M -g 120" 6
# region + fps on monitor 1
Invoke-Capture 'm1-region-fps30' 'gfxcapture=monitor_idx=1:max_framerate=30:capture_cursor=1:crop_left=100:crop_top=100:crop_right=1820:crop_bottom=980,hwdownload,format=bgra,fps=30,format=yuv420p[v]' "h264_nvenc $nv" 5
