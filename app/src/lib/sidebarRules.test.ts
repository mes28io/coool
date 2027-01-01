// Unit tests for lib/sidebarRules.ts: `node --test app/src/lib/sidebarRules.test.ts` (Node 22.6+ strips the types).

import { test } from "node:test";
import assert from "node:assert/strict";
import { appendRows, badgeHue, badgeInitials, hiddenFromRecent, historyNeeded, isScratchPath, mergeRecent, recentCut, reuseRows, shortAge, shortPath, stampOrder, groupFor, turnBegan, workingFor, workingOrder, type Stamp } from "./sidebarRules.ts";

const NOW = 1_800_000_000_000;
const MIN = 60_000;
const DAY = 86_400_000;
const row = (key: string, last_ms: number, extra: Partial<{ title: string; missing: boolean; cwd: string }> = {}) => ({ key, last_ms, title: key, missing: false, cwd: "/w", ...extra });

test("stampOrder: a transcript write keeps the stamp; a new prompt or status moves the session up", () => {
  let m = stampOrder(new Map(), [{ key: "a", sig: "busy|p1", at: NOW - 10 * MIN }]);
  assert.equal(m.get("a")!.at, NOW - 10 * MIN);
  // Same state, newer activity time (a transcript write): unchanged.
  m = stampOrder(m, [{ key: "a", sig: "busy|p1", at: NOW - MIN }]);
  assert.equal(m.get("a")!.at, NOW - 10 * MIN);
  // A status change takes the new time.
  m = stampOrder(m, [{ key: "a", sig: "idle|p1", at: NOW - MIN }]);
  assert.equal(m.get("a")!.at, NOW - MIN);
  // A new prompt too.
  m = stampOrder(m, [{ key: "a", sig: "idle|p2", at: NOW }]);
  assert.equal(m.get("a")!.at, NOW);
});

test("stampOrder: keys that left are dropped, the same object is kept when nothing changed", () => {
  const first = stampOrder(new Map(), [
    { key: "a", sig: "x", at: 1 },
    { key: "b", sig: "y", at: 2 },
  ]);
  const next = stampOrder(first, [{ key: "a", sig: "x", at: 5 }]);
  assert.equal(next.size, 1);
  assert.equal(next.get("a"), first.get("a") as Stamp);
});

test("mergeRecent: one list newest first; History rows the store knows are dropped (hidden ones too)", () => {
  const store = [
    { key: "claude:a", at: NOW - 5 * MIN, s: "A" },
    { key: "codex:b", at: NOW - 2 * DAY + MIN, s: "B" },
  ];
  const history = [row("claude:a", NOW - 5 * MIN), row("claude:h1", NOW - DAY), row("claude:hidden", NOW - 3 * DAY), row("codex:h2", NOW - 4 * DAY), row("claude:h1", NOW - DAY)];
  const known = new Set(["claude:a", "codex:b", "claude:hidden"]);
  const out = mergeRecent(store, history, known);
  assert.deepEqual(
    out.map((e) => `${e.from}:${e.key}`),
    ["store:claude:a", "history:claude:h1", "store:codex:b", "history:codex:h2"],
  );
  // Ties: by key, so the order never flips between renders.
  const tie = mergeRecent([{ key: "b", at: 1, s: 0 }, { key: "a", at: 1, s: 0 }], [], new Set());
  assert.deepEqual(tie.map((e) => e.key), ["a", "b"]);
});

test("recentCut: the wanted count, never cutting a store session off", () => {
  const e = (from: string) => ({ from });
  const list = [e("store"), e("history"), e("history"), e("store"), e("history"), e("history")];
  assert.equal(recentCut(list, 2), 4);
  assert.equal(recentCut(list, 5), 5);
  assert.equal(recentCut(list, 30), 6);
  assert.equal(recentCut([e("history"), e("history")], 1), 1);
  assert.equal(recentCut([], 30), 0);
});

test("historyNeeded: what History must fill in", () => {
  assert.equal(historyNeeded(12, 30), 18);
  assert.equal(historyNeeded(40, 30), 0);
});

test("reuseRows / appendRows: unchanged rows keep their object; pages never duplicate a key", () => {
  const a = row("k:a", 10);
  const b = row("k:b", 9);
  const next = reuseRows([a, b], [row("k:a", 10), row("k:b", 11), row("k:c", 5)]);
  assert.equal(next[0], a);
  assert.notEqual(next[1], b);
  assert.equal(next.length, 3);
  const more = appendRows([a, b], [row("k:b", 9), row("k:d", 1)]);
  assert.deepEqual(more.map((r) => r.key), ["k:a", "k:b", "k:d"]);
});

test("workingOrder: needs you first (newest first), then working (longest running first)", () => {
  const out = workingOrder([
    { key: "w1", needs: false, since: NOW - MIN },
    { key: "n1", needs: true, since: NOW - 10 * MIN },
    { key: "w2", needs: false, since: NOW - 10 * MIN },
    { key: "n2", needs: true, since: NOW - MIN },
  ]);
  assert.deepEqual(out.map((x) => x.key), ["n2", "n1", "w2", "w1"]);
});

test("badgeInitials: one or two letters from the name", () => {
  assert.equal(badgeInitials("conqr-android-wt"), "CA");
  assert.equal(badgeInitials("pocket_ledger"), "PL");
  assert.equal(badgeInitials("atlasApi"), "AA");
  assert.equal(badgeInitials("coool"), "C");
  assert.equal(badgeInitials("relay docs"), "RD");
  assert.equal(badgeInitials("2048-game"), "2G");
  assert.equal(badgeInitials("éclair"), "É");
  assert.equal(badgeInitials("---"), "-");
  assert.equal(badgeInitials(""), "?");
});

test("badgeHue: stable per path, spread, in range", () => {
  assert.equal(badgeHue("/Users/you/code/atlas"), badgeHue("/Users/you/code/atlas"));
  assert.notEqual(badgeHue("/Users/you/code/atlas"), badgeHue("/Users/you/code/relay"));
  const hues = new Set(["atlas-api", "notes-ios", "pixelforge", "relay", "relay-docs", "pocket-ledger", "coool", "harbor"].map((p) => Math.floor(badgeHue(`/u/${p}`) / 30)));
  assert.ok(hues.size >= 4, `only ${hues.size} hue bands`);
  for (const p of ["", "/", "/a/b/c"]) {
    const h = badgeHue(p);
    assert.ok(Number.isInteger(h) && h >= 0 && h < 360);
  }
});

test("shortAge: now, minutes, hours, days, weeks, years", () => {
  assert.equal(shortAge(NOW - 10_000, NOW), "now");
  assert.equal(shortAge(NOW + 5_000, NOW), "now");
  assert.equal(shortAge(NOW - 7 * MIN, NOW), "7m");
  assert.equal(shortAge(NOW - 2 * 3600_000 - 5 * MIN, NOW), "2h");
  assert.equal(shortAge(NOW - 3 * DAY, NOW), "3d");
  assert.equal(shortAge(NOW - 20 * DAY, NOW), "2w");
  assert.equal(shortAge(NOW - 800 * DAY, NOW), "2y");
});

test("workingFor: seconds, minutes, hours", () => {
  assert.equal(workingFor(18_400), "18s");
  assert.equal(workingFor(4 * MIN + 10_000), "4m");
  assert.equal(workingFor(65 * MIN), "1h 5m");
  assert.equal(workingFor(120 * MIN), "2h");
  assert.equal(workingFor(-5), "0s");
});

test("shortPath: the last two folders, home as ~", () => {
  assert.equal(shortPath("/Users/me/code/conqr-android-wt/build14", "/Users/me"), "conqr-android-wt/build14");
  assert.equal(shortPath("/Users/me/notes/", "/Users/me"), "~/notes");
  assert.equal(shortPath("/Users/me", "/Users/me"), "~");
  assert.equal(shortPath("/tmp", ""), "/tmp");
  assert.equal(shortPath("/Users/me/code/coool/.claude/worktrees/agent-7a1f", "/Users/me"), "worktrees/agent-7a1f");
});

test("isScratchPath: temporary locations only, whole path parts", () => {
  for (const p of ["/tmp/coool-real-cxrevert", "/private/tmp/x/y", "/tmp", "/var/folders/ab/c/T/x", "/private/var/folders/ab/c", "/tmp/"]) assert.ok(isScratchPath(p), p);
  for (const p of ["/Users/me/tmp", "/tmpfoo/x", "/Users/me/proj", "/var/log", "", "/"]) assert.ok(!isScratchPath(p), p);
  assert.ok(isScratchPath("/mnt/scratch/a", "/mnt/scratch/"));
  assert.ok(!isScratchPath("/mnt/scratchy", "/mnt/scratch"));
});

test("mergeRecent: History rows in temporary or gone folders are left out; store sessions never are", () => {
  const store = [{ key: "claude:open", at: NOW, s: "O" }];
  const hist = [
    row("claude:tmp", NOW - MIN, { cwd: "/private/tmp/coool-real-cxrevert" }),
    row("claude:gone", NOW - 2 * MIN, { missing: true }),
    row("claude:ok", NOW - 3 * MIN),
  ];
  assert.deepEqual(mergeRecent(store, hist, new Set()).map((e) => e.key), ["claude:open", "claude:ok"]);
  // The same session open in the store stays, wherever its folder is.
  assert.deepEqual(mergeRecent([{ key: "claude:tmp", at: NOW, s: "T" }], hist, new Set(["claude:tmp"])).map((e) => e.key), ["claude:tmp", "claude:gone", "claude:ok"].filter((k) => k !== "claude:gone"));
  assert.ok(hiddenFromRecent({ cwd: "/w", missing: true }) && !hiddenFromRecent({ cwd: "/w", missing: false }));
});

test("groupFor: working is the agent's own work, active is open or just answered, the rest is earlier", () => {
  const now = 100 * 3_600_000;
  const g = (c: Partial<Parameters<typeof groupFor>[0]>) => groupFor({ needs: false, status: "idle", jobsOnly: false, open: false, unseen: false, last: now - 5 * 3_600_000, ...c }, now);
  assert.equal(g({ needs: true, status: "busy" }), "needs");
  assert.equal(g({ status: "busy" }), "working");
  assert.equal(g({ status: "starting", open: true }), "working");
  // A dev server left running: the agent has answered.
  assert.equal(g({ status: "busy", jobsOnly: true, open: true }), "active");
  assert.equal(g({ status: "busy", jobsOnly: true }), "rest");
  // Open in a tab: however long ago, and after a restart ended it.
  assert.equal(g({ open: true }), "active");
  assert.equal(g({ open: true, status: "ended" }), "active");
  // Not open: recent or unread.
  assert.equal(g({ last: now - 60_000 }), "active");
  assert.equal(g({ unseen: true }), "active");
  assert.equal(g({}), "rest");
  assert.equal(g({ status: "ended", unseen: true, last: now }), "rest");
});

test("turnBegan: a coool chat's own turn; never an old turn's start while only background work runs", () => {
  assert.equal(turnBegan({ turnStart: 5 }, false, 1), 5);
  assert.equal(turnBegan({ turnStart: null }, true, 1), null);
  assert.equal(turnBegan({ turnStart: null }, false, 1), null);
  assert.equal(turnBegan(undefined, true, 1), null);
  assert.equal(turnBegan(null, false, 7), 7);
  assert.equal(turnBegan(null, false, undefined), null);
});
