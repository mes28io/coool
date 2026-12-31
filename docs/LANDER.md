# Lander

The core runs one landing at a time per Git common directory. The app decides
when to call it, obtains the person's checks, and runs them inside its sandbox.

```json
{"land":{"branch":"main","checks":["pnpm test"]}}
```

* Pass the repository path and the full contents of coool.json to
  `LandConfig::parse`. Without a target it tries the local counterpart of
  origin/HEAD, then main and master. `validate` checks a constructed config.
  The file limit is 64 KiB. Up to ten nonempty checks of 300 characters each
  are accepted. Missing checks pause the queue.
* Construct `Lander::new(repo, parent, config)` with an existing, stable,
  app-owned integration parent outside project checkouts. Use real, trusted
  paths. All callers, including linked worktrees, must use the same parent.
  Deny agents and checks write access to the parent and its state files.
  Only the temporary integration checkout needs to be writable by checks.
* `submit(branch, summary, chat_id, notify)` takes a local branch name.
  A detached HEAD has no branch to submit. The same commit returns the
  original entry. Submitting a new tip replaces its entry in place.
  The queue holds 100 entries. Submissions during checks wait for the next
  landing. A submission leaves an active check or pause reason visible.
* `remove(branch) -> Result<bool>` returns true when it removes an entry.
  It leaves the Git branch alone. Removal or replacement before journaling
  prevents the old batch from landing. Remaining entries can be retested.
  A fast-forward already journaled may still finish. Its result names the
  tested entries and leaves any new submission in the queue.
* `land(checks, cancel, notify)` is a blocking call for a worker thread.
  Each call takes up to three entries. Calling it again explicitly retries a
  blocked or paused queue. `Checks::run` must run the configured checks for
  this config, enforce its own time and resource limits and observe
  `Cancel::cancelled()`. Signal cancellation with `Cancel::cancel()`.
  Use a fresh default token for a new attempt. Return `CheckOutcome::Pass`,
  `Fail(log)` or `CouldNotRun(reason)`. An empty checking batch tests the
  target itself. A passing retry of a single failure marks the landing flaky.
* Callbacks run outside the state lock. Read `status()` at any time
  for the queue, current step and up to 20 results in chronological order.
  Each `Step::SentBack` and `Step::Landed` has an `at_ms: u64` timestamp in
  milliseconds since the Unix epoch, recorded when the result is reported.
  Check logs keep the last 8 KiB. File reports are bounded. Git or storage
  errors may return directly to the caller. Surface these and retry explicitly.

The private checkout has its own Git directory, index and detached HEAD.
It reads project objects through Git alternates. Integration merges write
objects into the project so the checked commit can fast-forward directly.
The app isolates checks from the original project with the setup wall. The
network stays open to them: many test suites need it. Git calls disable hooks, signing, lazy fetching and transport protocols,
with a 60 second deadline and 1 MiB per output stream.

Git runs without global settings. Before checks, the lander scans the
integration index for filtered files, including unchanged files. If any
exist, checks pause. Check and merge that work manually, then remove its
queue entry. Before updating a checked-out target, the lander checks
changed paths against that checkout's attributes. A filter blocks the
update and lists affected paths. Review the filter configuration first,
then run the suggested `git merge --ff-only <commit>` in that checkout
and retry landing. Local clean, smudge and process commands are disabled
for Git operations that could invoke them. Keep Git configuration stable
while those operations run.

The app parent holds `coool-land-<key>.json` (queue, journal and results),
its atomic replacement `.tmp`, and sibling `.landing.lock` and `.state.lock`
files. The key is the SHA-256 of the canonical Git common directory path.
Old state in Git metadata is ignored. Resubmit any work from that queue.
A second landing immediately returns an “already landing” error. Queue
reads and writes use a separate lock with a four-second contention limit.
Checks and Git merges run outside this short lock.

A passing batch is journaled before advancing the branch.
`refs/coool/lander/tested` retains the latest tested commit. A retry
can reuse it while the base, entries and configured checks match. The next
landing removes marked scratch data and resumes from the durable queue.
Avoid deleting or garbage collecting submitted commits before landing.
