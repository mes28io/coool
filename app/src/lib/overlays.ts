// Popovers and menus on screen, for the in-app browser: a native webview draws above every HTML element, so one
// that a popover overlaps hides while the popover is open (lib/browser.ts, components/BrowserPanel.tsx).

const overlays = new Set<HTMLElement>();
const listeners = new Set<() => void>();

export function registerOverlay(el: HTMLElement): () => void {
  overlays.add(el);
  listeners.forEach((f) => f());
  return () => {
    overlays.delete(el);
    listeners.forEach((f) => f());
  };
}

/** A callback ref for a viewer, dialog or page drawn over the app: it counts as an overlay while mounted (React 19
 * ref cleanup), so the browser panel's page hides under it instead of drawing on top. */
export const overlayRef = (el: HTMLElement | null) => (el ? registerOverlay(el) : undefined);

export function onOverlays(f: () => void): () => void {
  listeners.add(f);
  return () => void listeners.delete(f);
}

export function overlayCovers(r: { left: number; top: number; right: number; bottom: number }): boolean {
  for (const el of overlays) {
    const o = el.getBoundingClientRect();
    if (o.left < r.right && o.right > r.left && o.top < r.bottom && o.bottom > r.top) return true;
  }
  return false;
}

// Sheets (the New session, Rewind, Push and PR sheets): while one is open the toasts move to the top of the window so
// they never sit on its buttons (App.tsx Toasts).
const sheets = new Set<HTMLElement>();
const sheetListeners = new Set<() => void>();

/** A callback ref for a sheet's root: it counts as an open sheet while mounted. */
export const sheetRef = (el: HTMLElement | null) => {
  if (!el) return;
  sheets.add(el);
  sheetListeners.forEach((f) => f());
  return () => {
    sheets.delete(el);
    sheetListeners.forEach((f) => f());
  };
};
export const onSheets = (f: () => void) => (sheetListeners.add(f), () => void sheetListeners.delete(f));
export const sheetOpen = () => sheets.size > 0;
