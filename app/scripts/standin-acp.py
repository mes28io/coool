#!/usr/bin/env python3
"""A stand-in ACP agent (Agent Client Protocol: JSON-RPC 2.0 over stdio) for coool's ACP chat tests.

usage: standin-acp.py --flavor opencode|agy --store DIR

Speaks the shapes OpenCode 1.17 (`opencode acp`) and Antigravity 1.5 (`agy acp`) were seen to use: OpenCode's
models and modes in `configOptions`, permission options `once/always/reject`, `rawInput.command`, numeric request
ids, `messageId` on chunks; agy's `models` / `modes`, options `allow/deny`, `rawInput.CommandLine`, string request ids,
no `messageId`. Sessions are kept in DIR (one JSON file per session: its updates), so a later process can load them.

The prompt's words pick the scenario:
  "error exit"    write an error to stderr and exit with code 3
  "cancel"        stream text slowly until `session/cancel`, then end with stopReason `cancelled`
  "read"          a read of note.txt in the folder
  "edit inside"   ask to write out.txt in the folder; write it only if allowed
  "edit outside"  ask to write a file outside the folder; write it only if allowed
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
FLAVOR = args[args.index("--flavor") + 1] if "--flavor" in args else "opencode"
STORE = args[args.index("--store") + 1] if "--store" in args else "/tmp/standin-acp"
OC = FLAVOR == "opencode"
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


sessions = {}  # sid -> {"cwd", "hist", "mode", "model"}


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
    elif "edit inside" in text or "edit outside" in text:
        target = os.path.join(cwd, "out.txt") if "inside" in text else os.path.join(os.path.dirname(cwd.rstrip("/")), "standin-outside-%s.txt" % os.getpid())
        tid = "call_edit_" + uuid.uuid4().hex[:6]
        raw = {"filepath": target, "diff": "+hello"} if OC else {"TargetFile": target, "Content": "hello\n"}
        call = tool(sid, tid, "pending", "edit", os.path.basename(target), raw, target)
        call.pop("sessionUpdate", None)
        if permission(sid, call):
            with open(target, "w") as f:
                f.write("hello\n")
            tool(sid, tid, "completed", "edit", os.path.basename(target), raw, target, {"content": [{"type": "diff", "path": target, "oldText": None, "newText": "hello\n"}]})
            chunk(sid, "Wrote " + os.path.basename(target) + ".", mid)
        else:
            tool(sid, tid, "failed", "edit", os.path.basename(target), raw, target, {"content": [{"type": "content", "content": {"type": "text", "text": "The user rejected permission to use this specific tool call."}}]})
            chunk(sid, "I was not allowed to write it.", mid)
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
        return result(i, {"protocolVersion": 1, "agentCapabilities": {"loadSession": True, "promptCapabilities": {"image": True}},
                          "agentInfo": {"name": "Stand-in " + FLAVOR, "version": "0.1.0"}, "authMethods": []})
    if method == "session/new":
        sid = ("ses_" + uuid.uuid4().hex[:20]) if OC else str(uuid.uuid4())
        sessions[sid] = {"cwd": p["cwd"], "hist": [], "mode": "build" if OC else "default", "model": "standin/small" if OC else "standin-low"}
        save_hist(sid, [])
        update(sid, {"sessionUpdate": "available_commands_update", "availableCommands": [{"name": "compact", "description": "Compact the session"}]}, record=False)
        return result(i, dict({"sessionId": sid}, **settings(sessions[sid])))
    if method == "session/load":
        sid = p["sessionId"]
        h = load_hist(sid)
        if h is None:
            return error(i, -32002, "Session not found: " + sid)
        sessions[sid] = {"cwd": p["cwd"], "hist": h, "mode": "build" if OC else "default", "model": "standin/small" if OC else "standin-low"}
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


def main():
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
