// Unit tests for lib/limitRules.ts: `node --test app/src/lib/limitRules.test.ts` (Node 22.6+ strips the types).

import { test } from "node:test";
import assert from "node:assert/strict";
import { CONTINUE_TEXT, MARGIN_MS, OVERDUE_MS, text24, clock, limitNotice, limitStatusWord, limitWaiting, promptPhase, resumePhase, span, when, type LimitStatus } from "./limitRules.ts";

const MIN = 60_000;
const H = 60 * MIN;
// 19:25 local; the reset at 21:19:30 local, "in 1 h 54 min".
const NOW = new Date(2026, 11, 10, 19, 25, 0).getTime();
const RESET = new Date(2026, 11, 10, 21, 19, 30).getTime();
const item = (p: Partial<Parameters<typeof limitNotice>[0]> = {}) => ({ seq: 7, phase: "ask" as const, resetsMs: RESET, fireAtMs: null, auto: false, window: "5-hour", ...p });

test("words: clock, spans, other days", () => {
  assert.equal(clock(RESET), "21:19");
  assert.equal(span(RESET - NOW), "1 h 54 min");
  assert.equal(span(30 * 1000), "under a minute");
  assert.equal(span(12 * MIN), "12 min");
  assert.equal(span(2 * H), "2 h");
  assert.equal(span(51 * H), "2 days 3 h");
  assert.equal(when(RESET, NOW), "21:19");
  assert.match(when(RESET + 24 * H, NOW), /^[A-Z][a-z]{2} 21:19$/, "tomorrow names the day");
  assert.match(when(RESET + 9 * 24 * H, NOW), /^\d{1,2} [A-Z][a-z]{2} 21:19$/, "far off: the date");
});

test("ask: the reset with Resume at reset and Dismiss", () => {
  const n = limitNotice(item(), NOW);
  assert.equal(n.text, "Usage limit reached. Resets at 21:19 (in 1 h 54 min).");
  assert.deepEqual(n.buttons.map((b) => b.action), ["arm", "dismiss"]);
  assert.equal(n.buttons[0].label, "Resume at reset");
  assert.ok(n.buttons[0].primary);
});

test("ask, unknown reset: Try again in 30 min; coool's usage reading fills it when it can", () => {
  const n = limitNotice(item({ resetsMs: null }), NOW);
  assert.equal(n.text, "Usage limit reached. The reset time isn't known.");
  assert.deepEqual(n.buttons.map((b) => [b.action, b.label]), [["try_later", "Try again in 30 min"], ["dismiss", "Dismiss"]]);
  const f = limitNotice(item({ resetsMs: null }), NOW, RESET);
  assert.equal(f.buttons[0].action, "arm");
  assert.match(f.text, /Resets at 21:19/);
});

test("armed: Will resume at, with Cancel", () => {
  const n = limitNotice(item({ phase: "armed", fireAtMs: RESET + MARGIN_MS }), NOW);
  assert.equal(n.text, "Will resume at 21:19.", "the reset, though it fires a little after");
  assert.equal(limitNotice(item({ phase: "armed", resetsMs: null, fireAtMs: NOW + 30 * MIN }), NOW).text, "Will resume at 19:55.", "try again later: its own time");
  assert.deepEqual(n.buttons.map((b) => [b.action, b.label]), [["cancel", "Cancel"]]);
  assert.equal(n.detail, null);
  assert.match(limitNotice(item({ phase: "armed", fireAtMs: RESET + MARGIN_MS, auto: true }), NOW).detail ?? "", /automatically/);
});

test("past the reset: Resume now; a day past: still only by hand", () => {
  const gone = limitNotice(item(), RESET + 10 * MIN);
  assert.equal(gone.text, "Usage limit reached. It reset at 21:19.");
  assert.equal(gone.buttons[0].action, "resume_now");
  const old = limitNotice(item(), RESET + MARGIN_MS + OVERDUE_MS + MIN);
  assert.equal(old.buttons[0].action, "resume_now");
  const exp = limitNotice(item({ phase: "expired" }), RESET + 2 * OVERDUE_MS);
  assert.deepEqual(exp.buttons.map((b) => b.action), ["resume_now", "dismiss"]);
  assert.match(exp.detail ?? "", /more than a day/);
});

test("settled notices offer nothing", () => {
  for (const phase of ["dismissed", "sent", "superseded", "ended"] as const) assert.deepEqual(limitNotice(item({ phase }), NOW).buttons, [], phase);
  assert.match(limitNotice(item({ phase: "sent" }), NOW).detail ?? "", /resumed/);
});

test("events move the phase: choices, coool's own resume, the person taking over", () => {
  assert.equal(resumePhase("ask", "armed"), "armed");
  assert.equal(resumePhase("armed", "cancelled"), "ask");
  assert.equal(resumePhase("ask", "dismissed"), "dismissed");
  assert.equal(resumePhase("armed", "sent"), "sent");
  assert.equal(resumePhase("armed", "expired"), "expired");
  // The echo of coool's resume is not the person writing.
  assert.equal(promptPhase("sent", CONTINUE_TEXT, true), "sent");
  // The person wrote: nothing resumes for this limit any more.
  assert.equal(promptPhase("armed", "do this instead", false), "superseded");
  assert.equal(promptPhase("ask", CONTINUE_TEXT, false), "superseded", "the same words typed by the person are theirs");
  assert.equal(promptPhase("dismissed", "hi", false), "dismissed");
});

test("sidebar: an armed chat reads as waiting, with when it resumes", () => {
  const l: LimitStatus = { seq: 7, ts: NOW, provider: "claude", window: "5-hour", resets_ms: RESET, reset_source: "cli", phase: "armed", fire_at_ms: RESET + MARGIN_MS, auto: false, auto_count: 0 };
  assert.equal(limitStatusWord(l, NOW), "resumes 21:19");
  assert.equal(limitStatusWord({ ...l, phase: "ask" }, NOW), null);
  assert.equal(limitStatusWord(null, NOW), null);
  assert.ok(limitWaiting(l) && limitWaiting({ ...l, phase: "ask" }));
  assert.ok(!limitWaiting({ ...l, phase: "sent" }) && !limitWaiting(undefined));
});

test("text24: the CLI's 12-hour times read in the app's 24-hour form", () => {
  assert.equal(text24("You've hit your 5-hour limit · resets 12:25am (local)"), "You've hit your 5-hour limit · resets 00:25 (local)");
  assert.equal(text24("resets 3pm"), "resets 15:00");
  assert.equal(text24("resets 12:05 PM"), "resets 12:05");
  assert.equal(text24("resets 21:19"), "resets 21:19");
  assert.equal(text24("a spam of 5 pmx"), "a spam of 5 pmx");
});
