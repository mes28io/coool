import assert from "node:assert/strict";
import { test } from "node:test";
import { CELL_GAP, CELL_H, chipsOf, colourOf, FAILED, field, layoutCells, lit, PALETTE, step, widthFor, wordsOf, free, type WallTool } from "./wallRules.ts";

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
  assert.ok(on.length > 0 && on.every((c) => c.a > 0 && c.pick >= 0 && c.pick < 1));
  // Nearly all are fully in; the few a ribbon just reached are still fading in.
  assert.ok(on.filter((c) => c.a > 0.9).length / on.length > 0.85);
  let any = true;
  for (let i = 0; i < 120 && any; i++) any = step(cells, (t += 1 / 30), 1 / 30, 0);
  assert.equal(any, false);
  assert.ok(cells.every((c) => c.a === 0));
});

const tool = (name: string, input: unknown = {}, o: Partial<WallTool> = {}): WallTool => ({ name, input, ok: true, ts: 0, ...o });

test("a word keeps its colour, and words differ", () => {
  assert.equal(colourOf("Read"), colourOf("Read"));
  assert.ok(PALETTE.includes(colourOf("api.rs")));
  assert.ok(new Set(["Read", "Grep", "Edit", "Bash", "Write", "cargo", "api.rs", "git"].map(colourOf)).size >= 3);
  assert.ok(!PALETTE.includes(FAILED));
});

test("a tool call's words are its name and what it touched, never arguments or contents", () => {
  assert.deepEqual(wordsOf(tool("Read", { file_path: "/Users/someone/secret-project/src/api.rs" })), ["Read", "api.rs"]);
  assert.deepEqual(wordsOf(tool("Bash", { command: "cd app && cargo test --features token=abc123" })), ["Bash", "cargo"]);
  assert.deepEqual(wordsOf(tool("Bash", { command: "API_KEY=xyz ./deploy.sh" })), ["Bash", "API_KEY"]);
  assert.deepEqual(wordsOf(tool("mcp__coool-device__browser_navigate", { url: "https://example.com/?t=1" })), ["browser_…"]);
  assert.deepEqual(wordsOf(tool("Write", { file_path: "a-very-long-file-name.tsx", content: "secret" })), ["Write", "a-very-l…"]);
});

test("chips come from the latest tool calls, the newest counted twice; none yet is one plain chip", () => {
  assert.deepEqual(chipsOf([]), [{ col: PALETTE[0], label: "" }]);
  assert.ok(chipsOf([tool("Bash", { command: "cargo test" }, { ok: false })]).every((c) => c.col === FAILED));
  assert.ok(chipsOf([tool("Bash", { command: "cargo test" }, { ok: false, stopped: true })]).every((c) => c.col !== FAILED), "stopped is not failed");
  const tools = Array.from({ length: 30 }, (_, i) => tool(i % 2 ? "Edit" : "Read", { file_path: `f${i}.rs` }));
  const chips = chipsOf(tools);
  assert.ok(!chips.some((c) => c.label === "f10.rs"), "older than the last 14 is left out");
  assert.equal(chips.filter((c) => c.label === "f29.rs").length, 2);
  assert.equal(chips.filter((c) => c.label === "f17.rs").length, 1);
});

test("ribbons are thin for a quiet agent and thick, up to a limit, for a busy one", () => {
  assert.ok(widthFor(0) < widthFor(5) && widthFor(5) < widthFor(10));
  assert.equal(widthFor(10), widthFor(100));
  assert.ok(widthFor(100) <= 0.46);
});

test("only cells clear of the text carry a word", () => {
  const box = { left: 200, right: 900, bottom: 400 };
  assert.equal(free(500, 200, 40, box), false, "behind the text");
  assert.equal(free(500, 420, 40, box), true, "under the last line");
  assert.equal(free(100, 200, 40, box), true, "left of the column");
  assert.equal(free(180, 200, 40, box), false, "reaching into the column");
  assert.equal(free(920, 200, 40, box), true, "right of the column");
  assert.equal(free(500, 420, 40, null), false, "text not measured yet");
});
