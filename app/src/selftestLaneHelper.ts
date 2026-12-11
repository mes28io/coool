// Self-test `lane-helper` (APP_SPEC "Ladder 3.4"): Ladder's `spawn` on OpenCode and Antigravity, end to end in the
// real app, against the stand-in CLIs (no model, no account, no network): the stand-in `claude`
// (app/scripts/readme-shots/standin-claude.py, "lane helper demo") calls coool-ladder's `spawn` and `wait` as the real
// CLI would; the stand-in `opencode` and `agy` (app/scripts/lanehelper/) run inside coool's lane wall.
// app/scripts/lanehelper-e2e.sh sets it up and runs it. Not in `all`. Run it in the sandbox Mac, never on the
// person's own (it launches coool).
//
// Checks: the OpenCode helper shows under the lead in the sidebar (its mark, title, state) and as a card in the lead's
// Jobs panel; its pane shows the brief, the "runs once and reports back" line, the streamed answer and no composer;
// the Antigravity helper streams before it ends; Stop in its pane ends it (state stopped); the lead's `wait` results
// carry the lane shape (kind "lane", state, exit, answer).

import { newChat } from "./lib/actions";
import { useChats } from "./lib/chat";
import { laneKey } from "./lib/laneHelpers";
import { refreshLaneHelpers, useLaneHelpers } from "./lib/laneHelpersLive";
import { useStore } from "./store";

export interface LaneHelperKit {
  dir: string;
  shot: (name: string, settle?: number) => Promise<unknown>;
  log: (line: string) => Promise<unknown>;
  sleep: (ms: number) => Promise<unknown>;
  waitFor: <T>(what: string, f: () => T | null | undefined | false, ms?: number) => Promise<T>;
  step: (name: string, f: () => Promise<string | void>) => Promise<void>;
}

const $ = (s: string, root: ParentNode = document) => root.querySelector<HTMLElement>(s);
const text = (el: Element | null) => (el?.textContent ?? "").replace(/\s+/g, " ").trim();

export function laneHelperScenarios(k: LaneHelperKit): Record<string, () => Promise<void>> {
  const { dir, shot, sleep, waitFor, step } = k;
  const chats = () => useChats.getState().chats;
  const rows = () => useLaneHelpers.getState().rows;
  const texts = (id: number) => (chats()[id]?.items ?? []).filter((i) => i.kind === "text").map((i) => (i as { text: string }).text);
  const poll = async <T>(what: string, f: () => T | null | undefined | false, ms: number) =>
    waitFor(what, () => {
      refreshLaneHelpers();
      return f();
    }, ms);

  return {
    async "lane-helper"() {
      let lead = 0;
      await step("lane-helper: a Claude chat with Ladder on spawns an OpenCode helper", async () => {
        const before = new Set(Object.keys(chats()).map(Number));
        await newChat({ provider: "claude", cwd: dir, model: "opus", permissionMode: "default", prompt: "lane helper demo", ladder: { on: true } });
        // Wrapped: the first chat's id is 0, which waitFor would take for "not yet".
        lead = (await waitFor("the lead chat", () => {
          const id = Object.keys(chats()).map(Number).find((i) => !before.has(i));
          return id === undefined ? null : { id };
        }, 20_000)).id;
        useStore.getState().open({ kind: "chat", id: lead });
        const r = await poll("its OpenCode helper", () => rows().find((x) => x.cli === "opencode"), 30_000);
        return `helper ${r.id}: ${r.model} · ${r.state} · ${r.write ? "may edit" : "read-only"}`;
      });

      await step("lane-helper: the OpenCode helper ends with its answer; sidebar row, Jobs card, pane", async () => {
        const r = await poll("it to finish", () => rows().find((x) => x.cli === "opencode" && x.state !== "running"), 60_000);
        if (r.state !== "done") throw new Error(`state ${r.state}: ${r.why}`);
        const row = await waitFor("its sidebar row", () => $(`[data-lane-row="${r.id}"]`), 10_000);
        if (!$('[role="img"][aria-label="OpenCode"]', row)) throw new Error("no OpenCode mark on the row");
        const card = await waitFor("its Jobs card", () => $(`[data-agent-panel-card="lanehelper:${r.id}"]`), 10_000);
        await shot("lane-helper-jobs", 400);
        row.click();
        const pane = await waitFor("its pane", () => $(`[data-lane-helper-pane="${r.id}"]`), 10_000);
        await waitFor("the answer in the transcript", () => /LANE-ANSWER/.test(text($("[data-lane-output]", pane))), 10_000);
        if (!/runs once and reports back to/.test(text($("[data-lane-once]", pane)))) throw new Error("no 'runs once' line");
        if (!/Say LANE-ANSWER/.test(text($("[data-lane-brief]", pane)))) throw new Error("no brief");
        if ($("textarea", pane)) throw new Error("a composer in a lane helper's pane");
        await shot("lane-helper-pane-done", 300);
        return `card "${text(card)}"; pane footer "${text($("[data-lane-footer]", pane))}"`;
      });

      await step("lane-helper: the Antigravity helper streams before it ends, and Stop in its pane ends it", async () => {
        const r = await poll("the Antigravity helper", () => rows().find((x) => x.cli === "antigravity"), 30_000);
        useStore.getState().open({ kind: "session", key: laneKey(r.id) });
        const pane = await waitFor("its pane", () => $(`[data-lane-helper-pane="${r.id}"]`), 10_000);
        await waitFor("live output", () => /tick 2/.test(text($("[data-lane-output]", pane))), 20_000);
        if (rows().find((x) => x.id === r.id)?.state !== "running") throw new Error("it ended before the output was seen");
        await shot("lane-helper-pane-running", 200);
        $("[data-lane-stop]", pane)?.click();
        const end = await poll("it to stop", () => rows().find((x) => x.id === r.id && x.state !== "running"), 15_000);
        if (end.state !== "stopped") throw new Error(`state ${end.state}`);
        await waitFor("the pane says so", () => $(`[data-lane-helper-pane="${r.id}"][data-state="stopped"]`), 10_000);
        await shot("lane-helper-pane-stopped", 300);
        return `stopped after ${Math.round(((end.ended ?? 0) - end.started) / 1000)} s; last "${end.last}"`;
      });

      await step("lane-helper: the lead's wait results carry the lane shape", async () => {
        const reply = await waitFor("the lead's reply", () => texts(lead).find((t) => t.startsWith("LANES")), 30_000);
        for (const want of ['"kind":"lane"', '"state":"done"', "LANE-ANSWER", '"state":"stopped"']) {
          if (!reply.replace(/\s+/g, "").includes(want.replace(/\s+/g, ""))) throw new Error(`no ${want} in: ${reply.slice(0, 600)}`);
        }
        await sleep(200);
        return reply.slice(0, 400);
      });
    },
  };
}
