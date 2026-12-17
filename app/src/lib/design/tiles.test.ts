import { test } from "node:test";
import assert from "node:assert/strict";
import { bucketOf, bucketScale, diffItems, levelFor, Lru, rangeCount, rectsHit, staleKeys, tileRange, tileRect, tileWorld } from "./tiles.ts";
import type { Item } from "./doc.ts";

const item = (id: string, x: number, y: number, n: Item["n"] = { type: "rect", parent: "p", x, y, w: 10, h: 10 }, depth = 0): Item => ({ id, n, x, y, w: 10, h: 10, depth, clip: null, hidden: false });
const bounds = (it: Item) => ({ x: it.x, y: it.y, w: it.w, h: it.h });

test("zoom buckets are powers of the square root of two", () => {
  assert.equal(bucketOf(1), 0);
  assert.equal(bucketOf(2), 2);
  assert.equal(bucketOf(0.5), -2);
  assert.equal(bucketOf(1.3), 1);
  assert.equal(bucketOf(1.1), 0);
  assert.ok(Math.abs(bucketScale(1) - Math.SQRT2) < 1e-12);
  assert.equal(bucketScale(-2), 0.5);
});

test("a moving camera uses the bucket, a resting one the exact zoom", () => {
  assert.deepEqual(levelFor(1.3, 2, true), { id: "2|b1", scale: bucketScale(1) });
  assert.deepEqual(levelFor(1.3, 2, false), { id: "2|e1.30000", scale: 1.3 });
  // At rest on a bucket's own zoom the bucket's tiles are already sharp.
  assert.equal(levelFor(1, 1, false).id, "1|b0");
});

test("a tile is 512 device px wide", () => {
  assert.equal(tileWorld(1, 1), 512);
  assert.equal(tileWorld(1, 2), 256);
  assert.equal(tileWorld(2, 2), 128);
});

test("the tile range of a viewport", () => {
  assert.deepEqual(tileRange({ x: 0, y: 0, w: 512, h: 512 }, 512), { x0: 0, y0: 0, x1: 0, y1: 0 });
  assert.deepEqual(tileRange({ x: 100, y: -10, w: 1000, h: 20 }, 512), { x0: 0, y0: -1, x1: 2, y1: 0 });
  assert.equal(rangeCount(tileRange({ x: 0, y: 0, w: 1300, h: 800 }, 512)), 6);
  assert.deepEqual(tileRect(-1, 2, 256), { x: -256, y: 512, w: 256, h: 256 });
});

test("rectangles that only touch do not hit", () => {
  assert.ok(rectsHit({ x: 0, y: 0, w: 10, h: 10 }, { x: 9, y: 9, w: 5, h: 5 }));
  assert.ok(!rectsHit({ x: 0, y: 0, w: 10, h: 10 }, { x: 10, y: 0, w: 5, h: 5 }));
});

test("an edit drops only the tiles its boxes touch, at every level", () => {
  const tiles: [string, { rect: ReturnType<typeof tileRect> }][] = [
    ["a:0:0", { rect: tileRect(0, 0, 512) }],
    ["a:1:0", { rect: tileRect(1, 0, 512) }],
    ["b:0:0", { rect: tileRect(0, 0, 256) }],
    ["b:3:3", { rect: tileRect(3, 3, 256) }],
  ];
  assert.deepEqual(staleKeys(tiles, [{ x: 500, y: 10, w: 20, h: 5 }]), ["a:0:0", "a:1:0", "b:1:0"].filter((k) => k !== "b:1:0"));
  assert.deepEqual(staleKeys(tiles, [{ x: 800, y: 800, w: 5, h: 5 }]), ["b:3:3"]);
  assert.deepEqual(staleKeys(tiles, []), []);
});

test("diffing draw lists finds moved, changed, new and removed items", () => {
  const a = item("a", 0, 0);
  const b = item("b", 100, 100);
  const c = item("c", 200, 200);
  const prev = new Map([a, b, c].map((i) => [i.id, i]));
  assert.deepEqual(diffItems(prev, [a, b, c], bounds), []);
  const moved = item("b", 150, 100, b.n);
  const fresh = item("d", 300, 300);
  const rects = diffItems(prev, [a, moved, fresh], bounds);
  assert.deepEqual(rects, [bounds(b), bounds(moved), bounds(fresh), bounds(c)]);
  // A changed node object (same box) counts too.
  const edited = item("a", 0, 0, { ...a.n, opacity: 0.5 });
  assert.deepEqual(diffItems(prev, [edited, b, c], bounds), [bounds(a), bounds(edited)]);
});

test("a changed container invalidates what is under it", () => {
  const f = item("f", 0, 0, { type: "frame", parent: "p", x: 0, y: 0, w: 10, h: 10, children: ["k"] });
  const k = item("k", 400, 400, { type: "rect", parent: "f", x: 400, y: 400, w: 10, h: 10 }, 1);
  const prev = new Map([f, k].map((i) => [i.id, i]));
  const f2 = item("f", 0, 0, { ...f.n, opacity: 0.4 });
  assert.deepEqual(diffItems(prev, [f2, k], bounds), [bounds(f), bounds(f2), bounds(k)]);
});

test("the LRU evicts the oldest by count and by bytes, never what the frame uses", () => {
  const l = new Lru<number>();
  for (const k of ["a", "b", "c", "d"]) l.set(k, 1);
  l.get("a");
  assert.deepEqual(l.evict(3, Infinity, () => 1, new Set()), [1]);
  assert.deepEqual([...l.entries()].map(([k]) => k), ["c", "d", "a"]);
  assert.equal(l.evict(1, Infinity, () => 1, new Set(["c", "d"])).length, 1);
  assert.deepEqual([...l.entries()].map(([k]) => k), ["c", "d"]);
  const m = new Lru<number>();
  for (const k of ["x", "y", "z"]) m.set(k, 10);
  assert.equal(m.evict(100, 15, (v) => v, new Set()).length, 2);
  assert.equal(m.size, 1);
});
