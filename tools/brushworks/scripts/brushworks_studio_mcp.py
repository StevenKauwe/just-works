#!/usr/bin/env python3
"""A local, bounded BrushWorks Studio MCP example; no network or shell tools."""

import argparse
import base64
import hashlib
import json
import os
from pathlib import Path
import re
import struct
import subprocess
import sys
import tempfile

MAX_REQUEST = 512 * 1024
MAX_PIXELS = 640_000
MAX_STROKES = 512
MAX_DEPTH = 128
MAX_REVISIONS = 256
PROTOCOL = "2025-11-25"
PROTOCOLS = {PROTOCOL, "2025-06-18", "2025-03-26", "2024-11-05"}
FORMAT = "brushwork-studio/1"
COLOR = re.compile(r"#[a-fA-F0-9]{6}")
REV = re.compile(r"[a-f0-9]{64}")
PNG = b"\x89PNG\r\n\x1a\n"
BRUSHES = ("flat", "filbert", "round", "knife")


def stable(value):
    return json.dumps(value, sort_keys=True, separators=(",", ":"), allow_nan=False).encode("utf-8")


def digest(data):
    return hashlib.sha256(data).hexdigest()


def parse_json(data):
    def reject_repeat(pairs):
        result = {}
        for key, value in pairs:
            if key in result:
                raise ValueError("duplicate JSON key")
            result[key] = value
        return result

    def reject_constant(_):
        raise ValueError("nonfinite JSON number")

    return json.loads(data, object_pairs_hook=reject_repeat, parse_constant=reject_constant)


def obj(value, required, optional=()):
    if not isinstance(value, dict) or not set(required) <= value.keys() or value.keys() - set((*required, *optional)):
        raise ValueError("expected fields " + ", ".join(required) + ("; optional: " + ", ".join(optional) if optional else ""))
    return value


def integer(value, minimum, maximum, label):
    if type(value) is not int or not minimum <= value <= maximum:
        raise ValueError(f"{label} must be an integer from {minimum} to {maximum}")
    return value


def num(value, minimum, maximum, label, exclusive_min=False):
    if (
        type(value) not in (int, float)
        or not minimum <= value <= maximum
        or (exclusive_min and value == minimum)
    ):
        raise ValueError(f"invalid {label}")
    # Normalize signed zero; don't pretend decimal input strings are floats.
    return float(value) if value else 0.0


def swatch(value):
    if not isinstance(value, str) or not COLOR.fullmatch(value):
        raise ValueError("color must be #RRGGBB")
    return value.lower()


def name(value):
    if not isinstance(value, str) or not value.strip() or len(value) > 80 or any(ord(c) < 32 for c in value):
        raise ValueError("label must be 1-80 visible characters")
    return value


def coords(value, minimum, label):
    if not isinstance(value, list) or not minimum <= len(value) <= 48:
        raise ValueError(f"{label} needs {minimum}-48 points")
    path = []
    for pt in value:
        if not isinstance(pt, list) or len(pt) != 2:
            raise ValueError("expected 2D point")
        path.append([num(pt[0], -1200, 2200, "x"), num(pt[1], -1200, 2200, "y")])
    if len({tuple(p) for p in path}) < minimum:
        raise ValueError("path or clip needs distinct points")
    return path


def stroke(value):
    obj(value, ("tool", "points", "width", "color"), ("widths", "nib", "load", "opacity", "pickup", "carry", "alt", "clip"))
    if value["tool"] not in BRUSHES:
        raise ValueError("unsupported brush tool")
    path = coords(value["points"], 2, "sweep")
    width = num(value["width"], 0, 1200, "width", exclusive_min=True)
    color = swatch(value["color"])
    result = {
        "tool": value["tool"], "points": path, "width": width, "color": color,
        "alt": swatch(value.get("alt", color)), "carry": swatch(value.get("carry", color)),
        "load": num(value.get("load", 1), 0, 2.5, "load"),
        "opacity": num(value.get("opacity", 1), 0, 1, "opacity"),
        "pickup": num(value.get("pickup", 0), 0, 2, "pickup"),
    }
    if "widths" in value:
        widths = value["widths"]
        if "nib" in value or not isinstance(widths, list) or len(widths) != len(path):
            raise ValueError("widths must match points and may not be combined with nib")
        result["widths"] = [num(w, 0, 1200, "point width", exclusive_min=True) for w in widths]
    if "nib" in value:
        nib = obj(value["nib"], ("angle", "edge"))
        result["nib"] = {
            "angle": num(nib["angle"], -360, 360, "nib angle"),
            "edge": num(nib["edge"], 0, 1, "nib edge", exclusive_min=True),
        }
    if "clip" in value:
        clip = obj(value["clip"], ("points", "feather"))
        result["clip"] = {
            "points": coords(clip["points"], 3, "clip"),
            "feather": num(clip["feather"], 0, 64, "clip feather", exclusive_min=True),
        }
    return result


def schema_object(required, properties):
    return {"type": "object", "required": list(required), "properties": properties, "additionalProperties": False}


def schema_number(minimum, maximum, *, integral=False):
    return {"type": "integer" if integral else "number", "minimum": minimum, "maximum": maximum}


c = {"type": "string", "pattern": "^#[0-9a-fA-F]{6}$"}
rev = {"type": "string", "pattern": "^[a-f0-9]{64}$"}
label = {"type": "string", "minLength": 1, "maxLength": 80}
point = {"type": "array", "minItems": 2, "maxItems": 2, "items": schema_number(-1200, 2200)}
path = {"type": "array", "minItems": 2, "maxItems": 48, "items": point}
width_schema = {"type": "number", "exclusiveMinimum": 0, "maximum": 1200}
stroke_schema = schema_object(
    ("tool", "points", "width", "color"),
    {
        "tool": {"type": "string", "enum": list(BRUSHES)},
        "points": path, "width": width_schema, "color": c, "alt": c, "carry": c,
        "widths": {"type": "array", "minItems": 2, "maxItems": 48, "items": width_schema},
        "nib": schema_object(
            ("angle", "edge"),
            {"angle": schema_number(-360, 360), "edge": {"type": "number", "exclusiveMinimum": 0, "maximum": 1}},
        ),
        "load": schema_number(0, 2.5), "opacity": schema_number(0, 1), "pickup": schema_number(0, 2),
        "clip": schema_object(
            ("points", "feather"), {
                "points": {**path, "minItems": 3},
                "feather": {"type": "number", "exclusiveMinimum": 0, "maximum": 64},
            },
        ),
    },
)
TOOL_LIST = [
    {
        "name": "studio_start", "description": "Create a fixed-size painting on a chosen ground with a fixed seed.",
        "inputSchema": schema_object(("width", "height", "seed", "ground"), {
            "width": schema_number(96, 896, integral=True), "height": schema_number(96, 896, integral=True),
            "seed": schema_number(0, 2**32 - 1, integral=True), "ground": c,
        }),
    },
    {
        "name": "studio_apply", "description": "Append an ordered stroke batch to an immutable parent.",
        "inputSchema": schema_object(("parent", "label", "strokes"), {
            "parent": rev, "label": label, "strokes": {
                "type": "array", "minItems": 1, "maxItems": 48, "items": stroke_schema,
            },
        }),
    },
    {
        "name": "studio_render", "description": "Render exact pixels of a revision without changing it.",
        "inputSchema": schema_object(("revision", "view"), {
            "revision": rev, "view": {"type": "string", "enum": ["full", "thumbnail", "crop"]},
            "rect": {"type": "array", "minItems": 4, "maxItems": 4, "items": schema_number(0, 896, integral=True)},
        }),
    },
    {
        "name": "studio_branch", "description": "Name an immutable branch from an existing revision without painting anything.",
        "inputSchema": schema_object(("revision", "label"), {"revision": rev, "label": label}),
    },
]


class Studio:
    def __init__(self, root, renderer):
        root.mkdir(parents=True, exist_ok=True)
        self.root = root.resolve(strict=True)
        self.renderer = renderer.resolve(strict=True)
        with self.renderer.open("rb") as f:
            self.renderer_id = hashlib.file_digest(f, "sha256").hexdigest()

    def load(self, revision):
        if not isinstance(revision, str) or not REV.fullmatch(revision):
            raise ValueError("invalid revision ID")
        f = self.root / f"{revision}.json"
        # Model input is never a file path. Do not follow an unexpected symlink in the local store.
        if f.is_symlink() or not f.is_file():
            raise ValueError("revision not found in this store")
        with f.open("rb") as h:
            payload = h.read(MAX_REQUEST + 1)
        if len(payload) > MAX_REQUEST or digest(payload) != revision:
            raise ValueError("revision file does not match its ID")
        record = parse_json(payload)
        if not isinstance(record, dict) or record.get("format") != FORMAT or record.get("renderer") != self.renderer_id:
            raise ValueError("revision needs the exact recorded renderer")
        return record

    def save(self, data):
        payload = stable({"format": FORMAT, "renderer": self.renderer_id, **data})
        revision = digest(payload)
        path = self.root / f"{revision}.json"
        if path.exists() or path.is_symlink():
            self.load(revision)  # Already saved; verify rather than replacing.
        else:
            if sum(1 for _ in self.root.glob("*.json")) >= MAX_REVISIONS:
                raise ValueError("revision-store capacity reached")
            if len(payload) > MAX_REQUEST:
                raise ValueError("stroke batch is too large")
            with tempfile.NamedTemporaryFile(prefix=".studio-", dir=self.root, delete=False) as f:
                temp = Path(f.name)
                f.write(payload)
            try:
                try:
                    os.link(temp, path)
                except FileExistsError:
                    self.load(revision)  # Same content may arrive twice concurrently.
            finally:
                temp.unlink()
        return revision

    def replay(self, revision):
        batches = []
        depth = count = 0
        node = self.load(revision)
        while node["kind"] != "start":
            depth += 1
            if depth > MAX_DEPTH:
                raise ValueError("revision chain is too deep")
            if node["kind"] == "apply":
                batch = node["strokes"]
                count += len(batch)
                if count > MAX_STROKES:
                    raise ValueError("too many strokes in revision")
                batches.append(batch)
            elif node["kind"] != "branch":
                raise ValueError("invalid record kind")
            node = self.load(node["parent"])
        return node["canvas"], [mark for batch in reversed(batches) for mark in batch], depth

    def render(self, rev_id, view, rect):
        canvas, strokes, _ = self.replay(rev_id)
        w, h = canvas["width"], canvas["height"]
        if view == "crop":
            if not isinstance(rect, list) or len(rect) != 4:
                raise ValueError("crop needs a rectangle [x,y,width,height]")
            x = integer(rect[0], 0, w - 1, "crop x")
            y = integer(rect[1], 0, h - 1, "crop y")
            cw = integer(rect[2], 1, w - x, "crop width")
            ch = integer(rect[3], 1, h - y, "crop height")
        elif view in ("full", "thumbnail") and rect is None:
            x, y, cw, ch = 0, 0, w, h
        else:
            raise ValueError("use full, thumbnail, or crop (rectangle only for crop)")
        limit = 320 if view == "thumbnail" else 0
        with self.renderer.open("rb") as f:
            if hashlib.file_digest(f, "sha256").hexdigest() != self.renderer_id:
                raise ValueError("renderer changed since the Studio was opened")
        lines = [" ".join(map(str, ("STUDIO1", w, h, canvas["seed"], canvas["ground"][1:], x, y, cw, ch, limit)))]
        for mark in strokes:
            widths = mark.get("widths", [mark["width"]] * len(mark["points"]))
            nib = mark.get("nib", {"angle": 0, "edge": 0})
            clip = mark.get("clip", {"points": [], "feather": 0})
            tokens = [
                mark["tool"], mark["color"][1:], mark["alt"][1:], mark["carry"][1:], mark["width"],
                mark["load"], mark["opacity"], mark["pickup"], nib["angle"], nib["edge"], len(mark["points"]),
            ]
            for (px, py), pw in zip(mark["points"], widths, strict=True):
                tokens.extend((px, py, pw))
            tokens.extend((len(clip["points"]), clip["feather"]))
            for point_ in clip["points"]:
                tokens.extend(point_)
            lines.append(" ".join(map(str, tokens)))
        # Only this operator-selected binary can be launched. Neither model arguments nor
        # paint data are shell text, paths, or inherited environment variables.
        p = subprocess.run(
            [str(self.renderer)], input=("\n".join(lines) + "\n").encode("ascii"),
            capture_output=True, timeout=45, check=False, env={"LC_ALL": "C"},
        )
        if p.returncode or len(p.stdout) < 24 or not p.stdout.startswith(PNG) or len(p.stdout) > MAX_PIXELS * 4:
            raise ValueError("CPU renderer did not return a valid bounded PNG")
        pw, ph = struct.unpack(">II", p.stdout[16:24])
        if not pw or not ph or (limit == 0 and (pw, ph) != (cw, ch)) or (limit and max(pw, ph) > limit):
            raise ValueError("CPU renderer returned unexpected image dimensions")
        return {
            "revision": rev_id, "view": view, "rect": [x, y, cw, ch], "pixel_size": [pw, ph],
            "sha256": digest(p.stdout), "strokes": len(strokes), "renderer_sha256": self.renderer_id,
        }, p.stdout

    def call(self, tool, args):
        if tool == "studio_start":
            obj(args, ("width", "height", "seed", "ground"))
            w = integer(args["width"], 96, 896, "width")
            h = integer(args["height"], 96, 896, "height")
            if w * h > MAX_PIXELS:
                raise ValueError("canvas exceeds 640,000 pixels")
            canvas = {"width": w, "height": h, "seed": integer(args["seed"], 0, 2**32 - 1, "seed"), "ground": swatch(args["ground"])}
            result = {"revision": self.save({"kind": "start", "canvas": canvas}), **canvas, "renderer_sha256": self.renderer_id}
        elif tool == "studio_apply":
            obj(args, ("parent", "label", "strokes"))
            _, existing, depth = self.replay(args["parent"])
            batch = args["strokes"]
            if not isinstance(batch, list) or not 1 <= len(batch) <= 48 or len(existing) + len(batch) > MAX_STROKES or depth == MAX_DEPTH:
                raise ValueError("expected 1-48 strokes within the revision budget")
            normalized = [stroke(s) for s in batch]
            data = {"kind": "apply", "parent": args["parent"], "label": name(args["label"]), "strokes": normalized}
            result = {"revision": self.save(data), "parent": args["parent"], "added": len(normalized), "strokes": len(existing) + len(normalized)}
        elif tool == "studio_branch":
            obj(args, ("revision", "label"))
            _, existing, depth = self.replay(args["revision"])
            if depth == MAX_DEPTH:
                raise ValueError("revision chain is full")
            new = self.save({"kind": "branch", "parent": args["revision"], "label": name(args["label"])})
            result = {"revision": new, "parent": args["revision"], "strokes": len(existing)}
        elif tool == "studio_render":
            obj(args, ("revision", "view"), ("rect",))
            result, png = self.render(args["revision"], args["view"], args.get("rect"))
            return content(result, png)
        else:
            raise ValueError("unknown studio tool")
        return content(result)


def content(result, png=None):
    blocks = [{"type": "text", "text": json.dumps(result, sort_keys=True)}]
    if png is not None:
        blocks.append({"type": "image", "mimeType": "image/png", "data": base64.b64encode(png).decode("ascii")})
    return {"content": blocks}


def serve(studio):
    initialized = False
    negotiated = False

    def reply(id_, result):
        print(json.dumps({"jsonrpc": "2.0", "id": id_, "result": result}), flush=True)

    def fail(id_, code, what):
        print(json.dumps({"jsonrpc": "2.0", "id": id_, "error": {"code": code, "message": what}}), flush=True)

    while raw := sys.stdin.buffer.readline(MAX_REQUEST + 1):
        if len(raw) > MAX_REQUEST:
            fail(None, -32600, "message too large")
            return
        try:
            req = parse_json(raw.decode("utf-8"))
        except (ValueError, RecursionError):
            fail(None, -32700, "invalid JSON")
            continue
        if not isinstance(req, dict) or req.get("jsonrpc") != "2.0" or not isinstance(req.get("method"), str):
            fail(None, -32600, "invalid request")
            continue
        method, params, id_ = req["method"], req.get("params", {}), req.get("id")
        if "id" not in req:
            if method == "notifications/initialized":
                initialized = negotiated
            continue
        if type(id_) not in (int, str):
            fail(None, -32600, "invalid request ID")
            continue
        if method == "initialize" and isinstance(params, dict) and not negotiated:
            version = params.get("protocolVersion")
            chosen = version if isinstance(version, str) and version in PROTOCOLS else PROTOCOL
            reply(id_, {
                "protocolVersion": chosen, "serverInfo": {"name": "brushwork-studio", "version": "0.1.0"},
                "capabilities": {"tools": {"listChanged": False}},
            })
            negotiated = True
        elif method == "ping":
            reply(id_, {})
        elif not initialized:
            fail(id_, -32000, "initialize the Studio before calling tools")
        elif method == "tools/list":
            reply(id_, {"tools": TOOL_LIST})
        elif method == "tools/call":
            if not isinstance(params, dict) or not isinstance(params.get("name"), str):
                fail(id_, -32602, "expected a tool name")
                continue
            try:
                result = studio.call(params["name"], params.get("arguments", {}))
            except (OSError, subprocess.TimeoutExpired):
                result = {**content({"error": "local Studio I/O or renderer time limit"}), "isError": True}
            except (ValueError, KeyError, TypeError, RecursionError) as e:
                result = {**content({"error": str(e)}), "isError": True}
            reply(id_, result)
        else:
            fail(id_, -32601, "method not found")


def invoke(studio_args, tool, path, png_path):
    # A replayable, plain client of the stdio MCP server, not a second rendering path.
    requests = [
        {"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {
            "protocolVersion": PROTOCOL, "capabilities": {}, "clientInfo": {"name": "studio-local-client", "version": "0.1.0"},
        }},
        {"jsonrpc": "2.0", "method": "notifications/initialized"},
        {"jsonrpc": "2.0", "id": 2, "method": "tools/list"},
    ]
    if tool != "list":
        if path is None:
            raise ValueError("a tool call requires --json")
        if path == "-":
            source = sys.stdin.buffer.read(MAX_REQUEST + 1)
        else:
            with Path(path).open("rb") as f:
                source = f.read(MAX_REQUEST + 1)
        if len(source) > MAX_REQUEST:
            raise ValueError("arguments are too large")
        requests[-1] = {"jsonrpc": "2.0", "id": 2, "method": "tools/call", "params": {
            "name": tool, "arguments": parse_json(source),
        }}
    p = subprocess.run(
        [sys.executable, str(Path(__file__).resolve()), *studio_args, "serve"],
        input=b"".join(stable(req) + b"\n" for req in requests),
        capture_output=True, timeout=50, check=True,
    )
    hello, response = (parse_json(line) for line in p.stdout.splitlines())
    if hello.get("id") != 1 or hello.get("result", {}).get("protocolVersion") != PROTOCOL or response.get("id") != 2:
        raise ValueError("unexpected MCP session response")
    if "error" in response:
        raise ValueError(response["error"]["message"])
    result = response["result"]
    if tool == "list":
        print(json.dumps(result, indent=2))
    else:
        text_ = parse_json(result["content"][0]["text"])
        if result.get("isError"):
            raise ValueError(text_["error"])
        if "sha256" in text_:
            image = result["content"][1]
            data = base64.b64decode(image["data"], validate=True)
            if image["type"] != "image" or image["mimeType"] != "image/png" or digest(data) != text_["sha256"]:
                raise ValueError("MCP image receipt did not match returned pixels")
            if png_path is None:
                raise ValueError("use --png to save the returned image for inspection")
            Path(png_path).write_bytes(data)
        elif png_path is not None:
            raise ValueError("this tool did not return image content")
        print(json.dumps(text_, sort_keys=True))


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--root", required=True, type=Path, help="operator-selected directory for immutable revision logs")
    parser.add_argument("--renderer", required=True, type=Path, help="operator-selected compiled studio_render example")
    modes = parser.add_subparsers(dest="mode", required=True)
    modes.add_parser("serve", help="serve MCP JSON-RPC over stdio")
    client = modes.add_parser("call", help="use a local stdio MCP client")
    client.add_argument("tool", choices=["list", *(tool["name"] for tool in TOOL_LIST)])
    client.add_argument("--json", help="arguments file, or '-' for stdin")
    client.add_argument("--png", help="client path for validated image content")
    args = parser.parse_args()
    try:
        if args.mode == "serve":
            serve(Studio(args.root, args.renderer))
        else:
            invoke(["--root", str(args.root), "--renderer", str(args.renderer)], args.tool, args.json, args.png)
        return 0
    except (ValueError, OSError, subprocess.SubprocessError, RecursionError) as e:
        print(f"Studio: {e}", file=sys.stderr)
        return 1


if __name__ == "__main__":
    sys.exit(main())
