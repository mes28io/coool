//! A project's git worktrees for Settings: which are agent worktrees, which
//! are merged and clean, how much disk each takes, and a safe remove.
//!
//! Reads run git with `GIT_OPTIONAL_LOCKS=0` so they never take the index
//! lock. Removal re-checks everything first and only ever uses
//! `git worktree remove` without `--force` and `git branch -d`, so git itself
//! refuses anything that would lose work.

use super::storage;
use serde::Serialize;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

/// A project's worktrees.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct Worktrees {
    /// e.g. "git version 2.50.1".
    pub git: Option<String>,
    /// The main worktree.
    pub root: Option<String>,
    /// The branch checked out in the main worktree, else origin/HEAD's.
    pub main_branch: Option<String>,
    pub list: Vec<Worktree>,
    pub error: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Worktree {
    pub path: String,
    pub branch: Option<String>,
    /// Short sha.
    pub head: String,
    /// The main worktree.
    pub main: bool,
    pub agent: bool,
    pub merged: bool,
    pub dirty: bool,
    pub locked: bool,
    pub prunable: bool,
    pub bytes: Option<u64>,
    pub removable: bool,
    pub why_not: Option<String>,
}

/// One block of `git worktree list --porcelain`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RawWt {
    pub path: String,
    pub head: Option<String>,
    /// Short name, without `refs/heads/`.
    pub branch: Option<String>,
    pub detached: bool,
    pub bare: bool,
    pub locked: bool,
    pub prunable: bool,
}

/// Parses `git worktree list --porcelain`: blocks separated by blank lines.
pub fn parse_porcelain(s: &str) -> Vec<RawWt> {
    let mut v: Vec<RawWt> = Vec::new();
    let mut cur: Option<RawWt> = None;
    for line in s.lines().chain(std::iter::once("")) {
        if line.is_empty() {
            v.extend(cur.take());
            continue;
        }
        let (key, rest) = line.split_once(' ').unwrap_or((line, ""));
        if key == "worktree" {
            v.extend(cur.take());
            cur = Some(RawWt { path: rest.into(), ..Default::default() });
            continue;
        }
        let Some(w) = cur.as_mut() else { continue };
        match key {
            "HEAD" => w.head = Some(rest.into()),
            "branch" => w.branch = Some(rest.strip_prefix("refs/heads/").unwrap_or(rest).into()),
            "detached" => w.detached = true,
            "bare" => w.bare = true,
            "locked" => w.locked = true,
            "prunable" => w.prunable = true,
            _ => {}
        }
    }
    v
}

/// A worktree an agent made: under `.claude/worktrees/`, `.codex/worktrees/` or `.coool/worktrees/`.
pub fn is_agent_path(path: &str) -> bool {
    ["/.claude/worktrees/", "/.codex/worktrees/", "/.coool/worktrees/"].iter().any(|m| path.contains(m))
}

/// Runs git with stdin closed and optional locks off. Ok(stdout) on exit 0, else Err(first stderr line).
fn git(dir: Option<&Path>, args: &[&str]) -> Result<String, String> {
    if dir.is_some_and(coool_core::project::in_engine_data) {
        return Err("coool doesn't run git inside a 3D engine's data folder (.davids)".into());
    }
    let mut c = Command::new("git");
    // A folder from someone else can name a program in `core.fsmonitor`, which git would run.
    coool_core::gitcfg::quiet(&mut c);
    c.args(["-c", "core.fsmonitor=false"]);
    if let Some(d) = dir {
        c.arg("-C").arg(d);
    }
    let out = c
        .args(args)
        .env("GIT_OPTIONAL_LOCKS", "0")
        .stdin(Stdio::null())
        .output()
        .map_err(|e| format!("Couldn't run git: {e}"))?;
    if out.status.success() {
        return Ok(String::from_utf8_lossy(&out.stdout).into_owned());
    }
    let err = String::from_utf8_lossy(&out.stderr);
    Err(err.lines().map(str::trim).find(|l| !l.is_empty()).unwrap_or("git failed").chars().take(300).collect())
}

/// The branch to compare against and its display name.
fn main_ref(root: &Path, main: &RawWt) -> Option<(String, String)> {
    if let Some(b) = &main.branch {
        return Some((b.clone(), b.clone()));
    }
    let r = git(Some(root), &["symbolic-ref", "--quiet", "refs/remotes/origin/HEAD"]).ok()?;
    let name = r.trim().strip_prefix("refs/remotes/origin/")?.to_string();
    Some((format!("origin/{name}"), name))
}

/// Why a worktree can't be removed, in the order the UI should explain it.
fn why_not(w: &Worktree) -> Option<&'static str> {
    if w.main {
        Some("The main worktree")
    } else if !w.agent {
        Some("Not an agent worktree")
    } else if w.locked {
        Some("Locked")
    } else if w.dirty {
        Some("Has uncommitted changes")
    } else if !w.merged {
        Some("Not merged into main")
    } else {
        None
    }
}

fn describe(root: &Path, main_ref: Option<&str>, raw: &RawWt, is_main: bool) -> Worktree {
    let head = raw.head.clone().unwrap_or_default();
    let path = Path::new(&raw.path);
    let exists = path.is_dir();
    let merged = match main_ref {
        Some(m) if !head.is_empty() => git(Some(root), &["merge-base", "--is-ancestor", &head, m]).is_ok(),
        _ => false,
    };
    // A status that fails counts as dirty, so it is never offered for removal.
    let dirty = exists && !raw.bare && !git(Some(path), &["status", "--porcelain"]).is_ok_and(|s| s.trim().is_empty());
    let bytes = if exists { storage::dir_size(path, storage::BUDGET).map(|s| s.0) } else { None };
    let mut w = Worktree {
        path: raw.path.clone(),
        branch: raw.branch.clone(),
        head: head.chars().take(7).collect(),
        main: is_main,
        agent: is_agent_path(&raw.path),
        merged,
        dirty,
        locked: raw.locked,
        prunable: raw.prunable,
        bytes,
        removable: false,
        why_not: None,
    };
    w.why_not = why_not(&w).map(str::to_string);
    w.removable = w.why_not.is_none();
    w
}

/// Lists a project's worktrees with their state. Problems land in `error`, never a panic.
pub fn list(project: &Path) -> Worktrees {
    let mut out = Worktrees::default();
    match git(None, &["--version"]) {
        Ok(v) => out.git = Some(v.trim().to_string()),
        Err(_) => {
            out.error = Some("Git isn't installed".into());
            return out;
        }
    }
    let raws = match git(Some(project), &["worktree", "list", "--porcelain"]) {
        Ok(s) => parse_porcelain(&s),
        Err(e) => {
            out.error = Some(e);
            return out;
        }
    };
    let Some(first) = raws.first() else { return out };
    let root = PathBuf::from(&first.path);
    let main = main_ref(&root, first);
    out.root = Some(first.path.clone());
    out.main_branch = main.as_ref().map(|m| m.1.clone());
    let mref = main.as_ref().map(|m| m.0.as_str());
    out.list = std::thread::scope(|s| {
        let hs: Vec<_> = raws.iter().enumerate().map(|(i, r)| s.spawn({ let root = &root; move || describe(root, mref, r, i == 0) })).collect();
        hs.into_iter().filter_map(|h| h.join().ok()).collect()
    });
    out
}

fn canonical(p: &Path) -> PathBuf {
    std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf())
}

/// Removes an agent worktree that is merged, clean and unlocked, then deletes its branch with `git branch -d`.
#[cfg(test)]
pub fn remove(project: &Path, path: &Path) -> Result<(), String> {
    remove_with(project, path, |_| {})
}

/// [`remove`], with `before` run on the worktree once every check passed and before git removes it (the project
/// file's cleanup, projectfile.rs).
pub fn remove_with(project: &Path, path: &Path, before: impl FnOnce(&Path)) -> Result<(), String> {
    let wts = list(project);
    if let Some(e) = wts.error {
        return Err(e);
    }
    let root = wts.root.ok_or("No worktrees found")?;
    let want = canonical(path);
    let w = wts.list.into_iter().find(|w| canonical(Path::new(&w.path)) == want).ok_or("Not a worktree of this project")?;
    if !w.removable {
        return Err(w.why_not.unwrap_or_else(|| "Can't be removed".into()));
    }
    before(Path::new(&w.path));
    git(Some(Path::new(&root)), &["worktree", "remove", &w.path])?;
    if let Some(b) = &w.branch {
        // Safe delete: git refuses if the branch isn't merged. A failure here loses nothing.
        let _ = git(Some(Path::new(&root)), &["branch", "-d", b]);
    }
    Ok(())
}

/// A name a branch and a folder can both carry: lowercase letters, digits and dashes (at most 40), "chat" if none.
pub fn slug(name: &str) -> String {
    let mut s = String::new();
    for c in name.trim().chars().flat_map(char::to_lowercase) {
        if c.is_ascii_alphanumeric() {
            s.push(c);
        } else if !s.ends_with('-') && !s.is_empty() {
            s.push('-');
        }
    }
    let s: String = s.trim_end_matches('-').chars().take(40).collect();
    let s = s.trim_end_matches('-').to_string();
    if s.is_empty() { "chat".into() } else { s }
}

const EXCLUDE_NOTE: &str = "# coool's chat worktrees";

/// The exclude file with coool's worktrees in it, or None when it already says so. Up to 0.13.6 coool wrote `.coool/`
/// under its note, which hid the whole folder: that pair becomes the narrow line. A `.coool/` line of the person's own
/// stays as it is (and covers the worktrees too).
fn excluded(cur: &str) -> Option<String> {
    const LINE: &str = "/.coool/worktrees/";
    let lines: Vec<&str> = cur.lines().collect();
    if let Some(i) = lines.windows(2).position(|w| w[0].trim() == EXCLUDE_NOTE && w[1].trim() == ".coool/") {
        let mut v = lines;
        v[i + 1] = LINE;
        return Some(v.join("\n") + "\n");
    }
    if lines.iter().any(|l| matches!(l.trim().trim_start_matches('/').trim_end_matches('/'), ".coool" | ".coool/worktrees")) {
        return None;
    }
    let sep = if cur.is_empty() || cur.ends_with('\n') { "" } else { "\n" };
    Some(format!("{cur}{sep}{EXCLUDE_NOTE}\n{LINE}\n"))
}

fn exclude_worktrees(file: &Path) {
    // Unreadable (not UTF-8): left alone rather than replaced.
    let cur = match std::fs::read_to_string(file) {
        Ok(s) => s,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(_) => return,
    };
    let Some(new) = excluded(&cur) else { return };
    let _ = std::fs::create_dir_all(file.parent().unwrap_or(Path::new(".")));
    // A link leads to a file of the person's own: written through, never replaced. Else whole or not at all, and not
    // over an edit saved meanwhile.
    if std::fs::symlink_metadata(file).is_ok_and(|m| m.is_symlink()) {
        let _ = std::fs::write(file, new);
        return;
    }
    let tmp = file.with_extension(format!("coool-{}", std::process::id()));
    if std::fs::write(&tmp, new).is_err() || std::fs::read_to_string(file).unwrap_or_default() != cur || std::fs::rename(&tmp, file).is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
}

/// Repositories where an older coool hid all of `.coool/` get the narrow line, so what the project keeps there shows
/// in git. Only that one pair of lines is touched, and only when it is there.
pub fn unhide_project_folder(project: &Path) {
    let Ok(common) = git(Some(project), &["rev-parse", "--path-format=absolute", "--git-common-dir"]) else { return };
    let file = Path::new(common.trim()).join("info").join("exclude");
    if std::fs::read_to_string(&file).is_ok_and(|s| s.contains(EXCLUDE_NOTE)) {
        exclude_worktrees(&file);
    }
}

/// A new worktree for a chat to start in (the New session sheet's "Start in a new worktree"): `.coool/worktrees/<slug>`
/// in the main repository, on a new branch `coool/<slug>` from the folder's HEAD (a number added when either is taken).
/// `.coool/worktrees/` goes into the repository's `info/exclude` so it never shows as untracked (the rest of `.coool/`
/// is the project's own: decisions, feature map and rules, committed with it). Returns (path, branch); the
/// path is the same folder inside the worktree when `project` is a folder inside the repository.
pub fn create(project: &Path, name: &str) -> Result<(String, String), String> {
    let top = git(Some(project), &["rev-parse", "--show-toplevel"]).map_err(|_| "Not in a git repository".to_string())?.trim().to_string();
    git(Some(project), &["rev-parse", "-q", "--verify", "HEAD"]).map_err(|_| "The repository has no commits yet: commit once, then start in a worktree".to_string())?;
    let common = git(Some(project), &["rev-parse", "--path-format=absolute", "--git-common-dir"])?.trim().to_string();
    let main = Path::new(&common).parent().map(Path::to_path_buf).unwrap_or_else(|| PathBuf::from(&top));
    let sub = canonical(project).strip_prefix(canonical(Path::new(&top))).map(Path::to_path_buf).unwrap_or_default();
    let base = slug(name);
    let mut n = 1;
    let (path, branch) = loop {
        let s = if n == 1 { base.clone() } else { format!("{base}-{n}") };
        let path = main.join(".coool").join("worktrees").join(&s);
        let branch = format!("coool/{s}");
        let taken = path.exists() || git(Some(project), &["rev-parse", "-q", "--verify", &format!("refs/heads/{branch}")]).is_ok();
        if !taken {
            break (path, branch);
        }
        n += 1;
        if n > 99 {
            return Err("Couldn't find a free worktree name".into());
        }
    };
    let exclude = Path::new(&common).join("info").join("exclude");
    exclude_worktrees(&exclude);
    git(Some(project), &["worktree", "add", "-q", "-b", &branch, path.to_str().ok_or("path isn't UTF-8")?, "HEAD"])?;
    // (`join("")` would add a trailing slash: the root itself when the folder is the repository's root.)
    let inside = path.join(&sub);
    let out = if !sub.as_os_str().is_empty() && inside.is_dir() { inside } else { path };
    Ok((out.display().to_string(), branch))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn git_runs_without_automatic_maintenance() {
        let o = git(None, &["config", "--get-regexp", "^(gc\\.auto|gc\\.autodetach|maintenance\\.auto)$"]).unwrap();
        for want in ["gc.auto 0", "gc.autodetach false", "maintenance.auto false"] {
            assert!(o.contains(want), "{want} in {o}");
        }
    }

    #[test]
    fn slugs() {
        assert_eq!(slug("Fix the login bug!"), "fix-the-login-bug");
        assert_eq!(slug("  "), "chat");
        assert_eq!(slug("--a__b--"), "a-b");
        assert!(slug(&"x".repeat(80)).len() <= 40);
    }

    #[test]
    fn exclude_lines() {
        assert_eq!(excluded("").as_deref(), Some("# coool's chat worktrees\n/.coool/worktrees/\n"));
        assert_eq!(excluded("a").as_deref(), Some("a\n# coool's chat worktrees\n/.coool/worktrees/\n"));
        for theirs in [".coool\n", "/.coool/\n", ".coool/\n", ".coool/worktrees\n", "# coool's chat worktrees\n/.coool/worktrees/\n"] {
            assert_eq!(excluded(theirs), None, "{theirs:?}");
        }
    }

    #[test]
    fn create_a_chat_worktree() {
        if crate::env::which("git").is_none() {
            return;
        }
        let base = std::env::temp_dir().join(format!("coool-wtc-{}-{:?}", std::process::id(), std::time::Instant::now()));
        std::fs::create_dir_all(base.join("sub")).unwrap();
        let repo = canonical(&base);
        run(&repo, &["init", "-q", "-b", "main"]);
        assert!(create(&repo, "x").unwrap_err().contains("no commits"));
        std::fs::write(repo.join("sub/f.txt"), "1").unwrap();
        run(&repo, &["add", "."]);
        run(&repo, &["commit", "-qm", "init"]);
        let (p, b) = create(&repo, "Fix login").unwrap();
        assert_eq!(b, "coool/fix-login");
        assert_eq!(p, repo.join(".coool/worktrees/fix-login").display().to_string(), "no trailing slash");
        assert!(Path::new(&p).join("sub/f.txt").is_file());
        // Taken: a number is added. From a folder inside: the same folder inside the new worktree.
        let (p2, b2) = create(&repo.join("sub"), "fix login").unwrap();
        assert_eq!(b2, "coool/fix-login-2");
        assert_eq!(Path::new(&p2), repo.join(".coool/worktrees/fix-login-2/sub"));
        // Excluded once, so the main checkout stays clean; both list as agent worktrees.
        let ex = std::fs::read_to_string(repo.join(".git/info/exclude")).unwrap();
        assert_eq!(ex.matches(".coool/").count(), 1);
        // The project's own files there are git's business, not hidden.
        std::fs::create_dir_all(repo.join(".coool/decisions")).unwrap();
        std::fs::write(repo.join(".coool/decisions/goals.md"), "x").unwrap();
        assert!(git(Some(&repo), &["status", "--porcelain", "-uall"]).unwrap().contains(".coool/decisions/goals.md"));
        std::fs::remove_dir_all(repo.join(".coool/decisions")).unwrap();
        // An older coool's line is narrowed, once.
        std::fs::write(repo.join(".git/info/exclude"), "*.log\n# coool's chat worktrees\n.coool/\nmine\n").unwrap();
        unhide_project_folder(&repo);
        assert_eq!(std::fs::read_to_string(repo.join(".git/info/exclude")).unwrap(), "*.log\n# coool's chat worktrees\n/.coool/worktrees/\nmine\n");
        assert!(git(Some(&repo), &["status", "--porcelain"]).unwrap().trim().is_empty());
        assert_eq!(list(&repo).list.iter().filter(|w| w.agent).count(), 2);
        assert!(create(&base.join("nope"), "x").is_err());
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn porcelain() {
        let s = "worktree /r\nHEAD 1111111111111111111111111111111111111111\nbranch refs/heads/main\n\n\
                 worktree /r/.claude/worktrees/a\nHEAD 2222222222222222222222222222222222222222\ndetached\nlocked reason here\n\n\
                 worktree /gone\nHEAD 3333333333333333333333333333333333333333\nbranch refs/heads/feat/x\nprunable gitdir file points to non-existent location\n";
        let v = parse_porcelain(s);
        assert_eq!(v.len(), 3);
        assert_eq!(v[0], RawWt { path: "/r".into(), head: Some("1".repeat(40)), branch: Some("main".into()), ..Default::default() });
        assert!(v[1].detached && v[1].locked && v[1].branch.is_none());
        assert_eq!(v[2].branch.as_deref(), Some("feat/x"));
        assert!(v[2].prunable);
        assert!(parse_porcelain("worktree /bare\nbare\n")[0].bare);
        assert!(parse_porcelain("").is_empty());
    }

    #[test]
    fn agent_paths() {
        assert!(is_agent_path("/p/.claude/worktrees/agent-1"));
        assert!(is_agent_path("/p/.codex/worktrees/x"));
        assert!(is_agent_path("/p/.coool/worktrees/x"));
        assert!(!is_agent_path("/p/worktrees/x"));
        assert!(!is_agent_path("/p/.claude/worktreesx/y"));
    }

    fn run(dir: &Path, args: &[&str]) {
        let ok = Command::new("git")
            .arg("-C")
            .arg(dir)
            .args(["-c", "user.name=t", "-c", "user.email=t@t", "-c", "commit.gpgsign=false", "-c", "core.hooksPath=/dev/null"])
            .args(args)
            .stdin(Stdio::null())
            .output()
            .unwrap();
        assert!(ok.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&ok.stderr));
    }

    #[test]
    fn list_and_remove_in_a_real_repo() {
        if crate::env::which("git").is_none() {
            return;
        }
        let base = std::env::temp_dir().join(format!("coool-wt-{}-{:?}", std::process::id(), std::time::Instant::now()));
        std::fs::create_dir_all(&base).unwrap();
        let repo = canonical(&base);
        run(&repo, &["init", "-q", "-b", "main"]);
        std::fs::write(repo.join("f.txt"), "1").unwrap();
        run(&repo, &["add", "."]);
        run(&repo, &["commit", "-qm", "init"]);
        let wt = |n: &str| repo.join(".claude/worktrees").join(n);
        for n in ["a", "b", "c"] {
            run(&repo, &["worktree", "add", "-q", "-b", n, wt(n).to_str().unwrap()]);
        }
        std::fs::write(wt("a").join("a.txt"), "a").unwrap();
        run(&wt("a"), &["add", "."]);
        run(&wt("a"), &["commit", "-qm", "a"]);
        run(&repo, &["merge", "-q", "--ff-only", "a"]);
        std::fs::write(wt("b").join("b.txt"), "b").unwrap();
        run(&wt("b"), &["add", "."]);
        run(&wt("b"), &["commit", "-qm", "b"]);
        std::fs::write(wt("c").join("untracked.txt"), "c").unwrap();

        let l = list(&repo);
        assert!(l.error.is_none(), "{:?}", l.error);
        assert_eq!(l.main_branch.as_deref(), Some("main"));
        assert_eq!(l.list.len(), 4);
        let get = |n: &str| l.list.iter().find(|w| w.branch.as_deref() == Some(n)).unwrap().clone();
        let main = get("main");
        assert!(main.main && !main.removable && main.why_not.as_deref() == Some("The main worktree"));
        let a = get("a");
        assert!(a.agent && a.merged && !a.dirty && a.removable, "{a:?}");
        assert!(a.bytes.is_some_and(|b| b > 0) && a.head.len() == 7);
        let b = get("b");
        assert_eq!(b.why_not.as_deref(), Some("Not merged into main"));
        let c = get("c");
        assert!(c.dirty && !c.removable && c.why_not.as_deref() == Some("Has uncommitted changes"));

        assert_eq!(remove(&repo, &wt("b")), Err("Not merged into main".into()));
        assert!(wt("b").exists());
        assert_eq!(remove(&repo, &wt("c")), Err("Has uncommitted changes".into()));
        assert!(remove(&repo, &repo).is_err());
        remove(&repo, &wt("a")).unwrap();
        assert!(!wt("a").exists());
        let branches = git(Some(&repo), &["branch", "--list", "a"]).unwrap();
        assert!(branches.trim().is_empty(), "branch a is gone");
        let _ = std::fs::remove_dir_all(&base);
    }
}
