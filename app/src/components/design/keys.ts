// Design mode's keyboard (moved out of the old panel frame so tools can add letters in one place). `handleDesignKey`
// is pure over its context: it calls the actions and says whether it took the key. DesignMode wires it to the root's
// keydown, which only runs while focus is inside the canvas area and not in a field.

import { childrenOf } from "../../lib/design/doc";
import { escapeSelection } from "../../lib/design/panelRules";
import type { Doc } from "../../lib/design/types";
import type { Tool } from "../../lib/design/store";
import type { Actions } from "./actions";
import type { CanvasInput } from "./Canvas";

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
}

/** Plain letters that pick a tool (APP_SPEC "Tools"). Pen, Scale, Slice, Comment and Hand only set the tool id until their helpers land. */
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
  if (mod) {
    if (e.altKey && e.code === "KeyK") return actions.makeComponent(), took();
    const lk = k.toLowerCase();
    if (lk === "k" && e.shiftKey && !e.altKey) return void actions.addImage(), took();
    if (lk === "z") return (e.shiftKey ? void actions.redo() : void actions.undo()), took();
    if (lk === "c") return actions.copy(), took();
    if (lk === "v") return actions.paste(), took();
    if (lk === "d" && !e.shiftKey) return actions.duplicate(), took();
    if (lk === "g") return (e.shiftKey ? actions.ungroup() : actions.group()), took();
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
  if (e.shiftKey && (k === "1" || k === "!")) return actions.fit(), took();
  if (e.shiftKey && k.toLowerCase() === "a") return actions.addAutoLayout(), took();
  // Pencil is ⇧P (the other tool letters take no Shift).
  if (e.shiftKey && k.toLowerCase() === "p") return actions.setTool("pencil"), took();
  if (k === "Backspace" || k === "Delete") return selection.length ? (actions.del(), took()) : false;
  if (k.startsWith("Arrow") && selection.length) {
    const step = e.shiftKey ? 10 : 1;
    actions.nudge(k === "ArrowLeft" ? -step : k === "ArrowRight" ? step : 0, k === "ArrowUp" ? -step : k === "ArrowDown" ? step : 0);
    return took();
  }
  if (k === "Enter" && selection.length === 1 && doc.nodes[selection[0]]?.type === "text") return c.input.current.edit?.(selection[0]), took();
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
