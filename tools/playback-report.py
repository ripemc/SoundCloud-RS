"""Summarize tools/replay.ps1 output. No audio or account data required."""
import csv
import json
import statistics
import sys
from pathlib import Path


def load(path, headers=None):
    with path.open(encoding="utf-8-sig", newline="") as stream:
        return list(csv.DictReader(stream, fieldnames=headers))


def fmt(n):
    return f"{n:.1f}".replace(".", ",")


def analyze(root):
    memory = load(root / "memory.csv")
    play = load(root / "position.csv", ["s", "track", "ms", "active", "loading"])
    stages = load(root / "stages.csv", ["stage", "live", "private", "ws", "commit"])
    sampled = {int(r["stage"]): r for r in stages if r["stage"].isdigit()}
    times = [int(p["s"]) for p in play]
    changes = [int(b["s"]) for a, b in zip(play, play[1:])
               if a["track"] != b["track"] or int(b["ms"]) + 500 < int(a["ms"])]
    gaps = [b-a for a, b in zip(times, times[1:])]
    stalled = sum(int(a["ms"]) >= int(b["ms"]) and a["track"] == b["track"]
                  and int(b["s"]) not in changes for a, b in zip(play, play[1:]))
    start, end = memory[0], memory[-1]
    wall = int(end["sec"]) - int(start["sec"])
    cpu = (int(end["cpuMs"]) - int(start["cpuMs"])) / (10 * wall)
    data = [[s, *[round(int(sampled[s][k]) / 1048576, 3) for k in ("private", "ws", "commit", "live")]]
            for s in sorted(sampled)]
    print("seconds, transitions, max log gap, non-advancing:", times[-1], changes, max(gaps), stalled)
    print("CPU %, handles, unresponsive samples:", fmt(cpu), start["handles"], end["handles"],
          sum(row["responding"] != "True" for row in memory))
    print("metric, min, median, max, median first minute, median last minute")
    table = []
    for i, label in enumerate(["Частная ОЗУ", "Весь рабочий набор", "Private commit", "Выделения Rust"], 1):
        col = [r[i] for r in data if r[0] >= 5]
        values = [min(col), statistics.median(col), max(col), statistics.median(col[:60]),
                  statistics.median(col[-60:])]
        print(label, *map(fmt, values))
        table.append("<tr><th>" + label + "</th>" + "".join("<td>" + fmt(v) + "</td>" for v in values) + "</tr>")
    return data, changes, "".join(table), fmt(cpu), max(gaps), stalled


if __name__ == "__main__":
    root = Path(sys.argv[1])
    data, changes, rows, cpu, gap, stalled = analyze(root)
    if len(sys.argv) > 2:
        html = (Path(__file__).with_name("playback.html").read_text(encoding="utf-8")
                .replace("@DATA@", json.dumps(data, separators=(",", ":")))
                .replace("@CHANGES@", json.dumps(changes)).replace("@TABLE@", rows)
                .replace("@CPU@", cpu).replace("@GAP@", str(gap)).replace("@STALLED@", str(stalled)))
        Path(sys.argv[2]).write_text(html, encoding="utf-8")
