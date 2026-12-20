# Run in a separate PowerShell process. Profiles contain no account or WARP keys.
param([string]$Exe = "$PSScriptRoot\..\release\SoundCloudRS-Portable.exe",
      [ValidateRange(1,60)][int]$Samples=4, [string]$Route='home',
      [ValidateSet('auto','glow','d3d11','vulkan')][string]$Renderer='auto')
$ErrorActionPreference='Stop'
$root=Join-Path ([IO.Path]::GetTempPath()) ("sc-memory-"+[guid]::NewGuid())
New-Item $root -ItemType Directory | Out-Null
[IO.File]::WriteAllText((Join-Path $root 'settings.json'),'{"warp":false,"bypass":false}')
$oldData=$env:SC_DATA_DIR
$oldLocal=$env:LOCALAPPDATA
try {
    $env:SC_DATA_DIR=$root
    $env:LOCALAPPDATA=$root
    $arguments=@('--route',$Route)
    if($Renderer -ne 'auto'){$arguments+="--$Renderer"}
    $app=Start-Process -FilePath (Resolve-Path $Exe) -WindowStyle Hidden -ArgumentList $arguments -PassThru
    $watch=[Diagnostics.Stopwatch]::StartNew()
    $previous=$null
    foreach($i in 1..$Samples){
        Start-Sleep -Seconds 5
        $app.Refresh()
        if($app.HasExited){throw "Player exited early"}
        $perf=Get-CimInstance Win32_PerfFormattedData_PerfProc_Process -Filter "IDProcess=$($app.Id)"
        if(!$perf){throw "No process counters"}
        # Sum engine running times. Parallel engines can overlap.
        $gpu=$null
        try {
            $engines=Get-CimInstance Win32_PerfRawData_GPUPerformanceCounters_GPUEngine -Filter "Name LIKE 'pid_$($app.Id)_%'" -ErrorAction Stop | Where-Object { $_.Name.StartsWith("pid_$($app.Id)_") }
            if($engines){$gpu=[math]::Round(($engines | Measure-Object RunningTime -Sum).Sum/10000,2)}
        } catch { $gpu=$null }
        $dedicated=$shared=$null
        try {
            $gpuMemory=Get-CimInstance Win32_PerfFormattedData_GPUPerformanceCounters_GPUProcessMemory -Filter "Name LIKE 'pid_$($app.Id)_%'" -ErrorAction Stop | Where-Object { $_.Name.StartsWith("pid_$($app.Id)_") }
            if($gpuMemory){
                $dedicated=[math]::Round(($gpuMemory | Measure-Object DedicatedUsage -Sum).Sum/1MB,2)
                $shared=[math]::Round(($gpuMemory | Measure-Object SharedUsage -Sum).Sum/1MB,2)
            }
        } catch { $dedicated=$shared=$null }
        $stamp=$watch.Elapsed.TotalSeconds
        $core=$null
        if($previous){$core=[math]::Round(100*($app.CPU-$previous.CPU)/($stamp-$previous.Time),2)}
        $previous=@{Time=$stamp;CPU=$app.CPU}
        [pscustomobject]@{
            Route=$Route
            Renderer=$Renderer
            GPUengineMs=$gpu
            DedicatedGPUMiB=$dedicated
            SharedGPUMiB=$shared
            OneCorePercent=$core
            Build=[IO.Path]::GetFileName($Exe)
            Seconds=[math]::Round($watch.Elapsed.TotalSeconds,1)
            PrivateWSMiB=[math]::Round($perf.WorkingSetPrivate/1MB,1)
            TotalWSMiB=[math]::Round($perf.WorkingSet/1MB,1)
            PrivateCommitMiB=[math]::Round($perf.PrivateBytes/1MB,1)
            FaultsPerSec=$perf.PageFaultsPersec
            CPUSeconds=[math]::Round($app.CPU,2)
            Responding=$app.Responding
        }
    }
} finally {
    $env:SC_DATA_DIR=$oldData
    $env:LOCALAPPDATA=$oldLocal
    if($app -and !$app.HasExited){
        [void]$app.CloseMainWindow()
        if(!$app.WaitForExit(5000)){Write-Warning "Test window still running, PID $($app.Id)"}
    }
}
