// Agent presence, pure: where an agent's cursor sits, when it fades, how long a speech bubble lasts, which nodes an
// agent step just created. The store at the bottom only holds the cursors; the events are wired in
// components/design/AgentCursors.tsx (wirePresence), so this file stays importable from node tests.

import { create } from "zustand";
import { agentColour, agentKey } from "./agents.ts";
import { absOf, pageOf } from "./doc.ts";
import { union, type Box } from "./geometry.ts";
import { isRotated, worldBox } from "./rotate.ts";
import type { Doc } from "./types.ts";

export const GLIDE_MS = 240;
export const SAY_MS = 4000;
/** A cursor stays fully visible this long after its last move, then fades over FADE_MS. */
export const IDLE_MS = 8000;
export const FADE_MS = 600;
/** The highlight on nodes an agent just created: rises in over RISE_MS, gone by ARRIVE_MS. */
export const RISE_MS = 180;
export const ARRIVE_MS = 900;

/** The colour index of a CLI (0..2: claude, codex, opencode: `--design-agent-*`). */
const TINTS: Record<string, number> = { claude: 0, codex: 1, opencode: 2 };
export const tintFor = (provider: string | null | undefined, name: string): number => TINTS[(provider ?? name).toLowerCase()] ?? 2;

/** An agent's colour: its CLI's own, or another one when a second agent of that CLI draws too. */
export const colourOf = (who: Who): number => (who.chat == null ? tintFor(who.provider, who.name) : agentColour(agentKey(who.chat, who.sub), tintFor(who.provider, who.name)));

/** Whether a message's `by` is an agent (the person signs as "You"); returns its tint, or null. */
export function agentTint(by: string): number | null {
  const k = by.trim().toLowerCase();
  if (!k || k === "you" || k === "me") return null;
  for (const name of Object.keys(TINTS)) if (k.startsWith(name)) return TINTS[name];
  if (k.startsWith("antigravity") || k === "agy" || k.startsWith("gemini")) return 2;
  return null;
}

export interface Cursor {
  key: string;
  name: string;
  provider: string | null;
  /** The chat whose agent this is; a canvas shows only its own chat's agents (null: unknown, shown everywhere). */
  chat: number | null;
  tint: number;
  /** Page coordinates. */
  x: number;
  y: number;
  ids: string[];
  /** The page it is on when no layer says so (a sketch); null: unknown, shown on any. */
  page: string | null;
  say: string | null;
  sayAt: number;
  /** Last activity. */
  at: number;
}

/** One cursor per agent: a chat's own, one per sub-agent in it (agents.ts `agentKey`); no chat known: by name. */
export const cursorKey = (name: string, provider?: string | null, chat?: number | null, sub?: string | null) => (chat == null ? `${(provider ?? "").toLowerCase()}|${name.toLowerCase()}` : agentKey(chat, sub));

/** Whether a canvas shared by `family` (chats, agents.ts `canvasFamily`) shows something of `owner` (no owner known: shown). */
export const forChat = (owner: number | null | undefined, family: number[]): boolean => owner == null || family.includes(owner);

/** The page a cursor is on, or null when nothing says. */
export const cursorPage = (doc: Doc | null, c: Cursor): string | null => (doc && c.ids.length && doc.nodes[c.ids[0]] ? pageOf(doc, c.ids[0]) : c.page);

/** 1 while active, fading to 0 after IDLE_MS. */
export function idleAlpha(at: number, now: number): number {
  const idle = now - at;
  if (idle <= IDLE_MS) return 1;
  return Math.max(0, 1 - (idle - IDLE_MS) / FADE_MS);
}
export const cursorGone = (c: Cursor, now: number) => now - c.at > IDLE_MS + FADE_MS;
export const sayVisible = (c: Cursor, now: number) => !!c.say && now - c.sayAt < SAY_MS;

/** The centre of the union of boxes, or null when there are none. */
export function boxCentre(boxes: Box[]): { x: number; y: number } | null {
  const u = union(boxes);
  return u ? { x: u.x + u.w / 2, y: u.y + u.h / 2 } : null;
}

/** Page boxes of nodes (missing ones skipped). */
export function nodeBoxes(doc: Doc, ids: string[]): Box[] {
  const out: Box[] = [];
  for (const id of ids) {
    const n = doc.nodes[id];
    if (!n) continue;
    out.push(isRotated(doc, id) ? worldBox(doc, id) : { ...absOf(doc, id), w: n.w, h: n.h });
  }
  return out;
}

/** The ids with no ancestor in the list (an outline per group, not per child). */
export function outermostIds(doc: Doc, ids: string[]): string[] {
  const set = new Set(ids);
  return ids.filter((id) => {
    let at = doc.nodes[id]?.parent;
    for (let k = 0; at && k < 64; k++) {
      if (set.has(at)) return false;
      at = doc.nodes[at]?.parent;
    }
    return !!doc.nodes[id];
  });
}

export interface Who {
  name: string;
  provider: string | null;
  chat?: number | null;
  /** The Agent call of a sub-agent inside the chat. */
  sub?: string | null;
}

/** An agent's cursor after a `design-presence` event or a step. `say` replaces the bubble only when given. */
export function moveCursor(
  prev: Cursor | undefined,
  who: Who,
  at: { x: number; y: number; ids?: string[]; say?: string | null; page?: string | null },
  now: number,
): Cursor {
  const say = at.say === undefined ? (prev?.say ?? null) : at.say && at.say.trim() ? at.say.trim() : null;
  const said = at.say !== undefined && !!say;
  return {
    key: cursorKey(who.name, who.provider, who.chat, who.sub),
    name: who.name,
    provider: who.provider,
    chat: who.chat ?? null,
    tint: colourOf(who),
    x: at.x,
    y: at.y,
    ids: at.ids ?? prev?.ids ?? [],
    page: at.page !== undefined ? at.page : at.ids ? null : (prev?.page ?? null),
    say,
    sayAt: said ? now : (prev?.sayAt ?? 0),
    at: now,
  };
}

/** Nodes that exist in `after` and not in `before`: what a step created. */
export function createdIds(before: Doc | null | undefined, after: Doc, ids: string[]): string[] {
  if (!before) return [];
  return ids.filter((id) => !!after.nodes[id] && !before.nodes[id]);
}

/** The arrival highlight at `age` ms: opacity, and the 4 px rise of the outline. */
export function arrival(age: number): { opacity: number; rise: number } {
  if (age < 0 || age >= ARRIVE_MS) return { opacity: 0, rise: 0 };
  const t = Math.min(1, age / RISE_MS);
  const eased = 1 - (1 - t) ** 3;
  const opacity = age < RISE_MS ? eased : Math.max(0, 1 - (age - RISE_MS) / (ARRIVE_MS - RISE_MS));
  return { opacity, rise: 4 * (1 - eased) };
}

/** Which side of its marker a card opens on: flips when it would run past the layer's right edge. */
export const cardSide = (sx: number, layerW: number, cardW = 300): "right" | "left" => (layerW > 0 && sx + 30 + cardW > layerW && sx - cardW - 12 > 0 ? "left" : "right");

// ---------- the store ----------

export interface Arrival {
  chat?: number | null;
  ids: string[];
  tint: number;
  at: number;
}

interface State {
  /** By document path, then cursor key. */
  cursors: Record<string, Record<string, Cursor>>;
  arrivals: Record<string, Arrival[]>;
}

export const useAgents = create<State>(() => ({ cursors: {}, arrivals: {} }));

export function putCursor(path: string, who: Who, at: { x: number; y: number; ids?: string[]; say?: string | null; page?: string | null }, now = Date.now()) {
  useAgents.setState((s) => {
    const mine = s.cursors[path] ?? {};
    const key = cursorKey(who.name, who.provider, who.chat, who.sub);
    return { cursors: { ...s.cursors, [path]: { ...mine, [key]: moveCursor(mine[key], who, at, now) } } };
  });
}

export function putArrival(path: string, a: Arrival) {
  useAgents.setState((s) => ({ arrivals: { ...s.arrivals, [path]: [...(s.arrivals[path] ?? []).filter((x) => a.at - x.at < ARRIVE_MS), a] } }));
}

/** The agents of `keys` stopped working: their cursors rest from now (idleAlpha), however long ago they last moved. */
export function restCursors(path: string, keys: string[], now = Date.now()) {
  useAgents.setState((s) => {
    const mine = { ...s.cursors[path] };
    const there = keys.filter((k) => mine[k]);
    for (const k of there) mine[k] = { ...mine[k], at: now };
    return there.length ? { cursors: { ...s.cursors, [path]: mine } } : s;
  });
}

/** Drops cursors that have faded out (never those of `working` agents) and arrivals that are over; returns whether anything is still alive. */
export function pruneAgents(now = Date.now(), working?: Set<string>): boolean {
  const s = useAgents.getState();
  let changed = false;
  let alive = false;
  const cursors: State["cursors"] = {};
  for (const [path, m] of Object.entries(s.cursors)) {
    const keep = Object.fromEntries(Object.entries(m).filter(([k, c]) => working?.has(k) || !cursorGone(c, now)));
    if (Object.keys(keep).length !== Object.keys(m).length) changed = true;
    if (Object.keys(keep).length) {
      cursors[path] = keep;
      alive = true;
    }
  }
  const arrivals: State["arrivals"] = {};
  for (const [path, list] of Object.entries(s.arrivals)) {
    const keep = list.filter((a) => now - a.at < ARRIVE_MS);
    if (keep.length !== list.length) changed = true;
    if (keep.length) {
      arrivals[path] = keep;
      alive = true;
    }
  }
  if (changed) useAgents.setState({ cursors, arrivals });
  return alive;
}
