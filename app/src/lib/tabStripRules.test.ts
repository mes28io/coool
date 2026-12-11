import test from "node:test";
import assert from "node:assert/strict";
import { COMPACT, COMPACT_MIN, FULL_MIN, GAP, MORE_W, TAB_MAX, layoutOf, mergeReorder, planTabs } from "./tabStripRules.ts";

const total = (p: ReturnType<typeof planTabs>) => p.slots.reduce((n, s) => n + s.width, 0) + GAP * (p.slots.length - 1) + (p.folded.length ? MORE_W : 0);

test("room for all: tabs share the width equally, up to the maximum", () => {
  const few = planTabs(900, 3, 0);
  assert.deepEqual(few.slots.map((s) => [s.mode, s.width]), [["full", TAB_MAX], ["full", TAB_MAX], ["full", TAB_MAX]]);
  const eight = planTabs(820, 8, 2);
  assert.ok(eight.slots.every((s) => s.mode === "full" && s.width >= FULL_MIN && s.width < TAB_MAX));
  assert.equal(new Set(eight.slots.map((s) => s.width)).size, 1);
  assert.deepEqual(eight.folded, []);
});

test("too narrow for readable titles: the others go compact, the active tab keeps its title and takes the rest", () => {
  const p = planTabs(600, 12, 4);
  assert.equal(p.folded.length, 0);
  assert.deepEqual(p.slots.filter((s) => s.mode === "full").map((s) => s.index), [4]);
  const act = p.slots.find((s) => s.index === 4)!;
  assert.ok(act.width >= FULL_MIN && act.width <= TAB_MAX);
  assert.ok(p.slots.filter((s) => s.index !== 4).every((s) => s.mode === "compact" && s.width <= COMPACT && s.width >= COMPACT_MIN));
  assert.ok(total(p) <= 600 + 0.001);
});

test("no active tab (Home): all compact", () => {
  const p = planTabs(420, 14, -1);
  assert.ok(p.slots.every((s) => s.mode === "compact"));
  assert.ok(total(p) <= 420 + 0.001);
});

test("far too many: the oldest idle tabs fold behind +N, never the active or working ones, and it always fits", () => {
  const n = 40;
  const pinned = Array.from({ length: n }, (_, i) => i === 1 || i === 30);
  const p = planTabs(600, n, 20, pinned);
  assert.ok(p.folded.length > 0);
  assert.ok(!p.folded.includes(20) && !p.folded.includes(1) && !p.folded.includes(30));
  assert.equal(p.slots.length + p.folded.length, n);
  // Oldest first: everything folded is to the left of the first kept idle tab.
  const keptIdle = p.slots.filter((s) => s.index !== 20 && !pinned[s.index]).map((s) => s.index);
  assert.ok(Math.max(...p.folded) < Math.min(...keptIdle));
  assert.ok(total(p) <= 600 + 0.001);
  assert.ok(p.slots.find((s) => s.index === 20)!.mode === "full");
});

test("pinned tabs fold only when nothing else is left; the plan always fits", () => {
  const p = planTabs(300, 30, 29, Array(30).fill(true));
  assert.ok(total(p) <= 300 + 0.001);
  assert.ok(p.slots.some((s) => s.index === 29 && s.mode === "full"));
  assert.equal(p.slots.length + p.folded.length, 30);
});

test("degenerate sizes", () => {
  assert.deepEqual(planTabs(500, 0, -1), { slots: [], folded: [] });
  const one = planTabs(500, 1, 0);
  assert.equal(one.slots[0].width, TAB_MAX);
  const tiny = planTabs(60, 5, 2);
  assert.ok(tiny.slots.some((s) => s.index === 2));
});

test("reordering the shown tabs keeps the folded ones in place", () => {
  assert.deepEqual(mergeReorder(["a", "b", "c", "d", "e"], ["b", "d", "e"], ["e", "b", "d"]), ["a", "e", "c", "b", "d"]);
  assert.deepEqual(mergeReorder(["a", "b"], ["a", "b"], ["b", "a"]), ["b", "a"]);
});

test("layoutOf: the split menu's checked row", () => {
  assert.equal(layoutOf(null), "single");
  assert.equal(layoutOf({ type: "leaf" }), "single");
  assert.equal(layoutOf({ type: "split", dir: "row" }), "row");
  assert.equal(layoutOf({ type: "split", dir: "col" }), "col");
});
