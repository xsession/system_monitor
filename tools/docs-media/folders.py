#!/usr/bin/env python3
"""Fill the stand-in home with files in eight weekly steps, and have System Monitor scan it after each.

folders.py FOLDER PROGRAM: uses the same folder as demo.sh, which must not be running. Takes 2.5 GB of real space."""
import os
import subprocess
import sys
import time
from pathlib import Path

WORK, HERE = Path(sys.argv[1]).resolve(), Path(__file__).resolve().parent
HOME, SAVED = WORK / "home", WORK / "data" / "disk-usage"
WEEK, NOW = 7 * 86400, time.time()
WEEKS = 8


def put(name: str, mib: float, week: int) -> None:
    path = HOME / name
    path.parent.mkdir(parents=True, exist_ok=True)
    with open(path, "wb") as f:
        os.posix_fallocate(f.fileno(), 0, int(mib * 2**20))
    then = NOW - (WEEKS - week) * WEEK
    os.utime(path, (then, then))


def step(week: int) -> None:
    if week == 0:
        for i, mib in enumerate((210, 160, 95, 60)):
            put(f"Videos/holiday-{2023 + i}.mp4", mib, 0)
        for i in range(60):
            put(f"Pictures/{2024 + i % 3}/photo-{i:03}.jpg", 3.2 + i % 5, 0)
        for i in range(40):
            put(f"Music/album-{i // 10 + 1}/track-{i % 10 + 1:02}.flac", 4 + i % 3, 0)
        put("Documents/scans.pdf", 24, 0)
        put("Documents/thesis.docx", 6, 0)
        put("Downloads/linux-image.iso", 180, 0)
        put("projects/website/node_modules.tar", 45, 0)
    put(f"projects/classifier/checkpoints/epoch-{week:02}.pt", 90, week)
    put(f"Downloads/archive-{week}.zip", 14 + 5 * (week % 3), week)
    put(f".cache/browser/block-{week}", 11, week)
    if week == 5:
        put("Videos/interview-raw.mov", 230, week)
    if week == 6:
        (HOME / "Videos/holiday-2024.mp4").unlink()


for week in range(WEEKS + 1):
    if week < WEEKS:
        step(week)
    before = set(SAVED.glob("*.json"))
    subprocess.run([HERE / "demo.sh", WORK, sys.argv[2], "system-monitor", "--config", ".monitor.toml", "space", "/home/demo"],
                   check=True, stdout=subprocess.DEVNULL)
    if week == WEEKS:
        break
    (new,) = set(SAVED.glob("*.json")) - before
    head, rest = new.read_text().split("\n", 1)
    was, then = new.stem.split("-")[1], str(int((NOW - (WEEKS - week) * WEEK + 3600) * 1000))
    new.unlink()
    (SAVED / new.name.replace(was, then)).write_text(head.replace(was, then) + "\n" + rest)
print(*sorted(p.name for p in SAVED.iterdir()), sep="\n")
