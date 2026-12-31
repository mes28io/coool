import assert from "node:assert/strict";
import { test } from "node:test";
import { BODY_COUNT, bodyPath, eyesOf, HUES, markOf } from "./cellMark.ts";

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
    assert.ok(!/NaN|undefined/.test(bodyPath(i)));
  }
});
