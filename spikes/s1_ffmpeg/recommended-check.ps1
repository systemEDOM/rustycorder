# M0-S1: validate the exact recommended 1080p30 segment args end-to-end (-progress pipe:1, stdin "q" stop).
param([string]$Encoder = 'h264_amf', [int]$Seconds = 6)
. (Join-Path $PSScriptRoot 'common.ps1')
$filter = 'ddagrab=output_idx=0:framerate=30:draw_mouse=1,hwdownload,format=bgra,format=yuv420p'
$enc = switch ($Encoder) {
    'h264_amf'   { @('-c:v', 'h264_amf', '-quality', 'balanced', '-rc', 'qvbr', '-qvbr_quality_level', '23', '-g', '60') }
    'h264_nvenc' { @('-c:v', 'h264_nvenc', '-preset', 'p4', '-tune', 'hq', '-rc', 'vbr', '-cq', '23', '-b:v', '0', '-maxrate', '20M', '-bufsize', '40M', '-g', '60') }
}
$out = Join-Path $OutDir "recommended-$Encoder.mkv"
Remove-Item -Force -ErrorAction SilentlyContinue $out
# No -nostdin: stdin is our pipe and is used to send "q" for a clean, finalized segment.
$a = @('-hide_banner', '-loglevel', 'error', '-progress', 'pipe:1', '-nostats', '-y',
    '-filter_complex', $filter) + $enc + @('-pix_fmt', 'yuv420p', '-an', '-flush_packets', '1', '-f', 'matroska', $out)
$sw = [System.Diagnostics.Stopwatch]::StartNew()
$r = Invoke-Record -ArgList $a -TimeoutMs 30000 -StdinAfterMs ($Seconds * 1000) -StdinText "q`n"
$sw.Stop()
$tail = ($r.Out -split "`n" | Where-Object { $_ -match '^(frame|fps|stream_0_\d+_q|bitrate|total_size|out_time_us|drop_frames|dup_frames|speed|progress)=' } | Select-Object -Last 11) -join '; '
$v = Get-VideoFacts $out
"encoder=$Encoder exit=$($r.Exit) wallMs=$($sw.ElapsedMilliseconds) dur=$($v.Dur) frames=$($v.Frames) $($v.W)x$($v.H) $($v.Codec) sizeKB=$([math]::Round($v.Bytes/1KB))"
"progress tail: $tail"
$st = Invoke-Proc -Exe 'ffmpeg' -TimeoutMs 15000 -ArgList @('-hide_banner', '-loglevel', 'error', '-y', '-i', $out, '-c', 'copy', '-movflags', '+faststart', (Join-Path $OutDir "recommended-$Encoder.mp4"))
$ev = Get-VideoFacts (Join-Path $OutDir "recommended-$Encoder.mp4")
"remux mp4: exit=$($st.Exit) dur=$($ev.Dur) frames=$($ev.Frames) sizeKB=$([math]::Round($ev.Bytes/1KB))"
