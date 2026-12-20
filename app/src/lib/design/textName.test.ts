import { strict as assert } from "node:assert";
import { test } from "node:test";
import { autoTextName, nameFromText } from "./textName.ts";

test("a default name follows the words", () => {
  assert.equal(autoTextName("Text", "Text", "Welcome back"), "Welcome back");
  assert.equal(autoTextName("Text 3", "", "Sign in"), "Sign in");
  assert.equal(autoTextName(undefined, "", "Hi"), "Hi");
});

test("a name that came from the old words follows the new words", () => {
  assert.equal(autoTextName("Welcome back", "Welcome back", "Welcome back, Sam"), "Welcome back, Sam");
});

test("a name the person gave is kept", () => {
  assert.equal(autoTextName("Title", "Welcome", "Hello"), null);
});

test("the name is the first line, trimmed and capped", () => {
  assert.equal(nameFromText("\n  Hello   there \nsecond"), "Hello there");
  const long = "x".repeat(60);
  assert.equal(nameFromText(long).length, 40);
  assert.ok(nameFromText(long).endsWith("…"));
  assert.equal(autoTextName("Text", "", "   "), null);
});
