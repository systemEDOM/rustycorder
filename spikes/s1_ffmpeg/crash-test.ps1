# M0-S1 step 7: crash robustness (hard kill vs stdin "q" / EOF) for a ddagrab MKV recording.
param([string]$Encoder = 'h264_amf')
. (Join-Path $PSScriptRoot 'common.ps1')
$EncArgs = @{
    h264_nvenc = @('-c:v', 'h264_nvenc', '-preset', 'p4', '-tune', 'hq', '-rc', 'vbr', '-cq', '23', '-b:v', '0', '-maxrate', '20M', '-bufsize', '40M', '-g', '60')
    h264_amf   = @('-c:v', 'h264_amf', '-quality', 'balanced', '-rc', 'qvbr', '-qvbr_quality_level', '23', '-g', '60')
}
$filter = 'ddagrab=output_idx=0:framerate=30:draw_mouse=1,hwdownload,format=bgra,format=yuv420p'
function Describe([string]$Path) {
    if (-not (Test-Path $Path)) { return 'missing' }
    $v = Get-VideoFacts $Path
    if (-not $v) { return "size=$((Get-Item $Path).Length) unprobeable" }
    "dur=$($v.Dur) frames=$($v.Frames) codec=$($v.Codec) $($v.W)x$($v.H) sizeKB=$([math]::Round($v.Bytes/1KB))"
}
function BaseArgs([string]$Out, [bool]$Nostdin, [bool]$Flush) {
    $a = @('-hide_banner', '-loglevel', 'error', '-y')
    if ($Nostdin) { $a += '-nostdin' }
    $a += @('-filter_complex', $filter) + $EncArgs[$Encoder] + @('-pix_fmt', 'yuv420p', '-an')
    if ($Flush) { $a += @('-flush_packets', '1') }
    return $a + @($Out)
}

# 1a) Hard kill after ~4 s WITHOUT -flush_packets (default muxer buffering: expected 0 bytes).
$killDefault = Join-Path $OutDir 'kill-default.mkv'
Remove-Item -Force -ErrorAction SilentlyContinue $killDefault
$p = Start-Process -FilePath 'ffmpeg' -ArgumentList (BaseArgs $killDefault $true $false) -PassThru -WindowStyle Hidden
Start-Sleep -Milliseconds 4000
Stop-Process -Name ffmpeg -Force -ErrorAction SilentlyContinue
$p.WaitForExit(5000) | Out-Null
"kill -Force default (4 s):   $(Describe $killDefault)"

# 1b) Hard kill after ~4 s WITH -flush_packets 1 (Stop-Process -Force == TerminateProcess, like Job Object kill).
$killOut = Join-Path $OutDir 'kill.mkv'
Remove-Item -Force -ErrorAction SilentlyContinue $killOut
$p = Start-Process -FilePath 'ffmpeg' -ArgumentList (BaseArgs $killOut $true $true) -PassThru -WindowStyle Hidden
Start-Sleep -Milliseconds 4000
Stop-Process -Name ffmpeg -Force -ErrorAction SilentlyContinue
$p.WaitForExit(5000) | Out-Null
"kill -Force flush (4 s):     $(Describe $killOut)"
$rec = Join-Path $OutDir 'kill-recovered.mp4'
Remove-Item -Force -ErrorAction SilentlyContinue $rec
$rr = Invoke-Proc -Exe 'ffmpeg' -TimeoutMs 15000 -ArgList @('-hide_banner', '-loglevel', 'error', '-y', '-i', $killOut, '-c', 'copy', $rec)
"remux killed -> mp4:         exit=$($rr.Exit) $(if (Test-Path $rec) { $v = Get-VideoFacts $rec; "dur=$($v.Dur) frames=$($v.Frames) $($v.W)x$($v.H)" })"

# 2) Graceful "q" on stdin after ~4 s (no -nostdin, no -t).
$qOut = Join-Path $OutDir 'graceful-q.mkv'
Remove-Item -Force -ErrorAction SilentlyContinue $qOut
$r = Invoke-Record -ArgList (BaseArgs $qOut $false $true) -TimeoutMs 15000 -StdinAfterMs 4000 -StdinText "q`n"
"stdin 'q' (after 4 s):       exit=$($r.Exit) wallMs=$($r.WallMs) $(Describe $qOut)"

# 3) Close stdin (EOF) after ~4 s, no -nostdin: FFmpeg ignores EOF and keeps recording.
$eofOut = Join-Path $OutDir 'graceful-eof.mkv'
Remove-Item -Force -ErrorAction SilentlyContinue $eofOut
$r = Invoke-Record -ArgList (BaseArgs $eofOut $false $true) -TimeoutMs 9000 -StdinCloseAfterMs 4000
"stdin EOF close (4 s):       exit=$($r.Exit) killed=$($r.Killed) wallMs=$($r.WallMs) $(Describe $eofOut)"

# 4) Close stdin (EOF) after ~4 s WITH -nostdin: stdin is ignored entirely.
$nostdinOut = Join-Path $OutDir 'nostdin-eof.mkv'
Remove-Item -Force -ErrorAction SilentlyContinue $nostdinOut
$r = Invoke-Record -ArgList (BaseArgs $nostdinOut $true $true) -TimeoutMs 9000 -StdinCloseAfterMs 4000
"EOF with -nostdin (4 s):     exit=$($r.Exit) killed=$($r.Killed) wallMs=$($r.WallMs) $(Describe $nostdinOut)"
