// Push and pull requests, the page side (APP_SPEC "Push and pull requests"): the calls (app commands behind the
// person's clicks: app/src-tauri/src/pr.rs), each folder's ship state, and each chat's PR watch (`pr-watch` events
// from the backend's watcher). The rules are in prRules.ts. In the browser mock (no Tauri) mockPr.ts answers.

import { useCallback, useEffect } from "react";
import { create } from "zustand";
import { isTauri } from "./backend";
import { useChats } from "./chat";
import { offerDraft } from "./drafts";
import { canWake, cleared, fold, isPrUrl, type ChatWatch, type PrDraft, type PrInfo, type Seen, type ShipState, type WatchEvent } from "./prRules";

async function call<T>(cmd: string, args: Record<string, unknown>): Promise<T> {
  if (!isTauri) return (await import("./mockPr")).mockCall(cmd, args) as Promise<T>;
  const { invoke } = await import("@tauri-apps/api/core");
  return invoke<T>(cmd, args);
}

export const prApi = {
  state: (cwd: string, fresh = false) => call<ShipState>("pr_state", { cwd, fresh }),
  /** `seen`: what the button or sheet showed; the backend pushes nothing unless the repository is still that. */
  push: (cwd: string, confirmDefault: boolean, seen: Seen) => call<{ message: string; remote: string; branch: string; commits: number }>("pr_push", { cwd, confirmDefault, seen }),
  draft: (cwd: string, subject: string | null) => call<PrDraft>("pr_draft", { cwd, subject }),
  create: (a: { cwd: string; chat: number | null; session: string | null; title: string; body: string; draft: boolean; seen: Seen }) => call<PrInfo>("pr_create", a),
  watch: (chat: number, cwd: string, number: number, session: string | null, auto: boolean | null) => call<void>("pr_watch", { chat, cwd, number, session, auto }),
  unwatch: (chat: number) => call<void>("pr_unwatch", { chat }),
};

/** Opens a pull request page in the person's browser (only a github.com PR page; the capability allows no other). */
export async function openPr(url: string) {
  if (!isPrUrl(url)) return;
  if (!isTauri) return void window.open(url, "_blank", "noopener");
  const { openUrl } = await import("@tauri-apps/plugin-opener");
  await openUrl(url);
}

interface PrStore {
  /** Ship state by folder. */
  ship: Record<string, ShipState | { error: string }>;
  /** Watches by chat id. */
  watch: Record<number, ChatWatch>;
  /** "Let this chat respond to its PR by itself", by chat id (off unless turned on). */
  auto: Record<number, boolean>;
  setShip: (cwd: string, s: ShipState | { error: string }) => void;
  onEvent: (ev: WatchEvent) => void;
  clear: (chat: number) => void;
  setAuto: (chat: number, on: boolean) => void;
}

export const usePr = create<PrStore>((set) => ({
  ship: {},
  watch: {},
  auto: {},
  setShip: (cwd, s) => set((st) => ({ ship: { ...st.ship, [cwd]: s } })),
  onEvent: (ev) => set((st) => ({ watch: { ...st.watch, [ev.chat]: fold(st.watch[ev.chat], ev, Date.now()) } })),
  clear: (chat) => set((st) => ({ watch: st.watch[chat] ? { ...st.watch, [chat]: cleared(st.watch[chat]) } : st.watch })),
  setAuto: (chat, on) => set((st) => ({ auto: { ...st.auto, [chat]: on } })),
}));

/** Reads a folder's ship state (fresh: past the backend's caches). */
export async function refreshShip(cwd: string, fresh = false) {
  try {
    const s = await prApi.state(cwd, fresh);
    usePr.getState().setShip(cwd, s);
    return s;
  } catch (e) {
    usePr.getState().setShip(cwd, { error: String(e instanceof Error ? e.message : e) });
    return null;
  }
}

/** Watches a chat's open PR (again: only updates the automatic switch on the backend). */
export function watchChat(chat: number, cwd: string, pr: PrInfo, session: string | null) {
  if (pr.state !== "open") return;
  const auto = usePr.getState().auto[chat] ?? false;
  void prApi.watch(chat, cwd, pr.number, session, auto).catch(() => {});
}

/** Puts the prepared message for a chat's PR notices in its composer (the person reads it and sends it). */
export function tellAgent(chat: number) {
  const w = usePr.getState().watch[chat];
  if (!w?.message) return;
  offerDraft(chat, w.message);
  usePr.getState().clear(chat);
}

let listening = false;
/** The backend's `pr-watch` events, once per page. The automatic path's message goes to an idle chat; otherwise to its composer. */
function listenOnce() {
  if (listening) return;
  listening = true;
  const handle = (ev: WatchEvent) => {
    usePr.getState().onEvent(ev);
    if (ev.wake && usePr.getState().auto[ev.chat]) {
      const chat = useChats.getState().chats[ev.chat];
      if (canWake(chat)) void import("./backend").then(({ api }) => api().chatSend(ev.chat, ev.wake!)).catch(() => offerDraft(ev.chat, ev.wake!));
      else offerDraft(ev.chat, ev.wake);
    }
  };
  if (!isTauri) return void import("./mockPr").then((m) => m.onMockWatch(handle));
  void import("@tauri-apps/api/event").then(({ listen }) => listen<WatchEvent>("pr-watch", (e) => handle(e.payload)));
}

/**
 * A chat's PR: reads the folder's state when the chat shows and every 5 minutes while it does (the backend caches gh's
 * answer 90 s), and watches the open PR it finds. Returns the PR (the watcher's latest, else the lookup's).
 */
export function useChatPr(chat: number | null, cwd: string | null, session: string | null): PrInfo | null {
  const ship = usePr((s) => (cwd ? s.ship[cwd] : undefined));
  const watched = usePr((s) => (chat != null ? s.watch[chat]?.pr : null));
  const look = useCallback(async () => {
    if (!cwd) return;
    const s = await refreshShip(cwd);
    if (s?.repo.pr && chat != null) watchChat(chat, cwd, s.repo.pr, session);
  }, [chat, cwd, session]);
  useEffect(() => {
    listenOnce();
    void look();
    const h = setInterval(() => void look(), 5 * 60_000);
    return () => clearInterval(h);
  }, [look]);
  const found = ship && "repo" in ship ? ship.repo.pr : null;
  // The watcher's read is newer for the PR it watches.
  if (watched && (!found || found.number === watched.number)) return watched;
  return found;
}

export { listenOnce as listenPrWatch };
