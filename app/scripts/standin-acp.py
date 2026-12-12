#!/usr/bin/env python3
"""A stand-in ACP agent (Agent Client Protocol: JSON-RPC 2.0 over stdio) for coool's ACP chat tests.

usage: standin-acp.py --flavor opencode|agy --store DIR [--no-resume]
       opencode --version | auth list | models [provider] | usage | stats | acp --cwd DIR --port N
         (installed as the stand-in `opencode` for the OpenCode chat self-test, app/scripts/opencodechat-e2e.sh:
          OpenCode Go signed in, one model; `acp` keeps its sessions in $XDG_DATA_HOME or ~/.local/share, under
          opencode/standin-acp, and answers `GET /agent` on 127.0.0.1:N with the password in
          OPENCODE_SERVER_PASSWORD, its agents' permissions read from OPENCODE_CONFIG_CONTENT as OpenCode would)

Speaks the shapes OpenCode 1.17 (`opencode acp`) and Antigravity 1.5 (`agy acp`) were seen to use: OpenCode's
models and modes in `configOptions`, permission options `once/always/reject`, `rawInput.command`, numeric request
ids, `messageId` on chunks; agy's `models` / `modes`, options `allow/deny`, `rawInput.CommandLine`, string request ids,
no `messageId`. Sessions are kept in DIR (one JSON file per session: its updates), so a later process can load them.
Reopening: OpenCode (1.17 to 1.19) advertises `sessionCapabilities.resume` (`session/resume`: no replay) and
`loadSession` (`session/load`: the conversation replayed as updates); `--no-resume` leaves resume out. agy: load only.

The prompt's words pick the scenario:
  "error exit"    write an error to stderr and exit with code 3
  "cancel"        stream text slowly until `session/cancel`, then end with stopReason `cancelled`
  "read"          a read of note.txt in the folder
  "edit inside"   ask to write out.txt in the folder; write it only if allowed
  "edit outside"  ask to write a file outside the folder; write it only if allowed
  "edit again"    ask to change out.txt in the folder (hello -> hello again); write it only if allowed
  "edit protected" ask to write AGENTS.md in the folder; write it only if allowed
  "slow edit"     ask to write slow.txt in the folder; if allowed, write it 5 s later unless `session/cancel` comes
                  first (then the call is `cancelled`, nothing written, stopReason `cancelled`)
  "run: CMD"      call coool's `run` tool (the session's `coool-run` MCP server, over HTTP) with CMD and show its answer
  "execute"       ask to run `ls .` with the agent's own shell; run nothing either way
  "ask"           ask the person a question (`elicitation/create`) and repeat the answer
  anything else   a text reply streamed in three chunks
No dependencies beyond the standard library.
"""
import json
import os
import queue
import sys
import threading
import time
import uuid

args = sys.argv[1:]


def opt(name, default=None):
    return args[args.index(name) + 1] if name in args and args.index(name) + 1 < len(args) else default


# Installed as `opencode`: the CLI's other subcommands, as the Ladder's status reads them (`acp` falls through).
CLI = bool(args) and args[0] in ("--version", "auth", "models", "usage", "stats", "acp", "run")
if CLI and args[0] != "acp":
    if args[0] == "--version":
        print("1.19.6")
    elif args[0] == "auth":
        print("\u25cf OpenCode Go oauth")
    elif args[0] == "models":
        # A GLM model too: the one Ladder picks for OpenCode's bulk lane (the chat-helper step spawns on it).
        print("opencode-go/standin-small\nopencode-go/glm-5.2")
    elif args[0] == "usage":
        print("{}")
    elif args[0] == "run":
        print("the stand-in runs no lanes")
        sys.exit(1)
    sys.exit(0)
FLAVOR = opt("--flavor", "opencode")
DATA = os.environ.get("XDG_DATA_HOME") or os.path.join(os.path.expanduser("~"), ".local", "share")
STORE = opt("--store", os.path.join(DATA, "opencode", "standin-acp") if CLI else "/tmp/standin-acp")
OC = FLAVOR == "opencode"
RESUME = OC and "--no-resume" not in args
PORT = int(opt("--port", "0") or 0)
os.makedirs(STORE, exist_ok=True)

inbox = queue.Queue()
out_lock = threading.Lock()
next_req = [0]
deferred = []


def send(o):
    with out_lock:
        sys.stdout.write(json.dumps(o) + "\n")
        sys.stdout.flush()


def reader():
    for line in sys.stdin:
        line = line.strip()
        if line:
            try:
                inbox.put(json.loads(line))
            except ValueError:
                sys.stderr.write("standin: bad line %r\n" % line[:80])
    inbox.put(None)


def result(i, r):
    send({"jsonrpc": "2.0", "id": i, "result": r})


def error(i, code, msg):
    send({"jsonrpc": "2.0", "id": i, "error": {"code": code, "message": msg}})


def path_of(sid):
    return os.path.join(STORE, sid.replace("/", "_") + ".json")


def load_hist(sid):
    try:
        with open(path_of(sid)) as f:
            return json.load(f)
    except (OSError, ValueError):
        return None


def save_hist(sid, h):
    with open(path_of(sid), "w") as f:
        json.dump(h, f)


sessions = {}  # sid -> {"cwd", "hist", "mode", "model", "mcp"}


def agent_server(port):
    """OpenCode's own server, as much of it as coool reads: `GET /agent` (HTTP Basic, user `opencode`, the password
    from OPENCODE_SERVER_PASSWORD), each agent's permissions as rules built from OPENCODE_CONFIG_CONTENT."""
    import base64
    import http.server
    pw = os.environ.get("OPENCODE_SERVER_PASSWORD", "")
    try:
        cfg = json.loads(os.environ.get("OPENCODE_CONFIG_CONTENT") or "{}")
    except ValueError:
        cfg = {}

    def rules(perms):
        return [{"permission": k, "pattern": "*", "action": v} for k, v in (perms or {}).items()]

    agents = [{"name": n, "permission": rules((cfg.get("agent") or {}).get(n, {}).get("permission") or cfg.get("permission"))} for n in ("build", "plan")]

    class H(http.server.BaseHTTPRequestHandler):
        def log_message(self, *a):
            pass

        def do_GET(self):
            want = "Basic " + base64.b64encode(("opencode:" + pw).encode()).decode()
            if not pw or self.headers.get("Authorization") != want:
                self.send_response(401)
                self.end_headers()
                return
            if self.path != "/agent":
                self.send_response(404)
                self.end_headers()
                return
            body = json.dumps(agents).encode()
            self.send_response(200)
            self.send_header("Content-Type", "application/json")
            self.send_header("Content-Length", str(len(body)))
            self.end_headers()
            self.wfile.write(body)

    srv = http.server.ThreadingHTTPServer(("127.0.0.1", port), H)
    threading.Thread(target=srv.serve_forever, daemon=True).start()


def run_tool(s, command):
    """coool's `run` tool through the session's `coool-run` MCP server (HTTP, its headers as given): (ok, text)."""
    import urllib.request
    srv = next((m for m in s.get("mcp") or [] if m.get("name") == "coool-run"), None)
    if srv is None:
        return False, "no coool-run server in this session"
    headers = {h["name"]: h["value"] for h in srv.get("headers") or []}
    headers["Content-Type"] = "application/json"
    headers["Accept"] = "application/json, text/event-stream"
    body = json.dumps({"jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": {"name": "run", "arguments": {"command": command}}}).encode()
    try:
        with urllib.request.urlopen(urllib.request.Request(srv["url"], data=body, headers=headers, method="POST"), timeout=120) as r:
            res = json.loads(r.read().decode()).get("result") or {}
    except Exception as e:  # noqa: BLE001 - the answer is the test's evidence
        return False, "run failed: %s" % e
    text = "".join(c.get("text", "") for c in res.get("content") or [] if c.get("type") == "text")
    return not res.get("isError"), text


def update(sid, u, record=True):
    send({"jsonrpc": "2.0", "method": "session/update", "params": {"sessionId": sid, "update": u}})
    if record and u.get("sessionUpdate") in ("user_message_chunk", "agent_message_chunk", "tool_call", "tool_call_update"):
        sessions[sid]["hist"].append(u)
        save_hist(sid, sessions[sid]["hist"])


def settings(s):
    if OC:
        return {"configOptions": [
            {"id": "model", "name": "Model", "category": "model", "type": "select", "currentValue": s["model"],
             "options": [{"value": "standin/small", "name": "Stand-in Small"}, {"value": "standin/large", "name": "Stand-in Large"}]},
            {"id": "mode", "name": "Session Mode", "category": "mode", "type": "select", "currentValue": s["mode"],
             "options": [{"value": "build", "name": "build"}, {"value": "plan", "name": "plan"}]}]}
    return {"models": {"availableModels": [{"modelId": "standin-low", "name": "Stand-in (Low)"}, {"modelId": "standin-high", "name": "Stand-in (High)"}], "currentModelId": s["model"]},
            "modes": {"currentModeId": s["mode"], "availableModes": [{"id": m, "name": m} for m in ("default", "accept-edits", "auto", "plan")]}}


def ask_client(method, params):
    """A request to the client; returns its answer. Requests that arrive meanwhile wait; a cancel is noted."""
    next_req[0] += 1
    rid = next_req[0] - 1 if OC else str(next_req[0])
    send({"jsonrpc": "2.0", "id": rid, "method": method, "params": params})
    while True:
        m = inbox.get()
        if m is None:
            sys.exit(0)
        if m.get("id") == rid and "method" not in m:
            return m
        deferred.append(m)


def permission(sid, call):
    r = ask_client("session/request_permission", {"sessionId": sid, "toolCall": call, "options": (
        [{"optionId": "once", "kind": "allow_once", "name": "Allow once"}, {"optionId": "always", "kind": "allow_always", "name": "Always allow"}, {"optionId": "reject", "kind": "reject_once", "name": "Reject"}]
        if OC else [{"optionId": "allow", "name": "Allow", "kind": "allow_once"}, {"optionId": "deny", "name": "Deny", "kind": "reject_once"}])})
    out = (r.get("result") or {}).get("outcome") or {}
    sys.stderr.write("standin: permission answer %s\n" % json.dumps(out))
    return out.get("outcome") == "selected" and out.get("optionId") in ("once", "allow")


def chunk(sid, text, mid):
    u = {"sessionUpdate": "agent_message_chunk", "content": {"type": "text", "text": text}}
    if OC:
        u["messageId"] = mid
    update(sid, u)


def tool(sid, tid, status, kind, title, raw, path=None, extra=None):
    u = {"sessionUpdate": "tool_call" if status == "pending" or (not OC and status == "in_progress") else "tool_call_update",
         "toolCallId": tid, "status": status, "kind": kind, "title": title, "rawInput": raw}
    if path:
        u["locations"] = [{"path": path}]
    if not OC:
        u["name"] = {"edit": "write_file", "execute": "run_command", "read": "view_file"}.get(kind, kind)
    u.update(extra or {})
    update(sid, u)
    return u


def prompt(i, p):
    sid = p["sessionId"]
    s = sessions.get(sid)
    if s is None:
        return error(i, -32602, "Session not found: " + sid)
    text = "".join(b.get("text", "") for b in p.get("prompt", []) if b.get("type") == "text")
    images = [b for b in p.get("prompt", []) if b.get("type") == "image"]
    umid = "msg_u" + uuid.uuid4().hex[:8]
    for b in p.get("prompt", []):
        if b.get("type") == "text":
            u = {"sessionUpdate": "user_message_chunk", "content": b}
            if OC:
                u["messageId"] = umid
            s["hist"].append(u)
    save_hist(sid, s["hist"])
    mid = "msg_a" + uuid.uuid4().hex[:8]
    cwd = s["cwd"]
    stop = "end_turn"
    if "error exit" in text:
        sys.stderr.write("standin: fatal: the model provider went away (boom)\n")
        sys.stderr.flush()
        os._exit(3)
    elif "cancel" in text:
        n = 0
        cancelled = False
        while n < 400 and not cancelled:
            chunk(sid, "%d " % n, mid)
            n += 1
            t_end = time.time() + 0.03
            while time.time() < t_end:
                try:
                    m = inbox.get(timeout=max(0.0, t_end - time.time()))
                except queue.Empty:
                    break
                if m is None:
                    sys.exit(0)
                if m.get("method") == "session/cancel":
                    cancelled = True
                    break
                deferred.append(m)
        stop = "cancelled" if cancelled else "end_turn"
    elif "slow edit" in text:
        target = os.path.join(cwd, "slow.txt")
        tid = "call_slow_" + uuid.uuid4().hex[:6]
        raw = {"filepath": target, "diff": "+slow"} if OC else {"TargetFile": target, "Content": "slow\n"}
        call = tool(sid, tid, "pending", "edit", "slow.txt", raw, target)
        call.pop("sessionUpdate", None)
        cancelled = False
        if permission(sid, call):
            t_end = time.time() + 5
            while time.time() < t_end and not cancelled:
                try:
                    m = inbox.get(timeout=max(0.0, t_end - time.time()))
                except queue.Empty:
                    break
                if m is None:
                    sys.exit(0)
                if m.get("method") == "session/cancel":
                    cancelled = True
                else:
                    deferred.append(m)
            if cancelled:
                tool(sid, tid, "cancelled", "edit", "slow.txt", raw, target)
                stop = "cancelled"
            else:
                with open(target, "w") as f:
                    f.write("slow\n")
                tool(sid, tid, "completed", "edit", "slow.txt", raw, target)
                chunk(sid, "Wrote slow.txt.", mid)
        else:
            tool(sid, tid, "failed", "edit", "slow.txt", raw, target)
            chunk(sid, "I was not allowed to write it.", mid)
    elif "edit inside" in text or "edit outside" in text or "edit again" in text or "edit protected" in text:
        if "outside" in text:
            target = os.path.join(os.path.dirname(cwd.rstrip("/")), "standin-outside-%s.txt" % os.getpid())
        else:
            target = os.path.join(cwd, "AGENTS.md" if "protected" in text else "out.txt")
        old, new = ("hello\n", "hello again\n") if "again" in text else (None, "hello\n")
        tid = "call_edit_" + uuid.uuid4().hex[:6]
        raw = {"filepath": target, "diff": "+" + new.strip()} if OC else {"TargetFile": target, "Content": new}
        call = tool(sid, tid, "pending", "edit", os.path.basename(target), raw, target)
        call.pop("sessionUpdate", None)
        allowed = permission(sid, call)
        failure = None
        if allowed:
            try:
                with open(target, "w") as f:
                    f.write(new)
            except OSError as e:  # a plan chat's read-only wall: the write itself is refused
                failure = "Could not write %s: %s" % (os.path.basename(target), e.strerror or e)
        if allowed and failure is None:
            tool(sid, tid, "completed", "edit", os.path.basename(target), raw, target, {"content": [{"type": "diff", "path": target, "oldText": old, "newText": new}]})
            chunk(sid, "Wrote " + os.path.basename(target) + ".", mid)
        elif failure is not None:
            tool(sid, tid, "failed", "edit", os.path.basename(target), raw, target, {"content": [{"type": "content", "content": {"type": "text", "text": failure}}]})
            chunk(sid, failure, mid)
        else:
            tool(sid, tid, "failed", "edit", os.path.basename(target), raw, target, {"content": [{"type": "content", "content": {"type": "text", "text": "The user rejected permission to use this specific tool call."}}]})
            chunk(sid, "I was not allowed to write it.", mid)
    elif text.startswith("run: "):
        command = text[len("run: "):]
        tid = "call_run_" + uuid.uuid4().hex[:6]
        raw = {"command": command}
        tool(sid, tid, "in_progress", "other", "coool-run_run", raw)
        ok, out = run_tool(s, command)
        tool(sid, tid, "completed" if ok else "failed", "other", "coool-run_run", raw, None, {"content": [{"type": "content", "content": {"type": "text", "text": out}}], "rawOutput": {"output": out}})
        chunk(sid, "Ran it." if ok else "The command failed.", mid)
    elif "execute" in text:
        tid = "call_exec_" + uuid.uuid4().hex[:6]
        raw = {"command": "ls ."} if OC else {"CommandLine": "ls .", "WaitMsBeforeAsync": 5000}
        call = tool(sid, tid, "pending" if OC else "in_progress", "execute", "ls .", raw)
        call.pop("sessionUpdate", None)
        call["status"] = "pending"
        if permission(sid, call):
            tool(sid, tid, "completed", "execute", "ls .", raw, None, {"rawOutput": {"output": "(would have run)"}})
            chunk(sid, "It ran.", mid)
        else:
            msg = "The user rejected permission to use this specific tool call." if OC else "permission check failed: user denied permission to run command:\nls ."
            tool(sid, tid, "failed", "execute", "ls .", raw, None, {"rawOutput": {"error": msg} if OC else msg, "content": [{"type": "content", "content": {"type": "text", "text": msg}}]})
            chunk(sid, "The command was refused.", mid)
    elif "read" in text:
        tid = "call_read_" + uuid.uuid4().hex[:6]
        note = os.path.join(cwd, "note.txt")
        raw = {"filePath": note} if OC else {"AbsolutePath": note}
        tool(sid, tid, "pending" if OC else "in_progress", "read", "note.txt", raw, note)
        try:
            body = open(note).read()
        except OSError:
            body = "(no note)"
        tool(sid, tid, "completed", "read", "note.txt", raw, note, {"content": [{"type": "content", "content": {"type": "text", "text": body}}]})
        chunk(sid, "The note says: " + body.strip(), mid)
    elif "ask" in text:
        r = ask_client("elicitation/create", {"sessionId": sid, "mode": "form", "message": "Which colour?",
                                               "requestedSchema": {"type": "object", "properties": {"colour": {"type": "string", "title": "Colour", "enum": ["red", "blue"]}}, "required": ["colour"]}})
        res = r.get("result") or {}
        answer = (res.get("content") or {}).get("colour") if res.get("action") == "accept" else res.get("action")
        chunk(sid, "You picked %s." % answer, mid)
    else:
        for t in ["Hello", " from", " the stand-in."]:
            chunk(sid, t, mid)
            time.sleep(0.01)
        if images:
            chunk(sid, " (%d image)" % len(images), mid)
    update(sid, {"sessionUpdate": "usage_update", "used": 1200, "size": 200000, **({"cost": {"amount": 0.002, "currency": "USD"}} if OC else {})}, record=False)
    result(i, {"stopReason": stop, "usage": {"inputTokens": 100, "outputTokens": 7, "totalTokens": 1307, "cachedReadTokens": 1200}})


def handle(m):
    method = m.get("method")
    i = m.get("id")
    p = m.get("params") or {}
    if method == "initialize":
        caps = p.get("clientCapabilities") or {}
        fs = caps.get("fs") or {}
        if caps.get("terminal") or fs.get("readTextFile") or fs.get("writeTextFile"):
            return error(i, -32602, "standin: the client must not offer fs or terminal")
        agent_caps = {"loadSession": True, "promptCapabilities": {"image": True}, "mcpCapabilities": {"http": True}}
        if RESUME:
            agent_caps["sessionCapabilities"] = {"resume": {}, "list": {}}
        return result(i, {"protocolVersion": 1, "agentCapabilities": agent_caps,
                          "agentInfo": {"name": "Stand-in " + FLAVOR, "version": "0.1.0"}, "authMethods": []})
    if method == "session/new":
        sid = ("ses_" + uuid.uuid4().hex[:20]) if OC else str(uuid.uuid4())
        sessions[sid] = {"cwd": p["cwd"], "hist": [], "mode": "build" if OC else "default", "model": "standin/small" if OC else "standin-low", "mcp": p.get("mcpServers") or []}
        save_hist(sid, [])
        update(sid, {"sessionUpdate": "available_commands_update", "availableCommands": [{"name": "compact", "description": "Compact the session"}]}, record=False)
        return result(i, dict({"sessionId": sid}, **settings(sessions[sid])))
    if method == "session/load" or (method == "session/resume" and RESUME):
        sid = p["sessionId"]
        h = load_hist(sid)
        if h is None:
            # OpenCode answers a session it doesn't have with a service failure (its `session.get` throws).
            return error(i, -32603, "OpenCode service failure") if OC else error(i, -32002, "Session not found: " + sid)
        sessions[sid] = {"cwd": p["cwd"], "hist": h, "mode": "build" if OC else "default", "model": "standin/small" if OC else "standin-low", "mcp": p.get("mcpServers") or []}
        # Only a load replays the conversation; a resume (OpenCode's `session/resume`) doesn't.
        if method == "session/load":
            for u in h:
                update(sid, u, record=False)
        return result(i, settings(sessions[sid]))
    if method == "session/set_model":
        s = sessions.get(p.get("sessionId"))
        if s is None:
            return error(i, -32602, "no session")
        s["model"] = p.get("modelId")
        return result(i, {})
    if method == "session/set_mode":
        s = sessions.get(p.get("sessionId"))
        if s is None or p.get("modeId") == "auto":
            return error(i, -32602, "mode refused")
        s["mode"] = p.get("modeId")
        result(i, {})
        if not OC:
            update(p["sessionId"], {"sessionUpdate": "current_mode_update", "currentModeId": s["mode"]}, record=False)
        return None
    if method == "session/prompt":
        return prompt(i, p)
    if method == "session/cancel":
        return None
    if i is not None and method:
        return error(i, -32601, "Method not found: " + method)
    return None


def probe_wall():
    """Installed as `opencode acp`: which wall this process is in, from what it may write, as
    STORE/walls/<pid> ("unwalled": the home folder is writable; "workspace-write": the project is; else "read-only").
    The wall's arguments are gone from the process list once it has started the program, so the e2e driver reads this."""
    def can_write(d):
        p = os.path.join(d, ".standin-probe-%d" % os.getpid())
        try:
            with open(p, "w") as f:
                f.write("x")
            os.remove(p)
            return True
        except OSError:
            return False
    cwd = opt("--cwd", os.getcwd())
    form = "unwalled" if can_write(os.path.expanduser("~")) else "workspace-write" if can_write(cwd) else "read-only"
    os.makedirs(os.path.join(STORE, "walls"), exist_ok=True)
    with open(os.path.join(STORE, "walls", str(os.getpid())), "w") as f:
        f.write(form + "\n")


def main():
    if CLI:
        probe_wall()
    if PORT:
        agent_server(PORT)
    threading.Thread(target=reader, daemon=True).start()
    while True:
        if deferred:
            m = deferred.pop(0)
        else:
            m = inbox.get()
        if m is None:
            return
        handle(m)


if __name__ == "__main__":
    main()
