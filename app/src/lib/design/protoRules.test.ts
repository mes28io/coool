import { test } from "node:test";
import assert from "node:assert/strict";
import { addLink, brokenLinks, byAreaDesc, curvePath, defaultDestination, fitScale, frameAtPoint, frameOf, isDrag, linkCurve, linksValue, newLink, patchLink, removeLink, stepFrame, topFrames } from "./protoRules.ts";
import type { Doc, DNode } from "./types.ts";

const nd = (type: DNode["type"], parent: string, x: number, y: number, w = 100, h = 100): DNode => ({ type, parent, x, y, w, h });
const doc: Doc = {
  format: "coool-design", version: 2, styles: {},
  pages: [{ id: "p", name: "P", children: ["a", "t", "b", "c"] }],
  nodes: { a: { ...nd("frame", "p", 0, 0), children: ["btn"] }, btn: nd("rect", "a", 10, 10, 40, 20), t: nd("text", "p", 0, 0), b: nd("frame", "p", 300, 0), c: nd("frame", "p", 600, 0) },
};
const page = doc.pages[0];

test("topFrames keeps frames only; frameOf finds the artboard", () => {
  assert.deepEqual(topFrames(doc, page), ["a", "b", "c"]);
  assert.equal(frameOf(doc, "btn"), "a");
  assert.equal(frameOf(doc, "b"), "b");
  assert.equal(frameOf(doc, "t"), null);
});
test("defaultDestination: the next frame, wrapping, never its own", () => {
  assert.equal(defaultDestination(doc, page, "btn"), "b");
  assert.equal(defaultDestination(doc, page, "c"), "a");
  const one: Doc = { ...doc, pages: [{ ...page, children: ["a"] }] };
  assert.equal(defaultDestination(one, one.pages[0], "btn"), null);
});
test("link list edits", () => {
  const l = addLink(undefined, newLink("b"));
  assert.deepEqual(l, [{ trigger: "click", to: "b", transition: "dissolve", duration: 300, easing: "ease-out" }]);
  assert.equal(patchLink(l, 0, { duration: 12_345.6 })[0].duration, 10_000);
  assert.equal(patchLink(l, 0, { duration: -5 })[0].duration, 0);
  assert.equal(patchLink(l, 0, { trigger: "hover" })[0].trigger, "hover");
  assert.equal(linksValue(removeLink(l, 0)), null);
  assert.equal(linksValue(l)?.length, 1);
});
test("brokenLinks flags missing destinations, not back", () => {
  assert.deepEqual(brokenLinks(doc, [newLink("b"), newLink("zz"), { ...newLink("back") }]), [1]);
});
test("linkCurve leaves right and arrives left for a frame to the right", () => {
  const c = linkCurve({ x: 0, y: 0, w: 40, h: 20 }, { x: 300, y: 0, w: 100, h: 100 });
  assert.equal(c.x1, 40);
  assert.equal(c.x2, 300);
  assert.equal(c.y2, 50);
  assert.ok(c.c1x > c.x1 && c.c2x < c.x2);
  assert.match(curvePath(c), /^M40 10 C/);
  const back = linkCurve({ x: 300, y: 0, w: 40, h: 20 }, { x: 0, y: 0, w: 100, h: 100 });
  assert.equal(back.x1, 300);
  assert.equal(back.x2, 100);
  const over = linkCurve({ x: 10, y: 0, w: 40, h: 20 }, { x: 0, y: 200, w: 100, h: 100 });
  assert.ok(over.c1x > 100);
});
test("frameAtPoint is the top-most frame, skipping excluded", () => {
  assert.equal(frameAtPoint(doc, page, 350, 50), "b");
  assert.equal(frameAtPoint(doc, page, 350, 50, "b"), null);
  assert.equal(frameAtPoint(doc, page, 250, 50), null);
});
test("stepFrame clamps at the ends", () => {
  const f = ["a", "b", "c"];
  assert.equal(stepFrame(f, "a", -1), "a");
  assert.equal(stepFrame(f, "a", 1), "b");
  assert.equal(stepFrame(f, "c", 1), "c");
  assert.equal(stepFrame(f, null, 1), "a");
  assert.equal(stepFrame([], "a", 1), null);
});
test("fitScale, hotspot order and the drag threshold", () => {
  assert.equal(fitScale(400, 800, { w: 1000, h: 400 }), 0.5);
  assert.equal(fitScale(10, 10, { w: 1000, h: 1000 }), 4);
  assert.equal(fitScale(0, 10, { w: 10, h: 10 }), 1);
  assert.deepEqual(byAreaDesc([{ box: { x: 0, y: 0, w: 1, h: 1 } }, { box: { x: 0, y: 0, w: 5, h: 5 } }]).map((x) => x.box.w), [5, 1]);
  assert.equal(isDrag(10, 10), false);
  assert.equal(isDrag(20, 20), true);
});
