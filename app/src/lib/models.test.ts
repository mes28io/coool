import assert from "node:assert/strict";
import { test } from "node:test";
import { newestModels } from "./models.ts";

const list = (...labels: string[]) => labels.map((label) => ({ id: label.toLowerCase(), label }));
const names = (l: { label: string }[]) => l.map((m) => m.label);

test("the menu shows the newest of each line, and the one in use", () => {
  const claude = list("Opus 5.6", "Sonnet 5.6", "Haiku 5.5", "Opus 5.5", "Fable 5.1", "Opus 4.10", "Opus 4.9", "Fable 5");
  const a = newestModels(claude, "opus 4.9");
  assert.deepEqual(names(a.shown), ["Opus 5.6", "Sonnet 5.6", "Haiku 5.5", "Fable 5.1", "Opus 4.9"]);
  assert.deepEqual(names(a.older), ["Opus 5.5", "Opus 4.10", "Fable 5"]);
  const gpt = newestModels(list("GPT-6.3-Astra", "GPT-6.2-Astra", "GPT-6.2-Sol", "GPT-6.1 Terra", "GPT-6.1-Sol", "GPT-6-Luna", "GPT-5.6-Luna"));
  assert.deepEqual(names(gpt.shown), ["GPT-6.3-Astra", "GPT-6.2-Sol", "GPT-6.1 Terra", "GPT-6-Luna"]);
  // Hiding one saves nothing.
  assert.equal(newestModels(list("Opus 5.6", "Opus 5.5")).older.length, 0);
  assert.deepEqual(names(newestModels(list("kimi-k3.1-pro", "deepseek-v4-pro", "glm-5.4")).shown), ["kimi-k3.1-pro", "deepseek-v4-pro", "glm-5.4"]);
  // Google's: every effort is a model of its own there.
  const agy = newestModels(list("Gemini Neon (High)", "Gemini Neon (XHigh)", "Gemini Neon (Low)", "Gemini Carbon (Medium)", "Gemini Carbon (High)", "Claude Opus 5.5 (Low)"), "gemini neon (low)");
  assert.deepEqual(names(agy.shown), ["Gemini Neon (High)", "Gemini Neon (Low)", "Gemini Carbon (High)", "Claude Opus 5.5 (Low)"]);
});
