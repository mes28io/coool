// Self-tests for the 0.8.0 / 0.8.1 features the flow scenarios (selftestFlow.ts) leave out, against the stand-in CLIs
// of app/scripts/readme-shots (no model, no account, no network), on a scratch git repository (COOOL_SELFTEST_DIR).
// app/scripts/flow2-e2e.sh sets each one up, runs it with the window in front, presses real keys when the log asks
// (`PRESS <key> [cmd] [shift]`: app/scripts/flow2/keypost.swift posts HID events, so they go through macOS, the menus and
// WebKit as a person's do) and checks the disk afterwards.
//
// `triage-keys`: E on a focused Recent row settles it; ⌘Z (a real key, through the native Edit menu) undoes it; H opens
//   the snooze menu (native: Down, Return picks the first time); the toast's Undo button undoes that; E with the open
//   chat and no row focused; E typed in the composer is text, not a settle.
// `flow-keys`: ⇧⌘↵ in a chat's composer sends and opens the next chat that wants the person; ⌘] / ⌘[ step through
//   them (each checked against lib/flowRules.ts's own answer for the moment of the press); with nothing left, the toast;
//   ⇧⌘↵ in the New session sheet starts in the background (toast, the sheet stays, nothing opens).
// `compare-run`: Compare models with two Claude models (Opus, Sonnet) from the sheet's real Start: two chats, each in
//   its own new worktree, the same prompt; each edits its own worktree, the main checkout is untouched (the driver
//   checks git); the sidebar rows of the set and their "· Model" suffix.
// `carry-on`: Continue in Codex (the handoff in the new Codex chat's composer, the links both ways, the sent text as the
//   Codex stand-in received it); Fork from turn 1 in this folder (Claude's own fork: --resume <source> --fork-session
//   --resume-session-at <turn 1's point>); Fork in a new worktree (Claude can't fork across folders: a summary).
// `limit`: the stand-in refuses a turn on the 5-hour limit with a reset a few seconds away: the notice asks; Resume at
//   reset arms it; at reset + coool's margin the continue text is sent (the stand-in says back what it got); with
//   "Resume at reset automatically" the next limit arms itself; Dismiss on a third.
// `ladder-restart`: a chat with Ladder on is restarted and its new CLI process starts with Ladder again; a chat with
//   Ladder off stays off across a restart.
// `usage-refresh`: the refresh buttons of the OpenCode and Antigravity usage blocks read those CLIs again (stand-in
//   `opencode` and `agy` whose --version counts the calls).

import { newChat, restartChat } from "./lib/actions";
import { api } from "./lib/backend";
import { useChats, type ChatItem } from "./lib/chat";
import { continueOnOther, continueTarget, forkChat, sourceOfChat } from "./lib/carryOn";
import { focusedKey, flowChats } from "./lib/flow";
import { nextAfterSend, stepQueue } from "./lib/flowRules";
import { draftOf } from "./lib/drafts";
import { ladderStatusNow, setLadderStatus } from "./lib/ladder";
import { snoozeChoices, useTriage } from "./lib/triage";
import { sessionKey } from "./lib/types";
import { useStore } from "./store";

export interface Flow2Kit {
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

/** What coool sends by itself when an armed limit resets (crates/core/src/chat/limit.rs CONTINUE_TEXT). */
export const CONTINUE_TEXT = "The usage limit has reset. Continue where you left off.";

type Turn = Extract<ChatItem, { kind: "turn" }>;

/** Every keydown the page saw (capturing, before anyone handles it), with whether it was a real one. */
const keys: { key: string; meta: boolean; shift: boolean; trusted: boolean; target: string }[] = [];
let tapped = false;
function tapKeys() {
  if (tapped) return;
  tapped = true;
  window.addEventListener(
    "keydown",
    (e) => {
      const t = e.target as HTMLElement | null;
      keys.push({ key: e.key, meta: e.metaKey, shift: e.shiftKey, trusted: e.isTrusted, target: t ? `${t.tagName.toLowerCase()}${t.dataset?.sessionRow ? "[row]" : ""}` : "?" });
    },
    true,
  );
}
const keysSince = (n: number) => keys.slice(n).map((k) => `${k.meta ? "⌘" : ""}${k.shift ? "⇧" : ""}${k.key}${k.trusted ? "" : "(synthetic)"}@${k.target}`).join(" ");

export function flow2Scenarios(k: Flow2Kit): Record<string, () => Promise<void>> {
  const { dir, shot, sleep, waitFor, step, log } = k;
  tapKeys();
  const chats = () => useChats.getState().chats;
  const turns = (id: number) => (chats()[id]?.items ?? []).filter((i) => i.kind === "turn") as Turn[];
  const texts = (id: number) => (chats()[id]?.items ?? []).filter((i) => i.kind === "text").map((i) => (i as { text: string }).text);
  const prompts = (id: number) => (chats()[id]?.items ?? []).filter((i) => i.kind === "prompt").map((i) => (i as { text: string }).text);
  const keyOf = (id: number) => {
    const c = chats()[id];
    return c?.sessionId ? sessionKey({ provider: c.provider, id: c.sessionId }) : null;
  };
  const toasts = () => useStore.getState().toasts.map((t) => t.text).join(" | ");

  /** Asks the driver for a real key press and gives it time to arrive. */
  async function press(spec: string) {
    await log(`PRESS ${spec}`);
    await sleep(1_200);
  }

  async function start(prompt: string, o: { cwd?: string; background?: boolean; ladder?: { on: boolean }; model?: string } = {}): Promise<number> {
    const before = new Set(Object.keys(chats()).map(Number));
    await newChat({ provider: "claude", cwd: o.cwd ?? dir, model: o.model ?? "opus", permissionMode: "acceptEdits", prompt, background: o.background, ladder: o.ladder });
    const found = await waitFor("the new chat", () => {
      const id = Object.keys(chats()).map(Number).find((i) => !before.has(i));
      return id === undefined ? null : { id };
    }, 20_000);
    if (!o.background) useStore.getState().open({ kind: "chat", id: found.id });
    await waitFor("the turn to end", () => turns(found.id).length > 0, 60_000);
    await waitFor("its session id", () => keyOf(found.id), 20_000);
    return found.id;
  }

  function composer(): HTMLTextAreaElement {
    const ta = $all("[data-main] textarea").filter((t) => !t.closest("form") && !t.closest(".xterm") && t.offsetParent !== null);
    if (!ta.length) throw new Error("no chat composer on screen");
    return ta[ta.length - 1] as HTMLTextAreaElement;
  }

  /** Sends through the composer (a synthetic Enter: the plain send is not what these scenarios test). */
  async function say(id: number, msg: string) {
    const was = turns(id).length;
    const ta = await waitFor("the chat composer", () => {
      try {
        return composer();
      } catch {
        return null;
      }
    }, 10_000);
    ta.focus();
    setValue(ta, msg);
    await sleep(200);
    ta.dispatchEvent(new KeyboardEvent("keydown", { key: "Enter", bubbles: true, cancelable: true }));
    await waitFor("the next turn to end", () => turns(id).length > was, 60_000);
    await sleep(400);
  }

  const showRecent = () => {
    if (!useStore.getState().sidebarOpen) useStore.getState().toggleSidebar();
    useStore.getState().setSidebarView("recent");
  };
  const rowOf = (key: string) => $(`[data-recent-rows] [data-session-row="${CSS.escape(key)}"]`);
  const mark = (key: string) => useTriage.getState().marks[key]?.k ?? "none";

  return {
    async "triage-keys"() {
      let id = -1;
      let key = "";
      await step("triage-keys: an ended stand-in chat, open, with its row in Recent", async () => {
        id = await start("hello");
        showRecent();
        key = keyOf(id)!;
        await waitFor("its row in Recent", () => rowOf(key), 20_000);
        return `chat ${id}, row ${key}; open target ${JSON.stringify(useStore.getState().tabs.find((t) => t.id === useStore.getState().activeTab)?.root ?? null).slice(0, 120)}`;
      });
      await step("triage-keys: E on the focused Recent row settles it (a real key press); the toast offers Undo", async () => {
        const row = rowOf(key)!;
        row.focus();
        await sleep(200);
        if (document.activeElement !== row) throw new Error(`the row didn't take focus (active: ${document.activeElement?.tagName})`);
        const n = keys.length;
        await press("e");
        await waitFor("the settled mark", () => mark(key) === "settled", 15_000).catch(() => {
          throw new Error(`not settled (mark ${mark(key)}); keys the page saw: ${keysSince(n) || "none"}`);
        });
        await waitFor("the row gone", () => !rowOf(key), 5_000);
        const undo = $('[data-toast-action="Undo"]');
        await shot("triage-key-e-settled", 300);
        return `keys ${keysSince(n)}; toast "${toasts()}"; Undo button ${undo ? "shown" : "MISSING"}`;
      });
      await step("triage-keys: ⌘Z (a real key, with the native Edit menu's Undo in the menu bar) undoes the settle", async () => {
        const n = keys.length;
        (document.activeElement as HTMLElement | null)?.blur?.();
        await press("z cmd");
        try {
          await waitFor("the mark undone", () => mark(key) !== "settled", 10_000);
        } catch {
          const seen = keysSince(n);
          throw new Error(`⌘Z undid nothing; ${seen ? `the page saw: ${seen}` : "the page never saw the key (the native Edit > Undo took it)"}; active ${document.activeElement?.tagName}`);
        }
        await waitFor("the row back", () => rowOf(key), 5_000);
        return `keys ${keysSince(n)}; mark ${mark(key)}`;
      });
      await step("triage-keys: H on the row opens the snooze menu; Down, Return picks its first choice", async () => {
        const row = await waitFor("the row", () => rowOf(key), 5_000);
        row.focus();
        await sleep(200);
        const first = snoozeChoices(Date.now())[0];
        const n = keys.length;
        await press("h");
        await sleep(800);
        await press("down");
        await press("return");
        await waitFor("the snoozed mark", () => mark(key) === "snoozed", 10_000).catch(() => {
          throw new Error(`not snoozed (mark ${mark(key)}); keys ${keysSince(n)}`);
        });
        await shot("triage-key-h-snoozed", 300);
        return `first choice "${first.label}"; keys ${keysSince(n)}; toast "${toasts()}"`;
      });
      await step("triage-keys: the toast's Undo button brings it back", async () => {
        const b = await waitFor("the toast's Undo", () => $('[data-toast-action="Undo"]'), 5_000);
        b.click();
        await waitFor("the mark undone", () => mark(key) !== "snoozed", 5_000);
        await waitFor("the row back", () => rowOf(key), 5_000);
        return `mark ${mark(key)}; toasts now "${toasts()}"`;
      });
      await step("triage-keys: E with no row focused acts on the open chat", async () => {
        (document.activeElement as HTMLElement | null)?.blur?.();
        document.body.focus();
        const n = keys.length;
        await press("e");
        const ok = await waitFor("the settled mark", () => mark(key) === "settled", 6_000).then(
          () => true,
          () => false,
        );
        const st = useStore.getState();
        const tab = st.tabs.find((t) => t.id === st.activeTab);
        const target = JSON.stringify(tab?.root ?? null).match(/"target":\{[^}]*\}/)?.[0] ?? "?";
        if (!ok) throw new Error(`E did nothing with the chat open (open pane ${target}; the chat's session ${key}); keys ${keysSince(n)}`);
        await press("z cmd");
        await waitFor("undone", () => mark(key) !== "settled", 6_000);
        return `settled the open chat and ⌘Z undid it; keys ${keysSince(n)}`;
      });
      await step("triage-keys: E typed in the composer is text, not a settle", async () => {
        const ta = composer();
        ta.focus();
        setValue(ta, "");
        const n = keys.length;
        await press("e");
        await sleep(400);
        if (mark(key) === "settled") throw new Error("settled while typing");
        if (ta.value !== "e") throw new Error(`composer holds ${JSON.stringify(ta.value)}; keys ${keysSince(n)}`);
        setValue(ta, "");
        return `composer "e", mark ${mark(key)}`;
      });
      await step("triage-keys: with a settle to undo, ⌘Z in the composer still undoes the typing (the native undo); outside it, the settle", async () => {
        const row = await waitFor("the row", () => rowOf(key), 5_000);
        row.focus();
        await sleep(200);
        await press("e");
        await waitFor("settled", () => mark(key) === "settled", 8_000);
        const ta = composer();
        ta.focus();
        await sleep(200);
        for (const c of ["a", "b", "c"]) await press(c);
        const typed = ta.value;
        await press("z cmd");
        await sleep(400);
        const after = ta.value;
        if (typed !== "abc") throw new Error(`typing gave ${JSON.stringify(typed)}`);
        if (after === "abc") throw new Error("⌘Z left the composer's typing as it was");
        if (mark(key) !== "settled") throw new Error(`⌘Z in the composer undid the settle (mark ${mark(key)})`);
        setValue(ta, "");
        ta.blur();
        await press("z cmd");
        await waitFor("the settle undone", () => mark(key) !== "settled", 8_000);
        return `composer "${typed}" -> ${JSON.stringify(after)} with the settle kept; then ⌘Z outside it undid the settle (mark ${mark(key)})`;
      });
    },

    async "flow-keys"() {
      const ids: Record<string, number> = {};
      const keysOf: Record<string, string> = {};
      const name = (k: string | null) => Object.entries(keysOf).find(([, v]) => v === k)?.[0] ?? k ?? "none";
      await step("flow-keys: chat A open; B and C started in the background, ended and unread", async () => {
        ids.A = await start("hello A");
        ids.B = await start("hello B", { background: true });
        ids.C = await start("hello C", { background: true });
        for (const n of ["A", "B", "C"]) keysOf[n] = keyOf(ids[n])!;
        await waitFor("A focused", () => focusedKey() === keysOf.A, 10_000);
        const q = flowChats().filter((c) => !c.hidden && (c.unread || c.needs)).map((c) => name(c.key));
        return `A ${keysOf.A}; wanting the person: ${q.join(", ")}`;
      });
      await step("flow-keys: ⇧⌘↵ in A's composer sends and opens the next chat that wants the person", async () => {
        const expect = nextAfterSend(flowChats(), keysOf.A);
        const ta = composer();
        ta.focus();
        setValue(ta, "send and go on");
        await sleep(200);
        const was = prompts(ids.A).length;
        const n = keys.length;
        await press("return cmd shift");
        await waitFor("A's new prompt", () => prompts(ids.A).length > was, 10_000).catch(() => {
          throw new Error(`nothing sent; keys ${keysSince(n)}`);
        });
        await waitFor(`${name(expect)} focused`, () => focusedKey() === expect, 10_000).catch(() => {
          throw new Error(`focused ${name(focusedKey())}, flowRules says ${name(expect)}; keys ${keysSince(n)}`);
        });
        await shot("flow-send-and-next", 300);
        return `sent "${prompts(ids.A).at(-1)}"; now on ${name(focusedKey())} (flowRules: ${name(expect)}); keys ${keysSince(n)}`;
      });
      for (const [k, dir, label] of [["] cmd", 1, "⌘]"], ["[ cmd", -1, "⌘["]] as const) {
        await step(`flow-keys: ${label} opens the ${dir === 1 ? "next" : "previous"} chat as flowRules orders them`, async () => {
          await sleep(600);
          const from = focusedKey();
          const expect = stepQueue(flowChats(), from, dir);
          (document.activeElement as HTMLElement | null)?.blur?.();
          const n = keys.length;
          await press(k);
          if (expect) {
            await waitFor(`${name(expect)} focused`, () => focusedKey() === expect, 8_000).catch(() => {
              throw new Error(`still on ${name(focusedKey())}, flowRules says ${name(expect)}; keys ${keysSince(n)}`);
            });
          } else {
            await waitFor("the nothing-left toast", () => /Nothing else needs you/.test(toasts()), 5_000).catch(() => {
              throw new Error(`no toast; on ${name(focusedKey())}; keys ${keysSince(n)}`);
            });
          }
          return `${name(from)} -> ${name(focusedKey())} (flowRules: ${name(expect)}); toast "${toasts()}"; keys ${keysSince(n)}`;
        });
      }
      await step("flow-keys: once every chat is read, ⌘] says nothing else needs you", async () => {
        for (let i = 0; i < 4 && stepQueue(flowChats(), focusedKey(), 1); i++) {
          await press("] cmd");
          await sleep(800);
        }
        const left = stepQueue(flowChats(), focusedKey(), 1);
        if (left) throw new Error(`flowRules still offers ${name(left)}`);
        const n = keys.length;
        await press("] cmd");
        await waitFor("the toast", () => /Nothing else needs you right now/.test(toasts()), 5_000).catch(() => {
          throw new Error(`no toast (${toasts()}); keys ${keysSince(n)}`);
        });
        return `toast "${toasts()}"`;
      });
      await step("flow-keys: ⇧⌘↵ in the New session sheet starts in the background: toast, the sheet stays, nothing opens", async () => {
        const focused = focusedKey();
        const before = new Set(Object.keys(chats()).map(Number));
        useStore.getState().setSheet({ kind: "new", cwd: dir });
        await waitFor("the sheet", () => $("[data-ns-sheet]"), 5_000);
        await waitFor("its summary", () => $("[data-ns-details=ready]"), 15_000);
        const ta = await waitFor("the sheet's prompt", () => $("[data-ns-sheet] textarea") as HTMLTextAreaElement | null, 5_000);
        ta.focus();
        setValue(ta, "hello from the sheet");
        await sleep(300);
        const n = keys.length;
        await press("return cmd shift");
        const nid = await waitFor("the new chat", () => {
          const id = Object.keys(chats()).map(Number).find((i) => !before.has(i));
          return id === undefined ? null : { id };
        }, 15_000).catch(() => {
          throw new Error(`nothing started; keys ${keysSince(n)}; toasts "${toasts()}"`);
        });
        await waitFor("the toast", () => /Started in the background/.test(toasts()), 5_000);
        await sleep(500);
        if (!$("[data-ns-sheet]")) throw new Error("the sheet closed");
        const sheetPrompt = ($("[data-ns-sheet] textarea") as HTMLTextAreaElement | null)?.value;
        await shot("flow-background-start", 200);
        const st = useStore.getState();
        st.setSheet(null);
        await sleep(400);
        if (focusedKey() !== focused) throw new Error(`the focus moved to ${focusedKey()}`);
        await waitFor("its turn", () => turns(nid.id).length > 0, 30_000);
        return `chat ${nid.id} started (prompt "${prompts(nid.id)[0] ?? "?"}"); toast "${toasts()}"; the sheet's prompt after: ${JSON.stringify(sheetPrompt)}; still on ${name(focusedKey())}; keys ${keysSince(n)}`;
      });
    },

    async "compare-run"() {
      let before = new Set<number>();
      let ids: number[] = [];
      await step("compare-run: the sheet on the repository, Compare models with Opus and Sonnet, the real Start", async () => {
        // The compare menu lists the models a CLI has reported: one chat first, as a person would have had.
        await start("hello");
        before = new Set(Object.keys(chats()).map(Number));
        useStore.getState().setSheet({ kind: "new", cwd: dir });
        await waitFor("the sheet", () => $("[data-ns-sheet]"), 5_000);
        await waitFor("its summary", () => $("[data-ns-details=ready]"), 15_000);
        const ta = $("[data-ns-sheet] textarea") as HTMLTextAreaElement;
        ta.focus();
        // A prompt of an everyday length (the set's titles are its first 48 characters and " · <model>").
        setValue(ta, "Run the changes demo on the payment retry worker and add a regression test for the flaky case");
        const chip = $("[data-ns-model]")?.closest("button") ?? $("[data-ns-compare]")?.closest("button");
        if (!chip) throw new Error("no model chip");
        (chip as HTMLElement).click();
        (await waitFor("Compare models", () => $("[data-compare-toggle]"), 5_000)).click();
        await waitFor("the compare menu", () => $("[data-compare-menu]"), 5_000);
        const opts = () => $all("[data-compare-option]");
        const all = opts().map((o) => `${o.dataset.compareOption}=${text(o)}${o.getAttribute("aria-pressed") === "true" ? "*" : ""}`);
        const pick = (re: RegExp) => opts().find((o) => o.dataset.compareOption?.startsWith("claude:") && re.test(text(o)))?.dataset.compareOption;
        const want = [pick(/Opus/), pick(/Sonnet/)].filter((x): x is string => !!x).sort();
        if (want.length !== 2) throw new Error(`no Opus and Sonnet among ${all.join(", ")}`);
        for (const o of opts()) {
          const on = o.getAttribute("aria-pressed") === "true";
          if (on !== want.includes(o.dataset.compareOption ?? "")) {
            o.click();
            await sleep(150);
          }
        }
        const picked = opts().filter((o) => o.getAttribute("aria-pressed") === "true").map((o) => o.dataset.compareOption);
        if (picked.sort().join(",") !== want.join(",")) throw new Error(`picked ${picked.join(", ")} of ${all.join(", ")}`);
        await shot("compare-menu", 200);
        $all("[data-compare-menu] button").find((b) => text(b) === "Done")?.click();
        await waitFor("the chip says compare", () => $('[data-ns-compare="2"]'), 5_000);
        const where = text($("[data-ns-where]"));
        ($("[data-ns-start]") as HTMLButtonElement).click();
        const got = await waitFor("two new chats", () => {
          const n = Object.keys(chats()).map(Number).filter((i) => !before.has(i));
          return n.length >= 2 ? n : null;
        }, 30_000);
        ids = got;
        return `options ${all.join(", ")}; picked ${picked.join(", ")}; "${where}"; toast "${toasts()}"; chats ${ids.join(", ")}`;
      });
      await step("compare-run: each chat runs in its own new worktree with the same prompt and its own model", async () => {
        for (const id of ids) await waitFor(`chat ${id}'s turn`, () => turns(id).length > 0, 60_000);
        const rows = ids.map((id) => {
          const c = chats()[id];
          return { id, cwd: c.cwd, model: c.model, prompt: prompts(id)[0] ?? "" };
        });
        const cwds = new Set(rows.map((r) => r.cwd));
        if (cwds.size !== 2 || rows.some((r) => r.cwd === dir)) throw new Error(`folders ${rows.map((r) => r.cwd).join(", ")}`);
        if (rows.some((r) => !/Run the changes demo/.test(r.prompt))) throw new Error(`prompts ${rows.map((r) => JSON.stringify(r.prompt)).join(", ")}`);
        await log(`COMPARE-STARTED ${rows.map((r) => r.cwd).join("|")}`);
        return rows.map((r) => `chat ${r.id}: ${r.model} in ${r.cwd.replace(/^.*\/code\//, "~/code/")}`).join("; ");
      });
      await step("compare-run: the sidebar rows of the set: the title, its model in its own chip (never cut), the compare tag", async () => {
        showRecent();
        const keys2 = ids.map((id) => keyOf(id)!);
        // The title "<prompt> · <model>" is given once each CLI reported its session (nameWhenKnown), then the session
        // list catches up; a row shows the model as its own chip ([data-model-tag]) and the set's tag ([data-compare-tag]).
        await waitFor("both rows with their model chip", () => keys2.every((k) => $("[data-model-tag]", rowOf(k) ?? document.createElement("i"))), 30_000).catch(() => {});
        const out = keys2.map((k) => {
          const r = rowOf(k);
          const t = r ? ($("span.text-base", r) as HTMLElement | null) : null;
          const m = r ? $("[data-model-tag]", r) : null;
          return { k, title: t ? text(t) : "(no row)", model: m ? text(m) : "", modelCut: !!m && m.scrollWidth > m.clientWidth + 1, cut: !!t && t.scrollWidth > t.clientWidth + 1, tag: !!(r && $("[data-compare-tag]", r)), project: r ? text($("span.text-dim", r)) : "" };
        });
        await shot("compare-rows", 300);
        if (out.some((o) => !/^(Opus|Sonnet)/.test(o.model) || o.modelCut || !o.tag)) throw new Error(`rows ${JSON.stringify(out)}`);
        return `${out.map((o) => `"${o.title}" + chip "${o.model}" (title ${o.cut ? "cut" : "fits"}; project "${o.project}")`).join("; ")}; compare tags on both`;
      });
    },

    async "carry-on"() {
      let a = -1;
      let codex = -1;
      await step("carry-on: a Claude chat edits files (turn 1), then a second turn", async () => {
        a = await start("Run the changes demo");
        await say(a, "Thanks, that's all");
        const t = turns(a);
        return `chat ${a}; ${t.length} turns; turn 1 fork point ${t[0]?.forkAt ?? "none"}; Fork buttons ${$all(`[data-chat-timeline="${a}"] [data-turn-fork]`).map((b) => b.dataset.turnFork).join(", ")}`;
      });
      await step("carry-on: Continue in Codex: a new Codex chat in the same folder, the handoff in its composer, not sent", async () => {
        const t = await waitFor("Codex ready (ladder_status: installed and signed in)", () => {
          const r = continueTarget("claude")!;
          return r.ok ? r : null;
        }, 60_000).catch(async () => {
          setLadderStatus(await api().ladderStatus());
          const r = continueTarget("claude")!;
          if (!r.ok) throw new Error(`Continue in Codex is refused: ${r.why}`);
          return r;
        });
        const before = new Set(Object.keys(chats()).map(Number));
        const ok = await continueOnOther(sourceOfChat(a)!);
        if (!ok) throw new Error(`continueOnOther returned false; toasts "${toasts()}"`);
        codex = (await waitFor("the Codex chat", () => {
          const id = Object.keys(chats()).map(Number).find((i) => !before.has(i));
          return id === undefined ? null : { id };
        }, 20_000)).id;
        const c = chats()[codex];
        if (c.provider !== "codex" || c.cwd !== chats()[a].cwd) throw new Error(`new chat ${c.provider} in ${c.cwd}`);
        const draft = await waitFor("the handoff in the composer", () => {
          try {
            const v = composer().value;
            return v.length > 100 ? v : null;
          } catch {
            return null;
          }
        }, 15_000);
        const need = ["Run the changes demo", "a.txt", "b.txt", "notes/new.txt", "Thanks, that's all"];
        const miss = need.filter((n) => !draft.includes(n));
        if (miss.length) throw new Error(`the handoff lacks ${miss.join(", ")}: ${JSON.stringify(draft.slice(0, 600))}`);
        if (prompts(codex).length) throw new Error("the handoff was sent by itself");
        await shot("carry-continue-draft", 400);
        await log(`HANDOFF ${JSON.stringify(draft)}`);
        return `${t.why}; codex chat ${codex} in the same folder; draft ${draft.length} chars, first lines ${JSON.stringify(draft.split("\n").slice(0, 3).join(" ⏎ "))}; toast "${toasts()}"`;
      });
      await step("carry-on: the links: 'Continued from' in the Codex chat, 'Continued in' in the Claude one", async () => {
        const from = await waitFor("the from link", () => $(`[data-chat-timeline="${codex}"] [data-chat-link="from"]`) ?? $('[data-chat-link="from"]'), 15_000);
        useStore.getState().open({ kind: "chat", id: a });
        const to = await waitFor("the to link", () => $(`[data-chat-timeline="${a}"] [data-chat-link="to"]`) ?? $('[data-chat-link="to"]'), 15_000);
        await shot("carry-continued-in", 300);
        useStore.getState().open({ kind: "chat", id: codex });
        return `"${text(from)}" | "${text(to)}"`;
      });
      await step("carry-on: sending the handoff: the Codex stand-in receives it whole", async () => {
        await sleep(500);
        const ta = composer();
        const draft = ta.value;
        ta.focus();
        const was = turns(codex).length;
        ta.dispatchEvent(new KeyboardEvent("keydown", { key: "Enter", bubbles: true, cancelable: true }));
        await waitFor("the Codex reply", () => turns(codex).length > was, 60_000);
        const reply = texts(codex).at(-1) ?? "";
        const m = /Received (\d+) characters/.exec(reply);
        if (!m) throw new Error(`reply ${JSON.stringify(reply)}`);
        // The draft as the composer held it, trimmed as a send trims it.
        if (Math.abs(Number(m[1]) - draft.trim().length) > 2) throw new Error(`sent ${m[1]} chars, the draft had ${draft.trim().length}`);
        return `reply "${reply.slice(0, 160)}"`;
      });
      let fork = -1;
      await step("carry-on: Fork from turn 1, in this folder: Claude's own fork of the conversation up to that turn", async () => {
        useStore.getState().open({ kind: "chat", id: a });
        const t1 = turns(a)[0];
        if (!t1?.forkAt) throw new Error("turn 1 has no fork point");
        const src = sourceOfChat(a)!;
        const before = new Set(Object.keys(chats()).map(Number));
        const ok = await forkChat(src, t1, "here");
        if (!ok) throw new Error(`forkChat returned false; toasts "${toasts()}"`);
        fork = (await waitFor("the fork", () => {
          const id = Object.keys(chats()).map(Number).find((i) => !before.has(i));
          return id === undefined ? null : { id };
        }, 20_000)).id;
        useStore.getState().open({ kind: "chat", id: fork });
        await sleep(800);
        await say(fork, "go on from there");
        const reply = texts(fork).at(-1) ?? "";
        const want = `a fork of ${src.sessionId} at ${t1.forkAt}`;
        if (!reply.includes(want)) throw new Error(`reply ${JSON.stringify(reply)}; want "${want}"`);
        const link = await waitFor("the fork's link", () => $('[data-chat-link="from"]'), 10_000).catch(() => null);
        await shot("carry-fork-here", 300);
        return `chat ${fork} in ${chats()[fork].cwd === src.cwd ? "the same folder" : chats()[fork].cwd}; reply "${reply}"; link "${text(link)}" (${link?.dataset.chatLinkKind ?? "none"})`;
      });
      await step("carry-on: Fork from turn 1 in a new worktree: a summary handoff (Claude keeps conversations per folder)", async () => {
        const t1 = turns(a)[0];
        const src = sourceOfChat(a)!;
        const before = new Set(Object.keys(chats()).map(Number));
        const ok = await forkChat(src, t1, "worktree");
        if (!ok) throw new Error(`forkChat returned false; toasts "${toasts()}"`);
        const id = (await waitFor("the fork", () => {
          const n = Object.keys(chats()).map(Number).find((i) => !before.has(i));
          return n === undefined ? null : { id: n };
        }, 20_000)).id;
        const c = chats()[id];
        if (c.cwd === src.cwd) throw new Error("the fork is in the same folder");
        useStore.getState().open({ kind: "chat", id });
        const draft = await waitFor("the summary in the composer", () => {
          const d = draftOf(id);
          return d.length > 50 ? d : null;
        }, 15_000);
        // A fork from turn 1: only turn 1 is in it, not the later "Thanks" turn.
        if (!draft.includes("Run the changes demo") || draft.includes("Thanks, that's all")) throw new Error(`summary ${JSON.stringify(draft.slice(0, 500))}`);
        await shot("carry-fork-worktree", 400);
        await log(`FORK-WORKTREE ${c.cwd}`);
        return `chat ${id} in ${c.cwd.replace(/^.*\/code\//, "~/code/")}; summary ${draft.length} chars; toasts "${toasts()}"`;
      });
    },

    async limit() {
      let id = -1;
      const limitItem = () => (chats()[id]?.items ?? []).filter((i) => i.kind === "limit").at(-1) as (ChatItem & { phase: string; seq: number; resetsMs: number | null; window: string | null; auto: boolean; fireAtMs: number | null }) | undefined;
      // The newest limit's notice (each limit keeps its own in the timeline).
      const notice = () => $all(`[data-chat-timeline="${id}"] [data-limit]`).at(-1) ?? $all("[data-limit]").at(-1) ?? null;
      const resumed = () => texts(id).filter((t) => t.startsWith("Resumed on: "));
      await step("limit: the stand-in refuses a turn on the 5-hour limit, resetting in 8 s: the notice asks", async () => {
        id = await start("limit demo 8");
        const it = await waitFor("the limit item", () => limitItem(), 15_000);
        const n = await waitFor("the notice", () => notice(), 10_000);
        const buttons = $all("[data-limit-action]", n).map((b) => `${b.dataset.limitAction}:${text(b)}`);
        await shot("limit-ask", 300);
        if (it.phase !== "ask" || !buttons.some((b) => b.startsWith("arm:"))) throw new Error(`phase ${it.phase}; buttons ${buttons.join(", ")}`);
        return `"${text($("[data-limit-text]", n))}" | "${text(n).slice(0, 200)}"; window ${it.window}; resets ${it.resetsMs ? new Date(it.resetsMs).toTimeString().slice(0, 8) : "?"}; buttons ${buttons.join(", ")}`;
      });
      await step("limit: Resume at reset arms it: 'Will resume at …' with Cancel", async () => {
        const b = $('[data-limit-action="arm"]', notice()!) as HTMLButtonElement;
        b.click();
        await waitFor("armed", () => limitItem()?.phase === "armed", 10_000);
        await sleep(400);
        const n = notice()!;
        await shot("limit-armed", 200);
        return `"${text(n).slice(0, 200)}"; fires at ${new Date(limitItem()!.fireAtMs ?? 0).toTimeString().slice(0, 8)} (reset + ${Math.round(((limitItem()!.fireAtMs ?? 0) - (limitItem()!.resetsMs ?? 0)) / 1000)} s)`;
      });
      await step("limit: at the reset (plus coool's margin) the continue text goes, word for word", async () => {
        const was = resumed().length;
        await waitFor("the resume", () => resumed().length > was, 240_000);
        const got = resumed().at(-1)!.slice("Resumed on: ".length);
        if (got !== CONTINUE_TEXT) throw new Error(`the stand-in got ${JSON.stringify(got)}`);
        const p = prompts(id).at(-1) ?? "";
        await shot("limit-resumed", 300);
        return `the CLI got ${JSON.stringify(got)}; the chat shows the prompt ${JSON.stringify(p)}; notice now "${text(notice()).slice(0, 120)}" (phase ${limitItem()?.phase})`;
      });
      await step("limit: with 'Resume at reset automatically', the next limit arms itself and resumes", async () => {
        const cur = await api().prefsGet();
        await api().prefsSet({ ...cur, limit_resume: "auto" });
        const seq0 = limitItem()!.seq;
        const was = resumed().length;
        await say(id, "limit demo 8");
        await waitFor("a new limit", () => (limitItem()?.seq ?? 0) > seq0, 15_000);
        await waitFor("armed by itself", () => limitItem()?.phase === "armed", 90_000).catch(() => {
          throw new Error(`not armed (phase ${limitItem()?.phase})`);
        });
        await sleep(300);
        await shot("limit-auto-armed", 200);
        const words = text(notice());
        await waitFor("the resume", () => resumed().length > was, 240_000);
        const got = resumed().at(-1)!.slice("Resumed on: ".length);
        if (got !== CONTINUE_TEXT) throw new Error(`the stand-in got ${JSON.stringify(got)}`);
        return `armed automatically: "${words.slice(0, 160)}" (auto ${limitItem()?.auto}); resumed with ${JSON.stringify(got)}`;
      });
      await step("limit: limit wording in a normal successful answer (still in auto mode): no notice, nothing sent by itself", async () => {
        const seq0 = limitItem()!.seq;
        const notices0 = $all(`[data-chat-timeline="${id}"] [data-limit]`).length;
        const was = resumed().length;
        const turns0 = (chats()[id]?.items ?? []).filter((i) => i.kind === "turn").length;
        await say(id, "limit words demo");
        await waitFor("the answer", () => (texts(id).at(-1) ?? "").includes("nothing was refused"), 30_000);
        await waitFor("the turn to end", () => (chats()[id]?.items ?? []).filter((i) => i.kind === "turn").length > turns0, 30_000);
        // Longer than coool's margin after a reset would be (75 s) is too long to wait here; an armed limit would show at
        // once, and the quoted reset time is hours away, so 20 s shows whether anything was armed or sent.
        await sleep(20_000);
        const notices = $all(`[data-chat-timeline="${id}"] [data-limit]`).length;
        if ((limitItem()?.seq ?? 0) !== seq0) throw new Error(`a new limit item (phase ${limitItem()?.phase})`);
        if (notices !== notices0) throw new Error(`notices ${notices0} -> ${notices}`);
        if (resumed().length !== was) throw new Error("coool sent the continue text by itself");
        await shot("limit-words-no-notice", 200);
        return `the answer quoted the wording; limit items unchanged (seq ${seq0}), notices ${notices}, nothing resumed after 20 s, auto mode on`;
      });
      await step("limit: back to ask; Dismiss closes a new limit's notice without resuming", async () => {
        const cur = await api().prefsGet();
        await api().prefsSet({ ...cur, limit_resume: "ask" });
        const seq0 = limitItem()!.seq;
        await say(id, "limit demo 600");
        await waitFor("a new limit", () => (limitItem()?.seq ?? 0) > seq0, 15_000);
        await sleep(3_000);
        if (limitItem()?.phase !== "ask") throw new Error(`phase ${limitItem()?.phase} in ask mode`);
        ($('[data-limit-action="dismiss"]', notice()!) as HTMLButtonElement).click();
        await waitFor("dismissed", () => limitItem()?.phase === "dismissed", 10_000);
        await sleep(300);
        await shot("limit-dismissed", 200);
        return `"${text(notice()).slice(0, 160)}"`;
      });
    },

    async "ladder-restart"() {
      const reply = (id: number) => texts(id).at(-1) ?? "";
      const pidOf = (s: string) => /pid (\d+)/.exec(s)?.[1] ?? "?";
      for (const on of [true, false]) {
        await step(`ladder-restart: a chat with Ladder ${on ? "on" : "off"}: restarted, its new CLI starts with Ladder ${on ? "again" : "still off"}`, async () => {
          const id = await start("hello", { ladder: { on } });
          const r1 = reply(id);
          if (!r1.includes(`ladder ${on ? "on" : "off"}`)) throw new Error(`first process: ${r1}`);
          const ok = await restartChat(id);
          if (!ok) throw new Error(`restartChat returned false; toasts "${toasts()}"`);
          await sleep(2_500);
          await say(id, "hello again");
          const r2 = reply(id);
          if (pidOf(r2) === pidOf(r1)) throw new Error(`the same process after the restart: ${r2}`);
          if (!r2.includes(`ladder ${on ? "on" : "off"}`)) throw new Error(`after the restart: ${r2}`);
          return `before: "${r1}"; after: "${r2}"`;
        });
      }
    },

    async "usage-refresh"() {
      const ver = (cli: "opencode" | "antigravity") => Number((ladderStatusNow()?.[cli]?.version ?? "").split(".").at(-1) ?? NaN);
      await step("usage-refresh: the stand-in OpenCode and Antigravity are read at start (installed, signed in)", async () => {
        const st = await waitFor("both read", () => {
          const s = ladderStatusNow();
          return s?.opencode?.installed && s?.antigravity?.installed ? s : null;
        }, 60_000).catch(async () => {
          const s = await api().ladderStatus();
          setLadderStatus(s);
          if (!s?.opencode?.installed || !s?.antigravity?.installed) throw new Error(`status ${JSON.stringify({ opencode: s?.opencode, antigravity: s?.antigravity })}`);
          return s;
        });
        return `OpenCode ${JSON.stringify(st.opencode)}; Antigravity ${JSON.stringify(st.antigravity)}`;
      });
      useStore.getState().openSettings("usage");
      for (const [cli, label] of [["opencode", "OpenCode"], ["antigravity", "Antigravity"]] as const) {
        await step(`usage-refresh: Settings > Usage: ${label}'s refresh button reads it again ('Checking…', then 'Updated …')`, async () => {
          const box = await waitFor(`the ${label} block`, () => $(`[data-settings-usage] [data-usage-provider="${cli}"]`), 15_000);
          const b = $all("button", box).find((x) => /^Refresh /.test(x.getAttribute("title") ?? "")) as HTMLButtonElement | undefined;
          if (!b) throw new Error(`no refresh button in ${text(box)}`);
          // A reading less than 5 s old isn't taken again (ladder.rs REFRESH_GAP_MS): the one at launch may be that recent.
          const checked = () => (cli === "opencode" ? ladderStatusNow()?.opencode_checked_ms : ladderStatusNow()?.antigravity_checked_ms) ?? 0;
          await sleep(Math.max(0, checked() + 6_000 - Date.now()));
          const v0 = ver(cli);
          b.click();
          const checking = await waitFor("Checking…", () => /Checking…/.test(text(box)), 3_000).then(
            () => true,
            () => false,
          );
          await waitFor("read again", () => ver(cli) > v0, 30_000).catch(() => {
            throw new Error(`the CLI wasn't read again (version call count ${v0} -> ${ver(cli)}); block "${text(box)}"`);
          });
          await waitFor("Updated", () => /Updated/.test(text(box)), 10_000);
          await shot(`usage-refresh-${cli}`, 300);
          // A second press within a few seconds does nothing (refreshAllowed).
          const v1 = ver(cli);
          b.click();
          await sleep(2_500);
          return `--version calls ${v0} -> ${v1}${ver(cli) > v1 ? ` -> ${ver(cli)} (a quick second press read it AGAIN)` : " (a quick second press: nothing)"}; "Checking…" seen: ${checking}; block "${text(box)}"`;
        });
      }
      useStore.getState().closeSettings();
    },
  };
}

