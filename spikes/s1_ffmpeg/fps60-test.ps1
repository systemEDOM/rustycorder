# M0-S1 step 5: 1080p60 short capture with hardware encoders, process CPU + frame timeline.
param([int]$Seconds = 6, [string[]]$Encoders = @('h264_amf', 'h264_nvenc'))
. (Join-Path $PSScriptRoot 'common.ps1')
$LogicalCpus = [Environment]::ProcessorCount
$EncArgs = @{
    h264_nvenc = @('-c:v', 'h264_nvenc', '-preset', 'p4', '-tune', 'hq', '-rc', 'vbr', '-cq', '23', '-b:v', '0', '-maxrate', '30M', '-bufsize', '60M', '-g', '120')
    h264_amf   = @('-c:v', 'h264_amf', '-quality', 'balanced', '-rc', 'qvbr', '-qvbr_quality_level', '23', '-g', '120')
}
$rows = foreach ($enc in $Encoders) {
    $out = Join-Path $OutDir "mon60-$enc.mkv"
    Remove-Item -Force -ErrorAction SilentlyContinue $out
    $filter = 'ddagrab=output_idx=0:framerate=60:draw_mouse=1,hwdownload,format=bgra,format=yuv420p'
    $a = @('-hide_banner', '-loglevel', 'error', '-y', '-filter_complex', $filter, '-t', "$Seconds") + $EncArgs[$enc] +
         @('-pix_fmt', 'yuv420p', '-an', '-progress', 'pipe:1', '-nostats', $out)
    $r = Invoke-Record -ArgList $a -TimeoutMs 60000
    $size = if (Test-Path $out) { (Get-Item $out).Length } else { 0 }
    $v = if ($size -gt 0) { Get-VideoFacts $out } else { $null }
    $pts = ffprobe -v error -select_streams v:0 -show_entries packet=pts_time -of csv=p=0 $out | ForEach-Object { [double]$_ } | Sort-Object
    $gaps = @(for ($i = 1; $i -lt $pts.Count; $i++) { if (($pts[$i] - $pts[$i - 1]) -gt 0.06) { '{0:N3}->{1:N3}' -f $pts[$i - 1], $pts[$i] } })
    $progress = ($r.Out -split "`n" | Where-Object { $_ -match '^(frame|fps|drop_frames|dup_frames|speed)=' } | Select-Object -Last 5) -join '; '
    $cpuPct = if ($r.WallMs -gt 0) { [math]::Round(100.0 * $r.CpuSec / ($r.WallMs / 1000.0) / $LogicalCpus, 1) } else { 0 }
    [pscustomobject]@{
        Encoder = $enc; Exit = $r.Exit; WallMs = $r.WallMs; CpuPct = $cpuPct; CpuSec = $r.CpuSec; SizeKB = [math]::Round($size / 1KB)
        W = $v.W; H = $v.H; Rate = $v.Rate; Dur = $v.Dur; Frames = $v.Frames; Expected = ($Seconds * 60); Gaps = ($gaps -join ', '); Progress = $progress
    }
}
$rows | Format-List
$rows | Export-Csv -NoTypeInformation -Path (Join-Path $OutDir 'fps60.csv')
