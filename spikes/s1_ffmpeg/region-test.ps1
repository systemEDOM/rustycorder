# M0-S1 step 4: ddagrab region capture on a monitor, monitor-local physical pixels.
param([string]$Encoder = 'h264_amf', [int]$Seconds = 3)
. (Join-Path $PSScriptRoot 'common.ps1')
$EncArgs = @{
    h264_nvenc = @('-c:v', 'h264_nvenc', '-preset', 'p4', '-tune', 'hq', '-rc', 'vbr', '-cq', '23', '-b:v', '0', '-maxrate', '20M', '-bufsize', '40M', '-g', '60')
    h264_amf   = @('-c:v', 'h264_amf', '-quality', 'balanced', '-rc', 'qvbr', '-qvbr_quality_level', '23', '-g', '60')
    h264_mf    = @('-c:v', 'h264_mf', '-rate_control', 'quality', '-quality', '70', '-g', '60')
    libx264    = @('-c:v', 'libx264', '-preset', 'veryfast', '-crf', '23', '-g', '60')
}
$Cases = @(
    @{ Name = 'r100x100'; Dda = 'output_idx=0:framerate=30:draw_mouse=1:video_size=640x360:offset_x=100:offset_y=100'; Expect = '640x360' }
    @{ Name = 'r0x0';     Dda = 'output_idx=0:framerate=30:draw_mouse=1:video_size=640x360:offset_x=0:offset_y=0'; Expect = '640x360' }
    @{ Name = 'redge';    Dda = 'output_idx=0:framerate=30:draw_mouse=1:video_size=640x360:offset_x=1280:offset_y=720'; Expect = '640x360' }
    @{ Name = 'rover';    Dda = 'output_idx=0:framerate=30:draw_mouse=1:video_size=640x360:offset_x=1300:offset_y=730'; Expect = '640x360 or error' }
    @{ Name = 'rorder';   Dda = 'video_size=640x360:offset_y=100:offset_x=100:framerate=30:draw_mouse=1:output_idx=0'; Expect = '640x360' }
    @{ Name = 'odd';      Dda = 'output_idx=0:framerate=30:draw_mouse=0:video_size=641x361:offset_x=11:offset_y=13'; Expect = '641x361 or error' }
)
$rows = foreach ($c in $Cases) {
    $out = Join-Path $OutDir "region-$($c.Name)-$Encoder.mkv"
    Remove-Item -Force -ErrorAction SilentlyContinue $out
    $filter = "ddagrab=$($c.Dda),hwdownload,format=bgra,format=yuv420p"
    $a = @('-hide_banner', '-loglevel', 'error', '-y', '-filter_complex', $filter, '-t', "$Seconds") + $EncArgs[$Encoder] + @('-pix_fmt', 'yuv420p', '-an', $out)
    $r = Invoke-Record -ArgList $a -TimeoutMs 30000
    $size = if (Test-Path $out) { (Get-Item $out).Length } else { 0 }
    $v = if ($size -gt 0) { Get-VideoFacts $out } else { $null }
    $err = (($r.Err -replace '\s+', ' ').Trim()); if ($err.Length -gt 160) { $err = $err.Substring(0, 160) }
    [pscustomobject]@{ Case = $c.Name; Expect = $c.Expect; Exit = $r.Exit; W = $v.W; H = $v.H; Dur = $v.Dur; Frames = $v.Frames; SizeKB = [math]::Round($size / 1KB); Error = $err }
}
$rows | Format-Table -AutoSize -Wrap | Out-String -Width 250
$rows | Export-Csv -NoTypeInformation -Path (Join-Path $OutDir "region-$Encoder.csv")
