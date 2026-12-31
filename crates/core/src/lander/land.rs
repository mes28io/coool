use super::*;
use std::os::unix::fs::MetadataExt;

const TESTED: &str = "refs/coool/lander/tested";

impl Lander {
    fn marker(&self) -> Result<String> {
        ensure!(self.scratch.canonicalize()? == self.scratch, "unsafe scratch path");
        let meta = self.scratch.metadata()?;
        Ok(format!("{}:{}:{}", self.common.display(), meta.dev(), meta.ino()))
    }

    fn cleanup(&self) -> Result<()> {
        match self.scratch.symlink_metadata() {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
            other => ensure!(other?.is_dir(), "unsafe scratch directory"),
        }
        let marker = self.scratch.join("owner");
        ensure!(self.marker()? == read(&marker)?, "foreign integration directory");
        let work = self.scratch.join("work");
        if work.symlink_metadata().is_ok() {
            ensure!(work.canonicalize()? == work, "unsafe integration directory");
            fs::remove_dir_all(work)?;
        }
        fs::remove_file(marker)?;
        fs::remove_dir(&self.scratch)?;
        Ok(())
    }

    // A separate HEAD and index, sharing only objects. No worktree registration
    // to prune and no project merge drivers in the integration checkout.
    fn prepare(&self, base: &str) -> Result<PathBuf> {
        self.cleanup()?;
        ensure!(
            self.scratch.parent().unwrap().canonicalize()? == self.scratch.parent().unwrap(),
            "scratch folder moved"
        );
        fs::DirBuilder::new().mode(0o700).create(&self.scratch)?;
        File::create_new(self.scratch.join("owner"))?.write_all(self.marker()?.as_bytes())?;
        let dir = self.scratch.join("work");
        fs::create_dir(&dir)?;
        let objects = self.common.join("objects");
        ensure!(objects.canonicalize()? == objects, "unsafe object directory");
        let path = objects.to_str().context("object directory encoding")?;
        ensure!(!path.contains(['\n', '\r']) && !path.starts_with('"'), "unsafe object path");
        let format = if base.len() == 64 { "sha256" } else { "sha1" };
        git(&dir, &["init", "-q", "--template=", &format!("--object-format={format}")])?;
        fs::write(dir.join(".git/objects/info/alternates"), format!("{path}\n"))?;
        for (key, fallback) in [("user.name", "coool"), ("user.email", "coool@localhost")] {
            let value = run(&self.repo, &["config", "--local", "--get", key], None)?;
            let value = if value.ok { value.out.trim_end() } else { fallback };
            line(value)?;
            git(&dir, &["config", key, value])?;
        }
        git(&dir, &["checkout", "-q", "--detach", base])?;
        Ok(dir)
    }

    pub fn land(&self, checks: &dyn Checks, cancel: &Cancel, notify: impl Fn(&Step)) -> Result<Status> {
        let _guard = self.lock(Lock::Landing)?;
        self.retarget(&notify)?;
        let mut session = Session { lander: self, checks, cancel, notify: &notify };
        let result = session.process();
        self.cleanup()?;
        result?;
        self.status()
    }
}

struct Session<'a> {
    lander: &'a Lander,
    checks: &'a dyn Checks,
    cancel: &'a Cancel,
    notify: &'a dyn Fn(&Step),
}

pub(super) fn now_ms() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_millis() as u64
}

impl Session<'_> {
    fn report(&mut self, step: Step) -> Result<()> {
        let changed = self.lander.update(|state| {
            let status = &mut state.status;
            match &step {
                Step::SentBack { entry, .. } => {
                    if !status.queue.contains(entry) {
                        return Ok(false);
                    }
                    status.queue.retain(|e| e != entry);
                }
                Step::Landed { entries, .. } => {
                    state.pending = None;
                    status.queue.retain(|e| !entries.contains(e));
                }
                Step::Blocked { .. } if state.pending.is_none() => return Ok(false),
                Step::Paused { .. } if status.current == step => return Ok(false),
                _ => {}
            }
            if matches!(step, Step::SentBack { .. } | Step::Landed { .. }) {
                status.results.push(step.clone());
                if status.results.len() > 20 {
                    status.results.remove(0);
                }
            }
            status.current = step.clone();
            Ok(true)
        })?;
        if changed {
            (self.notify)(&step);
        }
        Ok(())
    }

    fn send_back(&mut self, entry: Entry, reason: String, files: Vec<String>) -> Result<()> {
        self.report(Step::SentBack { at_ms: now_ms(), entry, reason, files })
    }

    fn check(&mut self, dir: &Path, entries: &[Entry], commit: &str) -> Result<CheckOutcome> {
        let paths = git(dir, &["ls-files", "-z"])?;
        let files = filtered(dir, &paths, true)?;
        if !files.is_empty() {
            return Ok(CheckOutcome::CouldNotRun(format!(
                "Some files need a Git filter. Check and merge this work manually, then remove it from the queue. Affected files include {}",
                files.join(", ")
            )));
        }
        self.report(Step::Checking { entries: entries.to_vec(), commit: commit.into() })?;
        if self.cancel.cancelled() {
            return Ok(CheckOutcome::CouldNotRun("cancelled".into()));
        }
        let outcome = self.checks.run(dir, self.cancel);
        if self.cancel.cancelled() {
            return Ok(CheckOutcome::CouldNotRun("cancelled".into()));
        }
        Ok(outcome)
    }

    fn pause(&mut self, reason: &str) -> Result<()> {
        self.report(Step::Paused { reason: reason.into() })
    }

    fn check_error(&mut self, reason: &str) -> Result<()> {
        if self.cancel.cancelled() {
            return self.pause("Landing was cancelled. Try again when ready.");
        }
        self.pause(&format!("Checks could not run. Fix the problem and try again. {}", tail(reason)))
    }

    fn process(&mut self) -> Result<()> {
        let l = self.lander;
        l.cleanup()?;
        if l.config.checks.is_empty() {
            return self.pause("No checks are set. Add land.checks to coool.json and try again.");
        }
        let mut batch = l.status()?.queue.iter().take(3).cloned().collect::<Vec<_>>();
        let mut changes = 0;
        let mut baseline = None;
        // Split failures depth first. Rebuild the right half on whatever
        // target passed and landed on the left.
        let mut groups = Vec::new();
        'batch: loop {
            if self.cancel.cancelled() {
                return self.pause("Landing was cancelled. Try again when ready.");
            }
            let state = l.snapshot()?;
            let base = l.base()?;
            // The process may have died between advancing Git and saving the result.
            if let Some(p) = state.pending {
                if base == p.commit || run(&l.repo, &["merge-base", "--is-ancestor", &p.commit, &base], None)?.ok {
                    self.finish(p)?;
                    continue;
                }
                if p.base == base && p.checks == l.config.checks && p.key == l.config.key && oid(&l.repo, TESTED).is_ok_and(|id| id == p.commit)
                {
                    if !self.checks.still_approved() {
                        return self.pause("coool.json changed while this was tested. Look at it in Settings, approve it, and try again.");
                    }
                    if !self.advance(&p)? {
                        return Ok(());
                    }
                    let next = l.base()?;
                    ensure!(next != base, "target branch did not advance");
                    if next == p.commit {
                        self.finish(p)?;
                    }
                    continue;
                }
                l.update(|state| {
                    state.pending = None;
                    Ok(())
                })?;
                changes += 1;
            }
            if changes >= 3 {
                return self.pause("The target keeps changing. Wait for changes to stop and try again.");
            }
            batch.retain(|e| state.status.queue.contains(e));
            let mut entries = groups.pop().unwrap_or_else(|| batch.clone());
            entries.retain(|e| batch.contains(e));
            if entries.is_empty() {
                return self.report(Step::Idle);
            }
            self.report(Step::Merging { entries: entries.clone() })?;
            let dir = l.prepare(&base)?;
            let mut commit = base.clone();
            for entry in entries.clone() {
                if self.cancel.cancelled() {
                    return self.pause("Landing was cancelled. Try again when ready.");
                }
                let msg = format!("Land {}: {}", entry.branch, entry.summary);
                let merge = run(
                    &dir,
                    &["merge", "--no-ff", "--no-edit", "--no-gpg-sign", "-m", &msg, "--", &entry.commit],
                    Some(&l.common.join("objects")),
                )?;
                if !merge.ok {
                    let files = git(&dir, &["diff", "--name-only", "--diff-filter=U", "-z"])?;
                    ensure!(!files.is_empty(), "merge failed: {}", tail(&merge.err));
                    if l.base()? != base {
                        changes += 1;
                        groups.clear();
                        continue 'batch;
                    }
                    self.send_back(entry.clone(), "merge conflict".into(), file_list(files.split_terminator('\0')))?;
                    entries.retain(|e| e != &entry);
                    if !entries.is_empty() {
                        groups.push(entries)
                    }
                    continue 'batch;
                }
                commit = oid(&dir, "HEAD")?;
            }
            if l.base()? != base {
                changes += 1;
                groups.clear();
                continue;
            }
            let outcome = self.check(&dir, &entries, &commit)?;
            if l.base()? != base {
                changes += 1;
                groups.clear();
                continue;
            }
            let mut flaky = false;
            match outcome {
                CheckOutcome::CouldNotRun(reason) => return self.check_error(&reason),
                CheckOutcome::Pass => {}
                CheckOutcome::Fail(_) => {
                    if entries.len() == 1 {
                        match self.check(&l.prepare(&commit)?, &entries, &commit)? {
                            CheckOutcome::Pass => flaky = true,
                            CheckOutcome::CouldNotRun(reason) => return self.check_error(&reason),
                            CheckOutcome::Fail(log) => {
                                if !self.baseline(&mut baseline, &base)? {
                                    return Ok(());
                                }
                                if l.base()? != base {
                                    changes += 1;
                                    groups.clear();
                                    continue;
                                }
                                self.send_back(entries.remove(0), tail(&log), vec![])?;
                                continue;
                            }
                        }
                    } else {
                        if !self.baseline(&mut baseline, &base)? {
                            return Ok(());
                        }
                        let second = entries.split_off(entries.len() / 2);
                        groups.push(second);
                        groups.push(entries);
                        continue;
                    }
                }
            }
            if self.cancel.cancelled() {
                return self.pause("Landing was cancelled. Try again when ready.");
            }
            // Keep the object reachable while the person's checkout is blocked.
            git(&l.repo, &["update-ref", "--no-deref", TESTED, &commit])?;
            // A removal or replacement before this transaction cancels the batch.
            l.update(|state| {
                if entries.iter().all(|e| state.status.queue.contains(e)) {
                    state.pending = Some(Tested { base, commit, entries, checks: l.config.checks.clone(), key: l.config.key.clone(), flaky });
                }
                Ok(())
            })?;
        }
    }

    fn baseline(&mut self, passed: &mut Option<String>, base: &str) -> Result<bool> {
        if passed.as_deref() == Some(base) {
            return Ok(true);
        }
        match self.check(&self.lander.prepare(base)?, &[], base)? {
            CheckOutcome::Pass => {
                *passed = Some(base.into());
                return Ok(true);
            }
            CheckOutcome::Fail(log) => self.report(Step::Paused {
                reason: format!(
                    "Checks failed on the target branch. Fix {} and try again. {}",
                    self.lander.config.branch,
                    tail(&log)
                ),
            })?,
            CheckOutcome::CouldNotRun(reason) => self.check_error(&reason)?,
        }
        Ok(false)
    }

    fn finish(&mut self, p: Tested) -> Result<()> {
        self.report(Step::Landed { at_ms: now_ms(), entries: p.entries, commit: p.commit, flaky: p.flaky })
    }

    fn advance(&mut self, p: &Tested) -> Result<bool> {
        let l = self.lander;
        let reference = format!("refs/heads/{}", l.config.branch);
        let mut files = Vec::new();
        let mut manual = false;
        let result = (|| -> Result<()> {
            if let Some(dir) = l.checkout(&reference, &mut files)? {
                let paths = git(
                    &dir,
                    &[
                        "diff-tree",
                        "--no-commit-id",
                        "--no-renames",
                        "-r",
                        "--name-only",
                        "-z",
                        &p.base,
                        &p.commit,
                        "--",
                    ],
                )?;
                files = filtered(&dir, &paths, false)?;
                if !files.is_empty() {
                    manual = true;
                    bail!(
                        "Some files need a Git filter. Run `git merge --ff-only {}` yourself in the target checkout, then try again.",
                        p.commit
                    );
                }
                if l.base()? != p.base {
                    return Ok(());
                }
                ensure!(git(&dir, &["symbolic-ref", "HEAD"])? == reference, "checkout changed");
                let result = run(
                    &dir,
                    &[
                        "merge",
                        "--ff-only",
                        "--no-squash",
                        "--no-stat",
                        "--no-autostash",
                        "--no-overwrite-ignore",
                        "--no-edit",
                        "--no-gpg-sign",
                        "--",
                        &p.commit,
                    ],
                    None,
                )?;
                if !result.ok {
                    files = file_list(result.err.lines().filter_map(|line| line.strip_prefix('\t')));
                    if files.is_empty() {
                        files = dirty(&dir)?
                    }
                    bail!("{}", tail(&result.err))
                }
            } else {
                git(&l.repo, &["update-ref", "--no-deref", &reference, &p.commit, &p.base])?;
            }
            Ok(())
        })();
        if let Err(e) = result {
            if l.base()? == p.base {
                self.report(Step::Blocked {
                    commit: p.commit.clone(),
                    reason: if manual { e.to_string() } else { format!(
                        "The checkout needs attention. Save your work or finish any Git operation and try again. {}",
                        tail(&e.to_string())
                    ) },
                    files,
                })?;
                return Ok(false);
            }
        }
        Ok(true)
    }
}
