"""A stand-in for a model server: answers like Ollama or ComfyUI, and forgets its models when asked to."""
import http.server
import json
import sys

OLLAMA = sys.argv[1] == "ollama"
held = [bytearray(b"x") * ((260 if OLLAMA else 640) << 20)]
loaded = {"llama3.1:8b": 5_900_000_000} if OLLAMA else {"all": 9_700_000_000}


class Server(http.server.BaseHTTPRequestHandler):
    def log_message(self, *_):
        pass

    def answer(self, body):
        body = json.dumps(body).encode()
        self.send_response(200)
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)

    def do_GET(self):
        if OLLAMA:
            self.answer({"models": [{"name": n, "size": b, "size_vram": b} for n, b in loaded.items()]})
        else:
            self.answer({"system": {"comfyui_version": "demo"}, "devices": [{"type": "cuda", "torch_vram_total": sum(loaded.values())}]})

    def do_POST(self):
        self.rfile.read(int(self.headers["Content-Length"]))
        loaded.clear()
        self.answer({})


http.server.HTTPServer(("127.0.0.1", 11434 if OLLAMA else 8188), Server).serve_forever()
