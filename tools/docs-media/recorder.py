"""Records the dashboard in a headless Firefox: real pointer and keyboard actions, a visible pointer, and captions.

Needs a running geckodriver (GECKODRIVER_URL, by default http://127.0.0.1:4444) and ffmpeg. No Python packages."""
import base64
import json
import os
import shutil
import subprocess
import tempfile
import time
import urllib.error
import urllib.request
from pathlib import Path

DRIVER = os.environ.get("GECKODRIVER_URL", "http://127.0.0.1:4444")
ELEMENT = "element-6066-11e4-a52e-4f735466cecf"
OVERLAY = """
document.getElementById("rec")?.remove();
const r = document.createElement("div"); r.id = "rec";
r.style.cssText = "position:fixed;inset:0;z-index:99999;pointer-events:none";
r.innerHTML = `<div id="rec-cap" style="position:absolute;left:50%;bottom:44px;transform:translateX(-50%);max-width:820px;padding:11px 20px;border-radius:8px;background:#0b0d0ff2;border:1px solid #e3a12f;color:#f2f4f6;font:600 19px/1.4 system-ui,sans-serif;text-align:center;box-shadow:0 6px 24px #000a;display:none"></div>
<div id="rec-ring" style="position:absolute;width:34px;height:34px;margin:-17px 0 0 -17px;border:3px solid #e3a12f;border-radius:50%;display:none"></div>
<svg id="rec-at" viewBox="0 0 24 24" width="26" height="26" style="position:absolute;left:640px;top:400px"><path d="M3 2l7.5 19 2.6-7.6L21 10.8z" fill="#fff" stroke="#111" stroke-width="1.4" stroke-linejoin="round"/></svg>`;
document.documentElement.append(r);
"""


class Recorder:
    def __init__(self, width=1280, height=800):
        self.width, self.height, self.x, self.y = width, height, width / 2, height / 2
        self.folder = Path(tempfile.mkdtemp(prefix="docs-media-", dir="/dev/shm" if Path("/dev/shm").is_dir() else None))
        self.frames, self.shown = [], ""
        options = {"args": ["-headless", f"--width={width}", f"--height={height}"], "prefs": {"layout.css.devPixelsPerPx": "1.0", "intl.accept_languages": "en-US"}}
        self.id = self.ask("POST", "/session", {"capabilities": {"alwaysMatch": {"moz:firefoxOptions": options}}})["sessionId"]
        self.size(width, height)

    # ------------------------------------------------------------ browser

    def ask(self, method, path, body=None):
        request = urllib.request.Request(DRIVER + path, None if body is None else json.dumps(body).encode(), {"Content-Type": "application/json"}, method=method)
        try:
            with urllib.request.urlopen(request, timeout=60) as answer:
                return json.load(answer)["value"]
        except urllib.error.HTTPError as e:
            raise RuntimeError(e.read().decode()[:600]) from None

    def do(self, method, path, body=None):
        return self.ask(method, f"/session/{self.id}{path}", body)

    def js(self, script, *args):
        return self.do("POST", "/execute/sync", {"script": script, "args": list(args)})

    def size(self, width, height):
        self.width, self.height, self.x, self.y = width, height, width / 2, height / 2
        self.do("POST", "/window/rect", {"width": width, "height": height})
        w, h = self.js("return [innerWidth, innerHeight]")
        self.do("POST", "/window/rect", {"width": 2 * width - w, "height": 2 * height - h})

    def open(self, url, store=None):
        self.do("POST", "/url", {"url": url})
        if store is not None:
            self.js("localStorage.clear(); for (const [k, v] of Object.entries(arguments[0])) localStorage.setItem('sm.' + k, v)", store)
            self.do("POST", "/url", {"url": url})
        time.sleep(2.5)
        self.js(OVERLAY)
        self.point()

    def quit(self):
        self.do("DELETE", "")
        shutil.rmtree(self.folder, ignore_errors=True)

    # ------------------------------------------------------------ pictures

    def shot(self):
        return base64.b64decode(self.do("GET", "/screenshot"))

    def still(self, path, element=None):
        """A picture without pointer and caption, of the page or of one element."""
        self.js("document.getElementById('rec').style.display = 'none'")
        if element:
            data = base64.b64decode(self.do("GET", f"/element/{self.find(element)}/screenshot"))
        else:
            data = self.shot()
        self.js("document.getElementById('rec').style.display = ''")
        Path(path).write_bytes(data)
        print("picture", path)

    def snap(self, seconds):
        path = self.folder / f"{len(self.frames):05}.png"
        path.write_bytes(self.shot())
        self.frames.append((path, seconds))

    def hold(self, seconds, live=False):
        """Stay on the page. `live` keeps filming, else one picture stands for all of it."""
        if not live:
            return self.snap(seconds)
        end = time.time() + seconds
        while time.time() < end:
            t = time.time()
            self.snap(0.25)
            time.sleep(max(0, 0.25 - time.time() + t))

    def lapse(self, seconds, shown):
        """Film `seconds` of real time and show them in `shown`."""
        count = max(2, int(shown * 8))
        for _ in range(count):
            t = time.time()
            self.snap(shown / count)
            time.sleep(max(0, seconds / count - time.time() + t))

    def say(self, text, seconds=0):
        self.shown = text
        self.js("const c = document.getElementById('rec-cap'); c.textContent = arguments[0]; c.style.display = arguments[0] ? '' : 'none'", text)
        if seconds:
            self.snap(seconds)

    # ------------------------------------------------------------ hands

    def point(self):
        self.js("const p = document.getElementById('rec-at').style; p.left = arguments[0] - 3 + 'px'; p.top = arguments[1] - 2 + 'px'", self.x, self.y)

    def act(self, *steps, kind="pointer"):
        source = {"type": kind, "id": kind, "actions": list(steps)}
        if kind == "pointer":
            source["parameters"] = {"pointerType": "mouse"}
        self.do("POST", "/actions", {"actions": [source]})

    def move(self, x, y, seconds=0.5):
        x0, y0, n = self.x, self.y, max(2, int(seconds * 14))
        for i in range(1, n + 1):
            k = i / n
            k = k * k * (3 - 2 * k)
            self.x, self.y = x0 + (x - x0) * k, y0 + (y - y0) * k
            self.act({"type": "pointerMove", "duration": 0, "x": round(self.x), "y": round(self.y)})
            self.point()
            self.snap(seconds / n)

    def find(self, css, text=None):
        if text is None:
            return self.do("POST", "/element", {"using": "css selector", "value": css})[ELEMENT]
        found = self.js("return [...document.querySelectorAll(arguments[0])].find((e) => e.getClientRects().length && e.textContent.trim().includes(arguments[1])) ?? null", css, text)
        if not found:
            raise RuntimeError(f"not on the page: {css} with {text!r}")
        return found[ELEMENT]

    def middle(self, css, text=None, at=(0.5, 0.5)):
        e = {ELEMENT: self.find(css, text)}
        return self.js("const e = arguments[0]; const s = e.getBoundingClientRect(); if (s.top < 60 || s.bottom > innerHeight - 30) e.scrollIntoView({ block: 'center' }); const b = e.getBoundingClientRect(); return [b.left + b.width * arguments[1], b.top + b.height * arguments[2]]", e, *at)

    def go(self, css, text=None, at=(0.5, 0.5), seconds=0.5):
        self.move(*self.middle(css, text, at), seconds)

    def press(self, button=0, after=0.4, double=False):
        self.js("const s = document.getElementById('rec-ring').style; s.left = arguments[0] + 'px'; s.top = arguments[1] + 'px'; s.display = ''", self.x, self.y)
        once = [{"type": "pointerDown", "button": button}, {"type": "pointerUp", "button": button}]
        self.act(*(once * (2 if double else 1)))
        self.snap(0.15)
        self.js("document.getElementById('rec-ring').style.display = 'none'")
        time.sleep(after)
        self.snap(after)

    def click(self, css, text=None, at=(0.5, 0.5), after=0.4, **kind):
        self.go(css, text, at)
        self.press(after=after, **kind)

    def menu(self, css, text=None, at=(0.5, 0.5)):
        self.go(css, text, at)
        self.press(button=2)

    def drag(self, x, y, seconds=0.9):
        self.act({"type": "pointerDown", "button": 0})
        self.move(x, y, seconds)
        self.act({"type": "pointerUp", "button": 0})
        self.snap(0.3)

    def type(self, text):
        for c in text:
            self.act({"type": "keyDown", "value": c}, {"type": "keyUp", "value": c}, kind="key")
            self.snap(0.07)

    def choose(self, css, value):
        """Pick from a list. The browser draws an open list outside the page, so it cannot be filmed."""
        self.go(css)
        if value is None:  # the last one in the list
            value = self.js("return [...document.querySelector(arguments[0]).options].at(-1).value", css)
        self.js("const s = document.querySelector(arguments[0]); s.value = arguments[1]; s.dispatchEvent(new Event('input', { bubbles: true })); s.dispatchEvent(new Event('change', { bubbles: true }))", css, value)
        time.sleep(1)
        self.snap(0.5)

    # ------------------------------------------------------------ files

    def save(self, path, width=None, fps=None, poster=0.3):
        """Write the frames so far as MP4 or GIF, and begin anew."""
        path = Path(path)
        text = "".join(f"file '{p}'\nduration {d:.3f}\n" for p, d in self.frames) + f"file '{self.frames[-1][0]}'\n"
        (self.folder / "list.txt").write_text(text)
        read = ["ffmpeg", "-v", "error", "-y", "-f", "concat", "-safe", "0", "-i", str(self.folder / "list.txt")]
        scale = f"scale={width or self.width}:-2:flags=lanczos"
        if path.suffix == ".gif":
            look = f"fps={fps or 9},{scale},split[a][b];[a]palettegen=max_colors=96:stats_mode=diff[p];[b][p]paletteuse=dither=none:diff_mode=rectangle"
            subprocess.run([*read, "-filter_complex", look, str(path)], check=True)
        else:
            subprocess.run([*read, "-vf", f"fps={fps or 20},{scale},format=yuv420p", "-c:v", "libx264", "-preset", "slow", "-crf", "27",
                            "-tune", "animation", "-movflags", "+faststart", str(path)], check=True)
            # What the player shows before it starts.
            still = self.frames[int(len(self.frames) * poster)][0]
            subprocess.run(["ffmpeg", "-v", "error", "-y", "-i", str(still), "-vf", scale, "-q:v", "4", str(path.with_suffix(".jpg"))], check=True)
        print(f"{path}: {sum(d for _, d in self.frames):.0f} s, {path.stat().st_size / 1e6:.2f} MB")
        for p, _ in self.frames:
            p.unlink()
        self.frames = []
