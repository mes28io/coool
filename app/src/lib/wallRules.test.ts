import assert from "node:assert/strict";
import { test } from "node:test";
import { CELL_GAP, CELL_H, field, layoutCells, lit, PALETTE, step } from "./wallRules.ts";

test("cells stay inside the area and never overlap", () => {
  const cells = layoutCells(900, 500);
  assert.ok(cells.length > 300, String(cells.length));
  for (const c of cells) assert.ok(c.x >= 12 && c.x + c.w <= 900 - 12 && c.y >= 12 && c.y + CELL_H <= 500 - 12);
  const rows = new Map<number, typeof cells>();
  for (const c of cells) rows.set(c.y, [...(rows.get(c.y) ?? []), c]);
  for (const row of rows.values()) for (let i = 1; i < row.length; i++) assert.ok(row[i].x >= row[i - 1].x + row[i - 1].w + CELL_GAP);
  assert.deepEqual(layoutCells(900, 500).map((c) => c.id), cells.map((c) => c.id), "the same area gives the same grid");
});

test("an area too small for a cell has none", () => {
  assert.equal(layoutCells(30, 500).length, 0);
  assert.equal(layoutCells(900, 10).length, 0);
});

test("a ribbon covers part of the wall, never all of it, and none at width 0", () => {
  const cells = layoutCells(1000, 700);
  for (const t of [0, 40, 400, 4000]) {
    const n = cells.filter((c) => lit(c, t, 0.42)).length / cells.length;
    assert.ok(n > 0.08 && n < 0.5, `t=${t}: ${n}`);
    assert.equal(cells.filter((c) => lit(c, t, 0)).length, 0);
  }
});

test("the field moves slowly: a short moment changes few cells", () => {
  const cells = layoutCells(1000, 700);
  const a = cells.map((c) => lit(c, 100, 0.42));
  const b = cells.map((c) => lit(c, 100.5, 0.42));
  const changed = a.filter((v, i) => v !== b[i]).length / cells.length;
  assert.ok(changed < 0.06, String(changed));
  assert.ok(Math.abs(field(10, 10, 5)) <= 2.8);
});

test("cells fade in while lit, fade out after, and the wall reports when nothing shows", () => {
  const cells = layoutCells(600, 400);
  let t = 50;
  for (let i = 0; i < 60; i++) step(cells, (t += 1 / 30), 1 / 30, 0.42);
  const on = cells.filter((c) => c.on);
  assert.ok(on.length > 0 && on.every((c) => c.a > 0 && c.col >= 0 && c.col < PALETTE.length));
  // Nearly all are fully in; the few a ribbon just reached are still fading in.
  assert.ok(on.filter((c) => c.a > 0.9).length / on.length > 0.85);
  let any = true;
  for (let i = 0; i < 120 && any; i++) any = step(cells, (t += 1 / 30), 1 / 30, 0);
  assert.equal(any, false);
  assert.ok(cells.every((c) => c.a === 0));
});
