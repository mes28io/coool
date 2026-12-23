import { test } from "node:test";
import assert from "node:assert/strict";
import { adoptOwners, keyMode, leaveBare, modeOf, NO_MODES, readKeys, withMode, type ModeOwner } from "./chatModes.ts";

const o = (chat: number | null, key: string | null = null, place = "t"): ModeOwner => ({ chat, key, place });

test("each chat has its own mode", () => {
  const m = withMode(NO_MODES, o(1, "claude:a"), "design");
  assert.equal(modeOf(m, o(1, "claude:a")), "design");
  assert.equal(modeOf(m, o(2, "claude:b")), "code", "another chat, never in Design mode");
  const n = withMode(withMode(m, o(2, "claude:b"), "design"), o(1, "claude:a"), "code");
  assert.equal(modeOf(n, o(1, "claude:a")), "code");
  assert.equal(modeOf(n, o(2, "claude:b")), "design", "switching one leaves the other");
});

test("it is remembered by session: after the app restarts, chat ids mean something else", () => {
  const m = withMode(NO_MODES, o(1, "claude:a"), "design");
  const next = { ...NO_MODES, keys: readKeys(JSON.stringify(m.keys)) };
  assert.equal(modeOf(next, o(7, "claude:a")), "design");
  assert.equal(modeOf(next, o(1, "claude:b")), "code");
  assert.equal(modeOf(next, o(null, "claude:a")), "code", "ended: Code mode has its history");
  assert.equal(keyMode(next, "claude:a"), "design", "and what it was left in is still known");
  assert.deepEqual([readKeys(null), readKeys("{"), readKeys("[1,\"x\"]")], [[], [], ["x"]]);
});

test("a new chat keeps its mode when its session appears, and when it gets another one", () => {
  let m = withMode(NO_MODES, o(1), "design");
  m = adoptOwners(m, { 1: "claude:a" }, {});
  assert.deepEqual(m.keys, ["claude:a"]);
  m = adoptOwners(m, { 1: "claude:b" }, { 1: "claude:a" });
  assert.equal(modeOf(m, o(1, "claude:b")), "design");
  assert.equal(keyMode(m, "claude:a"), "design", "the earlier conversation keeps what it had");
  const restarted = adoptOwners({ ...NO_MODES, keys: ["claude:a"] }, { 3: "claude:b" }, { 3: "claude:a" });
  assert.equal(modeOf(restarted, o(3, "claude:b")), "design", "also when only its session's key says so");
  assert.equal(adoptOwners(m, { 1: "claude:b" }, { 1: "claude:b" }), m, "nothing new: the same object");
});

test("an ended chat's old pick doesn't overrule its session's later one", () => {
  let m = withMode(NO_MODES, o(1, "claude:a"), "code");
  m = withMode(m, o(2, "claude:a"), "design");
  assert.equal(adoptOwners(m, { 1: "claude:a" }, { 1: "claude:a" }), m);
  assert.equal(modeOf(m, o(2, "claude:a")), "design", "resumed as another chat");
});

test("with no chat on screen a mode lasts until the person goes elsewhere", () => {
  const home: ModeOwner = { chat: null, key: null, place: null };
  const m = withMode(NO_MODES, home, "design");
  assert.equal(modeOf(m, home), "design");
  assert.equal(modeOf(m, o(null, null, "terminal")), "code");
  const pane = withMode(NO_MODES, o(null, null, "pane1/"), "design");
  assert.equal(modeOf(leaveBare(pane, o(null, null, "pane1/p:3")), o(null, null, "pane1/p:3")), "code", "a terminal opened in that empty pane shows");
  assert.equal(modeOf(leaveBare(m, o(3)), home), "code", "home again later");
  assert.equal(leaveBare(m, home), m);
});
