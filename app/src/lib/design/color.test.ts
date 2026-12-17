import assert from "node:assert/strict";
import { test } from "node:test";
import { contrastText, docColors, formatColor, hexToHsv, hsvToHex, mixColors, normalizeHex, opaque, parseColor, rgbToHsv, hsvToRgb, startEyedropper, onEyedropperRequest, eyedropperActive, withAlpha } from "./color.ts";
import type { Doc } from "./types.ts";

test("parse and format hex", () => {
  assert.deepEqual(parseColor("#fff"), { r: 255, g: 255, b: 255, a: 1 });
  assert.deepEqual(parseColor("2F6BFF"), { r: 47, g: 107, b: 255, a: 1 });
  assert.equal(parseColor("#12")?.r, undefined);
  assert.equal(parseColor("@primary"), null);
  assert.equal(formatColor({ r: 47, g: 107, b: 255, a: 1 }), "#2F6BFF");
  assert.equal(formatColor({ r: 0, g: 0, b: 0, a: 0.5 }), "#00000080");
  assert.equal(normalizeHex("abc"), "#AABBCC");
  assert.equal(normalizeHex("#aabbcc80"), "#AABBCC80");
  assert.equal(normalizeHex("nope"), null);
});

test("hsv round trip", () => {
  for (const hex of ["#FF0000", "#00FF00", "#0000FF", "#2F6BFF", "#808080", "#000000", "#FFFFFF", "#12AB9C"]) {
    const h = hexToHsv(hex)!;
    assert.equal(hsvToHex(h), hex);
  }
  assert.deepEqual(rgbToHsv({ r: 255, g: 0, b: 0, a: 1 }), { h: 0, s: 1, v: 1, a: 1 });
  assert.deepEqual(hsvToRgb({ h: 120, s: 1, v: 1, a: 0.5 }), { r: 0, g: 255, b: 0, a: 0.5 });
  assert.equal(hsvToHex({ h: 240, s: 1, v: 1, a: 0.5 }), "#0000FF80");
});

test("alpha helpers", () => {
  assert.equal(withAlpha("#FF0000", 0.5), "#FF000080");
  assert.equal(withAlpha("#FF000080", 1), "#FF0000");
  assert.equal(opaque("#FF000080"), "#FF0000");
  assert.equal(mixColors("#000000", "#FFFFFF", 0.5), "#808080");
});

test("readable text on a swatch", () => {
  assert.equal(contrastText("#FFFFFF"), "#000000");
  assert.equal(contrastText("#000000"), "#FFFFFF");
  assert.equal(contrastText("#2F6BFF"), "#FFFFFF");
  assert.equal(contrastText("#FFE066"), "#000000");
  assert.equal(contrastText("#00000000"), "#000000");
});

test("document colours, most used first", () => {
  const n = (o: object) => ({ type: "rect", parent: "p", x: 0, y: 0, w: 1, h: 1, ...o });
  const doc = {
    format: "coool-design", version: 2, pages: [], styles: {},
    nodes: {
      a: n({ fills: ["#ff0000", { type: "linear", stops: [{ at: 0, color: "#00FF00" }, { at: 1, color: "#FF0000" }] }], strokes: [{ color: "#00ff00", width: 1 }] }),
      b: n({ fills: ["#FF0000", "@primary", "$brand", { type: "solid", color: "#111", visible: false }], effects: [{ type: "drop-shadow", color: "#00000040" }] }),
      c: n({ fills: ["#0000FF"] }),
    },
  } as unknown as Doc;
  assert.deepEqual(docColors(doc), [
    { color: "#FF0000", count: 3 },
    { color: "#00FF00", count: 2 },
    { color: "#00000040", count: 1 },
    { color: "#0000FF", count: 1 },
  ]);
});

test("eyedropper without the platform's goes to the canvas", () => {
  assert.equal(startEyedropper(() => {}), false);
  let served: ((h: string | null) => void) | null = null;
  const off = onEyedropperRequest((cb) => (served = cb));
  let got: string | null | undefined;
  assert.equal(startEyedropper((h) => (got = h)), true);
  assert.equal(eyedropperActive(), true);
  served!("#abc");
  assert.equal(got, "#AABBCC");
  assert.equal(eyedropperActive(), false);
  off();
});
