// Keeps what stands beside each chat (side panel, browser tabs, simulator, design file and view) a moment after it
// changes, and puts it back when coool starts. Rules: lib/panelKeepRules.ts. Nothing opens by being put back: a browser
// tab's page loads when its chat and tab are on screen.

import { leaves, movePanels, revivePanels, useStore } from "../store";
import { api } from "./backend";
import { DEFAULT_UI, useCams, useDesign, userMoved } from "./design/store";
import { keepPanels, NO_PANELS, PANELS_KEY, type PanelState, readPanels } from "./panelKeepRules";

const SAVE_MS = 400;
let used: Record<string, number> = {};
let started = false;

function now(): PanelState {
  const s = useStore.getState();
  const design: PanelState["design"] = {};
  for (const [k, u] of Object.entries(useDesign.getState().ui)) if (u.rel) design[k] = { rel: u.rel, page: u.page };
  // Only views the person moved: the others follow the content.
  const cams = Object.fromEntries(Object.entries(useCams.getState().cams).filter(([k]) => userMoved.has(k)));
  return { rightPanel: s.rightPanel, browser: s.browser, lastBrowser: s.lastBrowser, device: s.device, design, cams, agentsWidth: s.agentsWidth, contextWidth: s.contextWidth };
}

/** A chat got its session: its design file and views go along (the store moves the panels). */
function moveDesign(from: string, to: string) {
  const ui = useDesign.getState().ui;
  if (ui[from] && !ui[to])
    useDesign.setState((s) => {
      const { [from]: mine, ...rest } = s.ui;
      return { ui: { ...rest, [to]: mine } };
    });
  const cams = useCams.getState().cams;
  const moved = Object.keys(cams).filter((k) => k.startsWith(`${from}|`));
  if (!moved.length) return;
  const next = { ...cams };
  for (const k of moved) {
    const at = to + k.slice(from.length);
    if (!(at in next)) {
      next[at] = next[k];
      if (userMoved.has(k)) userMoved.add(at);
    }
    delete next[k];
    userMoved.delete(k);
  }
  useCams.setState({ cams: next });
}

/** Simulators that came back, to be each chat's own again once it runs: nothing boots by it. */
let phones: Record<string, { udid: string }> = {};
let binding = false;
const RETRY_MS = 5000;
async function bindPhones(tries = 12) {
  if (binding) return;
  const want = () => Object.entries(useStore.getState().chatOwner).filter(([, key]) => phones[key]);
  if (!want().length) return;
  binding = true;
  let failed = false;
  try {
    const { available, devices } = await api().simDevices();
    for (const [chat, key] of want()) {
      const { udid } = phones[key];
      // Another one was picked since, or it is gone.
      if (useStore.getState().device[key]?.udid === udid && available && devices.some((d) => d.udid === udid)) await api().simBind(Number(chat), udid);
      delete phones[key];
    }
  } catch {
    failed = true;
  }
  binding = false;
  if (!failed) void bindPhones(tries);
  else if (tries > 1) setTimeout(() => void bindPhones(tries - 1), RETRY_MS);
}

/** Once at startup, when it is known which run this is. */
export function startPanels(run: string | null, crashed: boolean) {
  if (started) return;
  started = true;
  let raw: string | null = null;
  try {
    raw = localStorage.getItem(PANELS_KEY);
  } catch {}
  const k = readPanels(raw, run, crashed);
  let moved = false;
  if (k) {
    used = k.used;
    // Chats that got their session since (the page was reloaded in between).
    const owners = Object.entries(useStore.getState().chatOwner).map(([c, key]): [string, string] => [`chat:${c}`, key]);
    revivePanels({ ...k, ...movePanels(k, owners) });
    useDesign.setState((s) => ({ ui: { ...Object.fromEntries(Object.entries(k.design).map(([key, d]) => [key, { ...DEFAULT_UI, rel: d.rel, page: d.page }])), ...s.ui } }));
    for (const key of Object.keys(k.cams)) userMoved.add(key);
    useCams.setState((s) => ({ cams: { ...k.cams, ...s.cams } }));
    for (const [from, to] of owners) moveDesign(from, to);
    for (const [, to] of owners) used[to] = Date.now();
    moved = owners.length > 0;
    phones = { ...useStore.getState().device };
    void bindPhones();
  }
  let before = k ? now() : NO_PANELS;
  let t: ReturnType<typeof setTimeout> | null = null;
  let wrote = 0;
  const save = () => {
    if (t) clearTimeout(t);
    t = null;
    const s = now();
    const at = Date.now();
    wrote = at;
    for (const f of ["rightPanel", "browser", "lastBrowser", "device"] as const) for (const key of Object.keys(s[f])) if (s[f][key] !== before[f][key]) used[key] = at;
    for (const key of Object.keys(s.design)) if (s.design[key].rel !== before.design[key]?.rel || s.design[key].page !== before.design[key]?.page) used[key] = at;
    for (const key of Object.keys(s.cams)) if (s.cams[key] !== before.cams[key]) used[key.slice(0, key.indexOf("|"))] = at;
    before = s;
    const kept = keepPanels(s, used, run);
    used = { ...kept.used };
    try {
      localStorage.setItem(PANELS_KEY, JSON.stringify(kept));
    } catch {}
  };
  // At once (coool may quit right after), then every SAVE_MS while it keeps changing.
  const soon = () => {
    if (Date.now() - wrote >= SAVE_MS) save();
    else t ??= setTimeout(save, SAVE_MS);
  };
  if (moved) soon();
  useStore.subscribe((s, p) => {
    if (s.chatOwner !== p.chatOwner) {
      for (const [c, key] of Object.entries(s.chatOwner)) if (p.chatOwner[Number(c)] !== key) moveDesign(`chat:${c}`, key);
      void bindPhones();
    }
    // Looked at counts as used.
    if (s.activeTab !== p.activeTab || s.tabs !== p.tabs) {
      const tab = s.tabs.find((t) => t.id === s.activeTab);
      for (const l of tab ? leaves(tab.root) : []) if (l.target?.kind === "session") used[l.target.key] = Date.now();
      soon();
    }
    if (s.rightPanel !== p.rightPanel || s.browser !== p.browser || s.lastBrowser !== p.lastBrowser || s.device !== p.device || s.agentsWidth !== p.agentsWidth || s.contextWidth !== p.contextWidth) soon();
  });
  useDesign.subscribe((s, p) => void (s.ui !== p.ui && soon()));
  useCams.subscribe(soon);
  window.addEventListener("pagehide", () => t && save());
}
