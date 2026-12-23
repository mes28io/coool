// A step while its agent is still writing it (APP_SPEC "Agents at work on the canvas"): the pieces of a `design_apply`
// call as they stream in (`tool_input` chat events) are read (draft.ts), laid out by Rust without touching the file
// (`design_preview`) and kept here, so the canvas can sketch the layers before the step lands. A sketch goes when its
// step lands, when the call ends, or when the turn does.

import { create } from "zustand";
import { api } from "../backend";
import { useChats } from "../chat";
import { PROVIDER_SHORT } from "../providers";
import type { ChatEvent } from "../types";
import { useStore } from "../../store";
import { agentKey, designTool } from "./agents";
import { draftOps, draftRel } from "./draft";
import { useDesign } from "./store";
import type { DraftBox } from "./types";

export interface Draft {
  /** The tool call. */
  id: string;
  chat: number;
  sub: string | null;
  key: string;
  name: string;
  provider: string;
  cwd: string;
  /** The file it is for; null until the call names one: the one on screen. */
  file: string | null;
  label: string | null;
  page: string;
  boxes: DraftBox[];
  /** Its step is in the document: the sketch fades out over it. */
  landed: boolean;
}

export const useSketches = create<{ drafts: Record<string, Draft> }>(() => ({ drafts: {} }));

const EVERY_MS = 200;
/** How long a landed sketch takes to fade. */
export const LAND_MS = 420;
/** A call that went well may reach the canvas a little later (a new file being opened, a change held back while the
 *  person edits): its sketch waits this long for it. */
const HOLD_MS = 1500;

interface Stream {
  chat: number;
  /** The sub-agent (its Agent call) that writes it, or null. */
  sub: string | null;
  text: string;
  /** The call is whole and made: only its answer is awaited. */
  made: boolean;
  timer: ReturnType<typeof setTimeout> | null;
  busy: boolean;
  again: boolean;
}
const streams = new Map<string, Stream>();
/** The file each chat's canvas shows now, as the backend knows it (`design_sync`; set by DesignMode). */
export const shownFile = new Map<number, { cwd: string; rel: string; page: string }>();
/** The newest design file of a project (DesignMode's list). */
export const newestFile = new Map<string, string>();

/** The file a call without `file` is about, by the backend's rule (design/tools.rs `Ctx::file`): what the chat's canvas
 *  shows, else its nearest lead's, else the project's newest, else a new `main`. */
function shownFor(chat: number, cwd: string): { rel: string; page: string | null } {
  const infos = useStore.getState().chatInfos;
  const seen = new Set<number>();
  for (let at: number | undefined = chat; at !== undefined && !seen.has(at); at = infos[at]?.helper?.parent) {
    seen.add(at);
    const v = shownFile.get(at);
    if (v?.cwd === cwd) return v;
  }
  return { rel: newestFile.get(cwd) ?? "design/main.coool-design.json", page: null };
}

/** Which agent of its chat made each of the latest design calls (its Agent call, or null for the chat's own): known here
 *  before the chat's own items, which follow a frame later. */
const CALLERS = 500;
const callers = new Map<string, { chat: number; sub: string | null }>();
export const callerOf = (call: string | null | undefined): string | null => (call ? (callers.get(call)?.sub ?? null) : null);

const drop = (id: string) =>
  useSketches.setState((s) => {
    if (!s.drafts[id]) return s;
    const drafts = { ...s.drafts };
    delete drafts[id];
    return { drafts };
  });

function end(id: string) {
  const t = streams.get(id)?.timer;
  if (t) clearTimeout(t);
  streams.delete(id);
}

/** Its step is on the canvas: the sketch fades over it. */
function land(id: string) {
  const d = useSketches.getState().drafts[id];
  if (!d || d.landed) return;
  end(id);
  useSketches.setState((x) => ({ drafts: { ...x.drafts, [id]: { ...d, landed: true } } }));
  setTimeout(() => drop(id), LAND_MS);
}

async function sketch(id: string) {
  const st = streams.get(id);
  const chat = st && useChats.getState().chats[st.chat];
  if (!st || !chat) return;
  st.timer = null;
  if (st.busy) return void (st.again = true);
  st.busy = true;
  const { label, file, ops } = draftOps(st.text);
  const shown = shownFor(st.chat, chat.cwd);
  const rel = file?.trim() ? draftRel(file) : shown.rel;
  // A file name the step will be refused for.
  if (!rel) return void (st.busy = false);
  const put = (d: Partial<Draft>) =>
    useSketches.setState((s) => {
      const had: Draft = s.drafts[id] ?? { id, chat: st.chat, sub: st.sub, key: agentKey(st.chat, st.sub), name: PROVIDER_SHORT[chat.provider], provider: chat.provider, cwd: chat.cwd, file: null, label: null, page: "", boxes: [], landed: false };
      return had.landed ? s : { drafts: { ...s.drafts, [id]: { ...had, ...d } } };
    });
  put({ label, file: rel });
  try {
    if (ops.length) {
      const p = await api().designPreview(chat.cwd, rel, ops, shown.rel === rel ? shown.page : null);
      // Ended or landed while Rust laid it out: its sketch is over.
      if (streams.has(id) && p.boxes.length) put({ boxes: p.boxes, page: p.page });
    }
  } catch {
    // A step that can't be laid out yet (or a file that doesn't open): the step's own answer says so.
  }
  st.busy = false;
  if (st.again && streams.has(id)) {
    st.again = false;
    st.timer = setTimeout(() => void sketch(id), EVERY_MS);
  }
}

/** Whether the person saw this call being written. */
export const wasSketched = (call: string | null | undefined): boolean => !!call && !!useSketches.getState().drafts[call]?.boxes.length;

/** An agent writes its calls one after the other: a new one means an earlier one that was never made won't be (its
 *  message was cut off and is being written again). */
function giveUp(chat: number, sub: string | null, but: string) {
  for (const [id, st] of [...streams]) {
    if (st.chat !== chat || st.sub !== sub || st.made || id === but) continue;
    end(id);
    drop(id);
  }
}

function onEvent(chat: number, e: ChatEvent) {
  if (e.type === "tool_input" || e.type === "tool_start") {
    if (designTool(e.name)) {
      callers.set(e.id, { chat, sub: e.parent_tool_id });
      if (callers.size > CALLERS) callers.delete(callers.keys().next().value!);
    }
    giveUp(chat, e.parent_tool_id, e.id);
  }
  if (e.type === "tool_start") {
    const st = streams.get(e.id);
    if (st) st.made = true;
  } else if (e.type === "tool_input") {
    const st = streams.get(e.id) ?? { chat, sub: e.parent_tool_id, text: "", made: false, timer: null, busy: false, again: false };
    st.text += e.delta;
    streams.set(e.id, st);
    if (st.busy) st.again = true;
    else st.timer ??= setTimeout(() => void sketch(e.id), EVERY_MS);
  } else if (e.type === "tool_end") {
    end(e.id);
    // Landed ones fade by themselves; a refused or failed one just goes.
    if (useSketches.getState().drafts[e.id]?.landed === false) {
      if (e.ok) setTimeout(() => land(e.id), HOLD_MS);
      else drop(e.id);
    }
  } else if (e.type === "turn_end" || e.type === "exited") {
    // Still being written: it never comes. (Sub-agents in the background go on past the turn's end.)
    for (const [id, st] of [...streams]) {
      if (st.chat !== chat || (e.type === "turn_end" && st.sub !== null)) continue;
      end(id);
      drop(id);
    }
    if (e.type === "exited") for (const [id, c] of [...callers]) if (c.chat === chat) callers.delete(id);
  }
}

let wired = false;
/** Follows every chat's streamed design calls (once, from `wirePresence`). */
export function wireSketches() {
  if (wired) return;
  wired = true;
  api().onChatEvent(({ id, events }) => events.forEach((e) => onEvent(id, e)));
  useDesign.subscribe((s, p) => {
    if (s.touches === p.touches) return;
    for (const list of Object.values(s.touches))
      for (const t of list) if (t.call) land(t.call);
  });
}
