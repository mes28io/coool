// Self-test `helper-ask` (APP_SPEC "Ladder": "A helper that needs you", CHAT_SPEC "Harmless file commands"), end to
// end in the real app against the stand-in CLI (no model, no account, no network): the stand-in `claude`
// (app/scripts/readme-shots/standin-claude.py, "helper ask demo") leads in "Accept edits" with Ladder on, spawns a
// Claude helper ("renders helper demo") and waits for it. app/scripts/helperask-e2e.sh sets it up and runs it. Not in
// `all`. Run it in the sandbox Mac, never on the person's own (it launches coool).
//
// Checks:
// - C: the helper's harmless copy from its own tool results is allowed by coool's judge, never asked: a "coool allowed"
//   line in the helper's chat, no permission card for it, the command it ran is coool's re-quoted copy
//   (`builtin cd -- … && /bin/cp …`), and renders/hero.png exists. The helper's `rm -rf renders/old` still asks.
// - A: the lead's first `wait` comes back early (about 20 s) with state needs_you, the command, a risk word and the
//   helper's title; its second `wait` does not come back for the same request.
// - B: under the lead's running `wait`, the helper's own approval card; its row reads "Product renders needs you";
//   Allow once there answers it in the helper's chat (the helper's card shows answered, renders/old is gone) and the
//   lead's wait returns the helper's result.

import { newChat } from "./lib/actions";
import { useChats, type Chat, type ChatItem } from "./lib/chat";
import { useStore } from "./store";

export interface HelperAskKit {
  dir: string;
  shot: (name: string, settle?: number) => Promise<unknown>;
  log: (line: string) => Promise<unknown>;
  sleep: (ms: number) => Promise<unknown>;
  waitFor: <T>(what: string, f: () => T | null | undefined | false, ms?: number) => Promise<T>;
  step: (name: string, f: () => Promise<string | void>) => Promise<void>;
}

type Tool = Extract<ChatItem, { kind: "tool" }>;
const $ = (s: string, root: ParentNode = document) => root.querySelector<HTMLElement>(s);
const text = (el: Element | null) => (el?.textContent ?? "").replace(/\s+/g, " ").trim();

export function helperAskScenarios(k: HelperAskKit): Record<string, () => Promise<void>> {
  const { dir, shot, sleep, waitFor, step } = k;
  const chat = (id: number): Chat | undefined => useChats.getState().chats[id];
  const texts = (id: number) => (chat(id)?.items ?? []).filter((i) => i.kind === "text").map((i) => (i as { text: string }).text);
  const said = (id: number, marker: string) => texts(id).find((t) => t.startsWith(marker));
  const waits = (id: number) => (chat(id)?.items ?? []).filter((i): i is Tool => i.kind === "tool" && /coool-ladder(__|\.)wait$/.test(i.name));

  return {
    async "helper-ask"() {
      let lead = -1;
      let kid = -1;
      const t0 = Date.now();
      await step("helper-ask: a lead in Accept edits spawns a Claude helper", async () => {
        const before = new Set(Object.keys(useChats.getState().chats).map(Number));
        await newChat({ provider: "claude", cwd: dir, model: "opus", permissionMode: "acceptEdits", prompt: "helper ask demo", ladder: { on: true } });
        // Wrapped: the first chat's id is 0, which waitFor would take for "not yet".
        lead = (await waitFor("the lead chat", () => {
          const id = Object.keys(useChats.getState().chats).map(Number).find((i) => !before.has(i));
          return id === undefined ? null : { id };
        }, 20_000)).id;
        useStore.getState().open({ kind: "chat", id: lead });
        kid = (await waitFor("the helper chat", () => Object.values(useStore.getState().chatInfos).find((c) => c.helper?.parent === lead), 60_000)).id;
        const failed = said(lead, "SPAWN-FAILED");
        if (failed) throw new Error(failed);
        return `lead ${lead}, helper ${kid} (${useStore.getState().chatInfos[kid]?.helper?.model})`;
      });

      await step("helper-ask C: the harmless copy is allowed by coool, the rm still asks", async () => {
        const auto = await waitFor("a coool allowed line in the helper's chat", () => chat(kid)?.items.find((i) => i.kind === "auto"), 60_000);
        if (auto.kind !== "auto" || !/\bcp\b/.test(auto.command) || !/tool results/.test(auto.reason)) throw new Error(`auto line: ${JSON.stringify(auto)}`);
        const perms = () => (chat(kid)?.items ?? []).filter((i) => i.kind === "permission") as Extract<ChatItem, { kind: "permission" }>[];
        const rm = await waitFor("the rm request in the helper's chat", () => perms().find((p) => /rm -rf renders\/old/.test(String((p.input as { command?: unknown } | null)?.command ?? ""))), 30_000);
        if (perms().some((p) => /\bcp\b/.test(String((p.input as { command?: unknown } | null)?.command ?? "")))) throw new Error("the copy was asked of the person too");
        if (rm.answer !== null) throw new Error(`the rm was answered without the person: ${rm.answer}`);
        useStore.getState().open({ kind: "chat", id: kid });
        await waitFor("the line on screen", () => $(`[data-auto-allowed="${auto.requestId}"]`), 10_000);
        await shot("helper-ask-helper-chat", 400);
        useStore.getState().open({ kind: "chat", id: lead });
        return `coool allowed: ${auto.command} · ${auto.reason}`;
      });

      await step("helper-ask A: the lead's wait comes back early with needs_you, once", async () => {
        const first = await waitFor("the lead's NEEDS-YOU line", () => said(lead, "NEEDS-YOU") ?? said(lead, "NO-NEEDS-YOU"), 90_000);
        if (!first.startsWith("NEEDS-YOU")) throw new Error(first.slice(0, 600));
        for (const want of ['"state":"needs_you"', "rm -rf renders/old", '"title":"Product renders"', "risky"]) {
          if (!first.replace(/\s+/g, "").includes(want.replace(/\s+/g, ""))) throw new Error(`no ${want} in: ${first.slice(0, 600)}`);
        }
        const secs = (Date.now() - t0) / 1000;
        if (secs < 15) throw new Error(`back after ${secs.toFixed(0)} s: sooner than the 20 s grace`);
        // The second wait must not come back for the same request: still running 5 s later.
        const second = await waitFor("the second wait", () => waits(lead)[1], 20_000);
        await sleep(5_000);
        if (waits(lead)[1]?.endTs !== null || said(lead, "HELPER-DONE")) throw new Error(`the second wait ended on the same request: ${waits(lead)[1]?.output?.slice(0, 300)}`);
        return `back after ${secs.toFixed(0)} s; second wait ${second.key} still running`;
      });

      await step("helper-ask B: the helper's card under the lead's wait; Allow once there answers it in the helper's chat", async () => {
        const row = await waitFor("the needs-you wait row", () => $('[data-step-family="ladder-wait"][data-needs-you]'), 20_000);
        if (!/Product renders needs you/.test(text(row))) throw new Error(`row: ${text(row).slice(0, 200)}`);
        const card = await waitFor("the helper's card", () => $(`[data-helper-ask="${kid}"] [data-approval]`, row), 10_000);
        if (!/rm -rf renders\/old/.test(text(card))) throw new Error(`card: ${text(card).slice(0, 300)}`);
        await shot("helper-ask-lead-card", 400);
        const allow = $("[data-allow-once]", card);
        if (!allow) throw new Error("no Allow once on the card");
        allow.click();
        await waitFor("the helper's request answered", () => (chat(kid)?.items ?? []).some((i) => i.kind === "permission" && i.answer === "allow"), 15_000);
        const done = await waitFor("the helper's result", () => said(kid, "RENDERS-DONE"), 30_000);
        const ran = JSON.parse(done.match(/copy=(\S+)/)?.[1] ?? "null") as [string, number] | null;
        // The copy ran through coool's file helper (it checks and copies itself), not /bin/cp.
        if (!ran || !/^builtin cd -- .+ && .+ --coool-safe-fs cp --root .+ --from .+tool-results -- /.test(ran[0]) || ran[1] !== 0) throw new Error(`the copy ran as: ${JSON.stringify(ran)}`);
        const files = JSON.parse(done.match(/files=(\S+)/)?.[1] ?? "[]") as string[];
        if (!files.includes("hero.png") || files.includes("old")) throw new Error(`renders/: ${files.join(", ")}`);
        const back = await waitFor("the lead's wait returns", () => said(lead, "HELPER-DONE"), 30_000);
        if (!/RENDERS-DONE/.test(back)) throw new Error(back.slice(0, 400));
        await waitFor("the row settles", () => !$('[data-step-family="ladder-wait"][data-needs-you]'), 10_000);
        await shot("helper-ask-lead-done", 400);
        return `copy ran as ${ran[0]}; renders/ ${files.join(", ")}`;
      });

      await step("helper-ask: the Settings switch is on by default and counts the allowed commands", async () => {
        useStore.getState().openSettings("general");
        const row = await waitFor("the Approvals row", () => $('[data-setting="safe-commands"]'), 10_000);
        const on = $('[role="switch"]', row)?.getAttribute("aria-checked");
        if (on !== "true") throw new Error(`the switch reads ${on}`);
        if (!/1 command allowed in open chats/.test(text(row))) throw new Error(`no count: ${text(row).slice(0, 300)}`);
        await shot("helper-ask-settings", 400);
        useStore.getState().closeSettings();
        return text(row).slice(0, 240);
      });
    },
  };
}
