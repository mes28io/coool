import assert from "node:assert/strict";
import test from "node:test";
import { easeOutCubic, expandToSubtrees, frameOverrides, FADE_MS, GLIDE_MS, liveAnims, MAX_ANIMS, MAX_STOPS, overrideAt, planAnims, planReveal, QUICK_SPREAD_MS, SPREAD_MS, startAnims, STEP_MS, waitingIds } from "./animIn.ts";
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

test("plans: a frame that gains a layer and grows with it doesn't flash or jump", () => {
  const before = doc({ a: node({ parent: "p", children: ["b"], type: "frame", h: 100 }), b: node({ parent: "a" }) });
  const grown = { ...before.nodes.a, children: ["b", "c"], h: 160 };
  const after = doc({ ...before.nodes, a: grown, c: node({ parent: "a", y: 60 }) });
  assert.deepEqual(planAnims(before, after, ["a", "c"], 0, false), []);
  assert.deepEqual(planReveal(before, after, ["a", "c"], 0, false, false).anims, [{ id: "c", kind: "in", t0: 0, dx: 0, dy: 0 }]);
  // Its own colour changed with it: it fades in as before; and one that also moved glides from its old corner.
  assert.equal(planAnims(before, doc({ ...after.nodes, a: { ...grown, radius: 8 } }), ["a"], 0, false)[0].kind, "in");
  assert.deepEqual(planAnims(before, doc({ ...after.nodes, a: { ...grown, x: 30 } }), ["a"], 0, false), [{ id: "a", kind: "glide", t0: 0, dx: -30, dy: 0 }]);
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

/** A frame `f` holding `n` rects, on page `p`. */
const built = (n: number) => {
  const kids = Array.from({ length: n }, (_, i) => `k${i}`);
  const d = doc({ f: node({ parent: "p", type: "frame", children: kids }), ...Object.fromEntries(kids.map((k) => [k, node({ parent: "f" })])) });
  d.pages[0].children = ["f"];
  return { d, ids: ["f", ...kids] };
};
const empty = () => doc({});

test("reveal: every new layer lands in paint order, parents first", () => {
  const { d, ids } = built(3);
  // the ids as they come don't decide the order
  const { anims, stops } = planReveal(empty(), d, [...ids].reverse(), 1000, false, false);
  assert.deepEqual(anims.map((a) => [a.id, a.kind, a.t0]), [["f", "in", 1000], ["k0", "in", 1000 + STEP_MS], ["k1", "in", 1000 + 2 * STEP_MS], ["k2", "in", 1000 + 3 * STEP_MS]]);
  assert.deepEqual(stops, anims.map((a) => ({ id: a.id, at: a.t0 })));
});

test("reveal: the spread is capped, shorter for a drafted step", () => {
  const { d, ids } = built(100);
  for (const [quick, cap] of [[false, SPREAD_MS], [true, QUICK_SPREAD_MS]] as const) {
    const { anims, stops } = planReveal(empty(), d, ids, 0, false, quick);
    assert.equal(anims.length, 101);
    assert.ok(Math.abs(anims[100].t0 - cap) < 1e-6);
    assert.ok(anims.every((a, i) => !i || a.t0 > anims[i - 1].t0));
    assert.equal(stops.length, MAX_STOPS);
    assert.equal(stops[0].id, "f");
    assert.deepEqual(stops[MAX_STOPS - 1], { id: "k99", at: anims[100].t0 });
    assert.ok(stops.every((s, i) => !i || s.at > stops[i - 1].at));
  }
});

test("reveal: past the limit only the outermost new layers are staggered", () => {
  const { d, ids } = built(MAX_ANIMS);
  assert.deepEqual(planReveal(empty(), d, ids, 0, false, false).anims.map((a) => a.id), ["f"]);
  const flat = built(MAX_ANIMS + 1);
  const bulk = planReveal(flat.d, doc({ ...flat.d.nodes }), [], 0, false, false);
  assert.deepEqual(bulk, { anims: [], stops: [] });
});

test("reveal: what changed or moved goes at once and shares its stop with the first new layer", () => {
  const before = built(2).d;
  const next = built(3);
  const after = doc({ ...before.nodes, k0: { ...before.nodes.k0, x: 30 }, k1: { ...before.nodes.k1, fill: "#fff" } as DNode, k2: next.d.nodes.k2, f: { ...before.nodes.f, children: ["k0", "k1", "k2"] } });
  after.pages[0].children = ["f"];
  const { anims, stops } = planReveal(before, after, ["k0", "k1", "k2"], 5, false, false);
  assert.deepEqual(anims.map((a) => [a.id, a.kind, a.t0]), [["k0", "glide", 5], ["k1", "in", 5], ["k2", "in", 5]]);
  assert.deepEqual(stops, [{ id: "k2", at: 5 }]);
});

test("reveal: reduced motion or no before stops once, at the last layer", () => {
  const { d, ids } = built(2);
  const one = { anims: [], stops: [{ id: "k1", at: 7 }] };
  assert.deepEqual(planReveal(empty(), d, ids, 7, true, false), one);
  assert.deepEqual(planReveal(null, d, [...ids, "gone"], 7, false, false), one);
});

test("a layer waiting its turn is hidden, and kept until it ends", () => {
  const a = { id: "a", kind: "in" as const, t0: 500, dx: 0, dy: 0 };
  assert.deepEqual(overrideAt(a, 0, 1), { alpha: 0, dx: 0, dy: 4 });
  startAnims("/w", [a]);
  assert.equal(liveAnims("/w", 0).length, 1);
  assert.equal(liveAnims("/w", 500 + FADE_MS - 1).length, 1);
  assert.equal(liveAnims("/w", 500 + FADE_MS).length, 0);
});

test("a newer animation of a layer replaces the waiting one", () => {
  const old = { id: "a", kind: "in" as const, t0: 900, dx: 0, dy: 0 };
  startAnims("/r", [old, { ...old, id: "b" }]);
  startAnims("/r", [{ ...old, t0: 100 }]);
  assert.deepEqual(liveAnims("/r", 0).map((x) => [x.id, x.t0]), [["b", 900], ["a", 100]]);
  liveAnims("/r", 5000);
});

test("a layer's own animation composes with its parent's", () => {
  const roots = new Map([["a", { alpha: 0.5, dx: 2, dy: 1 }], ["b", { alpha: 0.5, dx: 1, dy: 1 }]]);
  const items = [{ id: "a", depth: 0 }, { id: "b", depth: 1 }, { id: "c", depth: 2 }, { id: "d", depth: 1 }, { id: "e", depth: 0 }];
  const out = expandToSubtrees(items, roots);
  assert.deepEqual(out.get("b"), { alpha: 0.25, dx: 3, dy: 2 });
  assert.deepEqual(out.get("c"), out.get("b"));
  assert.deepEqual(out.get("d"), roots.get("a"));
  assert.equal(out.has("e"), false);
  // not shown yet: nothing inside shows either
  assert.equal(expandToSubtrees(items, new Map([["a", { alpha: 0, dx: 0, dy: 4 }], ["b", { alpha: 1, dx: 0, dy: 0 }]])).get("c")!.alpha, 0);
});

test("layers still waiting their turn are told apart from those that show", () => {
  startAnims("/wait", [
    { id: "a", kind: "in", t0: 100, dx: 0, dy: 0 },
    { id: "b", kind: "in", t0: 300, dx: 0, dy: 0 },
    { id: "c", kind: "glide", t0: 300, dx: 5, dy: 0 },
  ]);
  assert.deepEqual([...waitingIds("/wait", 200)], ["b"]);
  assert.equal(waitingIds("/wait", 300).size, 0);
  assert.equal(waitingIds("/none", 0).size, 0);
});
