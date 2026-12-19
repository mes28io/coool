import assert from "node:assert/strict";
import { test } from "node:test";
import {
  addStop, applyRunStyle, arrowDelta, bindableProps, colorAtStop, convertPaint, cpIndex, dashKind, dashPreset, evalNumber, filterFamilies, instanceProps, layoutToMatrix, matrixToLayout, moveStop,
  normalizeRuns, rangeFont, removeStop, reorder, rotateHandles, scrubValue, shiftRuns, sortFamilies, styleOptions, variantOptions, uniqueId,
} from "./inspectorRules.ts";
import type { DNode, Doc, FontFamily, Run } from "./types.ts";

test("number expressions", () => {
  assert.equal(evalNumber("12"), 12);
  assert.equal(evalNumber("12*2"), 24);
  assert.equal(evalNumber("(4+4)/2"), 4);
  assert.equal(evalNumber("+8", 10), 18);
  assert.equal(evalNumber("*2", 10), 20);
  assert.equal(evalNumber("/4", 10), 2.5);
  assert.equal(evalNumber("-3", 10), -3);
  assert.equal(evalNumber("10 - 3"), 7);
  assert.equal(evalNumber("12px"), 12);
  assert.equal(evalNumber("1,5"), 1.5);
  assert.equal(evalNumber("2*-3"), -6);
  assert.equal(evalNumber("abc"), null);
  assert.equal(evalNumber("1/0"), null);
  assert.equal(evalNumber("(1+2"), null);
  assert.equal(evalNumber("1 2"), null);
  assert.equal(evalNumber(""), null);
});

test("scrubbing and arrows", () => {
  assert.equal(scrubValue(10, 5, 1, {}), 15);
  assert.equal(scrubValue(10, 5, 1, { shift: true }), 60);
  assert.equal(scrubValue(10, 5, 1, { alt: true }), 10.5);
  assert.equal(scrubValue(0.3, 1, 0.1, { alt: true }), 0.31);
  assert.equal(scrubValue(5, -20, 1, {}, 0), 0);
  assert.equal(arrowDelta(true, 1, {}), 1);
  assert.equal(arrowDelta(false, 1, { shift: true }), -10);
  assert.equal(arrowDelta(true, 1, { alt: true }), 0.1);
});

test("small list helpers", () => {
  assert.deepEqual(reorder([1, 2, 3, 4], 0, 2), [2, 3, 1, 4]);
  assert.deepEqual(reorder([1, 2, 3], 2, 0), [3, 1, 2]);
  assert.deepEqual(uniqueId("effect", ["effect-1", "effect-3"]), { id: "effect-2", n: 2 });
});

const bold = { weight: 700 };
const R = (start: number, end: number, extra: object = {}): Run => ({ start, end, ...extra });

test("a range style splits the run it lands in", () => {
  const out = applyRunStyle("hello world", undefined, 0, 5, { font: bold });
  assert.deepEqual(out, [R(0, 5, { font: bold })]);
  const inner = applyRunStyle("hello world", out, 1, 3, { font: { weight: 400 } });
  assert.deepEqual(inner, [R(0, 1, { font: bold }), R(1, 3, { font: { weight: 400 } }), R(3, 5, { font: bold })]);
});

test("equal neighbours rejoin and empty styles vanish", () => {
  let runs = applyRunStyle("abcdef", undefined, 0, 2, { font: bold });
  runs = applyRunStyle("abcdef", runs, 2, 4, { font: bold });
  assert.deepEqual(runs, [R(0, 4, { font: bold })]);
  runs = applyRunStyle("abcdef", runs, 0, 4, { font: { weight: null } });
  assert.deepEqual(runs, []);
});

test("a patch merges into what a range already has", () => {
  const a = applyRunStyle("abcdef", undefined, 0, 3, { font: bold });
  const b = applyRunStyle("abcdef", a, 2, 5, { font: { italic: true }, fills: ["#FF0000"] });
  assert.deepEqual(b, [
    R(0, 2, { font: bold }),
    R(2, 3, { font: { weight: 700, italic: true }, fills: ["#FF0000"] }),
    R(3, 5, { font: { italic: true }, fills: ["#FF0000"] }),
  ]);
  const c = applyRunStyle("abcdef", b, 0, 6, { fills: null });
  assert.deepEqual(c, [R(0, 3, { font: bold }).start === 0 ? R(0, 2, { font: bold }) : R(0, 0), R(2, 3, { font: { weight: 700, italic: true } }), R(3, 5, { font: { italic: true } })]);
});

test("runs stay sorted, non-overlapping and inside the text", () => {
  const messy: Run[] = [R(4, 9, { font: { size: 20 } }), R(0, 6, { font: bold }), R(8, 99, { font: { italic: true } })];
  const out = normalizeRuns(10, messy);
  let end = 0;
  for (const r of out) {
    assert.ok(r.start >= end && r.end > r.start && r.end <= 10);
    end = r.end;
  }
  const after = applyRunStyle("0123456789", messy, 5, 7, { font: { size: 12 } });
  end = 0;
  for (const r of after) {
    assert.ok(r.start >= end && r.end <= 10);
    end = r.end;
  }
  assert.deepEqual(applyRunStyle("abc", undefined, 2, 2, { font: bold }), []);
  assert.deepEqual(applyRunStyle("abc", undefined, 5, 1, { font: bold }), [R(1, 3, { font: bold })]);
});

test("code points, not UTF-16 units", () => {
  const t = "a😀b";
  assert.equal(cpIndex(t, 3), 2);
  assert.deepEqual(applyRunStyle(t, undefined, 1, 2, { font: bold }), [R(1, 2, { font: bold })]);
});

test("range style reads uniform and mixed values", () => {
  const runs = [R(0, 3, { font: { weight: 700, size: 20 } }), R(3, 6, { font: { weight: 700 } })];
  const r = rangeFont("abcdef", runs, 0, 6);
  assert.equal(r.font.weight, 700);
  assert.deepEqual(r.mixed, ["size"]);
  assert.equal(rangeFont("abcdef", runs, 0, 3).font.size, 20);
  assert.deepEqual(rangeFont("abcdef", runs, 4, 6).mixed, []);
  assert.equal(rangeFont("abcdef", runs, 2, 5).font.weight, 700);
});

test("runs follow an edit in the text", () => {
  const runs = [R(6, 11, { font: bold })];
  assert.deepEqual(shiftRuns("hello world", "hey hello world", runs), [R(10, 15, { font: bold })]);
  assert.deepEqual(shiftRuns("hello world", "hello brave world", runs), [R(12, 17, { font: bold })]);
  assert.deepEqual(shiftRuns("hello world", "hello", runs), []);
  assert.deepEqual(shiftRuns("hello world", "hello wide world", [R(0, 11, { font: bold })]), [R(0, 16, { font: bold })]);
  assert.deepEqual(shiftRuns("abc", "abc", [R(0, 2, { font: bold })]), [R(0, 2, { font: bold })]);
});

test("gradient stops", () => {
  const s = [{ at: 0, color: "#000000" }, { at: 1, color: "#FFFFFF" }];
  assert.equal(colorAtStop(s, 0.5), "#808080");
  const a = addStop(s, 0.5);
  assert.deepEqual(a.map((x) => x.at), [0, 0.5, 1]);
  assert.equal(a[1].color, "#808080");
  assert.deepEqual(moveStop(a, 1, 2)[1].at, 1);
  assert.equal(removeStop(a, 1).length, 2);
  assert.equal(removeStop(s, 0).length, 2);
  assert.deepEqual(rotateHandles([0.5, 0], [0.5, 1], "linear"), { from: [1, 0.5], to: [0, 0.5] });
  const r4 = rotateHandles(rotateHandles(rotateHandles(rotateHandles([0.5, 0], [0.5, 1], "linear").from, [0, 0], "linear").from, [0, 0], "linear").from, [0, 0], "linear").from;
  assert.deepEqual(r4, [0.5, 0]);
});

test("paint type switches keep what carries over", () => {
  const g = convertPaint("#FF0000", "linear");
  assert.equal(g.type, "linear");
  assert.equal(g.stops?.[0].color, "#FF0000");
  assert.deepEqual([g.from, g.to], [[0.5, 0], [0.5, 1]]);
  assert.equal(convertPaint(g, "solid").color, "#FF0000");
  const rad = convertPaint(g, "radial");
  assert.deepEqual(rad.stops, g.stops);
  assert.equal(convertPaint({ type: "solid", color: "#00F", opacity: 0.5 }, "image").opacity, 0.5);
});

const fams: FontFamily[] = [
  { family: "Zed", styles: [] },
  { family: "Inter", styles: [{ name: "Bold", postscript: "Inter-Bold", weight: 700, italic: false }, { name: "Regular", postscript: "Inter-Regular", weight: 400, italic: false }, { name: "Regular", postscript: "Inter-Regular2", weight: 400, italic: false }, { name: "Italic", postscript: "Inter-It", weight: 400, italic: true }] },
  { family: "system-ui", styles: [] },
];
test("font lists", () => {
  assert.deepEqual(sortFamilies(fams).map((f) => f.family), ["system-ui", "Inter", "Zed"]);
  assert.deepEqual(filterFamilies(sortFamilies(fams), "sys").map((f) => f.family), ["system-ui"]);
  assert.deepEqual(filterFamilies(sortFamilies(fams), "in").map((f) => f.family), ["system-ui", "Inter"].filter((f) => f !== "system-ui"));
  assert.deepEqual(styleOptions(fams[1]).map((s) => [s.weight, s.italic]), [[400, false], [400, true], [700, false]]);
  assert.equal(styleOptions(undefined).length, 6);
});

test("dash presets", () => {
  assert.equal(dashKind(undefined, 1), "solid");
  assert.equal(dashKind([4, 4], 1), "dashed");
  assert.equal(dashKind([2, 2], 2), "custom");
  assert.equal(dashKind(dashPreset("dotted", 2), 2), "dotted");
  assert.equal(dashPreset("solid", 1), undefined);
});

test("alignment matrix", () => {
  assert.deepEqual(matrixToLayout("row", 2, 0, "start"), { justify: "end", align: "start" });
  assert.deepEqual(matrixToLayout("column", 2, 0, "start"), { justify: "start", align: "end" });
  assert.deepEqual(matrixToLayout("row", 1, 1, "between"), { justify: "between", align: "center" });
  assert.deepEqual(layoutToMatrix("row", "end", "center"), { col: 1, row: 2 });
  assert.deepEqual(layoutToMatrix("column", "end", "center"), { col: 2, row: 1 });
});

const node = (o: object) => ({ type: "component", parent: "root", x: 0, y: 0, w: 1, h: 1, ...o });
const doc = {
  format: "coool-design", version: 2, pages: [{ id: "root", name: "P", children: ["set"] }], styles: {},
  nodes: {
    set: node({ type: "variants", children: ["m1", "m2"], props: { Label: { type: "text", default: "Go" } } }),
    m1: node({ parent: "set", variant: { Size: "sm", State: "idle" }, children: ["t"], props: { Icon: { type: "boolean", default: true } } }),
    m2: node({ parent: "set", variant: { Size: "lg", State: "idle" } }),
    t: node({ type: "text", parent: "m1" }),
    i: node({ type: "instance", component: "m1", props: { Size: "lg", Label: "Buy" } }),
  },
} as unknown as Doc;

test("component properties", () => {
  assert.deepEqual(variantOptions(doc, "set"), { Size: ["sm", "lg"], State: ["idle"] });
  const rows = instanceProps(doc, doc.nodes.i);
  assert.deepEqual(rows.map((r) => [r.name, r.type, r.value, r.isDefault]), [
    ["Size", "variant", "lg", false],
    ["State", "variant", "idle", true],
    ["Label", "text", "Buy", false],
    ["Icon", "boolean", true, true],
  ]);
  assert.deepEqual(bindableProps(doc, "t", "text"), ["Label"]);
  assert.deepEqual(bindableProps(doc, "t", "visible"), ["Icon"]);
  assert.deepEqual(bindableProps(doc, "t", "component"), []);
});

import { addVariantProp, duplicateMember, freeVariantName, renameVariantProp, setVariantValue, variantSetOf } from "./inspectorRules.ts";

const vdoc = (): Doc => {
  const m = (id: string, v: Record<string, string>): [string, DNode] => [id, { type: "component", parent: "set", x: 0, y: 0, w: 10, h: 10, name: id, variant: v } as DNode];
  return {
    format: "coool-design", version: 2, pages: [{ id: "p", name: "P", children: ["set"] }], styles: {},
    nodes: { set: { type: "variants", parent: "p", x: 0, y: 0, w: 100, h: 100, children: ["a", "b", "c"] } as DNode, ...Object.fromEntries([m("a", { Size: "sm", State: "idle" }), m("b", { Size: "lg", State: "idle" }), m("c", { Size: "sm", State: "hover" })]) },
  } as Doc;
};

test("variant edit: a value change is one update op; same value is a no-op", () => {
  const d = vdoc();
  assert.equal(variantSetOf(d, "a"), "set");
  assert.deepEqual(setVariantValue(d, "a", "Size", "md"), { ok: true, ops: [{ op: "update", id: "a", variant: { Size: "md" } }] });
  assert.deepEqual(setVariantValue(d, "a", "Size", "sm"), { ok: true, ops: [] });
});

test("variant edit: refuses empty values and combos another member has", () => {
  const d = vdoc();
  assert.equal(setVariantValue(d, "a", "Size", "  ").ok, false);
  const r = setVariantValue(d, "a", "Size", "lg");
  assert.equal(r.ok, false);
  assert.match(!r.ok ? r.error : "", /b already has/);
  assert.equal(duplicateMember(d, "set", { Size: "sm", State: "hover" }, "a"), "c");
  assert.equal(duplicateMember(d, "set", { State: "hover", Size: "sm" }, "c"), null);
});

test("variant edit: rename and add a property across the set", () => {
  const d = vdoc();
  const r = renameVariantProp(d, "set", "State", "Mode");
  assert.ok(r.ok && r.ops.length === 3);
  assert.deepEqual(r.ok && r.ops[0], { op: "update", id: "a", variant: { State: null, Mode: "idle" } });
  assert.equal(renameVariantProp(d, "set", "State", "Size").ok, false);
  assert.equal(renameVariantProp(d, "set", "State", "").ok, false);
  const a = addVariantProp(d, "set", "Theme", "Light");
  assert.ok(a.ok && a.ops.length === 3 && (a.ops[1] as { variant: object }).variant["Theme" as never] === "Light");
  assert.equal(addVariantProp(d, "set", "Size", "x").ok, false);
  assert.equal(addVariantProp(d, "set", "Theme", "").ok, false);
  assert.equal(freeVariantName(d, "set"), "Property");
  assert.equal(freeVariantName(d, "set", "Size"), "Size 2");
});

test("page background resolves styles and variables", async () => {
  const { pageBackgroundValue } = await import("./inspectorRules.ts");
  const d = {
    styles: { colors: [{ id: "paper", name: "Paper", value: "#F0F1F3" }, { id: "grad", name: "G", value: "nope" }] },
    variables: [{ id: "c", name: "C", modes: [{ id: "m", name: "M" }], vars: [{ id: "bg", name: "bg", type: "color", values: { m: "#112233" } }] }],
    nodes: {}, pages: [],
  } as unknown as Doc;
  assert.equal(pageBackgroundValue(d, "#AABBCCDD"), "#AABBCC");
  assert.equal(pageBackgroundValue(d, "@paper"), "#F0F1F3");
  assert.equal(pageBackgroundValue(d, "$bg"), "#112233");
  assert.equal(pageBackgroundValue(d, null), null);
  assert.equal(pageBackgroundValue(d, "@missing"), undefined);
  assert.equal(pageBackgroundValue(d, "$missing"), undefined);
});
