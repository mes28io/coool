import assert from "node:assert/strict";
import { test } from "node:test";
import type { LadderStatus } from "./ladder";
import { AGY_SIGN_IN, agySignedOutWords, budgetExtraLine, cliState, extraCheckedMs, extraPlanRows, OPENCODE_CONSOLE, REFRESH_GAP_MS, refreshAllowed, SETUP, SIGN_IN, spendLine } from "./planRows.ts";

const base: LadderStatus = {
  claude: { installed: true, version: "2.1.341", logged_in: true },
  codex: { installed: true, version: "0.175.0", logged_in: true },
  image: { version: null, available: null },
  codex_models: [],
  checked_ms: 1,
};

test("a CLI that isn't installed has no usage row, so Claude's and Codex's stay put", () => {
  assert.deepEqual(extraPlanRows(null), []);
  assert.deepEqual(extraPlanRows(base), [], "an older backend: no extra fields");
  assert.deepEqual(extraPlanRows({ ...base, opencode: { installed: false, version: null, logged_in: null }, antigravity: { installed: false, version: null, logged_in: null } }), []);
});

test("OpenCode: its local spend, honestly, and its console; never a made-up percentage", () => {
  const st: LadderStatus = { ...base, opencode: { installed: true, version: "1.17.18", logged_in: true, plan: "OpenCode Go" }, opencode_spend: { days: 30, cost_usd: 1.2, sessions: 4, messages: 38, input_tokens: 1, output_tokens: 1 } };
  const [r] = extraPlanRows(st);
  assert.equal(r.name, "OpenCode");
  assert.equal(r.plan, "OpenCode Go");
  assert.equal(r.state, "ready");
  assert.deepEqual(r.use, { kind: "line", text: "$1.20 used through this Mac in the last 30 days (4 sessions)", link: OPENCODE_CONSOLE });
  assert.equal(budgetExtraLine(r), "OpenCode Go · usage unknown ($1.20 used here in the last 30 days (4 sessions))");
  // No use yet; and no statistics at all.
  assert.equal(spendLine({ days: 30, cost_usd: 0, sessions: 0, messages: 0, input_tokens: 0, output_tokens: 0 }), "No OpenCode use through this Mac in the last 30 days");
  const none = extraPlanRows({ ...st, opencode_spend: null })[0];
  assert.deepEqual(none.use, { kind: "line", text: "Usage can't be read from here", link: OPENCODE_CONSOLE });
  assert.equal(budgetExtraLine(none), "OpenCode Go · usage unknown");
});

test("OpenCode Go: its limits from opencode.ai with the local spend and console under them; a failed reading says why", () => {
  const now = 1_000_000_000;
  const w = (id: string, label: string, used: number, resets: number) => ({ id: `opencode-go:${id}`, label, kind: "", used_percent: used, resets_ms: resets, window_minutes: null, model: null, severity: "normal", binding: null, as_of_ms: now, detail: null });
  const spend = { days: 30, cost_usd: 1.2, sessions: 4, messages: 38, input_tokens: 1, output_tokens: 1 };
  const st: LadderStatus = {
    ...base,
    opencode: { installed: true, version: "1.17.18", logged_in: true, plan: "OpenCode Go" },
    opencode_spend: spend,
    opencode_usage: [w("rolling", "5-hour", 38, now + 3_600_000), w("weekly", "Weekly", 21, now + 86_400_000), w("monthly", "Monthly", 9, now + 9 * 86_400_000)],
  };
  const [r] = extraPlanRows(st, now);
  assert.equal(r.use.kind, "windows");
  assert.deepEqual(r.use.kind === "windows" ? r.use.windows.map((x) => [x.label, x.used_percent]) : [], [
    ["5-hour", 38],
    ["Weekly", 21],
    ["Monthly", 9],
  ]);
  assert.deepEqual(r.note, { text: "$1.20 used through this Mac in the last 30 days (4 sessions)", link: OPENCODE_CONSOLE });
  assert.equal(r.limitsError, undefined);
  assert.equal(budgetExtraLine(r), "OpenCode Go · 5-hour 38%");
  // Past its reset: no number for that window (the others stay).
  const later = extraPlanRows(st, now + 2 * 3_600_000)[0];
  assert.deepEqual(later.use.kind === "windows" ? later.use.windows.map((x) => x.used_percent) : [], [null, 21, 9]);
  assert.equal(budgetExtraLine(later), "OpenCode Go · Weekly 21%");
  // The reading failed: today's line, and why (never a key).
  const failed = extraPlanRows({ ...st, opencode_usage: null, opencode_usage_error: "opencode.ai refused the OpenCode Go key; run `opencode auth login` and sign in to OpenCode Go again" }, now)[0];
  assert.deepEqual(failed.use, { kind: "line", text: "$1.20 used through this Mac in the last 30 days (4 sessions)", link: OPENCODE_CONSOLE });
  assert.equal(failed.limitsError, "Couldn't read the limits: opencode.ai refused the OpenCode Go key; run `opencode auth login` and sign in to OpenCode Go again");
  assert.equal(budgetExtraLine(failed), "OpenCode Go · usage unknown ($1.20 used here in the last 30 days (4 sessions))");
  // A later reading failed: the last good limits stay, with why beside them.
  const kept = extraPlanRows({ ...st, opencode_usage_error: "opencode.ai didn't answer" }, now)[0];
  assert.equal(kept.use.kind, "windows");
  assert.equal(kept.limitsError, "Couldn't update the limits: opencode.ai didn't answer");
  // Off (or an older backend): exactly today's behaviour.
  assert.deepEqual(extraPlanRows({ ...st, opencode_usage: null }, now)[0].use, failed.use);
  assert.equal(extraPlanRows({ ...st, opencode_usage: null }, now)[0].limitsError, undefined);
});

test("Antigravity: its windows when agy usage was recognised, else one line; sign-in states", () => {
  const ag = (logged_in: boolean | null, usage: LadderStatus["antigravity_usage"] = null): LadderStatus => ({ ...base, antigravity: { installed: true, version: "1.6.3", logged_in }, antigravity_usage: usage });
  const r = extraPlanRows(ag(true))[0];
  assert.equal(r.name, "Antigravity");
  assert.equal(r.use.kind, "line");
  assert.match(r.use.kind === "line" ? r.use.text : "", /^Usage can't be read from here/);
  const w = { id: "agy:Gemini 4 Neon", label: "Gemini 4 Neon", kind: "", used_percent: 40, resets_ms: null, window_minutes: null, model: null, severity: null, binding: null, as_of_ms: 0, detail: null };
  const rw = extraPlanRows(ag(true, [w]))[0];
  assert.equal(rw.use.kind, "windows");
  assert.equal(budgetExtraLine(rw), "Antigravity · Gemini 4 Neon 40%");
  assert.equal(r.plan, null, "agy names no tier: no plan name, not a generic one");
  assert.equal(extraPlanRows({ ...base, antigravity: { installed: true, version: "1.6.3", logged_in: true, plan: "AI Pro" } })[0].plan, "AI Pro", "when the CLI does name it");
  assert.equal(cliState(ag(false), "antigravity"), "signed-out");
  assert.equal(budgetExtraLine(extraPlanRows(ag(false))[0]), "not signed in");
  assert.equal(cliState(ag(null), "antigravity"), "unknown");
  assert.equal(cliState(null, "antigravity"), "unchecked");
  assert.equal(cliState(base, "antigravity"), "missing");
});

test("each block says when its own CLI was last read; a refresh press is ignored while one reads or right after one", () => {
  assert.equal(extraCheckedMs(null, "opencode"), null);
  assert.equal(extraCheckedMs({ ...base, checked_ms: 50 }, "antigravity"), 50, "an older backend: the whole status's time");
  const st = { ...base, checked_ms: 50, opencode_checked_ms: 70, antigravity_checked_ms: 90 };
  assert.equal(extraCheckedMs(st, "opencode"), 70);
  assert.equal(extraCheckedMs(st, "antigravity"), 90);
  const rows = extraPlanRows({ ...st, opencode: { installed: true, version: "1", logged_in: true }, antigravity: { installed: true, version: "1", logged_in: false } });
  assert.deepEqual(
    rows.map((r) => [r.cli, r.checkedMs]),
    [
      ["opencode", 70],
      ["antigravity", 90],
    ],
  );
  assert.equal(refreshAllowed(null, 1_000, false), true);
  assert.equal(refreshAllowed(null, 1_000, true), false, "a read is running");
  assert.equal(refreshAllowed(10_000, 10_000 + REFRESH_GAP_MS - 1, false), false);
  assert.equal(refreshAllowed(10_000, 10_000 + REFRESH_GAP_MS, false), true);
});

test("the setup steps are the documented commands", () => {
  assert.equal(SETUP.antigravity.install, "curl -fsSL https://antigravity.google/cli/install.sh | bash");
  assert.equal(SETUP.antigravity.signIn, "agy");
  assert.equal(SETUP.opencode.install, "curl -fsSL https://opencode.ai/install | bash");
  assert.equal(SETUP.opencode.signIn, "opencode auth login");
  // Antigravity signs in for coool with a button, never a command on the person's own agy login (APP_SPEC "Ladder 3.15").
  assert.equal(AGY_SIGN_IN.label, "Sign in to Antigravity for coool");
  assert.equal(SIGN_IN.antigravity.cmd, AGY_SIGN_IN.label);
  assert.equal(SIGN_IN.antigravity.before, "Click");
  for (const t of [SIGN_IN.antigravity.after, AGY_SIGN_IN.note, SETUP.antigravity.signInNote]) assert.match(t, /never your agy login|apart from your own agy login/);
  assert.doesNotMatch(`${AGY_SIGN_IN.note} ${AGY_SIGN_IN.waiting}`, /Keychain|~\/\.gemini/);
  // An expired sign-in is said plainly, never as a plain "not signed in".
  assert.equal(agySignedOutWords({ ...base, antigravity: { installed: true, version: "1", logged_in: false, expired: true } }), "coool's Antigravity sign-in has expired: sign in again.");
  assert.equal(agySignedOutWords({ ...base, antigravity: { installed: true, version: "1", logged_in: false } }), "Not signed in for coool.");
});
