import { test } from "node:test";
import assert from "node:assert/strict";
import {
  BOOL_CODES, constrain45, continueFrom, crispRect, dominantAxis, easeOut, endpointHit, factorLabel, fromMini, gridEdges, lerpCamera, miniContent, miniMap, pointsIn,
  proportionalBoxes, regionDoc, resizeOps, rulerBand, scaleFactor, scaleOrigin, selectionCamera, setGuide, sliceOp, snapLine, snapToLines, thinPoints, toMini, vectorCreateOp, vectorUpdateOp,
} from "./canvasTools.ts";
import type { Doc } from "./types.ts";

const doc: Doc = {
  format: "coool-design",
  version: 2,
  pages: [{ id: "p", name: "P", children: ["f"] }],
  styles: {},
  nodes: {
    f: { type: "frame", parent: "p", x: 100, y: 100, w: 400, h: 400, children: ["g", "r"], grids: [{ type: "columns", count: 2, gutter: 20, margin: 20 }, { type: "rows", count: 1, margin: 10 }] },
    g: { type: "group", parent: "f", x: 10, y: 20, w: 100, h: 50, children: ["a", "b"] },
    a: { type: "rect", parent: "g", x: 0, y: 0, w: 40, h: 50 },
    b: { type: "rect", parent: "g", x: 60, y: 0, w: 40, h: 25 },
    r: { type: "rect", parent: "f", x: 200, y: 200, w: 50, h: 50 },
  },
} as unknown as Doc;

test("crisp lines land on whole device pixels", () => {
  assert.equal(snapLine(10.3, 1), 10.5);
  assert.equal(snapLine(10.7, 2), 10.5, "1 css px at 2x is 2 device px: centred on a device pixel edge");
  assert.equal(snapLine(10.3, 2), 10.5);
  assert.equal(snapLine(10.3, 3), (31 + 0.5) / 3);
  assert.deepEqual(crispRect({ x: 0.2, y: 0.2, w: 10, h: 10 }, 1), { x: 0.5, y: 0.5, w: 10, h: 10 });
});

test("shift constrains to 45 degrees and the dominant axis", () => {
  const [x, y] = constrain45(10, 3);
  assert.ok(Math.abs(x - Math.hypot(10, 3)) < 1e-9 && y === 0);
  const d = constrain45(10, 12);
  assert.ok(Math.abs(d[0] - d[1]) < 1e-9);
  assert.deepEqual(constrain45(0, 0), [0, 0]);
  assert.deepEqual(dominantAxis(5, -9), [0, -9]);
  assert.deepEqual(dominantAxis(9, -5), [9, 0]);
});

test("scale origin is the opposite handle, or the centre with alt", () => {
  const b = { x: 10, y: 20, w: 100, h: 50 };
  assert.deepEqual(scaleOrigin("se", b, false), [10, 20]);
  assert.deepEqual(scaleOrigin("nw", b, false), [110, 70]);
  assert.deepEqual(scaleOrigin("e", b, false), [10, 45]);
  assert.deepEqual(scaleOrigin("n", b, false), [60, 70]);
  assert.deepEqual(scaleOrigin("se", b, true), [60, 45]);
  assert.equal(scaleFactor(b, { x: 10, y: 20, w: 150, h: 75 }), 1.5);
  assert.equal(factorLabel(1.5), "×1.5");
  assert.equal(factorLabel(2), "×2");
  assert.equal(factorLabel(1.3333), "×1.33");
});

test("resizing a group scales its children proportionally", () => {
  const from = { x: 110, y: 120, w: 100, h: 50 };
  const to = { x: 110, y: 120, w: 200, h: 100 };
  const boxes = proportionalBoxes(doc, ["g"], from, to);
  assert.deepEqual(boxes.get("g"), { x: 110, y: 120, w: 200, h: 100 });
  assert.deepEqual(boxes.get("a"), { x: 110, y: 120, w: 80, h: 100 });
  assert.deepEqual(boxes.get("b"), { x: 230, y: 120, w: 80, h: 50 });
  const ops = resizeOps(doc, boxes);
  assert.deepEqual(ops.find((o) => o.id === "b"), { op: "update", id: "b", x: 120, y: 0, w: 80, h: 50 }, "children in the group's own coordinates");
  assert.deepEqual(ops.find((o) => o.id === "g"), { op: "update", id: "g", x: 10, y: 20, w: 200, h: 100 });
});

test("several nodes resize about their union; frames keep their children for the constraints", () => {
  const from = { x: 110, y: 120, w: 140, h: 130 };
  const boxes = proportionalBoxes(doc, ["g", "r"], from, { x: 110, y: 120, w: 280, h: 130 });
  assert.equal(boxes.get("r")?.x, 110 + (300 - 110) * 2);
  assert.equal(boxes.get("r")?.w, 100);
  const frame = proportionalBoxes(doc, ["f"], { x: 100, y: 100, w: 400, h: 400 }, { x: 100, y: 100, w: 200, h: 200 });
  assert.deepEqual([...frame.keys()], ["f"], "a frame's children are the constraints' job");
  const deep = proportionalBoxes(doc, ["f"], { x: 100, y: 100, w: 400, h: 400 }, { x: 100, y: 100, w: 200, h: 200 }, true);
  assert.equal(deep.size, 5, "a uniform scale takes every descendant");
  assert.equal(deep.get("r")?.w, 25);
});

test("snapping to guides and layout-grid edges", () => {
  const s = snapToLines({ x: 98, y: 50, w: 40, h: 40 }, [100, 300], [], 5);
  assert.equal(s.dx, 2);
  assert.equal(s.x, 100);
  assert.equal(s.dy, 0);
  assert.equal(snapToLines({ x: 0, y: 0, w: 10, h: 10 }, [100], [100], 5).x, null);
  const c = snapToLines({ x: 80, y: 0, w: 40, h: 10 }, [101], [], 3);
  assert.equal(c.dx, 1, "the centre snaps too");
  const e = gridEdges(doc, "f");
  assert.deepEqual(e.xs, [120, 290, 310, 480]);
  assert.deepEqual(e.ys, [110, 490]);
});

test("guides are added, moved and removed as a whole list", () => {
  const g = [{ axis: "x" as const, at: 10 }];
  assert.deepEqual(setGuide(g, null, "y", 20.4), [{ axis: "x", at: 10 }, { axis: "y", at: 20 }]);
  assert.deepEqual(setGuide(g, 0, "x", 33.6), [{ axis: "x", at: 34 }]);
  assert.deepEqual(setGuide(g, 0, "x", null), []);
  assert.deepEqual(g, [{ axis: "x", at: 10 }], "the input is untouched");
});

test("camera animation interpolates the centre and the zoom geometrically", () => {
  const size = { w: 800, h: 600 };
  const a = { x: 0, y: 0, zoom: 1 };
  const b = { x: 1000, y: 500, zoom: 4 };
  assert.deepEqual(lerpCamera(a, b, 0, size), a);
  const end = lerpCamera(a, b, 1, size);
  assert.ok(Math.abs(end.x - b.x) < 1e-9 && Math.abs(end.y - b.y) < 1e-9 && Math.abs(end.zoom - 4) < 1e-9);
  assert.ok(Math.abs(lerpCamera(a, b, 0.5, size).zoom - 2) < 1e-9);
  assert.equal(easeOut(0), 0);
  assert.equal(easeOut(1), 1);
  assert.ok(easeOut(0.5) > 0.5, "ease-out is front-loaded");
});

test("zoom to selection frames the box with room, even a flat line", () => {
  const c = selectionCamera({ x: 100, y: 100, w: 200, h: 100 }, { w: 800, h: 600 });
  assert.ok(c.zoom > 1 && c.zoom <= 4);
  // the selection's centre is the view's centre
  assert.ok(Math.abs(c.x + 400 / c.zoom - 200) < 1e-6 && Math.abs(c.y + 300 / c.zoom - 150) < 1e-6);
  const line = selectionCamera({ x: 0, y: 0, w: 100, h: 0 }, { w: 800, h: 600 });
  assert.ok(Number.isFinite(line.zoom) && line.zoom > 0);
});

test("the minimap maps content into its card and back", () => {
  const m = miniMap({ x: 0, y: 0, w: 1000, h: 500 }, { w: 180, h: 120 }, 8);
  assert.ok(Math.abs(m.k - 0.164) < 1e-9);
  const [x, y] = toMini(m, 500, 250);
  assert.ok(Math.abs(x - 90) < 1e-9 && Math.abs(y - 60) < 1e-9, "the content's centre is the card's centre");
  const [px, py] = fromMini(m, x, y);
  assert.ok(Math.abs(px - 500) < 1e-9 && Math.abs(py - 250) < 1e-9);
  assert.deepEqual(miniContent([{ x: 0, y: 0, w: 10, h: 10 }], { x: -5, y: 2, w: 30, h: 4 }), { x: -5, y: 0, w: 30, h: 10 });
  assert.deepEqual(miniMap(null, { w: 180, h: 120 }), { k: 1, ox: 90, oy: 60 });
});

test("a pen path becomes a vector in its parent's coordinates", () => {
  const paths = [{ points: [{ x: 110, y: 120 }, { x: 150, y: 120 }, { x: 150, y: 160 }], closed: false }];
  const op = vectorCreateOp("v", "f", { x: 100, y: 100 }, paths);
  assert.deepEqual([op.x, op.y, op.w, op.h], [10, 20, 40, 40]);
  assert.deepEqual((op.paths as typeof paths)[0].points[0], { x: 0, y: 0 });
  assert.deepEqual(op.strokes, [{ color: "#111111", width: 2, align: "center", cap: "round", join: "round" }]);
  const closed = vectorCreateOp("w", "f", { x: 0, y: 0 }, [{ ...paths[0], closed: true }]);
  assert.deepEqual(closed.fills, ["#D9D9D9"]);
  assert.deepEqual(closed.strokes, []);
});

test("editing a vector re-normalises and moves the node with the bounds", () => {
  const edited = [{ points: [{ x: -10, y: 5 }, { x: 40, y: 45 }], closed: false }];
  const op = vectorUpdateOp("v", { x: 50, y: 60 }, edited);
  assert.deepEqual([op.x, op.y, op.w, op.h], [40, 65, 50, 40]);
  assert.deepEqual((op.paths as typeof edited)[0].points, [{ x: 0, y: 0 }, { x: 50, y: 40 }]);
});

test("the pen continues an open path from either end", () => {
  const paths = [{ points: [{ x: 0, y: 0 }, { x: 10, y: 0 }, { x: 20, y: 5 }], closed: false }, { points: [{ x: 0, y: 0 }, { x: 5, y: 5 }, { x: 0, y: 5 }], closed: true }];
  assert.deepEqual(endpointHit(paths, 20, 6, 3), { sub: 0, end: "end" });
  assert.deepEqual(endpointHit(paths, 1, 1, 3), { sub: 0, end: "start" }, "closed paths have no ends");
  assert.equal(endpointHit(paths, 10, 0, 3), null);
  const c = continueFrom(paths, { sub: 0, end: "start" });
  assert.deepEqual(c.paths[0].points[c.paths[0].points.length - 1], { x: 0, y: 0 });
  assert.equal(continueFrom(paths, { sub: 0, end: "end" }).paths[0], paths[0]);
});

test("freehand points are thinned but keep both ends; marquee picks points", () => {
  const pts: [number, number][] = [[0, 0], [0.5, 0], [1, 0], [5, 0], [5.2, 0]];
  const t = thinPoints(pts, 2);
  assert.deepEqual(t[0], [0, 0]);
  assert.deepEqual(t[t.length - 1], [5.2, 0]);
  assert.ok(t.length < pts.length);
  const paths = [{ points: [{ x: 0, y: 0 }, { x: 10, y: 10 }, { x: 30, y: 30 }] }];
  assert.deepEqual(pointsIn(paths, { x: -1, y: -1, w: 15, h: 15 }), [{ sub: 0, i: 0 }, { sub: 0, i: 1 }]);
});

test("slices, booleans and rulers", () => {
  const s = sliceOp("s", "f", { x: 100, y: 100 }, { x: 120, y: 130, w: 50, h: 40 }, "Slice 1");
  assert.deepEqual([s.type, s.x, s.y, s.w, s.h], ["slice", 20, 30, 50, 40]);
  assert.deepEqual(Object.values(BOOL_CODES), ["union", "subtract", "intersect", "exclude"]);
  assert.deepEqual(rulerBand({ x: 10, y: 20, w: 100, h: 50 }, { x: 0, y: 0, zoom: 2 }, "x"), [20, 220]);
  assert.deepEqual(rulerBand({ x: 10, y: 20, w: 100, h: 50 }, { x: 0, y: 10, zoom: 2 }, "y"), [20, 120]);
  assert.equal(rulerBand(null, { x: 0, y: 0, zoom: 1 }, "x"), null);
});

test("a slice exports its region through a clipping frame", () => {
  const d = {
    format: "coool-design", version: 2, styles: {},
    pages: [{ id: "p", name: "P", children: ["a", "sl"] }],
    nodes: {
      a: { type: "frame", parent: "p", x: 100, y: 50, w: 300, h: 200, children: [] },
      sl: { type: "slice", parent: "p", name: "Hero", x: 150, y: 80, w: 120, h: 60 },
    },
  } as unknown as Doc;
  const r = regionDoc(d, "p", "sl")!;
  assert.deepEqual([r.nodes.__slice.x, r.nodes.__slice.y, r.nodes.__slice.w, r.nodes.__slice.h], [150, 80, 120, 60]);
  assert.deepEqual(r.nodes.__slice.children, ["a"]);
  assert.deepEqual([r.nodes.a.parent, r.nodes.a.x, r.nodes.a.y], ["__slice", -50, -30]);
  assert.equal(d.nodes.a.parent, "p", "the original is untouched");
  assert.equal(regionDoc(d, "p", "nope"), null);
});
