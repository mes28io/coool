import { test } from "node:test";
import assert from "node:assert/strict";
import { keepTabs, lastCloseLine, noticeText, reasonText, restoreTabs, safeText } from "./lifeRules.ts";
import type { Leaf, Tab } from "../store.ts";

test("the notice says what happened, calmly", () => {
  assert.equal(noticeText({ kind: "relaunched", hang: false, when_ms: 0 }, 2), "coool closed unexpectedly and reopened. Your chats are back.");
  assert.equal(noticeText({ kind: "relaunched", hang: false, when_ms: 0 }), "coool closed unexpectedly and reopened.");
  assert.equal(noticeText({ kind: "relaunched", hang: true, when_ms: 0 }, 1), "coool stopped responding and was reopened. Your chats are back.");
  assert.equal(noticeText({ kind: "relaunched", hang: true, when_ms: 0 }, 0), "coool stopped responding and was reopened.");
  assert.equal(noticeText({ kind: "page", hang: false, when_ms: 0 }, 3), "The window stopped responding and was reloaded.");
  assert.equal(noticeText({ kind: "reopened", hang: false, when_ms: 0 }), "coool closed unexpectedly last time.");
  assert.equal(safeText("two_unclean"), "Opened in safe start after two unexpected closes");
  assert.equal(safeText("asked"), "Opened in safe start");
});

test("Settings' last unexpected close, in one line", () => {
  const now = new Date(2026, 11, 11, 15, 0).getTime();
  const at = new Date(2026, 11, 11, 14, 5).getTime();
  assert.match(lastCloseLine({ when_ms: at, reason: null, version: "0.9.0" }, now), /^today .* · no crash record/);
  assert.match(lastCloseLine({ when_ms: at - 86_400_000, reason: "coool 0.9.0 stopped responding: the app's main thread stuck for 10 s", version: "" }, now), /^yesterday .* · the window stopped responding$/);
  assert.equal(reasonText("coool 0.9.0 panicked in thread 'main' at src/lib.rs:1:1: boom"), "crashed (thread main)");
});

const leaf = (id: string, target: Leaf["target"]): Leaf => ({ type: "leaf", id, target });

test("only sessions are kept for a relaunch, and only those still known come back", () => {
  const tabs: Tab[] = [
    { id: "t1", focus: "a", root: { type: "split", id: "s", dir: "row", ratio: 0.5, a: leaf("a", { kind: "session", key: "claude:1" }), b: leaf("b", { kind: "pty", id: 3 }) } },
    { id: "t2", focus: "c", root: leaf("c", { kind: "chat", id: 9 }) },
    { id: "t3", focus: "d", root: leaf("d", { kind: "session", key: "codex:2" }) },
  ];
  const k = keepTabs(tabs, "t2", 5);
  assert.deepEqual(
    k.tabs.map((t) => t.id),
    ["t1", "t3"],
  );
  assert.equal(k.active, "t1", "the active tab had no session: the first kept one");
  const root = k.tabs[0].root;
  assert.ok(root.type === "split" && root.b.type === "leaf" && root.b.target === null, "the terminal pane comes back empty");
  const back = restoreTabs(JSON.stringify(k), new Set(["claude:1"]));
  assert.deepEqual(
    back?.tabs.map((t) => t.id),
    ["t1"],
  );
  assert.equal(restoreTabs(JSON.stringify(k), new Set()), null);
  assert.equal(restoreTabs("not json", new Set(["claude:1"])), null);
  assert.equal(restoreTabs(null, new Set()), null);
});
