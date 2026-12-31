import assert from "node:assert/strict";
import { test } from "node:test";
import { BODY_COUNT, bodyPath, END_MS, eyesOf, hasLegs, HUES, justEnded, kidOf, markOf, paceOf, strengthOf } from "./cellMark.ts";

test("a project keeps its mark, with or without a trailing slash", () => {
  assert.deepEqual(markOf("/Users/you/code/atlas"), markOf("/Users/you/code/atlas/"));
});

test("neighbouring folders spread over bodies and hues", () => {
  const seen = new Set<string>();
  const bodies = new Set<number>();
  const hues = new Set<number>();
  for (let i = 0; i < 200; i++) {
    const m = markOf(`/Users/you/code/app-${i}`);
    assert.ok(m.body >= 0 && m.body < BODY_COUNT);
    assert.ok((HUES as readonly number[]).includes(m.hue));
    seen.add(`${m.body}:${m.hue}`);
    bodies.add(m.body);
    hues.add(m.hue);
  }
  assert.equal(bodies.size, BODY_COUNT);
  assert.equal(hues.size, HUES.length);
  assert.ok(seen.size > 60, `${seen.size} different marks`);
});

test("every body has two eyes on one row, mirrored, and a drawable path", () => {
  for (let i = 0; i < BODY_COUNT; i++) {
    const e = eyesOf(i);
    assert.equal(e.length, 2, `body ${i}`);
    assert.equal(e[0][1], e[1][1]);
    assert.equal(e[0][0] + e[1][0], 5);
    // Lifted to look over something, they still stay inside the head.
    const up = eyesOf(i, 0)[0][1];
    assert.ok(up <= e[0][1] && up > 0.5, `body ${i}`);
    assert.ok(!/NaN|undefined/.test(bodyPath(i)));
  }
});

test("a sub-agent wears its parent's colour, keeps its creature, and siblings differ", () => {
  const home = "/Users/you/code/atlas";
  assert.deepEqual(kidOf(home, "toolu_1"), kidOf(`${home}/`, "toolu_1"));
  const seen = new Set<string>();
  for (let i = 0; i < 300; i++) {
    const k = kidOf(home, `toolu_${i}`);
    assert.equal(k.hue, markOf(home).hue);
    seen.add(`${k.body}:${k.shade}`);
  }
  assert.equal(seen.size, BODY_COUNT * 3);
});

test("creatures keep their own pace, near the normal one", () => {
  const paces = new Set<number>();
  for (let i = 0; i < 100; i++) {
    const { pace, blink } = paceOf(`a${i}`);
    assert.ok(pace >= 0.88 && pace <= 1.12001 && blink <= 0 && blink > -5.2);
    paces.add(pace);
  }
  assert.ok(paces.size > 15);
});

test("a creature shows its ending once, in all its places, only when seen at work before", () => {
  const seen = new Map();
  assert.equal(justEnded(seen, "old", "done", 1000), false, "an old chat opened: no hop");
  justEnded(seen, "a", "working", 1000);
  assert.equal(justEnded(seen, "a", "done", 2000), true);
  assert.equal(justEnded(seen, "a", "done", 2100), true, "its second place joins in");
  assert.equal(justEnded(seen, "a", "done", 2000 + END_MS), false);
  justEnded(seen, "c", "working", 1000);
  assert.equal(justEnded(seen, "c", "asleep", 1500), false);
  assert.equal(justEnded(seen, "c", "done", 1600), true, "its sidebar row fell asleep first");
  justEnded(seen, "b", "working", 1000);
  assert.equal(justEnded(seen, "b", "failed", 2000), true, "it shakes its head");
  for (let i = 0; i < 1000; i++) justEnded(seen, `x${i}`, "working", 1);
  assert.ok(seen.size <= 401);
});

test("the body and the legs together are the whole creature; bodies without legs have no gap to stand on", () => {
  const cells = (d: string) => (d.match(/M/g) ?? []).length;
  let legged = 0;
  for (let i = 0; i < BODY_COUNT; i++) {
    if (!hasLegs(i)) continue;
    legged++;
    assert.ok(cells(bodyPath(i, 0.42, 0.2, "top")) < cells(bodyPath(i)));
    assert.ok(bodyPath(i, 0.42, 0.2, "legs").length > 0);
  }
  assert.ok(legged > 4 && legged < BODY_COUNT);
});

test("small creatures move more, so no move is lost under a pixel", () => {
  // The breath's 4% sink, on the sizes in use.
  for (const size of [17, 18, 22, 26, 40, 60]) assert.ok(size * 0.04 * strengthOf(size).move >= 1, `${size}px`);
});
