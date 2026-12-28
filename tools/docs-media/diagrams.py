#!/usr/bin/env python3
"""Draws the diagrams of docs/theory. Run it from anywhere: python3 tools/docs-media/diagrams.py"""
from html import escape
from pathlib import Path

OUT = Path(__file__).resolve().parents[2] / "docs" / "assets" / "theory"
INK, FAINT, LINE, PANEL = "#e2e5e9", "#9aa3ad", "#3b424a", "#1a1d21"
BLUE, AMBER, GREEN, RED, VIOLET, ORANGE = "#3fa7d6", "#e3a12f", "#4caf6a", "#ef5a60", "#9887ef", "#e76624"
DARK = {BLUE: "#14303d", AMBER: "#3a2f16", GREEN: "#17331f", RED: "#3d1a1d", VIOLET: "#2a2546", ORANGE: "#3d2213", LINE: PANEL}
MONO = "ui-monospace, DejaVu Sans Mono, Consolas, monospace"


class Drawing:
    def __init__(self, name, width, height, label):
        self.name, self.parts = name, [
            f'<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 {width} {height}" width="{width}" height="{height}" role="img" aria-label="{escape(label)}" '
            'font-family="Inter, system-ui, -apple-system, Segoe UI, Roboto, Noto Sans, sans-serif">'
            f'<rect width="{width}" height="{height}" rx="6" fill="#131518"/>']

    def add(self, text):
        self.parts.append(text)

    def text(self, x, y, text, size=13, fill=INK, anchor="start", weight=400, mono=False, extra=""):
        self.add(f'<text x="{x:g}" y="{y:g}" font-size="{size}" fill="{fill}" text-anchor="{anchor}" font-weight="{weight}"'
                 f'{f" font-family={chr(34)}{MONO}{chr(34)}" if mono else ""}{extra}>{escape(text)}</text>')

    def box(self, x, y, w, h, colour=LINE, title="", lines=(), fill=None, dash=False, size=14):
        self.add(f'<rect x="{x:g}" y="{y:g}" width="{w:g}" height="{h:g}" rx="4" fill="{fill or DARK[colour]}" stroke="{colour}"{" stroke-dasharray=" + chr(34) + "5 4" + chr(34) if dash else ""}/>')
        rows = ([(title, size, INK, 600)] if title else []) + [(t, 12, FAINT, 400) for t in lines]
        top = y + h / 2 - (len(rows) - 1) * 8.5 + 4.5
        for i, (t, s, f, w8) in enumerate(rows):
            self.text(x + w / 2, top + i * 17, t, s, f, "middle", w8)

    def arrow(self, *points, colour=FAINT, dash=False):
        path = "M" + "L".join(f"{x:g} {y:g}" for x, y in points)
        (x0, y0), (x, y) = points[-2:]
        n = max(1e-9, ((x - x0) ** 2 + (y - y0) ** 2) ** 0.5)
        u, v = (x - x0) / n, (y - y0) / n
        self.add(f'<path d="{path}" fill="none" stroke="{colour}" stroke-width="1.6"{" stroke-dasharray=" + chr(34) + "5 4" + chr(34) if dash else ""}/>'
                 f'<polygon points="{x:g},{y:g} {x - 9 * u - 4.5 * v:.1f},{y - 9 * v + 4.5 * u:.1f} {x - 9 * u + 4.5 * v:.1f},{y - 9 * v - 4.5 * u:.1f}" fill="{colour}"/>')

    def line(self, x1, y1, x2, y2, colour=LINE, width=1, dash=False):
        self.add(f'<line x1="{x1:g}" y1="{y1:g}" x2="{x2:g}" y2="{y2:g}" stroke="{colour}" stroke-width="{width}"{" stroke-dasharray=" + chr(34) + "5 4" + chr(34) if dash else ""}/>')

    def save(self):
        (OUT / f"{self.name}.svg").write_text("".join(self.parts) + "</svg>\n")


def counter():
    d = Drawing("counter", 780, 300, "The hardware counts up. The rate is the rise between two readings divided by the time between them.")
    d.text(20, 32, "What the hardware counts", 14, weight=600)
    d.text(430, 32, "What the monitor shows", 14, weight=600)
    use = [0.2, 0.25, 0.9, 0.3, 0.6]
    x0, y0, step = 50, 240, 62
    d.line(x0, y0, x0 + 5 * step, y0), d.line(x0, 60, x0, y0)
    points, total = [(x0, y0)], 0
    for i, u in enumerate(use):
        total += u
        points.append((x0 + (i + 1) * step, y0 - total * 74))
    d.add(f'<path d="M{"L".join(f"{x:g} {y:g}" for x, y in points)}" fill="none" stroke="{BLUE}" stroke-width="2.4"/>')
    for x, y in points:
        d.add(f'<circle cx="{x:g}" cy="{y:g}" r="4.5" fill="{BLUE}"/>')
    (xa, ya), (xb, yb) = points[2], points[3]
    d.line(xa, ya, xb, ya, AMBER, 1.6, True), d.line(xb, ya, xb, yb, AMBER, 1.6, True)
    d.text(xb + 8, (ya + yb) / 2 + 4, "rise", 13, AMBER), d.text((xa + xb) / 2, ya + 18, "time", 13, AMBER, "middle")
    d.arrow((376, 150), (416, 150), colour=AMBER)
    x1 = 440
    d.line(x1, y0, x1 + 5 * step, y0)
    for i, u in enumerate(use):
        hot = i == 2
        d.add(f'<rect x="{x1 + i * step + 4:g}" y="{y0 - u * 160:g}" width="{step - 8}" height="{u * 160:g}" fill="{AMBER if hot else BLUE}" fill-opacity="{0.9 if hot else 0.65}"/>')
        d.text(x1 + i * step + step / 2, y0 - u * 160 - 7, f"{u * 100:.0f} %", 12, AMBER if hot else FAINT, "middle", mono=True)
    d.text(20, 278, "rate = rise ÷ time. It is the average between two readings, so shorter peaks are flattened.", 13, FAINT)
    d.save()


def life():
    d = Drawing("reading", 780, 330, "The way of one reading: read, correct, calculate, check alerts, record, show. From there it reaches the page, the disk, messages and other programs.")
    steps = [("Read", "from the chip,", "driver or system"), ("Correct", "your factor", "and offset"), ("Calculate", "your own", "sensors"), ("Check", "the alert", "rules"),
             ("Record", "lowest, mean,", "highest"), ("Show", "live view of", "the last hour")]
    colours = [BLUE, LINE, LINE, RED, GREEN, AMBER]
    for i, ((t, *lines), c) in enumerate(zip(steps, colours)):
        x = 20 + i * 126
        d.box(x, 60, 108, 82, c, t, lines)
        d.text(x + 54, 48, str(i + 1), 12, FAINT, "middle", mono=True)
        if i < 5:
            d.arrow((x + 109, 101), (x + 125, 101))
    ends = [(3, RED, "Messages", ["banner, phone,", "command"]), (4, GREEN, "Disk", ["a row a minute,", "for 90 days"]), (5, AMBER, "Browser", ["exports, MQTT,", "assistant"])]
    for i, c, t, lines in ends:
        x = 20 + i * 126 + 54
        w = 108
        d.arrow((x, 143), (x, 208), colour=c), d.box(x - w / 2, 210, w, 74, c, t, lines, size=13)
    d.text(20, 240, "All of it happens once a second,", 13, FAINT), d.text(20, 260, "in this order, on one thread. So the page,", 13, FAINT)
    d.text(20, 280, "the alerts and the history always agree.", 13, FAINT)
    d.save()


def memory_what():
    d = Drawing("memory-parts", 780, 340, "Each program has memory of its own. Some memory is shared by several. The system and the file cache take the rest. Ending a program only gives back its own part.")
    d.text(20, 32, "One RAM, five kinds of owner", 14, weight=600)
    x, parts = 20, [("Browser", 170, BLUE, "own"), ("Editor", 110, BLUE, "own"), ("Shared", 70, VIOLET, "by both"), ("System", 60, AMBER, "tables"), ("File cache", 190, GREEN, "given up on demand"), ("Free", 140, LINE, "")]
    at = {}
    for name, w, c, note in parts:
        d.box(x, 50, w - 4, 70, c, name, [note] if note else [], size=13)
        at[name], x = (x, w), x + w
    for name in ("Browser", "Editor"):
        (x, w), y = at[name], 156 if name == "Browser" else 142
        end = at["Shared"][0] + (45 if name == "Browser" else 20)
        d.arrow((x + w / 2, 122), (x + w / 2, y), (end, y), (end, 124), colour=VIOLET, dash=True)
    d.text(400, 150, "both use it, neither owns it", 12, VIOLET)
    d.text(20, 192, "After the browser has ended", 14, weight=600)
    x = 20
    for name, w, c, note, dash in [("back", 170, GREEN, "free again", True), ("Editor", 110, BLUE, "own", False), ("Shared", 70, VIOLET, "still used", False), ("System", 60, AMBER, "tables", False), ("File cache", 190, GREEN, "", False), ("Free", 140, LINE, "", False)]:
        d.box(x, 210, w - 4, 70, c, "Given back" if name == "back" else name, [note] if note else [], fill="#131518" if dash else None, dash=dash, size=13)
        x += w
    d.text(20, 314, "The map counts only a program's own part, because that is exactly what ending it returns.", 13, FAINT)
    d.save()


def held_since():
    """Runs the rule of src/memory.rs over a made-up course and films it."""
    amounts = [1.0] * 6 + [4.0] * 9 + [6.2] * 8 + [5.9] * 5 + [1.2] * 6 + [5.0] * 10
    steps, since = [], []
    for t, a in enumerate(amounts):
        begin = t
        while steps and steps[-1][1] >= a:
            begin = steps.pop()[0]
        if not steps or a > steps[-1][1] * 1.05:
            steps.append((begin, a))
        since.append(next((s for s, least in steps if least >= a * 0.9), steps[-1][0]))
    n, x0, y0, dx, dy, second = len(amounts), 60, 236, 15.4, 27, 0.32
    total = n * second + 2.5
    d = Drawing("held-since", 780, 320, "The memory of a program over time. The mark for held since jumps when the program takes much more, stays when it gives a little back, and starts afresh after most was given back.")
    d.text(20, 30, "Memory of one program", 14, weight=600)
    for g in (2, 4, 6):
        d.line(x0, y0 - g * dy, x0 + n * dx, y0 - g * dy, "#23272c"), d.text(x0 - 8, y0 - g * dy + 4, f"{g} GB", 12, FAINT, "end", mono=True)
    d.line(x0, y0, x0 + n * dx, y0)
    keys = ";".join(f"{min(1, i * second / total):.4f}" for i in range(n + 1)) + ";1"

    def play(attribute, values):
        return f'<animate attributeName="{attribute}" dur="{total:g}s" repeatCount="indefinite" calcMode="discrete" keyTimes="{keys}" values="{";".join(f"{v:g}" for v in [*values, values[-1], values[-1]])}"/>'
    for t, a in enumerate(amounts):
        held = [1 if i >= t else 0 for i in range(n)]
        colour = [AMBER if since[i] <= t <= i else BLUE for i in range(n)]
        fills = ";".join([*colour, colour[-1], colour[-1]])
        d.add(f'<rect x="{x0 + t * dx:g}" y="{y0 - a * dy:g}" width="{dx - 2:g}" height="{a * dy:g}" fill="{colour[-1]}">{play("opacity", held)}'
              f'<animate attributeName="fill" dur="{total:g}s" repeatCount="indefinite" calcMode="discrete" keyTimes="{keys}" values="{fills}"/></rect>')
    xs = [x0 + s * dx for s in since]
    d.add(f'<line x1="{xs[-1]:g}" x2="{xs[-1]:g}" y1="50" y2="{y0 + 8}" stroke="{AMBER}" stroke-width="2">{play("x1", xs)}{play("x2", xs)}</line>')
    d.add(f'<text x="{xs[-1] + 6:g}" y="58" font-size="13" font-weight="600" fill="{AMBER}">held since{play("x", [x + 6 for x in xs])}</text>')
    for t, text in ((6, "takes 4 GB"), (15, "takes more"), (23, "gives a little back"), (28, "frees most"), (34, "takes it anew")):
        d.text(x0 + t * dx, y0 + (40 if t == 23 else 24), text, 12, FAINT)
    d.text(20, 304, "Amber: nine tenths of the present amount have been held without a break since then.", 13, FAINT)
    d.save()


def end_program():
    d = Drawing("end-program", 780, 350, "Before a program is ended, four questions are asked. Then it is asked to close, and only after three seconds may it be ended by force.")
    checks = [("Is it allowed?", ["end_programs is on,", "request has the header"]), ("Not itself?", ["nor a program", "it runs inside"]), ("Still the same?", ["number and start time", "fit what you saw"]), ("Is it yours?", ["not the system's or", "another user's"])]
    for i, (t, lines) in enumerate(checks):
        x = 20 + i * 190
        d.box(x, 40, 170, 78, BLUE, t, lines)
        d.arrow((x + 85, 119), (x + 85, 146), colour=RED)
        if i < 3:
            d.arrow((x + 171, 79), (x + 189, 79))
    d.box(20, 148, 740, 34, RED, "", ["Any “no”: refused, and the page says why"])
    d.arrow((760, 79), (770, 79), (770, 206), (105, 206), (105, 226), colour=GREEN)
    d.text(440, 200, "all yes", 12, GREEN, "middle")
    d.box(20, 228, 170, 70, GREEN, "Asked to close", ["it can save its work"])
    d.arrow((191, 263), (243, 263)), d.text(217, 253, "3 s", 12, FAINT, "middle")
    d.box(245, 228, 150, 70, LINE, "Gone?", ["it is looked up again"])
    d.arrow((396, 263), (448, 263)), d.text(422, 253, "no", 12, FAINT, "middle")
    d.box(450, 228, 140, 70, AMBER, "You are asked", ["by force?"])
    d.arrow((591, 263), (618, 263)), d.box(620, 228, 140, 70, RED, "Ended at once", ["unsaved work is lost"])
    d.arrow((320, 299), (320, 330), (380, 330), colour=GREEN), d.text(388, 334, "yes: done, and its memory is free", 12, GREEN)
    d.save()


def unload():
    d = Drawing("unload", 780, 360, "The monitor asks the model server what is loaded. When you press unload, it tells the server to let go. The server frees the memory of the card and keeps running.")
    lanes = [("You", 80), ("System Monitor", 280), ("Model server", 500), ("Graphics card", 690)]
    for name, x in lanes:
        d.box(x - 65, 20, 130, 34, LINE, name, size=13), d.line(x, 54, x, 335, LINE, 1, True)

    def say(a, b, y, text, colour=FAINT):
        d.arrow((lanes[a][1], y), (lanes[b][1] + (-3 if b > a else 3), y), colour=colour)
        d.text((lanes[a][1] + lanes[b][1]) / 2, y - 7, text, 12, INK, "middle")
    say(1, 2, 88, "what is loaded?"), say(2, 1, 116, "llama3.1:8b, 5.5 GiB", BLUE), say(1, 0, 144, "box and Unload button", BLUE)
    d.line(20, 164, 760, 164, "#23272c")
    say(0, 1, 194, "Unload…, confirmed", AMBER), say(1, 2, 222, "keep it for 0 seconds", AMBER), say(2, 3, 250, "frees the model", GREEN)
    say(3, 1, 278, "next look: 5.5 GiB less", GREEN), say(1, 0, 306, "the box is gone", GREEN)
    d.text(500, 330, "keeps running, loads again on demand", 12, FAINT, "middle")
    d.save()


def programs():
    d = Drawing("programs", 780, 370, "Every three seconds all processes are read, added up by program, and the top ten of each measure kept. The last hour stays in memory, longer times come from the history.")
    d.text(20, 30, "Every 3 seconds", 14, weight=600)
    for i, (t, c) in enumerate((("browser 9 %", BLUE), ("browser 4 %", BLUE), ("browser 3 %", BLUE), ("train.py 30 %", ORANGE), ("mail 1 %", GREEN))):
        d.box(20, 46 + i * 32, 130, 26, c, "", [t])
    d.arrow((156, 122), (194, 122)), d.text(175, 112, "add up", 12, FAINT, "middle")
    for i, (t, c) in enumerate((("train.py 30 %", ORANGE), ("browser 16 %", BLUE), ("mail 1 %", GREEN))):
        d.box(200, 78 + i * 32, 130, 26, c, "", [t])
    d.arrow((336, 122), (374, 122)), d.text(355, 112, "top 10", 12, FAINT, "middle")
    d.box(380, 60, 170, 56, AMBER, "Last hour", ["in memory, every look"]), d.box(380, 136, 170, 56, GREEN, "History", ["busiest, 1 or 15 minutes"])
    d.arrow((551, 88), (590, 110), colour=AMBER), d.arrow((551, 164), (590, 142), colour=GREEN)
    d.box(592, 86, 168, 80, BLUE, "Chart", ["up to 1 h: memory", "longer: history"])
    d.text(20, 236, "In the chart", 14, weight=600)
    import math
    x0, y0, w, n = 20, 344, 740, 74
    low = [0.0] * n
    for k, c in enumerate((BLUE, ORANGE, GREEN, LINE)):
        high = [low[i] + (20 + 8 * math.sin(i / 7), 34 if 26 < i < 56 else 4, 7, 10 + 3 * math.sin(i / 3))[k] for i in range(n)]
        top = [f"{x0 + i * w / (n - 1):.1f} {y0 - h:.1f}" for i, h in enumerate(high)]
        base = [f"{x0 + i * w / (n - 1):.1f} {y0 - b:.1f}" for i, b in enumerate(low)]
        d.add(f'<path d="M{"L".join(top + base[::-1])}z" fill="{c}" fill-opacity="0.65"/>')
        low = high
    d.text(420, 306, "train.py", 12, INK, "middle"), d.text(300, 338, "browser", 12, INK, "middle"), d.text(180, 236, "programs lie on top of each other, so the upper edge is all of them together", 12, FAINT)
    d.save()


def tree(d, x, y, items, colour=BLUE):
    """items: (level, name, size, colour or None)."""
    for i, (level, name, size, c) in enumerate(items):
        yy = y + i * 34
        d.box(x + level * 28, yy, 250 - level * 28, 26, c or LINE)
        d.text(x + level * 28 + 10, yy + 18, name, 13), d.text(x + 240, yy + 18, size, 12, FAINT if not c else INK, "end", mono=True)
        if level:
            d.add(f'<path d="M{x + level * 28 - 14} {yy - 8}V{yy + 13}H{x + level * 28}" fill="none" stroke="{LINE}"/>')


def disk_scan():
    d = Drawing("disk-scan", 780, 330, "Several threads read folders. Each folder first adds up its own files. Then the sizes are added from the innermost folders outwards.")
    d.text(20, 30, "1. Threads read folders", 14, weight=600)
    d.box(20, 48, 150, 60, AMBER, "To do", ["folders not read yet"])
    for i in range(3):
        d.box(230, 40 + i * 34, 110, 26, BLUE, "", [f"thread {i + 1}"])
        d.arrow((171, 78), (228, 53 + i * 34))
    d.arrow((285, 142), (285, 164), (95, 164), (95, 110), dash=True), d.text(190, 180, "found: more folders", 12, FAINT, "middle")
    for i, (t, c) in enumerate((("links are not followed", RED), ("other drives are left out", RED), ("a file with two names counts once", GREEN), ("files count with the room they really take", GREEN))):
        d.add(f'<circle cx="28" cy="{208 + i * 24}" r="4" fill="{c}"/>'), d.text(42, 212 + i * 24, t, 13)
    d.text(430, 30, "2. Sizes are added up from the inside", 14, weight=600)
    tree(d, 430, 48, [(0, "home", "870 GB", GREEN), (1, "Videos", "610 GB", BLUE), (2, "2025", "400 GB", None), (2, "2026", "210 GB", None), (1, "projects", "260 GB", BLUE), (2, "models", "245 GB", None), (2, "source", "15 GB", None)])
    d.arrow((722, 260), (722, 60), colour=GREEN), d.text(735, 164, "adds up", 12, GREEN, "middle", extra=' transform="rotate(-90 735 164)"')
    d.save()


def disk_growth():
    d = Drawing("disk-growth", 780, 360, "Two scans are compared folder by folder. A folder that grew because of one folder inside it is not listed twice.")
    d.text(20, 30, "A week ago", 14, weight=600), d.text(300, 30, "Now", 14, weight=600), d.text(585, 30, "Growth list", 14, weight=600)
    tree(d, 20, 48, [(0, "home", "800 GB", None), (1, "Downloads", "40 GB", None), (1, "projects", "200 GB", None), (2, "models", "190 GB", None), (1, "Videos", "560 GB", None)])
    tree(d, 300, 48, [(0, "home", "870 GB", ORANGE), (1, "Downloads", "50 GB", ORANGE), (1, "projects", "260 GB", LINE), (2, "models", "250 GB", ORANGE), (1, "Videos", "560 GB", None)])
    for y, t in ((82, "+70"), (116, "+10"), (150, "+60"), (184, "+60"), (218, "0")):
        d.text(556, y - 16, t, 12, FAINT, mono=True)
    d.box(605, 82, 155, 40, ORANGE, "models  +60 GB", size=13), d.box(605, 130, 155, 40, ORANGE, "Downloads  +10 GB", size=13)
    d.line(20, 236, 760, 236, "#23272c")
    d.text(20, 264, "projects also grew by 60 GB, but all of that is in models. Listing both would count it twice.", 13)
    d.text(20, 288, "So every line stands for its own part, and the lines add up to the growth of the whole: 60 + 10 = 70 GB.", 13)
    d.text(20, 326, "A folder that was too small to be kept in the earlier scan is marked “new”.", 13, FAINT)
    d.save()


def disk_kept():
    d = Drawing("disk-kept", 780, 200, "All scans of the last two days are kept, then one a day for a month, then one a week for two years.")
    zones = [(560, 200, AMBER, "2 days", "every scan", 16), (300, 256, BLUE, "1 month", "one a day", 15), (20, 276, GREEN, "2 years", "one a week", 14)]
    for x, w, c, t, note, n in zones:
        d.box(x, 60, w, 60, c)
        for i in range(n):
            d.add(f'<circle cx="{x + (i + 0.5) * w / n:.1f}" cy="90" r="{4 if c != AMBER else 3.4}" fill="{c}"/>')
        d.text(x + w / 2, 144, t, 14, INK, "middle", 600), d.text(x + w / 2, 163, note, 12, FAINT, "middle")
    d.text(20, 40, "older", 13, FAINT), d.text(760, 40, "now", 13, FAINT, "end"), d.arrow((70, 35), (720, 35))
    d.text(20, 188, "Each dot is a saved scan with its 5000 largest folders. What is older than two years is deleted.", 12, FAINT)
    d.save()


def bad_sector():
    """The search of src/disks/surface.rs: halve what cannot be read, down to 4 KiB."""
    size, bad, reads = 256, 181, []           # pieces of 4 KiB in a block of 1 MiB

    def examine(at, length, level):
        fails = at <= bad < at + length
        reads.append((at, length, level, fails))
        if fails and length > 1:
            half = (length + 1) // 2
            examine(at, half, level + 1), examine(at + half, length - half, level + 1)
    examine(0, size, 0)
    d = Drawing("bad-sector", 780, 370, "A block of one mebibyte cannot be read. It is halved again and again. The readable halves turn green, until a single piece of four kibibytes is left.")
    x0, w, y0, dy, each = 130, 620, 48, 30, 0.55
    total = len(reads) * each + 3
    d.text(20, 30, "Closing in on one bad place", 14, weight=600)
    for level in range(9):
        k = size >> level
        d.text(120, y0 + level * dy + 15, f"{k * 4} KiB" if k < 256 else "1 MiB", 12, FAINT, "end", mono=True)
        d.add(f'<rect x="{x0}" y="{y0 + level * dy}" width="{w}" height="21" rx="2" fill="{PANEL}"/>')
    for i, (at, length, level, fails) in enumerate(reads):
        colour, k = RED if fails else GREEN, i * each / total
        last = fails and length == 1
        x, width = x0 + at * w / size, max(3 if not last else 5, length * w / size - 1)
        d.add(f'<rect x="{x:.1f}" y="{y0 + level * dy}" width="{width:.1f}" height="21" rx="2" fill="{colour}" fill-opacity="{1 if last else 0.75}">'
              f'<animate attributeName="opacity" dur="{total:g}s" repeatCount="indefinite" calcMode="discrete" keyTimes="0;{max(k, 0.0001):.4f}" values="0;1"/></rect>')
    d.text(20, 342, f"{len(reads)} reads narrow 1 MiB down to 4 KiB. All other data in the block is known to be fine.", 13, FAINT)
    for x, c, t in ((560, GREEN, "could be read"), (670, RED, "could not")):
        d.add(f'<rect x="{x}" y="21" width="11" height="11" rx="2" fill="{c}"/>'), d.text(x + 17, 31, t, 12, FAINT)
    d.save()


def test_loop():
    d = Drawing("test-loop", 780, 320, "One block of work gives a reference. Then every thread repeats the same work and compares each result bit by bit.")
    d.box(20, 50, 150, 70, AMBER, "Do the work once", ["matrices, then a hash"]), d.arrow((171, 85), (208, 85))
    d.box(210, 50, 150, 70, AMBER, "Reference", ["confirmed five times"]), d.text(20, 34, "At the start", 13, FAINT)
    d.text(20, 162, "Then, on every thread, until the time is up", 13, FAINT)
    for i, (t, c, r) in enumerate((("CPU 0", GREEN, "8f3a…c1"), ("CPU 1", GREEN, "8f3a…c1"), ("CPU 2", RED, "8f3b…c1"))):
        y = 176 + i * 42
        d.box(20, y, 90, 32, LINE, t, size=13), d.arrow((111, y + 16), (148, y + 16)), d.box(150, y, 120, 32, BLUE, "", ["same work"])
        d.arrow((271, y + 16), (308, y + 16)), d.box(310, y, 110, 32, c), d.text(365, y + 21, r, 13, INK, "middle", mono=True)
        d.arrow((421, y + 16), (478, y + 16)), d.text(449, y + 10, "same?", 11, FAINT, "middle")
        d.box(480, y, 280, 32, c, "", ["yes: counts for the score, next round" if c == GREEN else "no: CPU 2 computed wrongly, stop"])
    d.arrow((361, 85), (440, 85), (440, 172), dash=True, colour=AMBER), d.text(452, 130, "compared bit by bit with the reference", 12, AMBER)
    d.save()


def vpn():
    d = Drawing("vpn", 780, 270, "A program's data goes to the VPN's card, is packed by the VPN program and leaves through the Wi-Fi. Everything counts it once, at the Wi-Fi.")
    d.box(20, 60, 120, 60, BLUE, "Program", ["10 MB"]), d.arrow((141, 90), (188, 90), colour=BLUE)
    d.box(190, 60, 130, 60, VIOLET, "VPN card", ["wg0, 10 MB"]), d.arrow((321, 90), (368, 90), colour=VIOLET)
    d.box(370, 60, 130, 60, VIOLET, "VPN program", ["packs and encrypts"]), d.arrow((501, 90), (548, 90), colour=VIOLET)
    d.box(550, 60, 100, 60, GREEN, "Wi-Fi", ["10 MB again"]), d.arrow((651, 90), (698, 90), colour=GREEN), d.text(704, 95, "Internet", 13)
    d.box(20, 170, 120, 44, LINE, "Other program", size=13), d.arrow((141, 192), (600, 192), (600, 122), colour=GREEN), d.text(330, 184, "without the VPN", 12, FAINT, "middle")
    d.text(255, 48, "“VPN” counts here", 12, VIOLET, "middle"), d.text(600, 48, "“Everything” counts here", 12, GREEN, "middle")
    d.text(20, 250, "The same 10 MB pass both cards. Adding the cards up would count them twice.", 13, FAINT)
    d.save()


def assistant():
    d = Drawing("assistant", 780, 320, "The model asks for tools, the monitor carries them out and returns short answers. This repeats until the model can answer. What changes something needs your click.")
    d.box(20, 110, 130, 70, LINE, "You", ["“Why is it loud?”"]), d.box(290, 110, 180, 70, AMBER, "Language model", ["chooses the next step"]), d.box(610, 40, 150, 210, BLUE)
    d.text(685, 64, "Tools", 14, INK, "middle", 600)
    for i, t in enumerate(("read sensors", "look at history", "scan drivers", "check health", "who uses memory")):
        d.box(622, 78 + i * 33, 126, 26, LINE, "", [t])
    d.arrow((151, 135), (288, 135)), d.arrow((288, 160), (152, 160), colour=GREEN), d.text(220, 177, "answer", 12, GREEN, "middle")
    d.arrow((471, 130), (608, 130), colour=AMBER), d.text(540, 121, "asks for one", 12, AMBER, "middle")
    d.arrow((608, 162), (472, 162), colour=BLUE), d.text(540, 180, "figures with units", 12, BLUE, "middle")
    d.text(540, 208, "again and again", 12, FAINT, "middle")
    d.text(20, 290, "The model only ever sees what a tool returns. The steps it took are shown under each answer.", 13, FAINT)
    d.save()


for draw in (counter, life, memory_what, held_since, end_program, unload, programs, disk_scan, disk_growth, disk_kept, bad_sector, test_loop, vpn, assistant):
    draw()
    print("drawn", draw.__name__)
