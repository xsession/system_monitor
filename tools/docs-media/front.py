#!/usr/bin/env python3
"""Stands in front of the sandboxed monitor (port 8661) and answers on port 8660.

It passes everything on, and changes only what a sandbox cannot have, always as example data:
memory of programs on the graphics cards, the list of drives, and a check for bad sectors.
WEB as an argument serves the page from that folder, so that changes show without a build."""
import http.server
import json
import math
import random
import sys
import time
import urllib.error
import urllib.request
from pathlib import Path

UP, WEB = "http://127.0.0.1:8661", Path(sys.argv[1]) if len(sys.argv) > 1 else None
TYPES = {".html": "text/html; charset=utf-8", ".js": "text/javascript", ".css": "text/css", ".svg": "image/svg+xml", ".json": "application/json", ".png": "image/png"}
GB, MIB = 10**9, 2**20
VRAM = {"browser": 240 * MIB, "video-editor": 620 * MIB, "photo-editor": 310 * MIB}
DRIVE = {"path": "/dev/sdb", "name": "Example HDD 1 TB", "size": 1000 * GB,
         "parts": [{"name": "sdb1", "start": MIB, "size": 1000 * GB - 2 * MIB, "mount": "/home"}]}
CELLS, TAKES = 960, 14.0
HIDE = ("bash", "sleep", "bwrap", "docker", "br-", "tailscale", "veth", "Gadget", "microcontroller")
since, check = {}, {}


def memory(d):
    models = {m["server"]: m["vram"] for m in d["models"]}
    small, big = (sorted(d["cards"], key=lambda c: c["total"]) + [None, None])[:2]
    used = {c["key"]: 180 * MIB for c in d["cards"]}
    seen = set()
    for h in d["holders"]:
        name, h["cards"] = h["name"].lower(), []
        server = "ollama" if "ollama" in name else "comfyui" if "comfy" in name else None
        size = models.get(server, 0) if server else 0 if name in seen else VRAM.get(name, 0)
        seen.add(name)
        card = big if server else small
        if not size or not card:
            since.pop(h["pid"], None)
            continue
        size = int(size * 1.04) if server else size
        at = since.setdefault(h["pid"], h["started"] * 1000 + 4000)
        h["cards"] = [{"card": card["key"], "bytes": size, "since": at, "sure": True}]
        used[card["key"]] += size
    for c in d["cards"]:
        c["used"] = used[c["key"]]


def surface():
    if not check:
        return None
    share = min(1.0, (time.time() - check["t"]) / TAKES)
    if check.get("stopped"):
        share = check["stopped"]
    n = int(share * CELLS)
    dice = random.Random(4)
    cells, speeds = [], []
    for i in range(CELLS):
        slow, bad = dice.random() < 0.004 or 610 <= i < 616, i in (612, 613, 701)
        speeds.append((195 - 95 * (i / CELLS) ** 1.6 + 5 * math.sin(i / 7) + dice.random() * 6) * 1e6 * (0.25 if slow else 1))
        cells.append("b" if bad else "s" if slow else "g")
    cells, speeds = cells[:n] + ["."] * (CELLS - n), [s if i < n and cells[i] != "b" else 0 for i, s in enumerate(speeds)]
    found = [r for i, r in ((612, (638_412_914_688, 12288)), (701, (730_944_147_456, 4096))) if i < n]
    total = 8192 * MIB if check["quick"] else DRIVE["size"]
    return {"drive": DRIVE["path"], "name": DRIVE["name"], "size": DRIVE["size"], "quick": check["quick"], "error": None,
            "state": "stopped" if check.get("stopped") else "finished" if share == 1 else "running", "started": int(check["t"] * 1000),
            "seconds": max(1, share * (95 if check["quick"] else 6700)), "done": int(share * total), "total": total, "bad": found,
            "bad_bytes": sum(b for _, b in found), "slow": cells.count("s"), "slowest_ms": 1840 if n > 612 else 610, "map": "".join(cells), "speeds": speeds}


def disks(d):
    d["volumes"] = [
        {"mount": "/", "name": "/dev/nvme0n1p2", "total": 500 * GB, "used": 212 * GB, "free": 288 * GB, "growth": [0.31 * GB, 30], "days_left": 929},
        {"mount": "/home", "name": "/dev/sdb1", "total": 1000 * GB, "used": 871 * GB, "free": 129 * GB, "growth": [2.4 * GB, 30], "days_left": 54}]
    d["surface"] = surface()


def alerts(d):
    for key in ("events", "history"):
        if key in d:
            d[key] = [e for e in d[key] if "disk/" not in e.get("sensor", "")]


def snapshot(d):
    keep = []
    d["groups"] = [g for g in d["groups"] if g["name"] not in HIDE]
    d["alerts"] = [a for a in d["alerts"] if "disk" not in a["sensor"]]
    for s in d["sensors"]:
        if any(w in s["device"] for w in HIDE):
            continue
        if "volume" in f"{s['name']} {s['device']}".lower():
            if s["id"].split("/")[0] != "disk" or not s["id"].startswith("disk/usr/"):
                continue
            s["device"], s["name"] = s["device"].replace("/usr", "/"), s["name"].replace("/usr", "/")
            total = 500 * GB
            s["value"] = s["min"] = s["max"] = s["avg"] = {"free": 288 * GB, "used": 212 * GB, "total": total, "used-percent": 42.4}.get(s["id"].split("/")[-1], s["value"])
        keep.append(s)
    d["sensors"] = keep
    d["host"] = "demo" if isinstance(d.get("host"), str) else d.get("host")


class Front(http.server.BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"

    def log_message(self, *_):
        pass

    def send(self, code, kind, body):
        self.send_response(code)
        self.send_header("Content-Type", kind)
        self.send_header("Content-Length", str(len(body)))
        self.send_header("Cache-Control", "no-store")
        self.end_headers()
        self.wfile.write(body)

    def handle_any(self):
        path = self.path.split("?")[0]
        n = int(self.headers.get("Content-Length") or 0)
        body = self.rfile.read(n) if n else None
        file = WEB / (path.lstrip("/") or "index.html") if WEB else None
        if file and not path.startswith("/api") and file.is_file():
            return self.send(200, TYPES.get(file.suffix, "text/plain"), file.read_bytes())
        if path == "/api/disks/surface":
            if self.command == "POST":
                check.clear()
                check.update(t=time.time(), quick=json.loads(body)["quick"])
            elif check:
                check["stopped"] = max(0.01, min(1, (time.time() - check["t"]) / TAKES))
            return self.send(200, "application/json", b"{}")
        if path == "/api/disks/drives":
            return self.send(200, "application/json", json.dumps({"drives": [DRIVE], "past": []}).encode())
        given = {k: v for k, v in self.headers.items() if k.lower() in ("content-type", "x-system-monitor")}
        try:
            answer = urllib.request.urlopen(urllib.request.Request(UP + self.path, body, given, method=self.command), timeout=60)
        except urllib.error.HTTPError as e:
            answer = e
        except OSError as e:
            return self.send(502, "text/plain", str(e).encode())
        data, kind = answer.read(), answer.headers.get("Content-Type", "text/plain")
        change = {"/api/memory": memory, "/api/disks": disks, "/api/snapshot": snapshot, "/api/alerts": alerts}.get(path)
        if change and self.command == "GET" and answer.status == 200:
            d = json.loads(data)
            change(d)
            data = json.dumps(d).encode()
        self.send(answer.status, kind, data)

    do_GET = do_POST = do_PUT = do_DELETE = handle_any


http.server.ThreadingHTTPServer(("127.0.0.1", 8660), Front).serve_forever()
