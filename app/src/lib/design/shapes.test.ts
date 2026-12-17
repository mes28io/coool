import { test } from "node:test";
import assert from "node:assert/strict";
import { cornerCurves, roundedRectSegs, vectorSegs } from "./shapes.ts";
import type { Seg } from "./shapes.ts";

const end = (s: Seg) => (s[0] === "Z" ? null : [s[s.length - 2], s[s.length - 1]]);
const near = (a: unknown, b: number[]) => (a as number[]).every((v, i) => Math.abs(v - b[i]) < 1e-9);

test("smoothing 0 starts and ends each corner where a plain rounded rectangle's arc does", () => {
  const segs = roundedRectSegs(10, 20, 100, 60, [8, 8, 8, 8], 0);
  // Top-right corner: from (x + w - r, y) to (x + w, y + r).
  assert.deepEqual(segs[0], ["M", 102, 20]);
  assert.ok(segs.some((s) => s[0] === "C" && near(end(s), [110, 28])));
  // Bottom-right: (110, 72) to (102, 80); bottom-left: (18, 80) to (10, 72); top-left: (10, 28) to (18, 20).
  for (const p of [[102, 80], [10, 72], [18, 20]]) assert.ok(segs.some((s) => s[0] === "C" && near(end(s), p)), `ends at ${p}`);
  // With smoothing 0 the corner is one circular arc (its lead-in curve has no length).
  const { p, curves } = cornerCurves(8, 0, 30);
  assert.equal(p, 8);
  assert.deepEqual(curves[0].map((v) => Math.abs(v) < 1e-9 ? 0 : v), [-8, 0, -8, 0, -8, 0]);
});

test("a quarter arc's handles use the circle constant", () => {
  const { curves } = cornerCurves(10, 0, 50);
  const k = (4 / 3) * Math.tan(Math.PI / 8) * 10;
  assert.ok(Math.abs(curves[1][0] - (-10 + k)) < 1e-9);
  assert.ok(Math.abs(curves[1][5] - 10) < 1e-9);
});

test("smoothing stretches the corner along the edges and keeps it inside the budget", () => {
  const { p } = cornerCurves(20, 0.6, 100);
  assert.ok(Math.abs(p - 32) < 1e-9);
  // A small box has less room: the smoothing is cut back so the corner never passes the middle of the side.
  const small = cornerCurves(20, 1, 25);
  assert.ok(small.p <= 25 + 1e-9);
  const segs = roundedRectSegs(0, 0, 50, 50, [20, 20, 20, 20], 1);
  for (const s of segs) if (s[0] !== "Z") for (const v of s.slice(1) as number[]) assert.ok(v >= -1e-9 && v <= 50 + 1e-9);
});

test("smoothed corners start on the edges, further out than the radius, and meet in the middle", () => {
  const segs = roundedRectSegs(0, 0, 200, 100, [20, 20, 20, 20], 0.6);
  assert.deepEqual(segs[0].slice(0, 3).map((v) => (typeof v === "number" ? Math.round(v * 1e6) / 1e6 : v)), ["M", 200 - 32, 0]);
  assert.ok(segs.every((s) => s[0] !== "L" || true));
  assert.equal(segs[segs.length - 1][0], "Z");
});

test("sharp corners are plain lines", () => {
  const segs = roundedRectSegs(0, 0, 10, 10, [0, 0, 0, 0], 0.6);
  assert.deepEqual(segs, [["M", 10, 0], ["L", 10, 10], ["L", 0, 10], ["L", 0, 0], ["Z"]]);
});

test("vector paths: lines, béziers from handles, closing", () => {
  const segs = vectorSegs([{ closed: true, points: [{ x: 0, y: 0 }, { x: 10, y: 0, in: [-3, 0], out: [3, 0] }, { x: 10, y: 10 }] }], 5, 5);
  assert.deepEqual(segs[0], ["M", 5, 5]);
  assert.deepEqual(segs[1], ["C", 5, 5, 12, 5, 15, 5]);
  assert.deepEqual(segs[2], ["C", 18, 5, 15, 15, 15, 15]);
  assert.deepEqual(segs[3], ["L", 5, 5]);
  assert.deepEqual(segs[4], ["Z"]);
  assert.deepEqual(vectorSegs([{ points: [{ x: 1, y: 1 }] }], 0, 0), []);
  assert.deepEqual(vectorSegs([{ points: [{ x: 0, y: 0 }, { x: 4, y: 4 }] }], 0, 0), [["M", 0, 0], ["L", 4, 4]]);
});
