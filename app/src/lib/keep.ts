// Keeps what the person wrote and hasn't arrived yet (typed text, attachments, review notes, messages on their way or
// held until a turn ends) in localStorage a moment after it changes, and puts it back after the page was reloaded, the
// app was ended or it was quit. Rules: lib/keepRules.ts. Nothing is ever sent from here: it all comes back to its box.

import { api } from "./backend";
import type { Attachment } from "./attachRules";
import { useAttach } from "./attach";
import { useChats, type Chat } from "./chat";
import { allDrafts, draftOf, onDraftChange, setDraft } from "./drafts";
import { isItsChat, joinText, KEEP_KEY, KEEP_MAX, type Kept, type KeptBox, type KeptSend, notArrived, packKept, parseKept, placeFor, SHEET_KEY } from "./keepRules";
import { useReview } from "./reviewNotes";
import { movingIds, standInId, standInKey } from "./standIn";

/** How long after a change it is written: also while the person keeps typing. */
const SAVE_MS = 250;
/** After a reload a chat's history is back first; then this long for the message's own echo. */
const ECHO_MS = 4000;
/** Chats that kept running outside the app are back well before this, also on a busy Mac. */
const SETTLE_MS = 30_000;
const GIVE_UP_MS = 120_000;

let run: string | null = null;
let on = false;
/** Whether what was read at the start is of this run. */
let same = false;
/** Messages from before the page started whose chat's history isn't back yet: written again with every save. */
let asideSends: KeptSend[] = [];
/** Sessions whose box came back under `ended:…` and moves to their chat once one is open. */
const waiting = new Set<string>();
const sends = new Map<string, KeptSend>();
/** The box a message on its way was written in and that still shows it (the New session sheet), by the message's id. */
const stillShown = new Map<string, string>();
/** Whose a box was when it came back, until its chat says so itself. */
const owners = new Map<string, { session?: string; cwd?: string }>();
let n = 0;

const sessionOf = (c: Chat | undefined) => (c?.sessionId ? `${c.provider}:${c.sessionId}` : undefined);
const whose = (key: string) => {
  const c = useChats.getState().chats[Number(key)];
  const was = owners.get(key);
  return c ? { session: sessionOf(c) ?? was?.session, cwd: c.cwd } : { ...was };
};

/** The number attachments are kept under for a box: the chat's, or the stand-in of an ended session. */
function attachId(key: string): number | null {
  if (/^-?\d+$/.test(key)) return Number(key);
  const m = /^ended:([^:]+):(.+)$/.exec(key);
  return m ? standInId(m[1], m[2]) : null;
}

const attsOf = (key: string): Attachment[] => {
  const id = attachId(key);
  const at = [...(id === null ? [] : [id]), ...movingIds(key)];
  return at.flatMap((n) => useAttach.getState().drafts[n] ?? []).flatMap((d) => (d.state === "ready" && d.att ? [d.att] : []));
};

const changed = new Map<string, { sig: string; at: number }>();
const sigOf = (key: string) => JSON.stringify([draftOf(/^-?\d+$/.test(key) ? Number(key) : key), attsOf(key), useReview.getState().notes[key] ?? []]);

function collect(): Kept {
  const now = Date.now();
  const keys = new Set<string>(allDrafts().map(([k]) => String(k)));
  for (const [id, l] of Object.entries(useAttach.getState().drafts)) if (l.length) keys.add(Number(id) < 0 ? (standInKey(Number(id)) ?? id) : id);
  for (const [k, l] of Object.entries(useReview.getState().notes)) if (l.length) keys.add(k);
  for (const k of stillShown.values()) keys.delete(k);
  const boxes: KeptBox[] = [];
  for (const key of keys) {
    const text = draftOf(/^-?\d+$/.test(key) ? Number(key) : key);
    const atts = attsOf(key);
    const notes = useReview.getState().notes[key] ?? [];
    if (!text.trim() && !atts.length && !notes.length) continue;
    const sig = sigOf(key);
    const had = changed.get(key);
    const at = had?.sig === sig ? had.at : now;
    changed.set(key, { sig, at });
    boxes.push({ key, ...whose(key), text, atts, notes, at });
  }
  // Notes this page holds until the turn ends are nowhere else: like a message on its way.
  const held: KeptSend[] = Object.values(useChats.getState().chats).flatMap((c) =>
    c.notes.filter((x) => x.local).map((x) => ({ id: `held:${c.id}:${x.id}`, key: String(c.id), session: sessionOf(c), cwd: c.cwd, text: x.text, atts: x.attachments ?? [], at: x.ts })),
  );
  const shown = new Set(boxes.map((b) => b.key));
  for (const key of changed.keys()) if (!shown.has(key)) changed.delete(key);
  return { v: 1, run, boxes, sends: [...asideSends, ...sends.values(), ...held] };
}

let timer: ReturnType<typeof setTimeout> | null = null;
let wrote = "";

function save() {
  if (timer) clearTimeout(timer);
  timer = null;
  if (!on) return;
  const k = collect();
  for (const max of [KEEP_MAX, KEEP_MAX / 5]) {
    const s = packKept(k, max);
    if (s === wrote) return;
    try {
      if (k.boxes.length || k.sends.length) localStorage.setItem(KEEP_KEY, s);
      else localStorage.removeItem(KEEP_KEY);
      wrote = s;
      return;
    } catch {
      /* the page's storage is full: a smaller one */
    }
  }
}
const soon = () => {
  timer ??= setTimeout(save, SAVE_MS);
};

/**
 * A message leaves its box: kept until the returned function says it arrived or is back in the box. A composer
 * (`clear`) has its box emptied here and both are written at once, as its handler ends (it clears the attachments), so a
 * message is never kept in both; `from`: a box that goes on showing it meanwhile, not kept until then.
 */
export function onItsWay(chat: number, text: string, atts: Attachment[] = [], o: { clear?: boolean; from?: number | string } = {}): () => void {
  if (!on) return () => {};
  const id = `${Date.now()}:${++n}`;
  sends.set(id, { id, key: String(chat), ...whose(String(chat)), text, atts, at: Date.now() });
  if (o.clear) setDraft(chat, "");
  if (o.from !== undefined) stillShown.set(id, String(o.from));
  queueMicrotask(save);
  return () => {
    sends.delete(id);
    stillShown.delete(id);
    soon();
  };
}

/** The ended chat of this box is being opened again with what is in it: its box is not to be moved meanwhile. */
export const keepInPlace = (key: number | string) => void waiting.delete(String(key).replace(/^ended:/, ""));

function addAtts(key: string, atts: Attachment[]) {
  const id = attachId(key);
  if (id === null) return;
  const same = (a: Attachment) => `${a.key ?? ""}|${a.path ?? ""}|${a.name}`;
  const have = new Set(attsOf(key).map(same));
  for (const a of atts) if (!have.has(same(a))) useAttach.getState().put(id, { id: `k${++n}`, name: a.name, size: a.size, mime: a.mime, state: "ready", att: a, path: a.path });
}

/** What was written comes back to a box: before what is typed there, attachments too. */
export function putBack(key: string, x: { text: string; atts: Attachment[]; notes?: KeptBox["notes"] }) {
  const k = /^-?\d+$/.test(key) ? Number(key) : key;
  setDraft(k, joinText(x.text, draftOf(k)));
  addAtts(key, x.atts);
  if (x.notes?.length)
    useReview.setState((s) => {
      const cur = s.notes[key] ?? [];
      return { notes: { ...s.notes, [key]: [...cur, ...x.notes!.filter((r) => !cur.some((c) => c.id === r.id))] } };
    });
}

/** A chat is there: what waited for it moves in. */
function claim(c: Chat) {
  if (c.id < 0) return;
  const session = sessionOf(c) ?? null;
  const me = { id: c.id, session };
  if (session && c.running && waiting.delete(session)) {
    const from = `ended:${session}`;
    const box = { text: draftOf(from), atts: attsOf(from), notes: useReview.getState().notes[from] ?? [] };
    const at = changed.get(from)?.at;
    const fresh = sigOf(String(c.id)) === sigOf("none");
    putBack(String(c.id), box);
    // Moved, not written now: its age goes along.
    if (at && fresh) changed.set(String(c.id), { sig: sigOf(String(c.id)), at });
    setDraft(from, "");
    const id = attachId(from);
    if (id !== null) useAttach.getState().clear(id);
    useReview.setState((s) => ({ notes: { ...s.notes, [from]: [] } }));
  }
  // Messages that were on their way: once the chat's history is back, those it doesn't show return to the box.
  if (c.replayed && asideSends.some((s) => isItsChat(s, me, same)) && !checking.has(c.id)) {
    checking.add(c.id);
    setTimeout(() => {
      checking.delete(c.id);
      const cur = useChats.getState().chats[c.id];
      if (!cur) return;
      const mine = asideSends.filter((s) => isItsChat(s, me, same));
      asideSends = asideSends.filter((s) => !mine.includes(s));
      // The last first: each goes before what is in the box.
      for (const s of notArrived(mine, cur.items as Parameters<typeof notArrived>[1], cur.notes.filter((x) => !x.local).map((x) => ({ kind: "note", text: x.text, ts: x.ts, attachments: x.attachments }))).reverse()) putBack(String(c.id), s);
      soon();
    }, ECHO_MS);
  }
  soon();
}
const checking = new Set<number>();

/**
 * Nothing stays out of sight: a message whose chat isn't there by now waits under its session, and (`last`) one whose
 * chat's history never came goes to that chat's box unchecked.
 */
function settle(last: boolean) {
  const live = Object.values(useChats.getState().chats);
  for (const x of [...asideSends].reverse()) {
    const c = live.find((c) => c.id >= 0 && isItsChat(x, { id: c.id, session: sessionOf(c) ?? null }, same));
    if (c && (!last || checking.has(c.id))) continue;
    asideSends = asideSends.filter((s) => s !== x);
    putBack(c ? String(c.id) : x.session ? `ended:${x.session}` : SHEET_KEY, x);
    if (!c && x.session) waiting.add(x.session);
  }
  soon();
}

/**
 * Before the first render (main.tsx): what was kept goes back to its boxes, and from then on changes are kept. Doesn't
 * hold the page up for long: late is fine too, open boxes follow.
 */
export async function startKeeping(): Promise<void> {
  if (on) return;
  const go = (r: string | null) => {
    run = r;
    const k = parseKept(localStorage.getItem(KEEP_KEY), Date.now());
    same = !!run && k.run === run;
    const since = new Map<string, number>();
    for (const b of k.boxes) {
      const to = placeFor(b, same);
      putBack(to, b);
      since.set(to, Math.max(b.at, since.get(to) ?? 0));
      if (to.startsWith("ended:")) waiting.add(to.slice("ended:".length));
    }
    asideSends = [];
    for (const s of k.sends) {
      // Numbers of an earlier run mean nothing now: without a session it waits in the New session sheet.
      if (same || s.session) asideSends.push(s);
      else putBack(SHEET_KEY, s);
    }
    if (same) for (const x of [...k.boxes, ...k.sends]) if (x.session) owners.set(x.key, { session: x.session, cwd: x.cwd });
    // Their age counts on from when they were written.
    for (const b of collect().boxes) {
      const had = changed.get(b.key);
      const at = since.get(b.key);
      if (had && at) had.at = at;
    }
    on = true;
    onDraftChange(soon);
    useAttach.subscribe((s, p) => void (s.drafts !== p.drafts && soon()));
    useReview.subscribe((s, p) => void (s.notes !== p.notes && soon()));
    useChats.subscribe((s, p) => {
      if (s.chats === p.chats) return;
      const open = waiting.size || asideSends.length;
      for (const c of Object.values(s.chats)) {
        const was = p.chats[c.id];
        if (was === c) continue;
        if (c.notes !== was?.notes && (c.notes.some((x) => x.local) || was?.notes.some((x) => x.local))) soon();
        if (open && (!was || was.sessionId !== c.sessionId || was.replayed !== c.replayed || was.running !== c.running)) claim(c);
      }
    });
    for (const c of Object.values(useChats.getState().chats)) claim(c);
    if (asideSends.length) {
      setTimeout(() => settle(false), SETTLE_MS);
      setTimeout(() => settle(true), GIVE_UP_MS);
    }
    window.addEventListener("pagehide", save);
    document.addEventListener("visibilitychange", () => document.visibilityState === "hidden" && save());
  };
  const status = api()
    .lifeStatus()
    .then(
      (s) => s?.run ?? null,
      () => null,
    )
    .then(go);
  await Promise.race([status, new Promise<void>((r) => setTimeout(r, 1500))]);
}
