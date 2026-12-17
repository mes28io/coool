import { test } from "node:test";
import assert from "node:assert/strict";
import { absOf, applyChange, css, drawList, fontOf, nameOf, relOf, subtree, within, wrapText } from "./doc.ts";
import type { Doc } from "./types.ts";

const doc: Doc = {
  format: "coool-design",
  version: 1,
  pages: [{ id: "page-1", name: "Page 1", children: ["home", "loose"] }],
  styles: { colors: [{ id: "primary", name: "Primary", value: "#2F6BFF80" }], text: [{ id: "title", name: "Title", font: { size: 28, weight: 700 } }] },
  nodes: {
    home: { type: "frame", parent: "page-1", x: 100, y: 50, w: 402, h: 874, fills: ["#FFFFFF"], children: ["card"] },
    card: { type: "frame", parent: "home", x: 24, y: 24, w: 200, h: 100, fills: ["@primary"], children: ["t"], visible: false },
    t: { type: "text", parent: "card", x: 8, y: 8, w: 50, h: 20, text: "Hi", textStyle: "title", font: { weight: 500 } },
    loose: { type: "rect", parent: "page-1", x: 0, y: 0, w: 10, h: 10 },
  },
};

test("absolute boxes and the tree", () => {
  assert.deepEqual(absOf(doc, "t"), { x: 132, y: 82 });
  assert.deepEqual(subtree(doc, "home"), ["home", "card", "t"]);
  assert.ok(within(doc, "t", "home") && !within(doc, "home", "t"));
});

test("the draw list is in paint order with clips and hidden ancestors", () => {
  const l = drawList(doc, "page-1");
  assert.deepEqual(l.map((i) => i.id), ["home", "card", "t", "loose"]);
  const t = l[2];
  assert.equal(t.hidden, true, "under a hidden frame");
  assert.deepEqual(t.clip, { x: 124, y: 74, w: 200, h: 100 }, "clipped by both frames");
  assert.equal(l[3].clip, null);
});

test("paints and fonts resolve through styles", () => {
  assert.equal(css(doc, "@primary"), "rgba(47, 107, 255, 0.502)");
  assert.equal(css(doc, "#ABC"), "#ABC");
  const f = fontOf(doc, doc.nodes.t);
  assert.deepEqual([f.size, f.weight, f.lineHeight, f.family], [28, 500, 35, "system-ui"]);
});

test("a change replaces and removes nodes", () => {
  const d = applyChange(doc, { nodes: { loose: null, t: { ...doc.nodes.t, text: "Yo" } } });
  assert.equal(d.nodes.loose, undefined);
  assert.equal(d.nodes.t.text, "Yo");
  assert.equal(d.nodes.home, doc.nodes.home, "untouched nodes keep their objects");
});

test("text wraps by measured width", () => {
  const m = (s: string) => s.length * 10;
  assert.deepEqual(wrapText("one two three", 70, m), ["one two", "three"]);
  assert.deepEqual(wrapText("a\nb", null, m), ["a", "b"]);
});

test("file names", () => {
  assert.equal(relOf("Home Screen"), "design/home-screen.coool-design.json");
  assert.equal(relOf("../../etc"), "design/etc.coool-design.json");
  assert.equal(nameOf("design/home.coool-design.json"), "home");
});
