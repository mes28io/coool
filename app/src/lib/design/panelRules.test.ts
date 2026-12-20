import { test } from "node:test";
import assert from "node:assert/strict";
import {
  addLabel, boxFromDrag, childSelection, clickSelection, parentSelection, siblingSelection, copyNodes, createOp, dropParent, enterTarget, escapeSelection, fitCamera, insertionLine, layerRows, layoutDropIndex,
  frameAt, marqueeScope, marqueeTargets, newId, parseHex, parseNum, pasteOps, pasteParent, resolveTarget, rowDrop, shared, stackIndex, stepLabel, stepZoom, toPage,
  toScreen, topTarget, touchLabel, zoomAt, zoomLabel,
} from "./panelRules.ts";
import type { Doc } from "./types.ts";

const doc: Doc = {
  format: "coool-design",
  version: 1,
  pages: [{ id: "page-1", name: "Page 1", children: ["home", "loose", "grp"] }],
  styles: {},
  nodes: {
    home: { type: "frame", name: "Home", parent: "page-1", x: 0, y: 0, w: 400, h: 800, fills: ["#FFFFFF"], children: ["card", "title"] },
    card: { type: "frame", name: "Card", parent: "home", x: 20, y: 100, w: 300, h: 200, children: ["badge", "grp2"] },
    badge: { type: "rect", name: "Badge", parent: "card", x: 10, y: 10, w: 40, h: 20 },
    grp2: { type: "group", name: "Group", parent: "card", x: 100, y: 100, w: 50, h: 50, children: ["dot"] },
    dot: { type: "ellipse", name: "Dot", parent: "grp2", x: 0, y: 0, w: 10, h: 10 },
    title: { type: "text", name: "Title", parent: "home", x: 20, y: 20, w: 100, h: 30, text: "Hi" },
    loose: { type: "rect", name: "Loose", parent: "page-1", x: 500, y: 0, w: 50, h: 50 },
    grp: { type: "group", name: "G", parent: "page-1", x: 600, y: 0, w: 60, h: 60, children: ["inner"] },
    inner: { type: "rect", name: "Inner", parent: "grp", x: 0, y: 0, w: 60, h: 60 },
  },
};

test("camera maths round-trips and zooms toward the pointer", () => {
  const c = { x: 100, y: 50, zoom: 2 };
  const [sx, sy] = toScreen(c, 120, 70);
  assert.deepEqual([sx, sy], [40, 40]);
  assert.deepEqual(toPage(c, 40, 40), [120, 70]);
  const z = zoomAt(c, 40, 40, 2);
  assert.equal(z.zoom, 4);
  assert.deepEqual(toScreen(z, 120, 70), [40, 40], "the point under the pointer stays");
  assert.equal(zoomAt({ x: 0, y: 0, zoom: 60 }, 0, 0, 10).zoom, 64, "clamped at 6400%");
  assert.equal(zoomAt({ x: 0, y: 0, zoom: 0.03 }, 0, 0, 0.1).zoom, 0.02, "clamped at 2%");
});

test("fit centres the box and never zooms past 200%", () => {
  const c = fitCamera({ x: 0, y: 0, w: 400, h: 800 }, { w: 800, h: 600 }, 50);
  assert.equal(c.zoom, 500 / 800);
  assert.deepEqual(toScreen(c, 200, 400), [400, 300]);
  assert.equal(fitCamera({ x: 0, y: 0, w: 10, h: 10 }, { w: 800, h: 600 }).zoom, 2);
  assert.equal(stepZoom(1, 1), 1.5);
  assert.equal(stepZoom(1, -1), 0.75);
  assert.equal(zoomLabel(1), "100%");
  assert.equal(zoomLabel(0.125), "12.5%");
});

test("a click resolves to the artboard's child, a top-level node, or the deepest with ⌘", () => {
  assert.equal(topTarget(doc, "dot"), "card", "up to the node whose parent is the artboard");
  assert.equal(topTarget(doc, "loose"), "loose");
  assert.equal(topTarget(doc, "inner"), "grp", "a top-level group is one thing");
  assert.equal(resolveTarget(doc, ["dot", "grp2", "card", "home"], []), "card");
  assert.equal(resolveTarget(doc, ["dot", "grp2", "card", "home"], [], true), "dot");
  assert.equal(resolveTarget(doc, ["home"], []), "home", "the empty artboard itself");
  assert.equal(resolveTarget(doc, ["dot", "grp2", "card", "home"], ["badge"]), "grp2", "within the selection's scope (the card)");
  assert.equal(resolveTarget(doc, ["dot", "grp2"], ["dot"]), "dot", "inside a group, siblings are direct");
  assert.equal(resolveTarget(doc, [], []), null);
});

test("a double-click steps into a container", () => {
  assert.equal(enterTarget(doc, ["dot", "grp2", "card", "home"], ["card"]), "grp2");
  assert.equal(enterTarget(doc, ["dot", "grp2", "card", "home"], ["grp2"]), "dot");
  assert.equal(enterTarget(doc, ["inner", "grp"], []), "inner", "a top-level group opens on the first double-click");
  assert.equal(enterTarget(doc, ["title", "home"], ["title"]), "title", "text stays itself (the panel edits it)");
});

test("marquee selects direct children of the scope", () => {
  assert.equal(marqueeScope(doc, [], "page-1"), "page-1");
  assert.equal(marqueeScope(doc, ["badge"], "page-1"), "card");
  assert.deepEqual(marqueeTargets(doc, ["home", "card", "loose", "badge"], "page-1"), ["home", "loose"]);
  assert.deepEqual(marqueeTargets(doc, ["home", "card", "badge", "grp2", "dot"], "card"), ["badge", "grp2"]);
  const locked: Doc = { ...doc, nodes: { ...doc.nodes, loose: { ...doc.nodes.loose, locked: true } } };
  assert.deepEqual(marqueeTargets(locked, ["loose", "home"], "page-1"), ["home"]);
});

test("selection after a click, and Escape", () => {
  assert.deepEqual(clickSelection(["a"], "b", false), ["b"]);
  assert.deepEqual(clickSelection(["a"], "b", true), ["a", "b"]);
  assert.deepEqual(clickSelection(["a", "b"], "b", true), ["a"]);
  assert.deepEqual(clickSelection(["a"], null, false), []);
  assert.deepEqual(clickSelection(["a"], null, true), ["a"]);
  assert.deepEqual(escapeSelection(doc, ["dot"]), ["grp2"]);
  assert.deepEqual(escapeSelection(doc, ["badge"]), ["card"]);
  assert.deepEqual(escapeSelection(doc, ["card"]), [], "an artboard's child: Escape clears");
  assert.deepEqual(escapeSelection(doc, ["home"]), []);
});

test("drawing a box: drag, square, from the centre, and the op", () => {
  assert.deepEqual(boxFromDrag({ x: 10, y: 10 }, { x: 30, y: 5 }), { x: 10, y: 5, w: 20, h: 5 });
  assert.deepEqual(boxFromDrag({ x: 0, y: 0 }, { x: 30, y: 10 }, { shift: true }), { x: 0, y: 0, w: 30, h: 30 });
  assert.deepEqual(boxFromDrag({ x: 50, y: 50 }, { x: 60, y: 70 }, { alt: true }), { x: 40, y: 30, w: 20, h: 40 });
  const op = createOp("rect", "rect-1", "card", { x: 20, y: 100 }, { x: 40, y: 130, w: 100, h: 60 });
  assert.deepEqual(op, { op: "create", type: "rect", id: "rect-1", parent: "card", x: 20, y: 30, w: 100, h: 60 });
  assert.equal(createOp("text", "t", "page-1", { x: 0, y: 0 }, { x: 0, y: 0, w: 0, h: 0 }).w, undefined, "a click makes auto-width text");
});

test("drop target is the top-most frame that isn't the node or inside it", () => {
  assert.equal(dropParent(doc, ["badge", "card", "home"], ["badge"]), "card");
  assert.equal(dropParent(doc, ["card", "home"], ["card"]), "home", "not into itself");
  assert.equal(dropParent(doc, ["loose"], ["loose"]), null);
});

test("copy and paste build create ops with nested children and no stray ids", () => {
  const clip = copyNodes(doc, ["card", "badge", "dot"]);
  assert.deepEqual(clip.roots, ["card"], "inner picks fold into the outer");
  assert.ok(clip.nodes.dot && clip.nodes.grp2);
  const { parent, over } = pasteParent(doc, clip, [], "page-1");
  assert.deepEqual({ parent, over }, { parent: "home", over: true });
  assert.deepEqual(pasteParent(doc, clip, ["card"], "page-1"), { parent: "home", over: true }, "duplicating a selected frame puts the copy beside it, not inside");
  const { ops, ids } = pasteOps(doc, clip, parent, over, 16, () => 0.5);
  assert.equal(ops.length, 1);
  const op = ops[0] as Record<string, any>;
  assert.equal(op.op, "create");
  assert.equal(op.type, "frame");
  assert.equal(op.id, ids[0]);
  assert.equal(op.x, 36, "offset over itself");
  assert.equal(op.y, 116);
  assert.equal(op.children.length, 2);
  assert.equal(op.children[0].id, undefined, "children get their ids from Rust");
  assert.equal(op.children[0].parent, undefined);
  assert.equal(op.children[1].children[0].type, "ellipse");
  const into = pasteOps(doc, clip, "page-1", false, 16, () => 0.5).ops[0] as Record<string, any>;
  assert.equal(into.x, 20, "no offset into another parent");
});

test("a copied instance pastes as an instance, a copied component as an instance of it", () => {
  const d: Doc = {
    ...doc,
    nodes: {
      ...doc.nodes,
      comp: { type: "component", name: "Btn", parent: "page-1", x: 0, y: 700, w: 80, h: 30, children: ["comp-label"] },
      "comp-label": { type: "text", parent: "comp", x: 0, y: 0, w: 40, h: 20, text: "Go" },
      inst: { type: "instance", name: "Btn", parent: "home", x: 10, y: 10, w: 80, h: 30, component: "comp", children: ["inst.comp-label"] },
      "inst.comp-label": { type: "text", parent: "inst", x: 0, y: 0, w: 40, h: 20, text: "Stop", master: "comp-label", overrides: ["text"] },
    },
  };
  const a = pasteOps(d, copyNodes(d, ["inst"]), "home", true, 16, () => 0.1).ops[0] as Record<string, any>;
  assert.equal(a.op, "instance");
  assert.equal(a.component, "comp");
  assert.deepEqual(a.overrides, { "comp-label": { text: "Stop" } });
  assert.equal(a.x, 26);
  const b = pasteOps(d, copyNodes(d, ["comp"]), "page-1", false, 16, () => 0.1).ops[0] as Record<string, any>;
  assert.deepEqual([b.op, b.component], ["instance", "comp"]);
  assert.deepEqual(copyNodes(d, ["inst.comp-label"]).roots, [], "parts of an instance can't be copied alone");
});

test("labels", () => {
  assert.equal(stepLabel("Move", ["Card"]), "Move Card");
  assert.equal(stepLabel("Move", ["a", "b"]), "Move 2 layers");
  assert.equal(addLabel("rect"), "Add Rectangle");
  assert.equal(touchLabel("Claude", "Added 4 layers", 4), "Claude · Added 4 layers");
  assert.equal(touchLabel("Codex", undefined, 1), "Codex · Changed 1 layer");
});

test("auto-layout drops: the index follows the pointer along the axis", () => {
  const rects = [
    { x: 0, y: 0, w: 100, h: 40 },
    { x: 0, y: 50, w: 100, h: 40 },
    { x: 0, y: 100, w: 100, h: 40 },
  ];
  assert.equal(layoutDropIndex(rects, "column", -5), 0);
  assert.equal(layoutDropIndex(rects, "column", 40), 1);
  assert.equal(layoutDropIndex(rects, "column", 80), 2);
  assert.equal(layoutDropIndex(rects, "column", 500), 3);
  const across = [{ x: 0, y: 0, w: 40, h: 40 }, { x: 50, y: 0, w: 40, h: 40 }];
  assert.equal(layoutDropIndex(across, "row", 40), 1, "row: along x");
  const line = insertionLine(rects, 1, "column", { x: 0, y: 0, w: 120, h: 200 });
  assert.equal(line.y1, 45);
  assert.equal(line.y2, 45);
});

test("stacking and layer rows", () => {
  assert.equal(stackIndex(doc, "card", 1), 1);
  assert.equal(stackIndex(doc, "card", -1), null, "already at the back");
  assert.equal(stackIndex(doc, "title", 1), null, "already in front");
  assert.equal(stackIndex(doc, "title", -1), 0);
  const rows = layerRows(doc, "page-1", new Set());
  assert.deepEqual(rows.map((r) => r.id), ["grp", "inner", "loose", "home", "title", "card", "grp2", "dot", "badge"]);
  assert.deepEqual(layerRows(doc, "page-1", new Set(["home", "grp"])).map((r) => r.id), ["grp", "loose", "home"]);
  // Dropping "loose" above "grp" (grp is later in paint order, so above it means one index up).
  assert.deepEqual(rowDrop(doc, "loose", "grp", "above"), { parent: "page-1", index: 2 });
  assert.deepEqual(rowDrop(doc, "grp", "home", "inside"), { parent: "home", index: 2 });
  assert.equal(rowDrop(doc, "home", "card", "below"), null, "not into itself");
});

test("inspector values", () => {
  assert.deepEqual(shared([1, 1]), { mixed: false, value: 1 });
  assert.equal(shared([1, 2]).mixed, true);
  assert.equal(parseHex("2f6bff"), "#2F6BFF");
  assert.equal(parseHex("#abc"), "#AABBCC");
  assert.equal(parseHex("#11223380"), "#11223380");
  assert.equal(parseHex("#12"), null);
  assert.equal(parseHex("red"), null);
  assert.equal(parseNum(" 12.5px "), 12.5);
  assert.equal(parseNum("-3"), -3);
  assert.equal(parseNum("abc"), null);
  assert.equal(parseNum(""), null);
});

test("new ids are valid and unused", () => {
  const taken = new Set<string>();
  const a = newId(doc, "rect", taken, () => 0.1);
  const b = newId(doc, "rect", taken, () => 0.1);
  assert.match(a, /^rect-[0-9a-z]{5}$/);
  assert.notEqual(a, b);
});

test("paste keeps all node state: boolean op, rotation, variants, props, bind, modes, links", () => {
  const link = { trigger: "click", to: "b", transition: "dissolve", duration: 200 };
  const d: Doc = {
    ...doc,
    nodes: {
      ...doc.nodes,
      a: { type: "frame", name: "A", parent: "page-1", x: 0, y: 900, w: 100, h: 100, rotation: 30, modes: { theme: "dark" }, links: [link as any, { ...link, to: "elsewhere" } as any], exports: [{ format: "png", scale: 2 }], children: ["bo", "t"] },
      b: { type: "frame", name: "B", parent: "page-1", x: 200, y: 900, w: 100, h: 100, links: [{ ...link, to: "a" } as any] },
      bo: { type: "boolean", parent: "a", x: 0, y: 0, w: 50, h: 50, boolOp: "subtract", winding: "evenodd", rotation: 45, children: [] },
      t: { type: "text", parent: "a", x: 0, y: 60, w: 40, h: 20, text: "x", bind: { text: "label" }, variant: { size: "L" }, props: { label: "Go" } },
    },
  };
  const { ops, ids } = pasteOps(d, copyNodes(d, ["a", "b"]), "page-1", true, 16, (() => { let i = 0; return () => (i += 0.13) % 1; })());
  const a = ops[0] as Record<string, any>;
  assert.equal(a.rotation, 30);
  assert.deepEqual(a.modes, { theme: "dark" });
  assert.deepEqual(a.exports, [{ format: "png", scale: 2 }]);
  assert.equal(a.links[0].to, ids[1], "a link to a copied frame points at its copy");
  assert.equal(a.links[1].to, "elsewhere", "other targets stay");
  assert.equal((ops[1] as any).links[0].to, ids[0]);
  assert.equal(d.nodes.a.links![0].to, "b", "the original is untouched");
  const [bo, t] = a.children;
  assert.deepEqual([bo.type, bo.boolOp, bo.winding, bo.rotation], ["boolean", "subtract", "evenodd", 45]);
  assert.deepEqual([t.bind, t.variant, t.props], [{ text: "label" }, { size: "L" }, { label: "Go" }]);
  assert.notEqual(a.modes, d.nodes.a.modes, "deep copy");
});

test("a pasted instance keeps its own fields and overrides", () => {
  const d: Doc = {
    ...doc,
    nodes: {
      ...doc.nodes,
      comp: { type: "component", name: "Btn", parent: "page-1", x: 0, y: 700, w: 80, h: 30, children: ["cl"] },
      cl: { type: "text", parent: "comp", x: 0, y: 0, w: 40, h: 20, text: "Go" },
      inst: { type: "instance", name: "Btn", parent: "home", x: 10, y: 10, w: 80, h: 30, component: "comp", rotation: 15, props: { label: "Stop" }, modes: { theme: "dark" }, children: ["inst.cl"] },
      "inst.cl": { type: "text", parent: "inst", x: 0, y: 0, w: 40, h: 20, text: "Stop", master: "cl", overrides: ["text"] },
    },
  };
  const a = pasteOps(d, copyNodes(d, ["inst"]), "home", true, 16, () => 0.1).ops[0] as Record<string, any>;
  assert.equal(a.rotation, 15);
  assert.deepEqual(a.props, { label: "Stop" });
  assert.deepEqual(a.modes, { theme: "dark" });
  assert.deepEqual(a.overrides, { cl: { text: "Stop" } });
});

test("Enter, Shift+Enter and Tab walk the layer tree", () => {
  assert.deepEqual(childSelection(doc, ["home"]), ["card", "title"]);
  assert.deepEqual(childSelection(doc, ["badge"]), ["badge"], "a leaf has nothing to enter");
  assert.deepEqual(parentSelection(doc, ["badge", "grp2"]), ["card"]);
  assert.deepEqual(parentSelection(doc, ["home"]), ["home"], "a top-level layer stays");
  assert.deepEqual(siblingSelection(doc, "page-1", ["card"], false), ["title"]);
  assert.deepEqual(siblingSelection(doc, "page-1", ["card"], true), ["title"], "wraps around");
  assert.deepEqual(siblingSelection(doc, "page-1", ["home"], false), ["loose"]);
});

test("layer keys: Enter and Tab yield to focused buttons; ⇧Enter on a text layer goes up", async () => {
  const { layerNavKey } = await import("./panelRules.ts");
  const d = {
    nodes: { f: { type: "frame", children: ["t", "u"] }, t: { type: "text", parent: "f" }, u: { type: "rect", parent: "f" } },
    pages: [{ id: "p", name: "P", children: ["f"] }],
  } as never;
  assert.equal(layerNavKey(d, "p", ["f"], "Enter", false, true), null);
  assert.equal(layerNavKey(d, "p", ["f"], "Tab", false, true), null);
  assert.deepEqual(layerNavKey(d, "p", ["f"], "Enter", false, false), { select: ["t", "u"] });
  assert.deepEqual(layerNavKey(d, "p", ["t"], "Tab", false, false), { select: ["u"] });
  assert.deepEqual(layerNavKey(d, "p", ["t"], "Enter", false, false), { edit: "t" });
  assert.deepEqual(layerNavKey(d, "p", ["t"], "Enter", true, false), { select: ["f"] });
  assert.equal(layerNavKey(d, "p", ["t"], "Enter", false, true), null);
});

test("a component dropped from Assets goes into the innermost frame under the pointer, never into its own component", () => {
  assert.deepEqual(frameAt(doc, "page-1", 50, 150), { id: "card", x: 20, y: 100 });
  assert.deepEqual(frameAt(doc, "page-1", 390, 700), { id: "home", x: 0, y: 0 });
  assert.equal(frameAt(doc, "page-1", 900, 900), null, "the empty page");
  assert.deepEqual(frameAt(doc, "page-1", 50, 150, 0, 0, "card"), { id: "home", x: 0, y: 0 }, "not inside the component it instances");
});
