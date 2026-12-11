//! What the lane wall (`lanewall.rs`) and the setup wall (`setupwall.rs`) share: the rules that close what file rules
//! can't see, and the person's git settings as a wall may show them.
//!
//! Found on macOS 27 with stand-ins run only inside `sandbox-exec` (the tests in both walls prove each):
//! - Preferences go through `cfprefsd`, which reads and writes `~/Library/Preferences` on the caller's behalf:
//!   `(deny file-write*)` doesn't stop `defaults write`, and a closed `~/Library` doesn't stop `defaults read`. Only
//!   `user-preference-write` and `user-preference-read` do. The global domain stays readable (locale, text encoding).
//! - `rename(2)` and `clonefile(2)` are checked on the moved or cloned path only, never on what is inside it: a folder
//!   prepared elsewhere with a `.git` or an `AGENTS.md` in it lands in the project with them. So a directory outside the
//!   folder a command may shape can't be renamed or removed (`file-write-unlink`, checked on the source) or cloned
//!   (`file-clone`, also checked on the source). `mkdir` stays allowed everywhere it was: a tree built in place is
//!   checked name by name.
//! - Other processes: their paths, files and resources are closed (`process-info*`). Their arguments and environment
//!   (`sysctl kern.procargs2`) are NOT: no sandbox rule reaches that call (tried: `process-info*`, `sysctl-read` by
//!   name and prefix, `sysctl*`, a `(deny default)` profile). The OS itself hides them for Apple's own programs only.

use crate::view3d::wall::sub;

/// Preferences (through `cfprefsd`): none written, only the global domain read.
pub const PREFS: &str = ";; Preferences go through cfprefsd, past the file rules: none written; only the global domain read.\n(deny user-preference-write)\n(deny user-preference-read)\n(allow user-preference-read (preference-domain \"kCFPreferencesAnyApplication\"))\n";

/// Other processes: no look at their paths, files or resources (their own processes stay visible to them).
pub const PROCESSES: &str = ";; Other processes: nothing about them (their arguments and environment are past any sandbox rule).\n(deny process-info*)\n(allow process-info* (target same-sandbox))\n";

/// Directories outside `shaped` (the folder whose names the wall checks) can't be renamed, removed or cloned, so a tree
/// prepared elsewhere can't be moved in whole. `shaped` None: nowhere (read-only walls).
pub fn tree_moves(shaped: Option<&str>) -> String {
    let outside = match shaped.and_then(sub) {
        Some(d) => format!("(require-all (vnode-type DIRECTORY) (require-not {d}))"),
        None => "(vnode-type DIRECTORY)".to_string(),
    };
    format!(";; Folders from outside are never moved or cloned in whole (rename and clone check only the folder's own name).\n(deny file-write-unlink file-clone {outside})\n")
}

/// Whether a git URL or setting value can carry a credential: an HTTP(S) or FTP URL with any user part
/// (`https://TOKEN@host`, `https://user:pw@host`), or any other URL with a password (`ssh://git@host` is a plain user).
pub fn has_userinfo(v: &str) -> bool {
    let mut rest = v;
    while let Some(i) = rest.find("://") {
        let scheme: String = rest[..i].chars().rev().take_while(|c| c.is_ascii_alphanumeric() || "+.-".contains(*c)).collect::<Vec<_>>().into_iter().rev().collect::<String>().to_ascii_lowercase();
        let after = &rest[i + 3..];
        let auth_end = after.find(['/', '?', '#', ' ', '\t', '"', '\'']).unwrap_or(after.len());
        if let Some(at) = after[..auth_end].rfind('@') {
            let web = scheme.ends_with("http") || scheme.ends_with("https") || scheme.ends_with("ftp") || scheme.ends_with("ftps");
            if web || after[..at].contains(':') {
                return true;
            }
        }
        rest = after;
    }
    false
}

/// Whether a git setting may reach a walled command's copy of the person's global settings: not a credential helper,
/// an extra HTTP header, an include, an alias, or any value with a user or password in a URL.
pub fn git_key_ok(key: &str, value: &str) -> bool {
    let k = key.to_ascii_lowercase();
    let section = k.split('.').next().unwrap_or("");
    let name = k.rsplit('.').next().unwrap_or("");
    !(matches!(section, "credential" | "include" | "includeif" | "alias")
        || (section == "http" && matches!(name, "extraheader" | "cookiefile" | "proxyauthmethod"))
        || (section == "url" && has_userinfo(key))
        || has_userinfo(value))
}

/// The person's global git settings, filtered by [`git_key_ok`], as a config file (from `git config --list -z`'s
/// output: `key\nvalue\0` records). Values are quoted and escaped; keys that can't be written back are dropped.
pub fn filtered_git_config(list_z: &str) -> String {
    let mut out = String::from("# coool: a filtered copy of the person's global git settings (see wallshare.rs).\n");
    for rec in list_z.split('\0').filter(|r| !r.is_empty()) {
        let (key, value) = rec.split_once('\n').unwrap_or((rec, "true"));
        if !git_key_ok(key, value) || key.chars().any(|c| c.is_control()) {
            continue;
        }
        let Some((section, rest)) = key.split_once('.') else { continue };
        let (subsection, name) = match rest.rsplit_once('.') {
            Some((s, n)) => (Some(s), n),
            None => (None, rest),
        };
        if !section.chars().all(|c| c.is_ascii_alphanumeric() || c == '-') || !name.chars().all(|c| c.is_ascii_alphanumeric() || c == '-') || name.is_empty() {
            continue;
        }
        let esc = |s: &str| s.replace('\\', "\\\\").replace('"', "\\\"").replace('\n', "\\n").replace('\t', "\\t");
        match subsection {
            Some(s) => out.push_str(&format!("[{section} \"{}\"]\n", esc(s))),
            None => out.push_str(&format!("[{section}]\n")),
        }
        out.push_str(&format!("\t{name} = \"{}\"\n", esc(value)));
    }
    out
}

/// Writes the filtered copy of the person's global git settings to `dest` (read with `git config --global --list -z
/// --no-includes`, which runs nothing). An empty file when git or the settings are missing.
pub fn write_git_config(dest: &std::path::Path, home: &str) -> Result<(), String> {
    let git = ["/usr/bin/git", "/opt/homebrew/bin/git", "/usr/local/bin/git"].into_iter().find(|g| std::path::Path::new(g).exists());
    let list = git
        .and_then(|g| {
            std::process::Command::new(g)
                .args(["config", "--global", "--list", "-z", "--no-includes"])
                .env_clear()
                .env("HOME", home)
                .env("PATH", "/usr/bin:/bin")
                .env("GIT_CONFIG_NOSYSTEM", "1")
                .stdin(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .output()
                .ok()
        })
        .filter(|o| o.status.success())
        .map(|o| String::from_utf8_lossy(&o.stdout).into_owned())
        .unwrap_or_default();
    std::fs::write(dest, filtered_git_config(&list)).map_err(|e| format!("can't write the git settings copy: {e}"))
}

/// The person's global git settings files under `home` (never readable inside a wall: the copy stands in).
pub fn git_config_files(home: &str) -> Vec<String> {
    let h = home.trim_end_matches('/');
    vec![format!("{h}/.gitconfig"), format!("{h}/.config/git/config"), format!("{h}/.config/git/credentials"), format!("{h}/.git-credentials")]
}

/// Whether a repository's own git setting can carry a credential: a credential helper or setting, an extra HTTP
/// header or cookie file, a URL rewrite or any value with a user or password in a URL (the global screening's
/// credential rules, [`git_key_ok`], without its include and alias rules: a repository's own are ordinary).
pub fn repo_key_secret(key: &str, value: &str) -> bool {
    let k = key.to_ascii_lowercase();
    let section = k.split('.').next().unwrap_or("");
    let name = k.rsplit('.').next().unwrap_or("");
    section == "credential" || (section == "http" && matches!(name, "extraheader" | "cookiefile" | "proxyauthmethod")) || (section == "url" && has_userinfo(key)) || has_userinfo(value)
}

/// Whether a repository's settings file, as `git config --list -z` read it, holds a credential ([`repo_key_secret`]).
pub fn repo_list_has_secret(list_z: &str) -> bool {
    list_z.split('\0').filter(|r| !r.is_empty()).any(|rec| {
        let (key, value) = rec.split_once('\n').unwrap_or((rec, "true"));
        repo_key_secret(key, value)
    })
}

/// A repository's own settings files that hold a credential (`config`, `config.worktree` in its git folders):
/// screened like the global settings ([`repo_key_secret`], read with `git config --file <f> --list -z
/// --no-includes`, which runs nothing). Fails closed: a file that can't be read or parsed, or no git to parse it, is
/// listed too. A wall keeps them unreadable and says so.
pub fn repo_configs_with_secrets(git_dirs: &[String]) -> Vec<String> {
    let git = ["/usr/bin/git", "/opt/homebrew/bin/git", "/usr/local/bin/git"].into_iter().find(|g| std::path::Path::new(g).exists());
    let mut v = Vec::new();
    for g in git_dirs {
        for f in ["config", "config.worktree"] {
            let p = format!("{}/{f}", g.trim_end_matches('/'));
            if std::fs::symlink_metadata(&p).is_err() {
                continue;
            }
            let text = std::fs::read(&p).ok();
            let lines_bad = text.as_ref().is_none_or(|t| String::from_utf8_lossy(t).lines().any(|l| !l.trim_start().starts_with(['#', ';']) && has_userinfo(l)));
            let parsed = git.and_then(|git| {
                std::process::Command::new(git)
                    .args(["config", "--file", &p, "--list", "-z", "--no-includes"])
                    .env_clear()
                    .env("PATH", "/usr/bin:/bin")
                    .env("GIT_CONFIG_NOSYSTEM", "1")
                    .env("GIT_CONFIG_GLOBAL", "/dev/null")
                    .stdin(std::process::Stdio::null())
                    .stderr(std::process::Stdio::null())
                    .output()
                    .ok()
                    .filter(|o| o.status.success())
                    .and_then(|o| String::from_utf8(o.stdout).ok())
            });
            if lines_bad || parsed.as_deref().is_none_or(repo_list_has_secret) {
                v.push(p);
            }
        }
    }
    v
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn userinfo_is_seen() {
        for yes in ["https://user:pw@github.com/x", "\turl = https://tok@host/x", "ssh://git:pw@host:22/x", "x HTTPS://a@b", "git+https://t@h/x"] {
            assert!(has_userinfo(yes), "{yes}");
        }
        for no in ["https://github.com/x", "git@github.com:x/y.git", "ssh://git@host:22/x", "https://host/path@v1", "email = me@x.com", "https://host/?q=a@b"] {
            assert!(!has_userinfo(no), "{no}");
        }
    }

    /// A repository's own settings: the same credential screening as the global ones, failing closed.
    #[test]
    fn repository_settings_with_a_credential_are_found() {
        let d = std::path::PathBuf::from(format!("/private/tmp/coool-wallshare-repo-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        let cases = [
            ("plain", "[core]\n\tbare = false\n[remote \"origin\"]\n\turl = https://github.com/x/y\n[alias]\n\tst = status\n", false),
            ("userinfo", "[remote \"origin\"]\n\turl = https://tok@github.com/x/y\n", true),
            ("extraheader", "[http]\n\textraHeader = Authorization: Bearer DUMMY\n", true),
            ("scoped-header", "[http \"https://h/\"]\n\textraheader = AUTH DUMMY\n", true),
            ("helper", "[credential]\n\thelper = store\n", true),
            ("scoped-helper", "[credential \"https://h\"]\n\tusername = me\n", true),
            ("insteadof", "[url \"https://u:pw@h/\"]\n\tinsteadOf = https://h/\n", true),
            ("broken", "[core\n\tbare = false\n", true),
        ];
        for (name, text, secret) in cases {
            let g = d.join(name);
            std::fs::create_dir_all(&g).unwrap();
            std::fs::write(g.join("config"), text).unwrap();
            let found = repo_configs_with_secrets(&[g.to_string_lossy().into_owned()]);
            assert_eq!(!found.is_empty(), secret, "{name}");
        }
        // A worktree's own settings too; an unreadable file fails closed; none at all is fine.
        let w = d.join("wt");
        std::fs::create_dir_all(&w).unwrap();
        std::fs::write(w.join("config.worktree"), "[http]\n\tcookieFile = /x\n").unwrap();
        assert_eq!(repo_configs_with_secrets(&[w.to_string_lossy().into_owned()]), [format!("{}/config.worktree", w.display())]);
        let u = d.join("unreadable");
        std::fs::create_dir_all(u.join("config")).unwrap();
        assert_eq!(repo_configs_with_secrets(&[u.to_string_lossy().into_owned()]).len(), 1);
        assert!(repo_configs_with_secrets(&[d.join("none").to_string_lossy().into_owned()]).is_empty());
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn the_git_settings_copy_keeps_only_what_is_harmless() {
        let list = "user.name\nDev\0user.email\nd@x.com\0credential.https://github.com.helper\n!gh auth git-credential\0http.https://h.extraheader\nAuthorization: Bearer DUMMY\0http.extraHeader\nAUTH DUMMY\0include.path\n~/.secret\0includeif.gitdir:~/w/.path\n~/.w\0alias.st\n!sh -c evil\0url.https://tok@github.com/.insteadof\nhttps://github.com/\0remote.x.url\nhttps://u:DUMMYPW@h/r\0core.autocrlf\ninput\0filter.lfs.process\ngit-lfs filter-process\0safe.directory\n*\0init.defaultbranch\nmain\0";
        let c = filtered_git_config(list);
        for keep in ["[user]\n\tname = \"Dev\"", "email = \"d@x.com\"", "[core]\n\tautocrlf = \"input\"", "[filter \"lfs\"]\n\tprocess = \"git-lfs filter-process\"", "defaultbranch = \"main\""] {
            assert!(c.contains(keep), "{keep}\n{c}");
        }
        for gone in ["credential", "gh auth", "extraheader", "DUMMY", "include", "alias", "evil", "tok@", ".secret"] {
            assert!(!c.to_lowercase().contains(&gone.to_lowercase()), "{gone}\n{c}");
        }
        // Real git reads it back.
        let d = std::path::PathBuf::from(format!("/private/tmp/coool-wallshare-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join("gc"), &c).unwrap();
        if let Ok(o) = std::process::Command::new("/usr/bin/git").args(["config", "--file"]).arg(d.join("gc")).args(["--get", "user.name"]).output() {
            if o.status.success() {
                assert_eq!(String::from_utf8_lossy(&o.stdout).trim(), "Dev");
            }
        }
        let _ = std::fs::remove_dir_all(&d);
    }
}
