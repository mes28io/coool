import { test } from "node:test";
import assert from "node:assert/strict";
import { align, distribute, handleAt, hitsAt, inside, marquee, nudge, renderScale, resizeBox, snapMove, snapResize, touches, union } from "./geometry.ts";
import type { Box, Guide, Handle } from "./geometry.ts";
import type { Item } from "./doc.ts";

const box = (x = 0, y = 0, w = 10, h = 10): Box => ({ x, y, w, h });

function item(id: string, type: Item["n"]["type"], bounds = box()): Item {
  return { id, ...bounds, n: { type, parent: "page", ...bounds }, clip: null, hidden: false, depth: 0 };
}

test("box union and inclusive boundaries", () => {
  assert.equal(union([]), null);
  assert.deepEqual(union([box(), box(-4, 5, 2, 11)]), box(-4, 0, 14, 16));
  assert.ok(touches(box(), box(10, 4)));
  assert.ok(!touches(box(), box(11, 4)));
  assert.ok(inside(box(), 10, 10));
  assert.ok(!inside(box(), -1, 4));
});

test("hits honor paint order, visibility, clips and shape", () => {
  const frame = item("frame", "frame");
  const ellipse = item("ellipse", "ellipse");
  const clipped = { ...item("clipped", "rect"), clip: box(0, 0, 4, 10) };
  const hidden = { ...item("hidden", "rect"), hidden: true };
  const items = [frame, ellipse, clipped, hidden];
  assert.deepEqual(hitsAt(items, 5, 5), ["ellipse", "frame"]);
  assert.deepEqual(hitsAt(items, 0, 0), ["clipped", "frame"]);
  assert.deepEqual(marquee(items, box(10, 10)), ["frame", "ellipse", "clipped"]);
});

test("line hits use segment distance and honor flip", () => {
  const line = item("line", "line", box(10, 20, 10, 10));
  assert.deepEqual(hitsAt([line], 15, 25, 0), ["line"]);
  assert.deepEqual(hitsAt([line], 8, 20), ["line"]);
  assert.deepEqual(hitsAt([line], 6, 16), []);
  line.n.flip = true;
  assert.deepEqual(hitsAt([line], 10, 30, 0), ["line"]);
  assert.deepEqual(hitsAt([line], 10, 20), []);
});

test("move snapping picks the nearest target on each axis and dedupes guides", () => {
  const far = box(14, 50, 20, 10);
  const near = box(11, 50, 20, 10);
  const y = box(80, 12, 20, 10);
  const result = snapMove(box(), [far, near, near, y], 4);
  assert.deepEqual(result, {
    dx: 1, dy: 2,
    guides: [
      { kind: "line", axis: "x", at: 11, from: 2, to: 60 },
      { kind: "line", axis: "y", at: 12, from: 1, to: 100 },
    ],
  });
});

test("move snapping matches neighboring gaps horizontally and vertically", () => {
  const others = [box(0), box(20)];
  const expected: Guide[] = [
    { kind: "gap", axis: "x", a: 10, b: 20, at: 5, value: 10 },
    { kind: "gap", axis: "x", a: 30, b: 40, at: 5, value: 10 },
  ];
  const horizontal = snapMove(box(42), others, 2);
  assert.equal(horizontal.dx, -2);
  assert.deepEqual(horizontal.guides.filter((guide) => guide.kind === "gap"), expected);
  assert.equal(snapMove(box(42), others, 1).dx, 0);
  assert.equal(snapMove(box(42, 40), others, 2).dx, 0);
  const approximate = snapMove(box(40.25), others, 0);
  assert.equal(approximate.dx, 0);
  assert.ok(approximate.guides.some((guide) => guide.kind === "gap" && guide.value === 10.25));

  const vertical = snapMove(box(0, -18), [box(), box(0, 20)], 2);
  assert.equal(vertical.dy, -2);
  assert.deepEqual(vertical.guides.filter((guide) => guide.kind === "gap"), [
    { kind: "gap", axis: "y", a: 10, b: 20, at: 5, value: 10 },
    { kind: "gap", axis: "y", a: -10, b: 0, at: 5, value: 10 },
  ]);
});

test("resize snapping moves only active edges and can target a center", () => {
  assert.deepEqual(snapResize(box(), { r: true }, [box(8, 10, 6, 10)], 2), {
    box: box(0, 0, 11, 10),
    guides: [{ kind: "line", axis: "x", at: 11, from: 0, to: 20 }],
  });
  assert.deepEqual(snapResize(box(), { l: true, t: true }, [box(1, 2, 40, 50)], 2).box, box(1, 2, 9, 8));
});

test("resize handles flip around their anchors and obey minimum size", () => {
  assert.deepEqual(resizeBox(box(), "nw", 13, 14, {}), box(10, 10, 3, 4));
  assert.deepEqual(resizeBox(box(), "e", -12, 100, {}), box(-2, 0, 2, 10));
  assert.deepEqual(resizeBox(box(), "w", 9, 0, { min: 3 }), box(7, 0, 3, 10));
});

test("resize with ratio and center modifiers", () => {
  const start = box(0, 0, 20, 10);
  assert.deepEqual(resizeBox(start, "se", 4, 5, { ratio: true }), box(0, 0, 30, 15));
  assert.deepEqual(resizeBox(start, "e", 10, 0, { ratio: true }), box(0, -2.5, 30, 15));
  assert.deepEqual(resizeBox(start, "nw", -4, -2, { center: true }), box(-4, -2, 28, 14));
  assert.deepEqual(resizeBox(start, "e", 10, 0, { ratio: true, center: true }), box(-10, -5, 40, 20));
  assert.deepEqual(resizeBox(start, "e", -20, 0, { ratio: true, min: 3 }), box(0, 3.5, 6, 3));
});

test("align uses the selection union or a single box's parent", () => {
  const a = { id: "a", box: box() };
  const b = { id: "b", box: box(20, 30, 20, 20) };
  assert.deepEqual(align([a, b], "right"), [{ id: "a", dx: 30, dy: 0 }]);
  assert.deepEqual(align([a, b], "top"), [{ id: "b", dx: 0, dy: -30 }]);
  assert.deepEqual(align([a], "vcenter", box(0, 0, 40, 30)), [{ id: "a", dx: 0, dy: 10 }]);
  assert.deepEqual(align([a], "left"), []);
});

test("distribution preserves endpoints and ignores input order", () => {
  const a = { id: "a", box: box() };
  const b = { id: "b", box: box(20, 20, 30, 30) };
  const c = { id: "c", box: box(100, 100) };
  const expected = [{ id: "b", dx: 20, dy: 0 }];
  assert.deepEqual(distribute([a, b, c], "h"), expected);
  assert.deepEqual(distribute([c, a, b], "h"), expected);
  assert.deepEqual(distribute([b, c, a], "v"), [{ id: "b", dx: 0, dy: 20 }]);
  assert.deepEqual(distribute([a, b], "h"), []);
});

test("handle squares include their edges and corners take priority", () => {
  const handles: [Handle, number, number][] = [
    ["nw", 0, 0], ["n", 5, 0], ["ne", 10, 0], ["e", 10, 5],
    ["se", 10, 10], ["s", 5, 10], ["sw", 0, 10], ["w", 0, 5],
  ];
  for (const [handle, x, y] of handles) assert.equal(handleAt(box(), x, y, 2), handle);
  assert.equal(handleAt(box(), 2, 0, 6), "nw");
  assert.equal(handleAt(box(), -1, -1, 2), "nw");
  assert.equal(handleAt(box(), 5, 5, 2), null);
});

test("arrow nudges use one or ten pixels", () => {
  assert.deepEqual(nudge("ArrowLeft", false), { dx: -1, dy: 0 });
  assert.deepEqual(nudge("ArrowRight", true), { dx: 10, dy: 0 });
  assert.deepEqual(nudge("ArrowUp", true), { dx: 0, dy: -10 });
  assert.deepEqual(nudge("ArrowDown", false), { dx: 0, dy: 1 });
});

test("render scale: max wins over the scale and the floor, and the pixel total is capped", () => {
  assert.equal(renderScale(100, 50, 2, 4096), 2);
  assert.equal(renderScale(100, 50, 0, 4096), 1, "a bad scale means 1");
  assert.equal(renderScale(100, 50, NaN, 4096), 1);
  const huge = renderScale(1e7, 1e7, 1, 4096);
  assert.ok(Math.ceil(1e7 * huge) <= 4096, "no floor overrides the max");
  assert.ok(huge < 0.01);
  const wide = renderScale(40000, 100, 1, 1e9);
  assert.ok(40000 * wide * 100 * wide <= 4096 * 4096 + 1);
  const sq = renderScale(8000, 8000, 1, 1e9);
  assert.ok(8000 * sq * 8000 * sq <= 4096 * 4096 + 1e-6);
});

test("the whole edge resizes, not only its middle, on a box big enough to still grab", () => {
  const big = { x: 0, y: 0, w: 200, h: 100 };
  assert.equal(handleAt(big, 40, 2, 14), "n");
  assert.equal(handleAt(big, 160, 98, 14), "s");
  assert.equal(handleAt(big, -3, 70, 14), "w");
  assert.equal(handleAt(big, 203, 30, 14), "e");
  assert.equal(handleAt(big, 100, 50, 14), null, "the middle moves the box");
  assert.equal(handleAt({ x: 0, y: 0, w: 40, h: 12 }, 12, 1, 8), null, "a small box keeps only its handles");
});

test("pixel snapping a resize rounds only the dragged edges", async () => {
  const { snapResizePixels } = await import("./geometry.ts");
  const start = { x: 10.4, y: 20.6, w: 30, h: 40 };
  // Right handle only: left and top stay put, and they started between pixels anyway.
  const r = snapResizePixels(start, { x: 10.4, y: 20.6, w: 55.3, h: 40 });
  assert.deepEqual([r.x, r.y, r.h], [10.4, 20.6, 40]);
  // Whole-number box: the dragged right edge lands on a whole unit, the others are untouched.
  const s2 = { x: 10, y: 20, w: 30, h: 40 };
  assert.deepEqual(snapResizePixels(s2, { x: 10, y: 20, w: 55.3, h: 40 }), { x: 10, y: 20, w: 55, h: 40 });
  assert.deepEqual(snapResizePixels(s2, { x: 4.6, y: 20, w: 35.4, h: 40 }), { x: 5, y: 20, w: 35, h: 40 });
  // Never collapses.
  assert.deepEqual(snapResizePixels(s2, { x: 10, y: 20, w: 0.4, h: 40 }), { x: 10, y: 20, w: 0.4, h: 40 });
});
