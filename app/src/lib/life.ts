// When coool closes unexpectedly (APP_SPEC "When coool closes unexpectedly"; app/src-tauri/src/life.rs): the page's
// side. It reads the lifecycle status once, beats every few seconds so the watchdog can tell a stuck page, keeps the
// open tabs so a relaunch (or a reloaded page) can put them back, and holds what the notice shows.

import { create } from "zustand";
import { api } from "./backend";
import { leaves, useStore } from "../store";
import { sessionKey, type Provider } from "./types";
import { startPanels } from "./panelKeep";
import { chatCall, resumeSession } from "./actions";
import { allBack, CARRY_ON, carriedText, keptSessions, keepTabs, mergeTabs, restoreTabs, TABS_KEY, type LifeStatus } from "./lifeRules";

const BEAT_MS = 3000;
/** The tabs that can come back do by now, whatever the session list still reads. */
const LIST_MS = 20_000;

interface LifeState {
  status: LifeStatus | null;
  /** The notice was closed for this launch. */
  closed: boolean;
  dismiss(): void;
  startNormally(): Promise<void>;
}

export const useLife = create<LifeState>((set, get) => ({
  status: null,
  closed: false,
  dismiss() {
    set({ closed: true });
    void api().lifeDismiss();
  },
  async startNormally() {
    await api().lifeStartNormally();
    const st = get().status;
    set({ status: st ? { ...st, safe: null } : st });
    // What the safe start held back on the page: the last tabs.
    acted = false;
    comeBack();
  },
}));

const runNow = () => useLife.getState().status?.run ?? null;

/** What was open before, on any start: the side panels first, so a tab that returns has its own beside it. */
function comeBack() {
  const st = useLife.getState().status;
  startPanels(runNow(), !!st?.notice && st.notice.kind !== "page");
  restoreWhenReady();
}

/** Someone already at work on Home isn't pulled away: the tabs come back beside it. */
let acted = false;
const act = () => void (acted = true);

const SAVE_MS = 300;
const FILL_MS = 1200;
/** What is there by then is put back; the rest follows as it comes, until LIST_MS. */
const EARLY_MS = 4000;
let restoring = false;
let saving = false;

/** The answer, or a failure at `until`. */
const within = <T>(until: number, p: Promise<T>): Promise<T> => Promise.race([p, new Promise<T>((_, no) => setTimeout(() => no(new Error("no answer in time")), Math.max(0, until - Date.now())))]);

/** Loads an older chat into the store, as opening it from History does; resolves also when it is gone. */
async function fromHistory(key: string): Promise<void> {
  const i = key.indexOf(":");
  const until = Date.now() + LIST_MS;
  const there = () => useStore.getState().allSessions.some((s) => sessionKey(s) === key);
  while (!there() && Date.now() < until) {
    try {
      await within(until, api().historyOpen(key.slice(0, i) as Provider, key.slice(i + 1)));
      for (let n = 0; n < 40 && !there(); n++) await new Promise((ok) => setTimeout(ok, 50));
      return;
    } catch (e) {
      // Gone only when History says so with its index complete, and the list (which may have a newer chat) is whole.
      const ready = await within(until, api().historyQuery({ limit: 1 })).then((p) => p.status.ready, () => false);
      if (ready && /isn't there any more/.test(String(e)) && !useStore.getState().loading) return;
      await new Promise((ok) => setTimeout(ok, 1500));
    }
  }
}

/** Chats the restart cut off in the middle of a turn go on by themselves, where they are. */
async function carryOn() {
  const went = await Promise.all(
    (await api().chatsCut()).map(async (c) => {
      const key = `${c.provider}:${c.session}`;
      await fromHistory(key);
      const st = useStore.getState();
      const s = st.allSessions.find((x) => sessionKey(x) === key);
      // Gone, or the person wrote in it meanwhile.
      if (!s || (s.chat != null && st.chatInfos[s.chat]?.running)) return false;
      const id = await resumeSession(s, undefined, { permissionMode: c.permission_mode || null, quiet: true });
      return id !== undefined && (await chatCall(id, () => api().chatSend(id, CARRY_ON)));
    }),
  );
  const n = went.filter(Boolean).length;
  if (n) useStore.getState().toast(carriedText(n));
}

/** Puts the kept tabs back once the sessions are known, then keeps them from then on. */
function restoreWhenReady() {
  if (restoring) return;
  restoring = true;
  let done = false;
  let late = false;
  // Put back before the list was whole: a tab closed since stays closed, the rest still comes.
  let early: Set<string> | null = null;
  // Chats older than the store's day are not in the list by themselves: they are loaded from History first.
  // Not before the list had a moment to fill by itself (it goes on reading transcripts long after).
  let asked = false;
  let asking = 0;
  let listAt = 0;
  let off = () => {};
  const ask = (key: string) => {
    asking++;
    void fromHistory(key).finally(() => {
      asking--;
      if (go()) off();
    });
  };
  const go = (): boolean => {
    if (done) return true;
    const s = useStore.getState();
    if (!s.ready) return false;
    const fresh = (kind: string) => (id: string | number) => !early?.has(`${kind} ${id}`);
    const known = new Set(s.allSessions.map(sessionKey).filter(fresh("session")));
    const live = { run: runNow(), chats: new Set(Object.keys(s.chatInfos).map(Number).filter(fresh("chat"))), ptys: new Set(Object.keys(s.ptys).map(Number).filter(fresh("pty"))) };
    const raw = localStorage.getItem(TABS_KEY);
    const k = restoreTabs(raw, known, live);
    if (!listAt) {
      listAt = Date.now();
      setTimeout(() => go() && off(), FILL_MS);
    }
    if (!asked && (!s.loading || Date.now() - listAt >= FILL_MS)) {
      asked = true;
      const have = new Set(s.allSessions.map(sessionKey));
      for (const key of keptSessions(raw)) if (!have.has(key)) ask(key);
    }
    // The list is empty at first and fills in: wait for what was open, until each chat is there or known to be gone.
    const whole = (asked && !asking) || (!early && allBack(raw, k, live));
    if (!whole && (!late || early)) return false;
    const again = !!early;
    done = whole;
    // Nothing is saved until the list is whole: what is still missing would be forgotten.
    if (!whole) early = new Set((k?.tabs ?? []).flatMap((t) => leaves(t.root).flatMap((l) => (l.target ? [`${l.target.kind} ${l.target.kind === "session" ? l.target.key : l.target.id}`] : []))));
    window.removeEventListener("pointerdown", act, true);
    window.removeEventListener("keydown", act, true);
    if (k) {
      const m = mergeTabs(k, { tabs: s.tabs, active: s.activeTab }, (t) => {
        const owner = t.kind === "chat" ? s.chatOwner[t.id] : t.kind === "pty" ? s.ptyOwner[t.id] : t.key;
        return owner ?? `${t.kind} ${t.kind === "session" ? t.key : t.id}`;
      });
      useStore.setState({ tabs: m.tabs, activeTab: acted || again ? s.activeTab : m.active });
    }
    if (whole) startSaving();
    return whole;
  };
  if (go()) return;
  off = useStore.subscribe(() => {
    if (go()) off();
  });
  setTimeout(() => {
    late = true;
    if (go()) off();
  }, EARLY_MS);
}

/** The open tabs, kept as they change (at once: coool may quit right after; then every SAVE_MS while they keep changing). */
function startSaving() {
  if (saving) return;
  saving = true;
  let t: ReturnType<typeof setTimeout> | null = null;
  let last = useStore.getState().tabs;
  let lastActive = useStore.getState().activeTab;
  let at = 0;
  const write = () => {
    if (t) clearTimeout(t);
    t = null;
    at = Date.now();
    try {
      localStorage.setItem(TABS_KEY, JSON.stringify(keepTabs(last, lastActive, Date.now(), runNow())));
    } catch {}
  };
  useStore.subscribe((s) => {
    if (s.tabs === last && s.activeTab === lastActive) return;
    last = s.tabs;
    lastActive = s.activeTab;
    if (Date.now() - at >= SAVE_MS) write();
    else t ??= setTimeout(write, SAVE_MS);
  });
  window.addEventListener("pagehide", () => t && write());
  // What came back and what was opened meanwhile, together.
  if (last.length) write();
}

let started = false;

/** At startup (App): the status, the heartbeat, and the tabs. Returns the cleanup. */
export function watchLife(): () => void {
  if (started) return () => {};
  started = true;
  window.addEventListener("pointerdown", act, true);
  window.addEventListener("keydown", act, true);
  void api()
    .lifeStatus()
    .then((status) => {
      useLife.setState({ status });
      // What was open comes back after any close, unless this is a safe start (a self-test starts empty).
      if (status?.safe) return;
      if (status?.test && !status.notice) startSaving();
      else {
        comeBack();
        void carryOn();
      }
    });
  const beat = () => {
    if (document.visibilityState === "visible") void api().lifeBeat();
  };
  beat();
  const t = setInterval(beat, BEAT_MS);
  document.addEventListener("visibilitychange", beat);
  return () => {
    clearInterval(t);
    document.removeEventListener("visibilitychange", beat);
  };
}
