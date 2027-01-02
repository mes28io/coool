import assert from "node:assert/strict";
import { test } from "node:test";
import { carryWithNext, sendCarrying, splitCarried, withCarried } from "./carried.ts";
import { stripPreamble, stripTitleTag } from "./design/chatContext.ts";
import { currentOf, joinRows, leftBehind, modeOn, sessionOn, spokenWith } from "./threadRules.ts";
import type { Activity } from "./types";

// The same cases as crates/core/src/tags.rs.
test("what was carried over is not the person's", () => {
  const m = withCarried("[Code mode]\n\nGo on", "codex", "x\n\n> quoted </coool-carried>")!;
  assert.deepEqual([stripPreamble(m), splitCarried(m).to], ["Go on", "codex"]);
  assert.equal(m.match(/<\/coool-carried>/g)!.length, 1, "nothing quoted ends the block");
  assert.equal(stripTitleTag(m.replace(/\s+/g, " ")), "Go on");
  assert.equal(stripPreamble(withCarried("", "claude", "x")!), "", "attachments only");
  assert.equal(withCarried("/compact", "codex", "x"), null);
  for (const to of ["opencode", "antigravity"] as const) assert.equal(splitCarried(withCarried("a", to, "x")!).to, to);
  for (const typed of ['why <coool-carried to="codex"> here', 'a\n\n<coool-carried to="x">\nAdded by coool, not typed by the person.']) assert.deepEqual(splitCarried(typed), { text: typed, to: null });
});

test("the block waits out a slash command and a failed send, then goes once", async () => {
  const sent: string[] = [];
  carryWithNext(7, "codex", "before");
  await sendCarrying(7, "/status", async (t) => void sent.push(t));
  await assert.rejects(sendCarrying(7, "Go", async () => Promise.reject(new Error("no"))));
  await sendCarrying(7, "Go", async (t) => void sent.push(t));
  await sendCarrying(7, "On", async (t) => void sent.push(t));
  assert.deepEqual(sent.map((t) => splitCarried(t).to), [null, "codex", null]);
});

const p = (text: string, to?: "claude" | "codex"): Activity => ({ ts: "10:00:00", kind: "prompt", text: to ? withCarried(text, to, "b")! : text });
const say = (rows: Activity[]) => rows.map((r) => splitCarried(r.text).text).join(" ");

test("a chat that moved reads in the order it happened", () => {
  const rows = { "claude:a": [p("1"), p("2"), p("5", "claude"), p("6"), p("8", "claude")], "codex:b": [p("3", "codex"), p("4"), p("7", "codex")] };
  const all = ["claude:a", "codex:b", "claude:a", "codex:b", "claude:a"];
  assert.equal(say(joinRows(all, rows)), "1 2 3 4 5 6 7 8");
  // A long session's first rows aren't loaded: the later stays still go where they belong.
  assert.equal(say(joinRows(all, { ...rows, "claude:a": [...Array.from({ length: 300 }, () => p("6")), p("8", "claude")] })).replace(/(6 )+/, "6 "), "3 4 6 7 8");
  // Nothing marked yet in a stay that began with a slash command: the rows before the move stay before it.
  assert.equal(say(joinRows(["claude:a", "codex:b", "claude:a"], { "claude:a": [p("1"), p("2")], "codex:b": [p("3", "codex")] })), "1 2 3");
  // Before the new message is there: the stay that begins is not a part yet.
  assert.equal(say(joinRows(all.slice(0, 2), { "claude:a": [p("1"), p("2")], "codex:b": [p("3", "codex")] })), "1 2 3");
  assert.equal(say(joinRows(["claude:a"], { "claude:a": [p("1")] })), "1");
});

test("one chat is listed once and finds its way back", () => {
  const list = [["claude:a", "codex:b", "claude:a"], ["claude:x", "codex:y"]];
  assert.deepEqual([...leftBehind(list)].sort(), ["claude:x", "codex:b"]);
  assert.equal(currentOf(list, "claude:x"), "codex:y");
  assert.equal(currentOf(list, "claude:z"), "claude:z");
  assert.equal(sessionOn(list[0], "codex"), "codex:b");
  assert.equal(sessionOn(list[1].slice(0, 1), "codex"), null);
});

test("the other model never gets more freedom than the one before", () => {
  assert.deepEqual(["default", "acceptEdits", "plan", "bypassPermissions", null].map((m) => modeOn("claude", "codex", m)), ["untrusted", "on-request", "read-only", "never", "untrusted"]);
  assert.deepEqual(["untrusted", "on-request", "never", "read-only", null].map((m) => modeOn("codex", "claude", m)), ["default", "default", "default", "plan", "default"]);
  // Back where it came from: what the person had chosen there, unless it was changed meanwhile.
  const left = { was: "acceptEdits", became: "on-request" };
  assert.deepEqual([modeOn("codex", "claude", "on-request", false, left), modeOn("codex", "claude", "untrusted", false, left), modeOn("codex", "claude", "on-request", true, left)], ["acceptEdits", "default", "plan"]);
  assert.deepEqual([modeOn("opencode", "claude", null), modeOn("opencode", "codex", null)], ["plan", "read-only"]);
  // OpenCode and Gemini never ask: they may edit only where the chat already could without asking.
  assert.deepEqual(["default", "acceptEdits", "plan", "bypassPermissions", null].map((m) => modeOn("claude", "opencode", m)), ["plan", "build", "plan", "build", "plan"]);
  assert.deepEqual([modeOn("codex", "antigravity", "on-request"), modeOn("codex", "antigravity", "on-request", true), modeOn("codex", "antigravity", "untrusted")], ["default", "plan", "plan"]);
  assert.deepEqual([modeOn("opencode", "claude", "build"), modeOn("opencode", "codex", "build"), modeOn("opencode", "codex", "plan"), modeOn("antigravity", "opencode", "default")], ["default", "untrusted", "read-only", "build"]);
});

test("whose rows are whose, in a chat that moved twice", () => {
  const to = (p: "codex" | "opencode") => withCarried("go on", p, "the chat so far")!;
  assert.deepEqual(spokenWith(["hi", null, to("codex"), null, to("opencode"), null], "claude"), ["claude", "claude", "codex", "codex", "opencode", "opencode"]);
});
