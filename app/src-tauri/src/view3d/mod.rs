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

pub mod docs;
pub mod handoff;
pub mod judge;
pub mod mcp;
pub mod wall;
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
    /// `code`: `not_installed`, `too_old`, `blender_missing`, `crashed`, `start_failed`, `setup_failed`, `timeout`, or one
    /// the engine sent.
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

/// The longest stdout line looked at while waiting for the ready line (a longer one is noise, skipped whole).
const MAX_LINE: usize = 64 * 1024;

/// The first stdout line that is a JSON object with `url` or `error` (the engine's ready or start error), skipping
/// anything else Blender or its add-ons print first (banners, warnings: each handed to `noise`). None at the end of the
/// output.
pub fn read_ready_line(rd: &mut impl BufRead, noise: impl FnMut(String)) -> Option<String> {
    next_json_line(rd, noise, |v| v.get("url").is_some() || v.get("error").is_some())
}

/// The next stdout line that is a JSON object `want` accepts; anything else (a line too long to be the engine's
/// included) goes to `noise`. None at the end of the output.
pub fn next_json_line(rd: &mut impl BufRead, mut noise: impl FnMut(String), want: impl Fn(&Value) -> bool) -> Option<String> {
    loop {
        let mut buf = Vec::new();
        let n = rd.by_ref().take(MAX_LINE as u64).read_until(b'\n', &mut buf).ok()?;
        if n == 0 {
            return None;
        }
        if buf.last() != Some(&b'\n') && n == MAX_LINE {
            // Too long to be ours: drop the rest of the line.
            loop {
                let mut rest = Vec::new();
                match rd.by_ref().take(MAX_LINE as u64).read_until(b'\n', &mut rest) {
                    Ok(0) | Err(_) => break,
                    Ok(_) if rest.last() == Some(&b'\n') => break,
                    Ok(_) => {}
                }
            }
            noise("(a very long line)".into());
            continue;
        }
        let line = String::from_utf8_lossy(&buf).trim().to_string();
        if line.is_empty() {
            continue;
        }
        if line.starts_with('{') && serde_json::from_str::<Value>(&line).is_ok_and(|v| v.is_object() && want(&v)) {
            return Some(line);
        }
        noise(line.chars().take(300).collect());
    }
}

/// The engine's line after ready (`--events`): `setup_done` (Ok: where its history lives, `own` / `private` /
/// `off`) or `setup_failed` (Err: its sentence).
pub fn parse_event(line: &str) -> Option<Result<String, String>> {
    let v: Value = serde_json::from_str(line).ok()?;
    match v["event"].as_str()? {
        "setup_done" => Some(Ok(v["history"].as_str().unwrap_or("?").to_string())),
        "setup_failed" => Some(Err(v["error"].as_str().unwrap_or("the project setup failed").chars().take(500).collect())),
        _ => None,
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

/// What coool did to a project's instructions before the engine started, in coool's log (nothing when nothing changed).
fn log_docs(project: &Path, r: &docs::Report) {
    if !r.wrote.is_empty() || !r.left.is_empty() {
        eprintln!("view3d: {} instructions: wrote {:?}; left {:?}", home_short(project), r.wrote, r.left);
    }
}

/// How long a stopping engine (and its Blender) gets to finish, saving included, before SIGKILL.
const STOP_GRACE: Duration = Duration::from_secs(6);

/// No process left in group `pg` (negative pid)?
fn group_gone(pg: i32) -> bool {
    // SAFETY: signal 0 only checks that the group has a member.
    unsafe { libc::kill(pg, 0) == -1 && std::io::Error::last_os_error().raw_os_error() == Some(libc::ESRCH) }
}

/// A running engine process. Dropping it stops it (and its Blender): stdin closed, SIGTERM to its process group,
/// SIGKILL after a grace period.
pub struct Proc {
    child: Child,
    stdin: Option<ChildStdin>,
    stopped: bool,
}

/// The flags coool starts every engine with (APP_SPEC "3D safety"): JSON lines on stdout with the setup event after
/// the ready line, no `CLAUDE.md` / `AGENTS.md` / `skills/` from the engine (coool writes them, [`docs`]), no
/// `.mcp.json` (the tools come through coool), no `open -a` (coool opens Blender itself), and the end of the engine
/// when coool's end of its stdin closes.
pub const VIEW_FLAGS: &[&str] = &["--json", "--events", "--no-docs", "--no-mcp-json", "--no-open", "--exit-on-stdin-close"];

/// The flag an engine too old for coool lacks (the others came with it or before).
const NEEDED_FLAG: &str = "--no-docs";

/// What an engine too old for coool's command line says.
pub const TOO_OLD: &str = "This Davids engine is too old for coool's 3D panel (its `davids view` has no --no-docs). Update the Davids engine, then try again.";

/// Whether the engine at `bin` knows [`VIEW_FLAGS`] (its `view --help` names `--no-docs`), asked once per engine build
/// ([`mcp::stamp`]). Err: [`TOO_OLD`], or why it couldn't be asked.
pub fn engine_supports(bin: &Path) -> std::io::Result<()> {
    static SEEN: Mutex<Option<HashMap<String, bool>>> = Mutex::new(None);
    let st = mcp::stamp(bin);
    if let Some(ok) = SEEN.lock().unwrap().as_ref().and_then(|m| m.get(&st).copied()) {
        return if ok { Ok(()) } else { Err(std::io::Error::new(std::io::ErrorKind::Unsupported, TOO_OLD)) };
    }
    // `--help` only prints (clap): no Blender, no project. Bounded, so a stuck binary can't hold a start.
    let mut c = Command::new(bin).args(["view", "--help"]).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn()?;
    let mut out = c.stdout.take().expect("piped stdout");
    let mut err = c.stderr.take().expect("piped stderr");
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let (mut a, mut b) = (Vec::new(), Vec::new());
        let _ = out.by_ref().take(1 << 20).read_to_end(&mut a);
        let _ = err.by_ref().take(1 << 20).read_to_end(&mut b);
        let _ = tx.send((a, b));
    });
    let got = rx.recv_timeout(Duration::from_secs(15));
    let _ = c.kill();
    let _ = c.wait();
    let (a, b) = got.map_err(|_| std::io::Error::other("the engine didn't answer `davids view --help` within 15 s"))?;
    let text = format!("{}{}", String::from_utf8_lossy(&a), String::from_utf8_lossy(&b));
    let ok = text.contains(NEEDED_FLAG);
    SEEN.lock().unwrap().get_or_insert_with(HashMap::new).insert(st, ok);
    if ok { Ok(()) } else { Err(std::io::Error::new(std::io::ErrorKind::Unsupported, TOO_OLD)) }
}

impl Proc {
    /// Starts the engine for `project` the way the 3D panel uses it: the project's git settled and its stock
    /// instructions written (outside the wall), then the engine inside the wall.
    pub fn spawn(bin: &Path, project: &str) -> std::io::Result<(Proc, std::process::ChildStdout, std::process::ChildStderr)> {
        Self::spawn_with(bin, project, true)
    }

    /// [`Proc::spawn`]; without `docs`, no stock instructions are written (the throwaway run that reads the tool list).
    pub fn spawn_with(bin: &Path, project: &str, docs: bool) -> std::io::Result<(Proc, std::process::ChildStdout, std::process::ChildStderr)> {
        use std::os::unix::process::CommandExt;
        // One command line; an engine without it is too old (no second way to start an older one).
        engine_supports(bin)?;
        let mut args = vec!["view", "--project", project];
        args.extend(VIEW_FLAGS);
        let home = dirs::home_dir().ok_or_else(|| std::io::Error::other("no home folder"))?;
        let canon = wall::canonical(Path::new(project));
        // Inside the wall (view3d/wall.rs) unless a self-test turned it off: the engine, Blender and everything they
        // start run under a sandbox profile made for this start, with an environment that carries no secrets. A
        // wall that can't be set up is an error, never a silent start without it.
        let mut c = if wall::is_off() {
            if docs {
                log_docs(&canon, &docs::prepare(&canon, &docs::addon_dir(bin, &home)));
            }
            let mut c = Command::new(bin);
            c.args(args);
            c
        } else {
            if !Path::new(wall::SANDBOX_EXEC).exists() {
                return Err(std::io::Error::new(std::io::ErrorKind::NotFound, format!("{} is missing", wall::SANDBOX_EXEC)));
            }
            // The project's git is settled here, outside the wall (see `wall::prepare_repo`), then the wall takes
            // `.git/config`, the hooks and the attributes away from the engine. A person's repository stays theirs:
            // the engine keeps its history in `.davids/history.git` there.
            if let Some(g) = wall::find_git() {
                wall::prepare_repo(&canon, &g).map_err(|e| std::io::Error::other(format!("the project's git history couldn't be set up: {e}")))?;
            }
            // The agent's instructions, written by coool (the wall never lets the engine write them).
            if docs {
                log_docs(&canon, &docs::prepare(&canon, &docs::addon_dir(bin, &home)));
            }
            let spec = wall::Spec::discover(Path::new(project), bin, &home);
            spec.check().map_err(std::io::Error::other)?;
            for d in spec.precreate() {
                let _ = std::fs::create_dir_all(&d);
            }
            let (prog, wargs) = wall::wrap(&spec, bin, &args);
            let mut c = Command::new(prog);
            c.args(wargs).env_clear().envs(wall::env(std::env::vars_os()));
            c
        };
        c.stdin(Stdio::piped())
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
        // The group may outlive its leader (Blender saving the .blend): wait for all of it, up to the grace, and
        // only then SIGKILL what is left. The leader is reaped first (a zombie keeps its group "alive").
        let until = Instant::now() + STOP_GRACE;
        let mut reaped = false;
        while Instant::now() < until {
            reaped = reaped || self.child.try_wait().ok().flatten().is_some();
            if reaped && group_gone(pg) {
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
    /// How long the engine may take to be ready (the self-test shortens it).
    start_timeout: OnceLock<Duration>,
    reaper: OnceLock<()>,
    /// Wakes the idle reaper (a flag, so a wake-up before it parks is not lost): it sleeps while nothing is idle.
    wake: Arc<(Mutex<bool>, std::sync::Condvar)>,
    /// The `davids` relay for chats (see [`mcp`]).
    pub mcp: mcp::Relay,
    /// What stands between the agent's tool calls and the Mac (see [`judge`]).
    pub judge: judge::Judge,
    /// Tests: this executable instead of [`engine_bin`]'s.
    bin: Mutex<Option<PathBuf>>,
    /// Chats whose panel an agent's call asked to open (the self-test and tests read it).
    pub asked_open: Mutex<Vec<usize>>,
    /// Per project: the agent's davids tool calls in flight and when the last one began or ended (the engine stays
    /// up while a call runs and for the idle time after it; see [`Engines::call_guard`]).
    calls: Mutex<HashMap<String, (usize, Instant)>>,
}

/// A davids tool call in flight (see [`Engines::call_guard`]): when it ends, the idle clock starts from then and the
/// idle reaper is woken to recompute.
pub struct CallGuard<'a> {
    engines: &'a Engines,
    project: String,
}

impl Drop for CallGuard<'_> {
    fn drop(&mut self) {
        {
            let mut g = self.engines.calls.lock().unwrap();
            if let Some(c) = g.get_mut(&self.project) {
                c.0 = c.0.saturating_sub(1);
                c.1 = Instant::now();
            }
        }
        self.engines.wake_reaper();
    }
}

#[derive(Serialize, Clone)]
pub struct StateEvent {
    project: String,
    #[serde(flatten)]
    state: EngineState,
}

impl Engines {
    pub fn init(&self, app: &AppHandle, idle: Option<Duration>, start_timeout: Option<Duration>) {
        let _ = self.app.set(app.clone());
        let _ = self.idle.set(idle.unwrap_or(IDLE));
        let _ = self.start_timeout.set(start_timeout.unwrap_or(START_TIMEOUT));
    }

    fn wake_reaper(&self) {
        let (m, cv) = &*self.wake;
        *m.lock().unwrap() = true;
        cv.notify_all();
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
        if self.project_of_chat(chat).is_none() {
            self.ask_open(chat, project);
        }
        if let Some(r) = self.ready(project) {
            return Ok(r);
        }
        // Starts it unless it is starting or live (one step under the engines lock: no second engine).
        self.launch(project, false);
        let wait = self.start_timeout.get().copied().unwrap_or(START_TIMEOUT) + Duration::from_secs(5);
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

    /// A davids tool call of `project` begins: its engine is not idle until the guard drops, nor for the idle time after.
    pub fn call_guard(&self, project: &str) -> CallGuard<'_> {
        let mut g = self.calls.lock().unwrap();
        let c = g.entry(project.to_string()).or_insert((0, Instant::now()));
        c.0 += 1;
        c.1 = Instant::now();
        CallGuard { engines: self, project: project.to_string() }
    }

    /// How long `project` has had no agent call (None: one is running; MAX: none ever).
    fn call_idle(&self, project: &str) -> Option<Duration> {
        match self.calls.lock().unwrap().get(project) {
            None => Some(Duration::MAX),
            Some((0, t)) => Some(t.elapsed()),
            Some(_) => None,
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
        // Running or starting: as it is. Stopped, or an error the person opened the panel again on: (re)start. Decided
        // under the engines lock, so two panels opening at once start one engine.
        let st = self.launch(project, false);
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
            self.wake_reaper();
        }
    }

    /// Restarts the engine of `project` (an engine still running is stopped first).
    pub fn start(self: &Arc<Self>, project: &str) -> EngineState {
        self.launch(project, true)
    }

    /// Starts the engine of `project`. Without `restart`, an engine already starting or live is left as it is (its
    /// state returned): the check and the start are one step under the engines lock.
    fn launch(self: &Arc<Self>, project: &str, restart: bool) -> EngineState {
        let run = self.next_run.fetch_add(1, std::sync::atomic::Ordering::SeqCst) + 1;
        let old = {
            let mut g = self.engines.lock().unwrap();
            if !restart && let Some(e) = g.get(project) && matches!(e.state, EngineState::Starting | EngineState::Live { .. }) {
                return e.state.clone();
            }
            let held = self.holders.lock().unwrap().values().any(|h| h.project == project);
            let e = g.entry(project.to_string()).or_insert(Engine { run, state: EngineState::Stopped, proc: None, ready: None, idle_since: None });
            e.run = run;
            e.state = EngineState::Starting;
            e.ready = None;
            e.idle_since = (!held).then(Instant::now);
            e.proc.take()
        };
        self.wake_reaper();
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
            Err(e) if e.kind() == std::io::ErrorKind::Unsupported => {
                let st = EngineState::Error { code: "too_old".into(), message: e.to_string(), detail: Some(format!("coool ran {} view --help, which doesn't list --no-docs.", home_short(&bin))) };
                self.set_state(project, run, st.clone(), None);
                return st;
            }
            Err(e) => {
                let message = if wall::is_off() { format!("coool couldn't run {}: {e}", home_short(&bin)) } else { format!("The 3D engine couldn't start inside coool's safety sandbox: {e}") };
                let st = EngineState::Error { code: "start_failed".into(), message, detail: None };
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
        let (ev_tx, ev_rx) = std::sync::mpsc::channel::<Result<String, String>>();
        let noise_tail = tail.clone();
        let _ = std::thread::Builder::new().name("view3d stdout".into()).spawn(move || {
            let mut rd = BufReader::new(out);
            let push = |noise: String| {
                let mut t = noise_tail.lock().unwrap();
                if t.len() == TAIL {
                    t.pop_front();
                }
                t.push_back(noise);
            };
            let first = read_ready_line(&mut rd, push);
            let _ = tx.send(first);
            // Keep draining to the end, so the engine never blocks on a full pipe; the setup event (`--events`) is
            // handed to the supervisor, everything else dropped.
            while let Some(line) = next_json_line(&mut rd, |_| {}, |v| v.get("event").is_some()) {
                if let Some(ev) = parse_event(&line) {
                    let _ = ev_tx.send(ev);
                }
            }
        });
        let stderr_text = |t: &Arc<Mutex<std::collections::VecDeque<String>>>| t.lock().unwrap().iter().cloned().collect::<Vec<_>>().join("\n");
        let timeout = self.start_timeout.get().copied().unwrap_or(START_TIMEOUT);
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
                let (code, mut message) = early_exit(status.flatten(), &text);
                if code == "start_failed" && !wall::is_off() {
                    let why = text.lines().rev().find(|l| !l.trim().is_empty()).unwrap_or(&message).trim().to_string();
                    message = format!("The 3D engine couldn't start inside coool's safety sandbox: {why}");
                }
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
            // The project's setup, once, after ready: done (the record says where its history lives) or failed (the
            // engine's error state, as a start failure would be).
            match ev_rx.try_recv() {
                Ok(Ok(history)) => eprintln!("view3d: {} set up (history: {history})", home_short(Path::new(project))),
                Ok(Err(why)) => {
                    proc.lock().unwrap().stop();
                    let message = format!("The 3D engine couldn't set up the project: {why}");
                    return self.set_state(project, run, EngineState::Error { code: "setup_failed".into(), message, detail: Some(stderr_text(&tail)).filter(|s| !s.is_empty()) }, None);
                }
                Err(_) => {}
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
        self.stop_if(project, None);
    }

    /// Stops the engine of `project`; with `only_run`, only if it is still that run, still has no panel and is
    /// still idle (decided under the engines lock: a panel that opened meanwhile keeps its engine).
    fn stop_if(self: &Arc<Self>, project: &str, only_run: Option<u64>) {
        // A new run: the supervisor of the one stopped here must not take its end for a crash.
        let run = self.next_run.fetch_add(1, std::sync::atomic::Ordering::SeqCst) + 1;
        let p = {
            let mut g = self.engines.lock().unwrap();
            let Some(e) = g.get_mut(project) else { return };
            if let Some(r) = only_run {
                let held = self.holders.lock().unwrap().values().any(|h| h.project == project);
                // (a call that began meanwhile keeps it too)
                if e.run != r || held || e.idle_since.is_none() || e.proc.is_none() || self.call_idle(project).is_none_or(|d| d < self.idle()) {
                    return;
                }
            }
            e.run = run;
            e.state = EngineState::Stopped;
            e.ready = None;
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
        let due: Vec<(String, u64)> = self
            .engines
            .lock()
            .unwrap()
            .iter()
            .filter(|(k, e)| e.proc.is_some() && e.idle_since.is_some_and(|t| t.elapsed() >= idle) && self.call_idle(k).is_some_and(|d| d >= idle))
            .map(|(k, e)| (k.clone(), e.run))
            .collect();
        for (p, run) in due {
            self.stop_if(&p, Some(run));
        }
    }

    /// Time until the first idle engine is due (None: no engine is idle, nothing to wait for).
    fn next_due(&self) -> Option<Duration> {
        let idle = self.idle();
        self.engines
            .lock()
            .unwrap()
            .iter()
            .filter(|(_, e)| e.proc.is_some())
            // Idle once no panel AND no call for the idle time; an engine with a call running waits for its guard's wake-up.
            .filter_map(|(k, e)| Some(idle.saturating_sub(e.idle_since?.elapsed()).max(idle.saturating_sub(self.call_idle(k)?))))
            .min()
    }

    /// The idle reaper: sleeps until an engine's idle time is up, and parks while no engine is idle (woken by
    /// `release`, `launch` and `Drop`), so nothing runs while no 3D panel is open or all of them are in use.
    fn start_reaper(self: &Arc<Self>) {
        let me = Arc::downgrade(self);
        let wake = self.wake.clone();
        self.reaper.get_or_init(|| {
            let _ = std::thread::Builder::new().name("view3d idle".into()).spawn(move || {
                loop {
                    let Some(e) = me.upgrade() else { return };
                    e.reap();
                    let wait = e.next_due().map(|d| d.max(Duration::from_millis(20)));
                    drop(e);
                    let (m, cv) = &*wake;
                    let mut g = m.lock().unwrap();
                    if !*g {
                        g = match wait {
                            Some(d) => cv.wait_timeout(g, d).unwrap().0,
                            None => cv.wait(g).unwrap(),
                        };
                    }
                    *g = false;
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

impl Drop for Engines {
    fn drop(&mut self) {
        // Lets a parked reaper see the engines are gone and end.
        self.wake_reaper();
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
    if !Path::new(&p).is_dir() {
        return Err(format!("The project folder {} isn't there.", home_short(Path::new(&p))));
    }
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

    /// A stand-in engine as a shell script: prints `line`, then waits for stdin to close (or, `exit`, ends). Its
    /// `view --help` names coool's flags (unless the body plays an old Davids, which has no `view`).
    fn script(dir: &Path, name: &str, body: &str) -> PathBuf {
        use std::os::unix::fs::PermissionsExt;
        let p = dir.join(name);
        let help = if body.contains("unrecognized") || body.contains("--help") { "" } else { "[ \"$2\" = --help ] && { echo '  --json --events --no-docs --no-mcp-json --no-open --exit-on-stdin-close'; exit 0; }\n" };
        std::fs::write(&p, format!("#!/bin/sh\n{help}{body}\n")).unwrap();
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

    /// After ready: the setup event is read (a failure is the engine's error state, the engine stopped), and output
    /// that goes on and on never blocks the engine; an engine whose `view --help` lacks the flags is too old.
    #[test]
    fn events_after_ready_and_too_old() {
        let d = std::env::temp_dir().join(format!("coool-view3d-events-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        let proj = d.join("proj");
        std::fs::create_dir_all(&proj).unwrap();
        let project = proj.to_string_lossy().into_owned();
        let ready = r#"echo '{"url":"http://127.0.0.1:1/","mcp_url":"http://127.0.0.1:1/mcp","token":"t","pid":'$$'}'"#;
        // 2 MB after ready (a pipe holds 64 KB), then a mark, then the setup event.
        let mark = d.join("past-the-output");
        let chatty = script(&d, "chatty", &format!("{ready}\nhead -c 2000000 /dev/zero | tr '\\0' 'x' | fold -w 100\ntouch {}\necho '{{\"event\":\"setup_done\",\"project\":\"p\",\"history\":\"private\",\"docs\":false}}'\ncat > /dev/null", mark.display()));
        let engines = Arc::new(Engines::default());
        *engines.bin.lock().unwrap() = Some(chatty);
        engines.open("a", &project, None);
        assert!(matches!(wait_for(&engines, &project, |s| !matches!(s, EngineState::Starting)), EngineState::Live { .. }));
        for _ in 0..100 {
            if mark.exists() {
                break;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        assert!(mark.exists(), "the engine blocked on its stdout");
        std::thread::sleep(Duration::from_millis(700));
        assert!(matches!(engines.state(&project), EngineState::Live { .. }), "setup_done changes nothing");
        // setup_failed: the error state, with the engine's sentence; the process is stopped.
        let failing = script(&d, "failing", &format!("{ready}\necho '{{\"event\":\"setup_failed\",\"error\":\"Blender exited\"}}'\ncat > /dev/null"));
        *engines.bin.lock().unwrap() = Some(failing);
        engines.start(&project);
        let st = wait_for(&engines, &project, |s| matches!(s, EngineState::Error { .. }));
        let EngineState::Error { code, message, .. } = st else { panic!("{st:?}") };
        assert_eq!(code, "setup_failed");
        assert!(message.contains("Blender exited"), "{message}");
        assert!(engines.running().is_empty());
        // An engine whose `view --help` lacks --no-docs: too old, said plainly, nothing started.
        let log = d.join("started");
        let old = script(&d, "old-flags", &format!("if [ \"$2\" = --help ]; then echo '  --json --exit-on-stdin-close'; exit 0; fi\ntouch {}\n{ready}\ncat > /dev/null", log.display()));
        *engines.bin.lock().unwrap() = Some(old.clone());
        let st = engines.start(&project);
        let EngineState::Error { code, message, .. } = st else { panic!("{st:?}") };
        assert_eq!((code.as_str(), message.as_str()), ("too_old", TOO_OLD));
        assert!(message.contains("Update the Davids engine"));
        assert!(!log.exists(), "an old engine was started");
        assert!(engine_supports(&old).is_err(), "the answer is kept per build");
        assert_eq!(parse_event(r#"{"event":"setup_done","history":"own"}"#), Some(Ok("own".into())));
        assert_eq!(parse_event(r#"{"event":"other"}"#), None);
        engines.stop_all();
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn ready_line_skips_noise() {
        let long = "x".repeat(MAX_LINE * 2 + 5);
        let out = format!("Blender 4.2\n\nWarning: add-on foo\n{{not json\n{{\"other\":1}}\n{long}\n{{\"url\":\"http://127.0.0.1:1/\",\"mcp_url\":\"m\",\"token\":\"t\"}}\nafter\n");
        let mut noise = Vec::new();
        let line = read_ready_line(&mut out.as_bytes(), |n| noise.push(n)).unwrap();
        assert!(parse_line(&line).is_ok(), "{line}");
        assert_eq!(noise.len(), 5, "{noise:?}");
        // An error object counts as the engine's line too; plain noise to the end is none.
        assert!(read_ready_line(&mut "a\n{\"error\":\"x\"}\n".as_bytes(), |_| {}).unwrap().contains("error"));
        assert_eq!(read_ready_line(&mut "a\nb".as_bytes(), |_| {}), None);
    }

    #[test]
    fn noise_before_the_ready_line_still_starts() {
        let d = std::env::temp_dir().join(format!("coool-view3d-noise-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        let proj = d.join("proj");
        std::fs::create_dir_all(&proj).unwrap();
        let project = proj.to_string_lossy().into_owned();
        let noisy = script(&d, "noisy", "echo 'Blender 4.2 (hash abc)'\necho 'Warning: something' \necho '{\"url\":\"http://127.0.0.1:1/\",\"mcp_url\":\"http://127.0.0.1:1/mcp\",\"token\":\"t\",\"pid\":1}'\ncat > /dev/null");
        let engines = Arc::new(Engines::default());
        *engines.bin.lock().unwrap() = Some(noisy);
        engines.open("a", &project, None);
        let st = wait_for(&engines, &project, |s| !matches!(s, EngineState::Starting));
        assert!(matches!(st, EngineState::Live { .. }), "{st:?}");
        engines.stop_all();
        let _ = std::fs::remove_dir_all(&d);
    }

    /// Two chats of one project opening at once start one engine; Restart still replaces it.
    #[test]
    fn simultaneous_opens_start_one_engine() {
        let d = std::env::temp_dir().join(format!("coool-view3d-race-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        let proj = d.join("proj");
        std::fs::create_dir_all(&proj).unwrap();
        let project = proj.to_string_lossy().into_owned();
        let log = d.join("starts.log");
        let eng = script(&d, "eng", &format!("echo x >> {}\necho '{{\"url\":\"http://127.0.0.1:1/\",\"mcp_url\":\"http://127.0.0.1:1/mcp\",\"token\":\"t\",\"pid\":1}}'\ncat > /dev/null", log.display()));
        let engines = Arc::new(Engines::default());
        *engines.bin.lock().unwrap() = Some(eng);
        let hs: Vec<_> = (0..8)
            .map(|i| {
                let (e, p) = (engines.clone(), project.clone());
                std::thread::spawn(move || e.open(&format!("k{i}"), &p, Some(i)))
            })
            .collect();
        for h in hs {
            h.join().unwrap();
        }
        wait_for(&engines, &project, |s| matches!(s, EngineState::Live { .. }));
        assert_eq!(std::fs::read_to_string(&log).unwrap().lines().count(), 1);
        engines.start(&project);
        wait_for(&engines, &project, |s| matches!(s, EngineState::Live { .. }));
        std::thread::sleep(Duration::from_millis(200));
        assert_eq!(std::fs::read_to_string(&log).unwrap().lines().count(), 2, "Restart must start again");
        engines.stop_all();
        let _ = std::fs::remove_dir_all(&d);
    }

    /// Stopping waits for the whole group (a "Blender" saving after the leader is gone), not just the leader.
    #[test]
    fn stop_waits_for_the_group() {
        let d = std::env::temp_dir().join(format!("coool-view3d-grace-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        let marker = d.join("saved");
        let eng = script(&d, "eng", &format!("trap 'exit 0' TERM\n( trap 'sleep 1; touch {}; exit 0' TERM; while :; do sleep 0.1; done ) &\ncat > /dev/null", marker.display()));
        let (mut p, _o, _e) = Proc::spawn(&eng, d.to_str().unwrap()).unwrap();
        std::thread::sleep(Duration::from_millis(300));
        p.stop();
        assert!(marker.exists(), "the group was killed before it finished");
        drop(p);
        let _ = std::fs::remove_dir_all(&d);
    }

    /// The reaper parks while nothing is idle, and a panel that opened in time keeps its engine.
    #[test]
    fn reaper_leaves_a_reopened_engine() {
        let d = std::env::temp_dir().join(format!("coool-view3d-reap-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        let proj = d.join("proj");
        std::fs::create_dir_all(&proj).unwrap();
        let project = proj.to_string_lossy().into_owned();
        let eng = script(&d, "eng", "echo '{\"url\":\"http://127.0.0.1:1/\",\"mcp_url\":\"http://127.0.0.1:1/mcp\",\"token\":\"t\",\"pid\":1}'\ncat > /dev/null");
        let engines = Arc::new(Engines::default());
        let _ = engines.idle.set(Duration::from_millis(200));
        *engines.bin.lock().unwrap() = Some(eng);
        engines.open("a", &project, None);
        wait_for(&engines, &project, |s| matches!(s, EngineState::Live { .. }));
        assert_eq!(engines.next_due(), None, "held: nothing due");
        engines.close("a");
        assert!(engines.next_due().is_some());
        let run = engines.engines.lock().unwrap().get(&project).unwrap().run;
        // A panel opens after the reaper decided on this run: the guarded stop does nothing.
        engines.open("b", &project, None);
        engines.stop_if(&project, Some(run));
        assert!(matches!(engines.state(&project), EngineState::Live { .. }));
        engines.close("b");
        let st = wait_for(&engines, &project, |s| *s == EngineState::Stopped);
        assert_eq!(st, EngineState::Stopped);
        engines.stop_all();
        let _ = std::fs::remove_dir_all(&d);
    }
}
