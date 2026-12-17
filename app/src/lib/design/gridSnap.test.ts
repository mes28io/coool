import { test } from "node:test";
import assert from "node:assert/strict";
import { gridLines, nudgeStep, snapToGrid } from "./gridSnap.ts";

test("stretched columns and rows fill the available span", () => {
  assert.deepEqual(gridLines({ type: "columns", count: 2, margin: 10, gutter: 4 }, 100, 60), [
    { x: 10, y: 0, w: 38, h: 60 }, { x: 52, y: 0, w: 38, h: 60 },
  ]);
  assert.deepEqual(gridLines({ type: "rows", count: 2, margin: 5, gutter: 2 }, 100, 60), [
    { x: 0, y: 5, w: 100, h: 24 }, { x: 0, y: 31, w: 100, h: 24 },
  ]);
});

test("fixed bands align to start, center and end", () => {
  for (const [align, x] of [["start", 5], ["center", 27], ["end", 49]] as const) {
    assert.deepEqual(gridLines({ type: "columns", count: 2, size: 20, gutter: 6, margin: 5, align }, 100, 60), [
      { x, y: 0, w: 20, h: 60 }, { x: x + 26, y: 0, w: 20, h: 60 },
    ]);
  }
});

test("square cells clip at the frame edge and degenerate grids give no rectangles", () => {
  assert.deepEqual(gridLines({ type: "grid", size: 10 }, 15, 15), [
    { x: 0, y: 0, w: 10, h: 10 }, { x: 10, y: 0, w: 5, h: 10 },
    { x: 0, y: 10, w: 10, h: 5 }, { x: 10, y: 10, w: 5, h: 5 },
  ]);
  assert.deepEqual(gridLines({ type: "grid", size: 0 }, 15, 15), []);
  assert.deepEqual(gridLines({ type: "rows", margin: 8 }, 15, 15), []);
});

test("grid snapping picks the nearest edge within tolerance", () => {
  assert.deepEqual(snapToGrid(11, [14, 10], 3), { value: 10, edge: 10 });
  assert.deepEqual(snapToGrid(0, [0], 0), { value: 0, edge: 0 });
  assert.deepEqual(snapToGrid(11, [14, 10], 0.5), { value: 11, edge: null });
});

test("shift chooses the default or configured big nudge", () => {
  assert.equal(nudgeStep(false, 20), 1);
  assert.equal(nudgeStep(true), 10);
  assert.equal(nudgeStep(true, 20), 20);
});

test("hand-edited grids stay bounded", () => {
  assert.equal(gridLines({ type: "columns", count: 4e9, margin: 0, gutter: 0 }, 1000, 100).length, 1000, "count is clamped");
  assert.equal(gridLines({ type: "columns", count: -5 }, 100, 100).length, 1, "count is at least 1");
  assert.deepEqual(gridLines({ type: "grid", size: 0 }, 100, 100), []);
  assert.deepEqual(gridLines({ type: "grid", size: -3 }, 100, 100), []);
  assert.deepEqual(gridLines({ type: "grid", size: 1e-9 }, 1000, 1000), [], "a tiny size on a frame is not drawn");
});
