// Settle / snooze / archive rules (lib/triageRules.ts). Run: node --test app/src/lib/triageRules.test.ts

import assert from "node:assert/strict";
import { test } from "node:test";
import {
  autoSettles,
  DAY,
  follow,
  HOUR,
  MINUTE,
  placeOf,
  popUndo,
  pruneMarks,
  pushUndo,
  reconcile,
  setMark,
  settledCount,
  snoozeChoices,
  snoozeUntil,
  triageItems,
  untilShort,
  untilWords,
  wakes,
  type Facts,
  type Mark,
  type Marks,
} from "./triageRules.ts";

const snap = { t: "Fix it", p: "/p", c: "/p", v: "claude" };
const T0 = new Date(2026, 11, 10, 10, 0, 0).getTime(); // a Thursday, 10am local
const facts = (o: Partial<Facts> = {}): Facts => ({ needs: false, busy: false, act: T0 - HOUR, prompt: "go", failedAt: null, ...o });
const settled = (o: Partial<Mark> = {}): Mark => ({ k: "settled", at: T0, act: T0 - HOUR, prompt: "go", snap, ...o });
const snoozed = (until: number | null, o: Partial<Mark> = {}): Mark => ({ k: "snoozed", at: T0, act: T0 - HOUR, prompt: "go", until, snap, ...o });

test("a settled chat stays settled on its own activity", () => {
  assert.equal(placeOf(settled(), facts(), T0 + DAY, 0), "settled");
  // A reply landing (activity) with the same prompt: still settled.
  assert.equal(placeOf(settled(), facts({ act: T0 + 5 * MINUTE }), T0 + DAY, 0), "settled");
});

test("a settled chat comes back when it needs the person, fails, or gets a new prompt", () => {
  assert.ok(wakes(settled(), facts({ needs: true }), T0 + 1));
  assert.ok(wakes(settled(), facts({ failedAt: T0 + 10 }), T0 + 20));
  assert.ok(!wakes(settled(), facts({ failedAt: T0 - 10 }), T0 + 20), "an old failure does not wake it");
  assert.ok(wakes(settled(), facts({ prompt: "and now this" }), T0 + 1));
  assert.equal(placeOf(settled(), facts({ needs: true }), T0 + 1, 7), "recent");
});

test("a History row (no prompt known) wakes on activity past the mark", () => {
  const m = settled({ prompt: undefined });
  assert.ok(!wakes(m, facts({ prompt: undefined, act: T0 - HOUR + 5 * MINUTE }), T0), "History's time a little past the store's");
  assert.ok(wakes(m, facts({ prompt: undefined, act: T0 + 2 * MINUTE }), T0 + 3 * MINUTE));
});

test("archive holds like settle and wakes the same way", () => {
  const m = settled({ k: "archived" });
  assert.equal(placeOf(m, facts(), T0 + DAY, 7), "archived");
  assert.equal(placeOf(m, facts({ needs: true }), T0 + DAY, 7), "recent");
});

test("a snooze ends at its time, or early when it needs the person", () => {
  const m = snoozed(T0 + HOUR);
  assert.equal(placeOf(m, facts(), T0 + 30 * MINUTE, 7), "snoozed");
  assert.equal(placeOf(m, facts(), T0 + HOUR, 7), "recent");
  assert.equal(placeOf(m, facts({ needs: true }), T0 + MINUTE, 7), "recent");
  // A finished turn does not end a timed snooze.
  assert.equal(placeOf(m, facts({ act: T0 + 10 * MINUTE }), T0 + 20 * MINUTE, 7), "snoozed");
});

test("until it needs me: a finished turn ends it", () => {
  const idle = snoozed(null);
  assert.ok(!wakes(idle, facts(), T0 + DAY * 30));
  assert.ok(wakes(idle, facts({ act: T0 + MINUTE }), T0 + 2 * MINUTE), "activity after it, and idle: a turn ended");
  const working = snoozed(null, { busy: true });
  assert.ok(!wakes(working, facts({ busy: true, act: T0 + MINUTE }), T0 + 2 * MINUTE));
  assert.ok(wakes(working, facts({ busy: false, act: T0 - HOUR }), T0 + 3 * MINUTE), "the turn it was running ended");
});

test("follow keeps the mark current while it holds", () => {
  const m = snoozed(null);
  const f = follow(m, facts({ busy: true, act: T0 + MINUTE }));
  assert.equal(f.act, T0 + MINUTE);
  assert.equal(f.busy, true);
  assert.equal(follow(f, facts({ busy: true, act: T0 + MINUTE })), f, "same object when nothing changed");
  const h = follow(settled({ prompt: undefined }), facts({ prompt: "p" }));
  assert.equal(h.prompt, "p", "a prompt learnt later becomes the reference");
});

test("auto-settle: ended or idle, quiet for N days; never working or needs-you; off at 0", () => {
  const old = facts({ act: T0 - 8 * DAY });
  assert.equal(placeOf(undefined, old, T0, 7), "auto");
  assert.equal(placeOf(undefined, old, T0, 14), "recent");
  assert.equal(placeOf(undefined, old, T0, 0), "recent");
  assert.ok(!autoSettles(facts({ act: T0 - 30 * DAY, busy: true }), T0 - 30 * DAY, T0, 3));
  assert.ok(!autoSettles(facts({ act: T0 - 30 * DAY, needs: true }), T0 - 30 * DAY, T0, 3));
  assert.equal(placeOf(undefined, facts({ act: T0 - 3 * DAY }), T0, 3), "auto");
});

test("a chat moved back (or a snooze that ended) is not auto-settled again at once", () => {
  const back: Mark = { k: "back", at: T0, act: T0 - 30 * DAY, snap };
  assert.equal(placeOf(back, facts({ act: T0 - 30 * DAY }), T0 + DAY, 7), "recent");
  assert.equal(placeOf(back, facts({ act: T0 - 30 * DAY }), T0 + 8 * DAY, 7), "auto");
});

test("reconcile turns woken marks into back marks and follows the rest", () => {
  const marks: Marks = { a: snoozed(T0 + HOUR), b: settled(), c: snoozed(T0 + HOUR), d: snoozed(T0 + 5 * HOUR) };
  const f = new Map<string, Facts>([
    ["a", facts()],
    ["b", facts({ act: T0 + MINUTE })],
  ]);
  const out = reconcile(marks, f, T0 + 2 * HOUR);
  assert.equal(out.a.k, "back");
  assert.equal(out.a.at, T0 + 2 * HOUR);
  assert.equal(out.b.k, "settled");
  assert.equal(out.b.act, T0 + MINUTE);
  assert.equal(out.c.k, "back", "a snooze whose time came ends even when nothing is known about the chat");
  assert.equal(out.d.k, "snoozed");
  assert.equal(reconcile(out, new Map(), T0 + 2 * HOUR), out, "unchanged: same object");
});

test("prune: gone chats (History read past them), stale back marks, the cap", () => {
  const marks: Marks = {
    here: settled({ act: T0 - DAY }),
    gone: settled({ act: T0 - DAY }),
    older: settled({ act: T0 - 40 * DAY }),
    back: { k: "back", at: T0 - 31 * DAY, act: T0 - 40 * DAY, snap },
  };
  const present = (k: string) => k === "here";
  // History not ready: nothing is judged gone.
  assert.deepEqual(Object.keys(pruneMarks(marks, T0, present, null)).sort(), ["gone", "here", "older"]);
  // Read back 10 days: "gone" is nowhere; "older" is past what was read, so kept.
  assert.deepEqual(Object.keys(pruneMarks(marks, T0, present, T0 - 10 * DAY)).sort(), ["here", "older"]);
  // All of History read.
  assert.deepEqual(Object.keys(pruneMarks(marks, T0, present, 0)).sort(), ["here"]);
  const many: Marks = {};
  for (let i = 0; i < 10; i++) many[`k${i}`] = settled({ at: T0 + i });
  const capped = pruneMarks(many, T0, () => true, null, 4);
  assert.deepEqual(Object.keys(capped).sort(), ["k6", "k7", "k8", "k9"]);
  const same = { here: settled() };
  assert.equal(pruneMarks(same, T0, () => true, 0), same);
});

test("snooze times", () => {
  assert.equal(snoozeUntil("hour", T0), T0 + HOUR);
  assert.equal(snoozeUntil("evening", T0), new Date(2026, 11, 10, 18).getTime());
  assert.equal(snoozeUntil("evening", new Date(2026, 11, 10, 19).getTime()), new Date(2026, 11, 11, 18).getTime());
  assert.equal(snoozeUntil("morning", T0), new Date(2026, 11, 11, 8).getTime());
  assert.equal(snoozeUntil("week", T0), new Date(2026, 11, 14, 8).getTime(), "next Monday");
  assert.equal(snoozeUntil("week", new Date(2026, 11, 14, 9).getTime()), new Date(2026, 11, 21, 8).getTime(), "on a Monday: the one after");
  assert.equal(snoozeUntil("needs", T0), null);
  assert.ok(snoozeChoices(T0).some((c) => c.c === "evening"));
  assert.ok(!snoozeChoices(new Date(2026, 11, 10, 17, 30).getTime()).some((c) => c.c === "evening"));
});

test("wake times in short and in words", () => {
  assert.equal(untilShort(new Date(2026, 11, 10, 18).getTime(), T0), "6pm");
  assert.equal(untilShort(new Date(2026, 11, 10, 11, 30).getTime(), T0), "11:30am");
  assert.equal(untilShort(new Date(2026, 11, 11, 8).getTime(), T0), "tmrw");
  assert.equal(untilShort(new Date(2026, 11, 14, 8).getTime(), T0), "Mon");
  assert.equal(untilShort(new Date(2026, 11, 28, 8).getTime(), T0), "Dec 28");
  assert.equal(untilShort(null, T0), "on need");
  assert.equal(untilWords(new Date(2026, 11, 11, 8).getTime(), T0), "until tomorrow 8am");
  assert.equal(untilWords(null, T0), "until it needs you");
});

test("undo: last first, and never an entry whose mark changed since", () => {
  const m1 = settled();
  const m2 = snoozed(T0 + HOUR);
  let marks: Marks = {};
  let stack = pushUndo([], { key: "a", prev: null, next: m1 });
  marks = setMark(marks, "a", m1);
  stack = pushUndo(stack, { key: "b", prev: null, next: m2 });
  marks = setMark(marks, "b", m2);
  let r = popUndo(stack, marks);
  assert.equal(r.entry?.key, "b");
  marks = setMark(marks, "b", r.entry!.prev);
  assert.ok(!("b" in marks));
  // "a" woke meanwhile: its entry is skipped.
  marks = setMark(marks, "a", { k: "back", at: T0, act: T0, snap });
  r = popUndo(r.rest, marks);
  assert.equal(r.entry, null);
  assert.equal(r.rest.length, 0);
  let big: ReturnType<typeof pushUndo> = [];
  for (let i = 0; i < 30; i++) big = pushUndo(big, { key: `k${i}`, prev: null, next: null });
  assert.equal(big.length, 20);
  assert.equal(big[19].key, "k29");
});

test("the Settled line counts History's older sessions not loaded yet", () => {
  assert.equal(settledCount(3, null, 0), 3);
  assert.equal(settledCount(3, 50, 10), 43);
  assert.equal(settledCount(3, 5, 10), 3);
});

test("menu items follow the place; none for a chat that needs you", () => {
  const nop = () => {};
  const labels = (place: Parameters<typeof triageItems>[0]["place"], needs = false) =>
    triageItems({ place, needs, now: T0, a: { settle: nop, archive: nop, back: nop, snooze: nop } }).map((i) => (typeof i === "string" ? i : i.label));
  assert.deepEqual(labels("recent"), ["Settle", "Snooze", "Archive"]);
  assert.deepEqual(labels("auto"), ["Move back to Recent", "Snooze", "Archive"]);
  assert.deepEqual(labels("snoozed"), ["Wake now", "Snooze again", "Settle", "Archive"]);
  assert.deepEqual(labels("archived"), ["Unarchive", "Settle"]);
  assert.deepEqual(labels("recent", true), []);
  const got: string[] = [];
  const items = triageItems({ place: "recent", needs: false, now: T0, a: { settle: nop, archive: nop, back: nop, snooze: (c) => void got.push(c) } });
  const sub = items[1];
  assert.ok(typeof sub !== "string" && "items" in sub);
  for (const i of sub.items) if (typeof i !== "string" && "action" in i) i.action();
  assert.deepEqual(got, ["hour", "evening", "morning", "week", "needs"]);
});
