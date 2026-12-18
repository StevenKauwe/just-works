"""Optional end-to-end check with a local Chromium executable and a disposable profile."""
import argparse
import json
import subprocess
import tempfile
import time
from http.server import BaseHTTPRequestHandler, HTTPServer
from pathlib import Path

from fixtures import FIXTURES, HERE, lower
from parity import replay, require

PAGE = b"""<!doctype html><title>LatticeWorks worker check</title>
<script type="module">
const send = data => fetch("/done", {method:"POST", body:JSON.stringify(data)});
try {
  const worker = new Worker("./web/worker.mjs", {type:"module"});
  worker.onerror = e => send({error:e.message});
  worker.onmessage = ({data}) => {
    if (!data.event) send({...data, isolated:crossOriginIsolated, cores:navigator.hardwareConcurrency});
  };
  worker.postMessage({id:1,model:await (await fetch("/model")).text()});
} catch(error) { send({error:String(error)}); }
</script>"""


def test(executable, mode):
    packet = json.loads((FIXTURES / "campus_preferred.packet.json").read_text())
    model, decode = lower(packet)
    assets = {"/": ("text/html", PAGE), "/model": ("application/json", json.dumps(model).encode())}
    for folder in ("web", "pkg/web", "pkg-threaded"):
        if mode == "fallback" and folder == "pkg-threaded":
            continue
        for f in (HERE / folder).rglob("*"):
            if f.suffix in (".mjs", ".js", ".wasm"):
                mime = "application/wasm" if f.suffix == ".wasm" else "text/javascript"
                assets["/"+str(f.relative_to(HERE))] = (mime, f.read_bytes())
    reply = []

    class Handler(BaseHTTPRequestHandler):
        def do_GET(self):
            if self.path not in assets:
                self.send_error(404)
                return
            mime, data = assets[self.path]
            self.send_response(200)
            if mode != "single":
                self.send_header("Cross-Origin-Opener-Policy", "same-origin")
                self.send_header("Cross-Origin-Embedder-Policy", "require-corp")
            self.send_header("Content-Type", mime)
            self.send_header("Content-Length", str(len(data)))
            self.end_headers()
            self.wfile.write(data)

        def do_POST(self):
            size = int(self.headers["Content-Length"])
            if self.path != "/done" or not 0 < size < 1_000_000:
                self.send_error(400)
                return
            reply.append(json.loads(self.rfile.read(size)))
            self.send_response(204)
            self.end_headers()

        def log_message(self, *args):
            pass

    with HTTPServer(("127.0.0.1", 0), Handler) as server, tempfile.TemporaryDirectory() as profile:
        server.timeout = .5
        url = f"http://127.0.0.1:{server.server_port}/"
        proc = subprocess.Popen([executable, "--headless", "--disable-background-networking",
                                 "--no-first-run", "--user-data-dir="+profile, url])
        try:
            deadline = time.monotonic()+45
            while not reply and proc.poll() is None and time.monotonic() < deadline:
                server.handle_request()
        finally:
            proc.terminate()
            proc.wait(timeout=10)
    require(bool(reply), "no browser response")
    msg = reply[0]
    require("result" in msg, str(msg.get("error")))
    require(msg["isolated"] == (mode != "single"), "wrong isolation")
    require(bool(msg.get("fallback")) == (mode == "fallback"), f"{mode} unexpected fallback {msg.get('fallback')}")
    result = json.loads(msg["result"])
    workers = result["device"]["threads"]
    require((workers > 1) == (mode == "threaded"), "wrong worker count")
    require(result["status"] == "optimal", "unproved")
    _, placed, preferred = replay(packet, decode(result["values"]), False)
    expected = json.loads((FIXTURES / "campus_preferred.strict.receipt.json").read_text())
    require(replay(packet, expected["assignment"], False)[1:] == (placed, preferred), "wrong score")
    require(result["tiers"] == [dict(status="optimal", value=-v, bound=-v) for v in (placed, preferred)], "wrong bound")
    print(f"Chromium {mode}, {workers} worker(s), verified {placed} placed, {preferred} preferred", flush=True)


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("chromium", type=Path)
    args = parser.parse_args()
    for scenario in ("single", "threaded", "fallback"):
        test(args.chromium, scenario)
