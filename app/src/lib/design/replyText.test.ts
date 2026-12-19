import assert from "node:assert/strict";
import test from "node:test";
import { plainReply } from "./replyText.ts";

test("plainReply strips markdown to prose", () => {
  assert.equal(plainReply("## Done\n\nI made the **button** bigger and `rounded`."), "Done I made the button bigger and rounded.");
  assert.equal(plainReply("- one\n- two\n\nSee [the docs](http://x.y)."), "one two See the docs.");
  assert.equal(plainReply("Before\n```ts\nconst a = 1;\n```\nAfter"), "Before After");
  assert.equal(plainReply("an _italic_ word and snake_case_name"), "an italic word and snake_case_name");
});
