//! The 3D panel (APP_SPEC "3D panel (Davids View)"): Blender running hidden as the engine of a chat's project, its
//! real viewport streamed into a native page in the right panel, and its tools handed to the chat's agent.
//!
//! - [`Engines`] here: one `davids view` per project folder, shared by every chat of that project whose 3D panel is
//!   open, supervised (states `starting` / `live` / `stopped` / `error`, sent to the app as `view3d-state`), stopped
//!   [`IDLE`] after the last panel of its project closed, and on quit. Never orphaned: it runs in a process group of
//!   its own with its stdin held by coool (`--exit-on-stdin-close`: if coool dies the pipe closes and the engine ends),
//!   and [`Proc`]'s drop closes stdin, then SIGTERMs and finally SIGKILLs the group.
//! - [`webview`]: the page (`url?embed=1&theme=…`) in a native child webview without browser chrome; its
//!   `selection` / `pins` / `stats` messages are read for the composer's chips.
//! - [`mcp`]: the `davids` MCP server each chat gets (a stdio relay like `coool-device`'s) while Davids is installed:
//!   it always lists the engine's tools (cached per engine build), and the first call starts the chat's engine and
//!   opens its 3D panel by itself ([`Engines::ensure_for_agent`]), then forwards to the engine's own MCP server
//!   (streamable HTTP, bearer token).
//!
//! Nothing runs while no 3D panel is open and no agent called a 3D tool: no engine, no poll, no thread beyond the
//! relay's idle socket (and, once per engine build, a short engine run that lists its tools).

pub mod mcp;
pub mod webview;

use serde::Serialize;
use serde_json::Value;
use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};
use tauri::{AppHandle, Emitter, Manager, State};

/// Where the engine is installed (under the home folder).
pub const BIN_HOME: &str = ".davids/bin/davids";
/// Overrides [`BIN_HOME`] (the self-test's stand-in engine, a development build of Davids).
pub const BIN_ENV: &str = "COOOL_DAVIDS_BIN";
/// An engine with no open panel left stops after this long.
pub const IDLE: Duration = Duration::from_secs(5 * 60);
/// How long the engine may take to say it is ready (Blender's first start on a cold disk is slow).
const START_TIMEOUT: Duration = Duration::from_secs(120);
/// stderr lines kept for an error's details.
const TAIL: usize = 20;

/// An engine's state, as the panel shows it. The token never leaves Rust.
#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum EngineState {
    Starting,
    Live { url: String, version: String, pid: u32, blender_pid: Option<u32> },
    Stopped,
    /// `code`: `not_installed`, `too_old`, `blender_missing`, `crashed`, `start_failed`, `timeout`, or one the engine sent.
    Error { code: String, message: String, detail: Option<String> },
}

/// What the engine printed when it was ready (its contract).
#[derive(Clone, Debug, PartialEq)]
pub struct Ready {
    pub url: String,
    pub mcp_url: String,
    pub token: String,
    pub pid: u32,
    pub blender_pid: Option<u32>,
    pub version: String,
}

/// The engine's one stdout line: ready, or an error before ready.
pub fn parse_line(line: &str) -> Result<Ready, (String, String)> {
    let v: Value = serde_json::from_str(line.trim()).map_err(|_| ("start_failed".to_string(), format!("The engine printed something coool doesn't understand: {}", line.trim().chars().take(200).collect::<String>())))?;
    if let Some(e) = v["error"].as_str() {
        return Err((v["code"].as_str().unwrap_or("start_failed").to_string(), e.to_string()));
    }
    let s = |k: &str| v[k].as_str().map(str::to_string);
    match (s("url"), s("mcp_url"), s("token")) {
        (Some(url), Some(mcp_url), Some(token)) => Ok(Ready {
            url,
            mcp_url,
            token,
            pid: v["pid"].as_u64().unwrap_or(0) as u32,
            blender_pid: v["blender_pid"].as_u64().map(|p| p as u32),
            version: s("version").unwrap_or_default(),
        }),
        _ => Err(("start_failed".into(), "The engine said it was ready but gave no url, mcp_url or token.".into())),
    }
}

/// The error for an engine that ended before it was ready, from its exit and the end of its stderr.
pub fn early_exit(status: Option<i32>, stderr: &str) -> (String, String) {
    if stderr.contains("unrecognized subcommand") && stderr.contains("view") {
        return ("too_old".into(), "This Davids is too old for the 3D panel (it has no `davids view`). Update Davids, then try again.".into());
    }
    match status {
        Some(c) => ("start_failed".into(), format!("The engine stopped while starting (exit status {c}).")),
        None => ("start_failed".into(), "The engine was stopped while starting.".into()),
    }
}

/// The engine's executable: [`BIN_ENV`], else `~/.davids/bin/davids`. Err: the path looked at.
pub fn engine_bin() -> Result<PathBuf, PathBuf> {
    let p = match std::env::var_os(BIN_ENV).filter(|v| !v.is_empty()) {
        Some(v) => PathBuf::from(v),
        None => dirs::home_dir().unwrap_or_default().join(BIN_HOME),
    };
    if is_executable(&p) { Ok(p) } else { Err(p) }
}

fn is_executable(p: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    std::fs::metadata(p).is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
}

/// `~/…` for a path under the home folder.
pub fn home_short(p: &Path) -> String {
    match dirs::home_dir().and_then(|h| p.strip_prefix(&h).ok().map(Path::to_path_buf)) {
        Some(r) => format!("~/{}", r.display()),
        None => p.display().to_string(),
    }
}

/// A running engine process. Dropping it stops it (and its Blender): stdin closed, SIGTERM to its process group,
/// SIGKILL after a grace period.
pub struct Proc {
    child: Child,
    stdin: Option<ChildStdin>,
    stopped: bool,
}

impl Proc {
    pub fn spawn(bin: &Path, project: &str) -> std::io::Result<(Proc, std::process::ChildStdout, std::process::ChildStderr)> {
        use std::os::unix::process::CommandExt;
        let mut c = Command::new(bin);
        c.args(["view", "--project", project, "--json", "--exit-on-stdin-close"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .current_dir(project)
            // Its own group: stopping it reaches Blender too, even if the engine can't pass it on.
            .process_group(0);
        let mut child = c.spawn()?;
        let stdin = child.stdin.take();
        let out = child.stdout.take().expect("piped stdout");
        let err = child.stderr.take().expect("piped stderr");
        Ok((Proc { child, stdin, stopped: false }, out, err))
    }

    /// Exited on its own? (its status code; None for a signal)
    pub fn exited(&mut self) -> Option<Option<i32>> {
        self.child.try_wait().ok().flatten().map(|s| s.code())
    }

    pub fn stop(&mut self) {
        if self.stopped {
            return;
        }
        self.stopped = true;
        drop(self.stdin.take());
        let pg = -(self.child.id() as i32);
        // SAFETY: signals to the engine's own process group (it was started as its leader).
        unsafe { libc::kill(pg, libc::SIGTERM) };
        let until = Instant::now() + Duration::from_secs(3);
        while Instant::now() < until {
            if self.child.try_wait().ok().flatten().is_some() {
                // The group may outlive its leader for a moment (Blender saving): make sure it goes.
                unsafe { libc::kill(pg, libc::SIGKILL) };
                return;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        unsafe { libc::kill(pg, libc::SIGKILL) };
        let _ = self.child.wait();
    }
}

impl Drop for Proc {
    fn drop(&mut self) {
        self.stop();
    }
}

struct Engine {
    /// Bumped on every start, so a supervisor of an older run changes nothing.
    run: u64,
    state: EngineState,
    proc: Option<Arc<Mutex<Proc>>>,
    ready: Option<Ready>,
    /// Since when no panel holds it.
    idle_since: Option<Instant>,
    /// The agent's last davids tool call (the engine also stays [`IDLE`] after it).
    last_call: Option<Instant>,
}

/// One open 3D panel: its project and the chat whose agent gets the tools (none for a session outside coool).
#[derive(Clone, Debug)]
struct Holder {
    project: String,
    chat: Option<usize>,
}

#[derive(Default)]
pub struct Engines {
    app: OnceLock<AppHandle>,
    engines: Mutex<HashMap<String, Engine>>,
    /// Panel key -> what it holds.
    holders: Mutex<HashMap<String, Holder>>,
    next_run: std::sync::atomic::AtomicU64,
    idle: OnceLock<Duration>,
    reaper: OnceLock<()>,
    /// The `davids` relay for chats (see [`mcp`]).
    pub mcp: mcp::Relay,
    /// Tests: this executable instead of [`engine_bin`]'s.
    bin: Mutex<Option<PathBuf>>,
    /// Chats whose panel an agent's call asked to open (the self-test and tests read it).
    pub asked_open: Mutex<Vec<usize>>,
}

#[derive(Serialize, Clone)]
pub struct StateEvent {
    project: String,
    #[serde(flatten)]
    state: EngineState,
}

impl Engines {
    pub fn init(&self, app: &AppHandle, idle: Option<Duration>) {
        let _ = self.app.set(app.clone());
        let _ = self.idle.set(idle.unwrap_or(IDLE));
    }

    pub(crate) fn bin(&self) -> Result<PathBuf, PathBuf> {
        match self.bin.lock().unwrap().clone() {
            Some(p) if is_executable(&p) => Ok(p),
            Some(p) => Err(p),
            None => engine_bin(),
        }
    }

    fn idle(&self) -> Duration {
        self.idle.get().copied().unwrap_or(IDLE)
    }

    /// Ask the window to open `chat`'s 3D panel (the agent called a davids tool while it was closed).
    fn ask_open(&self, chat: usize, project: &str) {
        self.asked_open.lock().unwrap().push(chat);
        if let Some(app) = self.app.get() {
            let _ = app.emit_to("main", "view3d-open", serde_json::json!({ "chat": chat, "project": project }));
        }
    }

    /// The agent of `chat` calls a davids tool: its project's engine runs (started now if it doesn't, with the chat's
    /// 3D panel opened by itself, as if the person clicked the cube) and is live when this returns. Err: a sentence
    /// for the agent.
    pub fn ensure_for_agent(self: &Arc<Self>, chat: usize, project: &str) -> Result<Ready, String> {
        self.start_reaper();
        if let Some(e) = self.engines.lock().unwrap().get_mut(project) {
            e.last_call = Some(Instant::now());
        }
        if self.project_of_chat(chat).is_none() {
            self.ask_open(chat, project);
        }
        if let Some(r) = self.ready(project) {
            return Ok(r);
        }
        if !matches!(self.state(project), EngineState::Starting) {
            self.start(project);
        }
        if let Some(e) = self.engines.lock().unwrap().get_mut(project) {
            e.last_call = Some(Instant::now());
        }
        let wait = std::env::var("COOOL_VIEW3D_START_MS").ok().and_then(|v| v.parse().ok()).map(Duration::from_millis).unwrap_or(START_TIMEOUT) + Duration::from_secs(5);
        let until = Instant::now() + wait;
        loop {
            match self.state(project) {
                EngineState::Live { .. } => {
                    if let Some(r) = self.ready(project) {
                        return Ok(r);
                    }
                }
                EngineState::Error { message, detail, .. } => {
                    let hint = detail.filter(|d| d.contains("looked for")).map(|d| format!(" {d}")).unwrap_or_default();
                    return Err(format!("The 3D engine couldn't start: {message}{hint} Tell the person; they can retry from the 3D panel (Try again)."));
                }
                EngineState::Stopped => return Err("The 3D engine was stopped while starting (the person pressed Stop engine). Ask before starting it again.".into()),
                EngineState::Starting => {}
            }
            if Instant::now() > until {
                return Err(format!("The 3D engine didn't start within {} s. Tell the person; the 3D panel shows what it is doing.", wait.as_secs()));
            }
            std::thread::sleep(Duration::from_millis(100));
        }
    }

    /// A davids tool call ended: the idle clock starts again from now.
    pub fn agent_called(&self, project: &str) {
        if let Some(e) = self.engines.lock().unwrap().get_mut(project) {
            e.last_call = Some(Instant::now());
        }
    }

    fn emit(&self, project: &str, state: &EngineState) {
        if let Some(app) = self.app.get() {
            let _ = app.emit_to("main", "view3d-state", StateEvent { project: project.to_string(), state: state.clone() });
        }
    }

    pub fn state(&self, project: &str) -> EngineState {
        self.engines.lock().unwrap().get(project).map(|e| e.state.clone()).unwrap_or(EngineState::Stopped)
    }

    /// The engine's MCP endpoint, while it is live.
    pub fn ready(&self, project: &str) -> Option<Ready> {
        let g = self.engines.lock().unwrap();
        let e = g.get(project)?;
        matches!(e.state, EngineState::Live { .. }).then(|| e.ready.clone()).flatten()
    }

    /// The project whose 3D panel chat `chat` has open (None: closed).
    pub fn project_of_chat(&self, chat: usize) -> Option<String> {
        self.holders.lock().unwrap().values().find(|h| h.chat == Some(chat)).map(|h| h.project.clone())
    }

    fn chats_of(&self, project: &str) -> Vec<usize> {
        self.holders.lock().unwrap().values().filter(|h| h.project == project).filter_map(|h| h.chat).collect()
    }

    fn set_state(self: &Arc<Self>, project: &str, run: u64, state: EngineState, ready: Option<Ready>) {
        {
            let mut g = self.engines.lock().unwrap();
            let Some(e) = g.get_mut(project) else { return };
            if e.run != run {
                return;
            }
            e.state = state.clone();
            if matches!(state, EngineState::Live { .. }) {
                e.ready = ready;
            } else {
                e.ready = None;
            }
            if !matches!(state, EngineState::Starting | EngineState::Live { .. }) {
                e.proc = None;
            }
        }
        self.emit(project, &state);
        // The chats of this project see their tools come or go.
        self.mcp.changed(&self.chats_of(project));
    }

    /// Panel `key` shows the engine of `project` (for `chat`'s agent): starts it unless it runs.
    pub fn open(self: &Arc<Self>, key: &str, project: &str, chat: Option<usize>) -> EngineState {
        self.start_reaper();
        let before = self.holders.lock().unwrap().insert(key.to_string(), Holder { project: project.to_string(), chat });
        if let Some(e) = self.engines.lock().unwrap().get_mut(project) {
            e.idle_since = None;
        }
        // A panel that moved to another project lets the old one go idle.
        if let Some(b) = &before
            && b.project != project
        {
            self.release(&b.project);
        }
        let st = self.state(project);
        let st = match st {
            EngineState::Starting | EngineState::Live { .. } => st,
            // Stopped, or an error the person opened the panel again on: (re)start.
            _ => self.start(project),
        };
        let mut chats: Vec<usize> = chat.into_iter().collect();
        chats.extend(before.and_then(|b| b.chat).filter(|c| Some(*c) != chat));
        self.mcp.changed(&chats);
        st
    }

    /// Panel `key` closed (or the pane went): the engine stops [`IDLE`] after its project's last panel.
    pub fn close(&self, key: &str) {
        let Some(h) = self.holders.lock().unwrap().remove(key) else { return };
        self.release(&h.project);
        if let Some(c) = h.chat {
            self.mcp.changed(&[c]);
        }
    }

    fn release(&self, project: &str) {
        let held = self.holders.lock().unwrap().values().any(|h| h.project == project);
        if !held && let Some(e) = self.engines.lock().unwrap().get_mut(project) {
            e.idle_since = Some(Instant::now());
        }
    }

    /// Starts (or restarts) the engine of `project`.
    pub fn start(self: &Arc<Self>, project: &str) -> EngineState {
        let run = self.next_run.fetch_add(1, std::sync::atomic::Ordering::SeqCst) + 1;
        // An engine still running is stopped first (Restart).
        let old = {
            let mut g = self.engines.lock().unwrap();
            let held = self.holders.lock().unwrap().values().any(|h| h.project == project);
            let e = g.entry(project.to_string()).or_insert(Engine { run, state: EngineState::Stopped, proc: None, ready: None, idle_since: None, last_call: None });
            e.run = run;
            e.state = EngineState::Starting;
            e.ready = None;
            e.idle_since = (!held).then(Instant::now);
            e.proc.take()
        };
        if let Some(p) = old {
            p.lock().unwrap().stop();
        }
        self.emit(project, &EngineState::Starting);
        let bin = match self.bin() {
            Ok(b) => b,
            Err(looked) => {
                let st = EngineState::Error {
                    code: "not_installed".into(),
                    message: "Davids isn't installed on this Mac.".into(),
                    detail: Some(format!("coool looked for the engine at {}. Install Davids (its installer puts the engine there), then click Try again.", home_short(&looked))),
                };
                self.set_state(project, run, st.clone(), None);
                return st;
            }
        };
        if !Path::new(project).is_dir() {
            let st = EngineState::Error { code: "project_missing".into(), message: format!("The project folder {} isn't there.", home_short(Path::new(project))), detail: None };
            self.set_state(project, run, st.clone(), None);
            return st;
        }
        let (proc, out, err) = match Proc::spawn(&bin, project) {
            Ok(x) => x,
            Err(e) => {
                let st = EngineState::Error { code: "start_failed".into(), message: format!("coool couldn't run {}: {e}", home_short(&bin)), detail: None };
                self.set_state(project, run, st.clone(), None);
                return st;
            }
        };
        let proc = Arc::new(Mutex::new(proc));
        if let Some(e) = self.engines.lock().unwrap().get_mut(project) {
            e.proc = Some(proc.clone());
        }
        let tail = Arc::new(Mutex::new(std::collections::VecDeque::<String>::new()));
        {
            let tail = tail.clone();
            let _ = std::thread::Builder::new().name("view3d stderr".into()).spawn(move || {
                for l in BufReader::new(err).lines().map_while(Result::ok) {
                    let mut t = tail.lock().unwrap();
                    if t.len() == TAIL {
                        t.pop_front();
                    }
                    t.push_back(l);
                }
            });
        }
        let me = self.clone();
        let project = project.to_string();
        let _ = std::thread::Builder::new().name("view3d engine".into()).spawn(move || me.supervise(&project, run, proc, out, tail));
        EngineState::Starting
    }

    /// Waits for the ready line (or an error, or the timeout), then watches the process until it ends.
    fn supervise(self: Arc<Self>, project: &str, run: u64, proc: Arc<Mutex<Proc>>, out: std::process::ChildStdout, tail: Arc<Mutex<std::collections::VecDeque<String>>>) {
        let (tx, rx) = std::sync::mpsc::channel();
        let _ = std::thread::Builder::new().name("view3d stdout".into()).spawn(move || {
            let mut rd = BufReader::new(out);
            let mut line = String::new();
            let first = match rd.read_line(&mut line) {
                Ok(n) if n > 0 => Some(line.clone()),
                _ => None,
            };
            let _ = tx.send(first);
            // Keep draining, so the engine never blocks on a full pipe.
            let mut sink = Vec::new();
            let _ = rd.read_to_end(&mut sink);
        });
        let stderr_text = |t: &Arc<Mutex<std::collections::VecDeque<String>>>| t.lock().unwrap().iter().cloned().collect::<Vec<_>>().join("\n");
        let timeout = std::env::var("COOOL_VIEW3D_START_MS").ok().and_then(|v| v.parse().ok()).map(Duration::from_millis).unwrap_or(START_TIMEOUT);
        let first = rx.recv_timeout(timeout);
        let current = || self.engines.lock().unwrap().get(project).is_some_and(|e| e.run == run);
        if !current() {
            return;
        }
        let ready = match first {
            Ok(Some(line)) => match parse_line(&line) {
                Ok(r) => r,
                Err((code, message)) => {
                    proc.lock().unwrap().stop();
                    let detail = Some(stderr_text(&tail)).filter(|s| !s.is_empty());
                    return self.set_state(project, run, EngineState::Error { code, message, detail }, None);
                }
            },
            Ok(None) => {
                // Ended before ready: give stderr a moment to arrive in full.
                std::thread::sleep(Duration::from_millis(150));
                let status = (0..20).find_map(|_| proc.lock().unwrap().exited().or_else(|| {
                    std::thread::sleep(Duration::from_millis(50));
                    None
                }));
                let text = stderr_text(&tail);
                let (code, message) = early_exit(status.flatten(), &text);
                proc.lock().unwrap().stop();
                return self.set_state(project, run, EngineState::Error { code, message, detail: Some(text).filter(|s| !s.is_empty()) }, None);
            }
            Err(_) => {
                proc.lock().unwrap().stop();
                let message = format!("The engine didn't start within {} s.", timeout.as_secs());
                return self.set_state(project, run, EngineState::Error { code: "timeout".into(), message, detail: Some(stderr_text(&tail)).filter(|s| !s.is_empty()) }, None);
            }
        };
        let st = EngineState::Live { url: ready.url.clone(), version: ready.version.clone(), pid: ready.pid, blender_pid: ready.blender_pid };
        self.mcp.engine_started(project);
        // The tool list every chat gets is this engine's own (kept on disk per engine build).
        if let Ok(bin) = self.bin() {
            let (me, r) = (self.clone(), ready.clone());
            let _ = std::thread::Builder::new().name("view3d tools".into()).spawn(move || me.mcp.refresh_tools(&bin, &r, &me));
        }
        self.set_state(project, run, st, Some(ready));
        loop {
            std::thread::sleep(Duration::from_millis(500));
            if !current() {
                return;
            }
            let ended = proc.lock().unwrap().exited();
            if let Some(code) = ended {
                std::thread::sleep(Duration::from_millis(100));
                let message = match code {
                    Some(c) => format!("The 3D engine stopped unexpectedly (exit status {c})."),
                    None => "The 3D engine stopped unexpectedly (it was killed).".into(),
                };
                proc.lock().unwrap().stop();
                return self.set_state(project, run, EngineState::Error { code: "crashed".into(), message, detail: Some(stderr_text(&tail)).filter(|s| !s.is_empty()) }, None);
            }
        }
    }

    /// Stops the engine of `project` now (the panel's "Stop engine").
    pub fn stop(self: &Arc<Self>, project: &str) {
        // A new run: the supervisor of the one stopped here must not take its end for a crash.
        let run = self.next_run.fetch_add(1, std::sync::atomic::Ordering::SeqCst) + 1;
        let p = {
            let mut g = self.engines.lock().unwrap();
            let Some(e) = g.get_mut(project) else { return };
            e.run = run;
            e.proc.take()
        };
        if let Some(p) = p {
            p.lock().unwrap().stop();
        }
        self.set_state(project, run, EngineState::Stopped, None);
    }

    /// Every engine stops (the app quits).
    pub fn stop_all(&self) {
        let procs: Vec<Arc<Mutex<Proc>>> = self.engines.lock().unwrap().values_mut().filter_map(|e| e.proc.take()).collect();
        for p in procs {
            p.lock().unwrap().stop();
        }
    }

    /// Engines whose project has had no open panel and no agent call for [`IDLE`] stop.
    fn reap(self: &Arc<Self>) {
        let idle = self.idle();
        let due: Vec<String> = self
            .engines
            .lock()
            .unwrap()
            .iter()
            .filter(|(_, e)| e.proc.is_some() && e.idle_since.is_some_and(|t| t.elapsed() >= idle) && e.last_call.is_none_or(|t| t.elapsed() >= idle))
            .map(|(k, _)| k.clone())
            .collect();
        for p in due {
            self.stop(&p);
        }
    }

    fn start_reaper(self: &Arc<Self>) {
        let me = Arc::downgrade(self);
        self.reaper.get_or_init(|| {
            let _ = std::thread::Builder::new().name("view3d idle".into()).spawn(move || {
                loop {
                    let Some(e) = me.upgrade() else { return };
                    let tick = (e.idle() / 4).clamp(Duration::from_millis(200), Duration::from_secs(15));
                    e.reap();
                    drop(e);
                    std::thread::sleep(tick);
                }
            });
        });
    }

    /// The self-test's stand-in engines: this executable instead of the installed one (None: the installed one).
    pub fn set_bin(&self, p: Option<PathBuf>) {
        *self.bin.lock().unwrap() = p;
    }

    /// All chats with a `davids` server (their CLIs are told when the cached tool list changes).
    pub fn all_chats(&self) -> Vec<usize> {
        self.mcp.chats()
    }

    /// Projects with an engine process, for the self-test.
    pub fn running(&self) -> Vec<String> {
        self.engines.lock().unwrap().iter().filter(|(_, e)| e.proc.is_some()).map(|(k, _)| k.clone()).collect()
    }
}

/// The folder the panel is for: the chat's own, with symlinks resolved (one engine per real folder).
pub fn project_key(project: &str) -> Result<String, String> {
    let p = project.trim();
    if p.is_empty() || !p.starts_with('/') {
        return Err("the 3D panel needs the chat's project folder (an absolute path)".into());
    }
    Ok(std::fs::canonicalize(p).map(|c| c.to_string_lossy().into_owned()).unwrap_or_else(|_| p.to_string()))
}

#[derive(Serialize)]
pub struct Opened {
    project: String,
    #[serde(flatten)]
    state: EngineState,
}

/// The 3D panel opened (or showed again) for panel `key`: its project's engine starts unless it runs.
#[tauri::command(async)]
pub fn view3d_open(engines: State<'_, Arc<Engines>>, key: String, project: String, chat: Option<usize>) -> Result<Opened, String> {
    let project = project_key(&project)?;
    let state = engines.open(&key, &project, chat);
    Ok(Opened { project, state })
}

/// The 3D panel of `key` closed (or its pane went).
#[tauri::command(async)]
pub fn view3d_close(engines: State<'_, Arc<Engines>>, key: String) {
    engines.close(&key);
}

#[tauri::command(async)]
pub fn view3d_state(engines: State<'_, Arc<Engines>>, project: String) -> Result<EngineState, String> {
    Ok(engines.state(&project_key(&project)?))
}

/// "Restart engine" (and "Try again" after an error).
#[tauri::command(async)]
pub fn view3d_restart(engines: State<'_, Arc<Engines>>, project: String) -> Result<EngineState, String> {
    Ok(engines.start(&project_key(&project)?))
}

/// "Stop engine".
#[tauri::command(async)]
pub fn view3d_stop(engines: State<'_, Arc<Engines>>, project: String) -> Result<(), String> {
    engines.stop(&project_key(&project)?);
    Ok(())
}

/// "Show project folder": the folder in Finder.
#[tauri::command(async)]
pub fn view3d_reveal(project: String) -> Result<(), String> {
    let p = project_key(&project)?;
    Command::new("open").arg(&p).status().map_err(|e| e.to_string()).map(|_| ())
}

/// The newest `.blend` at the top of `project`.
pub fn newest_blend(project: &Path) -> Option<PathBuf> {
    std::fs::read_dir(project)
        .ok()?
        .flatten()
        .filter(|e| e.path().extension().is_some_and(|x| x.eq_ignore_ascii_case("blend")))
        .filter_map(|e| Some((e.metadata().ok()?.modified().ok()?, e.path())))
        .max_by_key(|(t, _)| *t)
        .map(|(_, p)| p)
}

/// "Open in Blender": the project's newest .blend in Blender's own window.
#[tauri::command(async)]
pub fn view3d_open_blender(project: String) -> Result<(), String> {
    let p = project_key(&project)?;
    let Some(file) = newest_blend(Path::new(&p)) else {
        return Err(format!("There's no .blend file in {} yet: the engine saves one after the first change.", home_short(Path::new(&p))));
    };
    let ok = Command::new("open").args(["-b", "org.blenderfoundation.blender"]).arg(&file).status().map_err(|e| e.to_string())?;
    if ok.success() { Ok(()) } else { Err("Blender isn't installed where macOS can find it (open -b org.blenderfoundation.blender failed).".into()) }
}

/// Stops every engine (the app quits). Engines also end on their own when coool's end of their stdin closes.
pub fn shutdown(app: &AppHandle) {
    if let Some(e) = app.try_state::<Arc<Engines>>() {
        e.stop_all();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ready_and_error_lines() {
        let r = parse_line(r#"{"url":"http://127.0.0.1:5/","mcp_url":"http://127.0.0.1:5/mcp","token":"t","pid":7,"blender_pid":8,"project":"/p","version":"1.2"}"#).unwrap();
        assert_eq!((r.url.as_str(), r.mcp_url.as_str(), r.token.as_str(), r.pid, r.blender_pid, r.version.as_str()), ("http://127.0.0.1:5/", "http://127.0.0.1:5/mcp", "t", 7, Some(8), "1.2"));
        assert_eq!(parse_line(r#"{"error":"Blender wasn't found.","code":"blender_missing"}"#), Err(("blender_missing".into(), "Blender wasn't found.".into())));
        assert_eq!(parse_line(r#"{"error":"x"}"#).unwrap_err().0, "start_failed");
        assert_eq!(parse_line("hello").unwrap_err().0, "start_failed");
        assert_eq!(parse_line(r#"{"url":"u"}"#).unwrap_err().0, "start_failed");
    }

    #[test]
    fn an_old_davids_says_update() {
        assert_eq!(early_exit(Some(2), "error: unrecognized subcommand 'view'\n\nUsage: davids <COMMAND>").0, "too_old");
        assert_eq!(early_exit(Some(1), "boom").0, "start_failed");
        assert!(early_exit(None, "").1.contains("stopped while starting"));
    }

    #[test]
    fn newest_blend_wins() {
        let d = std::env::temp_dir().join(format!("coool-view3d-blend-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        assert_eq!(newest_blend(&d), None);
        std::fs::write(d.join("a.blend"), b"").unwrap();
        std::thread::sleep(Duration::from_millis(20));
        std::fs::write(d.join("b.BLEND"), b"").unwrap();
        std::fs::write(d.join("c.txt"), b"").unwrap();
        assert_eq!(newest_blend(&d).unwrap().file_name().unwrap(), "b.BLEND");
        let _ = std::fs::remove_dir_all(&d);
    }

    /// A stand-in engine as a shell script: prints `line`, then waits for stdin to close (or, `exit`, ends).
    fn script(dir: &Path, name: &str, body: &str) -> PathBuf {
        use std::os::unix::fs::PermissionsExt;
        let p = dir.join(name);
        std::fs::write(&p, format!("#!/bin/sh\n{body}\n")).unwrap();
        std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
        p
    }

    fn alive(pid: u32) -> bool {
        // SAFETY: signal 0 only checks that the process exists.
        unsafe { libc::kill(pid as i32, 0) == 0 }
    }

    fn wait_for(engines: &Arc<Engines>, project: &str, f: impl Fn(&EngineState) -> bool) -> EngineState {
        for _ in 0..200 {
            let s = engines.state(project);
            if f(&s) {
                return s;
            }
            std::thread::sleep(Duration::from_millis(25));
        }
        engines.state(project)
    }

    /// Start, share between two panels, idle stop, restart, crash, stop: with stand-in engines (sh scripts), each
    /// variant run through the env override. One test, since the override is process-wide.
    #[test]
    fn lifecycle_with_stand_in_engines() {
        let d = std::env::temp_dir().join(format!("coool-view3d-life-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        let proj = d.join("proj");
        std::fs::create_dir_all(&proj).unwrap();
        let project = proj.to_string_lossy().into_owned();
        let pidfile = d.join("child.pid");
        // Ready, a "Blender" child in its group, then waits for stdin to close.
        let good = script(
            &d,
            "good",
            &format!(
                "sleep 1000 & echo $! > {pf}\necho '{{\"url\":\"http://127.0.0.1:1/\",\"mcp_url\":\"http://127.0.0.1:1/mcp\",\"token\":\"t\",\"pid\":'$$',\"version\":\"9\"}}'\ncat > /dev/null\nkill %1",
                pf = pidfile.display()
            ),
        );
        let engines = Arc::new(Engines::default());
        let _ = engines.idle.set(Duration::from_millis(300));
        let set = |p: &Path| *engines.bin.lock().unwrap() = Some(p.to_path_buf());
        set(&good);

        assert_eq!(engines.open("a", &project, Some(1)), EngineState::Starting);
        let st = wait_for(&engines, &project, |s| matches!(s, EngineState::Live { .. }));
        let EngineState::Live { pid, version, .. } = st else { panic!("not live: {st:?}") };
        assert_eq!(version, "9");
        assert!(alive(pid));
        assert_eq!(engines.ready(&project).unwrap().token, "t");
        assert_eq!(engines.project_of_chat(1).as_deref(), Some(project.as_str()));
        // A second chat of the same project shares it.
        assert!(matches!(engines.open("b", &project, Some(2)), EngineState::Live { .. }));
        assert_eq!(engines.running().len(), 1);
        // One panel closes: still held. Both: stops after the idle time, its Blender too.
        engines.close("a");
        assert_eq!(engines.project_of_chat(1), None);
        std::thread::sleep(Duration::from_millis(700));
        assert!(alive(pid), "stopped while a panel held it");
        let child: i32 = std::fs::read_to_string(&pidfile).unwrap().trim().parse().unwrap();
        engines.close("b");
        let st = wait_for(&engines, &project, |s| *s == EngineState::Stopped);
        assert_eq!(st, EngineState::Stopped);
        std::thread::sleep(Duration::from_millis(200));
        assert!(!alive(pid), "engine left running");
        assert!(!alive(child as u32), "its Blender left running");

        // Reopened: starts again; Restart replaces the process.
        engines.open("a", &project, Some(1));
        let EngineState::Live { pid: p1, .. } = wait_for(&engines, &project, |s| matches!(s, EngineState::Live { .. })) else { panic!() };
        engines.start(&project);
        let EngineState::Live { pid: p2, .. } = wait_for(&engines, &project, |s| matches!(s, EngineState::Live { pid, .. } if *pid != p1)) else { panic!() };
        std::thread::sleep(Duration::from_millis(100));
        assert!(!alive(p1) && alive(p2));
        // Stop engine: stopped now, panel still open.
        engines.stop(&project);
        assert_eq!(engines.state(&project), EngineState::Stopped);
        assert!(!alive(p2));
        // Its supervisor doesn't take the stop for a crash.
        std::thread::sleep(Duration::from_millis(800));
        assert_eq!(engines.state(&project), EngineState::Stopped);

        // Crash after ready.
        let crash = script(&d, "crash", "echo '{\"url\":\"u\",\"mcp_url\":\"m\",\"token\":\"t\",\"pid\":1}'\nsleep 0.3\necho fake crash >&2\nexit 3");
        set(&crash);
        engines.start(&project);
        let st = wait_for(&engines, &project, |s| matches!(s, EngineState::Error { .. }));
        let EngineState::Error { code, message, detail } = st else { panic!("{st:?}") };
        assert_eq!(code, "crashed");
        assert!(message.contains("exit status 3"), "{message}");
        assert!(detail.unwrap_or_default().contains("fake crash"));

        // Errors before ready.
        let nob = script(&d, "nob", "echo '{\"error\":\"Blender wasn'\"'\"'t found.\",\"code\":\"blender_missing\"}'\nexit 2");
        set(&nob);
        engines.start(&project);
        let st = wait_for(&engines, &project, |s| matches!(s, EngineState::Error { .. }));
        assert!(matches!(&st, EngineState::Error { code, .. } if code == "blender_missing"), "{st:?}");
        let old = script(&d, "old", "echo \"error: unrecognized subcommand 'view'\" >&2\nexit 2");
        set(&old);
        engines.start(&project);
        let st = wait_for(&engines, &project, |s| matches!(s, EngineState::Error { .. }));
        assert!(matches!(&st, EngineState::Error { code, .. } if code == "too_old"), "{st:?}");

        // Not installed: the path looked at, in the details.
        set(&d.join("missing"));
        let st = engines.start(&project);
        let EngineState::Error { code, detail, .. } = st else { panic!() };
        assert_eq!(code, "not_installed");
        assert!(detail.unwrap().contains("missing"));

        // Dropping a running Proc stops it.
        set(&good);
        let (p, _o, _e) = Proc::spawn(&good, &project).unwrap();
        let pid = p.child.id();
        drop(p);
        assert!(!alive(pid));
        engines.stop_all();
        let _ = std::fs::remove_dir_all(&d);
    }
}
