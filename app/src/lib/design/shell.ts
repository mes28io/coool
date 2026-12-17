// Design mode's own view state, remembered per window in localStorage: the left rail (open, width, tab) and the
// floating chat (place, collapsed). Not the document's: that is lib/design/store.ts.

import { create } from "zustand";
import { clampRail, RAIL_DEFAULT, type Pos } from "./modeRules.ts";

export type RailTab = "layers" | "assets";

const read = (k: string): string | null => {
  try {
    return localStorage.getItem(k);
  } catch {
    return null;
  }
};
const write = (k: string, v: string) => {
  try {
    localStorage.setItem(k, v);
  } catch {}
};

function readPos(): Pos | null {
  try {
    const v = JSON.parse(read("coool.design.chatPos") ?? "null");
    return v && Number.isFinite(v.x) && Number.isFinite(v.y) ? { x: v.x, y: v.y } : null;
  } catch {
    return null;
  }
}

interface Shell {
  railOpen: boolean;
  railWidth: number;
  railTab: RailTab;
  /** null: the default place (bottom centre). */
  chatPos: Pos | null;
  chatCollapsed: boolean;
  setRailOpen(v: boolean): void;
  setRailWidth(w: number, save?: boolean): void;
  setRailTab(t: RailTab): void;
  setChatPos(p: Pos | null): void;
  setChatCollapsed(v: boolean): void;
}

export const useDesignShell = create<Shell>((set) => ({
  railOpen: read("coool.design.rail") !== "0",
  railWidth: clampRail(Number(read("coool.design.railWidth") ?? RAIL_DEFAULT)),
  railTab: read("coool.design.railTab") === "assets" ? "assets" : "layers",
  chatPos: readPos(),
  chatCollapsed: read("coool.design.chatCollapsed") === "1",
  setRailOpen: (v) => {
    write("coool.design.rail", v ? "1" : "0");
    set({ railOpen: v });
  },
  setRailWidth: (w, save = true) => {
    const v = clampRail(w);
    if (save) write("coool.design.railWidth", String(v));
    set({ railWidth: v });
  },
  setRailTab: (t) => {
    write("coool.design.railTab", t);
    set({ railTab: t });
  },
  setChatPos: (p) => {
    write("coool.design.chatPos", JSON.stringify(p));
    set({ chatPos: p });
  },
  setChatCollapsed: (v) => {
    write("coool.design.chatCollapsed", v ? "1" : "0");
    set({ chatCollapsed: v });
  },
}));
