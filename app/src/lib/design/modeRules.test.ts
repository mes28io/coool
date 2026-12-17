import assert from "node:assert/strict";
import { test } from "node:test";
import { clampFloat, clampRail, defaultFloat, designLeaf, nextPage } from "./modeRules.ts";

test("Design mode works on the focused pane's chat", () => {
  const ls = [{ id: "a", chat: 4 }, { id: "b", chat: 9 }];
  assert.deepEqual(designLeaf(ls, "b"), { leaf: "b", chat: 9 });
});

test("a focused pane without a chat falls back to the first pane that has one", () => {
  assert.deepEqual(designLeaf([{ id: "a", chat: null }, { id: "b", chat: 2 }], "a"), { leaf: "b", chat: 2 });
  assert.equal(designLeaf([{ id: "a", chat: null }], "a"), null);
  assert.equal(designLeaf([], "x"), null);
});

test("the floating chat stays inside the canvas", () => {
  const card = { w: 320, h: 120 };
  const canvas = { w: 1000, h: 700 };
  assert.deepEqual(clampFloat({ x: -50, y: -9 }, card, canvas), { x: 12, y: 12 });
  assert.deepEqual(clampFloat({ x: 900, y: 900 }, card, canvas), { x: 668, y: 568 });
  assert.deepEqual(clampFloat({ x: 300, y: 200 }, card, canvas), { x: 300, y: 200 });
});

test("a canvas smaller than the card pins it to the margin", () => {
  assert.deepEqual(clampFloat({ x: 50, y: 50 }, { w: 320, h: 120 }, { w: 200, h: 90 }), { x: 12, y: 12 });
});

test("the default place is bottom centre", () => {
  const p = defaultFloat({ w: 320, h: 100 }, { w: 1000, h: 700 });
  assert.equal(p.x, 340);
  assert.ok(p.y > 550 && p.y <= 588);
});

test("the rail's width is held to 200..360", () => {
  assert.equal(clampRail(100), 200);
  assert.equal(clampRail(999), 360);
  assert.equal(clampRail(251.4), 251);
  assert.equal(clampRail(NaN), 240);
});

test("a new page takes the next free id", () => {
  assert.deepEqual(nextPage([{ id: "page-1", name: "Page 1" }]), { id: "page-2", name: "Page 2" });
  assert.deepEqual(nextPage([{ id: "page-1", name: "A" }, { id: "page-3", name: "B" }]), { id: "page-4", name: "Page 4" });
});
