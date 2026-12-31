// Unit tests for lib/projectFileRules.ts: `node --test app/src/lib/projectFileRules.test.ts` (Node 22.6+ strips the types).

import { test } from "node:test";
import assert from "node:assert/strict";
import { approveRowText, fileState, lastRun, runLine, withSetupNote, type ProjectFileStatus, type ProjectRun } from "./projectFileRules.ts";

const st = (o: Partial<ProjectFileStatus>): ProjectFileStatus => ({ root: "/p", path: "/p/coool.json", exists: true, lists: { setup: ["true"], cleanup: [], copy: [] }, error: null, approved: false, key: "k", runs: [], ...o });

test("file state", () => {
  assert.equal(fileState(undefined), "none");
  assert.equal(fileState(st({ exists: false, lists: null })), "none");
  assert.equal(fileState(st({ error: "too long", lists: null })), "refused");
  assert.equal(fileState(st({ lists: { setup: [], cleanup: [], copy: [] } })), "empty");
  assert.equal(fileState(st({ lists: { setup: [], cleanup: [], copy: [], checks: ["true"] } })), "waiting");
  assert.equal(fileState(st({})), "waiting");
  assert.equal(fileState(st({ approved: true })), "approved");
});

test("the Approve row matches every word of every list (so a search never shows Approve without them)", () => {
  const l = { setup: ["pnpm -C app install --frozen-lockfile"], cleanup: ["cargo clean", "rm  -rf  dist"], copy: [".env.local"], checks: ["pnpm vitest"] };
  const hay = approveRowText(l).toLowerCase();
  // Settings' search: every word of the query must be in the row's text (ui.tsx textMatches).
  const shows = (q: string) => q.toLowerCase().split(/\s+/).filter(Boolean).every((w) => hay.includes(w));
  for (const q of ["approve", "setup", "cleanup", "copy", "pnpm", "frozen-lockfile", "cargo clean", "dist", ".env.local", "coool.json"]) {
    assert.ok(shows(q), q);
  }
  for (const word of [...l.setup, ...l.cleanup, ...l.copy, ...l.checks].flatMap((c) => c.split(/\s+/)).filter(Boolean)) assert.ok(shows(word), word);
  assert.equal(approveRowText(null), "coool.json project file setup cleanup copy checks landing approve");
});

test("the setup line goes above the first message, on one line", () => {
  assert.equal(withSetupNote("fix it", null), "fix it");
  assert.equal(withSetupNote("", "coool: x"), "");
  assert.equal(withSetupNote("fix it", "coool: setup\nfailed"), "coool: setup failed\n\nfix it");
});

test("runs: the latest per worktree and kind, and their lines", () => {
  const r = (o: Partial<ProjectRun>): ProjectRun => ({ kind: "setup", project: "/p", worktree: "/w", state: "ok", summary: "1 command(s) in 2s", log: null, freed: null, at: 1, ...o });
  const runs = [r({}), r({ at: 5, state: "failed", summary: "`x` exited 1" }), r({ kind: "cleanup", at: 9, freed: 2048 }), r({ worktree: "/v", at: 20 })];
  assert.equal(lastRun(runs, "/w", "setup")?.at, 5);
  assert.equal(lastRun(runs, "/w", "cleanup")?.freed, 2048);
  assert.equal(lastRun(runs, "/x", "setup"), undefined);
  const b = (n: number) => `${n} B`;
  assert.equal(runLine("setup", r({}), b), "Setup ok · 1 command(s) in 2s");
  assert.equal(runLine("cleanup", r({ freed: 2048 }), b), "Clean freed 2048 B");
  assert.equal(runLine("setup", r({ state: "failed", summary: "`x` exited 1" }), b), "Setup failed: `x` exited 1");
  assert.equal(runLine("setup", r({ state: "skipped" }), b), "Setup skipped: waiting for approval");
  assert.equal(runLine("cleanup", r({ state: "none" }), b), "No cleanup in coool.json");
});
