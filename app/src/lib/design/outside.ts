// Following a design file that something outside the design tools changed (an agent's plain file edit, git, an
// editor). Rust watches the file (`design_check`, asked every WATCH_MS while the file is open) and sends the whole
// document as `design-changed` with kind "reload". This file holds the pure rules: when such a reload may land (not
// in the middle of a drag or a text edit), in what order the held events apply, and how long the note shows.

/** How often an open file is asked about. */
export const WATCH_MS = 300;
/** How long "Updated from outside" shows. */
export const NOTE_MS = 2000;
export const NOTE_TEXT = "Updated from outside";

/** What the person is doing right now: a pointer held down, or a text field with focus. */
export interface Activity {
  pointerDown: boolean;
  /** document.activeElement, reduced. */
  focus: { tag: string; editable: boolean } | null;
}

/** True while a drag or a text edit is going on (a reload waits for it to end). */
export function isBusy(a: Activity): boolean {
  if (a.pointerDown) return true;
  if (!a.focus) return false;
  const t = a.focus.tag.toLowerCase();
  return a.focus.editable || t === "textarea" || t === "input" || t === "select";
}

interface Ev {
  path: string;
  kind: string;
}

/**
 * Lets events through in order. A reload arriving while `busy()` is held, and every later event for that file (they
 * are deltas on the reloaded document), until `flush` finds the person idle.
 */
export function createGate<E extends Ev>(busy: () => boolean, apply: (e: E, afterWait: boolean) => void) {
  const held = new Map<string, E[]>();
  return {
    push(e: E) {
      const q = held.get(e.path);
      if (q) q.push(e);
      else if (e.kind === "reload" && busy()) held.set(e.path, [e]);
      else apply(e, false);
    },
    /** Applies what waited, when the person is idle; true if anything was waiting. */
    flush(): boolean {
      if (!held.size || busy()) return held.size > 0;
      const all = [...held.values()];
      held.clear();
      for (const q of all) for (const e of q) apply(e, true);
      return false;
    },
    waiting: (path: string) => (held.get(path)?.length ?? 0) > 0,
  };
}

/** The panel's state line for a watched file. */
export type FileState = "ok" | "gone";

/** The text of the "file is gone" state. */
export const goneText = (rel: string) => `${rel} was deleted or renamed outside coool. The canvas keeps its last version until the file is back.`;
