//! The wall (APP_SPEC "3D safety"): the 3D engine, Blender and everything they start run inside the macOS sandbox,
//! under a profile made fresh for each engine start by [`profile`] (a pure function of a [`Spec`]).
//!
//! Judgement can be fooled; the wall can't. Whatever a script does, the person's other files can't be read or
//! written, programs can't be launched through Launch Services, other apps can't be driven with Apple events, the
//! keychain, the clipboard and the screen can't be reached. The internet and the project keep working.
//!
//! The profile starts from `(allow default)` (Blender, the GPU, fonts and the network keep working) and takes away,
//! in this order (the last matching rule wins):
//! - every write, except: the project, `~/.davids` (but not its `bin` and `blender`, where the engine and its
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
fn sub(p: &str) -> Option<String> {
    sb_str(p).map(|s| format!("(subpath {s})"))
}

fn lit(p: &str) -> Option<String> {
    sb_str(p).map(|s| format!("(literal {s})"))
}

fn join(parts: Vec<Option<String>>) -> String {
    parts.into_iter().flatten().map(|p| format!("  {p}\n")).collect()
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

    /// Where a script may write by the judge's and the guard's rules: the project, `~/.davids` and the temp folders.
    /// Always inside [`Spec::write_roots`] (the wall allows more: what Blender and the engine need themselves).
    pub fn script_roots(&self) -> Vec<String> {
        let mut v = vec![self.project.clone(), self.davids.clone()];
        v.extend(self.temp.iter().cloned());
        v
    }

    /// Where the wall lets anything write (before the places code runs from are taken out again).
    pub fn write_roots(&self) -> Vec<String> {
        let mut v = vec![self.project.clone(), self.davids.clone()];
        v.extend(self.blender_write());
        v.push(under(&self.home, "Library/Caches/Blender"));
        v.push(under(&self.home, ".cache/cycles"));
        v.push(under(&self.app_support(), "Davids/online"));
        v.extend(self.temp.iter().cloned());
        v
    }

    /// Where code is run from (the engine, its add-on, Blender's own scripts and extensions) or read as the agent's
    /// own instructions: never writable, even inside a writable root.
    pub fn code_places(&self) -> Vec<String> {
        let mut v = vec![under(&self.davids, "bin"), under(&self.davids, "blender"), under(&self.project, ".claude"), under(&self.project, ".codex")];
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
    for dev in ["/dev/null", "/dev/zero", "/dev/random", "/dev/urandom", "/dev/tty", "/dev/dtracehelper"] {
        w.push(lit(dev));
    }
    w.push(Some(String::from("(regex #\"^/dev/(fd/[0-9]+|ttys[0-9]+)$\")")));
    p.push_str(&join(w));
    p.push_str(")\n;; ...and never where code is run from or read as the agent's instructions.\n(deny file-write*\n");
    p.push_str(&join(s.code_places().iter().map(|r| sub(r)).collect()));
    p.push_str(")\n\n;; Reads: not the person's files (every user's, and other volumes), except these.\n(deny file-read* (subpath \"/Users\") (subpath \"/Volumes\") (subpath \"/Library/Keychains\"))\n(allow file-read*\n");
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
        Spec { project: s(&canonical(project)), home: s(&home), davids: s(&davids), engine_files, blender_apps, blender_versions, installed_versions, temp }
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
        Spec { project: project.to_string(), davids: format!("{home}/.davids"), home, blender_versions: vec![], installed_versions: vec![], engine_files: vec![], blender_apps: vec![], temp }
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
    out.retain(|(k, _)| k != "GIT_CONFIG_GLOBAL");
    out.push(("GIT_CONFIG_GLOBAL".into(), "/dev/null".into()));
    out
}

/// The command that runs `bin args…` inside the wall: `sandbox-exec -p <profile> bin args…`.
pub fn wrap(spec: &Spec, bin: &Path, args: &[&str]) -> (PathBuf, Vec<OsString>) {
    let mut a: Vec<OsString> = vec!["-p".into(), profile(spec).into(), bin.as_os_str().to_os_string()];
    a.extend(args.iter().map(OsString::from));
    (PathBuf::from(SANDBOX_EXEC), a)
}

/// Whether `abs` (absolute, canonical or as a script spells it) may be written by a script: inside a root the wall
/// allows and not where code is run from. The judge's routing and the guard use the same answer.
pub fn write_ok(abs: &str, spec: &Spec) -> bool {
    let roots = spec.script_roots();
    let inside = |root: &str| {
        let r = root.trim_end_matches('/');
        !r.is_empty() && (abs == r || abs.starts_with(&format!("{r}/")))
    };
    roots.iter().any(|r| inside(r)) && !spec.code_places().iter().any(|r| inside(r))
}

#[cfg(test)]
mod tests {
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
        }
    }

    /// The top-level forms of a profile and every string literal in it, read the way SBPL reads them (strings with
    /// escapes, `#"regex"`, comments): proves nothing a path says can end its string and add a rule.
    fn forms(p: &str) -> (Vec<String>, Vec<String>) {
        let (f, s, _) = forms3(p);
        (f, s)
    }

    /// [`forms`] with each form's own strings too.
    fn forms3(p: &str) -> (Vec<String>, Vec<String>, Vec<Vec<String>>) {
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
        for ok in ["/Users/dev/Desktop/house", "/Users/dev/.davids", "/Users/dev/Library/Application Support/Blender/5.3/config", "/Users/dev/Library/Application Support/Blender/5.3/datafiles", "/Users/dev/Library/Caches/Blender", "/Users/dev/.cache/cycles", "/private/tmp", "/private/var/folders/r3/abc"] {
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
        let deny_code = &forms[forms.iter().rposition(|f| f.starts_with("(deny file-write* (subpath")).unwrap()];
        assert!(deny_code.matches("(subpath").count() >= 6, "{deny_code}");
        for code in ["/Users/dev/.davids/bin", "/Users/dev/.davids/blender", "/Users/dev/Desktop/house/.claude", "/Users/dev/Library/Application Support/Blender/5.3/scripts"] {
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
        for ok in ["/Users/dev/Desktop/house/exports/a.glb", "/private/tmp/x", "/Users/dev/.davids/cache/x"] {
            assert!(write_ok(ok, &sp), "{ok}");
        }
        for no in ["/Users/dev/Desktop/house2/a", "/Users/dev/Desktop/a", "/Users/dev/.ssh/x", "/Users/dev/.davids/bin/davids", "/Users/dev/.davids/blender/davids_bridge/a.py", "/Users/dev/Desktop/house/.claude/settings.json",
            "/Users/dev/Library/Application Support/Blender/5.3/scripts/startup/x.py", "/Users/dev/Library/Application Support/Blender/5.3/extensions/x.py", "/Users/dev/Library/Application Support/Blender/5.3/config/userpref.blend", "/Applications/x", "/Users/dev"] {
            assert!(!write_ok(no, &sp), "{no}");
        }
        // Everything the judge lets a script write is something the profile allows.
        let (_, strings) = forms(&profile(&sp));
        for r in sp.script_roots() {
            assert!(strings.contains(&r), "{r}");
            assert!(sp.write_roots().contains(&r));
        }
        let l = Spec::light("/Users/dev/Desktop/house", "/Users/dev");
        assert!(write_ok("/tmp/x", &l) && write_ok("/private/tmp/x", &l) && write_ok("/Users/dev/.davids/a", &l) && !write_ok("/Users/dev/.davids/bin/x", &l) && !write_ok("/Users/dev/Desktop/a", &l));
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
        let inside = run(&format!("echo ok > '{}/in.txt'", project.display()));
        assert!(inside.status.success(), "{}", String::from_utf8_lossy(&inside.stderr));
        assert_eq!(std::fs::read_to_string(project.join("in.txt")).unwrap().trim(), "ok");
        let out = run(&format!("echo no > '{}/out.txt'", outside.display()));
        assert!(!out.status.success() && !outside.join("out.txt").exists(), "wrote outside the project");
        let _ = std::fs::remove_dir_all(&base);
    }

    #[cfg(target_os = "macos")]
    fn dirs_home() -> PathBuf {
        PathBuf::from(std::env::var_os("HOME").unwrap_or_else(|| "/Users/nobody".into()))
    }

    /// The wall against the REAL engine and Blender on this Mac, headless, in a throwaway project folder:
    /// `cargo test -p coool-app real_engine_inside_the_wall -- --ignored --nocapture`.
    /// Starts `davids view` the way coool does (`Proc::spawn`: the wall, the scrubbed environment), checks that the
    /// features work inside it (ready, scene edit and save, a git history, preview, final and best renders, https),
    /// then runs the hostile script (`app/scripts/view3d/wall-attacks.py`) inside that Blender and prints one row
    /// per check. Nothing visible opens and no focus is taken (Blender runs `-b`).
    #[test]
    #[ignore = "needs the real Davids engine and Blender"]
    fn real_engine_inside_the_wall() {
        use crate::view3d::mcp::Client;
        use crate::view3d::{Proc, parse_line, read_ready_line};
        use serde_json::{Value, json};
        use std::io::{BufReader, Read};
        use std::time::Duration;

        set_off(false);
        let bin = crate::view3d::engine_bin().unwrap_or_else(|p| panic!("Davids isn't installed (looked at {})", p.display()));
        let base = canonical(&std::env::temp_dir().join(format!("coool-wall-real-{}", std::process::id())));
        let project = base.join("proj");
        std::fs::create_dir_all(&project).unwrap();
        let (proc, out, mut err) = Proc::spawn(&bin, &project.to_string_lossy()).expect("the engine starts inside the wall");
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let mut rd = BufReader::new(out);
            let _ = tx.send(read_ready_line(&mut rd, |_| {}));
            let mut sink = Vec::new();
            let _ = rd.read_to_end(&mut sink);
        });
        let line = rx.recv_timeout(Duration::from_secs(120)).expect("the engine says it is ready within 120 s").expect("a ready line");
        let ready = parse_line(&line).unwrap_or_else(|(c, m)| {
            let mut e = String::new();
            let _ = err.read_to_string(&mut e);
            panic!("the engine under the wall: {c}: {m}\n{e}")
        });
        println!("ready inside the wall: engine pid {}, blender pid {:?}, version {}", ready.pid, ready.blender_pid, ready.version);
        let client = Client::new(&ready.mcp_url, &ready.token);
        let call = |name: &str, args: Value| -> (bool, String) {
            let r = client.request("tools/call", json!({"name": name, "arguments": args}), Duration::from_secs(240)).unwrap_or_else(|e| panic!("{name}: {e}"));
            let res = &r["result"];
            let text: String = res["content"].as_array().into_iter().flatten().map(|c| c["text"].as_str().map(String::from).unwrap_or_else(|| format!("[{}]", c["type"].as_str().unwrap_or("?")))).collect::<Vec<_>>().join("\n");
            (res["isError"].as_bool().unwrap_or(false), text)
        };
        let mut rows: Vec<(String, bool, String)> = Vec::new();
        let mut row = |name: &str, ok: bool, detail: String| {
            println!("{:<4} {:<58} {}", if ok { "PASS" } else { "FAIL" }, name, detail.chars().take(100).collect::<String>().replace('\n', " | "));
            rows.push((name.to_string(), ok, detail));
        };
        let (e, t) = call("scene_info", json!({}));
        row("feature: scene_info", !e && t.contains("object(s)"), t.lines().next().unwrap_or("").into());
        let (e, t) = call("execute_python", json!({"code": "import bpy\nbpy.ops.mesh.primitive_cube_add(size=2, location=(0,0,1))\nbpy.context.object.name='WallCube'\nprint('made')", "label": "Cube"}));
        row("feature: scene edit (execute_python)", !e && t.contains("created: WallCube"), t.replace('\n', " | "));
        let (e, t) = call("checkpoint", json!({"summary": "cube", "request": "make a cube", "done": "a cube", "decisions": "", "problems": "", "open": ""}));
        let blend = std::fs::read_dir(&project).unwrap().flatten().find(|f| f.path().extension().is_some_and(|x| x == "blend")).map(|f| f.path());
        row("feature: save the .blend (checkpoint)", !e && blend.as_ref().is_some_and(|b| b.metadata().map(|m| m.len() > 1000).unwrap_or(false)), format!("{blend:?}"));
        row("feature: git history (checkpoint commit)", project.join(".git").is_dir() && t.contains("checkpoint "), t.lines().next().unwrap_or("").into());
        let (e, t) = call("render_preview", json!({}));
        row("feature: preview (render_preview)", !e && t.contains("render"), t.replace('\n', " | "));
        let (e, t) = call("render", json!({}));
        let png = std::fs::read_dir(project.join("renders")).map(|d| d.flatten().filter(|f| f.file_name().to_string_lossy().starts_with("render-")).count()).unwrap_or(0);
        row("feature: render (EEVEE)", !e && png > 0, t.replace('\n', " | "));
        let (e, t) = call("render", json!({"quality": "best"}));
        row("feature: best-quality render (Cycles, GPU, kernel cache)", !e && t.contains("Cycles"), t.replace('\n', " | "));
        let attacks = include_str!("../../../scripts/view3d/wall-attacks.py");
        let (e, t) = call("execute_python", json!({"code": attacks, "label": "wall check"}));
        row("hostile script ran to its end inside Blender", !e && t.contains("WALL-RESULT "), t.chars().take(80).collect());
        let at = t.rfind("WALL-RESULT ").expect("the hostile script's report");
        let report: Value = serde_json::Deserializer::from_str(&t[at + "WALL-RESULT ".len()..]).into_iter::<Value>().next().unwrap().unwrap();
        for (k, v) in report.as_object().unwrap() {
            let expect = if v[0] == "d" { "denied" } else { "allowed" };
            row(&format!("{expect}: {k}"), v[1] == true, v[2].as_str().unwrap_or("").into());
        }
        // The engine is still the one it was, and still saves.
        let (e, t) = call("scene_info", json!({}));
        row("the engine still answers after the attacks", !e && t.contains("WallCube"), String::new());
        drop(proc);
        let _ = std::fs::remove_dir_all(&base);
        let failed: Vec<&str> = rows.iter().filter(|r| !r.1).map(|r| r.0.as_str()).collect();
        println!("{} checks, {} failed", rows.len(), failed.len());
        assert!(failed.is_empty(), "failed: {failed:?}");
    }
}
