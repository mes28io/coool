// Right-click menus for Design mode (native menus through lib/contextMenu.ts): the same list on the canvas and on a
// layer row, built from the selection, with each item's key shown so the shortcuts are learnt by using the menu.

import type { MenuEntry } from "../../lib/contextMenu";
import type { Doc } from "../../lib/design/types";
import type { Actions } from "./actions";

/** The window event that starts renaming a layer in the layers list (detail: its id). */
export const RENAME_EVENT = "coool-design-rename";
export const startRename = (id: string) => window.dispatchEvent(new CustomEvent(RENAME_EVENT, { detail: id }));

/** The window event that opens the keyboard shortcut sheet. */
export const SHORTCUTS_EVENT = "coool-design-shortcuts";
export const openShortcuts = () => window.dispatchEvent(new Event(SHORTCUTS_EVENT));

export interface MenuExtras {
  /** Start renaming the (single) selected layer: the layers list's inline field. */
  rename?: () => void;
  /** Show the keyboard shortcut sheet. */
  shortcuts?: () => void;
}

/** The menu for `selection` (already the selection when this is called). Nothing selected: paste and the view. */
export function designMenu(actions: Actions, doc: Doc, selection: string[], x: MenuExtras = {}): MenuEntry[] {
  const nodes = selection.map((id) => doc.nodes[id]).filter(Boolean);
  if (!nodes.length) {
    return [
      { label: "Paste", accelerator: "CmdOrCtrl+V", action: () => actions.paste() },
      "-",
      { label: "Zoom to fit", accelerator: "Shift+1", action: () => actions.fit() },
      { label: "Zoom to 100%", accelerator: "Shift+0", action: () => actions.zoom100() },
      x.shortcuts && "-",
      x.shortcuts && { label: "Keyboard shortcuts", accelerator: "Shift+/", action: x.shortcuts },
    ];
  }
  const allHidden = nodes.every((n) => n.visible === false);
  const allLocked = nodes.every((n) => n.locked);
  const groups = nodes.some((n) => n.type === "group");
  const containers = nodes.every((n) => n.type === "frame" || n.type === "group");
  const shapes = nodes.filter((n) => ["rect", "ellipse", "vector", "line", "boolean", "polygon", "star"].includes(n.type)).length;
  return [
    { label: "Copy", accelerator: "CmdOrCtrl+C", action: () => void actions.copy() },
    { label: "Paste", accelerator: "CmdOrCtrl+V", action: () => actions.paste() },
    { label: "Duplicate", accelerator: "CmdOrCtrl+D", action: () => actions.duplicate() },
    { label: "Delete", accelerator: "Backspace", action: () => actions.del() },
    "-",
    x.rename && nodes.length === 1 && { label: "Rename", accelerator: "CmdOrCtrl+R", action: x.rename },
    { label: "Group", accelerator: "CmdOrCtrl+G", action: () => actions.group() },
    groups && { label: "Ungroup", accelerator: "Shift+CmdOrCtrl+G", action: () => actions.ungroup() },
    containers && { label: "Create component", accelerator: "Alt+CmdOrCtrl+K", action: () => actions.makeComponent() },
    nodes.length === 1 && nodes[0].type === "frame" && !nodes[0].layout && { label: "Add auto-layout", accelerator: "Shift+A", action: () => actions.addAutoLayout() },
    shapes >= 2 && {
      label: "Combine",
      items: [
        { label: "Union", accelerator: "Alt+Shift+U", action: () => actions.combine("union") },
        { label: "Subtract", accelerator: "Alt+Shift+S", action: () => actions.combine("subtract") },
        { label: "Intersect", accelerator: "Alt+Shift+I", action: () => actions.combine("intersect") },
        { label: "Exclude", accelerator: "Alt+Shift+X", action: () => actions.combine("exclude") },
      ],
    },
    "-",
    { label: "Bring forward", accelerator: "CmdOrCtrl+]", action: () => actions.stack(1) },
    { label: "Send backward", accelerator: "CmdOrCtrl+[", action: () => actions.stack(-1) },
    "-",
    { label: allHidden ? "Show" : "Hide", accelerator: "Shift+CmdOrCtrl+H", action: () => void actions.update(selection, { visible: allHidden ? null : false }, allHidden ? "Show layers" : "Hide layers") },
    { label: allLocked ? "Unlock" : "Lock", accelerator: "Shift+CmdOrCtrl+L", action: () => void actions.update(selection, { locked: allLocked ? null : true }, allLocked ? "Unlock layers" : "Lock layers") },
    "-",
    { label: "Zoom to selection", accelerator: "Shift+2", action: () => actions.zoomSelection() },
  ];
}
