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
function bindPhones(owners: Record<number, string>) {
  const mine = Object.entries(owners).filter(([, key]) => phones[key]);
  if (!mine.length) return;
  const want = mine.map(([chat, key]) => [Number(chat), key, phones[key].udid] as const);
  for (const [, key] of mine) delete phones[key];
  void api()
    .simDevices()
    .then((l) => {
      for (const [chat, key, udid] of want) if (useStore.getState().device[key]?.udid === udid && l.devices.some((d) => d.udid === udid)) void api().simBind(chat, udid).catch(() => {});
    })
    .catch(() => {});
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
  const same = !!run && k?.run === run;
  if (k) {
    used = k.used;
    // Chats that got their session since (the page was reloaded in between).
    const owners = Object.entries(useStore.getState().chatOwner).map(([c, key]): [string, string] => [`chat:${c}`, key]);
    revivePanels({ ...k, ...movePanels(k, owners) });
    useDesign.setState((s) => ({ ui: { ...Object.fromEntries(Object.entries(k.design).map(([key, d]) => [key, { ...DEFAULT_UI, rel: d.rel, page: d.page }])), ...s.ui } }));
    for (const key of Object.keys(k.cams)) userMoved.add(key);
    useCams.setState((s) => ({ cams: { ...k.cams, ...s.cams } }));
    for (const [from, to] of owners) moveDesign(from, to);
    // The same run: the backend still knows them.
    if (!same) phones = { ...k.device };
    bindPhones(useStore.getState().chatOwner);
  }
  let before = k ? now() : NO_PANELS;
  let t: ReturnType<typeof setTimeout> | null = null;
  const save = () => {
    if (t) clearTimeout(t);
    t = null;
    const s = now();
    const at = Date.now();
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
  const soon = () => void (t ??= setTimeout(save, SAVE_MS));
  useStore.subscribe((s, p) => {
    if (s.chatOwner !== p.chatOwner) {
      for (const [c, key] of Object.entries(s.chatOwner)) if (p.chatOwner[Number(c)] !== key) moveDesign(`chat:${c}`, key);
      bindPhones(s.chatOwner);
    }
    // Looked at counts as used.
    if (s.activeTab !== p.activeTab) {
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
