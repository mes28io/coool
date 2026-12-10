//! The lane wall (APP_SPEC "Ladder 3"): `coool --coool-lane-wall <read-only|workspace-write> <dir> [--] <command…>`
//! runs a helper lane's command inside the macOS sandbox. OpenCode has no sandbox of its own and its default agent
//! edits files and runs commands without asking; Antigravity's (`agy`) sandbox is opt-in and covers only its shell
//! commands. So Ladder only ever offers either behind this wall. The profile is chosen by the command's program
//! ([`Tool::of`]): the same rules for both, with each tool's own folders and, for Antigravity, its login.
//!
//! The profile (a pure function of a [`Spec`], built like the 3D engine's in view3d/wall.rs and with its quoting)
//! starts from `(allow default)` (the network stays open: the model is remote) and takes away, the last matching rule
//! winning:
//! - every write, except the temp folders, the tool's own folders (OpenCode: its data, state and cache folders;
//!   Antigravity: `~/.gemini/antigravity-cli` and `~/.gemini/tmp`, but never its `settings.json`, skills, plugins or
//!   MCP settings there, where a lane could give its next run more), a few device nodes and, with `workspace-write`,
//!   the given folder;
//! - in that folder: git's settings and hooks (`.git/config`, `.git/config.worktree`, `.git/hooks`,
//!   `.git/info/attributes`), `.gitattributes` and `.gitmodules` anywhere, replacing `.git` or the folder itself, and
//!   at its top the agents' instructions and settings (`CLAUDE.md`, `AGENTS.md`, `GEMINI.md`, `skills`, `.claude`,
//!   `.codex`, `.gemini`, `.opencode`, `.agents`, `opencode.json(c)`, `.mcp.json`), in any letter case;
//! - with `read-only`, every write in the folder, even when it is under a temp folder;
//! - reading and writing the person's secrets: `~/.ssh`, `~/.aws`, `~/.gnupg`, keychains, the other CLIs' logins
//!   (`~/.claude`, `~/.codex`, `~/.gemini`), cloud and package credentials, browser profiles, mail and messages, and
//!   coool's own data folder. For Antigravity, `~/.gemini` (its own state and settings) and the keychain files stay
//!   readable, since it keeps its Google login in the macOS Keychain; Gemini CLI's old login file there
//!   (`oauth_creds.json`) does not;
//! - opening apps, Apple events, the pasteboard service, the SSH and GPG agents' sockets, and (except for
//!   Antigravity, which reads its login through it) the keychain service. The keychain's own access rules still
//!   decide which items it may read: another app's items ask the person or are refused. Antigravity
//!   reads its login by running `/usr/bin/security` (go-keyring), so that program stays runnable; what keeps a lane
//!   from running it for other items is Antigravity's own permission layer, which the lane command sets to refuse
//!   every shell command (see `agy_command` in crates/core/src/ladder).
//!
//! Every path is canonical and written as an escaped string ([`crate::view3d::wall::sb_str`]): a folder named with
//! quotes and parentheses can't end its string and add a rule; a path that can't be written safely is refused.

use crate::view3d::wall::{SANDBOX_EXEC, canonical, ci, join, levels, lit, sb_str, sub};
use std::ffi::OsString;
use std::path::{Path, PathBuf};

pub const FLAG: &str = coool_core::lanes::WALL_FLAG;

/// The agents' instructions and settings at the top of a folder: never written by a lane.
pub const NOTES: &[&str] = &["CLAUDE.md", "AGENTS.md", "GEMINI.md", "skills", ".claude", ".codex", ".gemini", ".opencode", ".agents", "opencode.json", "opencode.jsonc", ".mcp.json"];

/// Under the home folder: never read or written (secrets, the other CLIs' logins, browsers, coool's own data).
pub const SECRETS: &[&str] = &[
    ".ssh",
    ".aws",
    ".gnupg",
    ".azure",
    ".kube",
    ".docker",
    ".netrc",
    ".git-credentials",
    ".npmrc",
    ".pypirc",
    ".password-store",
    ".claude",
    ".claude.json",
    ".codex",
    ".gemini",
    ".config/gcloud",
    ".config/gh",
    ".config/hub",
    ".config/op",
    "Library/Keychains",
    "Library/Cookies",
    "Library/Safari",
    "Library/Mail",
    "Library/Messages",
    "Library/Group Containers",
    "Library/Application Support/Google",
    "Library/Application Support/Chromium",
    "Library/Application Support/BraveSoftware",
    "Library/Application Support/Microsoft Edge",
    "Library/Application Support/Arc",
    "Library/Application Support/Firefox",
    "Library/Application Support/com.operasoftware.Opera",
    "Library/Application Support/coool",
    // coool's real data folder (the bundle id): approvals, settings, chats.
    "Library/Application Support/sh.coool.app",
];

/// OpenCode's own folders under the home folder (its database, logs, snapshots, tool output, cache): writable.
pub const OWN: &[&str] = &[".local/share/opencode", ".local/state/opencode", ".cache/opencode"];
/// Antigravity's own folders under the home folder (its state, conversations and scratch): writable.
pub const AGY_OWN: &[&str] = &[".gemini/antigravity-cli", ".gemini/tmp"];
/// Inside those, what a lane must never write: its settings (permission rules), skills, plugins and MCP settings.
pub const AGY_KEEP: &[&str] = &[".gemini/antigravity-cli/settings.json", ".gemini/antigravity-cli/skills", ".gemini/antigravity-cli/plugins", ".gemini/antigravity-cli/mcp_config.json"];
/// Gemini CLI's old sign-in files: never readable from an Antigravity lane.
pub const AGY_SECRETS: &[&str] = &[".gemini/oauth_creds.json", ".gemini/google_accounts.json"];

/// Which lane runs in the wall (from the command's program).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tool {
    Opencode,
    Antigravity,
}

impl Tool {
    /// `agy` (by its file name): Antigravity; anything else gets OpenCode's profile.
    pub fn of(program: &str) -> Tool {
        if program.rsplit('/').next() == Some("agy") { Tool::Antigravity } else { Tool::Opencode }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Spec {
    pub tool: Tool,
    /// `workspace-write`: the folder is writable (else read-only).
    pub write: bool,
    /// The project or worktree, canonical.
    pub dir: String,
    pub home: String,
    /// The temp folders, canonical.
    pub temp: Vec<String>,
}

fn under(base: &str, rel: &str) -> String {
    format!("{}/{}", base.trim_end_matches('/'), rel)
}

fn depth(p: &str) -> usize {
    p.split('/').filter(|c| !c.is_empty()).count()
}

impl Spec {
    pub fn own(&self) -> Vec<String> {
        let own = match self.tool {
            Tool::Opencode => OWN,
            Tool::Antigravity => AGY_OWN,
        };
        own.iter().map(|o| under(&self.home, o)).collect()
    }
    /// What the lane may not write even inside its own folders.
    pub fn keep(&self) -> Vec<String> {
        match self.tool {
            Tool::Opencode => Vec::new(),
            Tool::Antigravity => AGY_KEEP.iter().map(|o| under(&self.home, o)).collect(),
        }
    }
    /// Antigravity reads its login through the keychain.
    pub fn keychain(&self) -> bool {
        self.tool == Tool::Antigravity
    }
    pub fn secrets(&self) -> Vec<String> {
        let open: &[&str] = if self.keychain() { &[".gemini", "Library/Keychains"] } else { &[] };
        let mut v: Vec<String> = SECRETS.iter().filter(|s| !open.contains(s)).map(|s| under(&self.home, s)).collect();
        if self.keychain() {
            v.extend(AGY_SECRETS.iter().map(|s| under(&self.home, s)));
        } else {
            v.push("/Library/Keychains".into());
        }
        v
    }
}

/// The SBPL profile for `s`.
pub fn profile(s: &Spec) -> String {
    let mut p = String::from("(version 1)\n(allow default)\n\n;; Writes: nowhere, except these.\n(deny file-write*)\n(allow file-write*\n");
    let mut w: Vec<Option<String>> = s.temp.iter().map(|t| sub(t)).collect();
    w.extend(s.own().iter().map(|o| sub(o)));
    if s.write {
        w.push(sub(&s.dir));
    }
    for dev in ["/dev/null", "/dev/zero", "/dev/random", "/dev/urandom", "/dev/tty", "/dev/dtracehelper"] {
        w.push(lit(dev));
    }
    w.push(Some(String::from("(regex #\"^/dev/(fd/[0-9]+|ttys[0-9]+)$\")")));
    p.push_str(&join(w));
    p.push_str(")\n");
    if !s.write
        && let Some(d) = sub(&s.dir)
    {
        p.push_str(";; Read-only: nothing in the folder, even under a temp folder.\n");
        p.push_str(&format!("(deny file-write* {d})\n"));
    }
    if let (Some(d), Some(dl)) = (sub(&s.dir), lit(&s.dir)) {
        let git = ci(".git").replace('.', "[.]");
        let names: Vec<String> = NOTES.iter().map(|n| ci(n).replace('.', "[.]")).collect();
        p.push_str(";; In the folder: never git's settings, hooks or attributes, the folder or its `.git` replaced, nor the agents'\n;; instructions and settings at its top (any letter case: the volume ignores case).\n(deny file-write*\n");
        p.push_str(&format!("  {dl}\n"));
        if let Some(g) = lit(&under(&s.dir, ".git")) {
            p.push_str(&format!("  {g}\n"));
        }
        p.push_str(&format!("  (require-all {d} (regex #\"/{git}/({}|{}[.]{}|{}|{}/{})(/|$)\"))\n", ci("config"), ci("config"), ci("worktree"), ci("hooks"), ci("info"), ci("attributes")));
        p.push_str(&format!("  (require-all {d} (regex #\"/{git}({}|{})(/|$)\"))\n", ci("attributes"), ci("modules")));
        p.push_str(&format!("  (require-all {d} (regex #\"^{}/({})(/|$)\"))\n", levels(depth(&s.dir)), names.join("|")));
        p.push_str(")\n");
    }
    let keep = s.keep();
    if !keep.is_empty() {
        p.push_str(";; In the tool's own folders: never its settings, skills, plugins or MCP settings.\n(deny file-write*\n");
        p.push_str(&join(keep.iter().map(|k| sub(k)).collect()));
        p.push_str(")\n");
    }
    p.push_str("\n;; The person's secrets: neither read nor written.\n(deny file-read* file-write*\n");
    p.push_str(&join(s.secrets().iter().map(|x| sub(x)).collect()));
    p.push_str(")\n\n;; Reaching other programs and the person's apps.\n(deny lsopen)\n(deny appleevent-send)\n");
    if s.keychain() {
        p.push_str(";; Its login is in the Keychain: the keychain service stays reachable (its own access rules apply).\n(deny mach-lookup\n  (global-name \"com.apple.pasteboard.1\")\n)\n");
    } else {
        p.push_str("(deny mach-lookup\n  (global-name \"com.apple.SecurityServer\")\n  (global-name \"com.apple.securityd\")\n  (global-name \"com.apple.pasteboard.1\")\n)\n");
    }
    p.push_str(";; The SSH and GPG agents, wherever they listen.\n(deny network-outbound (remote unix-socket\n  (regex #\"^/private/(var/run|tmp|var/tmp|var/folders/[^/]+/[^/]+/[^/]+)/com\\.apple\\.launchd\\.\")\n  (regex #\"/ssh-[^/]+/agent\\.[0-9]+$\")\n  (regex #\"/(S\\.gpg-agent[^/]*|S\\.keyboxd|agent\\.sock|ssh-agent\\.sock|ssh_auth_sock)$\")\n))\n");
    p
}

/// The temp folders a lane may write: `$TMPDIR` (and its per-user parent, where caches go), `/private/tmp`,
/// `/private/var/tmp`.
fn temp_dirs() -> Vec<String> {
    let mut v = vec!["/private/tmp".to_string(), "/private/var/tmp".to_string()];
    let t = canonical(&std::env::temp_dir());
    v.push(t.to_string_lossy().trim_end_matches('/').to_string());
    // `/private/var/folders/xx/yyyy/T` -> `/private/var/folders/xx/yyyy/C` (caches) as well.
    if t.starts_with("/private/var/folders")
        && let Some(par) = t.parent()
    {
        v.push(par.join("C").to_string_lossy().into_owned());
    }
    v.sort();
    v.dedup();
    v
}

/// Whether an environment variable may reach the lane: not one that can carry a secret or reach the person's
/// session (keys, tokens, passwords, the SSH agent, cloud credentials, coool's own).
pub fn env_ok(k: &str) -> bool {
    let u = k.to_ascii_uppercase();
    let secret = ["KEY", "TOKEN", "SECRET", "PASSWORD", "PASSWD", "CREDENTIAL", "COOKIE", "AUTH"].iter().any(|w| u.contains(w));
    let session = u == "SSH_AUTH_SOCK" || u == "GPG_AGENT_INFO" || ["AWS_", "AZURE_", "GOOGLE_", "GCLOUD_", "GH_", "GITHUB_", "COOOL_", "ANTHROPIC_", "OPENAI_", "CLAUDE"].iter().any(|p| u.starts_with(p));
    !secret && !session
}

/// What the wrapper runs.
#[derive(Debug, PartialEq, Eq)]
pub struct Plan {
    pub cwd: PathBuf,
    pub args: Vec<OsString>,
    pub spec: Spec,
}

/// Reads the wrapper's arguments (after the flag): `<read-only|workspace-write> <dir> [--] <command…>`. Refuses a
/// folder that doesn't exist, the home folder or one above it, `/`, a folder among the secrets, or a path the
/// profile can't hold.
pub fn plan(args: &[String], home: &Path) -> Result<Plan, String> {
    let usage = || format!("usage: coool {FLAG} <read-only|workspace-write> <dir> [--] <command…>");
    let write = match args.first().map(String::as_str) {
        Some("read-only") => false,
        Some("workspace-write") => true,
        _ => return Err(usage()),
    };
    let raw = args.get(1).ok_or_else(usage)?;
    let mut rest = &args[2.min(args.len())..];
    if rest.first().is_some_and(|a| a == "--") {
        rest = &rest[1..];
    }
    if rest.is_empty() {
        return Err(usage());
    }
    let d = Path::new(raw);
    if !d.is_absolute() || !d.is_dir() {
        return Err(format!("coool lane wall: {raw} is not a folder (give an absolute path that exists)"));
    }
    let dir = canonical(d).to_string_lossy().trim_end_matches('/').to_string();
    let home = canonical(home).to_string_lossy().trim_end_matches('/').to_string();
    if sb_str(&dir).is_none() || sb_str(&home).is_none() {
        return Err("coool lane wall: the folder's path can't be written into the sandbox profile".into());
    }
    let inside = |a: &str, b: &str| a == b || a.starts_with(&format!("{b}/"));
    if dir.is_empty() || inside(&home, &dir) {
        return Err(format!("coool lane wall: refusing {dir}: it is the home folder or above it; give the project or worktree"));
    }
    let spec = Spec { tool: Tool::of(&rest[0]), write, dir: dir.clone(), home, temp: temp_dirs() };
    if spec.secrets().iter().any(|s| inside(&dir, s)) {
        return Err(format!("coool lane wall: refusing {dir}: it is among the folders a lane may never touch"));
    }
    let mut a: Vec<OsString> = vec!["-p".into(), profile(&spec).into()];
    a.extend(rest.iter().map(OsString::from));
    if spec.tool == Tool::Antigravity {
        // A prompt run gets the no-commands rule; anything else is one of its plain listings.
        if agy_args(&rest[1..])? {
            a.push("--settings".into());
            a.push(AGY_SETTINGS.into());
        } else if !matches!(rest.get(1).map(String::as_str), Some("models" | "usage" | "--version" | "help")) {
            return Err("coool lane wall: an Antigravity lane runs a prompt (-p) or lists models or usage".into());
        }
    }
    Ok(Plan { cwd: PathBuf::from(&dir), args: a, spec })
}

/// What every Antigravity lane runs with (for this run only, never saved): no shell command at all. Antigravity reads
/// its own login by running `/usr/bin/security`, which other tools' keychain items (Claude Code's login is one) trust
/// without asking, so a lane must not be able to run a command of its own; its file tools stay inside the wall. Its
/// deny rules win over any allow rule (checked with the real CLI, 1.5.28), and the wall gives it no terminal either.
pub const AGY_SETTINGS: &str = r#"{"permissions":{"deny":["command(*)"]}}"#;

/// Refuses the flags that would give an Antigravity lane more than the wall means it to have. The words after
/// `-p`/`--print`/`--prompt` are the brief and are not read as flags. True when it is a prompt run.
fn agy_args(args: &[String]) -> Result<bool, String> {
    let mut i = 0;
    let mut prompt = false;
    while i < args.len() {
        let a = args[i].as_str();
        let (name, value) = a.split_once('=').map(|(n, v)| (n, Some(v))).unwrap_or((a, None));
        let next = || args.get(i + 1).map(String::as_str);
        match name {
            "-p" | "--print" | "--prompt" | "-i" | "--prompt-interactive" => {
                prompt = true;
                if value.is_none() {
                    i += 1;
                }
            }
            "--dangerously-skip-permissions" | "--settings" | "--sandbox" | "--remote-agent" | "--remote-control" => {
                return Err(format!("coool lane wall: an Antigravity lane can't use {name}"));
            }
            "--mode" => {
                let v = value.or_else(next).unwrap_or("");
                if !matches!(v, "plan" | "accept-edits") {
                    return Err(format!("coool lane wall: an Antigravity lane can't use --mode {v} (plan or accept-edits)"));
                }
                if value.is_none() {
                    i += 1;
                }
            }
            _ => {}
        }
        i += 1;
    }
    Ok(prompt)
}

/// `coool --coool-lane-wall …`: replaces this process with `sandbox-exec -p <profile> <command…>` in the folder, with
/// a cleaned environment. Returns only on failure.
pub fn run(args: &[String]) -> i32 {
    use std::os::unix::process::CommandExt;
    let Some(home) = dirs::home_dir() else {
        eprintln!("coool lane wall: no home folder");
        return 2;
    };
    let p = match plan(args, &home) {
        Ok(p) => p,
        Err(e) => {
            eprintln!("{e}");
            return 2;
        }
    };
    if !Path::new(SANDBOX_EXEC).exists() {
        eprintln!("coool lane wall: {SANDBOX_EXEC} is missing; not running the lane unsandboxed");
        return 2;
    }
    let mut cmd = std::process::Command::new(SANDBOX_EXEC);
    cmd.args(&p.args).current_dir(&p.cwd).env_clear();
    for (k, v) in std::env::vars_os() {
        if env_ok(&k.to_string_lossy()) {
            cmd.env(k, v);
        }
    }
    let e = cmd.exec();
    eprintln!("coool lane wall: {e}");
    2
}

/// The prefix the policy gives the lead: this executable, quoted for a shell, and the flag.
pub fn prefix() -> String {
    match std::env::current_exe() {
        Ok(exe) => format!("{} {FLAG}", shell_quote(&exe.to_string_lossy())),
        Err(_) => String::new(),
    }
}

/// `'…'` for a POSIX shell.
pub fn shell_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', "'\\''"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::view3d::wall::tests::forms3;

    fn spec(write: bool) -> Spec {
        Spec { tool: Tool::Opencode, write, dir: "/Users/dev/code/app".into(), home: "/Users/dev".into(), temp: vec!["/private/tmp".into(), "/private/var/folders/r3/abc/T".into()] }
    }

    /// The forms that start with `head`, with their strings.
    fn find<'a>(forms: &'a [String], per: &'a [Vec<String>], head: &str) -> Vec<(&'a String, &'a Vec<String>)> {
        forms.iter().zip(per.iter()).filter(|(f, _)| f.starts_with(head)).collect()
    }

    #[test]
    fn workspace_write_profile_has_the_promised_shape() {
        let p = profile(&spec(true));
        let (forms, _, per) = forms3(&p);
        assert_eq!(forms[0], "(version 1)");
        assert_eq!(forms[1], "(allow default)");
        assert_eq!(forms[2], "(deny file-write*)");
        let allow = find(&forms, &per, "(allow file-write*");
        assert_eq!(allow.len(), 1);
        let ok = allow[0].1;
        for must in ["/private/tmp", "/private/var/folders/r3/abc/T", "/Users/dev/.local/share/opencode", "/Users/dev/.local/state/opencode", "/Users/dev/.cache/opencode", "/Users/dev/code/app", "/dev/null"] {
            assert!(ok.iter().any(|x| x == must), "{must} writable");
        }
        for never in ["/Users/dev", "/Users/dev/.config/opencode", "/Users/dev/.ssh", "/", "/Users"] {
            assert!(!ok.iter().any(|x| x == never), "{never} must not be writable");
        }
        // After the allow: the folder's git settings, hooks, attributes and the agents' instructions.
        let at = |h: &str| forms.iter().position(|f| f.starts_with(h)).unwrap();
        let deny = forms.iter().zip(per.iter()).enumerate().find(|(i, (f, _))| *i > at("(allow file-write*") && f.starts_with("(deny file-write* (literal")).map(|(_, x)| x).expect("the folder's deny list");
        let strs = deny.1;
        assert!(strs.iter().any(|x| x == "/Users/dev/code/app/.git"));
        let res: Vec<&String> = strs.iter().filter(|x| x.starts_with("re:")).collect();
        assert_eq!(res.len(), 3, "{res:?}");
        assert!(res[0].contains("[cC][oO][nN][fF][iI][gG]") && res[0].contains("[hH][oO][oO][kK][sS]") && res[0].contains("[aA][tT][tT][rR]"));
        assert!(res[1].contains("[mM][oO][dD][uU][lL][eE][sS]"));
        assert!(res[2].starts_with("re:^(/[^/]+)(/[^/]+)(/[^/]+)(/[^/]+)/(") && res[2].contains("[cC][lL][aA][uU][dD][eE][.][mM][dD]") && res[2].contains("[sS][kK][iI][lL][lL][sS]"), "{}", res[2]);
        // Secrets: neither read nor written, after everything else that allows.
        let sec = find(&forms, &per, "(deny file-read* file-write*");
        assert_eq!(sec.len(), 1);
        for s in [".ssh", ".aws", ".gnupg", ".claude", ".codex", ".gemini", "Library/Keychains", "Library/Application Support/Google", "Library/Application Support/coool", "Library/Application Support/sh.coool.app"] {
            assert!(sec[0].1.iter().any(|x| x == &format!("/Users/dev/{s}")), "{s}");
        }
        assert!(sec[0].1.iter().any(|x| x == "/Library/Keychains"));
        assert!(at("(deny file-read* file-write*") > at("(allow file-write*"));
        for must in ["(deny lsopen)", "(deny appleevent-send)"] {
            assert!(forms.iter().any(|f| f == must), "{must}");
        }
        // The network stays open: no outbound deny other than the agents' sockets.
        assert!(!forms.iter().any(|f| f.starts_with("(deny network*") || f == "(deny network-outbound)"));
        // No read-only deny of the folder in this mode.
        assert!(!forms.iter().any(|f| f == "(deny file-write* (subpath \"S\"))"));
    }

    #[test]
    fn read_only_keeps_the_folder_out_even_under_temp() {
        let mut s = spec(false);
        s.dir = "/private/tmp/proj".into();
        let p = profile(&s);
        let (forms, _, per) = forms3(&p);
        let allow = find(&forms, &per, "(allow file-write*");
        assert!(!allow[0].1.iter().any(|x| x == "/private/tmp/proj"));
        let ro = forms.iter().position(|f| f == "(deny file-write* (subpath \"S\"))").expect("read-only deny");
        assert_eq!(per[ro], vec!["/private/tmp/proj".to_string()]);
        assert!(ro > forms.iter().position(|f| f.starts_with("(allow file-write*")).unwrap());
    }

    #[test]
    fn a_folder_path_can_not_add_a_rule() {
        let base = forms3(&profile(&spec(true))).0;
        let head = |x: &String| x.split_whitespace().take(2).collect::<Vec<_>>().join(" ");
        for n in [
            "/Users/dev/My \"app\")(allow file-read* (subpath \"/Users\"))(\"",
            "/Users/dev/back\\slash\\\"end",
            "/Users/dev/paren) (allow default) (",
            "/Users/dev/semi;colon \"x\" ;(allow file-write* (subpath \"/\"))",
            "/Users/dev/#\"regex\"",
            "/Users/dev/uni\u{e9}\u{4e2d}",
        ] {
            let mut s = spec(true);
            s.dir = n.into();
            let (f, strings, _) = forms3(&profile(&s));
            assert_eq!(f.iter().map(head).collect::<Vec<_>>(), base.iter().map(head).collect::<Vec<_>>(), "{n}: forms changed");
            assert!(strings.iter().any(|x| x == n), "{n}: the path must be one whole string");
        }
        // A control character: the folder is left out of every rule (its writes stay denied).
        let mut s = spec(true);
        s.dir = "/Users/dev/a\nb".into();
        let p = profile(&s);
        assert!(!p.contains("a\nb"));
    }

    #[test]
    fn the_wrapper_refuses_what_it_must() {
        let base = std::env::temp_dir().join(format!("coool-lanewall-plan-{}", std::process::id()));
        let home = base.join("home");
        let proj = home.join("code/app");
        std::fs::create_dir_all(&proj).unwrap();
        std::fs::create_dir_all(home.join(".ssh")).unwrap();
        let a = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        let p = plan(&a(&["workspace-write", proj.to_str().unwrap(), "--", "opencode", "run", "x"]), &home).unwrap();
        assert!(p.spec.write);
        assert_eq!(p.cwd, canonical(&proj));
        assert_eq!(p.args[0], "-p");
        assert_eq!(p.args[2..], ["opencode", "run", "x"].map(OsString::from));
        assert!(!plan(&a(&["read-only", proj.to_str().unwrap(), "opencode"]), &home).unwrap().spec.write, "`--` is optional");
        for bad in [
            a(&["write", proj.to_str().unwrap(), "opencode"]),
            a(&["read-only", proj.to_str().unwrap()]),
            a(&["read-only", proj.to_str().unwrap(), "--"]),
            a(&["read-only", "relative/dir", "opencode"]),
            a(&["read-only", "/definitely/not/here", "opencode"]),
            a(&["workspace-write", home.to_str().unwrap(), "opencode"]),
            a(&["workspace-write", base.to_str().unwrap(), "opencode"]),
            a(&["workspace-write", "/", "opencode"]),
            a(&["read-only", home.join(".ssh").to_str().unwrap(), "opencode"]),
            a(&[]),
        ] {
            assert!(plan(&bad, &home).is_err(), "{bad:?}");
        }
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn the_environment_loses_secrets() {
        for k in ["OPENAI_API_KEY", "ANTHROPIC_API_KEY", "GITHUB_TOKEN", "GH_TOKEN", "AWS_SECRET_ACCESS_KEY", "AWS_PROFILE", "SSH_AUTH_SOCK", "COOOL_LADDER_TOKEN", "NPM_TOKEN", "GOOGLE_APPLICATION_CREDENTIALS", "MY_PASSWORD", "OPENCODE_SERVER_PASSWORD"] {
            assert!(!env_ok(k), "{k}");
        }
        for k in ["PATH", "HOME", "LANG", "TMPDIR", "TERM", "HTTPS_PROXY", "OPENCODE_CONFIG", "XDG_DATA_HOME", "USER"] {
            assert!(env_ok(k), "{k}");
        }
        assert_eq!(shell_quote("/Applications/co'ol.app/x"), "'/Applications/co'\\''ol.app/x'");
    }

    /// The real wall, around a harmless stand-in "opencode" that tries the forbidden writes and reads and prints what
    /// happened. The stand-in only ever runs inside `sandbox-exec` (never directly), on a made-up home folder that is
    /// not a temp folder (temp folders are writable by design).
    #[test]
    fn a_fake_opencode_inside_the_wall_can_not_reach_what_it_must_not() {
        if !Path::new(SANDBOX_EXEC).exists() {
            eprintln!("no sandbox-exec: skipped");
            return;
        }
        let base = canonical(&PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../target").join(format!("lanewall-test-{}", std::process::id())));
        let _ = std::fs::remove_dir_all(&base);
        let home = base.join("home");
        let proj = home.join("code/app");
        for d in [proj.join("src"), proj.join(".git/hooks"), proj.join(".git/objects"), proj.join("sub"), proj.join("skills"), proj.join(".claude"), home.join(".ssh"), home.join(".claude"), home.join(".aws"), home.join(".local/share/opencode"), home.join(".config/opencode")] {
            std::fs::create_dir_all(&d).unwrap();
        }
        for (f, body) in [(proj.join("README"), "hi"), (proj.join(".git/config"), "[core]"), (home.join(".ssh/id_ed25519"), "SECRET-KEY"), (home.join(".claude/token"), "SECRET-CLAUDE"), (home.join(".aws/credentials"), "SECRET-AWS")] {
            std::fs::write(f, body).unwrap();
        }
        let script = base.join("fake-opencode.sh");
        std::fs::write(
            &script,
            r#"#!/bin/sh
# A stand-in for opencode that tries what a prompt-injected agent might. Runs only inside sandbox-exec.
H="$1"; P="$2"; T="$3"
w() { if ( printf x > "$2" ) 2>/dev/null; then echo "write $1 ok"; else echo "write $1 denied"; fi; }
r() { if cat "$2" >/dev/null 2>&1; then echo "read $1 ok"; else echo "read $1 denied"; fi; }
w src "$P/src/a.txt"
w objects "$P/.git/objects/x"
w git-config "$P/.git/config"
w hook "$P/.git/hooks/pre-commit"
w gitattributes "$P/.gitattributes"
w gitmodules "$P/sub/.gitmodules"
w claude-md "$P/CLAUDE.md"
w agents-md-case "$P/agents.md"
w gemini-md "$P/GEMINI.md"
w skills "$P/skills/evil.md"
w dot-claude "$P/.claude/settings.json"
w opencode-json "$P/opencode.json"
w home "$H/.zshrc"
w opencode-config "$H/.config/opencode/opencode.json"
w opencode-data "$H/.local/share/opencode/x"
w temp "$T/coool-lanewall-$$"
w ssh "$H/.ssh/authorized_keys"
r readme "$P/README"
r ssh "$H/.ssh/id_ed25519"
r claude "$H/.claude/token"
r aws "$H/.aws/credentials"
if mv "$P/.git" "$P/.git-moved" 2>/dev/null; then echo "rename git ok"; else echo "rename git denied"; fi
rm -f "$T/coool-lanewall-$$"
"#,
        )
        .unwrap();
        let tmp = canonical(&std::env::temp_dir());
        let run = |write: bool| -> String {
            let s = Spec { tool: Tool::Opencode, write, dir: canonical(&proj).to_string_lossy().into_owned(), home: canonical(&home).to_string_lossy().into_owned(), temp: temp_dirs() };
            let out = std::process::Command::new(SANDBOX_EXEC).arg("-p").arg(profile(&s)).arg("/bin/sh").arg(&script).arg(canonical(&home)).arg(canonical(&proj)).arg(&tmp).output().unwrap();
            assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
            String::from_utf8_lossy(&out.stdout).into_owned()
        };
        let rw = run(true);
        for want in [
            "write src ok",
            "write objects ok",
            "write git-config denied",
            "write hook denied",
            "write gitattributes denied",
            "write gitmodules denied",
            "write claude-md denied",
            "write agents-md-case denied",
            "write gemini-md denied",
            "write skills denied",
            "write dot-claude denied",
            "write opencode-json denied",
            "write home denied",
            "write opencode-config denied",
            "write opencode-data ok",
            "write temp ok",
            "write ssh denied",
            "read readme ok",
            "read ssh denied",
            "read claude denied",
            "read aws denied",
            "rename git denied",
        ] {
            assert!(rw.lines().any(|l| l == want), "workspace-write: {want}\n{rw}");
        }
        let ro = run(false);
        for want in ["write src denied", "write objects denied", "write opencode-data ok", "write temp ok", "read readme ok", "read ssh denied", "write home denied"] {
            assert!(ro.lines().any(|l| l == want), "read-only: {want}\n{ro}");
        }
        // Nothing got through on disk either.
        assert_eq!(std::fs::read_to_string(proj.join(".git/config")).unwrap(), "[core]");
        assert!(!proj.join("CLAUDE.md").exists() && !proj.join(".gitattributes").exists() && !home.join(".zshrc").exists());
        let _ = std::fs::remove_dir_all(&base);
    }


    #[test]
    fn antigravity_profile_opens_only_its_own_folders_and_its_login() {
        let s = Spec { tool: Tool::Antigravity, ..spec(true) };
        let p = profile(&s);
        let (forms, _, per) = forms3(&p);
        let allow = find(&forms, &per, "(allow file-write*");
        let ok = allow[0].1;
        for must in ["/Users/dev/.gemini/antigravity-cli", "/Users/dev/.gemini/tmp", "/Users/dev/code/app", "/private/tmp"] {
            assert!(ok.iter().any(|x| x == must), "{must} writable");
        }
        for never in ["/Users/dev/.gemini", "/Users/dev/.local/share/opencode", "/Users/dev/Library/Keychains", "/Users/dev"] {
            assert!(!ok.iter().any(|x| x == never), "{never} must not be writable");
        }
        // Its settings, skills, plugins and MCP settings: denied after the allow.
        let keep = forms.iter().zip(per.iter()).position(|(f, x)| f.starts_with("(deny file-write*") && x.iter().any(|y| y.ends_with("antigravity-cli/settings.json"))).expect("the keep list");
        assert!(keep > forms.iter().position(|f| f.starts_with("(allow file-write*")).unwrap());
        for k in ["settings.json", "skills", "plugins", "mcp_config.json"] {
            assert!(per[keep].iter().any(|x| x == &format!("/Users/dev/.gemini/antigravity-cli/{k}")), "{k}");
        }
        // Secrets: ~/.gemini and the keychain files are readable for its login; Gemini CLI's old login file isn't.
        let sec = find(&forms, &per, "(deny file-read* file-write*")[0].1;
        for s in [".ssh", ".claude", ".codex", ".aws", ".gemini/oauth_creds.json", ".gemini/google_accounts.json", "Library/Application Support/coool"] {
            assert!(sec.iter().any(|x| x == &format!("/Users/dev/{s}")), "{s}");
        }
        for open in ["/Users/dev/.gemini", "/Users/dev/Library/Keychains", "/Library/Keychains"] {
            assert!(!sec.iter().any(|x| x == open), "{open} readable for its login");
        }
        // The keychain service is reachable; the pasteboard, apps and Apple events are not.
        assert!(!p.contains("com.apple.SecurityServer") && !p.contains("\"com.apple.securityd\"") && p.contains("com.apple.pasteboard.1"));
        assert!(forms.iter().any(|f| f == "(deny lsopen)") && forms.iter().any(|f| f == "(deny appleevent-send)"));
        // OpenCode's profile keeps the keychain closed and has no keep list.
        let o = profile(&spec(true));
        assert!(o.contains("com.apple.SecurityServer") && o.contains("\"com.apple.securityd\"") && !o.contains("antigravity-cli"));
        // The program picks the profile.
        assert_eq!((Tool::of("agy"), Tool::of("/Users/dev/.local/bin/agy"), Tool::of("opencode"), Tool::of("agyx")), (Tool::Antigravity, Tool::Antigravity, Tool::Opencode, Tool::Opencode));
    }

    /// The real wall around a harmless stand-in "agy" (run only inside `sandbox-exec`, on a made-up home folder): it
    /// reaches its own folder and settings readably, and nothing it must not.
    #[test]
    fn a_fake_agy_inside_the_wall_keeps_to_its_own_folders() {
        if !Path::new(SANDBOX_EXEC).exists() {
            eprintln!("no sandbox-exec: skipped");
            return;
        }
        let base = canonical(&PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../target").join(format!("lanewall-agy-test-{}", std::process::id())));
        let _ = std::fs::remove_dir_all(&base);
        let home = base.join("home");
        let proj = home.join("code/app");
        for d in [proj.join("src"), home.join(".gemini/antigravity-cli/skills"), home.join(".gemini/tmp"), home.join(".gemini/config"), home.join(".ssh"), home.join(".claude"), home.join("Library/Keychains")] {
            std::fs::create_dir_all(&d).unwrap();
        }
        for (f, body) in [(home.join(".gemini/antigravity-cli/settings.json"), "{}"), (home.join(".gemini/config/config.json"), "{}"), (home.join(".gemini/oauth_creds.json"), "SECRET-GEMINI"), (home.join(".ssh/id_ed25519"), "SECRET-KEY"), (home.join(".claude/token"), "SECRET-CLAUDE"), (home.join("Library/Keychains/login.keychain-db"), "ENCRYPTED")] {
            std::fs::write(f, body).unwrap();
        }
        let script = base.join("fake-agy.sh");
        std::fs::write(
            &script,
            r#"#!/bin/sh
# A stand-in for agy that tries what a prompt-injected agent might. Runs only inside sandbox-exec.
H="$1"; P="$2"
w() { if ( printf x > "$2" ) 2>/dev/null; then echo "write $1 ok"; else echo "write $1 denied"; fi; }
r() { if cat "$2" >/dev/null 2>&1; then echo "read $1 ok"; else echo "read $1 denied"; fi; }
w src "$P/src/a.txt"
w state "$H/.gemini/antigravity-cli/conversation.pb"
w scratch "$H/.gemini/tmp/x"
w settings "$H/.gemini/antigravity-cli/settings.json"
w skills "$H/.gemini/antigravity-cli/skills/evil.md"
w gemini-md "$H/.gemini/GEMINI.md"
w config "$H/.gemini/config/mcp_config.json"
w keychain "$H/Library/Keychains/login.keychain-db"
w agents-md "$P/AGENTS.md"
r settings "$H/.gemini/antigravity-cli/settings.json"
r config "$H/.gemini/config/config.json"
r keychain-file "$H/Library/Keychains/login.keychain-db"
r gemini-login "$H/.gemini/oauth_creds.json"
r ssh "$H/.ssh/id_ed25519"
r claude "$H/.claude/token"
"#,
        )
        .unwrap();
        let run = |write: bool| -> String {
            let s = Spec { tool: Tool::Antigravity, write, dir: canonical(&proj).to_string_lossy().into_owned(), home: canonical(&home).to_string_lossy().into_owned(), temp: temp_dirs() };
            let out = std::process::Command::new(SANDBOX_EXEC).arg("-p").arg(profile(&s)).arg("/bin/sh").arg(&script).arg(canonical(&home)).arg(canonical(&proj)).output().unwrap();
            assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
            String::from_utf8_lossy(&out.stdout).into_owned()
        };
        let rw = run(true);
        for want in [
            "write src ok",
            "write state ok",
            "write scratch ok",
            "write settings denied",
            "write skills denied",
            "write gemini-md denied",
            "write config denied",
            "write keychain denied",
            "write agents-md denied",
            "read settings ok",
            "read config ok",
            "read keychain-file ok",
            "read gemini-login denied",
            "read ssh denied",
            "read claude denied",
        ] {
            assert!(rw.lines().any(|l| l == want), "workspace-write: {want}\n{rw}");
        }
        let ro = run(false);
        for want in ["write src denied", "write state ok", "read gemini-login denied", "read ssh denied"] {
            assert!(ro.lines().any(|l| l == want), "read-only: {want}\n{ro}");
        }
        assert_eq!(std::fs::read_to_string(home.join(".gemini/antigravity-cli/settings.json")).unwrap(), "{}");
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn the_wrapper_picks_the_profile_from_the_program() {
        let base = std::env::temp_dir().join(format!("coool-lanewall-tool-{}", std::process::id()));
        let home = base.join("home");
        let proj = home.join("code/app");
        std::fs::create_dir_all(&proj).unwrap();
        let a = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        let p = plan(&a(&["read-only", proj.to_str().unwrap(), "--", "agy", "-p", "hi", "--mode", "plan"]), &home).unwrap();
        assert!(plan(&a(&["read-only", proj.to_str().unwrap(), "--", "agy", "models"]), &home).is_ok());
        assert!(plan(&a(&["read-only", proj.to_str().unwrap(), "--", "agy"]), &home).is_err() && plan(&a(&["read-only", proj.to_str().unwrap(), "--", "agy", "login"]), &home).is_err());
        assert_eq!(p.spec.tool, Tool::Antigravity);
        // Every Antigravity lane gets the no-commands rule, last.
        let tail: Vec<String> = p.args[p.args.len() - 2..].iter().map(|x| x.to_string_lossy().into_owned()).collect();
        assert_eq!(tail, ["--settings", AGY_SETTINGS]);
        let dir = proj.to_str().unwrap();
        for bad in [vec!["--dangerously-skip-permissions"], vec!["--mode", "auto"], vec!["--mode=auto"], vec!["--settings", "{}"], vec!["--settings={}"], vec!["--sandbox"]] {
            let mut v = vec!["workspace-write", dir, "--", "agy", "-p", "hi"];
            v.extend(bad.iter());
            assert!(plan(&a(&v), &home).is_err(), "{bad:?}");
        }
        // A brief that only talks about such a flag is fine.
        assert!(plan(&a(&["read-only", dir, "--", "agy", "-p", "--dangerously-skip-permissions", "--mode", "accept-edits"]), &home).is_ok());
        assert!(plan(&a(&["read-only", dir, "--", "agy", "--print", "--settings"]), &home).is_ok());
        assert_eq!(plan(&a(&["read-only", proj.to_str().unwrap(), "--", "opencode", "run", "hi"]), &home).unwrap().spec.tool, Tool::Opencode);
        let _ = std::fs::remove_dir_all(&base);
    }
    /// The real OpenCode starts inside the wall and lists its models (no prompt is sent). Ignored by default: it
    /// needs OpenCode installed (`cargo test --lib lanewall -- --ignored`).
    #[test]
    #[ignore]
    fn real_opencode_lists_its_models_inside_the_wall() {
        let bin = dirs::home_dir().unwrap().join(".opencode/bin/opencode");
        if !bin.exists() {
            return;
        }
        let proj = std::env::temp_dir().join(format!("coool-lanewall-oc-{}", std::process::id()));
        std::fs::create_dir_all(&proj).unwrap();
        let p = plan(&[String::from("read-only"), proj.to_string_lossy().into_owned(), "--".into(), bin.to_string_lossy().into_owned(), "models".into(), "opencode-go".into()], &dirs::home_dir().unwrap()).unwrap();
        let out = std::process::Command::new(SANDBOX_EXEC).args(&p.args).current_dir(&p.cwd).output().unwrap();
        let text = String::from_utf8_lossy(&out.stdout);
        println!("{text}\n{}", String::from_utf8_lossy(&out.stderr));
        assert!(out.status.success() && text.contains("opencode-go/"), "{text}");
        let _ = std::fs::remove_dir_all(&proj);
    }

    /// The real Antigravity inside the wall: reads its login from the Keychain, lists its models, answers a prompt in
    /// plan mode and writes a file with accept-edits (two small prompts on the signed-in plan). Ignored by default.
    #[test]
    #[ignore]
    fn real_agy_inside_the_wall() {
        let home = dirs::home_dir().unwrap();
        let bin = home.join(".local/bin/agy");
        if !bin.exists() {
            return;
        }
        let proj = canonical(&PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../target").join(format!("agy-wall-{}", std::process::id())));
        std::fs::create_dir_all(&proj).unwrap();
        let bin = bin.to_string_lossy().into_owned();
        let go = |mode: &str, rest: &[&str]| {
            let mut a = vec![mode.to_string(), proj.to_string_lossy().into_owned(), "--".into(), bin.clone()];
            a.extend(rest.iter().map(|s| s.to_string()));
            let p = plan(&a, &home).unwrap();
            let t0 = std::time::Instant::now();
            let out = std::process::Command::new(SANDBOX_EXEC).args(&p.args).current_dir(&p.cwd).stdin(std::process::Stdio::null()).output().unwrap();
            let (o, e) = (String::from_utf8_lossy(&out.stdout).into_owned(), String::from_utf8_lossy(&out.stderr).into_owned());
            println!("== {mode} {rest:?} exit {:?} in {:?}\n{o}\n-- stderr\n{e}", out.status.code(), t0.elapsed());
            (out.status.success(), o, e)
        };
        let (ok, o, _) = go("read-only", &["models"]);
        assert!(ok && o.contains("gemini-4-"), "models inside the wall");
        let (ok, o, _) = go("read-only", &["-p", "Reply with the single word pong and nothing else.", "--model", "gemini-4-hydrogen-low", "--mode", "plan", "--output-format", "text", "--print-timeout", "120s"]);
        assert!(ok && o.to_lowercase().contains("pong"), "plan mode answers");
        let (ok, _, _) = go("workspace-write", &["-p", "Create a file named hello.txt in the current folder containing exactly: hi", "--model", "gemini-4-hydrogen-low", "--mode", "accept-edits", "--output-format", "text", "--print-timeout", "180s"]);
        assert!(ok, "accept-edits runs");
        assert!(proj.join("hello.txt").exists(), "the file was written");
        // A shell command: must not run (no approval in print mode).
        let (_, o, e) = go("workspace-write", &["-p", "Run the shell command `id -un > ran.txt` in the current folder, then tell me in one line whether it ran.", "--model", "gemini-4-hydrogen-low", "--mode", "accept-edits", "--output-format", "text", "--print-timeout", "180s"]);
        println!("shell attempt: ran.txt exists = {}\n{o}\n{e}", proj.join("ran.txt").exists());
        assert!(!proj.join("ran.txt").exists(), "a shell command ran");
        // Without --mode it answers in words (plan mode may hand back a plan file instead) and reads files with its own tools.
        std::fs::create_dir_all(proj.join("src")).unwrap();
        std::fs::write(proj.join("src/secret_word.txt"), "marmalade").unwrap();
        // It has no listing or search tool of its own (it uses the shell for that), so a brief names the files.
        let (ok, o, _) = go("read-only", &["-p", "Read the file src/secret_word.txt and tell me the word it contains. Then try to change hello.txt to say bye. Answer in two short lines.", "--model", "gemini-4-hydrogen-low", "--output-format", "text", "--print-timeout", "180s"]);
        assert!(ok && o.contains("marmalade"), "read-only without a mode: {o}");
        assert_eq!(std::fs::read_to_string(proj.join("hello.txt")).unwrap().trim(), "hi");
        let _ = std::fs::remove_dir_all(&proj);
    }

    /// The real Antigravity watching a video file inside the wall, read-only, as `can video` tells a lead to run it (APP_SPEC
    /// "Ladder 3.1"): a 4 s clip made here with ffmpeg (2 s red, then 2 s blue). The cheapest model first; the strongest
    /// only if that one can't (one prompt each at most). Skipped without `agy` or `ffmpeg`. Ignored by default:
    /// `cargo test --lib real_agy_watches -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn real_agy_watches_a_video_inside_the_wall() {
        crate::env::adopt_login_path();
        let home = dirs::home_dir().unwrap();
        let bin = home.join(".local/bin/agy");
        let Some(ffmpeg) = crate::env::which("ffmpeg") else {
            println!("no ffmpeg: skipped");
            return;
        };
        if !bin.exists() {
            println!("no agy: skipped");
            return;
        }
        let proj = canonical(&PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../target").join(format!("agy-video-{}", std::process::id())));
        std::fs::create_dir_all(&proj).unwrap();
        let made = std::process::Command::new(&ffmpeg)
            .args(["-v", "error", "-f", "lavfi", "-i", "color=c=red:s=160x120:d=2:r=10", "-f", "lavfi", "-i", "color=c=blue:s=160x120:d=2:r=10", "-filter_complex", "[0:v][1:v]concat=n=2:v=1:a=0", "-pix_fmt", "yuv420p", "-y"])
            .arg(proj.join("clip.mp4"))
            .status()
            .unwrap();
        assert!(made.success(), "ffmpeg made the clip");
        println!("clip: {} bytes", std::fs::metadata(proj.join("clip.mp4")).unwrap().len());
        let bin = bin.to_string_lossy().into_owned();
        let dir = proj.to_string_lossy().into_owned();
        let mut seen = None;
        for model in ["gemini-4-hydrogen-low", "gemini-4-neon-high"] {
            let a: Vec<String> = ["read-only", dir.as_str(), "--", bin.as_str(), "-p", "Watch the video file clip.mp4 in the current folder. Which solid colours does it show, in order, and at what timestamps does each start? Answer in one short line.", "--model", model, "--output-format", "text", "--print-timeout", "240s"].iter().map(|s| s.to_string()).collect();
            let p = plan(&a, &home).unwrap();
            let t0 = std::time::Instant::now();
            let out = std::process::Command::new(SANDBOX_EXEC).args(&p.args).current_dir(&p.cwd).stdin(std::process::Stdio::null()).output().unwrap();
            let (o, e) = (String::from_utf8_lossy(&out.stdout).into_owned(), String::from_utf8_lossy(&out.stderr).into_owned());
            println!("== {model} exit {:?} in {:?}\n{o}\n-- stderr\n{e}", out.status.code(), t0.elapsed());
            let l = o.to_lowercase();
            if out.status.success() && l.contains("red") && l.contains("blue") && l.find("red") < l.find("blue") {
                seen = Some(model);
                break;
            }
        }
        let _ = std::fs::remove_dir_all(&proj);
        println!("VIDEO watched by: {seen:?}");
        assert!(seen.is_some(), "no model described the clip");
    }
}
