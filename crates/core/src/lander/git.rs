use super::*;
use std::os::unix::{io::AsRawFd, process::CommandExt};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

pub(super) struct Output {
    pub ok: bool,
    pub out: String,
    pub err: String,
}

impl Output {
    pub fn require(self) -> Result<String> {
        ensure!(self.ok, "git failed: {}", tail(&self.err));
        Ok(self.out.trim_end_matches('\n').into())
    }
}

// Poll both pipes so neither a noisy command nor an inherited pipe can hang us.
fn pipe<T: AsRawFd>(stream: T) -> Result<T> {
    // SAFETY: the pipe is owned here.
    ensure!(unsafe { libc::fcntl(stream.as_raw_fd(), libc::F_SETFL, libc::O_NONBLOCK) } == 0, "git pipe");
    Ok(stream)
}

fn drain(reader: &mut impl Read, buf: &mut Vec<u8>) -> Result<()> {
    match reader.take((LIMIT + 1 - buf.len()) as u64).read_to_end(buf) {
        Err(e) if e.kind() != std::io::ErrorKind::WouldBlock => return Err(e.into()),
        _ => ensure!(buf.len() <= LIMIT, "git output too large"),
    }
    Ok(())
}

pub(super) fn run(dir: &Path, args: &[&str], objects: Option<&Path>) -> Result<Output> {
    run_input(dir, args, objects, &[])
}

fn run_input(dir: &Path, args: &[&str], objects: Option<&Path>, mut input: &[u8]) -> Result<Output> {
    let mut cmd = Command::new("/usr/bin/git");
    crate::gitcfg::quiet(&mut cmd);
    cmd.current_dir(dir)
        .env_clear()
        .env("PATH", "/usr/bin:/bin")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GIT_EDITOR", "true")
        .env("GIT_ALLOW_PROTOCOL", "")
        .env("GIT_NO_LAZY_FETCH", "1")
        .env("GIT_NO_REPLACE_OBJECTS", "1")
        .env("GIT_OPTIONAL_LOCKS", "0")
        .env("LC_ALL", "C")
        .args([
            "-c",
            "core.hooksPath=/dev/null",
            "-c",
            "core.fsmonitor=false",
            "-c",
            "commit.gpgSign=false",
            "-c",
            "merge.verifySignatures=false",
            "-c",
            "submodule.recurse=false",
            "-c",
            "rerere.enabled=false",
            "-c",
            "core.quotePath=false",
        ]);
    if let Some(path) = objects {
        cmd.env("GIT_OBJECT_DIRECTORY", path);
    }
    // Even a status refresh can invoke a local clean driver.
    if matches!(args.first(), Some(&"status" | &"merge" | &"diff" | &"checkout")) {
        let keys = git(dir, &["config", "--includes", "--name-only", "-z", "--list"])?;
        let mut count = 0;
        for key in keys.split_terminator('\0').filter(|k| k.starts_with("filter.")) {
            if matches!(key.rsplit('.').next(), Some("clean" | "smudge" | "process" | "required")) {
                count += 1;
                ensure!(count <= 256 && key.len() <= 1024 && !key.contains('='), "invalid filter configuration");
                cmd.arg("-c").arg(format!("{key}="));
            }
        }
    }
    let mut child =
        cmd.args(args).process_group(0).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn()?;
    let start = Instant::now();
    let mut out = Vec::new();
    let mut err = Vec::new();
    let status = (|| {
        let mut stdin = Some(pipe(child.stdin.take().unwrap())?);
        let mut stdout = pipe(child.stdout.take().unwrap())?;
        let mut stderr = pipe(child.stderr.take().unwrap())?;
        loop {
            if input.is_empty() {
                stdin.take();
            } else {
                match stdin.as_mut().unwrap().write(input) {
                    Ok(n) => input = &input[n..],
                    Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {}
                    Err(e) => return Err(e.into()),
                }
            }
            drain(&mut stdout, &mut out)?;
            drain(&mut stderr, &mut err)?;
            if let Some(status) = child.try_wait()? {
                drain(&mut stdout, &mut out)?;
                drain(&mut stderr, &mut err)?;
                return Ok(status);
            }
            ensure!(start.elapsed() < Duration::from_secs(60), "git timed out");
            std::thread::sleep(Duration::from_millis(5));
        }
    })();
    if status.is_err() && child.try_wait().ok().flatten().is_none() {
        // SAFETY: the child starts its own group.
        unsafe {
            libc::kill(-(child.id() as i32), libc::SIGKILL);
        }
        let _ = child.wait();
    }
    Ok(Output { ok: status?.success(), out: String::from_utf8(out)?, err: String::from_utf8_lossy(&err).into() })
}

pub(super) fn git(dir: &Path, args: &[&str]) -> Result<String> {
    run(dir, args, None)?.require()
}

pub(super) fn branch(dir: &Path, name: &str) -> Result<String> {
    line(name)?;
    ensure!(!name.starts_with('-') && name != "HEAD", "invalid branch");
    let reference = format!("refs/heads/{name}");
    git(dir, &["check-ref-format", &reference])?;
    Ok(reference)
}

pub(super) fn oid(dir: &Path, reference: &str) -> Result<String> {
    let id = git(dir, &["rev-parse", "--verify", "--end-of-options", &format!("{reference}^{{commit}}")])?;
    valid_id(&id)?;
    Ok(id)
}

pub(super) fn valid_id(id: &str) -> Result<()> {
    ensure!(matches!(id.len(), 40 | 64) && id.bytes().all(|c| c.is_ascii_hexdigit()), "invalid commit");
    Ok(())
}

pub(super) fn common(dir: &Path) -> Result<PathBuf> {
    Ok(PathBuf::from(git(dir, &["rev-parse", "--path-format=absolute", "--git-common-dir"])?).canonicalize()?)
}

pub(super) fn file_list<'a>(names: impl Iterator<Item = &'a str>) -> Vec<String> {
    let mut bytes = 0;
    names
        .take(100)
        .take_while(|s| {
            let include = bytes == 0 || bytes + s.len() <= 8192;
            bytes += s.len();
            include
        })
        .map(String::from)
        .collect()
}

pub(super) fn dirty(dir: &Path) -> Result<Vec<String>> {
    let status = git(
        dir,
        &["status", "--porcelain=v1", "-z", "--no-renames", "--untracked-files=all", "--ignore-submodules=none"],
    )?;
    Ok(file_list(status.split_terminator('\0').map(|s| s.get(3..).unwrap_or(s))))
}

impl Lander {
    pub(super) fn checkout(&self, reference: &str, files: &mut Vec<String>) -> Result<Option<PathBuf>> {
        let list = git(&self.repo, &["worktree", "list", "--porcelain", "-z"])?;
        let mut found = None;
        for (i, record) in list.split("\0\0").filter(|r| !r.is_empty()).enumerate() {
            ensure!(i < 256, "too many worktrees");
            let mut fields = record.split('\0');
            let path = fields.next().and_then(|s| s.strip_prefix("worktree ")).context("bad worktree")?;
            let active = fields.clone().any(|s| s.strip_prefix("branch ") == Some(reference));
            let detached = fields.clone().any(|s| s == "detached");
            if !active && !detached {
                continue;
            }
            let dir = Path::new(path).canonicalize()?;
            ensure!(dir == Path::new(path) && common(&dir)? == self.common, "worktree changed");
            let admin = PathBuf::from(git(&dir, &["rev-parse", "--absolute-git-dir"])?).canonicalize()?;
            ensure!(admin.starts_with(&self.common), "foreign worktree");
            if detached {
                for rebase in ["rebase-merge", "rebase-apply"] {
                    let progress = admin.join(rebase);
                    if !progress.try_exists()? {
                        continue;
                    }
                    // A rebase detaches HEAD. An incomplete head-name cannot
                    // tell us that the target is free to update.
                    let head = progress.join("head-name");
                    let original =
                        if head.try_exists()? && head.canonicalize()? == head { read(&head)? } else { String::new() };
                    if !original.ends_with('\n') || original.trim_end() == reference {
                        *files = dirty(&dir)?;
                        bail!("rebase in progress: {}", files.join(", "));
                    }
                }
                continue;
            }
            ensure!(found.is_none(), "multiple checkouts of {reference}");
            ensure!(git(&dir, &["symbolic-ref", "HEAD"])? == reference, "checkout changed");
            for name in [
                "MERGE_HEAD",
                "CHERRY_PICK_HEAD",
                "REVERT_HEAD",
                "rebase-merge",
                "rebase-apply",
                "sequencer",
                "index.lock",
            ] {
                if admin.join(name).try_exists()? {
                    *files = dirty(&dir)?;
                    bail!("{name} in progress: {}", files.join(", "));
                }
            }
            found = Some(dir);
        }
        Ok(found)
    }
}

pub(super) fn filtered(dir: &Path, paths: &str, cached: bool) -> Result<Vec<String>> {
    if paths.is_empty() {
        return Ok(vec![]);
    }
    let mut args = vec!["check-attr", "-z", "--stdin"];
    if cached {
        args.push("--cached");
    }
    args.push("filter");
    // Attribute output repeats each path and can be much larger than the input.
    let mut remaining = paths;
    let mut files = Vec::new();
    while !remaining.is_empty() {
        let size = remaining.match_indices('\0').take(1024).last().context("invalid Git paths")?.0 + 1;
        let (batch, rest) = remaining.split_at(size);
        remaining = rest;
        let output = run_input(dir, &args, None, batch.as_bytes())?.require()?;
        let mut fields = output.split_terminator('\0');
        for path in batch.split_terminator('\0') {
            ensure!(fields.next() == Some(path) && fields.next() == Some("filter"), "invalid Git attributes");
            match fields.next().context("missing Git attribute")? {
                "unspecified" | "unset" => {}
                _ => files.push(path),
            }
        }
        if files.len() >= 100 {
            break;
        }
    }
    Ok(file_list(files.into_iter()))
}
