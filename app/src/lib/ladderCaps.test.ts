// Ladder's capability profile helpers (lib/ladderCaps.ts). Run: node --test app/src/lib/ladderCaps.test.ts

import assert from "node:assert/strict";
import { test } from "node:test";
import { ago, capKey, contextChoices, contextLabel, editable, laneItems, modelItems, outdated, probeLine, shownModels, sourceTip, type CapsView, type Fact, type LaneProfile, type ModelProfile, type ProbeRun } from "./ladderCaps.ts";

const f = <T>(v: T, src: Fact<T>["src"] = "default", how = ""): Fact<T> => ({ v, src, how });
const model = (id: string, over: Partial<ModelProfile> = {}): ModelProfile => ({
  cli: "codex",
  model: id,
  label: "",
  image_in: f(true, "listed"),
  video_in: f(false),
  audio_in: f(false),
  pdf_in: f(false),
  image_out: f(false),
  context_k: f(272, "listed"),
  speed: f("fast"),
  best: f(["coding"]),
  ...over,
});
const NOW = 1_000_000_000_000;
const run = (over: Partial<ProbeRun> = {}): ProbeRun => ({
  cli: "codex",
  version: "0.177.1",
  model: "gpt-6-luna",
  ran_ms: NOW - 3 * 60_000,
  results: [
    { probe: "image", ok: true, reply: "", note: "", secs: 1 },
    { probe: "shell", ok: true, reply: "", note: "", secs: 1 },
    { probe: "list-files", ok: true, reply: "", note: "", secs: 1 },
    { probe: "pdf", ok: false, reply: "", note: "", secs: 1 },
  ],
  ...over,
});
const view = (runs: ProbeRun[], over: Partial<CapsView> = {}): CapsView => ({ book: { models: [], lanes: [] }, runs, probing: [], versions: { codex: "0.177.1" }, overrides: {}, best: [], needs: [], ...over });

test("only a default or a set fact can be edited", () => {
  assert.equal(editable(f(true, "default")), true);
  assert.equal(editable(f(true, "set")), true);
  assert.equal(editable(f(true, "probed")), false);
  assert.equal(editable(f(true, "listed")), false);
  assert.equal(editable(null), false);
});

test("probe line: tested, not tested, testing, outdated, a failed run", () => {
  assert.equal(probeLine(view([run()]), "codex", NOW), "Tested gpt-6-luna on 0.177.1, 3 min ago: image yes · shell yes · list files yes · pdf no");
  assert.equal(probeLine(view([]), "codex", NOW), "Not tested yet");
  assert.equal(probeLine(view([run()], { probing: ["codex"] }), "codex", NOW), "Testing…");
  assert.match(probeLine(view([run()], { versions: { codex: "0.178.0" } }), "codex", NOW), /^Tested gpt-6-luna on 0\.177\.1, 3 min ago: outdated, this Mac has 0\.178\.0/);
  assert.equal(probeLine(view([run({ error: "not signed in", results: [] })]), "codex", NOW), "Tested gpt-6-luna on 0.177.1, 3 min ago: not signed in");
  // Another CLI's run doesn't count.
  assert.equal(probeLine(view([run({ cli: "claude" })]), "codex", NOW), "Not tested yet");
});

test("probe line: no answer and the video limit", () => {
  const r = run({
    cli: "antigravity",
    version: null,
    results: [
      { probe: "video", ok: null, reply: "", note: "", secs: 1 },
      { probe: "video-limit", ok: true, reply: "", note: "", limit_mb: 100, secs: 1 },
    ],
  });
  assert.equal(probeLine(view([r], { versions: {} }), "antigravity", NOW), "Tested gpt-6-luna, 3 min ago: video no answer · video limit 100 MB");
});

test("outdated needs both versions known and different", () => {
  assert.equal(outdated(run(), { codex: "0.177.1" }, "codex"), false);
  assert.equal(outdated(run(), { codex: "0.178.0" }, "codex"), true);
  assert.equal(outdated(run(), {}, "codex"), false);
  assert.equal(outdated(run({ version: null }), { codex: "0.178.0" }, "codex"), false);
  assert.equal(outdated(undefined, { codex: "1" }, "codex"), false);
});

test("age wording", () => {
  assert.equal(ago(NOW - 10_000, NOW), "just now");
  assert.equal(ago(NOW - 3 * 60_000, NOW), "3 min ago");
  assert.equal(ago(NOW - 5 * 3600_000, NOW), "5 h ago");
  assert.equal(ago(NOW - 3 * 86_400_000, NOW), "3 days ago");
});

test("context labels and choices", () => {
  assert.equal(contextLabel(272), "272k");
  assert.equal(contextLabel(1000), "1M");
  assert.equal(contextLabel(1500), "1.5M");
  assert.equal(contextLabel(1048), "1M", "a list's 1,048,576 tokens");
  assert.equal(contextLabel(4194), "4.2M");
  assert.deepEqual(contextChoices(272), [128, 200, 272, 400, 1000]);
  assert.deepEqual(contextChoices(256), [128, 200, 256, 272, 400, 1000]);
});

test("source tooltips", () => {
  assert.equal(sourceTip(f(true, "probed", "probed with agy 1.5.29: answered correctly"), "antigravity"), "probed with agy 1.5.29: answered correctly");
  assert.equal(sourceTip(f(true, "listed"), "codex"), "from codex's model list");
  assert.equal(sourceTip(f(true, "default"), "codex"), "default, not tested");
  assert.equal(sourceTip(f(true, "set"), "codex"), "set by you, not tested");
});

test("model items keep each fact's source; lane items hide a limit the lane doesn't have", () => {
  const items = modelItems(model("gpt-6-luna", { pdf_in: f(false, "probed", "probed") }));
  assert.deepEqual(items.map((i) => i.label), ["Image", "Video", "Audio", "PDF", "Image out"]);
  assert.equal(items[0].fact.src, "listed");
  assert.equal(items[3].fact.src, "probed");
  const lane = (names: boolean): LaneProfile => ({ cli: "codex", form: "codex exec", shell: f(true), file_search: f(true), edit: f(true), network: f(false), names_files_only: f(names), video_max_mb: null });
  assert.deepEqual(laneItems(lane(false)).map((i) => i.label), ["Shell", "File search", "Edits", "Network"]);
  assert.equal(laneItems(lane(true)).at(-1)?.label, "Names files only");
});

test("short model lists put the tier models first and fold the rest", () => {
  const ms = ["a", "b", "c", "d", "e", "f", "g"].map((id) => model(id));
  const s = shownModels(ms, ["f", "c"], false);
  assert.deepEqual(s.shown.map((m) => m.model), ["f", "c", "a", "b"]);
  assert.equal(s.hidden, 3);
  assert.equal(shownModels(ms, ["f", "c"], true).hidden, 0);
  assert.equal(shownModels(ms, ["f", "c"], true).shown.length, 7);
  // One model over the limit isn't worth a toggle.
  assert.equal(shownModels(ms.slice(0, 5), [], false).hidden, 0);
  // A Claude alias matches a full id in the tier.
  assert.equal(shownModels([model("opus"), model("haiku")], ["claude-haiku-5-5"], false, 1).shown[0].model, "haiku");
  // A probed model comes right after the tier models, so the tested one shows before "Show all".
  const tested = { ...model("z"), image_in: { v: true, src: "probed" as const, how: "probed" } };
  assert.equal(shownModels([...ms, tested], ["f"], false).shown[1].model, "z");
});

test("backend keys", () => {
  assert.equal(capKey("codex", "gpt-6-luna"), "codex/gpt-6-luna");
  assert.equal(capKey("antigravity"), "antigravity");
});
