import assert from "node:assert/strict";
import { test } from "node:test";
import { clampFloat, clampRail, clampSaved, defaultFloat, designLeaf, homeFloat, nextPage } from "./modeRules.ts";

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

test("the floating chat's default spot keeps clear of the selection when it can", () => {
  const card = { w: 320, h: 160 }, canvas = { w: 900, h: 600 };
  const centre = defaultFloat(card, canvas);
  assert.deepEqual(defaultFloat(card, canvas, undefined, null), centre);
  // A selection far above: bottom centre still.
  assert.deepEqual(defaultFloat(card, canvas, undefined, { x: 300, y: 40, w: 200, h: 100 }), centre);
  // A selection right where the card would sit: it moves to the bottom left.
  const moved = defaultFloat(card, canvas, undefined, { x: 350, y: 380, w: 200, h: 120 });
  assert.ok(moved.x < centre.x && moved.y === centre.y);
  // Covering the whole canvas: nothing is clear, so bottom centre.
  assert.deepEqual(defaultFloat(card, canvas, undefined, { x: 0, y: 0, w: 900, h: 600 }), centre);
  // A tall phone frame in the middle that every spot touches: the spot that covers least of it (a bottom corner).
  const tall = defaultFloat(card, canvas, undefined, { x: 300, y: 20, w: 300, h: 560 });
  assert.equal(tall.y, centre.y);
  assert.ok(tall.x !== centre.x);
});

test("the floating chat stays where it sits while that spot is clear of the selection", () => {
  const card = { w: 320, h: 160 }, canvas = { w: 900, h: 600 };
  const left = defaultFloat(card, canvas, undefined, { x: 350, y: 380, w: 200, h: 120 });
  // A selection elsewhere, or none: it stays at the bottom left instead of hopping back to the middle.
  assert.deepEqual(defaultFloat(card, canvas, undefined, { x: 600, y: 40, w: 100, h: 100 }, left), left);
  assert.deepEqual(defaultFloat(card, canvas, undefined, null, left), left);
  // A selection right where it sits: it moves.
  assert.notDeepEqual(defaultFloat(card, canvas, undefined, { x: 0, y: 380, w: 300, h: 200 }, left), left);
});

test("the collapsed pill's home is bottom centre, 16 px above the canvas bottom", () => {
  const pill = { w: 100, h: 36 };
  assert.deepEqual(homeFloat(pill, { w: 1000, h: 700 }), { x: 450, y: 648 });
  // A canvas smaller than the pill still keeps it on screen.
  const tiny = homeFloat(pill, { w: 80, h: 30 });
  assert.ok(tiny.x >= 0 && tiny.y >= 0);
});

test("a position saved in a larger window is pulled back inside a smaller one", () => {
  const p = clampSaved({ x: 2400, y: 1500 }, { w: 1200, h: 800 });
  assert.ok(p.x + 48 <= 1200 && p.y + 36 <= 800);
  assert.deepEqual(clampSaved({ x: 300, y: 200 }, { w: 1200, h: 800 }), { x: 300, y: 200 });
});
