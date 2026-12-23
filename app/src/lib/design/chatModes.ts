// APP_SPEC "Design mode": Code or Design belongs to the chat, not to the window. Going to another chat shows that
// chat's own mode. Pure rules here (a node test reads them); store.ts keeps the state and `appMode`, the mode of what
// is on screen now.

export type AppMode = "code" | "design";

/** Whose mode it is: the chat (and its session's key, once it has one); with no chat (Home, a terminal, an ended session), the place: the
 *  pane and what it holds, null at Home. */
export interface ModeOwner {
  chat: number | null;
  key: string | null;
  place: string | null;
}

export interface ChatModes {
  /** What was picked in this run, by chat id (a chat keeps it when its session's key changes: /clear, a rewind). */
  chats: Record<number, AppMode>;
  /** The sessions left in Design mode, the latest last: what outlives the app. Any other is in Code mode. */
  keys: string[];
  /** Picked with no chat on screen, where Design mode can only offer to start one; gone once the person goes elsewhere. */
  bare: { place: string | null; mode: AppMode } | null;
}

export const NO_MODES: ChatModes = { chats: {}, keys: [], bare: null };
/** Sessions remembered in Design mode. */
const MAX_KEYS = 300;

export function modeOf(m: ChatModes, o: ModeOwner): AppMode {
  // An ended session too: its history is in Code mode; Design mode would show its empty page instead.
  if (o.chat === null) return m.bare && m.bare.place === o.place ? m.bare.mode : "code";
  return m.chats[o.chat] ?? keyMode(m, o.key);
}

/** What a session was left in. */
export function keyMode(m: ChatModes, key: string | null): AppMode {
  return key !== null && m.keys.includes(key) ? "design" : "code";
}

function withKey(keys: string[], key: string, mode: AppMode): string[] {
  if (mode === "code") return keys.includes(key) ? keys.filter((k) => k !== key) : keys;
  return keys[keys.length - 1] === key ? keys : [...keys.filter((k) => k !== key), key].slice(-MAX_KEYS);
}

export function withMode(m: ChatModes, o: ModeOwner, mode: AppMode): ChatModes {
  if (o.chat === null) return { ...m, bare: { place: o.place, mode } };
  return {
    chats: { ...m.chats, [o.chat]: mode },
    keys: o.key !== null ? withKey(m.keys, o.key, mode) : m.keys,
    bare: m.bare,
  };
}

/** A chat got its session, or another one: what was picked for the chat goes with it. */
export function adoptOwners(m: ChatModes, owners: Record<number, string>, before: Record<number, string>): ChatModes {
  let keys = m.keys;
  for (const [c, key] of Object.entries(owners)) {
    const was = before[Number(c)];
    if (was === key) continue;
    const mode = m.chats[Number(c)] ?? (was ? keyMode(m, was) : null);
    if (mode) keys = withKey(keys, key, mode);
  }
  return keys === m.keys ? m : { ...m, keys };
}

/** The person is at `o` now: a mode picked with no chat on screen doesn't wait for them there. */
export const leaveBare = (m: ChatModes, o: ModeOwner): ChatModes => (m.bare && !(o.chat === null && m.bare.place === o.place) ? { ...m, bare: null } : m);

export function readKeys(raw: string | null): string[] {
  try {
    const v: unknown = JSON.parse(raw ?? "[]");
    return Array.isArray(v) ? v.filter((k): k is string => typeof k === "string").slice(-MAX_KEYS) : [];
  } catch {
    return [];
  }
}
