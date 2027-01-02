import assert from "node:assert/strict";
import { test } from "node:test";
import { BODY_COUNT, bodyOf, coloursOf, contrast, END_MS, eyesOf, HOLD_MS, holdLeft, justEnded, PAIRS, kidOf, markOf, paceOf, strengthOf } from "./cellMark.ts";

test("a project keeps its mark, with or without a trailing slash", () => {
  assert.deepEqual(markOf("/Users/you/code/atlas"), markOf("/Users/you/code/atlas/"));
});

test("neighbouring folders spread over bodies and colours", () => {
  const seen = new Set<string>();
  const bodies = new Set<number>();
  const pairs = new Set<number>();
  for (let i = 0; i < 200; i++) {
    const m = markOf(`/Users/you/code/app-${i}`);
    assert.ok(m.body >= 0 && m.body < BODY_COUNT);
    assert.equal(m.hue, PAIRS[m.pair].hue);
    seen.add(`${m.body}:${m.pair}`);
    bodies.add(m.body);
    pairs.add(m.pair);
  }
  assert.equal(bodies.size, BODY_COUNT);
  assert.equal(pairs.size, PAIRS.length);
  assert.ok(seen.size > 100, `${seen.size} different marks`);
});

test("every body has a drawable outline that goes on below the circle, and two eyes well inside it", () => {
  for (let i = 0; i < BODY_COUNT; i++) {
    const { d } = bodyOf(i);
    assert.ok(!/NaN|undefined/.test(d) && /(V| )10/.test(d), `body ${i}`);
    for (const upTo of [undefined, 2.35]) {
      const { at, y } = eyesOf(i, upTo);
      assert.equal(at.length, 2);
      assert.ok(y <= (upTo ?? 5), `body ${i}`);
      for (const [ex, ey] of at) assert.ok(Math.hypot(ex - 2.5, ey - 2.5) < 1.9, `body ${i}`);
    }
  }
});

test("a creature stands out from its circle, and its eyes from the creature, in every variant", () => {
  for (let pair = 0; pair < PAIRS.length; pair++)
    for (const shade of [-1, 0, 1]) {
      const { disc, skin, eye } = coloursOf({ pair, shade });
      assert.ok(contrast(disc, skin) >= 1.9, `pair ${pair} shade ${shade}: ${contrast(disc, skin).toFixed(2)}`);
      assert.ok(contrast(eye, skin) >= 4, `pair ${pair} shade ${shade}: eyes ${contrast(eye, skin).toFixed(2)}`);
    }
});

test("a sub-agent wears its parent's colours, keeps its creature, and siblings differ", () => {
  const home = "/Users/you/code/atlas";
  assert.deepEqual(kidOf(home, "toolu_1"), kidOf(`${home}/`, "toolu_1"));
  const seen = new Set<string>();
  for (let i = 0; i < 2000; i++) {
    const k = kidOf(home, `toolu_${i}`);
    assert.equal(k.pair, markOf(home).pair);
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

test("small creatures move more, so no move is lost under a pixel", () => {
  // The breath's 4% sink, on the sizes in use.
  for (const size of [17, 18, 22, 26, 40, 60]) assert.ok(size * 0.04 * strengthOf(size).move >= 1, `${size}px`);
});

test("an activity stays on show for a while before the next one takes over", () => {
  assert.equal(holdLeft(0, 50_000), 0, "the first one shows at once");
  assert.equal(holdLeft(50_000, 50_300), HOLD_MS - 300);
  assert.equal(holdLeft(50_000, 50_000 + HOLD_MS), 0);
  assert.equal(holdLeft(60_000, 50_000), HOLD_MS, "a clock set back never makes it wait longer");
});
