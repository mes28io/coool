// The New session sheet's starts beyond one chat (APP_SPEC "New session" > Start in the background, Compare models):
// the sheet's "Start in a new worktree" path as one function (both the single start and a compare set run it), the
// compare start itself (one chat per chosen model, each in its own new worktree, the same prompt), and the set's
// titles, given once each chat's session is known. The rules (cap, refusal, names) are lib/flowRules.ts.

import { newChat } from "./actions";
import type { Attachment } from "./attachRules";
import { api } from "./backend";
import { useChats } from "./chat";
import { shortTitle, folderName } from "./format";
import type { ChatLadder } from "./ladder";
import { modelLabel } from "./models";
import { seenModelsNow } from "./prefs";
import { withSetupNote } from "./projectFileRules";
import { compareTitle, compareWorktreeName, pickLabels, type ModelPick } from "./flowRules";
import type { Provider } from "./types";
import { useStore } from "../store";

/**
 * APP_SPEC "Project file": a new worktree of `where`, given the project's approved coool.json setup before the chat
 * starts; a failure or a skip doesn't block it, the agent gets one line above the first message. Returns the folder
 * to start in, the first message, and what to tell the person (the caller toasts it, or gathers a set's).
 */
export async function worktreeStart(where: string, name: string, prompt: string): Promise<{ cwd: string; first: string; branch: string; setup: { text: string; error: boolean } | null }> {
  const w = await api().worktreeCreate(where, name);
  const o = await api()
    .worktreePrepare(w.path)
    .catch(() => null);
  const setup = o && o.state !== "none" ? { text: o.state === "ok" ? `Worktree set up (${o.summary})` : o.state === "skipped" ? "Setup skipped: approve coool.json in Settings > Git & worktrees" : `Setup ${o.state}: ${o.summary}`, error: o.state !== "ok" } : null;
  return { cwd: w.path, first: withSetupNote(prompt, o?.note), branch: w.branch, setup };
}

/** Gives the chat its name once its CLI reports the session (a name given in coool is pinned, never auto-replaced). */
export function nameWhenKnown(chatId: number, provider: Provider, title: string) {
  let done = false;
  const unsub = useChats.subscribe((st) => check(st.chats[chatId]?.sessionId ?? null));
  const timer = setTimeout(() => stop(), 10 * 60_000);
  function stop() {
    done = true;
    unsub();
    clearTimeout(timer);
  }
  function check(sid: string | null) {
    if (done || !sid) return;
    stop();
    void api()
      .renameSession(provider, sid, title)
      .catch(() => {});
  }
  check(useChats.getState().chats[chatId]?.sessionId ?? null);
}

export interface CompareStart {
  picks: ModelPick[];
  /** The repository folder chosen in the sheet. */
  where: string;
  prompt: string;
  /** The sheet's agent: its mode, Ladder and account choices go to the picks of that CLI only. */
  provider: Provider;
  permissionMode?: string | null;
  ladder?: ChatLadder;
  account?: string;
  attachments: Attachment[];
  /** All in the background (⇧⌘↵); else the first one opens. */
  background: boolean;
  started?: (id: number) => void;
}

/**
 * One chat per pick, one after the other (worktree names are chosen against the ones already made), each in its own
 * new worktree with the same prompt, titled "<title> · <model>". Returns the new chat ids; a failure stops the rest
 * and is thrown with how far it got.
 */
/** A model's short name: the one its CLI reported ("GPT-6.2-Sol"), else coool's reading of the id ("Opus 4.1"). */
export function nameOfModel(id: string): string {
  const seen = seenModelsNow();
  return Object.values(seen).flat().find((m) => m.id === id)?.label || modelLabel(id);
}

export async function startCompare(c: CompareStart): Promise<number[]> {
  const labels = pickLabels(c.picks, nameOfModel);
  const base = shortTitle(c.prompt, 48) || folderName(c.where);
  const ids: number[] = [];
  const setupNotes: string[] = [];
  for (let i = 0; i < c.picks.length; i++) {
    const p = c.picks[i];
    try {
      const w = await worktreeStart(c.where, compareWorktreeName(c.prompt, labels[i]), c.prompt);
      if (w.setup?.error) setupNotes.push(`${labels[i]}: ${w.setup.text}`);
      const own = p.provider === c.provider;
      await newChat({
        fresh: true,
        provider: p.provider,
        cwd: w.cwd,
        prompt: w.first,
        model: p.model,
        permissionMode: own ? c.permissionMode : undefined,
        ladder: own ? c.ladder : undefined,
        account: own && p.provider === "claude" ? c.account : undefined,
        attachments: c.attachments,
        background: c.background || i > 0,
        started: (id) => {
          ids.push(id);
          nameWhenKnown(id, p.provider, compareTitle(base, labels[i]));
          c.started?.(id);
        },
      });
    } catch (e) {
      const why = String(e).replace(/^Error: /, "");
      throw new Error(ids.length ? `Started ${ids.length} of ${c.picks.length} (${labels.slice(0, ids.length).join(", ")}); ${labels[i]} failed: ${why}` : why, { cause: e });
    }
  }
  const st = useStore.getState();
  for (const n of setupNotes) st.toast(n, "error");
  return ids;
}
