//! The safe-commands judge (CHAT_SPEC "Harmless file commands"): a deterministic check, no AI call, that answers a
//! chat's shell-command permission request with "allow once" when the command only shuffles or reads files inside
//! the chat's project. Anything it doesn't fully understand goes to the person exactly as before.
//!
//! A command passes only when ALL of these hold (otherwise `Err(why not)`):
//!
//! - It parses completely with a strict tokenizer: words of plain characters, `'…'`, `"…"` (no `$`, backtick, `\` or
//!   `!` inside) and `\x` escapes, separated by single spaces; simple commands joined only by `;` or `&&`. No pipes,
//!   redirections, subshells, `$`, backticks, globs (`* ? [ ] { }`), `#`, `^`, `!`, background `&`, a word starting
//!   with `=`, `~user`, control characters (tabs and newlines included), non-ASCII characters that aren't letters or
//!   digits (lookalike dashes and spaces), more than 2000 characters, 8 commands or 64 words.
//! - `cd <dir>` only as the first command, to an existing folder inside the project.
//! - Every program is on [`SPECS`] (file shuffling and reading tools) and every option is a known short option of
//!   that program, before its operands (`--` ends them; no long options, no operand starting with `-`).
//! - Every path is resolved on disk now, component by component (`..` after a symlink is the physical parent; a
//!   symlink that leads nowhere is refused). Written paths (cp/mv/mkdir/touch targets, mv sources) are inside the
//!   project and not protected ([`super::acp::policy::protected`], `.env*`, a hard-linked file). Read paths are inside
//!   the project, this chat's own Claude tool-results folder, or a temp folder; printed paths (cat, head, tail, diff,
//!   cmp) only inside the project; never a credential location or a secret-looking file.
//! - Claude Code (whose shell keeps the folder of an earlier `cd`): a relative path needs a leading `cd`, and the
//!   command that runs is coool's re-quoted copy of what was judged (absolute program paths, `builtin cd`), so the
//!   shell runs exactly what was checked.

use super::acp::policy::{AGENT_NOTES, ANYWHERE, NESTED_NOTES, protected, secret};
use std::ffi::OsString;
use std::os::unix::fs::MetadataExt;
use std::path::{Component, Path, PathBuf};

pub const MAX_LEN: usize = 2000;
const MAX_CMDS: usize = 8;
const MAX_WORDS: usize = 64;
/// Files a recursive copy or a folder move may hold for the judge to look at them all.
const WALK_CAP: usize = 5000;

/// What the judge decides against.
#[derive(Clone, Debug)]
pub struct Ctx {
    /// The chat's project folder (or worktree), canonical.
    pub root: PathBuf,
    /// The home folder, canonical.
    pub home: PathBuf,
    /// `~/.claude`, canonical, when it exists.
    pub claude: Option<PathBuf>,
    /// The chat's Claude session id: its `tool-results` folder may be read.
    pub session: Option<String>,
    /// Temp folders (canonical) that may be read.
    pub temps: Vec<PathBuf>,
}

impl Ctx {
    /// The real context of a chat in `root`. Err: a folder the judge never works in (`/`, the home folder or above
    /// it, a credential folder).
    pub fn new(root: &str, session: Option<&str>) -> Result<Self, String> {
        let home = dirs::home_dir().and_then(|h| h.canonicalize().ok()).ok_or("no home folder")?;
        let claude = home.join(".claude").canonicalize().ok();
        let mut temps = vec![PathBuf::from("/private/tmp")];
        if let Ok(t) = std::env::temp_dir().canonicalize()
            && t.starts_with("/private/var/folders")
        {
            temps.push(t);
        }
        Self::with(root, home, claude, session, temps)
    }

    pub fn with(root: &str, home: PathBuf, claude: Option<PathBuf>, session: Option<&str>, temps: Vec<PathBuf>) -> Result<Self, String> {
        let root = Path::new(root).canonicalize().map_err(|_| "the chat's folder can't be read".to_string())?;
        if root.components().count() < 3 || home.starts_with(&root) {
            return Err("the chat's folder is too wide (the home folder or above)".into());
        }
        let session = session.filter(|s| !s.is_empty() && s.len() <= 64 && s.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')).map(str::to_string);
        let c = Ctx { root, home, claude, session, temps };
        if c.credential(&c.root) {
            return Err("the chat's folder is a credential folder".into());
        }
        Ok(c)
    }

    /// A credential location under the home folder (`~/.ssh`, `~/.aws`, the agents' own folders, keychains, ...).
    fn credential(&self, p: &Path) -> bool {
        let Ok(rel) = p.strip_prefix(&self.home) else { return false };
        let first = rel.components().next().map(|c| c.as_os_str().to_string_lossy().to_lowercase()).unwrap_or_default();
        const CRED: &[&str] = &[".ssh", ".aws", ".gnupg", ".claude", ".codex", ".gemini", ".opencode", ".config", ".docker", ".kube", ".azure", ".netrc", ".npmrc", ".pypirc", ".git-credentials", ".password-store", "library"];
        CRED.contains(&first.as_str())
    }

    fn area(&self, p: &Path) -> Area {
        if let Ok(rel) = p.strip_prefix(&self.root) {
            return Area::Project(rel.to_path_buf());
        }
        if let (Some(c), Some(s)) = (&self.claude, &self.session)
            && let Ok(rel) = p.strip_prefix(c)
        {
            let parts: Vec<String> = rel.components().map(|c| c.as_os_str().to_string_lossy().into_owned()).collect();
            if parts.len() >= 4 && parts[0] == "projects" && parts[2] == *s && parts[3] == "tool-results" {
                return Area::ToolResults;
            }
        }
        if p.starts_with(&self.home) {
            return Area::Outside;
        }
        if self.temps.iter().any(|t| p.starts_with(t) && p != t) {
            return Area::Temp;
        }
        Area::Outside
    }
}

#[derive(Clone, Debug, PartialEq)]
enum Area {
    Project(PathBuf),
    ToolResults,
    Temp,
    Outside,
}

/// An allowed command.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Verdict {
    /// One plain line: "copies a file from this chat's tool results into renders/".
    pub reason: String,
    /// The command to run instead (Claude Code): the same, re-quoted, with absolute program paths.
    pub rewritten: Option<String>,
}

// ---------------------------------------------------------------- tokenizer

#[derive(Clone, Debug, PartialEq)]
struct Word {
    text: String,
    /// Starts with an unquoted `~` (alone or before `/`): the home folder.
    tilde: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Sep {
    Semi,
    And,
}

type Cmd = (Vec<Word>, Option<Sep>);

fn tokenize(s: &str) -> Result<Vec<Cmd>, String> {
    if s.len() > MAX_LEN {
        return Err("the command is too long".into());
    }
    for c in s.chars() {
        if c.is_control() {
            return Err("a control character (tab, newline, ...)".into());
        }
        if !c.is_ascii() && !c.is_alphanumeric() {
            return Err(format!("an unusual character ({c:?})"));
        }
    }
    let chars: Vec<char> = s.trim_matches(' ').chars().collect();
    let mut cmds: Vec<Cmd> = Vec::new();
    let mut words: Vec<Word> = Vec::new();
    let mut cur = String::new();
    let mut started = false;
    let mut tilde = false;
    let mut i = 0;
    let end_word = |words: &mut Vec<Word>, cur: &mut String, started: &mut bool, tilde: &mut bool| {
        if *started {
            words.push(Word { text: std::mem::take(cur), tilde: *tilde });
        }
        *started = false;
        *tilde = false;
    };
    while i < chars.len() {
        let c = chars[i];
        match c {
            ' ' => end_word(&mut words, &mut cur, &mut started, &mut tilde),
            '\'' => {
                let close = chars[i + 1..].iter().position(|&x| x == '\'').ok_or("an unclosed quote")?;
                cur.extend(&chars[i + 1..i + 1 + close]);
                started = true;
                i += close + 1;
            }
            '"' => {
                let close = chars[i + 1..].iter().position(|&x| x == '"').ok_or("an unclosed quote")?;
                let inner = &chars[i + 1..i + 1 + close];
                if let Some(bad) = inner.iter().find(|x| matches!(x, '$' | '`' | '\\' | '!')) {
                    return Err(format!("`{bad}` inside double quotes"));
                }
                cur.extend(inner);
                started = true;
                i += close + 1;
            }
            '\\' => {
                let n = *chars.get(i + 1).ok_or("a trailing backslash")?;
                cur.push(n);
                started = true;
                i += 1;
            }
            ';' => {
                end_word(&mut words, &mut cur, &mut started, &mut tilde);
                if words.is_empty() {
                    return Err("an empty command".into());
                }
                cmds.push((std::mem::take(&mut words), Some(Sep::Semi)));
            }
            '&' => {
                if chars.get(i + 1) != Some(&'&') {
                    return Err("a background `&`".into());
                }
                end_word(&mut words, &mut cur, &mut started, &mut tilde);
                if words.is_empty() {
                    return Err("an empty command".into());
                }
                cmds.push((std::mem::take(&mut words), Some(Sep::And)));
                i += 1;
            }
            '~' => {
                let next = chars.get(i + 1).copied();
                if started || !matches!(next, None | Some('/' | ' ' | ';' | '&')) {
                    return Err("`~` other than the home folder".into());
                }
                cur.push('~');
                started = true;
                tilde = true;
            }
            '=' if !started => return Err("a word starting with `=`".into()),
            '|' => return Err("a pipe".into()),
            '<' | '>' => return Err("a redirection".into()),
            '(' | ')' => return Err("a subshell".into()),
            '`' | '$' => return Err("a substitution or variable".into()),
            '*' | '?' | '[' | ']' | '{' | '}' => return Err("a glob or brace pattern".into()),
            '!' | '#' | '^' => return Err(format!("`{c}`")),
            c => {
                cur.push(c);
                started = true;
            }
        }
        i += 1;
    }
    end_word(&mut words, &mut cur, &mut started, &mut tilde);
    if words.is_empty() {
        return Err(if cmds.is_empty() { "an empty command" } else { "a command ending in a separator" }.into());
    }
    cmds.push((words, None));
    if cmds.len() > MAX_CMDS {
        return Err("too many commands".into());
    }
    if cmds.iter().map(|c| c.0.len()).sum::<usize>() > MAX_WORDS {
        return Err("too many words".into());
    }
    Ok(cmds)
}

// ---------------------------------------------------------------- programs

#[derive(Clone, Copy, Debug, PartialEq)]
enum Ops {
    /// No operands.
    None,
    /// Text only, never a file (echo, basename, dirname).
    Text,
    /// cp
    Copy,
    /// mv
    Move,
    /// mkdir, touch
    Write,
    /// Looks at files without printing them (ls, wc, file, stat, du); the current folder when none is named.
    Look,
    /// Prints file contents (cat, head, tail).
    Print,
    /// Exactly two files, printed in part (diff, cmp).
    Compare,
}

struct Spec {
    name: &'static str,
    /// Short options without a value.
    flags: &'static str,
    /// Short options that take a value.
    valued: &'static str,
    /// `-5` as `-n 5` (head, tail).
    numeric: bool,
    ops: Ops,
    min: usize,
    max: usize,
}

/// The programs the judge knows, with every option it lets through.
const SPECS: &[Spec] = &[
    Spec { name: "cp", flags: "Rpnvf", valued: "", numeric: false, ops: Ops::Copy, min: 2, max: 32 },
    Spec { name: "mv", flags: "fnv", valued: "", numeric: false, ops: Ops::Move, min: 2, max: 32 },
    Spec { name: "mkdir", flags: "pv", valued: "", numeric: false, ops: Ops::Write, min: 1, max: 32 },
    Spec { name: "touch", flags: "cam", valued: "", numeric: false, ops: Ops::Write, min: 1, max: 32 },
    Spec { name: "ls", flags: "1aAlhRrtSdFGi", valued: "", numeric: false, ops: Ops::Look, min: 0, max: 32 },
    Spec { name: "cat", flags: "nbs", valued: "", numeric: false, ops: Ops::Print, min: 1, max: 16 },
    Spec { name: "head", flags: "", valued: "nc", numeric: true, ops: Ops::Print, min: 1, max: 16 },
    Spec { name: "tail", flags: "r", valued: "nc", numeric: true, ops: Ops::Print, min: 1, max: 16 },
    Spec { name: "wc", flags: "lwcm", valued: "", numeric: false, ops: Ops::Look, min: 1, max: 32 },
    Spec { name: "file", flags: "b", valued: "", numeric: false, ops: Ops::Look, min: 1, max: 32 },
    Spec { name: "stat", flags: "Llsx", valued: "f", numeric: false, ops: Ops::Look, min: 1, max: 32 },
    Spec { name: "du", flags: "shkca", valued: "d", numeric: false, ops: Ops::Look, min: 0, max: 32 },
    Spec { name: "diff", flags: "uqbwi", valued: "", numeric: false, ops: Ops::Compare, min: 2, max: 2 },
    Spec { name: "cmp", flags: "sl", valued: "", numeric: false, ops: Ops::Compare, min: 2, max: 2 },
    Spec { name: "basename", flags: "", valued: "", numeric: false, ops: Ops::Text, min: 1, max: 2 },
    Spec { name: "dirname", flags: "", valued: "", numeric: false, ops: Ops::Text, min: 1, max: 8 },
    Spec { name: "pwd", flags: "LP", valued: "", numeric: false, ops: Ops::None, min: 0, max: 0 },
    Spec { name: "echo", flags: "n", valued: "", numeric: false, ops: Ops::Text, min: 0, max: 32 },
    Spec { name: "true", flags: "", valued: "", numeric: false, ops: Ops::None, min: 0, max: 0 },
];

/// Shell builtins the rewrite calls with `builtin` (never a function of the same name).
const BUILTINS: &[&str] = &["cd", "echo", "pwd", "true"];

/// The system copy of a program (`/bin/cp`, `/usr/bin/head`); None when neither exists.
fn system_path(name: &str) -> Option<String> {
    ["/bin", "/usr/bin"].iter().map(|d| format!("{d}/{name}")).find(|p| Path::new(p).is_file())
}

/// The program a command's first word names: a bare name on the list, or its system path.
fn spec_of(word: &str) -> Option<&'static Spec> {
    let name = match word.rsplit_once('/') {
        Some((dir, n)) if dir == "/bin" || dir == "/usr/bin" => n,
        Some(_) => return None,
        None => word,
    };
    SPECS.iter().find(|s| s.name == name)
}

/// A command's options and operands, after its grammar was checked.
struct Parsed<'a> {
    spec: &'static Spec,
    flags: String,
    operands: Vec<&'a Word>,
}

fn parse_args<'a>(spec: &'static Spec, args: &'a [Word]) -> Result<Parsed<'a>, String> {
    let mut flags = String::new();
    let mut operands = Vec::new();
    let mut done = false;
    let mut i = 0;
    let echo = spec.name == "echo";
    while i < args.len() {
        let w = &args[i];
        let t = w.text.as_str();
        if !done && t == "--" && !echo && !matches!(spec.ops, Ops::Text) {
            done = true;
        } else if !done && t.starts_with('-') && t.len() > 1 && !w.tilde {
            if !operands.is_empty() {
                return Err(format!("an option after the operands of {}", spec.name));
            }
            if echo && (t != "-n" || i != 0) {
                return Err("an echo option other than a leading -n".into());
            }
            if t.starts_with("--") {
                return Err(format!("a long option ({t})"));
            }
            let body = &t[1..];
            if spec.numeric && body.chars().all(|c| c.is_ascii_digit()) {
                flags.push('n');
            } else {
                let cs: Vec<char> = body.chars().collect();
                let mut k = 0;
                while k < cs.len() {
                    let ch = cs[k];
                    if spec.flags.contains(ch) {
                        flags.push(ch);
                    } else if spec.valued.contains(ch) {
                        let rest: String = cs[k + 1..].iter().collect();
                        let value = if rest.is_empty() {
                            i += 1;
                            args.get(i).map(|w| w.text.clone()).ok_or(format!("-{ch} without its value"))?
                        } else {
                            rest
                        };
                        check_value(spec.name, ch, &value)?;
                        flags.push(ch);
                        break;
                    } else {
                        return Err(format!("{} doesn't take -{ch} here", spec.name));
                    }
                    k += 1;
                }
            }
        } else {
            if t.starts_with('-') {
                return Err(format!("an operand starting with `-` ({t})"));
            }
            operands.push(w);
        }
        i += 1;
    }
    if operands.len() < spec.min || operands.len() > spec.max {
        return Err(format!("{} with {} operands", spec.name, operands.len()));
    }
    Ok(Parsed { spec, flags, operands })
}

fn check_value(prog: &str, flag: char, v: &str) -> Result<(), String> {
    let digits = |s: &str| !s.is_empty() && s.len() <= 9 && s.chars().all(|c| c.is_ascii_digit());
    let ok = match (prog, flag) {
        ("head", _) | ("du", 'd') => digits(v),
        ("tail", _) => digits(v.strip_prefix('+').unwrap_or(v)),
        ("stat", 'f') => !v.is_empty() && !v.starts_with('-'),
        _ => false,
    };
    if ok { Ok(()) } else { Err(format!("{prog} -{flag} with the value {v:?}")) }
}

// ---------------------------------------------------------------- paths

#[derive(Clone, Debug)]
struct Res {
    path: PathBuf,
    exists: bool,
}

impl Ctx {
    /// `w` as an absolute path, resolved on disk component by component. `follow`: a symlink as the last component
    /// is followed too (what cp, cat, touch do); else the link itself (mv's source).
    fn resolve(&self, w: &Word, cwd: Option<&Path>, follow: bool) -> Result<Res, String> {
        let t = w.text.as_str();
        if t.is_empty() {
            return Err("an empty path".into());
        }
        let abs = if w.tilde {
            match t.strip_prefix("~/") {
                Some(rest) => self.home.join(rest),
                None => self.home.clone(),
            }
        } else if t.starts_with('~') {
            return Err("a path starting with a quoted `~`".into());
        } else if t.starts_with('/') {
            PathBuf::from(t)
        } else {
            cwd.ok_or_else(|| format!("a relative path ({t}) without a leading `cd`"))?.join(t)
        };
        let comps: Vec<Component> = abs.components().collect();
        let mut cur = PathBuf::from("/");
        let mut missing: Vec<OsString> = Vec::new();
        for (i, c) in comps.iter().enumerate() {
            let last = i + 1 == comps.len();
            match c {
                Component::RootDir => cur = PathBuf::from("/"),
                Component::CurDir => {}
                Component::ParentDir => {
                    if !missing.is_empty() {
                        return Err("`..` after a folder that doesn't exist".into());
                    }
                    cur.pop();
                }
                Component::Normal(n) => {
                    if !missing.is_empty() {
                        missing.push(n.to_os_string());
                        continue;
                    }
                    let cand = cur.join(n);
                    match std::fs::symlink_metadata(&cand) {
                        Err(e) if e.kind() == std::io::ErrorKind::NotFound => missing.push(n.to_os_string()),
                        Err(_) => return Err(format!("{} can't be read", cand.display())),
                        Ok(m) if m.file_type().is_symlink() => {
                            if last && !follow {
                                cur = cand;
                            } else {
                                cur = cand.canonicalize().map_err(|_| format!("{} is a symlink that leads nowhere", cand.display()))?;
                            }
                        }
                        Ok(_) => cur = cand,
                    }
                }
                Component::Prefix(_) => return Err("an unusual path".into()),
            }
        }
        let exists = missing.is_empty();
        for m in missing {
            cur.push(m);
        }
        Ok(Res { path: cur, exists })
    }

    /// Why `p` may not be written, or None.
    fn write_bar(&self, p: &Path) -> Option<String> {
        let Area::Project(rel) = self.area(p) else { return Some(format!("{} is outside the project", self.show(p))) };
        if let Some(why) = protected(&rel) {
            return Some(format!("{} is {why}", self.show(p)));
        }
        if secret(&rel) {
            return Some(format!("{} may hold secrets", self.show(p)));
        }
        if let Ok(m) = std::fs::symlink_metadata(p)
            && m.is_file()
            && m.nlink() > 1
        {
            return Some(format!("{} is hard-linked elsewhere", self.show(p)));
        }
        None
    }

    /// Why `p` may not be read (copied from, looked at; `print`: its contents shown), or None.
    fn read_bar(&self, p: &Path, print: bool) -> Option<String> {
        if self.credential(p) && self.area(p) != Area::ToolResults {
            return Some(format!("{} is a credential location", self.show(p)));
        }
        if secret_name(p) {
            return Some(format!("{} may hold secrets", self.show(p)));
        }
        match self.area(p) {
            Area::Project(_) => None,
            Area::ToolResults | Area::Temp if !print => None,
            Area::Outside => Some(format!("{} is outside the project", self.show(p))),
            _ => Some(format!("{}: only the project's files are shown", self.show(p))),
        }
    }

    /// A path as the reason line names it.
    fn show(&self, p: &Path) -> String {
        match self.area(p) {
            Area::Project(rel) if rel.as_os_str().is_empty() => "the project folder".into(),
            Area::Project(rel) => rel.to_string_lossy().into_owned(),
            Area::ToolResults => "this chat's tool results".into(),
            Area::Temp => "a temp folder".into(),
            Area::Outside => p.to_string_lossy().into_owned(),
        }
    }

    /// Where a read came from, in the reason line.
    fn origin(&self, p: &Path) -> &'static str {
        match self.area(p) {
            Area::Project(_) => "the project",
            Area::ToolResults => "this chat's tool results",
            Area::Temp => "a temp folder",
            Area::Outside => "outside",
        }
    }
}

/// A name that usually holds a secret: `.env*` (not the examples), private keys, token files.
fn secret_name(p: &Path) -> bool {
    if secret(p) {
        return true;
    }
    let Some(n) = p.file_name().map(|n| n.to_string_lossy().to_lowercase()) else { return false };
    n.starts_with("id_rsa") || n.starts_with("id_ed25519") || n.starts_with("id_ecdsa") || n.starts_with("id_dsa") || n.ends_with(".pem") || n.ends_with(".key") || n.ends_with(".p12") || n.ends_with(".pfx") || matches!(n.as_str(), ".netrc" | ".npmrc" | ".pypirc" | ".git-credentials" | "credentials" | "credentials.json")
}

/// Every entry under `dir` (not following symlinks), relative to it; Err past [`WALK_CAP`] or on an unreadable one.
fn walk(dir: &Path, mut f: impl FnMut(&Path, &std::fs::Metadata) -> Result<(), String>) -> Result<(), String> {
    let mut stack = vec![PathBuf::new()];
    let mut n = 0;
    while let Some(rel) = stack.pop() {
        let rd = std::fs::read_dir(dir.join(&rel)).map_err(|_| format!("{} can't be read", dir.join(&rel).display()))?;
        for e in rd {
            let e = e.map_err(|_| "a folder can't be read".to_string())?;
            n += 1;
            if n > WALK_CAP {
                return Err("too many files to check".into());
            }
            let r = rel.join(e.file_name());
            let m = std::fs::symlink_metadata(dir.join(&r)).map_err(|_| "a file can't be read".to_string())?;
            f(&r, &m)?;
            if m.is_dir() {
                stack.push(r);
            }
        }
    }
    Ok(())
}

/// A name nobody but the person may place: git's internals, direnv's, the agents' instructions.
fn placed_name_bar(rel: &Path) -> Option<String> {
    for c in rel.components() {
        let n = c.as_os_str().to_string_lossy();
        if ANYWHERE.iter().chain(NESTED_NOTES).chain(AGENT_NOTES.iter().filter(|n| n.starts_with('.'))).any(|x| x.eq_ignore_ascii_case(&n)) {
            return Some(format!("it holds {n}"));
        }
    }
    None
}

// ---------------------------------------------------------------- the judge

/// Judges `cmd`. `cwd`: the folder it runs in when the request says (Codex); None: unknown (Claude Code keeps the
/// folder of an earlier `cd`), so relative paths need a leading `cd`. `rewrite`: return the command to run instead.
pub fn judge(cmd: &str, cwd: Option<&str>, ctx: &Ctx, rewrite: bool) -> Result<Verdict, String> {
    let cmds = tokenize(cmd)?;
    let mut cwd: Option<PathBuf> = match cwd {
        Some(c) => {
            let p = Path::new(c).canonicalize().map_err(|_| "the command's folder can't be read".to_string())?;
            Some(p)
        }
        None => None,
    };
    let mut reasons: Vec<String> = Vec::new();
    let mut out: Vec<String> = Vec::new();
    // Folders an earlier `mkdir` of the chain makes: a later cp or mv may land in them.
    let mut made: Vec<PathBuf> = Vec::new();
    for (k, (words, sep)) in cmds.iter().enumerate() {
        let prog = &words[0];
        if prog.tilde || prog.text.contains('=') {
            return Err("an environment assignment or unusual program".into());
        }
        if prog.text == "cd" {
            if k != 0 {
                return Err("`cd` after the first command".into());
            }
            let [dir] = &words[1..] else { return Err("`cd` takes one folder here".into()) };
            if dir.text.starts_with('-') {
                return Err("`cd` with an option".into());
            }
            let r = ctx.resolve(dir, cwd.as_deref(), true)?;
            if !r.exists || !r.path.is_dir() {
                return Err(format!("`cd` to {}, which isn't a folder", dir.text));
            }
            if !matches!(ctx.area(&r.path), Area::Project(_)) {
                return Err(format!("`cd` to {}, outside the project", ctx.show(&r.path)));
            }
            out.push(format!("builtin cd -- {}", quote(&r.path.to_string_lossy())));
            // A cd that fails would leave the rest in another folder: the rewrite runs them only after it.
            out.push(" && ".into());
            cwd = Some(r.path);
            continue;
        }
        let spec = spec_of(&prog.text).ok_or_else(|| format!("`{}` isn't a file command coool knows", prog.text))?;
        let p = parse_args(spec, &words[1..])?;
        reasons.extend(check(&p, ctx, cwd.as_deref(), &mut made)?);
        // The rewrite: the system program (or the builtin), every word re-quoted, `~` spelled out.
        let head = if BUILTINS.contains(&spec.name) { format!("builtin {}", spec.name) } else { system_path(spec.name).ok_or_else(|| format!("no system {}", spec.name))? };
        let mut line = head;
        for w in &words[1..] {
            line.push(' ');
            let t = if w.tilde { format!("{}{}", ctx.home.display(), &w.text[1..]) } else { w.text.clone() };
            line.push_str(&quote(&t));
        }
        out.push(line);
        match sep {
            Some(Sep::Semi) => out.push("; ".into()),
            Some(Sep::And) => out.push(" && ".into()),
            None => {}
        }
    }
    if out.last().is_some_and(|l| l == " && ") {
        // Only a `cd`: nothing that needs judging (it changes no file).
        out.pop();
        reasons.push("changes folder".into());
    }
    if !rewrite && !path_sane(&ctx.root) {
        return Err("the PATH names a relative folder or one inside the project".into());
    }
    let mut reason = reasons.join(", then ");
    if reason.chars().count() > 160 {
        reason = format!("{}…", reason.chars().take(159).collect::<String>());
    }
    Ok(Verdict { reason, rewritten: rewrite.then(|| out.concat()) })
}

/// The script of `<shell> -c '<script>'` / `-lc` as Codex sends a command (quoted exactly as a shell reads it); any
/// other command as it is.
pub fn shell_script(raw: &str) -> String {
    if let Ok(cmds) = tokenize(raw)
        && let [(words, None)] = cmds.as_slice()
        && let [sh, flag, script] = words.as_slice()
        && matches!(sh.text.as_str(), "/bin/zsh" | "/bin/bash" | "/bin/sh" | "zsh" | "bash" | "sh")
        && matches!(flag.text.as_str(), "-c" | "-lc")
    {
        return script.text.clone();
    }
    raw.to_string()
}

/// Without a rewrite the shell finds the programs on its PATH: none of its folders may be relative or in the project
/// (where an agent could put its own `cp`).
fn path_sane(root: &Path) -> bool {
    let path = std::env::var("PATH").unwrap_or_default();
    path.split(':').all(|d| {
        if d.is_empty() || !d.starts_with('/') {
            return false;
        }
        let p = Path::new(d).canonicalize().unwrap_or_else(|_| PathBuf::from(d));
        !p.starts_with(root)
    })
}

/// A word for the shell: as it is when plain, else in single quotes.
fn quote(s: &str) -> String {
    let plain = !s.is_empty() && !s.starts_with(['~', '=']) && s.chars().all(|c| c.is_ascii_alphanumeric() || "_./:@%+,-".contains(c));
    if plain { s.to_string() } else { format!("'{}'", s.replace('\'', "'\\''")) }
}

/// The checks of one command; Ok(its reason line).
fn check(p: &Parsed, ctx: &Ctx, cwd: Option<&Path>, made: &mut Vec<PathBuf>) -> Result<Vec<String>, String> {
    let name = p.spec.name;
    let bar = |why: Option<String>| -> Result<(), String> { why.map_or(Ok(()), Err) };
    match p.spec.ops {
        Ops::None | Ops::Text => Ok(vec![if name == "true" { "does nothing".into() } else { "prints text".into() }]),
        Ops::Look | Ops::Print | Ops::Compare => {
            let print = !matches!(p.spec.ops, Ops::Look);
            let here = Word { text: ".".into(), tilde: false };
            let ops: Vec<&Word> = if p.operands.is_empty() { vec![&here] } else { p.operands.clone() };
            let mut shown = Vec::new();
            for w in ops {
                let r = ctx.resolve(w, cwd, true)?;
                bar(ctx.read_bar(&r.path, print))?;
                shown.push(ctx.show(&r.path));
            }
            let verb = match p.spec.ops {
                Ops::Look => "looks at",
                Ops::Print => "shows",
                _ => "compares",
            };
            Ok(vec![format!("{verb} {}", list(&shown, " and "))])
        }
        Ops::Write => {
            let mut shown = Vec::new();
            for w in &p.operands {
                let r = ctx.resolve(w, cwd, true)?;
                bar(ctx.write_bar(&r.path))?;
                shown.push(ctx.show(&r.path));
                if name == "mkdir" {
                    made.push(r.path);
                }
            }
            Ok(vec![if name == "mkdir" { format!("makes the folder{} {}", if shown.len() > 1 { "s" } else { "" }, list(&shown, ", ")) } else { format!("creates or touches {}", list(&shown, ", ")) }])
        }
        Ops::Copy => check_copy(p, ctx, cwd, made),
        Ops::Move => check_move(p, ctx, cwd, made),
    }
}

fn list(xs: &[String], sep: &str) -> String {
    if xs.len() > 3 { format!("{} and {} more", xs[..2].join(", "), xs.len() - 2) } else { xs.join(sep) }
}

/// The name a source keeps when it lands in a folder.
fn landing_name(w: &Word) -> Result<OsString, String> {
    if w.text.ends_with('/') {
        return Err("a source ending in `/` (its contents would be copied)".into());
    }
    Path::new(&w.text).file_name().map(|n| n.to_os_string()).ok_or_else(|| format!("{} has no name to land under", w.text))
}

fn check_copy(p: &Parsed, ctx: &Ctx, cwd: Option<&Path>, made: &[PathBuf]) -> Result<Vec<String>, String> {
    let recursive = p.flags.contains('R');
    let (srcs, dest) = p.operands.split_at(p.operands.len() - 1);
    let d = ctx.resolve(dest[0], cwd, true)?;
    let into_dir = (d.exists && d.path.is_dir()) || (!d.exists && made.contains(&d.path));
    if !into_dir && (srcs.len() > 1 || dest[0].text.ends_with('/')) {
        return Err(format!("{} isn't a folder", dest[0].text));
    }
    let mut origins: Vec<&'static str> = Vec::new();
    let mut folders = 0;
    for s in srcs {
        let link = ctx.resolve(s, cwd, false)?;
        if !link.exists {
            return Err(format!("{} doesn't exist", s.text));
        }
        let lm = std::fs::symlink_metadata(&link.path).map_err(|_| format!("{} can't be read", s.text))?;
        if lm.file_type().is_symlink() && recursive {
            return Err(format!("{} is a symlink (copied as a link with -R)", s.text));
        }
        let r = ctx.resolve(s, cwd, true)?;
        if let Some(why) = ctx.read_bar(&r.path, false) {
            return Err(why);
        }
        let is_dir = r.path.is_dir();
        if is_dir && !recursive {
            return Err(format!("{} is a folder (cp without -R)", s.text));
        }
        let target = if into_dir {
            let t = Word { text: d.path.join(landing_name(s)?).to_string_lossy().into_owned(), tilde: false };
            ctx.resolve(&t, None, true)?.path
        } else {
            d.path.clone()
        };
        if let Some(why) = ctx.write_bar(&target) {
            return Err(why);
        }
        if is_dir {
            folders += 1;
            if target.starts_with(&r.path) {
                return Err("a folder copied into itself".into());
            }
            let trel = match ctx.area(&target) {
                Area::Project(rel) => rel,
                _ => return Err("outside the project".into()),
            };
            walk(&r.path, |rel, m| {
                if m.file_type().is_symlink() {
                    return Err(format!("{} holds a symlink ({})", s.text, rel.display()));
                }
                if let Some(why) = protected(&trel.join(rel)).map(str::to_string).or_else(|| placed_name_bar(rel)) {
                    return Err(format!("the copy would place {} ({why})", rel.display()));
                }
                if secret_name(rel) {
                    return Err(format!("{} holds {} (may hold secrets)", s.text, rel.display()));
                }
                Ok(())
            })?;
            if target.is_dir() {
                // Merging into a folder that exists: its symlinks and hard links would be written through.
                walk(&target, |rel, m| {
                    if m.file_type().is_symlink() || (m.is_file() && m.nlink() > 1) {
                        return Err(format!("{} holds a link ({})", ctx.show(&target), rel.display()));
                    }
                    Ok(())
                })?;
            }
        }
        origins.push(ctx.origin(&r.path));
    }
    origins.dedup();
    let what = if folders > 0 { if srcs.len() == 1 { "a folder".to_string() } else { format!("{} items", srcs.len()) } } else if srcs.len() == 1 { "a file".to_string() } else { format!("{} files", srcs.len()) };
    let from = if origins.len() == 1 { origins[0] } else { "several places" };
    let to = if into_dir { format!("into {}", dir_show(ctx, &d.path)) } else { format!("to {}", ctx.show(&d.path)) };
    Ok(vec![format!("copies {what} from {from} {to}")])
}

fn dir_show(ctx: &Ctx, p: &Path) -> String {
    let s = ctx.show(p);
    if s == "the project folder" { s } else { format!("{s}/") }
}

fn check_move(p: &Parsed, ctx: &Ctx, cwd: Option<&Path>, made: &[PathBuf]) -> Result<Vec<String>, String> {
    let (srcs, dest) = p.operands.split_at(p.operands.len() - 1);
    let df = ctx.resolve(dest[0], cwd, true)?;
    let into_dir = (df.exists && df.path.is_dir()) || (!df.exists && made.contains(&df.path));
    if !into_dir && (srcs.len() > 1 || dest[0].text.ends_with('/')) {
        return Err(format!("{} isn't a folder", dest[0].text));
    }
    let mut shown = Vec::new();
    for s in srcs {
        let r = ctx.resolve(s, cwd, false)?;
        if !r.exists {
            return Err(format!("{} doesn't exist", s.text));
        }
        if let Some(why) = ctx.write_bar(&r.path) {
            return Err(why);
        }
        let m = std::fs::symlink_metadata(&r.path).map_err(|_| format!("{} can't be read", s.text))?;
        let target = if into_dir {
            df.path.join(landing_name(s)?)
        } else {
            ctx.resolve(dest[0], cwd, false)?.path
        };
        if let Some(why) = ctx.write_bar(&target) {
            return Err(why);
        }
        if m.is_dir() {
            if target.starts_with(&r.path) {
                return Err("a folder moved into itself".into());
            }
            walk(&r.path, |rel, _| placed_name_bar(rel).map_or(Ok(()), |why| Err(format!("{} can't move: {why}", s.text))))?;
        }
        shown.push(format!("{} to {}", ctx.show(&r.path), if into_dir { dir_show(ctx, &df.path) } else { ctx.show(&target) }));
    }
    Ok(vec![format!("moves {}", list(&shown, ", "))])
}

#[cfg(test)]
mod tests;
