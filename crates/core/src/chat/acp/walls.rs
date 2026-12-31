//! What an OpenCode chat's walls (the ACP wall and the command wall, app/src-tauri/src/lanewall.rs) and coool's
//! policy ([`super::policy`]) share, decided once here (APP_SPEC "Ladder 3.8"):
//!
//! - [`secret`]: the chat's secrets (OpenCode's server password, the `run` server's token, output nonces) come from
//!   the OS's random source (`getentropy`), never a fallback; when it fails, the chat doesn't start.
//! - [`chat_ports`], [`claim_port`], [`bind_port`]: every TCP port coool serves a chat on (each OpenCode server, each
//!   `run` server), in this process and the chat host alike, comes from one fixed set of 64; every command wall denies
//!   the whole set, whichever chat runs it and whenever another chat opens. No free one: the chat doesn't start.
//! - [`secret_file`]: the file names a wall never lets a command or OpenCode read inside the project, at any depth.
//! - [`hooks_dir`]: git's hooks folder when `core.hooksPath` puts it inside the project (protected like `.git`).
//! - [`protected_paths`], [`guarded_folders`]: the protected paths already in a project and the folders above them,
//!   which a wall won't let be renamed, removed or cloned (a folder moved out, changed and moved back would bring its
//!   protected files with it).
//! - [`exe_check`]: a build chat needs coool's own program outside every folder its walls can write.

use std::path::{Path, PathBuf};
use std::collections::HashMap;
use std::sync::Mutex;

/// `n` random bytes from the OS (`getentropy`, 256 bytes at most per call), as lowercase hex.
pub fn secret() -> std::io::Result<String> {
    secret_with(32, |b| {
        // SAFETY: getentropy writes exactly `b.len()` (at most 256) bytes into `b`.
        if unsafe { libc::getentropy(b.as_mut_ptr() as *mut libc::c_void, b.len()) } == 0 { Ok(()) } else { Err(std::io::Error::last_os_error()) }
    })
}

fn secret_with(n: usize, fill: impl FnOnce(&mut [u8]) -> std::io::Result<()>) -> std::io::Result<String> {
    let mut b = vec![0u8; n];
    fill(&mut b)?;
    Ok(b.iter().map(|x| format!("{x:02x}")).collect())
}

/// The first of coool's chat ports: every chat endpoint (each OpenCode server, each `run` server), in the app and in
/// the chat host alike, is one of the [`CHAT_PORT_COUNT`] ports from here ([`chat_ports`]), and every command wall
/// denies all of them, so a command can't reach a chat opened after it started or in the other process.
pub const CHAT_PORT_FIRST: u16 = 61740;
/// How many chat ports there are (61740 to 61803).
pub const CHAT_PORT_COUNT: u16 = 64;
/// What a chat says when every chat port is taken.
pub const NO_CHAT_PORT: &str = "starting while no chat port is free (coool's chat ports, 61740 to 61803, are all in use: close another OpenCode chat)";

/// coool's chat ports ([`CHAT_PORT_FIRST`]).
pub fn chat_ports() -> std::ops::RangeInclusive<u16> {
    CHAT_PORT_FIRST..=CHAT_PORT_FIRST + (CHAT_PORT_COUNT - 1)
}

static PORTS: Mutex<Vec<u16>> = Mutex::new(Vec::new());
static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

/// A chat port this process serves (or is about to serve) a chat on, listed in [`owned_ports`] and never handed out
/// again while this lives.
#[derive(Debug)]
pub struct PortClaim(u16);

impl PortClaim {
    pub fn port(&self) -> u16 {
        self.0
    }
}

/// A free chat port for a server another program binds (OpenCode's): one not claimed in this process that 127.0.0.1
/// can bind now. None when every one is taken ([`NO_CHAT_PORT`]).
pub fn claim_port() -> Option<PortClaim> {
    claim_in(&chat_ports().collect::<Vec<_>>()).map(|(_, c)| c)
}

/// A chat port bound on 127.0.0.1 for a server of this process (a `run` server), claimed as [`claim_port`]'s.
pub fn bind_port() -> std::io::Result<(std::net::TcpListener, PortClaim)> {
    claim_in(&chat_ports().collect::<Vec<_>>()).ok_or_else(|| std::io::Error::new(std::io::ErrorKind::AddrInUse, NO_CHAT_PORT))
}

/// The first of `set` (starting at a different place each time and in each process, so the app and the chat host
/// rarely try the same one at once) not claimed here that binds on 127.0.0.1, bound and claimed.
fn claim_in(set: &[u16]) -> Option<(std::net::TcpListener, PortClaim)> {
    if set.is_empty() {
        return None;
    }
    let mut v = PORTS.lock().unwrap_or_else(|e| e.into_inner());
    let start = (std::process::id() as usize).wrapping_add(NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed));
    for i in 0..set.len() {
        let p = set[(start + i) % set.len()];
        if v.contains(&p) {
            continue;
        }
        if let Ok(l) = std::net::TcpListener::bind(("127.0.0.1", p)) {
            v.push(p);
            return Some((l, PortClaim(p)));
        }
    }
    None
}

impl Drop for PortClaim {
    fn drop(&mut self) {
        let mut v = PORTS.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(i) = v.iter().position(|p| *p == self.0) {
            v.swap_remove(i);
        }
    }
}

/// Every port coool serves a chat on now, in this process (sorted, once each).
pub fn owned_ports() -> Vec<u16> {
    let mut v = PORTS.lock().unwrap_or_else(|e| e.into_inner()).clone();
    v.sort_unstable();
    v.dedup();
    v
}

/// Secret-looking names a wall never lets be read in a project (exact, any letter case).
pub const SECRET_FILES: &[&str] = &[
    ".env",
    "auth.json",
    "credentials",
    "credentials.json",
    "credentials.toml",
    "credentials.yml",
    "credentials.yaml",
    ".git-credentials",
    ".netrc",
    ".pgpass",
    ".pypirc",
    ".htpasswd",
    "secrets.json",
    "secrets.yml",
    "secrets.yaml",
    "secrets.toml",
    "id_rsa",
    "id_dsa",
    "id_ecdsa",
    "id_ed25519",
    "id_ecdsa_sk",
    "id_ed25519_sk",
];
/// Endings of key and keystore files (and `x.env`).
pub const SECRET_SUFFIXES: &[&str] = &[".env", ".pem", ".key", ".p12", ".pfx", ".jks", ".keystore", ".kdbx", ".ovpn"];
/// Any name starting with `.env` is a secret but these.
pub const ENV_EXAMPLES: &[&str] = &[".env.example", ".env.sample", ".env.template"];

/// The one public certificate bundle readable though secret-named (`*.pem`): `cacert.pem` in a folder named `certifi`
/// (Python's `certifi` package, which pip and requests read for HTTPS), at any depth. Nothing else: a name or folder
/// says nothing about a file's contents. Only reading is exempt: it still can't be renamed, linked or cloned.
pub const PUBLIC_CERT_FILE: &str = "cacert.pem";
/// The folder [`PUBLIC_CERT_FILE`] must be directly in.
pub const PUBLIC_CERT_DIR: &str = "certifi";

/// Whether `rel` (a path in a project, relative to it) is the public certificate bundle ([`PUBLIC_CERT_FILE`] directly
/// in a [`PUBLIC_CERT_DIR`] folder): readable though secret-named. The walls' read rule is built from the same names
/// ([`public_cert_regexes`]).
pub fn public_cert(rel: &Path) -> bool {
    let name = rel.file_name().map(|n| fold(&n.to_string_lossy()));
    let dir = rel.parent().and_then(Path::file_name).map(|n| fold(&n.to_string_lossy()));
    name.as_deref() == Some(PUBLIC_CERT_FILE) && dir.as_deref() == Some(PUBLIC_CERT_DIR)
}

/// [`public_cert`] as SBPL regexes over a path below a folder `levels` deep (`levels` the regex of its components,
/// e.g. `/Users/me/code/app` as `/[^/]+/[^/]+/[^/]+/[^/]+`): each one short (`sandbox-exec` reads no long string).
pub fn public_cert_regexes(levels: &str) -> Vec<String> {
    vec![format!("^{levels}(/[^/]+)*/{}/{}$", name_regex(PUBLIC_CERT_DIR), name_regex(PUBLIC_CERT_FILE))]
}

/// The one folding spec for protected and secret names: the letters outside ASCII that the Mac's file system
/// (case-insensitive APFS, full Unicode case folding; checked on this volume by `apfs_folds_onto_ascii_only_these`)
/// takes for ASCII letters. [`fold`] (the Rust matcher) and [`name_regex`] (the walls' SBPL regexes) both read it, so
/// a name the policy calls `secrets.json` is one the walls refuse, however it is spelled.
pub const FOLDS: &[(char, &str)] = &[
    ('\u{17F}', "s"),   // LATIN SMALL LETTER LONG S
    ('\u{212A}', "k"),  // KELVIN SIGN
    ('\u{DF}', "ss"),   // LATIN SMALL LETTER SHARP S
    ('\u{1E9E}', "ss"), // LATIN CAPITAL LETTER SHARP S
    ('\u{FB00}', "ff"),
    ('\u{FB01}', "fi"),
    ('\u{FB02}', "fl"),
    ('\u{FB03}', "ffi"),
    ('\u{FB04}', "ffl"),
    ('\u{FB05}', "st"),
    ('\u{FB06}', "st"),
];

/// A name as the Mac's file system compares it (case-insensitive APFS): lowercased, each letter of [`FOLDS`] the ASCII
/// letters it folds to, so `.ENV`, `Claude.md` or `ſecrets.json` is the name it opens.
pub fn fold(s: &str) -> String {
    let mut o = String::with_capacity(s.len());
    for c in s.chars() {
        match FOLDS.iter().find(|(x, _)| *x == c) {
            Some((_, t)) => o.push_str(t),
            None => o.extend(c.to_lowercase()),
        }
    }
    o
}

/// One character of an (ASCII) name as an SBPL regex: a letter in either case and every letter of [`FOLDS`] that
/// folds to it alone, a dot literal.
fn name_atom(c: char) -> String {
    if c.is_ascii_alphabetic() {
        let (l, u) = (c.to_ascii_lowercase(), c.to_ascii_uppercase());
        let extra: Vec<String> = FOLDS.iter().filter(|(_, t)| t.len() == 1 && t.starts_with(l)).map(|(x, _)| x.to_string()).collect();
        if extra.is_empty() { format!("[{l}{u}]") } else { format!("([{l}{u}]|{})", extra.join("|")) }
    } else if c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '/') {
        c.to_string()
    } else {
        format!("[{c}]")
    }
}

/// The letters of [`FOLDS`] that stand for more than one letter and the length of what they stand for, where `s`
/// begins with it.
fn ligatures_at(s: &[char]) -> Vec<(char, usize)> {
    FOLDS.iter().filter(|(_, t)| t.len() > 1 && s.len() >= t.len() && s.iter().take(t.len()).copied().eq(t.chars())).map(|(c, t)| (*c, t.len())).collect()
}

/// Every way to spell `s` with letters and ligatures, as regexes.
fn spellings(s: &[char]) -> Vec<String> {
    let Some(first) = s.first() else { return vec![String::new()] };
    let mut v: Vec<String> = spellings(&s[1..]).into_iter().map(|r| format!("{}{r}", name_atom(*first))).collect();
    for (c, n) in ligatures_at(s) {
        v.extend(spellings(&s[n..]).into_iter().map(|r| format!("{c}{r}")));
    }
    v
}

/// An ASCII name as an SBPL regex matching every spelling [`fold`] takes for it (letter case, and [`FOLDS`]: `s` is
/// `([sS]|ſ)`, `ss` may be `ß`), dots literal. The walls build their name rules from this only. A run of letters a
/// ligature could stand for is one local group (`ss` is `(([sS]|ſ)([sS]|ſ)|ß|ẞ)`), so the regex stays short.
pub fn name_regex(name: &str) -> String {
    let s: Vec<char> = name.to_ascii_lowercase().chars().collect();
    let mut out = String::new();
    let mut j = 0;
    while j < s.len() {
        let here = ligatures_at(&s[j..]);
        if here.is_empty() {
            out.push_str(&name_atom(s[j]));
            j += 1;
            continue;
        }
        // The whole run of overlapping ligature places, spelled every way.
        let mut end = j + here.iter().map(|(_, n)| n).max().unwrap_or(&1);
        let mut k = j + 1;
        while k < end {
            end = end.max(k + ligatures_at(&s[k..]).iter().map(|(_, n)| *n).max().unwrap_or(0));
            k += 1;
        }
        out.push_str(&format!("({})", spellings(&s[j..end]).join("|")));
        j = end;
    }
    out
}

/// Whether a file named `name` is one no wall lets be read inside a project: any name starting with `.env` (`.env`,
/// `.env.local`, `.envrc`, `.env-prod`; not the examples), `*.env`, [`SECRET_FILES`], [`SECRET_SUFFIXES`]. (`.npmrc` stays readable: npm needs a project's registry settings.)
pub fn secret_file(name: &str) -> bool {
    let n = fold(name);
    if ENV_EXAMPLES.contains(&n.as_str()) {
        return false;
    }
    n.starts_with(".env") || SECRET_FILES.contains(&n.as_str()) || SECRET_SUFFIXES.iter().any(|s| n.ends_with(s))
}

/// The git found first in the system's own places.
fn git() -> Option<&'static str> {
    ["/usr/bin/git", "/opt/homebrew/bin/git", "/usr/local/bin/git"].into_iter().find(|g| Path::new(g).exists())
}

/// Git's hooks folder for the project `dir` (canonical) when `core.hooksPath` puts it inside the project outside
/// `.git` (`git rev-parse --git-path hooks`, which runs nothing of the project's), else None.
pub fn hooks_dir(dir: &Path) -> Option<PathBuf> {
    repo(dir, dir, false)?.hooks
}

/// What git itself says about the repository at `at` (`git rev-parse`, which runs nothing of the project's).
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Repo {
    /// Its hooks folder, resolved, when it lies inside the project outside every `.git`.
    pub hooks: Option<PathBuf>,
    /// What in the project decides where git looks for hooks, kept from any change: the hooks folder, every symlink
    /// inside the project on the way to it (changed, it would send git elsewhere) and the first missing folder on the
    /// way (made later as a symlink, the same).
    pub keep: Vec<PathBuf>,
    /// Its git folders (its own and the common one).
    pub git_dirs: Vec<PathBuf>,
}

/// Git's view of the repository at `at` inside the project `project` (both canonical). None when git can't say, or
/// (`exact`) when the repository git finds isn't the one at `at` (a folder named `.git` git doesn't take for one).
pub fn repo(at: &Path, project: &Path, exact: bool) -> Option<Repo> {
    repo_answer(at, project, exact).ok().flatten()
}

/// [`repo`], telling "git couldn't answer" (Err: no git, git failed, more than 40 symlinks on the way to its hooks)
/// from "not the repository at `at`" (Ok(None), with `exact`).
pub fn repo_answer(at: &Path, project: &Path, exact: bool) -> Result<Option<Repo>, ()> {
    repo_inner(at, project, exact).ok_or(())
}

fn repo_inner(at: &Path, project: &Path, exact: bool) -> Option<Option<Repo>> {
    let out = std::process::Command::new(git()?)
        .args(["-c", "core.fsmonitor=false", "rev-parse", "--show-toplevel", "--absolute-git-dir", "--git-common-dir", "--git-path", "hooks"])
        .current_dir(at)
        .env_clear()
        .env("HOME", dirs::home_dir().unwrap_or_default())
        .env("PATH", "/usr/bin:/bin")
        .stdin(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .output()
        .ok()
        .filter(|o| o.status.success())?;
    let text = String::from_utf8(out.stdout).ok()?;
    let lines: Vec<&str> = text.lines().collect();
    let [top, git_dir, common, hooks] = lines.as_slice() else { return None };
    let abs = |p: &str| if Path::new(p).is_absolute() { PathBuf::from(p) } else { at.join(p) };
    let canon = |p: PathBuf| p.canonicalize().unwrap_or(p);
    if exact && fold(&canon(abs(top)).to_string_lossy()) != fold(&canon(at.to_path_buf()).to_string_lossy()) {
        return Some(None);
    }
    let mut r = Repo { git_dirs: vec![canon(abs(git_dir)), canon(abs(common))], ..Repo::default() };
    r.git_dirs.dedup();
    if hooks.is_empty() {
        return Some(Some(r));
    }
    let (end, mut keep) = path_entries(&abs(hooks), project)?;
    let in_git = |p: &Path| p.strip_prefix(project).is_ok_and(|rel| rel.components().any(|c| fold(&c.as_os_str().to_string_lossy()) == ".git"));
    if inside_ci(&end, project) && !in_git(&end) {
        keep.push(end.clone());
        r.hooks = Some(end);
    }
    keep.retain(|k| !in_git(k));
    keep.dedup();
    r.keep = keep;
    Some(Some(r))
}

/// Whether git's index in the project `dir` lists anything under `rel` (`git ls-files -- <rel>`, which runs nothing
/// of the project's). False when `dir` isn't in a repository or git can't say.
pub fn git_tracks(dir: &Path, rel: &str) -> bool {
    let Some(g) = git() else { return false };
    std::process::Command::new(g)
        .args(["-c", "core.fsmonitor=false", "ls-files", "-z", "--", rel])
        .current_dir(dir)
        .env_clear()
        .env("HOME", dirs::home_dir().unwrap_or_default())
        .env("PATH", "/usr/bin:/bin")
        .stdin(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .output()
        .is_ok_and(|o| o.status.success() && !o.stdout.is_empty())
}

/// `p` inside `dir` (or `dir` itself), letter case aside (the volume ignores it).
fn inside_ci(p: &Path, dir: &Path) -> bool {
    let (p, d) = (fold(&p.to_string_lossy()), fold(&dir.to_string_lossy()));
    p == d || p.starts_with(&format!("{}/", d.trim_end_matches('/')))
}

/// The name of `name` in `parent` as the folder stores it (another letter case resolves to the same entry).
fn stored_name(parent: &Path, name: &std::ffi::OsStr) -> std::ffi::OsString {
    let Ok(rd) = std::fs::read_dir(parent) else { return name.to_os_string() };
    let want = fold(&name.to_string_lossy());
    let mut hit = None;
    for e in rd.flatten() {
        let n = e.file_name();
        if n == name {
            return n;
        }
        if hit.is_none() && fold(&n.to_string_lossy()) == want {
            hit = Some(n);
        }
    }
    hit.unwrap_or_else(|| name.to_os_string())
}

/// Follows the absolute path `p` one component at a time, as the kernel does, and returns where it ends (in the
/// names the folders store) and the entries inside `project` that decide it: each symlink on the way and the first
/// missing component. None past 40 symlinks.
pub fn path_entries(p: &Path, project: &Path) -> Option<(PathBuf, Vec<PathBuf>)> {
    use std::path::Component;
    let mut todo: std::collections::VecDeque<std::ffi::OsString> = p.components().filter_map(|c| if let Component::RootDir = c { None } else { Some(c.as_os_str().to_os_string()) }).collect();
    let mut cur = PathBuf::from("/");
    let (mut keep, mut hops, mut missing) = (Vec::new(), 0, false);
    while let Some(c) = todo.pop_front() {
        if c == "." || c.is_empty() {
            continue;
        }
        if c == ".." {
            cur.pop();
            continue;
        }
        if missing {
            cur.push(&c);
            continue;
        }
        let next = cur.join(stored_name(&cur, &c));
        match std::fs::symlink_metadata(&next) {
            Err(_) => {
                missing = true;
                if inside_ci(&next, project) && fold(&next.to_string_lossy()) != fold(&project.to_string_lossy()) {
                    keep.push(next.clone());
                }
                cur = next;
            }
            Ok(m) if m.file_type().is_symlink() => {
                hops += 1;
                if hops > 40 {
                    return None;
                }
                if inside_ci(&next, project) {
                    keep.push(next.clone());
                }
                let t = std::fs::read_link(&next).ok()?;
                if t.is_absolute() {
                    cur = PathBuf::from("/");
                }
                for c in t.components().rev() {
                    if !matches!(c, Component::RootDir) {
                        todo.push_front(c.as_os_str().to_os_string());
                    }
                }
            }
            Ok(_) => cur = next,
        }
    }
    Some((cur, keep))
}

/// Folders a protected-path walk doesn't enter (packages and build output: big, and nothing there is read as a
/// project's instructions).
pub const WALK_SKIP: &[&str] = &["node_modules", "target", WORK_TMP];

/// The folder in a project holding the command wall's temp folders (app/src-tauri/src/lanewall.rs `prepare_work`).
pub const WORK_TMP: &str = ".coool-tmp";

/// The first line of the `.gitignore` coool writes in [`WORK_TMP`] (then `*`): how coool knows the folder is its own.
pub const WORK_TMP_MARKER: &str = "# coool: the command wall's temp folders (made and removed by coool)";

/// The `.gitignore` coool writes in [`WORK_TMP`]: git ignores the folder by itself, nothing in the repository changes.
pub fn work_tmp_gitignore() -> String {
    format!("{WORK_TMP_MARKER}\n*\n")
}

/// Whether `rel`, a path relative to the project folder (a `git status` record's path, parsed, with the project's
/// own place in its repository taken off: [`in_work_tmp_at`]), is in the project's [`WORK_TMP`] folder: its first
/// component is exactly that name. A folder of that name anywhere else is ordinary. coool's checkpoints and its git
/// counts skip these, whatever git says.
pub fn in_work_tmp(rel: &str) -> bool {
    rel.split('/').next() == Some(WORK_TMP)
}

/// [`in_work_tmp`] for `top_rel`, a path relative to the repository's top, in the project whose place there is
/// `prefix` ([`repo_prefix`]: "" or `a/b/`). A path outside the project is never in it.
pub fn in_work_tmp_at(top_rel: &str, prefix: &str) -> bool {
    top_rel.strip_prefix(prefix).is_some_and(in_work_tmp)
}

/// The project `dir`'s place in its repository as `git status` paths start with it ("" at the top, else `a/b/`):
/// `dir` (canonical) relative to the nearest folder above it, or itself, holding a `.git`. "" when there is none.
pub fn repo_prefix(dir: &Path) -> String {
    let d = dir.canonicalize().unwrap_or_else(|_| dir.to_path_buf());
    let Some(top) = d.ancestors().find(|a| std::fs::symlink_metadata(a.join(".git")).is_ok()) else { return String::new() };
    prefix_in(&d, top)
}

/// `dir` relative to `top` as a `git status` path prefix ("" or `a/b/`); both as the file system names them.
pub fn prefix_in(dir: &Path, top: &Path) -> String {
    let canon = |p: &Path| p.canonicalize().unwrap_or_else(|_| p.to_path_buf());
    match canon(dir).strip_prefix(canon(top)) {
        Ok(rel) if rel.as_os_str().is_empty() => String::new(),
        Ok(rel) => format!("{}/", rel.to_string_lossy()),
        // Not inside it: a prefix no path starts with.
        Err(_) => "\0".into(),
    }
}
/// The most entries a walk looks at, and how deep.
pub const WALK_MAX: usize = 200_000;
pub const WALK_DEPTH: usize = 40;

/// The protected paths existing in the project `dir` ([`super::policy::protected`]) and its secret-named files
/// ([`secret_file`]), not followed into (nor symlinks, nor [`WALK_SKIP`]), plus `extra` (what a hooks setting keeps).
/// `false` with them when the walk hit its limits or couldn't read an entry (a folder it can't list may hold either).
pub fn protected_paths(dir: &Path, extra: &[PathBuf]) -> (Vec<PathBuf>, bool) {
    let mut found: Vec<PathBuf> = extra.iter().filter(|e| e.starts_with(dir) && e.as_path() != dir).cloned().collect();
    let (hits, why, _) = walk(dir, WALK_MAX, WALK_DEPTH, None, &|_, e, is_dir| {
        let p = e.path();
        let Ok(rel) = p.strip_prefix(dir) else { return (None, false) };
        if super::policy::protected(rel).is_some() || secret_file(&e.file_name().to_string_lossy()) {
            return (Some(0), false);
        }
        (None, is_dir && !WALK_SKIP.iter().any(|s| e.file_name().eq_ignore_ascii_case(s)))
    });
    found.extend(hits.into_iter().map(|(_, p)| p));
    (found, why.is_none())
}

/// One folder's listing as a walk used it: the folder's identity when it was listed (device, inode, change time in
/// seconds and nanoseconds), its entry count, what was kept in it (tag, name) and the folders gone into (names).
#[derive(Debug, Clone, PartialEq, Eq)]
struct Listing {
    id: (u64, u64, i64, i64),
    seen: usize,
    hits: Vec<(u8, String)>,
    dirs: Vec<String>,
}

/// A folder's identity for [`Listing::id`] (never following a symlink).
fn dir_id(d: &Path) -> Option<(u64, u64, i64, i64)> {
    use std::os::unix::fs::MetadataExt;
    let m = std::fs::symlink_metadata(d).ok().filter(|m| m.is_dir())?;
    Some((m.dev(), m.ino(), m.ctime(), m.ctime_nsec()))
}

/// One bounded walk of `dir`, several folders listed at once (the cost is the kernel's, one listing per folder): for
/// each entry, `f(its folder, it, is a real folder)` says whether to keep it (a tag) and whether to go into it. Types
/// come from the listings (no stat, no file opened); symlinks are never followed. Returns what was kept (sorted),
/// when the walk stopped short why (past `max` entries, `max_depth` levels, or a folder or entry it can't read,
/// named), and the listings it used (by path relative to `dir`).
///
/// `cache`: listings from an earlier walk with the same `f`. One is used in place of listing its folder again only
/// while the folder is the same one (device and inode) with the same change time: adding, removing or renaming any
/// entry in a folder (a folder moved in or out, a name changed) sets its change time, which no program can set back
/// (`utimes` sets it to now), so a folder whose change time is unchanged holds the same names of the same types.
/// Every folder is still checked, from the top down, each time.
fn walk(dir: &Path, max: usize, max_depth: usize, cache: Option<&HashMap<String, Listing>>, f: &(dyn Fn(&Path, &std::fs::DirEntry, bool) -> (Option<u8>, bool) + Sync)) -> (Vec<(u8, PathBuf)>, Option<String>, HashMap<String, Listing>) {
    struct St {
        todo: Vec<(PathBuf, usize)>,
        busy: usize,
        seen: usize,
        hits: Vec<(u8, PathBuf)>,
        why: Option<String>,
        used: HashMap<String, Listing>,
    }
    let st = Mutex::new(St { todo: vec![(dir.to_path_buf(), 0)], busy: 0, seen: 0, hits: Vec::new(), why: None, used: HashMap::new() });
    let cv = std::sync::Condvar::new();
    // Four at once: more gains nothing on APFS (measured), fewer is slower.
    let n = 4;
    let lock = || st.lock().unwrap_or_else(|e| e.into_inner());
    let rel_of = |d: &Path| d.strip_prefix(dir).ok().and_then(|r| r.to_str()).filter(|r| !r.contains(['\t', '\n'])).map(str::to_string);
    std::thread::scope(|sc| {
        for _ in 0..n {
            sc.spawn(|| {
                loop {
                    let (d, depth) = {
                        let mut g = lock();
                        loop {
                            if g.why.is_some() {
                                cv.notify_all();
                                return;
                            }
                            if let Some(x) = g.todo.pop() {
                                g.busy += 1;
                                break x;
                            }
                            if g.busy == 0 {
                                cv.notify_all();
                                return;
                            }
                            g = cv.wait(g).unwrap_or_else(|e| e.into_inner());
                        }
                    };
                    let (mut hits, mut dirs, mut seen, mut why) = (Vec::new(), Vec::new(), 0usize, None);
                    let rel = rel_of(&d);
                    // Its identity before it is listed: a change while listing shows next time.
                    let id = dir_id(&d);
                    let mut record: Option<Listing> = None;
                    match (id, rel.as_ref().and_then(|r| cache.and_then(|c| c.get(r)))) {
                        (Some(id), Some(c)) if c.id == id => {
                            seen = c.seen;
                            hits = c.hits.iter().map(|(k, nm)| (*k, d.join(nm))).collect();
                            for nm in &c.dirs {
                                if depth + 1 >= max_depth {
                                    why = Some(format!("it is more than {max_depth} folders deep"));
                                    break;
                                }
                                dirs.push((d.join(nm), depth + 1));
                            }
                            record = Some(c.clone());
                        }
                        _ => match std::fs::read_dir(&d) {
                            Err(_) => why = Some(format!("{} can't be read", d.display())),
                            Ok(rd) => {
                                let mut l = id.map(|id| Listing { id, seen: 0, hits: Vec::new(), dirs: Vec::new() });
                                for e in rd {
                                    let Ok(e) = e else {
                                        why = Some(format!("an entry in {} can't be read", d.display()));
                                        break;
                                    };
                                    seen += 1;
                                    if seen > max {
                                        break;
                                    }
                                    let Ok(t) = e.file_type() else {
                                        why = Some(format!("{} can't be read", e.path().display()));
                                        break;
                                    };
                                    let (keep, into) = f(&d, &e, t.is_dir());
                                    let name = e.file_name().to_str().filter(|n| !n.contains(['\t', '\n'])).map(str::to_string);
                                    if name.is_none() && (keep.is_some() || into) {
                                        // A name the record can't hold: this folder isn't recorded.
                                        l = None;
                                    }
                                    if let Some(k) = keep {
                                        hits.push((k, e.path()));
                                        if let (Some(l), Some(nm)) = (l.as_mut(), &name) {
                                            l.hits.push((k, nm.clone()));
                                        }
                                    }
                                    if into {
                                        if depth + 1 >= max_depth {
                                            why = Some(format!("it is more than {max_depth} folders deep"));
                                            break;
                                        }
                                        dirs.push((e.path(), depth + 1));
                                        if let (Some(l), Some(nm)) = (l.as_mut(), &name) {
                                            l.dirs.push(nm.clone());
                                        }
                                    }
                                }
                                if let Some(l) = l.as_mut() {
                                    l.seen = seen;
                                }
                                record = l.filter(|_| why.is_none() && seen <= max);
                            }
                        },
                    }
                    let mut g = lock();
                    g.busy -= 1;
                    g.seen += seen;
                    g.hits.append(&mut hits);
                    g.todo.append(&mut dirs);
                    if let (Some(r), Some(l)) = (rel, record) {
                        g.used.insert(r, l);
                    }
                    if g.why.is_none() {
                        g.why = why.or_else(|| (g.seen > max).then(|| format!("it holds more than {max} files and folders")));
                    }
                    cv.notify_all();
                }
            });
        }
    });
    let St { mut hits, why, used, .. } = st.into_inner().unwrap_or_else(|e| e.into_inner());
    hits.sort();
    (hits, why, used)
}

/// Where [`discover`] keeps its listings between walls (coool's data folder, which no wall reads or writes); None:
/// it keeps none (tests, and until the app sets it).
static WALK_CACHE: Mutex<Option<PathBuf>> = Mutex::new(None);

/// Sets where [`discover`] keeps its listings between runs (`<coool's data folder>/walk-cache`).
pub fn set_walk_cache(dir: Option<PathBuf>) {
    *WALK_CACHE.lock().unwrap_or_else(|e| e.into_inner()) = dir;
}

const CACHE_HEAD: &str = "coool-walk-cache 1";

/// The cache file of the project `dir` in `cache`.
fn cache_file(cache: &Path, dir: &Path) -> PathBuf {
    let mut h: u64 = 0xcbf29ce484222325;
    for b in dir.as_os_str().as_encoded_bytes() {
        h = (h ^ *b as u64).wrapping_mul(0x100000001b3);
    }
    cache.join(format!("{h:016x}"))
}

fn load_cache(cache: &Path, dir: &Path) -> HashMap<String, Listing> {
    let mut m = HashMap::new();
    let Ok(text) = std::fs::read_to_string(cache_file(cache, dir)) else { return m };
    let mut lines = text.split('\n');
    if lines.next() != Some(&format!("{CACHE_HEAD}\t{}", dir.display())) {
        return m;
    }
    let mut cur: Option<(String, Listing)> = None;
    for l in lines {
        let mut f = l.split('\t');
        match f.next() {
            Some("D") => {
                if let Some((r, x)) = cur.take() {
                    m.insert(r, x);
                }
                let v: Vec<&str> = f.collect();
                let [dev, ino, cs, cn, seen, rel] = v.as_slice() else { return HashMap::new() };
                let (Ok(dev), Ok(ino), Ok(cs), Ok(cn), Ok(seen)) = (dev.parse(), ino.parse(), cs.parse(), cn.parse(), seen.parse()) else { return HashMap::new() };
                cur = Some((rel.to_string(), Listing { id: (dev, ino, cs, cn), seen, hits: Vec::new(), dirs: Vec::new() }));
            }
            Some("s") => {
                let (Some((_, x)), Some(nm)) = (cur.as_mut(), f.next()) else { return HashMap::new() };
                x.dirs.push(nm.to_string());
            }
            Some(k @ ("h0" | "h1")) => {
                let (Some((_, x)), Some(nm)) = (cur.as_mut(), f.next()) else { return HashMap::new() };
                x.hits.push((if k == "h0" { 0 } else { 1 }, nm.to_string()));
            }
            Some("") | None => {}
            _ => return HashMap::new(),
        }
    }
    if let Some((r, x)) = cur.take() {
        m.insert(r, x);
    }
    m
}

fn save_cache(cache: &Path, dir: &Path, used: &HashMap<String, Listing>) {
    use std::io::Write as _;
    use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
    let Some(head) = dir.to_str().filter(|d| !d.contains(['\t', '\n'])) else { return };
    let mut out = format!("{CACHE_HEAD}\t{head}\n");
    for (rel, l) in used {
        out.push_str(&format!("D\t{}\t{}\t{}\t{}\t{}\t{rel}\n", l.id.0, l.id.1, l.id.2, l.id.3, l.seen));
        for nm in &l.dirs {
            out.push_str(&format!("s\t{nm}\n"));
        }
        for (k, nm) in &l.hits {
            out.push_str(&format!("h{k}\t{nm}\n"));
        }
    }
    if std::fs::DirBuilder::new().recursive(true).mode(0o700).create(cache).is_err() {
        return;
    }
    let to = cache_file(cache, dir);
    let tmp = to.with_extension(format!("tmp{}-{:?}", std::process::id(), std::thread::current().id()).replace(['(', ')'], ""));
    let ok = std::fs::OpenOptions::new().write(true).create_new(true).custom_flags(libc::O_NOFOLLOW).mode(0o600).open(&tmp).and_then(|mut f| f.write_all(out.as_bytes()));
    if ok.is_ok() {
        let _ = std::fs::rename(&tmp, &to);
    } else {
        let _ = std::fs::remove_file(&tmp);
    }
}

/// The most entries [`discover`] looks at (every tree, [`WALK_SKIP`]'s included), and how deep.
pub const DISCOVER_MAX: usize = 1_000_000;
pub const DISCOVER_DEPTH: usize = 128;

/// What [`discover`] finds in a project, in every tree (`node_modules`, `target` and `.coool-tmp` included).
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Discovered {
    /// Every `.git` entry but the project's own (not entered).
    pub gits: Vec<PathBuf>,
    /// Every entry named [`PUBLIC_CERT_FILE`] (folded) not directly in a [`PUBLIC_CERT_DIR`] folder: unreadable now,
    /// and it must stay so (its folders are guarded: renamed to `certifi`, one would be readable).
    pub certs: Vec<PathBuf>,
    /// Why it couldn't see everything (too many entries, too deep, an entry it can't read); None: it did.
    pub incomplete: Option<String>,
}

/// One bounded walk of the project `dir` (canonical) that skips no tree, for what [`protected_paths`] (which skips
/// [`WALK_SKIP`]) mustn't miss: nested repositories and stray certificate-named files ([`Discovered`]). Symlinks
/// and `.git` entries are not entered.
pub fn discover(dir: &Path) -> Discovered {
    let cache = WALK_CACHE.lock().unwrap_or_else(|e| e.into_inner()).clone();
    discover_with(dir, DISCOVER_MAX, DISCOVER_DEPTH, cache.as_deref())
}

/// [`discover`] with its budgets, keeping its listings in `cache` ([`walk`]: each one used again only while its
/// folder is unchanged).
fn discover_with(dir: &Path, max: usize, max_depth: usize, cache: Option<&Path>) -> Discovered {
    let before = cache.map(|c| load_cache(c, dir));
    let (hits, incomplete, used) = walk(dir, max, max_depth, before.as_ref(), &|d, e, is_dir| {
        // Names only. Folded only when it could be one of the two names: `.git` starts with a dot, `cacert.pem` with
        // a `c` (no letter of [`FOLDS`] folds to either), and neither is longer than 3 bytes a letter.
        let raw = e.file_name();
        let b = raw.as_encoded_bytes();
        if b.len() <= 30 && matches!(b.first(), Some(b'.' | b'c' | b'C')) {
            let name = fold(&raw.to_string_lossy());
            if name == ".git" {
                return (if d != dir { Some(0) } else { None }, false);
            }
            if name == PUBLIC_CERT_FILE && (d == dir || d.file_name().map(|n| fold(&n.to_string_lossy())).as_deref() != Some(PUBLIC_CERT_DIR)) {
                return (Some(1), is_dir);
            }
        }
        (None, is_dir)
    });
    if let Some(c) = cache
        && incomplete.is_none()
        && before.as_ref() != Some(&used)
    {
        save_cache(c, dir, &used);
    }
    let mut out = Discovered { incomplete, ..Discovered::default() };
    for (k, p) in hits {
        if k == 0 { out.gits.push(p) } else { out.certs.push(p) }
    }
    out
}

/// The most nested repositories a wall asks git about; past them, each one's `.git` is sealed and the repositories
/// are unknown ([`RepoKeeps::unknown`]).
pub const MAX_NESTED_REPOS: usize = 64;

/// What the project's repositories keep in the project ([`repo_keeps`]).
#[derive(Debug, Default)]
pub struct RepoKeeps {
    /// What each repository's hooks setting depends on in the project ([`Repo::keep`]), the project's own and every
    /// nested repository's or worktree's the walk finds.
    pub keep: Vec<PathBuf>,
    /// Nested `.git` entries git couldn't answer for (or past [`MAX_NESTED_REPOS`]).
    pub sealed: Vec<PathBuf>,
    /// Every repository's git folders found.
    pub git_dirs: Vec<PathBuf>,
    /// Every protected and secret-named path the walk found ([`protected_paths`]), and the kept ones.
    pub found: Vec<PathBuf>,
    /// The walk saw everything.
    pub complete: bool,
    /// Why where every repository takes its hooks from isn't known (the discovery walk ([`discover`]) couldn't see
    /// everything, more than [`MAX_NESTED_REPOS`] repositories, git couldn't answer for one): then no wall that
    /// writes the project starts and an ACP chat's rewind doesn't run. None: known.
    pub unknown: Option<String>,
}

/// The project `d` (canonical)'s repositories: the project's own ([`repo`]) and each nested one the discovery walk
/// ([`discover`], every tree) finds, with what their hooks settings keep; and the protected paths by the bounded
/// walk ([`protected_paths`]), with the stray certificate-named files and nested `.git`s (their folders guarded).
/// The walls ([`crate`]'s app `lanewall::project_guards`) and an ACP chat's rewind (`checkpoints::rewind::Held`)
/// both use this one enumeration.
pub fn repo_keeps(d: &Path) -> RepoKeeps {
    let mut k = RepoKeeps::default();
    let disc = discover(d);
    k.unknown = disc.incomplete.clone();
    match repo_answer(d, d, false) {
        Ok(Some(r)) => {
            k.keep.extend(r.keep);
            k.git_dirs.extend(r.git_dirs);
        }
        Ok(None) => {}
        // No repository here at all is fine; one git can't answer for isn't.
        Err(()) if std::fs::symlink_metadata(d.join(".git")).is_ok() && !not_a_repo(&d.join(".git")) => k.unknown = k.unknown.or(Some(format!("git couldn't answer for the repository at {}", d.display()))),
        Err(()) => {}
    }
    let (mut found, complete) = protected_paths(d, &k.keep);
    found.extend(disc.certs.iter().cloned());
    found.extend(disc.gits.iter().cloned());
    if disc.gits.len() > MAX_NESTED_REPOS && k.unknown.is_none() {
        k.unknown = Some(format!("it holds more than {MAX_NESTED_REPOS} git repositories"));
    }
    for (i, n) in disc.gits.iter().enumerate() {
        let r = if i < MAX_NESTED_REPOS { n.parent().map(|p| repo_answer(p, d, true)).unwrap_or(Err(())) } else { Ok(None) };
        match r {
            Ok(Some(r)) => {
                found.extend(r.keep.iter().cloned());
                k.keep.extend(r.keep);
                k.git_dirs.extend(r.git_dirs);
            }
            Ok(None) => k.sealed.push(n.clone()),
            Err(()) => {
                k.sealed.push(n.clone());
                if k.unknown.is_none() && !not_a_repo(n) {
                    k.unknown = Some(format!("git couldn't answer for the repository at {}", n.parent().unwrap_or(d).display()));
                }
            }
        }
    }
    k.keep.sort();
    k.keep.dedup();
    (k.found, k.complete) = (found, complete);
    k
}

/// Whether the `.git` entry `g` is a folder git never takes for a repository (no `HEAD` file, `objects` or `refs`
/// folder in it: git's own first check), so git failing there says nothing is hidden. Sealed, it stays so. A `.git`
/// file, a link, or a folder that looks like a repository: git's failure there is a repository git can't answer for.
fn not_a_repo(g: &Path) -> bool {
    let is = |p: &Path, dir: bool| std::fs::symlink_metadata(p).is_ok_and(|m| if dir { m.is_dir() } else { m.is_file() });
    is(g, true) && !(is(&g.join("HEAD"), false) && is(&g.join("objects"), true) && is(&g.join("refs"), true))
}

/// The folders between `dir` and each of `found` (not `dir`, not the protected paths themselves), once each.
pub fn guarded_folders(dir: &Path, found: &[PathBuf]) -> Vec<PathBuf> {
    let mut v: Vec<PathBuf> = Vec::new();
    for f in found {
        let mut a = f.parent();
        while let Some(p) = a {
            if p == dir || !p.starts_with(dir) {
                break;
            }
            if !v.iter().any(|x| x == p) {
                v.push(p.to_path_buf());
            }
            a = p.parent();
        }
    }
    v.sort();
    v
}

/// The folders a build chat's walls can write besides its project: every wall's own temp folder (`coool-lane-*`, by
/// name) and OpenCode's own folders in the home folder.
pub const OPENCODE_STATE: &[&str] = &[".local/share/opencode", ".local/state/opencode", ".cache/opencode"];
/// Antigravity's folders its walls can write outside their temp folders (APP_SPEC "Ladder 3.15"): every chat's own
/// state folder, in coool's data folder ([`crate::agyhome::chats_dir`]). A lane's is in its temp folder.
pub const AGY_STATE: &[&str] = &["Library/Application Support/coool/agy/chats"];

/// A program a wall must not be able to change (coool's own, a provider's CLI) has exactly one name: a file with
/// more hard links has another name that could sit in a folder a wall can write, which no folder check sees. Fails
/// closed (a file that can't be read refuses too).
pub fn single_link(program: &Path, what: &str) -> Result<(), String> {
    use std::os::unix::fs::MetadataExt;
    let m = std::fs::metadata(program).map_err(|e| format!("{what} ({}) can't be checked: {e}", program.display()))?;
    if m.nlink() != 1 {
        return Err(format!("{what} ({}) has {} hard links (another name for the same file could be in a folder a chat can write); reinstall it so it has one", program.display(), m.nlink()));
    }
    Ok(())
}

/// Whether coool's own program `exe` lies outside every folder a build chat's walls can write: the project `dir`,
/// any wall temp folder (`coool-lane-*`), OpenCode's and Antigravity's state folders in `home`. Compared by the folders' identity (device
/// and inode of the program's canonical path and each folder above it), so no other spelling of a path gets past.
/// A command in a wall that could change coool's program would run outside every wall next time coool starts.
pub fn exe_check(exe: &Path, dir: &Path, home: Option<&Path>) -> Result<(), String> {
    use std::os::unix::fs::MetadataExt;
    let exe = exe.canonicalize().map_err(|e| format!("coool's own program ({}) can't be found: {e}", exe.display()))?;
    single_link(&exe, "coool's own program")?;
    let mut trees: Vec<PathBuf> = vec![dir.to_path_buf()];
    if let Some(h) = home {
        trees.extend(OPENCODE_STATE.iter().chain(AGY_STATE).map(|s| h.join(s)));
    }
    let ids: Vec<(PathBuf, (u64, u64))> = trees.into_iter().filter_map(|t| std::fs::metadata(&t).ok().map(|m| (t, (m.dev(), m.ino())))).collect();
    let mut a = Some(exe.as_path());
    while let Some(p) = a {
        if p.file_name().is_some_and(|n| n.to_string_lossy().starts_with("coool-lane-")) {
            return Err(format!("coool's own program ({}) is inside a wall's temp folder", exe.display()));
        }
        let m = std::fs::metadata(p).map_err(|e| format!("can't check {}: {e}", p.display()))?;
        if let Some((t, _)) = ids.iter().find(|(_, id)| *id == (m.dev(), m.ino())) {
            return Err(format!("coool's own program ({}) is inside {}, which this chat's walls can write", exe.display(), t.display()));
        }
        a = p.parent();
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn secrets_come_from_the_os_or_not_at_all() {
        let (a, b) = (secret().unwrap(), secret().unwrap());
        assert!(a.len() == 64 && a != b && a.chars().all(|c| c.is_ascii_hexdigit()));
        // A failing source fails: no fallback.
        let e = secret_with(32, |_| Err(std::io::Error::other("no entropy"))).unwrap_err();
        assert_eq!(e.to_string(), "no entropy");
    }

    #[test]
    fn chat_ports_come_from_the_set_once_each() {
        assert_eq!((*chat_ports().start(), *chat_ports().end(), chat_ports().count()), (61740, 61803, 64));
        let a = claim_port().unwrap();
        let (l, b) = bind_port().unwrap();
        assert!(chat_ports().contains(&a.port()) && chat_ports().contains(&b.port()) && a.port() != b.port());
        assert_eq!(l.local_addr().unwrap().port(), b.port());
        assert_eq!(l.local_addr().unwrap().ip(), std::net::Ipv4Addr::LOCALHOST);
        let now = owned_ports();
        assert!(now.contains(&a.port()) && now.contains(&b.port()));
        let (ap, bp) = (a.port(), b.port());
        drop(a);
        drop(b);
        let now = owned_ports();
        assert!(!now.contains(&ap) && !now.contains(&bp));
    }

    /// A set whose ports are all taken (bound by another program, or claimed here) gives none: the chat fails.
    #[test]
    fn an_exhausted_set_gives_no_port() {
        let busy = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let free = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let (bp, fp) = (busy.local_addr().unwrap().port(), free.local_addr().unwrap().port());
        drop(free);
        assert!(claim_in(&[bp]).is_none(), "in use elsewhere");
        // A child another test just started can hold a copy of the closed listener for a moment.
        let soon = |ports: &[u16]| {
            (0..100).find_map(|_| claim_in(ports).or_else(|| {
                std::thread::sleep(std::time::Duration::from_millis(20));
                None
            }))
        };
        let (l, c) = soon(&[bp, fp]).unwrap();
        assert_eq!(c.port(), fp);
        drop(l);
        assert!(claim_in(&[bp, fp]).is_none(), "claimed here, even unbound");
        drop(c);
        assert!(soon(&[bp, fp]).is_some_and(|(_, c)| c.port() == fp));
        assert!(claim_in(&[]).is_none());
    }

    #[test]
    fn secret_file_names() {
        for yes in [".env", ".ENV", ".env.local", ".env.production", ".envrc", ".env-prod", "prod.env", "auth.json", "credentials", "Credentials.JSON", ".git-credentials", ".netrc", "server.pem", "tls.key", "id_ed25519", "id_rsa", "store.p12", "secrets.yaml"] {
            assert!(secret_file(yes), "{yes}");
        }
        for no in [".env.example", ".env.sample", ".env.template", "env.ts", "x.envrc", "id_rsa.pub", "credentials.rs", "keys.ts", ".npmrc", "Cargo.toml", "monkey.rs", "environment.yml"] {
            assert!(!secret_file(no), "{no}");
        }
    }

    fn scratch(tag: &str) -> PathBuf {
        let d = PathBuf::from(format!("/private/tmp/coool-acp-walls-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn protected_paths_and_the_folders_above_them() {
        let d = scratch("walk");
        for f in ["pkg/.vscode/settings.json", "pkg/sub/AGENTS.md", "a/b/c/.github/copilot-instructions.md", "src/main.rs", "node_modules/x/AGENTS.md", "skills/s.md", "lib/skills/ok.md", ".git/HEAD", "keys/deploy/id_rsa", "conf/ſecrets.json"] {
            std::fs::create_dir_all(d.join(f).parent().unwrap()).unwrap();
            std::fs::write(d.join(f), "x").unwrap();
        }
        std::os::unix::fs::symlink("/private/tmp", d.join("link")).unwrap();
        let (mut found, complete) = protected_paths(&d, &[d.join("hooks")]);
        found.sort();
        assert!(complete);
        let rel: Vec<String> = found.iter().map(|p| p.strip_prefix(&d).unwrap().to_string_lossy().into_owned()).collect();
        assert_eq!(rel, [".git", "a/b/c/.github/copilot-instructions.md", "conf/ſecrets.json", "hooks", "keys/deploy/id_rsa", "pkg/.vscode", "pkg/sub/AGENTS.md", "skills"]);
        // Secret-named files' folders are guarded too (moved out, a key would leave the project's secret rule).
        let g: Vec<String> = guarded_folders(&d, &found).iter().map(|p| p.strip_prefix(&d).unwrap().to_string_lossy().into_owned()).collect();
        assert_eq!(g, ["a", "a/b", "a/b/c", "a/b/c/.github", "conf", "keys", "keys/deploy", "pkg", "pkg/sub"]);
        let _ = std::fs::remove_dir_all(&d);
    }

    /// A folder the walk can't list may hold anything: the walk is incomplete (so every folder is guarded).
    /// Peer review (oc5), findings 1 and 2: the discovery walk skips no tree: nested `.git`s and certificate-named
    /// files outside a `certifi` folder in `target` and `node_modules` are found (certifi's own bundle isn't), and past
    /// its entry or depth budget it says it is incomplete.
    #[test]
    fn discovery_goes_into_every_tree() {
        let d = scratch("discover");
        for f in ["target/dep/.git/HEAD", "node_modules/x/.git", "target/fixtures/cacert.pem", "node_modules/y/CaCert.pem", "v/certifi/cacert.pem", "cacert.pem", ".git/HEAD", "src/a.rs"] {
            std::fs::create_dir_all(d.join(f).parent().unwrap()).unwrap();
            std::fs::write(d.join(f), "x").unwrap();
        }
        let got = discover(&d);
        assert_eq!(got.incomplete, None);
        assert_eq!(got.gits, vec![d.join("node_modules/x/.git"), d.join("target/dep/.git")]);
        assert_eq!(got.certs, vec![d.join("cacert.pem"), d.join("node_modules/y/CaCert.pem"), d.join("target/fixtures/cacert.pem")]);
        assert!(discover_with(&d, 5, DISCOVER_DEPTH, None).incomplete.is_some_and(|w| w.contains("more than 5")));
        assert!(discover_with(&d, DISCOVER_MAX, 2, None).incomplete.is_some_and(|w| w.contains("deep")));
        let k = repo_keeps(&d);
        assert!(k.found.contains(&d.join("target/fixtures/cacert.pem")) && k.found.contains(&d.join("target/dep/.git")));
        let _ = std::fs::remove_dir_all(&d);
    }

    /// The discovery walk's listings kept between runs are used only while each folder is unchanged: after renames
    /// (a folder renamed to `certifi` and back), a folder replaced by another of its name, a new nested `.git` deep in
    /// a kept folder, and a change time no program can set back (`touch -t` on the folder), every answer is the
    /// uncached walk's.
    #[test]
    fn the_walk_cache_never_goes_stale() {
        let d = scratch("walk-cache");
        let cache = d.join("cache");
        let p = d.join("proj");
        for f in ["target/fixtures/cacert.pem", "node_modules/x/.git", "node_modules/y/z/a.js", "src/a.rs"] {
            std::fs::create_dir_all(p.join(f).parent().unwrap()).unwrap();
            std::fs::write(p.join(f), "x").unwrap();
        }
        let check = |what: &str| {
            let cached = discover_with(&p, DISCOVER_MAX, DISCOVER_DEPTH, Some(&cache));
            assert_eq!(cached, discover_with(&p, DISCOVER_MAX, DISCOVER_DEPTH, None), "{what}");
            cached
        };
        assert_eq!(check("first").certs, vec![p.join("target/fixtures/cacert.pem")]);
        assert!(cache_file(&cache, &p).is_file(), "kept");
        assert_eq!(load_cache(&cache, &p).len(), 8, "every folder");
        check("unchanged");
        std::fs::rename(p.join("target/fixtures"), p.join("target/certifi")).unwrap();
        assert!(check("renamed to certifi").certs.is_empty());
        std::fs::rename(p.join("target/certifi"), p.join("target/fixtures")).unwrap();
        // The folder's times set back by hand: its change time still moved.
        assert!(std::process::Command::new("/usr/bin/touch").args(["-t", "200001010000"]).arg(p.join("target")).status().unwrap().success());
        assert_eq!(check("renamed back, times set back").certs, vec![p.join("target/fixtures/cacert.pem")]);
        std::fs::create_dir_all(p.join("node_modules/y/z/.git")).unwrap();
        assert!(check("a new nested .git").gits.contains(&p.join("node_modules/y/z/.git")));
        std::fs::remove_dir_all(p.join("node_modules/x")).unwrap();
        std::fs::create_dir_all(p.join("node_modules/x/keys")).unwrap();
        std::fs::write(p.join("node_modules/x/keys/CACERT.pem"), "x").unwrap();
        let r = check("a folder replaced by another of its name");
        assert!(!r.gits.contains(&p.join("node_modules/x/.git")) && r.certs.contains(&p.join("node_modules/x/keys/CACERT.pem")));
        let _ = std::fs::remove_dir_all(&d);
    }

    /// The discovery walk's and the protected walk's cost on a folder: `COOOL_WALK_BENCH=<dir>`. Ignored (timing).
    #[test]
    #[ignore = "timing: COOOL_WALK_BENCH=<dir>"]
    fn walk_bench() {
        let Ok(d) = std::env::var("COOOL_WALK_BENCH") else { return };
        let d = PathBuf::from(d).canonicalize().unwrap();
        for _ in 0..3 {
            let t = std::time::Instant::now();
            let got = discover(&d);
            let a = t.elapsed();
            let t = std::time::Instant::now();
            let (found, _) = protected_paths(&d, &[]);
            let b = t.elapsed();
            let c = std::env::temp_dir().join(format!("coool-walk-bench-cache-{}", std::process::id()));
            let t = std::time::Instant::now();
            let _ = discover_with(&d, DISCOVER_MAX, DISCOVER_DEPTH, Some(&c));
            let first = t.elapsed();
            let t = std::time::Instant::now();
            let _ = discover_with(&d, DISCOVER_MAX, DISCOVER_DEPTH, Some(&c));
            println!("cached discover: first {first:?}, again {:?}", t.elapsed());
            let _ = std::fs::remove_dir_all(&c);
            let t = std::time::Instant::now();
            let k = repo_keeps(&d);
            println!("discover {a:?} ({} gits, {} certs, {:?}); protected walk {b:?} ({}); repo_keeps {:?} ({} sealed, unknown {:?})", got.gits.len(), got.certs.len(), got.incomplete, found.len(), t.elapsed(), k.sealed.len(), k.unknown);
        }
    }

    #[test]
    fn an_unreadable_folder_makes_the_walk_incomplete() {
        use std::os::unix::fs::PermissionsExt;
        let d = scratch("unreadable");
        std::fs::create_dir_all(d.join("locked/inner")).unwrap();
        std::fs::write(d.join("a.txt"), "x").unwrap();
        assert!(protected_paths(&d, &[]).1);
        std::fs::set_permissions(d.join("locked"), std::fs::Permissions::from_mode(0o000)).unwrap();
        let listed = std::fs::read_dir(d.join("locked")).is_ok();
        let (_, complete) = protected_paths(&d, &[]);
        std::fs::set_permissions(d.join("locked"), std::fs::Permissions::from_mode(0o755)).unwrap();
        if !listed {
            assert!(!complete);
        }
        let _ = std::fs::remove_dir_all(&d);
    }

    /// The one folding spec: the Rust matcher and the walls' regexes take the same spellings for a name.
    #[test]
    fn one_folding_spec_for_the_matcher_and_the_regexes() {
        // Every letter whose lowercase is ASCII (beyond ASCII itself) is in the table.
        for c in (0u32..=0x10FFFF).filter_map(char::from_u32).filter(|c| !c.is_ascii()) {
            let l: String = c.to_lowercase().collect();
            if l.is_ascii() {
                assert!(FOLDS.iter().any(|(x, _)| *x == c), "{c:?} lowercases to {l:?} but isn't in FOLDS");
            }
        }
        let names: Vec<&str> = SECRET_FILES.iter().chain(super::super::policy::WALL_NOTES).chain(ENV_EXAMPLES).copied().chain([".keystore", ".htpasswd", ".pgpass", ".pre-commit-config.yaml", "lefthook-local.yml"]).collect();
        for n in &names {
            let re = regex::Regex::new(&format!("^(?:{})$", name_regex(n))).unwrap();
            // Every spelling: either case, and each folding letter in place of what it folds to.
            let mut variants = vec![n.to_string(), n.to_uppercase()];
            for (c, t) in FOLDS {
                let lower = n.to_ascii_lowercase();
                if lower.contains(t) {
                    variants.push(lower.replacen(t, &c.to_string(), 1));
                    variants.push(lower.replace(t, &c.to_string()));
                }
            }
            for v in &variants {
                assert_eq!(fold(v), n.to_ascii_lowercase(), "{v}");
                assert!(re.is_match(v), "{n}: {v} not matched by {}", name_regex(n));
            }
            for other in [format!("x{n}"), format!("{n}x"), n.replacen('.', "_", 1)] {
                if fold(&other) != fold(n) {
                    assert!(!re.is_match(&other), "{n}: {other} matched");
                }
            }
        }
        assert!(secret_file("ſecrets.json") && secret_file("tls.\u{212A}EY") && secret_file(".htpaßwd") && secret_file("x.keyﬆore"));
        assert_eq!(name_regex("tls.key"), "[tT][lL]([sS]|\u{17F})[.]([kK]|\u{212A})[eE][yY]");
        assert_eq!(name_regex("pass"), "[pP][aA](([sS]|\u{17F})([sS]|\u{17F})|\u{DF}|\u{1E9E})");
        // Overlapping places (`ffi`: ff+i, f+fi, ffi) are one group, spelled every way.
        let re = regex::Regex::new(&format!("^(?:{})$", name_regex("office"))).unwrap();
        for v in ["office", "OFFICE", "o\u{FB00}ice", "of\u{FB01}ce", "o\u{FB03}ce"] {
            assert!(re.is_match(v) && fold(v) == "office", "{v}");
        }
    }

    /// The table is what this volume does: every BMP letter APFS takes for one or two ASCII letters (or `ffi`/`ffl`)
    /// is in [`FOLDS`], and each entry is one it takes. Only empty files in /private/tmp.
    #[test]
    fn apfs_folds_onto_ascii_only_these() {
        let d = scratch("apfs");
        std::fs::write(d.join("qaq"), "").unwrap();
        if !d.join("qAq").exists() {
            let _ = std::fs::remove_dir_all(&d);
            return; // a case-sensitive volume: nothing to compare with
        }
        let letters: Vec<char> = ('a'..='z').collect();
        for a in &letters {
            std::fs::write(d.join(format!("q{a}q")), "").unwrap();
            for b in &letters {
                std::fs::write(d.join(format!("q{a}{b}q")), "").unwrap();
            }
        }
        for t in ["ffi", "ffl"] {
            std::fs::write(d.join(format!("q{t}q")), "").unwrap();
        }
        for c in (0x80u32..=0xFFFF).filter_map(char::from_u32).filter(|c| !c.is_control() && !c.is_whitespace()) {
            if std::fs::symlink_metadata(d.join(format!("q{c}q"))).is_ok() {
                assert!(FOLDS.iter().any(|(x, _)| *x == c), "the volume takes {c:?} (U+{:04X}) for ASCII letters; add it to FOLDS", c as u32);
            }
        }
        for (c, t) in FOLDS {
            assert!(d.join(format!("q{c}q")).exists() && fold(&format!("q{c}q")) == format!("q{t}q"), "{c:?}");
        }
        let _ = std::fs::remove_dir_all(&d);
    }

    fn git_in(d: &Path, args: &[&str]) -> bool {
        std::process::Command::new("/usr/bin/git").args(args).current_dir(d).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null()).status().is_ok_and(|s| s.success())
    }

    /// `core.hooksPath` through a symlink in the project: the symlink is kept too (changed, git would look elsewhere),
    /// and a missing folder on the way; a nested repository answers for itself, a `.git` git doesn't take for one
    /// doesn't.
    #[test]
    fn a_hooks_path_keeps_its_symlinks_and_nested_repositories_answer() {
        let d = scratch("hookslink").canonicalize().unwrap();
        if git().is_none() || !git_in(&d, &["init", "-q"]) {
            return;
        }
        let out = scratch("hookslink-out").canonicalize().unwrap();
        std::fs::create_dir_all(out.join("hooks")).unwrap();
        std::fs::create_dir_all(d.join("real/hooks")).unwrap();
        std::os::unix::fs::symlink(&out, d.join("away")).unwrap();
        std::os::unix::fs::symlink("real", d.join("lnk")).unwrap();
        // Out of the project through a project symlink: the symlink is kept, the folder isn't the walls' to keep.
        git_in(&d, &["config", "core.hooksPath", "away/hooks"]);
        let r = repo(&d, &d, false).unwrap();
        assert_eq!((r.hooks.clone(), r.keep.clone()), (None, vec![d.join("away")]));
        assert!(r.git_dirs.contains(&d.join(".git")));
        // Into the project through one: both.
        git_in(&d, &["config", "core.hooksPath", "lnk/hooks"]);
        let r = repo(&d, &d, false).unwrap();
        assert_eq!(r.hooks, Some(d.join("real/hooks")));
        assert_eq!(r.keep, vec![d.join("lnk"), d.join("real/hooks")]);
        // A folder that isn't there yet: its first missing folder is kept.
        git_in(&d, &["config", "core.hooksPath", "tools/git/hooks"]);
        assert_eq!(repo(&d, &d, false).unwrap().keep, vec![d.join("tools"), d.join("tools/git/hooks")]);
        // A nested repository: its own hooks setting, its own git folder.
        let n = d.join("vendor/lib");
        std::fs::create_dir_all(n.join("h")).unwrap();
        git_in(&n, &["init", "-q"]);
        git_in(&n, &["config", "core.hooksPath", "h"]);
        let r = repo(&n, &d, true).unwrap();
        assert_eq!((r.hooks, r.git_dirs), (Some(n.join("h")), vec![n.join(".git")]));
        // A folder named .git git doesn't take for a repository: no answer for it (the walls seal it).
        std::fs::create_dir_all(d.join("fake/.git")).unwrap();
        assert_eq!(repo(&d.join("fake"), &d, true), None);
        let _ = std::fs::remove_dir_all(&d);
        let _ = std::fs::remove_dir_all(&out);
    }

    #[test]
    fn a_hooks_path_inside_the_project_is_found() {
        let d = scratch("hooks").canonicalize().unwrap();
        let Some(g) = git() else { return };
        let ok = std::process::Command::new(g).args(["init", "-q"]).current_dir(&d).status().is_ok_and(|s| s.success());
        if !ok {
            return;
        }
        assert_eq!(hooks_dir(&d), None, "the default hooks folder is inside .git");
        std::process::Command::new(g).args(["config", "core.hooksPath", "tools/hooks"]).current_dir(&d).status().unwrap();
        assert_eq!(hooks_dir(&d), Some(d.join("tools/hooks")));
        std::process::Command::new(g).args(["config", "core.hooksPath", "/private/tmp/elsewhere-hooks"]).current_dir(&d).status().unwrap();
        assert_eq!(hooks_dir(&d), None, "outside the project: not the walls' business");
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn coools_program_must_be_outside_what_the_walls_write() {
        let d = scratch("exe").canonicalize().unwrap();
        let (proj, home, other) = (d.join("proj"), d.join("home"), d.join("apps"));
        for f in [proj.join("target/debug"), home.join(".cache/opencode"), other.clone(), d.join("T/coool-lane-1-2")] {
            std::fs::create_dir_all(f).unwrap();
        }
        for (dir, name) in [(&proj, "target/debug/coool"), (&home, ".cache/opencode/coool"), (&other, "coool"), (&d, "T/coool-lane-1-2/coool")] {
            std::fs::write(dir.join(name), "x").unwrap();
        }
        assert!(exe_check(&other.join("coool"), &proj, Some(&home)).is_ok());
        let e = exe_check(&proj.join("target/debug/coool"), &proj, Some(&home)).unwrap_err();
        assert!(e.contains("which this chat's walls can write"), "{e}");
        assert!(exe_check(&home.join(".cache/opencode/coool"), &proj, Some(&home)).is_err());
        assert!(exe_check(&d.join("T/coool-lane-1-2/coool"), &proj, Some(&home)).unwrap_err().contains("temp folder"));
        // Another spelling (a symlink to the project, a different letter case on this volume) is the same folder.
        std::os::unix::fs::symlink(&proj, d.join("alias")).unwrap();
        assert!(exe_check(&other.join("coool"), &d.join("alias"), None).is_ok());
        assert!(exe_check(&proj.join("target/debug/coool"), &d.join("alias"), None).is_err());
        let upper = PathBuf::from(proj.to_string_lossy().replace("/proj", "/PROJ"));
        if upper.exists() {
            assert!(exe_check(&proj.join("target/debug/coool"), &upper, None).is_err());
        }
        // A hard link into the project is another name for the same file: refused, whichever name is checked.
        std::fs::hard_link(other.join("coool"), proj.join("alias-coool")).unwrap();
        let e = exe_check(&other.join("coool"), &proj, Some(&home)).unwrap_err();
        assert!(e.contains("2 hard links"), "{e}");
        assert!(single_link(&other.join("coool"), "x").is_err());
        std::fs::remove_file(proj.join("alias-coool")).unwrap();
        assert!(exe_check(&other.join("coool"), &proj, Some(&home)).is_ok() && single_link(&other.join("coool"), "x").is_ok());
        let _ = std::fs::remove_dir_all(&d);
    }
}
