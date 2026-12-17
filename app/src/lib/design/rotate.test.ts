import assert from "node:assert/strict";
import test from "node:test";
import { drawList } from "./doc.ts";
import { hitsAt, marquee } from "./geometry.ts";
import { contentMat, isRotated, localDelta, normaliseAngle, placeWorld, pointInRotatedBox, resizeCursor, resizeRotated, rotateDrag, rotatedBounds, rotateZone, snapAngle, worldAngle, worldBox, worldCentre } from "./rotate.ts";
import type { DNode, Doc } from "./types.ts";

const near = (a: number, b: number, eps = 1e-6) => assert.ok(Math.abs(a - b) < eps, `${a} != ${b}`);
const node = (o: Partial<DNode> & { parent: string }): DNode => ({ type: "rect", x: 0, y: 0, w: 100, h: 50, ...o }) as DNode;
const doc = (nodes: Record<string, DNode>): Doc => ({ format: "coool-design", version: 2, pages: [{ id: "p", name: "P", children: Object.keys(nodes).filter((k) => nodes[k].parent === "p") }], styles: {}, nodes }) as unknown as Doc;

test("angles normalise to (-180, 180]", () => {
  assert.equal(normaliseAngle(270), -90);
  assert.equal(normaliseAngle(-180), 180);
  assert.equal(normaliseAngle(180), 180);
  assert.equal(normaliseAngle(360), 0);
  assert.equal(normaliseAngle(-370), -10);
  assert.equal(Object.is(normaliseAngle(-0), 0), true);
  assert.equal(normaliseAngle(NaN), 0);
});

test("snapping to 15 degrees", () => {
  assert.equal(snapAngle(7), 0);
  assert.equal(snapAngle(8), 15);
  assert.equal(snapAngle(-100), -105);
  assert.equal(snapAngle(358), 0);
});

test("rotated bounds", () => {
  const b = rotatedBounds({ x: 0, y: 0, w: 100, h: 50 }, 90);
  near(b.x, 25);
  near(b.y, -25);
  near(b.w, 50);
  near(b.h, 100);
  const c = rotatedBounds({ x: 0, y: 0, w: 100, h: 100 }, 45);
  near(c.w, 141.421356, 1e-5);
  assert.deepEqual(rotatedBounds({ x: 1, y: 2, w: 3, h: 4 }, 0), { x: 1, y: 2, w: 3, h: 4 });
});

test("point in a rotated box", () => {
  const box = { x: 0, y: 0, w: 100, h: 20 };
  // turned 90: it stands upright about (50, 10): x in 40..60, y in -40..60
  assert.equal(pointInRotatedBox(box, 90, 50, -30), true);
  assert.equal(pointInRotatedBox(box, 90, 5, 10), false);
  assert.equal(pointInRotatedBox(box, 0, 5, 10), true);
  assert.equal(pointInRotatedBox(box, 90, 62, 10, 3), true);
});

test("resizing in the box's own axes keeps the opposite corner on the page", () => {
  const box = { x: 100, y: 100, w: 100, h: 50 };
  const deg = 30;
  const cornerOf = (b: { x: number; y: number; w: number; h: number }, i: 0 | 2) => {
    const c = { x: b.x + b.w / 2, y: b.y + b.h / 2 };
    const p = i === 0 ? [b.x, b.y] : [b.x + b.w, b.y + b.h];
    const r = (deg * Math.PI) / 180;
    const dx = p[0] - c.x;
    const dy = p[1] - c.y;
    return [c.x + dx * Math.cos(r) - dy * Math.sin(r), c.y + dx * Math.sin(r) + dy * Math.cos(r)];
  };
  // drag the south-east handle 20 units along the box's own x axis
  const r = (deg * Math.PI) / 180;
  const next = resizeRotated(box, deg, "se", 20 * Math.cos(r), 20 * Math.sin(r));
  near(next.w, 120);
  near(next.h, 50);
  const before = cornerOf(box, 0);
  const after = cornerOf(next, 0);
  near(before[0], after[0]);
  near(before[1], after[1]);
  // west handle: the east side stays
  const west = resizeRotated(box, deg, "w", -10 * Math.cos(r), -10 * Math.sin(r));
  near(west.w, 110);
  const e0 = cornerOf(box, 2);
  const e1 = cornerOf(west, 2);
  near(e0[0], e1[0]);
  near(e0[1], e1[1]);
  // unrotated resize is the plain one
  const plain = resizeRotated(box, 0, "se", 10, 5);
  assert.deepEqual([plain.x, plain.y, plain.w, plain.h].map((v) => Math.round(v)), [100, 100, 110, 55]);
});

test("rotate drag swings round the centre and snaps with shift", () => {
  const c = { x: 0, y: 0 };
  near(rotateDrag(c, { x: 10, y: 0 }, { x: 0, y: 10 }, 0), 90);
  near(rotateDrag(c, { x: 10, y: 0 }, { x: 10, y: 1 }, 10, true), 15);
  near(rotateDrag(c, { x: 0, y: 10 }, { x: 0, y: -10 }, 0), 180);
});

test("rotate zone is outside a corner, 6 to 16 px away", () => {
  const corners: [number, number][] = [[0, 0], [100, 0], [100, 50], [0, 50]];
  assert.equal(rotateZone(corners, -8, -8), 0);
  assert.equal(rotateZone(corners, 108, 58), 2);
  assert.equal(rotateZone(corners, 3, 3), null);
  assert.equal(rotateZone(corners, 8, 8), null);
  assert.equal(rotateZone(corners, -30, -30), null);
});

test("resize cursors follow the turn", () => {
  assert.equal(resizeCursor("e", 0), "ew-resize");
  assert.equal(resizeCursor("e", 90), "ns-resize");
  assert.equal(resizeCursor("se", 45), "ns-resize");
});

test("transforms compose through rotated ancestors", () => {
  const d = doc({
    a: node({ parent: "p", x: 100, y: 100, w: 100, h: 100, rotation: 90, type: "frame", children: ["b"] }),
    b: node({ parent: "a", x: 10, y: 0, w: 20, h: 20, rotation: 90 }),
  });
  assert.equal(isRotated(d, "b"), true);
  assert.equal(worldAngle(d, "b"), 180);
  // a's centre (150,150) stays; b's centre in a's frame (20,10) -> offset (-30,-40) -> turned 90: (40,-30)
  const c = worldCentre(d, "b");
  near(c.x, 190);
  near(c.y, 120);
  const wb = worldBox(d, "b");
  near(wb.w, 20);
  near(wb.h, 20);
  near(contentMat(d, "a")[4], 200);
});

test("draw list matrices: children share the parent's, hits and marquee see the turn", () => {
  const d = doc({
    a: node({ parent: "p", x: 0, y: 0, w: 100, h: 20, rotation: 90 }),
    f: node({ parent: "p", x: 200, y: 0, w: 100, h: 100, type: "frame", children: ["g"] }),
    g: node({ parent: "f", x: 0, y: 0, w: 10, h: 10 }),
  });
  const items = drawList(d, "p");
  const a = items.find((i) => i.id === "a")!;
  const f = items.find((i) => i.id === "f")!;
  const g = items.find((i) => i.id === "g")!;
  assert.ok(a.xf);
  assert.equal(f.xf, null);
  assert.equal(g.xf, null);
  // a is upright after the turn: x 40..60, y -40..60
  assert.deepEqual(hitsAt(items, 50, -30), ["a"]);
  assert.deepEqual(hitsAt(items, 5, 10), []);
  assert.deepEqual(marquee(items, { x: 41, y: -39, w: 2, h: 2 }), ["a"]);
  assert.deepEqual(marquee(items, { x: 0, y: 0, w: 20, h: 20 }), []);
});

test("a turned frame turns its children, which hit where they appear", () => {
  const d = doc({
    f: node({ parent: "p", x: 0, y: 0, w: 100, h: 100, type: "frame", rotation: 90, children: ["g"] }),
    g: node({ parent: "f", x: 0, y: 0, w: 20, h: 20 }),
  });
  const items = drawList(d, "p");
  const f = items.find((i) => i.id === "f")!;
  const g = items.find((i) => i.id === "g")!;
  assert.equal(f.xf, g.xf);
  // g is at the frame's top-left; a quarter turn about (50,50) puts that at the top-right
  assert.ok(hitsAt(items, 90, 10).includes("g"));
  assert.ok(!hitsAt(items, 10, 10).includes("g"));
});

test("placing by page position and turn gives the node's own fields", () => {
  const d = doc({
    f: node({ parent: "p", x: 100, y: 0, w: 100, h: 100, type: "frame", rotation: 90, children: ["g"] }),
    g: node({ parent: "f", x: 0, y: 0, w: 20, h: 20 }),
  });
  const c = worldCentre(d, "g");
  const same = placeWorld(d, "g", c, worldAngle(d, "g"), 20, 20);
  near(same.x, 0);
  near(same.y, 0);
  assert.equal(same.rotation, 0);
  // the same spot but turned 10 more on the page
  assert.equal(placeWorld(d, "g", c, worldAngle(d, "g") + 10, 20, 20).rotation, 10);
  // a page delta of (10, 0) inside a frame turned 90 is a local delta of (0, -10)
  const [lx, ly] = localDelta(d, "f", 10, 0);
  near(lx, 0);
  near(ly, -10);
});
