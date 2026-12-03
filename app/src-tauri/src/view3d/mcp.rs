//! `davids`: the MCP server a chat's agent drives its 3D panel with (APP_SPEC "3D panel (Davids View)").
//!
//! Transport (as `coool-device`, device/mcp.rs): each chat coool starts, while Davids is installed, gets a stdio MCP
//! server whose command is coool's own executable with `--coool-davids-mcp`; it relays to a Unix socket of the app
//! (mode 0600) after sending the chat's random per-launch token. The app answers `initialize` itself and forwards
//! `tools/list` and `tools/call` to the engine of the chat's project (streamable HTTP at the engine's `mcp_url`, with
//! `Authorization: Bearer <token>`; the token never leaves coool).
//!
//! The tools exist only while the chat's 3D panel is open and its engine is live: otherwise `tools/list` is empty and
//! a call gets an error saying what to do. The server announces `tools.listChanged` and sends
//! `notifications/tools/list_changed` to the chat's CLI whenever that flips, so the agent gets the tools when the
//! panel opens, without a restart (a CLI that ignores the notification sees them after Restart).

use super::Engines;
use serde_json::{Value, json};
use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

pub const SERVER_NAME: &str = "davids";
pub const PROXY_FLAG: &str = "--coool-davids-mcp";
const SOCKET_ENV: &str = "COOOL_DAVIDS_SOCKET";
const TOKEN_ENV: &str = "COOOL_DAVIDS_TOKEN";
/// A tool call may render or bake for a while.
const CALL_TIMEOUT: Duration = Duration::from_secs(900);
const QUICK_TIMEOUT: Duration = Duration::from_secs(20);

pub const INSTRUCTIONS: &str = "Davids View: the 3D panel beside this chat shows Blender's viewport of this project, live; the person watches it and selects or pins things there. Change the scene with these tools. `get_view_context` returns what \"this\" and \"here\" mean (their selection and pins, in world metres). A change is done only once you have seen it in the viewport.";

/// What a call gets while the chat's 3D panel is closed.
pub const CLOSED: &str = "The 3D panel isn't open in this chat, so the davids tools are off. Ask the person to open it (the cube button in the chat's header); the tools come back once its engine is live.";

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
}

impl Relay {
    /// The MCP server entry for a chat coool is starting: only while Davids is installed and the socket is up.
    pub fn server_for(&self, engines: &Arc<Engines>, chat: usize) -> Option<coool_core::chat::McpServer> {
        super::engine_bin().ok()?;
        ensure(engines);
        let socket = self.socket.get()?;
        let exe = std::env::current_exe().ok()?;
        let token = crate::device::mcp::random_token();
        self.tokens.lock().unwrap().insert(token.clone(), chat);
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
    pub fn adopt(&self, chat: usize, mcp: &[coool_core::chat::McpServer]) {
        if let Some(t) = mcp.iter().find(|m| m.name == SERVER_NAME).and_then(|m| m.env.iter().find(|(k, _)| k == TOKEN_ENV)).map(|(_, v)| v.clone()) {
            self.tokens.lock().unwrap().insert(t, chat);
        }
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

    fn client(&self, engines: &Engines, chat: usize) -> Result<Arc<Client>, String> {
        let project = engines.project_of_chat(chat).ok_or(CLOSED)?;
        let Some(r) = engines.ready(&project) else {
            return Err(match engines.state(&project) {
                super::EngineState::Starting => "The 3D engine is still starting (Blender takes a few seconds). Try again in a moment.".into(),
                super::EngineState::Error { message, .. } => format!("The 3D engine isn't running: {message} The person can restart it from the 3D panel's ⋯ menu."),
                _ => "The 3D engine is stopped. Ask the person to start it from the 3D panel (Try again, or ⋯ > Restart engine).".into(),
            });
        };
        // The token only goes to the engine's own loopback address, whatever the ready line said.
        if super::webview::engine_url(&r.mcp_url).is_none() {
            return Err("The 3D engine gave an MCP address that isn't on this Mac (http on 127.0.0.1), so coool didn't use it. Restart the engine from the 3D panel's ⋯ menu.".into());
        }
        let mut g = self.clients.lock().unwrap();
        let c = g.entry(project).or_insert_with(|| Arc::new(Client::new(&r.mcp_url, &r.token)));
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
pub fn handle(engines: &Engines, chat: usize, m: &Value) -> Option<Value> {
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
        "tools/list" => {
            let tools = engines.mcp.client(engines, chat).and_then(|c| c.request("tools/list", m["params"].clone(), QUICK_TIMEOUT));
            match tools {
                Ok(r) if r.get("result").is_some() => ok(r["result"].clone()),
                _ => ok(json!({ "tools": [] })),
            }
        }
        "tools/call" => {
            // Every call goes through the 3D judge first (judge.rs, APP_SPEC "3D safety").
            let r = engines.mcp.client(engines, chat).and_then(|c| super::judge::guarded_call(engines, chat, &c, m["params"].clone(), CALL_TIMEOUT));
            match r {
                Ok(r) if r.get("result").is_some() => ok(r["result"].clone()),
                Ok(r) => Some(json!({"jsonrpc":"2.0","id":id,"error":r.get("error").cloned().unwrap_or(json!({"code":-32603,"message":"the 3D engine gave no result"}))})),
                Err(e) => ok(json!({ "content": [{ "type": "text", "text": e }], "isError": true })),
            }
        }
        _ => Some(json!({"jsonrpc":"2.0","id":id,"error":{"code":-32601,"message":format!("method not found: {method}")}})),
    }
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

    /// Closed panel: an empty tool list, calls say what to do; initialize announces list changes.
    #[test]
    fn closed_panel_has_no_tools() {
        let e = Engines::default();
        let init = handle(&e, 1, &json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-03-26"}})).unwrap();
        assert_eq!(init["result"]["capabilities"]["tools"]["listChanged"], true);
        assert_eq!(init["result"]["protocolVersion"], "2025-03-26");
        assert!(init["result"]["instructions"].as_str().unwrap().contains("get_view_context"));
        let list = handle(&e, 1, &json!({"jsonrpc":"2.0","id":2,"method":"tools/list"})).unwrap();
        assert_eq!(list["result"]["tools"], json!([]));
        let call = handle(&e, 1, &json!({"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"scene_info","arguments":{}}})).unwrap();
        assert_eq!(call["result"]["isError"], true);
        assert_eq!(call["result"]["content"][0]["text"], CLOSED);
        assert!(handle(&e, 1, &json!({"jsonrpc":"2.0","method":"notifications/initialized"})).is_none());
        assert_eq!(handle(&e, 1, &json!({"jsonrpc":"2.0","id":4,"method":"resources/list"})).unwrap()["error"]["code"], -32601);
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

    /// The whole path with the stand-in engine (app/scripts/view3d/fake-davids.py): the panel opens for a chat, the
    /// chat's CLI is told its tools changed, lists the engine's tools through the relay and calls one; the panel
    /// closes, the tools go. Skipped without python3.
    #[test]
    fn relay_to_the_stand_in_engine() {
        let fake = Path::new(env!("CARGO_MANIFEST_DIR")).join("../scripts/view3d/fake-davids.py");
        if std::process::Command::new("python3").arg("--version").output().is_err() || !fake.exists() {
            eprintln!("skipped: no python3 or no fake-davids.py");
            return;
        }
        let d = std::env::temp_dir().join(format!("coool-view3d-relay-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        let project = d.to_string_lossy().into_owned();
        let e = Arc::new(Engines::default());
        *e.bin.lock().unwrap() = Some(fake);
        let (cli, ours) = UnixStream::pair().unwrap();
        e.mcp.conns.lock().unwrap().entry(7).or_default().push(Arc::new(Mutex::new(ours)));
        e.open("chat:7", &project, Some(7));
        let mut live = false;
        for _ in 0..200 {
            if e.ready(&project).is_some() {
                live = true;
                break;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        assert!(live, "not live: {:?}", e.state(&project));
        // Told twice (opened, then live): each a list_changed notification.
        cli.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
        let mut rd = BufReader::new(cli.try_clone().unwrap());
        let mut line = String::new();
        rd.read_line(&mut line).unwrap();
        assert!(line.contains("notifications/tools/list_changed"), "{line}");
        let list = handle(&e, 7, &json!({"jsonrpc":"2.0","id":1,"method":"tools/list"})).unwrap();
        let names: Vec<&str> = list["result"]["tools"].as_array().unwrap().iter().filter_map(|t| t["name"].as_str()).collect();
        assert!(names.contains(&"get_view_context") && names.contains(&"scene_info"), "{names:?}");
        let call = handle(&e, 7, &json!({"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"execute_python","arguments":{"code":"pass","label":"House_Walls"}}})).unwrap();
        assert!(call["result"]["content"][0]["text"].as_str().unwrap_or("").contains("House_Walls"), "{call}");
        // Another chat of the project without the panel: no tools.
        assert_eq!(handle(&e, 8, &json!({"jsonrpc":"2.0","id":3,"method":"tools/list"})).unwrap()["result"]["tools"], json!([]));
        e.close("chat:7");
        assert_eq!(handle(&e, 7, &json!({"jsonrpc":"2.0","id":4,"method":"tools/list"})).unwrap()["result"]["tools"], json!([]));
        let super::super::EngineState::Live { pid, .. } = e.state(&project) else { panic!("not live") };
        e.stop_all();
        std::thread::sleep(Duration::from_millis(200));
        // SAFETY: signal 0 only checks that the process exists.
        assert!(unsafe { libc::kill(pid as i32, 0) } != 0, "the stand-in engine is still running");
        let _ = std::fs::remove_dir_all(&d);
    }
}
