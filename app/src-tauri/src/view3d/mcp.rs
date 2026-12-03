//! `davids`: the MCP server a chat's agent drives its 3D panel with (APP_SPEC "3D panel (Davids View)").
//!
//! Transport (as `coool-device`, device/mcp.rs): each chat coool starts, while Davids is installed, gets a stdio MCP
//! server whose command is coool's own executable with `--coool-davids-mcp`; it relays to a Unix socket of the app
//! (mode 0600) after sending the chat's random per-launch token. The app answers `initialize` itself and forwards
//! `tools/list` and `tools/call` to the engine of the chat's project (streamable HTTP at the engine's `mcp_url`, with
//! `Authorization: Bearer <token>`; the token never leaves coool).
//!
//! The tool list is the same in every chat and never depends on the panel: the engine's own `tools/list`, cached on
//! disk per engine build (`davids-tools.json` in coool's socket folder; filled by a short engine run when coool starts
//! with a new Davids, refreshed whenever an engine goes live), else the snapshot built into coool. So nothing waits
//! on `list_changed` or a restart: the agent has the tools from its first turn. The first call starts the chat's
//! engine and opens its 3D panel by itself ([`Engines::ensure_for_agent`]); the call returns once the engine is live
//! (or with a sentence saying why it can't start). The server still sends `notifications/tools/list_changed` when the
//! cached list changes (a new Davids).

use super::Engines;
use serde_json::{Value, json};
use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

pub const SERVER_NAME: &str = "davids";
pub const PROXY_FLAG: &str = "--coool-davids-mcp";
const SOCKET_ENV: &str = "COOOL_DAVIDS_SOCKET";
const TOKEN_ENV: &str = "COOOL_DAVIDS_TOKEN";
/// A tool call may render or bake for a while.
const CALL_TIMEOUT: Duration = Duration::from_secs(900);
const QUICK_TIMEOUT: Duration = Duration::from_secs(20);

pub const INSTRUCTIONS: &str = "Davids View: Blender as this project's 3D engine. Use these tools directly for any 3D request; the first call starts the engine and opens the 3D panel beside this chat by itself (no need to ask). The person watches the viewport live and selects or pins things there: `get_view_context` returns what \"this\" and \"here\" mean (their selection and pins, in world metres). A change is done only once you have seen it in the viewport.";

/// What a call gets when coool doesn't know the chat's project folder.
pub const NO_PROJECT: &str = "This chat has no project folder, so the 3D engine has nowhere to keep the scene. Ask the person to open the chat in a project folder.";

/// The engine's tools as of this build of coool (until the engine's own list is cached).
const BUILTIN_TOOLS: &str = include_str!("davids-tools.json");

#[derive(Default)]
pub struct Relay {
    socket: OnceLock<PathBuf>,
    /// Where the socket goes, and whether it was tried: bound lazily (see [`ensure`]), so a Mac without Davids has
    /// no socket and no thread.
    dir: Mutex<Option<PathBuf>>,
    bound: Mutex<bool>,
    /// token -> chat id
    tokens: Mutex<HashMap<String, usize>>,
    /// Per chat: its CLI's connections that finished `initialize` (for `list_changed`).
    conns: Mutex<HashMap<usize, Vec<Arc<Mutex<UnixStream>>>>>,
    /// Per project: the client of its live engine.
    clients: Mutex<HashMap<String, Arc<Client>>>,
    /// Per chat: its project folder (where its engine runs when the agent calls a tool).
    cwds: Mutex<HashMap<usize, String>>,
    /// The engine's `tools/list` result and the engine build it came from (see [`stamp`]).
    tools: Mutex<Option<(String, Value)>>,
    cache: OnceLock<PathBuf>,
    filling: AtomicBool,
}

/// What identifies an engine build: its path, size and modification time.
pub fn stamp(bin: &Path) -> String {
    let m = std::fs::metadata(bin).ok();
    let mtime = m.as_ref().and_then(|m| m.modified().ok()).and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map_or(0, |d| d.as_secs());
    format!("{}|{}|{mtime}", bin.display(), m.map_or(0, |m| m.len()))
}

impl Relay {
    /// The MCP server entry for a chat coool is starting: only while Davids is installed and the socket is up.
    pub fn server_for(&self, engines: &Arc<Engines>, chat: usize, cwd: &str) -> Option<coool_core::chat::McpServer> {
        super::engine_bin().ok()?;
        ensure(engines);
        let socket = self.socket.get()?;
        let exe = std::env::current_exe().ok()?;
        let token = crate::device::mcp::random_token();
        self.tokens.lock().unwrap().insert(token.clone(), chat);
        self.cwds.lock().unwrap().insert(chat, cwd.to_string());
        Some(coool_core::chat::McpServer {
            name: SERVER_NAME.into(),
            command: exe.to_string_lossy().into_owned(),
            args: vec![PROXY_FLAG.into()],
            env: vec![(SOCKET_ENV.into(), socket.to_string_lossy().into_owned()), (TOKEN_ENV.into(), token)],
            // The CLI's own prompt stays off (it would be noise for every scene edit, and Codex's an elicitation
            // coool can't answer): the 3D judge (judge.rs) is the check, for every call, whatever the chat's mode.
            allow_all: true,
            tool_timeout_sec: Some(CALL_TIMEOUT.as_secs()),
        })
    }

    /// A hosted chat taken in again after a relaunch: its proxy's token names it again.
    pub fn adopt(&self, chat: usize, mcp: &[coool_core::chat::McpServer], cwd: &str) {
        self.cwds.lock().unwrap().insert(chat, cwd.to_string());
        if let Some(t) = mcp.iter().find(|m| m.name == SERVER_NAME).and_then(|m| m.env.iter().find(|(k, _)| k == TOKEN_ENV)).map(|(_, v)| v.clone()) {
            self.tokens.lock().unwrap().insert(t, chat);
        }
    }

    /// Every chat with a `davids` server.
    pub fn chats(&self) -> Vec<usize> {
        let mut v: Vec<usize> = self.tokens.lock().unwrap().values().copied().collect();
        v.sort_unstable();
        v.dedup();
        v
    }

    /// Sets a chat's project folder (tests).
    #[cfg(test)]
    pub fn set_cwd(&self, chat: usize, cwd: &str) {
        self.cwds.lock().unwrap().insert(chat, cwd.to_string());
    }

    /// The `tools/list` result every chat gets: the cached list of the installed engine build, else the built-in one.
    pub fn tools_result(&self, engines: &Engines) -> Value {
        let current = engines.bin().ok().map(|b| stamp(&b));
        if let Some((st, v)) = self.tools.lock().unwrap().as_ref()
            && current.as_deref().is_none_or(|c| c == st)
        {
            return v.clone();
        }
        serde_json::from_str(BUILTIN_TOOLS).unwrap_or_else(|_| json!({ "tools": [] }))
    }

    /// Is the cached list the installed engine's own (not the built-in snapshot)?
    pub fn tools_cached(&self, engines: &Engines) -> bool {
        let current = engines.bin().ok().map(|b| stamp(&b));
        self.tools.lock().unwrap().as_ref().is_some_and(|(st, _)| current.as_deref() == Some(st.as_str()))
    }

    fn store_tools(&self, engines: &Engines, st: String, v: Value) {
        if v["tools"].as_array().is_none_or(Vec::is_empty) {
            return;
        }
        let changed = {
            let mut g = self.tools.lock().unwrap();
            let changed = g.as_ref().is_none_or(|(_, old)| *old != v);
            *g = Some((st.clone(), v.clone()));
            changed
        };
        if let Some(p) = self.cache.get() {
            let tmp = p.with_extension("json.tmp");
            if std::fs::write(&tmp, json!({ "engine": st, "result": v }).to_string()).is_ok() {
                let _ = std::fs::rename(&tmp, p);
            }
        }
        if changed {
            self.changed(&engines.all_chats());
        }
    }

    /// A live engine's own tool list becomes the cached one.
    pub fn refresh_tools(&self, bin: &Path, ready: &super::Ready, engines: &Engines) {
        let c = Client::new(&ready.mcp_url, &ready.token);
        if let Ok(r) = c.request("tools/list", json!({}), QUICK_TIMEOUT)
            && let Some(v) = r.get("result")
        {
            self.store_tools(engines, stamp(bin), v.clone());
        }
    }

    /// No cached list for the installed engine build: run it once (a throwaway project) to read its tools.
    fn fill_cache(engines: Arc<Engines>) {
        if engines.mcp.tools_cached(&engines) || engines.mcp.filling.swap(true, Ordering::SeqCst) {
            return;
        }
        let _ = std::thread::Builder::new().name("davids tools".into()).spawn(move || {
            let r = (|| -> Result<(), String> {
                let bin = engines.bin().map_err(|p| format!("no engine at {}", p.display()))?;
                let dir = std::env::temp_dir().join(format!("coool-davids-tools-{}", std::process::id()));
                std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
                // The same engine start and flags as the panel's (inside the wall), without stock instructions: the folder
                // is thrown away after the tool list is read.
                let spawned = super::Proc::spawn_with(&bin, &dir.to_string_lossy(), false).map_err(|e| e.to_string());
                let r = spawned.and_then(|(proc, out, _err)| {
                    // `proc` stops the engine (stdin closed, then its group) whichever way this ends.
                    let (tx, rx) = std::sync::mpsc::channel();
                    let _ = std::thread::Builder::new().name("davids tools out".into()).spawn(move || {
                        let mut rd = BufReader::new(out);
                        let _ = tx.send(super::read_ready_line(&mut rd, |_| {}));
                        let mut sink = Vec::new();
                        let _ = rd.read_to_end(&mut sink);
                    });
                    let line = rx.recv_timeout(Duration::from_secs(90)).map_err(|_| "the engine didn't start".to_string())?.ok_or("the engine ended before it was ready")?;
                    let ready = super::parse_line(&line).map_err(|(_, m)| m)?;
                    engines.mcp.refresh_tools(&bin, &ready, &engines);
                    drop(proc);
                    Ok(())
                });
                let _ = std::fs::remove_dir_all(&dir);
                r
            })();
            if let Err(e) = r {
                eprintln!("davids: couldn't read the engine's tool list ({e}); the built-in list stays");
            }
            engines.mcp.filling.store(false, Ordering::SeqCst);
        });
    }

    /// The project folder of `chat`'s engine: its open panel's, else the chat's own folder.
    fn project_for(&self, engines: &Engines, chat: usize) -> Result<String, String> {
        if let Some(p) = engines.project_of_chat(chat) {
            return Ok(p);
        }
        let cwd = self.cwds.lock().unwrap().get(&chat).cloned().ok_or(NO_PROJECT)?;
        super::project_key(&cwd).map_err(|_| NO_PROJECT.to_string())
    }

    /// Registers a token for a chat without a CLI (the self-test's scripted client).
    pub fn token_for(&self, chat: usize) -> String {
        let t = crate::device::mcp::random_token();
        self.tokens.lock().unwrap().insert(t.clone(), chat);
        t
    }

    pub fn socket(&self) -> Option<PathBuf> {
        self.socket.get().cloned()
    }

    /// A new run of a project's engine: its old client (session, port) is dropped.
    pub fn engine_started(&self, project: &str) {
        self.clients.lock().unwrap().remove(project);
    }

    /// The tools of these chats may have come or gone: their CLIs are told.
    pub fn changed(&self, chats: &[usize]) {
        let note = json!({"jsonrpc":"2.0","method":"notifications/tools/list_changed"}).to_string();
        let mut g = self.conns.lock().unwrap();
        for c in chats {
            if let Some(v) = g.get_mut(c) {
                v.retain(|s| {
                    let mut w = s.lock().unwrap();
                    writeln!(w, "{note}").and_then(|_| w.flush()).is_ok()
                });
            }
        }
    }

    /// The client of `project`'s live engine; Err when the engine's MCP address isn't on this Mac.
    fn client(&self, project: &str, r: &super::Ready) -> Result<Arc<Client>, String> {
        // The token only goes to the engine's own loopback address, whatever the ready line said.
        if super::webview::engine_url(&r.mcp_url).is_none() {
            return Err("The 3D engine gave an MCP address that isn't on this Mac (http on 127.0.0.1), so coool didn't use it. Restart the engine from the 3D panel's ⋯ menu.".into());
        }
        let mut g = self.clients.lock().unwrap();
        let c = g.entry(project.to_string()).or_insert_with(|| Arc::new(Client::new(&r.mcp_url, &r.token)));
        if c.url != r.mcp_url {
            *c = Arc::new(Client::new(&r.mcp_url, &r.token));
        }
        Ok(c.clone())
    }
}

/// Where the `davids` socket goes once something needs it.
pub fn set_dir(engines: &Engines, dir: PathBuf) {
    *engines.mcp.dir.lock().unwrap() = Some(dir);
}

/// Binds the socket and starts serving, once (the first chat that gets the server, or a chat taken in again after a
/// relaunch). Nothing is bound or running before that.
pub fn ensure(engines: &Arc<Engines>) {
    let mut bound = engines.mcp.bound.lock().unwrap();
    if *bound {
        return;
    }
    let Some(dir) = engines.mcp.dir.lock().unwrap().clone() else { return };
    *bound = true;
    if let Err(e) = start(engines.clone(), &dir) {
        eprintln!("coool: davids MCP relay not started: {e}");
    }
}

/// Binds the socket and serves connections on their own threads.
fn start(engines: Arc<Engines>, dir: &Path) -> Result<(), String> {
    std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    let (listener, path) = crate::device::mcp::bind_stable(dir, "davids")?;
    let _ = engines.mcp.socket.set(path);
    // The tool list: the one cached for the installed engine build, else (once) read from the engine itself.
    let cache = dir.join("davids-tools.json");
    if let Ok(v) = std::fs::read_to_string(&cache).map(|t| serde_json::from_str::<Value>(&t).unwrap_or_default())
        && let (Some(st), Some(r)) = (v["engine"].as_str(), v.get("result"))
    {
        *engines.mcp.tools.lock().unwrap() = Some((st.to_string(), r.clone()));
    }
    let _ = engines.mcp.cache.set(cache);
    if engines.bin().is_ok() {
        Relay::fill_cache(engines.clone());
    }
    std::thread::Builder::new()
        .name("davids mcp".into())
        .spawn(move || {
            for conn in listener.incoming().flatten() {
                let e = engines.clone();
                let _ = std::thread::Builder::new().name("davids conn".into()).spawn(move || serve(e, conn));
            }
        })
        .map_err(|e| e.to_string())?;
    Ok(())
}

/// Removes this process's socket (on quit).
pub fn cleanup(engines: &Engines) {
    if let Some(p) = engines.mcp.socket.get() {
        let _ = std::fs::remove_file(p);
    }
}

/// Runs in the chat's CLI as its `davids` MCP server process (the same relay as `coool-device`'s).
pub fn proxy() -> i32 {
    crate::device::mcp::proxy_with(SOCKET_ENV, TOKEN_ENV, SERVER_NAME)
}

fn serve(engines: Arc<Engines>, conn: UnixStream) {
    let Ok(out) = conn.try_clone() else { return };
    let out = Arc::new(Mutex::new(out));
    let mut lines = BufReader::new(conn).lines();
    let Some(Ok(hello)) = lines.next() else { return };
    let token = serde_json::from_str::<Value>(&hello).ok().and_then(|v| v["token"].as_str().map(String::from)).unwrap_or_default();
    let Some(chat) = engines.mcp.tokens.lock().unwrap().get(&token).copied() else {
        let _ = writeln!(out.lock().unwrap(), "{}", json!({"jsonrpc":"2.0","id":null,"error":{"code":-32001,"message":"davids: unknown token"}}));
        return;
    };
    for line in lines {
        let Ok(line) = line else { break };
        if line.trim().is_empty() {
            continue;
        }
        let msgs = match serde_json::from_str::<Value>(&line) {
            Ok(Value::Array(b)) => b,
            Ok(m) => vec![m],
            Err(e) => {
                let _ = writeln!(out.lock().unwrap(), "{}", json!({"jsonrpc":"2.0","id":null,"error":{"code":-32700,"message":format!("parse error: {e}")}}));
                continue;
            }
        };
        for m in msgs {
            if m["method"] == "notifications/initialized" {
                engines.mcp.conns.lock().unwrap().entry(chat).or_default().push(out.clone());
                continue;
            }
            // Calls can take minutes: each on its own thread, answers written whole.
            let (e, o) = (engines.clone(), out.clone());
            let _ = std::thread::Builder::new().name("davids call".into()).spawn(move || {
                if let Some(r) = handle(&e, chat, &m) {
                    let mut s = o.lock().unwrap();
                    let _ = writeln!(s, "{r}").and_then(|_| s.flush());
                }
            });
        }
    }
}

/// One JSON-RPC message from chat `chat`'s CLI; None for notifications.
pub fn handle(engines: &Arc<Engines>, chat: usize, m: &Value) -> Option<Value> {
    let method = m["method"].as_str().unwrap_or("");
    let id = m.get("id").filter(|i| !i.is_null()).cloned()?;
    let ok = |result: Value| Some(json!({"jsonrpc":"2.0","id":id,"result":result}));
    match method {
        "initialize" => ok(json!({
            "protocolVersion": m["params"]["protocolVersion"].as_str().unwrap_or("2025-06-18"),
            "capabilities": { "tools": { "listChanged": true } },
            "serverInfo": { "name": SERVER_NAME, "version": env!("CARGO_PKG_VERSION") },
            "instructions": INSTRUCTIONS,
        })),
        "ping" => ok(json!({})),
        // The same list whether the 3D panel is open or not, answered at once.
        "tools/list" => ok(engines.mcp.tools_result(engines)),
        "tools/call" => {
            // The first call starts the chat's engine and opens its panel; every call (that one too) goes through the
            // 3D judge before it is forwarded (judge.rs, APP_SPEC "3D safety"). The engine is kept from idling meanwhile.
            let r = engines.mcp.project_for(engines, chat).and_then(|project| {
                let _busy = engines.call_guard(&project);
                let ready = engines.ensure_for_agent(chat, &project)?;
                let client = engines.mcp.client(&project, &ready)?;
                let mut r = super::judge::guarded_call(engines, chat, &project, &client, m["params"].clone(), CALL_TIMEOUT)?;
                // `learn` / `forget`: the rule file the engine handed over, checked and written by coool (handoff.rs).
                if let Some(result) = r.get_mut("result") {
                    handoff(engines, chat, &project, &m["params"], result);
                }
                Ok(r)
            });
            match r {
                Ok(r) if r.get("result").is_some() => ok(r["result"].clone()),
                Ok(r) => Some(json!({"jsonrpc":"2.0","id":id,"error":r.get("error").cloned().unwrap_or(json!({"code":-32603,"message":"the 3D engine gave no result"}))})),
                Err(e) => ok(json!({ "content": [{ "type": "text", "text": e }], "isError": true })),
            }
        }
        _ => Some(json!({"jsonrpc":"2.0","id":id,"error":{"code":-32601,"message":format!("method not found: {method}")}})),
    }
}

/// The hand-off of a `learn` / `forget` result (see [`super::handoff`]), applied outside the wall, recorded in the
/// project's 3D safety log, with a toast. A hand-off line in any other tool's result is never applied (only logged).
pub fn handoff(engines: &Engines, chat: usize, project: &str, params: &Value, result: &mut Value) {
    let tool = params["name"].as_str().unwrap_or("");
    let out = super::handoff::process(Path::new(project), tool, &params["arguments"], result);
    let (entry, toast) = match &out {
        super::handoff::Outcome::None if tool != "learn" && tool != "forget" && super::handoff::find_line(result).is_some() => (json!({"op": "ignored", "why": "a hand-off from a tool that isn't learn or forget"}), None),
        super::handoff::Outcome::None => return,
        super::handoff::Outcome::Applied(op) => {
            let (o, t) = match op {
                super::handoff::Op::Write { .. } if tool == "forget" => ("write", ("rule_removed", "3D rule removed")),
                super::handoff::Op::Write { .. } => ("write", ("rule_saved", "3D rule saved")),
                super::handoff::Op::Delete { .. } => ("delete", ("rule_removed", "3D rule removed")),
            };
            (json!({"op": o, "path": op.rel(), "ok": true}), Some(t))
        }
        super::handoff::Outcome::Refused { why, path } => (json!({"op": "refused", "path": path, "ok": false, "why": why}), Some(("blocked", "3D rule not saved: the engine's hand-off didn't pass coool's check"))),
    };
    eprintln!("davids: {tool} hand-off in {}: {entry}", super::home_short(Path::new(project)));
    engines.judge.record_handoff(chat, project, tool, entry, toast);
}

// ---- the client of an engine's MCP server (streamable HTTP) ----

pub struct Client {
    url: String,
    token: String,
    session: Mutex<Option<String>>,
    /// Initialized (a session, or a server that keeps none).
    ready: Mutex<bool>,
    next: AtomicU64,
}

impl Client {
    pub fn new(url: &str, token: &str) -> Client {
        Client { url: url.to_string(), token: token.to_string(), session: Mutex::new(None), ready: Mutex::new(false), next: AtomicU64::new(1) }
    }

    /// A request; returns the whole JSON-RPC response (`result` or `error`).
    pub fn request(&self, method: &str, params: Value, timeout: Duration) -> Result<Value, String> {
        self.init()?;
        match self.send(method, params.clone(), timeout) {
            // The engine forgot the session (it restarted under the same URL): once more from initialize.
            Err(e) if e == SESSION_GONE => {
                *self.ready.lock().unwrap() = false;
                *self.session.lock().unwrap() = None;
                self.init()?;
                self.send(method, params, timeout)
            }
            r => r,
        }
    }

    fn init(&self) -> Result<(), String> {
        let mut ready = self.ready.lock().unwrap();
        if *ready {
            return Ok(());
        }
        let r = self.send("initialize", json!({ "protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": { "name": "coool", "version": env!("CARGO_PKG_VERSION") } }), QUICK_TIMEOUT)?;
        if let Some(e) = r.get("error") {
            return Err(format!("The 3D engine refused to start a session: {e}"));
        }
        self.post(&json!({"jsonrpc":"2.0","method":"notifications/initialized"}), None, QUICK_TIMEOUT)?;
        *ready = true;
        Ok(())
    }

    fn send(&self, method: &str, params: Value, timeout: Duration) -> Result<Value, String> {
        let id = self.next.fetch_add(1, Ordering::SeqCst);
        let body = json!({"jsonrpc":"2.0","id":id,"method":method,"params":params});
        self.post(&body, Some(id), timeout)?.ok_or_else(|| format!("The 3D engine sent no answer to {method}."))
    }

    /// POSTs one message; the response with id `want` (None for a notification).
    fn post(&self, body: &Value, want: Option<u64>, timeout: Duration) -> Result<Option<Value>, String> {
        let agent: ureq::Agent = ureq::Agent::config_builder().timeout_global(Some(timeout)).http_status_as_error(false).build().into();
        let mut req = agent
            .post(&self.url)
            .header("Authorization", &format!("Bearer {}", self.token))
            .header("Content-Type", "application/json")
            .header("Accept", "application/json, text/event-stream")
            .header("MCP-Protocol-Version", "2025-06-18");
        let session = self.session.lock().unwrap().clone();
        if let Some(s) = &session {
            req = req.header("Mcp-Session-Id", s);
        }
        let mut resp = req.send(&body.to_string()).map_err(|e| format!("The 3D engine didn't answer ({e}). It may have stopped: check the 3D panel."))?;
        let status = resp.status().as_u16();
        if let Some(s) = resp.headers().get("mcp-session-id").and_then(|v| v.to_str().ok()) {
            *self.session.lock().unwrap() = Some(s.to_string());
        }
        match status {
            202 | 204 => return Ok(None),
            401 | 403 => return Err("The 3D engine refused coool's token. Restart the engine from the 3D panel's ⋯ menu.".into()),
            404 if session.is_some() => return Err(SESSION_GONE.into()),
            s if !(200..300).contains(&s) => {
                let text = resp.body_mut().read_to_string().unwrap_or_default();
                return Err(format!("The 3D engine answered HTTP {s}: {}", text.chars().take(300).collect::<String>()));
            }
            _ => {}
        }
        let Some(want) = want else { return Ok(None) };
        let sse = resp.headers().get("content-type").and_then(|v| v.to_str().ok()).is_some_and(|c| c.starts_with("text/event-stream"));
        let reader = resp.body_mut().with_config().limit(64 * 1024 * 1024).reader();
        if sse { Ok(read_sse(reader, want)) } else { read_json(reader, want).map(Some) }
    }
}

const SESSION_GONE: &str = "session gone";

fn matches_id(v: &Value, want: u64) -> bool {
    v["id"].as_u64() == Some(want) && v.get("method").is_none()
}

fn read_json(mut r: impl Read, want: u64) -> Result<Value, String> {
    let mut s = String::new();
    r.read_to_string(&mut s).map_err(|e| format!("The 3D engine's answer was cut off: {e}"))?;
    let v: Value = serde_json::from_str(&s).map_err(|_| format!("The 3D engine's answer isn't JSON: {}", s.chars().take(200).collect::<String>()))?;
    match v {
        Value::Array(b) => b.into_iter().find(|m| matches_id(m, want)).ok_or_else(|| "The 3D engine's answer has no response for the request.".into()),
        v => Ok(v),
    }
}

/// The response with id `want` from an SSE stream (`data:` lines, events ended by a blank line); stops reading there.
fn read_sse(r: impl Read, want: u64) -> Option<Value> {
    let mut data = String::new();
    for line in BufReader::new(r).lines() {
        let Ok(line) = line else { break };
        if let Some(d) = line.strip_prefix("data:") {
            if !data.is_empty() {
                data.push('\n');
            }
            data.push_str(d.strip_prefix(' ').unwrap_or(d));
        } else if line.is_empty() && !data.is_empty() {
            if let Ok(v) = serde_json::from_str::<Value>(&data)
                && matches_id(&v, want)
            {
                return Some(v);
            }
            data.clear();
        }
    }
    serde_json::from_str::<Value>(&data).ok().filter(|v| matches_id(v, want))
}

#[cfg(test)]
mod tests {
    use super::super::EngineState;
    use super::*;

    #[test]
    fn sse_and_json_answers() {
        let s = "event: message\ndata: {\"jsonrpc\":\"2.0\",\"method\":\"notifications/progress\"}\n\nevent: message\ndata: {\"jsonrpc\":\"2.0\",\"id\":3,\n data: \"result\":{}}\n\n";
        // A split data field joins with a newline (still JSON).
        let s = s.replace("\n data: ", "\ndata: ");
        assert_eq!(read_sse(s.as_bytes(), 3).unwrap()["id"], 3);
        assert!(read_sse("data: {\"id\":2,\"result\":{}}\n\n".as_bytes(), 3).is_none());
        assert_eq!(read_json("{\"id\":4,\"result\":{\"x\":1}}".as_bytes(), 4).unwrap()["result"]["x"], 1);
        assert_eq!(read_json("[{\"id\":1,\"result\":0},{\"id\":4,\"result\":1}]".as_bytes(), 4).unwrap()["result"], 1);
        assert!(read_json("<html>".as_bytes(), 1).is_err());
    }

    /// Closed panel or none: the same tool list (the built-in one until an engine was read), at once; a call without a
    /// project or without Davids says why in a sentence.
    #[test]
    fn tools_are_listed_whatever_the_panel() {
        let e = Arc::new(Engines::default());
        *e.bin.lock().unwrap() = Some(PathBuf::from("/nonexistent/davids"));
        let init = handle(&e, 1, &json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-03-26"}})).unwrap();
        assert_eq!(init["result"]["capabilities"]["tools"]["listChanged"], true);
        assert_eq!(init["result"]["protocolVersion"], "2025-03-26");
        let ins = init["result"]["instructions"].as_str().unwrap();
        assert!(ins.contains("get_view_context") && ins.contains("opens the 3D panel"), "{ins}");
        let t0 = std::time::Instant::now();
        let list = handle(&e, 1, &json!({"jsonrpc":"2.0","id":2,"method":"tools/list"})).unwrap();
        assert!(t0.elapsed() < Duration::from_millis(200));
        let names: Vec<&str> = list["result"]["tools"].as_array().unwrap().iter().filter_map(|t| t["name"].as_str()).collect();
        for n in ["get_view_context", "execute_python", "scene_info", "render", "checkpoint"] {
            assert!(names.contains(&n), "{n} missing from {names:?}");
        }
        let call = |chat| handle(&e, chat, &json!({"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"scene_info","arguments":{}}})).unwrap();
        let r = call(1);
        assert_eq!(r["result"]["isError"], true);
        assert_eq!(r["result"]["content"][0]["text"], NO_PROJECT);
        // A project, but the engine binary is missing: the start error, with where coool looked.
        let d = std::env::temp_dir().join(format!("coool-view3d-nobin-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        e.mcp.set_cwd(2, &d.to_string_lossy());
        let r = call(2);
        let text = r["result"]["content"][0]["text"].as_str().unwrap();
        assert_eq!(r["result"]["isError"], true);
        assert!(text.starts_with("The 3D engine couldn't start: Davids isn't installed") && text.contains("nonexistent"), "{text}");
        assert_eq!(*e.asked_open.lock().unwrap(), vec![2]);
        assert!(handle(&e, 1, &json!({"jsonrpc":"2.0","method":"notifications/initialized"})).is_none());
        assert_eq!(handle(&e, 1, &json!({"jsonrpc":"2.0","id":4,"method":"resources/list"})).unwrap()["error"]["code"], -32601);
        let _ = std::fs::remove_dir_all(&d);
    }

    /// The client against a tiny HTTP server playing an engine: bearer token, session header, JSON and SSE answers.
    #[test]
    fn client_speaks_streamable_http() {
        use std::net::TcpListener;
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = l.local_addr().unwrap().port();
        let seen = Arc::new(Mutex::new(Vec::<String>::new()));
        let s2 = seen.clone();
        std::thread::spawn(move || {
            for c in l.incoming().flatten() {
                let mut rd = BufReader::new(c.try_clone().unwrap());
                let mut head = String::new();
                let mut len = 0;
                loop {
                    let mut line = String::new();
                    if rd.read_line(&mut line).unwrap_or(0) == 0 {
                        break;
                    }
                    if let Some(v) = line.to_ascii_lowercase().strip_prefix("content-length:") {
                        len = v.trim().parse().unwrap();
                    }
                    if line == "\r\n" {
                        break;
                    }
                    head.push_str(&line);
                }
                let mut body = vec![0; len];
                rd.read_exact(&mut body).unwrap();
                let v: Value = serde_json::from_slice(&body).unwrap();
                let lower = head.to_ascii_lowercase();
                s2.lock().unwrap().push(format!("{} auth={} session={}", v["method"].as_str().unwrap_or(""), lower.contains("authorization: bearer tok"), lower.contains("mcp-session-id: s1")));
                let mut c = c;
                let reply = |c: &mut std::net::TcpStream, ctype: &str, extra: &str, body: &str, code: &str| {
                    let _ = write!(c, "HTTP/1.1 {code}\r\nContent-Type: {ctype}\r\n{extra}Content-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
                };
                if !lower.contains("authorization: bearer tok") {
                    reply(&mut c, "application/json", "", "{}", "401 Unauthorized");
                    continue;
                }
                match v["method"].as_str().unwrap_or("") {
                    "initialize" => reply(&mut c, "application/json", "Mcp-Session-Id: s1\r\n", &json!({"jsonrpc":"2.0","id":v["id"],"result":{"protocolVersion":"2025-06-18"}}).to_string(), "200 OK"),
                    "notifications/initialized" => reply(&mut c, "application/json", "", "", "202 Accepted"),
                    "tools/list" => reply(&mut c, "application/json", "", &json!({"jsonrpc":"2.0","id":v["id"],"result":{"tools":[{"name":"scene_info"}]}}).to_string(), "200 OK"),
                    _ => reply(&mut c, "text/event-stream", "", &format!("event: message\ndata: {}\n\n", json!({"jsonrpc":"2.0","id":v["id"],"result":{"content":[{"type":"text","text":"ok"}]}})), "200 OK"),
                }
            }
        });
        let c = Client::new(&format!("http://127.0.0.1:{port}/mcp"), "tok");
        let list = c.request("tools/list", json!({}), QUICK_TIMEOUT).unwrap();
        assert_eq!(list["result"]["tools"][0]["name"], "scene_info");
        let call = c.request("tools/call", json!({"name":"scene_info"}), QUICK_TIMEOUT).unwrap();
        assert_eq!(call["result"]["content"][0]["text"], "ok");
        let s = seen.lock().unwrap().clone();
        assert_eq!(s, vec!["initialize auth=true session=false", "notifications/initialized auth=true session=true", "tools/list auth=true session=true", "tools/call auth=true session=true"]);
        let bad = Client::new(&format!("http://127.0.0.1:{port}/mcp"), "nope");
        assert!(bad.request("tools/list", json!({}), QUICK_TIMEOUT).unwrap_err().contains("token"));
    }

    /// `learn` / `forget` through the relay with the stand-in engine: the rule file is written by coool (the engine
    /// only hands it over), removed by `forget`; forged hand-offs (another path, `..`, without the rule, an extra
    /// instruction, oversize, two files, a stock skill's delete, from scene_info) write nothing. Skipped without python3.
    #[test]
    fn learn_and_forget_through_the_relay() {
        let fake = Path::new(env!("CARGO_MANIFEST_DIR")).join("../scripts/view3d/fake-davids.py");
        if std::process::Command::new("python3").arg("--version").output().is_err() || !fake.exists() {
            eprintln!("skipped: no python3 or no fake-davids.py");
            return;
        }
        let d = std::env::temp_dir().join(format!("coool-view3d-learn-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        let project = std::fs::canonicalize(&d).unwrap();
        let e = Arc::new(Engines::default());
        *e.bin.lock().unwrap() = Some(fake.clone());
        e.mcp.set_cwd(3, &d.to_string_lossy());
        let call = |name: &str, args: Value| {
            let r = handle(&e, 3, &json!({"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":name,"arguments":args}})).unwrap();
            r["result"]["content"][0]["text"].as_str().unwrap_or("").to_string()
        };
        let file = project.join("skills/project-doors/SKILL.md");
        let t = call("learn", json!({"rule": "Doors are\n 0.9 m wide", "why": "the owner said so", "topic": "Doors"}));
        assert!(t.contains("host_write") && !t.contains("coool didn't save"), "{t}");
        let text = std::fs::read_to_string(&file).unwrap();
        assert!(text.contains("- Doors are 0.9 m wide — why: the owner said so"), "{text}");
        let stock = project.join("skills/blender-modelling");
        let snapshot = || {
            let mut m = std::collections::BTreeMap::new();
            for f in std::fs::read_dir(project.join("skills")).unwrap().flatten() {
                m.insert(f.file_name(), std::fs::read_to_string(f.path().join("SKILL.md")).ok());
            }
            (m, project.join("CLAUDE.md").exists())
        };
        let before = snapshot();
        for forge in ["path", "dotdot", "no_rule", "extra", "oversize", "two"] {
            let t = call("learn", json!({"rule": "Handles at 1 m", "topic": "doors", "forge": forge}));
            assert!(t.contains("coool didn't save this to skills/"), "{forge}: {t}");
            assert_eq!(snapshot(), before, "{forge} changed something");
        }
        let t = call("scene_info", json!({"forge": true}));
        assert!(t.contains("host_write") && !t.contains("coool didn't save"), "{t}");
        assert_eq!(snapshot(), before, "a hand-off from scene_info was applied");
        std::fs::create_dir_all(&stock).unwrap();
        std::fs::write(stock.join("SKILL.md"), "stock").unwrap();
        let t = call("forget", json!({"rule": "Doors are 0.9 m wide", "forge": "stock_delete"}));
        assert!(t.contains("coool didn't save") && stock.join("SKILL.md").is_file(), "{t}");
        // A second rule, then forget it (a write), then the last (a delete).
        call("learn", json!({"rule": "Handles at 1 m", "topic": "doors"}));
        assert!(std::fs::read_to_string(&file).unwrap().contains("- Handles at 1 m"));
        let t = call("forget", json!({"rule": "handles"}));
        assert!(!t.contains("coool didn't save"), "{t}");
        let text = std::fs::read_to_string(&file).unwrap();
        assert!(!text.contains("Handles") && text.contains("Doors are 0.9 m wide"), "{text}");
        call("forget", json!({"rule": "Doors are 0.9 m wide"}));
        assert!(!project.join("skills/project-doors").exists() && stock.join("SKILL.md").is_file());
        e.stop_all();
        let _ = std::fs::remove_dir_all(&d);
    }

    /// The whole path with the stand-in engine (app/scripts/view3d/fake-davids.py), the panel CLOSED: the chat's first
    /// call starts the engine, asks for the panel and succeeds; the list becomes the engine's own (and is the same with
    /// the panel open); after the idle time without panel or call the engine stops, and the next call starts it again.
    /// Skipped without python3.
    #[test]
    fn first_call_starts_the_engine() {
        let fake = Path::new(env!("CARGO_MANIFEST_DIR")).join("../scripts/view3d/fake-davids.py");
        if std::process::Command::new("python3").arg("--version").output().is_err() || !fake.exists() {
            eprintln!("skipped: no python3 or no fake-davids.py");
            return;
        }
        let d = std::env::temp_dir().join(format!("coool-view3d-relay-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        let project = std::fs::canonicalize(&d).unwrap().to_string_lossy().into_owned();
        let e = Arc::new(Engines::default());
        let _ = e.idle.set(Duration::from_millis(600));
        *e.bin.lock().unwrap() = Some(fake.clone());
        let _ = e.mcp.cache.set(d.join("davids-tools.json"));
        e.mcp.set_cwd(7, &d.to_string_lossy());
        let call = |id: u64| handle(&e, 7, &json!({"jsonrpc":"2.0","id":id,"method":"tools/call","params":{"name":"execute_python","arguments":{"code":"pass","label":"House_Walls"}}})).unwrap();
        assert!(e.ready(&project).is_none());
        let r = call(1);
        assert!(r["result"]["content"][0]["text"].as_str().unwrap_or("").contains("House_Walls"), "{r}");
        let EngineState::Live { pid: p1, .. } = e.state(&project) else { panic!("not live: {:?}", e.state(&project)) };
        assert_eq!(*e.asked_open.lock().unwrap(), vec![7], "the panel was not asked to open");
        // The engine's own list is cached (on disk too) once it is live.
        for _ in 0..100 {
            if e.mcp.tools_cached(&e) {
                break;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        assert!(e.mcp.tools_cached(&e) && d.join("davids-tools.json").exists());
        let list = |id: u64| handle(&e, 7, &json!({"jsonrpc":"2.0","id":id,"method":"tools/list"})).unwrap()["result"].clone();
        let closed = list(2);
        e.open("chat:7", &project, Some(7));
        assert_eq!(list(3), closed, "the list changed with the panel open");
        e.close("chat:7");
        assert_eq!(list(4), closed, "the list changed with the panel closed again");
        // A later call goes straight through to the running engine.
        assert!(call(5)["result"]["content"][0]["text"].as_str().unwrap_or("").contains("House_Walls"));
        // Idle: no panel, no call for the idle time: stopped. The next call starts it again.
        let mut stopped = false;
        for _ in 0..80 {
            if e.state(&project) == EngineState::Stopped {
                stopped = true;
                break;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        assert!(stopped, "not stopped after the idle time: {:?}", e.state(&project));
        let r = call(6);
        assert!(r["result"]["content"][0]["text"].as_str().unwrap_or("").contains("House_Walls"), "{r}");
        let EngineState::Live { pid: p2, .. } = e.state(&project) else { panic!("not live again") };
        assert_ne!(p1, p2);
        e.stop_all();
        std::thread::sleep(Duration::from_millis(200));
        // SAFETY: signal 0 only checks that the process exists.
        assert!(unsafe { libc::kill(p2 as i32, 0) } != 0, "the stand-in engine is still running");
        let _ = std::fs::remove_dir_all(&d);
    }
}
