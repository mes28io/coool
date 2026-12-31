import assert from "node:assert/strict";
import { test } from "node:test";
import { byNeed, tiles, whyBack, type FeatureArea, type Landing, type LandEntry, type ProjectBook } from "./projectBook.ts";

const e = (branch: string): LandEntry => ({ branch, commit: "a".repeat(40), summary: `Do ${branch}`, chat_id: "1" });
const land = (o: Partial<Landing> = {}): Landing => ({ branch: "main", checks: ["true"], approved: true, error: null, queue: [], current: { step: "idle" }, results: [], ...o });
const book = (o: Partial<ProjectBook> = {}): ProjectBook => ({ root: "/p", decisions: [], problems: [], landing: land(), areas: [], rules: [], broken: [], ...o });
const tile = (b: ProjectBook, tab: string) => {
  const t = tiles(b).find((x) => x.tab === tab)!;
  return `${t.head} | ${t.rest} | ${t.tone}`;
};

test("a new project invites, never shows a zero", () => {
  for (const t of tiles(book({ landing: land({ checks: [] }) }))) {
    assert.equal(t.tone, "quiet");
    assert.ok(!/\b0\b/.test(t.head + t.rest), t.head);
  }
  assert.equal(tile(book({ landing: null }), "landing"), "Needs git | to add finished work for you | quiet");
});

test("decisions: how many, the never ones, and a held-back one first", () => {
  const d = (id: string, kind: "never" | "goal", flag?: string) => ({ id, kind, rule: id, source: "interview" as const, flag });
  assert.equal(tile(book({ decisions: [d("a", "goal")] }), "taste"), "1 decision | agents check before asking | plain");
  assert.equal(tile(book({ decisions: [d("a", "goal"), d("b", "never")] }), "taste"), "2 decisions | 1 never | plain");
  assert.equal(tile(book({ decisions: [d("a", "goal"), d("b", "never", "tells an agent to act without asking")] }), "taste"), "1 to look at | held back from agents | needs");
});

test("landing: the state that needs the person wins, then what it does now, then the last result", () => {
  const q = [e("a"), e("b"), e("c")];
  assert.equal(tile(book({ landing: land({ error: "bad", checks: [], approved: false }) }), "landing"), "Can't start | coool.json needs a fix | bad");
  assert.equal(tile(book({ landing: land({ approved: false, queue: q }) }), "landing"), "Waiting for your OK | to run its checks | needs");
  assert.equal(tile(book({ landing: land({ queue: q, current: { step: "checking", entries: q.slice(0, 2), commit: "x" } }) }), "landing"), "Testing 2 changes | 1 more waiting | busy");
  assert.equal(tile(book({ landing: land({ queue: q.slice(0, 1), current: { step: "checking", entries: q.slice(0, 1), commit: "x" } }) }), "landing"), "Testing 1 change | then into main | busy");
  assert.equal(tile(book({ landing: land({ queue: q, current: { step: "checking", entries: [], commit: "x" } }) }), "landing"), "Testing main itself | 3 waiting | busy");
  assert.equal(tile(book({ landing: land({ queue: q, current: { step: "blocked", commit: "x", reason: "r", files: [] } }) }), "landing"), "Stuck | your folder is in the way | needs");
  // A pause with nothing in the queue asks nothing of anyone.
  assert.equal(tile(book({ landing: land({ current: { step: "paused", reason: "r" } }) }), "landing"), "Ready | nothing is waiting | plain");
  const back = { step: "sent_back" as const, entry: e("a"), reason: "r", files: [], at_ms: 1 };
  assert.equal(tile(book({ landing: land({ results: [back] }) }), "landing"), "1 sent back | Do a | bad");
  assert.equal(tile(book({ landing: land({ results: [back, { step: "landed", entries: [e("b")], commit: "x", flaky: false, at_ms: 2 }] }) }), "landing"), "All in | Do b | plain");
});

test("the map and the rules: broken first", () => {
  const a = (area: string, state: FeatureArea["state"]): FeatureArea => ({ area, title: area, device: "browser", steps: 3, state });
  const areas = [a("ok", "checked"), a("new", "never"), a("old", "stale"), a("bad", "failed"), a("old2", "stale")];
  assert.deepEqual(byNeed(areas).map((x) => x.area), ["bad", "old", "old2", "new", "ok"]);
  assert.equal(tile(book({ areas }), "features"), "1 broken | of 5 areas | bad");
  assert.equal(tile(book({ areas: areas.filter((x) => x.state !== "failed") }), "features"), "3 to check | of 4 areas | plain");
  assert.equal(tile(book({ areas: [a("ok", "checked")] }), "features"), "All checked | 1 area | plain");
  const r = { id: "r", rule: "r", why: "w" };
  assert.equal(tile(book({ rules: [r] }), "rules"), "1 rule | checked after every turn | plain");
  assert.equal(tile(book({ rules: [r], broken: [{ id: "x", why: "y" }] }), "rules"), "1 stopped working | of 2 rules | bad");
});

test("why work came back is one plain sentence", () => {
  assert.equal(whyBack("`pnpm test` exited 1\nlots of output", []), "This check failed: pnpm test");
  assert.equal(whyBack("merge conflict", ["a.ts"]), "Its changes couldn't be combined with the other work by themselves.");
  assert.equal(whyBack("Your change breaks this project's rules:\n[x]", []), "It breaks a house rule.");
  assert.equal(whyBack("`cargo test` ran past 40 min and was stopped", []), "cargo test ran past 40 min and was stopped");
});
