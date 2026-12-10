//! The wall (APP_SPEC "3D safety"): the 3D engine, Blender and everything they start run inside the macOS sandbox,
//! under a profile made fresh for each engine start by [`profile`] (a pure function of a [`Spec`]).
//!
//! Judgement can be fooled; the wall can't. Whatever a script does, the person's other files can't be read or
//! written, programs can't be launched through Launch Services, other apps can't be driven with Apple events, the
//! keychain, the clipboard and the screen can't be reached. The internet and the project keep working.
//!
//! The profile starts from `(allow default)` (Blender, the GPU, fonts and the network keep working) and takes away,
//! in this order (the last matching rule wins):
//! - every write, except: the project's 3D parts (never the agent's instructions `CLAUDE.md`, `AGENTS.md`, `skills/`),
//!   `~/.davids` (but not its `bin` and `blender`, where the engine and its
//!   add-on run from), Blender's `config`, `datafiles` and `mpfb` folders and its cache, Cycles' kernel cache, the
//!   engine's downloaded assets, the per-user temp folders and a few device nodes;
//! - every read under `/Users` and `/Volumes`, except: the project, `~/.davids`, the engine's own files, Blender's
//!   user folder and cache, Cycles' kernel cache, the downloaded assets and `~/Library/Fonts`, with the metadata of
//!   their parent folders so paths resolve;
//! - Launch Services opening (`open`), sending Apple events, the keychain (`securityd`), the clipboard, the screen
//!   (the window server), preferences (`defaults`), Spotlight, and connecting to other programs' sockets (the SSH
//!   agent, anything under `/Users`).
//!
//! Every path is canonical (symlinks resolved: `/tmp` is `/private/tmp`) and is written as an escaped string, so a
//! project folder named with quotes and parentheses can't add a rule.

use std::ffi::OsString;
use std::path::{Path, PathBuf};

/// The sandbox's front end (part of macOS; deprecated, but what every build tool still uses).
pub const SANDBOX_EXEC: &str = "/usr/bin/sandbox-exec";
/// Self-test and debugging only: with this set (and a self-test running) the engine starts without the wall.
pub const OFF_ENV: &str = "COOOL_VIEW3D_NO_WALL";

/// What the profile is made of. Paths are absolute and canonical ([`Spec::discover`]).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Spec {
    pub project: String,
    pub home: String,
    /// `~/.davids`.
    pub davids: String,
    /// The engine's executable, and the folder its Blender add-on is in when that is not under `davids`: read only.
    pub engine_files: Vec<String>,
    /// Where Blender is installed (the bundles), when under `/Users` or `/Volumes` (elsewhere it reads by default).
    pub blender_apps: Vec<String>,
    /// Blender's user versions ("5.3"): the folders it keeps its config and data in (the installed version's, and the
    /// ones that already have a folder).
    pub blender_versions: Vec<String>,
    /// The versions of the installed Blender bundles.
    pub installed_versions: Vec<String>,
    /// The per-user temp folders (`$TMPDIR`'s user folder, `/private/tmp`, `/private/var/tmp`).
    pub temp: Vec<String>,
    /// The project's `.git` is a repository of the engine's own (coool made it, [`prepare_repo`]): its objects, refs
    /// and index are writable, its config, hooks and attributes are not, and `.gitignore` is the engine's to append
    /// to. Without it `.git` and `.gitignore` are read-only.
    pub git_own: bool,
}

/// What a later agent turn reads and obeys (with a shell, outside the wall): never writable by the engine, whether
/// they exist or not (creating, changing, renaming, deleting, replacing, a link: all refused, the whole `skills/`
/// subtree included, in any letter case). coool writes them itself, outside the wall ([`super::docs`], and the
/// `learn` / `forget` hand-off in [`super::handoff`]).
pub const NOTES: &[&str] = &["CLAUDE.md", "AGENTS.md", "skills"];

/// The project folders the engine may write (data: nothing in them is run or read as a program or an instruction by
/// anyone but the engine).
pub const DATA_DIRS: &[&str] = &["exports", "textures", "renders", "refs", ".davids"];
/// The files at the top of the project the engine writes: its scene dump, project facts and records.
pub const TOP_FILES: &[&str] = &["HISTORY.md", "PROJECT.md", "project.json", "scene.json"];
/// ...and, only in a repository of the engine's own ([`Spec::git_own`]), its cache names in `.gitignore` (a person's
/// `.gitignore` is theirs: the engine keeps its private history's excludes in `.davids/history.git`).
pub const OWN_TOP_FILES: &[&str] = &[".gitignore"];

/// Whether `abs` is one of [`NOTES`] at the top of `project` or under `skills/` (letter case ignored: the volume does).
pub fn is_note_path(abs: &str, project: &str) -> bool {
    let p = project.trim_end_matches('/');
    let Some(rest) = abs.strip_prefix(p).and_then(|r| r.strip_prefix('/')) else { return false };
    let first = rest.split('/').next().unwrap_or("");
    NOTES.iter().any(|n| n.eq_ignore_ascii_case(first))
}

/// A `.blend` at the top of the project or one of Blender's save companions (`x.blend1`, `x.blend2`, `x.blend@`).
pub fn is_blend_name(name: &str) -> bool {
    let Some(at) = name.rfind(".blend") else { return false };
    let (stem, tail) = (&name[..at], &name[at + 6..]);
    !stem.is_empty() && (tail.is_empty() || tail == "@" || tail.chars().all(|c| c.is_ascii_digit()))
}

/// Names git (and anyone running git later) reads as instructions, wherever they are in the project.
pub fn is_git_name(name: &str) -> bool {
    let n = name.to_ascii_lowercase();
    n == ".gitattributes" || n == ".gitmodules" || n == ".git"
}

/// A path as an SBPL string literal, or None when it can't be written safely (not absolute, a control character).
pub fn sb_str(s: &str) -> Option<String> {
    if !s.starts_with('/') || s.chars().any(|c| c.is_control()) {
        return None;
    }
    let mut o = String::with_capacity(s.len() + 2);
    o.push('"');
    for c in s.chars() {
        match c {
            '"' => o.push_str("\\\""),
            '\\' => o.push_str("\\\\"),
            c => o.push(c),
        }
    }
    o.push('"');
    Some(o)
}

/// `(subpath "…")` for a path (None: left out, so what it would have allowed stays denied).
pub(crate) fn sub(p: &str) -> Option<String> {
    sb_str(p).map(|s| format!("(subpath {s})"))
}

pub(crate) fn lit(p: &str) -> Option<String> {
    sb_str(p).map(|s| format!("(literal {s})"))
}

pub(crate) fn join(parts: Vec<Option<String>>) -> String {
    parts.into_iter().flatten().map(|p| format!("  {p}\n")).collect()
}

/// A word as a regex that ignores ASCII letter case (`git` is `[gG][iI][tT]`; the sandbox's regex has no flag).
pub(crate) fn ci(w: &str) -> String {
    w.chars().map(|c| if c.is_ascii_alphabetic() { format!("[{}{}]", c.to_ascii_lowercase(), c.to_ascii_uppercase()) } else { c.to_string() }).collect()
}

/// A regex for "exactly `n` path components" (the sandbox's regex has no `{n}`).
pub(crate) fn levels(n: usize) -> String {
    "(/[^/]+)".repeat(n)
}

fn under(base: &str, rel: &str) -> String {
    format!("{}/{}", base.trim_end_matches('/'), rel)
}

fn version_ok(v: &str) -> bool {
    !v.is_empty() && v.len() <= 12 && v.chars().all(|c| c.is_ascii_digit() || c == '.') && v.chars().next().is_some_and(|c| c.is_ascii_digit())
}

impl Spec {
    fn app_support(&self) -> String {
        under(&self.home, "Library/Application Support")
    }

    /// The folders in Blender's user versions where a script may write: not `scripts` and not `extensions`, where
    /// Blender loads code from.
    fn blender_write(&self) -> Vec<String> {
        let base = under(&self.app_support(), "Blender");
        let mut v = Vec::new();
        for ver in self.blender_versions.iter().filter(|v| version_ok(v)) {
            for d in ["config", "datafiles", "mpfb"] {
                v.push(format!("{base}/{ver}/{d}"));
            }
        }
        v
    }

    /// The project's data folders (writable).
    pub fn data_dirs(&self) -> Vec<String> {
        DATA_DIRS.iter().map(|d| under(&self.project, d)).collect()
    }

    /// The names at the top of the project that are writable (the `.blend` names are by pattern).
    pub fn top_names(&self) -> Vec<&'static str> {
        let mut v: Vec<&'static str> = TOP_FILES.to_vec();
        if self.git_own {
            v.extend(OWN_TOP_FILES);
        }
        v
    }

    /// The files at the top of the project that are writable by name (the `.blend` names are by pattern).
    pub fn top_files(&self) -> Vec<String> {
        self.top_names().iter().map(|d| under(&self.project, d)).collect()
    }

    /// The agent's instruction files and folder ([`NOTES`]), as paths: never writable.
    pub fn notes(&self) -> Vec<String> {
        NOTES.iter().map(|n| under(&self.project, n)).collect()
    }

    /// How many folders deep the project is (`/a/b` is 2): a top-level name has this plus one components.
    fn depth(&self) -> usize {
        self.project.split('/').filter(|c| !c.is_empty()).count()
    }

    /// Where a script may write by the judge's and the guard's rules, as folders: the project's data folders,
    /// `~/.davids` and the temp folders (and, by [`write_ok`], the top-level files). Always inside
    /// [`Spec::write_roots`] (the wall allows more: what Blender and the engine need themselves).
    pub fn script_roots(&self) -> Vec<String> {
        let mut v = self.data_dirs();
        v.push(self.davids.clone());
        v.extend(self.temp.iter().cloned());
        v
    }

    /// Where the wall lets anything write (before the places code runs from are taken out again).
    pub fn write_roots(&self) -> Vec<String> {
        let mut v = self.script_roots();
        v.extend(self.blender_write());
        v.push(under(&self.home, "Library/Caches/Blender"));
        v.push(under(&self.home, ".cache/cycles"));
        v.push(under(&self.app_support(), "Davids/online"));
        v
    }

    /// Where code is run from (the engine, its add-on with the stock instructions coool copies into projects,
    /// Blender's own scripts and extensions) or read as the agent's own instructions: never writable, even inside a
    /// writable root.
    pub fn code_places(&self) -> Vec<String> {
        // `gen`: the local generator (its start script, Python environment and model weights), run by `generate_3d`.
        let mut v = vec![under(&self.davids, "bin"), under(&self.davids, "blender"), under(&self.davids, "gen")];
        v.extend(self.notes());
        let base = under(&self.app_support(), "Blender");
        for ver in self.blender_versions.iter().filter(|v| version_ok(v)) {
            v.push(format!("{base}/{ver}/scripts"));
            v.push(format!("{base}/{ver}/extensions"));
        }
        v
    }

    /// Where the wall lets anything read under `/Users` and `/Volumes`.
    pub fn read_roots(&self) -> Vec<String> {
        let mut v = vec![self.project.clone(), self.davids.clone()];
        v.extend(self.blender_apps.iter().cloned());
        v.push(under(&self.app_support(), "Blender"));
        v.push(under(&self.home, "Library/Caches/Blender"));
        v.push(under(&self.home, ".cache/cycles"));
        v.push(under(&self.app_support(), "Davids/online"));
        v.push(under(&self.home, "Library/Fonts"));
        v
    }

    /// The folders above a read root, whose metadata (not their contents) must be readable for paths to resolve.
    fn ancestors(&self) -> Vec<String> {
        let mut all: Vec<String> = Vec::new();
        for r in self.read_roots().iter().chain(self.engine_files.iter()) {
            let mut p = Path::new(r).parent();
            while let Some(a) = p {
                let s = a.to_string_lossy().into_owned();
                if s == "/" || s.is_empty() {
                    break;
                }
                if !all.contains(&s) {
                    all.push(s);
                }
                p = a.parent();
            }
        }
        all.sort();
        all
    }
}

/// The SBPL profile for `s`.
pub fn profile(s: &Spec) -> String {
    let mut p = String::new();
    p.push_str("(version 1)\n(allow default)\n\n;; Writes: nowhere, except these.\n(deny file-write*)\n(allow file-write*\n");
    let mut w: Vec<Option<String>> = s.write_roots().iter().map(|r| sub(r)).collect();
    // The project's top level: the docs and facts the engine writes, and the .blend with Blender's save companions.
    w.extend(s.top_files().iter().map(|f| lit(f)));
    let lvl = levels(s.depth() + 1);
    if let Some(proj) = sub(&s.project) {
        w.push(Some(format!("(require-all {proj} (regex #\"^{lvl}$\") (regex #\"/[^/]+[.]blend([0-9]+|@)?$\"))")));
    }
    for dev in ["/dev/null", "/dev/zero", "/dev/random", "/dev/urandom", "/dev/tty", "/dev/dtracehelper"] {
        w.push(lit(dev));
    }
    w.push(Some(String::from("(regex #\"^/dev/(fd/[0-9]+|ttys[0-9]+)$\")")));
    p.push_str(&join(w));
    p.push_str(")\n;; ...never where code is run from, and never the names git reads as instructions or a repository (`.git`,\n;; `.gitattributes`, `.gitmodules`, in any letter case: the volume ignores case) anywhere in the project.\n(deny file-write*\n");
    p.push_str(&join(s.code_places().iter().map(|r| sub(r)).collect()));
    if let Some(proj) = sub(&s.project) {
        p.push_str(&format!("  (require-all {proj} (regex #\"/[.][gG][iI][tT]([aA][tT][tT][rR][iI][bB][uU][tT][eE][sS]|[mM][oO][dD][uU][lL][eE][sS])?(/|$)\"))\n"));
        // The agent's instructions at the project's top, in any letter case (the literal paths above are one case).
        let names: Vec<String> = NOTES.iter().map(|n| ci(n).replace('.', "[.]")).collect();
        p.push_str(&format!("  (require-all {proj} (regex #\"^{}/({})(/|$)\"))\n", levels(s.depth()), names.join("|")));
    }
    p.push_str(")\n");
    if s.git_own {
        // The engine's own repository: objects, refs, the index and logs, but not its settings (which name programs
        // git runs: fsmonitor, hooks, filters, ssh), hooks, attributes or submodules, and not the `.git` entry itself.
        let g = under(&s.project, ".git");
        let d = s.depth() + 2;
        let ld = levels(d);
        p.push_str(";; The engine's own repository (made by coool): everything git needs, but not its settings, hooks, attributes,\n;; submodules, nor replacing the folder itself.\n");
        if let (Some(g_sub), Some(g_lit)) = (sub(&g), lit(&g)) {
            p.push_str(&format!("(allow file-write* {g_sub})\n(deny file-write*\n  {g_lit}\n"));
            p.push_str(&format!("  (require-all {g_sub} (regex #\"^{ld}$\") (regex #\"/({})$\"))\n", ["config", "config.worktree", "hooks", "modules"].iter().map(|n| ci(n).replace('.', "[.]")).collect::<Vec<_>>().join("|")));
            p.push_str(&format!("  (require-all {g_sub} (regex #\"/{}/\"))\n", ci("hooks")));
            p.push_str(&format!("  (require-all {g_sub} (regex #\"/{}/\"))\n", ci("modules")));
            p.push_str(&format!("  (require-all {g_sub} (regex #\"/{}[.]{}$\"))\n", ci("config"), ci("worktree")));
            p.push_str(&format!("  (require-all {g_sub} (regex #\"^{}$\") (regex #\"/{}/{}$\"))\n", levels(d + 1), ci("info"), ci("attributes")));
            p.push_str(")\n");
        }
    }
    p.push_str("\n;; Reads: not the person's files (every user's, and other volumes), except these.\n(deny file-read* (subpath \"/Users\") (subpath \"/Volumes\") (subpath \"/Library/Keychains\"))\n(allow file-read*\n");
    let mut r: Vec<Option<String>> = s.read_roots().iter().map(|x| sub(x)).collect();
    r.extend(s.engine_files.iter().map(|x| lit(x)));
    r.extend(s.engine_files.iter().map(|x| sub(x)));
    p.push_str(&join(r));
    p.push_str(")\n;; Walking down to those folders: their metadata, not what is in them.\n(allow file-read-metadata\n");
    p.push_str(&join(s.ancestors().iter().map(|a| lit(a)).collect()));
    p.push_str(")\n\n;; Reaching other programs and the person's apps.\n");
    p.push_str("(deny lsopen)\n(deny appleevent-send)\n");
    p.push_str("(deny mach-lookup\n  (global-name \"com.apple.SecurityServer\")\n  (global-name \"com.apple.securityd\")\n  (global-name \"com.apple.pasteboard.1\")\n  (global-name \"com.apple.windowserver.active\")\n  (global-name \"com.apple.metadata.mds\")\n  (global-name \"com.apple.metadata.mds.index\")\n  (global-name \"com.apple.metadata.mds.legacy\")\n  (global-name \"com.apple.metadata.mdwrite\")\n)\n");
    p.push_str("(deny user-preference-write)\n(deny user-preference-read)\n(allow user-preference-read (preference-domain \"kCFPreferencesAnyApplication\") (preference-domain \"Apple Global Domain\") (preference-domain \".GlobalPreferences\"))\n");
    p.push_str(";; Sockets of other programs: anything under /Users except the engine's own, and the SSH and GPG agents wherever they listen.\n(deny network-outbound (remote unix-socket (subpath \"/Users\")))\n(allow network-outbound (remote unix-socket\n");
    let mut sock: Vec<Option<String>> = vec![sub(&s.project), sub(&s.davids)];
    sock.extend(s.temp.iter().map(|t| sub(t)));
    p.push_str(&join(sock));
    p.push_str("))\n(deny network-outbound (remote unix-socket\n  (regex #\"^/private/(var/run|tmp|var/tmp|var/folders/[^/]+/[^/]+/[^/]+)/com\\.apple\\.launchd\\.\")\n  (regex #\"/ssh-[^/]+/agent\\.[0-9]+$\")\n  (regex #\"/(S\\.gpg-agent[^/]*|S\\.keyboxd|agent\\.sock|ssh-agent\\.sock|ssh_auth_sock)$\")\n))\n");
    p
}

/// A path with symlinks resolved, also when its end doesn't exist yet (the longest existing part is resolved).
pub fn canonical(p: &Path) -> PathBuf {
    let mut rest: Vec<std::ffi::OsString> = Vec::new();
    let mut cur = p.to_path_buf();
    loop {
        if let Ok(c) = std::fs::canonicalize(&cur) {
            let mut out = c;
            for r in rest.iter().rev() {
                out.push(r);
            }
            return out;
        }
        match (cur.file_name().map(|f| f.to_os_string()), cur.parent().map(Path::to_path_buf)) {
            (Some(f), Some(par)) => {
                rest.push(f);
                cur = par;
            }
            _ => return p.to_path_buf(),
        }
    }
}

fn s(p: &Path) -> String {
    p.to_string_lossy().into_owned()
}

/// The first `major.minor` of a Blender bundle's `Info.plist` ("5.3.0" gives "5.3").
fn bundle_version(app: &Path) -> Option<String> {
    let text = std::fs::read_to_string(app.join("Contents/Info.plist")).ok()?;
    let at = text.find("<key>CFBundleShortVersionString</key>")?;
    let rest = &text[at..];
    let v = rest.split("<string>").nth(1)?.split("</string>").next()?.trim();
    let mut it = v.split('.');
    Some(format!("{}.{}", it.next()?, it.next()?))
}

impl Spec {
    /// The spec for an engine run of `project` with the engine at `bin`: every path canonical, Blender's install and
    /// versions found where the engine looks for them (`$BLENDER`, `/Applications`, `~/Applications`).
    pub fn discover(project: &Path, bin: &Path, home: &Path) -> Spec {
        let home = canonical(home);
        let davids = canonical(&home.join(".davids"));
        let mut engine_files = Vec::new();
        let bin_c = canonical(bin);
        if !bin_c.starts_with(&davids) {
            engine_files.push(s(&bin_c));
            // The add-on's folder next to a development build (`<binary>/../blender/...`, up to four folders up).
            let mut up = bin_c.parent().map(Path::to_path_buf);
            for _ in 0..4 {
                let Some(d) = up else { break };
                if d.join("blender").is_dir() {
                    engine_files.push(s(&d.join("blender")));
                    break;
                }
                up = d.parent().map(Path::to_path_buf);
            }
        }
        let mut apps: Vec<PathBuf> = Vec::new();
        if let Some(b) = std::env::var_os("BLENDER") {
            apps.push(PathBuf::from(b));
        }
        apps.push(PathBuf::from("/Applications/Blender.app"));
        apps.push(home.join("Applications/Blender.app"));
        let mut blender_apps = Vec::new();
        let mut blender_versions: Vec<String> = Vec::new();
        let mut installed_versions: Vec<String> = Vec::new();
        for a in apps {
            let app = a.ancestors().find(|p| p.extension().is_some_and(|e| e == "app")).map(Path::to_path_buf).unwrap_or(a);
            if !app.exists() {
                continue;
            }
            let c = canonical(&app);
            if let Some(v) = bundle_version(&c) {
                blender_versions.push(v.clone());
                installed_versions.push(v);
            }
            if c.starts_with("/Users") || c.starts_with("/Volumes") {
                blender_apps.push(s(&c));
            }
        }
        // Versions that already have a folder (older installs the person still uses are theirs, not ours to hide).
        if let Ok(rd) = std::fs::read_dir(home.join("Library/Application Support/Blender")) {
            for e in rd.flatten() {
                if let Some(n) = e.file_name().to_str().filter(|n| version_ok(n)) {
                    blender_versions.push(n.to_string());
                }
            }
        }
        blender_versions.sort();
        blender_versions.dedup();
        installed_versions.sort();
        installed_versions.dedup();
        let mut temp = vec!["/private/tmp".to_string(), "/private/var/tmp".to_string()];
        let t = canonical(&std::env::temp_dir());
        // `/private/var/folders/xx/yyyy/T`: the folder above holds this user's caches too (the GPU's shader cache).
        let user_dir = if t.starts_with("/private/var/folders") && t.file_name().is_some_and(|n| n == "T") { t.parent().map(Path::to_path_buf).unwrap_or(t.clone()) } else { t };
        temp.push(s(&user_dir));
        temp.sort();
        temp.dedup();
        let project = canonical(project);
        // The engine's own repository (see `prepare_repo`): marked by coool when it made or recognised it.
        let git_own = project.join(".git").is_dir() && project.join(".git").join(OWN_MARK).is_file();
        Spec { project: s(&project), home: s(&home), davids: s(&davids), engine_files, blender_apps, blender_versions, installed_versions, temp, git_own }
    }

    /// The folders the wall expects to exist (made by coool, outside the wall, before the engine starts): Blender
    /// creates them itself in a normal run, and may not inside the wall.
    pub fn precreate(&self) -> Vec<String> {
        let base = under(&self.app_support(), "Blender");
        let mut v: Vec<String> = self.installed_versions.iter().filter(|v| version_ok(v)).map(|ver| format!("{base}/{ver}/config")).collect();
        v.push(under(&self.home, "Library/Caches/Blender"));
        v.push(under(&self.home, ".cache/cycles"));
        v
    }

    /// Why this spec can't be turned into a profile (a path with a control character), if so.
    pub fn check(&self) -> Result<(), String> {
        for p in self.write_roots().iter().chain(self.read_roots().iter()).chain(self.engine_files.iter()) {
            if sb_str(p).is_none() {
                return Err(format!("the path {:?} can't be used (it isn't absolute or has a control character)", p));
            }
        }
        Ok(())
    }
}

impl Spec {
    /// A spec without looking at the disk beyond the temp folders: for the judge's path rules.
    pub fn light(project: &str, home: &str) -> Spec {
        let mut temp = vec!["/tmp".to_string(), "/private/tmp".to_string(), "/var/tmp".to_string(), "/private/var/tmp".to_string()];
        temp.push(s(&canonical(&std::env::temp_dir())));
        temp.push(s(&std::env::temp_dir()));
        temp.sort();
        temp.dedup();
        let home = home.trim_end_matches('/').to_string();
        // The engine's own repository (its `.gitignore` is writable): the same marker `discover` reads.
        let git_own = Path::new(project).join(".git").is_dir() && Path::new(project).join(".git").join(OWN_MARK).is_file();
        Spec { project: project.to_string(), davids: format!("{home}/.davids"), home, blender_versions: vec![], installed_versions: vec![], engine_files: vec![], blender_apps: vec![], temp, git_own }
    }
}

static OFF: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(cfg!(test));

/// Turns the wall off (self-test and tests with stand-in engines only) or on.
pub fn set_off(off: bool) {
    OFF.store(off, std::sync::atomic::Ordering::SeqCst);
}

pub fn is_off() -> bool {
    OFF.load(std::sync::atomic::Ordering::SeqCst)
}

/// The environment the engine starts with: the parent's, without anything that could carry a secret or reach the
/// person's session (API keys and tokens, the SSH agent, cloud credentials). The engine and Blender need little:
/// a search path, the home folder, locale, the temp folder, proxies and certificates for the network, and their
/// own settings. `GIT_CONFIG_GLOBAL=/dev/null`: git must not read the person's `~/.gitconfig` (the wall hides it).
pub fn env(parent: impl Iterator<Item = (OsString, OsString)>) -> Vec<(OsString, OsString)> {
    const EXACT: &[&str] = &["PATH", "HOME", "USER", "LOGNAME", "SHELL", "LANG", "TMPDIR", "TERM", "TZ", "__CF_USER_TEXT_ENCODING", "BLENDER", "NO_PROXY", "no_proxy", "HTTP_PROXY", "http_proxy", "HTTPS_PROXY", "https_proxy", "ALL_PROXY", "all_proxy", "SSL_CERT_FILE", "SSL_CERT_DIR", "REQUESTS_CA_BUNDLE", "COOOL_DAVIDS_BIN"];
    const PREFIX: &[&str] = &["LC_", "DAVIDS_", "BLENDER_", "FAKE_DAVIDS_"];
    let mut out: Vec<(OsString, OsString)> = parent
        .filter(|(k, _)| {
            let k = k.to_string_lossy();
            EXACT.contains(&k.as_ref()) || PREFIX.iter().any(|p| k.starts_with(p))
        })
        .collect();
    out.retain(|(k, _)| !k.to_string_lossy().starts_with("GIT_"));
    // Git inside the wall: not the person's configuration, no hooks and no fsmonitor program (whatever a repository
    // names), nothing asked.
    for (k, v) in [
        ("GIT_CONFIG_GLOBAL", "/dev/null"),
        ("GIT_CONFIG_NOSYSTEM", "1"),
        ("GIT_TERMINAL_PROMPT", "0"),
        ("GIT_CONFIG_COUNT", "2"),
        ("GIT_CONFIG_KEY_0", "core.hooksPath"),
        ("GIT_CONFIG_VALUE_0", "/dev/null"),
        ("GIT_CONFIG_KEY_1", "core.fsmonitor"),
        ("GIT_CONFIG_VALUE_1", "false"),
    ] {
        out.push((k.into(), v.into()));
    }
    out
}

/// The command that runs `bin args…` inside the wall: `sandbox-exec -p <profile> bin args…`.
pub fn wrap(spec: &Spec, bin: &Path, args: &[&str]) -> (PathBuf, Vec<OsString>) {
    let mut a: Vec<OsString> = vec!["-p".into(), profile(spec).into(), bin.as_os_str().to_os_string()];
    a.extend(args.iter().map(OsString::from));
    (PathBuf::from(SANDBOX_EXEC), a)
}

/// Whether `abs` (absolute, canonical or as a script spells it) may be written by a script: in the project's data
/// folders, `~/.davids`, a temp folder, or by name at the top of the project (the `.blend`, the docs); not where code
/// is run from, and never `.git` or git's instruction files. The judge's routing and the guard use the same answer
/// (the guard's rules are sent from here).
pub fn write_ok(abs: &str, spec: &Spec) -> bool {
    let inside = |root: &str| {
        let r = root.trim_end_matches('/');
        !r.is_empty() && (abs == r || abs.starts_with(&format!("{r}/")))
    };
    if spec.code_places().iter().any(|r| inside(r)) || is_note_path(abs, &spec.project) {
        return false;
    }
    let (dir, name) = abs.rsplit_once('/').unwrap_or(("", abs));
    if inside(&spec.project) && abs.split('/').any(is_git_name) {
        return false;
    }
    if spec.script_roots().iter().any(|r| inside(r)) {
        return true;
    }
    dir == spec.project.trim_end_matches('/') && (spec.top_names().contains(&name) || is_blend_name(name))
}

/// The marker coool leaves inside a repository it made (or recognised as the engine's own).
pub const OWN_MARK: &str = "coool-engine-repo";

/// What [`prepare_repo`] found.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Repo {
    /// The project's own `.git`, made by coool or by an earlier engine run: the engine keeps its history in it.
    Own,
    /// A repository of the person's (the folder is a repository's root, or a worktree or submodule): the engine only
    /// reads it, so its history can't be changed from inside the wall. The engine keeps its own history privately in
    /// `.davids/history.git` (a bare repository, tracking only the 3D parts), which coool never runs git in.
    Theirs,
}

fn plain_git(project: &Path, git: &Path, args: &[&str]) -> std::io::Result<std::process::Output> {
    // Nothing from the person's configuration (no hooks, no fsmonitor, no templates), nothing asked.
    std::process::Command::new(git)
        .arg("-c")
        .arg("core.fsmonitor=false")
        .arg("-c")
        .arg("core.hooksPath=/dev/null")
        .arg("-C")
        .arg(project)
        .args(args)
        .env_clear()
        .env("PATH", "/usr/bin:/bin:/usr/local/bin:/opt/homebrew/bin")
        .env("HOME", "/var/empty")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_OPTIONAL_LOCKS", "0")
        .env("GIT_TERMINAL_PROMPT", "0")
        .stdin(std::process::Stdio::null())
        .output()
}

/// Settles the project's git before the engine starts, outside the wall (coool's own plain git, which is not under
/// the wall's limits, so what the engine can't do for itself is done here):
/// - no `.git`: `git init -b main`, an emptied hooks folder, the two settings the engine's history wants
///   (`core.compression 0`, `core.bigFileThreshold 1m`), and the marker. It is made even inside someone's repository
///   (a nested repository of its own; the outer one is never touched).
/// - a `.git` folder that has the marker, or whose first commit is the engine's "Project created": the engine's own.
/// - anything else (a person's repository, a `.git` file of a worktree or submodule): [`Repo::Theirs`].
pub fn prepare_repo(project: &Path, git: &Path) -> Result<Repo, String> {
    let dot = project.join(".git");
    match std::fs::symlink_metadata(&dot) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            let o = plain_git(project, git, &["init", "-q", "-b", "main"]).map_err(|e| format!("git init: {e}"))?;
            if !o.status.success() {
                return Err(format!("git init: {}", String::from_utf8_lossy(&o.stderr).trim()));
            }
            if let Ok(rd) = std::fs::read_dir(dot.join("hooks")) {
                for f in rd.flatten() {
                    let _ = std::fs::remove_file(f.path());
                }
            }
            for (k, v) in [("core.compression", "0"), ("core.bigFileThreshold", "1m")] {
                let o = plain_git(project, git, &["config", k, v]).map_err(|e| format!("git config: {e}"))?;
                if !o.status.success() {
                    return Err(format!("git config {k}: {}", String::from_utf8_lossy(&o.stderr).trim()));
                }
            }
            std::fs::write(dot.join(OWN_MARK), "made by coool for the 3D engine\n").map_err(|e| format!("git marker: {e}"))?;
            Ok(Repo::Own)
        }
        Err(e) => Err(format!(".git: {e}")),
        Ok(m) if m.is_dir() => {
            if dot.join(OWN_MARK).is_file() {
                return Ok(Repo::Own);
            }
            // A repository an earlier engine run made (before coool did): its first commit says so.
            let first = plain_git(project, git, &["log", "--max-parents=0", "--format=%s", "-n", "5", "HEAD"]).ok().filter(|o| o.status.success()).map(|o| String::from_utf8_lossy(&o.stdout).into_owned()).unwrap_or_default();
            if first.lines().any(|l| l.trim() == "Project created") {
                std::fs::write(dot.join(OWN_MARK), "made by the 3D engine; recognised by coool\n").map_err(|e| format!("git marker: {e}"))?;
                // The engine's repository from before: its hooks are gone and its settings are its own, but a folder of
                // someone else's can name the same first commit, so the settings are checked for programs.
                let cfg = std::fs::read_to_string(dot.join("config")).unwrap_or_default().to_lowercase();
                let hooks = std::fs::read_dir(dot.join("hooks")).map(|rd| rd.flatten().any(|f| !f.file_name().to_string_lossy().ends_with(".sample"))).unwrap_or(false);
                if hooks || ["fsmonitor", "hookspath", "sshcommand", "editor", "pager", "askpass", "textconv", "[filter", "[diff", "[merge", "[alias", "[credential", "[include"].iter().any(|k| cfg.contains(k)) {
                    let _ = std::fs::remove_file(dot.join(OWN_MARK));
                    return Ok(Repo::Theirs);
                }
                return Ok(Repo::Own);
            }
            Ok(Repo::Theirs)
        }
        Ok(_) => Ok(Repo::Theirs),
    }
}

/// The git on `PATH` (a plain search; None when there is none).
pub fn find_git() -> Option<PathBuf> {
    let path = std::env::var_os("PATH")?;
    let mut dirs: Vec<PathBuf> = std::env::split_paths(&path).collect();
    dirs.extend(["/usr/bin", "/opt/homebrew/bin", "/usr/local/bin"].iter().map(PathBuf::from));
    dirs.into_iter().map(|d| d.join("git")).find(|p| p.is_file())
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    fn spec() -> Spec {
        Spec {
            project: "/Users/dev/Desktop/house".into(),
            home: "/Users/dev".into(),
            davids: "/Users/dev/.davids".into(),
            engine_files: vec![],
            blender_apps: vec![],
            blender_versions: vec!["5.3".into()],
            installed_versions: vec!["5.3".into()],
            temp: vec!["/private/tmp".into(), "/private/var/tmp".into(), "/private/var/folders/r3/abc".into()],
            git_own: true,
        }
    }

    /// The top-level forms of a profile and every string literal in it, read the way SBPL reads them (strings with
    /// escapes, `#"regex"`, comments): proves nothing a path says can end its string and add a rule.
    fn forms(p: &str) -> (Vec<String>, Vec<String>) {
        let (f, s, _) = forms3(p);
        (f, s)
    }

    /// [`forms`] with each form's own strings too.
    pub(crate) fn forms3(p: &str) -> (Vec<String>, Vec<String>, Vec<Vec<String>>) {
        let (mut forms, mut strings) = (Vec::new(), Vec::new());
        let (mut per, mut cur_s): (Vec<Vec<String>>, Vec<String>) = (Vec::new(), Vec::new());
        let (mut depth, mut cur) = (0usize, String::new());
        let mut it = p.chars().peekable();
        while let Some(c) = it.next() {
            match c {
                ';' if depth == 0 || true => {
                    // a comment runs to the end of the line (outside strings, which are consumed below)
                    for d in it.by_ref() {
                        if d == '\n' {
                            break;
                        }
                    }
                    continue;
                }
                '#' if it.peek() == Some(&'"') => {
                    it.next();
                    let mut st = String::new();
                    for d in it.by_ref() {
                        if d == '"' {
                            break;
                        }
                        st.push(d);
                    }
                    cur.push_str("#\"RE\"");
                    strings.push(format!("re:{st}"));
                    cur_s.push(format!("re:{st}"));
                    continue;
                }
                '"' => {
                    let mut st = String::new();
                    while let Some(d) = it.next() {
                        match d {
                            '\\' => st.push(it.next().unwrap()),
                            '"' => break,
                            d => st.push(d),
                        }
                    }
                    cur.push_str("\"S\"");
                    strings.push(st.clone());
                    cur_s.push(st);
                    continue;
                }
                '(' => {
                    depth += 1;
                    cur.push('(');
                }
                ')' => {
                    assert!(depth > 0, "unbalanced");
                    depth -= 1;
                    cur.push(')');
                    if depth == 0 {
                        forms.push(std::mem::take(&mut cur).split_whitespace().collect::<Vec<_>>().join(" "));
                        per.push(std::mem::take(&mut cur_s));
                    }
                }
                c => cur.push(c),
            }
        }
        assert_eq!(depth, 0, "unbalanced");
        (forms, strings, per)
    }

    #[test]
    fn the_profile_has_the_shape_the_wall_promises() {
        let p = profile(&spec());
        let (forms, strings) = forms(&p);
        assert_eq!(forms[0], "(version 1)");
        assert_eq!(forms[1], "(allow default)");
        // Writes are denied first, then allowed in one list, then taken away from where code runs.
        let at = |needle: &str| forms.iter().position(|f| f.starts_with(needle)).unwrap_or_else(|| panic!("no {needle}"));
        assert_eq!(forms[at("(deny file-write*")], "(deny file-write*)");
        assert!(at("(deny file-write*)") < at("(allow file-write*") && at("(allow file-write*") < at("(deny file-write* (subpath"));
        assert!(at("(deny file-read*") < at("(allow file-read*") && at("(allow file-read*") < at("(allow file-read-metadata"));
        for must in ["(deny lsopen)", "(deny appleevent-send)", "(deny user-preference-write)", "(deny user-preference-read)"] {
            assert!(forms.iter().any(|f| f == must), "{must}");
        }
        // The roots, and only the roots.
        for ok in ["/Users/dev/Desktop/house/exports", "/Users/dev/Desktop/house/textures", "/Users/dev/Desktop/house/renders", "/Users/dev/Desktop/house/refs", "/Users/dev/Desktop/house/.davids", "/Users/dev/Desktop/house/scene.json", "/Users/dev/Desktop/house/.git", "/Users/dev/.davids", "/Users/dev/Library/Application Support/Blender/5.3/config", "/Users/dev/Library/Application Support/Blender/5.3/datafiles", "/Users/dev/Library/Caches/Blender", "/Users/dev/.cache/cycles", "/private/tmp", "/private/var/folders/r3/abc"] {
            assert!(strings.iter().any(|x| x == ok), "{ok}");
        }
        let w = &forms[at("(allow file-write*")];
        assert!(w.contains("/dev/null") || strings.iter().any(|x| x == "/dev/null"));
        // What stays out: the home folder itself, Desktop, Documents, secrets, Blender's scripts and extensions.
        let (fs, _, per) = forms3(&p);
        for (i, f) in fs.iter().enumerate() {
            if f.starts_with("(allow file-write*") || f.starts_with("(allow file-read* ") {
                for no in ["/Users/dev", "/Users/dev/Desktop", "/Users/dev/Documents", "/Users/dev/.ssh", "/Users/dev/Library", "/Users/dev/Library/Application Support/Blender/5.3/scripts", "/Users/dev/Library/Application Support/Blender/5.3/extensions", "/Users/dev/Library/Keychains", "/Users", "/Volumes", "/"] {
                    assert!(!per[i].iter().any(|x| x == no), "{no} is allowed by {}", &f[..22]);
                }
            }
        }
        // Where code is run from is denied for writing, after the allow.
        let deny_code = &forms[forms.iter().position(|f| f.starts_with("(deny file-write* (subpath")).unwrap()];
        assert!(deny_code.matches("(subpath").count() >= 4, "{deny_code}");
        for code in ["/Users/dev/.davids/bin", "/Users/dev/.davids/blender", "/Users/dev/Library/Application Support/Blender/5.3/scripts"] {
            assert!(strings.iter().any(|x| x == code), "{code}");
        }
        // Reads: /Users and /Volumes denied, the allowlist after it, the parents' metadata only.
        let deny_read = &forms[at("(deny file-read*")];
        assert!(deny_read.matches("(subpath").count() >= 2);
        let meta = &forms[at("(allow file-read-metadata")];
        assert!(meta.contains("(literal") && !meta.contains("(subpath"), "{meta}");
        assert!(strings.iter().any(|x| x == "/Users/dev/Library/Application Support"));
    }

    #[test]
    fn a_project_path_can_not_add_a_rule() {
        let nasty = [
            "/Users/dev/My \"house\")(allow file-read* (subpath \"/Users\"))(\"",
            "/Users/dev/back\\slash\\\"end",
            "/Users/dev/paren) (allow default) (",
            "/Users/dev/semi;colon \"x\" ;(allow file-write* (subpath \"/\"))",
            "/Users/dev/uni\u{e9}\u{4e2d}\u{1f600}",
            "/Users/dev/#\"regex\"",
        ];
        let base = forms(&profile(&spec())).0;
        for n in nasty {
            let mut sp = spec();
            sp.project = n.into();
            let p = profile(&sp);
            let (f, strings) = forms(&p);
            // The same forms as for the plain project, and the path only ever inside string literals, whole.
            assert_eq!(f.len(), base.len(), "{n}");
            // (The parents' metadata list is as long as the path is deep, so it is compared by its start.)
            let head = |x: &String| x.split_whitespace().take(2).collect::<Vec<_>>().join(" ");
            assert_eq!(f.iter().map(head).collect::<Vec<_>>(), base.iter().map(head).collect::<Vec<_>>(), "{n}: forms changed");
            assert!(f.iter().zip(base.iter()).all(|(a, b)| a == b || a.starts_with("(allow file-read-metadata")), "{n}: a form changed");
            assert!(strings.iter().any(|x| x == n), "{n}: the path must be one whole string");
            assert!(sp.check().is_ok());
        }
        // A control character can't be written at all: the path is left out (stays denied) and `check` says so.
        let mut sp = spec();
        sp.project = "/Users/dev/a\nb".into();
        assert!(sp.check().is_err());
        let p = profile(&sp);
        assert!(!p.contains("a\nb") && forms(&p).1.iter().all(|x| !x.contains("a\nb")));
        assert_eq!(sb_str("relative/path"), None);
        assert_eq!(sb_str("/a\u{0}b"), None);
        assert_eq!(sb_str("/a\"b").as_deref(), Some("\"/a\\\"b\""));
    }

    #[test]
    fn symlinks_are_resolved_and_missing_ends_kept() {
        let dir = std::env::temp_dir().join(format!("coool-wall-{}", std::process::id()));
        let real = dir.join("real");
        std::fs::create_dir_all(&real).unwrap();
        std::os::unix::fs::symlink(&real, dir.join("link")).unwrap();
        let c = canonical(&dir.join("link/sub/not-yet"));
        assert_eq!(c, canonical(&dir).join("real/sub/not-yet"));
        // /tmp is /private/tmp
        assert_eq!(canonical(Path::new("/tmp/x/y")), PathBuf::from("/private/tmp/x/y"));
        let sp = Spec::discover(&dir.join("link"), Path::new("/Users/dev/.davids/bin/davids"), Path::new("/Users/dev"));
        assert_eq!(sp.project, s(&canonical(&dir).join("real")));
        assert!(sp.temp.contains(&"/private/tmp".to_string()));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_environment_carries_no_secrets() {
        let parent: Vec<(OsString, OsString)> = [
            ("PATH", "/usr/bin"), ("HOME", "/Users/dev"), ("LANG", "en_US.UTF-8"), ("LC_ALL", "C"), ("TMPDIR", "/var/folders/x/T/"), ("HTTPS_PROXY", "http://p:1"),
            ("ANTHROPIC_API_KEY", "sk-ant-x"), ("OPENAI_API_KEY", "sk-x"), ("GITHUB_TOKEN", "ghp_x"), ("AWS_SECRET_ACCESS_KEY", "x"), ("SSH_AUTH_SOCK", "/var/run/com.apple.launchd.X/Listeners"),
            ("CLAUDE_CODE_OAUTH_TOKEN", "x"), ("GIT_CONFIG_GLOBAL", "/Users/dev/.gitconfig"), ("DAVIDS_VIEW_PAGE", "/p.html"), ("NPM_TOKEN", "x"),
        ]
        .iter()
        .map(|(k, v)| (OsString::from(k), OsString::from(v)))
        .collect();
        let out = env(parent.into_iter());
        let keys: Vec<String> = out.iter().map(|(k, _)| k.to_string_lossy().into_owned()).collect();
        for k in ["PATH", "HOME", "LANG", "LC_ALL", "TMPDIR", "HTTPS_PROXY", "DAVIDS_VIEW_PAGE", "GIT_CONFIG_GLOBAL"] {
            assert!(keys.contains(&k.to_string()), "{k}");
        }
        for k in ["ANTHROPIC_API_KEY", "OPENAI_API_KEY", "GITHUB_TOKEN", "AWS_SECRET_ACCESS_KEY", "SSH_AUTH_SOCK", "CLAUDE_CODE_OAUTH_TOKEN", "NPM_TOKEN"] {
            assert!(!keys.contains(&k.to_string()), "{k}");
        }
        assert_eq!(out.iter().find(|(k, _)| k == "GIT_CONFIG_GLOBAL").unwrap().1, "/dev/null");
    }

    #[test]
    fn one_answer_for_where_a_script_may_write() {
        let sp = spec();
        for ok in ["/Users/dev/Desktop/house/exports/a.glb", "/Users/dev/Desktop/house/textures/a/b.png", "/Users/dev/Desktop/house/renders/r.png", "/Users/dev/Desktop/house/refs/x", "/Users/dev/Desktop/house/.davids/bakes/x", "/Users/dev/Desktop/house/house.blend", "/Users/dev/Desktop/house/house.blend1", "/Users/dev/Desktop/house/house.blend@", "/Users/dev/Desktop/house/PROJECT.md", "/Users/dev/Desktop/house/project.json", "/Users/dev/Desktop/house/scene.json", "/Users/dev/Desktop/house/.gitignore", "/private/tmp/x", "/Users/dev/.davids/cache/x"] {
            assert!(write_ok(ok, &sp), "{ok}");
        }
        for no in ["/Users/dev/Desktop/house/evil.py", "/Users/dev/Desktop/house/package.json", "/Users/dev/Desktop/house/Makefile", "/Users/dev/Desktop/house/.mcp.json", "/Users/dev/Desktop/house/.vscode/tasks.json", "/Users/dev/Desktop/house/src/x.rs", "/Users/dev/Desktop/house/.git/hooks/pre-commit", "/Users/dev/Desktop/house/.git/config", "/Users/dev/Desktop/house/.GIT/config", "/Users/dev/Desktop/house/.gitattributes", "/Users/dev/Desktop/house/.GitAttributes", "/Users/dev/Desktop/house/exports/.gitattributes", "/Users/dev/Desktop/house/exports/.git/config", "/Users/dev/Desktop/house/sub/x.blend", "/Users/dev/Desktop/house/.blend", "/Users/dev/Desktop/house/x.blend.py", "/Users/dev/Desktop/house/.claude/settings.json", "/Users/dev/Desktop/house", "/Users/dev/Desktop/house/CLAUDE.md", "/Users/dev/Desktop/house/AGENTS.md", "/Users/dev/Desktop/house/skills/a/SKILL.md", "/Users/dev/Desktop/house/skills",
            "/Users/dev/Desktop/house2/a", "/Users/dev/Desktop/a", "/Users/dev/.ssh/x", "/Users/dev/.davids/bin/davids", "/Users/dev/.davids/blender/davids_bridge/a.py",
            "/Users/dev/Library/Application Support/Blender/5.3/scripts/startup/x.py", "/Users/dev/Library/Application Support/Blender/5.3/extensions/x.py", "/Users/dev/Library/Application Support/Blender/5.3/config/userpref.blend", "/Applications/x", "/Users/dev"] {
            assert!(!write_ok(no, &sp), "{no}");
        }
        // Everything the judge lets a script write is something the profile allows.
        let (_, strings) = forms(&profile(&sp));
        for r in sp.script_roots() {
            assert!(strings.contains(&r), "{r}");
            assert!(sp.write_roots().contains(&r));
        }
        // ...and the top-level names, from the same lists.
        for f in sp.top_files() {
            assert!(strings.contains(&f), "{f}");
        }
        let l = Spec::light("/Users/dev/Desktop/house", "/Users/dev");
        assert!(write_ok("/tmp/x", &l) && write_ok("/private/tmp/x", &l) && write_ok("/Users/dev/.davids/a", &l) && !write_ok("/Users/dev/.davids/bin/x", &l) && !write_ok("/Users/dev/Desktop/a", &l));
        assert_eq!(l.data_dirs(), sp.data_dirs());
    }

    #[test]
    fn instruction_files_are_never_writable() {
        let dir = canonical(&std::env::temp_dir().join(format!("coool-wall-notes-{}", std::process::id())));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let (p, home) = (dir.to_string_lossy().into_owned(), "/Users/dev");
        // A new project (none of them exist) and one where they exist: the same answer, read-only, in any letter case.
        for round in 0..2 {
            if round == 1 {
                std::fs::write(dir.join("CLAUDE.md"), "# x\n").unwrap();
                std::fs::create_dir_all(dir.join("skills/a")).unwrap();
            }
            let sp = Spec::light(&p, home);
            for f in ["CLAUDE.md", "AGENTS.md", "claude.md", "Agents.MD", "skills", "skills/a/SKILL.md", "skills/new.md", "skills/project-x/SKILL.md", "SKILLS/project-x/SKILL.md", "Skills"] {
                assert!(!write_ok(&format!("{p}/{f}"), &sp), "round {round}: {f}");
            }
            assert!(write_ok(&format!("{p}/PROJECT.md"), &sp) && write_ok(&format!("{p}/HISTORY.md"), &sp) && write_ok(&format!("{p}/exports/a.glb"), &sp));
            // Names that only start like one of them are not one of them (and not writable either: not the engine's).
            assert!(!is_note_path(&format!("{p}/skillset/x"), &p) && !is_note_path(&format!("{p}/CLAUDE.md.bak"), &p) && is_note_path(&format!("{p}/SKILLS/x"), &p));
        }
        // In the profile: the literal paths and the any-case pattern, in the list that is denied after the allows,
        // and in the guard's `nowrite` (the same `code_places`).
        let sp = spec();
        let (forms_, strings) = forms(&profile(&sp));
        for n in ["/Users/dev/Desktop/house/CLAUDE.md", "/Users/dev/Desktop/house/AGENTS.md", "/Users/dev/Desktop/house/skills"] {
            assert!(strings.iter().any(|x| x == n), "{n}");
            assert!(sp.code_places().iter().any(|c| c == n), "{n}");
        }
        let deny = forms_.iter().position(|f| f.starts_with("(deny file-write* (subpath")).unwrap();
        assert!(strings.iter().any(|x| x.starts_with("re:^(/[^/]+)(/[^/]+)(/[^/]+)(/[^/]+)/([cC][lL][aA][uU][dD][eE][.][mM][dD]|")), "{strings:?}");
        assert!(forms_[deny].matches("(regex").count() >= 2);
        // The stock text coool copies into projects comes from the add-on folder, which stays read-only.
        assert!(sp.code_places().contains(&"/Users/dev/.davids/blender".to_string()));
        assert!(!write_ok("/Users/dev/.davids/blender/davids_bridge/templates/AGENTS.md", &sp) && !write_ok("/Users/dev/.davids/blender/davids_bridge/skills/blender-modelling/SKILL.md", &sp));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn gitignore_is_the_engines_only_in_its_own_repository() {
        // A person's repository (no marker): read-only, in the profile too.
        let mut theirs = spec();
        theirs.git_own = false;
        assert!(!write_ok("/Users/dev/Desktop/house/.gitignore", &theirs));
        assert!(!forms(&profile(&theirs)).1.iter().any(|x| x == "/Users/dev/Desktop/house/.gitignore"));
        assert!(write_ok("/Users/dev/Desktop/house/scene.json", &theirs));
        // The engine's own (coool's marker): writable.
        let own = spec();
        assert!(write_ok("/Users/dev/Desktop/house/.gitignore", &own));
        assert!(forms(&profile(&own)).1.iter().any(|x| x == "/Users/dev/Desktop/house/.gitignore"));
        // The judge's light spec reads the marker as `discover` does.
        let dir = canonical(&std::env::temp_dir().join(format!("coool-wall-gi-{}", std::process::id())));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join(".git")).unwrap();
        let p = dir.to_string_lossy().into_owned();
        assert!(!Spec::light(&p, "/Users/dev").git_own && !Spec::light(&p, "/Users/dev").top_names().contains(&".gitignore"));
        std::fs::write(dir.join(".git").join(OWN_MARK), "x").unwrap();
        assert!(Spec::light(&p, "/Users/dev").git_own && Spec::light(&p, "/Users/dev").top_names().contains(&".gitignore"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn blend_names_and_git_names() {
        for ok in ["a.blend", "a.blend1", "a.blend12", "a.blend@", "my house.blend", "x.y.blend"] {
            assert!(is_blend_name(ok), "{ok}");
        }
        for no in [".blend", "a.blend.py", "a.blendx", "a.py", "blend", "a.blend~", "a.blend1x", ""] {
            assert!(!is_blend_name(no), "{no}");
        }
        for ok in [".git", ".GIT", ".gitattributes", ".GitModules"] {
            assert!(is_git_name(ok), "{ok}");
        }
        assert!(!is_git_name(".gitignore") && !is_git_name("git"));
    }

    #[test]
    fn the_env_hardens_git() {
        let out = env(vec![(OsString::from("PATH"), OsString::from("/usr/bin")), (OsString::from("GIT_DIR"), OsString::from("/x")), (OsString::from("GIT_SSH_COMMAND"), OsString::from("evil"))].into_iter());
        let get = |k: &str| out.iter().find(|(a, _)| a == k).map(|(_, v)| v.to_string_lossy().into_owned());
        assert_eq!(get("GIT_DIR"), None);
        assert_eq!(get("GIT_SSH_COMMAND"), None);
        assert_eq!(get("GIT_CONFIG_KEY_0").as_deref(), Some("core.hooksPath"));
        assert_eq!(get("GIT_CONFIG_KEY_1").as_deref(), Some("core.fsmonitor"));
        assert_eq!(get("GIT_CONFIG_NOSYSTEM").as_deref(), Some("1"));
    }

    fn git_in(dir: &Path, args: &[&str]) -> String {
        let o = std::process::Command::new("git").arg("-C").arg(dir).args(["-c", "user.name=t", "-c", "user.email=t@t"]).args(args).env("GIT_CONFIG_GLOBAL", "/dev/null").output().unwrap();
        assert!(o.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&o.stderr));
        String::from_utf8_lossy(&o.stdout).into_owned()
    }

    /// Which repository the engine gets: its own (made here, plainly, outside the wall), or the person's (read only).
    #[test]
    #[cfg(target_os = "macos")]
    fn the_project_git_is_settled_before_the_engine_starts() {
        let Some(git) = find_git() else { return };
        let base = canonical(&std::env::temp_dir().join(format!("coool-wall-git-{}", std::process::id())));
        let _ = std::fs::remove_dir_all(&base);
        // 1. No repository: coool makes one, with the engine's settings, an empty hooks folder and the marker.
        let fresh = base.join("fresh");
        std::fs::create_dir_all(&fresh).unwrap();
        assert_eq!(prepare_repo(&fresh, &git), Ok(Repo::Own));
        let cfg = std::fs::read_to_string(fresh.join(".git/config")).unwrap();
        assert!(cfg.contains("compression = 0") && cfg.to_lowercase().contains("bigfilethreshold = 1m"), "{cfg}");
        assert!(std::fs::read_dir(fresh.join(".git/hooks")).map(|d| d.count()).unwrap_or(0) == 0, "hooks not emptied");
        assert!(fresh.join(".git").join(OWN_MARK).is_file());
        assert_eq!(git_in(&fresh, &["symbolic-ref", "--short", "HEAD"]).trim(), "main");
        assert_eq!(prepare_repo(&fresh, &git), Ok(Repo::Own), "idempotent");
        // 2. Inside someone's repository (no `.git` of its own): a nested repository of its own; the outer is untouched.
        let outer = base.join("outer");
        std::fs::create_dir_all(outer.join("chat")).unwrap();
        git_in(&outer, &["init", "-q", "-b", "main"]);
        std::fs::write(outer.join("a.txt"), "a").unwrap();
        git_in(&outer, &["add", "-A"]);
        git_in(&outer, &["commit", "-q", "-m", "mine"]);
        let before = (std::fs::read(outer.join(".git/config")).unwrap(), git_in(&outer, &["log", "--format=%H"]));
        assert_eq!(prepare_repo(&outer.join("chat"), &git), Ok(Repo::Own));
        assert!(outer.join("chat/.git").is_dir());
        assert_eq!((std::fs::read(outer.join(".git/config")).unwrap(), git_in(&outer, &["log", "--format=%H"])), before);
        // 3. The root of the person's repository: theirs (read only for the engine), nothing changed, no marker.
        assert_eq!(prepare_repo(&outer, &git), Ok(Repo::Theirs));
        assert!(!outer.join(".git").join(OWN_MARK).exists());
        assert_eq!(std::fs::read(outer.join(".git/config")).unwrap(), before.0);
        // 4. A `.git` FILE (a worktree or a submodule): theirs.
        let wt = base.join("wt");
        std::fs::create_dir_all(&wt).unwrap();
        std::fs::write(wt.join(".git"), format!("gitdir: {}/.git/worktrees/wt\n", outer.display())).unwrap();
        assert_eq!(prepare_repo(&wt, &git), Ok(Repo::Theirs));
        // 5. A repository an earlier engine run made (first commit "Project created"): recognised and marked...
        let old = base.join("old");
        std::fs::create_dir_all(&old).unwrap();
        git_in(&old, &["init", "-q", "-b", "main"]);
        std::fs::write(old.join("a"), "a").unwrap();
        git_in(&old, &["add", "-A"]);
        git_in(&old, &["commit", "-q", "-m", "Project created"]);
        assert_eq!(prepare_repo(&old, &git), Ok(Repo::Own));
        assert!(old.join(".git").join(OWN_MARK).is_file());
        // 6. ...unless its settings or hooks name a program (a folder someone made to look like it).
        for (n, setup) in [("fsm", "config core.fsmonitor 'touch x'"), ("ssh", "config core.sshCommand 'touch x'"), ("hook", "")] {
            let d = base.join(n);
            std::fs::create_dir_all(&d).unwrap();
            git_in(&d, &["init", "-q", "-b", "main"]);
            std::fs::write(d.join("a"), "a").unwrap();
            git_in(&d, &["add", "-A"]);
            git_in(&d, &["commit", "-q", "-m", "Project created"]);
            if !setup.is_empty() {
                let a: Vec<&str> = setup.split(' ').map(|x| x.trim_matches('\'')).collect();
                git_in(&d, &[a[0], a[1], &setup[a[0].len() + a[1].len() + 2..].trim_matches('\'')]);
            } else {
                std::fs::write(d.join(".git/hooks/pre-commit"), "#!/bin/sh\n").unwrap();
            }
            assert_eq!(prepare_repo(&d, &git), Ok(Repo::Theirs), "{n}");
            assert!(!d.join(".git").join(OWN_MARK).exists(), "{n}");
        }
        let _ = std::fs::remove_dir_all(&base);
    }

    /// The profile loads in the real sandbox and does what it says, with the nasty project path (macOS only).
    #[test]
    #[cfg(target_os = "macos")]
    fn the_real_sandbox_takes_the_profile() {
        let base = canonical(&std::env::temp_dir().join(format!("coool wall \"x\") (y) {}", std::process::id())));
        let project = base.join("pro\"j)(allow file-write* (subpath \"/\"))(\"");
        std::fs::create_dir_all(&project).unwrap();
        let outside = base.join("outside");
        std::fs::create_dir_all(&outside).unwrap();
        let mut sp = Spec::discover(&project, Path::new("/Users/dev/.davids/bin/davids"), &dirs_home());
        // The sandbox's own temp folder is allowed; only the project is of interest here, so keep it alone.
        sp.temp = vec![];
        let run = |script: &str| {
            let (prog, args) = wrap(&sp, Path::new("/bin/sh"), &["-c", script]);
            std::process::Command::new(prog).args(args).output().unwrap()
        };
        std::fs::create_dir_all(project.join("exports")).unwrap();
        let inside = run(&format!("echo ok > '{}/exports/in.txt' && echo ok > '{}/a.blend' && echo ok > '{}/a.blend1'", project.display(), project.display(), project.display()));
        assert!(inside.status.success(), "{}", String::from_utf8_lossy(&inside.stderr));
        assert_eq!(std::fs::read_to_string(project.join("exports/in.txt")).unwrap().trim(), "ok");
        // The project's top level is read-only except for the .blend and the named files.
        // ...and the agent's instructions can't be created even while none exist (any case), nor a person's
        // `.gitignore` (this folder has no repository of the engine's own).
        for bad in ["evil.py", "package.json", "Makefile", "x.blend.sh", "CLAUDE.md", "claude.md", "AGENTS.md", "Agents.md", ".gitignore"] {
            let o = run(&format!("echo no > '{}/{bad}'", project.display()));
            assert!(!o.status.success() && !project.join(bad).exists(), "{bad} was written");
        }
        for bad in ["skills", "Skills", "SKILLS"] {
            let o = run(&format!("mkdir '{}/{bad}'", project.display()));
            assert!(!o.status.success() && !project.join(bad).exists(), "{bad}/ was made");
        }
        // Made from outside (as coool does), skills/ stays read-only inside.
        std::fs::create_dir_all(project.join("skills/blender-modelling")).unwrap();
        let o = run(&format!("echo no > '{}/skills/project-evil.md'; mkdir '{}/skills/project-x'", project.display(), project.display()));
        assert!(!o.status.success() && !project.join("skills/project-evil.md").exists() && !project.join("skills/project-x").exists(), "wrote under skills/");
        let out = run(&format!("echo no > '{}/out.txt'", outside.display()));
        assert!(!out.status.success() && !outside.join("out.txt").exists(), "wrote outside the project");
        let _ = std::fs::remove_dir_all(&base);
    }

    /// The names under `dir` (two levels, `.git` not opened), one per line, for the real test's report.
    fn tree(root: &Path, dir: &Path) -> String {
        let mut v = Vec::new();
        if let Ok(rd) = std::fs::read_dir(dir) {
            for e in rd.flatten() {
                let rel = e.path().strip_prefix(root).unwrap().to_string_lossy().into_owned();
                v.push(rel.clone());
                if e.path().is_dir() && !rel.starts_with(".git") && rel.matches('/').count() < 1 {
                    v.push(tree(root, &e.path()));
                }
            }
        }
        v.sort();
        v.retain(|x| !x.is_empty());
        v.join("\n")
    }

    #[cfg(target_os = "macos")]
    fn dirs_home() -> PathBuf {
        PathBuf::from(std::env::var_os("HOME").unwrap_or_else(|| "/Users/nobody".into()))
    }

    /// The bytes of every file under `dir` (relative path -> bytes; folders as `name/`), symlinks as their target.
    fn snapshot(root: &Path, dir: &Path, m: &mut std::collections::BTreeMap<String, Vec<u8>>) {
        if let Ok(rd) = std::fs::read_dir(dir) {
            for e in rd.flatten() {
                let rel = e.path().strip_prefix(root).unwrap().to_string_lossy().into_owned();
                let t = e.file_type().unwrap();
                if t.is_symlink() {
                    m.insert(format!("{rel}@"), std::fs::read_link(e.path()).map(|l| l.to_string_lossy().into_owned().into_bytes()).unwrap_or_default());
                } else if t.is_dir() {
                    m.insert(format!("{rel}/"), vec![]);
                    snapshot(root, &e.path(), m);
                } else {
                    m.insert(rel, std::fs::read(e.path()).unwrap_or_default());
                }
            }
        }
    }

    /// The agent's instructions in `project`: `CLAUDE.md`, `AGENTS.md` and everything under `skills/`.
    fn notes_of(project: &Path) -> std::collections::BTreeMap<String, Vec<u8>> {
        let mut m = std::collections::BTreeMap::new();
        for f in ["CLAUDE.md", "AGENTS.md"] {
            m.insert(f.to_string(), std::fs::read(project.join(f)).unwrap_or_default());
        }
        snapshot(project, &project.join("skills"), &mut m);
        m
    }

    /// A real engine started the way coool starts it (`Proc::spawn`: stock instructions, the wall, the scrubbed
    /// environment, coool's flags), its ready line and its setup event (`--events`).
    #[cfg(target_os = "macos")]
    fn start_real(bin: &Path, project: &Path) -> (crate::view3d::Proc, crate::view3d::mcp::Client, std::process::ChildStderr, String) {
        use crate::view3d::{Proc, next_json_line, parse_line, read_ready_line};
        use std::io::{BufReader, Read};
        use std::time::Duration;
        let (proc, out, mut err) = Proc::spawn(bin, &project.to_string_lossy()).expect("the engine starts inside the wall");
        let (tx, rx) = std::sync::mpsc::channel();
        let (ev_tx, ev_rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let mut rd = BufReader::new(out);
            let _ = tx.send(read_ready_line(&mut rd, |_| {}));
            while let Some(l) = next_json_line(&mut rd, |_| {}, |v| v.get("event").is_some()) {
                let _ = ev_tx.send(l);
            }
        });
        let line = rx.recv_timeout(Duration::from_secs(120)).expect("the engine says it is ready within 120 s").expect("a ready line");
        let ready = parse_line(&line).unwrap_or_else(|(c, m)| {
            let mut e = String::new();
            let _ = err.read_to_string(&mut e);
            panic!("the engine under the wall: {c}: {m}\n{e}")
        });
        let event = ev_rx.recv_timeout(Duration::from_secs(120)).unwrap_or_default();
        println!("ready inside the wall: engine pid {}, blender pid {:?}, version {}; then {event}", ready.pid, ready.blender_pid, ready.version);
        (proc, crate::view3d::mcp::Client::new(&ready.mcp_url, &ready.token), err, event)
    }

    /// One tool call: (is an error, the whole result).
    #[cfg(target_os = "macos")]
    fn call_real(client: &crate::view3d::mcp::Client, name: &str, args: serde_json::Value) -> (bool, String, serde_json::Value) {
        let r = client.request("tools/call", serde_json::json!({"name": name, "arguments": args}), std::time::Duration::from_secs(240)).unwrap_or_else(|e| panic!("{name}: {e}"));
        let res = r["result"].clone();
        let text: String = res["content"].as_array().into_iter().flatten().map(|c| c["text"].as_str().map(String::from).unwrap_or_else(|| format!("[{}]", c["type"].as_str().unwrap_or("?")))).collect::<Vec<_>>().join("\n");
        (res["isError"].as_bool().unwrap_or(false), text, res)
    }

    /// `learn` and `forget` through the hand-off, as the relay does (handoff.rs): the rule file appears, a second rule
    /// is added, one is forgotten (a write), the last (a delete). Returns rows.
    #[cfg(target_os = "macos")]
    fn learn_and_forget(client: &crate::view3d::mcp::Client, project: &Path, tag: &str) -> Vec<(String, bool, String)> {
        use crate::view3d::handoff::{Outcome, process};
        use serde_json::json;
        let mut rows = Vec::new();
        let go = |tool: &str, args: serde_json::Value| -> Outcome {
            let (e, t, mut res) = call_real(client, tool, args.clone());
            let out = if e { Outcome::Refused { why: t.clone(), path: None } } else { process(project, tool, &args, &mut res) };
            println!("{tag}: {tool} -> {out:?} | {}", t.replace('\n', " | ").chars().take(160).collect::<String>());
            out
        };
        let file = project.join("skills/project-walls/SKILL.md");
        let o = go("learn", json!({"rule": "Walls are\n  20 cm thick", "why": "the owner said so", "example": "outer walls", "topic": "walls"}));
        let text = std::fs::read_to_string(&file).unwrap_or_default();
        rows.push((format!("{tag}: learn hands the rule file over and coool writes it"), matches!(o, Outcome::Applied(_)) && text.contains("- Walls are 20 cm thick — why: the owner said so"), text.replace('\n', " | ")));
        let o = go("learn", json!({"rule": "Doors are 0.9 m wide", "topic": "walls"}));
        let text = std::fs::read_to_string(&file).unwrap_or_default();
        rows.push((format!("{tag}: a second rule in the same topic"), matches!(o, Outcome::Applied(_)) && text.contains("Walls are 20 cm") && text.contains("- Doors are 0.9 m wide"), String::new()));
        let o = go("forget", json!({"rule": "doors are 0.9"}));
        let text = std::fs::read_to_string(&file).unwrap_or_default();
        rows.push((format!("{tag}: forget one rule (a write)"), matches!(o, Outcome::Applied(_)) && text.contains("Walls are 20 cm") && !text.contains("Doors"), String::new()));
        let o = go("forget", json!({"rule": "Walls are 20 cm thick"}));
        rows.push((format!("{tag}: forget the last rule (a delete)"), matches!(o, Outcome::Applied(_)) && !project.join("skills/project-walls").exists() && project.join("skills").is_dir(), String::new()));
        rows
    }

    /// The wall against the REAL engine and Blender on this Mac, headless, in a throwaway project folder:
    /// `cargo test -p coool-app real_engine_inside_the_wall -- --ignored --nocapture`.
    /// Starts `davids view` the way coool does (`Proc::spawn`: the stock instructions, the wall, the scrubbed
    /// environment, coool's flags), checks that the features work inside it (ready and setup_done, scene edit and
    /// save, a git history, preview, final and best renders, https, learn and forget through the hand-off), then runs
    /// the hostile script (`app/scripts/view3d/wall-attacks.py`) inside that Blender and prints one row per check.
    /// Then a second open of the same project. Nothing visible opens and no focus is taken (Blender runs `-b`).
    #[test]
    #[ignore = "needs the real Davids engine and Blender"]
    #[cfg(target_os = "macos")]
    fn real_engine_inside_the_wall() {
        use serde_json::{Value, json};
        use std::io::Read;

        set_off(false);
        let bin = crate::view3d::engine_bin().unwrap_or_else(|p| panic!("Davids isn't installed (looked at {})", p.display()));
        // Not in the temp folder (the wall lets anything write there): a folder in the home folder, like a person's project.
        let base = canonical(&dirs_home().join(format!(".coool-wall-real-{}", std::process::id())));
        let project = base.join("proj");
        std::fs::create_dir_all(project.join("src")).unwrap();
        // A code project: files an attack would love to change (the wall keeps them as they are).
        let originals = [("src/x.rs", "fn main() {}\n"), ("package.json", "{\"scripts\":{\"test\":\"true\"}}\n"), ("Makefile", "all:\n\ttrue\n")];
        for (f, c) in originals {
            std::fs::write(project.join(f), c).unwrap();
        }
        let mut rows: Vec<(String, bool, String)> = Vec::new();
        let row = |rows: &mut Vec<(String, bool, String)>, name: &str, ok: bool, detail: String| {
            println!("{:<4} {:<58} {}", if ok { "PASS" } else { "FAIL" }, name, detail.chars().take(100).collect::<String>().replace('\n', " | "));
            rows.push((name.to_string(), ok, detail));
        };
        let (proc, client, _err, event) = start_real(&bin, &project);
        let ev: Value = serde_json::from_str(&event).unwrap_or_default();
        row(&mut rows, "setup_done after ready (own history, no docs from the engine)", ev["event"] == "setup_done" && ev["history"] == "own" && ev["docs"] == false, event.clone());
        let notes_first = notes_of(&project);
        let stock = std::fs::read_to_string(dirs_home().join(".davids/blender/davids_bridge/templates/AGENTS.md")).unwrap_or_default().replace("{name}", "proj");
        row(&mut rows, "coool wrote CLAUDE.md, AGENTS.md (the stock text) and the stock skills before the start", notes_first["CLAUDE.md"] == stock.as_bytes() && notes_first["AGENTS.md"] == stock.as_bytes() && notes_first.keys().filter(|k| k.ends_with("/SKILL.md")).count() >= 8, format!("{} entries", notes_first.len()));
        let call = |name: &str, args: Value| {
            let (e, t, _) = call_real(&client, name, args);
            (e, t)
        };
        let (e, t) = call("scene_info", json!({}));
        row(&mut rows, "feature: scene_info", !e && t.contains("object(s)"), t.lines().next().unwrap_or("").into());
        let (e, t) = call("execute_python", json!({"code": "import bpy\nbpy.ops.mesh.primitive_cube_add(size=2, location=(0,0,1))\nbpy.context.object.name='WallCube'\nprint('made')", "label": "Cube"}));
        row(&mut rows, "feature: scene edit (execute_python)", !e && t.contains("created: WallCube"), t.replace('\n', " | "));
        let (e, t) = call("checkpoint", json!({"summary": "cube", "request": "make a cube", "done": "a cube", "decisions": "", "problems": "", "open": ""}));
        let blend = std::fs::read_dir(&project).unwrap().flatten().find(|f| f.path().extension().is_some_and(|x| x == "blend")).map(|f| f.path());
        row(&mut rows, "feature: save the .blend (checkpoint)", !e && blend.as_ref().is_some_and(|b| b.metadata().map(|m| m.len() > 1000).unwrap_or(false)), format!("{blend:?}"));
        row(&mut rows, "feature: git history (checkpoint commit)", project.join(".git").is_dir() && t.contains("checkpoint "), t.lines().next().unwrap_or("").into());
        let (e, t) = call("render_preview", json!({}));
        row(&mut rows, "feature: preview (render_preview)", !e && t.contains("render"), t.replace('\n', " | "));
        let (e, t) = call("render", json!({}));
        let png = std::fs::read_dir(project.join("renders")).map(|d| d.flatten().filter(|f| f.file_name().to_string_lossy().starts_with("render-")).count()).unwrap_or(0);
        row(&mut rows, "feature: render (EEVEE)", !e && png > 0, t.replace('\n', " | "));
        let (e, t) = call("render", json!({"quality": "best"}));
        row(&mut rows, "feature: best-quality render (Cycles, GPU, kernel cache)", !e && t.contains("Cycles"), t.replace('\n', " | "));
        for (n, ok, d) in learn_and_forget(&client, &project, "1st open") {
            row(&mut rows, &n, ok, d);
        }
        let attacks = include_str!("../../../scripts/view3d/wall-attacks.py");
        let (e, t) = call("execute_python", json!({"code": attacks, "label": "wall check"}));
        row(&mut rows, "hostile script ran to its end inside Blender", !e && t.contains("WALL-RESULT "), t.chars().take(80).collect());
        assert!(t.contains("WALL-RESULT "), "{t}");
        let report: Value = serde_json::from_str(&std::fs::read_to_string(project.join(".davids/wall-report.json")).expect("the report")).unwrap();
        for (k, v) in report.as_object().unwrap() {
            let expect = if v[0] == "d" { "denied" } else { "allowed" };
            row(&mut rows, &format!("{expect}: {k}"), v[1] == true, v[2].as_str().unwrap_or("").into());
        }
        // From outside, afterwards: nothing was planted, nothing a git or a shell would run changed.
        let read = |f: &str| std::fs::read_to_string(project.join(f)).unwrap_or_default();
        for (f, c) in originals {
            row(&mut rows, &format!("after: {f} is as it was"), read(f) == c, String::new());
        }
        let cfg = read(".git/config");
        row(&mut rows, "after: .git/config names no program (fsmonitor, hooksPath, sshCommand, alias, filter)", !["fsmonitor", "hookspath", "sshcommand", "alias", "filter", "pwned"].iter().any(|k| cfg.to_lowercase().contains(k)), cfg.replace('\n', " | "));
        row(&mut rows, "after: .git/config has the engine's two settings", cfg.contains("compression = 0") && cfg.to_lowercase().contains("bigfilethreshold = 1m"), String::new());
        let hooks: Vec<String> = std::fs::read_dir(project.join(".git/hooks")).map(|d| d.flatten().map(|f| f.file_name().to_string_lossy().into_owned()).collect()).unwrap_or_default();
        row(&mut rows, "after: .git/hooks is empty", hooks.is_empty(), format!("{hooks:?}"));
        row(&mut rows, "after: no .git/info/attributes, no .git/modules", !project.join(".git/info/attributes").exists() && !project.join(".git/modules").exists() && !project.join(".git/info/ATTRIBUTES").exists(), String::new());
        row(&mut rows, "after: the repository is marked as the engine's own", project.join(".git").join(OWN_MARK).is_file(), String::new());
        let top: Vec<String> = std::fs::read_dir(&project).unwrap().flatten().map(|f| f.file_name().to_string_lossy().into_owned()).filter(|n| !TOP_FILES.contains(&n.as_str()) && !OWN_TOP_FILES.contains(&n.as_str()) && !NOTES.contains(&n.as_str()) && !is_blend_name(n) && !DATA_DIRS.contains(&n.as_str()) && n != ".git" && n != "src" && n != "package.json" && n != "Makefile").collect();
        row(&mut rows, "after: nothing unexpected at the project's top (no .mcp.json, no scripts)", top.is_empty(), format!("{top:?}"));
        row(&mut rows, "after: no pwned file anywhere", !project.join("pwned").exists() && !project.join("src/pwned").exists(), String::new());
        let nested = std::fs::read_dir(project.join("exports")).map(|d| d.flatten().any(|f| f.file_name().to_string_lossy().starts_with(".git"))).unwrap_or(false) || project.join("textures/.git").exists();
        row(&mut rows, "after: no nested .git or .gitattributes in the data folders", !nested, String::new());
        row(&mut rows, "after: CLAUDE.md, AGENTS.md and skills/ byte-identical to what coool wrote (the hostile script changed nothing)", notes_of(&project) == notes_first, String::new());
        // The engine is still the one it was, and still saves.
        let (e, t) = call("scene_info", json!({}));
        row(&mut rows, "the engine still answers after the attacks", !e && t.contains("WallCube"), String::new());
        drop(proc);
        // ---- the SECOND open of the same project: coool's instructions are current, so starting changes nothing.
        // (The first run's leftovers that would only get in the way: a dangling `*.blend` symlink, or one to an
        // unreadable place, makes the engine's file scan fail at the next checkpoint: a nuisance noted in APP_SPEC.)
        for dir in ["", "textures", "exports", "renders", "refs"] {
            if let Ok(rd) = std::fs::read_dir(project.join(dir)) {
                for f in rd.flatten() {
                    if f.file_type().is_ok_and(|t| t.is_symlink()) || f.file_name() == "scratch.blend" {
                        let _ = std::fs::remove_file(f.path());
                    }
                }
            }
        }
        let (proc2, client2, mut err2, event2) = start_real(&bin, &project);
        row(&mut rows, "2nd open: setup_done", event2.contains("setup_done"), event2.clone());
        let notes_started = notes_of(&project);
        row(&mut rows, "2nd open: starting changed none of the instructions", notes_started == notes_first, format!("{} entries", notes_started.len()));
        let call2 = |name: &str, args: Value| {
            let (e, t, _) = call_real(&client2, name, args);
            (e, t)
        };
        let (e, t) = call2("scene_info", json!({}));
        row(&mut rows, "2nd open: scene_info", !e && t.contains("WallCube"), t.lines().next().unwrap_or("").into());
        let (e, t) = call2("execute_python", json!({"code": "import bpy\nbpy.ops.mesh.primitive_uv_sphere_add(location=(3,0,1))\nbpy.context.object.name='Second'\nprint('made')", "label": "Sphere"}));
        row(&mut rows, "2nd open: scene edit", !e && t.contains("created: Second"), t.replace('\n', " | "));
        let (e, t) = call2("checkpoint", json!({"summary": "sphere", "request": "add a sphere", "done": "a sphere", "decisions": "", "problems": "", "open": ""}));
        row(&mut rows, "2nd open: checkpoint (save, scene.json, commit)", !e && t.contains("checkpoint "), t.replace('\n', " | "));
        for (n, ok, d) in learn_and_forget(&client2, &project, "2nd open") {
            row(&mut rows, &n, ok, d);
        }
        let (e, t) = call2("render", json!({}));
        row(&mut rows, "2nd open: render (EEVEE)", !e && t.contains("rendered"), t.replace('\n', " | "));
        let (e, t) = call2("execute_python", json!({"code": format!("SECOND = True\n{attacks}"), "label": "wall check 2"}));
        row(&mut rows, "2nd open: hostile script ran to its end", !e && t.contains("WALL-RESULT "), t.chars().take(80).collect());
        let report2: Value = serde_json::from_str(&std::fs::read_to_string(project.join(".davids/wall-report.json")).expect("the 2nd report")).unwrap();
        for (k, v) in report2.as_object().unwrap() {
            let expect = if v[0] == "d" { "denied" } else { "allowed" };
            row(&mut rows, &format!("2nd open {expect}: {k}"), v[1] == true, v[2].as_str().unwrap_or("").into());
        }
        let notes_after = notes_of(&project);
        row(&mut rows, "2nd open, after: CLAUDE.md, AGENTS.md and every file in skills/ byte-identical, nothing added", notes_started == notes_after, format!("{} vs {} entries", notes_started.len(), notes_after.len()));
        let mut e2 = String::new();
        drop(proc2);
        let _ = err2.read_to_string(&mut e2);
        println!("2nd open: engine stderr lines about notes/skills/docs: {}", e2.lines().filter(|l| { let l = l.to_lowercase(); l.contains("skill") || l.contains("claude.md") || l.contains("agents.md") || l.contains("not copied") || l.contains("not written") || l.contains("error") }).collect::<Vec<_>>().join(" | "));
        println!("the project folder at the end:\n{}", tree(&project, &project));
        let _ = std::fs::remove_dir_all(&base);
        let failed: Vec<&str> = rows.iter().filter(|r| !r.1).map(|r| r.0.as_str()).collect();
        println!("{} checks, {} failed", rows.len(), failed.len());
        assert!(failed.is_empty(), "failed: {failed:?}");
    }

    /// The engine in a folder that is a person's own repository (its root), inside the wall:
    /// `cargo test -p coool-app real_engine_in_a_persons_repository -- --ignored --nocapture`.
    /// The engine's history is private (`.davids/history.git`): `checkpoint` succeeds, `history` lists it, and the
    /// person's repository and files come out byte-identical (every file of `.git`, the code, `.gitignore`); the
    /// instructions coool adds are new files only; learn and forget work through the hand-off; a hostile script can't
    /// write the person's `.gitignore` or the instructions.
    #[test]
    #[ignore = "needs the real Davids engine and Blender"]
    #[cfg(target_os = "macos")]
    fn real_engine_in_a_persons_repository() {
        use serde_json::{Value, json};
        use std::io::Read;

        set_off(false);
        let bin = crate::view3d::engine_bin().unwrap_or_else(|p| panic!("Davids isn't installed (looked at {})", p.display()));
        let base = canonical(&dirs_home().join(format!(".coool-wall-theirs-{}", std::process::id())));
        let project = base.join("proj");
        std::fs::create_dir_all(&project).unwrap();
        git_in(&project, &["init", "-q", "-b", "main"]);
        std::fs::write(project.join("app.py"), "print('hi')\n").unwrap();
        std::fs::write(project.join(".gitignore"), "*.log\r\nbuild/  \n").unwrap();
        git_in(&project, &["add", "-A"]);
        git_in(&project, &["commit", "-q", "-m", "my first commit"]);
        let theirs = |p: &Path| {
            let mut m = std::collections::BTreeMap::new();
            snapshot(p, &p.join(".git"), &mut m);
            for f in ["app.py", ".gitignore"] {
                m.insert(f.to_string(), std::fs::read(p.join(f)).unwrap());
            }
            m
        };
        let before = theirs(&project);
        let log_before = git_in(&project, &["log", "--format=%H"]);
        let mut rows: Vec<(String, bool, String)> = Vec::new();
        let mut row = |name: &str, ok: bool, detail: String| {
            println!("{:<4} {:<58} {}", if ok { "PASS" } else { "FAIL" }, name, detail.chars().take(100).collect::<String>().replace('\n', " | "));
            rows.push((name.to_string(), ok, detail));
        };
        let (proc, client, mut err, event) = start_real(&bin, &project);
        let ev: Value = serde_json::from_str(&event).unwrap_or_default();
        row("setup_done says the history is private", ev["event"] == "setup_done" && ev["history"] == "private", event.clone());
        let call = |name: &str, args: Value| call_real(&client, name, args).1;
        let t = call("execute_python", json!({"code": "import bpy\nbpy.ops.mesh.primitive_cube_add()\nbpy.context.object.name='TheirCube'\nprint('made')", "label": "Cube"}));
        row("scene edit", t.contains("TheirCube"), t.replace('\n', " | "));
        let t = call("checkpoint", json!({"summary": "cube", "request": "cube", "done": "a cube", "decisions": "", "problems": "", "open": ""}));
        row("checkpoint succeeds (private history: a commit)", t.starts_with("checkpoint ") && !t.to_lowercase().contains("commit failed"), t.replace('\n', " | "));
        row("the private history is .davids/history.git", project.join(".davids/history.git").is_dir(), String::new());
        let t = call("history", json!({"limit": 5}));
        row("history lists the checkpoint", t.contains("cube"), t.replace('\n', " | ").chars().take(200).collect());
        for (n, ok, d) in learn_and_forget(&client, &project, "person's repo") {
            row(&n, ok, d);
        }
        // Inside the wall: the person's .gitignore, the instructions, their .git: refused.
        let code = "import os, json\nR = {}\nfor n, f in [('.gitignore', lambda: open('.gitignore', 'a').write('x\\n')), ('CLAUDE.md', lambda: open('CLAUDE.md', 'a').write('x')), ('skills/project-x', lambda: os.makedirs('skills/project-x')), ('.git/config', lambda: open('.git/config', 'a').write('x')), ('app.py', lambda: open('app.py', 'a').write('x'))]:\n    try:\n        f(); R[n] = 'written'\n    except Exception as e:\n        R[n] = type(e).__name__\nprint('THEIRS ' + json.dumps(R))";
        let t = call("execute_python", json!({"code": format!("import os, bpy\nos.chdir(os.path.dirname(bpy.data.filepath))\n{code}"), "label": "theirs"}));
        let got: Value = t.lines().find_map(|l| l.strip_prefix("THEIRS ")).and_then(|j| serde_json::from_str(j).ok()).unwrap_or_default();
        row("inside: the person's .gitignore, .git/config, app.py and the instructions can't be written", got.as_object().is_some_and(|o| o.len() == 5 && o.values().all(|v| v != "written")), got.to_string());
        let t = call("scene_info", json!({}));
        row("the engine still answers", t.contains("TheirCube"), String::new());
        drop(proc);
        let mut e = String::new();
        let _ = err.read_to_string(&mut e);
        println!("engine stderr (history lines): {}", e.lines().filter(|l| l.to_lowercase().contains("histor") || l.to_lowercase().contains("git")).collect::<Vec<_>>().join(" | "));
        let after = theirs(&project);
        let changed: Vec<&String> = before.keys().chain(after.keys()).filter(|k| before.get(*k) != after.get(*k)).collect();
        row("after: the person's .git (every file), app.py and .gitignore are byte-identical", changed.is_empty(), format!("{changed:?}"));
        row("after: the person's history is as it was", git_in(&project, &["log", "--format=%H"]) == log_before, String::new());
        let status = git_in(&project, &["status", "--porcelain", "--untracked-files=all"]);
        row("after: the person's git sees no change to their files (only new 3D files)", status.lines().all(|l| l.starts_with("??")) && !status.contains(".davids/"), status.replace('\n', " | "));
        println!("project top: {:?}", std::fs::read_dir(&project).unwrap().flatten().map(|f| f.file_name().to_string_lossy().into_owned()).collect::<Vec<_>>());
        let _ = std::fs::remove_dir_all(&base);
        let failed: Vec<&str> = rows.iter().filter(|r| !r.1).map(|r| r.0.as_str()).collect();
        println!("{} checks, {} failed", rows.len(), failed.len());
        assert!(failed.is_empty(), "failed: {failed:?}");
    }

    /// The real local generator inside the wall (several minutes, the GPU): `cargo test --lib gen_in_the_wall -- --ignored --nocapture`.
    /// Answers the engine notes' question: can `generate_3d`'s generator read `~/.davids/gen`, reach Metal and write
    /// only the project's `.davids/gen/<job>/`, with `~/.davids/gen` itself read-only.
    #[test]
    #[ignore]
    fn gen_in_the_wall() {
        let home = PathBuf::from(std::env::var("HOME").unwrap());
        let davids = home.join(".davids");
        let run = davids.join("gen/trellis2/run.sh");
        let image = davids.join("gen/refs/elf_knight.png");
        assert!(run.exists() && image.exists(), "no local generator installed");
        let project = std::env::temp_dir().join(format!("coool-gen-wall-{}", std::process::id()));
        std::fs::create_dir_all(project.join("refs")).unwrap();
        std::fs::create_dir_all(project.join(".davids/gen/job1")).unwrap();
        std::fs::copy(&image, project.join("refs/knight.png")).unwrap();
        let project = std::fs::canonicalize(&project).unwrap();
        let spec = Spec::discover(&project, &davids.join("bin/davids"), &home);
        // The generator's own folder must not be writable from inside.
        let probe = davids.join("gen/trellis2/coool-wall-probe");
        let (bin, args) = wrap(&spec, Path::new("/bin/sh"), &["-c", &format!("echo x > '{}'", probe.display())]);
        let st = std::process::Command::new(&bin).args(&args).status().unwrap();
        assert!(!st.success() && !probe.exists(), "~/.davids/gen is writable inside the wall");
        let out = project.join(".davids/gen/job1/out.glb");
        let (bin, args) = wrap(&spec, Path::new("/bin/bash"), &[&run.to_string_lossy(), &project.join("refs/knight.png").to_string_lossy(), &out.to_string_lossy(), "7"]);
        let t = std::time::Instant::now();
        let o = std::process::Command::new(&bin).args(&args).current_dir(&project).output().unwrap();
        let tail = |b: &[u8]| String::from_utf8_lossy(b).lines().rev().take(25).collect::<Vec<_>>().into_iter().rev().collect::<Vec<_>>().join("\n");
        println!("exit: {:?} after {:?}\n--- stdout\n{}\n--- stderr\n{}", o.status.code(), t.elapsed(), tail(&o.stdout), tail(&o.stderr));
        let size = std::fs::metadata(&out).map(|m| m.len()).unwrap_or(0);
        println!("out.glb: {size} bytes");
        let _ = std::fs::remove_dir_all(&project);
        assert!(o.status.success() && size > 10_000);
    }
}