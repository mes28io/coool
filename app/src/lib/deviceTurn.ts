// APP_SPEC "Agent presence": a chat whose turn has used the iPhone or the Mac keeps that panel's light on until the
// turn ends: also between two actions, and when it works through Apple's own `simctl` in a shell, which sends coool
// no activity. Pure (a node test reads it).

import type { ChatItem } from "./chat.ts";

const IPHONE = /(^|__)coool-device__(observe|tap|type|swipe|press|batch|wait_for|app|device|pilot_run)$/;
const MAC = /(^|__)coool-device__mac_(?!install$|share$)/;
/** Shell commands that act on a simulator (not ones that only list or read). */
const SIMCTL = /\bsimctl\s+(install|launch|terminate|uninstall|openurl|io|ui|push|spawn|privacy|status_bar|boot)\b/;

function command(input: unknown): string {
  const c = (input as { command?: unknown } | null)?.command;
  return typeof c === "string" ? c : Array.isArray(c) ? c.join(" ") : "";
}

/**
 * The other chat at work on a device this chat's panel shows, or null: in its turn now, and it either acted on this very
 * device in that turn (`touched`: when each chat last did) or works on simulators with this one in its own panel.
 */
export function deviceUser(o: {
  chat: number | null;
  device: "iphone" | "mac";
  udid: string;
  chats: Record<number, { items: ChatItem[]; turnStart: number | null } | undefined>;
  touched: Record<number, number>;
  shows: (chat: number) => string | null;
}): number | null {
  for (const [k, c] of Object.entries(o.chats)) {
    const id = Number(k);
    if (!c || id === o.chat || c.turnStart === null) continue;
    if ((o.touched[id] ?? 0) >= c.turnStart) return id;
    if (turnUses(c, o.device, o.udid) && (o.device === "mac" || o.shows(id) === o.udid)) return id;
  }
  return null;
}

/** `udid`: the simulator on screen; a command that names another one doesn't light it. */
export function turnUses(c: { items: ChatItem[]; turnStart: number | null } | undefined, device: "iphone" | "mac", udid = ""): boolean {
  if (!c || c.turnStart === null) return false;
  for (let i = c.items.length - 1; i >= 0; i--) {
    const it = c.items[i];
    if (it.ts < c.turnStart) break;
    if (it.kind !== "tool") continue;
    if ((device === "mac" ? MAC : IPHONE).test(it.name)) return true;
    if (device === "iphone") {
      const cmd = command(it.input);
      if (SIMCTL.test(cmd)) {
        const named = cmd.match(/\b[0-9A-F]{8}(?:-[0-9A-F]{4}){3}-[0-9A-F]{12}\b/gi);
        if (!named || named.some((u) => u.toLowerCase() === udid.toLowerCase())) return true;
      }
    }
  }
  return false;
}
