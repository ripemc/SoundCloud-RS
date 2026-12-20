# PowerShell 7, Windows. Use only a playback-bench build.
param([Parameter(Mandatory)][string]$Exe)
$ErrorActionPreference='Stop'
$binary=(Resolve-Path -LiteralPath $Exe).Path
$dir=Join-Path ([IO.Path]::GetTempPath()) ('sc-visual-'+[guid]::NewGuid())
New-Item $dir -ItemType Directory | Out-Null
Write-Verbose "Screenshots in $dir"
Add-Type -AssemblyName System.Drawing;Add-Type -ReferencedAssemblies System.Drawing.Common,System.Drawing.Primitives,System.Runtime,System.Private.Windows.Core,System.Private.Windows.GdiPlus @'
using System;
using System.Runtime.InteropServices;
public class TestWin {
public static string Compare(string a,string b){
using(var first=new System.Drawing.Bitmap(a))
using(var second=new System.Drawing.Bitmap(b)){
if(first.Width!=second.Width||first.Height!=second.Height)throw new System.Exception("size mismatch");
long changed=0,all=(long)first.Width*first.Height,visible=0;
for(int y=0;y<first.Height;y++)for(int x=0;x<first.Width;x++){
var p=first.GetPixel(x,y);var q=second.GetPixel(x,y);
if(q.R>50||q.G>50||q.B>50)visible++;
if(Math.Abs(p.R-q.R)>4||Math.Abs(p.G-q.G)>4||Math.Abs(p.B-q.B)>4)changed++;}
return first.Width+"x"+first.Height+" "+changed+"/"+all+" changed "+visible+" foreground";}}

[DllImport("user32.dll")] public static extern bool SetWindowPos(IntPtr h,IntPtr z,int x,int y,int w,int ht,int flags);
[DllImport("user32.dll")] public static extern bool PrintWindow(IntPtr h,IntPtr dc,int flags);
[DllImport("user32.dll")] public static extern bool GetClientRect(IntPtr h,[Out]int[] r);
[DllImport("user32.dll")] public static extern bool ShowWindowAsync(IntPtr h,int m);
}
'@
function Save-PlayerFrame($app) {
    $app.Refresh()
    $h=$app.MainWindowHandle
    if(!$h -or $app.Path -ne $binary){throw "No test window"}
    $r=[int[]]::new(4)
    if(![TestWin]::GetClientRect($h,$r)){throw "No client rectangle"}
    $b=[Drawing.Bitmap]::new($r[2],$r[3])
    try {
        $g=[Drawing.Graphics]::FromImage($b)
        try {
            $dc=$g.GetHdc()
            try {
                if(![TestWin]::PrintWindow($h,$dc,3)){throw "Capture failed"}
            } finally { $g.ReleaseHdc($dc) }
        } finally { $g.Dispose() }
        $b.Save("$dir/$scene-$mode-$step.png")
    } finally { $b.Dispose() }
}
foreach($scene in 'search','settings','queue'){
    foreach($mode in 'vulkan','d3d11','glow'){
        $root=Join-Path $dir "$scene-$mode"
        New-Item $root -ItemType Directory | Out-Null
        $profileEnv=@{LOCALAPPDATA=$root;SC_DATA_DIR=$root;SC_PLAYBACK_BENCH='1';SC_BENCH_SCROLL=$null}
        Set-Content "$root/bench.flag" '1'
        Set-Content "$root/isolate.flag" '1'
        Set-Content "$root/settings.json" '{"volume":0.0,"warp":false,"bypass":false}'
        $app=Start-Process -FilePath $binary -WindowStyle Hidden -Environment $profileEnv -ArgumentList "--$mode",'--route',$scene -PassThru
        try {
            Start-Sleep -Seconds 3
            $app.Refresh()
            if($app.HasExited -or $app.MainWindowTitle -ne 'SoundCloud'){throw "No test window"}
            $h=$app.MainWindowHandle
            $step=0;Save-PlayerFrame $app
            foreach($i in 0..6){[void][TestWin]::SetWindowPos($h,[IntPtr]::Zero,0,0,(1180-40*$i),(760-20*$i),22);Start-Sleep -Milliseconds 115}
            # Capture after the resize animation.
            Start-Sleep -Milliseconds 650
            $step=1;Save-PlayerFrame $app
            [void][TestWin]::ShowWindowAsync($h,6)
            Start-Sleep -Milliseconds 700
            [void][TestWin]::ShowWindowAsync($h,9)
            Start-Sleep -Milliseconds 1200
            $app.Refresh()
            if($app.MainWindowHandle -ne $h -or !$app.Responding){throw 'Restore failed'}
            $step=2;Save-PlayerFrame $app
        } finally {
            if(!$app.HasExited){
                [void]$app.CloseMainWindow()
                if(!$app.WaitForExit(5000)){throw "Test process still active PID $($app.Id)"}
            }
        }
    }
    foreach($mode in 'd3d11','glow'){
        foreach($step in 0..2){
            $result=[TestWin]::Compare("$dir/$scene-vulkan-$step.png","$dir/$scene-$mode-$step.png")
            "$scene $mode $step $result"
            if($result -match ' 0 foreground' -or $result -notmatch ' 0/'){throw "Check snapshots in $dir"}
        }
    }
}
