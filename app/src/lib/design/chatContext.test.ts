import assert from "node:assert/strict";
import { test } from "node:test";
import { buildPreamble, stripPreamble, layerChip, pinChip, pinText, selectionText, withDesignContext } from "./chatContext.ts";

const REL = "design/main.coool-design.json";

test("no file, no preamble; the text goes as typed", () => {
  assert.equal(buildPreamble({ rel: null, selection: [{ id: "a", name: "A" }], pins: [] }), "");
  assert.equal(withDesignContext("  hello ", { rel: null, selection: [], pins: [] }), "hello");
});

test("a file alone names itself", () => {
  assert.equal(buildPreamble({ rel: REL, selection: [], pins: [] }), `[Design mode · ${REL}]`);
});

test("selection and pins read as one line before the text", () => {
  const c = {
    rel: REL,
    selection: [{ id: "card", name: "Card" }, { id: "title", name: "Title" }],
    pins: [{ n: 1, node: "card", x: 0, y: 0, note: "make this bigger" }],
  };
  assert.equal(buildPreamble(c), `[Design mode · ${REL} · selected: [card] "Card", [title] "Title" · pins: #1 on [card] "make this bigger"]`);
  assert.equal(withDesignContext("do it", c), `${buildPreamble(c)}\n\ndo it`);
});

test("pins on the canvas give a point; empty notes are dropped", () => {
  assert.equal(pinText({ n: 2, x: 40.4, y: 12.6 }), "#2 at 40,13");
  assert.equal(pinText({ n: 3, node: "a", x: 0, y: 0, note: "   " }), "#3 on [a]");
});

test("names and notes stay on one line, quotes softened and long ones cut", () => {
  assert.equal(selectionText([{ id: "a", name: 'Say "hi"\nnow' }]), `[a] "Say 'hi' now"`);
  assert.equal(selectionText([{ id: "a", name: "" }]), "[a]");
  const long = pinText({ n: 1, x: 0, y: 0, note: "x".repeat(300) });
  assert.ok(long.length < 140 && long.includes("…"));
});

test("long selections and pin lists are capped with a count", () => {
  const many = Array.from({ length: 11 }, (_, i) => ({ id: `n${i}`, name: `N${i}` }));
  assert.match(selectionText(many), /\+3 more$/);
  const pins = Array.from({ length: 8 }, (_, i) => ({ n: i + 1, x: i, y: i }));
  assert.match(buildPreamble({ rel: REL, selection: [], pins }), /; \+2 more\]$/);
});

test("a page other than the first is named", () => {
  assert.match(buildPreamble({ rel: REL, page: "Onboarding", selection: [], pins: [] }), /page: "Onboarding"/);
});

test("chip labels", () => {
  assert.equal(layerChip(1), "1 layer");
  assert.equal(layerChip(3), "3 layers");
  assert.equal(pinChip(2), "2 pins");
});

test("the preamble is hidden when the turn is shown back", () => {
  const c = { rel: REL, selection: [{ id: "a", name: "A" }], pins: [] };
  assert.equal(stripPreamble(withDesignContext("make it blue", c)), "make it blue");
  assert.equal(stripPreamble("[Design mode is fun]\n\nhi"), "[Design mode is fun]\n\nhi");
});
