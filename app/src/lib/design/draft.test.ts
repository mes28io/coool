import assert from "node:assert/strict";
import test from "node:test";
import { draftOps, draftRel } from "./draft.ts";

const call = {
  label: 'Sign-in "card" 👋',
  file: "home",
  ops: [
    {
      op: "create",
      type: "frame",
      name: "Card",
      x: -24.5,
      y: 1.2e2,
      w: 354,
      layout: { dir: "column", gap: 16, padding: [24, 24, 24, 24], wrap: false },
      fill: "#FFFFFF",
      children: [
        { type: "text", name: "Title", text: 'Say "hi" \\ back\nslash/ é 漢 😀', size: 28, hidden: null },
        { type: "frame", children: [{ type: "rect", w: 10, fills: [{ type: "solid", color: "@primary" }] }, { component: "button", visible: true }] },
      ],
    },
    { op: "update", id: "hello", text: "Done" },
  ],
};

type Node = { children?: Node[] };
const count = (list: unknown[]): number => list.reduce<number>((sum, x) => sum + 1 + count((x as Node).children ?? []), 0);
/** Every character past ASCII written as \uXXXX, as some models stream it. */
const escaped = (json: string) => json.replace(/[\u0080-\uFFFF]/g, (c) => `\\u${c.charCodeAt(0).toString(16).padStart(4, "0")}`);

test("every prefix parses, only grows, and the whole call is what JSON.parse says", () => {
  for (const json of [JSON.stringify(call), JSON.stringify(call, null, 2), escaped(JSON.stringify(call))]) {
    let nodes = 0;
    let title = "";
    for (let k = 0; k <= json.length; k++) {
      const d = draftOps(json.slice(0, k));
      const now = count(d.ops);
      assert.ok(now >= nodes, `fewer layers at ${k}`);
      nodes = now;
      for (const op of d.ops) assert.equal(typeof op.op, "string");
      const card = d.ops[0] as { children?: { type?: string; text?: string }[] } | undefined;
      for (const c of card?.children ?? []) assert.ok(c.type);
      const text = card?.children?.[0]?.text ?? title;
      assert.ok(text.startsWith(title), `text rewritten at ${k}: ${text}`);
      assert.ok(!/[\uD800-\uDBFF]$/.test(text));
      title = text;
    }
    assert.equal(nodes, 6);
    assert.deepEqual(draftOps(json), JSON.parse(json));
  }
});

test("half-written values: only text, name and label strings are kept", () => {
  assert.deepEqual(draftOps('{"label":"Add a ca'), { label: "Add a ca", file: null, ops: [] });
  assert.deepEqual(draftOps('{"file":"ho').file, null);
  const op = (tail: string) => {
    const { children, ...o } = draftOps(`{"ops":[{"op":"create","children":[],${tail}`).ops[0];
    assert.deepEqual(children, []);
    return o;
  };
  assert.deepEqual(op('"name":"Ca'), { op: "create", name: "Ca" });
  assert.deepEqual(op('"text":"a\\'), { op: "create", text: "a" });
  assert.deepEqual(op('"text":"a\\u00'), { op: "create", text: "a" });
  assert.deepEqual(op('"fill":"#FF'), { op: "create" });
  assert.deepEqual(op('"w":35'), { op: "create" });
  assert.deepEqual(op('"w":35,"h":-'), { op: "create", w: 35 });
  assert.deepEqual(op('"wrap":tru'), { op: "create" });
  assert.deepEqual(op('"wrap":true'), { op: "create", wrap: true });
  assert.deepEqual(op('"na'), { op: "create" });
  assert.deepEqual(op('"name":'), { op: "create" });
});

test("a layer waits until it is whole, a container until its children begin", () => {
  assert.deepEqual(draftOps('{"ops":[{"op":"create","type":"rect","x":10,"w":20').ops, []);
  assert.deepEqual(draftOps('{"ops":[{"op":"create","type":"rect","x":10,"w":20}').ops, [{ op: "create", type: "rect", x: 10, w: 20 }]);
  assert.deepEqual(draftOps('{"ops":[{"op":"create","type":"frame","w":20,"children":[{"type":"text","text":"Hel').ops, [{ op: "create", type: "frame", w: 20, children: [] }]);
});

test("keys in any order: an op or child waits until it says what it is", () => {
  assert.deepEqual(draftOps('{"ops":[{"children":[{"type":"rect"}],"name":"x"').ops, []);
  assert.deepEqual(draftOps('{"ops":[{"children":[{"type":"rect"}],"op":"create"').ops, [{ children: [{ type: "rect" }], op: "create" }]);
  assert.deepEqual(draftOps('{"ops":[{"op":"create","children":[{"name":"a","w":1,').ops, [{ op: "create", children: [] }]);
  assert.deepEqual(draftOps('{"ops":[{"op":"cre').ops, []);
});

test("junk and very deep input never throw", () => {
  for (const s of ["", "   ", "[", "nul", '"x', "{]", '{"ops":5}', '{"ops":[1,"a",null', '{"a" 1}', '{"ops":[{"op":"c",}}}]]', '{"text":"a\u0001', '{"text":"\\q"}', '{"__proto__":{"x":1}}']) {
    assert.doesNotThrow(() => draftOps(s), s);
  }
  const nest = (d: number): string => `{"type":"frame","children":[${d ? nest(d - 1) : ""}]}`;
  const deep = draftOps(`{"ops":[{"op":"create","type":"frame","children":[${nest(62)}]}]}`);
  assert.equal(count(deep.ops), 64);
  assert.doesNotThrow(() => draftOps(`{"ops":${"[".repeat(1_000_000)}`));
});

test("a file is named by the backend's rule (rel_of)", () => {
  const main = "design/main.coool-design.json";
  for (const n of ["main", " main ", "./main", "Main", "main.coool-design.json", main, `./${main}`]) assert.equal(draftRel(n), main, n);
  assert.equal(draftRel("Sign in, v2"), "design/sign-in--v2.coool-design.json");
  assert.equal(draftRel("home.json"), "design/home-json.coool-design.json");
  assert.equal(draftRel("\u{1F600}shop\u00e9"), "design/shop.coool-design.json");
  for (const n of ["", "./", "~home", "/etc/x", "../x", "design/../x.coool-design.json", "a\\..\\b", "design/a.json", "design/a/b.coool-design.json", "design/.coool-design.json", "other/a.coool-design.json", "???"]) assert.equal(draftRel(n), null, n);
});
