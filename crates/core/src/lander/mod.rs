//! A repository-wide queue. The caller runs the configured checks in its sandbox.
mod git;
mod land;
#[cfg(test)]
mod tests;

use anyhow::{Context, Result, bail, ensure};
use git::*;
use serde::{Deserialize, Serialize};
use std::{
    fs::{self, File, OpenOptions},
    io::{Read, Write},
    os::unix::fs::{DirBuilderExt, OpenOptionsExt},
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, Ordering},
};

const LIMIT: usize = 1024 * 1024;
fn tail(s: &str) -> String {
    s[s.ceil_char_boundary(s.len().saturating_sub(8192))..].into()
}

fn line(s: &str) -> Result<()> {
    ensure!(s.len() <= 1200 && !s.trim().is_empty() && s.chars().count() <= 300, "expected 1 to 300 characters");
    let hidden = |c: char| {
        c.is_control()
            || matches!(c, '\u{200B}'..='\u{200F}' | '\u{2028}'..='\u{202E}' |
            '\u{2060}'..='\u{2069}' | '\u{FEFF}' | '\u{00AD}')
    };
    ensure!(!s.chars().any(hidden), "control or invisible character");
    Ok(())
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct LandConfig {
    pub branch: String,
    pub checks: Vec<String>,
    /// Names everything the person approved (checks, setup, target). Work tested under another one is tested again.
    #[serde(skip)]
    pub key: String,
}

impl LandConfig {
    /// Parse the entire project file. Missing checks disable landing.
    pub fn parse(repo: &Path, json: &str) -> Result<Self> {
        ensure!(json.len() <= 65536, "project file too large");
        #[derive(Deserialize)]
        struct Project {
            #[serde(default)]
            land: LandConfig,
        }
        let value: serde_json::Value = serde_json::from_str(json)?;
        let detect = value.get("land").and_then(|land| land.get("branch")).is_none();
        let mut config = serde_json::from_value::<Project>(value)?.land;
        if detect {
            let remote = run(repo, &["symbolic-ref", "-q", "refs/remotes/origin/HEAD"], None)?;
            let default = remote.out.trim_end().strip_prefix("refs/remotes/origin/");
            config.branch = default
                .into_iter()
                .chain(["main", "master"])
                .find(|b| branch(repo, b).and_then(|r| oid(repo, &r)).is_ok())
                .context("set land.branch in coool.json")?
                .into();
        }
        config.validate(repo)?;
        Ok(config)
    }

    pub fn validate(&self, repo: &Path) -> Result<()> {
        branch(repo, &self.branch)?;
        ensure!(self.checks.len() <= 10, "at most 10 checks");
        for check in &self.checks {
            line(check)?
        }
        Ok(())
    }
}

#[derive(Default)]
pub struct Cancel(AtomicBool);
impl Cancel {
    pub fn cancel(&self) {
        self.0.store(true, Ordering::Release)
    }
    pub fn cancelled(&self) -> bool {
        self.0.load(Ordering::Acquire)
    }
}

pub enum CheckOutcome {
    Pass,
    Fail(String),
    CouldNotRun(String),
}
pub trait Checks {
    fn run(&self, dir: &Path, cancel: &Cancel) -> CheckOutcome;
    /// Asked right before the main branch moves: what was approved is still what was run.
    fn still_approved(&self) -> bool {
        true
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct Entry {
    pub branch: String,
    pub commit: String,
    pub summary: String,
    pub chat_id: String,
}

#[derive(Clone, Debug, Serialize, Deserialize, Default, PartialEq, Eq)]
#[serde(tag = "step", rename_all = "snake_case")]
pub enum Step {
    #[default]
    Idle,
    Queued {
        entry: Entry,
    },
    Merging {
        entries: Vec<Entry>,
    },
    Checking {
        entries: Vec<Entry>,
        commit: String,
    },
    Landed {
        at_ms: u64,
        entries: Vec<Entry>,
        commit: String,
        flaky: bool,
    },
    SentBack {
        at_ms: u64,
        entry: Entry,
        reason: String,
        files: Vec<String>,
    },
    Blocked {
        commit: String,
        reason: String,
        files: Vec<String>,
    },
    Paused {
        reason: String,
    },
}

#[derive(Default, Clone, Debug, Serialize, Deserialize)]
pub struct Status {
    pub queue: Vec<Entry>,
    pub current: Step,
    pub results: Vec<Step>,
}

#[derive(Serialize, Deserialize, Default)]
struct State {
    branch: String,
    status: Status,
    pending: Option<Tested>,
}

#[derive(Serialize, Deserialize, Clone)]
struct Tested {
    base: String,
    commit: String,
    entries: Vec<Entry>,
    checks: Vec<String>,
    #[serde(default)]
    key: String,
    flaky: bool,
}

enum Lock {
    Landing,
    State,
}

pub struct Lander {
    repo: PathBuf,
    common: PathBuf,
    scratch: PathBuf,
    config: LandConfig,
}

fn read(path: &Path) -> Result<String> {
    let file = OpenOptions::new().read(true).custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK).open(path)?;
    ensure!(file.metadata()?.is_file(), "expected regular file");
    let mut s = String::new();
    file.take((LIMIT + 1) as u64).read_to_string(&mut s)?;
    ensure!(s.len() <= LIMIT, "oversized lander file");
    Ok(s)
}

impl Lander {
    /// Both directories must exist. Use a stable private scratch parent outside the checkout.
    pub fn new(repo: &Path, parent: &Path, config: LandConfig) -> Result<Self> {
        let repo = repo.canonicalize()?;
        let parent = parent.canonicalize()?;
        config.validate(&repo)?;
        let common = common(&repo)?;
        let top = PathBuf::from(git(&repo, &["rev-parse", "--show-toplevel"])?);
        let dotgit = top.join(".git");
        ensure!(dotgit.canonicalize()? == dotgit, "unsafe .git path");
        if dotgit != common {
            let admin = PathBuf::from(git(&repo, &["rev-parse", "--absolute-git-dir"])?);
            ensure!(
                admin.canonicalize()? == admin
                    && admin.starts_with(common.join("worktrees"))
                    && Path::new(read(&admin.join("gitdir"))?.trim_end()).canonicalize()? == dotgit,
                "invalid linked worktree"
            );
        }
        ensure!(
            parent.is_dir() && !parent.starts_with(&common) && !parent.starts_with(&top),
            "choose a separate integration folder"
        );
        use sha2::{Digest, Sha256};
        let key = format!("{:x}", Sha256::digest(common.as_os_str().as_encoded_bytes()));
        let scratch = parent.join(format!("coool-land-{key}"));
        Ok(Self { repo, common, scratch, config })
    }

    fn lock(&self, lock: Lock) -> Result<File> {
        use std::time::{Duration, Instant};
        let parent = self.scratch.parent().unwrap();
        ensure!(parent.canonicalize()? == parent, "integration folder moved");
        let name = match lock {
            Lock::Landing => "landing.lock",
            Lock::State => "state.lock",
        };
        ensure!(self.common.canonicalize()? == self.common && common(&self.repo)? == self.common, "repository changed");
        let f = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .mode(0o600)
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
            .open(self.scratch.with_extension(name))?;
        ensure!(f.metadata()?.is_file(), "invalid lock");
        let start = Instant::now();
        loop {
            // SAFETY: the descriptor stays open for the whole transaction.
            if unsafe { libc::flock(std::os::fd::AsRawFd::as_raw_fd(&f), libc::LOCK_EX | libc::LOCK_NB) } == 0 {
                return Ok(f);
            }
            let error = std::io::Error::last_os_error();
            if error.kind() != std::io::ErrorKind::WouldBlock {
                return Err(error.into());
            }
            ensure!(matches!(lock, Lock::State), "already landing in this repository");
            ensure!(start.elapsed() < Duration::from_secs(4), "The queue is busy. Please try again.");
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    fn snapshot(&self) -> Result<State> {
        let _guard = self.lock(Lock::State)?;
        self.current()
    }

    fn update<T>(&self, edit: impl FnOnce(&mut State) -> Result<T>) -> Result<T> {
        let _guard = self.lock(Lock::State)?;
        let mut state = self.current()?;
        let result = edit(&mut state)?;
        self.save(&state)?;
        Ok(result)
    }

    fn load(&self) -> Result<State> {
        let path = self.scratch.with_extension("json");
        if let Err(e) = fs::symlink_metadata(&path) {
            if e.kind() == std::io::ErrorKind::NotFound {
                return Ok(State { branch: self.config.branch.clone(), ..State::default() });
            }
            return Err(e.into());
        }
        let mut state: State = serde_json::from_str(&read(&path)?)?;
        ensure!(state.status.queue.len() <= 100 && state.status.results.len() <= 20, "invalid queue");
        if state.status.queue.is_empty() && state.pending.is_none() {
            state.branch = self.config.branch.clone()
        }
        // The person chose another branch to land on: nothing handed in for the old one goes there by itself.
        for e in &state.status.queue {
            valid_id(&e.commit)?;
            line(&e.summary)?;
            line(&e.branch)?;
            line(&e.chat_id)?;
            ensure!(!e.branch.starts_with('-'), "invalid branch");
        }
        if let Some(p) = &state.pending {
            valid_id(&p.commit)?;
            valid_id(&p.base)?;
            ensure!(
                (1..=3).contains(&p.entries.len()) && p.entries.iter().all(|e| state.status.queue.contains(e)),
                "invalid pending batch"
            );
        }
        Ok(state)
    }

    /// Sends back what was handed in for another branch.
    fn send_back_others(&self, state: &mut State) -> Vec<Step> {
        if state.branch == self.config.branch {
            return vec![];
        }
        let was = std::mem::replace(&mut state.branch, self.config.branch.clone());
        state.pending = None;
        state.status.current = Step::Idle;
        let back: Vec<Step> = std::mem::take(&mut state.status.queue)
            .into_iter()
            .map(|entry| {
                let reason = format!("Work now lands on {} instead of {was}. Hand this in again.", state.branch);
                Step::SentBack { at_ms: land::now_ms(), entry, reason, files: vec![] }
            })
            .collect();
        state.status.results.extend(back.iter().cloned());
        let extra = state.status.results.len().saturating_sub(20);
        state.status.results.drain(..extra);
        back
    }

    /// Stores and says what goes back because the person chose another branch.
    fn retarget(&self, notify: &dyn Fn(&Step)) -> Result<()> {
        let back = {
            let _guard = self.lock(Lock::State)?;
            let mut state = self.load()?;
            let back = self.send_back_others(&mut state);
            if !back.is_empty() {
                self.save(&state)?
            }
            back
        };
        back.iter().for_each(notify);
        Ok(())
    }

    /// The state to work on. A landing still running for the earlier branch must not touch the new queue.
    fn current(&self) -> Result<State> {
        let state = self.load()?;
        ensure!(state.branch == self.config.branch, "The branch to land on changed. Try again.");
        Ok(state)
    }

    fn save(&self, state: &State) -> Result<()> {
        let bytes = serde_json::to_vec(state)?;
        ensure!(bytes.len() <= LIMIT, "lander state too large");
        let tmp = self.scratch.with_extension("tmp");
        // A crash may have left the previous temporary file.
        if fs::symlink_metadata(&tmp).is_ok() {
            fs::remove_file(&tmp)?
        }
        let mut f = OpenOptions::new().write(true).create_new(true).mode(0o600).open(&tmp)?;
        f.write_all(&bytes)?;
        f.sync_all()?;
        fs::rename(tmp, self.scratch.with_extension("json"))?;
        Ok(())
    }

    pub fn status(&self) -> Result<Status> {
        let _guard = self.lock(Lock::State)?;
        let mut state = self.load()?;
        self.send_back_others(&mut state);
        Ok(state.status)
    }

    /// Says why landing can't go on (the runner failed); nothing is lost, "try again" starts over.
    pub fn pause(&self, reason: &str) -> Result<()> {
        self.update(|state| {
            state.status.current = Step::Paused { reason: tail(reason) };
            Ok(())
        })
    }

    pub fn submit(&self, name: &str, summary: &str, chat_id: &str, notify: impl Fn(&Step)) -> Result<Entry> {
        self.submit_at(name, None, summary, chat_id, notify)
    }

    /// `expect`: the commit the caller looked at; one made since is refused.
    pub fn submit_at(&self, name: &str, expect: Option<&str>, summary: &str, chat_id: &str, notify: impl Fn(&Step)) -> Result<Entry> {
        line(summary)?;
        line(chat_id)?;
        self.retarget(&notify)?;

        let reference = branch(&self.repo, name)?;
        let commit = oid(&self.repo, &reference)?;
        ensure!(expect.is_none_or(|e| e == commit), "The branch got another commit meanwhile. Hand it in again.");
        if let Some(dir) = self.checkout(&reference, &mut Vec::new())? {
            let files = dirty(&dir)?;
            ensure!(files.is_empty(), "uncommitted changes: {}", files.join(", "));
            ensure!(oid(&dir, "HEAD")? == commit, "branch moved");
        }
        let base = self.base()?;
        ensure!(
            !git(&self.repo, &["rev-list", "--max-count=1", &commit, &format!("^{base}"), "--"])?.is_empty(),
            "nothing ahead of {}",
            self.config.branch
        );
        let guard = self.lock(Lock::State)?;
        let mut state = self.current()?;
        let entry = Entry { branch: name.into(), commit, summary: summary.into(), chat_id: chat_id.into() };
        if let Some(old) = state.status.queue.iter_mut().find(|e| e.branch == name) {
            if old.commit == entry.commit {
                return Ok(old.clone());
            }
            *old = entry.clone();
            state.invalidate(name);
        } else {
            ensure!(state.status.queue.len() < 100, "queue full");
            state.status.queue.push(entry.clone());
        }
        let step = Step::Queued { entry: entry.clone() };
        if matches!(
            state.status.current,
            Step::Idle | Step::Queued { .. } | Step::Landed { .. } | Step::SentBack { .. }
        ) {
            state.status.current = step.clone()
        }
        self.save(&state)?;
        drop(guard);
        notify(&step);
        Ok(entry)
    }

    pub fn remove(&self, branch: &str) -> Result<bool> {
        git::branch(&self.repo, branch)?;
        self.update(|state| {
            let status = &mut state.status;
            let Some(index) = status.queue.iter().position(|e| e.branch == branch) else { return Ok(false) };
            status.queue.remove(index);
            state.invalidate(branch);
            if matches!(&state.status.current,Step::Queued{entry} if entry.branch==branch)
                || state.status.queue.is_empty()
            {
                state.status.current = Step::Idle;
            }
            Ok(true)
        })
    }

    fn base(&self) -> Result<String> {
        oid(&self.repo, &format!("refs/heads/{}", self.config.branch))
    }
}

impl State {
    fn invalidate(&mut self, branch: &str) {
        if self.pending.as_ref().is_some_and(|p| p.entries.iter().any(|e| e.branch == branch)) {
            self.pending = None;
            if matches!(self.status.current, Step::Blocked { .. }) {
                self.status.current = Step::Idle;
            }
        }
    }
}
