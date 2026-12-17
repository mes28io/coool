import { test } from "node:test";
import assert from "node:assert/strict";
import { guideHit, measure, rulerTicks } from "./measure.ts";

const box = (x: number, y: number, w: number, h: number) => ({ x, y, w, h });

test("containment measures all four inner gaps in either input order", () => {
  const a = box(0, 0, 20, 30), b = box(3, 4, 10, 12);
  const expected = [
    { x1: 0, y1: 10, x2: 3, y2: 10, label: 3 },
    { x1: 13, y1: 10, x2: 20, y2: 10, label: 7 },
    { x1: 8, y1: 0, x2: 8, y2: 4, label: 4 },
    { x1: 8, y1: 16, x2: 8, y2: 30, label: 14 },
  ];
  assert.deepEqual(measure(a, b), expected);
  assert.deepEqual(measure(b, a), expected);
});

test("separated boxes measure nearest edges, with both axes for diagonal gaps", () => {
  const a = box(0, 0, 10, 10);
  assert.deepEqual(measure(a, box(15, 5, 10, 10)), [{ x1: 10, y1: 7.5, x2: 15, y2: 7.5, label: 5 }]);
  assert.deepEqual(measure(a, box(15, 16, 10, 10)), [
    { x1: 10, y1: 10, x2: 15, y2: 10, label: 5 },
    { x1: 15, y1: 10, x2: 15, y2: 16, label: 6 },
  ]);
  assert.deepEqual(measure(a, box(15, -16, 10, 10)).map((line) => line.label), [5, 6]);
});

test("overlap measures intersection extents and touching edges measure zero", () => {
  const a = box(0, 0, 10, 10);
  assert.deepEqual(measure(a, box(7, 6, 10, 10)).map((line) => line.label), [3, 4]);
  assert.equal(measure(a, box(10, 2, 10, 10))[0].label, 0);
});

test("rulers align across zero, scale major steps and omit minor labels", () => {
  const ticks = rulerTicks(-120, 120, 1);
  assert.deepEqual(ticks.filter((tick) => tick.major).map((tick) => tick.label), ["-100", "0", "100"]);
  assert.equal(ticks.find((tick) => tick.at === 20)?.label, undefined);
  for (const zoom of [0.25, 0.6, 1, 3, 200]) {
    const majors = rulerTicks(0, 500, zoom).filter((tick) => tick.major);
    assert.ok((majors[1].at - majors[0].at) * zoom >= 60 - 1e-9);
  }
  assert.deepEqual(rulerTicks(0, 10, 0), []);
});

test("guide hits choose the closest guide on the requested axis", () => {
  const guides = [{ axis: "x", at: 2 }, { axis: "y", at: 5 }, { axis: "x", at: 6 }] as const;
  assert.equal(guideHit(guides, "x", 5, 3), guides[2]);
  assert.equal(guideHit(guides, "x", 5, 0.5), null);
  assert.equal(guideHit(guides, "y", 5, 0), guides[1]);
});
