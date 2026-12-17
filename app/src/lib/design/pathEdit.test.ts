import { test } from "node:test";
import assert from "node:assert/strict";
import {
  bounds, closePath, deletePoints, fitCurve, hitHandle, hitPoint, insertPoint, moveHandle, movePoints,
  nearestOnPath, normalize, penDown, penDrag, penFinish, penUp, reverse, segPoint, splitSegment, toggleSmooth,
} from "./pathEdit.ts";
import type { PenState } from "./pathEdit.ts";
import type { PathPt, SubPath } from "./types.ts";

const a: PathPt = { x: 0, y: 0, out: [0, 100] };
const b: PathPt = { x: 100, y: 0, in: [0, 100] };
const c: PathPt = { x: 100, y: 100 };
const paths: SubPath[] = [{ points: [a, b, c] }];

function near(actual: number, expected: number, tol = 1e-6) {
  assert.ok(Math.abs(actual - expected) <= tol, `${actual} differs from ${expected}`);
}

test("de Casteljau preserves both halves of a curve and keeps lines straight", () => {
  const split = splitSegment(a, b, 0.3);
  for (const t of [0, 0.15, 0.65, 1]) {
    const left = segPoint(split.a, split.point, t);
    const right = segPoint(split.point, split.b, t);
    const originalLeft = segPoint(a, b, t * 0.3);
    const originalRight = segPoint(a, b, 0.3 + t * 0.7);
    near(Math.hypot(left.x - originalLeft.x, left.y - originalLeft.y), 0);
    near(Math.hypot(right.x - originalRight.x, right.y - originalRight.y), 0);
  }
  assert.deepEqual(splitSegment(b, c, 0.25), { a: b, b: c, point: { x: 100, y: 25 } });
});

test("nearest path hits refine curves and include the closing segment", () => {
  const hit = nearestOnPath(paths, 50, 76)!;
  near(hit.t, 0.5);
  near(hit.dist, 1);
  assert.equal(hit.seg, 0);
  assert.equal(nearestOnPath([{ points: [a, b, { x: 100, y: -100 }], closed: true }], 50, -50)?.seg, 2);
  assert.equal(nearestOnPath([], 0, 0), null);
});

test("point and handle hits use relative coordinates and the closest match", () => {
  assert.deepEqual(hitPoint(paths, 100, 98, 3), { sub: 0, i: 2 });
  assert.deepEqual(hitHandle(paths, 99, 98, 3), { sub: 0, i: 1, which: "in" });
  assert.equal(hitPoint(paths, 50, 50, 3), null);
});

test("insertion, deletion and reversal preserve path topology", () => {
  const closed = closePath(paths, 0);
  const inserted = insertPoint(closed, 0, 2, 0.5);
  assert.deepEqual(inserted[0].points[3], { x: 50, y: 50 });
  assert.equal(paths[0].points.length, 3);
  assert.deepEqual(deletePoints(paths, [{ sub: 0, i: 1 }])[0].points, [a, c]);
  const opened = deletePoints(closed, [{ sub: 0, i: 1 }]);
  assert.equal(opened[0].closed, false);
  assert.deepEqual(deletePoints(opened, [{ sub: 0, i: 0 }]), []);
  assert.deepEqual(reverse(closed)[0].points[2], { x: 0, y: 0, in: [0, 100] });
  assert.deepEqual(reverse(reverse(closed)), closed);
});

test("moving anchors keeps offsets and handle edits respect constraints", () => {
  assert.deepEqual(movePoints(paths, [{ sub: 0, i: 0 }], 2, 3)[0].points[0], { ...a, x: 2, y: 3 });
  const mirrored = moveHandle(paths, 0, 0, "in", -3, 4, "mirror");
  assert.deepEqual(mirrored[0].points[0].out, [3, -4]);
  assert.deepEqual(moveHandle(mirrored, 0, 0, "in", 6, 8, "angle")[0].points[0].out, [-3, -4]);
  assert.deepEqual(moveHandle(mirrored, 0, 0, "out", 1, 2, "free")[0].points[0].in, [-3, 4]);
  assert.deepEqual(a.out, [0, 100]);
});

test("smooth toggle uses the chord direction and the shorter neighbor distance", () => {
  const corner = [{ points: [{ x: 0, y: 0 }, { x: 3, y: 0 }, { x: 9, y: 0 }] }];
  const smooth = toggleSmooth(corner, 0, 1);
  near(smooth[0].points[1].in![0], -1);
  near(smooth[0].points[1].out![0], 1);
  assert.deepEqual(toggleSmooth(smooth, 0, 1), corner);
});

test("normalizing includes exact cubic extrema and preserves offsets", () => {
  const curve = [{ points: [{ ...a, x: -20, y: 10 }, { ...b, x: 80, y: 10 }] }];
  assert.deepEqual(bounds(curve), { x: -20, y: 10, w: 100, h: 75 });
  const result = normalize(curve);
  assert.deepEqual([result.dx, result.dy, result.w, result.h], [-20, 10, 100, 75]);
  assert.deepEqual(bounds(result.paths), { x: 0, y: 0, w: 100, h: 75 });
  assert.deepEqual(result.paths[0].points[0].out, a.out);
  assert.deepEqual(bounds([]), { x: 0, y: 0, w: 0, h: 0 });
});

test("pen clicks, drags, releases and closes with scaled tolerance", () => {
  const empty: PenState = { points: [] };
  const first = penDown(empty, 0, 0);
  assert.equal(penFinish(first), null);
  const drag = penDrag(first, 4, 3);
  assert.deepEqual(drag.points[0], { x: 0, y: 0, in: [-4, -3], out: [4, 3] });
  let state = penUp(drag);
  assert.equal(penDrag(state, 9, 9), state);
  state = penUp(penDown(state, 30, 0));
  assert.equal(penFinish(state)?.closed, false);
  state = penUp(penDown(state, 30, 30));
  assert.equal(penDown(state, 4, 0, 3).points.length, 4);
  const closed = penDown(state, 4, 0, 4);
  assert.equal(penFinish(closed)?.closed, true);
  assert.equal(closed.points.length, 3);
});

test("pencil fits a sampled circle with few anchors and bounded deviation", () => {
  const radius = 100, error = 1;
  const samples = Array.from({ length: 129 }, (_, i): [number, number] =>
    [radius * Math.cos(i * Math.PI / 64), radius * Math.sin(i * Math.PI / 64)]);
  samples[128] = samples[0];
  const points = fitCurve(samples, error);
  assert.ok(points.length <= 12, `fit used ${points.length} points`);
  for (const [x, y] of samples) assert.ok(nearestOnPath([{ points }], x, y)!.dist < error * 1.5);
  for (let i = 1; i < points.length; i++) {
    for (let j = 0; j <= 20; j++) {
      const p = segPoint(points[i - 1], points[i], j / 20);
      near(Math.hypot(p.x, p.y), radius, error * 1.5);
    }
  }
});

test("pencil handles empty and duplicate samples and fits a straight line with two points", () => {
  assert.deepEqual(fitCurve([], 1), []);
  assert.deepEqual(fitCurve([[2, 3], [2, 3]], 1), [{ x: 2, y: 3 }]);
  const line = fitCurve([[0, 0], [0, 0], [10, 10], [20, 20]], 0.1);
  assert.equal(line.length, 2);
  assert.deepEqual(segPoint(line[0], line[1], 0.5), { x: 10, y: 10 });
});
