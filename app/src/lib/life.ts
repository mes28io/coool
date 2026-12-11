// When coool closes unexpectedly (APP_SPEC "When coool closes unexpectedly"; app/src-tauri/src/life.rs): the page's
// side. It reads the lifecycle status once, beats every few seconds so the watchdog can tell a stuck page, keeps the
// open tabs so a relaunch (or a reloaded page) can put them back, and holds what the notice shows.

import { create } from "zustand";
import { api } from "./backend";
import { useStore } from "../store";
import { sessionKey } from "./types";
import { keepTabs, restoreTabs, TABS_KEY, type LifeStatus } from "./lifeRules";

const BEAT_MS = 3000;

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
    restoreWhenReady();
  },
}));

let restoring = false;
let saving = false;

/** Puts the kept tabs back once the sessions are known, then keeps them from then on. */
function restoreWhenReady() {
  if (restoring) return;
  restoring = true;
  const go = () => {
    const s = useStore.getState();
    if (!s.ready) return false;
    const known = new Set(s.allSessions.map(sessionKey));
    const k = restoreTabs(localStorage.getItem(TABS_KEY), known);
    if (k && s.tabs.length === 0) useStore.setState({ tabs: k.tabs, activeTab: k.active });
    startSaving();
    return true;
  };
  if (go()) return;
  const off = useStore.subscribe(() => {
    if (go()) off();
  });
}

/** The open tabs, kept (sessions only) a moment after they change. */
function startSaving() {
  if (saving) return;
  saving = true;
  let t: ReturnType<typeof setTimeout> | null = null;
  let last = useStore.getState().tabs;
  let lastActive = useStore.getState().activeTab;
  useStore.subscribe((s) => {
    if (s.tabs === last && s.activeTab === lastActive) return;
    last = s.tabs;
    lastActive = s.activeTab;
    if (t) clearTimeout(t);
    t = setTimeout(() => {
      try {
        localStorage.setItem(TABS_KEY, JSON.stringify(keepTabs(last, lastActive, Date.now())));
      } catch {}
    }, 1000);
  });
}

let started = false;

/** At startup (App): the status, the heartbeat, and the tabs. Returns the cleanup. */
export function watchLife(): () => void {
  if (started) return () => {};
  started = true;
  void api()
    .lifeStatus()
    .then((status) => {
      useLife.setState({ status });
      // After an unexpected close (or a reload of a stuck page) the last tabs come back, unless this is a safe start.
      if (status?.notice && !status.safe) restoreWhenReady();
      else if (!status?.safe) startSaving();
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
