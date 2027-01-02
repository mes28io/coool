import assert from "node:assert/strict";
import { test } from "node:test";
import { chatMood, jobMood, STATES, topMood, type MarkMood } from "./markMood.ts";

test("a chat's state: asking wins, then work, then an unseen answer", () => {
  assert.equal(chatMood({ status: "busy", needs: true }), "needs");
  assert.equal(chatMood({ status: "needs" }), "needs");
  assert.equal(chatMood({ status: "busy" }), "working");
  assert.equal(chatMood({ status: "starting" }), "working");
  assert.equal(chatMood({ status: "idle" }), "new");
  assert.equal(chatMood({ status: "idle", seen: true }), "waiting", "in its own header there is no news");
  assert.equal(chatMood({ status: "ended", seen: true }), "asleep");
  assert.equal(chatMood({ status: "ended", awake: true }), "waiting", "kept awake in its row");
  assert.equal(chatMood({ status: "ended" }), "asleep");
  assert.equal(chatMood({ awake: true }), "waiting");
  assert.equal(chatMood({ seen: true }), "waiting");
  assert.equal(chatMood({}), "asleep");
});

test("a job's state: it asks, runs, or has ended one of three ways", () => {
  assert.equal(jobMood({ running: true, needs: true }), "needs");
  assert.equal(jobMood({ running: true }), "working");
  assert.equal(jobMood({ end: "failed" }), "failed");
  assert.equal(jobMood({ end: "stopped" }), "asleep");
  assert.equal(jobMood({ end: "quiet" }), "asleep");
  assert.equal(jobMood({ end: "done" }), "done");
  assert.equal(jobMood({}), "done");
});

test("several states as one: what asks for you first, what is over last; every state has its own rank and word", () => {
  assert.equal(topMood([]), "asleep");
  assert.equal(topMood(["asleep", "waiting", "working", "new"]), "working");
  assert.equal(topMood(["working", "needs", "failed"]), "needs");
  assert.equal(topMood(["done", "failed", "asleep"]), "failed");
  const all = Object.keys(STATES) as MarkMood[];
  assert.equal(new Set(all.map((m) => STATES[m].rank)).size, all.length);
  assert.equal(new Set(all.map((m) => STATES[m].word)).size, all.length);
  for (const m of ["working", "waiting", "asleep"] as const) assert.equal(STATES[m].badge, null);
});
