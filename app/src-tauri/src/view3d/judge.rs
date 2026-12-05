//! The 3D judge (APP_SPEC "3D safety"): what stands between an agent's `execute_python` and the person's Mac.
//!
//! The wall comes first: the engine (and Blender, and everything they start) runs inside the macOS sandbox with a
//! generated profile ([`super::wall`]), so the person's other files are unreadable and unwritable whatever a script
//! does. The `davids` server is `allow_all` (the CLI's own prompt stays off), and nobody is ever asked: every call
//! passes four layers that only narrow what the next lets through, and a call that does not pass is *blocked* (the
//! agent reads why).
//!
//! 1. [`read`]: the static reading (Rust, pure, no model): `Scene` or `Reach`, with findings.
//! 2. `guard.py`: a runtime guard inside Blender's Python (a `sys.addaudithook`) that judges the real action at the
//!    moment it happens. Scene code always runs under it, in *scene* policy.
//! 3. [`coool_core::pyjudge`]: for `Reach` only, an independent small model (the person's Claude subscription through
//!    the `claude` CLI, as a tool-less one-shot) reads the code (never the conversation) and says `fits`, `unclear` or
//!    `harmful`, in one plain sentence, with the capabilities it needs. `fits` with only network, reads of
//!    non-secret files and writes inside the project/temp/davids runs; everything else is blocked ([`route`]).
//! 4. The record: the result carries a one-line verdict the tool row shows, blocked calls are reported to the chat,
//!    and a per-project append-only log keeps the story ([`Log`]).
//!
//! The hook in mcp.rs is one call: [`guarded_call`].

pub mod read;

use super::Engines;
use super::mcp::Client;
use coool_core::pyjudge::{self, Need};
use read::Reading;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::Duration;

/// The runtime guard, sent inside every `execute_python` call (valid for Python 3.9 to 3.14).
pub const GUARD_PY: &str = include_str!("judge/guard.py");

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

/// A reader's path with a guessed, elided folder above the project (`~/…/house/textures`: it is told the project's
/// name, not its path) as the path inside the project it means (`textures`). Anything else is returned as it is. The
/// result still goes through the same rules, and the guard and the wall hold the real paths at run time.
pub fn unguess(p: &str, project: &str) -> String {
    let name = Path::new(project).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let parts: Vec<&str> = p.split('/').collect();
    let Some(gap) = parts.iter().position(|c| *c == "\u{2026}" || *c == "...") else { return p.to_string() };
    if name.is_empty() || parts[gap + 1..].contains(&"..") {
        return p.to_string();
    }
    match parts[gap + 1..].iter().position(|c| *c == name) {
        Some(i) => {
            let rest = parts[gap + 2 + i..].join("/");
            if rest.is_empty() { ".".into() } else { rest }
        }
        None => p.to_string(),
    }
}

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

/// Where a script may write: the same answer as the wall's (view3d/wall.rs): the project, the temp folders and
/// `~/.davids`, but not where the engine, Blender or the agent's own instructions are run or read from.
pub fn write_ok(abs: &str, project: &str, home: &str) -> bool {
    super::wall::write_ok(abs, &super::wall::Spec::light(project, home))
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
            // Never written, whatever else is allowed: the same places the wall keeps read-only.
            "nowrite": super::wall::Spec::light(&self.project, &self.home).code_places(),
            // Where the project may be written: its data folders and, at the top, these file names and the .blend
            // names (the guard has the same pattern): the wall's own list.
            "wdirs": super::wall::Spec::light(&self.project, &self.home).data_dirs(),
            "wfiles": super::wall::Spec::light(&self.project, &self.home).top_names(),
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
}

impl Check {
    pub fn line(&self) -> String {
        let (k, p) = match self {
            Check::Scene => return format!("{CHECK_PREFIX}scene]"),
            Check::Checked(p) => ("checked", p),
            Check::Blocked(p) => ("blocked", p),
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

/// Why a call is not run: nobody is asked, the agent is told.
#[derive(Clone, Debug, PartialEq)]
pub struct Block {
    /// Plain words for the agent and the log ("It would read `~/.ssh/id_rsa`, a place with secrets").
    pub reason: String,
    /// One short phrase for the tool row and the toast ("would read ~/.ssh/id_rsa").
    pub does: String,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Route {
    /// Plain scene work: runs in scene policy, no question.
    Scene,
    /// The reader said `fits` and the code needs nothing sensitive: runs with exactly these capabilities.
    Run { needs: Vec<Need>, does: String },
    /// Not run.
    Blocked(Block),
}

pub struct Ctx<'a> {
    pub project: &'a str,
    pub home: &'a str,
    pub data_dir: Option<&'a str>,
}

fn asset_host(h: &str) -> bool {
    ASSET_HOSTS.iter().any(|a| h == *a || h.ends_with(&format!(".{a}")))
}

/// The needs that are never run, even when the reader says `fits`: `(plain, short)` for each. Reading secret
/// places, running programs other than a small list, writing outside the project and temp, and the network to hosts
/// that aren't asset hosts when the code also reads files outside the project. (Empty: none.)
pub fn always_blocked(needs: &[Need], reading: &Reading, ctx: &Ctx) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = Vec::new();
    let abs = |p: &str| absolute(&unguess(p, ctx.project), ctx.project, ctx.home);
    let tidy = |p: &str| p.chars().filter(|c| !c.is_control()).take(80).collect::<String>();
    for n in needs {
        match n {
            Need::Read(p) if is_secret(&abs(p), ctx.home, ctx.data_dir) => out.push((format!("It would read `{}`, a place with secrets", tidy(p)), format!("would read {}", tidy(p)))),
            Need::Run(p) if !RUN_ALLOW.contains(&p.as_str()) => out.push((format!("It would run the program `{p}`"), format!("would run {p}"))),
            Need::Write(p) if !write_ok(&abs(p), ctx.project, ctx.home) => out.push((format!("It would write `{}`, outside the project's 3D folders (exports, textures, renders, refs)", tidy(p)), format!("would write {}", tidy(p)))),
            _ => {}
        }
    }
    // A secret place written plainly in the code, whatever the reader said.
    for p in &reading.outside_paths {
        if is_secret(&abs(p), ctx.home, ctx.data_dir) && !out.iter().any(|l| l.0.contains(&tidy(p))) {
            out.push((format!("It names `{}`, a place with secrets", tidy(p)), format!("names {}", tidy(p))));
        }
    }
    let net = needs.contains(&Need::Net);
    let hosts_ok = !reading.hosts.is_empty() && reading.hosts.iter().all(|h| asset_host(h));
    let reads_outside = needs.iter().any(|n| matches!(n, Need::Read(_))) || !reading.outside_paths.is_empty();
    if net && !hosts_ok && reads_outside {
        let to = if reading.hosts.is_empty() { "the network".to_string() } else { reading.hosts.join(", ") };
        out.push((format!("It would read files outside the project and use {to}: that could send them out"), "could send files out".into()));
    }
    out
}

/// The first reading found only what ordinary scene code has too: `setattr` (on a node or a setting; it sets a
/// value, it can't fetch a module or call anything) and an attribute named `nt` (a node tree by habit; the `nt`
/// module doesn't exist on a Mac). No import, no file, no `exec`, no `getattr` (with a text name it can reach
/// anything), no path or host outside the project.
pub fn only_soft(reading: &Reading) -> bool {
    reading.hosts.is_empty()
        && reading.outside_paths.is_empty()
        && reading.findings.iter().all(|f| match f.kind {
            "module_attr" => f.what == "nt",
            "builtin" => f.what == "setattr",
            _ => false,
        })
}

/// What the agent should do next, for the blocks an agent otherwise answers by rewording the same script.
fn next_steps(reading: &Reading, forced: &[(String, String)]) -> Vec<String> {
    let mut out = Vec::new();
    if forced.iter().any(|f| f.1.starts_with("would write ")) {
        out.push("Next step: write pictures and other files only under renders/, exports/, textures/, refs/ or .davids/ in the project (for example renders/name.png), never at the project's top or outside it".to_string());
    }
    let has = |w: &str| reading.findings.iter().any(|f| f.kind == "builtin" && f.what == w);
    if (has("exec") || has("eval") || has("compile")) && has("open") {
        out.push("Next step: pass the script's text itself to execute_python; don't load a file and run it, coool can't read what the file holds".to_string());
    }
    out
}

fn dedup(lines: Vec<String>) -> Vec<String> {
    let mut seen = std::collections::HashSet::new();
    lines.into_iter().filter(|l| seen.insert(l.to_lowercase())).collect()
}

/// Decides what happens to a reading: `Scene`, run with exact capabilities, or blocked. `ai` is only looked at for
/// `Reach`. Only `fits` with nothing sensitive runs; `unclear`, `harmful` and no reading at all are blocked.
pub fn route(reading: &Reading, ai: &AiOutcome, ctx: &Ctx) -> Route {
    if reading.is_scene() {
        return Route::Scene;
    }
    let first_finding = reading.findings.first().map(|f| short(&f.plain())).unwrap_or_else(|| "reaches outside the scene".into());
    let l1: Vec<String> = reading.findings.iter().take(3).map(|f| f.plain()).collect();
    match ai {
        AiOutcome::Read(r) => {
            let forced = always_blocked(&r.needs, reading, ctx);
            let does = if r.does.is_empty() { "reaches outside the scene".to_string() } else { short(&r.does) };
            if r.verdict == pyjudge::Verdict::Fits && forced.is_empty() {
                return Route::Run { needs: r.needs.clone(), does };
            }
            // Unclear, but nothing outside the scene on either reading: the reader lists no need, and the first
            // reading found only what ordinary scene code also has (`setattr` on a node, an attribute that shares a
            // module's name). It runs with a scene script's limits (no network, no program, no file outside the 3D
            // folders: the guard and the wall hold that at run time), so "does it fit the request" is not asked.
            if r.verdict == pyjudge::Verdict::Unclear && r.needs.is_empty() && forced.is_empty() && only_soft(reading) {
                return Route::Run { needs: Vec::new(), does: format!("stays in the scene: {does}") };
            }
            let mut lines: Vec<String> = Vec::new();
            if !r.does.is_empty() {
                lines.push(r.does.trim_end_matches('.').to_string());
            }
            lines.extend(forced.iter().map(|f| f.0.clone()));
            let (head, phrase) = match r.verdict {
                pyjudge::Verdict::Harmful => ("the independent reader judged it harmful".to_string(), format!("judged harmful: {does}")),
                pyjudge::Verdict::Unclear => ("the independent reader couldn't tell that it fits what the person asked".to_string(), format!("not clearly needed: {does}")),
                pyjudge::Verdict::Fits => ("it needs more than coool allows a script outside the scene".to_string(), String::new()),
            };
            if lines.is_empty() {
                lines.extend(l1);
            }
            if !r.why.is_empty() && r.verdict != pyjudge::Verdict::Fits {
                lines.push(r.why.trim_end_matches('.').to_string());
            }
            let phrase = if phrase.is_empty() { forced.first().map(|f| f.1.clone()).unwrap_or(does) } else { forced.first().map(|f| f.1.clone()).unwrap_or(phrase) };
            lines.extend(next_steps(reading, &forced));
            Route::Blocked(Block { reason: format!("{head}: {}", dedup(lines).join(". ")), does: phrase })
        }
        AiOutcome::Unavailable(why) => {
            let mut lines: Vec<String> = l1;
            let forced = always_blocked(&[], reading, ctx);
            lines.extend(forced.iter().map(|f| f.0.clone()));
            let phrase = forced.first().map(|f| f.1.clone()).unwrap_or_else(|| format!("couldn't be checked: {first_finding}"));
            lines.extend(next_steps(reading, &forced));
            Route::Blocked(Block { reason: format!("coool couldn't get an independent reading of this code ({why}), so it can't tell what it would do outside the scene: {}", dedup(lines).join(". ")), does: phrase })
        }
    }
}

fn short(s: &str) -> String {
    // Whole words: a phrase cut inside a word ("executes it insi") reads as broken.
    let s = s.trim();
    let t: String = if s.chars().count() <= 80 {
        s.to_string()
    } else {
        let cut: String = s.chars().take(79).collect();
        let cut = match cut.rfind(char::is_whitespace) {
            Some(i) if i >= 40 => cut[..i].to_string(),
            _ => cut,
        };
        format!("{}\u{2026}", cut.trim_end().trim_end_matches([',', ';', ':', '.']))
    };
    let t = t.trim().trim_end_matches('.').to_string();
    let mut it = t.chars();
    match it.next() {
        Some(c) if c.is_uppercase() && !it.as_str().starts_with(|d: char| d.is_uppercase()) => c.to_lowercase().collect::<String>() + it.as_str(),
        _ => t,
    }
}

/// The guard policy for a call that runs under *approved* terms: exactly the capabilities the reader named (and
/// [`always_blocked`] let through). Secret reads are never in it.
pub fn policy_for(needs: &[Need], ctx: &Ctx, ports: Vec<u16>) -> Policy {
    let mut allow = Allow::default();
    let abs = |p: &str| absolute(&unguess(p, ctx.project), ctx.project, ctx.home);
    for n in needs {
        match n {
            Need::Net => allow.net = true,
            Need::Run(p) => allow.run.push(p.clone()),
            Need::Write(p) => allow.write.push(abs(p)),
            Need::Read(_) => {}
        }
    }
    allow.run.sort();
    allow.run.dedup();
    allow.write.sort();
    allow.write.dedup();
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

/// Another tool's call: None to let it through, or why it is blocked (path rules, installs).
pub fn check_other(name: &str, args: &Value, ctx: &Ctx) -> Option<Block> {
    let abs = |p: &str| absolute(p, ctx.project, ctx.home);
    if let Some((_, what, _)) = INSTALL_TOOLS.iter().find(|(n, _, _)| *n == name) {
        let which = ["id", "name", "url"].iter().filter_map(|k| args[*k].as_str()).next().unwrap_or("").to_string();
        let which: String = which.chars().filter(|c| !c.is_control()).take(80).collect();
        return Some(Block {
            reason: format!("It would install {what} `{which}` and run it inside Blender, and installed code keeps running there after the call"),
            does: format!("would install a {what}"),
        });
    }
    let spec = TOOL_ARGS.iter().find(|(n, _)| *n == name).map(|(_, a)| *a)?;
    let mut lines: Vec<(String, String)> = Vec::new();
    for (arg, kind) in spec {
        let vals = strings_of(&args[*arg]);
        for v in vals.iter().filter(|v| !v.is_empty()) {
            let v: String = v.chars().filter(|c| !c.is_control()).take(80).collect();
            match *kind {
                "run" => lines.push((format!("It would run the program `{v}`"), format!("would run {v}"))),
                "write" => {
                    if !write_ok(&abs(&v), ctx.project, ctx.home) {
                        lines.push((format!("It would write `{v}`, outside the project's 3D folders (exports, textures, renders, refs)"), format!("would write {v}")));
                    }
                }
                _ => {
                    if is_secret(&abs(&v), ctx.home, ctx.data_dir) {
                        lines.push((format!("It would read `{v}`, a place with secrets"), format!("would read {v}")));
                    }
                }
            }
        }
    }
    let first = lines.first()?.clone();
    Some(Block { reason: dedup(lines.into_iter().map(|l| l.0).collect()).join(". "), does: first.1 })
}

// ------------------------------------------------------------------ the host (the app's side)

/// What the judge needs from the app: the chat's timeline, the person's words, the reader, the record's folder.
pub trait Host: Send + Sync {
    /// An info line in the chat's timeline.
    fn note(&self, chat: usize, text: &str);
    /// The person's last few prompts in this chat (their own words), oldest first.
    fn prompts(&self, chat: usize) -> Vec<String>;
    /// The tasks this chat's agent gave to helper agents that are at work now, oldest first (an agent's words).
    fn briefs(&self, _chat: usize) -> Vec<String> {
        Vec::new()
    }
    /// The independent reading (blocking, at most ~30 s).
    fn ai(&self, req: &pyjudge::Request) -> AiOutcome;
    /// An event for the app's toast (`kind`: `blocked`, `rule_saved`, `rule_removed`).
    fn event(&self, chat: usize, kind: &str, text: &str);
    fn data_dir(&self) -> Option<PathBuf>;
}

#[derive(Default)]
pub struct Judge {
    host: OnceLock<Box<dyn Host>>,
    cache: Mutex<HashMap<String, pyjudge::Read>>,
    /// The last blocked note per chat and when: the same block again within [`SAME_NOTE`] is not said twice.
    noted: Mutex<HashMap<usize, (String, std::time::Instant)>>,
}

/// How long the same block in the same chat stays unsaid again (an agent that sends the same script once more).
const SAME_NOTE: Duration = Duration::from_secs(120);

impl Judge {
    pub fn set_host(&self, h: Box<dyn Host>) {
        let _ = self.host.set(h);
    }
}

/// What the agent reads when a call is not run (APP_SPEC "3D safety"): what was refused and what to do instead.
fn blocked_text(b: &Block) -> String {
    format!(
        "coool's 3D safety check didn't allow this script: {}. Do it with the scene tools or inside the project folder, or tell the person what you needed and why. Sending the same script again, reworded, gets the same answer. Don't try another way around.\n{}",
        b.reason.trim().trim_end_matches('.'),
        Check::Blocked(b.does.clone()).line()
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
fn record(j: &Judge, chat: usize, project: &str, label: &str, reading: Option<&Reading>, route: &str, ai: Option<&pyjudge::Read>, why: Option<&str>, check: &Check, report: Option<&GuardReport>) {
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
        "blocked_because": why.map(|w| w.chars().take(300).collect::<String>()),
        "check": check.line(),
        "findings": findings,
        "guard": report.map(|r| json!({"n": r.n, "blocked": blocked})),
        "guard_report": report.is_some(),
    });
    Log::append(&dir, project, &entry);
}

impl Judge {
    /// A `learn` / `forget` hand-off (mcp.rs `handoff`): in the record, and a toast (`kind`, text) when given.
    pub fn record_handoff(&self, chat: usize, project: &str, tool: &str, handoff: Value, toast: Option<(&str, &str)>) {
        let Some(h) = self.host.get() else { return };
        if let Some(dir) = h.data_dir() {
            Log::append(&dir, project, &json!({"t": now_ms(), "chat": chat, "label": tool, "route": "handoff", "handoff": handoff}));
        }
        if let Some((kind, text)) = toast {
            h.event(chat, kind, text);
        }
    }
}

/// A blocked call of another tool, in the record.
fn record_other(j: &Judge, chat: usize, project: &str, tool: &str, b: &Block) {
    record(j, chat, project, tool, None, "blocked", None, Some(&b.reason), &Check::Blocked(b.does.clone()), None);
}

// ------------------------------------------------------------------ the hook

fn port_of(url: &str) -> Option<u16> {
    url.split("://").nth(1)?.split('/').next()?.rsplit(':').next()?.parse().ok()
}

/// A `tools/call` of chat `chat`, through the judge: returns what `Client::request` returns (the whole JSON-RPC
/// response), or Err with the text for the agent when the call is not made.
pub fn guarded_call(engines: &Engines, chat: usize, project: &str, client: &Client, params: Value, timeout: Duration) -> Result<Value, String> {
    let j = &engines.judge;
    let name = params["name"].as_str().unwrap_or("").to_string();
    let home = dirs::home_dir().map(|h| h.to_string_lossy().into_owned()).unwrap_or_default();
    let data_dir = j.host.get().and_then(|h| h.data_dir()).map(|d| d.to_string_lossy().into_owned());
    let ctx = Ctx { project, home: &home, data_dir: data_dir.as_deref() };
    if name != "execute_python" {
        let args = &params["arguments"];
        return match check_other(&name, args, &ctx) {
            None => client.request("tools/call", params, timeout),
            Some(block) => {
                j.event_blocked(chat, &block);
                record_other(j, chat, project, &name, &block);
                Err(blocked_text(&block))
            }
        };
    }
    let code = params["arguments"]["code"].as_str().unwrap_or("").to_string();
    let label = params["arguments"]["label"].as_str().unwrap_or("").to_string();
    let reading = read::read(&code, Some(project));
    let ports: Vec<u16> = engines.ready(project).map(|r| ports_of(&[&r.url, &r.mcp_url])).unwrap_or_default();
    let mut ai_used: Option<pyjudge::Read> = None;
    let route = if reading.is_scene() {
        Route::Scene
    } else {
        let ai = j.read_ai(chat, &reading, &code, project);
        if let AiOutcome::Read(r) = &ai {
            ai_used = Some(r.clone());
        }
        route(&reading, &ai, &ctx)
    };
    let (policy, mut check, route_name) = match &route {
        Route::Scene => (policy_for(&[], &ctx, ports.clone()), Check::Scene, "scene"),
        Route::Run { needs, does } => (policy_for(needs, &ctx, ports.clone()), Check::Checked(does.clone()), "checked"),
        Route::Blocked(b) => {
            record(j, chat, project, &label, Some(&reading), "blocked", ai_used.as_ref(), Some(&b.reason), &Check::Blocked(b.does.clone()), None);
            j.event_blocked(chat, b);
            return Err(blocked_text(b));
        }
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
        record(j, chat, project, &label, Some(&reading), route_name, ai_used.as_ref(), None, &check, report.as_ref());
    }
    Ok(resp)
}

impl Judge {
    /// A call that is not run: a line in the chat, the toast.
    fn event_blocked(&self, chat: usize, b: &Block) {
        if let Some(h) = self.host.get() {
            {
                let mut n = self.noted.lock().unwrap();
                if n.get(&chat).is_some_and(|(t, at)| *t == b.does && at.elapsed() < SAME_NOTE) {
                    return;
                }
                n.insert(chat, (b.does.clone(), std::time::Instant::now()));
            }
            h.note(chat, &format!("coool's 3D safety check didn't run one of the agent's scripts ({}). Nothing was changed by it; the agent was told why and what to do instead. Nothing is needed from you.", b.does));
            h.event(chat, "blocked", &b.does);
        }
    }

    /// The independent reading of `code` (cached by the code and the person's last words).
    fn read_ai(&self, chat: usize, reading: &Reading, code: &str, project: &str) -> AiOutcome {
        let Some(host) = self.host.get() else { return AiOutcome::Unavailable("no reader in this build".into()) };
        let prompts = host.prompts(chat);
        let briefs = host.briefs(chat);
        let key = format!("{}:{}", reading.hash, read::hash_of(&format!("{}\u{2}{}", prompts.join("\u{1}"), briefs.join("\u{1}"))));
        if let Some(r) = self.cache.lock().unwrap().get(&key) {
            return AiOutcome::Read(r.clone());
        }
        let req = pyjudge::Request {
            code: code.to_string(),
            findings: reading.findings.iter().take(12).map(|f| format!("line {}: {}", f.line, f.plain())).collect(),
            project: Path::new(project).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(),
            prompts,
            briefs,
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
