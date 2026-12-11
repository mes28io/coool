import { test } from "node:test";
import assert from "node:assert/strict";
import { capLog, joinLog, laneAccess, laneCard, laneIdOf, laneKey, laneModelLabel, lanesOf, laneStateWord, shellLaneText, sortLanes, type LaneHelperRow } from "./laneHelpers.ts";

const T0 = 1_800_000_000_000;

const row = (o: Partial<LaneHelperRow> = {}): LaneHelperRow => ({
  id: 1_000_001,
  parent: 3,
  parent_session: "s-lead",
  depth: 1,
  cli: "opencode",
  model: "opencode-go/glm-5.3",
  title: "Read the notes",
  brief: "Read notes.txt and say its first word.\nNothing else.",
  cwd: "/tmp/p",
  worktree: null,
  branch: null,
  write: false,
  state: "running",
  started: T0,
  ended: null,
  exit: null,
  why: null,
  changed: null,
  command: "opencode run -m opencode-go/glm-5.3 …",
  log: null,
  last: null,
  ...o,
});

test("a lane helper's pane key round-trips and nothing else reads as one", () => {
  assert.equal(laneKey(7), "lane:7");
  assert.equal(laneIdOf("lane:7"), 7);
  for (const k of ["claude:abc", "lane:", "lane:x", "lane:0", "lane:-2", "lane:1.5", null, undefined]) assert.equal(laneIdOf(k), null, String(k));
});

test("labels: the model in words, the state, the access", () => {
  assert.equal(laneModelLabel("antigravity", "gemini-4-hydrogen-low").endsWith(" low"), true);
  assert.equal(laneStateWord("stopped"), "Stopped");
  assert.equal(laneAccess({ write: false, branch: null }), "read-only");
  assert.equal(laneAccess({ write: true, branch: "coool-helper/3-2" }), "may edit · worktree coool-helper/3-2");
});

test("a lead's lane helpers: by its session id, else by its chat; running first, then the newest", () => {
  const rows = [row({ id: 1 }), row({ id: 2, parent: 9, parent_session: null }), row({ id: 3, parent_session: null, state: "done", started: T0 + 5 }), row({ id: 4, state: "failed", started: T0 + 9 })];
  assert.deepEqual(lanesOf(rows, { id: "s-lead", chat: 3 }).map((r) => r.id), [1, 3, 4]);
  assert.deepEqual(lanesOf(rows, { id: "other", chat: 9 }).map((r) => r.id), [2]);
  assert.deepEqual(lanesOf(rows, { id: "other", chat: null }), []);
  assert.deepEqual(sortLanes(rows).map((r) => r.id), [1, 2, 4, 3]);
  assert.deepEqual(sortLanes([rows[0], row({ id: 5, started: T0 + 1 })]).map((r) => r.id), [5, 1]);
});

test("its Jobs card: the CLI's mark, the model in words, the state, the result or why it failed", () => {
  const live = laneCard(row());
  assert.equal(live.ref, "lane:1000001");
  assert.equal(live.source, "job");
  assert.equal(live.cli, "opencode");
  assert.equal(live.state, "running");
  assert.equal(live.stoppable, true);
  assert.equal(live.kind, "opencode run · read-only");
  assert.equal(live.handoff, "Read notes.txt and say its first word.");
  const done = laneCard(row({ state: "done", ended: T0 + 6000, exit: 0, last: "marmalade" }));
  assert.deepEqual([done.state, done.result, done.durationMs, done.stoppable], ["done", "marmalade", 6000, false]);
  const wrote = laneCard(row({ state: "done", ended: T0 + 1, write: true, changed: ["a.ts", "b.ts"] }));
  assert.equal(wrote.result, "2 files changed");
  const failed = laneCard(row({ state: "failed", ended: T0 + 1, exit: 3, why: "exited with status 3" }));
  assert.deepEqual([failed.state, failed.error, failed.stopped], ["failed", "exited with status 3", false]);
  const stopped = laneCard(row({ cli: "antigravity", model: "gemini-4-hydrogen-low", state: "stopped", ended: T0 + 1, why: "stopped" }));
  assert.deepEqual([stopped.state, stopped.error, stopped.stopped, stopped.kind], ["failed", "Stopped", true, "agy -p · read-only"]);
});

test("a shell lane's card text: the description, else the brief; the model and how it runs", () => {
  assert.deepEqual(shellLaneText({ cli: "opencode", model: "opencode-go/glm-5.3", brief: "prompt from /tmp/b.md", cwd: "/w", count: 1 }, "Review the parser"), {
    title: "Review the parser",
    meta: `${laneModelLabel("opencode", "opencode-go/glm-5.3")} · opencode run`,
  });
  assert.equal(shellLaneText({ cli: "codex", model: null, brief: "fix it\nmore", cwd: null, count: 3 }).title, "fix it");
  assert.equal(shellLaneText({ cli: "codex", model: null, brief: "", cwd: null, count: 3 }).meta, "3 × codex exec");
  assert.equal(shellLaneText({ cli: "claude", model: null, brief: "", cwd: null, count: 1 }, "  ").title, "claude -p helper");
});

test("transcript pieces join by offset; a dropped start replaces; the screen keeps the end", () => {
  let have = { text: "", next: 0, clipped: false };
  have = joinLog(have, { from: 0, text: "one\n", next: 4, clipped: false, state: "running" });
  have = joinLog(have, { from: 4, text: "two\n", next: 8, clipped: false, state: "running" });
  assert.deepEqual(have, { text: "one\ntwo\n", next: 8, clipped: false });
  assert.equal(joinLog(have, { from: 8, text: "", next: 8, clipped: false, state: "done" }), have);
  assert.deepEqual(joinLog(have, { from: 100, text: "late\n", next: 105, clipped: true, state: "running" }), { text: "late\n", next: 105, clipped: true });
  assert.deepEqual(capLog("short"), { text: "short", cut: false });
  const big = Array.from({ length: 100 }, (_, i) => `line ${i}`).join("\n");
  const c = capLog(big, 50);
  assert.equal(c.cut, true);
  assert.ok(c.text.length <= 50 && c.text.startsWith("line ") && c.text.endsWith("line 99"));
});
