//! The safe-commands judge (CHAT_SPEC "Harmless file commands"): a deterministic check, no AI call, that answers a
//! Claude Code chat's shell-command permission request with "allow once" when the command only copies, moves,
//! creates, lists or reads files inside the chat's project. Anything it doesn't fully understand goes to the person
//! exactly as before. Codex requests are never judged (its shell runs the string it sent; nothing binds an approval
//! to what runs).
//!
//! It is the first gate, not the last: a command that writes (`cp`, `mv`, `mkdir`, `touch`) or reads file contents
//! (`cat`, `head`, `tail`, `wc`, `cmp`) is turned into a single-use grant (the exact operation and paths, written by
//! coool, see [`crate::safefs`]) and the command becomes `coool --coool-safe-fs <grant id>`: coool's own file helper
//! checks everything again at run time through open folder descriptors and does the operation itself. `ls`, `stat`,
//! `echo`, `basename`, `dirname`, `pwd` and `true` read no file contents and run as the system's own programs.
//!
//! The threat model and the guarantee (a name policy: never files with protected or secret names, never outside the
//! project) are in [`crate::safefs`].
//!
//! A command passes only when ALL of these hold (otherwise `Err(why not)`):
//!
//! - It parses completely with a strict tokenizer: words of plain characters, `'…'`, `"…"` (no `$`, backtick, `\` or
//!   `!` inside) and `\x` escapes. No pipes, redirections, subshells, `$`, backticks, globs (`* ? [ ] { }`), `#`, `^`,
//!   `!`, background `&`, `||`, a word starting with `=`, `~user`, control characters (tabs and newlines included),
//!   non-ASCII characters that aren't letters or digits, more than 2000 characters or 64 words.
//! - It is ONE simple command, optionally after `cd <folder inside the project>` (joined by `&&` or `;`; the rewrite
//!   always uses `builtin cd -- <canonical folder> &&`). No chains: a later command could act on what an earlier one
//!   changed.
//! - The program is on [`SPECS`] and every option is a known short option of it, before its operands.
//! - Paths are resolved on disk now. Writes land inside the project on no name [`crate::safefs::write_bar`] refuses;
//!   copies read from the project, this chat's own Claude tool-results folder (the folder of this chat's own session
//!   record, whose `cwd` is this project) or a temp folder. Reads of contents take only existing regular files of the
//!   project, with one link and no secret name; `ls` and `stat` look at project paths only, never recursively.
//! - No word names coool's executable, its helper switch or the grants' folder.

use crate::safefs::{self, secret_name, write_bar};
use std::ffi::OsString;
use std::os::unix::fs::MetadataExt;
use std::path::{Component, Path, PathBuf};
use std::sync::OnceLock;

pub const MAX_LEN: usize = 2000;
/// A leading `cd` and one command.
const MAX_CMDS: usize = 2;
const MAX_WORDS: usize = 64;
/// Files a recursive copy or a folder move may hold for the judge to look at them all.
const WALK_CAP: usize = safefs::MAX_ENTRIES;

static EXECUTOR: OnceLock<PathBuf> = OnceLock::new();

/// coool's own executable (the file helper's program), set once at start by the app (`app/src-tauri/src/main.rs`).
/// Without it no command that writes is judged.
pub fn set_executor(p: PathBuf) {
    let _ = EXECUTOR.set(p);
}

/// The grants' folder of [`Ctx::new`]; in tests a scratch folder under /private/tmp, never the app's own.
fn grants_dir(sys: &safefs::Sys) -> PathBuf {
    if cfg!(test) {
        return test_grants();
    }
    sys.grants.clone()
}

#[cfg(test)]
pub(crate) fn test_grants() -> PathBuf {
    PathBuf::from(format!("/private/tmp/coool-test-grants-{}", std::process::id()))
}

#[cfg(not(test))]
fn test_grants() -> PathBuf {
    unreachable!()
}

/// What the judge decides against.
#[derive(Clone, Debug)]
pub struct Ctx {
    /// The chat's project folder (or worktree), canonical.
    pub root: PathBuf,
    /// The account's home folder, canonical.
    pub home: PathBuf,
    /// This chat's exact Claude tool-results folder (`~/.claude/projects/<key>/<session>/tool-results`), canonical.
    pub tool_results: Option<PathBuf>,
    /// Temp folders (canonical) a copy may read from.
    pub temps: Vec<PathBuf>,
    /// coool's executable, for the file helper; None (or inside the project): commands that write go to the person.
    pub exe: Option<PathBuf>,
    /// Where grants are written ([`safefs::issue`]).
    pub grants: PathBuf,
}

impl Ctx {
    /// The real context of a chat in `root` with Claude session `session`. Err: a folder the judge never works in
    /// (`/`, the home folder or above it, a credential folder).
    pub fn new(root: &str, session: Option<&str>) -> Result<Self, String> {
        let sys = safefs::Sys::real()?;
        let canon = Path::new(root).canonicalize().map_err(|_| "the chat's folder can't be read".to_string())?;
        let tool_results = session.and_then(|s| session_tool_results(&sys.home, root, &canon, s));
        let grants = grants_dir(&sys);
        Self::with(root, sys.home, tool_results, sys.temps, EXECUTOR.get().cloned(), grants)
    }

    pub fn with(root: &str, home: PathBuf, tool_results: Option<PathBuf>, temps: Vec<PathBuf>, exe: Option<PathBuf>, grants: PathBuf) -> Result<Self, String> {
        let root = Path::new(root).canonicalize().map_err(|_| "the chat's folder can't be read".to_string())?;
        if root.components().count() < 3 || home.starts_with(&root) {
            return Err("the chat's folder is too wide (the home folder or above)".into());
        }
        if safefs::credential(&home, &root) {
            return Err("the chat's folder is a credential folder".into());
        }
        // The same by identity (another spelling of the home folder is the home folder), and never coool's grants.
        let sys = safefs::Sys { home: home.clone(), temps: temps.clone(), grants: grants.clone() };
        if let Some(why) = safefs::root_refusal(&safefs::ids_up(&root), &sys) {
            return Err(why);
        }
        // An executable the chat could replace is no helper (inside the project, under any spelling).
        let root_id = safefs::id_of(&root);
        let exe = exe.filter(|e| e.is_absolute() && !e.starts_with(&root) && !e.parent().is_some_and(|p| root_id.is_some_and(|r| safefs::ids_up(p).contains(&r))));
        Ok(Ctx { root, home, tool_results, temps, exe, grants })
    }

    fn area(&self, p: &Path) -> Area {
        if let Ok(rel) = p.strip_prefix(&self.root) {
            return Area::Project(rel.to_path_buf());
        }
        if let Some(t) = &self.tool_results
            && p.starts_with(t)
            && p != t
        {
            return Area::ToolResults;
        }
        if p.starts_with(&self.home) {
            return Area::Outside;
        }
        if self.temps.iter().any(|t| p.starts_with(t) && p != t) {
            return Area::Temp;
        }
        Area::Outside
    }

    /// The `--from` folder of a copy's source outside the project.
    fn from_dir(&self, p: &Path) -> Option<PathBuf> {
        match self.area(p) {
            Area::ToolResults => self.tool_results.clone(),
            Area::Temp => self.temps.iter().find(|t| p.starts_with(t)).cloned(),
            _ => None,
        }
    }
}

/// The tool-results folder of this chat's own Claude session record: the one project folder of `~/.claude/projects`
/// that holds `<session>.jsonl` (two: none), whose recorded `cwd` is the chat's folder; that folder's
/// `<session>/tool-results`, canonical as it is. Never a key derived from the path.
pub fn session_tool_results(home: &Path, root_raw: &str, root: &Path, session: &str) -> Option<PathBuf> {
    if !safefs::session_ok(session) {
        return None;
    }
    let file = format!("{session}.jsonl");
    let mut found = None;
    for e in std::fs::read_dir(home.join(".claude/projects")).ok()?.filter_map(Result::ok) {
        let t = e.path().join(&file);
        if std::fs::symlink_metadata(&t).is_ok_and(|m| m.is_file()) {
            if found.is_some() {
                return None;
            }
            found = Some(e.path());
        }
    }
    let bucket = found?;
    let cwd = record_cwd(&bucket.join(&file))?;
    let c = Path::new(&cwd);
    if c != Path::new(root_raw) && c.canonicalize().ok().as_deref() != Some(root) {
        return None;
    }
    let tr = bucket.join(session).join("tool-results");
    (tr.canonicalize().ok().as_deref() == Some(tr.as_path())).then_some(tr)
}

/// The first `cwd` a Claude transcript records.
fn record_cwd(p: &Path) -> Option<String> {
    let f = std::fs::File::open(p).ok()?;
    let r = std::io::BufReader::new(std::io::Read::take(f, 1 << 20));
    for line in std::io::BufRead::lines(r).take(200) {
        let v: serde_json::Value = serde_json::from_str(&line.ok()?).unwrap_or_default();
        if let Some(c) = v["cwd"].as_str() {
            return Some(c.to_string());
        }
    }
    None
}

#[derive(Clone, Debug, PartialEq)]
enum Area {
    Project(PathBuf),
    ToolResults,
    Temp,
    Outside,
}

/// What runs in place of the agent's command.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Plan {
    /// The system's program, re-quoted (`ls`, `stat`, `echo`, ...).
    Shell(String),
    /// coool's file helper, with this grant.
    Helper(safefs::Grant),
}

/// An allowed command.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Verdict {
    /// One plain line: "copies a file from this chat's tool results to renders/x.png".
    pub reason: String,
    /// `builtin cd -- <folder> && ` when the command had a leading `cd`.
    pub prefix: String,
    pub plan: Plan,
}

impl Verdict {
    /// The command to run instead; for the helper, the grant is written now and the command names only its id.
    pub fn command(&self, ctx: &Ctx) -> Result<String, String> {
        match &self.plan {
            Plan::Shell(s) => Ok(format!("{}{s}", self.prefix)),
            Plan::Helper(g) => {
                let exe = ctx.exe.as_ref().ok_or("coool's file helper isn't available here")?;
                let id = safefs::issue(&ctx.grants, g)?;
                Ok(format!("{}{} {} {id}", self.prefix, quote(&exe.to_string_lossy()), safefs::FLAG))
            }
        }
    }
}

// ---------------------------------------------------------------- tokenizer

#[derive(Clone, Debug, PartialEq)]
struct Word {
    text: String,
    /// Starts with an unquoted `~` (alone or before `/`): the home folder.
    tilde: bool,
}

type Cmd = (Vec<Word>, bool);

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
            ';' | '&' => {
                if c == '&' && chars.get(i + 1) != Some(&'&') {
                    return Err("a background `&`".into());
                }
                end_word(&mut words, &mut cur, &mut started, &mut tilde);
                if words.is_empty() {
                    return Err("an empty command".into());
                }
                cmds.push((std::mem::take(&mut words), true));
                if c == '&' {
                    i += 1;
                }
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
    cmds.push((words, false));
    if cmds.len() > MAX_CMDS {
        return Err("a chain of commands (one command at a time, after an optional `cd`)".into());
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
    /// cp (the file helper)
    Copy,
    /// mv (the file helper)
    Move,
    /// mkdir, touch (the file helper)
    Write,
    /// Looks at project paths without reading files (ls, stat); the current folder when none is named.
    Look,
    /// Reads project files and shows them or a summary (cat, head, tail, wc, file).
    Print,
    /// Exactly two project files (diff, cmp).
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

/// The programs the judge knows, with every option it lets through. No `du`, no `ls -R`, no `stat -f`: nothing
/// recursive and nothing that formats. Content reads only where coool's helper does them itself (no `diff`, no
/// `file`).
const SPECS: &[Spec] = &[
    Spec { name: "cp", flags: "Rpnvf", valued: "", numeric: false, ops: Ops::Copy, min: 2, max: 32 },
    Spec { name: "mv", flags: "fnv", valued: "", numeric: false, ops: Ops::Move, min: 2, max: 32 },
    Spec { name: "mkdir", flags: "pv", valued: "", numeric: false, ops: Ops::Write, min: 1, max: 32 },
    Spec { name: "touch", flags: "cam", valued: "", numeric: false, ops: Ops::Write, min: 1, max: 32 },
    Spec { name: "ls", flags: "1aAlhrtSdFGi", valued: "", numeric: false, ops: Ops::Look, min: 0, max: 32 },
    Spec { name: "stat", flags: "lsx", valued: "", numeric: false, ops: Ops::Look, min: 1, max: 32 },
    Spec { name: "cat", flags: "n", valued: "", numeric: false, ops: Ops::Print, min: 1, max: 16 },
    Spec { name: "head", flags: "", valued: "nc", numeric: true, ops: Ops::Print, min: 1, max: 16 },
    Spec { name: "tail", flags: "", valued: "nc", numeric: true, ops: Ops::Print, min: 1, max: 16 },
    Spec { name: "wc", flags: "lwc", valued: "", numeric: false, ops: Ops::Print, min: 1, max: 32 },
    Spec { name: "cmp", flags: "s", valued: "", numeric: false, ops: Ops::Compare, min: 2, max: 2 },
    Spec { name: "basename", flags: "", valued: "", numeric: false, ops: Ops::Text, min: 1, max: 2 },
    Spec { name: "dirname", flags: "", valued: "", numeric: false, ops: Ops::Text, min: 1, max: 8 },
    Spec { name: "pwd", flags: "LP", valued: "", numeric: false, ops: Ops::None, min: 0, max: 0 },
    Spec { name: "echo", flags: "n", valued: "", numeric: false, ops: Ops::Text, min: 0, max: 32 },
    Spec { name: "true", flags: "", valued: "", numeric: false, ops: Ops::None, min: 0, max: 0 },
];

/// Shell builtins the rewrite calls with `builtin` (never a function of the same name).
const BUILTINS: &[&str] = &["cd", "pwd", "true"];

/// The system copy of a program (`/bin/cat`, `/usr/bin/head`); None when neither exists.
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
    /// head/tail: the value of `-n`/`-c` (or `-N`).
    count: Option<String>,
    operands: Vec<&'a Word>,
}

fn parse_args<'a>(spec: &'static Spec, args: &'a [Word]) -> Result<Parsed<'a>, String> {
    let mut flags = String::new();
    let mut count = None;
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
                // `-5` as `-n 5`, bounded as `-n` is.
                check_value(spec.name, 'n', body)?;
                count = Some(body.to_string());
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
                        count = Some(value.to_string());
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
    if flags.contains('n') && flags.contains('c') {
        return Err(format!("{} with both -n and -c", spec.name));
    }
    Ok(Parsed { spec, flags, count, operands })
}

fn check_value(prog: &str, flag: char, v: &str) -> Result<(), String> {
    let digits = |s: &str| !s.is_empty() && s.len() <= 9 && s.chars().all(|c| c.is_ascii_digit());
    let ok = match (prog, flag) {
        ("head", _) => digits(v),
        ("tail", _) => digits(v.strip_prefix('+').unwrap_or(v)),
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
    /// is followed too; else the link itself (mv's source).
    fn resolve(&self, w: &Word, cwd: Option<&Path>, follow: bool) -> Result<Res, String> {
        let t = w.text.as_str();
        if t.is_empty() {
            return Err("an empty path".into());
        }
        let abs = if w.tilde {
            match t.strip_prefix("~/") {
                // `~//x` is the home folder's `x`, as the shell spells it (never the absolute `/x`).
                Some(rest) => self.home.join(rest.trim_start_matches('/')),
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

    /// Why `p` may not be written: outside the project, a name [`write_bar`] refuses, a hard-linked file.
    fn write_bar(&self, p: &Path) -> Option<String> {
        let Area::Project(rel) = self.area(p) else { return Some(format!("{} is outside the project", self.show(p))) };
        if let Some(why) = write_bar(&rel) {
            return Some(why);
        }
        if let Ok(m) = std::fs::symlink_metadata(p)
            && m.is_file()
            && m.nlink() > 1
        {
            return Some(format!("{} is hard-linked elsewhere", self.show(p)));
        }
        None
    }

    /// A project path a read-only command may name: it exists, inside the project, no secret name on the way;
    /// `file`: a regular file with one link (a hard link could be another name for a secret).
    fn read_ok(&self, w: &Word, cwd: Option<&Path>, file: bool) -> Result<PathBuf, String> {
        let r = self.resolve(w, cwd, true)?;
        let Area::Project(rel) = self.area(&r.path) else { return Err(format!("{} is outside the project", self.show(&r.path))) };
        if !r.exists {
            return Err(format!("{} doesn't exist", w.text));
        }
        if let Some(c) = rel.components().find(|c| secret_name(c.as_os_str())) {
            return Err(format!("{} may hold secrets", c.as_os_str().to_string_lossy()));
        }
        if file {
            let m = std::fs::symlink_metadata(&r.path).map_err(|_| format!("{} can't be read", w.text))?;
            if !m.is_file() {
                return Err(format!("{} isn't a regular file", w.text));
            }
            if m.nlink() > 1 {
                return Err(format!("{} is hard-linked elsewhere", w.text));
            }
        }
        Ok(r.path)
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

/// The checks every entry a folder copy or move carries passes: no link, no special file, no hard-linked file, no
/// secret name, and its landing path (and a move's current path) through [`write_bar`].
fn entry_bar(rel: &Path, m: &std::fs::Metadata, to: &Path, from: Option<&Path>) -> Result<(), String> {
    let ft = m.file_type();
    if ft.is_symlink() {
        return Err(format!("it holds a symlink ({})", rel.display()));
    }
    if !ft.is_file() && !ft.is_dir() {
        return Err(format!("it holds a special file ({})", rel.display()));
    }
    if ft.is_file() && m.nlink() > 1 {
        return Err(format!("it holds a hard-linked file ({})", rel.display()));
    }
    if ft.is_file() && m.mode() & 0o111 != 0 {
        return Err(format!("it holds an executable file ({})", rel.display()));
    }
    if rel.file_name().is_some_and(secret_name) {
        return Err(format!("it holds {} (may hold secrets)", rel.display()));
    }
    if let Some(why) = write_bar(&to.join(rel)).or_else(|| from.and_then(|f| write_bar(&f.join(rel)))) {
        return Err(why);
    }
    Ok(())
}

// ---------------------------------------------------------------- the judge

/// Judges `cmd`, a Claude Code Bash command (its shell keeps the folder of an earlier `cd`, so relative paths need a
/// leading `cd`).
pub fn judge(cmd: &str, ctx: &Ctx) -> Result<Verdict, String> {
    let cmds = tokenize(cmd)?;
    // Never a command that names coool, its helper or the grants (a grant is coool's to write and to name).
    let exe = ctx.exe.as_ref().map(|e| e.to_string_lossy().into_owned());
    let grants = ctx.grants.to_string_lossy().into_owned();
    for w in cmds.iter().flat_map(|c| c.0.iter()) {
        let t = w.text.as_str();
        if t.contains(safefs::FLAG) || t.contains("safe-fs-grants") || exe.as_deref().is_some_and(|e| t.contains(e)) || (!grants.is_empty() && t.contains(&grants)) {
            return Err("it names coool's own file helper".into());
        }
    }
    let (cd, main): (Option<&Vec<Word>>, &Vec<Word>) = match cmds.as_slice() {
        [one] => (None, &one.0),
        [first, second] if first.0[0].text == "cd" && !first.0[0].tilde => (Some(&first.0), &second.0),
        _ => return Err("two commands (only a leading `cd` may come before one)".into()),
    };
    let mut prefix = String::new();
    let mut cwd: Option<PathBuf> = None;
    let cd_to = |words: &Vec<Word>| -> Result<PathBuf, String> {
        let [_, dir] = words.as_slice() else { return Err("`cd` takes one folder here".into()) };
        if dir.text.starts_with('-') {
            return Err("`cd` with an option".into());
        }
        let r = ctx.resolve(dir, None, true)?;
        if !r.exists || !r.path.is_dir() {
            return Err(format!("`cd` to {}, which isn't a folder", dir.text));
        }
        if !matches!(ctx.area(&r.path), Area::Project(_)) {
            return Err(format!("`cd` to {}, outside the project", ctx.show(&r.path)));
        }
        Ok(r.path)
    };
    if let Some(words) = cd {
        let p = cd_to(words)?;
        prefix = format!("builtin cd -- {} && ", quote(&p.to_string_lossy()));
        cwd = Some(p);
    }
    let prog = &main[0];
    if prog.tilde || prog.text.contains('=') {
        return Err("an environment assignment or unusual program".into());
    }
    if prog.text == "cd" {
        if cd.is_some() {
            return Err("two `cd`s".into());
        }
        let p = cd_to(main)?;
        return Ok(Verdict { reason: "changes folder".into(), prefix: String::new(), plan: Plan::Shell(format!("builtin cd -- {}", quote(&p.to_string_lossy()))) });
    }
    let spec = spec_of(&prog.text).ok_or_else(|| format!("`{}` isn't a file command coool knows", prog.text))?;
    let p = parse_args(spec, &main[1..])?;
    let (mut reason, plan) = check(&p, ctx, cwd.as_deref(), &main[1..])?;
    if reason.chars().count() > 160 {
        reason = format!("{}…", reason.chars().take(159).collect::<String>());
    }
    Ok(Verdict { reason, prefix, plan })
}

/// A word for the shell: as it is when plain, else in single quotes.
fn quote(s: &str) -> String {
    let plain = !s.is_empty() && !s.starts_with(['~', '=']) && s.chars().all(|c| c.is_ascii_alphanumeric() || "_./:@%+,-".contains(c));
    if plain { s.to_string() } else { format!("'{}'", s.replace('\'', "'\\''")) }
}

/// The system program (or builtin) with every word re-quoted and `~` spelled out.
fn system_line(ctx: &Ctx, name: &str, args: &[Word]) -> Result<String, String> {
    let mut line = if BUILTINS.contains(&name) { format!("builtin {name}") } else { system_path(name).ok_or_else(|| format!("no system {name}"))? };
    for w in args {
        line.push(' ');
        let t = if w.tilde { format!("{}{}", ctx.home.display(), &w.text[1..]) } else { w.text.clone() };
        line.push_str(&quote(&t));
    }
    Ok(line)
}

/// The file helper's grant for `op` (refused when the helper isn't available: the person decides).
/// `into`: cp/mv, whether the destination was an existing folder now (the helper refuses if that changed).
fn helper(ctx: &Ctx, op: safefs::Op, from: Vec<PathBuf>, flags: &str, count: Option<String>, into: Option<bool>, paths: Vec<String>) -> Result<Plan, String> {
    if ctx.exe.is_none() {
        return Err("coool's file helper isn't available here".into());
    }
    let mut g = safefs::Grant::new(op, flags, count, &ctx.root, from, paths);
    g.into = into;
    Ok(Plan::Helper(g))
}

/// `ls`/`stat` with their options one by one and the resolved paths.
fn look_line(name: &str, flags: &str, paths: &[String]) -> Result<String, String> {
    let mut line = system_path(name).ok_or_else(|| format!("no system {name}"))?;
    let mut seen = String::new();
    for c in flags.chars() {
        if !seen.contains(c) {
            seen.push(c);
            line.push_str(&format!(" -{c}"));
        }
    }
    line.push_str(" --");
    for p in paths {
        line.push(' ');
        line.push_str(&quote(p));
    }
    Ok(line)
}

/// A resolved path for the helper (absolute, canonical up to the last component), keeping a trailing `/`.
fn helper_path(p: &Path, w: &Word) -> String {
    let s = p.to_string_lossy().into_owned();
    if w.text.ends_with('/') && !s.ends_with('/') { format!("{s}/") } else { s }
}

/// The checks of one command: Ok((its reason line, what runs)).
fn check(p: &Parsed, ctx: &Ctx, cwd: Option<&Path>, args: &[Word]) -> Result<(String, Plan), String> {
    let name = p.spec.name;
    let op = |n: &str| safefs::Op::parse(n).ok_or_else(|| format!("no helper operation {n}"));
    match p.spec.ops {
        Ops::None | Ops::Text => Ok((if name == "true" { "does nothing".into() } else { "prints text".into() }, Plan::Shell(system_line(ctx, name, args)?))),
        Ops::Look | Ops::Print | Ops::Compare => {
            let file = !matches!(p.spec.ops, Ops::Look);
            let here = Word { text: ".".into(), tilde: false };
            let ops: Vec<&Word> = if p.operands.is_empty() { vec![&here] } else { p.operands.clone() };
            let mut shown = Vec::new();
            let mut paths = Vec::new();
            for w in ops {
                let r = ctx.read_ok(w, cwd, file)?;
                shown.push(ctx.show(&r));
                paths.push(r.to_string_lossy().into_owned());
            }
            let verb = match p.spec.ops {
                Ops::Look => "looks at",
                Ops::Print => "reads",
                _ => "compares",
            };
            // Contents are read by the helper itself, through the project's open folder; `ls`/`stat` read none.
            // `ls`/`stat` get the very paths checked here, resolved and absolute, never the agent's words.
            let plan = if file { helper(ctx, op(name)?, Vec::new(), &p.flags, p.count.clone(), None, paths)? } else { Plan::Shell(look_line(name, &p.flags, &paths)?) };
            Ok((format!("{verb} {}", list(&shown, " and ")), plan))
        }
        Ops::Write => {
            let mut shown = Vec::new();
            let mut paths = Vec::new();
            for w in &p.operands {
                let r = ctx.resolve(w, cwd, true)?;
                if let Some(why) = ctx.write_bar(&r.path) {
                    return Err(why);
                }
                shown.push(ctx.show(&r.path));
                paths.push(helper_path(&r.path, w));
            }
            let reason = if name == "mkdir" { format!("makes the folder{} {}", if shown.len() > 1 { "s" } else { "" }, list(&shown, ", ")) } else { format!("creates or touches {}", list(&shown, ", ")) };
            Ok((reason, helper(ctx, op(name)?, Vec::new(), &p.flags, None, None, paths)?))
        }
        Ops::Copy => check_copy(p, ctx, cwd),
        Ops::Move => check_move(p, ctx, cwd),
    }
}

fn list(xs: &[String], sep: &str) -> String {
    if xs.len() > 3 { format!("{} and {} more", xs[..2].join(", "), xs.len() - 2) } else { xs.join(sep) }
}

/// The name a source keeps when it lands in a folder.
fn landing_name(w: &Word, p: &Path) -> Result<OsString, String> {
    if w.text.ends_with('/') {
        return Err("a source ending in `/` (its contents would be copied)".into());
    }
    p.file_name().map(|n| n.to_os_string()).ok_or_else(|| format!("{} has no name to land under", w.text))
}

/// The last operand: (resolved, lands into it as a folder).
fn destination(p: &Parsed, ctx: &Ctx, cwd: Option<&Path>, srcs: usize) -> Result<(Res, PathBuf), String> {
    let w = p.operands[p.operands.len() - 1];
    let d = ctx.resolve(w, cwd, true)?;
    let Area::Project(rel) = ctx.area(&d.path) else { return Err(format!("{} is outside the project", ctx.show(&d.path))) };
    let into_dir = d.exists && d.path.is_dir();
    if !into_dir && (srcs > 1 || w.text.ends_with('/')) {
        return Err(format!("{} isn't a folder", w.text));
    }
    if !into_dir && !d.path.parent().is_some_and(Path::is_dir) {
        return Err(format!("{} is in a folder that doesn't exist", w.text));
    }
    Ok((Res { path: d.path, exists: into_dir }, rel))
}

fn check_copy(p: &Parsed, ctx: &Ctx, cwd: Option<&Path>) -> Result<(String, Plan), String> {
    let recursive = p.flags.contains('R');
    let (srcs, dest) = p.operands.split_at(p.operands.len() - 1);
    let (d, _) = destination(p, ctx, cwd, srcs.len())?;
    let into_dir = d.exists;
    let mut origins: Vec<&'static str> = Vec::new();
    let mut from: Vec<PathBuf> = Vec::new();
    let mut paths = Vec::new();
    let mut folders = 0;
    for s in srcs {
        let link = ctx.resolve(s, cwd, false)?;
        if !link.exists {
            return Err(format!("{} doesn't exist", s.text));
        }
        let r = ctx.resolve(s, cwd, true)?;
        let base: PathBuf = match ctx.area(&r.path) {
            Area::Project(_) => ctx.root.clone(),
            Area::ToolResults | Area::Temp => {
                let f = ctx.from_dir(&r.path).expect("an area with a folder");
                if !from.contains(&f) {
                    from.push(f.clone());
                }
                f
            }
            Area::Outside => return Err(format!("{} is outside the project", ctx.show(&r.path))),
        };
        if let Some(c) = r.path.strip_prefix(&base).ok().and_then(|rel| rel.components().find(|c| secret_name(c.as_os_str()))) {
            return Err(format!("{} may hold secrets", c.as_os_str().to_string_lossy()));
        }
        let m = std::fs::symlink_metadata(&r.path).map_err(|_| format!("{} can't be read", s.text))?;
        if m.is_dir() && !recursive {
            return Err(format!("{} is a folder (cp without -R)", s.text));
        }
        if m.is_file() && m.nlink() > 1 {
            return Err(format!("{} is hard-linked elsewhere", s.text));
        }
        // A copy keeps the execute bits: a new program in the project is the person's call.
        if m.is_file() && m.mode() & 0o111 != 0 {
            return Err(format!("{} is executable (a copy would be a new program)", s.text));
        }
        if !m.is_dir() && !m.is_file() {
            return Err(format!("{} is a special file", s.text));
        }
        let target = if into_dir { d.path.join(landing_name(s, &r.path)?) } else { d.path.clone() };
        if let Some(why) = ctx.write_bar(&target) {
            return Err(why);
        }
        if m.is_dir() {
            folders += 1;
            if target.starts_with(&r.path) {
                return Err("a folder copied into itself".into());
            }
            let Area::Project(trel) = ctx.area(&target) else { return Err("outside the project".into()) };
            walk(&r.path, |rel, m| entry_bar(rel, m, &trel, None).map_err(|e| format!("{}: {e}", s.text)))?;
            if target.is_dir() {
                // Merging into a folder that exists: its symlinks and hard links would be in the way.
                walk(&target, |rel, m| {
                    if m.file_type().is_symlink() || (m.is_file() && m.nlink() > 1) {
                        return Err(format!("{} holds a link ({})", ctx.show(&target), rel.display()));
                    }
                    Ok(())
                })?;
            }
        }
        origins.push(ctx.origin(&r.path));
        paths.push(r.path.to_string_lossy().into_owned());
    }
    paths.push(helper_path(&d.path, dest[0]));
    origins.dedup();
    let what = if folders > 0 { if srcs.len() == 1 { "a folder".to_string() } else { format!("{} items", srcs.len()) } } else if srcs.len() == 1 { "a file".to_string() } else { format!("{} files", srcs.len()) };
    let src_from = if origins.len() == 1 { origins[0] } else { "several places" };
    let to = if into_dir { format!("into {}", dir_show(ctx, &d.path)) } else { format!("to {}", ctx.show(&d.path)) };
    Ok((format!("copies {what} from {src_from} {to}"), helper(ctx, safefs::Op::Cp, from, &p.flags, None, Some(into_dir), paths)?))
}

fn dir_show(ctx: &Ctx, p: &Path) -> String {
    let s = ctx.show(p);
    if s == "the project folder" { s } else { format!("{s}/") }
}

fn check_move(p: &Parsed, ctx: &Ctx, cwd: Option<&Path>) -> Result<(String, Plan), String> {
    let (srcs, dest) = p.operands.split_at(p.operands.len() - 1);
    let (d, _) = destination(p, ctx, cwd, srcs.len())?;
    let into_dir = d.exists;
    let mut shown = Vec::new();
    let mut paths = Vec::new();
    for s in srcs {
        let r = ctx.resolve(s, cwd, false)?;
        if !r.exists {
            return Err(format!("{} doesn't exist", s.text));
        }
        if let Some(why) = ctx.write_bar(&r.path) {
            return Err(why);
        }
        let m = std::fs::symlink_metadata(&r.path).map_err(|_| format!("{} can't be read", s.text))?;
        if m.file_type().is_symlink() {
            return Err(format!("{} is a symlink", s.text));
        }
        if m.is_file() && m.mode() & 0o111 != 0 {
            return Err(format!("{} is executable (moving it would make a new program there)", s.text));
        }
        let target = if into_dir { d.path.join(landing_name(s, &r.path)?) } else { d.path.clone() };
        if let Some(why) = ctx.write_bar(&target) {
            return Err(why);
        }
        if m.is_dir() {
            if target.starts_with(&r.path) {
                return Err("a folder moved into itself".into());
            }
            let (Area::Project(trel), Area::Project(srel)) = (ctx.area(&target), ctx.area(&r.path)) else { return Err("outside the project".into()) };
            walk(&r.path, |rel, m| entry_bar(rel, m, &trel, Some(&srel)).map_err(|e| format!("{} can't move: {e}", s.text)))?;
        }
        shown.push(format!("{} to {}", ctx.show(&r.path), if into_dir { dir_show(ctx, &d.path) } else { ctx.show(&target) }));
        paths.push(r.path.to_string_lossy().into_owned());
    }
    paths.push(helper_path(&d.path, dest[0]));
    Ok((format!("moves {}", list(&shown, ", ")), helper(ctx, safefs::Op::Mv, Vec::new(), &p.flags, None, Some(into_dir), paths)?))
}

#[cfg(test)]
mod tests;
