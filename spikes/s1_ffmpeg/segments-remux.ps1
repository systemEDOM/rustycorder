# M0-S1 step 6: 3 pause-style segments (3 s each) -> concat stream-copy -> faststart MP4.
param([string]$Encoder = 'h264_amf', [int]$SegSeconds = 3)
. (Join-Path $PSScriptRoot 'common.ps1')
$EncArgs = @{
    h264_nvenc = @('-c:v', 'h264_nvenc', '-preset', 'p4', '-tune', 'hq', '-rc', 'vbr', '-cq', '23', '-b:v', '0', '-maxrate', '20M', '-bufsize', '40M', '-g', '60')
    h264_amf   = @('-c:v', 'h264_amf', '-quality', 'balanced', '-rc', 'qvbr', '-qvbr_quality_level', '23', '-g', '60')
}
$filter = 'ddagrab=output_idx=0:framerate=30:draw_mouse=1,hwdownload,format=bgra,format=yuv420p'
$segDur = 0.0
for ($i = 1; $i -le 3; $i++) {
    $out = Join-Path $OutDir "seg-$i.mkv"
    Remove-Item -Force -ErrorAction SilentlyContinue $out
    $a = @('-hide_banner', '-loglevel', 'error', '-y', '-filter_complex', $filter, '-t', "$SegSeconds") + $EncArgs[$Encoder] +
         @('-pix_fmt', 'yuv420p', '-an', '-progress', 'pipe:1', '-nostats', $out)
    $r = Invoke-Record -ArgList $a -TimeoutMs 30000
    $v = Get-VideoFacts $out
    $segDur += $v.Dur
    "seg-$i exit=$($r.Exit) dur=$($v.Dur) frames=$($v.Frames) sizeKB=$([math]::Round($v.Bytes/1KB))"
}
$list = Join-Path $OutDir 'list.txt'
"file 'seg-1.mkv'`nfile 'seg-2.mkv'`nfile 'seg-3.mkv'" | Set-Content -Encoding ascii $list
$mp4 = Join-Path $OutDir 'out.mp4'
Remove-Item -Force -ErrorAction SilentlyContinue $mp4
$sw = [System.Diagnostics.Stopwatch]::StartNew()
$rr = Invoke-Proc -Exe 'ffmpeg' -TimeoutMs 30000 -ArgList @('-hide_banner', '-loglevel', 'error', '-y', '-f', 'concat', '-safe', '0', '-i', $list, '-c', 'copy', '-movflags', '+faststart', $mp4)
$sw.Stop()
$p = Get-FfprobeJson $mp4
$vid = $p.streams | Where-Object codec_type -eq 'video' | Select-Object -First 1
$dur = [double]$p.format.duration
# Top-level atom order: moov before mdat means faststart.
$bytes = [System.IO.File]::ReadAllBytes($mp4)
$atoms = @(); $off = 0
while ($off + 8 -le $bytes.Length -and $atoms.Count -lt 8) {
    $size = ([long]$bytes[$off] -shl 24) -bor ([long]$bytes[$off + 1] -shl 16) -bor ([long]$bytes[$off + 2] -shl 8) -bor [long]$bytes[$off + 3]
    $type = [System.Text.Encoding]::ASCII.GetString($bytes, $off + 4, 4)
    $atoms += "$type@$off"
    if ($size -lt 8) { break }
    $off += $size
}
[pscustomobject]@{
    Encoder = $Encoder; SegDurs = "$($segDur.ToString('0.000'))"; RemuxExit = $rr.Exit; RemuxMs = $sw.ElapsedMilliseconds
    OutDur = $dur; DeltaMs = [math]::Round(($dur - $segDur) * 1000); Codec = $vid.codec_name; W = $vid.width; H = $vid.height
    OutKB = [math]::Round((Get-Item $mp4).Length / 1KB); Atoms = ($atoms -join ' '); Error = (($rr.Err -replace '\s+', ' ').Trim())
} | Format-List
