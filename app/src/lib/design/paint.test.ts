import { test } from "node:test";
import assert from "node:assert/strict";
import { blendOp, gradientGeom, imageRect, sortedStops, tileMatrix } from "./paint.ts";

const box = { x: 100, y: 50, w: 200, h: 100 };

test("linear gradient handles map to the box", () => {
  const g = gradientGeom({ type: "linear", from: [0, 0], to: [1, 1] }, box);
  assert.deepEqual([g.x0, g.y0, g.x1, g.y1], [100, 50, 300, 150]);
  const d = gradientGeom({ type: "linear" }, box);
  assert.deepEqual([d.x0, d.y0, d.x1, d.y1], [200, 50, 200, 150]);
});

test("radial: the centre and the distance to the edge handle", () => {
  const g = gradientGeom({ type: "radial", from: [0.5, 0.5], to: [1, 0.5] }, box);
  assert.deepEqual([g.x0, g.y0], [200, 100]);
  assert.equal(g.r, 100);
  assert.equal(gradientGeom({ type: "radial" }, box).r, 100);
});

test("angular: the angle of the edge handle from the centre", () => {
  assert.equal(gradientGeom({ type: "angular", from: [0.5, 0.5], to: [1, 0.5] }, box).angle, 0);
  const down = gradientGeom({ type: "angular", from: [0.5, 0.5], to: [0.5, 1] }, box);
  assert.ok(Math.abs(down.angle - Math.PI / 2) < 1e-12);
});

test("stops are sorted and clamped", () => {
  assert.deepEqual(sortedStops([{ at: 1.5, color: "#fff" }, { at: -1, color: "#000" }, { at: 0.5, color: "#888" }]).map((s) => s.at), [0, 0.5, 1]);
});

test("fill covers the box and cuts the overflow from the source", () => {
  const r = imageRect("fill", box, 400, 100);
  assert.deepEqual([r.dx, r.dy, r.dw, r.dh], [100, 50, 200, 100]);
  assert.deepEqual([r.sx, r.sy, r.sw, r.sh], [100, 0, 200, 100]);
  const t = imageRect("fill", box, 100, 400);
  assert.deepEqual([t.sx, t.sw, t.sy, t.sh], [0, 100, 175, 50]);
});

test("fit shows the whole picture centred inside the box", () => {
  const r = imageRect("fit", box, 400, 100);
  assert.deepEqual([r.dx, r.dy, r.dw, r.dh], [100, 75, 200, 50]);
  assert.deepEqual([r.sx, r.sy, r.sw, r.sh], [0, 0, 400, 100]);
  const t = imageRect("fit", box, 100, 100);
  assert.deepEqual([t.dx, t.dy, t.dw, t.dh], [150, 50, 100, 100]);
});

test("crop stretches the cropped fractions over the box; stretch uses it all", () => {
  const r = imageRect("crop", box, 400, 200, [0.25, 0.5, 0.5, 0.5]);
  assert.deepEqual([r.sx, r.sy, r.sw, r.sh], [100, 100, 200, 100]);
  assert.deepEqual([r.dx, r.dy, r.dw, r.dh], [100, 50, 200, 100]);
  const s = imageRect("stretch", box, 400, 200);
  assert.deepEqual([s.sw, s.sh, s.dw, s.dh], [400, 200, 200, 100]);
});

test("a tile pattern starts at the box's corner and scales", () => {
  assert.deepEqual(tileMatrix(box, 0.5), [0.5, 0, 0, 0.5, 100, 50]);
  assert.deepEqual(tileMatrix(box, undefined), [1, 0, 0, 1, 100, 50]);
});

test("blend modes map to composite operations", () => {
  assert.equal(blendOp("normal"), "source-over");
  assert.equal(blendOp("pass-through"), "source-over");
  assert.equal(blendOp(undefined), "source-over");
  assert.equal(blendOp("multiply"), "multiply");
  assert.equal(blendOp("color-dodge"), "color-dodge");
});

import { patternSpec } from "./paint.ts";

test("patternSpec: the offscreen matches the box at k and maps back onto it", () => {
  const s = patternSpec({ x: 10, y: 20, w: 100, h: 50 }, 2);
  assert.deepEqual([s.pw, s.ph], [200, 100]);
  assert.deepEqual(s.matrix, [0.5, 0, 0, 0.5, 10, 20]);
});

test("patternSpec: huge boxes are capped, odd sizes round up and still cover the box", () => {
  const s = patternSpec({ x: 0, y: 0, w: 10000, h: 100 }, 4, 4096);
  assert.ok(s.pw <= 4096 && s.ph >= 1);
  assert.ok(Math.abs(s.matrix[0] * s.pw - 10000) < 1e-6);
  const t = patternSpec({ x: 0, y: 0, w: 10.3, h: 0.2 }, 1);
  assert.equal(t.pw, 11);
  assert.equal(t.ph, 1);
});
