// Keeps what the person wrote and hasn't arrived yet (typed text, attachments, review notes, messages on their way or
// held until a turn ends) in localStorage a moment after it changes, and puts it back after the page was reloaded, the
// app was ended or it was quit. Rules: lib/keepRules.ts. Nothing is ever sent from here: it all comes back to its box.

import { api } from "./backend";
import type { Attachment } from "./attachRules";
import { useAttach } from "./attach";
import { useChats, type Chat } from "./chat";
import { allDrafts, draftOf, onDraftChange, setDraft } from "./drafts";
import { arrived, isItsChat, joinText, KEEP_KEY, KEEP_MAX, type Kept, type KeptBox, type KeptSend, packKept, parseKept, placeFor, SHEET_KEY } from "./keepRules";
import { useReview } from "./reviewNotes";
import { standInId, standInKey } from "./standIn";

/** How long after a change it is written: also while the person keeps typing. */
const SAVE_MS = 250;
/** After a reload a chat's history is back first; then this long for the message's own echo. */
const ECHO_MS = 4000;
/** Chats that kept running outside the app are back well before this, also on a busy Mac. */
const SETTLE_MS = 30_000;

let run: string | null = null;
let on = false;
/** Kept items whose chat isn't known (yet): written again with every save. */
let asideBoxes: KeptBox[] = [];
let asideSends: KeptSend[] = [];
/** Sessions whose box came back under `ended:…` and moves to their chat once one is open. */
const waiting = new Set<string>();
const sends = new Map<string, KeptSend>();
let n = 0;

const sessionOf = (c: Chat | undefined) => (c?.sessionId ? `${c.provider}:${c.sessionId}` : undefined);
const whose = (key: string) => {
  const c = useChats.getState().chats[Number(key)];
  return c ? { session: sessionOf(c), cwd: c.cwd } : {};
};

/** The number attachments are kept under for a box: the chat's, or the stand-in of an ended session. */
function attachId(key: string): number | null {
  if (/^-?\d+$/.test(key)) return Number(key);
  const m = /^ended:([^:]+):(.+)$/.exec(key);
  return m ? standInId(m[1], m[2]) : null;
}

const attsOf = (key: string): Attachment[] => {
  const id = attachId(key);
  return id === null ? [] : (useAttach.getState().drafts[id] ?? []).flatMap((d) => (d.state === "ready" && d.att ? [d.att] : []));
};

const changed = new Map<string, { sig: string; at: number }>();

function collect(): Kept {
  const now = Date.now();
  const keys = new Set<string>(allDrafts().map(([k]) => String(k)));
  for (const [id, l] of Object.entries(useAttach.getState().drafts)) if (l.length) keys.add(Number(id) < 0 ? (standInKey(Number(id)) ?? id) : id);
  for (const [k, l] of Object.entries(useReview.getState().notes)) if (l.length) keys.add(k);
  const boxes: KeptBox[] = [];
  for (const key of keys) {
    const text = draftOf(/^-?\d+$/.test(key) ? Number(key) : key);
    const atts = attsOf(key);
    const notes = useReview.getState().notes[key] ?? [];
    if (!text.trim() && !atts.length && !notes.length) continue;
    const sig = JSON.stringify([text, atts, notes]);
    const had = changed.get(key);
    const at = had?.sig === sig ? had.at : now;
    changed.set(key, { sig, at });
    boxes.push({ key, ...whose(key), text, atts, notes, at });
  }
  // Notes this page holds until the turn ends are nowhere else: like a message on its way.
  const held: KeptSend[] = Object.values(useChats.getState().chats).flatMap((c) =>
    c.notes.filter((x) => x.local).map((x) => ({ id: `held:${c.id}:${x.id}`, key: String(c.id), session: sessionOf(c), cwd: c.cwd, text: x.text, atts: x.attachments ?? [], at: x.ts })),
  );
  return { v: 1, run, boxes: [...asideBoxes, ...boxes], sends: [...asideSends, ...sends.values(), ...held] };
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

/** A message leaves its box: kept until the returned function says it arrived or is back in the box. Call before clearing the box. */
export function onItsWay(chat: number, text: string, atts: Attachment[] = []): () => void {
  if (!on) return () => {};
  const id = `${Date.now()}:${++n}`;
  sends.set(id, { id, key: String(chat), ...whose(String(chat)), text, atts, at: Date.now() });
  save();
  return () => {
    sends.delete(id);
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
  const me = { id: c.id, session, cwd: c.cwd };
  if (session && c.running && waiting.delete(session)) {
    const from = `ended:${session}`;
    const box = { text: draftOf(from), atts: attsOf(from), notes: useReview.getState().notes[from] ?? [] };
    putBack(String(c.id), box);
    setDraft(from, "");
    const id = attachId(from);
    if (id !== null) useAttach.getState().clear(id);
    useReview.setState((s) => ({ notes: { ...s.notes, [from]: [] } }));
  }
  if (asideBoxes.some((b) => isItsChat(b, me))) {
    const mine = asideBoxes.filter((b) => isItsChat(b, me));
    asideBoxes = asideBoxes.filter((b) => !mine.includes(b));
    for (const b of mine) putBack(String(c.id), b);
  }
  // Messages that were on their way: once the chat's history is back, those it doesn't show return to the box.
  if (c.replayed && asideSends.some((s) => isItsChat(s, me)) && !checking.has(c.id)) {
    checking.add(c.id);
    setTimeout(() => {
      checking.delete(c.id);
      const cur = useChats.getState().chats[c.id];
      if (!cur) return;
      const mine = asideSends.filter((s) => isItsChat(s, me));
      asideSends = asideSends.filter((s) => !mine.includes(s));
      for (const s of mine) if (!arrived(s, cur.items as Parameters<typeof arrived>[1], cur.notes.map((x) => ({ kind: "note", text: x.text, ts: x.ts, attachments: x.attachments })))) putBack(String(c.id), s);
      soon();
    }, ECHO_MS);
  }
  soon();
}
const checking = new Set<number>();

/** Nothing stays out of sight: what found no chat by now waits where the person will see it. */
function settle() {
  const live = Object.values(useChats.getState().chats);
  const stray = (x: KeptBox | KeptSend) => !live.some((c) => isItsChat(x, { id: c.id, session: sessionOf(c) ?? null, cwd: c.cwd }));
  const boxes = asideBoxes.filter(stray);
  const late = asideSends.filter(stray);
  asideBoxes = asideBoxes.filter((b) => !boxes.includes(b));
  asideSends = asideSends.filter((s) => !late.includes(s));
  for (const x of [...boxes, ...late]) {
    // Its ended session's box, else the New session sheet's.
    putBack(x.session ? `ended:${x.session}` : SHEET_KEY, x);
    if (x.session) waiting.add(x.session);
  }
  if (boxes.length || late.length) soon();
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
    const same = !!run && k.run === run;
    for (const b of k.boxes) {
      const to = placeFor(b, same);
      if (to === null) asideBoxes.push(b);
      else {
        putBack(to, b);
        if (to !== b.key && b.session) waiting.add(b.session);
      }
    }
    asideSends = k.sends;
    on = true;
    onDraftChange(soon);
    useAttach.subscribe((s, p) => void (s.drafts !== p.drafts && soon()));
    useReview.subscribe((s, p) => void (s.notes !== p.notes && soon()));
    useChats.subscribe((s, p) => {
      if (s.chats === p.chats) return;
      const open = waiting.size || asideBoxes.length || asideSends.length;
      for (const c of Object.values(s.chats)) {
        const was = p.chats[c.id];
        if (was === c) continue;
        if (c.notes !== was?.notes && (c.notes.some((x) => x.local) || was?.notes.some((x) => x.local))) soon();
        if (open && (!was || was.sessionId !== c.sessionId || was.replayed !== c.replayed || was.running !== c.running)) claim(c);
      }
    });
    for (const c of Object.values(useChats.getState().chats)) claim(c);
    setTimeout(settle, SETTLE_MS);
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
