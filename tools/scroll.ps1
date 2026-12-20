# Scripted UI workload for builds compiled with --features playback-bench.
param([Parameter(Mandatory)][string]$Exe,
      [ValidateSet('vulkan','glow','d3d11')][string]$Renderer='vulkan')
$ErrorActionPreference='Stop'
$root=Join-Path ([IO.Path]::GetTempPath()) ("sc-scroll-"+[guid]::NewGuid())
New-Item $root -ItemType Directory | Out-Null
Set-Content "$root/bench.flag" '1'
Set-Content "$root/isolate.flag" '1'
[IO.File]::WriteAllText("$root/settings.json",'{"volume":0.0,"warp":false,"bypass":false}')
$old=@{}
foreach($key in 'SC_DATA_DIR','LOCALAPPDATA','SC_PLAYBACK_BENCH','SC_BENCH_SCROLL'){
    $old[$key]=[Environment]::GetEnvironmentVariable($key)
}
$app=$null
function Read-ScrollCounters {
    $app.Refresh()
    if($app.HasExited){throw "Player exited $($app.ExitCode)"}
    $filter="Name LIKE 'pid_$($app.Id)_%'"
    $engines=Get-CimInstance Win32_PerfRawData_GPUPerformanceCounters_GPUEngine -Filter $filter | Where-Object { $_.Name.StartsWith("pid_$($app.Id)_") }
    $ms=if($engines){($engines|Measure-Object RunningTime -Sum).Sum/10000}
    [pscustomobject]@{sec=$watch.Elapsed.TotalSeconds;gpu=$ms;cpu=$app.CPU}
}
try {
    $env:LOCALAPPDATA=$root
    $env:SC_DATA_DIR=$root
    $env:SC_PLAYBACK_BENCH='1'
    $env:SC_BENCH_SCROLL='1'
    $app=Start-Process -FilePath (Resolve-Path $Exe) -WindowStyle Hidden -ArgumentList "--$Renderer",'--route','search' -PassThru
    $watch=[Diagnostics.Stopwatch]::StartNew()
    while(!(Test-Path "$root/position.csv")){
        if($watch.Elapsed.TotalSeconds -gt 20 -or $app.HasExited){throw "Test build required"}
        Start-Sleep -Milliseconds 100
    }
    Start-Sleep -Seconds 3
    $start=Read-ScrollCounters
    Start-Sleep -Seconds 13
    $end=Read-ScrollCounters
    $perf=Get-CimInstance Win32_PerfFormattedData_PerfProc_Process -Filter "IDProcess=$($app.Id)"
    Start-Sleep -Seconds 3
    $frames=@(Get-Content "$root/frames.csv"|ForEach-Object {[long]$_}|Where-Object {$_ -ge 3000000 -and $_ -le 17000000})
    if($frames.Count -lt 3){throw "Insufficient frames"}
    $intervals=@(for($i=1;$i -lt $frames.Count;$i++){($frames[$i]-$frames[$i-1])/1000})
    $sorted=@($intervals|Sort-Object)
    $elapsed=$end.sec-$start.sec
    $gpu=if($null -ne $start.gpu -and $end.gpu -ge $start.gpu){[math]::Round(($end.gpu-$start.gpu)/$elapsed,2)}
    [pscustomobject]@{
        Renderer=$Renderer
        Frames=$frames.Count
        Fps=[math]::Round(($frames.Count-1)*1000000/($frames[-1]-$frames[0]),2)
        P50ms=$sorted[[int][math]::Floor(0.5*$sorted.Count)]
        P95ms=$sorted[[int][math]::Floor(0.95*$sorted.Count)]
        P99ms=$sorted[[int][math]::Floor(0.99*$sorted.Count)]
        Over33ms=@($intervals|Where-Object {$_ -gt 33.333}).Count
        CorePercent=[math]::Round(($end.cpu-$start.cpu)*100/$elapsed,2)
        GPUmsPerSecond=$gpu
        PrivateKiB=[int]($perf.WorkingSetPrivate/1KB)
        TotalKiB=[int]($perf.WorkingSet/1KB)
    }
} finally {
    foreach($key in $old.Keys){[Environment]::SetEnvironmentVariable($key,$old[$key])}
    if($app -and !$app.HasExited){
        [void]$app.CloseMainWindow()
        if(!$app.WaitForExit(5000)){Write-Warning "Test window still running, PID $($app.Id)"}
    }
}
