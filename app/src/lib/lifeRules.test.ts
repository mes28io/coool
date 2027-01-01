import { test } from "node:test";
import assert from "node:assert/strict";
import { allBack, carriedText, keepTabs, lastCloseLine, mergeTabs, keptSessions, noticeText, reasonText, restoreTabs, safeText } from "./lifeRules.ts";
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

test("a reloaded page gets its chats and terminals back too; another run only its sessions", () => {
  const tabs: Tab[] = [
    { id: "t1", focus: "a", root: { type: "split", id: "s", dir: "row", ratio: 0.5, a: leaf("a", { kind: "chat", id: 4 }), b: leaf("b", { kind: "pty", id: 3 }) } },
    { id: "t2", focus: "c", root: leaf("c", { kind: "session", key: "claude:1" }) },
    { id: "t3", focus: "d", root: leaf("d", { kind: "pty", id: 8 }) },
  ];
  const raw = JSON.stringify(keepTabs(tabs, "t1", 5, "run1"));
  const live = (run: string) => ({ run, chats: new Set([4]), ptys: new Set([3]) });
  const same = restoreTabs(raw, new Set(["claude:1"]), live("run1"));
  assert.deepEqual([same?.tabs.map((t) => t.id), same?.active], [["t1", "t2"], "t1"], "the terminal that ended is gone");
  assert.deepEqual(same?.tabs[0].root, tabs[0].root);
  const other = restoreTabs(raw, new Set(["claude:1"]), live("run2"));
  assert.deepEqual(other?.tabs.map((t) => t.id), ["t2"]);
});

test("the tabs wait for the session list, and join what was opened meanwhile", () => {
  const tabs: Tab[] = [
    { id: "t1", focus: "a", root: leaf("a", { kind: "session", key: "claude:1" }) },
    { id: "t2", focus: "b", root: leaf("b", { kind: "session", key: "claude:2" }) },
  ];
  const raw = JSON.stringify(keepTabs(tabs, "t2", 5, "r"));
  const live = { run: "r", chats: new Set<number>(), ptys: new Set<number>() };
  const back = (known: string[]) => restoreTabs(raw, new Set(known), live);
  assert.ok(!allBack(raw, back([]), live), "the list is still empty");
  assert.ok(!allBack(raw, back(["claude:1"]), live));
  assert.ok(allBack(raw, back(["claude:1", "claude:2"]), live));
  assert.ok(allBack(null, null, live));
  const k = back(["claude:1", "claude:2"])!;
  assert.deepEqual(mergeTabs(k, { tabs: [], active: null }), { tabs, active: "t2" });
  const mine: Tab = { id: "n1", focus: "c", root: leaf("c", { kind: "session", key: "claude:2" }) };
  const m = mergeTabs(k, { tabs: [mine], active: "n1" });
  assert.deepEqual([m.tabs.map((t) => t.id), m.active], [["t1", "n1"], "n1"], "not opened twice, and the front one stays");
  const split: Tab = { id: "t3", focus: "x", root: { type: "split", id: "s", dir: "row", ratio: 0.5, a: leaf("x", { kind: "chat", id: 7 }), b: leaf("y", { kind: "session", key: "claude:9" }) } };
  const m2 = mergeTabs({ tabs: [split], active: "t3", saved_ms: 0 }, { tabs: [mine], active: "n1" }, (t) => (t.kind === "chat" && t.id === 7 ? "claude:2" : t.kind === "session" ? t.key : String(t.id)));
  assert.deepEqual(m2.tabs[0], { id: "t3", focus: "y", root: leaf("y", { kind: "session", key: "claude:9" }) }, "only the pane that is open already goes");
});

test("Home in front comes back as Home", () => {
  const tabs: Tab[] = [{ id: "t1", focus: "a", root: leaf("a", { kind: "session", key: "claude:1" }) }];
  const raw = JSON.stringify(keepTabs(tabs, null, 5, "r"));
  const live = (run: string) => ({ run, chats: new Set<number>(), ptys: new Set<number>() });
  for (const run of ["r", "other"]) {
    const k = restoreTabs(raw, new Set(["claude:1"]), live(run));
    assert.deepEqual([k?.tabs.length, k?.active], [1, null]);
  }
});

test("A tab half put back gets its other half beside it, under an id of its own", () => {
  const split = { type: "split", id: "s", dir: "row", ratio: 0.5, a: leaf("a", { kind: "session", key: "x" }), b: leaf("b", { kind: "session", key: "y" }) } as unknown as Tab["root"];
  const open: Tab[] = [{ id: "t1", focus: "a", root: leaf("a", { kind: "session", key: "x" }) }];
  const m = mergeTabs({ tabs: [{ id: "t1", focus: "a", root: split }], active: "t1", saved_ms: 1 }, { tabs: open, active: "t1" });
  assert.deepEqual([m.tabs.length, new Set(m.tabs.map((t) => t.id)).size, m.active], [2, 2, "t1"]);
});

test("The kept tabs' sessions, each once", () => {
  const tabs: Tab[] = [{ id: "t1", focus: "a", root: leaf("a", { kind: "session", key: "claude:1" }) }, { id: "t2", focus: "b", root: leaf("b", { kind: "chat", id: 4 }) }];
  assert.deepEqual(keptSessions(JSON.stringify(keepTabs(tabs, "t1", 5, "r"))), ["claude:1"]);
  assert.deepEqual([keptSessions(null), keptSessions("{"), keptSessions("null")], [[], [], []]);
});

test("Chats that carry on after a restart are said in one plain line", () => {
  assert.equal(carriedText(1), "The restart stopped a working chat. It is carrying on.");
  assert.equal(carriedText(3), "The restart stopped 3 working chats. They are carrying on.");
});
