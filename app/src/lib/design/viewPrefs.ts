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
