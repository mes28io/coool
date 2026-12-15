// Self-test `device-helper` (APP_SPEC "Ladder 3.17"): a computer-use helper on the lead's devices, end to end in the
// real app against the stand-in CLIs (no model, no account, no network): the stand-in `claude`
// (app/scripts/readme-shots/standin-claude.py, "device helper demo") leads in "Accept edits" with Ladder on, asks
// `route` for computer use, spawns a Codex helper with `devices: true`, tries a second one at once and one on
// OpenCode, then waits. The stand-in `codex` lists the tools its `coool-device` server offers. app/scripts/
// devicehelper-e2e.sh sets it up and runs it. Not in `all`. Run it in the sandbox Mac, never on the person's own.
//
// Checks: `route` names gpt-6.1-terra with `devices: true` (or, with the stand-in's usage unknown, says why not); the helper is a child of the lead; its brief starts with
// coool's computer-use preamble; its `coool-device` server answers (the token coool gave it is accepted) with the
// Mac, Browser and iPhone tools and pilot_run; a second device helper and an OpenCode one are refused.

import { newChat } from "./lib/actions";
import { useChats } from "./lib/chat";
import { ladderStatusNow } from "./lib/ladder";
import { useStore } from "./store";

export interface DeviceHelperKit {
  dir: string;
  shot: (name: string, settle?: number) => Promise<unknown>;
  waitFor: <T>(what: string, f: () => T | null | undefined | false, ms?: number) => Promise<T>;
  step: (name: string, f: () => Promise<string | void>) => Promise<void>;
}

export function deviceHelperScenarios(k: DeviceHelperKit): Record<string, () => Promise<void>> {
  const { dir, shot, waitFor, step } = k;
  const texts = (id: number) => (useChats.getState().chats[id]?.items ?? []).filter((i) => i.kind === "text").map((i) => (i as { text: string }).text);
  return {
    async "device-helper"() {
      let lead = -1;
      await step("device-helper: a lead spawns a Codex computer-use helper on its devices", async () => {
        // The lead's Codex lanes come from the CLIs' status (the stand-in lists gpt-6.1-terra): wait for its first read.
        await waitFor("Codex in Ladder's status", () => ladderStatusNow()?.codex_models.some((m) => m.id === "gpt-6.1-terra") && ladderStatusNow()?.codex.logged_in, 30_000);
        const before = new Set(Object.keys(useChats.getState().chats).map(Number));
        await newChat({ provider: "claude", cwd: dir, model: "opus", permissionMode: "acceptEdits", prompt: "device helper demo", ladder: { on: true } });
        lead = (await waitFor("the lead chat", () => {
          const id = Object.keys(useChats.getState().chats).map(Number).find((i) => !before.has(i));
          return id === undefined ? null : { id };
        }, 20_000)).id;
        useStore.getState().open({ kind: "chat", id: lead });
        const kid = await waitFor("the helper chat", () => Object.values(useStore.getState().chatInfos).find((c) => c.helper?.parent === lead), 60_000);
        return `lead ${lead}, helper ${kid.id} (${kid.helper?.model})`;
      });
      await step("device-helper: route, the helper's device tools, one at a time, chat helpers only", async () => {
        const all = await waitFor("the lead's DEVHELPER lines", () => texts(lead).find((t) => t.startsWith("DEVHELPER route:")), 90_000);
        // Each part runs from its marker to the next one (the tools' answers span several lines).
        const line = (key: string) => {
          const at = all.indexOf(`DEVHELPER ${key}:`);
          if (at < 0) return "";
          const next = all.indexOf("\nDEVHELPER ", at + 1);
          return all.slice(at, next < 0 ? undefined : next);
        };
        const flat = (s: string) => s.replace(/\s+/g, "");
        // The stand-in's Codex usage can't be read: route says so rather than sending a device task to an unknown window.
        const routed = flat(line("route")).includes('"model":"gpt-6.1-terra"') && line("route").includes("devices: true");
        if (!routed && !line("route").includes("codex terra: Codex usage unknown")) throw new Error(`route: ${line("route").slice(0, 600)}`);
        if (!flat(line("spawn")).includes('"devices":')) throw new Error(`spawn: ${line("spawn").slice(0, 600)}`);
        if (!/drives these devices|being started on these devices/.test(line("second"))) throw new Error(`second: ${line("second").slice(0, 400)}`);
        if (!/`devices` is for a Claude or Codex chat helper/.test(line("opencode"))) throw new Error(`opencode: ${line("opencode").slice(0, 400)}`);
        const w = all.slice(all.indexOf("DEVHELPER wait:"));
        for (const want of ["DEVTOOLS count=", "mac_observe=yes", "browser_navigate=yes", "pilot_run=yes", "observe=yes", "preamble=yes"]) {
          if (!w.includes(want)) throw new Error(`no ${want} in: ${w.slice(0, 600)}`);
        }
        await shot("device-helper-lead", 400);
        return w.match(/DEVTOOLS[^"\\]*/)?.[0] ?? w.slice(0, 200);
      });
    },
  };
}
