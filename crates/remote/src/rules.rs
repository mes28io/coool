//! docs/REMOTE.md "Rules on the Mac", as code: what a remote command may do, checked here before anything reaches
//! the app. The app's side ([`crate::Host`]) only ever gets the narrow forms these functions produce: an answer is
//! [`Answer`] (allow once, deny, a question's picks, or a rule the Mac itself offered, which only [`check_always`]
//! makes, from a signature by the device's confirmed key), a start names a project from the Mac's own list and
//! carries the mode chosen by [`start_mode`].

use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{HashMap, VecDeque};

/// A command older than this when it arrives (by the phone's clock or the relay's) is dropped as expired.
pub const MAX_AGE_MS: u64 = 60_000;
/// Longest text a `send` or `start` may carry.
pub const MAX_TEXT: usize = 20_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Hash)]
#[serde(rename_all = "lowercase")]
pub enum Cli {
    Claude,
    Codex,
}

/// One session as the phone sees it (`snapshot`, `session`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SessionInfo {
    pub id: String,
    pub title: String,
    pub project: String,
    pub cli: Cli,
    /// "working", "waiting", "idle", "ended".
    pub state: String,
    pub model: String,
    /// Epoch ms.
    pub last_activity: u64,
    /// A chat coool runs: one a `send` or `stop` can reach.
    pub chat: bool,
    /// Minor 1: the step in progress ("Edit src/lib.rs"), while working.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub step: Option<String>,
    /// Minor 1: sub-agents still running.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub agents: u32,
    /// Minor 1: steps taken in the turn so far.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub steps: u32,
    /// Minor 1: when the turn in progress started (epoch ms).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub turn_started: Option<u64>,
}

fn is_zero(n: &u32) -> bool {
    *n == 0
}

impl SessionInfo {
    #[allow(clippy::too_many_arguments)]
    pub fn new(id: &str, title: &str, project: &str, cli: Cli, state: &str, model: &str, last_activity: u64, chat: bool) -> Self {
        SessionInfo { id: id.into(), title: title.into(), project: project.into(), cli, state: state.into(), model: model.into(), last_activity, chat, step: None, agents: 0, steps: 0, turn_started: None }
    }
}

/// Minor 1: a change to one file, as the phone shows it (an Edit's old and new text, or a new file's text). Only ever
/// built from a request or a step of a session the Mac shows: never from a path the phone names.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Diff {
    pub path: String,
    pub before: String,
    pub after: String,
    /// Either side was cut at [`MAX_DIFF_SIDE`], or the path at [`MAX_PATH`].
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub cut: bool,
}

/// Characters kept per side of a [`Diff`].
pub const MAX_DIFF_SIDE: usize = 6_000;
/// Characters of a [`Diff`]'s path (macOS takes no longer one).
pub const MAX_PATH: usize = 1_024;
/// Characters of a plan kept for the phone.
pub const MAX_PLAN: usize = 16_000;

impl Diff {
    pub fn new(path: &str, before: &str, after: &str) -> Self {
        let cut = before.chars().count() > MAX_DIFF_SIDE || after.chars().count() > MAX_DIFF_SIDE || path.chars().count() > MAX_PATH;
        Diff { path: path.chars().take(MAX_PATH).collect(), before: before.chars().take(MAX_DIFF_SIDE).collect(), after: after.chars().take(MAX_DIFF_SIDE).collect(), cut }
    }
}

/// Minor 1: the AI read the Mac's Needs-you page shows for a request (when it has one).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Read {
    pub what: String,
    pub why: String,
    #[serde(default)]
    pub check: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct QuestionInfo {
    pub question: String,
    pub options: Vec<String>,
    pub multi: bool,
    pub allow_other: bool,
}

/// Minor 3: one lasting permission the Mac's own approval page offers for a request, in the page's words. Never a
/// mode change ([`AlwaysRule::offered`] leaves those out), and never written by the phone.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AlwaysRule {
    pub id: String,
    /// "Always allow `npm test` commands in this project".
    pub label: String,
    /// What it changes and where it is kept.
    pub detail: String,
    /// "chat", "project" or "user" (every project).
    pub scope: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file: Option<String>,
    /// The rules in the CLI's own syntax, when it has them.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub rules: Vec<String>,
    /// SHA-256 of the exact update the CLI gets when it is chosen. Nothing to show; signed with the rest.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub update: Option<String>,
}

impl AlwaysRule {
    /// The rule for one of the page's options; None when choosing it would change the permission mode.
    pub fn offered(id: &str, label: &str, detail: &str, scope: &str, file: Option<&str>, rules: &[String], mode: Option<&str>) -> Option<Self> {
        mode.is_none().then(|| AlwaysRule { id: id.into(), label: label.into(), detail: detail.into(), scope: scope.into(), file: file.map(str::to_string), rules: rules.to_vec(), update: None })
    }

    pub fn digest(&self) -> String {
        let mut f = vec![self.id.as_str(), &self.label, &self.detail, &self.scope, self.file.as_deref().unwrap_or(""), self.update.as_deref().unwrap_or("")];
        f.extend(self.rules.iter().map(String::as_str));
        crate::proto::digest(&f)
    }
}

/// Minor 3: one more field of a request, as text (JSON when it isn't a string).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Detail {
    pub name: String,
    pub value: String,
}

/// A pending request (`need`): what the Needs-you page shows.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Need {
    /// Names this one request and never another, also when the CLI uses its own id for it again: an answer carries it
    /// back, whatever the phone's minor. Opaque to the phone.
    pub id: String,
    pub session: String,
    /// "permission", "plan" or "question".
    pub kind: String,
    pub tool: String,
    pub summary: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub command: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub questions: Vec<QuestionInfo>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub explanation: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub risk: Option<String>,
    /// Minor 1: the page's first line for it ("Run a command", "Edit a file", "Approve a plan").
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub what: Option<String>,
    /// Minor 1: an edit or new file it asks to make.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub diff: Option<Diff>,
    /// Minor 1: a plan to approve, as Markdown.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub plan: Option<String>,
    /// Minor 1: the AI read, when the Mac has one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub read: Option<Read>,
    /// Minor 3: what else the request says, field by field, that nothing above shows (a command's timeout, an MCP
    /// tool's arguments).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub details: Vec<Detail>,
    /// Minor 3: some of it isn't here in full: allowing it from the phone allows more than the phone shows. Such a
    /// request never offers `always`.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub cut: bool,
    /// Minor 3: SHA-256 of the whole request as the Mac holds it (its tool and full input), which an always-allow
    /// answer signs.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub input: Option<String>,
    /// Minor 3: the lasting permissions the Mac's page offers for it (empty: none).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub always: Vec<AlwaysRule>,
}

impl Need {
    pub fn new(id: &str, session: &str, kind: &str, tool: &str, summary: &str) -> Self {
        Need { id: id.into(), session: session.into(), kind: kind.into(), tool: tool.into(), summary: summary.into(), command: None, questions: vec![], explanation: None, risk: None, what: None, diff: None, plan: None, read: None, details: vec![], cut: false, input: None, always: vec![] }
    }

    /// What an always-allow signature says of the request: everything the phone shows of it, and `input` for what it
    /// was on the Mac. Each end works it out from the fields it holds, so nothing on the way can show the person
    /// something else than what they sign. Every field the phone comes to show belongs here too.
    pub fn digest(&self) -> String {
        use crate::proto::digest;
        fn text(o: &Option<String>) -> &str {
            o.as_deref().unwrap_or("")
        }
        fn list(l: Vec<String>) -> String {
            crate::proto::digest(&l.iter().map(String::as_str).collect::<Vec<_>>())
        }
        let flag = |b: bool| if b { "1" } else { "" };
        let questions = list(
            self.questions
                .iter()
                .map(|q| {
                    let mut f = vec![q.question.as_str(), flag(q.multi), flag(q.allow_other)];
                    f.extend(q.options.iter().map(String::as_str));
                    digest(&f)
                })
                .collect(),
        );
        let diff = self.diff.as_ref().map(|d| digest(&[&d.path, &d.before, &d.after, flag(d.cut)])).unwrap_or_default();
        let read = self.read.as_ref().map(|r| {
            let mut f = vec![r.what.as_str(), &r.why];
            f.extend(r.check.iter().map(String::as_str));
            digest(&f)
        });
        let details = list(self.details.iter().map(|d| digest(&[&d.name, &d.value])).collect());
        digest(&[
            &self.id,
            &self.session,
            &self.kind,
            &self.tool,
            &self.summary,
            text(&self.command),
            text(&self.explanation),
            text(&self.risk),
            text(&self.what),
            text(&self.plan),
            &questions,
            &diff,
            text(&read),
            &details,
            flag(self.cut),
            text(&self.input),
        ])
    }
}

/// A folder a chat can start in (`projects`). `id` is opaque: the phone never sees or sends a path.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Project {
    pub id: String,
    pub name: String,
    #[serde(skip)]
    pub path: String,
}

/// What a remote answer can do, and nothing else.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Answer {
    AllowOnce,
    Deny,
    /// A question's picks: per question, the chosen option labels and/or typed text.
    Picks(Vec<Vec<String>>),
    /// Minor 1, a plan only: don't approve; the agent keeps planning, with the person's note if there is one (the
    /// Mac's "Keep planning"). The permission mode stays as it is.
    KeepPlanning(Option<String>),
    /// Minor 3: allow, and apply this rule of the request's own list. Only [`check_always`] makes one.
    Always(AlwaysRule),
}

/// Checks an `answer` with the choice `always` (`rule`, `nonce`, `at`, `sig`): the rule must be one the Mac offers for
/// that request now, and the signature must be by `key` (the device's key, confirmed on the Mac) over this Mac, this
/// device, the request, the rule's exact words, the Mac's nonce for the request and the time.
pub fn check_always(need: &Need, body: &Value, mac_id: &str, device_id: &str, key: Option<&str>, nonce: Option<&str>, now: u64) -> Result<Answer, String> {
    let s = |k: &str| body.get(k).and_then(Value::as_str).unwrap_or("");
    let key = key.ok_or("always allow isn't turned on for this iPhone: confirm it on the Mac in Settings > Remote")?;
    if need.kind != "permission" || need.always.is_empty() || need.cut || need.input.is_none() {
        return Err("the Mac offers no always allow for this request".into());
    }
    let rule = need.always.iter().find(|r| r.id == s("rule")).ok_or("not a rule the Mac offers for this request")?;
    let nonce = nonce.filter(|n| *n == s("nonce")).ok_or("this request changed: look at it again")?;
    let at = body.get("at").and_then(Value::as_u64).ok_or("missing time")?;
    if expired(at, now, now) {
        return Err("expired".into());
    }
    if !crate::proto::verify_p256(key, s("sig"), &crate::proto::always_bytes(mac_id, device_id, &need.digest(), &rule.digest(), nonce, at)) {
        return Err("the Face ID signature doesn't match".into());
    }
    Ok(Answer::Always(rule.clone()))
}

/// The opaque id of a project folder: 128 bits of SHA-256 of its path.
pub fn project_id(path: &str) -> String {
    use sha2::Digest;
    crate::proto::hex(&sha2::Sha256::digest(format!("coool-remote project\n{path}").as_bytes())[..16])
}

/// What the phone answered is what is pending now. `Need::id` already names one request; a phone that has the request's
/// `input` digest sends it back too, and it must agree.
pub fn check_same(need: &Need, body: &Value) -> Result<(), String> {
    match body.get("input") {
        None | Some(Value::Null) => Ok(()),
        Some(Value::String(i)) if need.input.as_deref() == Some(i) => Ok(()),
        _ => Err("this request changed on your Mac: look at it again".into()),
    }
}

/// Checks an `answer` body against the need it names. Permission and plan requests take `allow_once` or `deny`;
/// questions take `deny`, `option` (one label of the first question) or `answers` (per question). Anything else,
/// "always" or a remember option among it, is refused.
pub fn check_answer(need: &Need, body: &Value) -> Result<Answer, String> {
    let choice = body.get("choice").and_then(Value::as_str).unwrap_or("");
    match (need.kind.as_str(), choice) {
        (_, "deny") => Ok(Answer::Deny),
        ("permission" | "plan", "allow_once") => Ok(Answer::AllowOnce),
        ("plan", "keep_planning") => {
            let note = body.get("note").and_then(Value::as_str).map(str::trim).filter(|t| !t.is_empty());
            if note.is_some_and(|t| t.len() > MAX_TEXT) {
                return Err("note too long".into());
            }
            Ok(Answer::KeepPlanning(note.map(str::to_string)))
        }
        ("permission" | "plan", _) => Err("a remote answer can only allow once or deny".into()),
        ("question", "option") => {
            let label = body.get("option").and_then(Value::as_str).ok_or("missing option")?;
            let q = need.questions.first().ok_or("the question has no options")?;
            if !q.options.iter().any(|o| o == label) {
                return Err("not one of the question's options".into());
            }
            let mut picks = vec![vec![label.to_string()]];
            picks.resize(need.questions.len(), Vec::new());
            Ok(Answer::Picks(picks))
        }
        ("question", "answers") => {
            let a = body.get("answers").and_then(Value::as_array).ok_or("missing answers")?;
            if a.len() != need.questions.len() {
                return Err("one answer per question".into());
            }
            let mut picks = Vec::new();
            for (q, ans) in need.questions.iter().zip(a) {
                let ans: Vec<String> = ans.as_array().ok_or("an answer is a list")?.iter().map(|x| x.as_str().map(str::to_string).ok_or("an answer is text")).collect::<Result<_, _>>()?;
                if ans.is_empty() || (!q.multi && ans.len() > 1) || ans.iter().any(|x| x.len() > MAX_TEXT) {
                    return Err("not a valid answer for that question".into());
                }
                if !q.allow_other && ans.iter().any(|x| !q.options.contains(x)) {
                    return Err("not one of the question's options".into());
                }
                picks.push(ans);
            }
            Ok(Answer::Picks(picks))
        }
        ("question", _) => Err("a question takes an option, answers, or deny".into()),
        _ => Err("unknown request kind".into()),
    }
}

/// The asking modes a remote start may use, per CLI (the app's `ASKING_MODES`); the first is the fallback.
const CLAUDE_ASKING: [&str; 3] = ["default", "acceptEdits", "plan"];
const CODEX_ASKING: [&str; 2] = ["untrusted", "on-request"];

/// The mode a remote `start` uses: the CLI's default if it is one that asks, else the asking mode (Bypass,
/// full access, "never", an unknown or empty mode all give way to it).
pub fn start_mode(cli: Cli, default: Option<&str>) -> &'static str {
    let allowed: &[&'static str] = match cli {
        Cli::Claude => &CLAUDE_ASKING,
        Cli::Codex => &CODEX_ASKING,
    };
    default.and_then(|d| allowed.iter().find(|m| **m == d).copied()).unwrap_or(allowed[0])
}

/// The modes a phone may choose for a new chat (`options`), per CLI: the asking ones, never Bypass or full access.
pub fn start_modes(cli: Cli) -> &'static [&'static str] {
    match cli {
        Cli::Claude => &CLAUDE_ASKING,
        Cli::Codex => &CODEX_ASKING,
    }
}

/// A checked `start`: a project from the Mac's list, a CLI, the text; minor 1: the model (one the Mac offers for
/// that CLI, else the Mac's default) and the upload ids of images sent first.
#[derive(Debug, PartialEq)]
pub struct Start {
    pub project: Project,
    pub cli: Cli,
    pub mode: &'static str,
    pub text: String,
    pub model: Option<String>,
    pub attachments: Vec<String>,
}

/// Images per message from the phone.
pub const MAX_ATTACH: usize = 4;

/// Upload ids a `send` or `start` names (`attachments`): at most [`MAX_ATTACH`], each an id.
pub fn check_attachments(body: &Value) -> Result<Vec<String>, String> {
    let Some(a) = body.get("attachments") else { return Ok(vec![]) };
    let a = a.as_array().ok_or("attachments is a list of upload ids")?;
    if a.len() > MAX_ATTACH {
        return Err(format!("at most {MAX_ATTACH} images per message"));
    }
    let mut out: Vec<String> = Vec::new();
    for x in a {
        let id = x.as_str().filter(|s| crate::proto::is_id(s)).ok_or("not an upload id")?;
        if !out.iter().any(|o| o == id) {
            out.push(id.to_string());
        }
    }
    Ok(out)
}

/// `check_start` before minor 1 (no model or mode choice, so no model is accepted).
pub fn check_start(body: &Value, projects: &[Project], default_mode: impl Fn(Cli) -> Option<String>) -> Result<Start, String> {
    check_start_with(body, projects, default_mode, |_| Vec::new())
}

/// `models`: the ids the Mac offers for a CLI (Settings > General's list). A `mode` the phone names must be one of
/// [`start_modes`]: anything else (Bypass, full access, `never`, unknown) is refused, not swapped for another.
pub fn check_start_with(body: &Value, projects: &[Project], default_mode: impl Fn(Cli) -> Option<String>, models: impl Fn(Cli) -> Vec<String>) -> Result<Start, String> {
    // Only an id from the list: a body that names a path is refused outright, whatever else it says.
    if ["path", "cwd", "dir", "folder"].iter().any(|k| body.get(k).is_some()) {
        return Err("a remote start takes a project id, never a path".into());
    }
    let id = body.get("project").and_then(Value::as_str).unwrap_or("");
    let project = projects.iter().find(|p| p.id == id && crate::proto::is_id(id)).ok_or("unknown project")?;
    let cli = match body.get("cli").and_then(Value::as_str) {
        Some("claude") => Cli::Claude,
        Some("codex") => Cli::Codex,
        _ => return Err("unknown CLI".into()),
    };
    let text = check_text(body)?;
    let mode = match body.get("mode") {
        None | Some(Value::Null) => start_mode(cli, default_mode(cli).as_deref()),
        Some(m) => {
            let m = m.as_str().unwrap_or("");
            start_modes(cli).iter().find(|x| **x == m).copied().ok_or("a chat started from the phone can't use that mode")?
        }
    };
    let model = match body.get("model") {
        None | Some(Value::Null) => None,
        Some(m) => {
            let m = m.as_str().unwrap_or("");
            if m.is_empty() || !models(cli).iter().any(|x| x == m) {
                return Err("not a model this Mac offers".into());
            }
            Some(m.to_string())
        }
    };
    let attachments = check_attachments(body)?;
    Ok(Start { project: project.clone(), cli, mode, text, model, attachments })
}

/// How a `send` goes in (minor 1, `when`): as a message (`send`, the old behaviour), as a note the agent takes in at
/// its next step (`next`), or by interrupting the step in progress (`interrupt`), as the Mac's composer does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Delivery {
    Send,
    Next,
    Interrupt,
}

pub fn check_delivery(body: &Value) -> Result<Delivery, String> {
    match body.get("when").and_then(Value::as_str) {
        None | Some("send") => Ok(Delivery::Send),
        Some("next") => Ok(Delivery::Next),
        Some("interrupt") => Ok(Delivery::Interrupt),
        Some(_) => Err("unknown delivery".into()),
    }
}

/// Minor 2, `note`: a queued steering note of a chat, to withdraw (`cancel`) or deliver now (`now`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NoteAction {
    pub note: String,
    pub now: bool,
}

pub fn check_note(body: &Value) -> Result<NoteAction, String> {
    let note = body.get("note").and_then(Value::as_str).filter(|n| !n.is_empty() && n.len() <= 64 && n.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')).ok_or("not a note id")?;
    let now = match body.get("do").and_then(Value::as_str) {
        Some("cancel") => false,
        Some("now") => true,
        _ => return Err("a note can be cancelled or delivered now".into()),
    };
    Ok(NoteAction { note: note.to_string(), now })
}

/// Minor 2, `set_model`: the model must be one the Mac offers for that chat. A mode field is never read: no message
/// changes a running chat's permission mode.
pub fn check_set_model(body: &Value, offered: &[String]) -> Result<String, String> {
    let m = body.get("model").and_then(Value::as_str).unwrap_or("");
    if m.is_empty() || !offered.iter().any(|x| x == m) {
        return Err("not a model this Mac offers for that chat".into());
    }
    Ok(m.to_string())
}

pub fn check_text(body: &Value) -> Result<String, String> {
    let t = body.get("text").and_then(Value::as_str).unwrap_or("");
    let images = body.get("attachments").and_then(Value::as_array).is_some_and(|a| !a.is_empty());
    if t.trim().is_empty() && !images {
        return Err("empty message".into());
    }
    if t.len() > MAX_TEXT {
        return Err("message too long".into());
    }
    Ok(t.to_string())
}

/// Whether a command is too old (or from too far ahead) to run: `sent` by the sender's clock, `queued` when the
/// relay took it, `now` the Mac's clock.
pub fn expired(sent: u64, queued: u64, now: u64) -> bool {
    now.saturating_sub(sent) > MAX_AGE_MS || now.saturating_sub(queued) > MAX_AGE_MS || sent > now + MAX_AGE_MS
}

/// Sliding-window limits per device and kind of command.
#[derive(Default)]
pub struct Limiter {
    hits: HashMap<(String, &'static str), VecDeque<u64>>,
}

impl Limiter {
    /// Per minute: answers 30, sends 20, stops 20, starts 5; minor 1: image parts from the phone 90, images asked
    /// for 24, watch renewals 30. An hour: requests to turn on always allow 5 (each is one try at its code).
    pub fn allow(&mut self, device: &str, kind: &'static str, now: u64) -> bool {
        let window = if kind == "enrol" { 3_600_000 } else { 60_000 };
        let max = match kind {
            "answer" => 30,
            "send" | "stop" => 20,
            "start" => 5,
            "upload" => 90,
            "note" => 30,
            "set_model" => 10,
            "transcribe" => 6,
            "always" => 6,
            "enrol" => 5,
            "get_image" => 24,
            "watch" => 30,
            _ => 60,
        };
        let q = self.hits.entry((device.to_string(), kind)).or_default();
        while q.front().is_some_and(|t| now.saturating_sub(*t) >= window) {
            q.pop_front();
        }
        if q.len() >= max {
            return false;
        }
        q.push_back(now);
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn permission() -> Need {
        Need { command: Some("npm test".into()), ..Need::new("n1", "s", "permission", "Bash", "Run npm test") }
    }

    #[test]
    fn answer_cannot_pick_always_allow() {
        let n = permission();
        assert_eq!(check_answer(&n, &json!({"choice": "allow_once"})), Ok(Answer::AllowOnce));
        assert_eq!(check_answer(&n, &json!({"choice": "deny"})), Ok(Answer::Deny));
        for bad in [json!({"choice": "always"}), json!({"choice": "allow_always"}), json!({"choice": "remember", "remember": "r1"}), json!({"choice": "option", "option": "Always allow `npm test` in this project"}), json!({})] {
            assert!(check_answer(&n, &bad).is_err(), "{bad}");
        }
        // A remember option riding along is not an answer of its own: it is allow once, nothing more.
        assert_eq!(check_answer(&n, &json!({"choice": "allow_once", "remember": "r1", "always": true})), Ok(Answer::AllowOnce));
        let plan = Need { kind: "plan".into(), ..permission() };
        assert!(check_answer(&plan, &json!({"choice": "option", "option": "acceptEdits"})).is_err());
    }

    #[test]
    fn question_answers_must_be_its_options() {
        let n = Need { kind: "question".into(), questions: vec![QuestionInfo { question: "Which?".into(), options: vec!["A".into(), "B".into()], multi: false, allow_other: false }], ..permission() };
        assert_eq!(check_answer(&n, &json!({"choice": "option", "option": "B"})), Ok(Answer::Picks(vec![vec!["B".into()]])));
        assert!(check_answer(&n, &json!({"choice": "option", "option": "C"})).is_err());
        assert!(check_answer(&n, &json!({"choice": "allow_once"})).is_err());
        assert!(check_answer(&n, &json!({"choice": "answers", "answers": [["A", "B"]]})).is_err());
        assert!(check_answer(&n, &json!({"choice": "answers", "answers": [["free text"]]})).is_err());
    }

    #[test]
    fn start_never_uses_bypass_or_full_access() {
        assert_eq!(start_mode(Cli::Claude, Some("bypassPermissions")), "default");
        assert_eq!(start_mode(Cli::Claude, Some("acceptEdits")), "acceptEdits");
        assert_eq!(start_mode(Cli::Claude, None), "default");
        assert_eq!(start_mode(Cli::Claude, Some("dontAsk")), "default");
        assert_eq!(start_mode(Cli::Codex, Some("danger-full-access")), "untrusted");
        assert_eq!(start_mode(Cli::Codex, Some("never")), "untrusted");
        assert_eq!(start_mode(Cli::Codex, Some("on-request")), "on-request");
        assert_eq!(start_mode(Cli::Codex, Some("")), "untrusted");
    }

    #[test]
    fn start_takes_only_a_known_project_id() {
        let path = "/private/tmp/known";
        let ps = vec![Project { id: project_id(path), name: "known".into(), path: path.into() }];
        let bypass = |_| Some("bypassPermissions".to_string());
        let ok = check_start(&json!({"project": project_id(path), "cli": "claude", "text": "hi"}), &ps, bypass).unwrap();
        assert_eq!((ok.project.path.as_str(), ok.mode), (path, "default"));
        assert_eq!(check_start(&json!({"project": project_id("/elsewhere"), "cli": "claude", "text": "hi"}), &ps, bypass), Err("unknown project".into()));
        assert_eq!(check_start(&json!({"project": path, "cli": "claude", "text": "hi"}), &ps, bypass), Err("unknown project".into()));
        assert!(check_start(&json!({"project": project_id(path), "path": "/etc", "cli": "claude", "text": "hi"}), &ps, bypass).is_err());
        assert!(check_start(&json!({"project": project_id(path), "cwd": path, "cli": "claude", "text": "hi"}), &ps, bypass).is_err());
        assert!(check_start(&json!({"project": project_id(path), "cli": "sh", "text": "hi"}), &ps, bypass).is_err());
        assert!(check_start(&json!({"project": project_id(path), "cli": "claude", "text": "  "}), &ps, bypass).is_err());
    }

    #[test]
    fn notes_and_model_switches_are_narrow() {
        assert_eq!(check_note(&json!({"note": "3f2a-77", "do": "now"})), Ok(NoteAction { note: "3f2a-77".into(), now: true }));
        assert_eq!(check_note(&json!({"note": "3f2a-77", "do": "cancel"})), Ok(NoteAction { note: "3f2a-77".into(), now: false }));
        for bad in [json!({"note": "x", "do": "edit"}), json!({"note": "../x", "do": "now"}), json!({"do": "now"}), json!({"note": "x"})] {
            assert!(check_note(&bad).is_err(), "{bad}");
        }
        let offered = vec!["haiku".to_string(), "sonnet".to_string()];
        assert_eq!(check_set_model(&json!({"model": "haiku"}), &offered), Ok("haiku".into()));
        assert!(check_set_model(&json!({"model": "opus"}), &offered).is_err(), "a model not on the Mac's list");
        assert!(check_set_model(&json!({"model": ""}), &offered).is_err());
        assert!(check_set_model(&json!({"model": "haiku"}), &[]).is_err(), "nothing offered: nothing switches");
        // A mode riding along is never read (there is no field for it in what comes out).
        assert_eq!(check_set_model(&json!({"model": "haiku", "mode": "bypassPermissions", "permission_mode": "bypassPermissions"}), &offered), Ok("haiku".into()));
    }

    #[test]
    fn a_command_older_than_sixty_seconds_is_expired() {
        let now = 1_000_000_000;
        assert!(!expired(now - 59_000, now - 59_000, now));
        assert!(expired(now - 61_000, now - 1_000, now));
        assert!(expired(now - 1_000, now - 61_000, now));
        assert!(expired(now + 61_000, now, now));
    }

    #[test]
    fn rate_limits_per_device_per_minute() {
        let mut l = Limiter::default();
        for i in 0..5 {
            assert!(l.allow("d1", "start", 1000 + i));
        }
        assert!(!l.allow("d1", "start", 2000));
        assert!(l.allow("d2", "start", 2000));
        assert!(l.allow("d1", "start", 61_001));
    }
}
