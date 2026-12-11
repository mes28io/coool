// Self-tests `rewind`, `review-notes`, `triage` and `compare-refuse`: the flow features on a scratch git repository
// (COOOL_SELFTEST_DIR) and, for the last one, a second folder that is not a repository (`<dir>/../plain`), against the
// stand-in Claude CLI of app/scripts/readme-shots (no model calls; app/scripts/flow-e2e.sh sets it all up and checks the
// files afterwards).
//
// `rewind`: turn 1 ("Run the changes demo") edits a.txt and b.txt and creates notes/new.txt; turn 2 edits nothing. The
//   rewind to before turn 1 is opened from the prompt's own "Rewind to here" button; the plan is read (its first line:
//   "The conversation stays as it is.", the conversation part being blocked at turn 1). While it is open the driver
//   saves b.txt (`REWIND-TOUCH`): "Restore files only" then does nothing and the sheet shows the new plan; the driver
//   checks nothing moved and puts b.txt back (`REWIND-UNTOUCH`). Reopened, "Restore files only" is pressed (the stand-in
//   can't cut its conversation, so the full rewind isn't tried). The log says `REWIND-FILES-BACK`; the driver reads the
//   files then (a.txt line 2 is "line 2", notes/new.txt gone, b.txt as it was). Then the driver edits b.txt
//   (`REWIND-EDIT-AFTER`) and "Undo rewind" on the Checkpoints card runs; the log says `REWIND-UNDONE` and the driver
//   reads them again (a.txt line 2 is "line two", notes/new.txt back, b.txt still the edit made after the rewind).
// `review-notes`: after the same demo turn, a note on a diff line of the Changes panel (the gutter "+", the field, Save),
//   its chip in the composer and its card under the line, then "Send notes": the prompt the chat shows holds the
//   quoted block (lib/reviewRules.ts), and the chip is gone.
// `triage`: Recent view, an ended chat: its hover check settles it (the row leaves the list, the Settled line counts
//   it), undo brings it back, Snooze (lib) moves it to the Snoozed line, bringBack to Recent.
// `compare-refuse`: the New session sheet on the folder that is not a repository: Compare models with two picks says it
//   needs a repository and Start starts nothing; on the repository the same picks raise no complaint; startCompare on
//   the plain folder throws and starts no chat. The driver checks that no worktree or branch appeared.

import { newChat } from "./lib/actions";
import { useChats } from "./lib/chat";
import { startCompare } from "./lib/compare";
import { useRewind, undoRewind } from "./lib/rewind";
import { sessionKey } from "./lib/types";
import { bringBack, snooze, subjectOfKey, undoLast, useTriage } from "./lib/triage";
import { useStore } from "./store";

export interface FlowKit {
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

export const REVIEW_NOTE = "Why not keep the old name here?";

export function flowScenarios(k: FlowKit): Record<string, () => Promise<void>> {
  const { dir, shot, sleep, waitFor, step, log } = k;
  const chats = () => useChats.getState().chats;
  /** The folder that is not a repository (the driver makes it next to the repository). */
  const plain = `${dir.replace(/\/[^/]+\/?$/, "")}/plain`;

  async function start(prompt: string, cwd = dir): Promise<number> {
    const before = new Set(Object.keys(chats()).map(Number));
    await newChat({ provider: "claude", cwd, model: "opus", permissionMode: "acceptEdits", prompt });
    const found = await waitFor("the new chat", () => {
      const id = Object.keys(chats()).map(Number).find((i) => !before.has(i));
      return id === undefined ? null : { id };
    }, 20_000);
    useStore.getState().open({ kind: "chat", id: found.id });
    await waitFor("the turn to end", () => chats()[found.id]?.items.some((i) => i.kind === "turn"), 60_000);
    return found.id;
  }

  /** Sends a message through the chat's own API-free path: the composer. Returns once the next turn has ended. */
  async function say(id: number, msg: string) {
    const turns = () => chats()[id].items.filter((i) => i.kind === "turn").length;
    const was = turns();
    const ta = await waitFor("the chat composer", () => $all("[data-main] textarea").find((t) => !t.closest("form") && !t.closest(".xterm")) as HTMLTextAreaElement | undefined, 10_000);
    ta.focus();
    setValue(ta, msg);
    await sleep(200);
    ta.dispatchEvent(new KeyboardEvent("keydown", { key: "Enter", bubbles: true, cancelable: true }));
    await waitFor("the next turn to end", () => turns() > was, 60_000);
    await sleep(500);
  }

  async function unreviewed() {
    const b = $all("[data-changes-panel] button").find((x) => text(x).startsWith("Unreviewed"));
    b?.click();
    await waitFor("the Unreviewed view", () => $('[data-changes-panel="pending"]'), 10_000);
    await sleep(600);
  }

  return {
    async rewind() {
      let id = -1;
      await step("rewind: a Claude turn edits a.txt and b.txt and creates notes/new.txt; a second turn edits nothing", async () => {
        id = await start("Run the changes demo");
        await waitFor("the files-changed line", () => $("[data-turn-files]"), 30_000);
        await say(id, "Thanks, nothing more");
        const turns = chats()[id].items.filter((i) => i.kind === "turn").length;
        return `chat ${id}; ${turns} turns`;
      });
      await step("rewind: the prompt's Rewind to here opens the confirmation with the plan", async () => {
        // The checkpoints are made at each turn's end by a worker thread: wait for the state to count both turns.
        await waitFor("the checkpoints card", () => $(`[data-chat-timeline="${id}"] [data-checkpoints]`), 30_000);
        const btn = $(`[data-chat-timeline="${id}"] [data-prompt-rewind]`);
        if (!btn) throw new Error("no Rewind to here button on the first prompt");
        btn.click();
        const sheet = await waitFor("the rewind sheet", () => $("[data-rewind-sheet]"), 10_000);
        await waitFor("the plan", () => $all("[data-rewind-file]", sheet).length > 0 || $("[data-rewind-blocked]", sheet) || /couldn|can't|no checkpoint/i.test(text(sheet)), 20_000);
        const title = text($(".text-title", sheet));
        // Each row's path is its name span's title (its text runs into the size or "to the Trash" after it).
        const files = $all("[data-rewind-file]", sheet).map((f) => `${f.dataset.rewindFile}:${$("[title]", f)?.getAttribute("title") ?? text(f)}`);
        if (!/^Rewind to before turn 1\?/.test(title)) throw new Error(`title: ${title}`);
        const first = text($(".flex-col > .text-fg", sheet));
        if (first !== "The conversation stays as it is.") throw new Error(`first line: ${first}`);
        if (/leave the conversation|leaves the conversation/.test(text(sheet))) throw new Error(`the sheet still says turns leave the conversation: ${text(sheet).slice(0, 300)}`);
        const want = ["delete:notes/new.txt", "restore:a.txt", "restore:b.txt"];
        if (files.slice().sort().join(", ") !== want.join(", ")) throw new Error(`plan files ${files.join(", ")}, want ${want.join(", ")} | ${text(sheet).slice(0, 300)}`);
        await shot("rewind-plan", 600);
        return `${title} | files ${files.join(", ")} | ${text(sheet).slice(0, 260)}`;
      });
      await step("rewind: a file saved while the sheet is open: Restore files only does nothing, and the sheet shows the new plan", async () => {
        // Restore files only confirms its own token (`token` is absent when the conversation can't be cut, as here).
        const token0 = useRewind.getState().ask?.plan?.token_files;
        if (!token0) throw new Error("the plan has no files-only token");
        await log("REWIND-TOUCH");
        await sleep(3_000);
        ($("[data-rewind-files-only]") as HTMLButtonElement).click();
        const ask = await waitFor("the changed plan", () => {
          const a = useRewind.getState().ask;
          return a && !a.busy && a.plan?.token_files && a.plan.token_files !== token0 ? a : null;
        }, 20_000);
        const sheet = $("[data-rewind-sheet]");
        if (!sheet) throw new Error("the sheet closed");
        if ((useRewind.getState().states[id]?.rewinds ?? []).length) throw new Error("a rewind was recorded");
        const b = ask.plan!.files.find((f) => f.git_path === "b.txt");
        if (!b?.outside) throw new Error(`b.txt in the new plan: ${JSON.stringify(b)}`);
        await waitFor("the outside line", () => $("[data-rewind-outside]", sheet), 5_000);
        await shot("rewind-changed-while-open", 600);
        const said = `error "${ask.error}"; outside "${text($("[data-rewind-outside]", sheet))}"`;
        (($all("button", sheet).find((x) => text(x) === "Cancel")) as HTMLButtonElement).click();
        await waitFor("the sheet gone", () => !$("[data-rewind-sheet]"), 10_000);
        await log("REWIND-UNTOUCH");
        await sleep(3_000);
        return `${said} (the driver checks nothing moved, then puts b.txt back)`;
      });
      await step("rewind: Restore files only puts the files back (the conversation is left alone: the stand-in can't cut it)", async () => {
        $(`[data-chat-timeline="${id}"] [data-prompt-rewind]`)!.click();
        const sheet = await waitFor("the rewind sheet again", () => $("[data-rewind-sheet]"), 10_000);
        await waitFor("the plan", () => $all("[data-rewind-file]", sheet).length > 0, 20_000);
        if ($("[data-rewind-outside]", sheet)) throw new Error(`still an outside change: ${text($("[data-rewind-outside]", sheet))}`);
        const btn = $("[data-rewind-files-only]") as HTMLButtonElement | null;
        if (!btn || btn.disabled) throw new Error("Restore files only is not available");
        btn.click();
        await waitFor("the sheet gone", () => !$("[data-rewind-sheet]"), 20_000);
        const st = await waitFor("a recorded rewind", () => {
          const r = useRewind.getState().states[id]?.rewinds ?? [];
          return r.length ? r : null;
        }, 20_000);
        await waitFor("the card's Undo rewind line", () => $(`[data-chat-timeline="${id}"] [data-checkpoints-undo]`), 15_000);
        await shot("rewind-done", 600);
        // The driver reads the files while the scenario waits.
        await log("REWIND-FILES-BACK");
        await sleep(4_000);
        return `${st.length} rewind recorded (files only: ${st[st.length - 1].files_only})`;
      });
      await step("rewind: a file edited after the rewind is left as it is by Undo rewind; the others come back", async () => {
        await log("REWIND-EDIT-AFTER");
        await sleep(3_000);
        const b = $all(`[data-chat-timeline="${id}"] [data-checkpoints-undo] button`).find((x) => /Undo rewind/.test(text(x)));
        let how = "the card's button";
        if (b) b.click();
        else {
          how = "undoRewind() (no button)";
          await undoRewind(id);
        }
        await waitFor("the undo line gone", () => !$(`[data-chat-timeline="${id}"] [data-checkpoints-undo]`), 20_000);
        const said = await waitFor("the undo's message", () => {
          const t = text(document.body);
          const i = t.indexOf("changed after the rewind");
          return i >= 0 ? t.slice(Math.max(0, i - 120), i + 80) : null;
        }, 10_000).catch(() => null);
        await shot("rewind-undo-left-edited", 300);
        await log("REWIND-UNDONE");
        await sleep(4_000);
        if (!said || !/1 file left as it is \(b\.txt: it was changed after the rewind/.test(said)) throw new Error(`the message: ${said ?? "not seen"}`);
        return `${how}; said "${said}"`;
      });
    },

    async "review-notes"() {
      let id = -1;
      await step("review-notes: a stand-in turn edits a.txt; the Changes panel opens at that turn", async () => {
        id = await start("Run the changes demo");
        const line = await waitFor("the files-changed line", () => $("[data-turn-files]"), 30_000);
        line.click();
        await waitFor("the panel at turn 1", () => $('[data-changes-panel="turn:1"]'), 20_000);
        await waitFor("three files", () => $all("[data-changes-panel] [data-change-file]").length === 3, 20_000);
        await unreviewed();
        return `chat ${id}`;
      });
      await step("review-notes: the gutter + on an added line of a.txt opens the field; Save puts the note under the line", async () => {
        const f = $('[data-changes-panel] [data-change-file="a.txt"]');
        if (!f) throw new Error("no a.txt card");
        const row = $all("[data-diff-line=add]", f).find((r) => /line two/.test(text(r)));
        const plus = row && $("[data-review-plus]", row);
        if (!plus) throw new Error("no gutter + on the added line (the panel has no review key?)");
        // The + takes the press on mousedown and the selection ends on the window's mouseup.
        plus.dispatchEvent(new MouseEvent("mousedown", { bubbles: true, cancelable: true, button: 0 }));
        window.dispatchEvent(new MouseEvent("mouseup", { bubbles: true }));
        const field = await waitFor("the note field", () => $("[data-review-field]"), 10_000);
        const label = text(field).slice(0, 60);
        setValue($("[data-review-input]", field) as HTMLTextAreaElement, REVIEW_NOTE);
        await sleep(300);
        ($("[data-review-save]", field) as HTMLButtonElement).click();
        const card = await waitFor("the saved note under its line", () => $("[data-review-note]"), 10_000);
        if (!text(card).includes(REVIEW_NOTE)) throw new Error(`note card: ${text(card)}`);
        await shot("review-note-inline", 600);
        return `field "${label}" | card "${text(card).slice(0, 100)}"`;
      });
      await step("review-notes: the chip shows in the composer with the text that would go", async () => {
        const chips = await waitFor("the composer's chips", () => $(`[data-review-chips="1"]`), 10_000);
        const chip = $("[data-review-chip]", chips);
        const would = chips.dataset.reviewText ?? "";
        if (!would.includes(REVIEW_NOTE) || !would.includes("Review notes on your changes:")) throw new Error(`would send: ${would}`);
        return `chip "${text(chip)}" | would send: ${would.replace(/\n/g, " ⏎ ")}`;
      });
      await step("review-notes: Send notes: the chat's prompt holds the quoted block (reviewRules.ts format); the chip clears", async () => {
        const chips = $("[data-review-chips]")!;
        const sendBtn = $("[data-review-send]", chips) as HTMLButtonElement | null;
        if (!sendBtn || sendBtn.disabled) throw new Error("no Send notes button");
        const expect = chips.dataset.reviewText ?? "";
        const prompts = () => chats()[id].items.filter((i) => i.kind === "prompt");
        const was = prompts().length;
        sendBtn.click();
        const sent = await waitFor("the new prompt", () => (prompts().length > was ? prompts()[prompts().length - 1] : null), 20_000);
        const body = (sent as { text: string }).text;
        if (!/Review notes on your changes:\n1\. a\.txt:\d+ \(new side\)\n\s+> line two\n\s+Why not keep the old name here\?/.test(body)) throw new Error(`prompt: ${JSON.stringify(body)}`);
        if (!body.includes(expect)) throw new Error(`prompt differs from the chip's text: ${JSON.stringify(body)} vs ${JSON.stringify(expect)}`);
        await waitFor("the chip gone", () => !$("[data-review-chips]"), 10_000);
        await waitFor("the reply", () => chats()[id].items.filter((i) => i.kind === "turn").length >= 2, 60_000);
        return `prompt ${JSON.stringify(body)}`;
      });
    },

    async triage() {
      let id = -1;
      let key = "";
      const row = () => $(`[data-recent-rows] [data-session-row="${CSS.escape(key)}"]`);
      const settledCount = () => Number($("[data-settled-line]")?.dataset.settledLine ?? 0);
      const snoozedCount = () => Number($("[data-snoozed-line]")?.dataset.snoozedLine ?? 0);
      await step("triage: an ended stand-in chat shows in the Recent list", async () => {
        id = await start("hello");
        if (!useStore.getState().sidebarOpen) useStore.getState().toggleSidebar();
        useStore.getState().setSidebarView("recent");
        key = await waitFor("the chat's session id", () => {
          const c = chats()[id];
          return c?.sessionId ? sessionKey({ provider: c.provider, id: c.sessionId }) : null;
        }, 20_000);
        await waitFor("its row in Recent", () => row(), 20_000);
        return `chat ${id}, row ${key}, place ${row()!.dataset.place}; settled ${settledCount()}, snoozed ${snoozedCount()}`;
      });
      let base = 0;
      await step("triage: the row's hover check settles it: it leaves the list, the Settled line counts it", async () => {
        base = settledCount();
        const b = $("[data-settle=settle]", row()!);
        if (!b) throw new Error("no settle button on the row");
        b.click();
        await waitFor("the row gone from Recent", () => !row(), 10_000);
        await waitFor("the Settled line one more", () => settledCount() === base + 1, 10_000);
        const m = useTriage.getState().marks[key];
        if (m?.k !== "settled") throw new Error(`mark ${JSON.stringify(m)}`);
        await shot("triage-settled", 600);
        return `real UI button; Settled ${base} -> ${settledCount()}; toast "${text($("[data-toast]"))}"`;
      });
      await step("triage: undo (the lib's undoLast, as the toast's Undo and ⌘Z run it) brings it back", async () => {
        if (!undoLast()) throw new Error("nothing to undo");
        await waitFor("the row back in Recent", () => row(), 10_000);
        await waitFor("the Settled line as before", () => settledCount() === base, 10_000);
        return `lib undoLast(); Settled back to ${settledCount()}`;
      });
      await step("triage: snooze moves it to the Snoozed line; bringBack returns it to Recent", async () => {
        const sub = subjectOfKey(key);
        if (!sub) throw new Error("no subject for the chat");
        const sn = snoozedCount();
        snooze(sub, "hour");
        await waitFor("the row gone from Recent", () => !row(), 10_000);
        await waitFor("the Snoozed line one more", () => snoozedCount() === sn + 1, 10_000);
        if (useTriage.getState().marks[key]?.k !== "snoozed") throw new Error("no snoozed mark");
        await shot("triage-snoozed", 600);
        bringBack(subjectOfKey(key)!);
        await waitFor("the row back in Recent", () => row(), 10_000);
        await waitFor("the Snoozed line as before", () => snoozedCount() === sn, 10_000);
        return `lib snooze(sub, "hour") then bringBack(sub) (no row button for these); Snoozed ${sn} -> ${sn + 1} -> ${snoozedCount()}; place ${row()!.dataset.place}`;
      });
    },

    async "compare-refuse"() {
      const sheet = async (cwd: string) => {
        useStore.getState().setSheet(null);
        await waitFor("the sheet gone", () => !$("[data-ns-sheet]"), 5_000);
        useStore.getState().setSheet({ kind: "new", cwd });
        await waitFor("the sheet", () => $("[data-ns-sheet]"), 5_000);
        await waitFor(`the folder ${cwd} chosen`, () => $("[data-ns-sheet]")?.getAttribute("data-ns-target") === cwd, 10_000);
        await waitFor("its summary", () => $("[data-ns-details=ready]"), 15_000);
      };
      const pickTwo = async () => {
        const chip = $("[data-ns-model]")?.closest("button") ?? $("[data-ns-compare]")?.closest("button");
        if (!chip) throw new Error("no model chip");
        (chip as HTMLElement).click();
        const on = await waitFor("Compare models", () => $("[data-compare-toggle]"), 5_000);
        on.click();
        await waitFor("the compare menu", () => $("[data-compare-menu]"), 5_000);
        const second = $all("[data-compare-option]").find((o) => o.getAttribute("aria-pressed") === "false");
        if (!second) throw new Error("no second model to check");
        second.click();
        await waitFor("two picks", () => $('[data-compare-count="2"]'), 5_000);
        $all("[data-compare-menu] button").find((b) => text(b) === "Done")?.click();
        await waitFor("the chip says compare", () => $('[data-ns-compare="2"]'), 5_000);
      };
      const before = () => Object.keys(chats()).length;
      let n0 = 0;
      await step("compare-refuse: the sheet on a folder that is not a repository says Compare needs one, and Start starts nothing", async () => {
        n0 = before();
        await sheet(plain);
        await pickTwo();
        const line = await waitFor("the refusal line", () => $("[data-ns-compare-problem]"), 10_000);
        if (!/needs a git repository/.test(text(line))) throw new Error(`line: ${text(line)}`);
        const startBtn = $("[data-ns-start]") as HTMLButtonElement;
        startBtn.click();
        await sleep(1_500);
        if (before() !== n0) throw new Error(`${before() - n0} chats started`);
        if (!$("[data-ns-sheet]")) throw new Error("the sheet closed");
        await shot("compare-refused", 600);
        return `line "${text(line)}"; toast "${text($("[data-toast]"))}"; chats ${n0} -> ${before()}`;
      });
      await step("compare-refuse: the same two picks on the repository raise no complaint", async () => {
        await sheet(dir);
        await pickTwo();
        await sleep(500);
        const line = $("[data-ns-compare-problem]");
        if (line) throw new Error(`complaint on a repository: ${text(line)}`);
        useStore.getState().setSheet(null);
        return `"${text($("[data-ns-where]"))}" (sheet closed without starting)`;
      });
      await step("compare-refuse: startCompare on the plain folder throws and starts no chat", async () => {
        let err = "";
        try {
          const ids = await startCompare({ picks: [{ provider: "claude", model: null }, { provider: "claude", model: "sonnet" }], where: plain, prompt: "Run the changes demo", provider: "claude", attachments: [], background: true });
          err = `no error; started ${JSON.stringify(ids)}`;
          throw new Error(err);
        } catch (e) {
          if (err) throw e;
          err = String(e).replace(/^Error: /, "");
        }
        await sleep(500);
        if (before() !== n0) throw new Error(`${before() - n0} chats started`);
        await log("COMPARE-REFUSED");
        return `threw "${err.slice(0, 160)}"; chats ${before()}`;
      });
    },
  };
}
