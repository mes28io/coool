// Self-test `opencode-chat` (APP_SPEC "Ladder 3.9"): an OpenCode chat end to end in the real app, closed and reopened,
// against the stand-in `opencode` (app/scripts/standin-acp.py: no model, no account, no network) inside coool's wall.
// app/scripts/opencodechat-e2e.sh sets it up (OpenCode chats on, nothing to set) and runs it. Not in `all`. Run it in the
// sandbox Mac, never on the person's own (it launches coool).
//
// Steps, with the log markers the driver checks the folder and the processes at:
//   plan chat: a read, then an edit the read-only wall refuses                      PLAN-DONE (no out.txt; read-only wall)
//   build chat: an allowed edit (out.txt), a refused protected edit (AGENTS.md: coool's notice), coool's `run` tool
//                                                                                   BUILD-DONE (out.txt, built.txt, no AGENTS.md; workspace-write wall)
//   the chat is stopped; its row comes back from coool's own record (sidebar), and resuming it reopens the same session
//   in build mode: the earlier prompts shown once each, the "Reopened" notice, a new turn edits out.txt again
//                                                                                   REOPENED (workspace-write wall again), EDITED-AGAIN
//   Restore files only, to before turn 1 (a turn of the earlier run, from coool's record) REWIND-FILES-BACK (out.txt and built.txt gone)

import { newChat, resumeSession } from "./lib/actions";
import { api } from "./lib/backend";
import { useChats, type ChatItem } from "./lib/chat";
import { useRewind } from "./lib/rewind";
import { useStore } from "./store";

export interface OpenCodeChatKit {
  dir: string;
  shot: (name: string, settle?: number) => Promise<unknown>;
  log: (line: string) => Promise<unknown>;
  sleep: (ms: number) => Promise<unknown>;
  waitFor: <T>(what: string, f: () => T | null | undefined | false, ms?: number) => Promise<T>;
  step: (name: string, f: () => Promise<string | void>) => Promise<void>;
}

const $ = (s: string, root: ParentNode = document) => root.querySelector<HTMLElement>(s);
const $all = (s: string, root: ParentNode = document) => [...root.querySelectorAll<HTMLElement>(s)];
const text = (el: Element | null) => (el?.textContent ?? "").replace(/\s+/g, " ").trim();
const setValue = (el: HTMLTextAreaElement, v: string) => {
  Object.getOwnPropertyDescriptor(HTMLTextAreaElement.prototype, "value")!.set!.call(el, v);
  el.dispatchEvent(new Event("input", { bubbles: true }));
};

/** The command the build chat runs through coool's `run` tool (the driver checks built.txt). */
export const RUN_COMMAND = "echo built > built.txt && cat built.txt";

export function openCodeChatScenarios(k: OpenCodeChatKit): Record<string, () => Promise<void>> {
  const { dir, shot, log, sleep, waitFor, step } = k;
  const chats = () => useChats.getState().chats;
  const items = (id: number): ChatItem[] => chats()[id]?.items ?? [];
  const turns = (id: number) => items(id).filter((i) => i.kind === "turn").length;
  const said = (id: number) => items(id).filter((i) => i.kind === "text").map((i) => (i as { text: string }).text).join("\n");
  const prompts = (id: number) => items(id).filter((i) => i.kind === "prompt").map((i) => (i as { text: string }).text);
  const notices = (id: number) => items(id).filter((i) => i.kind === "notice").map((i) => (i as { text: string }).text);

  /** A new chat (the first chat's id is 0, which waitFor would take for "not yet": wrapped). */
  async function fresh(started: () => Promise<unknown>): Promise<number> {
    const before = new Set(Object.keys(chats()).map(Number));
    await started();
    const id = (await waitFor("the new chat", () => {
      const n = Object.keys(chats()).map(Number).find((i) => !before.has(i));
      return n === undefined ? null : { n };
    }, 20_000)).n;
    useStore.getState().open({ kind: "chat", id });
    return id;
  }

  async function start(mode: "plan" | "build", prompt: string): Promise<number> {
    const id = await fresh(() => newChat({ provider: "opencode", cwd: dir, permissionMode: mode, prompt }));
    await waitFor("the first turn to end", () => turns(id) > 0, 60_000);
    return id;
  }

  /** Sends a message through the composer; returns once the next turn has ended. */
  async function say(id: number, msg: string) {
    const was = turns(id);
    const ta = await waitFor("the chat composer", () => $all("[data-main] textarea").find((t) => !t.closest("form") && !t.closest(".xterm")) as HTMLTextAreaElement | undefined, 10_000);
    ta.focus();
    setValue(ta, msg);
    await sleep(200);
    ta.dispatchEvent(new KeyboardEvent("keydown", { key: "Enter", bubbles: true, cancelable: true }));
    await waitFor("the next turn to end", () => turns(id) > was, 60_000);
    await sleep(500);
  }

  async function stop(id: number) {
    await api().chatStop(id);
    await waitFor("the chat to end", () => !chats()[id]?.running, 20_000);
  }

  return {
    async "opencode-chat"() {
      let plan = -1;
      let build = -1;
      let sid = "";
      let again = -1;

      await step("opencode-chat: the New session sheet offers OpenCode (never Antigravity), plan or build, with build's line", async () => {
        useStore.getState().setSheet({ kind: "new", cwd: dir, provider: "opencode" });
        await waitFor("the sheet", () => $("[data-ns-sheet]"), 5_000);
        const agents = await waitFor("the agents", () => {
          const a = $all("[data-ns-agent]").map((b) => b.dataset.nsAgent ?? "");
          return a.includes("opencode") ? a : null;
        }, 15_000);
        if (agents.includes("antigravity")) throw new Error(`agents ${agents.join(",")}`);
        if ($("[data-ns-agent=opencode]")?.getAttribute("aria-checked") !== "true") throw new Error("OpenCode isn't selected");
        await waitFor("plan's line", () => $("[data-ns-opencode-note=plan]"), 5_000);
        $("[data-ns-mode]")?.closest("button")?.click();
        const modes = await waitFor("the modes", () => {
          const m = $all("[data-mode-option]").map((b) => b.dataset.modeOption ?? "");
          return m.length ? m : null;
        }, 5_000);
        if (modes.slice().sort().join(",") !== "build,plan") throw new Error(`modes ${modes.join(",")}`);
        $("[data-mode-option=build]")?.click();
        const note = await waitFor("build's line", () => $("[data-ns-opencode-note=build]"), 5_000);
        if (!/without asking/.test(text(note))) throw new Error(`the line: ${text(note)}`);
        await shot("opencode-new-session-build", 400);
        useStore.getState().setSheet(null);
        await waitFor("the sheet gone", () => !$("[data-ns-sheet]"), 5_000);
        return `agents ${agents.join(",")}; modes ${modes.join(",")}`;
      });

      await step("opencode-chat: a plan chat reads, and its read-only wall refuses an edit", async () => {
        plan = await start("plan", "read the note");
        const c = chats()[plan];
        if (c.permissionMode !== "plan") throw new Error(`mode ${c.permissionMode}`);
        if (!/The note says: plan me/.test(said(plan))) throw new Error(`the read: ${said(plan).slice(0, 300)}`);
        await say(plan, "edit inside");
        if (!/Could not write out\.txt/.test(said(plan))) throw new Error(`the edit in plan mode: ${said(plan).slice(-300)}`);
        await shot("opencode-chat-plan", 400);
        await log("PLAN-DONE");
        await sleep(3_000);
        await stop(plan);
        return `chat ${plan}, session ${c.sessionId}`;
      });

      await step("opencode-chat: a build chat edits out.txt; coool refuses AGENTS.md; `run` goes through coool's tool", async () => {
        build = await start("build", "edit inside");
        const c = chats()[build];
        if (c.permissionMode !== "build") throw new Error(`mode ${c.permissionMode}`);
        if (!/Wrote out\.txt/.test(said(build))) throw new Error(`the edit: ${said(build).slice(0, 300)}`);
        await say(build, "edit protected");
        const refused = notices(build).find((n) => n.includes("coool refused an edit to AGENTS.md"));
        if (!refused) throw new Error(`no refusal notice: ${notices(build).join(" | ")}`);
        await say(build, `run: ${RUN_COMMAND}`);
        if (!/Ran it\./.test(said(build))) throw new Error(`the run: ${said(build).slice(-300)}`);
        sid = chats()[build].sessionId ?? "";
        if (!sid) throw new Error("no session id");
        await shot("opencode-chat-build", 400);
        await log("BUILD-DONE");
        await sleep(3_000);
        return `chat ${build}, session ${sid}; ${turns(build)} turns; "${refused}"`;
      });

      await step("opencode-chat: closed, it is listed from coool's own record and reopens the same session in build mode", async () => {
        await stop(build);
        const s = await waitFor("its session in the list", () => useStore.getState().sessions.find((x) => x.provider === "opencode" && x.id === sid), 60_000);
        const row = await waitFor("its sidebar row", () => $(`[data-session-row="opencode:${sid}"]`), 20_000);
        if (!/edit inside/.test(text(row))) throw new Error(`row: ${text(row)}`);
        await shot("opencode-chat-closed", 300);
        again = await fresh(() => resumeSession(s));
        await waitFor("ready", () => chats()[again]?.ready && chats()[again]?.sessionId, 60_000);
        const c = chats()[again];
        if (c.sessionId !== sid) throw new Error(`reopened session ${c.sessionId}, want ${sid}`);
        if (c.permissionMode !== "build") throw new Error(`reopened in ${c.permissionMode}`);
        if (c.openFailed) throw new Error(`open failed: ${c.openFailed.error}`);
        await waitFor("the Reopened notice", () => notices(again).some((n) => n.startsWith("Reopened this OpenCode chat")), 20_000);
        const p = prompts(again);
        for (const want of ["edit inside", "edit protected", `run: ${RUN_COMMAND}`]) {
          const n = p.filter((x) => x === want).length;
          if (n !== 1) throw new Error(`"${want}" shown ${n} times: ${p.join(" | ")}`);
        }
        await shot("opencode-chat-reopened", 400);
        await log("REOPENED");
        await sleep(3_000);
        await say(again, "edit again");
        if (!/Wrote out\.txt/.test(said(again))) throw new Error(`the new turn: ${said(again).slice(-300)}`);
        await log("EDITED-AGAIN");
        await sleep(3_000);
        return `chat ${again}: ${p.length} earlier prompts, row "${text(row).slice(0, 80)}"`;
      });

      await step("opencode-chat: Restore files only to before turn 1 (a turn of the earlier run)", async () => {
        await waitFor("the checkpoints card", () => $(`[data-chat-timeline="${again}"] [data-checkpoints]`), 30_000);
        const btn = await waitFor("the first prompt's Rewind to here", () => $(`[data-chat-timeline="${again}"] [data-prompt-rewind]`), 10_000);
        btn.click();
        const sheet = await waitFor("the rewind sheet", () => $("[data-rewind-sheet]"), 10_000);
        await waitFor("the plan", () => $all("[data-rewind-file]", sheet).length > 0 || $("[data-rewind-blocked]", sheet), 20_000);
        const title = text($(".text-title", sheet));
        if (!/^Rewind to before turn 1\?/.test(title)) throw new Error(`title: ${title}`);
        const files = $all("[data-rewind-file]", sheet).map((f) => f.dataset.rewindFile ?? "").sort();
        await shot("opencode-chat-rewind-plan", 400);
        const b = $("[data-rewind-files-only]") as HTMLButtonElement | null;
        if (!b || b.disabled) throw new Error(`Restore files only is not available: ${text(sheet).slice(0, 300)}`);
        b.click();
        await waitFor("the sheet gone", () => !$("[data-rewind-sheet]"), 20_000);
        const st = await waitFor("a recorded rewind", () => {
          const r = useRewind.getState().states[again]?.rewinds ?? [];
          return r.length ? r : null;
        }, 20_000);
        await shot("opencode-chat-rewound", 400);
        await log("REWIND-FILES-BACK");
        await sleep(4_000);
        return `${title} | ${files.join(", ")} | files only: ${st[st.length - 1].files_only}`;
      });
    },
  };
}
