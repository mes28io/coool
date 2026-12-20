// Design mode's keyboard (moved out of the old panel frame so tools can add letters in one place). `handleDesignKey`
// is pure over its context: it calls the actions and says whether it took the key. DesignMode wires it to the root's
// keydown, which only runs while focus is inside the canvas area and not in a field.

import { BOOL_CODES } from "../../lib/design/canvasTools";
import { childrenOf } from "../../lib/design/doc";
import { nudgeStep } from "../../lib/design/gridSnap";
import { toggleMinimap, togglePixelGrid, toggleRulers } from "../../lib/design/viewPrefs";
import { escapeSelection, layerNavKey, OWN_ENTER_TAB } from "../../lib/design/panelRules";
import type { Doc } from "../../lib/design/types";
import type { Tool } from "../../lib/design/store";
import type { Actions } from "./actions";
import type { CanvasInput } from "./Canvas";
import { startRename } from "./menus";

export interface KeyLike {
  key: string;
  code: string;
  metaKey: boolean;
  ctrlKey: boolean;
  shiftKey: boolean;
  altKey: boolean;
  target: EventTarget | null;
  preventDefault(): void;
  stopPropagation(): void;
}

export interface KeyCtx {
  actions: Actions;
  doc: Doc;
  page: string;
  selection: string[];
  tool: Tool;
  input: { current: CanvasInput };
  /** The open file (its real path): view settings kept per file, like the pixel grid. */
  file?: string;
  /** Fold every layer row (⌥L). */
  collapseAll?: () => void;
  /** Show or hide the keyboard shortcut sheet (?). */
  shortcuts?: () => void;
}

/** Plain letters that pick a tool (APP_SPEC "Tools"). */
export const TOOL_KEYS: Record<string, Tool> = { v: "move", k: "scale", f: "frame", s: "slice", r: "rect", o: "ellipse", l: "line", p: "pen", t: "text", c: "comment", i: "pin", h: "hand" };

export function handleDesignKey(e: KeyLike, c: KeyCtx): boolean {
  const t = e.target as HTMLElement | null;
  if (t?.closest?.("input, textarea, select, [contenteditable='true']")) return false;
  const { actions, doc, page, selection } = c;
  const mod = e.metaKey || e.ctrlKey;
  const k = e.key;
  const took = () => {
    e.preventDefault();
    e.stopPropagation();
    return true;
  };
  if (e.code === "Space" && !mod) {
    c.input.current.space = true;
    return took();
  }
  // While the pen is drawing or a vector's points are being edited, the canvas takes Enter, Escape, Backspace and arrows first.
  if (c.input.current.key?.(e)) return took();
  // Option works by key code (it changes the typed letter): ⌥⇧U / S / I / X combine, ⌥M is the minimap.
  if (e.altKey && !mod) {
    if (e.shiftKey && BOOL_CODES[e.code]) return actions.combine(BOOL_CODES[e.code]), took();
    if (!e.shiftKey && e.code === "KeyM") return toggleMinimap(), took();
    if (!e.shiftKey && e.code === "KeyL" && c.collapseAll) return c.collapseAll(), took();
    return false;
  }
  if (mod) {
    if (e.altKey && e.code === "KeyK") return actions.makeComponent(), took();
    // ⌘' the pixel grid (as in Figma); ⌘⇧H hide or show, ⌘⇧L lock or unlock the selection.
    if (e.code === "Quote" && !e.shiftKey && c.file) return togglePixelGrid(c.file), took();
    if (e.shiftKey && !e.altKey && e.code === "KeyH" && selection.length) {
      const show = selection.every((id) => doc.nodes[id]?.visible === false);
      return void actions.update(selection, { visible: show ? null : false }, show ? "Show layers" : "Hide layers"), took();
    }
    if (e.shiftKey && !e.altKey && e.code === "KeyL" && selection.length) {
      const unlock = selection.every((id) => doc.nodes[id]?.locked);
      return void actions.update(selection, { locked: unlock ? null : true }, unlock ? "Unlock layers" : "Lock layers"), took();
    }
    const lk = k.toLowerCase();
    // ⌘R renames the selected layer (in the layers list), as in other design tools; never the page reload.
    if (lk === "r" && !e.shiftKey && !e.altKey) return (selection.length === 1 && startRename(selection[0])), took();
    if (lk === "k" && e.shiftKey && !e.altKey) return void actions.addImage(), took();
    if (lk === "z") return (e.shiftKey ? void actions.redo() : void actions.undo()), took();
    if (lk === "c") return actions.copy(), took();
    if (lk === "v") return actions.paste(), took();
    if (lk === "d" && !e.shiftKey) return actions.duplicate(), took();
    if (lk === "g") return (e.shiftKey ? actions.ungroup() : actions.group()), took();
    if (lk === "e" && !e.shiftKey && !e.altKey) return actions.flatten(), took();
    if (lk === "a") return actions.select(childrenOf(doc, page)), took();
    if (k === "]") return actions.stack(1), took();
    if (k === "[") return actions.stack(-1), took();
    if (k === "0") return actions.fit(), took();
    if (k === "1") return actions.zoom100(), took();
    if (k === "=" || k === "+") return actions.zoomBy(1), took();
    if (k === "-" || k === "_") return actions.zoomBy(-1), took();
    return false;
  }
  if (e.altKey) return false;
  if (k === "?" && c.shortcuts) return c.shortcuts(), took();
  if (e.shiftKey && (k === "1" || k === "!")) return actions.fit(), took();
  if (e.shiftKey && (e.code === "Digit2" || k === "@")) return actions.zoomSelection(), took();
  if (e.shiftKey && (e.code === "Digit0" || k === ")")) return actions.zoom100(), took();
  if (e.shiftKey && e.code === "Quote" && c.file) return togglePixelGrid(c.file), took();
  // Enter / ⇧Enter / Tab / ⇧Tab walk the layers (a lone text layer's Enter edits it), but never while focus is on a button, link or menu.
  const nav = layerNavKey(doc, page, selection, k, e.shiftKey, !!(e.target as HTMLElement | null)?.closest?.(OWN_ENTER_TAB));
  if (nav) return ("edit" in nav ? c.input.current.edit?.(nav.edit) : actions.select(nav.select)), took();
  if (e.shiftKey && e.code === "KeyR") return toggleRulers(), took();
  if (e.shiftKey && k.toLowerCase() === "a") return actions.addAutoLayout(), took();
  // Pencil is ⇧P (the other tool letters take no Shift).
  if (e.shiftKey && k.toLowerCase() === "p") return actions.setTool("pencil"), took();
  if (k === "Backspace" || k === "Delete") return selection.length ? (actions.del(), took()) : false;
  if (k.startsWith("Arrow") && selection.length) {
    const step = nudgeStep(e.shiftKey);
    actions.nudge(k === "ArrowLeft" ? -step : k === "ArrowRight" ? step : 0, k === "ArrowUp" ? -step : k === "ArrowDown" ? step : 0);
    return took();
  }
  if (k === "Escape") {
    if (selection.length) return actions.select(escapeSelection(doc, selection)), took();
    if (c.tool !== "move") return actions.setTool("move"), took();
    return false; // nothing selected: Escape is the app's
  }
  const tool = e.shiftKey ? undefined : TOOL_KEYS[k.toLowerCase()];
  if (tool) return actions.setTool(tool), took();
  return false;
}

export function handleDesignKeyUp(e: { code: string }, c: Pick<KeyCtx, "input">) {
  if (e.code === "Space") c.input.current.space = false;
}
