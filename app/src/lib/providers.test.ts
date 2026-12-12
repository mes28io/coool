// Unit tests for lib/providers.ts: `node --test app/src/lib/providers.test.ts` (Node 22.6+ strips the types).

import { test } from "node:test";
import assert from "node:assert/strict";
import { canRewind, chatModels, chatProviders, cliFound, cliPath, isLegacyProvider, modelMark, planUsage, PROVIDER_CAPS, PROVIDER_NAME, PROVIDER_SHORT, PROVIDERS, reopensFromOwnRecord } from "./providers.ts";
import { START_MODES } from "./startModes.ts";

const ALL = ["claude", "codex", "opencode", "antigravity"];
const env = (extra: object = {}) => ({ home: "/h", claude: "/bin/claude", codex: null, ...extra });

test("PROVIDERS is the four providers in picker order, and every table keyed by provider has all four", () => {
  assert.deepEqual([...PROVIDERS], ALL);
  for (const table of [PROVIDER_NAME, PROVIDER_SHORT, PROVIDER_CAPS, START_MODES]) assert.deepEqual(Object.keys(table).sort(), [...ALL].sort());
});

test("names: the short form only differs for Claude Code", () => {
  assert.equal(PROVIDER_NAME.claude, "Claude Code");
  assert.equal(PROVIDER_SHORT.claude, "Claude");
  assert.equal(PROVIDER_NAME.codex, "Codex");
  assert.equal(PROVIDER_NAME.opencode, "OpenCode");
  assert.equal(PROVIDER_SHORT.antigravity, "Antigravity");
});

test("capabilities mirror crates/core/src/model.rs", () => {
  for (const p of ["claude", "codex"] as const) assert.ok(Object.values(PROVIDER_CAPS[p]).every((v) => v === true));
  for (const p of ["opencode", "antigravity"] as const) {
    const c = PROVIDER_CAPS[p];
    assert.equal(c.chat, true);
    assert.equal(c.resume, true);
    for (const k of ["terminal", "history", "steer", "fork", "rewindConversation", "handoff", "ladderLead"] as const) assert.equal(c[k], false, `${p}.${k}`);
  }
  assert.equal(PROVIDER_CAPS.opencode.limits, true);
  assert.equal(PROVIDER_CAPS.antigravity.limits, false);
  // Every provider's files can be rewound; ACP chats' conversations can't.
  for (const p of ["claude", "codex", "opencode", "antigravity"] as const) {
    assert.equal(PROVIDER_CAPS[p].rewindFiles, true, p);
    assert.equal(canRewind(p), true, p);
  }
});

test("a reopened ACP chat shows its earlier turns from coool's own record; Claude and Codex from their transcripts", () => {
  assert.equal(reopensFromOwnRecord("opencode"), true);
  assert.equal(reopensFromOwnRecord("antigravity"), true);
  assert.equal(reopensFromOwnRecord("claude"), false);
  assert.equal(reopensFromOwnRecord("codex"), false);
});

test("chatProviders: Claude and Codex unless the backend says more, always in picker order", () => {
  assert.deepEqual(chatProviders(null), ["claude", "codex"]);
  assert.deepEqual(chatProviders(undefined), ["claude", "codex"]);
  assert.deepEqual(chatProviders(env()), ["claude", "codex"]);
  assert.deepEqual(chatProviders(env({ chat_providers: ["claude", "codex"] })), ["claude", "codex"]);
  assert.deepEqual(chatProviders(env({ chat_providers: ["antigravity", "opencode", "codex", "claude"] })), ALL);
  assert.deepEqual(chatProviders(env({ chat_providers: ["codex", "opencode"] })), ["codex", "opencode"]);
  assert.deepEqual(chatProviders(env({ chat_providers: ["claude", "gemini", "codex"] as never })), ["claude", "codex"]);
  assert.deepEqual(chatProviders(env({ chat_providers: [] })), []);
});

test("legacy providers have CLI paths, plan usage and start modes; the new ones get null, never a Claude or Codex answer", () => {
  assert.equal(isLegacyProvider("claude"), true);
  assert.equal(isLegacyProvider("opencode"), false);
  assert.equal(cliPath(env(), "claude"), "/bin/claude");
  assert.equal(cliPath(env(), "codex"), null);
  assert.equal(cliPath(env(), "opencode"), null);
  assert.equal(cliPath(null, "claude"), null);
  assert.equal(cliFound(null, "codex"), true);
  assert.equal(cliFound(env(), "claude"), true);
  assert.equal(cliFound(env(), "codex"), false);
  const u = { claude: { plan: "Max" }, codex: null } as never;
  assert.deepEqual(planUsage(u, "claude"), { plan: "Max" });
  assert.equal(planUsage(u, "antigravity"), null);
  assert.equal(planUsage(null, "claude"), null);
  assert.deepEqual(START_MODES.antigravity.map((m) => m.id), ["plan", "default"]);
});

test("chatModels: what chats reported, else the Ladder's lists for OpenCode and Antigravity only", () => {
  const st = { opencode_models: [{ id: "opencode-go/glm-5.2", label: "GLM" }], antigravity_models: [{ id: "gemini-4-hydrogen-low", label: "G" }] };
  assert.deepEqual(chatModels("opencode", [], st), st.opencode_models);
  assert.deepEqual(chatModels("antigravity", undefined, st), st.antigravity_models);
  assert.deepEqual(chatModels("codex", [], st), []);
  assert.deepEqual(chatModels("claude", undefined, null), []);
  const seen = [{ id: "x", label: "X" }];
  assert.deepEqual(chatModels("opencode", seen, st), seen);
  assert.deepEqual(chatModels("opencode", [], null), []);
  // A model listed without a label is named by its id, less the prefix.
  const bare = { opencode_models: [{ id: "opencode-go/glm-5.3-flash", label: "" }, { id: "opencode-go/kimi-k3", label: "Kimi K3" }] };
  assert.deepEqual(chatModels("opencode", undefined, bare), [{ id: "opencode-go/glm-5.3-flash", label: "glm-5.3-flash" }, { id: "opencode-go/kimi-k3", label: "Kimi K3" }]);
});

test("modelMark: an OpenCode chat's rows carry OpenCode's mark whatever the model's name", () => {
  assert.equal(modelMark("opencode-go/kimi-k3", "opencode"), "opencode");
  assert.equal(modelMark("claude-sonnet-5", "opencode"), "opencode", "a model named like Claude's, run by OpenCode");
  assert.equal(modelMark("gpt-6.2-sol", "opencode"), "opencode");
  assert.equal(modelMark("gemini-4-hydrogen-low", "antigravity"), "antigravity");
  // Claude Code and Codex chats (and no chat known): the model's vendor.
  assert.equal(modelMark("gpt-6.2-sol", "claude"), "codex");
  assert.equal(modelMark("claude-opus-5-5", "codex"), "claude");
  assert.equal(modelMark("o4-mini"), "codex");
  assert.equal(modelMark("sonnet", null), "claude");
});
