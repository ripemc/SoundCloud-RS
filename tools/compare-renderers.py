"""Generate the offline renderer comparison from experiment 7 logs."""
import sys
import csv
import json
from pathlib import Path
from statistics import median

ROOT = Path(sys.argv[1]) if len(sys.argv) > 1 else Path.cwd()
MODES = ("d3d11", "glow", "vulkan")


def rows(path, named=True):
    with (ROOT / path).open(encoding="utf-8-sig", newline="") as stream:
        return list((csv.DictReader if named else csv.reader)(stream))


def number(value):
    return float(value.replace(",", "."))


def med(records, key):
    return median(number(r[key]) for r in records)


def playback(folder):
    stages = rows(folder + "/stages.csv", False)
    position = rows(folder + "/position.csv", False)
    memory = rows(folder + "/memory.csv")
    samples = [[int(t), *(int(v) / 2**20 for v in values)]
               for t, *values in stages if t.isdigit() and int(t) >= 5]
    start, end = memory[0], memory[-1]
    elapsed = int(end["sec"]) - int(start["sec"])

    def rate(key):
        if not elapsed:
            return float("nan")
        return (int(end[key]) - int(start[key])) / elapsed

    progress = changes = 0
    for a, b in zip(position, position[1:]):
        if a[1] != b[1]:
            changes += 1
        else:
            progress += max(0, int(b[2]) - int(a[2]))
    values = list(zip(*samples))
    print(folder, "seconds", values[0][-1], "progress", progress / 1000,
          "changes", changes, "unresponsive", sum(r["responding"] != "True" for r in memory))
    for label, series in zip(("rust", "private", "total", "commit"), values[1:]):
        print(label, "median/min/max/last60-first60",
              *(round(v, 2) for v in (median(series), min(series), max(series),
                                      median(series[-60:]) - median(series[:60]))))
    print("CPU %, GPU ms/s, dedicated, shared",
          *(round(v, 3) for v in (rate("cpuMs") / 10, rate("gpuMs"),
                                  med(memory, "dedicatedKiB") / 1024,
                                  med(memory, "sharedKiB") / 1024)))
    return [[int(r["sec"]), *(round(int(r[k]) / 1024, 2) for k in
            ("privateKiB", "wsKiB", "commitKiB", "dedicatedKiB", "sharedKiB"))]
            for r in memory]


def main():
    data = {mode: playback(mode) for mode in MODES}
    for extra in ("mailbox", "paced", "bg"):
        playback(extra)
    for mode in MODES:
        folder = "serial-" + mode
        if (ROOT / folder / "memory.csv").exists():
            playback(folder)
        for route in ("home", "search:music"):
            group = [r for r in rows("ab.csv")[3::4]
                     if r["Renderer"] == mode and r["Route"] == route]
            if group:
                print(route, mode, len(group), *(med(group, key) for key in
                      ("PrivateWSMiB", "TotalWSMiB", "PrivateCommitMiB")))
        group = [r for r in rows("scroll.csv") if r["Renderer"] == mode]
        print("scroll", mode, *(med(group, key) for key in
              ("Fps", "P95ms", "P99ms", "GPUmsPerSecond", "PrivateKiB")))
    (ROOT / "comparison.html").write_text(
        HTML.replace("__DATA__", json.dumps(data, separators=(",", ":"))), encoding="utf-8")


HTML = """<!doctype html>
<html lang="ru"><meta charset="utf-8"><meta name="viewport" content="width=device-width">
<title>SoundCloud RS · Три движка</title>
<style>
body{background:#13151a;color:#ededf0;font:16px system-ui;margin:5vh auto;padding:0 4vw;max-width:980px}
h1{font-size:clamp(22px,4vw,36px);margin:8px 0}small,p{color:#adb3c1}select{font:inherit;background:#262932;color:white;padding:8px;border:0;border-radius:8px}
svg{width:100%;touch-action:pan-y}text{fill:#b1b8c5;font:15px system-ui}output{display:flex;gap:15px;flex-wrap:wrap;font-variant-numeric:tabular-nums}
input{width:100%;accent-color:coral}a{color:coral}
</style>
<small>SOUNDCLOUD RS &nbsp; / &nbsp; RENDERERS</small>
<h1>Память при воспроизведении</h1>
<p>30 минут · 3 локальных MP3 · 1180 × 760 · RTX 4070 Ti SUPER</p>
<select aria-label="Счётчик"><option>Частная ОЗУ</option><option>Весь рабочий набор</option>
<option>Частный коммит</option><option>Выделенная видеопамять</option><option>Общая память GPU</option></select> &nbsp; МиБ
<svg viewBox="0 0 920 360" role="img" aria-label="Сравнение трёх движков по времени"></svg>
<input type="range" min="0" max="1800" value="900" aria-label="Секунды">
<output></output>
<p>Выберите момент на шкале. Показаны ближайшие замеры Windows с интервалом около 10 секунд.
Общая память GPU может пересекаться с рабочим набором. Складывать эти показатели нельзя.</p>
<script>
const data=Object.values(__DATA__), colors=['#ff874e','#6ddbc0','#afa4ff'], names=['D3D11','OpenGL','Vulkan FIFO'];
const svg=document.querySelector('svg'), range=document.querySelector('input'), menu=document.querySelector('select');
const x=t=>50+t*0.47;
function draw(){
 const i=menu.selectedIndex+1,t=+range.value,top=Math.ceil(Math.max(...data.flat().map(r=>r[i]))/10)*10;
 const y=n=>315-285*n/top;
 let html='';
 for(let j=0;j<=5;j++){
  const h=y(top*j/5);
  html+='<path d="M50 '+h+'H896" stroke="#363944"/><text x="2" y="'+(h+5)+'">'+top*j/5+'</text>';
 }
 for(let m=0;m<=30;m+=5)html+='<text x="'+x(m*60)+'" y="346" text-anchor="middle">'+m+'′</text>';
 html+='<path stroke="#eee" stroke-dasharray="4 4" d="M'+x(t)+' 20V315"/>';
 let out=Math.floor(t/60)+' мин '+t%60+' с';
 data.forEach((s,j)=>{
  const r=s.reduce((a,b)=>Math.abs(a[0]-t)<Math.abs(b[0]-t)?a:b);
  html+='<polyline stroke="'+colors[j]+'" stroke-width="2.5" fill="none" points="'+s.map(p=>x(p[0])+','+y(p[i])).join(' ')+'"/>';
  html+='<circle r="5" cx="'+x(r[0])+'" cy="'+y(r[i])+'" fill="'+colors[j]+'"/>';
  out+='<b style="color:'+colors[j]+'">'+names[j]+' '+r[i].toFixed(1)+' МиБ</b>';
 });
 svg.innerHTML=html;document.querySelector('output').innerHTML=out;
}
range.oninput=menu.onchange=draw;
svg.onpointermove=e=>{const box=svg.getBoundingClientRect();range.value=((e.clientX-box.left)*920/box.width-50)/0.47;draw()};
draw();
</script></html>"""


if __name__ == "__main__":
    main()
