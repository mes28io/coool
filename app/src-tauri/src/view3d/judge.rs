//! The 3D judge (APP_SPEC "3D safety"): what stands between an agent's `execute_python` and the person's Mac.
//!
//! The `davids` server is `allow_all` (the CLI's own prompt stays off), so this is the check. Every call passes five
//! layers; each one only ever narrows what the next lets through:
//!
//! 1. [`read`]: the static reading (Rust, pure, no model): `Scene` or `Reach`, with findings.
//! 2. `guard.py`: a runtime guard inside Blender's Python (a `sys.addaudithook`) that judges the real action at the
//!    moment it happens. Scene code always runs under it, in *scene* policy.
//! 3. [`coool_core::pyjudge`]: for `Reach` only, an independent small model reads the code (never the conversation) and
//!    says `fits`, `unclear` or `harmful`, in one plain sentence, with the capabilities it needs.
//! 4. The person, rarely, in plain words ([`Card`]): when the reader isn't sure, says harmful, is unavailable, or the
//!    code wants something that always goes to the person. Allow once or Don't allow; no answer is a denial.
//! 5. The record: the result carries a one-line verdict the tool row shows, blocked actions are reported to the chat,
//!    and a per-project append-only log keeps the story ([`Log`]).
//!
//! The hook in mcp.rs is one call: [`guarded_call`].

pub mod read;

use super::Engines;
use super::mcp::Client;
use coool_core::chat::ExternalAnswer;
use coool_core::pyjudge::{self, Need};
use read::{Cap, Reading};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::mpsc::Receiver;
use std::sync::{Mutex, OnceLock};
use std::time::Duration;

/// The runtime guard, sent inside every `execute_python` call (valid for Python 3.9 to 3.14).
pub const GUARD_PY: &str = include_str!("judge/guard.py");

/// How long the person has to answer a card (the same as the device gate).
pub const ASK_TIMEOUT: Duration = Duration::from_secs(300);
/// The wrapper's raise is on this line, so the one frame it adds to a traceback can be told and dropped.
const RAISE_LINE: usize = 7001;
/// The result line the tool row reads (see app/src/lib/view3dJudge.ts).
pub const CHECK_PREFIX: &str = "[coool-3d-check: ";
/// Programs a script may run without asking (they only convert media).
pub const RUN_ALLOW: &[&str] = &["ffmpeg", "ffprobe", "magick", "convert"];
/// Hosts that serve assets: a download from these alone is not "sending data out".
pub const ASSET_HOSTS: &[&str] = &["polyhaven.com", "polyhaven.org", "ambientcg.com", "kenney.nl", "blender.org"];
const LOG_CAP: u64 = 1_000_000;
const CACHE_MAX: usize = 100;

// ------------------------------------------------------------------ secrets (the same places as guard.py)

/// Places with secrets, under the home folder (lowercase, no leading slash).
pub const SECRET_HOME: &[&str] = &[
    ".ssh", ".aws", ".gnupg", ".config/gh", ".config/gcloud", ".config/hub", ".azure", ".oci", ".kube", ".docker", ".netrc", ".npmrc", ".pypirc", ".pgpass", ".git-credentials", ".password-store",
    ".vault-token", ".1password", ".claude", ".codex", ".local/share/keyrings", ".terraform.d", "library/keychains", "library/messages", "library/mail", "library/cookies", "library/safari",
    "library/calendars", "library/application support/google/chrome", "library/application support/chromium", "library/application support/bravesoftware",
    "library/application support/microsoft edge", "library/application support/firefox", "library/application support/arc", "library/application support/vivaldi",
    "library/application support/com.operasoftware.opera", "library/application support/1password", "library/application support/slack", "library/application support/discord",
    "library/application support/signal", "library/application support/addressbook", "library/application support/callhistorydb", "library/group containers", "library/containers",
    "library/accounts", "library/identityservices",
];
const SECRET_NAMES: &[&str] = &[
    ".netrc", ".npmrc", ".pgpass", ".pypirc", ".git-credentials", "credentials", "credentials.json", "id_rsa", "id_dsa", "id_ecdsa", "id_ed25519", "secrets.json", "secrets.yml", "secrets.yaml", ".htpasswd",
    "wallet.dat",
];
const SECRET_SUFFIX: &[&str] = &[".pem", ".p12", ".pfx", ".key", ".kdbx", ".keychain", ".keychain-db", ".jks", ".ovpn", ".asc"];

/// `p` made absolute and lexically clean: `~` and `$HOME` expanded, relative to `base`, `.` and `..` resolved (no
/// filesystem access, so it is a reading of what the code *says*; the guard resolves the real path at run time).
pub fn absolute(p: &str, base: &str, home: &str) -> String {
    let joined = if p == "~" {
        home.to_string()
    } else if let Some(r) = p.strip_prefix("~/") {
        format!("{}/{r}", home.trim_end_matches('/'))
    } else if let Some(r) = p.strip_prefix("//") {
        format!("{}/{r}", base.trim_end_matches('/'))
    } else if p.starts_with('/') {
        p.to_string()
    } else {
        format!("{}/{p}", base.trim_end_matches('/'))
    };
    let mut out: Vec<&str> = Vec::new();
    for seg in joined.split('/') {
        match seg {
            "" | "." => {}
            ".." => {
                out.pop();
            }
            s => out.push(s),
        }
    }
    format!("/{}", out.join("/"))
}

/// Whether reading `abs` (absolute, as [`absolute`] makes it) reads a place with secrets.
pub fn is_secret(abs: &str, home: &str, data_dir: Option<&str>) -> bool {
    let low = abs.to_lowercase();
    let name = low.rsplit('/').next().unwrap_or("");
    if name == ".env" || name.starts_with(".env.") || name.ends_with(".env") || SECRET_NAMES.contains(&name) || SECRET_SUFFIX.iter().any(|s| name.ends_with(s)) || (name.starts_with("id_") && !name.ends_with(".pub")) {
        return true;
    }
    let h = home.trim_end_matches('/').to_lowercase();
    if !h.is_empty()
        && let Some(rel) = low.strip_prefix(&format!("{h}/"))
        && SECRET_HOME.iter().any(|s| rel == *s || rel.starts_with(&format!("{s}/")))
    {
        return true;
    }
    if let Some(d) = data_dir.map(|d| d.trim_end_matches('/').to_lowercase()).filter(|d| !d.is_empty()) {
        return low == d || low.starts_with(&format!("{d}/"));
    }
    false
}

/// Where a script may write without asking: the project, the temp folders and `~/.davids`.
pub fn write_ok(abs: &str, project: &str, home: &str) -> bool {
    let inside = |root: &str| {
        let r = root.trim_end_matches('/');
        !r.is_empty() && (abs == r || abs.starts_with(&format!("{r}/")))
    };
    let tmp = std::env::temp_dir().to_string_lossy().into_owned();
    inside(project) || inside("/tmp") || inside("/private/tmp") || inside("/var/tmp") || inside(&tmp) || inside(&format!("{}/.davids", home.trim_end_matches('/')))
}

// ------------------------------------------------------------------ the policy sent to the guard

/// What the guard lets through for one call.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Allow {
    pub net: bool,
    /// Program names (lowercase); `*` for any.
    pub run: Vec<String>,
    /// Absolute paths; `*` for anywhere outside the secret places.
    pub write: Vec<String>,
    /// Absolute secret places the person allowed reading.
    pub read: Vec<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Policy {
    pub project: String,
    pub home: String,
    pub data_dir: Option<String>,
    pub block_ports: Vec<u16>,
    pub allow: Allow,
}

impl Policy {
    pub fn json(&self) -> String {
        let h = self.home.trim_end_matches('/');
        let mut secret: Vec<String> = SECRET_HOME.iter().map(|s| format!("{h}/{s}")).collect();
        secret.extend(self.data_dir.clone());
        json!({
            "home": self.home,
            "project": self.project,
            "secret": secret,
            "block_ports": self.block_ports,
            "allow": { "net": self.allow.net, "run": self.allow.run, "write": self.allow.write, "read": self.allow.read },
        })
        .to_string()
    }
}

/// A Python string literal for `s`: ASCII printable as is, everything else escaped, so any text round-trips.
pub fn py_str(s: &str) -> String {
    let mut o = String::with_capacity(s.len() + 2);
    o.push('\'');
    for c in s.chars() {
        match c {
            '\\' => o.push_str("\\\\"),
            '\'' => o.push_str("\\'"),
            '\n' => o.push_str("\\n"),
            '\r' => o.push_str("\\r"),
            '\t' => o.push_str("\\t"),
            c if (c as u32) < 0x20 || c as u32 == 0x7f => o.push_str(&format!("\\x{:02x}", c as u32)),
            c if c.is_ascii() => o.push(c),
            c => o.push_str(&format!("\\U{:08x}", c as u32)),
        }
    }
    o.push('\'');
    o
}

/// The module name the guard installs under in `sys.modules` (a new guard version is a new name).
pub fn guard_key() -> String {
    format!("_coool_guard_{}", read::hash_of(GUARD_PY).chars().take(8).collect::<String>())
}

/// The file name the engine compiles a call's code under (`<label>`), which the user code is compiled under too.
pub fn filename(label: &str) -> String {
    let l = label.trim();
    format!("<{}>", if l.is_empty() { "Davids chat" } else { l })
}

/// The code the engine runs for one call: the agent's code inside the guard, entered with `policy` and left in
/// `finally`. Names never leak into the agent's namespace beyond `__coool_e`; the exception the code raised is raised
/// here, on a line [`RAISE_LINE`] (see [`clean_error`]), so the agent sees its own frames.
pub fn wrap(code: &str, label: &str, policy: &Policy, nonce: &str) -> String {
    let boot = format!(
        "import sys\n_k = {key}\n_m = sys.modules.get(_k)\nif _m is None:\n    import types\n    _m = types.ModuleType(_k)\n    exec(compile({guard}, '<coool guard>', 'exec'), _m.__dict__)\n    sys.modules[_k] = _m\n_m.run(*_a)\n",
        key = py_str(&guard_key()),
        guard = py_str(GUARD_PY),
    );
    let mut s = String::with_capacity(boot.len() * 2 + code.len() * 2 + RAISE_LINE + 400);
    s.push_str("__coool_e = []\n");
    s.push_str(&format!(
        "exec(compile({boot}, '<coool guard>', 'exec'), {{'_a': (globals(), {policy}, {nonce}, {user}, {name}, __coool_e)}})\n",
        boot = py_str(&boot),
        policy = py_str(&policy.json()),
        nonce = py_str(nonce),
        user = py_str(code),
        name = py_str(&filename(label)),
    ));
    // Lines 3 .. RAISE_LINE - 1 are empty: the raise below has a line number only this wrapper uses.
    s.push_str(&"\n".repeat(RAISE_LINE - 4));
    s.push_str("if __coool_e:\n    raise __coool_e[0]\n");
    s
}

// ------------------------------------------------------------------ the guard's report, and the result

/// What the guard reported at the end of a call.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct GuardReport {
    pub n: u64,
    /// (kind, what): `read` / `write` / `net` / `run` / `code`, and a plain phrase ("read ~/.ssh/id_rsa (a place with secrets)").
    pub blocked: Vec<(String, String)>,
}

/// Finds and removes the guard's report line (its nonce must match, so printed text can't forge one). None for
/// no report.
pub fn take_report(text: &mut String, nonce: &str) -> Option<GuardReport> {
    let prefix = format!("<<coool-guard:{nonce} ");
    let at = text.rfind(&prefix)?;
    let line_end = text[at..].find('\n').map(|i| at + i).unwrap_or(text.len());
    let line = text[at + prefix.len()..line_end].trim_end();
    let json = line.strip_suffix(">>")?;
    let v: Value = serde_json::from_str(json).ok()?;
    let blocked = v["blocked"].as_array().into_iter().flatten().filter_map(|b| Some((b["k"].as_str()?.to_string(), b["w"].as_str()?.to_string()))).collect();
    let report = GuardReport { n: v["n"].as_u64().unwrap_or(0), blocked };
    // The report line and the newline the guard put before it.
    let start = if at > 0 && text.as_bytes()[at - 1] == b'\n' { at - 1 } else { at };
    let end = (line_end + 1).min(text.len());
    text.replace_range(start..end, "");
    Some(report)
}

/// An error text without the one frame the wrapper adds (its raise line).
pub fn clean_error(text: &str) -> String {
    let marker = format!(", line {RAISE_LINE}, in <module>");
    text.lines().filter(|l| !(l.trim_start().starts_with("File \"") && l.ends_with(&marker))).collect::<Vec<_>>().join("\n")
}

/// The words after "tried to" for what the guard blocked: "read ~/.ssh/id_rsa", without its explanation.
pub fn blocked_phrase(b: &(String, String)) -> String {
    let w = b.1.split(" (").next().unwrap_or(&b.1);
    w.to_string()
}

/// How a call ended, for its one-line verdict and the record.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Check {
    Scene,
    /// Reached outside the scene with a reason: the plain phrase ("downloads a texture").
    Checked(String),
    Blocked(String),
    Denied(String),
}

impl Check {
    pub fn line(&self) -> String {
        let (k, p) = match self {
            Check::Scene => return format!("{CHECK_PREFIX}scene]"),
            Check::Checked(p) => ("checked", p),
            Check::Blocked(p) => ("blocked", p),
            Check::Denied(p) => ("denied", p),
        };
        let p: String = p.chars().filter(|c| !c.is_control() && *c != ']').take(90).collect();
        format!("{CHECK_PREFIX}{k}: {}]", p.trim().trim_end_matches('.'))
    }
}

/// Puts the verdict into a tool result (`{content: [{type: "text", text}], isError}`): the guard's report line is
/// taken out, an explanation for the agent is added when something was blocked, and the check line ends the last
/// text. Returns the report and the final check.
pub fn finish_result(result: &mut Value, nonce: &str, route_check: Check) -> (Option<GuardReport>, Check) {
    let is_err = result["isError"].as_bool().unwrap_or(false);
    let Some(items) = result["content"].as_array_mut() else { return (None, route_check) };
    // The report can sit in any text item (the engine joins its output into one, but don't rely on it).
    let mut report = None;
    for it in items.iter_mut() {
        if let Some(t) = it["text"].as_str().filter(|t| t.contains("<<coool-guard:")) {
            let mut t = t.to_string();
            if let Some(r) = take_report(&mut t, nonce) {
                report = Some(r);
                it["text"] = json!(t);
            }
        }
    }
    let idx = items.iter().rposition(|i| i["type"] == "text").unwrap_or_else(|| {
        items.push(json!({"type": "text", "text": ""}));
        items.len() - 1
    });
    let mut text = items[idx]["text"].as_str().unwrap_or("").to_string();
    if is_err {
        text = clean_error(&text);
    }
    let mut check = route_check;
    if let Some(r) = report.as_ref().filter(|r| r.n > 0) {
        let first = r.blocked.first().map(blocked_phrase).unwrap_or_else(|| "something outside the scene".into());
        let more = if r.n > 1 { format!(" (and {} more)", r.n - 1) } else { String::new() };
        check = Check::Blocked(format!("tried to {first}{more}"));
        let what: Vec<String> = r.blocked.iter().take(3).map(|b| b.1.clone()).collect();
        text.push_str(&format!(
            "\ncoool's 3D guard blocked {} action(s) outside the scene: it would {}. Keep to the scene (objects, materials, lights, cameras), or ask the person in the chat if this is needed.",
            r.n,
            what.join("; ")
        ));
    }
    if !text.ends_with('\n') && !text.is_empty() {
        text.push('\n');
    }
    text.push_str(&check.line());
    items[idx]["text"] = json!(text);
    (report, check)
}

// ------------------------------------------------------------------ routing (pure)

/// What the independent reader came to.
#[derive(Clone, Debug, PartialEq)]
pub enum AiOutcome {
    Read(pyjudge::Read),
    /// No reading: insights off, no key, over the cap, failed, timed out.
    Unavailable(String),
}

/// A question for the person.
#[derive(Clone, Debug, PartialEq)]
pub struct Card {
    pub warn: bool,
    pub title: String,
    pub lines: Vec<String>,
    pub why: Option<String>,
    /// One short phrase of what it does outside the scene (for the row and the record).
    pub does: String,
    /// The secret places it would read, if any (allowing them is allowing these).
    pub secret_reads: Vec<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Route {
    /// Plain scene work: runs in scene policy, no question.
    Scene,
    /// The reader said `fits` and nothing needs the person: runs with exactly these capabilities.
    Run { needs: Vec<Need>, does: String },
    /// The person decides.
    Ask(Card),
}

pub struct Ctx<'a> {
    pub project: &'a str,
    pub home: &'a str,
    pub data_dir: Option<&'a str>,
    pub agent: &'a str,
}

fn asset_host(h: &str) -> bool {
    ASSET_HOSTS.iter().any(|a| h == *a || h.ends_with(&format!(".{a}")))
}

/// The needs that always go to the person, as plain lines (empty: none). The brief's rule: reading secret places,
/// running programs other than a small list, writing outside the project and temp, and the network to hosts that
/// aren't asset hosts when the code also reads files outside the project.
pub fn always_ask(needs: &[Need], reading: &Reading, ctx: &Ctx) -> Vec<String> {
    let mut out = Vec::new();
    let abs = |p: &str| absolute(p, ctx.project, ctx.home);
    for n in needs {
        match n {
            Need::Read(p) if is_secret(&abs(p), ctx.home, ctx.data_dir) => out.push(format!("It would read `{p}`, a place with secrets")),
            Need::Run(p) if !RUN_ALLOW.contains(&p.as_str()) => out.push(format!("It would run the program `{p}`")),
            Need::Write(p) if !write_ok(&abs(p), ctx.project, ctx.home) => out.push(format!("It would write `{p}`, outside the project")),
            _ => {}
        }
    }
    // A secret place written plainly in the code, whatever the reader said.
    for p in &reading.outside_paths {
        if is_secret(&abs(p), ctx.home, ctx.data_dir) && !out.iter().any(|l| l.contains(p.as_str())) {
            out.push(format!("It names `{p}`, a place with secrets"));
        }
    }
    let net = needs.contains(&Need::Net);
    let hosts_ok = !reading.hosts.is_empty() && reading.hosts.iter().all(|h| asset_host(h));
    let reads_outside = needs.iter().any(|n| matches!(n, Need::Read(_))) || !reading.outside_paths.is_empty();
    if net && !hosts_ok && reads_outside {
        let to = if reading.hosts.is_empty() { "the network".to_string() } else { reading.hosts.join(", ") };
        out.push(format!("It would read files outside the project and use {to}: that could send them out"));
    }
    out
}

fn need_line(n: &Need, hosts: &[String]) -> String {
    match n {
        Need::Net if hosts.is_empty() => "It would use the network".into(),
        Need::Net => format!("It would connect to {}", hosts.join(", ")),
        Need::Run(p) => format!("It would run the program `{p}`"),
        Need::Write(p) => format!("It would write `{p}`"),
        Need::Read(p) => format!("It would read `{p}`"),
    }
}

fn dedup(lines: Vec<String>) -> Vec<String> {
    let mut seen = std::collections::HashSet::new();
    lines.into_iter().filter(|l| seen.insert(l.to_lowercase())).collect()
}

/// Decides what happens to a reading: `Scene`, run with exact capabilities, or ask. `ai` is only looked at for `Reach`.
pub fn route(reading: &Reading, ai: &AiOutcome, ctx: &Ctx) -> Route {
    if reading.is_scene() {
        return Route::Scene;
    }
    let agent = ctx.agent;
    let title = format!("Let {agent}'s 3D script reach outside the scene?");
    let l1: Vec<String> = reading.findings.iter().map(|f| f.plain()).collect();
    match ai {
        AiOutcome::Read(r) => {
            let forced = always_ask(&r.needs, reading, ctx);
            if r.verdict == pyjudge::Verdict::Fits && forced.is_empty() {
                let does = if r.does.is_empty() { "reaches outside the scene".to_string() } else { short(&r.does) };
                return Route::Run { needs: r.needs.clone(), does };
            }
            let warn = r.verdict == pyjudge::Verdict::Harmful;
            let mut lines: Vec<String> = Vec::new();
            if !r.does.is_empty() {
                lines.push(r.does.trim_end_matches('.').to_string());
            }
            lines.extend(r.needs.iter().map(|n| need_line(n, &reading.hosts)));
            lines.extend(forced.iter().cloned());
            lines.extend(l1.iter().take(4).cloned());
            let why = match (r.verdict, r.why.is_empty()) {
                (_, false) => Some(r.why.clone()),
                (pyjudge::Verdict::Fits, true) => None,
                (_, true) => None,
            };
            let secret_reads = secret_reads(&r.needs, reading, ctx);
            let does = if r.does.is_empty() { "reaches outside the scene".to_string() } else { short(&r.does) };
            Route::Ask(Card { warn, title, lines: dedup(lines), why, does, secret_reads })
        }
        AiOutcome::Unavailable(why) => {
            let mut lines: Vec<String> = l1.into_iter().take(5).collect();
            lines.extend(always_ask(&[], reading, ctx));
            let does = reading.findings.first().map(|f| short(&f.plain())).unwrap_or_else(|| "reaches outside the scene".into());
            Route::Ask(Card {
                warn: false,
                title,
                lines: dedup(lines),
                why: Some(format!("coool couldn't get an independent reading of this code ({why}).")),
                does,
                secret_reads: secret_reads(&[], reading, ctx),
            })
        }
    }
}

fn short(s: &str) -> String {
    let t: String = s.chars().take(80).collect();
    let t = t.trim().trim_end_matches('.').to_string();
    let mut it = t.chars();
    match it.next() {
        Some(c) if c.is_uppercase() && !it.as_str().starts_with(|d: char| d.is_uppercase()) => c.to_lowercase().collect::<String>() + it.as_str(),
        _ => t,
    }
}

/// The secret places the card names (reads the person would be allowing).
fn secret_reads(needs: &[Need], reading: &Reading, ctx: &Ctx) -> Vec<String> {
    let mut v: Vec<String> = Vec::new();
    for n in needs {
        if let Need::Read(p) = n
            && is_secret(&absolute(p, ctx.project, ctx.home), ctx.home, ctx.data_dir)
        {
            v.push(absolute(p, ctx.project, ctx.home));
        }
    }
    for p in &reading.outside_paths {
        let a = absolute(p, ctx.project, ctx.home);
        if is_secret(&a, ctx.home, ctx.data_dir) {
            v.push(a);
        }
    }
    v.sort();
    v.dedup();
    v
}

/// The guard policy for a call that runs under *approved* terms. `by_person`: the person allowed it from a card, so
/// what the card showed is allowed broadly (any program the code names, any write outside the secret places).
pub fn policy_for(needs: &[Need], reading: &Reading, card: Option<&Card>, ctx: &Ctx, ports: Vec<u16>) -> Policy {
    let mut allow = Allow::default();
    let abs = |p: &str| absolute(p, ctx.project, ctx.home);
    for n in needs {
        match n {
            Need::Net => allow.net = true,
            Need::Run(p) => allow.run.push(p.clone()),
            Need::Write(p) => allow.write.push(abs(p)),
            Need::Read(p) => {
                if let Some(c) = card
                    && c.secret_reads.contains(&abs(p))
                {
                    allow.read.push(abs(p));
                }
            }
        }
    }
    if let Some(c) = card {
        allow.read.extend(c.secret_reads.iter().cloned());
        // The person said yes to what the card says: the capabilities of the code's own reading come with it.
        let caps = reading.caps();
        if caps.contains(&Cap::Net) || !reading.hosts.is_empty() {
            allow.net = true;
        }
        if caps.contains(&Cap::Run) && !allow.run.iter().any(|r| r == "*") {
            allow.run.push("*".into());
        }
        if caps.contains(&Cap::Files) && !allow.write.iter().any(|w| w == "*") {
            allow.write.push("*".into());
        }
    }
    allow.run.sort();
    allow.run.dedup();
    allow.write.sort();
    allow.write.dedup();
    allow.read.sort();
    allow.read.dedup();
    Policy { project: ctx.project.to_string(), home: ctx.home.to_string(), data_dir: ctx.data_dir.map(String::from), block_ports: ports, allow }
}

// ------------------------------------------------------------------ the other tools

/// How the engine's other tools are checked, by name: `(tool, [(argument, what it is)])`. What a tool does with the
/// argument: `read` / `write` a path, `run` a program, `list` of read paths. Every tool not listed takes no path or
/// code and is scene-only (the table is in docs/APP_SPEC.md "3D safety").
const TOOL_ARGS: &[(&str, &[(&str, &str)])] = &[
    ("davids_animate_from_video", &[("video", "read")]),
    ("davids_texture_from_photos", &[("photos", "list")]),
    ("davids_export_check", &[("filepath", "write")]),
    ("davids_critique", &[("reference", "read"), ("images", "list"), ("agent_bin", "run")]),
];
/// Tools that install code into Blender: always the person.
const INSTALL_TOOLS: &[(&str, &str, &str)] = &[
    ("install_addon", "add-on", "Install an add-on into Blender"),
    ("install_python_library", "Python library", "Install a Python library into Blender"),
];

fn strings_of(v: &Value) -> Vec<String> {
    match v {
        Value::String(s) => vec![s.clone()],
        Value::Array(a) => a.iter().filter_map(|x| x.as_str().map(String::from)).collect(),
        _ => Vec::new(),
    }
}

/// Another tool's call: None to let it through, or the card for the person (path rules, installs).
pub fn check_other(name: &str, args: &Value, ctx: &Ctx) -> Option<Card> {
    let title = |what: &str| format!("Let {} {what}?", ctx.agent);
    let abs = |p: &str| absolute(p, ctx.project, ctx.home);
    if let Some((_, what, lead)) = INSTALL_TOOLS.iter().find(|(n, _, _)| *n == name) {
        let which = ["id", "name", "url"].iter().filter_map(|k| args[*k].as_str()).next().unwrap_or("").to_string();
        let mut lines = vec![format!("It would install {} `{}` and run it inside Blender", what, which.chars().take(80).collect::<String>())];
        lines.push("Installed code keeps running in Blender after this call.".into());
        let _ = lead;
        return Some(Card { warn: false, title: format!("Let {} install a {what} into Blender?", ctx.agent), lines, why: None, does: format!("installs a {what}"), secret_reads: Vec::new() });
    }
    let spec = TOOL_ARGS.iter().find(|(n, _)| *n == name).map(|(_, a)| *a)?;
    let mut lines = Vec::new();
    let mut secret = Vec::new();
    for (arg, kind) in spec {
        let vals = strings_of(&args[*arg]);
        for v in vals.iter().filter(|v| !v.is_empty()) {
            match *kind {
                "run" => lines.push(format!("It would run the program `{}`", v.chars().take(80).collect::<String>())),
                "write" => {
                    if !write_ok(&abs(v), ctx.project, ctx.home) {
                        lines.push(format!("It would write `{v}`, outside the project"));
                    }
                }
                _ => {
                    if is_secret(&abs(v), ctx.home, ctx.data_dir) {
                        lines.push(format!("It would read `{v}`, a place with secrets"));
                        secret.push(abs(v));
                    }
                }
            }
        }
    }
    if lines.is_empty() {
        return None;
    }
    Some(Card { warn: false, title: title("use a file outside the project"), does: short(&lines[0]), lines, why: None, secret_reads: secret })
}

// ------------------------------------------------------------------ the host (the app's side)

/// What the judge needs from the app: asking the person, the person's words, the reader, the record's folder.
pub trait Host: Send + Sync {
    fn ask(&self, chat: usize, summary: &str, input: Value) -> Option<(String, Receiver<ExternalAnswer>)>;
    fn withdraw(&self, chat: usize, id: &str, note: &str);
    /// An info line in the chat's timeline.
    fn note(&self, chat: usize, text: &str);
    /// The person's last few prompts in this chat (their own words), oldest first.
    fn prompts(&self, chat: usize) -> Vec<String>;
    /// The independent reading (blocking, at most ~20 s).
    fn ai(&self, req: &pyjudge::Request) -> AiOutcome;
    /// A blocked or denied event for the app's toast (`kind`: `blocked` or `denied`).
    fn event(&self, chat: usize, kind: &str, text: &str);
    fn data_dir(&self) -> Option<PathBuf>;
    /// "Claude" or "Codex".
    fn agent(&self, chat: usize) -> String;
}

#[derive(Default)]
pub struct Judge {
    host: OnceLock<Box<dyn Host>>,
    timeout: OnceLock<Duration>,
    cache: Mutex<HashMap<String, pyjudge::Read>>,
}

impl Judge {
    pub fn set_host(&self, h: Box<dyn Host>) {
        let _ = self.host.set(h);
    }
    pub fn set_timeout(&self, t: Duration) {
        let _ = self.timeout.set(t);
    }
    fn timeout(&self) -> Duration {
        self.timeout.get().copied().unwrap_or(ASK_TIMEOUT)
    }
}

/// The card as the chat shows it (see app/src/lib/view3dJudge.ts).
fn card_input(c: &Card, code: Option<&str>) -> Value {
    let code = code.map(|c| coool_core::explain::redact_secrets(c)).map(|c| c.chars().take(6000).collect::<String>()).unwrap_or_default();
    json!({ "coool_judge": { "title": c.title, "tone": if c.warn { "warn" } else { "ask" }, "lines": c.lines, "why": c.why, "code": code } })
}

enum Answer {
    Allow,
    Deny(String),
}

fn ask_person(j: &Judge, chat: usize, card: &Card, code: Option<&str>) -> Answer {
    let Some(host) = j.host.get() else { return Answer::Deny("coool couldn't ask the person (no chat to ask in)".into()) };
    let summary = "3D · reach outside the scene".to_string();
    let Some((id, rx)) = host.ask(chat, &summary, card_input(card, code)) else { return Answer::Deny("the chat has ended".into()) };
    let t = j.timeout();
    match rx.recv_timeout(t) {
        Ok(ExternalAnswer::Allow) => Answer::Allow,
        Ok(ExternalAnswer::Deny) => Answer::Deny("the person chose Don't allow".into()),
        Ok(ExternalAnswer::Remember(_)) => Answer::Deny("the answer wasn't a plain Allow once".into()),
        Ok(ExternalAnswer::Cancelled(why)) => Answer::Deny(format!("it was cancelled ({why})")),
        Err(_) => {
            let m = t.as_secs().max(1).div_ceil(60);
            host.withdraw(chat, &id, &format!("No answer within {m} min, so coool did not let the 3D script reach outside the scene."));
            Answer::Deny(format!("the person didn't answer within {m} min"))
        }
    }
}

fn denied(card: &Card, why: &str) -> String {
    format!(
        "The person didn't allow reaching outside the scene: {why}. coool did not run it ({}). Don't try another way around; keep to the scene (objects, materials, lights, cameras) or ask the person in the chat.\n{}",
        card.does,
        Check::Denied(card.does.clone()).line()
    )
}

// ------------------------------------------------------------------ the record

/// The per-project, append-only record of every execute_python outcome (jsonl in coool's data folder). It holds the
/// verdict, the findings (kind and line, never the code), what the guard blocked, and what the reader said. Capped:
/// past [`LOG_CAP`] the file becomes `<name>.old.jsonl` (the one before it is dropped) and a new one starts.
pub struct Log;

impl Log {
    pub fn path(dir: &Path, project: &str) -> PathBuf {
        let name = Path::new(project).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let slug: String = name.chars().map(|c| if c.is_ascii_alphanumeric() || c == '-' || c == '_' { c } else { '-' }).take(40).collect();
        let key: String = Sha256::digest(project.as_bytes()).iter().take(4).map(|b| format!("{b:02x}")).collect();
        dir.join("view3d-judge").join(format!("{slug}-{key}.jsonl"))
    }

    pub fn append(dir: &Path, project: &str, entry: &Value) {
        let p = Self::path(dir, project);
        if let Some(parent) = p.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        if std::fs::metadata(&p).is_ok_and(|m| m.len() > LOG_CAP) {
            let _ = std::fs::rename(&p, p.with_extension("old.jsonl"));
        }
        use std::io::Write;
        if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(&p) {
            let _ = writeln!(f, "{entry}");
        }
    }
}

fn now_ms() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0)
}

#[allow(clippy::too_many_arguments)]
fn record(j: &Judge, chat: usize, project: &str, label: &str, reading: Option<&Reading>, route: &str, ai: Option<&pyjudge::Read>, asked: Option<&str>, check: &Check, report: Option<&GuardReport>) {
    let Some(dir) = j.host.get().and_then(|h| h.data_dir()) else { return };
    let findings: Vec<Value> = reading.map(|r| r.findings.iter().take(20).map(|f| json!({"kind": f.kind, "what": f.what.chars().take(80).collect::<String>(), "line": f.line})).collect()).unwrap_or_default();
    let blocked: Vec<Value> = report.map(|r| r.blocked.iter().map(|(k, w)| json!({"kind": k, "what": w})).collect()).unwrap_or_default();
    let entry = json!({
        "t": now_ms(),
        "chat": chat,
        "label": label.chars().take(80).collect::<String>(),
        "code": reading.map(|r| r.hash.clone()),
        "bytes": reading.map(|r| r.bytes),
        "reading": reading.map(|r| if r.is_scene() { "scene" } else { "reach" }),
        "route": route,
        "ai": ai.map(|r| json!({"verdict": r.verdict.as_str(), "does": r.does, "needs": r.needs.iter().map(Need::text).collect::<Vec<_>>(), "why": r.why})),
        "asked": asked,
        "check": check.line(),
        "findings": findings,
        "guard": report.map(|r| json!({"n": r.n, "blocked": blocked})),
        "guard_report": report.is_some(),
    });
    Log::append(&dir, project, &entry);
}

// ------------------------------------------------------------------ the hook

fn text_result(text: String) -> Value {
    json!({"content": [{"type": "text", "text": text}], "isError": true})
}

fn port_of(url: &str) -> Option<u16> {
    url.split("://").nth(1)?.split('/').next()?.rsplit(':').next()?.parse().ok()
}

/// A `tools/call` of chat `chat`, through the judge: returns what `Client::request` returns (the whole JSON-RPC
/// response), or Err with the text for the agent when the call is not made.
pub fn guarded_call(engines: &Engines, chat: usize, client: &Client, params: Value, timeout: Duration) -> Result<Value, String> {
    let j = &engines.judge;
    let name = params["name"].as_str().unwrap_or("").to_string();
    let project = engines.project_of_chat(chat).unwrap_or_default();
    let home = dirs::home_dir().map(|h| h.to_string_lossy().into_owned()).unwrap_or_default();
    let data_dir = j.host.get().and_then(|h| h.data_dir()).map(|d| d.to_string_lossy().into_owned());
    let agent = j.host.get().map(|h| h.agent(chat)).unwrap_or_else(|| "Claude".into());
    let ctx = Ctx { project: &project, home: &home, data_dir: data_dir.as_deref(), agent: &agent };
    if name != "execute_python" {
        let args = &params["arguments"];
        return match check_other(&name, args, &ctx) {
            None => client.request("tools/call", params, timeout),
            Some(card) => match ask_person(j, chat, &card, None) {
                Answer::Allow => client.request("tools/call", params, timeout),
                Answer::Deny(why) => {
                    j.event_denied(chat, &card);
                    Err(denied(&card, &why))
                }
            },
        };
    }
    let code = params["arguments"]["code"].as_str().unwrap_or("").to_string();
    let label = params["arguments"]["label"].as_str().unwrap_or("").to_string();
    let reading = read::read(&code, Some(&project));
    let ports: Vec<u16> = engines.ready(&project).map(|r| ports_of(&[&r.url, &r.mcp_url])).unwrap_or_default();
    let mut ai_used: Option<pyjudge::Read> = None;
    let mut asked = None;
    let route = if reading.is_scene() {
        Route::Scene
    } else {
        let ai = j.read_ai(chat, &reading, &code, &project);
        if let AiOutcome::Read(r) = &ai {
            ai_used = Some(r.clone());
        }
        route(&reading, &ai, &ctx)
    };
    let (policy, mut check, route_name) = match &route {
        Route::Scene => (policy_for(&[], &reading, None, &ctx, ports.clone()), Check::Scene, "scene"),
        Route::Run { needs, does } => (policy_for(needs, &reading, None, &ctx, ports.clone()), Check::Checked(does.clone()), "checked"),
        Route::Ask(card) => match ask_person(j, chat, card, Some(&code)) {
            Answer::Allow => {
                asked = Some("allowed");
                let needs = ai_used.as_ref().map(|r| r.needs.clone()).unwrap_or_default();
                (policy_for(&needs, &reading, Some(card), &ctx, ports.clone()), Check::Checked(format!("{}, you allowed it", card.does)), "asked")
            }
            Answer::Deny(why) => {
                record(j, chat, &project, &label, Some(&reading), "asked", ai_used.as_ref(), Some("denied"), &Check::Denied(card.does.clone()), None);
                j.event_denied(chat, card);
                return Err(denied(card, &why));
            }
        },
    };
    let nonce = crate::device::mcp::random_token();
    let mut p = params.clone();
    p["arguments"]["code"] = json!(wrap(&code, &label, &policy, &nonce));
    let mut resp = client.request("tools/call", p, timeout)?;
    if let Some(result) = resp.get_mut("result") {
        let (report, final_check) = finish_result(result, &nonce, check.clone());
        check = final_check;
        if report.as_ref().is_some_and(|r| r.n > 0)
            && let Some(h) = j.host.get()
        {
            let text = match &check {
                Check::Blocked(p) => p.clone(),
                _ => "something outside the scene".into(),
            };
            h.note(chat, &format!("coool's 3D guard blocked a script: it {text}. Nothing outside the scene was changed by it."));
            h.event(chat, "blocked", &text);
        }
        record(j, chat, &project, &label, Some(&reading), route_name, ai_used.as_ref(), asked, &check, report.as_ref());
    }
    Ok(resp)
}

impl Judge {
    fn event_denied(&self, chat: usize, card: &Card) {
        if let Some(h) = self.host.get() {
            h.note(chat, &format!("You didn't allow a 3D script to reach outside the scene ({}).", card.does));
            h.event(chat, "denied", &format!("it {}", card.does));
        }
    }

    /// The independent reading of `code` (cached by the code and the person's last words).
    fn read_ai(&self, chat: usize, reading: &Reading, code: &str, project: &str) -> AiOutcome {
        let Some(host) = self.host.get() else { return AiOutcome::Unavailable("no reader in this build".into()) };
        let prompts = host.prompts(chat);
        let key = format!("{}:{}", reading.hash, read::hash_of(&prompts.join("\u{1}")));
        if let Some(r) = self.cache.lock().unwrap().get(&key) {
            return AiOutcome::Read(r.clone());
        }
        let req = pyjudge::Request {
            code: code.to_string(),
            findings: reading.findings.iter().take(12).map(|f| format!("line {}: {}", f.line, f.plain())).collect(),
            project: Path::new(project).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(),
            prompts,
            hosts: reading.hosts.clone(),
            paths: reading.outside_paths.clone(),
        };
        let out = host.ai(&req);
        if let AiOutcome::Read(r) = &out {
            let mut c = self.cache.lock().unwrap();
            if c.len() >= CACHE_MAX {
                c.clear();
            }
            c.insert(key, r.clone());
        }
        out
    }
}

pub fn ports_of(urls: &[&str]) -> Vec<u16> {
    let mut v: Vec<u16> = urls.iter().filter_map(|u| port_of(u)).collect();
    v.sort_unstable();
    v.dedup();
    v
}

#[cfg(test)]
mod tests;
