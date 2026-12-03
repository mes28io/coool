#!/usr/bin/env python3
"""A stand-in `davids` engine for the tests of coool's 3D panel: no Blender, no GPU, no real scene.

Put it on the PATH as `davids` (or point coool's engine setting at it). It honours the same contract as the real one:

    fake-davids.py --version                      prints "davids 0.0.0-fake"
    fake-davids.py view --project <dir> --json --exit-on-stdin-close

`view` starts a tiny local server, spawns `sleep 100000` as the stand-in "Blender" child, and prints ONE JSON line
on stdout when ready ({url, mcp_url, token, pid, blender_pid, project, version}). Before that, a problem prints
{"error", "code"} and exits 2. Anything else on stdout never happens; logs go to stderr. SIGTERM, SIGINT or stdin
closing stops it and kills the child.

The server has two faces:
- GET /  a self-contained fake viewport page (SVG objects, pins, postMessage to its host, a window.__fakeDavids hook
  for tests). The page POSTs its selection/pins to /state (no token: the page has none) so the MCP tool
  get_view_context can report them.
- POST /mcp  MCP over streamable HTTP (JSON-RPC 2.0), bearer token required. Answers are JSON, or one SSE event
  when FAKE_DAVIDS_SSE=1. Nothing a tool is asked to do is executed.

Test modes, one at a time, in FAKE_DAVIDS_MODE (FAKE_DAVIDS_DELAY seconds, default 3 for slow, 2 for crash):
    no_blender  error "blender_missing", exit 2          old     like a davids with no `view` command (clap error)
    slow        wait before the ready line               crash   exit 1 after the ready line, child killed first
    silent      never print the ready line
FAKE_DAVIDS_EXEC=1 makes execute_python really run the code, as the real engine's `run_python` does (a `bpy` stand-in, print()
captured, one undo-less step, the same error text), so the judge's wrapper and runtime guard can be tested end to end.
FAKE_DAVIDS_LOG=<file> gets one line per event: "start <pid> <project>", "ready <pid> <url>", "stop <pid> <reason>"
(reason: stdin, sigterm, sigint, crash), so a test can check nothing was left behind.
"""

import base64
import html
import json
import os
import secrets
import signal
import struct
import subprocess
import sys
import threading
import time
import zlib
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from urllib.parse import parse_qs, urlparse

VERSION = "0.0.0-fake"
MODE = os.environ.get("FAKE_DAVIDS_MODE", "")
SSE = os.environ.get("FAKE_DAVIDS_SSE") == "1"
LOG_PATH = os.environ.get("FAKE_DAVIDS_LOG")
EXEC = os.environ.get("FAKE_DAVIDS_EXEC") == "1"
USAGE = "usage: davids --version | davids view --project <dir> --json --exit-on-stdin-close\n"

# The three objects of the fake scene (name, type, size in metres).
OBJECTS = [
    {"name": "House_Walls", "type": "MESH", "dimensions": [8.0, 6.0, 5.0]},
    {"name": "Tree_Pine.012", "type": "MESH", "dimensions": [2.5, 2.5, 9.0]},
    {"name": "Rock.003", "type": "MESH", "dimensions": [1.8, 1.4, 1.2]},
]
TOOLS = [
    ("scene_info", "List the objects in the scene with their sizes in metres.", {}, []),
    ("execute_python", "Run Python inside the scene (the fake only echoes the label).",
     {"code": {"type": "string", "description": "Python source to run."},
      "label": {"type": "string", "description": "Short name for this step, shown in the chat."}}, ["code"]),
    ("focus", "Frame the viewport on the named objects.",
     {"objects": {"type": "array", "items": {"type": "string"}, "description": "Object names."},
      "label": {"type": "string", "description": "Short name for this step."}}, []),
    ("get_view_context", "What the person has selected and pinned in the viewport right now.", {}, []),
    ("viewport_screenshot", "A screenshot of the viewport as a PNG image.", {}, []),
]

TOKEN = secrets.token_hex(16)
STATE = {"selection": [], "pins": []}  # last thing the page POSTed to /state
STATE_LOCK = threading.Lock()
CHILD = None
STOPPING = threading.Lock()
LOG_LOCK = threading.RLock()  # re-entrant: a signal can land while the main thread is logging


def log_event(line):
    if LOG_PATH:
        with LOG_LOCK, open(LOG_PATH, "a") as f:
            f.write(line + "\n")


def shutdown(reason, status=0):
    """Stop everything, once: kill the child, log, leave. Safe to call from any thread or signal handler."""
    if not STOPPING.acquire(blocking=False):
        return
    if CHILD is not None:
        try:
            CHILD.kill()
            CHILD.wait(timeout=5)
        except Exception:
            pass
    log_event("stop %d %s" % (os.getpid(), reason))
    sys.stderr.flush()
    os._exit(status)


def fail(message, code):
    """Before ready: say what is wrong on stdout (one JSON line) and exit 2."""
    print(json.dumps({"error": message, "code": code}))
    sys.stdout.flush()
    sys.exit(2)


def tiny_png():
    """A valid 1x1 PNG, base64."""
    def chunk(kind, data):
        body = kind + data
        return struct.pack(">I", len(data)) + body + struct.pack(">I", zlib.crc32(body) & 0xFFFFFFFF)
    raw = b"\x00\x20\x40\x80"  # filter byte + one RGB pixel
    png = (b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", struct.pack(">IIBBBBB", 1, 1, 8, 2, 0, 0, 0))
           + chunk(b"IDAT", zlib.compress(raw)) + chunk(b"IEND", b""))
    return base64.b64encode(png).decode()


# ---- the page ------------------------------------------------------------------------------------------------

PAGE = r"""<!doctype html>
<html><head><meta charset="utf-8"><title>Davids View (fake)</title>
<style>
:root { --bg:#1d1d1f; --fg:#e8e8ea; --grid:#3a3a3e; --obj:#6b7a99; --sel:#ff9f1c; --pin:#35c2a1; }
html[data-theme=light] { --bg:#f2f2f2; --fg:#1d1d1f; --grid:#cfcfd2; --obj:#8fa0c0; --sel:#d9480f; --pin:#0b8f72; }
html, body { margin:0; width:100vw; height:100vh; overflow:hidden; background:var(--bg); color:var(--fg);
  font:12px -apple-system, system-ui, sans-serif; }
svg { position:fixed; inset:0; width:100vw; height:100vh; display:block; user-select:none; }
.obj { fill:var(--obj); stroke:var(--fg); stroke-opacity:.4; stroke-width:1.5; cursor:pointer; }
.sel .obj { stroke:var(--sel); stroke-opacity:1; stroke-width:3; }
.pin circle { fill:var(--pin); stroke:var(--bg); stroke-width:2; cursor:pointer; }
.pin text { fill:#fff; font-weight:600; text-anchor:middle; pointer-events:none; }
#label { position:fixed; left:12px; bottom:10px; opacity:.7; pointer-events:none; }
</style></head>
<body>
<svg id="vp" viewBox="0 0 1000 600" preserveAspectRatio="xMidYMid meet">
  <g id="grid"></g>
  <g class="o" data-name="House_Walls"><rect class="obj" x="205" y="235" width="120" height="90"/>
    <polygon class="obj" points="195,235 265,185 335,235"/></g>
  <g class="o" data-name="Tree_Pine.012"><rect class="obj" x="563" y="290" width="14" height="38"/>
    <polygon class="obj" points="570,175 540,250 600,250"/><polygon class="obj" points="570,215 530,290 610,290"/></g>
  <g class="o" data-name="Rock.003"><polygon class="obj" points="700,340 722,315 756,320 772,342 745,358"/></g>
  <g id="pins"></g>
</svg>
<div id="label">Davids View (fake) &middot; __PROJECT__</div>
<script>
var Q = new URLSearchParams(location.search);
document.documentElement.dataset.theme = Q.get("theme") === "light" ? "light" : "dark";
var OBJECTS = __OBJECTS__, VERSION = "__VERSION__", PX = 50, OX = 500, OY = 300;  // 50 svg units per metre
var svg = document.getElementById("vp"), pinLayer = document.getElementById("pins");
var selected = [], pins = [];

(function drawGrid() {  // a small grid floor, lower part of the viewport
  var s = "";
  for (var x = 0; x <= 1000; x += 50) s += '<line x1="' + x + '" y1="340" x2="' + x + '" y2="600" stroke="var(--grid)"/>';
  for (var y = 340; y <= 600; y += 26) s += '<line x1="0" y1="' + y + '" x2="1000" y2="' + y + '" stroke="var(--grid)"/>';
  document.getElementById("grid").innerHTML = s;
})();

function round1(v) { return Math.round(v * 10) / 10 + 0; }  // + 0 turns -0 into 0
function post(msg) { try { window.parent.postMessage(msg, "*"); } catch (e) {} }
function pushState() {
  fetch("/state", { method: "POST", headers: { "Content-Type": "application/json" },
    body: JSON.stringify({ selection: selection(), pins: pins }) }).catch(function () {});
}
function selection() { return OBJECTS.filter(function (o) { return selected.indexOf(o.name) >= 0; }); }

function drawSelection() {
  document.querySelectorAll(".o").forEach(function (g) {
    g.classList.toggle("sel", selected.indexOf(g.dataset.name) >= 0);
  });
}
function drawPins() {
  pinLayer.innerHTML = "";
  pins.forEach(function (p) {
    var g = document.createElementNS("http://www.w3.org/2000/svg", "g");
    g.setAttribute("class", "pin"); g.dataset.pin = p.n;
    g.setAttribute("transform", "translate(" + (OX + p.position[0] * PX) + "," + (OY - p.position[1] * PX) + ")");
    g.innerHTML = '<circle r="11"/><text y="4">' + p.n + "</text>";
    pinLayer.appendChild(g);
  });
}
function setSelection(names) {
  selected = names;
  drawSelection();
  post({ type: "selection", objects: selection() });
  pushState();
}
function setPins(list) {
  pins = list;
  drawPins();
  post({ type: "pins", pins: pins });
  pushState();
}
function addPin(x, y, z) {
  var n = pins.reduce(function (m, p) { return Math.max(m, p.n); }, 0) + 1;
  setPins(pins.concat([{ n: n, position: [round1(x), round1(y), round1(z)] }]));
  return n;
}

function worldAt(ev) {  // mouse position -> metres on the ground
  var pt = svg.createSVGPoint(); pt.x = ev.clientX; pt.y = ev.clientY;
  var p = pt.matrixTransform(svg.getScreenCTM().inverse());
  return [(p.x - OX) / PX, (OY - p.y) / PX];
}
svg.addEventListener("click", function (ev) {
  var pin = ev.target.closest(".pin"), obj = ev.target.closest(".o");
  if (pin) { setPins(pins.filter(function (p) { return String(p.n) !== pin.dataset.pin; })); return; }
  if (obj) {
    var name = obj.dataset.name;
    if (ev.shiftKey) setSelection(selected.indexOf(name) >= 0 ? selected.filter(function (n) { return n !== name; }) : selected.concat([name]));
    else setSelection([name]);
  } else if (selected.length) setSelection([]);
});
svg.addEventListener("dblclick", function (ev) {
  if (ev.target.closest(".pin") || ev.target.closest(".o")) return;
  var w = worldAt(ev); addPin(w[0], w[1], 0);
});

// For tests: the same as the mouse would do.
window.__fakeDavids = {
  select: function (names) {
    setSelection(OBJECTS.map(function (o) { return o.name; }).filter(function (n) { return (names || []).indexOf(n) >= 0; }));
  },
  pin: function (x, y, z) { return addPin(x, y, z || 0); },
  clear: function () { setSelection([]); setPins([]); }
};

post({ type: "ready", version: VERSION });
pushState();
setInterval(function () { post({ type: "stats", fps: 60, objects: OBJECTS.length, triangles: 1234 }); }, 5000);
</script></body></html>
"""


def render_page(project):
    return (PAGE.replace("__PROJECT__", html.escape(os.path.basename(project.rstrip("/")) or project))
            .replace("__OBJECTS__", json.dumps(OBJECTS)).replace("__VERSION__", VERSION))


# ---- MCP -----------------------------------------------------------------------------------------------------

def text_result(text, is_error=False):
    out = {"content": [{"type": "text", "text": text}]}
    if is_error:
        out["isError"] = True
    return out


def run_python(code, label):
    """Like the real engine's run_python (blender/davids_bridge/chat_tools.py), minus Blender."""
    import contextlib
    import io
    import traceback
    import types
    bpy = sys.modules.get("bpy")
    if bpy is None:
        bpy = types.ModuleType("bpy")
        bpy.data = types.SimpleNamespace(objects=OBJECTS, filepath="")
        bpy.context = types.SimpleNamespace(scene=types.SimpleNamespace())
        bpy.ops = types.SimpleNamespace()
        sys.modules["bpy"] = bpy
    ns = {"bpy": bpy, "C": bpy.context, "D": bpy.data, "__name__": "__davids_chat__"}
    out = io.StringIO()
    err = None
    with contextlib.redirect_stdout(out):
        try:
            exec(compile(code, "<%s>" % (label or "execute_python"), "exec"), ns)
        except Exception:
            err = traceback.format_exc(limit=6)
    lines = []
    printed = out.getvalue()
    if printed.strip():
        lines.append(printed[-6000:].rstrip())
    if err:
        tb = err.strip().splitlines()
        lines.append("ERROR (fix the code and call again; changes before the error were kept):\n" + "\n".join(tb[-6:]))
        return text_result("\n".join(lines), True)
    return text_result("\n".join(lines) if lines else "ok (no output; print() what you want to see)")


def call_tool(name, args):
    if name == "scene_info":
        lines = ["Scene: %d objects" % len(OBJECTS)]
        for o in OBJECTS:
            lines.append("- %s (%s) %s m" % (o["name"], o["type"], " x ".join("%.1f" % d for d in o["dimensions"])))
        return text_result("\n".join(lines))
    if name == "execute_python":
        if not isinstance(args.get("code"), str):
            return text_result("execute_python needs a 'code' string (and optionally a 'label').", True)
        if EXEC:
            return run_python(args["code"], (args.get("label") or "").strip() or "Davids chat")
        return text_result("ran: %s" % (args.get("label") or "code"))
    if name == "focus":
        return text_result("focused: %s" % ", ".join(str(n) for n in args.get("objects") or []))
    if name == "get_view_context":
        with STATE_LOCK:
            return text_result(json.dumps({"selection": STATE["selection"], "pins": STATE["pins"]}))
    if name == "viewport_screenshot":
        return {"content": [{"type": "image", "data": tiny_png(), "mimeType": "image/png"}]}
    return text_result("Unknown tool '%s'. Available tools: %s." % (name, ", ".join(t[0] for t in TOOLS)), True)


def handle_rpc(msg):
    """One JSON-RPC request -> response dict, or None for a notification."""
    if not isinstance(msg, dict) or "method" not in msg:
        return {"jsonrpc": "2.0", "id": None, "error": {"code": -32600, "message": "Invalid request: expected a JSON-RPC object with a method."}}
    if "id" not in msg:
        return None
    rid, method, params = msg["id"], msg["method"], msg.get("params") or {}

    def ok(result):
        return {"jsonrpc": "2.0", "id": rid, "result": result}
    if method == "initialize":
        return ok({"protocolVersion": params.get("protocolVersion") or "2025-06-18",
                   "capabilities": {"tools": {"listChanged": False}},
                   "serverInfo": {"name": "davids", "version": VERSION}})
    if method == "ping":
        return ok({})
    if method == "tools/list":
        return ok({"tools": [{"name": n, "description": d,
                              "inputSchema": {"type": "object", "properties": props, "required": req}}
                             for n, d, props, req in TOOLS]})
    if method == "tools/call":
        return ok(call_tool(params.get("name"), params.get("arguments") or {}))
    return {"jsonrpc": "2.0", "id": rid, "error": {"code": -32601, "message": "Method not found: %s" % method}}


class Handler(BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"
    project = ""

    def log_message(self, fmt, *args):
        pass

    def send(self, status, body=b"", ctype="application/json", headers=None):
        self.send_response(status)
        if body:
            self.send_header("Content-Type", ctype)
        self.send_header("Content-Length", str(len(body)))
        self.send_header("Cache-Control", "no-store")
        for k, v in (headers or {}).items():
            self.send_header(k, v)
        self.end_headers()
        self.wfile.write(body)

    def read_body(self):
        return self.rfile.read(int(self.headers.get("Content-Length") or 0))

    def do_GET(self):
        url = urlparse(self.path)
        if url.path == "/":
            self.send(200, render_page(self.project).encode(), "text/html; charset=utf-8")
        elif url.path == "/mcp":
            self.send(405, b'{"error":"POST only"}', headers={"Allow": "POST"})
        else:
            self.send(404, b'{"error":"not found"}')

    def do_POST(self):
        path = urlparse(self.path).path
        body = self.read_body()
        if path == "/state":
            try:
                data = json.loads(body)
                with STATE_LOCK:
                    STATE["selection"] = list(data.get("selection") or [])
                    STATE["pins"] = list(data.get("pins") or [])
            except (ValueError, AttributeError, TypeError):
                return self.send(400, b'{"error":"body must be JSON {selection, pins}"}')
            return self.send(200, b"{}")
        if path != "/mcp":
            return self.send(404, b'{"error":"not found"}')
        if self.headers.get("Authorization") != "Bearer " + TOKEN:
            return self.send(401, b'{"error":"missing or wrong bearer token"}')
        try:
            msg = json.loads(body)
        except ValueError:
            reply = {"jsonrpc": "2.0", "id": None, "error": {"code": -32700, "message": "Parse error: the body is not valid JSON."}}
        else:
            reply = handle_rpc(msg)
        if reply is None:
            return self.send(202)
        extra = {"Mcp-Session-Id": secrets.token_hex(8)} if isinstance(msg, dict) and msg.get("method") == "initialize" else {}
        data = json.dumps(reply)
        if SSE:
            self.send(200, ("event: message\ndata: %s\n\n" % data).encode(), "text/event-stream", extra)
        else:
            self.send(200, data.encode(), "application/json", extra)


# ---- main ----------------------------------------------------------------------------------------------------

def parse_view_args(args):
    project, flags = None, set()
    i = 0
    while i < len(args):
        a = args[i]
        if a == "--project" and i + 1 < len(args):
            project = args[i + 1]
            i += 1
        elif a.startswith("--project="):
            project = a.split("=", 1)[1]
        elif a in ("--json", "--exit-on-stdin-close"):
            flags.add(a)
        else:
            sys.stderr.write("error: unexpected argument '%s'\n\n%s" % (a, USAGE))
            sys.exit(2)
        i += 1
    if project is None:
        sys.stderr.write("error: the following required arguments were not provided:\n  --project <dir>\n\n" + USAGE)
        sys.exit(2)
    return project, flags


def watch_stdin():
    try:
        while sys.stdin.buffer.read(65536):
            pass
    except Exception:
        pass
    shutdown("stdin")


def main():
    global CHILD
    argv = sys.argv[1:]
    if argv == ["--version"]:
        print("davids " + VERSION)
        return
    if not argv or argv[0] != "view":
        sys.stderr.write(USAGE)
        sys.exit(2)
    if MODE == "old":  # an old davids has no `view` command; clap says so on stderr
        sys.stderr.write("error: unrecognized subcommand 'view'\n\nUsage: davids [OPTIONS] <COMMAND>\n")
        sys.exit(2)
    project, flags = parse_view_args(argv[1:])
    project = os.path.abspath(project)
    if not os.path.isdir(project):
        fail("The project folder %s doesn't exist or isn't a folder. Pass an existing folder with --project." % project, "project_missing")
    if MODE == "no_blender":
        fail("Blender wasn't found. Install Blender 4.2 or later from blender.org, or set DAVIDS_BLENDER to its path.", "blender_missing")

    log_event("start %d %s" % (os.getpid(), project))
    CHILD = subprocess.Popen(["sleep", "100000"])  # the stand-in Blender
    signal.signal(signal.SIGTERM, lambda *_: shutdown("sigterm"))
    signal.signal(signal.SIGINT, lambda *_: shutdown("sigint"))
    if "--exit-on-stdin-close" in flags:
        threading.Thread(target=watch_stdin, daemon=True).start()

    Handler.project = project
    server = ThreadingHTTPServer(("127.0.0.1", 0), Handler)
    server.daemon_threads = True
    port = server.server_address[1]
    threading.Thread(target=server.serve_forever, daemon=True).start()
    url = "http://127.0.0.1:%d/" % port

    delay = float(os.environ.get("FAKE_DAVIDS_DELAY") or (3 if MODE == "slow" else 2))
    if MODE == "slow":
        time.sleep(delay)
    if MODE != "silent":
        print(json.dumps({"url": url, "mcp_url": url + "mcp", "token": TOKEN, "pid": os.getpid(),
                          "blender_pid": CHILD.pid, "project": project, "version": VERSION}))
        sys.stdout.flush()
        log_event("ready %d %s" % (os.getpid(), url))
    if MODE == "crash":
        time.sleep(delay)
        sys.stderr.write("fake crash\n")
        shutdown("crash", 1)
    while True:
        time.sleep(3600)  # signals and the stdin watcher end the process


if __name__ == "__main__":
    main()
