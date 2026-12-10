//! What a Ladder lead may plan with, and what coool refuses (pure; the app gathers the inputs).
//!
//! - [`report`]: the `budget` tool's answer: the lead's model, each account's plan, every limit window with its use
//!   and reset time, the models on each provider with a relative cost, whether image generation is available, the
//!   machine's load, the helpers running and the parallel cap that follows from all of it.
//! - [`route`]: per role, the lanes that can take it, ranked by room: a provider whose windows are used more slowly
//!   than their time passes has room ([`room`]); one inside the reserve, not installed or not logged in is left out.
//! - [`preflight`]: the `can` tool: before an image or cross-provider request (or a `spawn`), yes or no, with the
//!   reason and what to do instead. Nothing is sent when it says no.
//! - [`spawn_check`]: the `spawn` tool's limits: depth, concurrency, model (never above the caller), budget and
//!   permissions (never wider than the caller's; Bypass only when the caller runs in it and the person allowed it for
//!   helpers).

use super::{ImageLane, LaneCli, Ladder, Role, Tier, rank};
use crate::model::Provider;
use crate::usage::PlanUsage;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

/// Above this share of a window used, the lead plans narrow (fewer, cheaper helpers).
pub const TIGHT_PERCENT: f64 = 80.0;
/// Default reserve: requests and spawns on a provider stop when any of its windows has less than this left.
pub const DEFAULT_RESERVE: f64 = 10.0;

/// Whether one CLI can be used from here.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Cli {
    pub installed: bool,
    /// `codex --version` / `claude --version`.
    pub version: Option<String>,
    /// From the CLI's own status command (`codex login status`, `claude auth status`, `opencode auth list`), or for
    /// Gemini CLI (which has no status command) whether a sign-in exists at all; None: unknown.
    pub logged_in: Option<bool>,
    /// The plan when the CLI itself names it ("OpenCode Go"); the usage reading names Claude's and Codex's.
    #[serde(default)]
    pub plan: Option<String>,
}

/// Whether this Codex can generate images: read from its own feature list (`codex features list`, which spends no
/// usage), cached by coool per Codex version.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct ImageCap {
    /// The Codex version it was checked on.
    pub version: Option<String>,
    /// `image_generation` is on in that version; None: not checked.
    pub available: Option<bool>,
}

/// `image_generation` from `codex features list` output (`name  stage  enabled` per line).
pub fn parse_image_feature(features: &str) -> Option<bool> {
    features.lines().find_map(|l| {
        let mut w = l.split_whitespace();
        (w.next()? == "image_generation").then(|| l.split_whitespace().last() == Some("true"))
    })
}

/// The machine, as coool reads it.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Load {
    /// 1-minute load average.
    pub load1: f64,
    pub cores: u32,
    /// `nominal`, `fair`, `serious`, `critical`.
    pub thermal: String,
    pub low_power: bool,
    pub on_battery: Option<bool>,
    pub battery_pct: Option<u8>,
}

impl Load {
    /// Busy enough that fewer parallel helpers is kinder (and faster per helper).
    pub fn strained(&self) -> bool {
        (self.cores > 0 && self.load1 > self.cores as f64 * 1.5) || matches!(self.thermal.as_str(), "serious" | "critical") || self.low_power || (self.on_battery == Some(true) && self.battery_pct.is_some_and(|p| p < 20))
    }
}

/// Everything the tools answer from.
#[derive(Clone, Debug)]
pub struct Inputs {
    pub now_ms: u64,
    /// The calling chat's CLI and the model it runs on (as reported; may be an alias or empty).
    pub provider: Provider,
    pub model: String,
    pub ladder: Ladder,
    pub claude: Cli,
    pub codex: Cli,
    pub opencode: Cli,
    pub gemini: Cli,
    pub usage_claude: Option<PlanUsage>,
    pub usage_codex: Option<PlanUsage>,
    pub image: ImageCap,
    pub load: Load,
    /// Helpers coool's `spawn` is running now (all chats).
    pub running: u32,
    /// Settings > Ladder "Keep in reserve" (percent of every window).
    pub reserve: f64,
}

impl Inputs {
    fn lane_cli(&self, c: LaneCli) -> &Cli {
        match c {
            LaneCli::Claude => &self.claude,
            LaneCli::Codex => &self.codex,
            LaneCli::Opencode => &self.opencode,
            LaneCli::Gemini => &self.gemini,
        }
    }
    /// What coool can read of a CLI's usage (OpenCode and Gemini CLI print none: unknown).
    fn lane_usage(&self, c: LaneCli) -> Option<&PlanUsage> {
        match c {
            LaneCli::Claude => self.usage_claude.as_ref(),
            LaneCli::Codex => self.usage_codex.as_ref(),
            _ => None,
        }
    }
    /// The fullest window of a provider: (used percent, its label, when it resets).
    pub fn fullest(&self, p: Provider) -> Option<(f64, String, Option<u64>)> {
        self.fullest_of(LaneCli::of(p))
    }
    fn fullest_of(&self, c: LaneCli) -> Option<(f64, String, Option<u64>)> {
        let u = self.lane_usage(c)?;
        u.windows.iter().filter_map(|w| w.used_percent.map(|x| (x, w.label.clone(), w.resets_ms))).max_by(|a, b| a.0.total_cmp(&b.0))
    }
    /// The parallel cap now: the setting, halved when the machine is strained, down to 1 when the lead's own
    /// provider is tight.
    pub fn cap(&self) -> u32 {
        let mut c = self.ladder.max_parallel.max(1);
        if self.load.strained() {
            c = (c / 2).max(1);
        }
        if self.fullest(self.provider).is_some_and(|f| f.0 >= TIGHT_PERCENT) {
            c = 1;
        }
        c
    }
}

/// "in 2 h 5 min" / "in 3 days" from now to `at`.
pub fn until(now_ms: u64, at: u64) -> String {
    let m = at.saturating_sub(now_ms) / 60_000;
    if m < 60 {
        format!("in {m} min")
    } else if m < 48 * 60 {
        format!("in {} h {} min", m / 60, m % 60)
    } else {
        format!("in {} days", m / (24 * 60))
    }
}

/// The relative cost of a model within its provider: 1 (cheapest) to 5.
fn cost(p: Provider, model: &str) -> Option<u8> {
    let r = rank(p, model)?;
    Some(match p {
        Provider::Claude => r.saturating_sub(1).max(1),
        Provider::Codex => r + 1,
    })
}

fn account(i: &Inputs, c: LaneCli) -> Value {
    let cli = i.lane_cli(c);
    let u = i.lane_usage(c);
    let r = room(i, c);
    let windows: Vec<Value> = u
        .map(|u| {
            u.windows
                .iter()
                .map(|w| {
                    json!({
                        "window": w.label,
                        "used_percent": w.used_percent,
                        "resets": w.resets_ms.map(|r| until(i.now_ms, r)),
                        "resets_ms": w.resets_ms,
                    })
                })
                .collect()
        })
        .unwrap_or_default();
    json!({
        "installed": cli.installed,
        "version": cli.version,
        "logged_in": cli.logged_in,
        "plan": u.and_then(|u| u.plan.clone()).or_else(|| cli.plan.clone()),
        "windows": windows,
        "usage": if r.known { Value::Null } else { json!("unknown") },
        "usage_error": u.and_then(|u| u.error.clone()),
        "room": r.why,
    })
}

fn models(i: &Inputs) -> Value {
    let own = |t: &super::Tier, p: Provider| json!({ "role": t.role.word(), "model": t.model, "label": t.label, "provider": p.label(), "relative_cost": cost(p, &t.model) });
    let other = match i.provider {
        Provider::Claude => Provider::Codex,
        Provider::Codex => Provider::Claude,
    };
    let mut v: Vec<Value> = i.ladder.tiers.iter().map(|t| own(t, i.provider)).collect();
    v.extend(i.ladder.cross.iter().map(|t| own(t, other)));
    // Helper-only CLIs: no cost scale of their own (each plan has its own allowance).
    for e in i.ladder.offered() {
        v.extend(e.tiers.iter().map(|t| json!({ "role": t.role.word(), "model": t.model, "label": t.label, "provider": e.cli.word(), "relative_cost": Value::Null })));
    }
    Value::Array(v)
}

/// One line of plans, usage, resets and load for the policy at launch ("Claude Max 5x: 5-hour 49% (resets in 2 h 0
/// min), weekly 20%; Codex Plus: …; machine: load 3.1 on 12 cores"). Only the accounts the chat can use.
pub fn snapshot(now_ms: u64, accounts: &[(&str, Option<&PlanUsage>)], load: &Load) -> String {
    let mut parts: Vec<String> = accounts
        .iter()
        .filter_map(|(name, u)| {
            let u = (*u)?;
            let ws: Vec<String> = u
                .windows
                .iter()
                .filter_map(|w| {
                    let x = w.used_percent?;
                    let reset = w.resets_ms.map(|r| format!(" (resets {})", until(now_ms, r))).unwrap_or_default();
                    Some(format!("{} {x:.0}%{reset}", w.label))
                })
                .collect();
            (!ws.is_empty()).then(|| format!("{name}{}: {}", u.plan.as_deref().map(|p| format!(" {p}")).unwrap_or_default(), ws.join(", ")))
        })
        .collect();
    if load.cores > 0 {
        parts.push(format!("machine: load {:.1} on {} cores{}", load.load1, load.cores, if load.strained() { " (busy)" } else { "" }));
    }
    parts.join("; ")
}

/// The `budget` tool's answer.
pub fn report(i: &Inputs) -> Value {
    let img = preflight(i, Lane::Image);
    let advice = advice(i);
    json!({
        "lead": { "provider": i.provider.label(), "model": if i.model.is_empty() { i.ladder.lead.clone() } else { i.model.clone() }, "relative_cost": cost(i.provider, &i.model) },
        "accounts": { "claude": account(i, LaneCli::Claude), "codex": account(i, LaneCli::Codex), "opencode": account(i, LaneCli::Opencode), "gemini": account(i, LaneCli::Gemini) },
        "models": models(i),
        "route": route(i),
        "image_generation": { "available": img.ok, "lane": i.ladder.image.as_ref().map(|l| format!("{} {}", l.provider.label(), l.model)), "why": img.reason },
        "load": { "load1": (i.load.load1 * 100.0).round() / 100.0, "cores": i.load.cores, "thermal": i.load.thermal, "low_power": i.load.low_power, "on_battery": i.load.on_battery, "strained": i.load.strained() },
        "helpers": { "running": i.running, "parallel_cap_now": i.cap(), "max_depth": i.ladder.depth, "your_depth": i.ladder.helper.map(|h| h.depth).unwrap_or(0) },
        "reserve_percent": i.reserve,
        "advice": advice,
    })
}

/// One line of planning advice from the numbers (the playbook's section 7, applied).
fn advice(i: &Inputs) -> String {
    let mut out = Vec::new();
    let other = match i.provider {
        Provider::Claude => Provider::Codex,
        Provider::Codex => Provider::Claude,
    };
    match i.fullest(i.provider) {
        Some((x, w, r)) if x >= 100.0 - i.reserve => out.push(format!("{} {w} is at {x:.0}% (reserve {:.0}%): don't start new work on it; resets {}", i.provider.label(), i.reserve, r.map(|r| until(i.now_ms, r)).unwrap_or("at an unknown time".into()))),
        Some((x, w, _)) if x >= TIGHT_PERCENT => out.push(format!("{} {w} is at {x:.0}%: plan narrow (cheaper tiers, one helper at a time)", i.provider.label())),
        Some((x, _, _)) if x < 50.0 => out.push(format!("{} has room ({x:.0}% used at most)", i.provider.label())),
        _ => {}
    }
    if !i.ladder.cross.is_empty() || i.ladder.image.is_some() {
        match i.fullest(other) {
            Some((x, w, r)) if x >= 100.0 - i.reserve => out.push(format!("{} {w} is at {x:.0}%: no {} lanes until it resets {}", other.label(), other.label(), r.map(|r| until(i.now_ms, r)).unwrap_or("later".into()))),
            Some((x, _, _)) if x < 50.0 => out.push(format!("{} has room ({x:.0}%)", other.label())),
            _ => {}
        }
    }
    if i.ladder.cross.len() + i.ladder.offered().count() > 0 {
        out.push("spread the pieces: for each role take the lane `route` ranks first".into());
    }
    if i.load.strained() {
        out.push("the machine is busy or hot: fewer parallel helpers".into());
    }
    out.push(format!("parallel cap now: {}", i.cap()));
    out.join("; ")
}

/// What a request needs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Lane {
    /// An image through the image lane.
    Image,
    /// Any request on this provider (a cross-provider lane, or a spawn on it).
    Provider(Provider),
    /// A lane on a helper-only CLI (OpenCode, Gemini CLI).
    Helper(LaneCli),
}

impl Lane {
    pub fn parse(s: &str) -> Option<Lane> {
        match s.trim().to_lowercase().as_str() {
            "image" | "images" | "image_generation" => Some(Lane::Image),
            "codex" | "gpt" | "openai" => Some(Lane::Provider(Provider::Codex)),
            "claude" | "anthropic" => Some(Lane::Provider(Provider::Claude)),
            "opencode" | "opencode-go" | "opencode go" => Some(Lane::Helper(LaneCli::Opencode)),
            "gemini" | "google" | "gemini-cli" => Some(Lane::Helper(LaneCli::Gemini)),
            _ => None,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Verdict {
    pub ok: bool,
    pub reason: String,
    /// What to do instead (empty when ok).
    pub instead: String,
}

fn no(reason: impl Into<String>, instead: impl Into<String>) -> Verdict {
    Verdict { ok: false, reason: reason.into(), instead: instead.into() }
}

/// What the person runs to install a CLI and sign in.
pub fn install_hint(c: LaneCli) -> &'static str {
    match c {
        LaneCli::Claude => "install Claude Code (npm i -g @anthropic-ai/claude-code), then run `claude` once and log in",
        LaneCli::Codex => "install Codex (npm i -g @openai/codex), then run `codex login`",
        LaneCli::Opencode => "install OpenCode (curl -fsSL https://opencode.ai/install | bash), then run `opencode auth login` and choose OpenCode Go",
        LaneCli::Gemini => "install Gemini CLI (npm i -g @google/gemini-cli), then run `gemini` once in a terminal and sign in, or set GEMINI_API_KEY",
    }
}

/// What the person does when a CLI is installed but not signed in.
fn login_hint(c: LaneCli) -> &'static str {
    match c {
        LaneCli::Claude => "ask the person to log in to Claude Code in a terminal (`claude`, then /login)",
        LaneCli::Codex => "ask the person to log in to Codex in a terminal (`codex login`)",
        LaneCli::Opencode => "ask the person to run `opencode auth login` in a terminal and choose OpenCode Go",
        LaneCli::Gemini => "ask the person to run `gemini` once in a terminal and sign in (or set GEMINI_API_KEY); since June 2026 Gemini CLI serves API-key, Vertex and Gemini Code Assist Standard/Enterprise accounts",
    }
}

/// Whether a CLI can take a request now: installed, logged in, and its fullest window under the reserve. A CLI
/// whose usage can't be read is ready with "usage unknown" and the rule for it.
fn cli_ok(i: &Inputs, c: LaneCli, instead: &str) -> Verdict {
    let name = c.name();
    let cli = i.lane_cli(c);
    if !cli.installed {
        let how = match c.provider() {
            Some(_) => format!("{name} is not installed on this Mac"),
            None => format!("{name} isn't installed: {}", install_hint(c)),
        };
        return no(how, instead);
    }
    if cli.logged_in == Some(false) {
        return no(format!("{name} is installed but not logged in"), format!("{}; meanwhile {instead}", login_hint(c)));
    }
    if c == LaneCli::Opencode && i.ladder.wall.trim().is_empty() {
        return no("OpenCode lanes run only inside coool's wall, which this chat wasn't given", instead);
    }
    if let Some((x, w, r)) = i.fullest_of(c)
        && x >= 100.0 - i.reserve
    {
        let when = r.map(|r| until(i.now_ms, r)).unwrap_or_else(|| "at an unknown time".into());
        return no(format!("{name} usage too low: {w} is at {x:.0}% used (coool keeps {:.0}% in reserve); it resets {when}", i.reserve), format!("{instead}, or wait for the reset ({when})"));
    }
    if c.provider().is_none() || i.lane_usage(c).is_none_or(|u| u.windows.iter().all(|w| w.used_percent.is_none())) {
        return Verdict { ok: true, reason: format!("{name} is ready; usage unknown: small pieces only, and on its first limit or quota error stop using it for this job (don't retry)"), instead: String::new() };
    }
    Verdict { ok: true, reason: format!("{name} is ready"), instead: String::new() }
}

fn provider_ok(i: &Inputs, p: Provider, instead: &str) -> Verdict {
    cli_ok(i, LaneCli::of(p), instead)
}

// ---------- spreading work across providers ----------

/// How much room a CLI has now ([`room`]).
#[derive(Clone, Debug, PartialEq)]
pub struct Room {
    /// Installed, signed in, outside the reserve (and for OpenCode, the wall is there).
    pub ok: bool,
    /// Its usage could be read.
    pub known: bool,
    /// Percent of its tightest window's time gone minus percent used: above 0 its use runs slower than its time
    /// (room); below 0 faster. Unknown usage counts as 0.
    pub score: f64,
    /// Used past [`TIGHT_PERCENT`] or burning much faster than its time.
    pub tight: bool,
    /// One line: why.
    pub why: String,
}

/// A window's length in minutes: as reported, else from its label ("5-hour", "Weekly", "7-day", "Daily").
fn window_minutes(w: &crate::usage::UsageWindow) -> Option<u64> {
    if let Some(m) = w.window_minutes.filter(|m| *m > 0) {
        return Some(m);
    }
    let l = w.label.to_lowercase();
    if l.contains("week") || l.contains("7-day") || l.contains("7 day") {
        Some(7 * 24 * 60)
    } else if l.contains("month") || l.contains("30-day") {
        Some(30 * 24 * 60)
    } else if l.contains("day") || l.contains("24-hour") {
        Some(24 * 60)
    } else {
        let h: String = l.chars().take_while(|c| c.is_ascii_digit()).collect();
        (l.contains("hour") || l.contains('h')).then(|| h.parse::<u64>().ok()).flatten().map(|h| h * 60)
    }
}

/// How far through a window its time is, in percent (50 when it can't be told).
fn elapsed_percent(now: u64, w: &crate::usage::UsageWindow) -> Option<f64> {
    let len = window_minutes(w)? * 60_000;
    let left = w.resets_ms?.saturating_sub(now).min(len);
    Some(100.0 * (len - left) as f64 / len as f64)
}

/// A CLI's room, measured by pace: each window's used percent against how far through its time it is; the tightest
/// window decides. Not ok when not installed, not signed in, or any window is inside the reserve.
pub fn room(i: &Inputs, c: LaneCli) -> Room {
    let v = cli_ok(i, c, "");
    let ws: Vec<(f64, f64, String)> = i
        .lane_usage(c)
        .map(|u| u.windows.iter().filter_map(|w| Some((w.used_percent?, elapsed_percent(i.now_ms, w).unwrap_or(50.0), w.label.clone()))).collect())
        .unwrap_or_default();
    if !v.ok {
        return Room { ok: false, known: !ws.is_empty(), score: f64::NEG_INFINITY, tight: true, why: v.reason };
    }
    let Some((used, gone, label)) = ws.iter().min_by(|a, b| (a.1 - a.0).total_cmp(&(b.1 - b.0))).cloned() else {
        return Room { ok: true, known: false, score: 0.0, tight: false, why: format!("{}: usage unknown (small pieces only; stop on its first limit error)", c.short()) };
    };
    let score = gone - used;
    let fullest = ws.iter().map(|w| w.0).fold(0.0, f64::max);
    let tight = fullest >= TIGHT_PERCENT || score < -40.0;
    let how = if score >= 20.0 {
        "lots of room"
    } else if score >= -10.0 {
        "on pace"
    } else {
        "using it faster than its time"
    };
    Room { ok: true, known: true, score, tight, why: format!("{}: {label} {used:.0}% used with {gone:.0}% of its time gone ({how})", c.short()) }
}

/// The roles `route` answers for, and the tier roles that can carry each.
const ROUTES: &[(&str, &[Role])] = &[("mid", &[Role::Mid]), ("peer", &[Role::Peer]), ("exec", &[Role::Exec, Role::Small]), ("small", &[Role::Small, Role::Exec]), ("bulk", &[Role::Bulk])];

/// Every lane the chat has: (its CLI, the tier).
fn all_lanes(i: &Inputs) -> Vec<(LaneCli, &Tier)> {
    let own = LaneCli::of(i.provider);
    let other = LaneCli::of(match i.provider {
        Provider::Claude => Provider::Codex,
        Provider::Codex => Provider::Claude,
    });
    let mut v: Vec<(LaneCli, &Tier)> = i.ladder.tiers.iter().filter(|t| t.role != Role::Same).map(|t| (own, t)).collect();
    v.extend(i.ladder.cross.iter().map(|t| (other, t)));
    for e in i.ladder.offered() {
        v.extend(e.tiers.iter().map(|t| (e.cli, t)));
    }
    v
}

/// `budget`'s `route`: per role, the lanes to use in order (most room first) with a one-line why. The lead's own
/// provider keeps `mid` unless it is tight. A CLI that can't take work is left out (named in the why).
pub fn route(i: &Inputs) -> Value {
    let own = LaneCli::of(i.provider);
    let lanes = all_lanes(i);
    let mut rooms: Vec<(LaneCli, Room)> = Vec::new();
    for c in LaneCli::ALL {
        if c == own || lanes.iter().any(|(x, _)| *x == c) {
            rooms.push((c, room(i, c)));
        }
    }
    let room_of = |c: LaneCli| rooms.iter().find(|(x, _)| *x == c).map(|(_, r)| r.clone()).expect("every lane's CLI has a room");
    let mut out = serde_json::Map::new();
    for (key, roles) in ROUTES {
        // One entry per CLI: the first of the roles it has (its `exec` before its `small` for exec work, ...).
        let mut picks: Vec<(LaneCli, &Tier)> = Vec::new();
        for r in roles.iter() {
            for (c, t) in lanes.iter().filter(|(_, t)| t.role == *r) {
                if !picks.iter().any(|(x, _)| x == c) {
                    picks.push((*c, t));
                }
            }
        }
        if picks.is_empty() {
            continue;
        }
        let out_of: Vec<String> = picks.iter().filter(|(c, _)| !room_of(*c).ok).map(|(c, _)| room_of(*c).why).collect();
        let mut ok: Vec<(LaneCli, &Tier, Room)> = picks.iter().filter(|(c, _)| room_of(*c).ok).map(|(c, t)| (*c, *t, room_of(*c))).collect();
        let keep_own = *key == "mid" && !room_of(own).tight;
        ok.sort_by(|a, b| {
            let pin = |x: &(LaneCli, &Tier, Room)| keep_own && x.0 == own;
            pin(b).cmp(&pin(a)).then(b.2.score.total_cmp(&a.2.score))
        });
        let mut why: Vec<String> = Vec::new();
        if keep_own && ok.first().is_some_and(|x| x.0 == own) {
            why.push(format!("{} keeps multi-file work while it isn't tight", own.short()));
        }
        why.extend(ok.iter().map(|x| x.2.why.clone()));
        why.extend(out_of.into_iter().map(|w| format!("left out: {w}")));
        let order: Vec<Value> = ok.iter().map(|(c, t, r)| json!({ "provider": c.word(), "model": t.model, "role": t.role.word(), "usage_known": r.known })).collect();
        out.insert(key.to_string(), json!({ "use": order, "why": why.join("; ") }));
    }
    Value::Object(out)
}

/// The `can` tool.
pub fn preflight(i: &Inputs, lane: Lane) -> Verdict {
    match lane {
        Lane::Image => {
            const INSTEAD: &str = "draw an SVG yourself, or leave a placeholder and say so";
            let Some(ImageLane { provider, .. }) = &i.ladder.image else {
                return no("image generation is off for this chat (Settings > Ladder), or no provider here can generate images", INSTEAD);
            };
            if *provider != Provider::Codex {
                return no("only Codex generates images here", INSTEAD);
            }
            let v = provider_ok(i, Provider::Codex, INSTEAD);
            if !v.ok {
                return v;
            }
            match i.image.available {
                Some(true) if i.image.version.is_some() && i.image.version == i.codex.version => Verdict { ok: true, reason: format!("Codex {} has its built-in image tool", i.image.version.as_deref().unwrap_or("")), instead: String::new() },
                Some(true) => no("this Codex was updated since its image tool was checked; coool is checking again", "try `can` again in a minute"),
                Some(false) => no(format!("this Codex version ({}) has no image generation tool", i.image.version.as_deref().unwrap_or("unknown")), INSTEAD),
                None => no("coool has not checked Codex's image tool yet", "try `can` again in a minute"),
            }
        }
        Lane::Provider(p) => {
            let instead = if p == i.provider { "do the piece yourself or on a cheaper tier" } else { "use another lane `budget`'s `route` lists, or do it yourself" };
            provider_ok(i, p, instead)
        }
        Lane::Helper(c) => {
            let v = cli_ok(i, c, "use another lane `budget`'s `route` lists, or do it yourself");
            if v.ok && !i.ladder.offered().any(|e| e.cli == c) {
                return no(format!("{} lanes are off for this chat (Settings > Ladder) or it has no model for them", c.name()), "use another lane `budget`'s `route` lists, or do it yourself");
            }
            v
        }
    }
}

/// A `spawn` request, as the caller asked.
#[derive(Clone, Debug, Deserialize)]
pub struct SpawnReq {
    /// `claude` or `codex` (default: the caller's).
    #[serde(default)]
    pub provider: Option<Provider>,
    pub model: String,
}

/// The caller of `spawn`.
#[derive(Clone, Debug)]
pub struct Caller {
    /// Its permission mode as the CLI reports it (`default`, `acceptEdits`, `untrusted`, ...).
    pub mode: String,
    /// The person allowed Bypass for helpers (Settings > Ladder); only matters when the caller runs in it.
    pub allow_bypass: bool,
}

/// What coool starts the helper with.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SpawnPlan {
    pub provider: Provider,
    pub model: String,
    pub permission_mode: String,
    pub depth: u32,
}

/// How much a permission mode lets a chat do without asking: 0 plans only, 1 asks, 2 edits without asking,
/// 3 does anything (Bypass / Full access).
pub fn mode_level(p: Provider, mode: &str) -> u8 {
    match (p, mode) {
        (Provider::Claude, "plan") => 0,
        (Provider::Claude, "acceptEdits" | "auto") => 2,
        (Provider::Claude, "bypassPermissions") => 3,
        (Provider::Codex, "on-request" | "on-failure") => 2,
        (Provider::Codex, "never") => 3,
        // default, dontAsk, manual, untrusted, unknown: asks.
        _ => 1,
    }
}

/// The helper's mode at a level, in its CLI's words.
pub fn mode_at(p: Provider, level: u8) -> &'static str {
    match (p, level) {
        (Provider::Claude, 0) => "plan",
        (Provider::Claude, 1) => "default",
        (Provider::Claude, 2) => "acceptEdits",
        (Provider::Claude, _) => "bypassPermissions",
        (Provider::Codex, 0 | 1) => "untrusted",
        (Provider::Codex, 2) => "on-request",
        (Provider::Codex, _) => "never",
    }
}

/// Whether `to` (on `to_p`) is at or below the caller's model (on `from_p`). Same provider: by rank. Across:
/// Codex's top (sol/astra) sits with Sonnet, so a Claude caller may use Codex models one rank below its own, and a
/// Codex caller Claude models at or below its rank. An unknown caller model counts as its CLI's usual default
/// (Opus-class for Claude, the top for Codex).
pub fn within(from_p: Provider, from: &str, to_p: Provider, to: &str) -> bool {
    let f = rank(from_p, from).unwrap_or(match from_p {
        Provider::Claude => 4,
        Provider::Codex => 3,
    });
    let Some(t) = rank(to_p, to) else { return false };
    match (from_p, to_p) {
        (a, b) if a == b => t <= f,
        (Provider::Claude, Provider::Codex) => t < f,
        _ => t <= f,
    }
}

/// The `spawn` tool's limits, in order: depth, model, provider (installed, logged in, budget), concurrency,
/// permissions. Err: the refusal, in words the lead can pass on.
pub fn spawn_check(i: &Inputs, req: &SpawnReq, caller: &Caller) -> Result<SpawnPlan, String> {
    let at = i.ladder.helper.map(|h| h.depth).unwrap_or(0);
    if at + 1 > i.ladder.depth {
        return Err(format!("refused: depth limit ({} of {}): do this piece yourself", at, i.ladder.depth));
    }
    let p = req.provider.unwrap_or(i.provider);
    if req.model.trim().is_empty() {
        return Err("refused: name the helper's model explicitly".into());
    }
    if !within(i.provider, &i.model, p, &req.model) {
        return Err(format!("refused: `{}` is above your model (`{}`); pick one at or below it", req.model, if i.model.is_empty() { "the CLI default" } else { &i.model }));
    }
    let v = preflight(i, Lane::Provider(p));
    if !v.ok {
        return Err(format!("refused: {}; instead: {}", v.reason, v.instead));
    }
    let cap = i.cap();
    if i.running >= cap {
        return Err(format!("refused: {} helpers already running, the cap now is {cap} (machine load and usage); wait for one with `wait`, or do it yourself", i.running));
    }
    let lvl = mode_level(i.provider, &caller.mode);
    let lvl = if lvl >= 3 && !caller.allow_bypass { 2 } else { lvl };
    Ok(SpawnPlan { provider: p, model: req.model.clone(), permission_mode: mode_at(p, lvl).to_string(), depth: at + 1 })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ladder::{HelperOf, Role, Tier};
    use crate::usage::UsageWindow;

    fn win(label: &str, used: f64, resets: u64) -> UsageWindow {
        UsageWindow { id: label.into(), label: label.into(), kind: String::new(), used_percent: Some(used), resets_ms: Some(resets), window_minutes: None, model: None, severity: None, binding: None, as_of_ms: 0, detail: None }
    }
    fn usage(p: Provider, plan: &str, used: f64) -> PlanUsage {
        PlanUsage { provider: p, plan: Some(plan.into()), windows: vec![win("5-hour", used, 3_600_000 * 3), win("Weekly", used / 2.0, 3_600_000 * 72)], credits: None, reset_credits: None, reset_credits_expire_ms: None, fetched_ms: 0, source: String::new(), stale: false, error: None }
    }
    fn ok_cli() -> Cli {
        Cli { installed: true, version: Some("0.171.0".into()), logged_in: Some(true), plan: None }
    }
    fn inputs() -> Inputs {
        Inputs {
            now_ms: 0,
            provider: Provider::Claude,
            model: "claude-opus-5-5".into(),
            ladder: Ladder {
                lead: "Opus 5.5".into(),
                tiers: vec![Tier { role: Role::Same, model: "opus".into(), label: "Opus 5.5".into() }, Tier { role: Role::Mid, model: "sonnet".into(), label: "Sonnet 5.5".into() }, Tier { role: Role::Small, model: "haiku".into(), label: "Haiku 5.5".into() }],
                cross: vec![Tier { role: Role::Exec, model: "gpt-6.2-sol".into(), label: "GPT-6.2-Sol".into() }],
                image: Some(ImageLane { provider: Provider::Codex, model: "gpt-6-luna".into(), label: "GPT-6-Luna".into() }),
                tools: true,
                ..Default::default()
            },
            claude: ok_cli(),
            codex: ok_cli(),
            opencode: Cli::default(),
            gemini: Cli::default(),
            usage_claude: Some(usage(Provider::Claude, "Max 5x", 27.0)),
            usage_codex: Some(usage(Provider::Codex, "Plus", 4.0)),
            image: ImageCap { version: Some("0.171.0".into()), available: Some(true) },
            load: Load { load1: 3.0, cores: 12, thermal: "nominal".into(), ..Default::default() },
            running: 0,
            reserve: DEFAULT_RESERVE,
        }
    }

    #[test]
    fn report_has_plans_windows_resets_models_image_and_load() {
        let r = report(&inputs());
        assert_eq!(r["lead"]["model"], "claude-opus-5-5");
        assert_eq!(r["accounts"]["claude"]["plan"], "Max 5x");
        assert_eq!(r["accounts"]["codex"]["plan"], "Plus");
        assert_eq!(r["accounts"]["claude"]["windows"][0]["used_percent"], 27.0);
        assert_eq!(r["accounts"]["claude"]["windows"][0]["resets"], "in 3 h 0 min");
        assert_eq!(r["accounts"]["codex"]["windows"][1]["resets"], "in 3 days");
        let models = r["models"].as_array().unwrap();
        assert_eq!(models.len(), 4);
        assert_eq!(r["accounts"]["opencode"]["installed"], false);
        assert_eq!(r["accounts"]["gemini"]["usage"], "unknown");
        assert!(r["route"]["exec"]["use"].is_array(), "{}", r["route"]);
        assert_eq!(models[0]["role"], "same");
        assert_eq!(models[3]["provider"], "codex");
        assert_eq!(models[2]["relative_cost"], 1, "haiku is the cheapest Claude");
        assert_eq!(r["image_generation"]["available"], true);
        assert_eq!(r["load"]["cores"], 12);
        assert_eq!(r["helpers"]["parallel_cap_now"], 4);
        assert!(r["advice"].as_str().unwrap().contains("claude has room"), "{}", r["advice"]);
        // Nothing secret: no tokens, emails or paths.
        let s = r.to_string();
        let email = s.char_indices().any(|(k, c)| c == '@' && s[..k].chars().last().is_some_and(|p| p.is_ascii_alphanumeric()));
        assert!(!email && !s.contains("/Users/"), "{s}");
    }

    #[test]
    fn launch_snapshot() {
        let i = inputs();
        let s = snapshot(0, &[("Claude", i.usage_claude.as_ref()), ("Codex", i.usage_codex.as_ref())], &i.load);
        assert_eq!(s, "Claude Max 5x: 5-hour 27% (resets in 3 h 0 min), Weekly 14% (resets in 3 days); Codex Plus: 5-hour 4% (resets in 3 h 0 min), Weekly 2% (resets in 3 days); machine: load 3.0 on 12 cores");
        assert_eq!(snapshot(0, &[("Claude", None)], &Load::default()), "");
    }

    #[test]
    fn cap_shrinks_with_load_and_a_tight_window() {
        let mut i = inputs();
        assert_eq!(i.cap(), 4);
        i.load.load1 = 40.0;
        assert_eq!(i.cap(), 2);
        i.load = Load { thermal: "serious".into(), cores: 12, ..Default::default() };
        assert_eq!(i.cap(), 2);
        i.load = Load { cores: 12, ..Default::default() };
        i.usage_claude = Some(usage(Provider::Claude, "Max 5x", 85.0));
        assert_eq!(i.cap(), 1);
        assert!(report(&i)["advice"].as_str().unwrap().contains("plan narrow"));
    }

    #[test]
    fn image_preflight_yes_and_every_refusal() {
        let i = inputs();
        assert!(preflight(&i, Lane::Image).ok);
        // Not installed.
        let mut a = inputs();
        a.codex.installed = false;
        let v = preflight(&a, Lane::Image);
        assert!(!v.ok && v.reason.contains("not installed") && v.instead.contains("SVG"), "{v:?}");
        // Not logged in.
        let mut b = inputs();
        b.codex.logged_in = Some(false);
        let v = preflight(&b, Lane::Image);
        assert!(!v.ok && v.reason.contains("not logged in") && v.instead.contains("log in"), "{v:?}");
        // No image tool in this version.
        let mut c = inputs();
        c.image.available = Some(false);
        let v = preflight(&c, Lane::Image);
        assert!(!v.ok && v.reason.contains("no image generation tool"), "{v:?}");
        // Checked on an older version: not trusted until re-checked.
        let mut d = inputs();
        d.codex.version = Some("0.172.0".into());
        assert!(!preflight(&d, Lane::Image).ok);
        // Not checked yet.
        let mut e = inputs();
        e.image.available = None;
        assert!(preflight(&e, Lane::Image).reason.contains("not checked"));
        // Usage too low: says when it resets and offers waiting.
        let mut f = inputs();
        f.usage_codex = Some(usage(Provider::Codex, "Plus", 93.0));
        let v = preflight(&f, Lane::Image);
        assert!(!v.ok && v.reason.contains("usage too low") && v.reason.contains("resets in 3 h") && v.instead.contains("wait for the reset"), "{v:?}");
        // A declared reserve: 4% used but 97% kept back.
        let mut g = inputs();
        g.reserve = 97.0;
        assert!(preflight(&g, Lane::Image).reason.contains("usage too low"));
        // Lane off.
        let mut h = inputs();
        h.ladder.image = None;
        assert!(preflight(&h, Lane::Image).reason.contains("off for this chat"));
    }

    #[test]
    fn provider_preflight() {
        let i = inputs();
        assert!(preflight(&i, Lane::Provider(Provider::Codex)).ok);
        let mut j = inputs();
        j.claude.installed = false;
        assert!(preflight(&j, Lane::Provider(Provider::Claude)).reason.contains("Claude Code is not installed"));
        assert_eq!(Lane::parse("OpenCode"), Some(Lane::Helper(LaneCli::Opencode)));
        assert_eq!(Lane::parse("gemini"), Some(Lane::Helper(LaneCli::Gemini)));
        assert_eq!(Lane::parse("image"), Some(Lane::Image));
        assert_eq!(Lane::parse("GPT"), Some(Lane::Provider(Provider::Codex)));
        assert_eq!(Lane::parse("nope"), None);
    }

    #[test]
    fn features_list_parses() {
        let t = "image_detail_original                    removed            false\nimage_generation                         stable             true\nimage_generation_animation               under development  false\n";
        assert_eq!(parse_image_feature(t), Some(true));
        assert_eq!(parse_image_feature("image_generation   stable   false"), Some(false));
        assert_eq!(parse_image_feature("apps  stable  true"), None);
    }

    fn caller(mode: &str) -> Caller {
        Caller { mode: mode.into(), allow_bypass: false }
    }

    #[test]
    fn spawn_within_limits() {
        let i = inputs();
        let p = spawn_check(&i, &SpawnReq { provider: None, model: "haiku".into() }, &caller("acceptEdits")).unwrap();
        assert_eq!(p, SpawnPlan { provider: Provider::Claude, model: "haiku".into(), permission_mode: "acceptEdits".into(), depth: 1 });
        // The lead's own tier is allowed (for parallel work).
        assert!(spawn_check(&i, &SpawnReq { provider: None, model: "opus".into() }, &caller("default")).is_ok());
        // Cross-provider, permissions mapped to Codex's words.
        let c = spawn_check(&i, &SpawnReq { provider: Some(Provider::Codex), model: "gpt-6-luna".into() }, &caller("default")).unwrap();
        assert_eq!(c.permission_mode, "untrusted");
        let c = spawn_check(&i, &SpawnReq { provider: Some(Provider::Codex), model: "gpt-6-luna".into() }, &caller("acceptEdits")).unwrap();
        assert_eq!(c.permission_mode, "on-request");
    }

    #[test]
    fn spawn_refusals() {
        // Depth.
        let mut d = inputs();
        d.ladder.helper = Some(HelperOf { parent: 0, depth: 2 });
        let e = spawn_check(&d, &SpawnReq { provider: None, model: "haiku".into() }, &caller("default")).unwrap_err();
        assert!(e.contains("depth limit (2 of 2)"), "{e}");
        // A model above the caller's.
        let mut h = inputs();
        h.model = "claude-haiku-5-5".into();
        let e = spawn_check(&h, &SpawnReq { provider: None, model: "sonnet".into() }, &caller("default")).unwrap_err();
        assert!(e.contains("above your model"), "{e}");
        // Haiku may use Codex's smallest, not its top.
        assert!(spawn_check(&h, &SpawnReq { provider: Some(Provider::Codex), model: "gpt-6-luna".into() }, &caller("default")).is_ok());
        assert!(spawn_check(&h, &SpawnReq { provider: Some(Provider::Codex), model: "gpt-6.2-sol".into() }, &caller("default")).is_err());
        // No model named.
        assert!(spawn_check(&inputs(), &SpawnReq { provider: None, model: " ".into() }, &caller("default")).unwrap_err().contains("explicitly"));
        // Concurrency (cap 4).
        let mut c = inputs();
        c.running = 4;
        assert!(spawn_check(&c, &SpawnReq { provider: None, model: "haiku".into() }, &caller("default")).unwrap_err().contains("4 helpers already running"));
        // Budget: the caller's provider declared too low.
        let mut b = inputs();
        b.reserve = 80.0;
        let e = spawn_check(&b, &SpawnReq { provider: None, model: "haiku".into() }, &caller("default")).unwrap_err();
        assert!(e.contains("usage too low") && e.contains("resets in"), "{e}");
        // Not installed.
        let mut n = inputs();
        n.codex.installed = false;
        assert!(spawn_check(&n, &SpawnReq { provider: Some(Provider::Codex), model: "gpt-6-luna".into() }, &caller("default")).unwrap_err().contains("not installed"));
    }

    #[test]
    fn spawn_never_widens_permissions() {
        let i = inputs();
        for (mode, want) in [("plan", "plan"), ("default", "default"), ("dontAsk", "default"), ("acceptEdits", "acceptEdits")] {
            assert_eq!(spawn_check(&i, &SpawnReq { provider: None, model: "haiku".into() }, &caller(mode)).unwrap().permission_mode, want, "{mode}");
        }
        // Bypass only when the person allowed it for helpers.
        let b = spawn_check(&i, &SpawnReq { provider: None, model: "haiku".into() }, &caller("bypassPermissions")).unwrap();
        assert_eq!(b.permission_mode, "acceptEdits");
        let b = spawn_check(&i, &SpawnReq { provider: None, model: "haiku".into() }, &Caller { mode: "bypassPermissions".into(), allow_bypass: true }).unwrap();
        assert_eq!(b.permission_mode, "bypassPermissions");
        // Allowing it never lifts a caller that isn't in Bypass.
        let b = spawn_check(&i, &SpawnReq { provider: None, model: "haiku".into() }, &Caller { mode: "default".into(), allow_bypass: true }).unwrap();
        assert_eq!(b.permission_mode, "default");
        // A Codex caller in Full access → a Claude helper never gets Bypass unless allowed.
        let mut x = inputs();
        x.provider = Provider::Codex;
        x.model = "gpt-6.2-sol".into();
        let p = spawn_check(&x, &SpawnReq { provider: Some(Provider::Claude), model: "haiku".into() }, &caller("never")).unwrap();
        assert_eq!(p.permission_mode, "acceptEdits");
        for l in 0..=3 {
            for p in [Provider::Claude, Provider::Codex] {
                assert!(mode_level(p, mode_at(p, l)) <= l.max(1), "{p:?} {l}");
            }
        }
    }

    #[test]
    fn within_ranks() {
        assert!(within(Provider::Claude, "claude-fable-5-2", Provider::Claude, "opus"));
        assert!(within(Provider::Claude, "claude-fable-5-2", Provider::Codex, "gpt-6.2-astra"));
        assert!(within(Provider::Claude, "claude-opus-5-5", Provider::Codex, "gpt-6.2-astra"));
        assert!(!within(Provider::Claude, "sonnet", Provider::Codex, "gpt-6.2-sol"));
        assert!(within(Provider::Claude, "sonnet", Provider::Codex, "gpt-6.1-terra"));
        assert!(within(Provider::Codex, "gpt-6.2-sol", Provider::Claude, "sonnet"));
        assert!(!within(Provider::Codex, "gpt-6.2-sol", Provider::Claude, "opus"));
        assert!(!within(Provider::Codex, "gpt-6-luna", Provider::Claude, "haiku"));
        // Unknown caller model: the CLI's usual default.
        assert!(within(Provider::Claude, "", Provider::Claude, "opus"));
        assert!(!within(Provider::Claude, "", Provider::Claude, "fable"));
        assert!(!within(Provider::Claude, "opus", Provider::Claude, "mystery-model"));
    }

    fn win_len(label: &str, used: f64, resets_in_min: u64, len_min: u64) -> UsageWindow {
        UsageWindow { window_minutes: Some(len_min), ..win(label, used, resets_in_min * 60_000) }
    }

    /// A Claude lead with Codex, OpenCode and Gemini lanes, every CLI ready.
    fn spread() -> Inputs {
        let mut i = inputs();
        i.ladder.cross = vec![
            Tier { role: Role::Peer, model: "gpt-6.2-astra".into(), label: String::new() },
            Tier { role: Role::Exec, model: "gpt-6.2-sol".into(), label: String::new() },
            Tier { role: Role::Bulk, model: "gpt-6-luna".into(), label: String::new() },
        ];
        i.ladder.tiers.push(Tier { role: Role::Bulk, model: "haiku".into(), label: String::new() });
        i.ladder.extra = vec![
            crate::ladder::ExtraLanes { cli: LaneCli::Opencode, tiers: vec![Tier { role: Role::Peer, model: "opencode-go/kimi-k2.6".into(), label: String::new() }, Tier { role: Role::Exec, model: "opencode-go/deepseek-v4-pro".into(), label: String::new() }, Tier { role: Role::Bulk, model: "opencode-go/glm-5.2".into(), label: String::new() }] },
            crate::ladder::ExtraLanes { cli: LaneCli::Gemini, tiers: vec![Tier { role: Role::Peer, model: "pro".into(), label: String::new() }, Tier { role: Role::Bulk, model: "flash".into(), label: String::new() }] },
        ];
        i.ladder.wall = "'/Applications/coool.app/Contents/MacOS/coool' --coool-lane-wall".into();
        i.opencode = Cli { plan: Some("OpenCode Go".into()), ..ok_cli() };
        i.gemini = ok_cli();
        i
    }
    fn order(r: &Value, role: &str) -> Vec<String> {
        r[role]["use"].as_array().unwrap().iter().map(|x| x["provider"].as_str().unwrap().to_string()).collect()
    }

    #[test]
    fn room_is_measured_by_pace() {
        let mut i = spread();
        // 30% used with 80% of the 5-hour window gone: lots of room.
        i.usage_codex = Some(PlanUsage { windows: vec![win_len("5-hour", 30.0, 60, 300)], ..usage(Provider::Codex, "Plus", 0.0) });
        // 30% used with 10% gone: burning fast.
        i.usage_claude = Some(PlanUsage { windows: vec![win_len("5-hour", 30.0, 270, 300)], ..usage(Provider::Claude, "Max 5x", 0.0) });
        let c = room(&i, LaneCli::Codex);
        assert!(c.ok && c.known && (c.score - 50.0).abs() < 0.5, "{c:?}");
        assert!(c.why.contains("30% used with 80% of its time gone (lots of room)"), "{}", c.why);
        let a = room(&i, LaneCli::Claude);
        assert!((a.score + 20.0).abs() < 0.5 && !a.tight, "{a:?}");
        // The tightest window decides; a label gives the length when the CLI doesn't.
        i.usage_codex = Some(PlanUsage { windows: vec![win_len("5-hour", 10.0, 60, 300), win("Weekly", 60.0, 6 * 24 * 60 * 60_000)], ..usage(Provider::Codex, "Plus", 0.0) });
        let c = room(&i, LaneCli::Codex);
        assert!(c.why.starts_with("Codex: Weekly 60%"), "{}", c.why);
        // Unknown usage: ok, score 0, said so.
        let o = room(&i, LaneCli::Opencode);
        assert!(o.ok && !o.known && o.score == 0.0 && o.why.contains("usage unknown"), "{o:?}");
        // Inside the reserve: out.
        i.usage_codex = Some(usage(Provider::Codex, "Plus", 95.0));
        assert!(!room(&i, LaneCli::Codex).ok);
    }

    #[test]
    fn route_spreads_by_room_and_keeps_mid_on_the_lead() {
        let mut i = spread();
        i.usage_codex = Some(PlanUsage { windows: vec![win_len("5-hour", 30.0, 60, 300)], ..usage(Provider::Codex, "Plus", 0.0) });
        i.usage_claude = Some(PlanUsage { windows: vec![win_len("5-hour", 30.0, 270, 300)], ..usage(Provider::Claude, "Max 5x", 0.0) });
        let r = route(&i);
        // Codex has the most room: first for exec, peer and bulk; the unknowns (0) before a Claude burning fast.
        assert_eq!(order(&r, "exec"), ["codex", "opencode", "claude"], "{r}");
        assert_eq!(order(&r, "peer"), ["codex", "opencode", "gemini"]);
        assert_eq!(order(&r, "bulk"), ["codex", "opencode", "gemini", "claude"]);
        // Mid stays with the lead's own provider while it isn't tight.
        assert_eq!(order(&r, "mid"), ["claude"]);
        assert!(r["mid"]["why"].as_str().unwrap().contains("Claude keeps multi-file work"));
        assert!(r["exec"]["why"].as_str().unwrap().contains("OpenCode: usage unknown"), "{}", r["exec"]["why"]);
        assert_eq!(r["exec"]["use"][0]["model"], "gpt-6.2-sol");
        assert_eq!(r["small"]["use"][0]["role"], "exec", "exec lanes carry small work too");
        // Codex inside the reserve and Gemini not signed in: left out, and said why.
        i.usage_codex = Some(usage(Provider::Codex, "Plus", 95.0));
        i.gemini.logged_in = Some(false);
        let r = route(&i);
        assert_eq!(order(&r, "peer"), ["opencode"]);
        let why = r["peer"]["why"].as_str().unwrap();
        assert!(why.contains("left out: Codex usage too low") && why.contains("left out: Gemini CLI is installed but not logged in"), "{why}");
        // The lead tight: mid isn't pinned.
        i.usage_claude = Some(usage(Provider::Claude, "Max 5x", 85.0));
        let r = route(&i);
        assert!(!r["mid"]["why"].as_str().unwrap().contains("keeps"));
    }

    #[test]
    fn can_answers_for_opencode_and_gemini() {
        let mut i = spread();
        let v = preflight(&i, Lane::Helper(LaneCli::Opencode));
        assert!(v.ok && v.reason.contains("usage unknown") && v.reason.contains("don't retry"), "{v:?}");
        i.gemini.installed = false;
        let v = preflight(&i, Lane::Helper(LaneCli::Gemini));
        assert!(!v.ok && v.reason.contains("Gemini CLI isn't installed: install Gemini CLI (npm i -g @google/gemini-cli), then run `gemini` once"), "{v:?}");
        i.opencode.logged_in = Some(false);
        let v = preflight(&i, Lane::Helper(LaneCli::Opencode));
        assert!(!v.ok && v.instead.contains("opencode auth login"), "{v:?}");
        // No wall: no OpenCode lane.
        let mut w = spread();
        w.ladder.wall.clear();
        assert!(preflight(&w, Lane::Helper(LaneCli::Opencode)).reason.contains("wall"));
        // Off for this chat.
        let mut off = spread();
        off.ladder.extra.clear();
        assert!(preflight(&off, Lane::Helper(LaneCli::Gemini)).reason.contains("off for this chat"));
        // The report names all four accounts.
        let r = report(&spread());
        assert_eq!(r["accounts"]["opencode"]["plan"], "OpenCode Go");
        assert_eq!(r["models"].as_array().unwrap().iter().filter(|m| m["provider"] == "opencode").count(), 3);
    }
}
