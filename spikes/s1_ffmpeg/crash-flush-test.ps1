# M0-S1 step 7b: which MKV muxer flags make a hard-killed recording survive on disk?
# Stop-Process -Force == TerminateProcess == Invoke-Record -KillAfterMs (same Win32 call).
param([string]$Encoder = 'h264_amf', [int]$KillMs = 4500)
. (Join-Path $PSScriptRoot 'common.ps1')
$filter = 'ddagrab=output_idx=0:framerate=30:draw_mouse=1,hwdownload,format=bgra,format=yuv420p'
$variants = [ordered]@{
    'default'            = @()
    'flush_packets'      = @('-flush_packets', '1')
    'cluster_1000'       = @('-cluster_time_limit', '1000')
    'flush+cluster_1000' = @('-flush_packets', '1', '-cluster_time_limit', '1000')
    'live+flush+cluster' = @('-live', '1', '-flush_packets', '1', '-cluster_time_limit', '1000')
}
$rows = foreach ($name in $variants.Keys) {
    $out = Join-Path $OutDir "kill-$name.mkv"
    Remove-Item -Force -ErrorAction SilentlyContinue $out
    $a = @('-hide_banner', '-loglevel', 'error', '-y', '-nostdin', '-filter_complex', $filter,
        '-c:v', $Encoder, '-quality', 'balanced', '-rc', 'qvbr', '-qvbr_quality_level', '23', '-g', '60',
        '-pix_fmt', 'yuv420p', '-an') + $variants[$name] + @($out)
    $r = Invoke-Record -ArgList $a -TimeoutMs 15000 -KillAfterMs $KillMs
    $size = if (Test-Path $out) { (Get-Item $out).Length } else { 0 }
    $v = if ($size -gt 0) { Get-VideoFacts $out } else { $null }
    $err = (($r.Err -replace '\s+', ' ').Trim()); if ($err.Length -gt 140) { $err = $err.Substring(0, 140) }
    [pscustomobject]@{
        Variant = $name; Killed = $r.Killed; SizeKB = [math]::Round($size / 1KB); Dur = $v.Dur; Frames = $v.Frames
        Ok = ($null -ne $v -and $size -gt 50KB); Error = $err
    }
}
$rows | Format-Table -AutoSize -Wrap | Out-String -Width 220
$rows | Export-Csv -NoTypeInformation -Path (Join-Path $OutDir 'kill-flush.csv')
