// Keeps what stands beside each chat (side panel, browser tabs, simulator, design file and view) a moment after it
// changes, and puts it back when coool starts. Rules: lib/panelKeepRules.ts. Nothing opens by being put back: a browser
// tab's page loads when its chat and tab are on screen.

import { revivePanels, useStore } from "../store";
import { useCams, useDesign } from "./design/store";
import { DEFAULT_UI } from "./design/store";
import { keepPanels, NO_PANELS, PANELS_KEY, type PanelState, readPanels } from "./panelKeepRules";

const SAVE_MS = 1000;
let used: Record<string, number> = {};
let started = false;

function now(): PanelState {
  const s = useStore.getState();
  const design: PanelState["design"] = {};
  for (const [k, u] of Object.entries(useDesign.getState().ui)) if (u.rel) design[k] = { rel: u.rel, page: u.page };
  return { rightPanel: s.rightPanel, browser: s.browser, lastBrowser: s.lastBrowser, device: s.device, design, cams: useCams.getState().cams, agentsWidth: s.agentsWidth, contextWidth: s.contextWidth };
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
  if (k) {
    used = k.used;
    revivePanels(k);
    useDesign.setState((s) => ({ ui: { ...Object.fromEntries(Object.entries(k.design).map(([key, d]) => [key, { ...DEFAULT_UI, rel: d.rel, page: d.page }])), ...s.ui } }));
    useCams.setState((s) => ({ cams: { ...k.cams, ...s.cams } }));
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
    if (s.rightPanel !== p.rightPanel || s.browser !== p.browser || s.lastBrowser !== p.lastBrowser || s.device !== p.device || s.agentsWidth !== p.agentsWidth || s.contextWidth !== p.contextWidth) soon();
  });
  useDesign.subscribe((s, p) => void (s.ui !== p.ui && soon()));
  useCams.subscribe(soon);
  window.addEventListener("pagehide", () => t && save());
}
