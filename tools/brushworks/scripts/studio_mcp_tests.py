"""Exercise the local stdio MCP server against the real CPU example binary."""

import argparse
import base64
import hashlib
import json
from pathlib import Path
import shutil
import struct
import subprocess
import sys
import tempfile
import unittest

SERVER = Path(__file__).with_name("brushworks_studio_mcp.py").resolve()
VERSION = "2025-11-25"
RENDERER = None


class Stdio:
    def __init__(self, root, renderer=None):
        self.cmd = [
            sys.executable, str(SERVER), "--root", str(root),
            "--renderer", str(renderer or RENDERER),
        ]

    def exchange(self, messages):
        args = [{"jsonrpc": "2.0", **msg} for msg in messages]
        p = subprocess.run(
            [*self.cmd, "serve"], input="".join(json.dumps(x) + "\n" for x in args),
            text=True, capture_output=True, check=True, timeout=55,
        )
        return [json.loads(line) for line in p.stdout.splitlines()]

    def ask(self, method, params=None):
        hello, answer = self.exchange([
            {"id": 1, "method": "initialize", "params": {
                "protocolVersion": VERSION, "capabilities": {}, "clientInfo": {"name": "studio-test", "version": "1"},
            }},
            {"method": "notifications/initialized"},
            {"id": 2, "method": method, "params": params or {}},
        ])
        assert hello["id"] == 1 and hello["result"]["protocolVersion"] == VERSION
        assert answer["id"] == 2
        return answer["result"]

    def call(self, tool, **args):
        result = self.ask("tools/call", {"name": tool, "arguments": args})
        return json.loads(result["content"][0]["text"]), result

    def edit(self, tool, **args):
        receipt, result = self.call(tool, **args)
        assert not result.get("isError"), receipt
        return receipt["revision"]

    def render(self, rev, view="full", **options):
        meta, result = self.call("studio_render", revision=rev, view=view, **options)
        assert not result.get("isError"), meta
        png = result["content"][1]
        assert (png["type"], png["mimeType"]) == ("image", "image/png")
        image = base64.b64decode(png["data"], validate=True)
        assert image.startswith(b"\x89PNG\r\n\x1a\n")
        assert hashlib.sha256(image).hexdigest() == meta["sha256"]
        assert list(struct.unpack(">II", image[16:24])) == meta["pixel_size"]
        return meta, image


class StudioTest(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.root = Path(self.tmp.name) / "revisions"
        self.client = Stdio(self.root)
        self.canvas = dict(width=400, height=260, seed=9817, ground="#46524a")
        self.start = self.client.edit("studio_start", **self.canvas)

    def flatten(self):
        return self.client.edit("studio_apply", parent=self.start, label="brush sample", strokes=[
            {"tool": "flat", "points": [[-40, 170], [336, 48]], "width": 126, "color": "#ae8061", "load": 0.38,
             "clip": {"points": [[22, 40], [330, 32], [325, 187], [29, 208]], "feather": 4}},
            {"tool": "filbert", "points": [[68, 128], [170, 102], [265, 80]], "width": 32,
             "widths": [22, 39, 24], "color": "#c99e6d", "carry": "#a97d5b", "pickup": 0.9},
        ])

    def test_connection_and_discovery(self):
        self.assertEqual(
            {item["name"] for item in self.client.ask("tools/list")["tools"]},
            {"studio_start", "studio_apply", "studio_render", "studio_branch"},
        )
        first, = self.client.exchange([{"id": 3, "method": "tools/list"}])
        self.assertEqual(first["error"]["code"], -32000)

    def test_versions_images_and_replay(self):
        self.assertEqual(self.client.edit("studio_start", **self.canvas), self.start)
        marked = self.flatten()
        self.assertEqual(marked, self.flatten())  # same request and parent
        meta, full = self.client.render(marked)
        self.assertEqual((meta["strokes"], meta["pixel_size"]), (2, [400, 260]))
        self.assertNotEqual(self.client.render(self.start)[1], full)
        thumb, _ = self.client.render(marked, "thumbnail")
        self.assertEqual(thumb["pixel_size"], [320, 208])
        crop, _ = self.client.render(marked, "crop", rect=[10, 20, 52, 39])
        self.assertEqual((crop["pixel_size"], crop["rect"]), ([52, 39], [10, 20, 52, 39]))
        branch = self.client.edit("studio_branch", revision=marked, label="alternate")
        self.assertNotEqual(marked, branch)
        self.assertEqual(self.client.render(branch)[1], full)
        revision = self.client.edit("studio_apply", parent=branch, label="nib", strokes=[{
            "tool": "flat", "points": [[24, 70], [380, 99]], "width": 48, "load": 1.44,
            "nib": {"angle": 1.31, "edge": 0.2}, "color": "#edba7b",
        }])
        changed = self.client.render(revision)[1]
        self.assertNotEqual(changed, full)
        self.assertEqual(self.client.render(marked)[1], full)
        replay = Path(self.tmp.name) / "fresh"
        shutil.copytree(self.root, replay)
        self.assertEqual(Stdio(replay).render(revision)[1], changed)

    def test_client_writes_exact_image_content(self):
        marked = self.flatten()
        full = self.client.render(marked)[1]
        args = Path(self.tmp.name) / "args.json"
        args.write_text(json.dumps({"revision": marked, "view": "full"}))
        png = Path(self.tmp.name) / "preview.png"
        p = subprocess.run(
            [*self.client.cmd, "call", "studio_render", "--json", str(args), "--png", str(png)],
            capture_output=True, check=True, timeout=55,
        )
        receipt = json.loads(p.stdout)
        self.assertEqual((png.read_bytes(), receipt["revision"]), (full, marked))

    def test_bad_requests_do_not_change_the_store(self):
        n = len(list(self.root.glob("*.json")))
        for tool, args in [
            ("studio_start", {**self.canvas, "seed": True}),
            ("studio_start", {**self.canvas, "width": 896, "height": 896}),
            ("studio_render", {"revision": "../other", "view": "full"}),
            ("studio_render", {"revision": self.start, "view": "crop", "rect": [390, 0, 11, 1]}),
            ("studio_apply", {"parent": self.start, "strokes": [], "label": "invalid"}),
            ("studio_apply", {"parent": self.start, "label": "invalid", "strokes": [{
                "tool": "round", "points": [[0, 0], [2, 2]], "color": "#ffffff", "width": 4,
                "widths": [1, 2], "nib": {"angle": 0.4, "edge": 0.2},
            }]}),
        ]:
            with self.subTest(tool=tool, args=args):
                self.assertTrue(self.client.call(tool, **args)[1]["isError"])
        self.assertEqual(len(list(self.root.glob("*.json"))), n)

    def test_tamper_and_renderer_mismatch_are_refused(self):
        other = Path(self.tmp.name) / "not-exact-renderer"
        other.write_bytes(b"not the trusted renderer")
        bad = Stdio(self.root, other).call("studio_render", revision=self.start, view="full")
        self.assertTrue(bad[1]["isError"])
        self.assertIn("exact recorded renderer", bad[0]["error"])
        file = self.root / f"{self.start}.json"
        file.write_bytes(file.read_bytes() + b"\n")
        bad = self.client.call("studio_render", revision=self.start, view="full")
        self.assertTrue(bad[1]["isError"])
        self.assertIn("match its ID", bad[0]["error"])


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("--renderer", required=True, type=Path)
    options, unittest_args = parser.parse_known_args()
    RENDERER = options.renderer.resolve(strict=True)
    unittest.main(argv=[sys.argv[0], *unittest_args])
