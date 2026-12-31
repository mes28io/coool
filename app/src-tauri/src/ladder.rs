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
//! `agy models`, `agy usage --json`), none of which sends a prompt or reads a credential file. Antigravity runs only on
//! coool's own sign-in (APP_SPEC "Ladder 3.15", [`coool_core::agyhome`]): not signed in while that is missing (its
//! token file's presence, never its contents; nothing else is called), else signed in when `agy usage` or `agy models`
//! answers, not signed in when either says authentication is required, else unknown. The image check is cached per Codex version in coool's data
//! folder, so a Codex update is re-checked once.
//!
//! The one exception, allowed by the person and switchable in Settings > Usage: OpenCode Go's limits, which no CLI
//! command prints, are asked of opencode.ai with the `opencode-go` key from OpenCode's own auth file
//! ([`coool_core::opencode_go`], which keeps the key to that one request). Only here, only on the status's own refresh
//! (at most every [`coool_core::usage_sched`]'s wait) or the usage views' refresh button (at most every [`REFRESH_GAP_MS`]),
//! only when OpenCode says it is signed in to OpenCode Go, never in a self-test, and never from a lane or the lane
//! wall (those are other processes; nothing there calls this).

use crate::Core;
use coool_core::chat::{ChatEventKind, ChatOptions, ChatState, McpServer, ModelOption};
use coool_core::ladder::budget::{self, Caller, ImageCap, Inputs, Lane, Load, SpawnReq};
use coool_core::ladder::caps::{self, Book, Overrides, ProbeRun};
use coool_core::ladder::{HelperOf, LaneCli, Ladder};
use coool_core::model::Provider;
use serde::Serialize;
use serde_json::{Value, json};
use std::collections::HashMap;
use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};
use tauri::{AppHandle, Emitter, Manager};

/// `spawn` on OpenCode and Antigravity: a lane coool runs and shows as the lead's child.
pub mod asks;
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
/// A helper blocked on the person this long ends a `wait` early (so a quick approval doesn't interrupt it).
const NEEDS_YOU_GRACE_MS: u64 = 20_000;
/// What `wait` tells the lead to do about a helper that needs the person.
const NEEDS_YOU_NEXT: &str = "This helper is blocked until the person answers it (in your chat or its own). Tell the person in one plain sentence what it asks and whether it looks safe (`risk`), then call `wait` again: it returns when the request is answered and the helper finishes, asks something new, or times out.";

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
    /// Its folder (for the risk of what it asks).
    cwd: String,
    /// What it waits on the person for now (permission requests, questions), oldest first.
    asking: Vec<asks::Ask>,
    /// The requests a `wait` already told its lead about: they don't end the next `wait` again.
    reported: Vec<String>,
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
    /// OpenCode Go's 5-hour, weekly and monthly limits from opencode.ai; None: not read (not signed in, or the
    /// reading failed).
    pub opencode_usage: Option<Vec<coool_core::usage::UsageWindow>>,
    /// Why the last reading of OpenCode Go's limits failed (a plain line, never the key).
    pub opencode_usage_error: Option<String>,
    /// `ffmpeg` is on the login PATH (`can video`'s alternative when no Antigravity lane can watch it).
    pub ffmpeg: bool,
    /// The device pilot has its model decider (Claude Haiku on coool's Anthropic API key; `has_api_key` never reads
    /// the key itself), for `route`'s computer-use fallback.
    #[serde(default)]
    pub pilot_key: bool,
    /// What `codex debug models` says of each listed model (input modalities, context window).
    #[serde(default)]
    pub codex_listed: Vec<(String, caps::Listed)>,
    /// What `opencode models opencode-go --verbose` says of each model (inputs, context, price).
    #[serde(default)]
    pub opencode_listed: Vec<(String, caps::Listed)>,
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

/// What to do with OpenCode Go's limits on a status read.
#[derive(Debug, PartialEq)]
enum GoLimits {
    /// Asked too recently: keep what is there.
    Keep,
    /// Not installed or not signed in to OpenCode Go: nothing to show.
    Clear,
    /// The reading (its windows, or why it failed).
    Read(Result<Vec<coool_core::usage::UsageWindow>, String>),
}

/// Whether OpenCode Go's limits may be asked for now: allowed (not a self-test), OpenCode signed in to Go, and the last ask at least `gap`
/// ago (`last`: when it was last asked, 0 never). None: not at all (nothing to show).
fn go_limits_due(on: bool, cli: &budget::Cli, last: u64, now: u64, gap: u64) -> Option<bool> {
    if !on || !cli.installed || cli.logged_in != Some(true) {
        return None;
    }
    Some(last == 0 || now.saturating_sub(last) >= gap)
}

/// Runs one read at a time: a caller that arrives while one runs waits for it and returns without reading again,
/// so it sees that read's result (never a stale value while a first read is in flight).
#[derive(Default)]
struct SingleFlight {
    lock: Mutex<()>,
    done: std::sync::atomic::AtomicU64,
}

impl SingleFlight {
    /// Returns whether this call did the read.
    fn run(&self, read: impl FnOnce()) -> bool {
        let seen = self.done.load(Ordering::SeqCst);
        let _g = self.lock.lock().unwrap_or_else(|e| e.into_inner());
        if self.done.load(Ordering::SeqCst) != seen {
            return false;
        }
        read();
        self.done.fetch_add(1, Ordering::SeqCst);
        true
    }
}

/// When each helper-only CLI's usage was last read, and what failed ([`coool_core::usage_sched::Track`]).
#[derive(Default)]
struct AutoUsage {
    /// The first time anything asked (about app start).
    started_ms: u64,
    opencode: coool_core::usage_sched::Track,
    antigravity: coool_core::usage_sched::Track,
    /// The newest end of a lane helper on OpenCode, on Antigravity, already acted on.
    lane_seen: (u64, u64),
}

impl AutoUsage {
    fn track(&mut self, cli: LaneCli) -> Option<&mut coool_core::usage_sched::Track> {
        match cli {
            LaneCli::Opencode => Some(&mut self.opencode),
            LaneCli::Antigravity => Some(&mut self.antigravity),
            _ => None,
        }
    }
}

/// Antigravity's read goes into the status: a reading that failed keeps the last good limits (and their time, so
/// "Updated … ago" stays true); a CLI that is signed out shows none. Returns how the read went (None: nothing to
/// read, not installed or signed out).
fn put_agy(s: &mut Status, a: budget::Cli, models: Vec<ModelOption>, usage: Option<Vec<coool_core::usage::UsageWindow>>, now: u64) -> Option<bool> {
    let outcome = (a.installed && a.logged_in != Some(false)).then_some(usage.is_some());
    s.antigravity = a;
    // A failed `agy models` keeps the list read before.
    if !models.is_empty() {
        s.antigravity_models = models;
    }
    if outcome == Some(false) && s.antigravity_usage.is_some() {
        return outcome;
    }
    s.antigravity_usage = usage;
    s.antigravity_checked_ms = now;
    outcome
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
    /// One status read at a time; a reader that arrives during one waits for it and uses its result.
    status_flight: SingleFlight,
    /// When the usage views' refresh button last read each helper-only CLI ([`State::refresh_cli`]).
    pressed: Mutex<HashMap<coool_core::ladder::LaneCli, u64>>,
    /// A self-test: OpenCode Go's key is never read.
    opencode_limits_off: std::sync::atomic::AtomicBool,
    /// When OpenCode Go's limits were last asked for (claimed before asking, so two reads never overlap).
    go_asked_ms: Mutex<u64>,
    /// The background reads of OpenCode's and Antigravity's usage ([`coool_core::usage_sched`]).
    auto: Mutex<AutoUsage>,
    /// A self-test: nothing is read in the background.
    auto_off: std::sync::atomic::AtomicBool,
    /// Serialises the spawns' check-and-reserve, so two concurrent calls can't both take the last slot (held only for
    /// that bookkeeping: never across git or a chat's start).
    spawning: Mutex<()>,
    /// Spawns past their check whose helper isn't recorded yet (each counts as running).
    reserved: std::sync::atomic::AtomicU32,
    /// Per chat whose devices a computer-use helper holds: that helper (None while its spawn is on its way), for the
    /// helper's whole life ([`DeviceClaim`], released on `stop`, close or crash).
    device_claims: Mutex<HashMap<usize, Option<usize>>>,
    /// Orphaned hosted helpers whose Stop is on its way to the chat host ([`State::stop_orphans`]).
    stopping: Arc<Mutex<std::collections::HashSet<usize>>>,
    /// Lane helpers: `spawn` on OpenCode or Antigravity ([`lanehelper`]).
    pub lanes: lanehelper::Lanes,
    /// The capability probes' cache and the person's changes to defaults ([`Caps`]); read from the data folder once.
    caps: Mutex<Option<Caps>>,
    /// The CLIs whose probes run now.
    probing: Mutex<Vec<LaneCli>>,
    /// Probes may run by themselves once per CLI version (off until the app says so, and always in a self-test).
    auto_probe: std::sync::atomic::AtomicBool,
}

/// What coool keeps of the capability probes (`ladder-capability-check.json`) and of the person's changes to the
/// defaults (`ladder-capabilities.json`).
#[derive(Clone, Debug, Default, serde::Serialize, serde::Deserialize)]
pub struct Caps {
    /// The last run per CLI.
    #[serde(default)]
    pub runs: Vec<ProbeRun>,
    /// The CLI version an automatic run was last started on (never more than once per version).
    #[serde(default)]
    pub attempted: std::collections::BTreeMap<LaneCli, String>,
    #[serde(skip)]
    pub overrides: Overrides,
}

/// What Settings > Ladder shows of the capabilities.
#[derive(Clone, Debug, Serialize)]
pub struct CapsView {
    pub book: Book,
    pub runs: Vec<ProbeRun>,
    /// The CLIs whose probes run now.
    pub probing: Vec<LaneCli>,
    /// The CLI versions now (a run on another version no longer counts).
    pub versions: std::collections::BTreeMap<LaneCli, String>,
    pub overrides: Overrides,
    pub best: Vec<&'static str>,
    pub needs: Vec<&'static str>,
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

    /// Whose helper `chat` is, after a relaunch gave chats other ids; None: its lead is gone (no chat has that id).
    pub fn led_by(&self, chat: usize, lead: Option<usize>) {
        if let Some(h) = self.helpers.lock().unwrap().get_mut(&chat) {
            h.parent = lead.unwrap_or(usize::MAX);
        }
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
                cwd: opts.cwd.clone(),
                asking: Vec::new(),
                reported: Vec::new(),
            },
        );
        // A computer-use helper taken in again still holds its lead's devices.
        if let Some(owner) = opts.ladder.as_ref().and_then(|l| l.helper).and_then(|h| h.devices) {
            self.device_claims.lock().unwrap().insert(owner, Some(chat));
        }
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
    /// A hosted helper's Stop is a chat-host round trip: it is returned (to [`State::stop_orphans`] once the hub is let
    /// go) instead of being sent with the hub held.
    #[must_use]
    pub fn reap(&self, hub: &mut coool_core::hub::Hub) -> Vec<(usize, coool_core::chat::Chat)> {
        let orphans: Vec<usize> = {
            let h = self.helpers.lock().unwrap();
            h.iter().filter(|(id, x)| hub.chat(**id).is_some_and(|c| c.is_running()) && !hub.chat(x.parent).is_some_and(|p| p.is_running()) && !hub.is_restarting(x.parent)).map(|(id, _)| *id).collect()
        };
        let mut hosted = Vec::new();
        for id in orphans {
            if let Some(c) = hub.chat_mut(id) {
                match c.host_proxy() {
                    Some(p) => hosted.push((id, p)),
                    None => c.stop(),
                }
            }
        }
        self.lanes.reap(|p| hub.chat(p).is_some_and(|c| c.is_running()) || hub.is_restarting(p));
        hosted
    }

    /// Sends [`State::reap`]'s hosted Stops on a thread of their own (the refresher never waits for a host), one at a
    /// time per helper: a slow host isn't asked again every tick while the first Stop is still on its way.
    pub fn stop_orphans(&self, stops: Vec<(usize, coool_core::chat::Chat)>) {
        let stops: Vec<_> = {
            let mut s = self.stopping.lock().unwrap();
            stops.into_iter().filter(|(id, _)| s.insert(*id)).collect()
        };
        if stops.is_empty() {
            return;
        }
        let stopping = self.stopping.clone();
        std::thread::spawn(move || {
            for (id, mut c) in stops {
                c.stop();
                stopping.lock().unwrap().remove(&id);
            }
        });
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
                        let _ = app.emit("ladder-status", st.status.lock().unwrap().clone());
                    });
                } else {
                    *r = false;
                }
            }
        }
        s
    }

    fn refresh_status(&self) {
        self.status_flight.run(|| self.read_status());
        *self.refreshing.lock().unwrap() = false;
    }

    fn read_status(&self) {
        let claude = cli_status(Provider::Claude);
        let codex = cli_status(Provider::Codex);
        let image = self.image_cap(&codex);
        let (codex_models, codex_listed) = if codex.installed { codex_models() } else { Default::default() };
        let opencode = opencode_status();
        let (opencode_models, opencode_listed) = if opencode.installed { opencode_models_listed() } else { Default::default() };
        let opencode_spend = if opencode.installed { opencode_spend() } else { None };
        let go = self.go_limits(&opencode, self.background_gap(LaneCli::Opencode));
        // Antigravity: not again inside its own wait (a failing one backs off) nor while another read of it runs.
        let agy = self.claim_background(LaneCli::Antigravity).then(agy_status);
        let ffmpeg = crate::env::which("ffmpeg").is_some();
        let pilot_key = !std::env::var("COOOL_PILOT_HAIKU").is_ok_and(|v| v == "off") && coool_core::insights::has_api_key();
        let now = now_ms();
        let go_outcome = match &go {
            GoLimits::Read(r) => Some(r.is_ok()),
            _ => None,
        };
        let agy_outcome = {
            let mut s = self.status.lock().unwrap();
            // Kept unless this read asked again (a read within the gap keeps the last one).
            let (opencode_usage, opencode_usage_error) = (s.opencode_usage.take(), s.opencode_usage_error.take());
            // A failed OpenCode Go reading keeps the last good one, and its time.
            let opencode_checked_ms = if go_outcome == Some(false) && opencode_usage.is_some() { s.opencode_checked_ms } else { now };
            let (a, am, au, ac) = (s.antigravity.clone(), s.antigravity_models.clone(), s.antigravity_usage.take(), s.antigravity_checked_ms);
            *s = Status { claude, codex, opencode, antigravity: a, image, codex_models, opencode_models, opencode_spend, antigravity_models: am, antigravity_usage: au, opencode_usage, opencode_usage_error, ffmpeg, pilot_key, codex_listed, opencode_listed, checked_ms: now, opencode_checked_ms, antigravity_checked_ms: ac };
            Self::apply_go_limits(&mut s, go);
            agy.map(|(a, models, usage)| put_agy(&mut s, a, models, usage, now))
        };
        if let Some(o) = agy_outcome {
            self.release_background(LaneCli::Antigravity, o);
        }
        if let Some(o) = go_outcome {
            self.note_read(LaneCli::Opencode, o);
        }
        *self.refreshing.lock().unwrap() = false;
        self.auto_probes();
    }

    /// How long OpenCode's or Antigravity's background reads wait after the last one (longer after failures).
    fn background_gap(&self, cli: LaneCli) -> u64 {
        use coool_core::usage_sched::{BASE_MS, interval_ms};
        self.auto.lock().unwrap().track(cli).map_or(BASE_MS, |t| interval_ms(t.fails))
    }

    /// Takes the right to read `cli` in the background: not while a read of it runs, not inside its wait (never
    /// read: now). The caller ends it with [`Self::release_background`].
    fn claim_background(&self, cli: LaneCli) -> bool {
        use coool_core::usage_sched::interval_ms;
        let now = now_ms();
        let mut a = self.auto.lock().unwrap();
        if a.started_ms == 0 {
            a.started_ms = now;
        }
        let Some(t) = a.track(cli) else { return false };
        if t.in_flight || (t.last_try_ms != 0 && now.saturating_sub(t.last_try_ms) < interval_ms(t.fails)) {
            return false;
        }
        t.started(now);
        true
    }

    /// Ends a read taken with [`Self::claim_background`] (`ok`: None when there was nothing to read).
    fn release_background(&self, cli: LaneCli, ok: Option<bool>) {
        let now = now_ms();
        if let Some(t) = self.auto.lock().unwrap().track(cli) {
            match ok {
                Some(ok) => t.ended(now, ok),
                None => t.in_flight = false,
            }
        }
    }

    /// Notes a read that ran outside a claim (OpenCode's full status read).
    fn note_read(&self, cli: LaneCli, ok: bool) {
        let now = now_ms();
        if let Some(t) = self.auto.lock().unwrap().track(cli)
            && !t.in_flight
        {
            t.started(now);
            t.ended(now, ok);
        }
    }

    /// Reads OpenCode's and Antigravity's usage by themselves, on the same occasions as Claude's and Codex's
    /// (`event`: the background tick, the usage view opening, a lane finishing; `active`: the app is in use) but
    /// only when [`coool_core::usage_sched::due`] says so: the CLI installed and signed in, not in a self-test,
    /// one read at a time, never more often than every 5 minutes, longer after failures. The new status goes to
    /// the window as `ladder-status`. Returns at once.
    pub fn auto_usage(&self, event: coool_core::usage_sched::Event, clis: &[LaneCli], active: bool) {
        use coool_core::usage_sched::{Ask, due};
        if self.auto_off.load(std::sync::atomic::Ordering::Relaxed) {
            return;
        }
        // Not before the first full read says what is installed and signed in.
        let (read, oc, ag) = {
            let st = self.status.lock().unwrap();
            (st.checked_ms != 0, st.opencode.installed && st.opencode.logged_in == Some(true), st.antigravity.installed && st.antigravity.logged_in != Some(false))
        };
        if !read {
            return;
        }
        let now = now_ms();
        for &cli in clis {
            let ready = match cli {
                LaneCli::Opencode => oc,
                LaneCli::Antigravity => ag,
                _ => false,
            };
            {
                let mut a = self.auto.lock().unwrap();
                if a.started_ms == 0 {
                    a.started_ms = now;
                }
                let started_ms = a.started_ms;
                let Some(t) = a.track(cli) else { continue };
                if !due(&Ask { now, started_ms, track: *t, ready, allowed: true, active, event }) {
                    continue;
                }
                t.started(now);
            }
            let Some(app) = self.app.get().cloned() else {
                self.release_background(cli, None);
                continue;
            };
            std::thread::spawn(move || {
                let me = app.state::<Arc<Core>>().ladder.clone();
                let gap = me.background_gap(cli);
                let ok = me.read_cli(cli, gap);
                me.release_background(cli, ok);
                let _ = app.emit("ladder-status", me.status.lock().unwrap().clone());
            });
        }
    }

    /// The background tick (the hub's refresh calls it): the interval's reads, and a read after a lane on that CLI
    /// finished. Cheap when nothing is due.
    pub fn auto_tick(&self, active: bool) {
        use coool_core::usage_sched::Event;
        self.auto_usage(Event::Tick, &[LaneCli::Opencode, LaneCli::Antigravity], active);
        for cli in [LaneCli::Opencode, LaneCli::Antigravity] {
            let ended = self.lanes.last_ended_ms(cli);
            let fresh = {
                let mut a = self.auto.lock().unwrap();
                let seen = if cli == LaneCli::Opencode { &mut a.lane_seen.0 } else { &mut a.lane_seen.1 };
                let fresh = ended > *seen;
                *seen = (*seen).max(ended);
                fresh
            };
            if fresh {
                self.auto_usage(Event::LaneDone, &[cli], active);
            }
        }
    }

    /// Nothing is read in the background in a self-test (OpenCode's key and `agy` stay alone).
    pub fn forbid_auto_usage(&self) {
        self.auto_off.store(true, std::sync::atomic::Ordering::Relaxed);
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
        // One read per CLI at a time (a background read of it may be running).
        {
            let mut au = self.auto.lock().unwrap();
            let Some(t) = au.track(cli) else { return self.status.lock().unwrap().clone() };
            if t.in_flight {
                return self.status.lock().unwrap().clone();
            }
            t.started(now);
        }
        let ok = self.read_cli(cli, REFRESH_GAP_MS);
        self.release_background(cli, ok);
        self.status.lock().unwrap().clone()
    }

    /// Reads one helper-only CLI now (`gap`: how soon OpenCode Go's limits may be asked again). Some(true): a good
    /// usage reading; Some(false): the reading failed (the last good one stays); None: nothing to read.
    fn read_cli(&self, cli: LaneCli, gap: u64) -> Option<bool> {
        match cli {
            LaneCli::Opencode => {
                let o = opencode_status();
                let spend = if o.installed { opencode_spend() } else { None };
                let go = self.go_limits(&o, gap);
                let outcome = match &go {
                    GoLimits::Read(r) => Some(r.is_ok()),
                    _ => None,
                };
                let mut s = self.status.lock().unwrap();
                let had = s.opencode_usage.is_some();
                s.opencode = o;
                s.opencode_spend = spend;
                Self::apply_go_limits(&mut s, go);
                // A failed reading keeps the last good one, so its time stays.
                if !(outcome == Some(false) && had) {
                    s.opencode_checked_ms = now_ms();
                }
                outcome
            }
            _ => {
                let (a, models, usage) = agy_status();
                let mut s = self.status.lock().unwrap();
                put_agy(&mut s, a, models, usage, now_ms())
            }
        }
    }

    /// A self-test never reads the person's own OpenCode key; what was read is forgotten.
    pub fn forbid_opencode_limits(&self) {
        self.opencode_limits_off.store(true, std::sync::atomic::Ordering::Relaxed);
        let mut s = self.status.lock().unwrap();
        s.opencode_usage = None;
        s.opencode_usage_error = None;
    }

    /// OpenCode Go's limits, if they may be asked for now (`gap`: [`coool_core::usage_sched`]'s wait in the background,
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
            // The last good reading stays (its "Updated … ago" tells how old it is); the failure is told beside it.
            GoLimits::Read(Err(e)) => {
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

    /// The probes' cache and the person's changes, read from the data folder the first time.
    fn caps_mut<R>(&self, f: impl FnOnce(&mut Caps) -> R) -> R {
        let mut g = self.caps.lock().unwrap();
        if g.is_none() {
            let dir = self.dir.get();
            let mut c: Caps = dir.and_then(|d| std::fs::read(d.join("ladder-capability-check.json")).ok()).and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
            c.overrides = dir.and_then(|d| std::fs::read(d.join("ladder-capabilities.json")).ok()).and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
            *g = Some(c);
        }
        f(g.as_mut().expect("just set"))
    }

    fn save_caps(&self) {
        let Some(d) = self.dir.get() else { return };
        let c = self.caps_mut(|c| c.clone());
        let _ = std::fs::write(d.join("ladder-capability-check.json"), serde_json::to_vec_pretty(&c).unwrap_or_default());
        let _ = std::fs::write(d.join("ladder-capabilities.json"), serde_json::to_vec_pretty(&c.overrides).unwrap_or_default());
    }

    /// Every profile now, from the CLIs' lists, the probes on their current versions and the person's changes.
    pub fn book(&self, st: &Status) -> Book {
        let c = self.caps_mut(|c| c.clone());
        let image = st.image.available.filter(|_| st.image.version.is_some() && st.image.version == st.codex.version);
        Book::build(&offered(st), &c.runs, &versions(st), image, &c.overrides)
    }

    /// Settings > Ladder's capability view.
    pub fn caps_view(&self) -> CapsView {
        let st = self.status(false);
        let c = self.caps_mut(|c| c.clone());
        CapsView { book: self.book(&st), runs: c.runs, probing: self.probing.lock().unwrap().clone(), versions: versions(&st), overrides: c.overrides, best: caps::BEST.to_vec(), needs: caps::Need::ALL.iter().map(|n| n.word()).collect() }
    }

    /// A change to a default in Settings (`key`: `<cli>/<model>` or `<cli>`; `value` None: back to the default).
    pub fn caps_set(&self, key: &str, field: &str, value: Option<Value>) -> Result<(), String> {
        let lane = !key.contains('/');
        if !(if lane { caps::LANE_FIELDS.contains(&field) } else { caps::MODEL_FIELDS.contains(&field) }) {
            return Err(format!("{field} can't be set here"));
        }
        if !LaneCli::ALL.iter().any(|c| key.split('/').next() == Some(c.word())) {
            return Err(format!("unknown lane {key:?}"));
        }
        self.caps_mut(|c| {
            let e = c.overrides.entry(key.to_string()).or_default();
            match value {
                Some(v) => {
                    e.insert(field.to_string(), v);
                }
                None => {
                    e.remove(field);
                }
            }
            if e.is_empty() {
                c.overrides.remove(key);
            }
        });
        self.save_caps();
        Ok(())
    }

    /// Runs the probes of the CLIs given (all ready ones when empty) now, in parallel, and keeps the results.
    /// A CLI whose probes already run is skipped.
    pub fn run_probes(&self, which: &[LaneCli]) -> Vec<ProbeRun> {
        let st = self.status(true);
        let wall = wall_args();
        let mut todo = Vec::new();
        for (cli, version, listed) in probe_targets(&st) {
            if !which.is_empty() && !which.contains(&cli) {
                continue;
            }
            {
                let mut p = self.probing.lock().unwrap();
                if p.contains(&cli) {
                    continue;
                }
                p.push(cli);
            }
            todo.push((cli, version, listed));
        }
        let handles: Vec<_> = todo
            .into_iter()
            .map(|(cli, version, listed)| {
                let wall = wall.clone();
                std::thread::spawn(move || match crate::capprobe::cheapest(cli, &listed) {
                    Some(m) => crate::capprobe::run_cli(cli, version, &m, &wall, &crate::capprobe::base(), now_ms()),
                    None => ProbeRun { cli, version, model: String::new(), ran_ms: now_ms(), results: Vec::new(), error: Some(if listed.is_empty() { "no model listed to probe" } else { "only free or contributor models are listed, so there is none to probe" }.into()) },
                })
            })
            .collect();
        let runs: Vec<ProbeRun> = handles.into_iter().filter_map(|h| h.join().ok()).collect();
        self.caps_mut(|c| {
            for r in &runs {
                c.runs.retain(|x| x.cli != r.cli);
                c.runs.push(r.clone());
            }
        });
        self.probing.lock().unwrap().retain(|c| !runs.iter().any(|r| r.cli == *c));
        self.save_caps();
        runs
    }

    /// Probes run by themselves at most once per CLI version: for each ready CLI whose version has no attempt yet,
    /// in the background. Never in a self-test (off until the app turns it on).
    fn auto_probes(&self) {
        if !self.auto_probe.load(std::sync::atomic::Ordering::Relaxed) {
            return;
        }
        let st = self.status.lock().unwrap().clone();
        let due: Vec<LaneCli> = probe_targets(&st)
            .into_iter()
            .filter_map(|(cli, v, _)| {
                let v = v?;
                self.caps_mut(|c| {
                    if c.attempted.get(&cli) == Some(&v) {
                        None
                    } else {
                        c.attempted.insert(cli, v);
                        Some(cli)
                    }
                })
            })
            .collect();
        if due.is_empty() {
            return;
        }
        self.save_caps();
        if let Some(app) = self.app.get().cloned() {
            std::thread::spawn(move || {
                let st = app.state::<Arc<Core>>().ladder.clone();
                st.run_probes(&due);
            });
        }
    }

    /// Probes may run by themselves (the app, never a self-test).
    pub fn set_auto_probe(&self, on: bool) {
        self.auto_probe.store(on, std::sync::atomic::Ordering::Relaxed);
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
        } + self.reserved.load(Ordering::SeqCst)
            + self.lanes.running();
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
            pilot_key: st.pilot_key,
            load: load(),
            running,
            reserve: l.ladder.reserve,
            caps: Book::default(),
            unavailable: self.lanes.unavailable(),
        };
        let mut i = i;
        i.caps = self.book(&self.status.lock().unwrap().clone());
        Ok((i, l, mode))
    }
}

/// `claude --version` / `codex --version`, and whether it is logged in, from its own status command.
fn cli_status(p: Provider) -> budget::Cli {
    // OpenCode's and Antigravity's status runs only inside the status wall ([`opencode_status`], [`agy_status`]), never bare.
    if matches!(p, Provider::OpenCode | Provider::Antigravity) {
        return budget::Cli::default();
    }
    let bin = p.binary();
    let Some(v) = run(Command::new(bin).arg("--version"), Duration::from_secs(10)) else { return budget::Cli::default() };
    let version = version_of(&v);
    let logged_in = match p {
        // Prints "Logged in using ..." (exit 0) or "Not logged in" (exit 1), on stderr (codex 0.171).
        Provider::Codex => Some(run_both(Command::new(bin).args(["login", "status"]), Duration::from_secs(10)).is_some_and(|o| o.contains("Logged in"))),
        // JSON with `loggedIn`; only that field is read.
        Provider::Claude => run(Command::new(bin).args(["auth", "status"]), Duration::from_secs(10)).and_then(|o| serde_json::from_str::<Value>(&o).ok()).and_then(|v| v["loggedIn"].as_bool()),
        Provider::OpenCode | Provider::Antigravity => None,
    };
    budget::Cli { installed: true, version, logged_in, ..Default::default() }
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
    budget::Cli { installed: true, version: version_of(&v), logged_in: go, plan: go.filter(|g| *g).map(|_| "OpenCode Go".to_string()), ..Default::default() }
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

/// Antigravity (`agy`): `--version`; not signed in while coool's own sign-in is missing (APP_SPEC "Ladder 3.15": the
/// person's own agy login is never used); else signed in when `agy usage --json` or `agy models` answers (each on a
/// state folder of its own, seeded with coool's sign-in); its models; its limits when `agy usage`'s shape is
/// recognised.
fn agy_status() -> (budget::Cli, Vec<ModelOption>, Option<Vec<coool_core::usage::UsageWindow>>) {
    let Some(v) = walled("agy", &["--version"], Duration::from_secs(15)) else { return (budget::Cli::default(), Vec::new(), None) };
    if !coool_core::agyhome::account_home().is_some_and(|h| coool_core::agyhome::signed_in(&h)) {
        return (budget::Cli { installed: true, version: version_of(&v), logged_in: Some(false), ..Default::default() }, Vec::new(), None);
    }
    let usage = walled_any("agy", &["usage", "--json"], Duration::from_secs(20));
    let models = walled_any("agy", &["models"], Duration::from_secs(20));
    let ok = |r: &Option<(bool, String, String)>| r.as_ref().is_some_and(|x| x.0);
    let out_of = |r: &Option<(bool, String, String)>| r.as_ref().map(|x| format!("{}\n{}", x.1, x.2)).unwrap_or_default();
    // agy 1.5.28 says "Error: Please sign in to …" and may still exit 0: its words come first. It was given coool's
    // sign-in, so saying that means the sign-in has expired (APP_SPEC "Ladder 3.15"): said plainly, never silently.
    let expired = [&usage, &models].iter().any(|r| coool_core::agyhome::says_signed_out(&out_of(r)) || says_signed_out(&out_of(r)));
    let logged_in = if expired {
        Some(false)
    } else if ok(&usage) || ok(&models) {
        Some(true)
    } else {
        None
    };
    let list = models.filter(|m| m.0).map(|m| parse_agy_models(&m.1)).unwrap_or_default();
    let windows = usage.filter(|u| u.0).and_then(|u| budget::parse_agy_usage(&u.1, now_ms()));
    (budget::Cli { installed: true, version: version_of(&v), logged_in, plan: None, expired }, list, windows)
}

/// Codex's listed models (no turn, no usage), with what the list says of each (input modalities, context window).
fn codex_models() -> (Vec<ModelOption>, Vec<(String, caps::Listed)>) {
    let Some(out) = run(Command::new("codex").args(["debug", "models"]), Duration::from_secs(20)) else { return Default::default() };
    parse_codex_models(&out)
}

/// `codex debug models`' JSON: the models with visibility "list", and their modalities and context.
pub fn parse_codex_models(out: &str) -> (Vec<ModelOption>, Vec<(String, caps::Listed)>) {
    let v: Value = serde_json::from_str(out).unwrap_or_default();
    let list: Vec<&Value> = v["models"].as_array().map(|a| a.iter().filter(|m| m["visibility"] == "list").collect()).unwrap_or_default();
    let models = list.iter().filter_map(|m| Some(ModelOption { id: m["slug"].as_str()?.to_string(), label: m["display_name"].as_str().unwrap_or("").to_string() })).collect();
    let listed = list
        .iter()
        .filter_map(|m| {
            let id = m["slug"].as_str()?.to_string();
            let mods: Option<Vec<&str>> = m["input_modalities"].as_array().map(|a| a.iter().filter_map(Value::as_str).collect());
            let has = |w: &str| mods.as_ref().map(|v| v.contains(&w));
            Some((id, caps::Listed { image: has("image"), video: has("video"), audio: has("audio"), pdf: None, context: m["context_window"].as_u64(), price: None }))
        })
        .collect();
    (models, listed)
}

/// `opencode models opencode-go --verbose`: each id on its own line, then its JSON (capabilities, limits, cost).
pub fn parse_opencode_verbose(out: &str) -> Vec<(String, caps::Listed)> {
    let text = plain(out);
    let mut v = Vec::new();
    let mut cur: Option<(String, String)> = None;
    let flush = |c: Option<(String, String)>, v: &mut Vec<(String, caps::Listed)>| {
        let Some((id, body)) = c else { return };
        let j: Value = serde_json::from_str(&body).unwrap_or_default();
        let i = &j["capabilities"]["input"];
        let b = |k: &str| i[k].as_bool();
        let price = match (j["cost"]["input"].as_f64(), j["cost"]["output"].as_f64()) {
            (Some(a), Some(o)) => Some(a + o),
            _ => None,
        };
        v.push((id, caps::Listed { image: b("image"), video: b("video"), audio: b("audio"), pdf: b("pdf"), context: j["limit"]["context"].as_u64(), price }));
    };
    for l in text.lines() {
        if l.starts_with("opencode-go/") && !l.contains(char::is_whitespace) {
            flush(cur.take(), &mut v);
            cur = Some((l.to_string(), String::new()));
        } else if let Some((_, b)) = cur.as_mut() {
            b.push_str(l);
            b.push('\n');
        }
    }
    flush(cur.take(), &mut v);
    v
}

/// OpenCode Go's models and what its list says of them (one call); the plain list when `--verbose` fails.
fn opencode_models_listed() -> (Vec<ModelOption>, Vec<(String, caps::Listed)>) {
    match run(Command::new("opencode").args(["models", "opencode-go", "--verbose"]), Duration::from_secs(30)) {
        Some(o) => {
            let listed: Vec<(String, caps::Listed)> = parse_opencode_verbose(&o).into_iter().filter(|(id, _)| !id.to_lowercase().contains("contributor")).collect();
            if listed.is_empty() {
                return (opencode_models(), Vec::new());
            }
            (listed.iter().map(|(id, _)| ModelOption { id: id.clone(), label: String::new() }).collect(), listed)
        }
        None => (opencode_models(), Vec::new()),
    }
}

/// The wall's program and flag for a lane started from here (empty when this executable can't be named).
fn wall_args() -> Vec<String> {
    std::env::current_exe().map(|e| vec![e.to_string_lossy().into_owned(), crate::lanewall::FLAG.to_string()]).unwrap_or_default()
}

/// The Claude Code aliases a lane takes.
const CLAUDE_MODELS: [(&str, &str); 4] = [("fable", "Fable"), ("opus", "Opus"), ("sonnet", "Sonnet"), ("haiku", "Haiku")];

/// Every model the lanes may use, with what its CLI lists of it.
pub fn offered(st: &Status) -> Vec<caps::Offered> {
    let mut v = Vec::new();
    if st.claude.installed {
        v.extend(CLAUDE_MODELS.iter().map(|(m, l)| caps::Offered { cli: LaneCli::Claude, model: m.to_string(), label: l.to_string(), listed: None }));
    }
    for m in &st.codex_models {
        v.push(caps::Offered { cli: LaneCli::Codex, model: m.id.clone(), label: m.label.clone(), listed: st.codex_listed.iter().find(|(id, _)| *id == m.id).map(|x| x.1.clone()) });
    }
    for m in &st.opencode_models {
        v.push(caps::Offered { cli: LaneCli::Opencode, model: m.id.clone(), label: m.label.clone(), listed: st.opencode_listed.iter().find(|(id, _)| *id == m.id).map(|x| x.1.clone()) });
    }
    v.extend(st.antigravity_models.iter().map(|m| caps::Offered { cli: LaneCli::Antigravity, model: m.id.clone(), label: m.label.clone(), listed: None }));
    v
}

/// Each installed CLI's version now.
pub fn versions(st: &Status) -> std::collections::BTreeMap<LaneCli, String> {
    [(LaneCli::Claude, &st.claude), (LaneCli::Codex, &st.codex), (LaneCli::Opencode, &st.opencode), (LaneCli::Antigravity, &st.antigravity)].into_iter().filter(|(_, c)| c.installed).filter_map(|(l, c)| Some((l, c.version.clone()?))).collect()
}

/// The CLIs probes can run on now (installed and signed in), each with its version and its models (with prices).
pub fn probe_targets(st: &Status) -> Vec<(LaneCli, Option<String>, Vec<(String, Option<f64>)>)> {
    let ready = |c: &budget::Cli| c.installed && c.logged_in == Some(true);
    let mut v = Vec::new();
    if ready(&st.claude) {
        v.push((LaneCli::Claude, st.claude.version.clone(), vec![("haiku".to_string(), None)]));
    }
    if ready(&st.codex) {
        v.push((LaneCli::Codex, st.codex.version.clone(), st.codex_models.iter().map(|m| (m.id.clone(), None)).collect()));
    }
    if ready(&st.opencode) {
        v.push((LaneCli::Opencode, st.opencode.version.clone(), st.opencode_models.iter().map(|m| (m.id.clone(), st.opencode_listed.iter().find(|(id, _)| *id == m.id).and_then(|x| x.1.price))).collect()));
    }
    if ready(&st.antigravity) {
        v.push((LaneCli::Antigravity, st.antigravity.version.clone(), st.antigravity_models.iter().map(|m| (m.id.clone(), None)).collect()));
    }
    v
}

/// The CLIs read fresh (no app), for the real tests.
#[cfg(test)]
pub fn read_status_now() -> Status {
    let codex = cli_status(Provider::Codex);
    let (codex_models, codex_listed) = codex_models();
    let opencode = opencode_status();
    let (opencode_models, opencode_listed) = opencode_models_listed();
    let (antigravity, antigravity_models, _) = agy_status();
    let features = run(Command::new("codex").args(["features", "list"]), Duration::from_secs(20)).unwrap_or_default();
    let image = ImageCap { version: codex.version.clone(), available: budget::parse_image_feature(&features) };
    Status { claude: cli_status(Provider::Claude), codex, opencode, antigravity, image, codex_models, codex_listed, opencode_models, opencode_listed, antigravity_models, ffmpeg: crate::env::which("ffmpeg").is_some(), ..Default::default() }
}

/// The CLIs probes can run on, read fresh, for the real probe test.
#[cfg(test)]
pub fn read_for_probes() -> Vec<(LaneCli, Option<String>, Vec<(String, Option<f64>)>)> {
    probe_targets(&read_status_now())
}

/// Runs a command with a time limit; its stdout when it exits 0.
/// An OpenCode or Antigravity status call, run as the installed CLI inside the status wall (`lanewall::status_command`):
/// nothing a lane left in the tool's folders runs outside a wall. None when it can't be walled.
fn walled_any(program: &str, args: &[&str], limit: Duration) -> Option<(bool, String, String)> {
    let mut c = crate::lanewall::status_command(program, args)?;
    // (Nothing goes back to coool's Antigravity sign-in: each call has its own copy, removed with it.)
    run_any(&mut c.cmd, limit)
}

/// Whether coool's own Antigravity sign-in is there (its token file's presence; never read). APP_SPEC "Ladder 3.15".
#[tauri::command]
pub fn agy_signed_in() -> bool {
    coool_core::agyhome::account_home().is_some_and(|h| coool_core::agyhome::signed_in(&h))
}

/// "Sign in to Antigravity for coool" (Settings > Ladder, Usage): opens Terminal on coool's sign-in script, which runs
/// agy's own sign-in in its wall, into coool's own login folder (`coool --coool-agy-login`, lanewall.rs `run_login`).
/// The person finishes it in their browser; nothing here waits for it.
#[tauri::command]
pub fn agy_sign_in() -> Result<(), String> {
    let home = crate::lanewall::real_home().ok_or("no home folder for this account")?;
    // The same checks the sign-in itself makes (one name, in no folder a wall can write), said here at once.
    crate::lanewall::sign_in_program(&crate::view3d::wall::canonical(&home))?;
    let exe = std::env::current_exe().map_err(|e| format!("coool's own program can't be found: {e}"))?;
    let base = coool_core::agyhome::own_tree(&home, &[])?;
    let script = base.join(coool_core::agyhome::SIGN_IN_SCRIPT);
    let _ = std::fs::remove_file(&script);
    let body = format!("#!/bin/sh\n# coool: sign in to Antigravity for coool (agy's own sign-in, inside coool's wall, kept in coool's own folder).\nexec {} {}\n", crate::lanewall::shell_quote(&exe.to_string_lossy()), crate::lanewall::LOGIN_FLAG);
    {
        use std::io::Write as _;
        use std::os::unix::fs::OpenOptionsExt;
        let mut f = std::fs::OpenOptions::new().write(true).create_new(true).custom_flags(libc::O_NOFOLLOW).mode(0o700).open(&script).map_err(|e| format!("{}: {e}", script.display()))?;
        f.write_all(body.as_bytes()).map_err(|e| format!("{}: {e}", script.display()))?;
    }
    let st = Command::new("/usr/bin/open").args(["-a", "Terminal"]).arg(&script).status().map_err(|e| format!("Terminal couldn't be opened: {e}"))?;
    if !st.success() {
        return Err("Terminal couldn't be opened for the sign-in".into());
    }
    Ok(())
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
        pilot_key: st.pilot_key,
        load: load(),
        running: 0,
        reserve: l.reserve,
        caps: Book::default(),
        unavailable: core.ladder.lanes.unavailable(),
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
    std::thread::spawn(move || {
        let l = c2.state::<Arc<Core>>().ladder.clone();
        l.refresh_status();
        let _ = c2.emit("ladder-status", l.status.lock().unwrap().clone());
    });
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

const INSTRUCTIONS: &str = "Ladder's planning tools (coool). Call `budget` before planning a job of several parts: your model, each account's plan and usage with reset times (Claude, Codex, OpenCode, Antigravity), the models on each provider with a relative cost, `route` (per role, the lanes ranked by room), image generation, machine load and the parallel cap. Call `can` before any image or cross-provider request and don't send it when it says no. `spawn` starts a helper the person can see: a full coool chat on Claude, Codex or OpenCode (its own worktree on request), or a one-shot OpenCode or Antigravity lane coool runs inside its wall; `wait` returns its last message or answer.";

fn tools() -> Value {
    json!([
        { "name": "budget", "description": "Plans, usage per limit window with reset times (Claude, Codex, OpenCode, Antigravity; \"usage unknown\" when a CLI can't say), models per provider with relative cost, `route`: per role the lanes ranked by room (use the first), image generation and video understanding availability, machine load, helpers running and the parallel cap now. Read it before planning a multi-part job.", "inputSchema": { "type": "object", "properties": {} } },
        { "name": "can", "description": "Preflight before a request: `image` (image generation through Codex), `video` (watching a video file through an Antigravity lane; give `path` for the exact plan: watch, split into parts under the reader's size limit, or shrink, plus GPT's second look from ffmpeg frames when it can), `codex`, `claude`, `opencode` or `antigravity` (a cross-provider lane or helper), `computer-use` (a helper that drives your sandbox Mac, Browser panel and simulator), `research` (web search through Gemini, else your own), or a capability (`shell`, `image-input`, `video-input`, `audio-input`, `pdf-input`, `file-search`, `edit`, `network`, `image-output`: which lanes have it). Returns ok, the reason (with the exact lane form when it names one), and what to do instead. Never send the request when ok is false.", "inputSchema": { "type": "object", "properties": { "what": { "type": "string" }, "path": { "type": "string", "description": "with `video`: the video file, inside this chat's folder" }, "question": { "type": "string", "description": "with `video` and `path`: your question, for GPT's second-look command (quoted by coool)" } }, "required": ["what"] } },
        { "name": "route", "description": "The lanes for one piece by what it needs: `role` (mid, peer, exec, small, bulk, computer-use, research; omit for every lane) and `needs` (shell, image-input, video-input, audio-input, pdf-input, file-search, edit, network, image-output, computer-use, research). Returns the lanes that can do all of it, tested ones first then by room, with any need that is only a default (`untested`); the lanes that can't and why; and what to do when none can. Give the piece to the first. Role `review` (or `security`) for a finished diff instead returns the SET of reviewer lanes from different model families (GPT, OpenCode's Kimi/DeepSeek/GLM; never Gemini, never your own while others have room): run them all at once, read-only, then merge and verify each finding.", "inputSchema": { "type": "object", "properties": { "role": { "type": "string" }, "needs": { "type": "array", "items": { "type": "string" } }, "detail": { "type": "boolean", "description": "also the full profile of each lane listed" } } } },
        { "name": "video_parts", "description": "After `can video` said to split a file and you ran its ffmpeg command: give `list` (the parts.csv it named) and your `question`. Returns each part's file, offset in the original and exact lane command, and the re-encode command for a part still over the limit. Once the parts' answers are written, call it again with `answers: true` to get them joined, timestamps shifted to the original.", "inputSchema": { "type": "object", "properties": { "list": { "type": "string" }, "question": { "type": "string" }, "answers": { "type": "boolean" } }, "required": ["list"] } },
        { "name": "spawn", "description": "Start a helper the person sees as your child and can stop. `claude` / `codex` (default: yours): a full coool chat; give a model at or below yours. `opencode` / `antigravity`: a one-shot lane coool runs inside its wall and the person watches live (no follow-ups, 14 min at most); give a model that CLI lists (`budget`), read-only unless `write: true` and this chat may edit without asking. `opencode` with `chat: true`: a full OpenCode chat in its walls instead (plan; build with `write`), for a longer piece the person may carry on; it never asks the person. Give the whole brief. `worktree: true` gives it its own git worktree and branch (edits that must not collide; required for `write` while another helper runs in this folder); without one, `claude` / `codex` helpers can draw on this folder's design canvas (design_*) at once. `devices: true` (claude / codex): a computer-use helper whose coool-device tools drive YOUR sandbox Mac, Browser panel and iPhone simulator (one at a time; `route` with role `computer-use` names its model). Refused past the depth or concurrency limit, when the provider can't take it, or when usage is under the reserve. Returns the helper id; collect its result with `wait`.", "inputSchema": { "type": "object", "properties": { "model": { "type": "string" }, "brief": { "type": "string" }, "provider": { "type": "string", "enum": ["claude", "codex", "opencode", "antigravity"] }, "worktree": { "type": "boolean" }, "devices": { "type": "boolean", "description": "claude / codex only: drive this chat's device panels (computer use)" }, "write": { "type": "boolean", "description": "opencode / antigravity only: the lane (or OpenCode chat, in build mode) may edit files in its folder" }, "chat": { "type": "boolean", "description": "opencode only: a full OpenCode chat instead of a one-shot lane" }, "title": { "type": "string" } }, "required": ["model", "brief"] } },
        { "name": "wait", "description": "Wait for your helpers (all running ones, or the ids given) to finish their turn, up to `timeout_s` (default 600). Returns each one's last message (a lane: its answer, exit status and, for a write run, the files it changed), whether it ended ok, and its worktree and branch. Returns early when a helper is blocked on the person (`state: needs_you`, with what it asks and a `risk` word): tell the person in one plain sentence what it needs and whether that looks safe, then call `wait` again (it won't return for the same request twice).", "inputSchema": { "type": "object", "properties": { "helpers": { "type": "array", "items": { "type": "integer" } }, "timeout_s": { "type": "integer" } } } },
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
            Ok(with_opencode_forms(budget::report(&i), Provider::OpenCode.enabled()))
        }
        "can" => {
            let what = a["what"].as_str().unwrap_or("");
            let lane = Lane::parse(what).ok_or_else(|| format!("can: unknown `what` {what:?} (image, video, codex, claude, opencode, antigravity, or a capability: {})", caps::Need::ALL.iter().map(|n| n.word()).collect::<Vec<_>>().join(", ")))?;
            let (i, l, _) = st.inputs(core, chat)?;
            if let (Lane::Video, Some(p)) = (lane, a["path"].as_str().filter(|p| !p.trim().is_empty())) {
                let file = inside_chat(&l.cwd, p)?;
                let f = file.to_string_lossy().into_owned();
                return Ok(serde_json::to_value(budget::video_plan(&i, &f, video_meta(&file).as_ref(), a["question"].as_str())).unwrap_or_default());
            }
            let mut v = budget::preflight(&i, lane);
            if lane == Lane::Helper(LaneCli::Opencode) && v.ok {
                v.reason = format!("{}; {}", v.reason, lanehelper::opencode_forms(Provider::OpenCode.enabled()));
            }
            Ok(serde_json::to_value(v).unwrap_or_default())
        }
        "route" => {
            let mut needs = Vec::new();
            let asked: Vec<&str> = a["needs"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
            // Computer use and web research are lanes of their own (a helper on this chat's devices; Gemini's web
            // search): a role given beside them is said to be ignored.
            let own: Option<(&str, fn(&budget::Inputs) -> Value)> = if asked.iter().any(|n| budget::is_computer_use(n)) {
                Some(("computer-use", budget::computer_use))
            } else if asked.iter().any(|n| budget::is_research(n)) {
                Some(("research", budget::research))
            } else {
                None
            };
            if let Some((word, f)) = own {
                let (i, _, _) = st.inputs(core, chat)?;
                let mut v = f(&i);
                if let Some(r) = a["role"].as_str().filter(|r| !r.is_empty() && *r != word) {
                    v["note"] = json!(format!("role `{r}` ignored: {word} is a lane of its own; route the rest of the piece separately"));
                }
                return Ok(v);
            }
            for n in asked {
                needs.push(caps::Need::parse(n).ok_or_else(|| format!("route: unknown need {n:?} ({})", caps::Need::ALL.iter().map(|n| n.word()).collect::<Vec<_>>().join(", ")))?);
            }
            let (i, _, _) = st.inputs(core, chat)?;
            let mut r = budget::route_for(&i, a["role"].as_str().filter(|r| !r.is_empty()), &needs);
            if a["detail"].as_bool() == Some(true) {
                let d: Vec<Value> = r["use"].as_array().cloned().unwrap_or_default().iter().filter_map(|x| {
                    let c = LaneCli::ALL.into_iter().find(|c| Some(c.word()) == x["provider"].as_str())?;
                    Some(i.caps.detail(c, x["model"].as_str()?, c == LaneCli::of(i.provider)))
                }).collect();
                r["detail"] = Value::Array(d);
            }
            Ok(with_opencode_forms(r, Provider::OpenCode.enabled()))
        }
        "video_parts" => {
            let (i, l, _) = st.inputs(core, chat)?;
            let list = inside_chat(&l.cwd, a["list"].as_str().unwrap_or(""))?;
            let text = std::fs::read_to_string(&list).map_err(|e| format!("video_parts: can't read {}: {e}", list.display()))?;
            let parts = coool_core::ladder::video::parse_list(&text);
            if parts.is_empty() {
                return Err(format!("video_parts: {} lists no parts (did the ffmpeg command finish?)", list.display()));
            }
            let dir = list.parent().map(Path::to_path_buf).unwrap_or_default();
            let d = dir.to_string_lossy().into_owned();
            if a["answers"].as_bool() == Some(true) {
                let answers: Vec<Option<String>> = parts.iter().map(|p| std::fs::read_to_string(dir.join(format!("answer-{:03}.txt", p.index))).ok()).collect();
                return Ok(json!(coool_core::ladder::video::join(&parts, &answers)));
            }
            let sizes: Vec<Option<u64>> = parts.iter().map(|p| std::fs::metadata(dir.join(&p.file)).ok().map(|m| m.len())).collect();
            let model = i.ladder.video_model().ok_or("video_parts: this chat has no Antigravity lane")?.to_string();
            let limit = i.caps.video_limit_mb().v as u64 * 1_000_000;
            Ok(coool_core::ladder::video::parts_plan(&parts, &sizes, limit, &i.ladder.wall, &d, &model, a["question"].as_str().unwrap_or("Describe what happens."), i.cap()))
        }
        "spawn" if a["devices"].as_bool() == Some(true) && a["provider"].as_str().and_then(lanehelper::lane_cli).is_some() => Err("spawn: `devices` is for a Claude or Codex chat helper (computer use: `route` with role `computer-use`)".into()),
        "spawn" => match a["provider"].as_str().and_then(lanehelper::lane_cli) {
            Some(cli) if lanehelper::wants_chat(a) => spawn_opencode_chat(core, chat, cli, a),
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
                .map(|(id, x)| json!({ "helper": id, "kind": "chat", "provider": x.provider.label(), "model": x.model, "title": x.title, "state": if x.done.is_some() { "done" } else if !x.asking.is_empty() { "needs_you" } else if hub.chat(*id).is_some_and(|c| c.is_running()) { "running" } else { "ended" }, "worktree": x.worktree.as_ref().map(|w| &w.0), "branch": x.worktree.as_ref().map(|w| &w.1) }))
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
            release_devices(&st.device_claims, hid);
            Ok(json!(format!("helper {hid} stopped")))
        }
        _ => Err(format!("unknown tool {name}")),
    }
}

/// `budget` and `route` with OpenCode among their lanes say when each OpenCode form applies (`spawn_opencode`).
fn with_opencode_forms(mut v: Value, chats_on: bool) -> Value {
    let lists = |x: &Value| x.as_array().is_some_and(|a| a.iter().any(|l| l["provider"].as_str() == Some(LaneCli::Opencode.word())));
    if v["accounts"]["opencode"]["installed"].as_bool() == Some(true) || lists(&v["use"]) {
        v["spawn_opencode"] = json!(lanehelper::opencode_forms(chats_on));
    }
    v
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
    // The first spawn may wait for the CLIs' status: read before the slot's lock, which other spawns wait for.
    st.status(true);
    // The check and the slot under `spawning`; the slot counts as running until the helper is recorded (or fails).
    let (plan, launched, claim, n, slot) = {
        let _one = st.spawning.lock().unwrap();
        let (i, launched, mode) = st.inputs(core, chat)?;
        let plan = budget::spawn_check(&i, &req, &Caller { mode, allow_bypass: launched.ladder.bypass_helpers })?;
        let claim = if a["devices"].as_bool() == Some(true) {
            devices_provider(plan.provider)?;
            Some(DeviceClaim::take(core, chat, &launched)?)
        } else {
            None
        };
        let n = st.helpers.lock().unwrap().len() + st.reserved.load(Ordering::SeqCst) as usize + 1;
        (plan, launched, claim, n, Slot::take(&st.reserved))
    };
    let devices = claim.as_ref().map(|c| c.owner);
    let title = a["title"].as_str().map(str::to_string).unwrap_or_else(|| brief.lines().next().unwrap_or("").chars().take(60).collect());
    let worktree = if a["worktree"].as_bool() == Some(true) { Some(make_worktree(st, &launched.cwd, chat, n).map_err(|e| e.to_string())?) } else { None };
    let wt_guard = WorktreeGuard::new(&launched.cwd, worktree.as_ref());
    let cwd = match &worktree {
        Some(w) => helper_cwd(&launched.cwd, w)?,
        None => launched.cwd.clone(),
    };
    let ladder = child_ladder(&launched, &plan, chat, devices);
    // A computer-use helper reads first what it drives and what it never touches.
    let brief = if devices.is_some() { format!("{DEVICE_HELPER}\n\n{brief}") } else { brief };
    let opts = ChatOptions { provider: plan.provider, cwd, resume: None, model: Some(plan.model.clone()), permission_mode: Some(plan.permission_mode.clone()), ladder: Some(ladder), context: launched.context.clone(), account: launched_account(core, chat), fork: None, safe_commands: None, effort: None, ultracode: None };
    let app = st.app.get().ok_or("coool-ladder: not ready")?;
    let opts_cwd = opts.cwd.clone();
    let id = crate::start_chat_with(app, core, opts)?;
    st.helpers.lock().unwrap().insert(id, Helper { parent: chat, depth: plan.depth, provider: plan.provider, model: plan.model.clone(), title: title.clone(), worktree: worktree.clone(), started: Instant::now(), seq: 0, sent: false, last_text: String::new(), done: None, collected: false, cwd: opts_cwd, asking: Vec::new(), reported: Vec::new() });
    wt_guard.keep();
    if let Some(c) = claim {
        c.keep(id);
    }
    drop(slot);
    let has_setup = brief_after_setup(core, id, worktree.as_ref(), brief)?;
    Ok(json!({
        "helper": id,
        "provider": plan.provider.label(),
        "model": plan.model,
        "permission_mode": plan.permission_mode,
        "depth": plan.depth,
        "worktree": worktree.as_ref().map(|w| &w.0),
        "branch": worktree.as_ref().map(|w| &w.1),
        "setup": has_setup.then_some("the project's coool.json setup runs in the worktree first; the brief follows it"),
        "devices": devices.map(|_| "its coool-device tools drive this chat's sandbox Mac, Browser panel and iPhone simulator (never the person's own screen); don't drive them yourself until it reports"),
        "next": "collect its result with `wait`",
    }))
}

/// What a computer-use helper (`spawn` with `devices: true`, APP_SPEC "Ladder 3.17") reads above its brief.
pub const DEVICE_HELPER: &str = "You are a computer-use helper. Your `coool-device` tools drive your lead's sandbox Mac (`mac_*`), Browser panel (`browser_*`) and iPhone simulator, which the person watches live: use only those, never this Mac's own screen, apps or browser (no screenshots or input outside them, no `open`, AppleScript or GUI scripting from the shell). Observe first, act by element id, verify each step on the screen it returns, and for a routine stretch with checkable success hand it to `pilot_run`. Stop and report instead of anything destructive or outward-facing (buying, sending, posting, deleting, signing in) the brief doesn't name. Report what you did, what the final screen shows against each check in the brief, and where you got stuck.";

/// A computer-use spawn's hold on a chat's devices (APP_SPEC "Ladder 3.17"). The check and the claim happen under one
/// lock, so two spawns at once can't both pass; a spawn that fails lets go ([`Drop`]), one that succeeds hands the hold
/// to its helper ([`DeviceClaim::keep`]) for the helper's whole life: between its turns and through a restart, until
/// it is stopped (`stop`), closed or crashes.
struct DeviceClaim<'a> {
    claims: &'a Mutex<HashMap<usize, Option<usize>>>,
    owner: usize,
    kept: bool,
}

impl<'a> DeviceClaim<'a> {
    /// Claims the devices a new computer-use helper of `chat` drives (its own, or the ones its lead was lent).
    fn take(core: &'a Core, chat: usize, launched: &Launched) -> Result<Self, String> {
        let owner = coool_core::ladder::devices_of(Some(&launched.ladder), chat);
        // Lock order: the hub, then the claims.
        let hub = core.hub.lock().unwrap();
        let mut claims = core.ladder.device_claims.lock().unwrap();
        claim_devices(&mut claims, owner, |id| hub.chat(id).is_some_and(|c| c.is_running()) || hub.is_restarting(id))?;
        Ok(DeviceClaim { claims: &core.ladder.device_claims, owner, kept: false })
    }
    /// The helper is recorded: it holds the devices from now on.
    fn keep(mut self, helper: usize) {
        self.claims.lock().unwrap().insert(self.owner, Some(helper));
        self.kept = true;
    }
}

impl Drop for DeviceClaim<'_> {
    fn drop(&mut self) {
        if !self.kept {
            self.claims.lock().unwrap().remove(&self.owner);
        }
    }
}

/// The compare-and-set behind [`DeviceClaim`]: `owner`'s devices are claimed unless another spawn is starting a helper
/// on them, or a helper that holds them is alive (`alive`: its chat is open and running or restarting).
fn claim_devices(claims: &mut HashMap<usize, Option<usize>>, owner: usize, alive: impl Fn(usize) -> bool) -> Result<(), String> {
    match claims.get(&owner) {
        Some(None) => return Err("spawn: another computer-use helper is being started on these devices; `wait` for it first".into()),
        Some(Some(id)) if alive(*id) => return Err(format!("spawn: helper {id} drives these devices (until it is stopped or closed); `stop` it first: two helpers would fight over one screen")),
        _ => {}
    }
    claims.insert(owner, None);
    Ok(())
}

/// Only a Claude or Codex chat helper drives devices (an omitted provider is the lead's, which may be neither).
fn devices_provider(p: Provider) -> Result<(), String> {
    match p {
        Provider::Claude | Provider::Codex => Ok(()),
        _ => Err(format!("spawn: `devices` is for a Claude or Codex chat helper, not {} (computer use: `route` with role `computer-use`)", p.label())),
    }
}

/// A helper stopped by its lead lets go of the devices it held.
fn release_devices(claims: &Mutex<HashMap<usize, Option<usize>>>, helper: usize) {
    claims.lock().unwrap().retain(|_, h| *h != Some(helper));
}

/// Sends a new helper chat its brief. APP_SPEC "Project file": a new worktree of a project with a coool.json gets its
/// setup before the helper's first turn, on a thread so `spawn` answers at once; a failure or a skip reaches the helper
/// as one line above its brief. Ok(true): the setup runs first.
fn brief_after_setup(core: &Arc<Core>, id: usize, worktree: Option<&(String, String)>, brief: String) -> Result<bool, String> {
    let setup = worktree.filter(|w| crate::projectfile::main_root(Path::new(&w.0)).is_some_and(|r| r.join(crate::projectfile::FILE).exists()));
    if let Some(w) = setup {
        save_meta(core, id);
        let (core, path) = (core.clone(), PathBuf::from(&w.0));
        std::thread::Builder::new()
            .name("coool-ladder setup".into())
            .spawn(move || {
                let o = crate::projectfile::setup(&path);
                // After the brief: a chat is named after its first words, which are the brief's, not this note's.
                let brief = match o.note {
                    Some(n) => format!("{brief}\n\n{n}"),
                    None => brief,
                };
                send_brief(&core, id, &brief);
            })
            .map_err(|e| e.to_string())?;
        return Ok(true);
    }
    core.with_chat(id, |c| c.send_with(&brief, &[]))?;
    if let Some(h) = core.ladder.helpers.lock().unwrap().get_mut(&id) {
        h.sent = true;
    }
    save_meta(core, id);
    core.kick();
    Ok(false)
}

/// Another helper (a chat or a lane) works in `cwd` now (a write helper there needs its own worktree).
fn busy_in(core: &Core, cwd: &str) -> bool {
    let st = &core.ladder;
    let chats_here = {
        let hub = core.hub.lock().unwrap();
        let h = st.helpers.lock().unwrap();
        let chats = st.chats.lock().unwrap();
        h.iter().any(|(id, x)| {
            let dir = x.worktree.as_ref().map(|w| w.0.clone()).or_else(|| chats.get(&x.parent).map(|l| l.cwd.clone()));
            x.done.is_none() && hub.chat(*id).is_some_and(|c| c.is_running()) && dir.as_deref() == Some(cwd)
        })
    };
    chats_here || st.lanes.running_in(cwd)
}

/// `spawn {provider: "opencode", chat: true}` (APP_SPEC "Ladder 3.12"): a full OpenCode chat as the lead's helper,
/// in plan mode (read-only wall), or build (`workspace-write`) when `write` is asked and the lead may edit without
/// asking. The lane helpers' checks (depth, `can`'s preflight, a listed model, the parallel cap, write access, a
/// worktree for a write while another helper works here), behind the chats' own gate (`COOOL_ACP_CHATS=0`). It never
/// asks the person anything: its walls and coool's policy decide ([`track_asks`]).
fn spawn_opencode_chat(core: &Arc<Core>, chat: usize, cli: LaneCli, a: &Value) -> Result<Value, String> {
    lanehelper::chat_gate(cli, Provider::OpenCode.enabled())?;
    let st = &core.ladder;
    let req = lanehelper::Req::from_args(cli, a)?;
    // The first spawn may wait for the CLIs' status: read before the slot's lock, which other spawns wait for.
    let status = st.status(true);
    let (plan, launched, n, slot) = {
        let _one = st.spawning.lock().unwrap();
        let (i, launched, mode) = st.inputs(core, chat)?;
        let models: Vec<String> = status.opencode_models.iter().map(|m| m.id.clone()).collect();
        let busy_here = req.write && !req.worktree && busy_in(core, &launched.cwd);
        let plan = lanehelper::check(&req, &lanehelper::Ctx { inputs: &i, mode: &mode, models: &models, busy_here })?;
        let n = st.helpers.lock().unwrap().len() + st.lanes.count() + st.reserved.load(Ordering::SeqCst) as usize + 1;
        (plan, launched, n, Slot::take(&st.reserved))
    };
    let title = req.title.clone().unwrap_or_else(|| req.brief.lines().next().unwrap_or("").chars().take(60).collect());
    // Its wall is the lane wall, which refuses coool's data folder: the worktree goes where lane helpers' go.
    let worktree = if req.worktree { Some(make_worktree_in(&lanehelper::lane_worktrees()?, &launched.cwd, chat, n, WORKTREE_LIMIT).map_err(|e| e.to_string())?) } else { None };
    // Every failure from here until the helper is recorded removes the new worktree and its branch (review finding
    // 4, 0.10.2: an unattended-setup failure left them behind).
    let wt_guard = WorktreeGuard::new(&launched.cwd, worktree.as_ref());
    let cwd = match &worktree {
        Some(w) => helper_cwd(&launched.cwd, w)?,
        None => launched.cwd.clone(),
    };
    let opts = lanehelper::chat_options(&plan, &cwd);
    let app = st.app.get().ok_or("coool-ladder: not ready")?;
    let id = crate::start_chat_with(app, core, opts)?;
    // Nobody answers it: its questions are declined where its CLI runs, the moment they come (before its brief goes;
    // `poll` still declines any a host from before this call let through).
    // Fails closed: a helper that can't be made unattended (an older chat host, say) is stopped and gets no brief.
    unattended_or_stop(core.with_chat(id, |c| c.set_unattended(true)), || {
        let _ = core.with_chat(id, |c| {
            c.stop();
            Ok(())
        });
    })?;
    st.helpers.lock().unwrap().insert(id, Helper { parent: chat, depth: plan.depth, provider: Provider::OpenCode, model: plan.model.clone(), title, worktree: worktree.clone(), started: Instant::now(), seq: 0, sent: false, last_text: String::new(), done: None, collected: false, cwd, asking: Vec::new(), reported: Vec::new() });
    wt_guard.keep();
    drop(slot);
    let has_setup = brief_after_setup(core, id, worktree.as_ref(), req.brief.clone())?;
    Ok(json!({
        "helper": id,
        "kind": "chat",
        "provider": Provider::OpenCode.label(),
        "model": plan.model,
        "mode": lanehelper::chat_mode(&plan),
        "access": if plan.write { "workspace-write" } else { "read-only" },
        "depth": plan.depth,
        "worktree": worktree.as_ref().map(|w| &w.0),
        "branch": worktree.as_ref().map(|w| &w.1),
        "setup": has_setup.then_some("the project's coool.json setup runs in the worktree first; the brief follows it"),
        "next": "collect its result with `wait`; it never asks the person (its walls decide)",
    }))
}

/// An OpenCode chat helper's `set_unattended(true)` result: on failure the helper is stopped (`stop`) and the spawn
/// fails, so no brief is sent to a chat whose questions could reach the person.
fn unattended_or_stop<E: std::fmt::Display>(set: Result<(), E>, stop: impl FnOnce()) -> Result<(), String> {
    set.map_err(|e| {
        stop();
        format!("spawn: coool couldn't make the OpenCode helper decline its own questions ({e}), so it stopped it and sent no brief")
    })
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
    // The host's round trip runs after the hub is let go (a slow host must never hold every hub user meanwhile).
    let proxy = core.hub.lock().unwrap().chat(id).and_then(|c| c.host_proxy());
    if let Some(c) = proxy {
        c.set_meta(meta);
    }
}

/// The helper's own Ladder: the caller's, one level deeper, with only the tiers at or below the helper's model.
fn child_ladder(l: &Launched, plan: &budget::SpawnPlan, parent: usize, devices: Option<usize>) -> Ladder {
    let mut c = l.ladder.clone();
    let (own, other) = if plan.provider == l.provider { (c.tiers.clone(), c.cross.clone()) } else { (c.cross.clone(), c.tiers.clone()) };
    c.tiers = own.into_iter().filter(|t| coool_core::ladder::rank(plan.provider, &t.model) <= coool_core::ladder::rank(plan.provider, &plan.model)).collect();
    // A helper on a provider that can't lead (none is spawned as a chat today) gets no cross lane.
    c.cross = match coool_core::ladder::cross(plan.provider) {
        Some(other_p) => other.into_iter().filter(|t| budget::within(plan.provider, &plan.model, other_p, &t.model)).collect(),
        None => Vec::new(),
    };
    c.lead = plan.model.clone();
    // Edits without asking carry over to a Codex helper only from a lead whose mode says so for certain: a Codex
    // lead reports its approval policy, not its sandbox, so it may itself be read-only.
    let write = l.provider == Provider::Claude && plan.provider == Provider::Codex && budget::mode_level(plan.provider, &plan.permission_mode) == 2;
    c.helper = Some(HelperOf { parent, depth: plan.depth, devices, write });
    c.swarm = false;
    c.tools = true;
    c
}

/// A spawn's place among the running helpers, from its check until its helper is recorded (or the spawn fails).
struct Slot<'a>(&'a std::sync::atomic::AtomicU32);

impl<'a> Slot<'a> {
    fn take(n: &'a std::sync::atomic::AtomicU32) -> Self {
        n.fetch_add(1, Ordering::SeqCst);
        Slot(n)
    }
}

impl Drop for Slot<'_> {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}

/// How long `git worktree add` may take (a big checkout on a busy machine) before it is stopped.
const WORKTREE_LIMIT: Duration = Duration::from_secs(120);

/// Why a helper's worktree wasn't made.
#[derive(Debug, PartialEq)]
enum WorktreeError {
    EngineData,
    NotARepo,
    /// `git worktree add` ran past the limit and was stopped (with everything it started).
    TimedOut(Duration),
    Failed(String),
    Io(String),
}

impl std::fmt::Display for WorktreeError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::EngineData => write!(f, "spawn: coool doesn't run git inside a 3D engine's data folder (.davids)"),
            Self::NotARepo => write!(f, "spawn: `worktree` needs the project to be a git repository"),
            Self::TimedOut(d) => write!(f, "spawn: git worktree add took longer than {} s and was stopped (the machine may be busy); try again, or spawn without `worktree`", d.as_secs()),
            Self::Failed(e) => write!(f, "spawn: git worktree add failed: {e}"),
            Self::Io(e) => write!(f, "{e}"),
        }
    }
}

/// `git worktree add` of the caller's repository into coool's helper folder, on a new branch.
fn make_worktree(st: &State, cwd: &str, chat: usize, n: usize) -> Result<(String, String), WorktreeError> {
    make_worktree_in(&st.dir.get().cloned().ok_or(WorktreeError::Io("coool-ladder: no data folder".into()))?.join("helpers"), cwd, chat, n, WORKTREE_LIMIT)
}

/// The same, under `base`, `git worktree add` stopped after `limit`.
fn make_worktree_in(base: &Path, cwd: &str, chat: usize, n: usize, limit: Duration) -> Result<(String, String), WorktreeError> {
    if coool_core::project::in_engine_data(Path::new(cwd)) {
        return Err(WorktreeError::EngineData);
    }
    let top = run(Command::new("git").args(coool_core::gitcfg::NO_AUTO_MAINTENANCE).args(["-C", cwd, "rev-parse", "--show-toplevel"]), Duration::from_secs(10)).map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).ok_or(WorktreeError::NotARepo)?;
    let name = Path::new(&top).file_name().map(|s| s.to_string_lossy().into_owned()).unwrap_or_else(|| "project".into());
    let stamp = now_ms() % 1_000_000;
    let path = base.join(format!("{name}-{chat}-{n}-{stamp}"));
    let branch = format!("coool-helper/{chat}-{n}-{stamp}");
    std::fs::create_dir_all(base).map_err(|e| WorktreeError::Io(e.to_string()))?;
    let mut git = Command::new("git");
    git.args(coool_core::gitcfg::NO_AUTO_MAINTENANCE).args(["-C", &top, "worktree", "add", "-q", "-b", &branch]).arg(&path).arg("HEAD");
    match run_group(&mut git, limit) {
        Ok((true, _)) => Ok((path.to_string_lossy().into_owned(), branch)),
        Ok((false, err)) => Err(WorktreeError::Failed(err.trim().to_string())),
        Err(None) => {
            // What the stopped run left: its folder and branch (best effort).
            let _ = run(Command::new("git").args(coool_core::gitcfg::NO_AUTO_MAINTENANCE).args(["-C", &top, "worktree", "remove", "--force"]).arg(&path), Duration::from_secs(10));
            let _ = run(Command::new("git").args(coool_core::gitcfg::NO_AUTO_MAINTENANCE).args(["-C", &top, "branch", "-D", &branch]), Duration::from_secs(10));
            Err(WorktreeError::TimedOut(limit))
        }
        Err(Some(e)) => Err(WorktreeError::Io(e)),
    }
}

/// The folder a helper in the new worktree `wt` (its path and branch) works in: the lead's own folder `lead` at the
/// same place inside the worktree (`git rev-parse --show-prefix`), canonical, never the repository's root when the
/// lead works in a subfolder (that would widen its reach to the whole repository). When that folder can't be found
/// in the worktree (not committed, say) the worktree and its branch are removed and the spawn fails.
pub(super) fn helper_cwd(lead: &str, wt: &(String, String)) -> Result<String, String> {
    let git = || {
        let mut c = Command::new("git");
        c.args(coool_core::gitcfg::NO_AUTO_MAINTENANCE);
        c
    };
    let found = (|| {
        let prefix = run(git().args(["-C", lead, "rev-parse", "--show-prefix"]), Duration::from_secs(10))?;
        let prefix = prefix.trim_end_matches(['\n', '\r']);
        let root = Path::new(&wt.0).canonicalize().ok()?;
        let sub = root.join(prefix).canonicalize().ok()?;
        (sub.starts_with(&root) && sub.is_dir()).then(|| sub.to_string_lossy().into_owned())
    })();
    found.ok_or_else(|| {
        remove_worktree(lead, wt);
        "spawn: the lead's folder isn't in the new worktree (is it committed?); spawn without `worktree`, or from the repository's root".to_string()
    })
}

/// Removes a helper's worktree and its branch (`lead`: a folder of the repository it was made from).
fn remove_worktree(lead: &str, wt: &(String, String)) {
    let git = || {
        let mut c = Command::new("git");
        c.args(coool_core::gitcfg::NO_AUTO_MAINTENANCE);
        c
    };
    let _ = run(git().args(["-C", lead, "worktree", "remove", "--force", &wt.0]), Duration::from_secs(10));
    let _ = run(git().args(["-C", lead, "branch", "-D", &wt.1]), Duration::from_secs(10));
}

/// A helper's new worktree until the helper is recorded: dropped before [`WorktreeGuard::keep`] (any spawn error after
/// the worktree was made), the worktree and its branch are removed.
pub(super) struct WorktreeGuard(Option<(String, (String, String))>);

impl WorktreeGuard {
    pub(super) fn new(lead: &str, wt: Option<&(String, String)>) -> Self {
        WorktreeGuard(wt.map(|w| (lead.to_string(), w.clone())))
    }

    /// The helper is recorded: its worktree stays.
    pub(super) fn keep(mut self) {
        self.0 = None;
    }
}

impl Drop for WorktreeGuard {
    fn drop(&mut self) {
        if let Some((lead, wt)) = self.0.take() {
            remove_worktree(&lead, &wt);
        }
    }
}

/// Runs `cmd` in a process group of its own: (exited 0, stderr). Err(None): still running after `limit`, so the
/// whole group was killed; Err(Some(why)): it couldn't start.
fn run_group(cmd: &mut Command, limit: Duration) -> Result<(bool, String), Option<String>> {
    use std::os::unix::process::CommandExt;
    let mut child = cmd.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::piped()).process_group(0).spawn().map_err(|e| Some(e.to_string()))?;
    let pgid = child.id() as libc::pid_t;
    let err = child.stderr.take().map(|mut e| {
        std::thread::spawn(move || {
            let mut s = String::new();
            let _ = std::io::Read::read_to_string(&mut e, &mut s);
            s
        })
    });
    let t0 = Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(st)) => return Ok((st.success(), err.map(|e| e.join().unwrap_or_default()).unwrap_or_default())),
            Ok(None) if t0.elapsed() < limit => std::thread::sleep(Duration::from_millis(50)),
            _ => {
                // SAFETY: the group this child leads (pgid > 1: a child of this process).
                unsafe { libc::killpg(pgid, libc::SIGKILL) };
                let _ = child.wait();
                return Err(None);
            }
        }
    }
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
        let mut declines = Vec::new();
        let mut hs = st.helpers.lock().unwrap();
        let Some(h) = hs.get_mut(&id) else { continue };
        h.seq = next;
        for e in evs {
            declines.extend(track_asks(h, &e));
            match e.kind {
                ChatEventKind::AssistantMessage { text, parent_tool_id: None, .. } if !text.trim().is_empty() => h.last_text = text,
                ChatEventKind::TurnEnd { ok, .. } => h.done = Some((ok, h.last_text.clone())),
                // Its CLI hit a usage limit: every route leaves that CLI out for a while (APP_SPEC "Ladder 3.17").
                ChatEventKind::Limit { provider, .. } => st.lanes.mark_limited(LaneCli::of(provider)),
                ChatEventKind::Exited { .. } if h.done.is_none() => h.done = Some((false, format!("(the helper exited) {}", h.last_text))),
                // The person restarted the helper itself (the exit and the restart read together): it goes on.
                ChatEventKind::Restarted if h.done.as_ref().is_some_and(|d| d.1.starts_with("(the helper exited)")) => h.done = None,
                _ => {}
            }
        }
        if h.done.is_none() && !running {
            h.done = Some((false, format!("(the helper is no longer running) {}", h.last_text)));
        }
        drop(hs);
        // An OpenCode helper's request is declined at once (best effort: one already answered is gone).
        for rid in declines {
            if let Err(e) = core.with_chat(id, |c| c.respond_permission(&rid, false, false)) {
                eprintln!("coool-ladder: helper {id}: couldn't decline request {rid}: {e}");
            }
        }
    }
}

/// Keeps what a helper waits on the person for: a permission request or a question until the chat moves on (any state
/// but waiting), its turn ends or it exits. An OpenCode helper never asks the person (APP_SPEC "Ladder 3.12"): its
/// walls and coool's policy decide, so nothing is kept and the request id is returned, to be declined.
fn track_asks(h: &mut Helper, e: &coool_core::chat::ChatEvent) -> Option<String> {
    if h.provider == Provider::OpenCode {
        return match &e.kind {
            ChatEventKind::PermissionRequest { request_id, .. } | ChatEventKind::Question { request_id, .. } => Some(request_id.clone()),
            _ => None,
        };
    }
    match &e.kind {
        ChatEventKind::PermissionRequest { request_id, tool, summary, input, .. } => h.asking.push(asks::Ask { id: request_id.clone(), kind: "permission", tool: tool.clone(), summary: summary.clone(), input: input.clone(), questions: Vec::new(), since_ms: e.ts }),
        ChatEventKind::Question { request_id, questions } => h.asking.push(asks::Ask { id: request_id.clone(), kind: "question", tool: "question".into(), summary: String::new(), input: Value::Null, questions: questions.iter().map(|q| q.question.clone()).collect(), since_ms: e.ts }),
        ChatEventKind::State { state } if *state != ChatState::WaitingPermission => h.asking.clear(),
        ChatEventKind::TurnEnd { .. } | ChatEventKind::Exited { .. } | ChatEventKind::Restarted => h.asking.clear(),
        _ => {}
    }
    None
}

/// A helper waiting on the person for a request no `wait` reported yet, for at least the grace.
fn newly_blocked(h: &Helper, now: u64) -> bool {
    h.done.is_none() && h.asking.iter().any(|a| now.saturating_sub(a.since_ms) >= NEEDS_YOU_GRACE_MS && !h.reported.contains(&a.id))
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
        let (all, blocked) = {
            let h = st.helpers.lock().unwrap();
            let now = now_ms();
            (mine.iter().all(|i| h.get(i).is_some_and(|x| x.done.is_some())), mine.iter().any(|i| h.get(i).is_some_and(|x| newly_blocked(x, now))))
        };
        // A helper blocked on the person ends the wait early: the lead tells the person (APP_SPEC "Ladder").
        if (all && lanes.iter().all(|i| st.lanes.is_done(*i))) || blocked || t0.elapsed() >= limit {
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
                None if !x.asking.is_empty() => ("needs_you", None, String::new()),
                None => ("running", None, String::new()),
            };
            if state == "needs_you" {
                let now = now_ms();
                let asks: Vec<Value> = x.asking.iter().map(|a| asks::describe(a, &x.cwd)).collect();
                let waiting = x.asking.first().map(|a| now.saturating_sub(a.since_ms) / 1000).unwrap_or(0);
                x.reported.extend(x.asking.iter().map(|a| a.id.clone()));
                out.push(json!({ "helper": i, "title": x.title, "state": state, "asks": asks, "waiting_s": waiting, "model": x.model, "seconds": x.started.elapsed().as_secs(), "next": NEEDS_YOU_NEXT }));
                continue;
            }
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

/// A file the lead names, inside the chat's folder (canonical); anything else is refused.
fn inside_chat(cwd: &str, p: &str) -> Result<PathBuf, String> {
    let root = std::fs::canonicalize(cwd).map_err(|e| format!("this chat's folder can't be read: {e}"))?;
    let path = Path::new(p);
    let path = if path.is_absolute() { path.to_path_buf() } else { root.join(path) };
    let f = std::fs::canonicalize(&path).map_err(|_| format!("{p} doesn't exist"))?;
    if !f.starts_with(&root) {
        return Err(format!("{p} is outside this chat's folder: copy it into the project or a scratch folder in it first"));
    }
    Ok(f)
}

/// What ffprobe says of a video file (its size from the file itself); None: no ffprobe, or not a video it reads.
fn video_meta(f: &Path) -> Option<coool_core::ladder::video::Meta> {
    let bytes = std::fs::metadata(f).ok()?.len();
    let out = run(Command::new("ffprobe").args(["-v", "error", "-show_entries", "format=duration,bit_rate", "-of", "json"]).arg(f), Duration::from_secs(20))?;
    let v: Value = serde_json::from_str(&out).ok()?;
    let num = |k: &str| v["format"][k].as_str().and_then(|s| s.parse::<f64>().ok());
    Some(coool_core::ladder::video::Meta { bytes, duration_s: num("duration"), bitrate_bps: num("bit_rate").map(|b| b as u64) })
}

/// Settings > Ladder: each model's capability profile, the probe runs and the person's changes.
#[tauri::command(async)]
pub fn ladder_caps(core: tauri::State<'_, Arc<Core>>) -> CapsView {
    core.ladder.caps_view()
}

/// Settings > Ladder: a change to a default (`value` null: back to the default).
#[tauri::command(async)]
pub fn ladder_caps_set(core: tauri::State<'_, Arc<Core>>, key: String, field: String, value: Option<Value>) -> Result<CapsView, String> {
    core.ladder.caps_set(&key, &field, value)?;
    Ok(core.ladder.caps_view())
}

/// Settings > Ladder "Test capabilities": runs the probes now (one CLI, or every ready one) and returns the view.
#[tauri::command(async)]
pub fn ladder_caps_test(core: tauri::State<'_, Arc<Core>>, cli: Option<String>) -> Result<CapsView, String> {
    let which: Vec<LaneCli> = match cli.as_deref() {
        None | Some("") => Vec::new(),
        Some(w) => vec![LaneCli::ALL.into_iter().find(|c| c.word() == w).ok_or_else(|| format!("no lane {w:?}"))?],
    };
    core.ladder.run_probes(&which);
    Ok(core.ladder.caps_view())
}

/// The Ladder status for Settings and the composer chip: the CLIs, image generation and Codex's models.
#[tauri::command(async)]
pub fn ladder_status(core: tauri::State<'_, Arc<Core>>) -> Status {
    core.ladder.status(true)
}

/// A usage view (page, popover, panel) opened: OpenCode's and Antigravity's usage are read again if the reading is
/// stale ([`coool_core::usage_sched`]). Returns at once; the new status arrives as `ladder-status`.
#[tauri::command(async)]
pub fn ladder_usage_opened(core: tauri::State<'_, Arc<Core>>) {
    core.ladder.auto_usage(coool_core::usage_sched::Event::Opened, &[LaneCli::Opencode, LaneCli::Antigravity], true);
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
    use coool_core::usage_sched::BASE_MS;
    use coool_core::ladder::{Role, Tier};

    /// A worktree helper works in the lead's own subfolder inside the new worktree, never the repository's root;
    /// a subfolder the worktree lacks fails the spawn and leaves no worktree or branch behind.
    #[test]
    fn a_worktree_helper_keeps_the_leads_subfolder() {
        let base = PathBuf::from(format!("/private/tmp/coool-helper-cwd-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let repo = base.join("repo");
        for d in ["apps/one", "apps/two/confidential"] {
            std::fs::create_dir_all(repo.join(d)).unwrap();
            std::fs::write(repo.join(d).join("f.txt"), "x").unwrap();
        }
        std::fs::create_dir_all(repo.join("scratch")).unwrap();
        let g = |args: &[&str]| assert!(Command::new("git").args(coool_core::gitcfg::NO_AUTO_MAINTENANCE).arg("-C").arg(&repo).args(args).env("GIT_CONFIG_GLOBAL", "/dev/null").output().unwrap().status.success(), "git {args:?}");
        g(&["init", "-q"]);
        g(&["add", "apps"]);
        g(&["-c", "user.name=t", "-c", "user.email=t@t", "commit", "-q", "-m", "init"]);
        let lead = repo.join("apps/one").to_string_lossy().into_owned();
        let wt = make_worktree_in(&base.join("wts"), &lead, 1, 1, WORKTREE_LIMIT).unwrap();
        let cwd = helper_cwd(&lead, &wt).unwrap();
        assert_eq!(PathBuf::from(&cwd), Path::new(&wt.0).canonicalize().unwrap().join("apps/one"));
        assert!(PathBuf::from(&cwd).join("f.txt").exists());
        // From the root, the root.
        let root_cwd = helper_cwd(&repo.to_string_lossy(), &wt).unwrap();
        assert_eq!(PathBuf::from(root_cwd), Path::new(&wt.0).canonicalize().unwrap());
        // An uncommitted subfolder: refused, and the worktree and branch are gone.
        let lead2 = repo.join("scratch").to_string_lossy().into_owned();
        let wt2 = make_worktree_in(&base.join("wts"), &lead2, 1, 2, WORKTREE_LIMIT).unwrap();
        assert!(helper_cwd(&lead2, &wt2).unwrap_err().contains("isn't in the new worktree"));
        assert!(!Path::new(&wt2.0).exists());
        let branches = Command::new("git").arg("-C").arg(&repo).args(["branch", "--list", &wt2.1]).output().unwrap();
        assert!(String::from_utf8_lossy(&branches.stdout).trim().is_empty());
        let _ = std::fs::remove_dir_all(&base);
    }

    /// Review finding 4 (0.10.2): a spawn that fails after its worktree was made (the helper not made unattended, say)
    /// leaves no worktree or branch behind; a recorded helper keeps its own.
    #[test]
    fn a_failed_spawn_removes_its_worktree() {
        let base = PathBuf::from(format!("/private/tmp/coool-wt-guard-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let repo = base.join("repo");
        std::fs::create_dir_all(&repo).unwrap();
        std::fs::write(repo.join("f.txt"), "x").unwrap();
        let g = |args: &[&str]| assert!(Command::new("git").args(coool_core::gitcfg::NO_AUTO_MAINTENANCE).arg("-C").arg(&repo).args(args).env("GIT_CONFIG_GLOBAL", "/dev/null").output().unwrap().status.success(), "git {args:?}");
        g(&["init", "-q"]);
        g(&["add", "f.txt"]);
        g(&["-c", "user.name=t", "-c", "user.email=t@t", "commit", "-q", "-m", "init"]);
        let lead = repo.to_string_lossy().into_owned();
        let branch_exists = |b: &str| !String::from_utf8_lossy(&Command::new("git").arg("-C").arg(&repo).args(["branch", "--list", b]).output().unwrap().stdout).trim().is_empty();
        // A failure after the worktree was made (the same path as an unattended-setup failure): both gone.
        let failing = |wt: &(String, String)| -> Result<(), String> {
            let guard = WorktreeGuard::new(&lead, Some(wt));
            unattended_or_stop(Err("unknown call Unattended"), || ())?;
            guard.keep();
            Ok(())
        };
        let wt = make_worktree_in(&base.join("wts"), &lead, 1, 1, WORKTREE_LIMIT).unwrap();
        assert!(Path::new(&wt.0).exists() && branch_exists(&wt.1));
        assert!(failing(&wt).is_err());
        assert!(!Path::new(&wt.0).exists() && !branch_exists(&wt.1), "the failed spawn's worktree and branch are gone");
        // Recorded: kept.
        let wt2 = make_worktree_in(&base.join("wts"), &lead, 1, 2, WORKTREE_LIMIT).unwrap();
        WorktreeGuard::new(&lead, Some(&wt2)).keep();
        assert!(Path::new(&wt2.0).exists() && branch_exists(&wt2.1));
        let _ = std::fs::remove_dir_all(&base);
    }

    /// A helper that can't be made unattended is stopped and the spawn fails (no brief); one that can goes on.
    #[test]
    fn a_helper_not_made_unattended_is_stopped() {
        let mut stopped = false;
        let e = unattended_or_stop(Err("unknown call Unattended"), || stopped = true).unwrap_err();
        assert!(stopped && e.contains("sent no brief") && e.contains("unknown call Unattended"), "{e}");
        let mut stopped = false;
        assert!(unattended_or_stop(Ok::<(), String>(()), || stopped = true).is_ok() && !stopped);
    }

    fn helper(parent: usize) -> Helper {
        Helper { parent, depth: 1, provider: Provider::Claude, model: "haiku".into(), title: "t".into(), worktree: None, started: Instant::now(), seq: 0, sent: true, last_text: String::new(), done: None, collected: false, cwd: "/p".into(), asking: Vec::new(), reported: Vec::new() }
    }

    fn opts(tools: bool) -> ChatOptions {
        ChatOptions { provider: Provider::Claude, cwd: "/p".into(), resume: None, model: Some("sonnet".into()), permission_mode: None, ladder: Some(Ladder { tools, ..Default::default() }), context: None, account: None, fork: None, safe_commands: None, effort: None, ultracode: None }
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
        let go = budget::Cli { installed: true, version: Some("1.17.18".into()), logged_in: Some(true), plan: Some("OpenCode Go".into()), ..Default::default() };
        let t = 1_000_000_000;
        // Off, not installed, not signed in, sign-in unknown: never asked (and nothing shown).
        assert_eq!(go_limits_due(false, &go, 0, t, BASE_MS), None);
        assert_eq!(go_limits_due(true, &budget::Cli::default(), 0, t, BASE_MS), None);
        assert_eq!(go_limits_due(true, &budget::Cli { logged_in: Some(false), ..go.clone() }, 0, t, BASE_MS), None);
        assert_eq!(go_limits_due(true, &budget::Cli { logged_in: None, ..go.clone() }, 0, t, BASE_MS), None);
        // Never asked: now. In the background at most every few minutes; the refresh button every few seconds.
        assert_eq!(go_limits_due(true, &go, 0, t, BASE_MS), Some(true));
        assert_eq!(go_limits_due(true, &go, t, t + BASE_MS - 1, BASE_MS), Some(false));
        assert_eq!(go_limits_due(true, &go, t, t + BASE_MS, BASE_MS), Some(true));
        assert_eq!(go_limits_due(true, &go, t, t + REFRESH_GAP_MS - 1, REFRESH_GAP_MS), Some(false));
        assert_eq!(go_limits_due(true, &go, t, t + REFRESH_GAP_MS, REFRESH_GAP_MS), Some(true));
        assert!(BASE_MS >= 60_000);
    }

    #[test]
    fn forbidding_opencode_go_limits_forgets_them_and_a_failure_replaces_the_windows() {
        let st = State::default();
        let w = coool_core::opencode_go::parse_usage(r#"{"usage":{"weekly":{"status":"ok","percent":20,"resetsAt":"2026-11-23T00:00:00Z"}}}"#, 1).unwrap();
        {
            let mut s = st.status.lock().unwrap();
            State::apply_go_limits(&mut s, GoLimits::Read(Ok(w)));
            assert_eq!(s.opencode_usage.as_ref().map(Vec::len), Some(1));
            State::apply_go_limits(&mut s, GoLimits::Keep);
            assert!(s.opencode_usage.is_some());
        }
        st.forbid_opencode_limits();
        let s = st.status.lock().unwrap().clone();
        assert!(s.opencode_usage.is_none() && s.opencode_usage_error.is_none());
        // Forbidden (a self-test): the key is never read, whatever the gap.
        assert_eq!(st.go_limits(&budget::Cli { installed: true, logged_in: Some(true), ..Default::default() }, 0), GoLimits::Clear);
        let mut s = s;
        State::apply_go_limits(&mut s, GoLimits::Read(Err(coool_core::opencode_go::Failure::Refused.line())));
        assert!(s.opencode_usage.is_none() && s.opencode_usage_error.as_deref().is_some_and(|e| e.contains("opencode auth login")), "nothing read before: nothing shown");
        let st = State::default();
        st.status.lock().unwrap().antigravity_checked_ms = now_ms();
        let s = st.refresh_cli(coool_core::ladder::LaneCli::Antigravity);
        assert!(!s.antigravity.installed && st.pressed.lock().unwrap().is_empty(), "read a moment ago: no `agy` call");
        // Only OpenCode and Antigravity have the button.
        let s = st.refresh_cli(coool_core::ladder::LaneCli::Codex);
        assert!(!s.codex.installed && st.pressed.lock().unwrap().is_empty());
    }

    #[test]
    fn a_failed_antigravity_read_keeps_the_last_good_limits_and_their_time() {
        let w = |p: f64| vec![coool_core::usage::UsageWindow { id: "w".into(), label: "Weekly".into(), kind: "weekly".into(), used_percent: Some(p), resets_ms: None, window_minutes: None, model: None, severity: None, binding: None, as_of_ms: 1, detail: None }];
        let ok = budget::Cli { installed: true, logged_in: Some(true), ..Default::default() };
        let mut s = Status::default();
        assert_eq!(put_agy(&mut s, ok.clone(), vec![], Some(w(40.0)), 100), Some(true));
        assert_eq!((s.antigravity_checked_ms, s.antigravity_usage.as_ref().map(Vec::len)), (100, Some(1)));
        // `agy usage` failed: the reading and its time stay, so "Updated ... ago" is the reading's age.
        assert_eq!(put_agy(&mut s, ok.clone(), vec![], None, 900), Some(false));
        assert_eq!((s.antigravity_checked_ms, s.antigravity_usage.as_ref().map(Vec::len)), (100, Some(1)));
        // Signed out: nothing to read, nothing shown.
        let out = budget::Cli { logged_in: Some(false), ..ok };
        assert_eq!(put_agy(&mut s, out, vec![], None, 1_000), None);
        assert_eq!((s.antigravity_checked_ms, s.antigravity_usage.is_none()), (1_000, true));
    }

    #[test]
    fn concurrent_status_reads_share_one_slow_read() {
        let f = Arc::new(SingleFlight::default());
        let value = Arc::new(Mutex::new("not installed"));
        let reads = Arc::new(std::sync::atomic::AtomicU32::new(0));
        let hs: Vec<_> = (0..2)
            .map(|i| {
                let (f, value, reads) = (f.clone(), value.clone(), reads.clone());
                std::thread::spawn(move || {
                    std::thread::sleep(Duration::from_millis(i * 50));
                    f.run(|| {
                        reads.fetch_add(1, Ordering::SeqCst);
                        std::thread::sleep(Duration::from_millis(300));
                        *value.lock().unwrap() = "installed";
                    });
                    *value.lock().unwrap()
                })
            })
            .collect();
        for h in hs {
            assert_eq!(h.join().unwrap(), "installed", "both reads see the fresh result");
        }
        assert_eq!(reads.load(Ordering::SeqCst), 1, "exactly one underlying read");
    }

    #[test]
    fn background_reads_wait_and_back_off_per_cli() {
        let st = State::default();
        assert!(st.claim_background(LaneCli::Antigravity), "never read: now");
        assert!(!st.claim_background(LaneCli::Antigravity), "one read at a time");
        st.release_background(LaneCli::Antigravity, Some(false));
        assert!(!st.claim_background(LaneCli::Antigravity), "inside the wait");
        assert_eq!(st.background_gap(LaneCli::Antigravity), 2 * BASE_MS, "one failure doubles it");
        assert_eq!(st.background_gap(LaneCli::Opencode), BASE_MS, "each CLI has its own");
        assert!(st.claim_background(LaneCli::Opencode));
        // A self-test reads nothing by itself.
        st.forbid_auto_usage();
        st.auto_usage(coool_core::usage_sched::Event::Tick, &[LaneCli::Opencode], true);
        assert!(st.auto.lock().unwrap().opencode.in_flight, "unchanged: nothing new was started");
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
    fn a_helper_blocked_on_the_person_ends_a_wait_once_per_request() {
        use coool_core::chat::ChatEvent;
        let ev = |ts: u64, kind: ChatEventKind| ChatEvent { seq: 1, ts, kind };
        let perm = |id: &str| ChatEventKind::PermissionRequest { request_id: id.into(), tool: "Bash".into(), summary: "Bash · rm -rf x".into(), input: json!({"command": "rm -rf x"}), remember: vec![] };
        let mut h = helper(1);
        track_asks(&mut h, &ev(1_000, perm("r1")));
        track_asks(&mut h, &ev(1_000, ChatEventKind::State { state: ChatState::WaitingPermission }));
        assert!(!newly_blocked(&h, 1_000 + NEEDS_YOU_GRACE_MS - 1), "a quick answer doesn't interrupt the wait");
        assert!(newly_blocked(&h, 1_000 + NEEDS_YOU_GRACE_MS));
        // Reported once: the next wait doesn't return for it again.
        h.reported.push("r1".into());
        assert!(!newly_blocked(&h, 1_000_000));
        // Answered (the chat works again), then a new request: that one ends the next wait.
        track_asks(&mut h, &ev(2_000, ChatEventKind::State { state: ChatState::Working }));
        assert!(h.asking.is_empty());
        track_asks(&mut h, &ev(3_000, perm("r2")));
        assert!(newly_blocked(&h, 3_000 + NEEDS_YOU_GRACE_MS));
        // A finished helper never needs the person.
        h.done = Some((true, "ok".into()));
        assert!(!newly_blocked(&h, 1_000_000));
        // An auto-allowed request never blocks.
        let mut h = helper(1);
        track_asks(&mut h, &ev(1_000, ChatEventKind::AutoAllowed { request_id: "r3".into(), tool: "Bash".into(), command: "cp a b".into(), reason: "copies".into() }));
        assert!(h.asking.is_empty());
    }

    #[test]
    fn an_opencode_helper_never_needs_the_person() {
        use coool_core::chat::{ChatEvent, Question};
        let ev = |ts: u64, kind: ChatEventKind| ChatEvent { seq: 1, ts, kind };
        let mut h = Helper { provider: Provider::OpenCode, model: "opencode-go/glm-5.2".into(), ..helper(1) };
        let q = Question { id: "_".into(), header: String::new(), question: "Which file?".into(), options: Vec::new(), multi_select: false, allow_other: true, secret: false };
        // Its requests are handed back to be declined, never kept for the person.
        assert_eq!(track_asks(&mut h, &ev(1_000, ChatEventKind::Question { request_id: "q1".into(), questions: vec![q] })), Some("q1".into()));
        let perm = ChatEventKind::PermissionRequest { request_id: "p1".into(), tool: "edit".into(), summary: "edit a".into(), input: json!({}), remember: vec![] };
        assert_eq!(track_asks(&mut h, &ev(1_000, perm)), Some("p1".into()));
        assert_eq!(track_asks(&mut h, &ev(1_000, ChatEventKind::State { state: ChatState::WaitingPermission })), None);
        assert!(h.asking.is_empty());
        assert!(!newly_blocked(&h, 1_000_000), "`wait` never reports needs_you for it");
        // A Claude helper's same question is the person's.
        let mut c = helper(1);
        let q = Question { id: "_".into(), header: String::new(), question: "Which file?".into(), options: Vec::new(), multi_select: false, allow_other: true, secret: false };
        assert_eq!(track_asks(&mut c, &ev(1_000, ChatEventKind::Question { request_id: "q1".into(), questions: vec![q] })), None);
        assert!(newly_blocked(&c, 1_000_000));
    }

    #[test]
    fn budget_route_and_can_say_when_each_opencode_form_applies() {
        let installed = json!({ "accounts": { "opencode": { "installed": true } } });
        let on = with_opencode_forms(installed.clone(), true);
        let s = on["spawn_opencode"].as_str().unwrap();
        assert!(s.contains("one-shot lane") && s.contains("`chat: true`") && s.contains("build with `write`") && s.contains("never asks"), "{s}");
        let off = with_opencode_forms(installed, false);
        let s = off["spawn_opencode"].as_str().unwrap();
        assert!(s.contains("one-shot lane") && !s.contains("`chat: true`") && s.contains("off"), "{s}");
        // `route` naming an OpenCode lane says it too; without OpenCode, nothing is added.
        assert!(with_opencode_forms(json!({ "use": [{ "provider": "opencode", "model": "m" }] }), true)["spawn_opencode"].is_string());
        assert!(with_opencode_forms(json!({ "use": [{ "provider": "codex", "model": "m" }], "accounts": { "opencode": { "installed": false } } }), true).get("spawn_opencode").is_none());
        // The tools tell the lead about the chat form, and only for OpenCode.
        let t = tools().to_string();
        assert!(t.contains("\"chat\"") && t.contains("`opencode` with `chat: true`"));
        assert!(INSTRUCTIONS.contains("Claude, Codex or OpenCode"));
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
        let c = child_ladder(&l, &plan, 7, None);
        assert_eq!(c.tiers.iter().map(|t| t.model.as_str()).collect::<Vec<_>>(), ["sonnet", "haiku"]);
        assert_eq!(c.cross.iter().map(|t| t.model.as_str()).collect::<Vec<_>>(), ["gpt-6-luna"], "Sonnet doesn't get Codex's top");
        assert_eq!(c.helper, Some(HelperOf { parent: 7, depth: 1, devices: None, write: false }));
        assert!(!c.swarm);
        // A Codex helper of a Claude lead: Codex tiers become its own, Claude's its cross lanes.
        let plan = budget::SpawnPlan { provider: Provider::Codex, model: "gpt-6-luna".into(), permission_mode: "untrusted".into(), depth: 1 };
        let c = child_ladder(&l, &plan, 7, None);
        assert_eq!(c.tiers.iter().map(|t| t.model.as_str()).collect::<Vec<_>>(), ["gpt-6-luna"]);
        assert!(c.cross.is_empty(), "Luna is below every Claude model");
        // A computer-use helper on terra keeps the lead's devices in its record.
        let plan = budget::SpawnPlan { provider: Provider::Codex, model: "gpt-6.1-terra".into(), permission_mode: "untrusted".into(), depth: 1 };
        let c = child_ladder(&l, &plan, 7, Some(7));
        assert_eq!(c.helper.and_then(|h| h.devices), Some(7));
        assert_eq!(coool_core::ladder::devices_of(Some(&c), 12), 7);
        assert!(DEVICE_HELPER.contains("never this Mac's own screen"));
    }

    #[test]
    fn one_computer_use_helper_per_device_set_even_when_spawned_at_once() {
        let claims = Mutex::new(HashMap::new());
        let wins = std::sync::atomic::AtomicU32::new(0);
        std::thread::scope(|s| {
            for _ in 0..8 {
                s.spawn(|| {
                    if claim_devices(&mut claims.lock().unwrap(), 3, |_| false).is_ok() {
                        wins.fetch_add(1, Ordering::SeqCst);
                    }
                });
            }
        });
        assert_eq!(wins.load(Ordering::SeqCst), 1);
        assert!(claim_devices(&mut claims.lock().unwrap(), 3, |_| false).unwrap_err().contains("being started"));
        assert!(claim_devices(&mut claims.lock().unwrap(), 4, |_| false).is_ok(), "other devices are free");
        // A failed spawn lets go; a kept one holds for the helper's life.
        drop(DeviceClaim { claims: &claims, owner: 4, kept: false });
        assert!(!claims.lock().unwrap().contains_key(&4));
        DeviceClaim { claims: &claims, owner: 3, kept: false }.keep(9);
        // Between turns or restarting (alive): still held, whatever its last turn said.
        assert!(claim_devices(&mut claims.lock().unwrap(), 3, |id| id == 9).unwrap_err().contains("helper 9 drives"));
        // Closed or crashed (not alive): free again.
        assert!(claim_devices(&mut claims.lock().unwrap(), 3, |_| false).is_ok());
        // Stopped by its lead: released.
        claims.lock().unwrap().insert(3, Some(9));
        release_devices(&claims, 9);
        assert!(claim_devices(&mut claims.lock().unwrap(), 3, |_| true).is_ok());
    }

    #[test]
    fn only_claude_and_codex_helpers_drive_devices() {
        assert!(devices_provider(Provider::Claude).is_ok() && devices_provider(Provider::Codex).is_ok());
        assert!(devices_provider(Provider::OpenCode).unwrap_err().contains("Claude or Codex"));
        assert!(devices_provider(Provider::Antigravity).is_err());
    }

    #[test]
    fn route_and_can_know_computer_use_and_spawn_offers_devices() {
        let t = tools();
        let spawn = t.as_array().unwrap().iter().find(|x| x["name"] == "spawn").unwrap();
        assert_eq!(spawn["inputSchema"]["properties"]["devices"]["type"], "boolean");
        assert!(t.to_string().contains("computer-use"));
        assert!(spawn["description"].as_str().unwrap().contains("helpers can draw on this folder's design canvas"));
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

    /// The large-video path for real, as a lead would follow it: `can video <path>` on a >100 MB file
    /// (COOOL_VIDEO, made with ffmpeg in /private/tmp, a coloured band that changes every 30 s), its split command run,
    /// `video_parts` for the parts, each part watched by the cheapest Gemini inside the installed app's wall (in
    /// parallel), and the answers joined with shifted timestamps. Also asks for the whole file once, to record the
    /// reader's refusal. `COOOL_VIDEO=/private/tmp/coool-video-run/talk.mp4 cargo test -p coool-app --lib
    /// real_split_video -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn real_split_video() {
        use coool_core::ladder::video;
        crate::env::adopt_login_path();
        let path = std::env::var("COOOL_VIDEO").unwrap_or_else(|_| "/private/tmp/coool-video-run/talk.mp4".into());
        let wall_exe = "/Applications/coool.app/Contents/MacOS/coool";
        let wall = format!("'{wall_exe}' --coool-lane-wall");
        let model = "gemini-4-hydrogen-low";
        let st = read_status_now();
        let runs: Vec<ProbeRun> = std::fs::read("/private/tmp/coool-cap-probe/result.json").ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
        let ladder = Ladder { extra: vec![coool_core::ladder::ExtraLanes { cli: LaneCli::Antigravity, tiers: vec![Tier { role: Role::Bulk, model: model.into(), label: String::new() }] }], wall: wall.clone(), tools: true, ..Default::default() };
        let i = Inputs {
            now_ms: now_ms(),
            provider: Provider::Claude,
            model: "claude-opus-5-5".into(),
            ladder,
            claude: st.claude.clone(),
            codex: st.codex.clone(),
            opencode: st.opencode.clone(),
            antigravity: st.antigravity.clone(),
            usage_claude: None,
            usage_codex: None,
            usage_antigravity: Vec::new(),
            opencode_spend: None,
            usage_opencode: Vec::new(),
            opencode_usage_error: None,
            image: ImageCap::default(),
            ffmpeg: st.ffmpeg,
            pilot_key: st.pilot_key,
            load: load(),
            running: 0,
            reserve: 10.0,
            caps: Book::build(&offered(&st), &runs, &versions(&st), None, &Default::default()),
            unavailable: Vec::new(),
        };
        let file = std::fs::canonicalize(&path).unwrap();
        let meta = video_meta(&file).expect("ffprobe reads it");
        println!("META {meta:?}");
        let f = file.to_string_lossy().into_owned();
        let v = budget::video_plan(&i, &f, Some(&meta), None);
        println!("CAN_VIDEO {}", serde_json::to_string_pretty(&v).unwrap());
        assert!(v.ok && v.reason.contains("split it into"), "{v:?}");
        let sh = |cmd: &str| {
            let t0 = Instant::now();
            let o = Command::new("/bin/sh").args(["-c", cmd]).stdin(Stdio::null()).output().unwrap();
            (o.status.success(), String::from_utf8_lossy(&o.stdout).into_owned(), String::from_utf8_lossy(&o.stderr).into_owned(), t0.elapsed().as_secs_f64())
        };
        // The whole file, once: the reader's refusal.
        let folder = file.parent().unwrap().to_string_lossy().into_owned();
        let whole = format!("{wall} read-only {} -- agy -p {} --model {model} --output-format text --print-timeout 240s < /dev/null", video::q(&folder), video::q(&format!("Watch the video file {f} and say how long it is. If the file can't be read, quote the exact error message.")));
        let (_, out, err, secs) = sh(&whole);
        println!("WHOLE ({secs:.1}s) {}", format!("{out}\n{err}").trim());
        // The plan's own commands: the split (as `can` gives it), then video_parts.
        let lim = i.caps.video_limit_mb().v as u64 * 1_000_000;
        let video::Plan::Split { part_s, .. } = video::plan(&meta, lim) else { panic!("not a split") };
        let stem = file.file_stem().unwrap().to_string_lossy().into_owned();
        let scratch = format!("{folder}/coool-video-{stem}");
        let split = format!("mkdir -p {} && {}", video::q(&scratch), video::split_command(&f, &scratch, part_s));
        assert!(v.reason.contains(&split), "the plan names this exact command");
        let (ok, _, err, secs) = sh(&split);
        println!("SPLIT ({secs:.1}s) ok={ok} {err}");
        let list = std::fs::read_to_string(format!("{scratch}/parts.csv")).unwrap();
        println!("PARTS.CSV\n{list}");
        let parts = video::parse_list(&list);
        let sizes: Vec<Option<u64>> = parts.iter().map(|p| std::fs::metadata(format!("{scratch}/{}", p.file)).ok().map(|m| m.len())).collect();
        let q = "List every time the wide coloured band across the top of the frame changes colour: the timestamp and the new colour, one per line as `m:ss colour`. Start with the colour at 0:00.";
        let plan = video::parts_plan(&parts, &sizes, lim, &wall, &scratch, model, q, i.cap());
        println!("VIDEO_PARTS {}", serde_json::to_string_pretty(&plan).unwrap());
        assert!(plan["parts"].as_array().unwrap().iter().all(|p| p.get("over_limit").is_none()), "every part under the limit");
        // Each part's lane, in parallel.
        let hs: Vec<_> = plan["parts"].as_array().unwrap().iter().map(|p| {
            let cmd = p["run"].as_str().unwrap().to_string();
            std::thread::spawn(move || {
                let t0 = Instant::now();
                let o = Command::new("/bin/sh").args(["-c", &cmd]).stdin(Stdio::null()).output().unwrap();
                (o.status.success(), String::from_utf8_lossy(&o.stderr).into_owned(), t0.elapsed().as_secs_f64())
            })
        }).collect();
        for (k, h) in hs.into_iter().enumerate() {
            let (ok, err, secs) = h.join().unwrap();
            println!("PART {} ({secs:.1}s) ok={ok} {}", k + 1, err.trim());
        }
        let answers: Vec<Option<String>> = parts.iter().map(|p| std::fs::read_to_string(format!("{scratch}/answer-{:03}.txt", p.index)).ok()).collect();
        for (k, a) in answers.iter().enumerate() {
            println!("ANSWER {} (as the lane wrote it)\n{}", k + 1, a.as_deref().unwrap_or("(none)").trim());
        }
        let joined = video::join(&parts, &answers);
        println!("JOINED\n{joined}");
        // Against the truth: each colour starts at a multiple of 30 s.
        let truth = [("red", 0), ("green", 30), ("blue", 60), ("yellow", 90), ("magenta", 120), ("cyan", 150), ("white", 180)];
        // The first m:ss (or h:mm:ss) on a line, in seconds.
        let first_time = |l: &str| -> Option<i64> {
            l.split(|c: char| !(c.is_ascii_digit() || c == ':')).find_map(|w| {
                let n: Vec<i64> = w.split(':').map(|x| x.parse().ok()).collect::<Option<_>>()?;
                match n[..] {
                    [m, s] if s < 60 => Some(m * 60 + s),
                    [h, m, s] if s < 60 && m < 60 => Some(h * 3600 + m * 60 + s),
                    _ => None,
                }
            })
        };
        for (colour, at) in truth {
            let said: Vec<i64> = joined.lines().filter(|l| l.to_lowercase().contains(colour)).filter_map(first_time).collect();
            println!("TRUTH {colour:<8} at {:>4}  said {:?}", video::clock(at as f64), said.iter().map(|s| video::clock(*s as f64)).collect::<Vec<_>>());
        }
        let _ = std::fs::remove_dir_all(&scratch);
    }

    /// The real capability book on this Mac: the CLIs' lists, the probe runs in /private/tmp/coool-cap-probe/result.json
    /// (from `capprobe::tests::real_capability_probes`), written to /private/tmp/coool-cap-probe/book.json (the browser
    /// preview's mock) with the compact form budget gives per model.
    /// `cargo test -p coool-app --lib real_caps_book -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn real_caps_book() {
        crate::env::adopt_login_path();
        let st = read_status_now();
        let runs: Vec<ProbeRun> = serde_json::from_slice(&std::fs::read("/private/tmp/coool-cap-probe/result.json").unwrap()).unwrap();
        let image = st.image.available;
        let book = Book::build(&offered(&st), &runs, &versions(&st), image, &Default::default());
        for m in &book.models {
            println!("CAPS {:<11} {:<32} {}", m.cli.word(), m.model, book.compact(m.cli, &m.model, false));
        }
        let out = json!({ "book": book, "runs": runs, "versions": versions(&st) });
        std::fs::write("/private/tmp/coool-cap-probe/book.json", serde_json::to_vec_pretty(&out).unwrap()).unwrap();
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
            pilot_key: false,
            load: load(),
            running: 0,
            reserve: ladder.reserve,
            caps: Book::default(),
            unavailable: Vec::new(),
        };
        let mut i = i;
        let st = read_status_now();
        let runs: Vec<ProbeRun> = std::fs::read("/private/tmp/coool-cap-probe/result.json").ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
        i.caps = Book::build(&offered(&st), &runs, &versions(&st), st.image.available, &Default::default());
        i.ffmpeg = st.ffmpeg;
        println!("BUDGET {}", serde_json::to_string_pretty(&budget::report(&i)).unwrap());
        for (role, needs) in [(Some("exec"), vec![caps::Need::Shell]), (None, vec![caps::Need::ImageInput]), (None, vec![caps::Need::VideoInput]), (Some("bulk"), vec![caps::Need::PdfInput])] {
            println!("ROUTE {role:?} {:?} {}", needs.iter().map(|n| n.word()).collect::<Vec<_>>(), serde_json::to_string_pretty(&budget::route_for(&i, role, &needs)).unwrap());
        }
        println!("CAN shell {}", serde_json::to_string(&budget::preflight(&i, Lane::parse("shell").unwrap())).unwrap());
        println!("FIRST {}", budget::first_choices(&i));
        for what in ["opencode", "antigravity", "gemini", "codex", "video"] {
            println!("CAN {what} {}", serde_json::to_string(&budget::preflight(&i, Lane::parse(what).unwrap())).unwrap());
        }
    }
}
