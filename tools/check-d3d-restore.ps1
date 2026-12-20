# PowerShell 7. Requires a playback-bench executable. No account or network.
param([Parameter(Mandatory)][string]$Exe)
$ErrorActionPreference='Stop'
if(-not ('CoverCheck' -as [type])){
    Add-Type 'using System;using System.Runtime.InteropServices;public class CoverCheck{[DllImport("user32.dll")]public static extern bool ShowWindowAsync(IntPtr h,int cmd);}'
}
$root=Join-Path $env:TEMP ('sc-cover-check-'+[guid]::NewGuid())
New-Item $root -ItemType Directory | Out-Null
Set-Content "$root/bench.flag" '1'
Set-Content "$root/isolate.flag" '1'
Set-Content "$root/settings.json" '{"volume":0.0,"warp":false,"bypass":false}'
$vars=@{LOCALAPPDATA=$root;SC_DATA_DIR=$root;SC_PLAYBACK_BENCH='1';SC_BENCH_COVERS='1';SC_D3D_PROBE=$null;SC_BENCH_SCROLL=$null}
$app=Start-Process -FilePath (Resolve-Path $Exe) -WindowStyle Hidden -Environment $vars -ArgumentList '--d3d11','--route','search' -PassThru
try {
    Start-Sleep -Seconds 5
    $app.Refresh()
    if($app.HasExited -or $app.MainWindowTitle -ne 'SoundCloud'){throw "No test window"}
    $h=$app.MainWindowHandle
    [void][CoverCheck]::ShowWindowAsync($h,6)
    Start-Sleep -Seconds 35
    if(!(Select-String -Quiet -Path "$root/stages.csv" -Pattern '^suspended,')){throw "No suspension"}
    [void][CoverCheck]::ShowWindowAsync($h,9)
    Start-Sleep -Seconds 4
    $app.Refresh()
    if($app.HasExited -or !$app.Responding -or !(Select-String -Quiet -Path "$root/stages.csv" -Pattern '^covers_verified,')){throw "Readback verification failed"}
    Get-Content "$root/stages.csv" | Where-Object {$_ -match '^(suspended|resumed|covers_verified),'}
} finally {
    if(!$app.HasExited){
        [void]$app.CloseMainWindow()
        if(!$app.WaitForExit(5000)){throw "Test process still running PID $($app.Id)"}
    }
}
