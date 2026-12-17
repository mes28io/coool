import assert from "node:assert/strict";
import test from "node:test";
import { easeOutCubic, expandToSubtrees, frameOverrides, FADE_MS, GLIDE_MS, liveAnims, overrideAt, planAnims, startAnims } from "./animIn.ts";
import type { DNode, Doc } from "./types.ts";

const node = (o: Partial<DNode> & { parent: string }): DNode => ({ type: "rect", x: 0, y: 0, w: 10, h: 10, ...o }) as DNode;
const doc = (nodes: Record<string, DNode>): Doc => ({ format: "coool-design", version: 2, pages: [{ id: "p", name: "P", children: ["a"] }], styles: {}, nodes }) as unknown as Doc;

test("ease-out cubic", () => {
  assert.equal(easeOutCubic(0), 0);
  assert.equal(easeOutCubic(1), 1);
  assert.ok(easeOutCubic(0.5) > 0.8);
  assert.equal(easeOutCubic(2), 1);
});

test("fade in rises 4 screen px over 180 ms", () => {
  const a = { id: "a", kind: "in" as const, t0: 100, dx: 0, dy: 0 };
  const start = overrideAt(a, 100, 2)!;
  assert.equal(start.alpha, 0);
  assert.equal(start.dy, 2);
  const mid = overrideAt(a, 100 + FADE_MS / 2, 1)!;
  assert.ok(mid.alpha > 0.8 && mid.alpha < 1);
  assert.ok(mid.dy > 0 && mid.dy < 1);
  assert.equal(overrideAt(a, 100 + FADE_MS, 1), null);
});

test("glide starts at the old place and settles over 240 ms", () => {
  const a = { id: "a", kind: "glide" as const, t0: 0, dx: -40, dy: 10 };
  assert.deepEqual(overrideAt(a, 0, 1), { alpha: 1, dx: -40, dy: 10 });
  const late = overrideAt(a, GLIDE_MS - 1, 1)!;
  assert.ok(Math.abs(late.dx) < 0.5);
  assert.equal(overrideAt(a, GLIDE_MS, 1), null);
});

test("plans: created and changed fade, moved glide, the rest is left alone", () => {
  const before = doc({
    a: node({ parent: "p", children: ["b"], type: "frame" }),
    b: node({ parent: "a", x: 5, y: 5 }),
  });
  const after = doc({
    ...before.nodes,
    b: { ...before.nodes.b, x: 45 },
    c: node({ parent: "a", x: 0, y: 0 }),
    a: { ...before.nodes.a, children: ["b", "c"] },
  });
  const plan = planAnims(before, after, ["b", "c"], 10, false);
  const byId = Object.fromEntries(plan.map((p) => [p.id, p]));
  assert.equal(byId.c.kind, "in");
  assert.equal(byId.b.kind, "glide");
  assert.equal(byId.b.dx, -40);
  // recoloured only: a fade
  const tint = doc({ ...after.nodes, c: { ...after.nodes.c, fill: "#fff" } as DNode });
  assert.deepEqual(planAnims(after, tint, ["c"], 0, false).map((p) => p.kind), ["in"]);
  // untouched object: nothing
  assert.deepEqual(planAnims(after, after, ["c"], 0, false), []);
});

test("only the outermost touched layer animates; children follow", () => {
  const before = doc({ a: node({ parent: "p", type: "frame" }) });
  const after = doc({ a: node({ parent: "p", type: "frame", children: ["b"] }), b: node({ parent: "a" }) });
  assert.deepEqual(planAnims(before, after, ["a", "b"], 0, false).map((p) => p.id), ["a"]);
});

test("reduced motion, no before, and bulk steps animate nothing", () => {
  const after = doc({ a: node({ parent: "p" }) });
  assert.deepEqual(planAnims(doc({}), after, ["a"], 0, true), []);
  assert.deepEqual(planAnims(null, after, ["a"], 0, false), []);
  const many = doc(Object.fromEntries(Array.from({ length: 400 }, (_, i) => [`n${i}`, node({ parent: "p" })])));
  assert.deepEqual(planAnims(doc({}), many, Object.keys(many.nodes), 0, false), []);
});

test("overrides expand over a subtree in paint order", () => {
  const roots = new Map([["a", { alpha: 0.5, dx: 0, dy: 1 }]]);
  const items = [{ id: "x", depth: 0 }, { id: "a", depth: 0 }, { id: "b", depth: 1 }, { id: "c", depth: 2 }, { id: "d", depth: 0 }];
  assert.deepEqual([...expandToSubtrees(items, roots).keys()], ["a", "b", "c"]);
});

test("frame overrides drop finished animations; the registry counts what started", () => {
  const anims = [{ id: "a", kind: "in" as const, t0: 0, dx: 0, dy: 0 }, { id: "b", kind: "glide" as const, t0: 0, dx: 5, dy: 0 }];
  const r = frameOverrides(anims, FADE_MS + 10, 1);
  assert.deepEqual([...r.map.keys()], ["b"]);
  assert.equal(r.live, true);
  assert.equal(frameOverrides(anims, 1000, 1).live, false);
  const g = globalThis as unknown as { window?: { __designAnim?: { started: number; batches: number; active: number } } };
  g.window = {};
  startAnims("/x.coool-design.json", anims);
  assert.equal(g.window.__designAnim?.started, 2);
  assert.equal(g.window.__designAnim?.batches, 1);
  assert.equal(liveAnims("/x.coool-design.json", 1000).length, 0);
  delete g.window;
});
