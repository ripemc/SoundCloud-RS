param([int]$Id,[string]$OutFile,[int]$N=60)
$p=Get-Process -Id $Id
for($i=0;$i -lt $N;$i++){
$p.Refresh();if($p.HasExited){break}
$perf=Get-CimInstance Win32_PerfFormattedData_PerfProc_Process -Filter "IDProcess=$Id"
[pscustomobject]@{sec=[int]((Get-Date)-$p.StartTime).TotalSeconds;privateKiB=[int]($perf.WorkingSetPrivate/1KB);wsKiB=[int]($perf.WorkingSet/1KB);commitKiB=[int]($perf.PrivateBytes/1KB);cpuMs=[int]($p.CPU*1000);handles=$p.HandleCount;faults=$perf.PageFaultsPersec;responding=$p.Responding}|Export-Csv $OutFile -Append
Start-Sleep -Seconds 10
}