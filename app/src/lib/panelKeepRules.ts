// What stood beside each chat, kept so a restart brings it back (APP_SPEC "What comes back after a restart"): which side
// panel was open, its browser's tabs, its simulator, its design file and view. Pure: no store, no backend
// (lib/panelKeep.ts does the rest).

import type { BrowserTab, BrowserTabs, RightPanelKind } from "../store";
import type { Camera } from "./design/panelRules";

export const PANELS_KEY = "coool.panels";
/** Chats remembered, the latest used first, and tabs per browser. */
export const PANELS_MAX = 80;
export const TABS_MAX = 20;
const URL_MAX = 4000;

export interface PanelState {
  rightPanel: Record<string, RightPanelKind | "closed">;
  browser: Record<string, BrowserTabs>;
  lastBrowser: Record<string, BrowserTabs>;
  device: Record<string, { udid: string }>;
  /** Design mode: the file and page shown. */
  design: Record<string, { rel: string; page: string | null }>;
  /** Its views, by `<key>|<file>#<page>`. */
  cams: Record<string, Camera>;
  agentsWidth?: number;
  contextWidth?: number;
}
export interface KeptPanels extends PanelState {
  v: 1;
  run: string | null;
  used: Record<string, number>;
}

const FIELDS = ["rightPanel", "browser", "lastBrowser", "device", "design"] as const;
const KINDS: RightPanelKind[] = ["agents", "models", "browser", "device", "mac", "view3d", "context", "changes"];
export const NO_PANELS: PanelState = { rightPanel: {}, browser: {}, lastBrowser: {}, device: {}, design: {}, cams: {} };
const camOwner = (k: string) => k.slice(0, k.indexOf("|"));

/** A browser's tabs as they can be opened again: each web tab at the page it had got to. */
function keepTabs(b: BrowserTabs): BrowserTabs | null {
  const tabs = b.tabs.flatMap((t): BrowserTab[] => {
    if (t.page?.kind === "start") return [{ id: t.id, page: { kind: "start" } }];
    if (t.page?.kind !== "web") return [];
    const url = [t.url, t.page.url].find((u) => typeof u === "string" && /^https?:\/\//i.test(u) && u.length <= URL_MAX);
    return url ? [{ id: t.id, page: { kind: "web", url, n: 0 }, url, ...(t.title ? { title: String(t.title).slice(0, 300) } : {}), // An agent's, but of no open request: those are counted anew in each run.
            ...(t.agent != null ? { agent: 0 } : {}) }] : [];
  });
  if (!tabs.length) return null;
  // The one in front is always among those kept.
  const at = Math.max(0, tabs.findIndex((t) => t.id === b.active));
  const from = Math.min(Math.max(0, at - TABS_MAX + 1), Math.max(0, tabs.length - TABS_MAX));
  return { tabs: tabs.slice(from, from + TABS_MAX), active: tabs[at].id };
}

/** As kept: the chats used last. `used`: when each one's panels last changed. */
export function keepPanels(s: PanelState, used: Record<string, number>, run: string | null): KeptPanels {
  const keys = new Set([...FIELDS.flatMap((f) => Object.keys(s[f])), ...Object.keys(s.cams).map(camOwner)]);
  const stay = [...keys].sort((a, b) => (used[b] ?? 0) - (used[a] ?? 0)).slice(0, PANELS_MAX);
  const pick = <T, U>(r: Record<string, T>, f: (v: T) => U | null): Record<string, U> => Object.fromEntries(stay.flatMap((k) => (k in r ? [[k, f(r[k])] as const] : [])).filter((e): e is readonly [string, U] => e[1] !== null));
  const same = <T,>(v: T) => v;
  return {
    v: 1,
    run,
    used: Object.fromEntries(stay.map((k) => [k, used[k] ?? 0])),
    rightPanel: pick(s.rightPanel, same),
    browser: pick(s.browser, keepTabs),
    lastBrowser: pick(s.lastBrowser, keepTabs),
    device: pick(s.device, same),
    design: pick(s.design, same),
    cams: Object.fromEntries(Object.entries(s.cams).filter(([k]) => stay.includes(camOwner(k)))),
    agentsWidth: s.agentsWidth,
    contextWidth: s.contextWidth,
  };
}

const rec = (v: unknown): Record<string, unknown> => (v && typeof v === "object" && !Array.isArray(v) ? (v as Record<string, unknown>) : {});
const num = (v: unknown): v is number => typeof v === "number" && Number.isFinite(v);

/**
 * What comes back. Another run of the app: chats known only by their number (`chat:<id>`) are left out, numbers are
 * handed out anew. `crashed`: coool ended unexpectedly, so the 3D panel, which starts Blender, waits to be opened.
 */
export function readPanels(raw: string | null, run: string | null, crashed: boolean): (PanelState & { used: Record<string, number>; run: string | null }) | null {
  let k: Record<string, unknown>;
  try {
    k = rec(JSON.parse(raw ?? "null"));
  } catch {
    return null;
  }
  if (k.v !== 1) return null;
  const same = !!run && k.run === run;
  const mine = <T,>(v: unknown, f: (x: unknown) => T | null): Record<string, T> =>
    Object.fromEntries(
      Object.entries(rec(v)).flatMap(([key, x]) => {
        if (!same && key.startsWith("chat:")) return [];
        const y = f(x);
        return y === null ? [] : [[key, y]];
      }),
    );
  const tabs = (x: unknown) => {
    const b = rec(x);
    const l = (Array.isArray(b.tabs) ? b.tabs : []).filter((t) => num(rec(t).id)) as BrowserTab[];
    return keepTabs({ tabs: l, active: num(b.active) ? b.active : -1 });
  };
  const browser = mine(k.browser, tabs);
  const out = {
    run: typeof k.run === "string" ? k.run : null,
    used: mine(k.used, (x) => (num(x) ? x : null)),
    browser,
    lastBrowser: mine(k.lastBrowser, tabs),
    rightPanel: mine(k.rightPanel, (x) => (x === "closed" || KINDS.includes(x as RightPanelKind) ? (x as RightPanelKind | "closed") : null)),
    device: mine(k.device, (x) => (typeof rec(x).udid === "string" ? { udid: rec(x).udid as string } : null)),
    design: mine(k.design, (x) => (typeof rec(x).rel === "string" ? { rel: rec(x).rel as string, page: typeof rec(x).page === "string" ? (rec(x).page as string) : null } : null)),
    cams: mine(k.cams, (x) => {
      const c = rec(x);
      return num(c.x) && num(c.y) && num(c.zoom) && c.zoom > 0 ? { x: c.x, y: c.y, zoom: c.zoom } : null;
    }),
    ...(num(k.agentsWidth) ? { agentsWidth: k.agentsWidth } : {}),
    ...(num(k.contextWidth) ? { contextWidth: k.contextWidth } : {}),
  };
  for (const [key, v] of Object.entries(out.rightPanel)) if ((v === "browser" && !browser[key]) || (v === "view3d" && crashed && !same)) out.rightPanel[key] = "closed";
  return out;
}
