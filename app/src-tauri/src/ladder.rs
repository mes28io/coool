//! `coool-ladder`: the MCP server coool attaches to each chat it starts with Ladder on (APP_SPEC "Ladder"), so the
//! lead plans with real numbers and coool runs helpers the person can see:
//!
//! - `budget`: its own model, each account's plan, every limit window with its use and reset time, the models on
//!   each provider with a relative cost, whether image generation is available, the machine's load, the helpers
//!   running and the parallel cap now ([`coool_core::ladder::budget::report`]).
//! - `can`: the preflight before an image or cross-provider request: yes or no, the reason, what to do instead.
//! - `spawn` / `wait` / `helpers` / `stop`: a helper as a full coool chat (its own model and provider, its own git
//!   worktree when asked, its own Ladder one level deeper), shown in the sidebar and Jobs panel as the caller's child,
//!   its last message returned to the caller by `wait`. Refused past the depth or concurrency limit, above the caller's
//!   model, when a provider can't take it (not installed, not logged in, usage under the reserve), and never with
//!   wider permissions than the caller's ([`coool_core::ladder::budget::spawn_check`]).
//!
//! Transport and access: the same as `coool-device` (device/mcp.rs): coool's own executable with
//! `--coool-ladder-mcp` relays stdio to a Unix socket of this process (mode 0600) and sends the chat's random
//! per-launch token first; an unknown token is refused, and a chat only sees and stops its own helpers.
//!
//! The CLIs' status (installed, version, logged in), Codex's and OpenCode's model lists and whether Codex can generate
//! images are read from the CLIs' own commands (`--version`, `codex login status`, `claude auth status`,
//! `opencode auth list` (the provider names it lists, never the file it names), `codex debug models`,
//! `opencode models opencode-go`, `opencode stats --days 30` (local statistics), `codex features list`,
//! `agy models`, `agy usage --json`), none of which sends a prompt or reads a credential file. Antigravity documents
//! no status command: it counts as signed in when `agy usage` or `agy models` answers, as not signed in when either
//! says authentication is required, else unknown. The image check is cached per Codex version in coool's data
//! folder, so a Codex update is re-checked once.
//!
//! The one exception, allowed by the person and switchable in Settings > Usage: OpenCode Go's limits, which no CLI
//! command prints, are asked of opencode.ai with the `opencode-go` key from OpenCode's own auth file
//! ([`coool_core::opencode_go`], which keeps the key to that one request). Only here, only on the status's own refresh
//! (at most every [`OPENCODE_LIMITS_GAP_MS`]) or the usage views' refresh button (at most every [`REFRESH_GAP_MS`]),
//! only when OpenCode says it is signed in to OpenCode Go, never in a self-test, and never from a lane or the lane
//! wall (those are other processes; nothing there calls this).

use crate::Core;
use coool_core::chat::{ChatEventKind, ChatOptions, ChatState, McpServer, ModelOption};
use coool_core::ladder::budget::{self, Caller, ImageCap, Inputs, Lane, Load, SpawnReq};
use coool_core::ladder::{HelperOf, Ladder};
use coool_core::model::Provider;
use serde::Serialize;
use serde_json::{Value, json};
use std::collections::HashMap;
use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};
use tauri::{AppHandle, Manager};

/// `spawn` on OpenCode and Antigravity: a lane coool runs and shows as the lead's child.
pub mod lanehelper;

pub const SERVER_NAME: &str = coool_core::ladder::SERVER;
pub const PROXY_FLAG: &str = "--coool-ladder-mcp";
const SOCKET_ENV: &str = "COOOL_LADDER_SOCKET";
const TOKEN_ENV: &str = "COOOL_LADDER_TOKEN";
/// The CLIs' status is re-read after this long.
const STATUS_TTL_MS: u64 = 10 * 60_000;
/// `wait` returns after this long at most (a call must end within the CLI's tool timeout).
const WAIT_MAX_S: u64 = 840;
/// A helper's result is clipped to this many characters.
const RESULT_MAX: usize = 12_000;

/// What a chat was launched with (for `budget`, `spawn` and the child's own Ladder).
#[derive(Clone)]
struct Launched {
    provider: Provider,
    cwd: String,
    model: Option<String>,
    ladder: Ladder,
    /// The coool context it got: its helpers get the same.
    context: Option<coool_core::agent_context::AgentContext>,
}

/// A helper `spawn` started.
struct Helper {
    parent: usize,
    depth: u32,
    provider: Provider,
    model: String,
    title: String,
    worktree: Option<(String, String)>,
    started: Instant,
    /// Events read so far.
    seq: u64,
    sent: bool,
    last_text: String,
    /// Its turn ended: (ok, its last message).
    done: Option<(bool, String)>,
    collected: bool,
}

/// What the UI shows of a helper (ChatRow.helper).
#[derive(Clone, Debug, Serialize)]
pub struct HelperRow {
    pub parent: usize,
    pub depth: u32,
    pub model: String,
    pub title: String,
    pub worktree: Option<String>,
    pub done: bool,
}

/// The CLIs as coool last read them.
#[derive(Clone, Debug, Default, Serialize)]
pub struct Status {
    pub claude: budget::Cli,
    pub codex: budget::Cli,
    pub opencode: budget::Cli,
    pub antigravity: budget::Cli,
    pub image: ImageCap,
    /// Codex's listed models (`codex debug models`, visibility "list"), for the cross-provider tiers.
    pub codex_models: Vec<ModelOption>,
    /// OpenCode Go's models (`opencode models opencode-go`), without any that train on prompts ("contributor").
    pub opencode_models: Vec<ModelOption>,
    /// OpenCode's local spend over the last 30 days (`opencode stats --days 30`); None: not installed or unreadable.
    pub opencode_spend: Option<budget::LocalSpend>,
    /// Antigravity's model ids (`agy models`), Gemini ones only.
    pub antigravity_models: Vec<ModelOption>,
    /// Antigravity's limits from `agy usage --json`; None: not read, or a shape coool doesn't recognise.
    pub antigravity_usage: Option<Vec<coool_core::usage::UsageWindow>>,
    /// OpenCode Go's 5-hour, weekly and monthly limits from opencode.ai; None: not read (off, not signed in, or the
    /// reading failed).
    pub opencode_usage: Option<Vec<coool_core::usage::UsageWindow>>,
    /// Why the last reading of OpenCode Go's limits failed (a plain line, never the key).
    pub opencode_usage_error: Option<String>,
    /// Settings > Usage "Read OpenCode Go's limits" is on (and this isn't a self-test).
    pub opencode_limits: bool,
    /// `ffmpeg` is on the login PATH (`can video`'s alternative when no Antigravity lane can watch it).
    pub ffmpeg: bool,
    pub checked_ms: u64,
    /// When OpenCode's and Antigravity's own readings were last taken (the full read, or the usage views' refresh
    /// button, [`State::refresh_cli`]).
    pub opencode_checked_ms: u64,
    pub antigravity_checked_ms: u64,
}

/// Presses of a usage view's refresh button closer than this to the last read of that CLI are ignored.
pub const REFRESH_GAP_MS: u64 = 5_000;

/// Whether a refresh pressed at `now` should read the CLI again (its last read, or press, was at `last`).
pub fn refresh_due(last: u64, now: u64) -> bool {
    last == 0 || now.saturating_sub(last) >= REFRESH_GAP_MS
}

/// OpenCode Go's limits are asked of opencode.ai at most this often in the background (the status's own refresh); a
/// press of the refresh button may ask again after [`REFRESH_GAP_MS`].
pub const OPENCODE_LIMITS_GAP_MS: u64 = 3 * 60_000;

/// What to do with OpenCode Go's limits on a status read.
#[derive(Debug, PartialEq)]
enum GoLimits {
    /// Asked too recently: keep what is there.
    Keep,
    /// Off, not installed or not signed in to OpenCode Go: nothing to show.
    Clear,
    /// The reading (its windows, or why it failed).
    Read(Result<Vec<coool_core::usage::UsageWindow>, String>),
}

/// Whether OpenCode Go's limits may be asked for now: on, OpenCode signed in to Go, and the last ask at least `gap`
/// ago (`last`: when it was last asked, 0 never). None: not at all (nothing to show).
fn go_limits_due(on: bool, cli: &budget::Cli, last: u64, now: u64, gap: u64) -> Option<bool> {
    if !on || !cli.installed || cli.logged_in != Some(true) {
        return None;
    }
    Some(last == 0 || now.saturating_sub(last) >= gap)
}

#[derive(Default)]
pub struct State {
    socket: OnceLock<PathBuf>,
    /// Where helper worktrees and the image check's cache go.
    dir: OnceLock<PathBuf>,
    app: OnceLock<AppHandle>,
    tokens: Mutex<HashMap<String, usize>>,
    chats: Mutex<HashMap<usize, Launched>>,
    helpers: Mutex<HashMap<usize, Helper>>,
    status: Mutex<Status>,
    refreshing: Mutex<bool>,
    /// When the usage views' refresh button last read each helper-only CLI ([`State::refresh_cli`]).
    pressed: Mutex<HashMap<coool_core::ladder::LaneCli, u64>>,
    /// Settings > Usage "Read OpenCode Go's limits" is off (or this is a self-test): the key is never read.
    opencode_limits_off: std::sync::atomic::AtomicBool,
    /// When OpenCode Go's limits were last asked for (claimed before asking, so two reads never overlap).
    go_asked_ms: Mutex<u64>,
    /// Serialises spawns, so two concurrent calls can't both take the last slot.
    spawning: Mutex<()>,
    /// Lane helpers: `spawn` on OpenCode or Antigravity ([`lanehelper`]).
    pub lanes: lanehelper::Lanes,
}

fn now_ms() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0)
}

impl State {
    /// The server entry for a chat being started with Ladder (and its tools) on; None otherwise or before the socket.
    pub fn server_for(&self, chat: usize, opts: &ChatOptions) -> Option<McpServer> {
        let l = opts.ladder.as_ref().filter(|l| l.tools)?;
        let socket = self.socket.get()?;
        let exe = std::env::current_exe().ok()?;
        let token = crate::device::mcp::random_token();
        self.tokens.lock().unwrap().insert(token.clone(), chat);
        self.chats.lock().unwrap().insert(chat, Launched { provider: opts.provider, cwd: opts.cwd.clone(), model: opts.model.clone(), ladder: l.clone(), context: opts.context.clone() });
        Some(McpServer {
            name: SERVER_NAME.into(),
            command: exe.to_string_lossy().into_owned(),
            args: vec![PROXY_FLAG.into()],
            env: vec![(SOCKET_ENV.into(), socket.to_string_lossy().into_owned()), (TOKEN_ENV.into(), token)],
            // coool's own checks decide; the CLI's prompt would be an elicitation Codex can't show.
            allow_all: true,
            // `wait` can block for a helper's whole turn.
            tool_timeout_sec: Some(WAIT_MAX_S + 60),
        })
    }

    /// A hosted chat taken in again after a relaunch (chathost.rs): its token (from the host's record of its MCP
    /// servers), what it was launched with, and its helper record if it is a helper (`meta.helper`, written by
    /// [`save_meta`]). Its results are read again from its own events.
    pub fn adopt(&self, chat: usize, opts: &ChatOptions, mcp: &[McpServer], meta: &Value, started_ms: u64) {
        if let Some(l) = opts.ladder.as_ref().filter(|l| l.tools)
            && let Some(token) = mcp.iter().find(|m| m.name == SERVER_NAME).and_then(|m| m.env.iter().find(|(k, _)| k == TOKEN_ENV)).map(|(_, v)| v.clone())
        {
            self.tokens.lock().unwrap().insert(token, chat);
            self.chats.lock().unwrap().insert(chat, Launched { provider: opts.provider, cwd: opts.cwd.clone(), model: opts.model.clone(), ladder: l.clone(), context: opts.context.clone() });
        }
        let h = &meta["helper"];
        let Some(parent) = h["parent"].as_u64() else { return };
        let age = Duration::from_millis(now_ms().saturating_sub(started_ms));
        let started = Instant::now().checked_sub(age).unwrap_or_else(Instant::now);
        let worktree = match (h["worktree"].as_str(), h["branch"].as_str()) {
            (Some(w), Some(b)) => Some((w.to_string(), b.to_string())),
            _ => None,
        };
        self.helpers.lock().unwrap().insert(
            chat,
            Helper {
                parent: parent as usize,
                depth: h["depth"].as_u64().unwrap_or(1) as u32,
                provider: opts.provider,
                model: h["model"].as_str().unwrap_or("").to_string(),
                title: h["title"].as_str().unwrap_or("").to_string(),
                worktree,
                started,
                seq: 0,
                sent: true,
                last_text: String::new(),
                done: None,
                collected: h["collected"].as_bool().unwrap_or(false),
            },
        );
    }

    /// A chat restarted with its Ladder renewed (APP_SPEC "Ladder 3.1"): `budget`, `can` and `spawn` answer from what
    /// its CLI now runs with (`opts`: its options after the restart, as its host or this process started it). Its token
    /// stays: a restart gives the CLI the same MCP servers. Nothing for a chat without the server.
    pub fn relaunched(&self, chat: usize, opts: &ChatOptions) {
        let Some(l) = opts.ladder.as_ref() else { return };
        if let Some(x) = self.chats.lock().unwrap().get_mut(&chat) {
            x.ladder = l.clone();
            x.model = opts.model.clone();
        }
    }

    /// The chat a connection's first line (`{"token": …}`) belongs to; None: refused.
    fn authorize(&self, hello: &str) -> Option<usize> {
        let token = serde_json::from_str::<Value>(hello).ok().and_then(|v| v["token"].as_str().map(String::from))?;
        self.tokens.lock().unwrap().get(&token).copied()
    }

    /// `ids` are all helpers of `chat` (a chat only waits for, lists and stops its own).
    fn owns(&self, chat: usize, ids: &[usize]) -> Result<(), String> {
        let h = self.helpers.lock().unwrap();
        match ids.iter().find(|i| h.get(i).is_none_or(|x| x.parent != chat)) {
            Some(bad) => Err(format!("helper {bad} is not one of yours")),
            None => Ok(()),
        }
    }

    /// The helper info of a chat (for its ChatRow).
    pub fn helper_row(&self, chat: usize) -> Option<HelperRow> {
        let h = self.helpers.lock().unwrap();
        let x = h.get(&chat)?;
        Some(HelperRow { parent: x.parent, depth: x.depth, model: x.model.clone(), title: x.title.clone(), worktree: x.worktree.as_ref().map(|w| w.0.clone()), done: x.done.is_some() })
    }

    /// Stops helpers whose caller is gone (the person stopped it, or it exited): no orphan keeps spending. A caller
    /// being restarted isn't gone: its helpers keep running (Restart applies to that chat only).
    pub fn reap(&self, hub: &mut coool_core::hub::Hub) {
        let orphans: Vec<usize> = {
            let h = self.helpers.lock().unwrap();
            h.iter().filter(|(id, x)| hub.chat(**id).is_some_and(|c| c.is_running()) && !hub.chat(x.parent).is_some_and(|p| p.is_running()) && !hub.is_restarting(x.parent)).map(|(id, _)| *id).collect()
        };
        for id in orphans {
            if let Some(c) = hub.chat_mut(id) {
                c.stop();
            }
        }
        self.lanes.reap(|p| hub.chat(p).is_some_and(|c| c.is_running()) || hub.is_restarting(p));
    }

    /// The CLIs' status now (cached; refreshed in the background when old, or right away when never read).
    pub fn status(&self, wait: bool) -> Status {
        let s = self.status.lock().unwrap().clone();
        let stale = now_ms().saturating_sub(s.checked_ms) > STATUS_TTL_MS;
        if s.checked_ms == 0 && wait {
            self.refresh_status();
            return self.status.lock().unwrap().clone();
        }
        if stale {
            let mut r = self.refreshing.lock().unwrap();
            if !*r {
                *r = true;
                if let Some(app) = self.app.get().cloned() {
                    std::thread::spawn(move || {
                        let st = app.state::<Arc<Core>>().ladder.clone();
                        st.refresh_status();
                    });
                } else {
                    *r = false;
                }
            }
        }
        s
    }

    fn refresh_status(&self) {
        let claude = cli_status(Provider::Claude);
        let codex = cli_status(Provider::Codex);
        let image = self.image_cap(&codex);
        let codex_models = if codex.installed { codex_models() } else { Vec::new() };
        let opencode = opencode_status();
        let opencode_models = if opencode.installed { opencode_models() } else { Vec::new() };
        let opencode_spend = if opencode.installed { opencode_spend() } else { None };
        let go = self.go_limits(&opencode, OPENCODE_LIMITS_GAP_MS);
        let (antigravity, antigravity_models, antigravity_usage) = agy_status();
        let ffmpeg = crate::env::which("ffmpeg").is_some();
        let now = now_ms();
        {
            let mut s = self.status.lock().unwrap();
            // Kept unless this read asked again (a read within the gap keeps the last one).
            let (opencode_usage, opencode_usage_error) = (s.opencode_usage.take(), s.opencode_usage_error.take());
            let opencode_limits = !self.opencode_limits_off.load(std::sync::atomic::Ordering::Relaxed);
            *s = Status { claude, codex, opencode, antigravity, image, codex_models, opencode_models, opencode_spend, antigravity_models, antigravity_usage, opencode_usage, opencode_usage_error, opencode_limits, ffmpeg, checked_ms: now, opencode_checked_ms: now, antigravity_checked_ms: now };
            Self::apply_go_limits(&mut s, go);
        }
        *self.refreshing.lock().unwrap() = false;
    }

    /// The usage views' refresh button for OpenCode or Antigravity: reads that one CLI again now (OpenCode: its
    /// sign-in, `opencode auth list`, `opencode stats --days 30` and OpenCode Go's limits; Antigravity: `agy usage --json` and `agy models`,
    /// which also give its sign-in), leaving the others as they are. A press within [`REFRESH_GAP_MS`] of that CLI's
    /// last read or press reads nothing. Returns the status as it is then.
    pub fn refresh_cli(&self, cli: coool_core::ladder::LaneCli) -> Status {
        use coool_core::ladder::LaneCli;
        let now = now_ms();
        {
            let mut p = self.pressed.lock().unwrap();
            let s = self.status.lock().unwrap();
            let read = match cli {
                LaneCli::Opencode => s.opencode_checked_ms,
                LaneCli::Antigravity => s.antigravity_checked_ms,
                _ => return s.clone(),
            };
            let last = read.max(p.get(&cli).copied().unwrap_or(0));
            if !refresh_due(last, now) {
                return s.clone();
            }
            p.insert(cli, now);
        }
        match cli {
            LaneCli::Opencode => {
                let o = opencode_status();
                let spend = if o.installed { opencode_spend() } else { None };
                let go = self.go_limits(&o, REFRESH_GAP_MS);
                let mut s = self.status.lock().unwrap();
                s.opencode = o;
                s.opencode_spend = spend;
                Self::apply_go_limits(&mut s, go);
                s.opencode_checked_ms = now_ms();
            }
            _ => {
                let (a, models, usage) = agy_status();
                let mut s = self.status.lock().unwrap();
                s.antigravity = a;
                // A failed `agy models` keeps the list read before.
                if !models.is_empty() {
                    s.antigravity_models = models;
                }
                s.antigravity_usage = usage;
                s.antigravity_checked_ms = now_ms();
            }
        }
        self.status.lock().unwrap().clone()
    }

    /// Settings > Usage "Read OpenCode Go's limits" (and off for a self-test). Off: what was read is forgotten.
    pub fn set_opencode_limits(&self, on: bool) {
        self.opencode_limits_off.store(!on, std::sync::atomic::Ordering::Relaxed);
        let mut s = self.status.lock().unwrap();
        s.opencode_limits = on;
        if !on {
            s.opencode_usage = None;
            s.opencode_usage_error = None;
        }
    }

    /// OpenCode Go's limits, if they may be asked for now (`gap`: [`OPENCODE_LIMITS_GAP_MS`] in the background,
    /// [`REFRESH_GAP_MS`] for the refresh button). The only caller of [`coool_core::opencode_go::read_limits`].
    fn go_limits(&self, cli: &budget::Cli, gap: u64) -> GoLimits {
        let on = !self.opencode_limits_off.load(std::sync::atomic::Ordering::Relaxed);
        let now = now_ms();
        {
            let mut asked = self.go_asked_ms.lock().unwrap();
            match go_limits_due(on, cli, *asked, now, gap) {
                None => return GoLimits::Clear,
                Some(false) => return GoLimits::Keep,
                Some(true) => *asked = now,
            }
        }
        GoLimits::Read(coool_core::opencode_go::read_limits(now).map_err(|e| e.line()))
    }

    /// Puts a [`GoLimits`] into the status.
    fn apply_go_limits(s: &mut Status, g: GoLimits) {
        match g {
            GoLimits::Keep => {}
            GoLimits::Clear => {
                s.opencode_usage = None;
                s.opencode_usage_error = None;
            }
            GoLimits::Read(Ok(w)) => {
                s.opencode_usage = Some(w);
                s.opencode_usage_error = None;
            }
            GoLimits::Read(Err(e)) => {
                s.opencode_usage = None;
                s.opencode_usage_error = Some(e);
            }
        }
    }

    /// Whether this Codex can generate images: the cache for its version, else its own feature list (no usage).
    fn image_cap(&self, codex: &budget::Cli) -> ImageCap {
        let Some(v) = codex.version.clone().filter(|_| codex.installed) else { return ImageCap::default() };
        let file = self.dir.get().map(|d| d.join("ladder-image-check.json"));
        if let Some(f) = &file
            && let Ok(c) = std::fs::read(f).map(|b| serde_json::from_slice::<ImageCap>(&b))
            && let Ok(c) = c
            && c.version.as_deref() == Some(v.as_str())
        {
            return c;
        }
        let out = run(Command::new("codex").args(["features", "list"]), Duration::from_secs(20)).unwrap_or_default();
        let cap = ImageCap { version: Some(v), available: budget::parse_image_feature(&out) };
        if let (Some(f), Some(_)) = (&file, cap.available) {
            let _ = std::fs::create_dir_all(f.parent().unwrap_or(Path::new("/")));
            let _ = std::fs::write(f, serde_json::to_vec(&cap).unwrap_or_default());
        }
        cap
    }

    fn inputs(&self, core: &Core, chat: usize) -> Result<(Inputs, Launched, String), String> {
        let l = self.chats.lock().unwrap().get(&chat).cloned().ok_or("coool-ladder: this chat has no Ladder")?;
        let (model, mode) = {
            let hub = core.hub.lock().unwrap();
            let i = hub.chat(chat).map(|c| c.info());
            (i.as_ref().map(|i| i.model.clone()).filter(|m| !m.is_empty()).or(l.model.clone()).unwrap_or_default(), i.map(|i| i.permission_mode).unwrap_or_default())
        };
        let st = self.status(true);
        let running = {
            let hub = core.hub.lock().unwrap();
            self.helpers.lock().unwrap().iter().filter(|(id, h)| h.done.is_none() && hub.chat(**id).is_some_and(|c| c.is_running())).count() as u32
        } + self.lanes.running();
        let i = Inputs {
            now_ms: now_ms(),
            provider: l.provider,
            model,
            ladder: l.ladder.clone(),
            claude: st.claude,
            codex: st.codex,
            opencode: st.opencode,
            antigravity: st.antigravity,
            usage_claude: core.usage.get(Provider::Claude),
            usage_codex: core.usage.get(Provider::Codex),
            usage_antigravity: st.antigravity_usage.unwrap_or_default(),
            opencode_spend: st.opencode_spend,
            usage_opencode: coool_core::opencode_go::current(st.opencode_usage.as_deref().unwrap_or_default(), now_ms()),
            opencode_usage_error: st.opencode_usage_error,
            image: st.image,
            ffmpeg: st.ffmpeg,
            load: load(),
            running,
            reserve: l.ladder.reserve,
        };
        Ok((i, l, mode))
    }
}

/// `claude --version` / `codex --version`, and whether it is logged in, from its own status command.
fn cli_status(p: Provider) -> budget::Cli {
    let bin = p.binary();
    let Some(v) = run(Command::new(bin).arg("--version"), Duration::from_secs(10)) else { return budget::Cli::default() };
    let version = version_of(&v);
    let logged_in = match p {
        // Prints "Logged in using ..." (exit 0) or "Not logged in" (exit 1), on stderr (codex 0.171).
        Provider::Codex => Some(run_both(Command::new(bin).args(["login", "status"]), Duration::from_secs(10)).is_some_and(|o| o.contains("Logged in"))),
        // JSON with `loggedIn`; only that field is read.
        Provider::Claude => run(Command::new(bin).args(["auth", "status"]), Duration::from_secs(10)).and_then(|o| serde_json::from_str::<Value>(&o).ok()).and_then(|v| v["loggedIn"].as_bool()),
    };
    budget::Cli { installed: true, version, logged_in, plan: None }
}

/// The first word of `--version`'s output that starts with a digit.
fn version_of(out: &str) -> Option<String> {
    out.split_whitespace().find(|w| w.chars().next().is_some_and(|c| c.is_ascii_digit())).map(str::to_string)
}

/// Text without terminal colour codes.
fn plain(s: &str) -> String {
    let mut o = String::with_capacity(s.len());
    let mut it = s.chars().peekable();
    while let Some(c) = it.next() {
        if c == '\u{1b}' {
            if it.peek() == Some(&'[') {
                it.next();
                for d in it.by_ref() {
                    if d.is_ascii_alphabetic() {
                        break;
                    }
                }
            }
            continue;
        }
        o.push(c);
    }
    o
}

/// `opencode auth list`: the providers it holds a sign-in for (the names only).
pub fn parse_opencode_auth(out: &str) -> Vec<String> {
    plain(out)
        .lines()
        .filter_map(|l| l.trim_start().strip_prefix('●').map(|r| r.trim().trim_end_matches(" api").trim_end_matches(" oauth").trim().to_string()))
        .filter(|n| !n.is_empty())
        .collect()
}

/// OpenCode: `--version`, and whether `opencode auth list` names OpenCode Go (the plan its lanes use).
fn opencode_status() -> budget::Cli {
    let Some(v) = walled("opencode", &["--version"], Duration::from_secs(15)) else { return budget::Cli::default() };
    let names = walled("opencode", &["auth", "list"], Duration::from_secs(15)).map(|o| parse_opencode_auth(&o));
    let go = names.as_ref().map(|n| n.iter().any(|x| x.eq_ignore_ascii_case("opencode go")));
    budget::Cli { installed: true, version: version_of(&v), logged_in: go, plan: go.filter(|g| *g).map(|_| "OpenCode Go".to_string()) }
}

/// OpenCode Go's models, one per line as `opencode models opencode-go` prints them; never one whose name says it
/// trains on prompts ("contributor").
pub fn parse_opencode_models(out: &str) -> Vec<ModelOption> {
    plain(out)
        .lines()
        .map(str::trim)
        .filter(|l| l.starts_with("opencode-go/") && !l.contains(char::is_whitespace) && !l.to_lowercase().contains("contributor"))
        .map(|l| ModelOption { id: l.to_string(), label: String::new() })
        .collect()
}

fn opencode_models() -> Vec<ModelOption> {
    walled("opencode", &["models", "opencode-go"], Duration::from_secs(30)).map(|o| parse_opencode_models(&o)).unwrap_or_default()
}

/// `opencode stats --days 30`: what OpenCode spent through this Mac (local; no prompt is sent).
fn opencode_spend() -> Option<budget::LocalSpend> {
    walled("opencode", &["stats", "--days", "30"], Duration::from_secs(20)).and_then(|o| budget::parse_opencode_stats(&o, 30))
}

/// Antigravity's Gemini model ids as `agy models` lists them (its output format isn't documented: any word that is a
/// `gemini-…` id), in the order listed, once each.
pub fn parse_agy_models(out: &str) -> Vec<ModelOption> {
    let mut v: Vec<ModelOption> = Vec::new();
    for w in plain(out).split(|c: char| c.is_whitespace() || "\"'`,;:()[]{}|".contains(c)) {
        let w = w.trim_end_matches('.');
        if w.starts_with("gemini-") && w.len() > 7 && w.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-' || c == '.') && !v.iter().any(|m| m.id == w) {
            v.push(ModelOption { id: w.to_string(), label: String::new() });
        }
    }
    v
}

/// Whether a failed `agy` call said it needs a sign-in.
fn says_signed_out(out: &str) -> bool {
    let o = out.to_lowercase();
    ["authentication required", "not signed in", "not logged in", "sign in", "log in", "login required"].iter().any(|w| o.contains(w))
}

/// Antigravity (`agy`): `--version`; signed in when `agy usage --json` or `agy models` answers (it documents no status
/// command and keeps its login in the Keychain, which coool never reads); its models; its limits when `agy usage`'s
/// shape is recognised.
fn agy_status() -> (budget::Cli, Vec<ModelOption>, Option<Vec<coool_core::usage::UsageWindow>>) {
    let Some(v) = walled("agy", &["--version"], Duration::from_secs(15)) else { return (budget::Cli::default(), Vec::new(), None) };
    let usage = walled_any("agy", &["usage", "--json"], Duration::from_secs(20));
    let models = walled_any("agy", &["models"], Duration::from_secs(20));
    let ok = |r: &Option<(bool, String, String)>| r.as_ref().is_some_and(|x| x.0);
    let out_of = |r: &Option<(bool, String, String)>| r.as_ref().map(|x| format!("{}\n{}", x.1, x.2)).unwrap_or_default();
    // agy 1.5.28 says "Error: Please sign in to …" and may still exit 0: its words come first.
    let logged_in = if says_signed_out(&out_of(&usage)) || says_signed_out(&out_of(&models)) {
        Some(false)
    } else if ok(&usage) || ok(&models) {
        Some(true)
    } else {
        None
    };
    let list = models.filter(|m| m.0).map(|m| parse_agy_models(&m.1)).unwrap_or_default();
    let windows = usage.filter(|u| u.0).and_then(|u| budget::parse_agy_usage(&u.1, now_ms()));
    (budget::Cli { installed: true, version: version_of(&v), logged_in, plan: None }, list, windows)
}

/// Codex's listed models (no turn, no usage).
fn codex_models() -> Vec<ModelOption> {
    let Some(out) = run(Command::new("codex").args(["debug", "models"]), Duration::from_secs(20)) else { return Vec::new() };
    let v: Value = serde_json::from_str(&out).unwrap_or_default();
    v["models"]
        .as_array()
        .map(|a| a.iter().filter(|m| m["visibility"] == "list").filter_map(|m| Some(ModelOption { id: m["slug"].as_str()?.to_string(), label: m["display_name"].as_str().unwrap_or("").to_string() })).collect())
        .unwrap_or_default()
}

/// Runs a command with a time limit; its stdout when it exits 0.
/// An OpenCode or Antigravity status call, run as the installed CLI inside the status wall (`lanewall::status_command`):
/// nothing a lane left in the tool's folders runs outside a wall. None when it can't be walled.
fn walled_any(program: &str, args: &[&str], limit: Duration) -> Option<(bool, String, String)> {
    let mut c = crate::lanewall::status_command(program, args)?;
    run_any(&mut c.cmd, limit)
}

fn walled(program: &str, args: &[&str], limit: Duration) -> Option<String> {
    walled_any(program, args, limit).filter(|r| r.0).map(|r| r.1)
}

fn run(cmd: &mut Command, limit: Duration) -> Option<String> {
    run_any(cmd, limit).filter(|r| r.0).map(|r| r.1)
}

/// The same, with stderr appended to stdout (a CLI that prints its status on stderr).
fn run_both(cmd: &mut Command, limit: Duration) -> Option<String> {
    run_any(cmd, limit).filter(|r| r.0).map(|r| r.1 + &r.2)
}

/// Runs a command with a time limit: (exited 0, stdout, stderr); None when it couldn't start or ran out of time.
fn run_any(cmd: &mut Command, limit: Duration) -> Option<(bool, String, String)> {
    let mut child = cmd.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().ok()?;
    let err = child.stderr.take().map(|mut e| {
        std::thread::spawn(move || {
            let mut s = String::new();
            let _ = std::io::Read::read_to_string(&mut e, &mut s);
            s
        })
    });
    let mut out = child.stdout.take()?;
    let reader = std::thread::spawn(move || {
        let mut s = String::new();
        let _ = std::io::Read::read_to_string(&mut out, &mut s);
        s
    });
    let t0 = Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(st)) => {
                let s = reader.join().unwrap_or_default();
                let e = err.map(|e| e.join().unwrap_or_default()).unwrap_or_default();
                return Some((st.success(), s, e));
            }
            Ok(None) if t0.elapsed() < limit => std::thread::sleep(Duration::from_millis(50)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
        }
    }
}

/// The first lane per role for a chat about to start ([`budget::first_choices`]), from the CLIs' status coool already
/// holds (never waits for it: empty when it hasn't been read yet, and the policy then gives the rule without picks).
pub fn first_choices(core: &Core, provider: Provider, model: Option<&str>, l: &Ladder) -> String {
    let st = core.ladder.status(false);
    if st.checked_ms == 0 {
        return String::new();
    }
    let i = Inputs {
        now_ms: now_ms(),
        provider,
        model: model.unwrap_or_default().to_string(),
        ladder: l.clone(),
        claude: st.claude,
        codex: st.codex,
        opencode: st.opencode,
        antigravity: st.antigravity,
        usage_claude: core.usage.get(Provider::Claude),
        usage_codex: core.usage.get(Provider::Codex),
        usage_antigravity: st.antigravity_usage.unwrap_or_default(),
        opencode_spend: st.opencode_spend,
        usage_opencode: coool_core::opencode_go::current(st.opencode_usage.as_deref().unwrap_or_default(), now_ms()),
        opencode_usage_error: st.opencode_usage_error,
        image: st.image,
        ffmpeg: st.ffmpeg,
        load: load(),
        running: 0,
        reserve: l.reserve,
    };
    budget::first_choices(&i)
}

/// The policy's launch line: the accounts this chat can use (its own; the other when it has lanes), and the load.
pub fn snapshot(core: &Core, provider: Provider, l: &Ladder) -> String {
    let both = !l.cross.is_empty() || l.image.as_ref().is_some_and(|i| i.provider != provider);
    let mut acc = Vec::new();
    for p in [Provider::Claude, Provider::Codex] {
        if p == provider || both {
            acc.push((if p == Provider::Claude { "Claude" } else { "Codex" }, core.usage.get(p)));
        }
    }
    let refs: Vec<(&str, Option<&coool_core::usage::PlanUsage>)> = acc.iter().map(|(n, u)| (*n, u.as_ref())).collect();
    budget::snapshot(now_ms(), &refs, &load())
}

/// The machine's load now.
fn load() -> Load {
    let mut avg = [0f64; 3];
    // SAFETY: getloadavg writes at most 3 doubles into the array.
    let n = unsafe { libc::getloadavg(avg.as_mut_ptr(), 3) };
    let h = crate::motion::read();
    Load {
        load1: if n > 0 { avg[0] } else { 0.0 },
        cores: std::thread::available_parallelism().map(|n| n.get() as u32).unwrap_or(0),
        thermal: serde_json::to_value(h.thermal).ok().and_then(|v| v.as_str().map(str::to_string)).unwrap_or_default(),
        low_power: h.low_power,
        on_battery: h.on_battery,
        battery_pct: h.battery_pct,
    }
}

/// Binds the socket and serves connections on their own threads.
pub fn start(core: &Arc<Core>, app: &AppHandle, dir: &Path) -> Result<(), String> {
    let st = &core.ladder;
    let _ = st.app.set(app.clone());
    let _ = st.dir.set(dir.to_path_buf());
    std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    // One path per data folder, so a hosted chat's proxy finds the next launch of coool (device/mcp.rs).
    let (listener, path) = crate::device::mcp::bind_stable(dir, "ladder")?;
    let _ = st.socket.set(path);
    let core = core.clone();
    std::thread::Builder::new()
        .name("coool-ladder mcp".into())
        .spawn(move || {
            for conn in listener.incoming().flatten() {
                let c = core.clone();
                let _ = std::thread::Builder::new().name("coool-ladder conn".into()).spawn(move || serve(c, conn));
            }
        })
        .map_err(|e| e.to_string())?;
    // Read the CLIs' status once, off the launch path.
    let c2 = app.clone();
    std::thread::spawn(move || c2.state::<Arc<Core>>().ladder.refresh_status());
    Ok(())
}

/// Removes this process's socket and stops its lane helpers (on quit: they are this process's children).
pub fn cleanup(core: &Core) {
    if let Some(p) = core.ladder.socket.get() {
        let _ = std::fs::remove_file(p);
    }
    core.ladder.lanes.stop_all();
}

/// Runs in the chat's CLI as its `coool-ladder` MCP server process.
pub fn proxy() -> i32 {
    crate::device::mcp::proxy_with(SOCKET_ENV, TOKEN_ENV, SERVER_NAME)
}

fn serve(core: Arc<Core>, conn: UnixStream) {
    let mut out = match conn.try_clone() {
        Ok(c) => c,
        Err(_) => return,
    };
    let mut lines = BufReader::new(conn).lines();
    let Some(Ok(hello)) = lines.next() else { return };
    let Some(chat) = core.ladder.authorize(&hello) else {
        let _ = writeln!(out, "{}", json!({"jsonrpc":"2.0","id":null,"error":{"code":-32001,"message":"coool-ladder: unknown token"}}));
        return;
    };
    for line in lines {
        let Ok(line) = line else { break };
        if line.trim().is_empty() {
            continue;
        }
        let reply = match serde_json::from_str::<Value>(&line) {
            Ok(Value::Array(batch)) => {
                let r: Vec<Value> = batch.iter().filter_map(|m| handle(&core, chat, m)).collect();
                (!r.is_empty()).then_some(Value::Array(r))
            }
            Ok(m) => handle(&core, chat, &m),
            Err(e) => Some(json!({"jsonrpc":"2.0","id":null,"error":{"code":-32700,"message":format!("parse error: {e}")}})),
        };
        if let Some(r) = reply
            && writeln!(out, "{r}").and_then(|_| out.flush()).is_err()
        {
            break;
        }
    }
}

const INSTRUCTIONS: &str = "Ladder's planning tools (coool). Call `budget` before planning a job of several parts: your model, each account's plan and usage with reset times (Claude, Codex, OpenCode, Antigravity), the models on each provider with a relative cost, `route` (per role, the lanes ranked by room), image generation, machine load and the parallel cap. Call `can` before any image or cross-provider request and don't send it when it says no. `spawn` starts a helper the person can see: a full coool chat on Claude or Codex (its own worktree on request), or a one-shot OpenCode or Antigravity lane coool runs inside its wall; `wait` returns its last message or answer.";

fn tools() -> Value {
    json!([
        { "name": "budget", "description": "Plans, usage per limit window with reset times (Claude, Codex, OpenCode, Antigravity; \"usage unknown\" when a CLI can't say), models per provider with relative cost, `route`: per role the lanes ranked by room (use the first), image generation and video understanding availability, machine load, helpers running and the parallel cap now. Read it before planning a multi-part job.", "inputSchema": { "type": "object", "properties": {} } },
        { "name": "can", "description": "Preflight before a request: `image` (image generation through Codex), `video` (watching a video file through an Antigravity lane), `codex`, `claude`, `opencode` or `antigravity` (a cross-provider lane or helper). Returns ok, the reason (with the exact lane form when it names one), and what to do instead. Never send the request when ok is false.", "inputSchema": { "type": "object", "properties": { "what": { "type": "string", "enum": ["image", "video", "codex", "claude", "opencode", "antigravity"] } }, "required": ["what"] } },
        { "name": "spawn", "description": "Start a helper the person sees as your child and can stop. `claude` / `codex` (default: yours): a full coool chat; give a model at or below yours. `opencode` / `antigravity`: a one-shot lane coool runs inside its wall and the person watches live (no follow-ups); give a model that CLI lists (`budget`), read-only unless `write: true` and this chat may edit without asking. Give the whole brief. `worktree: true` gives it its own git worktree and branch (edits that must not collide; required for `write` while another helper runs in this folder). Refused past the depth or concurrency limit, when the provider can't take it, or when usage is under the reserve. Returns the helper id; collect its result with `wait`.", "inputSchema": { "type": "object", "properties": { "model": { "type": "string" }, "brief": { "type": "string" }, "provider": { "type": "string", "enum": ["claude", "codex", "opencode", "antigravity"] }, "worktree": { "type": "boolean" }, "write": { "type": "boolean", "description": "opencode / antigravity only: the lane may edit files in its folder" }, "title": { "type": "string" } }, "required": ["model", "brief"] } },
        { "name": "wait", "description": "Wait for your helpers (all running ones, or the ids given) to finish their turn, up to `timeout_s` (default 600). Returns each one's last message (a lane: its answer, exit status and, for a write run, the files it changed), whether it ended ok, and its worktree and branch.", "inputSchema": { "type": "object", "properties": { "helpers": { "type": "array", "items": { "type": "integer" } }, "timeout_s": { "type": "integer" } } } },
        { "name": "helpers", "description": "Your helpers (chats and lanes): id, provider, model, state, worktree.", "inputSchema": { "type": "object", "properties": {} } },
        { "name": "stop", "description": "Stop one of your helpers (a lane: its whole process).", "inputSchema": { "type": "object", "properties": { "helper": { "type": "integer" } }, "required": ["helper"] } }
    ])
}

fn handle(core: &Arc<Core>, chat: usize, m: &Value) -> Option<Value> {
    let method = m["method"].as_str().unwrap_or("");
    let id = m.get("id").cloned()?;
    let ok = |result: Value| Some(json!({"jsonrpc":"2.0","id":id,"result":result}));
    match method {
        "initialize" => ok(json!({
            "protocolVersion": m["params"]["protocolVersion"].as_str().unwrap_or("2025-06-18"),
            "capabilities": { "tools": { "listChanged": false } },
            "serverInfo": { "name": SERVER_NAME, "version": env!("CARGO_PKG_VERSION") },
            "instructions": INSTRUCTIONS,
        })),
        "ping" => ok(json!({})),
        "tools/list" => ok(json!({ "tools": tools() })),
        "tools/call" => {
            let name = m["params"]["name"].as_str().unwrap_or("");
            let r = match call(core, chat, name, &m["params"]["arguments"]) {
                Ok(v) => json!({ "content": [{ "type": "text", "text": if v.is_string() { v.as_str().unwrap_or("").to_string() } else { serde_json::to_string_pretty(&v).unwrap_or_default() } }] }),
                Err(e) => json!({ "content": [{ "type": "text", "text": e }], "isError": true }),
            };
            ok(r)
        }
        _ => Some(json!({"jsonrpc":"2.0","id":id,"error":{"code":-32601,"message":format!("method not found: {method}")}})),
    }
}

/// One tool call for `chat` (also what the self-test calls directly).
pub fn call(core: &Arc<Core>, chat: usize, name: &str, a: &Value) -> Result<Value, String> {
    let st = &core.ladder;
    match name {
        "budget" => {
            let (i, _, _) = st.inputs(core, chat)?;
            Ok(budget::report(&i))
        }
        "can" => {
            let what = a["what"].as_str().unwrap_or("");
            let lane = Lane::parse(what).ok_or_else(|| format!("can: unknown `what` {what:?} (image, video, codex, claude, opencode or antigravity)"))?;
            let (i, _, _) = st.inputs(core, chat)?;
            Ok(serde_json::to_value(budget::preflight(&i, lane)).unwrap_or_default())
        }
        "spawn" => match a["provider"].as_str().and_then(lanehelper::lane_cli) {
            Some(cli) => lanehelper::spawn(core, chat, cli, a),
            None => spawn(core, chat, a),
        },
        "wait" => wait(core, chat, a),
        "helpers" => {
            poll(core);
            // Lock order everywhere: the hub, then the helpers.
            let hub = core.hub.lock().unwrap();
            let h = st.helpers.lock().unwrap();
            let list: Vec<Value> = h
                .iter()
                .filter(|(_, x)| x.parent == chat)
                .map(|(id, x)| json!({ "helper": id, "provider": x.provider.label(), "model": x.model, "title": x.title, "state": if x.done.is_some() { "done" } else if hub.chat(*id).is_some_and(|c| c.is_running()) { "running" } else { "ended" }, "worktree": x.worktree.as_ref().map(|w| &w.0), "branch": x.worktree.as_ref().map(|w| &w.1) }))
                .collect();
            drop((h, hub));
            Ok(Value::Array(list.into_iter().chain(st.lanes.listed(chat)).collect()))
        }
        "stop" => {
            let hid = a["helper"].as_u64().ok_or("stop: `helper` is required")? as usize;
            if lanehelper::Lanes::is_lane(hid) {
                if !st.lanes.owned_by(chat, hid) {
                    return Err(format!("stop: helper {hid} is not one of yours"));
                }
                return Ok(json!(if st.lanes.stop(hid) { format!("helper {hid} stopped (its whole process)") } else { format!("helper {hid} had already ended") }));
            }
            st.owns(chat, &[hid]).map_err(|e| format!("stop: {e}"))?;
            core.with_chat(hid, |c| {
                c.stop();
                Ok(())
            })?;
            Ok(json!(format!("helper {hid} stopped")))
        }
        _ => Err(format!("unknown tool {name}")),
    }
}

/// Claude Platform: a helper bills the same account as the chat that started it ("subscription" for none).
fn launched_account(core: &Core, chat: usize) -> Option<String> {
    let a = core.hub.lock().unwrap().chat(chat).and_then(|c| c.info().account);
    Some(a.unwrap_or_else(|| coool_core::platform::SUBSCRIPTION.to_string()))
}

fn spawn(core: &Arc<Core>, chat: usize, a: &Value) -> Result<Value, String> {
    let st = &core.ladder;
    let brief = a["brief"].as_str().unwrap_or("").trim().to_string();
    if brief.is_empty() {
        return Err("spawn: `brief` is required (the whole of what the helper knows)".into());
    }
    let provider = match a["provider"].as_str() {
        None => None,
        Some("claude") => Some(Provider::Claude),
        Some("codex") => Some(Provider::Codex),
        Some(p) => return Err(format!("spawn: unknown provider {p:?} (claude, codex, opencode or antigravity)")),
    };
    let req = SpawnReq { provider, model: a["model"].as_str().unwrap_or("").to_string() };
    let _one = st.spawning.lock().unwrap();
    let (i, launched, mode) = st.inputs(core, chat)?;
    let plan = budget::spawn_check(&i, &req, &Caller { mode, allow_bypass: launched.ladder.bypass_helpers })?;
    let title = a["title"].as_str().map(str::to_string).unwrap_or_else(|| brief.lines().next().unwrap_or("").chars().take(60).collect());
    let n = st.helpers.lock().unwrap().len() + 1;
    let worktree = if a["worktree"].as_bool() == Some(true) { Some(make_worktree(st, &launched.cwd, chat, n)?) } else { None };
    let cwd = worktree.as_ref().map(|w| w.0.clone()).unwrap_or_else(|| launched.cwd.clone());
    let ladder = child_ladder(&launched, &plan, chat);
    let opts = ChatOptions { provider: plan.provider, cwd, resume: None, model: Some(plan.model.clone()), permission_mode: Some(plan.permission_mode.clone()), ladder: Some(ladder), context: launched.context.clone(), account: launched_account(core, chat), fork: None };
    let app = st.app.get().ok_or("coool-ladder: not ready")?;
    let id = crate::start_chat_with(app, core, opts)?;
    st.helpers.lock().unwrap().insert(id, Helper { parent: chat, depth: plan.depth, provider: plan.provider, model: plan.model.clone(), title: title.clone(), worktree: worktree.clone(), started: Instant::now(), seq: 0, sent: false, last_text: String::new(), done: None, collected: false });
    // APP_SPEC "Project file": a new worktree of a project with a coool.json gets its setup before the helper's first
    // turn, on a thread so `spawn` answers at once; a failure or a skip reaches the helper as one line above its brief.
    let setup: Option<&(String, String)> = worktree.as_ref().filter(|w| crate::projectfile::main_root(Path::new(&w.0)).is_some_and(|r| r.join(crate::projectfile::FILE).exists()));
    let has_setup = setup.is_some();
    if let Some(w) = setup {
        save_meta(core, id);
        let (core, path) = (core.clone(), PathBuf::from(&w.0));
        std::thread::Builder::new()
            .name("coool-ladder setup".into())
            .spawn(move || {
                let o = crate::projectfile::setup(&path);
                let brief = match o.note {
                    Some(n) => format!("{n}\n\n{brief}"),
                    None => brief,
                };
                send_brief(&core, id, &brief);
            })
            .map_err(|e| e.to_string())?;
    } else {
        core.with_chat(id, |c| c.send_with(&brief, &[]))?;
        if let Some(h) = st.helpers.lock().unwrap().get_mut(&id) {
            h.sent = true;
        }
        save_meta(core, id);
        core.kick();
    }
    Ok(json!({
        "helper": id,
        "provider": plan.provider.label(),
        "model": plan.model,
        "permission_mode": plan.permission_mode,
        "depth": plan.depth,
        "worktree": worktree.as_ref().map(|w| &w.0),
        "branch": worktree.as_ref().map(|w| &w.1),
        "setup": has_setup.then_some("the project's coool.json setup runs in the worktree first; the brief follows it"),
        "next": "collect its result with `wait`",
    }))
}

/// Sends a helper its brief once its worktree's setup is done (a helper stopped meanwhile gets nothing).
fn send_brief(core: &Arc<Core>, id: usize, brief: &str) {
    if core.with_chat(id, |c| c.send_with(brief, &[])).is_err() {
        return;
    }
    if let Some(h) = core.ladder.helpers.lock().unwrap().get_mut(&id) {
        h.sent = true;
    }
    save_meta(core, id);
    core.kick();
}

/// Keeps a helper's record with its chat in the chat host, so the app knows it again after a relaunch (APP_SPEC
/// "Chats that outlive the app"); read back by [`State::adopt`]. No-op for a chat of this process.
fn save_meta(core: &Core, id: usize) {
    let meta = {
        let h = core.ladder.helpers.lock().unwrap();
        let Some(x) = h.get(&id) else { return };
        json!({"app_id": id, "helper": {"parent": x.parent, "depth": x.depth, "model": x.model, "title": x.title, "worktree": x.worktree.as_ref().map(|w| &w.0), "branch": x.worktree.as_ref().map(|w| &w.1), "collected": x.collected}})
    };
    if let Some(c) = core.hub.lock().unwrap().chat(id) {
        c.set_meta(meta);
    }
}

/// The helper's own Ladder: the caller's, one level deeper, with only the tiers at or below the helper's model.
fn child_ladder(l: &Launched, plan: &budget::SpawnPlan, parent: usize) -> Ladder {
    let mut c = l.ladder.clone();
    let (own, other) = if plan.provider == l.provider { (c.tiers.clone(), c.cross.clone()) } else { (c.cross.clone(), c.tiers.clone()) };
    let other_p = match plan.provider {
        Provider::Claude => Provider::Codex,
        Provider::Codex => Provider::Claude,
    };
    c.tiers = own.into_iter().filter(|t| coool_core::ladder::rank(plan.provider, &t.model) <= coool_core::ladder::rank(plan.provider, &plan.model)).collect();
    c.cross = other.into_iter().filter(|t| budget::within(plan.provider, &plan.model, other_p, &t.model)).collect();
    c.lead = plan.model.clone();
    c.helper = Some(HelperOf { parent, depth: plan.depth });
    c.swarm = false;
    c.tools = true;
    c
}

/// `git worktree add` of the caller's repository into coool's helper folder, on a new branch.
fn make_worktree(st: &State, cwd: &str, chat: usize, n: usize) -> Result<(String, String), String> {
    make_worktree_in(&st.dir.get().cloned().ok_or("coool-ladder: no data folder")?.join("helpers"), cwd, chat, n)
}

/// The same, under `base`.
fn make_worktree_in(base: &Path, cwd: &str, chat: usize, n: usize) -> Result<(String, String), String> {
    if coool_core::project::in_engine_data(Path::new(cwd)) {
        return Err("spawn: coool doesn't run git inside a 3D engine's data folder (.davids)".into());
    }
    let top = run(Command::new("git").args(["-C", cwd, "rev-parse", "--show-toplevel"]), Duration::from_secs(10)).map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).ok_or("spawn: `worktree` needs the project to be a git repository")?;
    let name = Path::new(&top).file_name().map(|s| s.to_string_lossy().into_owned()).unwrap_or_else(|| "project".into());
    let stamp = now_ms() % 1_000_000;
    let path = base.join(format!("{name}-{chat}-{n}-{stamp}"));
    let branch = format!("coool-helper/{chat}-{n}-{stamp}");
    std::fs::create_dir_all(base).map_err(|e| e.to_string())?;
    let out = Command::new("git").args(["-C", &top, "worktree", "add", "-q", "-b", &branch]).arg(&path).arg("HEAD").output().map_err(|e| e.to_string())?;
    if !out.status.success() {
        return Err(format!("spawn: git worktree add failed: {}", String::from_utf8_lossy(&out.stderr).trim()));
    }
    Ok((path.to_string_lossy().into_owned(), branch))
}

/// Reads the helpers' new events: their last top-level message and whether their turn ended.
fn poll(core: &Core) {
    let st = &core.ladder;
    let ids: Vec<(usize, u64)> = st.helpers.lock().unwrap().iter().filter(|(_, h)| h.done.is_none() && h.sent).map(|(id, h)| (*id, h.seq)).collect();
    for (id, seq) in ids {
        let (evs, next, running) = {
            let hub = core.hub.lock().unwrap();
            // The person is restarting this helper: its exit isn't its end (read on once it runs again).
            if hub.is_restarting(id) {
                continue;
            }
            match hub.chat(id) {
                Some(c) => {
                    let h = c.handle();
                    let (e, n) = h.events_since(seq);
                    (e, n, h.is_running())
                }
                None => (Vec::new(), seq, false),
            }
        };
        let mut hs = st.helpers.lock().unwrap();
        let Some(h) = hs.get_mut(&id) else { continue };
        h.seq = next;
        for e in evs {
            match e.kind {
                ChatEventKind::AssistantMessage { text, parent_tool_id: None, .. } if !text.trim().is_empty() => h.last_text = text,
                ChatEventKind::TurnEnd { ok, .. } => h.done = Some((ok, h.last_text.clone())),
                ChatEventKind::Exited { .. } if h.done.is_none() => h.done = Some((false, format!("(the helper exited) {}", h.last_text))),
                // The person restarted the helper itself (the exit and the restart read together): it goes on.
                ChatEventKind::Restarted if h.done.as_ref().is_some_and(|d| d.1.starts_with("(the helper exited)")) => h.done = None,
                _ => {}
            }
        }
        if h.done.is_none() && !running {
            h.done = Some((false, format!("(the helper is no longer running) {}", h.last_text)));
        }
    }
}

fn wait(core: &Arc<Core>, chat: usize, a: &Value) -> Result<Value, String> {
    let st = &core.ladder;
    // Lane helpers (OpenCode, Antigravity) are waited for alongside the chats.
    let (lanes, mine): (Vec<usize>, Vec<usize>) = match a["helpers"].as_array() {
        Some(ids) => {
            let ids: Vec<usize> = ids.iter().filter_map(|v| v.as_u64().map(|x| x as usize)).collect();
            let (lanes, chats): (Vec<usize>, Vec<usize>) = ids.into_iter().partition(|i| lanehelper::Lanes::is_lane(*i));
            if let Some(bad) = lanes.iter().find(|i| !st.lanes.owned_by(chat, **i)) {
                return Err(format!("wait: helper {bad} is not one of yours"));
            }
            st.owns(chat, &chats).map_err(|e| format!("wait: {e}"))?;
            (lanes, chats)
        }
        None => (st.lanes.uncollected(chat), st.helpers.lock().unwrap().iter().filter(|(_, h)| h.parent == chat && !h.collected).map(|(id, _)| *id).collect()),
    };
    if mine.is_empty() && lanes.is_empty() {
        return Ok(json!("no helpers to wait for"));
    }
    let limit = Duration::from_secs(a["timeout_s"].as_u64().unwrap_or(600).clamp(1, WAIT_MAX_S));
    let t0 = Instant::now();
    loop {
        poll(core);
        let all = {
            let h = st.helpers.lock().unwrap();
            mine.iter().all(|i| h.get(i).is_some_and(|x| x.done.is_some()))
        } && lanes.iter().all(|i| st.lanes.is_done(*i));
        if all || t0.elapsed() >= limit {
            break;
        }
        std::thread::sleep(Duration::from_millis(500));
    }
    let mut out = Vec::new();
    let mut finished = Vec::new();
    {
        let mut h = st.helpers.lock().unwrap();
        for i in &mine {
            let Some(x) = h.get_mut(i) else { continue };
            let (state, ok, text) = match &x.done {
                Some((ok, t)) => ("done", Some(*ok), t.clone()),
                None => ("running", None, String::new()),
            };
            if x.done.is_some() {
                x.collected = true;
                finished.push(*i);
            }
            let text: String = if text.chars().count() > RESULT_MAX { format!("{}… (clipped)", text.chars().take(RESULT_MAX).collect::<String>()) } else { text };
            out.push(json!({ "helper": i, "state": state, "ok": ok, "model": x.model, "seconds": x.started.elapsed().as_secs(), "result": text, "worktree": x.worktree.as_ref().map(|w| &w.0), "branch": x.worktree.as_ref().map(|w| &w.1) }));
        }
    }
    // A finished helper's process ends once its result is collected; its session stays in the sidebar.
    for &i in &finished {
        save_meta(core, i);
    }
    for i in finished {
        let _ = core.with_chat(i, |c| {
            if c.info().state == ChatState::Idle {
                c.stop();
            }
            Ok(())
        });
    }
    out.extend(lanes.iter().filter_map(|i| st.lanes.result(*i)));
    Ok(Value::Array(out))
}

/// The Ladder status for Settings and the composer chip: the CLIs, image generation and Codex's models.
#[tauri::command(async)]
pub fn ladder_status(core: tauri::State<'_, Arc<Core>>) -> Status {
    core.ladder.status(true)
}

/// The usage views' refresh button for a helper-only plan: `cli` is `opencode` or `antigravity` ([`State::refresh_cli`]).
#[tauri::command(async)]
pub fn ladder_refresh(core: tauri::State<'_, Arc<Core>>, cli: String) -> Result<Status, String> {
    use coool_core::ladder::LaneCli;
    let c = match cli.as_str() {
        "opencode" => LaneCli::Opencode,
        "antigravity" => LaneCli::Antigravity,
        other => return Err(format!("no refresh for {other:?}")),
    };
    Ok(core.ladder.refresh_cli(c))
}

#[cfg(test)]
mod tests {
    use super::*;
    use coool_core::ladder::{Role, Tier};

    fn helper(parent: usize) -> Helper {
        Helper { parent, depth: 1, provider: Provider::Claude, model: "haiku".into(), title: "t".into(), worktree: None, started: Instant::now(), seq: 0, sent: true, last_text: String::new(), done: None, collected: false }
    }

    fn opts(tools: bool) -> ChatOptions {
        ChatOptions { provider: Provider::Claude, cwd: "/p".into(), resume: None, model: Some("sonnet".into()), permission_mode: None, ladder: Some(Ladder { tools, ..Default::default() }), context: None, account: None, fork: None }
    }

    #[test]
    fn server_only_with_tools_and_token_only_in_env() {
        let st = State::default();
        assert!(st.server_for(1, &opts(true)).is_none(), "no socket yet");
        let _ = st.socket.set(PathBuf::from("/tmp/x.sock"));
        assert!(st.server_for(1, &opts(false)).is_none(), "tools off");
        assert!(st.server_for(1, &ChatOptions { ladder: None, ..opts(true) }).is_none(), "Ladder off");
        let s = st.server_for(1, &opts(true)).unwrap();
        assert_eq!(s.name, "coool-ladder");
        assert_eq!(s.args, vec![PROXY_FLAG.to_string()]);
        let token = s.env.iter().find(|(k, _)| k == TOKEN_ENV).unwrap().1.clone();
        assert_eq!(token.len(), 32);
        assert!(!s.args.iter().any(|a| a.contains(&token)));
        // Only that token opens that chat.
        assert_eq!(st.authorize(&json!({ "token": token }).to_string()), Some(1));
        assert_eq!(st.authorize(&json!({ "token": "guess" }).to_string()), None);
        assert_eq!(st.authorize("not json"), None);
        assert_eq!(st.authorize("{}"), None);
        // Each launch gets its own.
        let t2 = st.server_for(2, &opts(true)).unwrap().env.iter().find(|(k, _)| k == TOKEN_ENV).unwrap().1.clone();
        assert_ne!(t2, token);
        assert_eq!(st.authorize(&json!({ "token": t2 }).to_string()), Some(2));
    }

    #[test]
    fn a_refresh_press_soon_after_a_read_reads_nothing() {
        assert!(refresh_due(0, 1_000), "never read");
        assert!(!refresh_due(10_000, 10_000 + REFRESH_GAP_MS - 1));
        assert!(refresh_due(10_000, 10_000 + REFRESH_GAP_MS));
    }

    #[test]
    fn opencode_go_limits_are_asked_only_when_on_signed_in_and_not_too_often() {
        let go = budget::Cli { installed: true, version: Some("1.17.18".into()), logged_in: Some(true), plan: Some("OpenCode Go".into()) };
        let t = 1_000_000_000;
        // Off, not installed, not signed in, sign-in unknown: never asked (and nothing shown).
        assert_eq!(go_limits_due(false, &go, 0, t, OPENCODE_LIMITS_GAP_MS), None);
        assert_eq!(go_limits_due(true, &budget::Cli::default(), 0, t, OPENCODE_LIMITS_GAP_MS), None);
        assert_eq!(go_limits_due(true, &budget::Cli { logged_in: Some(false), ..go.clone() }, 0, t, OPENCODE_LIMITS_GAP_MS), None);
        assert_eq!(go_limits_due(true, &budget::Cli { logged_in: None, ..go.clone() }, 0, t, OPENCODE_LIMITS_GAP_MS), None);
        // Never asked: now. In the background at most every few minutes; the refresh button every few seconds.
        assert_eq!(go_limits_due(true, &go, 0, t, OPENCODE_LIMITS_GAP_MS), Some(true));
        assert_eq!(go_limits_due(true, &go, t, t + OPENCODE_LIMITS_GAP_MS - 1, OPENCODE_LIMITS_GAP_MS), Some(false));
        assert_eq!(go_limits_due(true, &go, t, t + OPENCODE_LIMITS_GAP_MS, OPENCODE_LIMITS_GAP_MS), Some(true));
        assert_eq!(go_limits_due(true, &go, t, t + REFRESH_GAP_MS - 1, REFRESH_GAP_MS), Some(false));
        assert_eq!(go_limits_due(true, &go, t, t + REFRESH_GAP_MS, REFRESH_GAP_MS), Some(true));
        assert!(OPENCODE_LIMITS_GAP_MS >= 60_000);
    }

    #[test]
    fn turning_opencode_go_limits_off_forgets_them_and_a_failure_replaces_the_windows() {
        let st = State::default();
        let w = coool_core::opencode_go::parse_usage(r#"{"usage":{"weekly":{"status":"ok","percent":20,"resetsAt":"2026-11-23T00:00:00Z"}}}"#, 1).unwrap();
        {
            let mut s = st.status.lock().unwrap();
            State::apply_go_limits(&mut s, GoLimits::Read(Ok(w)));
            assert_eq!(s.opencode_usage.as_ref().map(Vec::len), Some(1));
            State::apply_go_limits(&mut s, GoLimits::Keep);
            assert!(s.opencode_usage.is_some());
        }
        st.set_opencode_limits(false);
        let s = st.status.lock().unwrap().clone();
        assert!(s.opencode_usage.is_none() && s.opencode_usage_error.is_none() && !s.opencode_limits);
        // Off: the key is never read, whatever the gap.
        assert_eq!(st.go_limits(&budget::Cli { installed: true, logged_in: Some(true), ..Default::default() }, 0), GoLimits::Clear);
        let mut s = s;
        State::apply_go_limits(&mut s, GoLimits::Read(Err(coool_core::opencode_go::Failure::Refused.line())));
        assert!(s.opencode_usage.is_none() && s.opencode_usage_error.as_deref().is_some_and(|e| e.contains("opencode auth login")));
        let st = State::default();
        st.status.lock().unwrap().antigravity_checked_ms = now_ms();
        let s = st.refresh_cli(coool_core::ladder::LaneCli::Antigravity);
        assert!(!s.antigravity.installed && st.pressed.lock().unwrap().is_empty(), "read a moment ago: no `agy` call");
        // Only OpenCode and Antigravity have the button.
        let s = st.refresh_cli(coool_core::ladder::LaneCli::Codex);
        assert!(!s.codex.installed && st.pressed.lock().unwrap().is_empty());
    }

    #[test]
    fn a_restart_replaces_what_budget_and_can_answer_from() {
        let st = State::default();
        let _ = st.socket.set(PathBuf::from("/tmp/x.sock"));
        let token = st.server_for(4, &opts(true)).unwrap().env.iter().find(|(k, _)| k == TOKEN_ENV).unwrap().1.clone();
        assert!(st.chats.lock().unwrap()[&4].ladder.wall.is_empty(), "launched by an older coool: no wall");
        let renewed = Ladder { tools: true, wall: "'/x/coool' --coool-lane-wall".into(), first: "bulk to Antigravity `gemini-4-hydrogen-medium`".into(), ..Default::default() };
        st.relaunched(4, &ChatOptions { model: Some("opus".into()), ladder: Some(renewed.clone()), ..opts(true) });
        let l = st.chats.lock().unwrap()[&4].clone();
        assert_eq!((l.ladder, l.model.as_deref()), (renewed, Some("opus")));
        assert_eq!(st.authorize(&json!({ "token": token }).to_string()), Some(4), "the same token goes on");
        // A chat without the server, or with Ladder off: nothing is added.
        st.relaunched(9, &opts(true));
        assert!(!st.chats.lock().unwrap().contains_key(&9));
        st.relaunched(4, &ChatOptions { ladder: None, ..opts(true) });
        assert!(st.chats.lock().unwrap()[&4].ladder.tools);
    }

    #[test]
    fn a_chat_only_touches_its_own_helpers() {
        let st = State::default();
        st.helpers.lock().unwrap().insert(10, helper(1));
        st.helpers.lock().unwrap().insert(11, helper(2));
        assert!(st.owns(1, &[10]).is_ok());
        assert!(st.owns(1, &[10, 11]).unwrap_err().contains("11 is not one of yours"));
        assert!(st.owns(2, &[99]).is_err());
        let row = st.helper_row(10).unwrap();
        assert_eq!((row.parent, row.depth, row.done), (1, 1, false));
        assert!(st.helper_row(1).is_none());
    }

    #[test]
    fn child_ladder_is_one_deeper_and_never_above_the_helper() {
        let l = Launched {
            provider: Provider::Claude,
            cwd: "/p".into(),
            model: Some("opus".into()),
            context: None,
            ladder: Ladder {
                tiers: vec![Tier { role: Role::Same, model: "opus".into(), label: String::new() }, Tier { role: Role::Mid, model: "sonnet".into(), label: String::new() }, Tier { role: Role::Small, model: "haiku".into(), label: String::new() }],
                cross: vec![Tier { role: Role::Exec, model: "gpt-6.2-sol".into(), label: String::new() }, Tier { role: Role::Bulk, model: "gpt-6-luna".into(), label: String::new() }],
                tools: true,
                ..Default::default()
            },
        };
        let plan = budget::SpawnPlan { provider: Provider::Claude, model: "sonnet".into(), permission_mode: "default".into(), depth: 1 };
        let c = child_ladder(&l, &plan, 7);
        assert_eq!(c.tiers.iter().map(|t| t.model.as_str()).collect::<Vec<_>>(), ["sonnet", "haiku"]);
        assert_eq!(c.cross.iter().map(|t| t.model.as_str()).collect::<Vec<_>>(), ["gpt-6-luna"], "Sonnet doesn't get Codex's top");
        assert_eq!(c.helper, Some(HelperOf { parent: 7, depth: 1 }));
        assert!(!c.swarm);
        // A Codex helper of a Claude lead: Codex tiers become its own, Claude's its cross lanes.
        let plan = budget::SpawnPlan { provider: Provider::Codex, model: "gpt-6-luna".into(), permission_mode: "untrusted".into(), depth: 1 };
        let c = child_ladder(&l, &plan, 7);
        assert_eq!(c.tiers.iter().map(|t| t.model.as_str()).collect::<Vec<_>>(), ["gpt-6-luna"]);
        assert!(c.cross.is_empty(), "Luna is below every Claude model");
    }

    #[test]
    fn opencode_auth_and_models_are_read_from_its_own_output() {
        let auth = "\u{1b}[0m\n\u{250c}  Credentials \u{1b}[90m~/.local/share/opencode/auth.json\n\u{2502}\n\u{25cf}  OpenCode Go \u{1b}[90mapi\n\u{2502}\n\u{2514}  1 credentials\n";
        assert_eq!(parse_opencode_auth(auth), vec!["OpenCode Go".to_string()]);
        assert!(parse_opencode_auth("\u{2514}  0 credentials").is_empty());
        let models = parse_opencode_models("opencode-go/kimi-k2.6\nopencode-go/glm-5.2\nopencode-go/kimi-k3-contributor\nsome warning line\nopencode/other\n");
        assert_eq!(models.iter().map(|m| m.id.as_str()).collect::<Vec<_>>(), ["opencode-go/kimi-k2.6", "opencode-go/glm-5.2"]);
        assert_eq!(version_of("opencode 1.17.18"), Some("1.17.18".into()));
        assert_eq!(version_of("1.17.18\n"), Some("1.17.18".into()));
    }

    #[test]
    fn agy_models_and_sign_in_words_are_read_loosely() {
        let m = parse_agy_models("Available models:\n  gemini-4-neon-xhigh   Gemini 4 Neon (default)\n  \u{1b}[2mgemini-4-hydrogen-medium\u{1b}[0m, gemini-3.8-flash.\n  claude-opus-5-5-thinking\n  gemini-4-neon-xhigh\n");
        assert_eq!(m.iter().map(|x| x.id.as_str()).collect::<Vec<_>>(), ["gemini-4-neon-xhigh", "gemini-4-hydrogen-medium", "gemini-3.8-flash"]);
        assert!(parse_agy_models("gemini- Gemini 4 Neon").is_empty());
        assert!(says_signed_out("Error: authentication required. Run `agy` to sign in."));
        assert!(!says_signed_out("network unreachable"));
    }

    /// A real `budget` answer from this Mac, for the docs: the CLIs' real status (their own commands), the usage
    /// coool reads from files (probes off: nothing is spent), the real load, and an Opus lead's lanes as Settings
    /// would build them. `cargo test --lib real_budget -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn real_budget_report() {
        crate::env::adopt_login_path();
        let mut mon = coool_core::usage::UsageMonitor::new();
        mon.set_probes(false);
        mon.tick();
        std::thread::sleep(Duration::from_secs(4));
        let t = |role: Role, model: &str, label: &str| Tier { role, model: model.into(), label: label.into() };
        let oc = opencode_models();
        let pick = |pre: &str| oc.iter().map(|m| m.id.clone()).filter(|id| id.starts_with(pre) && !id.contains("flash") && !id.contains("free")).max_by(|a, b| a.cmp(b));
        let ladder = Ladder {
            lead: "Opus 5.5".into(),
            tiers: vec![t(Role::Same, "opus", "Opus 5.5"), t(Role::Mid, "sonnet", "Sonnet 5.5"), t(Role::Small, "haiku", "Haiku 5.5"), t(Role::Bulk, "haiku", "Haiku 5.5")],
            cross: vec![t(Role::Peer, "gpt-6.2-astra", "GPT-6.2-Astra"), t(Role::Exec, "gpt-6.2-sol", "GPT-6.2-Sol"), t(Role::Bulk, "gpt-6-luna", "GPT-6-Luna")],
            extra: vec![
                coool_core::ladder::ExtraLanes {
                    cli: coool_core::ladder::LaneCli::Opencode,
                    tiers: vec![t(Role::Peer, &pick("opencode-go/kimi").unwrap_or_default(), ""), t(Role::Exec, &pick("opencode-go/deepseek").unwrap_or_default(), ""), t(Role::Bulk, &pick("opencode-go/glm").unwrap_or_default(), "")],
                },
                coool_core::ladder::ExtraLanes { cli: coool_core::ladder::LaneCli::Antigravity, tiers: vec![t(Role::Peer, "gemini-4-neon-xhigh", "Gemini 4 Neon"), t(Role::Bulk, "gemini-4-hydrogen-medium", "Gemini 4 Hydrogen")] },
            ],
            wall: crate::lanewall::prefix(),
            tools: true,
            ..Default::default()
        };
        let codex = cli_status(Provider::Codex);
        let (antigravity, _, agy_usage) = agy_status();
        let i = Inputs {
            now_ms: now_ms(),
            provider: Provider::Claude,
            model: "claude-opus-5-5".into(),
            ladder: ladder.clone(),
            claude: cli_status(Provider::Claude),
            image: ImageCap::default(),
            codex,
            opencode: opencode_status(),
            antigravity,
            usage_claude: mon.get(Provider::Claude),
            usage_codex: mon.get(Provider::Codex),
            usage_antigravity: agy_usage.unwrap_or_default(),
            opencode_spend: opencode_spend(),
            usage_opencode: Vec::new(),
            opencode_usage_error: None,
            ffmpeg: crate::env::which("ffmpeg").is_some(),
            load: load(),
            running: 0,
            reserve: ladder.reserve,
        };
        println!("BUDGET {}", serde_json::to_string_pretty(&budget::report(&i)).unwrap());
        println!("FIRST {}", budget::first_choices(&i));
        for what in ["opencode", "antigravity", "gemini", "codex", "video"] {
            println!("CAN {what} {}", serde_json::to_string(&budget::preflight(&i, Lane::parse(what).unwrap())).unwrap());
        }
    }
}
