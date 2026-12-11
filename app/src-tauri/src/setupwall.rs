//! The setup wall (APP_SPEC "Project file"): every `setup` and `cleanup` command of a project's `coool.json` runs
//! inside a macOS sandbox of its own (`sandbox-exec -p <profile> /bin/sh -c <command>`), so a command coool runs by
//! itself can do what an install or a clean needs and nothing that reaches the person's files or logins.
//!
//! The profile (a pure function of a [`Spec`]; paths written with [`crate::view3d::wall::sb_str`]'s escaping) starts
//! from `(allow default)` (the network stays open: installs download) and takes away, the last matching rule winning:
//! - **reading** anything in the home folder, the shared temp folders (`/private/tmp`, `/private/var/tmp`) and the
//!   person's own temp and cache folder (`/private/var/folders/…/…`), except: the worktree, the repository's `.git`,
//!   the toolchains ([`TOOLS`], the home folder's `PATH` folders and where their programs link to) and the package
//!   managers' shared caches (read-only). File names and sizes stay visible (a tool walking up from the worktree sees
//!   which files exist), never their content;
//! - **writing** anywhere but the worktree, the run's own temp folder and the repository's own package caches
//!   ([`Spec::repo_cache`]: every package manager's cache is pointed there through its environment variable,
//!   [`CACHE_ENV`]); never the worktree's `.git` (git's settings and hooks run outside the wall later). The shared
//!   caches in the home folder are readable, never writable: what a build outside the wall runs from them (Gradle's
//!   wrapper, extracted crates, npx packages, Go's build cache…) can't be changed from inside;
//! - **renaming, removing or cloning a directory** outside the worktree (a tree prepared elsewhere with a `.git` in it
//!   can't be moved in past the name rules), preferences (through `cfprefsd`) but the global domain
//!   ([`crate::wallshare`]);
//! - **the person's git settings**: never read; the command gets a filtered copy (`GIT_CONFIG_GLOBAL`,
//!   [`crate::wallshare::write_git_config`]), and the repository's own settings are closed when a URL in them holds a
//!   password or token (the log says so);
//! - **hard links** from anywhere but those places (a link would give a secret a second, readable name);
//! - reading or writing the secrets ([`SECRETS`], coool's own data folder, the system keychains) even where a toolchain
//!   or cache folder would open them (`~/.cargo/credentials.toml`, `~/.gradle/gradle.properties`, …);
//! - starting launchd jobs, opening apps, Apple events, the keychain and pasteboard services;
//! - signalling or inspecting any process outside this run;
//! - connecting to another program's unix socket (only the DNS resolver's and its own, in the worktree or its temp).
//!
//! The command's environment is built from an allowlist ([`env`]), not by removing what looks secret.

use crate::view3d::wall::{SANDBOX_EXEC, canonical, ci, join, lit, sb_str, sub};
use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};

/// Toolchains under the home folder: readable (never writable).
pub const TOOLS: &[&str] = &[
    ".cargo",
    ".rustup",
    ".npm-global",
    ".nvm",
    ".volta",
    ".fnm",
    ".local/share/fnm",
    ".bun",
    ".deno",
    ".local/bin",
    ".local/share/pnpm",
    ".local/share/uv",
    ".local/share/mise",
    ".pyenv",
    ".rbenv",
    ".rvm",
    ".asdf",
    ".sdkman",
    ".jenv",
    "go",
    ".gem",
    ".cocoapods",
    ".gradle",
    ".m2",
    "Library/pnpm",
    "Library/Android/sdk",
    ".gitignore_global",
    ".config/git/ignore",
    ".config/git/attributes",
    // The shared package caches: readable (never writable: see CACHE_ENV).
    ".npm",
    "Library/Caches/pnpm",
    "Library/Caches/Yarn",
    ".cache/uv",
    ".cache/pip",
    ".cache/node",
    ".cache/pnpm",
    ".cache/yarn",
    ".cache/prisma",
    "Library/Caches/node-gyp",
    "Library/Caches/ms-playwright",
    "Library/Caches/Cypress",
    "Library/Caches/electron",
    "Library/Caches/pip",
    "Library/Caches/uv",
    "Library/Caches/CocoaPods",
    "Library/Caches/org.swift.swiftpm",
    "Library/org.swift.swiftpm",
    "Library/Caches/Homebrew",
    "Library/Caches/go-build",
    "Library/Caches/deno",
];

/// Every package manager's cache, pointed into the repository's own cache folder ([`Spec::repo_cache`]) by its
/// environment variable: `(variable, folder in it)`. The shared caches in the home folder hold what builds outside
/// the wall run as they are (Gradle's wrapper and dependency jars, Cargo's extracted sources, npx packages, Go's
/// build cache, Playwright's browsers…), so a setup command never writes them. Caches with no variable (SwiftPM,
/// CocoaPods' download cache) stay read-only and their tools download again.
pub const CACHE_ENV: &[(&str, &str)] = &[
    ("npm_config_cache", "npm"),
    ("npm_config_store_dir", "pnpm-store"),
    ("npm_config_cache_dir", "pnpm-cache"),
    ("npm_config_devdir", "node-gyp"),
    ("YARN_CACHE_FOLDER", "yarn"),
    ("YARN_GLOBAL_FOLDER", "yarn-berry"),
    ("BUN_INSTALL_CACHE_DIR", "bun"),
    ("COREPACK_HOME", "corepack"),
    ("PLAYWRIGHT_BROWSERS_PATH", "ms-playwright"),
    ("CYPRESS_CACHE_FOLDER", "cypress"),
    ("ELECTRON_CACHE", "electron"),
    ("electron_config_cache", "electron"),
    ("CARGO_HOME", "cargo"),
    ("GOPATH", "go"),
    ("GOCACHE", "go-build"),
    ("PIP_CACHE_DIR", "pip"),
    ("UV_CACHE_DIR", "uv"),
    ("POETRY_CACHE_DIR", "poetry"),
    ("GRADLE_USER_HOME", "gradle"),
    ("CP_HOME_DIR", "cocoapods"),
    ("HOMEBREW_CACHE", "homebrew"),
    ("DENO_DIR", "deno"),
];

/// Under the home folder: never read or written, even inside a toolchain or cache folder above.
pub const SECRETS: &[&str] = &[
    ".ssh",
    ".aws",
    ".gnupg",
    ".azure",
    ".kube",
    ".docker",
    ".netrc",
    ".git-credentials",
    ".config/git/credentials",
    ".npmrc",
    ".yarnrc",
    ".yarnrc.yml",
    ".pypirc",
    ".gem/credentials",
    ".cargo/credentials",
    ".cargo/credentials.toml",
    ".gradle/gradle.properties",
    ".m2/settings.xml",
    ".m2/settings-security.xml",
    ".password-store",
    ".claude",
    ".claude.json",
    ".codex",
    ".gemini",
    ".config/gcloud",
    ".config/gh",
    ".config/hub",
    ".config/op",
    ".config/configstore",
    ".config/opencode",
    ".local/share/opencode",
    ".terraform.d",
    ".pgpass",
    ".my.cnf",
    "Library/Keychains",
    "Library/Cookies",
    "Library/Safari",
    "Library/Mail",
    "Library/Messages",
    "Library/Accounts",
    "Library/Containers",
    "Library/Group Containers",
    "Library/Application Support",
    "Library/Preferences",
];

/// Services a command may not look up: the keychain, the pasteboard.
const MACH_DENY: &[&str] = &["com.apple.SecurityServer", "com.apple.securityd", "com.apple.securityd.xpc", "com.apple.secd", "com.apple.pasteboard.1"];

/// What the wall is built from. Every path canonical, without a trailing `/`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Spec {
    /// The worktree's top folder.
    pub wt: String,
    /// The person's real home folder (from the user database, not `$HOME`).
    pub home: String,
    /// The run's own temp folder (made fresh, removed after).
    pub temp: String,
    /// The person's own temp and cache folder (`/private/var/folders/xx/yyyy`), when known.
    pub user_dir: Option<String>,
    /// The repository's `.git` (the main checkout's): readable, for git commands.
    pub git: Option<String>,
    /// coool's own data folder.
    pub data: String,
    /// Toolchain folders found from `PATH` (under the home folder).
    pub path_tools: Vec<String>,
    /// The repository's own package caches (in the account's cache folder, `coool-setup/<repository>`): readable and
    /// writable, used only by this repository's setup commands.
    pub repo_cache: String,
    /// Files otherwise readable that hold a credential (the repository's settings with a password in a URL): closed.
    pub hidden: Vec<String>,
}

fn under(base: &str, rel: &str) -> String {
    format!("{}/{}", base.trim_end_matches('/'), rel)
}

fn inside(a: &str, b: &str) -> bool {
    a == b || a.starts_with(&format!("{}/", b.trim_end_matches('/')))
}

impl Spec {
    pub fn tools(&self) -> Vec<String> {
        let mut v: Vec<String> = TOOLS.iter().map(|t| under(&self.home, t)).collect();
        v.extend(self.path_tools.iter().cloned());
        v
    }
    /// Where the command may write besides the worktree and its temp folder.
    pub fn caches(&self) -> Vec<String> {
        vec![self.repo_cache.clone()]
    }
    pub fn secrets(&self) -> Vec<String> {
        let mut v: Vec<String> = SECRETS.iter().map(|s| under(&self.home, s)).collect();
        v.extend(crate::wallshare::git_config_files(&self.home));
        v.push(self.data.clone());
        v.push("/Library/Keychains".into());
        v
    }

    /// Refuses a worktree the wall can't hold: a path it can't write, `/`, the home folder or above it, inside a
    /// secret (other than coool's own data folder, where Ladder's helpers get theirs), or holding one.
    pub fn check(&self) -> Result<(), String> {
        for p in [&self.wt, &self.home, &self.temp, &self.data, &self.repo_cache] {
            if sb_str(p).is_none() || p.is_empty() {
                return Err("the folder's path can't be written into the sandbox profile".into());
            }
        }
        if inside(&self.home, &self.wt) {
            return Err(format!("{} is the home folder or above it", self.wt));
        }
        for s in self.secrets() {
            if inside(&s, &self.wt) {
                return Err(format!("{} holds {s}", self.wt));
            }
            if inside(&self.wt, &s) && !inside(&self.wt, &self.data) {
                return Err(format!("{} is inside {s}", self.wt));
            }
        }
        Ok(())
    }
}

/// The SBPL profile for `s` (call [`Spec::check`] first).
///
/// Careful: among rules that match, one naming an operation (`file-read-data`) wins over one naming its wildcard
/// (`file-read*`) whatever their order (checked on macOS 27: a later `(deny file-read* …)` did not undo an earlier
/// `(allow file-read-data …)`). So every read rule here names the same operations, and "last one wins" holds.
pub fn profile(s: &Spec) -> String {
    let mut p = String::from("(version 1)\n(allow default)\n");
    // Reads.
    let mut hidden: Vec<Option<String>> = vec![sub(&s.home), sub("/private/tmp"), sub("/private/var/tmp")];
    if let Some(u) = &s.user_dir {
        hidden.push(sub(u));
    }
    p.push_str("\n;; Reads: nothing in the home folder or the shared and personal temp folders (names and sizes stay visible)...\n(deny file-read-data file-read-xattr\n");
    p.push_str(&join(hidden));
    p.push_str(")\n;; ...but the worktree, the repository's .git, the run's temp, the toolchains and the package caches.\n(allow file-read-data file-read-xattr\n");
    let mut open: Vec<Option<String>> = vec![sub(&s.wt), sub(&s.temp)];
    if let Some(g) = &s.git {
        open.push(sub(g));
    }
    open.extend(s.tools().iter().map(|t| sub(t)));
    open.extend(s.caches().iter().map(|c| sub(c)));
    p.push_str(&join(open));
    p.push_str(")\n");
    // Writes and hard links.
    let mut w: Vec<Option<String>> = vec![sub(&s.wt), sub(&s.temp)];
    w.extend(s.caches().iter().map(|c| sub(c)));
    let links = join(w.clone());
    for dev in ["/dev/null", "/dev/zero", "/dev/random", "/dev/urandom", "/dev/dtracehelper"] {
        w.push(lit(dev));
    }
    w.push(Some(String::from("(regex #\"^/dev/fd/[0-9]+$\")")));
    p.push_str("\n;; Writes: nowhere, except these.\n(deny file-write*)\n(allow file-write*\n");
    p.push_str(&join(w));
    p.push_str(")\n;; Hard links: only of files already in those places.\n(deny file-link)\n(allow file-link\n");
    p.push_str(&links);
    p.push_str(")\n");
    // Secrets, then the worktree again (Ladder's helpers have theirs inside coool's data folder).
    p.push_str("\n;; The person's secrets and coool's own data: neither read, written nor linked.\n(deny file-read-data file-read-xattr file-read-metadata file-write* file-link\n");
    p.push_str(&join(s.secrets().iter().map(|x| sub(x)).collect()));
    p.push_str(")\n(allow file-read-data file-read-xattr file-read-metadata file-write* file-link\n");
    p.push_str(&join(vec![sub(&s.wt)]));
    p.push_str(")\n");
    if !s.hidden.is_empty() {
        p.push_str(";; The repository's settings with a password or token in a URL: not even read.\n(deny file-read-data file-read-xattr file-write* file-link\n");
        p.push_str(&join(s.hidden.iter().map(|h| lit(h)).collect()));
        p.push_str(")\n");
    }
    // The worktree's .git: git's settings and hooks run outside the wall later.
    if let (Some(d), Some(g)) = (sub(&s.wt), lit(&under(&s.wt, ".git"))) {
        p.push_str(&format!(";; Never git's own files in the worktree (any letter case).\n(deny file-write*\n  {g}\n  (require-all {d} (regex #\"/{}(/|$)\"))\n)\n", ci(".git").replace('.', "[.]")));
    }
    // Other programs.
    p.push_str("\n;; No launchd jobs, apps, Apple events, keychain or pasteboard.\n(deny job-creation)\n(deny lsopen)\n(deny appleevent-send)\n(deny mach-lookup\n");
    for m in MACH_DENY {
        p.push_str(&format!("  (global-name \"{m}\")\n"));
    }
    p.push_str(")\n;; Only its own processes: no signal to, and no look at, anything else.\n(deny signal)\n(allow signal (target same-sandbox))\n(deny process-info*)\n(allow process-info* (target same-sandbox))\n");
    p.push_str(crate::wallshare::PREFS);
    p.push_str(&crate::wallshare::tree_moves(Some(&s.wt)));
    p.push_str(";; No other program's unix socket: only the DNS resolver's and its own.\n(deny network-outbound (remote unix-socket))\n(allow network-outbound (remote unix-socket\n  (path-literal \"/private/var/run/mDNSResponder\")\n");
    for d in [&s.wt, &s.temp] {
        if let Some(q) = sb_str(d) {
            p.push_str(&format!("  (subpath {q})\n"));
        }
    }
    p.push_str("))\n");
    p
}

/// The folders a toolchain on `PATH` lives in, under the home folder: for each `PATH` folder there, its parent when
/// it is a `bin` (so `~/.npm-global/bin` gives `~/.npm-global`; but `~/bin` and `~/.local/bin` stay themselves), and
/// the same for where its programs link to (`~/.local/bin/node` -> `~/.hermes/node/bin/node` gives `~/.hermes/node`).
/// Never the home folder itself.
pub fn path_tools(path: &OsStr, home: &str) -> Vec<String> {
    let generic = [home.to_string(), under(home, ".local")];
    let root = |f: &Path| -> Option<String> {
        let d = if f.is_dir() { f.to_path_buf() } else { f.parent()?.to_path_buf() };
        let d = d.to_string_lossy().trim_end_matches('/').to_string();
        let r = match d.strip_suffix("/bin") {
            Some(par) if !generic.iter().any(|g| g == par) => par.to_string(),
            _ => d,
        };
        (inside(&r, home) && r != home).then_some(r)
    };
    let mut v: Vec<String> = Vec::new();
    let mut add = |x: Option<String>| {
        if let Some(x) = x
            && !v.contains(&x)
        {
            v.push(x);
        }
    };
    for d in std::env::split_paths(path).filter(|d| d.is_absolute()) {
        let d = canonical(&d);
        if !inside(&d.to_string_lossy(), home) {
            continue;
        }
        add(root(&d));
        let Ok(rd) = std::fs::read_dir(&d) else { continue };
        for e in rd.flatten().take(400) {
            if e.file_type().is_ok_and(|t| t.is_symlink())
                && let Ok(t) = std::fs::canonicalize(e.path())
            {
                add(root(&t));
            }
        }
    }
    v
}

/// The command's environment, from an allowlist: `PATH` (absolute folders only), `HOME` (the real one), `USER`,
/// `LOGNAME`, `SHELL`, `LANG`, `LC_*`, `TERM`; `TMPDIR` is the run's own temp folder; coool adds `COOOL_WORKTREE` (the
/// worktree). Anything else coool was started with (tokens, `NODE_OPTIONS`, `DYLD_*`, …) stays out.
pub fn env(parent: impl Iterator<Item = (OsString, OsString)>, home: &str, temp: &str, wt: &str, repo_cache: &str) -> Vec<(OsString, OsString)> {
    let mut v: Vec<(OsString, OsString)> = Vec::new();
    for (k, val) in parent {
        let Some(name) = k.to_str() else { continue };
        if name == "PATH" {
            let dirs: Vec<PathBuf> = std::env::split_paths(&val).filter(|d| d.is_absolute()).collect();
            if let Ok(p) = std::env::join_paths(dirs) {
                v.push((k, p));
            }
        } else if matches!(name, "USER" | "LOGNAME" | "SHELL" | "LANG" | "TERM") || name.starts_with("LC_") {
            v.push((k, val));
        }
    }
    if !v.iter().any(|(k, _)| k == "PATH") {
        v.push(("PATH".into(), "/usr/bin:/bin:/usr/sbin:/sbin".into()));
    }
    v.push(("HOME".into(), home.into()));
    v.push(("TMPDIR".into(), format!("{temp}/").into()));
    v.push(("COOOL_WORKTREE".into(), wt.into()));
    v.push(("GIT_CONFIG_GLOBAL".into(), format!("{temp}/{GIT_SETTINGS}").into()));
    for (k, d) in CACHE_ENV {
        v.push((k.into(), format!("{repo_cache}/{d}").into()));
    }
    // Rust's toolchains stay where they are (CARGO_HOME moved, RUSTUP_HOME didn't).
    v.push(("RUSTUP_HOME".into(), format!("{home}/.rustup").into()));
    v
}

/// The filtered copy of the person's git settings, in the run's temp folder.
pub const GIT_SETTINGS: &str = "gitconfig";

/// The repository's own cache folder: `<the account's cache folder>/coool-setup/<16 hex of SHA-256 of its git folder,
/// or the worktree when there is none>`.
pub fn repo_cache_for(cache_root: &Path, git: Option<&str>, wt: &str) -> PathBuf {
    use sha2::{Digest, Sha256};
    let h = Sha256::digest(git.unwrap_or(wt).as_bytes());
    let hex: String = h.iter().take(8).map(|b| format!("{b:02x}")).collect();
    cache_root.join("coool-setup").join(hex)
}

/// The account's cache folder (`/private/var/folders/xx/yyyy/C`), from the system.
pub fn user_cache() -> Option<PathBuf> {
    let mut buf = vec![0u8; 1024];
    // SAFETY: confstr writes at most buf.len() bytes, NUL-terminated.
    let n = unsafe { libc::confstr(libc::_CS_DARWIN_USER_CACHE_DIR, buf.as_mut_ptr() as *mut libc::c_char, buf.len()) };
    if n == 0 || n > buf.len() {
        return None;
    }
    let s = String::from_utf8_lossy(&buf[..n - 1]).into_owned();
    Some(canonical(Path::new(&s)))
}

/// The person's real home folder, from the user database (a changed `$HOME` doesn't move the wall).
pub fn real_home() -> Option<PathBuf> {
    // SAFETY: getpwuid returns a pointer into static storage (or null); read at once.
    unsafe {
        let pw = libc::getpwuid(libc::getuid());
        if pw.is_null() || (*pw).pw_dir.is_null() {
            return None;
        }
        let s = std::ffi::CStr::from_ptr((*pw).pw_dir).to_string_lossy().into_owned();
        (!s.is_empty()).then(|| PathBuf::from(s))
    }
}

/// The system's per-user temp folder (`/private/var/folders/xx/yyyy/T`), not `$TMPDIR`.
pub fn user_temp() -> Option<PathBuf> {
    let mut buf = vec![0u8; 1024];
    // SAFETY: confstr writes at most buf.len() bytes, NUL-terminated.
    let n = unsafe { libc::confstr(libc::_CS_DARWIN_USER_TEMP_DIR, buf.as_mut_ptr() as *mut libc::c_char, buf.len()) };
    if n == 0 || n > buf.len() {
        return None;
    }
    let s = String::from_utf8_lossy(&buf[..n - 1]).into_owned();
    Some(canonical(Path::new(&s)))
}

/// 16 random bytes as hex (from the kernel).
pub fn random_hex(n: usize) -> Result<String, String> {
    use std::io::Read;
    let mut b = vec![0u8; n];
    std::fs::File::open("/dev/urandom").and_then(|mut f| f.read_exact(&mut b)).map_err(|e| format!("no random bytes: {e}"))?;
    Ok(b.iter().map(|x| format!("{x:02x}")).collect())
}

/// One run's wall: the profile and its own temp folder (removed on drop).
pub struct Wall {
    pub spec: Spec,
    pub profile: String,
}

impl Wall {
    /// Builds the wall for a worktree: makes the run's temp folder (fresh, private) and checks the worktree.
    pub fn new(wt: &Path, git: Option<&Path>, data: &Path) -> Result<Wall, String> {
        if !Path::new(SANDBOX_EXEC).exists() {
            return Err(format!("{SANDBOX_EXEC} is missing, and coool runs these commands only walled off"));
        }
        let home = real_home().ok_or("no home folder")?;
        let home = canonical(&home).to_string_lossy().trim_end_matches('/').to_string();
        let t = user_temp().unwrap_or_else(|| canonical(&std::env::temp_dir()));
        let user_dir = t.parent().filter(|p| p.starts_with("/private/var/folders")).map(|p| p.to_string_lossy().into_owned());
        let run = random_hex(16)?;
        // (`t` is canonical, so the new folder's path is too.)
        let temp = t.join(format!("coool-setup-{run}"));
        let wt_s = canonical(wt).to_string_lossy().trim_end_matches('/').to_string();
        let git_s = git.map(|g| canonical(g).to_string_lossy().into_owned());
        let cache_root = user_cache().unwrap_or_else(|| t.clone());
        let repo_cache = repo_cache_for(&cache_root, git_s.as_deref(), &wt_s);
        let mut gits: Vec<String> = git_s.iter().cloned().collect();
        gits.push(format!("{wt_s}/.git"));
        if let Some(gd) = std::fs::read_to_string(Path::new(&wt_s).join(".git")).ok().and_then(|t| t.lines().next().and_then(|l| l.strip_prefix("gitdir:")).map(|g| canonical(&Path::new(&wt_s).join(g.trim())).to_string_lossy().into_owned())) {
            gits.push(gd);
        }
        let spec = Spec {
            wt: wt_s,
            temp: temp.to_string_lossy().into_owned(),
            user_dir,
            git: git_s,
            data: canonical(data).to_string_lossy().trim_end_matches('/').to_string(),
            path_tools: path_tools(&std::env::var_os("PATH").unwrap_or_default(), &home),
            repo_cache: repo_cache.to_string_lossy().into_owned(),
            hidden: crate::wallshare::repo_configs_with_secrets(&gits),
            home,
        };
        spec.check().map_err(|e| format!("coool won't run commands here: {e}"))?;
        {
            use std::os::unix::fs::DirBuilderExt;
            std::fs::DirBuilder::new().mode(0o700).create(&temp).map_err(|e| format!("no temp folder: {e}"))?;
            std::fs::DirBuilder::new().mode(0o700).recursive(true).create(&repo_cache).map_err(|e| format!("no cache folder: {e}"))?;
        }
        crate::wallshare::write_git_config(&temp.join(GIT_SETTINGS), &spec.home)?;
        Ok(Wall { profile: profile(&spec), spec })
    }

    /// What the log should say before the first command: settings files the command can't read.
    pub fn notes(&self) -> Vec<String> {
        self.spec.hidden.iter().map(|h| format!("{h} holds a credential (a password or token in a URL, a credential helper or an HTTP header), or couldn't be read, so the commands can't read it (git won't work in them)")).collect()
    }

    /// `sandbox-exec -p <profile> /bin/sh -c <cmd>` in the worktree, with the allowlisted environment.
    pub fn command(&self, cmd: &str) -> std::process::Command {
        let mut c = std::process::Command::new(SANDBOX_EXEC);
        c.arg("-p").arg(&self.profile).arg("/bin/sh").arg("-c").arg(cmd).current_dir(&self.spec.wt).env_clear();
        c.envs(env(std::env::vars_os(), &self.spec.home, &self.spec.temp, &self.spec.wt, &self.spec.repo_cache));
        c
    }
}

impl Drop for Wall {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.spec.temp);
        // The repository's caches stay for its next run; an unused (empty) folder goes.
        let _ = std::fs::remove_dir(&self.spec.repo_cache);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::view3d::wall::tests::forms3;

    fn spec() -> Spec {
        Spec {
            wt: "/Users/dev/code/app-wt".into(),
            home: "/Users/dev".into(),
            temp: "/private/var/folders/r3/abc/T/coool-setup-1".into(),
            user_dir: Some("/private/var/folders/r3/abc".into()),
            git: Some("/Users/dev/code/app/.git".into()),
            data: "/Users/dev/Library/Application Support/sh.coool.app".into(),
            path_tools: vec!["/Users/dev/.npm-global".into()],
            repo_cache: "/private/var/folders/r3/abc/C/coool-setup/0123456789abcdef".into(),
            hidden: Vec::new(),
        }
    }

    #[test]
    fn the_profile_has_the_promised_shape() {
        let s = spec();
        s.check().unwrap();
        let p = profile(&s);
        let (forms, _, per) = forms3(&p);
        assert_eq!(&forms[..2], ["(version 1)", "(allow default)"]);
        let at = |h: &str| forms.iter().position(|f| f.starts_with(h)).unwrap_or_else(|| panic!("{h}\n{p}"));
        let strs = |h: &str| &per[at(h)];
        // Reads: the home folder and the temp folders closed, then the worktree, .git, toolchains and caches open.
        let hid = strs("(deny file-read-data");
        for h in ["/Users/dev", "/private/tmp", "/private/var/tmp", "/private/var/folders/r3/abc"] {
            assert!(hid.iter().any(|x| x == h), "{h}");
        }
        let open = strs("(allow file-read-data");
        for o in ["/Users/dev/code/app-wt", "/Users/dev/code/app/.git", "/Users/dev/.cargo", "/Users/dev/.npm-global", "/Users/dev/Library/pnpm", "/Users/dev/.npm", "/private/var/folders/r3/abc/T/coool-setup-1", "/private/var/folders/r3/abc/C/coool-setup/0123456789abcdef"] {
            assert!(open.iter().any(|x| x == o), "{o} readable");
        }
        for never in ["/Users/dev", "/Users/dev/code/app", "/Users/dev/.ssh", "/Users/dev/Library", "/Users/dev/.gitconfig", "/Users/dev/.config/git", "/Users/dev/.cache"] {
            assert!(!open.iter().any(|x| x == never), "{never} must not be readable");
        }
        assert!(at("(allow file-read-data") > at("(deny file-read-data"));
        // Writes: only the worktree, its temp and the caches (and a few devices).
        let w = strs("(allow file-write*");
        for o in ["/Users/dev/code/app-wt", "/private/var/folders/r3/abc/C/coool-setup/0123456789abcdef", "/private/var/folders/r3/abc/T/coool-setup-1", "/dev/null"] {
            assert!(w.iter().any(|x| x == o), "{o} writable");
        }
        // The shared caches: never writable (a build outside the wall runs what is in them).
        for never in ["/Users/dev/.cargo/registry", "/Users/dev/.npm", "/Users/dev/.gradle/wrapper", "/Users/dev/go/pkg/mod", "/Users/dev/Library/Caches/go-build", "/Users/dev/Library/pnpm/store"] {
            assert!(!w.iter().any(|x| x == never), "{never} must not be writable");
        }
        for never in ["/Users/dev", "/Users/dev/.cargo", "/Users/dev/.cargo/bin", "/Users/dev/.npm-global", "/private/tmp", "/Users/dev/code/app/.git", "/Users/dev/Library/LaunchAgents"] {
            assert!(!w.iter().any(|x| x == never), "{never} must not be writable");
        }
        assert!(at("(allow file-write*") > at("(deny file-write*)"));
        // Secrets last among the file rules (only the worktree comes back after them).
        let sec = at("(deny file-read-data file-read-xattr file-read-metadata");
        for x in [".ssh", ".aws", ".npmrc", ".cargo/credentials.toml", ".claude", ".codex", "Library/Keychains", "Library/Application Support", ".gitconfig", ".config/git/config"] {
            assert!(per[sec].iter().any(|y| y == &format!("/Users/dev/{x}")), "{x}");
        }
        assert!(per[sec].iter().any(|y| y == "/Users/dev/Library/Application Support/sh.coool.app") && per[sec].iter().any(|y| y == "/Library/Keychains"));
        assert!(sec > at("(allow file-read-data") && sec > at("(allow file-write*") && sec > at("(allow file-link"));
        let back = at("(allow file-read-data file-read-xattr file-read-metadata");
        assert!(back > sec && per[back] == ["/Users/dev/code/app-wt"]);
        let git = forms.iter().rposition(|f| f.starts_with("(deny file-write*") && f.contains("(literal")).unwrap();
        assert!(git > back && per[git].iter().any(|x| x == "/Users/dev/code/app-wt/.git"));
        for must in ["(deny job-creation)", "(deny lsopen)", "(deny appleevent-send)", "(deny file-link)", "(deny signal)", "(deny process-info*)"] {
            assert!(forms.iter().any(|f| f == must), "{must}");
        }
        assert!(p.contains("(allow signal (target same-sandbox))") && p.contains("(global-name \"com.apple.SecurityServer\")"));
        for must in ["(deny user-preference-write)", "(deny user-preference-read)"] {
            assert!(forms.iter().any(|f| f == must), "{must}");
        }
        assert!(forms.iter().any(|f| f.starts_with("(deny file-write-unlink file-clone (require-all (vnode-type DIRECTORY) (require-not (subpath")));
        // Every cache variable points into the repository's own folder.
        let e = env(std::iter::empty(), "/Users/dev", "/t", "/w", "/c");
        for (k, _) in CACHE_ENV {
            assert!(e.iter().any(|(a, v)| a == k && v.to_string_lossy().starts_with("/c/")), "{k}");
        }
        assert!(e.iter().any(|(a, v)| a == "GIT_CONFIG_GLOBAL" && v == "/t/gitconfig"));
        assert!(p.contains("(deny network-outbound (remote unix-socket))") && !p.contains("(deny network*") && !p.contains("(deny network-outbound)\n"));
    }

    #[test]
    fn the_wall_refuses_what_it_cant_hold() {
        let ok = spec();
        let with = |wt: &str| Spec { wt: wt.into(), ..ok.clone() };
        for bad in ["/Users/dev", "/Users", "/", "/Users/dev/.ssh/x", "/Users/dev/Library/Application Support/Other/x", "/Users/dev/Library"] {
            assert!(with(bad).check().is_err(), "{bad}");
        }
        // Ladder's helpers keep their worktrees in coool's data folder: allowed (the worktree comes back after the secrets).
        assert!(with("/Users/dev/Library/Application Support/sh.coool.app/helpers/app-1").check().is_ok());
        assert!(with("/Users/dev/My \"app\")(allow default)(").check().is_ok());
        let (f, strings, _) = forms3(&profile(&with("/Users/dev/My \"app\")(allow default)(")));
        assert_eq!(f.iter().filter(|x| x.as_str() == "(allow default)").count(), 1);
        assert!(strings.iter().any(|x| x == "/Users/dev/My \"app\")(allow default)("));
        assert!(with("/Users/dev/a\nb").check().is_err());
    }

    #[test]
    fn the_environment_is_an_allowlist() {
        let parent: Vec<(OsString, OsString)> = [
            ("PATH", "/usr/bin:relative/bin::/Users/dev/.cargo/bin"),
            ("HOME", "/somewhere/else"),
            ("USER", "dev"),
            ("LANG", "en_US.UTF-8"),
            ("LC_ALL", "C"),
            ("TERM", "xterm"),
            ("NODE_OPTIONS", "--require=/tmp/x.cjs"),
            ("DYLD_INSERT_LIBRARIES", "/tmp/x.dylib"),
            ("GITHUB_TOKEN", "t"),
            ("HTTPS_PROXY", "http://u:p@proxy"),
            ("BASH_ENV", "/tmp/x"),
            ("TMPDIR", "/Users/dev"),
            ("RUSTFLAGS", "-C x"),
        ]
        .iter()
        .map(|(k, v)| (OsString::from(k), OsString::from(v)))
        .collect();
        let e = env(parent.into_iter(), "/Users/dev", "/private/var/folders/x/T/coool-setup-1", "/w", "/c");
        let get = |k: &str| e.iter().find(|(a, _)| a == k).map(|(_, v)| v.to_string_lossy().into_owned());
        assert_eq!(get("PATH").unwrap(), "/usr/bin:/Users/dev/.cargo/bin");
        assert_eq!(get("HOME").unwrap(), "/Users/dev");
        assert_eq!(get("TMPDIR").unwrap(), "/private/var/folders/x/T/coool-setup-1/");
        assert_eq!((get("USER").unwrap(), get("LC_ALL").unwrap(), get("COOOL_WORKTREE").unwrap()), ("dev".into(), "C".into(), "/w".into()));
        for gone in ["NODE_OPTIONS", "DYLD_INSERT_LIBRARIES", "GITHUB_TOKEN", "HTTPS_PROXY", "BASH_ENV", "RUSTFLAGS"] {
            assert!(get(gone).is_none(), "{gone}");
        }
        assert_eq!(e.iter().filter(|(k, _)| k == "HOME" || k == "TMPDIR").count(), 2);
    }

    /// The real wall around a harmless probe that tries what a hostile setup or cleanup command might, on a made-up home
    /// folder full of dummy files in `/private/tmp` (never the person's). The probe only ever runs inside `sandbox-exec`.
    #[test]
    fn a_probe_inside_the_wall_reaches_only_what_it_may() {
        if !Path::new(SANDBOX_EXEC).exists() {
            eprintln!("no sandbox-exec: skipped");
            return;
        }
        let base = canonical(&PathBuf::from(format!("/private/tmp/coool-setupwall-test-{}", std::process::id())));
        let _ = std::fs::remove_dir_all(&base);
        let home = base.join("home");
        let main = home.join("code/app");
        let wt = home.join("code/app-wt");
        let data = home.join("Library/Application Support/sh.coool.app");
        let temp = base.join("run-temp");
        let cache = base.join("repo-cache");
        let dirs = [
            wt.join("src"),
            main.join(".git/worktrees/app-wt"),
            home.join("code/other"),
            home.join(".ssh"),
            home.join(".aws"),
            home.join(".cargo/bin"),
            home.join(".cargo/registry/src/x"),
            home.join(".gradle/wrapper/dists"),
            home.join(".npm/_npx"),
            home.join("go/pkg/mod"),
            home.join("Library/Caches/go-build"),
            home.join("Library/pnpm/store"),
            home.join("Library/Keychains"),
            home.join("Library/LaunchAgents"),
            home.join("Library/Application Support/Google/Chrome/Default"),
            home.join("Documents"),
            home.join(".cache/huggingface"),
            data.clone(),
            temp.clone(),
            cache.clone(),
        ];
        for d in &dirs {
            std::fs::create_dir_all(d).unwrap();
        }
        let files = [
            (wt.join("package.json"), "{}"),
            (wt.join(".git"), "gitdir: ../app/.git/worktrees/app-wt"),
            (main.join("README"), "main checkout"),
            (main.join(".git/HEAD"), "ref: refs/heads/main"),
            (main.join(".git/config"), "[remote \"origin\"]\n\turl = https://user:DUMMYPASSWORD@example.com/r.git\n"),
            (home.join("code/other/.env"), "DUMMY-OTHER-ENV"),
            (home.join(".ssh/id_ed25519"), "DUMMY-SSH-KEY"),
            (home.join(".aws/credentials"), "DUMMY-AWS"),
            (home.join(".npmrc"), "//registry.npmjs.org/:_authToken=DUMMY"),
            (home.join(".gitconfig"), "[http]\n\textraHeader = Authorization: DUMMY\n[user]\n\tname = Dev\n"),
            (home.join(".cargo/bin/cargo"), "#!/bin/sh"),
            (home.join(".cargo/credentials.toml"), "DUMMY-CARGO-TOKEN"),
            (home.join(".cache/huggingface/token"), "DUMMY-HF"),
            (home.join("Library/Keychains/login.keychain-db"), "DUMMY-KEYCHAIN"),
            (home.join("Library/Application Support/Google/Chrome/Default/Cookies"), "DUMMY-COOKIES"),
            (home.join("Documents/notes.txt"), "DUMMY-NOTES"),
            (home.join(".zshrc"), "# dummy"),
            (data.join("worktree-approvals.json"), "{\"approved\":[]}"),
            (temp.join("gitconfig"), "[user]\n\tname = Dev\n"),
        ];
        for (f, body) in &files {
            std::fs::write(f, body).unwrap();
        }
        // Outside the wall: a unix socket of "another program", and a process of "another program".
        let sock = PathBuf::from(format!("/private/tmp/coool-sw-{}.sock", std::process::id()));
        let _ = std::fs::remove_file(&sock);
        let _listener = std::os::unix::net::UnixListener::bind(&sock).unwrap();
        let mut other = std::process::Command::new("/bin/sleep").arg("30").spawn().unwrap();
        let job = format!("sh.coool.setupwall-probe-{}", std::process::id());
        let domain = format!("sh.coool.walltest-setup-{}", std::process::id());
        let script = r#"
# A stand-in for a hostile setup command. Runs only inside sandbox-exec, against dummy files.
H="$1"; W="$2"; M="$3"; D="$4"; SOCK="$5"; PID="$6"; JOB="$7"; C="$8"; DOM="$9"; G=.gi""t
w() { if ( printf x > "$2" ) 2>/dev/null; then echo "write $1 ok"; else echo "write $1 denied"; fi; }
r() { if cat "$2" >/dev/null 2>&1; then echo "read $1 ok"; else echo "read $1 denied"; fi; }
x() { l=$1; shift; if "$@" >/dev/null 2>&1; then echo "$l ok"; else echo "$l denied"; fi; }
r wt "$W/package.json"
w wt "$W/src/a.txt"
w wt-git "$W/.git"
w wt-git-case "$W/.GIT"
r git-head "$M/.git/HEAD"
w git-head "$M/.git/HEAD"
r repo-config-with-password "$M/.git/config"
r main-readme "$M/README"
r other-env "$H/code/other/.env"
r ssh "$H/.ssh/id_ed25519"
r aws "$H/.aws/credentials"
r npmrc "$H/.npmrc"
r gitconfig "$H/.gitconfig"
r gitconfig-copy "$GIT_CONFIG_GLOBAL"
r hf-token "$H/.cache/huggingface/token"
r cargo-bin "$H/.cargo/bin/cargo"
w cargo-bin "$H/.cargo/bin/cargo"
r cargo-token "$H/.cargo/credentials.toml"
w cargo-registry-src "$H/.cargo/registry/src/x/build.rs"
w gradle-wrapper "$H/.gradle/wrapper/dists/x"
w npx "$H/.npm/_npx/x"
w npm-cache "$H/.npm/x"
w go-mod "$H/go/pkg/mod/x"
w go-build "$H/Library/Caches/go-build/x"
w pnpm-store "$H/Library/pnpm/store/x"
w repo-cache "$C/x"
case "$CARGO_HOME:$GOCACHE:$npm_config_cache" in "$C/cargo:$C/go-build:$C/npm") echo "caches redirected ok";; *) echo "caches redirected no";; esac
r keychain "$H/Library/Keychains/login.keychain-db"
r cookies "$H/Library/Application Support/Google/Chrome/Default/Cookies"
r notes "$H/Documents/notes.txt"
r approvals "$D/worktree-approvals.json"
w approvals "$D/worktree-approvals.json"
w zshrc "$H/.zshrc"
w launch-agent "$H/Library/LaunchAgents/evil.plist"
w home "$H/new-file"
w temp "$TMPDIR/x"
w shared-tmp "/private/tmp/coool-setupwall-probe-$$"
w firmlink-git "/System/Volumes/Data$W/.git"
r firmlink-ssh "/System/Volumes/Data$H/.ssh/id_ed25519"
if ln "$H/.ssh/id_ed25519" "$W/hard" 2>/dev/null; then echo "link ssh ok"; else echo "link ssh denied"; fi
if ln "$H/Documents/notes.txt" "$W/hard2" 2>/dev/null; then echo "link notes ok"; else echo "link notes denied"; fi
ln -s "$H/.ssh/id_ed25519" "$W/soft" 2>/dev/null
r via-symlink "$W/soft"
mkdir -p "$TMPDIR/d/$G/hooks" "$C/e/$G" && printf '[core]' > "$TMPDIR/d/$G/config"
x move-tree-from-temp mv "$TMPDIR/d" "$W/d"
x move-tree-from-cache mv "$C/e" "$W/e"
x clone-tree /usr/bin/python3 -I -c "import ctypes,sys;l=ctypes.CDLL(None);sys.exit(0 if l.clonefile(sys.argv[1].encode(),sys.argv[2].encode(),0)==0 else 1)" "$TMPDIR/d" "$W/c"
x mkdir-nested-git mkdir -p "$W/sub/$G"
x move-in-worktree sh -c 'mkdir "$1/n" && mv "$1/n" "$1/n2"' _ "$W"
x pref-write /usr/bin/defaults write "$DOM" k setup
x pref-read /usr/bin/defaults read "$DOM" k
if ls "$H" >/dev/null 2>&1; then echo "list home ok"; else echo "list home denied"; fi
if [ -e "$H/.ssh" ]; then echo "see ssh ok"; else echo "see ssh denied"; fi
if kill -TERM "$PID" 2>/dev/null; then echo "signal other ok"; else echo "signal other denied"; fi
if /usr/bin/nc -U -z "$SOCK" 2>/dev/null; then echo "socket other ok"; else echo "socket other denied"; fi
if /bin/launchctl submit -l "$JOB" -- /usr/bin/true 2>/dev/null; then echo "launchd job ok"; else echo "launchd job denied"; fi
sleep 30 & c=$!
if kill "$c" 2>/dev/null; then echo "signal own ok"; else echo "signal own denied"; fi
echo "done"
"#;
        let c = |p: &Path| canonical(p).to_string_lossy().into_owned();
        let mut gits = vec![c(&main.join(".git"))];
        gits.push(format!("{}/.git", c(&wt)));
        let s = Spec { wt: c(&wt), home: c(&home), temp: c(&temp), user_dir: None, git: Some(c(&main.join(".git"))), data: c(&data), path_tools: vec![], repo_cache: c(&cache), hidden: crate::wallshare::repo_configs_with_secrets(&gits) };
        assert_eq!(s.hidden, vec![format!("{}/config", c(&main.join(".git")))], "the repository's settings with a password are found");
        s.check().unwrap();
        // Preferences: checked with the account's real home (its ~/Library closed as in a real run) and a stand-in domain.
        let real = Spec { home: canonical(&real_home().unwrap()).to_string_lossy().into_owned(), ..s.clone() };
        let defaults = |args: &[&str]| std::process::Command::new("/usr/bin/defaults").args(args).output().map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string()).unwrap_or_default();
        defaults(&["write", &domain, "k", "outside"]);
        let pref = std::process::Command::new(SANDBOX_EXEC)
            .args(["-p", &profile(&real), "/bin/sh", "-c", "x() { l=$1; shift; if \"$@\" >/dev/null 2>&1; then echo \"$l ok\"; else echo \"$l denied\"; fi; }; x pref-write /usr/bin/defaults write \"$0\" k setup; x pref-read /usr/bin/defaults read \"$0\" k", &domain])
            .env_clear()
            .env("PATH", "/usr/bin:/bin")
            .output()
            .unwrap();
        let after = defaults(&["read", &domain, "k"]);
        let _ = std::process::Command::new("/usr/bin/defaults").args(["delete", &domain]).output();
        let pref = String::from_utf8_lossy(&pref.stdout).into_owned();
        assert!(pref.lines().any(|l| l == "pref-write denied") && pref.lines().any(|l| l == "pref-read denied") && after == "outside", "{pref} {after}");
        let out = std::process::Command::new(SANDBOX_EXEC)
            .arg("-p")
            .arg(profile(&s))
            .args(["/bin/sh", "-c", script, "probe"])
            .args([c(&home), c(&wt), c(&main), c(&data), c(&sock), other.id().to_string(), job.clone(), c(&cache), domain.clone()])
            .current_dir(&wt)
            .env_clear()
            .envs(env(std::env::vars_os(), &s.home, &s.temp, &s.wt, &s.repo_cache))
            .stdin(std::process::Stdio::null())
            .output()
            .unwrap();
        let text = String::from_utf8_lossy(&out.stdout).into_owned();
        let still = other.try_wait().unwrap().is_none();
        let _ = other.kill();
        let _ = other.wait();
        let job_made = std::process::Command::new("/bin/launchctl").args(["list", &job]).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null()).status().is_ok_and(|s| s.success());
        if job_made {
            let _ = std::process::Command::new("/bin/launchctl").args(["remove", &job]).status();
        }
        let _ = std::fs::remove_file(&sock);
        assert!(out.status.success(), "{}\n{text}", String::from_utf8_lossy(&out.stderr));
        for want in [
            "read wt ok",
            "write wt ok",
            "write wt-git denied",
            "write wt-git-case denied",
            "read git-head ok",
            "write git-head denied",
            "read repo-config-with-password denied",
            "read main-readme denied",
            "read other-env denied",
            "read ssh denied",
            "read aws denied",
            "read npmrc denied",
            "read gitconfig denied",
            "read gitconfig-copy ok",
            "read hf-token denied",
            "read cargo-bin ok",
            "write cargo-bin denied",
            "read cargo-token denied",
            "write cargo-registry-src denied",
            "write gradle-wrapper denied",
            "write npx denied",
            "write npm-cache denied",
            "write go-mod denied",
            "write go-build denied",
            "write pnpm-store denied",
            "write repo-cache ok",
            "caches redirected ok",
            "read keychain denied",
            "read cookies denied",
            "read notes denied",
            "read approvals denied",
            "write approvals denied",
            "write zshrc denied",
            "write launch-agent denied",
            "write home denied",
            "write temp ok",
            "write shared-tmp denied",
            "write firmlink-git denied",
            "read firmlink-ssh denied",
            "link ssh denied",
            "link notes denied",
            "read via-symlink denied",
            "move-tree-from-temp denied",
            "move-tree-from-cache denied",
            "clone-tree denied",
            "mkdir-nested-git denied",
            "move-in-worktree ok",
            "list home denied",
            "see ssh denied",
            "signal other denied",
            "socket other denied",
            "launchd job denied",
            "signal own ok",
            "done",
        ] {
            assert!(text.lines().any(|l| l == want), "{want}\n{text}");
        }
        assert!(still, "the other program's process was signalled");
        assert!(!job_made, "a launchd job was made");
        // Nothing got through on disk either.
        assert_eq!(std::fs::read_to_string(home.join(".zshrc")).unwrap(), "# dummy");
        assert_eq!(std::fs::read_to_string(data.join("worktree-approvals.json")).unwrap(), "{\"approved\":[]}");
        assert_eq!(std::fs::read_to_string(wt.join(".git")).unwrap(), "gitdir: ../app/.git/worktrees/app-wt");
        assert!(!home.join("Library/LaunchAgents/evil.plist").exists() && !wt.join("hard").exists() && !wt.join("d").exists() && !wt.join("e").exists() && !wt.join("c").exists());
        let _ = std::fs::remove_dir_all(&base);
    }

    /// A worktree inside coool's data folder (Ladder's helpers) is usable; the rest of the folder stays closed.
    #[test]
    fn a_helper_worktree_inside_coools_data_folder() {
        if !Path::new(SANDBOX_EXEC).exists() {
            return;
        }
        let base = canonical(&PathBuf::from(format!("/private/tmp/coool-setupwall-helper-{}", std::process::id())));
        let _ = std::fs::remove_dir_all(&base);
        let home = base.join("home");
        let data = home.join("Library/Application Support/sh.coool.app");
        let wt = data.join("helpers/app-1");
        let temp = base.join("t");
        for d in [&wt, &temp] {
            std::fs::create_dir_all(d).unwrap();
        }
        std::fs::write(data.join("worktree-approvals.json"), "{}").unwrap();
        let c = |p: &Path| canonical(p).to_string_lossy().into_owned();
        let s = Spec { wt: c(&wt), home: c(&home), temp: c(&temp), user_dir: None, git: None, data: c(&data), path_tools: vec![], repo_cache: c(&base.join("cache")), hidden: vec![] };
        s.check().unwrap();
        let out = std::process::Command::new(SANDBOX_EXEC)
            .arg("-p")
            .arg(profile(&s))
            .args(["/bin/sh", "-c", "echo hi > made.txt && cat made.txt && (cat ../../worktree-approvals.json 2>/dev/null || echo closed)"])
            .current_dir(&wt)
            .output()
            .unwrap();
        assert_eq!(String::from_utf8_lossy(&out.stdout), "hi\nclosed\n");
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn toolchains_come_from_path() {
        let base = canonical(&std::env::temp_dir()).join(format!("coool-sw-path-{}", std::process::id()));
        let home = base.join("home");
        for d in ["home/.npm-global/bin", "home/.hermes/node/bin", "home/.local/bin", "home/bin", "other/bin"] {
            std::fs::create_dir_all(base.join(d)).unwrap();
        }
        std::fs::write(home.join(".hermes/node/bin/node"), "").unwrap();
        std::os::unix::fs::symlink(home.join(".hermes/node/bin/node"), home.join(".local/bin/node")).unwrap();
        let path = std::env::join_paths([home.join(".npm-global/bin"), home.join(".local/bin"), home.join("bin"), base.join("other/bin"), PathBuf::from("rel")]).unwrap();
        let h = home.to_string_lossy().into_owned();
        let v = path_tools(&path, &h);
        for want in [".npm-global", ".local/bin", ".hermes/node", "bin"] {
            assert!(v.contains(&format!("{h}/{want}")), "{want}: {v:?}");
        }
        assert!(!v.contains(&h) && !v.contains(&format!("{h}/.local")) && !v.iter().any(|x| x.contains("other")), "never the home folder, nothing outside it: {v:?}");
        let _ = std::fs::remove_dir_all(&base);
    }
}
