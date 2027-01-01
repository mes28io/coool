import assert from "node:assert/strict";
import { test } from "node:test";
import { plainLine } from "./plainLine.ts";

test("plainLine: marks go, words and code-like text stay", () => {
  assert.equal(plainLine("**I found three high-severity issues**\n\n- `a.ts`: see [docs](https://x.y/z)"), "I found three high-severity issues a.ts: see docs");
  assert.equal(plainLine("## Result\n**read:** An open book"), "Result read: An open book");
  assert.equal(plainLine("a_b and 2 * 3 in src/*.ts"), "a_b and 2 * 3 in src/*.ts");
  assert.equal(plainLine("**cut off in the mid"), "cut off in the mid");
});
