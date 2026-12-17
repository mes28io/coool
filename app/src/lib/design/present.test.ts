import { test } from "node:test";
import assert from "node:assert/strict";
import { ease, follow, linksAt, startFrame, transitionFrames } from "./present.ts";
import type { Doc, DNode, Link, Page } from "./types.ts";

const link: Link = { to: "second", trigger: "click", transition: "dissolve", duration: 250 };
const page: Page = { id: "page", name: "Page", children: ["first", "second"] };
const node = (type: DNode["type"], parent: string, x: number, y: number): DNode =>
  ({ type, parent, x, y, w: 20, h: 30 });
const doc: Doc = {
  format: "coool-design", version: 2, pages: [page], styles: {},
  nodes: {
    first: { ...node("frame", "page", 100, 200), children: ["group"] },
    second: { ...node("frame", "page", 400, 40), links: [link] },
    group: { ...node("group", "first", 10, 20), children: ["button", "missing"] },
    button: { ...node("rect", "group", 2, 3), links: [link, { ...link, trigger: "hover" }] },
  },
};

test("linked nodes use frame-relative coordinates and retain all triggers", () => {
  assert.deepEqual(linksAt(doc, "first"), [{
    id: "button", box: { x: 12, y: 23, w: 20, h: 30 }, links: doc.nodes.button.links,
  }]);
  assert.deepEqual(linksAt(doc, "missing"), []);
  assert.deepEqual(linksAt(doc, "second")[0].box, { x: 0, y: 0, w: 20, h: 30 });
});

test("start frame honors the explicit top-level choice and falls back in page order", () => {
  assert.equal(startFrame(doc, page), "first");
  assert.equal(startFrame(doc, { ...page, start: "second" }), "second");
  assert.equal(startFrame(doc, { ...page, start: "group" }), "first");
  assert.equal(startFrame(doc, { ...page, children: ["missing"] }), null);
});

test("following links pushes history and back preserves its root", () => {
  const history = ["first"];
  const next = follow(history, link);
  assert.deepEqual(next, ["first", "second"]);
  const back = { ...link, to: "back" };
  assert.deepEqual(follow(next, back), history);
  assert.deepEqual(follow(history, back), history);
  assert.deepEqual(follow([], back), []);
  assert.deepEqual(history, ["first"]);
});

test("instant and dissolve set the expected opacities", () => {
  assert.deepEqual(transitionFrames("instant", 0, 100), { from: { x: 0, opacity: 0 }, to: { x: 0, opacity: 1 } });
  assert.deepEqual(transitionFrames("dissolve", 0.25, 100), { from: { x: 0, opacity: 0.75 }, to: { x: 0, opacity: 0.25 } });
  assert.equal(transitionFrames("dissolve", 2, 100).to.opacity, 1);
});

test("slides leave the original in place and pushes move both frames", () => {
  for (const [transition, sign] of [["slide-left", 1], ["slide-right", -1], ["slide-up", 1], ["slide-down", -1]] as const) {
    assert.deepEqual(transitionFrames(transition, 0.25, 100), {
      from: { x: 0, opacity: 1 }, to: { x: sign * 75, opacity: 1 },
    });
  }
  assert.deepEqual(transitionFrames("push-left", 0.25, 100), { from: { x: -25, opacity: 1 }, to: { x: 75, opacity: 1 } });
  assert.deepEqual(transitionFrames("push-right", 1, 100), { from: { x: 100, opacity: 1 }, to: { x: 0, opacity: 1 } });
});

test("easings have fixed endpoints and the spring overshoots then settles", () => {
  for (const name of ["linear", "ease-in", "ease-out", "ease-in-out", "spring"] as const) {
    assert.equal(ease(name, 0), 0);
    assert.equal(ease(name, 1), 1);
  }
  assert.ok(ease("ease-in", 0.25) < 0.25);
  assert.ok(ease("ease-out", 0.25) > 0.25);
  assert.equal(ease("ease-in-out", 0.5), 0.5);
  assert.ok(ease("spring", 0.25) > 1);
  assert.ok(Math.abs(ease("spring", 0.99) - 1) < 0.001);
});
