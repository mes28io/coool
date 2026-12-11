// Unit tests for lib/prRules.ts: `node --test app/src/lib/prRules.test.ts`.

import { test } from "node:test";
import assert from "node:assert/strict";
import { canWake, checksSummary, chip, cleared, defaultBranchWarning, fold, isPrUrl, needsSheet, prWhere, seenOf, shortLabel, steps, type PrInfo, type RepoState, type WatchEvent } from "./prRules.ts";

const pr = (p: Partial<PrInfo> = {}): PrInfo => ({ number: 12, url: "https://github.com/o/r/pull/12", state: "open", draft: false, title: "Fix menu", head: "fix-march", base: "main", mergeable: "mergeable", checks: [], reviews: [], comments: [], ...p });

test("what one click runs", () => {
  assert.deepEqual(steps("commit_push", 0), ["commit", "push"]);
  assert.deepEqual(steps("commit_push_pr", 0), ["commit", "push", "create"]);
  assert.deepEqual(steps("push", 3), ["push"]);
  assert.deepEqual(steps("open_pr", 2), ["push", "create"]);
  assert.deepEqual(steps("open_pr", 0), ["create"]);
  assert.equal(needsSheet("open_pr"), true);
  assert.equal(needsSheet("commit_push_pr"), true);
  assert.equal(needsSheet("push"), false);
  assert.equal(shortLabel("push", 1), "Push 1 commit");
  assert.equal(shortLabel("push", 3), "Push 3 commits");
  assert.equal(shortLabel("open_pr", 2), "Push & open PR");
});

const repoState = (r: Partial<RepoState> = {}): RepoState => ({
  root: "/r",
  branch: "fix-march",
  busy: null,
  staged: 0,
  remotes: 2,
  remote: "origin",
  remote_url: "git@github.com:me/proj.git",
  remote_url_id: "id1",
  push_urls: 1,
  github: true,
  head: "a41c2d9e8f7b6a5c4d3e2f1a0b9c8d7e6f5a4b3c",
  repo: "me/proj",
  pr_repo: "up/proj",
  pr_head: "me:fix-march",
  pr_base: "trunk",
  pr_note: null,
  upstream_branch: null,
  upstream_known: false,
  ahead: 2,
  ahead_known: true,
  behind: null,
  index_tree: null,
  over_default: 2,
  default_branch: "main",
  gh: "ready",
  pr: null,
  ...r,
});

test("a click sends back what it showed", () => {
  const r = repoState();
  assert.deepEqual(seenOf(r), { branch: "fix-march", head: r.head, commit: null, remote: "origin", url: "git@github.com:me/proj.git", url_id: "id1", index_tree: null, dst: "fix-march", pr_repo: "up/proj", pr_head: "me:fix-march", pr_base: "trunk" });
  // A branch tracking another remote branch: that one is the destination; the click's own commit rides along.
  assert.deepEqual(seenOf(repoState({ upstream_branch: "fix/march" }), "abc1234"), { ...seenOf(r), dst: "fix/march", commit: "abc1234" });
  // The sheet names the repository, the head (with its owner from a fork) and the base; nothing when unknown.
  assert.equal(prWhere(r), "me:fix-march into trunk on up/proj");
  assert.equal(prWhere(repoState({ pr_repo: null })), null);
});

test("the default branch warning names the remote and branch", () => {
  assert.equal(defaultBranchWarning({ remote: "origin", upstream_branch: "main", branch: "main", default_branch: "main" }), "origin/main is this repository's default branch. Pushing puts these commits on it directly, without a pull request or review.");
});

test("only github.com pull request pages open", () => {
  assert.equal(isPrUrl("https://github.com/mes28io/coool/pull/7"), true);
  for (const u of ["https://github.com/o/r/pull/7/files", "http://github.com/o/r/pull/7", "https://github.com.evil.io/o/r/pull/7", "https://github.com/o/r/issues/7", "javascript:alert(1)"]) assert.equal(isPrUrl(u), false, u);
});

test("the chip", () => {
  assert.deepEqual(checksSummary(pr()), { text: "no checks", tone: "none" });
  const checks = [
    { name: "a", state: "pass" as const, url: null },
    { name: "b", state: "pending" as const, url: null },
    { name: "c", state: "skip" as const, url: null },
  ];
  assert.deepEqual(checksSummary(pr({ checks })), { text: "1 running", tone: "pending" });
  assert.deepEqual(checksSummary(pr({ checks: [...checks, { name: "d", state: "fail", url: null }] })), { text: "1 failing", tone: "fail" });
  assert.deepEqual(checksSummary(pr({ checks: [checks[0], checks[0]] })), { text: "2 checks passed", tone: "pass" });
  const c = chip(pr({ mergeable: "conflicting", checks: [checks[0]] }));
  assert.equal(c.state, "conflicts");
  assert.equal(c.tone, "fail");
  assert.equal(chip(pr({ state: "merged" })).checks, "");
  assert.equal(chip(pr({ draft: true })).state, "draft");
  assert.match(chip(pr({ reviews: [{ id: "r", author: "x", state: "CHANGES_REQUESTED", body: "", at: "" }] })).title, /changes requested/);
});

const ev = (e: Partial<WatchEvent>): WatchEvent => ({ chat: 1, pr: pr(), notices: [], message: null, wake: null, stopped: false, error: null, ...e });

test("watch events fold into the chat's notices", () => {
  let w = fold(undefined, ev({}), 1);
  assert.equal(w.notices.length, 0);
  assert.equal(w.message, null);
  w = fold(w, ev({ notices: [{ kind: "checks_failed", line: "Check failed: test", actionable: true }], message: "Pull request #12 (u) on GitHub needs attention:\n\nFailed checks:\n- test" }), 2);
  assert.equal(w.notices.length, 1);
  assert.match(w.message!, /Failed checks/);
  // A second actionable read adds its part under the same header.
  w = fold(w, ev({ notices: [{ kind: "conflicted", line: "It has conflicts", actionable: true }], message: "Pull request #12 (u) on GitHub needs attention:\n\nIt now conflicts with main." }), 3);
  assert.equal(w.message, "Pull request #12 (u) on GitHub needs attention:\n\nFailed checks:\n- test\n\nIt now conflicts with main.");
  // A failed read keeps the last PR.
  w = fold(w, ev({ pr: null, error: "gh: timeout" }), 4);
  assert.equal(w.pr?.number, 12);
  assert.equal(w.error, "gh: timeout");
  w = cleared(w);
  assert.deepEqual([w.notices.length, w.message], [0, null]);
  // At most six notices kept.
  for (let i = 0; i < 9; i++) w = fold(w, ev({ notices: [{ kind: "comment", line: `c${i}`, actionable: true }], message: "h\n\nx" }), 10 + i);
  assert.equal(w.notices.length, 6);
  assert.equal(w.notices[0].line, "c3");
});

test("the automatic path sends only to an idle running chat", () => {
  assert.equal(canWake({ running: true, state: "idle" }), true);
  assert.equal(canWake({ running: true, state: "working" }), false);
  assert.equal(canWake({ running: false, state: "idle" }), false);
  assert.equal(canWake(null), false);
});
