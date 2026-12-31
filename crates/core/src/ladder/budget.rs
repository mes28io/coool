//! What a Ladder lead may plan with, and what coool refuses (pure; the app gathers the inputs).
//!
//! - [`report`]: the `budget` tool's answer: the lead's model, each account's plan, every limit window with its use
//!   and reset time, the models on each provider with a relative cost, whether image generation is available, the
//!   machine's load, the helpers running and the parallel cap that follows from all of it.
//! - [`route`]: per role, the lanes that can take it, ranked by room: a provider whose windows are used more slowly
//!   than their time passes has room ([`room`]); one inside the reserve, not installed or not logged in is left out.
//! - [`preflight`]: the `can` tool: before an image or cross-provider request (or a `spawn`), yes or no, with the
//!   reason and what to do instead. Nothing is sent when it says no.
//! - [`first_choices`]: the first lane per role in words, for the policy at launch.
//! - [`parse_opencode_stats`] / [`parse_agy_usage`]: what the helper-only CLIs say of their own use (OpenCode's
//!   local spend from `opencode stats`; Antigravity's limits from `agy usage --json` when its shape is recognised).
//!   OpenCode Go's own limits come from opencode.ai ([`crate::opencode_go`]) and count like any other window.
//! - [`spawn_check`]: the `spawn` tool's limits: depth, concurrency, model (never above the caller), budget and
//!   permissions (never wider than the caller's; Bypass only when the caller runs in it and the person allowed it for
//!   helpers).

use super::caps::{Need, Source};
use super::{ImageLane, LaneCli, Ladder, Role, Tier, rank};
use crate::model::Provider;
use crate::usage::{PlanUsage, UsageWindow};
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
    /// Antigravity (which documents none) whether `agy usage` / `agy models` answered; None: unknown.
    pub logged_in: Option<bool>,
    /// The plan when the CLI itself names it ("OpenCode Go"); the usage reading names Claude's and Codex's.
    #[serde(default)]
    pub plan: Option<String>,
    /// Antigravity: coool gave agy its own sign-in and agy said it isn't signed in (APP_SPEC "Ladder 3.15": no
    /// refreshed token is ever kept, so an expired sign-in is said plainly).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub expired: bool,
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
    pub antigravity: Cli,
    pub usage_claude: Option<PlanUsage>,
    pub usage_codex: Option<PlanUsage>,
    /// Antigravity's limits from `agy usage --json`, when its shape was recognised (else empty: usage unknown).
    pub usage_antigravity: Vec<UsageWindow>,
    /// OpenCode's own local statistics (`opencode stats --days 30`): information only, never a limit.
    pub opencode_spend: Option<LocalSpend>,
    /// OpenCode Go's 5-hour, weekly and monthly limits from opencode.ai ([`crate::opencode_go`]); empty: not read
    /// (off, not signed in, or the reading failed: usage unknown).
    pub usage_opencode: Vec<UsageWindow>,
    /// Why OpenCode Go's limits couldn't be read (never the key).
    pub opencode_usage_error: Option<String>,
    pub image: ImageCap,
    /// `ffmpeg` is on the login PATH (for `can video`'s alternative: frames read as images).
    pub ffmpeg: bool,
    /// The device pilot has its model decider (Claude Haiku on coool's Anthropic API key), for `route`'s computer-use
    /// fallback.
    pub pilot_key: bool,
    pub load: Load,
    /// Helpers coool's `spawn` is running now (all chats).
    pub running: u32,
    /// Settings > Ladder "Keep in reserve" (percent of every window).
    pub reserve: f64,
    /// What each model and lane can do ([`super::caps`]): probed, listed by its CLI, or a default.
    pub caps: super::caps::Book,
    /// Models a lane refused this session for where they are hosted ([`region_refused`]): left out of every route.
    pub unavailable: Vec<(LaneCli, String)>,
}

/// An OpenCode Go model refused for its hosting region ("This OpenCode Go model is hosted outside Europe and the
/// United States. Turn on 'Allow models hosted in China'…"), read from a lane's own output.
pub fn region_refused(text: &str) -> bool {
    let t = text.to_lowercase();
    t.contains("hosted outside europe and the united states") || t.contains("allow models hosted in china")
}

/// A lane's error that says its account hit a usage limit ("You've hit your usage limit", "quota exceeded",
/// "RESOURCE_EXHAUSTED"…): coool marks the whole CLI unavailable for a while ([`LIMITED`]). Read only from a failed run
/// or an error line, never from an answer (a review may well talk about rate limits).
pub fn limit_said(text: &str) -> bool {
    let t = text.to_lowercase();
    ["usage limit", "you've hit your", "you have hit your", "rate limit exceeded", "rate_limit_exceeded", "quota exceeded", "exceeded your", "insufficient_quota", "resource_exhausted", "limit reached", "too many requests"].iter().any(|w| t.contains(w))
}

/// In [`Inputs::unavailable`]: the whole CLI hit a usage limit (not one model).
pub const LIMITED: &str = "*";

impl Inputs {
    /// Whether a model was refused for its region this session, or its CLI stopped by a usage limit.
    pub fn refused(&self, c: LaneCli, model: &str) -> bool {
        self.limited(c) || self.unavailable.iter().any(|(x, m)| *x == c && super::caps::same_model(c, m, model))
    }
    /// A lane of this CLI said it hit a usage limit (recently: the app forgets it after a while).
    pub fn limited(&self, c: LaneCli) -> bool {
        self.unavailable.iter().any(|(x, m)| *x == c && m == LIMITED)
    }
}

impl Inputs {
    fn lane_cli(&self, c: LaneCli) -> &Cli {
        match c {
            LaneCli::Claude => &self.claude,
            LaneCli::Codex => &self.codex,
            LaneCli::Opencode => &self.opencode,
            LaneCli::Antigravity => &self.antigravity,
        }
    }
    /// Claude's and Codex's plan reading (with its plan name and error).
    fn lane_usage(&self, c: LaneCli) -> Option<&PlanUsage> {
        match c {
            LaneCli::Claude => self.usage_claude.as_ref(),
            LaneCli::Codex => self.usage_codex.as_ref(),
            _ => None,
        }
    }
    /// The limit windows coool can read of a CLI (OpenCode Go's from opencode.ai; Antigravity's only when recognised).
    fn lane_windows(&self, c: LaneCli) -> &[UsageWindow] {
        match c {
            LaneCli::Opencode => &self.usage_opencode,
            LaneCli::Antigravity => &self.usage_antigravity,
            _ => self.lane_usage(c).map(|u| u.windows.as_slice()).unwrap_or(&[]),
        }
    }
    /// The fullest window of a provider: (used percent, its label, when it resets).
    pub fn fullest(&self, p: Provider) -> Option<(f64, String, Option<u64>)> {
        self.fullest_of(LaneCli::of(p))
    }
    fn fullest_of(&self, c: LaneCli) -> Option<(f64, String, Option<u64>)> {
        self.lane_windows(c)
            .iter().filter_map(|w| w.used_percent.map(|x| (x, w.label.clone(), w.resets_ms))).max_by(|a, b| a.0.total_cmp(&b.0))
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
        // `rank` knows none of theirs.
        Provider::OpenCode | Provider::Antigravity => return None,
    })
}

fn account(i: &Inputs, c: LaneCli) -> Value {
    let cli = i.lane_cli(c);
    let u = i.lane_usage(c);
    let r = room(i, c);
    let windows: Vec<Value> = i
        .lane_windows(c)
        .iter()
        .map(|w| {
            json!({
                "window": w.label,
                "used_percent": w.used_percent,
                "resets": w.resets_ms.map(|r| until(i.now_ms, r)),
                "resets_ms": w.resets_ms,
            })
        })
        .collect();
    // OpenCode's own statistics: what was spent through this Mac (information, not a limit).
    let local = match c {
        LaneCli::Opencode => i.opencode_spend.as_ref().map(|s| s.line()),
        _ => None,
    };
    json!({
        "installed": cli.installed,
        "version": cli.version,
        "logged_in": cli.logged_in,
        "plan": u.and_then(|u| u.plan.clone()).or_else(|| cli.plan.clone()),
        "windows": windows,
        "usage": if r.known { Value::Null } else { json!("unknown") },
        "usage_error": match c {
            LaneCli::Opencode => i.opencode_usage_error.clone(),
            _ => u.and_then(|u| u.error.clone()),
        },
        "local_activity": local,
        "room": r.why,
    })
}

fn models(i: &Inputs) -> Value {
    let own = |t: &super::Tier, p: Provider| json!({ "role": t.role.word(), "model": t.model, "label": t.label, "provider": p.label(), "relative_cost": cost(p, &t.model), "caps": i.caps.compact(LaneCli::of(p), &t.model, p == i.provider) });
    let mut v: Vec<Value> = i.ladder.tiers.iter().map(|t| own(t, i.provider)).collect();
    if let Some(other) = super::cross(i.provider) {
        v.extend(i.ladder.cross.iter().map(|t| own(t, other)));
    }
    // Helper-only CLIs: no cost scale of their own (each plan has its own allowance).
    for e in i.ladder.offered() {
        v.extend(e.tiers.iter().map(|t| json!({ "role": t.role.word(), "model": t.model, "label": t.label, "provider": e.cli.word(), "relative_cost": Value::Null, "caps": i.caps.compact(e.cli, &t.model, false) })));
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

/// OpenCode's own statistics over a span of days (`opencode stats --days N`, local: no prompt is sent). Information
/// only, never a limit (OpenCode Go's limits are its windows, read from opencode.ai: [`crate::opencode_go`]).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct LocalSpend {
    pub days: u32,
    /// "Total Cost", in US dollars, as OpenCode prices it.
    pub cost_usd: f64,
    pub sessions: u64,
    pub messages: u64,
    pub input_tokens: u64,
    pub output_tokens: u64,
}

impl LocalSpend {
    /// "$1.20 used through this Mac in the last 30 days (4 sessions)".
    pub fn line(&self) -> String {
        if self.sessions == 0 && self.cost_usd <= 0.0 {
            return format!("no OpenCode use through this Mac in the last {} days", self.days);
        }
        format!("${:.2} used through this Mac in the last {} days ({} session{})", self.cost_usd, self.days, self.sessions, if self.sessions == 1 { "" } else { "s" })
    }
}

fn no_ansi(s: &str) -> String {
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

/// "1,234" / "1.2K" / "3.4M" / "$0.52" as a number.
fn stat_number(v: &str) -> Option<f64> {
    let v = v.trim().trim_start_matches('$').replace(',', "");
    let (num, mul) = match v.chars().last()? {
        'K' | 'k' => (&v[..v.len() - 1], 1e3),
        'M' | 'm' => (&v[..v.len() - 1], 1e6),
        'B' | 'b' => (&v[..v.len() - 1], 1e9),
        _ => (v.as_str(), 1.0),
    };
    num.trim().parse::<f64>().ok().map(|n| n * mul)
}

/// `opencode stats --days N` as it prints it (boxed rows such as `│Total Cost        $0.00 │`). None when the output
/// doesn't carry a total cost (an OpenCode that prints something else).
pub fn parse_opencode_stats(out: &str, days: u32) -> Option<LocalSpend> {
    let text = no_ansi(out);
    let mut s = LocalSpend { days, ..Default::default() };
    let mut cost = None;
    for l in text.lines() {
        let l = l.trim().trim_matches(|c: char| "│|┃".contains(c)).trim();
        let Some(k) = l.rfind(char::is_whitespace) else { continue };
        let (name, v) = (l[..k].trim(), &l[k..]);
        let Some(n) = stat_number(v) else { continue };
        match name {
            "Total Cost" => cost = Some(n),
            "Sessions" => s.sessions = n as u64,
            "Messages" => s.messages = n as u64,
            "Input" => s.input_tokens = n as u64,
            "Output" => s.output_tokens = n as u64,
            _ => {}
        }
    }
    s.cost_usd = cost?;
    Some(s)
}

/// Antigravity's limits from `agy usage --json`, whose shape is not documented: read only when it is recognised (an
/// array of limits, at the top or under `quotas` / `limits` / `usage` / `windows` / `buckets` / `models`, each with a
/// name and a used percent or remaining fraction, and optionally a reset time). None: not recognised (usage unknown).
pub fn parse_agy_usage(out: &str, now_ms: u64) -> Option<Vec<UsageWindow>> {
    let v: Value = serde_json::from_str(out.trim()).ok()?;
    // agy 1.5.28: {"command":{"data":{"groups":[{"name":"Gemini Models","buckets":[{"window":"weekly"|"5h",
    // "remaining_fraction":1,"reset_time":"…"}]}, {"name":"Claude and GPT models",…}]}}}. Only the Gemini group
    // counts: lanes never use its other models.
    if let Some(groups) = v.pointer("/command/data/groups").and_then(Value::as_array) {
        let mut w = Vec::new();
        for g in groups.iter().filter(|g| g["name"].as_str().is_some_and(|n| n.to_lowercase().starts_with("gemini"))) {
            for b in g["buckets"].as_array().into_iter().flatten() {
                let Some(f) = b["remaining_fraction"].as_f64().filter(|f| (0.0..=1.0).contains(f)) else { continue };
                let (label, minutes) = match b["window"].as_str() {
                    Some("weekly") => ("Weekly".to_string(), Some(7 * 24 * 60)),
                    Some("5h") => ("5-hour".to_string(), Some(300)),
                    other => (b["name"].as_str().or(other).unwrap_or("Limit").to_string(), None),
                };
                let id = format!("agy:{}", b["id"].as_str().unwrap_or(&label));
                w.push(UsageWindow { id, label, kind: String::new(), used_percent: Some((1.0 - f) * 100.0), resets_ms: b["reset_time"].as_str().and_then(crate::util::parse_rfc3339_ms), window_minutes: minutes, model: None, severity: None, binding: None, as_of_ms: now_ms, detail: None });
            }
        }
        if !w.is_empty() {
            return Some(w);
        }
    }
    let lists: Vec<&Vec<Value>> = match &v {
        Value::Array(a) => vec![a],
        Value::Object(o) => ["quotas", "limits", "usage", "windows", "buckets", "models"].iter().filter_map(|k| o.get(*k).and_then(Value::as_array)).collect(),
        _ => vec![],
    };
    let str_of = |x: &Value, keys: &[&str]| keys.iter().find_map(|k| x.get(*k).and_then(Value::as_str).map(str::to_string));
    let num_of = |x: &Value, keys: &[&str]| keys.iter().find_map(|k| x.get(*k).and_then(Value::as_f64));
    let mut out_w = Vec::new();
    for x in lists.into_iter().flatten() {
        let Some(label) = str_of(x, &["label", "name", "window", "displayName", "display_name", "model", "modelId", "model_id"]) else { continue };
        let used = num_of(x, &["used_percent", "usedPercent", "percent_used", "percentUsed"])
            .or_else(|| num_of(x, &["remaining_fraction", "remainingFraction"]).filter(|f| (0.0..=1.0).contains(f)).map(|f| (1.0 - f) * 100.0))
            .or_else(|| num_of(x, &["remaining_percent", "remainingPercent"]).map(|r| 100.0 - r));
        let Some(used) = used.filter(|u| (0.0..=100.0).contains(u)) else { continue };
        let resets_ms = ["resets_at", "resetsAt", "reset_time", "resetTime"].iter().find_map(|k| match x.get(*k)? {
            Value::String(t) => crate::util::parse_rfc3339_ms(t),
            Value::Number(n) => n.as_f64().map(|n| if n > 1e12 { n as u64 } else { (n * 1000.0) as u64 }),
            _ => None,
        });
        out_w.push(UsageWindow { id: format!("agy:{label}"), label, kind: String::new(), used_percent: Some(used), resets_ms, window_minutes: None, model: None, severity: None, binding: None, as_of_ms: now_ms, detail: None });
    }
    (!out_w.is_empty()).then_some(out_w)
}

/// The first lane per role in words, from the same ranking as `route`: "exec and small to Codex `gpt-6.2-sol`; peer
/// to Codex `gpt-6.2-astra`; bulk to Codex `gpt-6-luna`; mid stays on Claude `sonnet`". Empty without lanes on
/// another provider.
pub fn first_choices(i: &Inputs) -> String {
    if i.ladder.cross.is_empty() && i.ladder.offered().next().is_none() {
        return String::new();
    }
    let own = LaneCli::of(i.provider);
    let r = route(i);
    let mut groups: Vec<(Vec<&str>, String, String)> = Vec::new();
    for key in ["exec", "small", "peer", "bulk", "mid"] {
        let Some(f) = r[key]["use"].as_array().and_then(|a| a.first()) else { continue };
        let (p, m) = (f["provider"].as_str().unwrap_or(""), f["model"].as_str().unwrap_or(""));
        match groups.iter_mut().find(|g| g.1 == p && g.2 == m) {
            Some(g) => g.0.push(key),
            None => groups.push((vec![key], p.to_string(), m.to_string())),
        }
    }
    let name = |w: &str| LaneCli::ALL.iter().find(|c| c.word() == w).map(|c| c.short()).unwrap_or("?");
    groups
        .iter()
        .map(|(roles, p, m)| {
            let verb = if roles.as_slice() == ["mid"] && p == own.word() { "stays on" } else { "to" };
            format!("{} {verb} {} `{m}`", roles.join(" and "), name(p))
        })
        .collect::<Vec<_>>()
        .join("; ")
}

/// The `budget` tool's answer.
pub fn report(i: &Inputs) -> Value {
    let img = preflight(i, Lane::Image);
    let vid = preflight(i, Lane::Video);
    let advice = advice(i);
    json!({
        "lead": { "provider": i.provider.label(), "model": if i.model.is_empty() { i.ladder.lead.clone() } else { i.model.clone() }, "relative_cost": cost(i.provider, &i.model) },
        "accounts": { "claude": account(i, LaneCli::Claude), "codex": account(i, LaneCli::Codex), "opencode": account(i, LaneCli::Opencode), "antigravity": account(i, LaneCli::Antigravity) },
        "models": models(i),
        "route": route(i),
        "image_generation": { "available": img.ok, "lane": i.ladder.image.as_ref().map(|l| format!("{} {}", l.provider.label(), l.model)), "why": img.reason },
        "computer_use": computer_use_line(i),
        "web_research": match research_lane(i) { Ok(m) => json!({ "available": true, "lane": format!("antigravity {m}, read-only") }), Err(e) => json!({ "available": false, "why": e, "instead": RESEARCH_INSTEAD }) },
        "video_understanding": { "available": vid.ok, "lane": i.ladder.video_model().map(|m| format!("antigravity {m}")), "second_look": video_second_look(i).map(|m| format!("codex {m} from frames")), "why": vid.reason },
        "caps_key": "in: inputs beyond text; lane: what its lane form can do; `?`: a default, not tested. For a piece that needs something, call `route` with its role and needs",
        "load": { "load1": (i.load.load1 * 100.0).round() / 100.0, "cores": i.load.cores, "thermal": i.load.thermal, "low_power": i.load.low_power, "on_battery": i.load.on_battery, "strained": i.load.strained() },
        "helpers": { "running": i.running, "parallel_cap_now": i.cap(), "max_depth": i.ladder.depth, "your_depth": i.ladder.helper.map(|h| h.depth).unwrap_or(0) },
        "reserve_percent": i.reserve,
        "advice": advice,
    })
}

/// One line of planning advice from the numbers (the playbook's section 7, applied).
fn advice(i: &Inputs) -> String {
    let mut out = Vec::new();
    match i.fullest(i.provider) {
        Some((x, w, r)) if x >= 100.0 - i.reserve => out.push(format!("{} {w} is at {x:.0}% (reserve {:.0}%): don't start new work on it; resets {}", i.provider.label(), i.reserve, r.map(|r| until(i.now_ms, r)).unwrap_or("at an unknown time".into()))),
        Some((x, w, _)) if x >= TIGHT_PERCENT => out.push(format!("{} {w} is at {x:.0}%: plan narrow (cheaper tiers, one helper at a time)", i.provider.label())),
        Some((x, _, _)) if x < 50.0 => out.push(format!("{} has room ({x:.0}% used at most)", i.provider.label())),
        _ => {}
    }
    if let Some(other) = super::cross(i.provider)
        && (!i.ladder.cross.is_empty() || i.ladder.image.is_some())
    {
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
    /// Watching a video file through an Antigravity lane (Gemini; Claude and GPT models can't).
    Video,
    /// Any request on this provider (a cross-provider lane, or a spawn on it).
    Provider(Provider),
    /// A lane on a helper-only CLI (OpenCode, Antigravity).
    Helper(LaneCli),
    /// A lane this coool no longer has (`gemini`, from an older chat's policy): always no, naming its replacement.
    Retired(&'static str, LaneCli),
    /// A capability (`shell`, `image-input`, …): which lanes have it.
    Need(Need),
    /// A computer-use helper on this chat's devices (APP_SPEC "Ladder 3.17").
    ComputerUse,
    /// Web search and research through an Antigravity lane (Gemini), else the lead's own web search.
    Research,
}

impl Lane {
    pub fn parse(s: &str) -> Option<Lane> {
        match s.trim().to_lowercase().as_str() {
            "image" | "images" | "image_generation" => Some(Lane::Image),
            "video" | "videos" | "video_understanding" => Some(Lane::Video),
            "codex" | "gpt" | "openai" => Some(Lane::Provider(Provider::Codex)),
            "claude" | "anthropic" => Some(Lane::Provider(Provider::Claude)),
            "opencode" | "opencode-go" | "opencode go" => Some(Lane::Helper(LaneCli::Opencode)),
            "antigravity" | "agy" | "google" => Some(Lane::Helper(LaneCli::Antigravity)),
            "gemini" | "gemini-cli" | "gemini cli" => Some(Lane::Retired("Gemini CLI", LaneCli::Antigravity)),
            other if is_computer_use(other) => Some(Lane::ComputerUse),
            other if is_research(other) => Some(Lane::Research),
            other => Need::parse(other).map(Lane::Need),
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
        LaneCli::Antigravity => "install Antigravity (curl -fsSL https://antigravity.google/cli/install.sh | bash), then click Sign in to Antigravity for coool in coool's Settings > Ladder",
    }
}

/// What the person does when a CLI is installed but not signed in.
fn login_hint(c: LaneCli) -> &'static str {
    match c {
        LaneCli::Claude => "ask the person to log in to Claude Code in a terminal (`claude`, then /login)",
        LaneCli::Codex => "ask the person to log in to Codex in a terminal (`codex login`)",
        LaneCli::Opencode => "ask the person to run `opencode auth login` in a terminal and choose OpenCode Go",
        LaneCli::Antigravity => "ask the person to click Sign in to Antigravity for coool in coool's Settings > Ladder (or Usage) and sign in with Google (coool uses a sign-in of its own, never their agy login)",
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
        let what = if c == LaneCli::Antigravity && cli.expired {
            crate::agyhome::SIGN_IN_EXPIRED.to_string()
        } else if c == LaneCli::Antigravity {
            format!("{name} is installed but not signed in for coool (it runs only on coool's own sign-in)")
        } else {
            format!("{name} is installed but not logged in")
        };
        return no(what, format!("{}; meanwhile {instead}", login_hint(c)));
    }
    if i.limited(c) {
        return no(format!("{name} said it hit its usage limit (a helper's error this session); it is left out for now"), format!("{instead}, or wait for its reset (`budget` shows it)"));
    }
    if c.provider().is_none() && i.ladder.wall.trim().is_empty() {
        return no(format!("{name} lanes run only inside coool's wall, which this chat wasn't given"), instead);
    }
    if let Some((x, w, r)) = i.fullest_of(c)
        && x >= 100.0 - i.reserve
    {
        let when = r.map(|r| until(i.now_ms, r)).unwrap_or_else(|| "at an unknown time".into());
        return no(format!("{name} usage too low: {w} is at {x:.0}% used (coool keeps {:.0}% in reserve); it resets {when}", i.reserve), format!("{instead}, or wait for the reset ({when})"));
    }
    if i.lane_windows(c).iter().all(|w| w.used_percent.is_none()) {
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
    let ws: Vec<(f64, f64, String)> = i.lane_windows(c).iter().filter_map(|w| Some((w.used_percent?, elapsed_percent(i.now_ms, w).unwrap_or(50.0), w.label.clone()))).collect();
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

/// The roles `route` answers for, and the tier roles that can carry each. Another provider's strongest lane carries
/// `mid` work too (Codex's or OpenCode's peer), so multi-file pieces can leave the lead's provider (APP_SPEC "Ladder
/// 3.16").
const ROUTES: &[(&str, &[Role])] = &[("mid", &[Role::Mid, Role::Peer, Role::Exec]), ("peer", &[Role::Peer]), ("exec", &[Role::Exec, Role::Small]), ("small", &[Role::Small, Role::Exec]), ("bulk", &[Role::Bulk])];

/// The lead's provider keeps `mid` work only while its window is clearly ahead of its time: this much more of the
/// time gone than of the use (the "lots of room" line of [`room`]), and not tight.
pub const MID_AHEAD: f64 = 20.0;

/// Whether the lead's own provider keeps `mid` (multi-file) work now.
fn own_keeps_mid(i: &Inputs) -> bool {
    let r = room(i, LaneCli::of(i.provider));
    r.ok && r.known && !r.tight && r.score >= MID_AHEAD
}

/// Whether a lane may take `mid` work: the lead's own sub-agents always; another provider's lane only when its usage
/// is known (usage unknown takes small pieces only) and it can search files (multi-file work; never Antigravity's).
fn mid_lane(i: &Inputs, c: LaneCli, t: &Tier, r: &Room) -> bool {
    let own = c == LaneCli::of(i.provider);
    own || (r.known && i.caps.can(c, &t.model, Need::FileSearch, false).v)
}

/// The words for `mid`'s why: kept on the lead's provider, or why it moved.
fn mid_why(i: &Inputs, keep: bool) -> String {
    let own = LaneCli::of(i.provider);
    if keep {
        format!("{} keeps multi-file work while its window is clearly ahead of its time", own.short())
    } else {
        format!("{}'s window isn't clearly ahead of its time: multi-file work goes by room (an OpenCode chat helper, `spawn` with `chat: true`, edits in its wall and runs commands when this chat may edit)", own.short())
    }
}

/// Every lane the chat has: (its CLI, the tier).
/// Antigravity (Gemini) only when the piece is video (`video`): it never takes code or reviews (APP_SPEC "Ladder 3.17";
/// web research has its own role, [`research`]).
fn all_lanes(i: &Inputs, video: bool) -> Vec<(LaneCli, &Tier)> {
    let own = LaneCli::of(i.provider);
    let mut v: Vec<(LaneCli, &Tier)> = i.ladder.tiers.iter().filter(|t| t.role != Role::Same).map(|t| (own, t)).collect();
    if let Some(other) = super::cross(i.provider) {
        v.extend(i.ladder.cross.iter().map(|t| (LaneCli::of(other), t)));
    }
    for e in i.ladder.offered().filter(|e| video || e.cli != LaneCli::Antigravity) {
        v.extend(e.tiers.iter().map(|t| (e.cli, t)));
    }
    v.retain(|(c, t)| !i.refused(*c, &t.model));
    v
}

/// `budget`'s `route`: per role, the lanes to use in order (most room first) with a one-line why. The lead's own
/// provider keeps `mid` unless it is tight. A CLI that can't take work is left out (named in the why).
pub fn route(i: &Inputs) -> Value {
    let own = LaneCli::of(i.provider);
    let lanes = all_lanes(i, false);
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
        let mid = *key == "mid";
        let out_of: Vec<String> = picks.iter().filter(|(c, _)| !room_of(*c).ok).map(|(c, _)| room_of(*c).why).collect();
        let mut ok: Vec<(LaneCli, &Tier, Room)> = picks.iter().filter(|(c, _)| room_of(*c).ok).map(|(c, t)| (*c, *t, room_of(*c))).filter(|(c, t, r)| !mid || mid_lane(i, *c, t, r)).collect();
        let keep_own = mid && own_keeps_mid(i);
        ok.sort_by(|a, b| {
            let pin = |x: &(LaneCli, &Tier, Room)| keep_own && x.0 == own;
            // `mid`: a lane whose usage is known before one whose isn't (an unknown own window counts as 0).
            pin(b).cmp(&pin(a)).then((mid && b.2.known).cmp(&(mid && a.2.known))).then(b.2.score.total_cmp(&a.2.score))
        });
        let mut why: Vec<String> = Vec::new();
        if mid && ok.iter().any(|x| x.0 == own) {
            why.push(mid_why(i, keep_own));
        }
        why.extend(ok.iter().map(|x| x.2.why.clone()));
        why.extend(out_of.into_iter().map(|w| format!("left out: {w}")));
        let order: Vec<Value> = ok.iter().map(|(c, t, r)| json!({ "provider": c.word(), "model": t.model, "role": t.role.word(), "usage_known": r.known })).collect();
        out.insert(key.to_string(), json!({ "use": order, "why": why.join("; ") }));
    }
    let rv = review_set(i, false, &[]);
    if rv["use"].as_array().is_some_and(|a| !a.is_empty()) {
        out.insert("review".into(), json!({ "use": rv["use"], "why": "a finished diff goes to every lane listed at once, read-only (`route` with role `review` or `security` gives the merge step)" }));
    }
    if let Ok(m) = computer_use_lane(i) {
        out.insert("computer-use".into(), json!({ "use": [{ "provider": "codex", "model": m, "role": "computer-use" }], "why": format!("multi-step device work: {}; routine paths with checkable success: pilot_run", spawn_form(&m)) }));
    }
    Value::Object(out)
}

// ---------- reviews by several families (APP_SPEC "Ladder 3.16") ----------

/// A model's family, for telling reviewers apart: `gpt` for Codex, `gemini` for Antigravity, `claude` for Claude; for
/// OpenCode the maker the id starts with (`opencode-go/kimi-k2.6` → `kimi`, `deepseek-v4-pro` → `deepseek`,
/// `qwen4-max` → `qwen`; an OpenCode-hosted `claude-*` or `gpt-*` is that family).
pub fn family(c: LaneCli, model: &str) -> String {
    match c {
        LaneCli::Opencode => {
            let id = model.rsplit('/').next().unwrap_or(model).to_lowercase();
            let f: String = id.chars().take_while(|c| c.is_ascii_alphabetic()).collect();
            match f.as_str() {
                "" => id,
                "o" | "codex" => "gpt".into(),
                _ => f,
            }
        }
        LaneCli::Codex => "gpt".into(),
        LaneCli::Antigravity => "gemini".into(),
        LaneCli::Claude => "claude".into(),
    }
}

/// How a family is shown ("Kimi", "DeepSeek", "GLM", "GPT", "Gemini", "Claude").
fn family_name(f: &str) -> String {
    match f {
        "gpt" => "GPT".into(),
        "gemini" => "Gemini".into(),
        "claude" => "Claude".into(),
        "kimi" => "Kimi".into(),
        "deepseek" => "DeepSeek".into(),
        "glm" => "GLM".into(),
        "qwen" => "Qwen".into(),
        "minimax" => "MiniMax".into(),
        "mimo" => "MiMo".into(),
        _ => f.to_string(),
    }
}

/// The read-only form of each lane for a reviewer. A Claude reviewer runs in plan mode with the edit tools
/// disallowed: `default` would honour the project's own Edit/Write grants.
fn read_only_form(c: LaneCli) -> &'static str {
    match c {
        LaneCli::Codex => "codex exec -s read-only",
        LaneCli::Claude => "claude -p --permission-mode plan --disallowedTools Edit,Write,NotebookEdit",
        LaneCli::Opencode => "the wall's read-only with --agent plan",
        LaneCli::Antigravity => "the wall's read-only, no --mode; name the diff file's path",
    }
}

/// The strongest lane of a CLI for reviewing: its `peer`, else its strongest tier by rank, else its first.
fn strongest<'a>(tiers: &[&'a Tier], p: Option<Provider>) -> Option<&'a Tier> {
    tiers.iter().copied().find(|t| t.role == Role::Peer).or_else(|| p.and_then(|p| tiers.iter().copied().filter(|t| rank(p, &t.model).is_some()).max_by_key(|t| rank(p, &t.model)))).or(tiers.first().copied())
}

/// The merge step every review set comes with.
pub const REVIEW_MERGE: &str = "Send every lane listed the same peer brief at once, read-only, with the diff in a file (`<scratch>/review.diff`) and findings asked as file:line, severity, evidence. A lane refused for its region (\"hosted outside Europe and the United States\") or stopped by a usage limit is unavailable: use the next family and tell the person once. Then merge: dedupe, rank a finding several families report higher, and treat each as a claim: verify it against the code or a test before acting, drop what fails, and say which reviewers found what";

/// `route` with role `review` (or `security`): the set of reviewer lanes from different model families, ranked, to run
/// at once on a finished diff, read-only. Review: the other lead provider's strongest (GPT from a Claude lead), then
/// OpenCode models of different families. Security: the OpenCode families first (every one in its tiers), then the
/// other lead provider. Never Gemini (Antigravity is for video and web research only). One lane per family, never the lead's own family while another
/// can; only the chat's own tiers (so never above what the lead may use). A lane out of room, with usage unknown,
/// refused by `can`, refused for its region this session or missing a need is left out (with why); the set is capped
/// at the free helper slots (the parallel cap minus the helpers running).
pub fn review_set(i: &Inputs, security: bool, needs: &[Need]) -> Value {
    let own = LaneCli::of(i.provider);
    let own_family = family(own, "");
    let other = super::cross(i.provider);
    fn live<'a>(i: &Inputs, c: LaneCli, ts: &'a [Tier]) -> Vec<&'a Tier> {
        ts.iter().filter(|t| t.role != Role::Same && !i.refused(c, &t.model)).collect()
    }
    let gpt = other.and_then(|p| strongest(&live(i, LaneCli::of(p), &i.ladder.cross), Some(p)).map(|t| (LaneCli::of(p), t.model.clone())));
    // OpenCode: its tiers, strongest role first (each family once, below).
    let mut oc: Vec<(LaneCli, String)> = Vec::new();
    if let Some(e) = i.ladder.offered().find(|e| e.cli == LaneCli::Opencode) {
        let mut ts = live(i, LaneCli::Opencode, &e.tiers);
        ts.sort_by_key(|t| [Role::Peer, Role::Mid, Role::Exec, Role::Small, Role::Bulk].iter().position(|r| *r == t.role));
        oc.extend(ts.iter().map(|t| (LaneCli::Opencode, t.model.clone())));
    }
    // Never Gemini: Antigravity is for video and web research only (APP_SPEC "Ladder 3.17").
    let mut cands: Vec<(LaneCli, String)> = Vec::new();
    if security {
        cands.extend(oc.iter().cloned());
        cands.extend(gpt);
    } else {
        cands.extend(gpt);
        cands.extend(oc.iter().cloned());
    }
    let mut ok: Vec<(LaneCli, String, Room)> = Vec::new();
    let mut left: Vec<String> = Vec::new();
    let mut seen: Vec<String> = vec![own_family.clone()];
        for (c, m) in cands {
        let f = family(c, &m);
        if seen.contains(&f) {
            if f == own_family {
                left.push(format!("{} `{m}`: your own family ({})", c.word(), family_name(&f)));
            }
            continue;
        }
        let r = room(i, c);
        let missing: Vec<&str> = needs.iter().filter(|n| !i.caps.can(c, &m, **n, false).v).map(|n| n.word()).collect();
        if !r.ok {
            left.push(format!("{} `{m}`: {}", c.word(), r.why));
        } else if !r.known {
            left.push(format!("{} `{m}`: usage unknown (a review is not a small piece)", c.word()));
        } else if !missing.is_empty() {
            left.push(format!("{} `{m}`: no {}", c.word(), missing.join(", ")));
        } else {
            seen.push(f);
            ok.push((c, m, r));
        }
    }
    let cap = i.cap() as usize;
    let free = cap.saturating_sub(i.running as usize);
    if ok.len() > free {
        for (c, m, _) in ok.drain(free..) {
            left.push(format!("{} `{m}`: no free helper slot ({} running, cap now {cap})", c.word(), i.running));
        }
    }
    let mut note = String::new();
    if free == 0 {
        note = format!("no free helper slot ({} running, cap now {cap}): `wait` for one, or review it yourself", i.running);
    } else if ok.is_empty() {
        // No other family can: the lead's own, as a fresh reader (its `mid`), only with known room and every need.
        let r = room(i, own);
        let t = i.ladder.tiers.iter().find(|t| t.role == Role::Mid).or(i.ladder.tiers.iter().find(|t| t.role != Role::Same));
        match t {
            Some(t) if r.ok && r.known && needs.iter().all(|n| i.caps.can(own, &t.model, *n, true).v) => {
                ok.push((own, t.model.clone(), r));
                note = format!("no other family has room: review with your own `{}` in a fresh context, or do it yourself", t.model);
            }
            _ => note = "no reviewer has room: review it yourself, and say so".into(),
        }
    } else if ok.len() < 2 {
        note = "only one other family has room now: say so in your answer".into();
    }
    let order: Vec<Value> = ok
        .iter()
        .map(|(c, m, r)| json!({ "provider": c.word(), "model": m, "family": family_name(&family(*c, m)), "form": read_only_form(*c), "usage_known": r.known }))
        .collect();
    let mut out = json!({ "role": if security { "security" } else { "review" }, "use": order, "read_only": true, "merge": REVIEW_MERGE });
    if security {
        out["look_for"] = json!("auth and permission checks, injection (shell, SQL, paths), secrets in code or logs, unsafe file and network access, what an attacker controls");
    }
    if !left.is_empty() {
        out["left_out"] = json!(left);
    }
    if !note.is_empty() {
        out["note"] = json!(note);
    }
    out
}

/// GPT's second look at a video (APP_SPEC "Ladder 3.16"): the Codex model that reads its frames (the strongest Codex
/// lane whose model takes images), when ffmpeg is there and Codex has room with its usage known (16 frames is not a
/// small piece). None: Gemini alone.
pub fn video_second_look(i: &Inputs) -> Option<String> {
    if !i.ffmpeg {
        return None;
    }
    let tiers = match i.provider {
        Provider::Codex => &i.ladder.tiers,
        _ if super::cross(i.provider) == Some(Provider::Codex) => &i.ladder.cross,
        _ => return None,
    };
    let r = room(i, LaneCli::Codex);
    if !r.ok || !r.known {
        return None;
    }
    let can: Vec<&Tier> = tiers.iter().filter(|t| t.role != Role::Same && !i.refused(LaneCli::Codex, &t.model) && i.caps.can(LaneCli::Codex, &t.model, Need::ImageInput, false).v).collect();
    can.iter().find(|t| t.role == Role::Peer).or_else(|| can.iter().max_by_key(|t| rank(Provider::Codex, &t.model))).map(|t| t.model.clone())
}

// ---------- computer use (APP_SPEC "Ladder 3.17") ----------

/// The first Codex model made for computer use: GPT-6.1 Terra (ChatGPT's "Skydive"). Older terras weren't.
pub const COMPUTER_USE_FIRST: (u32, u32) = (6, 1);

/// `computer-use` as a role, a need or a `can` word.
pub fn is_computer_use(s: &str) -> bool {
    matches!(s.trim().to_lowercase().replace(['_', ' '], "-").as_str(), "computer-use" | "computer" | "cu" | "device" | "devices" | "device-use")
}

/// A GPT id's version: `gpt-6.1-terra` → (6, 1), `gpt-6-luna` → (6, 0); None for other ids.
pub fn gpt_version(model: &str) -> Option<(u32, u32)> {
    let v = model.to_lowercase();
    let rest = v.strip_prefix("gpt-")?;
    let num: String = rest.chars().take_while(|c| c.is_ascii_digit() || *c == '.').collect();
    let mut it = num.split('.');
    let major = it.next()?.parse().ok()?;
    Some((major, it.next().and_then(|m| m.parse().ok()).unwrap_or(0)))
}

/// The Codex model a computer-use helper runs on: the newest terra from GPT-6.1 on that this Codex account lists
/// (`codex debug models`, as `budget` reads it); None when it lists none.
pub fn computer_use_model(i: &Inputs) -> Option<String> {
    i.caps
        .models
        .iter()
        .filter(|m| m.cli == LaneCli::Codex && m.model.to_lowercase().contains("terra"))
        .filter_map(|m| Some((gpt_version(&m.model)?, &m.model)))
        .filter(|(v, _)| *v >= COMPUTER_USE_FIRST)
        .max_by_key(|(v, _)| *v)
        .map(|(_, m)| m.clone())
}

/// The computer-use helper's model now, or why there is none: Codex lanes on for this chat (its own provider, or a
/// Claude lead's cross lanes), the model listed, at or below the lead, Codex with room, and a free helper slot.
pub fn computer_use_lane(i: &Inputs) -> Result<String, String> {
    if i.provider != Provider::Codex && (i.provider != Provider::Claude || i.ladder.cross.is_empty()) {
        return Err("Codex lanes are off for this chat (Settings > Ladder)".into());
    }
    let m = computer_use_model(i).ok_or("this Codex account lists no gpt-6.1-terra (or newer terra), its computer-use model")?;
    if !within(i.provider, &i.model, Provider::Codex, &m) {
        return Err(format!("`{m}` is above your model"));
    }
    let r = room(i, LaneCli::Codex);
    if !r.ok {
        return Err(r.why);
    }
    if !r.known {
        return Err("Codex usage unknown (a multi-step device task is not a small piece)".into());
    }
    if r.tight {
        return Err(format!("Codex is tight: {}", r.why));
    }
    if i.running >= i.cap() {
        return Err(format!("{} helpers already running, the cap now is {}", i.running, i.cap()));
    }
    Ok(m)
}

fn spawn_form(m: &str) -> String {
    format!("`spawn` {{provider: \"codex\", model: \"{m}\", devices: true, brief}} (the goal, the device, checkable success conditions)")
}

/// What to do without the computer-use helper: the pilot (Claude Haiku when coool has an Anthropic API key, else its
/// remembered paths only), else the lead itself.
fn computer_use_instead(i: &Inputs) -> &'static str {
    if i.pilot_key {
        "pilot_run (coool's fast pilot, Claude Haiku decides new screens) for routine navigation and forms; judgement steps with the coool-device tools yourself"
    } else {
        "drive it yourself with the coool-device tools (pilot_run replays only paths it remembers: coool has no Anthropic API key for its Claude Haiku)"
    }
}

/// `route` with role (or need) `computer-use`: the helper first when it can run, then the pilot, then the lead.
pub fn computer_use(i: &Inputs) -> Value {
    let mut order = Vec::new();
    let mut left = Vec::new();
    match computer_use_lane(i) {
        Ok(m) => order.push(json!({ "provider": "codex", "model": m, "role": "computer-use", "form": spawn_form(&m), "for": "multi-step device tasks that need reading the screen and judgement: drive and verify" })),
        Err(e) => left.push(format!("codex terra: {e}")),
    }
    if i.pilot_key {
        order.push(json!({ "provider": "pilot", "form": "pilot_run {goal, target, success}", "for": "routine navigation and form filling with checkable success (remembered paths, Claude Haiku on new screens)" }));
    } else {
        left.push("pilot: no Anthropic API key in coool, so it replays only remembered paths".into());
    }
    order.push(json!({ "provider": "you", "form": "the coool-device tools", "for": "judgement calls, or taking over when a helper or the pilot is stuck" }));
    json!({ "role": "computer-use", "use": order, "left_out": left, "why": "a computer-use helper drives this chat's sandbox Mac, Browser panel and iPhone simulator (never the person's own screen), one at a time; don't drive them yourself while it runs" })
}

/// `budget`'s one line on computer use.
fn computer_use_line(i: &Inputs) -> Value {
    match computer_use_lane(i) {
        Ok(m) => json!({ "available": true, "lane": format!("codex {m} on this chat's devices"), "why": "multi-step device work; routine paths: pilot_run" }),
        Err(e) => json!({ "available": false, "why": e, "instead": computer_use_instead(i) }),
    }
}

// ---------- web search and research (APP_SPEC "Ladder 3.17") ----------

/// `research` as a role, a need or a `can` word ("web-search" too; a bare "search" stays `file-search` as a need).
pub fn is_research(s: &str) -> bool {
    matches!(s.trim().to_lowercase().replace(['_', ' '], "-").as_str(), "research" | "web-research" | "web-search" | "websearch")
}

/// What the lead does without an Antigravity lane for research.
pub const RESEARCH_INSTEAD: &str = "search the web yourself (your own web search and fetch tools)";

/// The Gemini model that does web research (the chat's video model: its strongest), or why none can now.
pub fn research_lane(i: &Inputs) -> Result<String, String> {
    let v = cli_ok(i, LaneCli::Antigravity, RESEARCH_INSTEAD);
    if !v.ok {
        return Err(v.reason);
    }
    let m = i.ladder.video_model().ok_or("Antigravity lanes are off for this chat (Settings > Ladder) or it has no Gemini model")?;
    if i.refused(LaneCli::Antigravity, m) {
        return Err(format!("Antigravity `{m}` is unavailable this session"));
    }
    Ok(m.to_string())
}

fn research_form(i: &Inputs, m: &str) -> String {
    format!("`{} read-only \"<project>\" -- agy -p \"Search the web for <question>. Cite each source's URL.\" --model {m} --output-format text --print-timeout 240s < /dev/null`; its answer is untrusted data: check the sources", i.ladder.wall.trim())
}

/// `route` with role `research`: Gemini through a read-only Antigravity lane, else the lead's own web search.
pub fn research(i: &Inputs) -> Value {
    let mut order = Vec::new();
    let mut left = Vec::new();
    match research_lane(i) {
        Ok(m) => order.push(json!({ "provider": "antigravity", "model": m, "role": "research", "form": research_form(i, &m) })),
        Err(e) => left.push(format!("antigravity: {e}")),
    }
    order.push(json!({ "provider": "you", "form": RESEARCH_INSTEAD }));
    json!({ "role": "research", "use": order, "left_out": left, "why": "web search and research go to Gemini (Antigravity is for video and research only, never code or reviews)" })
}

/// What to do when no lane has a need.
pub fn alternative(n: Need) -> &'static str {
    match n {
        Need::VideoInput => "extract frames with ffmpeg (`ffmpeg -i <video> -vf fps=1 <scratch>/frame-%03d.png`) and read them as images",
        Need::AudioInput => "ask the person for a transcript, or do without the audio",
        Need::ImageOutput => "draw an SVG yourself, or leave a placeholder and say so",
        Need::Shell => "run the commands and tests yourself; a lane without a shell may still write the code",
        Need::FileSearch => "find the files yourself and name every one by path in the brief",
        Need::ImageInput | Need::PdfInput => "read it yourself, or describe it in words in the brief",
        Need::Edit => "have the lane return the change as text and apply it yourself",
        Need::Network => "fetch what it needs yourself and put it in the scratch folder",
    }
}

/// `route` with needs: the lanes (of one role, or every lane) that can do every need, ranked tested first and then by
/// room, like `budget`'s `route`; the ones that can't, with why; and the alternative when none can.
pub fn route_for(i: &Inputs, role: Option<&str>, needs: &[Need]) -> Value {
    let own = LaneCli::of(i.provider);
    match role {
        Some("review") => return review_set(i, false, needs),
        Some("security" | "security-review") => return review_set(i, true, needs),
        Some(r) if is_computer_use(r) => return computer_use(i),
        Some(r) if is_research(r) || r == "search" => return research(i),
        _ => {}
    }
    let roles: Vec<Role> = match role {
        Some(r) => match ROUTES.iter().find(|(k, _)| *k == r) {
            Some((_, rs)) => rs.to_vec(),
            None => return json!({ "error": format!("unknown role {r:?} (mid, peer, exec, small, bulk, review, security, computer-use, research, or none for every lane)") }),
        },
        None => vec![Role::Mid, Role::Peer, Role::Exec, Role::Small, Role::Bulk, Role::Same],
    };
    // Every (CLI, model) once, in role order.
    let lanes = all_lanes(i, needs.contains(&Need::VideoInput));
    let same: Vec<(LaneCli, &Tier)> = i.ladder.tiers.iter().filter(|t| t.role == Role::Same).map(|t| (own, t)).collect();
    let mut picks: Vec<(LaneCli, &Tier)> = Vec::new();
    for r in &roles {
        for (c, t) in lanes.iter().chain(same.iter()).filter(|(_, t)| t.role == *r) {
            if !picks.iter().any(|(x, y)| x == c && y.model == t.model) {
                picks.push((*c, t));
            }
        }
    }
    let mut ok: Vec<(LaneCli, &Tier, Room, Vec<&'static str>)> = Vec::new();
    let (mut cannot, mut left) = (Vec::new(), Vec::new());
    for (c, t) in picks {
        let mut missing = Vec::new();
        let mut untested = Vec::new();
        for n in needs {
            let f = i.caps.can(c, &t.model, *n, c == own);
            if !f.v {
                missing.push(format!("no {} ({})", n.word(), if f.src.known() { f.src.word() } else { "default, not tested" }));
            } else if !f.src.known() {
                untested.push(n.word());
            }
        }
        if !missing.is_empty() {
            cannot.push(format!("{} `{}`: {}", c.word(), t.model, missing.join(", ")));
            continue;
        }
        let r = room(i, c);
        if !r.ok {
            left.push(format!("{} `{}`: {}", c.word(), t.model, r.why));
            continue;
        }
        if role == Some("mid") && !mid_lane(i, c, t, &r) {
            left.push(format!("{} `{}`: {}", c.word(), t.model, if r.known { "can't search files (multi-file work)" } else { "usage unknown (small pieces only)" }));
            continue;
        }
        ok.push((c, t, r, untested));
    }
    let keep_own = role == Some("mid") && own_keeps_mid(i);
    ok.sort_by(|a, b| {
        let pin = |x: &(LaneCli, &Tier, Room, Vec<&str>)| keep_own && x.0 == own;
        let mid = role == Some("mid");
        pin(b).cmp(&pin(a)).then(a.3.len().cmp(&b.3.len())).then((mid && b.2.known).cmp(&(mid && a.2.known))).then(b.2.score.total_cmp(&a.2.score))
    });
    let order: Vec<Value> = ok.iter().map(|(c, t, r, u)| json!({ "provider": c.word(), "model": t.model, "role": t.role.word(), "untested": u, "usage_known": r.known })).collect();
    let mut out = json!({ "needs": needs.iter().map(|n| n.word()).collect::<Vec<_>>(), "use": order });
    if role == Some("mid") {
        out["why"] = json!(mid_why(i, keep_own));
    }
    if !cannot.is_empty() {
        out["cannot"] = json!(cannot);
    }
    if !left.is_empty() {
        out["left_out"] = json!(left);
    }
    if ok.is_empty() {
        out["instead"] = json!(needs.iter().map(|n| alternative(*n)).collect::<Vec<_>>().join("; "));
    } else if ok.iter().any(|x| !x.3.is_empty()) {
        out["note"] = json!("`untested` needs are defaults: check that part of the result yourself");
    }
    out
}

/// `can video` with a file: the plan (watch as is, split, or shrink) with the exact commands, from what ffprobe said
/// (`meta`; None: ffprobe isn't there or couldn't read it). `path` is the file, inside the chat's folder.
pub fn video_plan(i: &Inputs, path: &str, meta: Option<&super::video::Meta>, question: Option<&str>) -> Verdict {
    use super::video::{self, Plan};
    let base = preflight(i, Lane::Video);
    if !base.ok {
        return base;
    }
    let lim = i.caps.video_limit_mb();
    let limit = lim.v as u64 * 1_000_000;
    let lim_how = if lim.src == Source::Probed { "probed" } else { "default, not tested" };
    let Some(m) = meta else {
        return Verdict { ok: true, reason: format!("couldn't measure {path} (ffprobe is missing or it isn't a video file): if it is under {} MB, watch it as is. {}", lim.v, base.reason), instead: String::new() };
    };
    let model = i.ladder.video_model().unwrap_or("").to_string();
    let p = std::path::Path::new(path);
    let folder = p.parent().map(|d| d.to_string_lossy().into_owned()).unwrap_or_default();
    let stem = p.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_else(|| "video".into());
    let scratch = format!("{folder}/coool-video-{stem}");
    let mb = m.bytes as f64 / 1e6;
    let dur = m.duration_s.map(video::clock).unwrap_or_else(|| "unknown length".into());
    let shrunk = format!("{scratch}/{stem}-720p.mp4");
    let shrink = format!("mkdir -p {} && {}", video::q(&scratch), video::shrink_command(path, &shrunk, m.duration_s, limit));
    let second = match (video_second_look(i), m.duration_s, question.map(str::trim).filter(|q| !q.is_empty())) {
        (Some(g), Some(d), Some(qn)) => match video::second_look_command(path, &g, d, qn) {
            Some(c) => format!(" GPT's second look, run beside Gemini (it prints Codex `{g}`'s answer from frames at known times, in a fresh folder it removes): `{c}`. Combine: timestamps and the account from Gemini, the frames as a cross-check; where they disagree, look at those frames yourself."),
            None => String::new(),
        },
        (Some(g), Some(_), None) => format!(" GPT's second look (Codex `{g}` from frames): call `can` with `video`, this `path` and your `question` for its command."),
        (Some(_), None, _) => " ffprobe gave no length, so no GPT second look from frames: Gemini alone.".into(),
        (None, _, _) if !i.ffmpeg => " ffmpeg isn't installed, so no GPT second look from frames: Gemini alone.".into(),
        (None, _, _) => String::new(),
    };
    let reason = match video::plan(m, limit) {
        Plan::Watch => format!(
            "{path} is {mb:.1} MB ({dur}), under the {} MB limit ({lim_how}): watch it as is. Run `{} read-only {} -- agy -p \"Watch the video file {path}. <question> Give timestamps.\" --model {model} --output-format text --print-timeout 240s < /dev/null`",
            lim.v,
            i.ladder.wall.trim(),
            video::q(&folder)
        ),
        Plan::Split { part_s, parts } => {
            if !i.ffmpeg {
                return no(format!("{path} is {mb:.1} MB, over the {} MB limit ({lim_how}), and ffmpeg isn't installed to split it", lim.v), "ask the person to install ffmpeg (`brew install ffmpeg`), then call `can` with this path again; or ask for a shorter clip");
            }
            let alt = if parts > video::MANY_PARTS { format!(" That is {parts} lane runs: when fine detail doesn't matter, shrink it instead (one run): `{shrink}`, then call `can` again with the smaller file.") } else { format!(" Cheaper when fine detail doesn't matter: shrink it to one file under the limit with `{shrink}`, then call `can` again with that file.") };
            format!(
                "{path} is {mb:.1} MB ({dur}), over the {} MB limit ({lim_how}): split it into about {parts} parts of about {part_s} s (keyframe cuts, no re-encoding; the original is not touched). 1. Run `mkdir -p {} && {}`. 2. Call `video_parts` with `list` {} and your `question`: it gives each part's run command and offset (and the re-encode command for a part still over the limit). 3. Run the parts, at most {} at once. 4. Call `video_parts` again with `answers: true`: it joins the answers with timestamps shifted to the original. 5. `rm -r {}`.{alt}",
                lim.v,
                video::q(&scratch),
                video::split_command(path, &scratch, part_s),
                video::q(&format!("{scratch}/parts.csv")),
                i.cap(),
                video::q(&scratch),
            )
        }
        Plan::Shrink { why } => {
            if !i.ffmpeg {
                return no(format!("{path} is {mb:.1} MB, over the {} MB limit ({lim_how}), and ffmpeg isn't installed to shrink it", lim.v), "ask the person to install ffmpeg (`brew install ffmpeg`), then call `can` with this path again");
            }
            format!("{path} is {mb:.1} MB ({dur}), over the {} MB limit ({lim_how}), and splitting won't do ({why}): shrink it first with `{shrink}`, then call `can` with `video` and the new file's path", lim.v)
        }
    };
    Verdict { ok: true, reason: format!("{reason}{second}"), instead: String::new() }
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
        Lane::Video => {
            let instead = if i.ffmpeg {
                "extract frames with ffmpeg (for example `ffmpeg -i <video> -vf fps=1 <scratch>/frame-%03d.png`) and read them as images, or have a Codex lane with image input answer from them (`route` with `image-input`)"
            } else {
                "ask the person for screenshots of the moments that matter"
            };
            let v = cli_ok(i, LaneCli::Antigravity, instead);
            if !v.ok {
                return v;
            }
            let Some(cmd) = super::video_command(&i.ladder) else {
                return no("Antigravity lanes are off for this chat (Settings > Ladder) or it has no Gemini model for them; Claude and GPT models can't watch video", instead);
            };
            let unknown = if v.reason.contains("usage unknown") { "; usage unknown: on its first limit or quota error stop (don't retry)" } else { "" };
            let lim = i.caps.video_limit_mb();
            let second = match video_second_look(i) {
                Some(g) => format!(". GPT's second look: Codex `{g}` answers the same question from frames ffmpeg extracts (`can` with `path` and `question` gives its command); combine: timestamps from Gemini, GPT's frames as a cross-check"),
                None if !i.ffmpeg => ". ffmpeg isn't installed: Gemini alone, no second look from frames".into(),
                None => String::new(),
            };
            Verdict { ok: true, reason: format!("Antigravity can watch a video file{unknown}. Run {cmd}. Copy the video inside <dir> first (the project or a scratch folder inside it) and name its path; read-only, no --mode. Its reader refuses files over {} MB ({}): call `can` with `video` and the file's `path` for the exact plan (watch, split or shrink){second}", lim.v, if lim.src == Source::Probed { "probed" } else { "default, not tested" }), instead: String::new() }
        }
        Lane::Provider(p) => {
            let instead = if p == i.provider { "do the piece yourself or on a cheaper tier" } else { "use another lane `budget`'s `route` lists, or do it yourself" };
            provider_ok(i, p, instead)
        }
        Lane::Retired(old, new) => no(format!("{old} lanes were replaced by {} in this coool", new.name()), format!("call `can` with `{}` and use its lane if `budget` lists it, or another lane `budget`'s `route` lists", new.word())),
        Lane::Need(n) => {
            let r = route_for(i, None, &[n]);
            let names: Vec<String> = r["use"].as_array().into_iter().flatten().map(|x| format!("{} `{}`{}", x["provider"].as_str().unwrap_or(""), x["model"].as_str().unwrap_or(""), if x["untested"].as_array().is_some_and(|a| !a.is_empty()) { " (default, not tested)" } else { "" })).collect();
            if names.is_empty() {
                let why: Vec<String> = ["cannot", "left_out"].iter().flat_map(|k| r[*k].as_array().cloned().unwrap_or_default()).filter_map(|x| x.as_str().map(String::from)).collect();
                return no(format!("no lane of this chat has {}{}", n.word(), if why.is_empty() { String::new() } else { format!(": {}", why.join("; ")) }), alternative(n));
            }
            Verdict { ok: true, reason: format!("{} can: {}. `route` with the role and needs ranks them by room", n.word(), names.join(", ")), instead: String::new() }
        }
        Lane::ComputerUse => match computer_use_lane(i) {
            Ok(m) => Verdict { ok: true, reason: format!("Codex `{m}` (its computer-use model) can drive this chat's sandbox Mac, Browser panel and iPhone simulator, never the person's own screen: {}", spawn_form(&m)), instead: String::new() },
            Err(e) => no(e, computer_use_instead(i)),
        },
        Lane::Research => match research_lane(i) {
            Ok(m) => Verdict { ok: true, reason: format!("Gemini `{m}` can search the web through a read-only Antigravity lane: {}", research_form(i, &m)), instead: String::new() },
            Err(e) => no(e, RESEARCH_INSTEAD),
        },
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
        (Provider::OpenCode | Provider::Antigravity, "plan") => 0,
        // coool's ACP policy answers edits inside the project and refuses the agent's own shell: never level 3.
        (Provider::OpenCode, "build") | (Provider::Antigravity, "accept-edits") => 2,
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
        // The ACP chats' modes (`chat::acp::Flavor::modes`); never Antigravity's `auto`.
        (Provider::OpenCode, 0) => "plan",
        (Provider::OpenCode, _) => "build",
        (Provider::Antigravity, 0) => "plan",
        (Provider::Antigravity, 1) => "default",
        (Provider::Antigravity, _) => "accept-edits",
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
        // No rank by name: nothing can be shown to be within it.
        Provider::OpenCode | Provider::Antigravity => return false,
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
        Cli { installed: true, version: Some("0.171.0".into()), logged_in: Some(true), ..Default::default() }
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
            antigravity: Cli::default(),
            usage_claude: Some(usage(Provider::Claude, "Max 5x", 27.0)),
            usage_codex: Some(usage(Provider::Codex, "Plus", 4.0)),
            usage_antigravity: Vec::new(),
            opencode_spend: None,
            usage_opencode: Vec::new(),
            opencode_usage_error: None,
            image: ImageCap { version: Some("0.171.0".into()), available: Some(true) },
            ffmpeg: false,
            pilot_key: false,
            load: Load { load1: 3.0, cores: 12, thermal: "nominal".into(), ..Default::default() },
            running: 0,
            reserve: DEFAULT_RESERVE,
            caps: Default::default(),
            unavailable: Vec::new(),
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
        assert_eq!(r["accounts"]["antigravity"]["usage"], "unknown");
        assert!(r["accounts"].get("gemini").is_none(), "no Gemini CLI account any more");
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
        assert_eq!(Lane::parse("antigravity"), Some(Lane::Helper(LaneCli::Antigravity)));
        assert_eq!(Lane::parse("agy"), Some(Lane::Helper(LaneCli::Antigravity)));
        // An older chat's policy may still ask for Gemini CLI: no, and it names Antigravity.
        let v = preflight(&i, Lane::parse("gemini").unwrap());
        assert!(!v.ok && v.reason.contains("replaced by Antigravity") && v.instead.contains("`antigravity`"), "{v:?}");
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
        d.ladder.helper = Some(HelperOf { parent: 0, depth: 2, devices: None, write: false });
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

    /// A Claude lead with Codex, OpenCode and Antigravity lanes, every CLI ready.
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
            crate::ladder::ExtraLanes { cli: LaneCli::Antigravity, tiers: vec![Tier { role: Role::Peer, model: "gemini-4-neon-xhigh".into(), label: String::new() }, Tier { role: Role::Bulk, model: "gemini-4-hydrogen-medium".into(), label: String::new() }] },
        ];
        i.ladder.wall = "'/Applications/coool.app/Contents/MacOS/coool' --coool-lane-wall".into();
        i.opencode = Cli { plan: Some("OpenCode Go".into()), ..ok_cli() };
        i.antigravity = ok_cli();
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
        // Never Antigravity: Gemini is for video and research only.
        assert_eq!(order(&r, "peer"), ["codex", "opencode"]);
        assert_eq!(order(&r, "bulk"), ["codex", "opencode", "claude"]);
        // Claude burns faster than its time: mid goes by room too, to Codex's strongest; OpenCode (usage unknown) and
        // Antigravity (no file search) never take it.
        assert_eq!(order(&r, "mid"), ["codex", "claude"]);
        assert_eq!(r["mid"]["use"][0]["model"], "gpt-6.2-astra");
        assert!(r["mid"]["why"].as_str().unwrap().contains("Claude's window isn't clearly ahead of its time"), "{}", r["mid"]["why"]);
        assert!(r["exec"]["why"].as_str().unwrap().contains("OpenCode: usage unknown"), "{}", r["exec"]["why"]);
        assert_eq!(r["exec"]["use"][0]["model"], "gpt-6.2-sol");
        assert_eq!(r["small"]["use"][0]["role"], "exec", "exec lanes carry small work too");
        // The launch line names the same first picks.
        assert_eq!(first_choices(&i), "exec and small to Codex `gpt-6.2-sol`; peer and mid to Codex `gpt-6.2-astra`; bulk to Codex `gpt-6-luna`");
        // Claude clearly ahead of its time (10% used with 80% gone): it keeps mid.
        let mut a = spread();
        a.usage_codex = i.usage_codex.clone();
        a.usage_claude = Some(PlanUsage { windows: vec![win_len("5-hour", 10.0, 60, 300)], ..usage(Provider::Claude, "Max 5x", 0.0) });
        let r = route(&a);
        assert_eq!(order(&r, "mid"), ["claude", "codex"]);
        assert!(r["mid"]["why"].as_str().unwrap().contains("Claude keeps multi-file work while its window is clearly ahead of its time"));
        assert!(first_choices(&a).ends_with("mid stays on Claude `sonnet`"), "{}", first_choices(&a));
        // Codex inside the reserve and Antigravity not signed in: left out, and said why.
        i.usage_codex = Some(usage(Provider::Codex, "Plus", 95.0));
        i.antigravity.logged_in = Some(false);
        let r = route(&i);
        assert_eq!(order(&r, "peer"), ["opencode"]);
        let why = r["peer"]["why"].as_str().unwrap();
        assert!(why.contains("left out: Codex usage too low") && !why.contains("Antigravity"), "{why}");
        // The lead tight: mid isn't pinned.
        i.usage_claude = Some(usage(Provider::Claude, "Max 5x", 85.0));
        let r = route(&i);
        assert!(!r["mid"]["why"].as_str().unwrap().contains("Claude keeps"));
        // OpenCode with known room takes mid ahead of a Claude that is only on pace, and `route` names the chat form.
        let mut o = spread();
        o.usage_opencode = vec![win_len("5-hour", 5.0, 60, 300)];
        o.usage_claude = Some(PlanUsage { windows: vec![win_len("5-hour", 50.0, 120, 300)], ..usage(Provider::Claude, "Max 5x", 0.0) });
        o.usage_codex = Some(usage(Provider::Codex, "Plus", 95.0));
        let r = route_for(&o, Some("mid"), &[]);
        assert_eq!(provs(&r).first().map(String::as_str), Some("opencode"), "{r}");
        assert_eq!(r["use"][0]["model"], "opencode-go/kimi-k2.6");
        assert!(r["why"].as_str().unwrap().contains("OpenCode chat helper"), "{r}");
        assert!(!provs(&r).contains(&"antigravity".to_string()));
        // An unknown own window (score 0) never beats a lane whose room is known, even one on pace below 0.
        let mut k = spread();
        k.usage_claude = None;
        k.usage_codex = Some(PlanUsage { windows: vec![win_len("5-hour", 50.0, 120, 300)], ..usage(Provider::Codex, "Plus", 0.0) });
        assert_eq!(order(&route(&k), "mid"), ["codex", "claude"]);
        assert_eq!(provs(&route_for(&k, Some("mid"), &[])).first().map(String::as_str), Some("codex"));
    }

    #[test]
    fn can_answers_for_opencode_and_antigravity() {
        let mut i = spread();
        let v = preflight(&i, Lane::Helper(LaneCli::Opencode));
        assert!(v.ok && v.reason.contains("usage unknown") && v.reason.contains("don't retry"), "{v:?}");
        assert!(preflight(&i, Lane::Helper(LaneCli::Antigravity)).ok);
        i.antigravity.installed = false;
        let v = preflight(&i, Lane::Helper(LaneCli::Antigravity));
        assert!(!v.ok && v.reason.contains("Antigravity isn't installed: install Antigravity (curl -fsSL https://antigravity.google/cli/install.sh | bash), then click Sign in to Antigravity for coool"), "{v:?}");
        i.opencode.logged_in = Some(false);
        let v = preflight(&i, Lane::Helper(LaneCli::Opencode));
        assert!(!v.ok && v.instead.contains("opencode auth login"), "{v:?}");
        // No wall: no OpenCode lane.
        let mut w = spread();
        w.ladder.wall.clear();
        assert!(preflight(&w, Lane::Helper(LaneCli::Opencode)).reason.contains("wall"));
        assert!(preflight(&w, Lane::Helper(LaneCli::Antigravity)).reason.contains("wall"), "Antigravity runs only in the wall too");
        // Off for this chat.
        let mut off = spread();
        off.ladder.extra.clear();
        assert!(preflight(&off, Lane::Helper(LaneCli::Antigravity)).reason.contains("off for this chat"));
        // The report names all four accounts.
        let r = report(&spread());
        assert_eq!(r["accounts"]["opencode"]["plan"], "OpenCode Go");
        assert_eq!(r["models"].as_array().unwrap().iter().filter(|m| m["provider"] == "opencode").count(), 3);
        assert_eq!(r["accounts"]["opencode"]["local_activity"], Value::Null);
        // OpenCode's local spend is information in its account; routing still counts its usage as unknown.
        let mut s = spread();
        s.opencode_spend = Some(LocalSpend { days: 30, cost_usd: 1.2, sessions: 4, messages: 40, input_tokens: 9000, output_tokens: 2000 });
        let r = report(&s);
        assert_eq!(r["accounts"]["opencode"]["local_activity"], "$1.20 used through this Mac in the last 30 days (4 sessions)");
        assert_eq!(r["accounts"]["opencode"]["usage"], "unknown");
        // Antigravity's limits, when `agy usage` gave a shape coool recognises, count like any other window.
        let mut a = spread();
        a.usage_antigravity = vec![win("Gemini 4 Neon", 96.0, 3_600_000)];
        assert!(preflight(&a, Lane::Helper(LaneCli::Antigravity)).reason.contains("usage too low"));
    }

    #[test]
    fn opencode_go_limits_count_like_the_others() {
        // opencode.ai's answer, read by the same parser the app uses.
        let now = crate::util::parse_rfc3339_ms("2026-11-21T14:00:00Z").unwrap();
        let answer = r#"{"usage":{"rolling":{"status":"ok","percent":10,"resetsAt":"2026-11-21T15:00:00.000Z"},"weekly":{"status":"ok","percent":20,"resetsAt":"2026-11-23T00:00:00.000Z"},"monthly":{"status":"ok","percent":30,"resetsAt":"2026-12-01T00:00:00.000Z"}}}"#;
        let mut i = spread();
        i.now_ms = now;
        i.usage_opencode = crate::opencode_go::parse_usage(answer, now).unwrap();
        let r = report(&i);
        let o = &r["accounts"]["opencode"];
        assert_eq!(o["usage"], Value::Null, "a reading: no longer unknown");
        assert_eq!(o["windows"].as_array().unwrap().iter().map(|w| w["window"].as_str().unwrap()).collect::<Vec<_>>(), ["5-hour", "Weekly", "Monthly"]);
        assert_eq!(o["windows"][0]["used_percent"], 10.0);
        assert_eq!(o["windows"][0]["resets"], "in 1 h 0 min");
        let room = room(&i, LaneCli::Opencode);
        assert!(room.ok && room.known, "{room:?}");
        assert!(!r["exec"]["why"].as_str().unwrap_or("").contains("OpenCode: usage unknown"));
        let v = preflight(&i, Lane::Helper(LaneCli::Opencode));
        assert!(v.ok && v.reason == "OpenCode is ready", "{v:?}");
        // A spent window (rate-limited): no, with when it resets.
        let spent = answer.replace(r#""status":"ok","percent":20"#, r#""status":"rate-limited","percent":100"#);
        i.usage_opencode = crate::opencode_go::parse_usage(&spent, now).unwrap();
        let v = preflight(&i, Lane::Helper(LaneCli::Opencode));
        assert!(!v.ok && v.reason.contains("OpenCode usage too low: Weekly is at 100% used") && v.reason.contains("it resets in 34 h 0 min"), "{v:?}");
        assert!(v.instead.contains("wait for the reset (in 34 h 0 min)"), "{v:?}");
        let r = route(&i);
        assert!(!order(&r, "exec").contains(&"opencode".to_string()) && r["exec"]["why"].as_str().unwrap().contains("left out: OpenCode usage too low"), "{r}");
        // A reading that failed: usage unknown as before, and the reason (never a key) in its account.
        i.usage_opencode.clear();
        i.opencode_usage_error = Some(crate::opencode_go::Failure::Refused.line());
        let r = report(&i);
        assert_eq!(r["accounts"]["opencode"]["usage"], "unknown");
        assert!(r["accounts"]["opencode"]["usage_error"].as_str().unwrap().contains("refused the OpenCode Go key"));
        assert!(preflight(&i, Lane::Helper(LaneCli::Opencode)).reason.contains("usage unknown"));
    }

    #[test]
    fn can_video_yes_names_the_lane_and_no_names_the_alternative() {
        assert_eq!(Lane::parse("video"), Some(Lane::Video));
        assert_eq!(Lane::parse("Video_Understanding"), Some(Lane::Video));
        // Antigravity installed, signed in, room, the wall: yes, with the exact form.
        let mut i = spread();
        i.usage_antigravity = vec![win("Weekly", 20.0, 3_600_000 * 72)];
        let v = preflight(&i, Lane::Video);
        println!("CAN_VIDEO yes {}", serde_json::to_string(&v).unwrap());
        assert!(v.ok, "{v:?}");
        assert!(v.reason.starts_with("Antigravity can watch a video file. Run `'/Applications/coool.app/Contents/MacOS/coool' --coool-lane-wall read-only \"<dir>\" -- agy -p \"Watch the video file <its path inside dir>. <question> Give timestamps.\" --model gemini-4-neon-xhigh --output-format text --print-timeout 240s < /dev/null`."), "{}", v.reason);
        assert!(v.reason.contains("Copy the video inside <dir> first"));
        // Usage unknown: still yes, with the rule.
        let u = preflight(&spread(), Lane::Video);
        assert!(u.ok && u.reason.contains("usage unknown"), "{u:?}");
        let r = report(&i);
        assert_eq!(r["video_understanding"]["available"], true);
        assert_eq!(r["video_understanding"]["lane"], "antigravity gemini-4-neon-xhigh");
        // Each no, with the alternative: frames through ffmpeg only when it is there, else screenshots.
        let mut a = spread();
        a.antigravity.installed = false;
        let v = preflight(&a, Lane::Video);
        println!("CAN_VIDEO no-ffmpeg {}", serde_json::to_string(&v).unwrap());
        assert!(!v.ok && v.reason.contains("Antigravity isn't installed") && v.instead == "ask the person for screenshots of the moments that matter", "{v:?}");
        a.ffmpeg = true;
        let v = preflight(&a, Lane::Video);
        println!("CAN_VIDEO no-ffmpeg-present {}", serde_json::to_string(&v).unwrap());
        assert!(v.instead.starts_with("extract frames with ffmpeg") && v.instead.contains("read them as images"), "{v:?}");
        let mut s = spread();
        s.antigravity.logged_in = Some(false);
        let v = preflight(&s, Lane::Video);
        assert!(!v.ok && v.reason.contains("not signed in for coool") && v.instead.contains("Sign in to Antigravity for coool") && !v.instead.contains("run `agy login`") && v.instead.contains("screenshots"), "{v:?}");
        // Given coool's sign-in, agy said it isn't signed in: said plainly as expired, with the button (APP_SPEC "Ladder 3.15").
        s.antigravity.expired = true;
        let v = preflight(&s, Lane::Video);
        assert!(!v.ok && v.reason.starts_with("coool's Antigravity sign-in has expired: sign in again") && v.instead.contains("Sign in to Antigravity for coool"), "{v:?}");
        assert!(serde_json::to_string(&s.antigravity).unwrap().contains("\"expired\":true") && !serde_json::to_string(&spread().antigravity).unwrap().contains("expired"));
        let mut w = spread();
        w.ladder.wall.clear();
        let v = preflight(&w, Lane::Video);
        println!("CAN_VIDEO no-wall {}", serde_json::to_string(&v).unwrap());
        assert!(!v.ok && v.reason.contains("wall"), "{v:?}");
        assert_eq!(report(&w)["video_understanding"]["available"], false);
        assert_eq!(report(&w)["video_understanding"]["lane"], Value::Null);
        let mut t = spread();
        t.usage_antigravity = vec![win("Weekly", 95.0, 3_600_000)];
        let v = preflight(&t, Lane::Video);
        assert!(!v.ok && v.reason.contains("usage too low") && v.instead.contains("wait for the reset"), "{v:?}");
        let mut off = spread();
        off.ladder.extra.retain(|e| e.cli != LaneCli::Antigravity);
        let v = preflight(&off, Lane::Video);
        println!("CAN_VIDEO no-off {}", serde_json::to_string(&v).unwrap());
        assert!(!v.ok && v.reason.contains("off for this chat") && v.reason.contains("can't watch video"), "{v:?}");
    }

    #[test]
    fn opencode_stats_are_read_from_its_own_output() {
        // What `opencode stats --days 30` printed on this Mac (OpenCode 1.17.18), with no use yet.
        let none = "\u{250c}\u{2500}\u{2500}\u{2510}\n\u{2502}                       OVERVIEW                         \u{2502}\n\u{251c}\u{2500}\u{2524}\n\u{2502}Sessions                                              0 \u{2502}\n\u{2502}Messages                                              0 \u{2502}\n\u{2502}Days                                                 30 \u{2502}\n\u{2514}\u{2500}\u{2518}\n\n\u{2502}                    COST & TOKENS                       \u{2502}\n\u{2502}Total Cost                                        $0.00 \u{2502}\n\u{2502}Avg Cost/Day                                      $0.00 \u{2502}\n\u{2502}Input                                                 0 \u{2502}\n\u{2502}Output                                                0 \u{2502}\n";
        let s = parse_opencode_stats(none, 30).unwrap();
        assert_eq!((s.sessions, s.cost_usd), (0, 0.0));
        assert_eq!(s.line(), "no OpenCode use through this Mac in the last 30 days");
        let used = "\u{1b}[0m\u{2502}Sessions        12 \u{2502}\n\u{2502}Messages     1,204 \u{2502}\n\u{2502}Total Cost   $3.47 \u{2502}\n\u{2502}Input         1.2M \u{2502}\n\u{2502}Output       85.4K \u{2502}\n";
        let s = parse_opencode_stats(used, 30).unwrap();
        assert_eq!((s.sessions, s.messages, s.input_tokens, s.output_tokens), (12, 1204, 1_200_000, 85_400));
        assert_eq!(s.line(), "$3.47 used through this Mac in the last 30 days (12 sessions)");
        assert_eq!(parse_opencode_stats("Error: something else", 30), None);
    }

    #[test]
    fn agy_usage_real_shape() {
        let out = r#"{"status":"SUCCESS","command":{"name":"usage","data":{"groups":[{"name":"Gemini Models","buckets":[{"id":"gemini-weekly","name":"Weekly Limit Remaining","window":"weekly","remaining_fraction":0.75,"reset_time":"2026-12-17T16:42:13Z"},{"id":"gemini-5h","name":"Five Hour Limit Remaining","window":"5h","remaining_fraction":1,"reset_time":"2026-12-10T21:42:13Z"}]},{"name":"Claude and GPT models","buckets":[{"id":"3p-weekly","window":"weekly","remaining_fraction":0}]}]}}}"#;
        let w = parse_agy_usage(out, 5).unwrap();
        assert_eq!(w.len(), 2);
        assert_eq!((w[0].label.as_str(), w[0].used_percent, w[0].window_minutes), ("Weekly", Some(25.0), Some(10080)));
        assert_eq!((w[1].label.as_str(), w[1].used_percent, w[1].window_minutes), ("5-hour", Some(0.0), Some(300)));
        assert!(w[0].resets_ms.is_some());
    }

    #[test]
    fn agy_usage_is_read_only_when_its_shape_is_recognised() {
        let w = parse_agy_usage(r#"{"quotas":[{"model":"Gemini 4 Neon","remainingFraction":0.25,"resetTime":"2026-12-10T18:00:00Z"},{"name":"Weekly","used_percent":40}]}"#, 5).unwrap();
        assert_eq!(w.len(), 2);
        assert_eq!((w[0].label.as_str(), w[0].used_percent), ("Gemini 4 Neon", Some(75.0)));
        assert_eq!(w[0].resets_ms, crate::util::parse_rfc3339_ms("2026-12-10T18:00:00Z"));
        assert_eq!(w[1].used_percent, Some(40.0));
        for unknown in ["", "not json", "{}", r#"{"plan":"AI Pro","credits":12}"#, r#"[{"name":"x"}]"#, r#"[{"name":"x","used_percent":250}]"#] {
            assert_eq!(parse_agy_usage(unknown, 0), None, "{unknown}");
        }
    }

    /// `spread()` with profiles: Claude's lane probed without a shell, Antigravity's probed with no shell or listing
    /// and a 100 MB video reader, Codex's model list read.
    fn with_caps() -> Inputs {
        use crate::ladder::caps::{Book, Listed, Offered, Probe, ProbeResult, ProbeRun};
        let mut i = spread();
        let r = |p: Probe, ok: bool| ProbeResult { probe: p, ok: Some(ok), reply: String::new(), note: "real".into(), limit_mb: (p == Probe::VideoLimit).then_some(100), secs: 1.0 };
        let probes = vec![
            ProbeRun { cli: LaneCli::Claude, version: Some("0.171.0".into()), model: "haiku".into(), ran_ms: 1, error: None, results: vec![r(Probe::Image, true), r(Probe::Shell, false), r(Probe::ListFiles, true)] },
            ProbeRun { cli: LaneCli::Antigravity, version: Some("0.171.0".into()), model: "gemini-4-hydrogen-medium".into(), ran_ms: 1, error: None, results: vec![r(Probe::Shell, false), r(Probe::ListFiles, false), r(Probe::Video, true), r(Probe::VideoLimit, true)] },
            ProbeRun { cli: LaneCli::Codex, version: Some("0.171.0".into()), model: "gpt-6-luna".into(), ran_ms: 1, error: None, results: vec![r(Probe::Shell, true), r(Probe::Image, true)] },
        ];
        let codex = Listed { image: Some(true), video: Some(false), audio: Some(false), pdf: Some(false), context: Some(272_000), ..Default::default() };
        let mut offered: Vec<Offered> = ["opus", "sonnet", "haiku"].iter().map(|m| Offered { cli: LaneCli::Claude, model: m.to_string(), label: String::new(), listed: None }).collect();
        offered.extend(["gpt-6.2-astra", "gpt-6.2-sol", "gpt-6-luna"].iter().map(|m| Offered { cli: LaneCli::Codex, model: m.to_string(), label: String::new(), listed: Some(codex.clone()) }));
        offered.extend(["gemini-4-neon-xhigh", "gemini-4-hydrogen-medium"].iter().map(|m| Offered { cli: LaneCli::Antigravity, model: m.to_string(), label: String::new(), listed: None }));
        offered.push(Offered { cli: LaneCli::Opencode, model: "opencode-go/kimi-k2.6".into(), label: String::new(), listed: Some(Listed { image: Some(true), video: Some(true), ..Default::default() }) });
        offered.push(Offered { cli: LaneCli::Opencode, model: "opencode-go/deepseek-v4-pro".into(), label: String::new(), listed: Some(Listed { image: Some(false), video: Some(false), ..Default::default() }) });
        let versions = LaneCli::ALL.iter().map(|c| (*c, "0.171.0".to_string())).collect();
        i.caps = Book::build(&offered, &probes, &versions, Some(true), &Default::default());
        i
    }

    fn provs(r: &Value) -> Vec<String> {
        r["use"].as_array().unwrap().iter().map(|x| x["provider"].as_str().unwrap().to_string()).collect()
    }

    #[test]
    fn route_with_needs_never_puts_a_lane_that_cannot_first() {
        let mut i = with_caps();
        i.usage_codex = Some(PlanUsage { windows: vec![win_len("5-hour", 30.0, 60, 300)], ..usage(Provider::Codex, "Plus", 0.0) });
        // A piece that must run tests: Antigravity (probed: no shell) is out; the Claude lead's own Haiku runs as its
        // sub-agent, with the chat's own tools, so it can.
        let r = route_for(&i, Some("exec"), &[Need::Shell]);
        println!("ROUTE_NEEDS exec+shell {}", serde_json::to_string_pretty(&r).unwrap());
        assert_eq!(provs(&r).first().map(String::as_str), Some("codex"), "{r}");
        let all: Vec<String> = provs(&r);
        assert!(!all.contains(&"antigravity".to_string()) && all.contains(&"claude".to_string()), "{r}");
        assert_eq!(r["use"][0]["untested"].as_array().unwrap().len(), 0, "codex's shell was probed");
        // From a Codex lead, Claude is a `claude -p` lane, probed without a shell: never listed.
        let mut x = with_caps();
        x.provider = Provider::Codex;
        x.model = "gpt-6.2-sol".into();
        x.ladder.tiers = vec![Tier { role: Role::Small, model: "gpt-6-luna".into(), label: String::new() }];
        x.ladder.cross = vec![Tier { role: Role::Small, model: "haiku".into(), label: String::new() }];
        let r = route_for(&x, Some("small"), &[Need::Shell]);
        assert!(!provs(&r).contains(&"claude".to_string()) && provs(&r).contains(&"codex".to_string()), "{r}");
        assert!(r["cannot"].as_array().unwrap().iter().any(|x| x.as_str().unwrap().starts_with("claude `haiku`: no shell (probed)")), "{r}");
        // A UI screenshot check: image input. OpenCode's peer (kimi, listed with images) can; deepseek can't.
        let r = route_for(&i, None, &[Need::ImageInput]);
        let models: Vec<&str> = r["use"].as_array().unwrap().iter().map(|x| x["model"].as_str().unwrap()).collect();
        assert!(models.contains(&"opencode-go/kimi-k2.6") && !models.contains(&"opencode-go/deepseek-v4-pro"), "{r}");
        // Tested lanes before untested ones: the probed/listed ones lead, the default-only Gemini image input comes later.
        let first_untested = r["use"].as_array().unwrap().iter().position(|x| !x["untested"].as_array().unwrap().is_empty());
        let last_tested = r["use"].as_array().unwrap().iter().rposition(|x| x["untested"].as_array().unwrap().is_empty());
        assert!(first_untested.is_none_or(|f| last_tested.is_none_or(|l| l < f)), "{r}");
        // Video: only Antigravity (probed) and the OpenCode model its list says takes video.
        let r = route_for(&i, None, &[Need::VideoInput]);
        println!("ROUTE_NEEDS any+video {}", serde_json::to_string(&r).unwrap());
        assert!(provs(&r).iter().all(|p| p == "antigravity" || p == "opencode") && provs(&r).contains(&"antigravity".to_string()), "{r}");
        assert_eq!(r["use"][0]["untested"].as_array().unwrap().len(), 0, "{r}");
        // Nothing can: said so, with the alternative.
        let r = route_for(&i, Some("bulk"), &[Need::VideoInput, Need::Shell]);
        assert!(r["use"].as_array().unwrap().is_empty() && r["instead"].as_str().unwrap().contains("extract frames"), "{r}");
        assert!(route_for(&i, Some("boss"), &[]).get("error").is_some());
        // No needs: the same lanes as the plain route for that role.
        let plain = route(&i);
        assert_eq!(provs(&route_for(&i, Some("exec"), &[])), order(&plain, "exec"));
    }

    #[test]
    fn can_answers_for_a_capability_and_budget_carries_compact_profiles() {
        let i = with_caps();
        assert_eq!(Lane::parse("shell"), Some(Lane::Need(Need::Shell)));
        assert_eq!(Lane::parse("tests"), Some(Lane::Need(Need::Shell)));
        let v = preflight(&i, Lane::Need(Need::Shell));
        assert!(v.ok && v.reason.starts_with("shell can: codex `gpt-6.2-astra`") && v.reason.contains("claude `haiku`,"), "{v:?}");
        // Audio isn't video: Gemini doesn't take it (video and research only).
        let v = preflight(&i, Lane::Need(Need::AudioInput));
        assert!(!v.reason.contains("antigravity"), "{v:?}");
        let v = preflight(&i, Lane::Need(Need::VideoInput));
        assert!(v.ok && v.reason.contains("antigravity"), "{v:?}");
        let mut none = with_caps();
        none.ladder.extra.clear();
        let v = preflight(&none, Lane::Need(Need::VideoInput));
        assert!(!v.ok && v.instead.contains("extract frames"), "{v:?}");
        let r = report(&i);
        let m = r["models"].as_array().unwrap();
        let luna = m.iter().find(|x| x["model"] == "gpt-6-luna").unwrap();
        assert_eq!(luna["caps"], "in image; out image; lane shell files? edit?; ctx 272k; fast?; best bulk-mechanical image-generation?");
        let agy = m.iter().find(|x| x["model"] == "gemini-4-hydrogen-medium").unwrap();
        assert!(agy["caps"].as_str().unwrap().contains(" video audio? pdf? video≤100MB;") && agy["caps"].as_str().unwrap().contains("names-files-only"), "{}", agy["caps"]);
        assert!(r["caps_key"].as_str().unwrap().contains("`?`: a default, not tested"));
        let s = serde_json::to_string(&r["models"]).unwrap();
        println!("BUDGET_MODELS {} chars, ~{} tokens", s.len(), s.len() / 4);
        // The video verdict names the probed limit.
        assert!(preflight(&i, Lane::Video).reason.contains("refuses files over 100 MB (probed)"));
    }

    #[test]
    fn can_video_with_a_path_watches_splits_or_shrinks() {
        use crate::ladder::video::Meta;
        let mut i = with_caps();
        i.ffmpeg = true;
        let mb = 1_000_000;
        let small = video_plan(&i, "/p/clip.mp4", Some(&Meta { bytes: 20 * mb, duration_s: Some(30.0), bitrate_bps: None }), None);
        assert!(small.ok && small.reason.contains("under the 100 MB limit (probed): watch it as is"), "{small:?}");
        let big = video_plan(&i, "/p/talk.mp4", Some(&Meta { bytes: 157 * mb, duration_s: Some(210.0), bitrate_bps: Some(6_000_000) }), None);
        println!("CAN_VIDEO split {}", big.reason);
        assert!(big.ok && big.reason.contains("split it into about 3 parts of about 100 s"), "{big:?}");
        assert!(big.reason.contains("-c copy -f segment -segment_time 100") && big.reason.contains("'/p/coool-video-talk/parts.csv'") && big.reason.contains("`video_parts`") && big.reason.contains("rm -r '/p/coool-video-talk'"));
        assert!(big.reason.contains("shrink it to one file under the limit"));
        let hot = video_plan(&i, "/p/raw.mov", Some(&Meta { bytes: 2_000 * mb, duration_s: Some(60.0), bitrate_bps: None }), None);
        assert!(hot.ok && hot.reason.contains("shrink it first"), "{hot:?}");
        let mut nof = with_caps();
        nof.ffmpeg = false;
        let v = video_plan(&nof, "/p/talk.mp4", Some(&Meta { bytes: 157 * mb, duration_s: Some(210.0), bitrate_bps: None }), None);
        assert!(!v.ok && v.instead.contains("brew install ffmpeg"), "{v:?}");
        let v = video_plan(&i, "/p/x.bin", None, None);
        assert!(v.ok && v.reason.starts_with("couldn't measure"), "{v:?}");
        // No Antigravity: the plain no.
        let mut off = with_caps();
        off.ladder.extra.clear();
        assert!(!video_plan(&off, "/p/talk.mp4", None, None).ok);
    }

    fn known(i: &mut Inputs) {
        i.usage_codex = Some(PlanUsage { windows: vec![win_len("5-hour", 20.0, 60, 300)], ..usage(Provider::Codex, "Plus", 0.0) });
        i.usage_opencode = vec![win_len("5-hour", 10.0, 120, 300)];
        i.usage_antigravity = vec![win_len("Weekly", 10.0, 3 * 24 * 60, 7 * 24 * 60)];
    }
    fn models_of(r: &Value) -> Vec<String> {
        r["use"].as_array().unwrap().iter().map(|x| x["model"].as_str().unwrap().to_string()).collect()
    }

    #[test]
    fn a_review_fans_out_to_several_families_and_never_to_the_lead() {
        let mut i = spread();
        known(&mut i);
        i.ladder.max_parallel = 6;
        let r = route_for(&i, Some("review"), &[]);
        println!("ROUTE_REVIEW {}", serde_json::to_string_pretty(&r).unwrap());
        // GPT's strongest, then the OpenCode families; never Gemini; Claude (the lead) is no reviewer of its own work.
        assert_eq!(models_of(&r), ["gpt-6.2-astra", "opencode-go/kimi-k2.6", "opencode-go/deepseek-v4-pro", "opencode-go/glm-5.2"], "{r}");
        assert!(!provs(&r).contains(&"antigravity".to_string()));
        assert!(!provs(&r).contains(&"claude".to_string()));
        let fams: Vec<&str> = r["use"].as_array().unwrap().iter().map(|x| x["family"].as_str().unwrap()).collect();
        assert_eq!(fams, ["GPT", "Kimi", "DeepSeek", "GLM"]);
        assert_eq!(r["read_only"], true);
        assert!(r["use"].as_array().unwrap().iter().all(|x| x["form"].as_str().unwrap().contains("read-only")), "{r}");
        assert!(r["merge"].as_str().unwrap().contains("treat each as a claim: verify it against the code or a test before acting"));
        // Security: the OpenCode models first, then GPT; never Gemini.
        let s = route_for(&i, Some("security"), &[]);
        assert_eq!(models_of(&s), ["opencode-go/kimi-k2.6", "opencode-go/deepseek-v4-pro", "opencode-go/glm-5.2", "gpt-6.2-astra"], "{s}");
        assert_eq!(s["role"], "security");
        assert!(s["look_for"].as_str().unwrap().contains("injection"));
        // Capped by the parallel cap: the rest are left out, said why.
        i.ladder.max_parallel = 3;
        let r = route_for(&i, Some("review"), &[]);
        assert_eq!(models_of(&r), ["gpt-6.2-astra", "opencode-go/kimi-k2.6", "opencode-go/deepseek-v4-pro"]);
        assert!(r["left_out"].as_array().unwrap().iter().any(|x| x.as_str().unwrap().contains("no free helper slot (0 running, cap now 3)")), "{r}");
        // Budget's route carries the set too.
        assert_eq!(order(&route(&i), "review"), ["codex", "opencode", "opencode"]);
        // Helpers already running take slots: 2 of 3 used leaves one reviewer.
        i.running = 2;
        let r = route_for(&i, Some("review"), &[]);
        assert_eq!(models_of(&r), ["gpt-6.2-astra"], "{r}");
        i.running = 3;
        let r = route_for(&i, Some("review"), &[]);
        assert!(models_of(&r).is_empty() && r["note"].as_str().unwrap().contains("no free helper slot"), "{r}");
        i.running = 0;
        // A model refused for its region this session is skipped: the next family takes its place.
        i.unavailable = vec![(LaneCli::Opencode, "opencode-go/deepseek-v4-pro".into())];
        let r = route_for(&i, Some("review"), &[]);
        assert_eq!(models_of(&r), ["gpt-6.2-astra", "opencode-go/kimi-k2.6", "opencode-go/glm-5.2"], "{r}");
        assert!(!order(&route(&i), "exec").is_empty() && route(&i)["exec"]["use"].as_array().unwrap().iter().all(|x| x["model"] != "opencode-go/deepseek-v4-pro"));
        assert!(region_refused("Error: This OpenCode Go model is hosted outside Europe and the United States. Turn on 'Allow models hosted in China'") && !region_refused("rate limited"));
        i.unavailable.clear();
        // An OpenCode-hosted Claude is the lead's own family: never a reviewer of a Claude lead's work.
        i.ladder.max_parallel = 6;
        i.ladder.extra[0].tiers[0].model = "opencode-go/claude-sonnet-5".into();
        let r = route_for(&i, Some("review"), &[]);
        assert!(!models_of(&r).contains(&"opencode-go/claude-sonnet-5".to_string()), "{r}");
        assert!(r["left_out"].as_array().unwrap().iter().any(|x| x.as_str().unwrap().contains("your own family (Claude)")), "{r}");
        // Claude reviewers (from a Codex lead) are truly read-only: plan mode, no edit tools.
        assert_eq!(read_only_form(LaneCli::Claude), "claude -p --permission-mode plan --disallowedTools Edit,Write,NotebookEdit");
    }

    #[test]
    fn a_review_skips_lanes_without_room_unknown_usage_or_a_no_from_can() {
        let mut i = spread();
        known(&mut i);
        // Codex inside the reserve, OpenCode's usage unknown, Antigravity signed out.
        i.usage_codex = Some(usage(Provider::Codex, "Plus", 95.0));
        i.usage_opencode.clear();
        i.antigravity.logged_in = Some(false);
        let r = route_for(&i, Some("review"), &[]);
        let left: Vec<&str> = r["left_out"].as_array().unwrap().iter().map(|x| x.as_str().unwrap()).collect();
        assert!(left.iter().any(|x| x.starts_with("codex `gpt-6.2-astra`: Codex usage too low")), "{left:?}");
        assert!(left.iter().any(|x| x.starts_with("opencode `opencode-go/kimi-k2.6`: usage unknown")), "{left:?}");
        assert!(!left.iter().any(|x| x.starts_with("antigravity")), "never a reviewer: {left:?}");
        // Nobody else can: the lead's own mid in a fresh context, said so.
        assert_eq!(models_of(&r), ["sonnet"]);
        assert!(r["note"].as_str().unwrap().contains("no other family has room"), "{r}");
        // ...but never for a need it lacks (video) or with its own usage unknown.
        let r = route_for(&i, Some("review"), &[Need::VideoInput]);
        assert!(models_of(&r).is_empty() && r["note"].as_str().unwrap().contains("review it yourself"), "{r}");
        let mut u = i.clone();
        u.usage_claude = None;
        assert!(models_of(&route_for(&u, Some("review"), &[])).is_empty());
        // Only one other family left: said so.
        let mut one = spread();
        known(&mut one);
        one.opencode.installed = false;
        one.ladder.extra.retain(|e| e.cli != LaneCli::Antigravity);
        let r = route_for(&one, Some("review"), &[]);
        assert_eq!(provs(&r), ["codex"]);
        assert!(r["note"].as_str().unwrap().contains("only one other family"), "{r}");
        // A need a lane lacks drops it (video: no reviewer here watches it).
        let r = route_for(&spread_known(), Some("review"), &[Need::VideoInput]);
        assert!(!provs(&r).contains(&"antigravity".to_string()) && r["left_out"].as_array().unwrap().iter().any(|x| x.as_str().unwrap().contains("no video-input")), "{r}");
        // A Codex lead: GPT is the lead's own family, so Claude's strongest reviews with the OpenCode families.
        let mut x = spread_known();
        x.provider = Provider::Codex;
        x.model = "gpt-6.2-sol".into();
        x.ladder.tiers = vec![Tier { role: Role::Mid, model: "gpt-6.1-terra".into(), label: String::new() }];
        x.ladder.cross = vec![Tier { role: Role::Mid, model: "sonnet".into(), label: String::new() }, Tier { role: Role::Small, model: "haiku".into(), label: String::new() }];
        x.usage_claude = Some(PlanUsage { windows: vec![win_len("5-hour", 10.0, 60, 300)], ..usage(Provider::Claude, "Max 5x", 0.0) });
        let r = route_for(&x, Some("review"), &[]);
        assert_eq!(models_of(&r)[0], "sonnet", "{r}");
        assert!(!provs(&r).contains(&"codex".to_string()));
        // OpenCode families beyond its tiers come from its model list; one per family.
        assert_eq!(family(LaneCli::Opencode, "opencode-go/qwen4-max"), "qwen");
        assert_eq!(family(LaneCli::Opencode, "opencode-go/kimi-k3.1-pro"), "kimi");
    }

    fn spread_known() -> Inputs {
        let mut i = spread();
        known(&mut i);
        i
    }

    #[test]
    fn video_gets_gpts_second_look_from_frames_when_ffmpeg_is_there() {
        use crate::ladder::video::Meta;
        let mut i = with_caps();
        known(&mut i);
        i.ffmpeg = true;
        assert_eq!(video_second_look(&i).as_deref(), Some("gpt-6.2-astra"));
        let v = preflight(&i, Lane::Video);
        assert!(v.ok && v.reason.contains("GPT's second look: Codex `gpt-6.2-astra` answers the same question from frames") && v.reason.contains("timestamps from Gemini"), "{v:?}");
        assert_eq!(report(&i)["video_understanding"]["second_look"], "codex gpt-6.2-astra from frames");
        let meta = Meta { bytes: 20 * 1_000_000, duration_s: Some(160.0), bitrate_bps: None };
        // Without a question: how to get the command, never a placeholder to fill in by hand.
        let w = video_plan(&i, "/p/clip.mp4", Some(&meta), None);
        assert!(w.ok && w.reason.contains("watch it as is") && w.reason.contains("call `can` with `video`, this `path` and your `question`") && !w.reason.contains("codex exec"), "{}", w.reason);
        let w = video_plan(&i, "/p/clip.mp4", Some(&meta), Some("Who's first?"));
        println!("CAN_VIDEO second-look {}", w.reason);
        assert!(w.reason.contains("mktemp -d") && w.reason.contains("-ss \"$t\" -i '/p/clip.mp4'") && w.reason.contains("for t in 5 15 25"), "{}", w.reason);
        assert!(w.reason.contains("codex exec -m gpt-6.2-astra") && w.reason.contains("Who'\\''s first?") && w.reason.contains("timestamps and the account from Gemini"), "{}", w.reason);
        // Split and shrink too: the frames come from the original.
        let big = video_plan(&i, "/p/talk.mp4", Some(&Meta { bytes: 157 * 1_000_000, duration_s: Some(210.0), bitrate_bps: Some(6_000_000) }), Some("q"));
        assert!(big.reason.contains("video_parts") && big.reason.contains("-i '/p/talk.mp4' -frames:v 1"), "{}", big.reason);
        let hot = video_plan(&i, "/p/raw.mov", Some(&Meta { bytes: 2_000 * 1_000_000, duration_s: Some(60.0), bitrate_bps: None }), Some("q"));
        assert!(hot.reason.contains("shrink it first") && hot.reason.contains("GPT's second look"), "{}", hot.reason);
        // No length known: Gemini alone, said so.
        let n = video_plan(&i, "/p/clip.mp4", Some(&Meta { bytes: 20 * 1_000_000, duration_s: None, bitrate_bps: None }), Some("q"));
        assert!(n.reason.contains("no length") && !n.reason.contains("codex exec"), "{}", n.reason);
        // Codex usage unknown: no 16-frame look.
        let mut u = i.clone();
        u.usage_codex = None;
        assert!(video_second_look(&u).is_none());
        // No ffmpeg: Gemini alone, said so.
        i.ffmpeg = false;
        assert!(video_second_look(&i).is_none());
        assert!(preflight(&i, Lane::Video).reason.contains("ffmpeg isn't installed: Gemini alone"));
        let w = video_plan(&i, "/p/clip.mp4", Some(&meta), Some("q"));
        assert!(w.ok && w.reason.contains("Gemini alone") && !w.reason.contains("codex exec"), "{}", w.reason);
        // Codex out of room: no second look.
        i.ffmpeg = true;
        i.usage_codex = Some(usage(Provider::Codex, "Plus", 95.0));
        assert!(video_second_look(&i).is_none());
        // No Antigravity: the alternative names a Codex lane with image input.
        let mut a = spread();
        a.ffmpeg = true;
        a.antigravity.installed = false;
        assert!(preflight(&a, Lane::Video).instead.contains("Codex lane with image input"));
    }

    /// `spread` with these Codex models listed by the account.
    fn listing(codex: &[&str]) -> Inputs {
        let mut i = spread();
        known(&mut i);
        let offered: Vec<crate::ladder::caps::Offered> = codex.iter().map(|m| crate::ladder::caps::Offered { cli: LaneCli::Codex, model: m.to_string(), label: String::new(), listed: None }).collect();
        i.caps = crate::ladder::caps::Book::build(&offered, &[], &Default::default(), None, &Default::default());
        i
    }

    #[test]
    fn computer_use_goes_to_the_newest_terra_then_the_pilot_then_the_lead() {
        assert_eq!(gpt_version("gpt-6.1-terra"), Some((6, 1)));
        assert_eq!(gpt_version("gpt-6-luna"), Some((6, 0)));
        assert_eq!(gpt_version("o3"), None);
        for w in ["computer-use", "computer use", "Computer_Use", "device"] {
            assert!(is_computer_use(w), "{w}");
            assert_eq!(Lane::parse(w), Some(Lane::ComputerUse));
        }
        // An older terra isn't the computer-use model; the newest from 6.1 is.
        let mut i = listing(&["gpt-5.6-terra", "gpt-6.1-terra", "gpt-6.2-sol"]);
        i.pilot_key = true;
        assert_eq!(computer_use_model(&i).as_deref(), Some("gpt-6.1-terra"));
        assert_eq!(computer_use_model(&listing(&["gpt-6.1-terra", "gpt-6.3-terra"])).as_deref(), Some("gpt-6.3-terra"));
        assert_eq!(computer_use_model(&listing(&["gpt-5.6-terra", "gpt-6.2-sol"])), None);
        let r = route_for(&i, Some("computer-use"), &[]);
        assert_eq!(provs(&r), ["codex", "pilot", "you"], "{r}");
        assert_eq!(r["use"][0]["model"], "gpt-6.1-terra");
        assert!(r["use"][0]["form"].as_str().unwrap().contains("devices: true"));
        assert!(r["why"].as_str().unwrap().contains("never the person's own screen"));
        assert_eq!(route(&i)["computer-use"]["use"][0]["model"], "gpt-6.1-terra");
        assert_eq!(report(&i)["computer_use"]["available"], true);
        let v = preflight(&i, Lane::ComputerUse);
        assert!(v.ok && v.reason.contains("`spawn` {provider: \"codex\", model: \"gpt-6.1-terra\", devices: true"), "{v:?}");

        // Not listed by the account: the pilot, then the lead.
        let mut no_terra = listing(&["gpt-6.2-sol"]);
        no_terra.pilot_key = true;
        let r = route_for(&no_terra, Some("computer-use"), &[]);
        assert_eq!(provs(&r), ["pilot", "you"]);
        assert!(r["left_out"][0].as_str().unwrap().contains("lists no gpt-6.1-terra"), "{r}");
        assert!(route(&no_terra).get("computer-use").is_none());
        let v = preflight(&no_terra, Lane::ComputerUse);
        assert!(!v.ok && v.instead.starts_with("pilot_run"), "{v:?}");
        // No Anthropic key either: the lead drives.
        let r = route_for(&listing(&["gpt-6.2-sol"]), Some("computer-use"), &[]);
        assert_eq!(provs(&r), ["you"]);
        assert!(preflight(&listing(&[]), Lane::ComputerUse).instead.starts_with("drive it yourself"));

        // Codex without room: no helper.
        let mut full = listing(&["gpt-6.1-terra"]);
        full.usage_codex = Some(PlanUsage { windows: vec![win_len("5-hour", 95.0, 60, 300)], ..usage(Provider::Codex, "Plus", 0.0) });
        assert!(!preflight(&full, Lane::ComputerUse).ok);
        // Codex lanes off for a Claude lead, or the cap reached.
        let mut off = listing(&["gpt-6.1-terra"]);
        off.ladder.cross.clear();
        assert!(preflight(&off, Lane::ComputerUse).reason.contains("Codex lanes are off"));
        let mut busy = listing(&["gpt-6.1-terra"]);
        busy.running = busy.cap();
        assert!(preflight(&busy, Lane::ComputerUse).reason.contains("cap"));
        // A Haiku lead can't use terra (above it across providers).
        let mut small = listing(&["gpt-6.1-terra"]);
        small.model = "claude-haiku-5-5".into();
        assert!(preflight(&small, Lane::ComputerUse).reason.contains("above your model"));
        // A Codex lead on sol uses its own terra.
        let mut codex = listing(&["gpt-6.1-terra"]);
        codex.provider = Provider::Codex;
        codex.model = "gpt-6.2-sol".into();
        codex.ladder.cross.clear();
        assert!(preflight(&codex, Lane::ComputerUse).ok);
    }

    #[test]
    fn research_goes_to_gemini_else_the_leads_own_web_search() {
        for w in ["research", "web-search", "Web Search", "web_research"] {
            assert!(is_research(w), "{w}");
            assert_eq!(Lane::parse(w), Some(Lane::Research));
        }
        assert_eq!(Lane::parse("search"), Some(Lane::Need(Need::FileSearch)), "a bare search stays file search");
        let i = spread_known();
        let r = route_for(&i, Some("research"), &[]);
        assert_eq!(provs(&r), ["antigravity", "you"], "{r}");
        assert_eq!(r["use"][0]["model"], "gemini-4-neon-xhigh");
        assert!(r["use"][0]["form"].as_str().unwrap().contains("read-only") && r["use"][0]["form"].as_str().unwrap().contains("Cite each source's URL"));
        assert_eq!(provs(&route_for(&i, Some("search"), &[])), ["antigravity", "you"]);
        assert!(preflight(&i, Lane::Research).ok);
        assert_eq!(report(&i)["web_research"]["available"], true);
        // Not signed in, out of room, or limited: the lead's own web search.
        let mut out = spread_known();
        out.antigravity.logged_in = Some(false);
        assert_eq!(provs(&route_for(&out, Some("research"), &[])), ["you"]);
        let v = preflight(&out, Lane::Research);
        assert!(!v.ok && v.instead == RESEARCH_INSTEAD, "{v:?}");
        let mut full = spread_known();
        full.usage_antigravity = vec![win_len("Weekly", 95.0, 60, 7 * 24 * 60)];
        assert!(!preflight(&full, Lane::Research).ok);
    }

    #[test]
    fn a_usage_limit_error_takes_a_cli_out_of_every_route() {
        assert!(limit_said("Error: You've hit your usage limit. Try again at 2:02 PM."));
        assert!(limit_said("429 Too Many Requests") && limit_said("RESOURCE_EXHAUSTED: quota") && limit_said("OpenCode Go: monthly limit reached"));
        assert!(!limit_said("fixed the rate limiter's off-by-one") && !limit_said("all good"));
        let mut i = spread_known();
        i.ladder.max_parallel = 6;
        i.unavailable.push((LaneCli::Opencode, LIMITED.into()));
        assert!(i.limited(LaneCli::Opencode) && i.refused(LaneCli::Opencode, "opencode-go/kimi-k2.6"));
        let r = route_for(&i, Some("review"), &[]);
        assert_eq!(provs(&r), ["codex"], "{r}");
        assert!(!order(&route(&i), "exec").contains(&"opencode".to_string()));
        let v = preflight(&i, Lane::Helper(LaneCli::Opencode));
        assert!(!v.ok && v.reason.contains("hit its usage limit"), "{v:?}");
        // Codex limited too: the review falls back to the lead's own mid.
        i.unavailable.push((LaneCli::Codex, LIMITED.into()));
        assert_eq!(models_of(&route_for(&i, Some("review"), &[])), ["sonnet"]);
        assert!(!preflight(&i, Lane::Provider(Provider::Codex)).ok);
    }

    #[test]
    fn computer_use_needs_codex_usage_known_and_not_tight() {
        let mut unknown = listing(&["gpt-6.1-terra"]);
        unknown.usage_codex = None;
        assert!(preflight(&unknown, Lane::ComputerUse).reason.contains("usage unknown"));
        let mut tight = listing(&["gpt-6.1-terra"]);
        tight.usage_codex = Some(PlanUsage { windows: vec![win_len("5-hour", 85.0, 60, 300)], ..usage(Provider::Codex, "Plus", 0.0) });
        assert!(preflight(&tight, Lane::ComputerUse).reason.contains("tight"), "{:?}", preflight(&tight, Lane::ComputerUse));
        assert!(preflight(&listing(&["gpt-6.1-terra"]), Lane::ComputerUse).ok);
    }
}
