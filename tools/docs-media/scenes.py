#!/usr/bin/env python3
"""Films every picture and clip of the docs that shows the dashboard: scenes.py [NAME...]

Start demo.sh and front.py first (see README.md)."""
import sys
import time
from pathlib import Path

from recorder import Recorder

OUT = Path(__file__).resolve().parents[2] / "docs" / "assets" / "tutorial"
URL = "http://127.0.0.1:8660/"
PAGES = ["overview", "sensors", "graphs", "memory", "benchmarks", "drivers", "network", "disks", "health", "alerts", "hardware"]


def rail(r, page):
    r.click(f'#rail button[data-page="{page}"]', after=0.6)


def tour(r):
    r.open(URL, {"page": '"overview"'})
    r.say("System Monitor: a short tour", 2.5)
    r.say("The Overview shows the most important values, live"), r.hold(4, live=True)
    r.go("#processes"), r.say("Programs: what is busy right now"), r.hold(3, live=True)
    r.go("#hot"), r.say("Temperatures: the hottest part comes first"), r.hold(3, live=True)
    rail(r, "sensors"), r.say("Sensors: every reading of the PC, with lowest, highest and average"), r.hold(3.5, live=True)
    rail(r, "graphs"), r.say("Graphs: any sensor over time, up to 90 days back"), r.hold(3.5, live=True)
    rail(r, "memory"), r.say("Memory: who holds the RAM and the graphics memory"), r.hold(4, live=True)
    rail(r, "benchmarks"), r.say("Tests: does the PC compute correctly, and how fast?"), r.hold(3.5)
    rail(r, "disks"), time.sleep(1.5), r.say("Disks: what takes the space, and what makes it grow"), r.hold(4)
    rail(r, "health"), r.say("Health: what needs attention, and what happened lately"), r.hold(3.5)
    rail(r, "alerts"), r.say("Alerts: get told when something is wrong"), r.hold(3.5)
    rail(r, "overview"), r.say("Everything stays on your PC"), r.hold(3, live=True)
    r.save(OUT / "tour.mp4")


def overview(r):
    r.open(URL, {"page": '"overview"'})
    time.sleep(2)
    r.still(OUT / "overview.png")


def arrange(r):
    r.open(URL, {"page": '"overview"'})
    r.hold(1)
    r.move(r.js("return document.getElementById('rail').getBoundingClientRect().right"), 420, 0.6)
    r.say("Drag the edge of the bar until the names appear"), r.hold(1)
    r.drag(156, 420), r.hold(1.2)
    r.say("A right click shows what can be done")
    r.menu("#hot tbody tr:nth-child(2) td"), r.hold(2)
    r.act({"type": "keyDown", "value": "\ue00c"}, {"type": "keyUp", "value": "\ue00c"}, kind="key")
    r.say("A double click brings back the usual size")
    x = r.js("return document.getElementById('rail').getBoundingClientRect().right")
    r.move(x, 520), r.press(double=True), r.hold(1.5)
    r.save(OUT / "arrange.gif", 900)


GRAPHS = {"page": '"graphs"', "show-usage": "true", "show-cores": "true", "usage-of": '"cpu"'}


def busy(r):
    """Which program was it? From a peak to its cause."""
    r.open(URL, {**GRAPHS, "show-usage": "false", "show-cores": "false"})
    r.say("The fan was loud. Which program was it?", 2.5)
    r.say("1. On Graphs, tick “CPU threads”"), r.click("#show-cores"), r.hold(1.5)
    r.go("#cores"), r.say("Every line is a CPU thread; brighter means busier"), r.hold(3, live=True)
    r.say("2. Tick “programs”"), r.click("#show-usage"), time.sleep(1.5), r.hold(0.5)
    r.go("#usage", at=(0.55, 0.6)), r.say("The programs lie on top of each other"), r.hold(1.5)
    r.move(*r.middle("#usage", at=(0.8, 0.6)), 1.4), r.say("Point at the hump: the list names the program"), r.hold(3.5)
    r.go("#usage-table tbody tr:nth-child(1) td"), r.say("“Most at” is the time of its peak, “Last busy” when it ended"), r.hold(3.5)
    r.say("3. The same for the RAM"), r.click("#usage-of button", "RAM"), time.sleep(1.5), r.hold(3)
    r.go("#usage", at=(0.7, 0.5)), r.say("A step up: a program was started and took memory"), r.hold(3)
    r.save(OUT / "busy-program.mp4")


def busy_stills(r):
    r.open(URL, GRAPHS)
    time.sleep(2)
    r.still(OUT / "programs-over-time.png", "#usage-panel")
    r.still(OUT / "threads-map.png", "#cores-panel")
    r.js("const s = document.getElementById('cores-look'); s.value = 'small'; s.dispatchEvent(new Event('change', { bubbles: true }))")
    time.sleep(2.5)
    r.still(OUT / "threads-charts.png", "#cores-panel")


def memory_stills(r):
    r.open(URL, {"page": '"memory"', "memory-tint": '"what"'})
    time.sleep(1.5)
    r.still(OUT / "memory.png")
    r.click("#memory-tint button", "since when")
    time.sleep(1)
    r.still(OUT / "memory-since.png")
    r.frames = []


def memory(r):
    """Near the end, because it unloads a model and ends the busy program. The PC then cools down for the benchmark."""
    r.open(URL, {"page": '"memory"', "memory-tint": '"what"'})
    r.say("Where did the memory go?", 2.5)
    r.say("Each box is a program, as large as its share"), r.go("#ram-map g.program text", "browser"), r.hold(2.5)
    r.say("Point at a box: how much, and since when"), r.go("#ram-map g.program", "video-editor"), r.hold(3.5)
    r.say("Orange boxes are models that can be unloaded"), r.go("#card-maps g.program", "ComfyUI"), r.hold(3)
    r.say("Unload: the program keeps running"), r.click("#models button", "Unload"), r.hold(2)
    r.click("dialog[open] button.primary, dialog[open] button.danger"), time.sleep(3.5), r.hold(1.5)
    r.go("#card-maps"), r.say("The graphics memory is free again"), r.hold(3)
    r.say("End: right-click a box"), r.menu("#ram-map g.program", "video-editor"), r.hold(1.5)
    r.click("[role=menu] button, [role=menuitem]", "End"), r.hold(2.5)
    r.say("It is asked to close, as at shutdown"), r.click("dialog[open] button.primary, dialog[open] button.danger"), time.sleep(3.5), r.hold(2)
    r.say("Its memory is back, and the list is shorter"), r.hold(3)
    r.save(OUT / "memory.mp4")


def disks(r):
    r.open(URL, {"page": '"disks"', "map-tint": '"kind"'})
    r.say("The disk is filling up. What takes the space?", 2.5)
    r.say("1. Scan a folder or a whole drive"), r.click("#scan-folder"), r.type("/home/demo"), r.click("#scan-form button"), time.sleep(2), r.hold(1.5)
    r.say("2. The map: every box is a folder or file"), r.go("#map g[data-path]", "Videos", at=(0.5, 0.7)), r.hold(3)
    r.say("Click to go in"), r.press(after=1.2), r.hold(2.5)
    r.say("And back with the path"), r.click("#crumbs button", "/home/demo", after=1.2)
    r.say("3. Colour by growth: what got bigger?"), r.click("#map-tint button", "Growth"), r.choose("#since", None), r.hold(3)
    r.go("#areas tbody tr:nth-child(1) td"), r.say("The Growth list names the places, the worst first"), r.hold(4)
    r.go("#trend"), r.say("And shows them week by week"), r.hold(3.5)
    r.save(OUT / "disks.mp4")


def disk_stills(r):
    r.open(URL, {"page": '"disks"', "map-tint": '"kind"'})
    r.click("#scan-folder"), r.type("/home/demo"), r.click("#scan-form button")
    time.sleep(3)
    r.frames = []
    r.still(OUT / "disks.png")
    r.choose("#since", None)
    r.js("document.querySelector('#map-tint [data-tint=growth]').click()")
    time.sleep(1)
    r.still(OUT / "disk-growth.png", "#growth-panel")
    r.still(OUT / "disk-map-growth.png", "#map-panel")


def surface(r):
    r.size(900, 640)
    r.open(URL, {"page": '"disks"'})
    r.js("document.getElementById('surface-panel').scrollIntoView({ block: 'end' })")
    time.sleep(1)
    r.click("#surface-full"), r.lapse(15, 7), r.hold(1)
    r.go("#surface table", at=(0.3, 0.6)), r.hold(3.5)
    r.save(OUT / "bad-sectors.mp4", poster=0.9)
    r.size(1280, 800)


def benchmark(r):
    r.open(URL, {"page": '"benchmarks"'})
    r.say("One click: how fast is this PC?", 2.5)
    r.click("#quick button.primary", "Benchmark"), r.say("Short runs, one after another. Every result is checked")
    r.lapse(32, 9)
    time.sleep(3)
    r.go("#quick tbody tr"), r.say("The score, and how it compares with your best run"), r.hold(3.5)
    r.go("#comparison"), r.say("Compare: all runs side by side, with temperatures"), r.hold(3.5)
    r.choose("#stress-time", "60"), r.say("Stress test: the same work for longer, to find mistakes")
    r.click("#quick button:not(.primary)", "Stress"), r.lapse(24, 7)
    r.go("#running"), r.say("“Wrong results” must stay at 0"), r.lapse(6, 3)
    r.go("#stop-test"), r.say("Stop ends it at any time"), r.press(after=2.5), r.hold(2)
    r.save(OUT / "benchmark.mp4")
    r.say("")
    r.js("document.querySelector('.page:not([hidden])').scrollTop = 0")
    r.still(OUT / "tests.png")


SCENES = {f.__name__: f for f in (overview, tour, arrange, busy_stills, busy, disk_stills, disks, surface, memory_stills, memory, benchmark)}

if __name__ == "__main__":
    r = Recorder()
    try:
        for name in sys.argv[1:] or SCENES:
            t = time.time()
            SCENES[name](r)
            print(f"{name} took {time.time() - t:.0f} s")
    except Exception:
        Path("/tmp/docs-media-failure.png").write_bytes(r.shot())
        raise
    finally:
        r.quit()
