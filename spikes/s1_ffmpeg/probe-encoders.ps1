# M0-S1 step 2: probe the H.264 encoder ladder with a 1 s null encode.
. (Join-Path $PSScriptRoot 'common.ps1')
$encoders = 'h264_nvenc', 'h264_amf', 'h264_qsv', 'h264_mf', 'libx264'
$rows = foreach ($enc in $encoders) {
    $r = Invoke-Proc -Exe 'ffmpeg' -TimeoutMs 15000 -ArgList @(
        '-hide_banner', '-loglevel', 'error', '-f', 'lavfi', '-i', 'color=c=black:s=640x360:r=30',
        '-frames:v', '30', '-c:v', $enc, '-f', 'null', '-')
    $errSnippet = (($r.Err -replace '\s+', ' ').Trim())
    if ($errSnippet.Length -gt 200) { $errSnippet = $errSnippet.Substring(0, 200) }
    [pscustomobject]@{ Encoder = $enc; Exit = $r.Exit; Ms = $r.Ms; Ok = ($r.Exit -eq 0); Error = $errSnippet }
}
$rows | Format-Table -AutoSize -Wrap
$rows | Export-Csv -NoTypeInformation -Path (Join-Path $OutDir 'probe.csv')
