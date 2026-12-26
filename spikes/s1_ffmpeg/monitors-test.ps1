# M0-S1 extra: DXGI output index -> monitor mapping and hybrid-GPU behaviour (output 0 vs 1).
param([int]$Seconds = 4)
. (Join-Path $PSScriptRoot 'common.ps1')
$EncArgs = @{
    h264_nvenc = @('-c:v', 'h264_nvenc', '-preset', 'p4', '-tune', 'hq', '-rc', 'vbr', '-cq', '23', '-b:v', '0', '-maxrate', '20M', '-bufsize', '40M', '-g', '60')
    h264_amf   = @('-c:v', 'h264_amf', '-quality', 'balanced', '-rc', 'qvbr', '-qvbr_quality_level', '23', '-g', '60')
}
$LogicalCpus = [Environment]::ProcessorCount
$rows = foreach ($idx in 0, 1, 2) {
    foreach ($enc in 'h264_nvenc', 'h264_amf') {
        if ($idx -eq 2 -and $enc -eq 'h264_amf') { continue }
        $out = Join-Path $OutDir "out$idx-$enc.mkv"
        Remove-Item -Force -ErrorAction SilentlyContinue $out
        $filter = "ddagrab=output_idx=$idx`:framerate=30:draw_mouse=1,hwdownload,format=bgra,format=yuv420p"
        $a = @('-hide_banner', '-loglevel', 'error', '-y', '-filter_complex', $filter, '-t', "$Seconds") + $EncArgs[$enc] + @('-pix_fmt', 'yuv420p', '-an', $out)
        $r = Invoke-Record -ArgList $a -TimeoutMs 30000
        $v = if ((Test-Path $out) -and (Get-Item $out).Length -gt 0) { Get-VideoFacts $out } else { $null }
        $cpuPct = if ($r.WallMs -gt 0) { [math]::Round(100.0 * $r.CpuSec / ($r.WallMs / 1000.0) / $LogicalCpus, 1) } else { 0 }
        $err = (($r.Err -replace '\s+', ' ').Trim()); if ($err.Length -gt 150) { $err = $err.Substring(0, 150) }
        [pscustomobject]@{ Output = $idx; Encoder = $enc; Exit = $r.Exit; WallMs = $r.WallMs; CpuPct = $cpuPct; W = $v.W; H = $v.H; Dur = $v.Dur; Frames = $v.Frames; SizeKB = if ($v) { [math]::Round($v.Bytes / 1KB) } else { 0 }; Error = $err }
    }
}
$rows | Format-Table -AutoSize -Wrap | Out-String -Width 230
$rows | Export-Csv -NoTypeInformation -Path (Join-Path $OutDir 'monitors.csv')
