// Canvas view toggles that outlive a session: rulers (⇧R) and the minimap (⌥M), remembered in localStorage.

import { create } from "zustand";

const KEY = "coool.design.view";

interface Prefs {
  rulers: boolean;
  minimap: boolean;
}

function load(): Prefs {
  try {
    const raw = JSON.parse(localStorage.getItem(KEY) ?? "{}") as Partial<Prefs>;
    return { rulers: raw.rulers === true, minimap: raw.minimap === true };
  } catch {
    return { rulers: false, minimap: false };
  }
}

export const useView = create<Prefs>(() => load());

function save() {
  try {
    const { rulers, minimap } = useView.getState();
    localStorage.setItem(KEY, JSON.stringify({ rulers, minimap }));
  } catch {
    // private mode or a full disk: the toggle still works for this session
  }
}

export const toggleRulers = () => {
  useView.setState((s) => ({ rulers: !s.rulers }));
  save();
};
export const toggleMinimap = () => {
  useView.setState((s) => ({ minimap: !s.minimap }));
  save();
};

// ---------- the pixel grid (⌘' or ⇧'), remembered per design file; on unless turned off ----------

const GRID_KEY = "coool.design.pixelGrid";

function loadGridOff(): Record<string, true> {
  try {
    const raw = JSON.parse(localStorage.getItem(GRID_KEY) ?? "{}") as Record<string, unknown>;
    const out: Record<string, true> = {};
    for (const [k, v] of Object.entries(raw)) if (v === true) out[k] = true;
    return out;
  } catch {
    return {};
  }
}

/** Files (project path + rel) whose pixel grid is turned off. */
export const usePixelGridOff = create<Record<string, true>>(() => loadGridOff());

export const pixelGridOn = (file: string) => !usePixelGridOff.getState()[file];

export function togglePixelGrid(file: string) {
  usePixelGridOff.setState((s) => {
    const next = { ...s };
    if (next[file]) delete next[file];
    else next[file] = true;
    return next;
  }, true);
  try {
    localStorage.setItem(GRID_KEY, JSON.stringify(usePixelGridOff.getState()));
  } catch {
    // the toggle still works for this session
  }
}

/** How strongly the pixel grid shows at a zoom: nothing below 600 %, fading in to full at 800 % (as in Figma). */
export const pixelGridAlpha = (zoom: number) => Math.max(0, Math.min(1, (zoom - 6) / 2));
