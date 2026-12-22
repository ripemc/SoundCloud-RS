# Windows, PowerShell 7. Use a release build with --features playback-bench.
[CmdletBinding()]
param(
    [Parameter(Mandatory)][string]$Exe,
    [Parameter(Mandatory)][string]$PublicQueue,
    [ValidateRange(60,86400)][int]$Seconds=635,
    [ValidateRange(0,86400)][int]$ShortUntil=210
)
$ErrorActionPreference='Stop'
$binary=(Resolve-Path -LiteralPath $Exe).Path
$queue=(Resolve-Path -LiteralPath $PublicQueue).Path
$items=Get-Content -LiteralPath $queue -Raw | ConvertFrom-Json
if ($items.Count -lt 2 -or @($items | Where-Object { !$_.id -or !$_.media.transcodings }).Count) {
    throw 'Expected an array of at least two public track objects with transcoding metadata.'
}
if (Get-Process mfpmp -ErrorAction SilentlyContinue) {
    throw 'Another protected playback session is active. Its RAM would skew this comparison.'
}
$root=Join-Path ([IO.Path]::GetTempPath()) ("sc-mixed-"+[guid]::NewGuid())
New-Item $root -ItemType Directory | Out-Null
Write-Output "Temporary profile and counters in $root"
$oldData=$env:SC_DATA_DIR
$oldBench=$env:SC_PLAYBACK_BENCH
$app=$null
try {
    Set-Content "$root/settings.json" '{"volume":0.0,"warp":false,"bypass":false,"auto_update":false}' -Encoding utf8NoBOM
    Set-Content "$root/bench.flag" '1'
    if ($ShortUntil) {Set-Content "$root/short.flag" '1'}
    Get-Content -LiteralPath $queue -Raw | Set-Content "$root/mixed.json" -Encoding utf8NoBOM
    $env:SC_DATA_DIR=$root
    $env:SC_PLAYBACK_BENCH='1'
    $app=Start-Process -FilePath $binary -ArgumentList '--d3d11' -WindowStyle Hidden -PassThru
    $watch=[Diagnostics.Stopwatch]::StartNew()
    $short=$ShortUntil -gt 0
    while ($watch.Elapsed.TotalSeconds -lt $Seconds) {
        Start-Sleep -Seconds 1
        $app.Refresh()
        if ($app.HasExited) {throw "Early exit $($app.ExitCode)"}
        $sec=[int][Math]::Floor($watch.Elapsed.TotalSeconds)
        if ($short -and $sec -ge $ShortUntil) {
            Remove-Item -LiteralPath "$root/short.flag"
            $short=$false
        }
        if ($sec -gt 10 -and !(Test-Path "$root/position.csv")) {throw 'Expected playback-bench instrumentation'}
        $hosts=@(Get-Process mfpmp -ErrorAction SilentlyContinue)
        $ws=[long]($hosts | Measure-Object WorkingSet64 -Sum).Sum
        "$sec,$ws" | Add-Content "$root/mf.csv"
        "$sec,$($app.HandleCount),$([int]($app.CPU*1000)),$($app.Responding),$($hosts.Count)" | Add-Content "$root/resources.csv"
    }
    $rows=Import-Csv "$root/position.csv" -Header sec,track,ms,active,loading
    $played=@($rows | Where-Object { $_.active -eq 'true' -and [long]$_.ms -gt 1000 } | Select-Object -ExpandProperty track -Unique)
    if ($played.Count -lt 2) {throw 'No confirmed playback of a second track'}
    Write-Output "Confirmed playback of $($played.Count) queue entries. Check position.csv for stalls."
} finally {
    $env:SC_DATA_DIR=$oldData
    $env:SC_PLAYBACK_BENCH=$oldBench
    if ($app -and !$app.HasExited) {
        [void]$app.CloseMainWindow()
        if (!$app.WaitForExit(5000)) {Write-Warning "Test window still running, PID $($app.Id)"}
    }
    Remove-Item -LiteralPath "$root/mixed.json" -ErrorAction SilentlyContinue
}

