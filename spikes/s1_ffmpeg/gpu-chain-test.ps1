# M0-S1 extra: can we stay on the GPU (no hwdownload/system-memory round trip)? Timeboxed attempts.
. (Join-Path $PSScriptRoot 'common.ps1')
$attempts = @(
    @{ Name = 'gpu-nvenc'; Args = @('-hide_banner', '-loglevel', 'error', '-y', '-init_hw_device', 'd3d11va=dx', '-init_hw_device', 'cuda=cu@dx',
            '-filter_complex', 'ddagrab=output_idx=0:framerate=30:draw_mouse=1,hwmap=derive_device=cuda,scale_cuda=format=yuv420p', '-t', '4',
            '-c:v', 'h264_nvenc', '-preset', 'p4', '-tune', 'hq', '-rc', 'vbr', '-cq', '23', '-b:v', '0', '-maxrate', '20M', '-bufsize', '40M', '-g', '60', '-an', (Join-Path $OutDir 'gpu-nvenc.mkv')) }
    @{ Name = 'gpu-amf'; Args = @('-hide_banner', '-loglevel', 'error', '-y',
            '-filter_complex', 'ddagrab=output_idx=0:framerate=30:draw_mouse=1,scale_d3d11=format=nv12', '-t', '4',
            '-c:v', 'h264_amf', '-quality', 'balanced', '-rc', 'qvbr', '-qvbr_quality_level', '23', '-g', '60', '-an', (Join-Path $OutDir 'gpu-amf.mkv')) }
    @{ Name = 'gpu-amf-direct'; Args = @('-hide_banner', '-loglevel', 'error', '-y',
            '-filter_complex', 'ddagrab=output_idx=0:framerate=30:draw_mouse=1', '-t', '4',
            '-c:v', 'h264_amf', '-quality', 'balanced', '-rc', 'qvbr', '-qvbr_quality_level', '23', '-g', '60', '-an', (Join-Path $OutDir 'gpu-amf-direct.mkv')) }
)
foreach ($t in $attempts) {
    $out = $t.Args[-1]
    Remove-Item -Force -ErrorAction SilentlyContinue $out
    $r = Invoke-Record -ArgList $t.Args -TimeoutMs 25000
    $err = (($r.Err -replace '\s+', ' ').Trim()); if ($err.Length -gt 260) { $err = $err.Substring(0, 260) }
    $facts = if ((Test-Path $out) -and (Get-Item $out).Length -gt 0) { Get-VideoFacts $out } else { $null }
    if ($facts) { "$($t.Name): exit=$($r.Exit) dur=$($facts.Dur) frames=$($facts.Frames) $($facts.W)x$($facts.H) $($facts.Codec) sizeKB=$([math]::Round($facts.Bytes/1KB))" }
    else { "$($t.Name): exit=$($r.Exit) FAILED err=$err" }
}
