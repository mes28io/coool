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

/// Whether a file named `name` is one no wall lets be read inside a project: any name starting with `.env` (`.env`,
/// `.env.local`, `.envrc`, `.env-prod`; not the examples), `*.env`, [`SECRET_FILES`], [`SECRET_SUFFIXES`]. (`.npmrc` stays readable: npm needs a project's registry settings.)
pub fn secret_file(name: &str) -> bool {
    let n = super::policy::fold(name);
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
    let out = std::process::Command::new(git()?)
        .args(["-c", "core.fsmonitor=false", "rev-parse", "--git-path", "hooks"])
        .current_dir(dir)
        .env_clear()
        .env("HOME", dirs::home_dir().unwrap_or_default())
        .env("PATH", "/usr/bin:/bin")
        .stdin(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .output()
        .ok()
        .filter(|o| o.status.success())?;
    let p = String::from_utf8_lossy(&out.stdout).trim().to_string();
    if p.is_empty() {
        return None;
    }
    let abs = if Path::new(&p).is_absolute() { PathBuf::from(&p) } else { dir.join(&p) };
    let abs = super::policy::resolve_existing(&super::policy::normalize(&abs));
    let rel = abs.strip_prefix(dir).ok()?;
    let in_git = rel.components().next().is_some_and(|c| c.as_os_str().eq_ignore_ascii_case(".git"));
    (!in_git).then_some(abs)
}

/// Folders a protected-path walk doesn't enter (packages and build output: big, and nothing there is read as a
/// project's instructions).
pub const WALK_SKIP: &[&str] = &["node_modules", "target"];
/// The most entries a walk looks at, and how deep.
pub const WALK_MAX: usize = 200_000;
pub const WALK_DEPTH: usize = 40;

/// The protected paths existing in the project `dir` ([`super::policy::protected`]), not followed into (nor symlinks,
/// nor [`WALK_SKIP`]), plus `extra` (a hooks folder). `false` with them when the walk hit its limits.
pub fn protected_paths(dir: &Path, extra: &[PathBuf]) -> (Vec<PathBuf>, bool) {
    let mut found: Vec<PathBuf> = extra.iter().filter(|e| e.starts_with(dir) && e.as_path() != dir).cloned().collect();
    let mut stack: Vec<(PathBuf, usize)> = vec![(dir.to_path_buf(), 0)];
    let mut seen = 0usize;
    while let Some((d, depth)) = stack.pop() {
        let Ok(rd) = std::fs::read_dir(&d) else { continue };
        for e in rd.flatten() {
            seen += 1;
            if seen > WALK_MAX {
                return (found, false);
            }
            let p = e.path();
            let Ok(rel) = p.strip_prefix(dir) else { continue };
            if super::policy::protected(rel).is_some() {
                found.push(p);
                continue;
            }
            let Ok(t) = e.file_type() else { continue };
            if t.is_dir() && !WALK_SKIP.iter().any(|s| e.file_name().eq_ignore_ascii_case(s)) {
                if depth + 1 >= WALK_DEPTH {
                    return (found, false);
                }
                stack.push((p, depth + 1));
            }
        }
    }
    (found, true)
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

/// Whether coool's own program `exe` lies outside every folder a build chat's walls can write: the project `dir`,
/// any wall temp folder (`coool-lane-*`), OpenCode's folders in `home`. Compared by the folders' identity (device
/// and inode of the program's canonical path and each folder above it), so no other spelling of a path gets past.
/// A command in a wall that could change coool's program would run outside every wall next time coool starts.
pub fn exe_check(exe: &Path, dir: &Path, home: Option<&Path>) -> Result<(), String> {
    use std::os::unix::fs::MetadataExt;
    let exe = exe.canonicalize().map_err(|e| format!("coool's own program ({}) can't be found: {e}", exe.display()))?;
    let mut trees: Vec<PathBuf> = vec![dir.to_path_buf()];
    if let Some(h) = home {
        trees.extend(OPENCODE_STATE.iter().map(|s| h.join(s)));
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
        let (l, c) = claim_in(&[bp, fp]).unwrap();
        assert_eq!(c.port(), fp);
        drop(l);
        assert!(claim_in(&[bp, fp]).is_none(), "claimed here, even unbound");
        drop(c);
        assert!(claim_in(&[bp, fp]).is_some_and(|(_, c)| c.port() == fp));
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
        for f in ["pkg/.vscode/settings.json", "pkg/sub/AGENTS.md", "a/b/c/.github/copilot-instructions.md", "src/main.rs", "node_modules/x/AGENTS.md", "skills/s.md", "lib/skills/ok.md", ".git/HEAD"] {
            std::fs::create_dir_all(d.join(f).parent().unwrap()).unwrap();
            std::fs::write(d.join(f), "x").unwrap();
        }
        std::os::unix::fs::symlink("/private/tmp", d.join("link")).unwrap();
        let (mut found, complete) = protected_paths(&d, &[d.join("hooks")]);
        found.sort();
        assert!(complete);
        let rel: Vec<String> = found.iter().map(|p| p.strip_prefix(&d).unwrap().to_string_lossy().into_owned()).collect();
        assert_eq!(rel, [".git", "a/b/c/.github/copilot-instructions.md", "hooks", "pkg/.vscode", "pkg/sub/AGENTS.md", "skills"]);
        let g: Vec<String> = guarded_folders(&d, &found).iter().map(|p| p.strip_prefix(&d).unwrap().to_string_lossy().into_owned()).collect();
        assert_eq!(g, ["a", "a/b", "a/b/c", "a/b/c/.github", "pkg", "pkg/sub"]);
        let _ = std::fs::remove_dir_all(&d);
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
        let _ = std::fs::remove_dir_all(&d);
    }
}
