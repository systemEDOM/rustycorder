# M0-S1 steps 3 + 8: ddagrab monitor capture (8 s, 1080p30) per working encoder.
# Chain: ddagrab -> hwdownload -> bgra -> yuv420p -> encoder -> MKV. Also rough CPU% (includes startup).
. (Join-Path $PSScriptRoot 'common.ps1')
$LogicalCpus = [Environment]::ProcessorCount
$Duration = 8

# Quality args per encoder (proven or adjusted below).
$EncArgs = @{
    h264_nvenc = @('-c:v', 'h264_nvenc', '-preset', 'p4', '-tune', 'hq', '-rc', 'vbr', '-cq', '23', '-b:v', '0', '-maxrate', '20M', '-bufsize', '40M', '-g', '60')
    h264_amf   = @('-c:v', 'h264_amf', '-quality', 'balanced', '-rc', 'qvbr', '-qvbr_quality_level', '23', '-g', '60')
    h264_mf    = @('-c:v', 'h264_mf', '-rate_control', 'quality', '-quality', '70', '-g', '60')
    libx264    = @('-c:v', 'libx264', '-preset', 'veryfast', '-crf', '23', '-g', '60')
}

function Build-RecordArgs {
    param([string]$Encoder, [string[]]$QualityArgs, [string]$Filter, [int]$Seconds, [string]$OutFile, [string]$PixFmt = 'yuv420p')
    $base = @('-hide_banner', '-loglevel', 'error', '-y', '-filter_complex', $Filter, '-t', "$Seconds") + $QualityArgs + @('-pix_fmt', $PixFmt, '-an', $OutFile)
    return $base
}

$Filter = 'ddagrab=output_idx=0:framerate=30:draw_mouse=1,hwdownload,format=bgra,format=yuv420p'
$only = $args
$rows = foreach ($enc in @('h264_nvenc', 'h264_amf', 'h264_mf', 'libx264')) {
    if ($only.Count -gt 0 -and $only -notcontains $enc) { continue }
    $out = Join-Path $OutDir "mon-$enc.mkv"
    Remove-Item -Force -ErrorAction SilentlyContinue $out
    $a = Build-RecordArgs -Encoder $enc -QualityArgs $EncArgs[$enc] -Filter $Filter -Seconds $Duration -OutFile $out
    $r = Invoke-Record -ArgList $a -TimeoutMs 60000
    $size = if (Test-Path $out) { (Get-Item $out).Length } else { 0 }
    $v = if ($size -gt 0) { Get-VideoFacts $out } else { $null }
    $cpuPct = if ($r.WallMs -gt 0) { [math]::Round(100.0 * $r.CpuSec / ($r.WallMs / 1000.0) / $LogicalCpus, 1) } else { 0 }
    $err = (($r.Err -replace '\s+', ' ').Trim()); if ($err.Length -gt 180) { $err = $err.Substring(0, 180) }
    [pscustomobject]@{
        Encoder = $enc; Exit = $r.Exit; WallMs = $r.WallMs; CpuPct = $cpuPct; SizeKB = [math]::Round($size / 1KB)
        Codec = $v.Codec; W = $v.W; H = $v.H; Pix = $v.Pix; Dur = $v.Dur; Frames = $v.Frames; Rate = $v.Rate
        Ok = ($r.Exit -eq 0 -and $size -gt 100KB); Error = $err
    }
}
$rows | Format-Table -AutoSize -Wrap
$rows | Export-Csv -NoTypeInformation -Path (Join-Path $OutDir 'mon-matrix.csv')
