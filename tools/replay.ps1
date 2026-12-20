# Local playback exercise. Requires an instrumented build and ffprobe.
[CmdletBinding()]
param(
    [Parameter(Mandatory)][string]$Exe,
    [Parameter(Mandatory)][string[]]$AudioFiles,
    [ValidateRange(10,86400)][int]$Seconds=1800,
    [ValidateSet('d3d11','vulkan','glow')][string]$Renderer='d3d11',
    [string]$Route='home',
    [switch]$Isolate,
    [switch]$RepeatOne
)
$ErrorActionPreference='Stop'
$executable=(Resolve-Path -LiteralPath $Exe).Path
$probe=(Get-Command ffprobe -CommandType Application -ErrorAction Stop).Source
$root=Join-Path ([IO.Path]::GetTempPath()) ("sc-playback-"+[guid]::NewGuid())
$cache=Join-Path $root 'cache/audio'
New-Item $cache -ItemType Directory -Force | Out-Null
Write-Output "Logs in $root"
$oldData=$env:SC_DATA_DIR
$oldLocal=$env:LOCALAPPDATA
$oldBench=$env:SC_PLAYBACK_BENCH
$app=$null
$copies=[Collections.Generic.List[string]]::new()
try {
    $id=0
    $tracks=foreach($name in $AudioFiles){
        $src=Get-Item -LiteralPath $name
        if($src.Extension -ne '.mp3' -or $src.Length -le 1024){throw 'Use local MP3 files larger than 1 KiB'}
        $duration=& $probe -v error -show_entries format=duration -of default=noprint_wrappers=1:nokey=1 $src.FullName
        if($LASTEXITCODE){throw 'ffprobe could not read duration'}
        $ms=[int64]([double]::Parse($duration,[cultureinfo]::InvariantCulture)*1000)
        if($ms -lt 1000){throw 'Use files of at least one second'}
        $id++
        $dest=Join-Path $cache "$id-0.mp3"
        Copy-Item -LiteralPath $src.FullName -Destination $dest
        $copies.Add($dest)
        [pscustomobject]@{id=$id; duration=$ms}
    }
    if(!$id){throw 'No tracks supplied'}
    ConvertTo-Json -InputObject @($tracks) | Set-Content "$root/replay.json" -Encoding utf8NoBOM
    Set-Content "$root/bench.flag" '1'
    if($Isolate){
        if($Route -ne "search"){throw "Use -Route search for isolated playback"}
        Set-Content "$root/isolate.flag" "1"
    }
    if($RepeatOne){Set-Content "$root/repeat-one.flag" '1'}
    Set-Content "$root/settings.json" '{"volume":0.0,"warp":false,"bypass":false}' -Encoding utf8NoBOM
    $env:SC_DATA_DIR=$root
    $env:LOCALAPPDATA=$root
    $env:SC_PLAYBACK_BENCH='1'
    $app=Start-Process -FilePath $executable -WindowStyle Hidden -ArgumentList "--$Renderer",'--route',$Route -PassThru
    Write-Output "Player $($app.Id)"
    Start-Sleep -Seconds 7
    if(!(Test-Path "$root/position.csv")){throw 'Missing log. Check build feature playback-bench'}
    $watch=[Diagnostics.Stopwatch]::StartNew()
    $previous=''
    $stale=0
    while($watch.Elapsed.TotalSeconds -lt $Seconds){
        $app.Refresh()
        if($app.HasExited){throw "Player exited $($app.ExitCode)"}
        $perf=Get-CimInstance Win32_PerfFormattedData_PerfProc_Process -Filter "IDProcess=$($app.Id)"
        if(!$perf){throw 'No counters'}
        $last=Get-Content "$root/position.csv" -Tail 1
        if($last -eq $previous -or $last -notmatch ',true,false$'){$stale++}else{$stale=0}
        if($stale -ge 3){throw 'No active playback for three samples'}
        $previous=$last
        $gpuMs=$dedicated=$shared=$null
        try {
            $filter="Name LIKE 'pid_$($app.Id)_%'"
            $prefix="pid_$($app.Id)_"
            $gpu=Get-CimInstance Win32_PerfRawData_GPUPerformanceCounters_GPUEngine -Filter $filter | Where-Object { $_.Name.StartsWith($prefix) }
            $vram=Get-CimInstance Win32_PerfFormattedData_GPUPerformanceCounters_GPUProcessMemory -Filter $filter | Where-Object { $_.Name.StartsWith($prefix) }
            if($gpu){$gpuMs=[int64](($gpu|Measure-Object RunningTime -Sum).Sum/10000)}
            if($vram){
                $dedicated=[int](($vram|Measure-Object DedicatedUsage -Sum).Sum/1KB)
                $shared=[int](($vram|Measure-Object SharedUsage -Sum).Sum/1KB)
            }
        } catch { Write-Verbose "No GPU counters" }
        [pscustomobject]@{renderer=$Renderer;gpuMs=$gpuMs;dedicatedKiB=$dedicated;sharedKiB=$shared;sec=[int]$watch.Elapsed.TotalSeconds;privateKiB=[int]($perf.WorkingSetPrivate/1KB);wsKiB=[int]($perf.WorkingSet/1KB);commitKiB=[int]($perf.PrivateBytes/1KB);cpuMs=[int]($app.CPU*1000);handles=$app.HandleCount;faults=$perf.PageFaultsPersec;responding=$app.Responding} | Export-Csv "$root/memory.csv" -Append
        Start-Sleep -Seconds 10
    }
    $points=Import-Csv "$root/position.csv" -Header sec,track,ms,active,loading
    $progress=0
    $wraps=0
    for($i=1;$i -lt $points.Count;$i++){
        $a=$points[$i-1]
        $b=$points[$i]
        $difference=[long]$b.ms-[long]$a.ms
        if($a.track -ne $b.track -or $difference -lt -500){$wraps++}
        elseif($difference -gt 0){$progress+=$difference}
    }
    if($progress -lt $Seconds*900){throw "Too little confirmed progress ($progress ms)"}
    Write-Output "Confirmed at least $progress ms, $wraps transitions"
} finally {
    $env:SC_DATA_DIR=$oldData
    $env:LOCALAPPDATA=$oldLocal
    $env:SC_PLAYBACK_BENCH=$oldBench
    if($app -and !$app.HasExited){
        [void]$app.CloseMainWindow()
        [void]$app.WaitForExit(5000)
    }
    if(!$app -or $app.HasExited){
        foreach($file in $copies){Remove-Item -LiteralPath $file -ErrorAction SilentlyContinue}
    }else{Write-Warning "Test window still running, PID $($app.Id)"}
}
