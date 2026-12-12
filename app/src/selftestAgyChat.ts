// Self-test `agy-chat` (APP_SPEC "Ladder 3.11"): an Antigravity chat end to end in the real app, closed and reopened,
// against the stand-in `agy` (app/scripts/standin-agy-acp.zsh: zsh builtins only, no model, no account, no network)
// inside coool's wall. app/scripts/agychat-e2e.sh sets it up (a debug build, COOOL_AGY_CHATS=1) and runs it. Not in
// `all`. Run it in the sandbox Mac, never on the person's own (it launches coool).
//
// Steps, with the log markers the driver checks the folder and the processes at:
//   the New session sheet offers Antigravity, plan or build (agy's `default`), with build's line
//   plan chat: a read, then an edit coool refuses (read-only)                      PLAN-DONE (no out.txt; read-only wall)
//   build chat: an allowed edit (out.txt), a refused protected edit (AGENTS.md), its own shell's command refused by
//   coool, coool's `run` tool, and its own shell tried without asking (the wall starts nothing)
//                                                                                  BUILD-DONE (out.txt, built.txt, no AGENTS.md,
//                                                                                  no shell.txt; workspace-write wall, shell denied)
//   the chat is stopped; its row comes back from coool's own record, and resuming it reopens the same session in build
//                                                                                  REOPENED, EDITED-AGAIN
//   Restore files only, to before turn 1                                           REWIND-FILES-BACK (out.txt and built.txt gone)
//   a new build chat reports a command it never asked about: coool stops it         STOPPED-UNASKED (no stand-in left)

import { newChat, resumeSession } from "./lib/actions";
import { api } from "./lib/backend";
import { useChats, type ChatItem } from "./lib/chat";
import { useRewind } from "./lib/rewind";
import { useStore } from "./store";
import type { OpenCodeChatKit } from "./selftestOpenCodeChat";

const $ = (s: string, root: ParentNode = document) => root.querySelector<HTMLElement>(s);
const $all = (s: string, root: ParentNode = document) => [...root.querySelectorAll<HTMLElement>(s)];
const text = (el: Element | null) => (el?.textContent ?? "").replace(/\s+/g, " ").trim();
const setValue = (el: HTMLTextAreaElement, v: string) => {
  Object.getOwnPropertyDescriptor(HTMLTextAreaElement.prototype, "value")!.set!.call(el, v);
  el.dispatchEvent(new Event("input", { bubbles: true }));
};

/** The command the build chat runs through coool's `run` tool (the driver checks built.txt). */
export const AGY_RUN_COMMAND = "echo built > built.txt && cat built.txt";

export function agyChatScenarios(k: OpenCodeChatKit): Record<string, () => Promise<void>> {
  const { dir, shot, log, sleep, waitFor, step } = k;
  const chats = () => useChats.getState().chats;
  const items = (id: number): ChatItem[] => chats()[id]?.items ?? [];
  const turns = (id: number) => items(id).filter((i) => i.kind === "turn").length;
  const said = (id: number) => items(id).filter((i) => i.kind === "text").map((i) => (i as { text: string }).text).join("\n");
  const prompts = (id: number) => items(id).filter((i) => i.kind === "prompt").map((i) => (i as { text: string }).text);
  const notices = (id: number) => items(id).filter((i) => i.kind === "notice").map((i) => (i as { text: string }).text);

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

  async function start(mode: "plan" | "default", prompt: string): Promise<number> {
    const id = await fresh(() => newChat({ provider: "antigravity", cwd: dir, permissionMode: mode, prompt }));
    await waitFor("the first turn to end", () => turns(id) > 0, 60_000);
    return id;
  }

  async function say(id: number, msg: string) {
    const was = turns(id);
    // This chat's view, and only it (the previous chat's composer can linger for a moment after a switch).
    await waitFor("this chat's view", () => $(`[data-chat-timeline="${id}"]`) && $all("[data-chat-timeline]").length === 1, 10_000);
    await sleep(300);
    const ta = await waitFor("the chat composer", () => $all("[data-main] textarea").find((t) => !t.closest("form") && !t.closest(".xterm")) as HTMLTextAreaElement | undefined, 10_000);
    ta.focus();
    setValue(ta, msg);
    await sleep(200);
    ta.dispatchEvent(new KeyboardEvent("keydown", { key: "Enter", bubbles: true, cancelable: true }));
    await waitFor("the next turn to end", () => turns(id) > was, 60_000).catch((e) => {
      const c = chats()[id];
      throw new Error(`${e} (chat ${id}: running ${c?.running}, ready ${c?.ready}, prompts ${prompts(id).join(" | ")}; notices ${notices(id).slice(-3).join(" | ")})`);
    });
    await sleep(500);
  }

  async function stop(id: number) {
    await api().chatStop(id);
    await waitFor("the chat to end", () => !chats()[id]?.running, 20_000);
  }

  return {
    async "agy-chat"() {
      let build = -1;
      let sid = "";
      let again = -1;

      await step("agy-chat: the New session sheet offers Antigravity, plan or build, with build's line", async () => {
        useStore.getState().setSheet({ kind: "new", cwd: dir, provider: "antigravity" });
        await waitFor("the sheet", () => $("[data-ns-sheet]"), 5_000);
        const agents = await waitFor("the agents", () => {
          const a = $all("[data-ns-agent]").map((b) => b.dataset.nsAgent ?? "");
          return a.includes("antigravity") ? a : null;
        }, 15_000);
        if ($("[data-ns-agent=antigravity]")?.getAttribute("aria-checked") !== "true") throw new Error("Antigravity isn't selected");
        await waitFor("plan's line", () => $("[data-ns-agy-note=plan]"), 5_000);
        $("[data-ns-mode]")?.closest("button")?.click();
        const modes = await waitFor("the modes", () => {
          const m = $all("[data-mode-option]").map((b) => b.dataset.modeOption ?? "");
          return m.length ? m : null;
        }, 5_000);
        if (modes.slice().sort().join(",") !== "default,plan") throw new Error(`modes ${modes.join(",")}`);
        $("[data-mode-option=default]")?.click();
        const note = await waitFor("build's line", () => $("[data-ns-agy-note=default]"), 5_000);
        if (!/without asking/.test(text(note)) || !/shell starts nothing/.test(text(note))) throw new Error(`the line: ${text(note)}`);
        await shot("agy-new-session-build", 400);
        useStore.getState().setSheet(null);
        await waitFor("the sheet gone", () => !$("[data-ns-sheet]"), 5_000);
        return `agents ${agents.join(",")}; modes ${modes.join(",")}`;
      });

      await step("agy-chat: a plan chat reads, and coool refuses its edit", async () => {
        const plan = await start("plan", "read the note");
        const c = chats()[plan];
        if (c.permissionMode !== "plan") throw new Error(`mode ${c.permissionMode}`);
        if (!/The note says: plan me/.test(said(plan))) throw new Error(`the read: ${said(plan).slice(0, 300)}`);
        await say(plan, "edit inside");
        if (!notices(plan).some((n) => n.includes("this chat is read-only (plan)"))) throw new Error(`no read-only refusal: ${notices(plan).join(" | ")}`);
        await shot("agy-chat-plan", 400);
        await log("PLAN-DONE");
        await sleep(3_000);
        await stop(plan);
        return `chat ${plan}, session ${c.sessionId}`;
      });

      await step("agy-chat: a build chat edits out.txt; coool refuses AGENTS.md and its own shell; `run` goes through coool", async () => {
        build = await start("default", "edit inside");
        const c = chats()[build];
        if (c.permissionMode !== "default") throw new Error(`mode ${c.permissionMode}`);
        if (!/Wrote out\.txt/.test(said(build))) throw new Error(`the edit: ${said(build).slice(0, 300)}`);
        await say(build, "edit protected");
        if (!notices(build).some((n) => n.includes("coool refused an edit to AGENTS.md"))) throw new Error(`no refusal notice: ${notices(build).join(" | ")}`);
        await say(build, "execute ls");
        if (!notices(build).some((n) => n.startsWith("coool refused a command (`ls .`)"))) throw new Error(`no command refusal: ${notices(build).join(" | ")}`);
        await say(build, `run: ${AGY_RUN_COMMAND}`);
        if (!/Ran it\./.test(said(build))) throw new Error(`the run: ${said(build).slice(-300)}`);
        await say(build, "own shell");
        if (!/My shell could not start\./.test(said(build))) throw new Error(`its own shell: ${said(build).slice(-300)}`);
        sid = chats()[build].sessionId ?? "";
        if (!sid) throw new Error("no session id");
        await shot("agy-chat-build", 400);
        await log("BUILD-DONE");
        await sleep(3_000);
        return `chat ${build}, session ${sid}; ${turns(build)} turns`;
      });

      await step("agy-chat: closed, it is listed from coool's own record and reopens the same session in build", async () => {
        await stop(build);
        const s = await waitFor("its session in the list", () => useStore.getState().sessions.find((x) => x.provider === "antigravity" && x.id === sid), 60_000);
        const row = await waitFor("its sidebar row", () => $(`[data-session-row="antigravity:${sid}"]`), 20_000);
        again = await fresh(() => resumeSession(s));
        await waitFor("ready", () => chats()[again]?.ready && chats()[again]?.sessionId, 60_000);
        const c = chats()[again];
        if (c.sessionId !== sid) throw new Error(`reopened session ${c.sessionId}, want ${sid}`);
        if (c.permissionMode !== "default") throw new Error(`reopened in ${c.permissionMode}`);
        if (c.openFailed) throw new Error(`open failed: ${c.openFailed.error}`);
        await waitFor("the Reopened notice", () => notices(again).some((n) => n.startsWith("Reopened this Antigravity chat")), 20_000);
        const p = prompts(again);
        for (const want of ["edit inside", "edit protected", `run: ${AGY_RUN_COMMAND}`]) {
          const n = p.filter((x) => x === want).length;
          if (n !== 1) throw new Error(`"${want}" shown ${n} times: ${p.join(" | ")}`);
        }
        await shot("agy-chat-reopened", 400);
        await log("REOPENED");
        await sleep(3_000);
        await say(again, "edit again");
        if (!/Wrote out\.txt/.test(said(again))) throw new Error(`the new turn: ${said(again).slice(-300)}`);
        await log("EDITED-AGAIN");
        await sleep(3_000);
        return `chat ${again}: ${p.length} earlier prompts, row "${text(row).slice(0, 80)}"`;
      });

      await step("agy-chat: Restore files only to before turn 1", async () => {
        await waitFor("the checkpoints card", () => $(`[data-chat-timeline="${again}"] [data-checkpoints]`), 30_000);
        // The first prompt's own button (found by its words: the turns here are under a second apart), once the
        // timeline is scrolled to the top (only what is in view is drawn).
        const tl = $(`[data-chat-timeline="${again}"]`);
        if (tl) tl.scrollTop = 0;
        const promptOf = (b: HTMLElement) => text(b.closest('[class*="group/prompt"]'));
        const btn = await waitFor("the first prompt's Rewind to here", () => {
          tl?.scrollTo({ top: 0 });
          return $all(`[data-chat-timeline="${again}"] [data-prompt-rewind]`).find((b) => promptOf(b).startsWith("edit inside"));
        }, 10_000).catch((e) => {
          throw new Error(`${e}: buttons on ${$all(`[data-chat-timeline="${again}"] [data-prompt-rewind]`).map((b) => promptOf(b).slice(0, 30)).join(" | ")}`);
        });
        btn.click();
        const sheet = await waitFor("the rewind sheet", () => $("[data-rewind-sheet]"), 10_000);
        await waitFor("the plan", () => $all("[data-rewind-file]", sheet).length > 0 || $("[data-rewind-blocked]", sheet), 20_000);
        const title = text($(".text-title", sheet));
        if (!/^Rewind to before turn 1\?/.test(title)) throw new Error(`title: ${title}`);
        const b = $("[data-rewind-files-only]") as HTMLButtonElement | null;
        if (!b || b.disabled) throw new Error(`Restore files only is not available: ${text(sheet).slice(0, 300)}`);
        b.click();
        await waitFor("the sheet gone", () => !$("[data-rewind-sheet]"), 20_000);
        await waitFor("a recorded rewind", () => (useRewind.getState().states[again]?.rewinds ?? []).length > 0, 20_000);
        await shot("agy-chat-rewound", 400);
        await log("REWIND-FILES-BACK");
        await sleep(4_000);
        await stop(again);
        return title;
      });

      await step("agy-chat: the build chat reopened in plan refuses its edit, then switched back to build edits", async () => {
        const id = await fresh(async () => {
          const n = await api().startChat({ provider: "antigravity", cwd: dir, resume: sid, model: null, permission_mode: "plan" });
          useChats.getState().ensure({ id: n, provider: "antigravity", cwd: dir, session_id: sid, model: null, state: "idle", running: true });
        });
        await waitFor("ready in plan", () => chats()[id]?.ready && chats()[id]?.permissionMode === "plan", 60_000).catch((e) => {
          throw new Error(`${e} (mode ${chats()[id]?.permissionMode}; ${chats()[id]?.openFailed?.error ?? ""})`);
        });
        if (chats()[id].sessionId !== sid) throw new Error(`reopened session ${chats()[id].sessionId}, want ${sid}`);
        await log("REOPENED-PLAN");
        await sleep(3_000);
        await say(id, "edit inside");
        if (!notices(id).some((n) => n.includes("this chat is read-only (plan)"))) throw new Error(`no plan refusal: ${notices(id).join(" | ")}`);
        await log("PLAN-REFUSED");
        await sleep(3_000);
        await api().chatSetPermissionMode(id, "default");
        await waitFor("build again", () => chats()[id]?.permissionMode === "default", 20_000);
        await say(id, "edit inside");
        if (!/Wrote out\.txt/.test(said(id))) throw new Error(`the edit back in build: ${said(id).slice(-300)}`);
        await shot("agy-chat-plan-then-build", 400);
        await log("BUILD-AGAIN");
        await sleep(3_000);
        await stop(id);
        return `chat ${id}: plan refused, build wrote out.txt`;
      });

      await step("agy-chat: a chat that reports a command it never asked about is stopped", async () => {
        // Only this chat's stand-in may be left to stop (the driver checks no `agy acp` runs after it).
        for (const [k, c] of Object.entries(chats())) if (c.running) await stop(Number(k));
        const id = await fresh(() => newChat({ provider: "antigravity", cwd: dir, permissionMode: "default", prompt: "act unasked" }));
        await waitFor("the chat stopped", () => !chats()[id]?.running && notices(id).some((n) => n.startsWith("coool stopped this Antigravity chat")), 60_000);
        await shot("agy-chat-stopped", 400);
        await log("STOPPED-UNASKED");
        await sleep(3_000);
        return notices(id).find((n) => n.startsWith("coool stopped")) ?? "";
      });
    },
  };
}
