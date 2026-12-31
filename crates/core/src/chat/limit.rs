//! A chat that hits its plan's usage limit (CHAT_SPEC "Usage limits"): what the CLIs say, the structured state coool
//! keeps for it, and when a resume at the reset fires. Everything here is pure (the clock and the local zone are
//! arguments), so the rules are tested without a CLI or a limit.
//!
//! The state is never stored apart from the chat: it is folded from the chat's own events ([`LimitTrack`]: the
//! `limit` event a backend emits, then the `limit_resume` events the app's choices and the resume push). A hosted
//! chat's events live in its chat host, so an armed resume survives the app quitting and is folded again from the
//! replay after a relaunch.

use super::ChatEventKind;
use crate::model::Provider;
use crate::usage::UsageWindow;
use anyhow::{Result, bail};
use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::sync::LazyLock;

/// What coool sends, as if the person had typed it, when an armed limit resets.
pub const CONTINUE_TEXT: &str = "The usage limit has reset. Continue where you left off.";
/// Fired this long after the reset time (the provider's clock and ours may differ by a little).
pub const MARGIN_MS: u64 = 75_000;
/// "Try again in 30 min" when the reset time is unknown.
pub const RETRY_LATER_MS: u64 = 30 * 60_000;
/// A resume more than this late (the Mac asleep or coool closed all along) never fires by itself.
pub const OVERDUE_MS: u64 = 24 * 3_600_000;
/// coool's own continue messages in a row, with nothing typed by the person between, before a new limit only asks.
pub const MAX_AUTO: u32 = 2;

/// Where a limit's reset time came from.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ResetSource {
    /// The CLI's own report of this limit (its event, its error's data or its words).
    Cli,
    /// coool's plan usage reading for the window that binds.
    Usage,
    #[default]
    Unknown,
}

/// The CLI's own signal a limit was recognised from. Never the text of an answer or of a tool's output: words only
/// count inside one of these (an agent quoting a limit notice from a file is not a limit).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LimitSignal {
    /// Claude Code: a `rate_limit_event` whose `rate_limit_info.status` is `rejected`.
    RateLimitEvent,
    /// Claude Code: its API error message (`error: "rate_limit"`, `isApiErrorMessage`).
    ApiError,
    /// Claude Code: the turn's `result` with `is_error: true`.
    FailedResult,
    /// Codex: `codexErrorInfo: usageLimitExceeded` on a failed turn or an `error` notification.
    CodexErrorInfo,
    /// Codex: a failed turn's (or an `error` notification's) message in the limit's words.
    CodexError,
}

/// What a backend found in the CLI's output: the turn failed on a usage limit.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct LimitHit {
    /// The window, as people read it ("5-hour", "Weekly", "Opus weekly"), when the CLI said.
    pub window: Option<String>,
    pub resets_ms: Option<u64>,
    /// The CLI's own words.
    pub text: String,
    /// Which of the CLI's signals said so (None: none did; such a limit is never resumed by itself).
    pub signal: Option<LimitSignal>,
}

impl LimitHit {
    /// Fills what `self` lacks from `other` (a later line about the same limit).
    pub fn merge(&mut self, other: LimitHit) {
        if self.window.is_none() {
            self.window = other.window;
        }
        if self.resets_ms.is_none() {
            self.resets_ms = other.resets_ms;
        }
        if self.text.is_empty() {
            self.text = other.text;
        }
        if self.signal.is_none() {
            self.signal = other.signal;
        }
    }

    pub fn event(self, provider: Provider) -> ChatEventKind {
        let reset_source = if self.resets_ms.is_some() { ResetSource::Cli } else { ResetSource::Unknown };
        ChatEventKind::Limit { provider, window: self.window, resets_ms: self.resets_ms, reset_source, text: self.text, signal: self.signal }
    }
}

/// The local zone's UTC offset now (the CLIs print reset clock times in it).
pub(crate) fn local_offset(now_ms: u64) -> i64 {
    crate::util::local_offset_secs((now_ms / 1000) as i64)
}

// ---------------------------------------------------------------- classify: Claude Code

/// Claude's `rateLimitType` as people read it.
pub fn claude_window(kind: &str) -> String {
    match kind {
        "five_hour" => "5-hour".into(),
        "seven_day" => "Weekly".into(),
        "seven_day_opus" => "Opus weekly".into(),
        "seven_day_sonnet" => "Sonnet weekly".into(),
        o => o.replace('_', " "),
    }
}

/// A `rate_limit_info` object (stream-json `rate_limit_event`, or a transcript's `apiErrorParams.rate_limit_info`):
/// Some when it says the request was refused (`status: "rejected"`) and no overage covers it.
pub fn claude_rate_limit_info(info: &Value) -> Option<LimitHit> {
    if info["status"] != "rejected" || info["isUsingOverage"].as_bool() == Some(true) {
        return None;
    }
    Some(LimitHit {
        window: info["rateLimitType"].as_str().map(claude_window),
        resets_ms: info["resetsAt"].as_u64().or_else(|| info["resetsAt"].as_f64().map(|f| f as u64)).map(|s| s * 1000),
        text: String::new(),
        signal: Some(LimitSignal::RateLimitEvent),
    })
}

static CLAUDE_HIT: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)^\s*you(?:'|’)ve hit your ((?:[\w-]+ )*?)limit").unwrap());
static CLAUDE_OLD: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)^\s*claude ai usage limit reached(?:\|(\d{9,11}))?").unwrap());
/// "resets 9pm", "resets 6:50pm", "resets Dec 14, 9am" (the time is the Mac's own zone: the CLI runs here).
static CLAUDE_RESETS: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)\bresets\s+(?:([a-z]{3})[a-z]*\.?\s+(\d{1,2})(?:st|nd|rd|th)?,?\s+(?:at\s+)?)?(\d{1,2})(?::(\d{2}))?\s*([ap]m)\b").unwrap());

/// Claude Code's words for a usage limit (the synthetic error message and the failed `result`):
/// - "You've hit your 5-hour limit · resets 9pm (Europe/Istanbul)" (also "weekly", "Opus", "usage"), Claude Code 2.1;
/// - "Claude AI usage limit reached|1752000000" (epoch seconds), the form of earlier versions.
///
/// `now_ms` and `offset_s` (the local zone's UTC offset) turn a clock time into an instant.
pub fn claude_text(text: &str, now_ms: u64, offset_s: i64) -> Option<LimitHit> {
    let first = text.lines().next().unwrap_or("");
    if let Some(c) = CLAUDE_OLD.captures(first) {
        let resets_ms = c.get(1).and_then(|m| m.as_str().parse::<u64>().ok()).map(|s| s * 1000);
        return Some(LimitHit { window: None, resets_ms, text: "Claude AI usage limit reached".into(), signal: None });
    }
    let c = CLAUDE_HIT.captures(first)?;
    let w = c[1].trim();
    let window = match w.to_lowercase().as_str() {
        "" | "usage" => None,
        "weekly" => Some("Weekly".to_string()),
        "5-hour" | "session" => Some("5-hour".to_string()),
        _ => Some(w.to_string()),
    };
    Some(LimitHit { window, resets_ms: reset_clock(first, now_ms, offset_s), text: first.trim().to_string(), signal: None })
}

fn reset_clock(text: &str, now_ms: u64, offset_s: i64) -> Option<u64> {
    let c = CLAUDE_RESETS.captures(text)?;
    let h: u64 = c[3].parse().ok()?;
    let m: u64 = c.get(4).map_or(Some(0), |m| m.as_str().parse().ok())?;
    let pm = c[5].eq_ignore_ascii_case("pm");
    let h24 = to_24h(h, pm)?;
    match (c.get(1), c.get(2)) {
        (Some(mon), Some(day)) => on_date(now_ms, offset_s, month(mon.as_str())?, day.as_str().parse().ok()?, None, h24, m),
        _ => next_clock(now_ms, offset_s, h24, m),
    }
}

// ---------------------------------------------------------------- classify: Codex

/// `codexErrorInfo` (app-server, camelCase; a rollout's `codex_error_info` is snake_case) names a plan usage limit.
/// `rateLimitExceeded` is a short-term rate limit, not the plan: it doesn't count.
pub fn codex_error_is_limit(info: &Value) -> bool {
    let is = |s: &str| matches!(s, "usageLimitExceeded" | "usage_limit_exceeded");
    match info {
        Value::String(s) => is(s),
        Value::Object(m) => m.keys().any(|k| is(k)),
        _ => false,
    }
}

static CODEX_HIT: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)^\s*you(?:'|’)ve hit your usage limit").unwrap());
/// "try again at 8:48 PM", "try again at Dec 13th, 2026 8:48 PM".
static CODEX_AT: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)try again at\s+(?:([a-z]{3})[a-z]*\.?\s+(\d{1,2})(?:st|nd|rd|th)?,?\s+(\d{4})?\s*)?(\d{1,2}):(\d{2})\s*([ap]m)\b").unwrap());

/// A Codex turn error (`turn.error` of a failed `turn/completed`, or an `error` notification's `error`):
/// `{message, codexErrorInfo}`. `windows`: the chat's latest rate-limit snapshot (`account/rateLimits/updated`),
/// whose full window gives the exact reset; else the clock time in the message.
pub fn codex_error(err: &Value, windows: &[UsageWindow], now_ms: u64, offset_s: i64) -> Option<LimitHit> {
    let msg = err["message"].as_str().unwrap_or("");
    let info = if err.get("codexErrorInfo").is_some() { &err["codexErrorInfo"] } else { &err["codex_error_info"] };
    if !codex_error_is_limit(info) && !CODEX_HIT.is_match(msg) {
        return None;
    }
    let full = full_windows(windows, now_ms);
    let (window, resets_ms) = match full {
        Some((r, label)) => (Some(label), Some(r)),
        None => (None, codex_clock(msg, now_ms, offset_s)),
    };
    // The CLI's sentence without its upgrade advertising: "You've hit your usage limit."
    let text = msg.split(". ").next().map(|s| format!("{}.", s.trim_end_matches('.'))).unwrap_or_default();
    let signal = Some(if codex_error_is_limit(info) { LimitSignal::CodexErrorInfo } else { LimitSignal::CodexError });
    Some(LimitHit { window, resets_ms, text, signal })
}

fn codex_clock(msg: &str, now_ms: u64, offset_s: i64) -> Option<u64> {
    let c = CODEX_AT.captures(msg)?;
    let h24 = to_24h(c[4].parse().ok()?, c[6].eq_ignore_ascii_case("pm"))?;
    let m: u64 = c[5].parse().ok()?;
    match (c.get(1), c.get(2)) {
        (Some(mon), Some(day)) => on_date(now_ms, offset_s, month(mon.as_str())?, day.as_str().parse().ok()?, c.get(3).and_then(|y| y.as_str().parse().ok()), h24, m),
        _ => next_clock(now_ms, offset_s, h24, m),
    }
}

// ---------------------------------------------------------------- the reset from coool's usage reading

/// The reset that lets the chat go on, from a plan usage reading: the latest reset among the windows at their limit
/// (all of them must reset), else the window the CLI marks as binding. Spend limits don't reset on a clock.
pub fn reset_from_usage(windows: &[UsageWindow], now_ms: u64) -> Option<(u64, String)> {
    full_windows(windows, now_ms).or_else(|| windows.iter().filter(|w| w.kind != "spend" && w.binding == Some(true)).filter_map(|w| Some((w.resets_ms.filter(|r| *r > now_ms)?, w.label.clone()))).max_by_key(|x| x.0))
}

fn full_windows(windows: &[UsageWindow], now_ms: u64) -> Option<(u64, String)> {
    windows
        .iter()
        .filter(|w| w.kind != "spend" && (w.used_percent.is_some_and(|p| p >= 100.0) || w.severity.as_deref() == Some("limited")))
        .filter_map(|w| Some((w.resets_ms.filter(|r| *r > now_ms)?, w.label.clone())))
        .max_by_key(|x| x.0)
}

// ---------------------------------------------------------------- clock times

fn to_24h(h: u64, pm: bool) -> Option<u64> {
    if !(1..=12).contains(&h) {
        return None;
    }
    Some(match (h, pm) {
        (12, false) => 0,
        (12, true) => 12,
        (h, true) => h + 12,
        (h, false) => h,
    })
}

fn month(s: &str) -> Option<i64> {
    let m = ["jan", "feb", "mar", "apr", "may", "jun", "jul", "aug", "sep", "oct", "nov", "dec"];
    m.iter().position(|x| s.get(..3).is_some_and(|p| p.eq_ignore_ascii_case(x))).map(|i| i as i64 + 1)
}

/// The next `h:m` local time after `now_ms` (today, or tomorrow if it has passed by more than a few minutes: a reset
/// "at 9pm" read at 21:02 is today's).
pub fn next_clock(now_ms: u64, offset_s: i64, h: u64, m: u64) -> Option<u64> {
    let local = now_ms as i64 / 1000 + offset_s;
    let day = local.div_euclid(86_400);
    let mut t = day * 86_400 + (h * 3600 + m * 60) as i64;
    if t < local - 10 * 60 {
        t += 86_400;
    }
    u64::try_from((t - offset_s) * 1000).ok()
}

/// `month`/`day` (`year` or the next such date) at `h:m` local time.
fn on_date(now_ms: u64, offset_s: i64, month: i64, day: i64, year: Option<i64>, h: u64, m: u64) -> Option<u64> {
    let local = now_ms as i64 / 1000 + offset_s;
    let (y, _, _) = civil(local.div_euclid(86_400));
    let at = |y: i64| days_from_civil(y, month, day) * 86_400 + (h * 3600 + m * 60) as i64;
    let t = match year {
        Some(y) => at(y),
        None if at(y) < local - 86_400 => at(y + 1),
        None => at(y),
    };
    u64::try_from((t - offset_s) * 1000).ok()
}

fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = y - era * 400;
    let doy = (153 * ((m + 9) % 12) + 2) / 5 + d - 1;
    era * 146_097 + yoe * 365 + yoe / 4 - yoe / 100 + doy - 719_468
}

fn civil(z: i64) -> (i64, i64, i64) {
    let z = z + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    (yoe + era * 400 + i64::from(m <= 2), m, d)
}

// ---------------------------------------------------------------- the state, folded from the chat's events

/// What became of a limit: the notice's buttons follow from it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LimitPhase {
    /// The notice asks (Resume at reset / Dismiss).
    #[default]
    Ask,
    /// A resume is armed for `fire_at_ms`.
    Armed,
    Dismissed,
    /// coool sent the continue message.
    Sent,
    /// The resume was more than [`OVERDUE_MS`] late: it never fired; the notice offers "Resume now".
    Expired,
    /// The person sent something after the limit: nothing is resumed for it.
    Superseded,
    /// The chat's CLI ended.
    Ended,
}

/// A `limit_resume` event's news.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ResumeState {
    Armed,
    Cancelled,
    Dismissed,
    Sent,
    Expired,
}

/// The latest limit of a chat and what became of it (`ChatInfo.limit`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct LimitStatus {
    /// The `limit` event's seq: which limit the choices are about.
    pub seq: u64,
    pub ts: u64,
    pub provider: Provider,
    pub window: Option<String>,
    pub resets_ms: Option<u64>,
    pub reset_source: ResetSource,
    pub phase: LimitPhase,
    /// When an armed resume fires (the reset plus [`MARGIN_MS`], or the "try again" time).
    pub fire_at_ms: Option<u64>,
    /// Armed by the "Resume at reset automatically" setting rather than by the person.
    pub auto: bool,
    /// coool's own continue messages in a row before this limit (nothing typed by the person between).
    pub auto_count: u32,
    /// The CLI's signal the limit came from; without one the setting never arms it (the person still may).
    #[serde(default)]
    pub signal: Option<LimitSignal>,
}

/// Folds a chat's events into its [`LimitStatus`]; kept in the chat's shared state and fed every event in order.
#[derive(Clone, Debug, Default)]
pub struct LimitTrack {
    pub current: Option<LimitStatus>,
    /// coool's continue messages since the person last typed.
    auto_sent: u32,
    /// coool just sent (or is sending) its continue message: the next echo of that text is coool's.
    coool_echo: bool,
}

impl LimitTrack {
    pub fn observe(&mut self, kind: &ChatEventKind, seq: u64, ts: u64) {
        match kind {
            ChatEventKind::Limit { provider, window, resets_ms, reset_source, signal, .. } => {
                self.current = Some(LimitStatus {
                    signal: *signal,
                    seq,
                    ts,
                    provider: *provider,
                    window: window.clone(),
                    resets_ms: *resets_ms,
                    reset_source: *reset_source,
                    phase: LimitPhase::Ask,
                    fire_at_ms: None,
                    auto: false,
                    auto_count: self.auto_sent,
                });
            }
            ChatEventKind::LimitResume { limit_seq, state, at_ms, auto } => {
                let Some(c) = self.current.as_mut().filter(|c| c.seq == *limit_seq) else { return };
                match state {
                    ResumeState::Armed => {
                        c.phase = LimitPhase::Armed;
                        c.fire_at_ms = *at_ms;
                        c.auto = *auto;
                    }
                    ResumeState::Cancelled => {
                        c.phase = LimitPhase::Ask;
                        c.fire_at_ms = None;
                        c.auto = false;
                    }
                    ResumeState::Dismissed => c.phase = LimitPhase::Dismissed,
                    ResumeState::Expired => c.phase = LimitPhase::Expired,
                    ResumeState::Sent => {
                        c.phase = LimitPhase::Sent;
                        self.coool_echo = true;
                        // A resume the person chose (a click) is them taking part; one the setting armed is not.
                        self.auto_sent = if *auto { self.auto_sent + 1 } else { 0 };
                    }
                }
            }
            ChatEventKind::UserMessage { text, steer: false, .. } => {
                if self.coool_echo && text == CONTINUE_TEXT {
                    self.coool_echo = false;
                    return;
                }
                // coool's own words (work that came back, a broken rule) are not the person taking over.
                if crate::tags::by_coool(text).is_some() {
                    return;
                }
                self.coool_echo = false;
                self.auto_sent = 0;
                if let Some(c) = self.current.as_mut().filter(|c| matches!(c.phase, LimitPhase::Ask | LimitPhase::Armed | LimitPhase::Expired)) {
                    c.phase = LimitPhase::Superseded;
                }
            }
            ChatEventKind::Exited { .. } => {
                if let Some(c) = self.current.as_mut().filter(|c| matches!(c.phase, LimitPhase::Ask | LimitPhase::Armed)) {
                    c.phase = LimitPhase::Ended;
                }
            }
            _ => {}
        }
    }
}

/// When an armed resume fires: the reset plus the margin (never in the past), or [`RETRY_LATER_MS`] from now when
/// the reset is unknown.
pub fn fire_at(resets_ms: Option<u64>, now_ms: u64) -> u64 {
    match resets_ms {
        Some(r) => (r + MARGIN_MS).max(now_ms),
        None => now_ms + RETRY_LATER_MS,
    }
}

/// The limit's resume time is more than a day gone: nothing resumes by itself any more.
pub fn overdue(s: &LimitStatus, now_ms: u64) -> bool {
    let at = match s.phase {
        LimitPhase::Armed => s.fire_at_ms,
        _ => s.resets_ms.map(|r| r + MARGIN_MS),
    };
    at.is_some_and(|t| now_ms > t + OVERDUE_MS)
}

/// The "Resume at reset automatically" setting may arm this limit: it came from one of the CLI's own limit signals
/// ([`LimitSignal`]), it is new, asks, isn't a day old, and coool hasn't already resumed [`MAX_AUTO`] times in a row
/// without the person.
pub fn may_auto_arm(s: &LimitStatus, now_ms: u64) -> bool {
    s.signal.is_some() && s.phase == LimitPhase::Ask && s.auto_count < MAX_AUTO && !overdue(s, now_ms) && now_ms < s.ts + OVERDUE_MS
}

/// What a periodic check does with a chat's limit, comparing the wall clock with the stored time (so a Mac asleep at
/// the reset resumes at wake, within the day).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tick {
    Nothing,
    /// Send the continue message now.
    Fire,
    /// Too late: mark it expired (the notice offers "Resume now").
    Expire,
}

pub fn tick(s: Option<&LimitStatus>, now_ms: u64, running: bool, idle: bool) -> Tick {
    let Some(s) = s.filter(|s| s.phase == LimitPhase::Armed) else { return Tick::Nothing };
    let Some(at) = s.fire_at_ms else { return Tick::Nothing };
    if !running || now_ms < at {
        return Tick::Nothing;
    }
    if now_ms > at + OVERDUE_MS {
        return Tick::Expire;
    }
    // Working or waiting on the person (something else started a turn): check again later.
    if !idle {
        return Tick::Nothing;
    }
    Tick::Fire
}

/// A choice on a limit notice (the app's buttons and the setting), sent to the chat.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "action", rename_all = "snake_case")]
pub enum LimitAction {
    /// Resume at the reset. `resets_ms`: the reset from coool's usage reading, used when the CLI gave none.
    Arm {
        limit_seq: u64,
        #[serde(default)]
        resets_ms: Option<u64>,
        #[serde(default)]
        auto: bool,
    },
    /// "Try again in 30 min" (the reset time is unknown).
    TryLater { limit_seq: u64 },
    Cancel { limit_seq: u64 },
    Dismiss { limit_seq: u64 },
    /// Send the continue message now (a reset gone by, an expired resume).
    ResumeNow { limit_seq: u64 },
}

impl LimitAction {
    fn limit_seq(&self) -> u64 {
        match self {
            LimitAction::Arm { limit_seq, .. } | LimitAction::TryLater { limit_seq } | LimitAction::Cancel { limit_seq } | LimitAction::Dismiss { limit_seq } | LimitAction::ResumeNow { limit_seq } => *limit_seq,
        }
    }
}

/// The `limit_resume` event a choice makes, or why it can't be made (another limit since, already decided).
pub fn action_event(s: Option<&LimitStatus>, a: &LimitAction, now_ms: u64) -> Result<ChatEventKind> {
    let Some(s) = s.filter(|s| s.seq == a.limit_seq()) else { bail!("that usage limit is no longer the chat's latest") };
    let ev = |state, at_ms, auto| ChatEventKind::LimitResume { limit_seq: s.seq, state, at_ms, auto };
    use LimitPhase::*;
    Ok(match (a, s.phase) {
        (LimitAction::Arm { auto: true, .. }, _) if !may_auto_arm(s, now_ms) => bail!("not armed automatically: coool already resumed this chat {} times in a row, or the limit is old", s.auto_count),
        (LimitAction::Arm { resets_ms, auto, .. }, Ask) => {
            let r = s.resets_ms.or(*resets_ms);
            if r.is_none() {
                bail!("the reset time is unknown: try again later instead");
            }
            ev(ResumeState::Armed, Some(fire_at(r, now_ms)), *auto)
        }
        (LimitAction::TryLater { .. }, Ask) => ev(ResumeState::Armed, Some(now_ms + RETRY_LATER_MS), false),
        (LimitAction::Cancel { .. }, Armed) => ev(ResumeState::Cancelled, None, false),
        (LimitAction::Dismiss { .. }, Ask) => ev(ResumeState::Dismissed, None, false),
        (LimitAction::ResumeNow { .. }, Ask | Armed | Expired | Dismissed) => ev(ResumeState::Sent, None, false),
        (_, p) => bail!("this usage limit is {p:?} already"),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const H: u64 = 3_600_000;
    // 2026-12-06 16:05:22 UTC (a real Codex limit's turn end; Istanbul is UTC+3).
    const NOW: u64 = 1_796_573_122_000;
    const IST: i64 = 3 * 3600;

    fn hms_local(ms: u64, off: i64) -> (i64, i64) {
        let t = (ms as i64 / 1000 + off).rem_euclid(86_400);
        (t / 3600, t / 60 % 60)
    }

    #[test]
    fn claude_rate_limit_event_rejected() {
        // The shape coool's live usage parser reads (usage.rs), with status rejected.
        let info = json!({"status":"rejected","resetsAt":1794679200,"rateLimitType":"five_hour","overageStatus":"rejected","isUsingOverage":false});
        let h = claude_rate_limit_info(&info).unwrap();
        assert_eq!((h.window.as_deref(), h.resets_ms), (Some("5-hour"), Some(1_794_679_200_000)));
        assert!(claude_rate_limit_info(&json!({"status":"allowed_warning","resetsAt":1})).is_none());
        assert!(claude_rate_limit_info(&json!({"status":"rejected","isUsingOverage":true})).is_none(), "overage covers it");
        assert_eq!(claude_rate_limit_info(&json!({"status":"rejected","rateLimitType":"seven_day_opus"})).unwrap().window.as_deref(), Some("Opus weekly"));
    }

    #[test]
    fn claude_words() {
        // Recorded in Claude Code 2.1 transcripts (the synthetic error message).
        let h = claude_text("You've hit your 5-hour limit · resets 9pm (Europe/Istanbul)", NOW, IST).unwrap();
        assert_eq!(h.window.as_deref(), Some("5-hour"));
        assert_eq!(hms_local(h.resets_ms.unwrap(), IST), (21, 0));
        assert!(h.resets_ms.unwrap() > NOW && h.resets_ms.unwrap() - NOW < 24 * H);
        let h = claude_text("You've hit your 5-hour limit · resets 6:50pm (Europe/Istanbul)", NOW, IST).unwrap();
        assert_eq!(hms_local(h.resets_ms.unwrap(), IST), (18, 50));
        // Already past today (19:05 local now): tomorrow.
        let h = claude_text("You’ve hit your weekly limit · resets 2:30pm", NOW, IST).unwrap();
        assert_eq!(h.window.as_deref(), Some("Weekly"));
        assert!(h.resets_ms.unwrap() - NOW > 18 * H);
        let h = claude_text("You've hit your Opus limit · resets Dec 14, 9am (Europe/Istanbul)", NOW, IST).unwrap();
        assert_eq!(h.window.as_deref(), Some("Opus"));
        assert_eq!(hms_local(h.resets_ms.unwrap(), IST), (9, 0));
        assert!((7 * 24 * H..8 * 24 * H).contains(&(h.resets_ms.unwrap() - NOW)), "Dec 14 from Dec 6");
        let h = claude_text("You've hit your usage limit", NOW, IST).unwrap();
        assert_eq!((h.window, h.resets_ms), (None, None));
        // The earlier form, with the reset in epoch seconds.
        let h = claude_text("Claude AI usage limit reached|1796580000", NOW, IST).unwrap();
        assert_eq!(h.resets_ms, Some(1_796_580_000_000));
        // Not limits.
        assert!(claude_text("Credit balance is too low", NOW, IST).is_none());
        assert!(claude_text("API Error: Your computer went to sleep mid-response.", NOW, IST).is_none());
        assert!(claude_text("Here is why you've hit your limit: ...", NOW, IST).is_none(), "anchored at the start");
    }

    fn win(label: &str, kind: &str, used: f64, resets: u64) -> UsageWindow {
        UsageWindow { id: label.into(), label: label.into(), kind: kind.into(), used_percent: Some(used), resets_ms: Some(resets), window_minutes: None, model: None, severity: None, binding: None, as_of_ms: 0, detail: None }
    }

    #[test]
    fn codex_errors() {
        // Recorded (a Codex rollout, 0.175): the message, snake_case info; the app-server says `usageLimitExceeded`.
        let msg = "You’ve hit your usage limit. Upgrade to Pro (https://chatgpt.com/explore/pro), visit https://chatgpt.com/settings/usage to purchase more credits or try again at 8:48 PM.";
        let e = json!({"message": msg, "codexErrorInfo": "usageLimitExceeded"});
        let h = codex_error(&e, &[], NOW, IST).unwrap();
        assert_eq!(h.text, "You’ve hit your usage limit.");
        assert_eq!(hms_local(h.resets_ms.unwrap(), IST), (20, 48));
        assert!(h.resets_ms.unwrap() - NOW < 2 * H);
        // The snapshot the chat saw (primary at 100%, resets_at 1796579283) is exact and wins.
        let ws = [win("5-hour", "session", 100.0, 1_796_579_283_000), win("Weekly", "weekly", 16.0, 1_797_083_950_000)];
        let h = codex_error(&json!({"message": msg, "codex_error_info": "usage_limit_exceeded"}), &ws, NOW, IST).unwrap();
        assert_eq!((h.window.as_deref(), h.resets_ms), (Some("5-hour"), Some(1_796_579_283_000)));
        // A date for a later day.
        let h = codex_error(&json!({"message": "You've hit your usage limit. Try again at Dec 9th, 2026 9:28 AM."}), &[], NOW, IST).unwrap();
        assert_eq!(hms_local(h.resets_ms.unwrap(), IST), (9, 28));
        assert!((2 * 24 * H..3 * 24 * H).contains(&(h.resets_ms.unwrap() - NOW)));
        // Object form, and no time at all.
        assert_eq!(codex_error(&json!({"message": "quota", "codexErrorInfo": {"usageLimitExceeded": {}}}), &[], NOW, IST).unwrap().resets_ms, None);
        // Not plan limits.
        assert!(codex_error(&json!({"message": "Rate limit reached", "codexErrorInfo": "rateLimitExceeded"}), &[], NOW, IST).is_none());
        assert!(codex_error(&json!({"message": "stream disconnected", "codexErrorInfo": "other"}), &[], NOW, IST).is_none());
    }

    #[test]
    fn usage_reading_gives_the_binding_reset() {
        let ws = [win("5-hour", "session", 100.0, NOW + 2 * H), win("Weekly", "weekly", 100.0, NOW + 50 * H), win("Spend limit", "spend", 100.0, NOW + 9 * H)];
        assert_eq!(reset_from_usage(&ws, NOW), Some((NOW + 50 * H, "Weekly".into())), "every full window must reset");
        let mut b = win("5-hour", "session", 80.0, NOW + H);
        b.binding = Some(true);
        assert_eq!(reset_from_usage(&[b.clone()], NOW), Some((NOW + H, "5-hour".into())));
        let mut gone = win("5-hour", "session", 100.0, NOW - H);
        gone.severity = Some("limited".into());
        assert_eq!(reset_from_usage(&[gone], NOW), None, "a reset in the past says nothing");
        assert_eq!(reset_from_usage(&[], NOW), None);
    }

    fn limit_ev(resets: Option<u64>) -> ChatEventKind {
        LimitHit { window: Some("5-hour".into()), resets_ms: resets, text: "x".into(), signal: Some(LimitSignal::RateLimitEvent) }.event(Provider::Claude)
    }

    #[test]
    fn only_a_cli_signal_is_resumed_by_the_setting() {
        // A limit with no CLI signal (an event from an earlier coool, replayed by its chat host): the setting doesn't
        // arm it; the person's own click still does.
        let mut t = LimitTrack::default();
        let mut seq = 1;
        t.observe(&LimitHit { window: None, resets_ms: Some(NOW + H), text: "x".into(), signal: None }.event(Provider::Claude), 1, NOW);
        assert!(!may_auto_arm(t.current.as_ref().unwrap(), NOW));
        assert!(act(&mut t, &mut seq, LimitAction::Arm { limit_seq: 1, resets_ms: None, auto: true }, NOW).is_err());
        act(&mut t, &mut seq, LimitAction::Arm { limit_seq: 1, resets_ms: None, auto: false }, NOW).unwrap();
        // An event without the field (as an earlier coool wrote it) reads as no signal.
        let old: ChatEventKind = serde_json::from_value(json!({"type": "limit", "provider": "claude", "window": null, "resets_ms": 1, "reset_source": "cli", "text": "x"})).unwrap();
        assert!(matches!(old, ChatEventKind::Limit { signal: None, .. }));
        t.observe(&limit_ev(Some(NOW + H)), 5, NOW);
        assert!(may_auto_arm(t.current.as_ref().unwrap(), NOW));
    }
    fn user(text: &str) -> ChatEventKind {
        ChatEventKind::UserMessage { id: "u".into(), text: text.into(), steer: false, note_id: None, attachments: vec![] }
    }

    /// Applies a choice as the chat does: its event, folded.
    fn act(t: &mut LimitTrack, seq: &mut u64, a: LimitAction, now: u64) -> Result<()> {
        let e = action_event(t.current.as_ref(), &a, now)?;
        *seq += 1;
        t.observe(&e, *seq, now);
        Ok(())
    }

    #[test]
    fn arm_fire_and_once_only() {
        let mut t = LimitTrack::default();
        let reset = NOW + 2 * H;
        t.observe(&limit_ev(Some(reset)), 10, NOW);
        let mut seq = 10;
        let s = t.current.clone().unwrap();
        assert_eq!((s.phase, s.reset_source), (LimitPhase::Ask, ResetSource::Cli));
        assert_eq!(tick(t.current.as_ref(), reset + H, true, true), Tick::Nothing, "asks: never fires");
        act(&mut t, &mut seq, LimitAction::Arm { limit_seq: 10, resets_ms: None, auto: false }, NOW).unwrap();
        let at = t.current.as_ref().unwrap().fire_at_ms.unwrap();
        assert_eq!(at, reset + MARGIN_MS);
        assert!(act(&mut t, &mut seq, LimitAction::Arm { limit_seq: 10, resets_ms: None, auto: false }, NOW).is_err(), "already armed");
        assert!(act(&mut t, &mut seq, LimitAction::Arm { limit_seq: 9, resets_ms: None, auto: false }, NOW).is_err(), "another limit");
        assert_eq!(tick(t.current.as_ref(), at - 1, true, true), Tick::Nothing);
        assert_eq!(tick(t.current.as_ref(), at, true, false), Tick::Nothing, "busy: waits");
        assert_eq!(tick(t.current.as_ref(), at, false, true), Tick::Nothing, "ended: never");
        // Asleep at the reset, awake 7 hours later: fires at wake.
        assert_eq!(tick(t.current.as_ref(), at + 7 * H, true, true), Tick::Fire);
        t.observe(&ChatEventKind::LimitResume { limit_seq: 10, state: ResumeState::Sent, at_ms: None, auto: false }, 12, at);
        t.observe(&user(CONTINUE_TEXT), 13, at);
        assert_eq!(t.current.as_ref().unwrap().phase, LimitPhase::Sent, "coool's own echo supersedes nothing");
        assert_eq!(tick(t.current.as_ref(), at + H, true, true), Tick::Nothing, "once per limit");
    }

    #[test]
    fn the_person_or_an_end_takes_over() {
        let mut t = LimitTrack::default();
        let mut seq = 1;
        t.observe(&limit_ev(Some(NOW + H)), 1, NOW);
        act(&mut t, &mut seq, LimitAction::Arm { limit_seq: 1, resets_ms: None, auto: false }, NOW).unwrap();
        t.observe(&user("actually, do this"), 3, NOW + 60_000);
        assert_eq!(t.current.as_ref().unwrap().phase, LimitPhase::Superseded);
        assert_eq!(tick(t.current.as_ref(), NOW + 2 * H, true, true), Tick::Nothing);
        let mut t = LimitTrack::default();
        t.observe(&limit_ev(Some(NOW + H)), 1, NOW);
        let mut seq = 1;
        act(&mut t, &mut seq, LimitAction::Arm { limit_seq: 1, resets_ms: None, auto: false }, NOW).unwrap();
        t.observe(&ChatEventKind::Exited { code: Some(0) }, 3, NOW);
        assert_eq!(t.current.as_ref().unwrap().phase, LimitPhase::Ended);
        // A steering note isn't a prompt of the person's.
        let mut t = LimitTrack::default();
        t.observe(&limit_ev(Some(NOW + H)), 1, NOW);
        t.observe(&ChatEventKind::UserMessage { id: "n".into(), text: "note".into(), steer: true, note_id: Some("n".into()), attachments: vec![] }, 2, NOW);
        assert_eq!(t.current.as_ref().unwrap().phase, LimitPhase::Ask);
    }

    #[test]
    fn cancel_dismiss_try_later_resume_now() {
        let mut t = LimitTrack::default();
        let mut seq = 1;
        t.observe(&limit_ev(None), 1, NOW);
        assert!(act(&mut t, &mut seq, LimitAction::Arm { limit_seq: 1, resets_ms: None, auto: false }, NOW).is_err(), "unknown reset: no arm");
        // coool's usage reading knows it.
        act(&mut t, &mut seq, LimitAction::Arm { limit_seq: 1, resets_ms: Some(NOW + H), auto: false }, NOW).unwrap();
        assert_eq!(t.current.as_ref().unwrap().fire_at_ms, Some(NOW + H + MARGIN_MS));
        act(&mut t, &mut seq, LimitAction::Cancel { limit_seq: 1 }, NOW).unwrap();
        assert_eq!(t.current.as_ref().unwrap().phase, LimitPhase::Ask);
        act(&mut t, &mut seq, LimitAction::TryLater { limit_seq: 1 }, NOW).unwrap();
        assert_eq!(t.current.as_ref().unwrap().fire_at_ms, Some(NOW + RETRY_LATER_MS));
        act(&mut t, &mut seq, LimitAction::Cancel { limit_seq: 1 }, NOW).unwrap();
        act(&mut t, &mut seq, LimitAction::Dismiss { limit_seq: 1 }, NOW).unwrap();
        assert!(act(&mut t, &mut seq, LimitAction::Dismiss { limit_seq: 1 }, NOW).is_err());
        let e = action_event(t.current.as_ref(), &LimitAction::ResumeNow { limit_seq: 1 }, NOW).unwrap();
        assert!(matches!(e, ChatEventKind::LimitResume { state: ResumeState::Sent, auto: false, .. }));
    }

    #[test]
    fn overdue_at_launch_expires() {
        let mut t = LimitTrack::default();
        let mut seq = 1;
        t.observe(&limit_ev(Some(NOW + H)), 1, NOW);
        act(&mut t, &mut seq, LimitAction::Arm { limit_seq: 1, resets_ms: None, auto: false }, NOW).unwrap();
        let at = NOW + H + MARGIN_MS;
        assert_eq!(tick(t.current.as_ref(), at + OVERDUE_MS - 1, true, true), Tick::Fire, "23 h 59 late still resumes");
        assert_eq!(tick(t.current.as_ref(), at + OVERDUE_MS + 1, true, true), Tick::Expire);
        t.observe(&ChatEventKind::LimitResume { limit_seq: 1, state: ResumeState::Expired, at_ms: None, auto: false }, 3, at + OVERDUE_MS + 1);
        assert_eq!(t.current.as_ref().unwrap().phase, LimitPhase::Expired);
        assert!(action_event(t.current.as_ref(), &LimitAction::ResumeNow { limit_seq: 1 }, at + OVERDUE_MS).is_ok(), "Resume now still works");
        // Not armed and a day past its reset: the setting doesn't arm it.
        let s = LimitStatus { phase: LimitPhase::Ask, ..t.current.clone().unwrap() };
        assert!(!may_auto_arm(&s, NOW + H + MARGIN_MS + OVERDUE_MS + 1));
        assert!(may_auto_arm(&s, NOW + 2 * H));
    }

    #[test]
    fn at_most_two_automatic_resumes_without_the_person() {
        let mut t = LimitTrack::default();
        let mut seq = 0;
        let mut now = NOW;
        for round in 0..3 {
            seq += 1;
            let lseq = seq;
            t.observe(&limit_ev(Some(now + H)), lseq, now);
            let r = act(&mut t, &mut seq, LimitAction::Arm { limit_seq: lseq, resets_ms: None, auto: true }, now);
            if round == 2 {
                assert!(r.is_err(), "the third limit in a row only asks");
                assert_eq!(t.current.as_ref().unwrap().auto_count, 2);
                // The person may still choose it.
                act(&mut t, &mut seq, LimitAction::Arm { limit_seq: lseq, resets_ms: None, auto: false }, now).unwrap();
                break;
            }
            r.unwrap();
            now += H + MARGIN_MS;
            assert_eq!(tick(t.current.as_ref(), now, true, true), Tick::Fire);
            seq += 1;
            t.observe(&ChatEventKind::LimitResume { limit_seq: lseq, state: ResumeState::Sent, at_ms: None, auto: true }, seq, now);
            seq += 1;
            t.observe(&user(CONTINUE_TEXT), seq, now);
        }
        // The person types: the count starts again.
        seq += 1;
        t.observe(&user("go on"), seq, now);
        seq += 1;
        t.observe(&limit_ev(Some(now + H)), seq, now);
        assert_eq!(t.current.as_ref().unwrap().auto_count, 0);
    }
}
