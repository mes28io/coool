import { test } from "node:test";
import assert from "node:assert/strict";
import { inside, paintGlow } from "./edgeGlow.ts";

const W = 330;
const H = 716;
const C = 66;
const R = 143;
const paint = (t: number) => {
  const o = new Uint8ClampedArray(C * R * 4);
  paintGlow(o, C, R, W, H, 51, t);
  return o;
};
const alpha = (o: Uint8ClampedArray, i: number, j: number) => o[(j * C + i) * 4 + 3];

test("distance in from a rounded edge", () => {
  assert.equal(inside(165, 0, W, H, 51), 0);
  assert.equal(inside(165, 20, W, H, 51), 20);
  assert.ok(inside(1, 1, W, H, 51) < 0, "outside the round corner");
});

test("the glow lights the whole edge, unevenly, and leaves the middle clear", () => {
  for (const t of [0, 3, 9, 20]) {
    const o = paint(t);
    assert.equal(alpha(o, 33, 71), 0, "the middle");
    // How deep it reaches along the left side: never nowhere, and far from the same everywhere.
    const depth = Array.from({ length: R }, (_, j) => Array.from({ length: C / 2 }, (_, i) => alpha(o, i, j)).filter((a) => a > 12).length);
    assert.ok(Math.min(...depth.slice(20, -20)) >= 1, `lit all along (${t} s)`);
    assert.ok(Math.max(...depth.slice(20, -20)) >= 2.5 * Math.min(...depth.slice(20, -20)), `uneven (${t} s)`);
    assert.ok(Math.max(...Array.from({ length: C * R }, (_, n) => o[n * 4 + 3])) <= 160, "soft");
  }
});

test("it moves, a little at a time", () => {
  const [a, b, c] = [paint(5), paint(5.033), paint(8)];
  const diff = (p: Uint8ClampedArray, q: Uint8ClampedArray) => p.reduce((m, v, i) => (i % 4 === 3 ? Math.max(m, Math.abs(v - q[i])) : m), 0);
  assert.ok(diff(a, b) < 12, "no jumps between frames");
  assert.ok(diff(a, c) > 20);
});
