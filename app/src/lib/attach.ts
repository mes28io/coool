// Composer attachments: the per-chat list of what is being added (reading, ready, refused), how files get in (paste,
// drop, the attach button), and the image cache the conversation's thumbnails use. Rules live in attachRules.ts;
// the files themselves are read and stored by the core (crates/core/src/attach.rs, app/src-tauri/src/attach.rs).

import type React from "react";
import { create } from "zustand";
import { api, isTauri } from "./backend";
import { admit, type Attachment, dropPoint, type Incoming, pickWith } from "./attachRules";
import type { Provider } from "./types";

export interface Draft {
  id: string;
  name: string;
  size: number;
  mime: string;
  state: "reading" | "ready" | "error";
  att?: Attachment;
  error?: string;
  /** The dropped or picked file's path (what makes it the same file again). */
  path?: string;
  /** A local preview for the composer (an object URL or a data URL). */
  thumb?: string;
}

interface AttachStore {
  drafts: Record<number, Draft[]>;
  /** The chat a drag is over (its drop veil shows), with how many files. */
  over: { chat: number; count: number } | null;
  setOver(o: { chat: number; count: number } | null): void;
  put(chat: number, d: Draft): void;
  patch(chat: number, id: string, p: Partial<Draft>): void;
  remove(chat: number, id: string): void;
  clear(chat: number): void;
}

export const useAttach = create<AttachStore>((set) => ({
  drafts: {},
  over: null,
  setOver: (o) => set((s) => (s.over?.chat === o?.chat && s.over?.count === o?.count ? s : { over: o })),
  put: (chat, d) => set((s) => ({ drafts: { ...s.drafts, [chat]: [...(s.drafts[chat] ?? []), d] } })),
  // One still being read may have gone to another box meanwhile (the chat is moving to another model).
  patch: (chat, id, p) =>
    set((s) => {
      const at = s.drafts[chat]?.some((d) => d.id === id) ? chat : Number(Object.keys(s.drafts).find((k) => s.drafts[Number(k)].some((d) => d.id === id)) ?? chat);
      return { drafts: { ...s.drafts, [at]: (s.drafts[at] ?? []).map((d) => (d.id === id ? { ...d, ...p } : d)) } };
    }),
  remove: (chat, id) =>
    set((s) => {
      const d = (s.drafts[chat] ?? []).find((x) => x.id === id);
      if (d?.thumb?.startsWith("blob:")) URL.revokeObjectURL(d.thumb);
      return { drafts: { ...s.drafts, [chat]: (s.drafts[chat] ?? []).filter((x) => x.id !== id) } };
    }),
  clear: (chat) => set((s) => ({ drafts: { ...s.drafts, [chat]: [] } })),
}));

let seq = 0;
const nextId = () => `d${++seq}`;
const EMPTY: Draft[] = [];
export const useDrafts = (chat: number) => useAttach((s) => s.drafts[chat] ?? EMPTY);

/** Chats whose box is drawn as another one (the other provider's, lib/switchModel.ts): files dropped on them go there. */
const standsFor = new Map<number, number>();
export const attachTo = (chat: number, box: number | null) => void (box === null ? standsFor.delete(chat) : standsFor.set(chat, box));

/** Refused items show briefly with their reason, then go. */
function refuse(chat: number, name: string, size: number, mime: string, reason: string) {
  const id = nextId();
  useAttach.getState().put(chat, { id, name, size, mime, state: "error", error: reason });
  setTimeout(() => useAttach.getState().remove(chat, id), 6000);
}

const live = (chat: number) => (useAttach.getState().drafts[chat] ?? []).filter((d) => d.state !== "error");

function toBase64(buf: ArrayBuffer): string {
  const b = new Uint8Array(buf);
  let s = "";
  for (let i = 0; i < b.length; i += 0x8000) s += String.fromCharCode(...b.subarray(i, i + 0x8000));
  return btoa(s);
}

/** Pasted or (in the browser demo) dropped files: read here, stored by the core. */
export async function addFiles(to: number, files: File[]) {
  const chat = standsFor.get(to) ?? to;
  const inc: Incoming[] = files.map((f) => ({ name: f.name || "pasted", size: f.size, mime: f.type || "application/octet-stream" }));
  const { ok, refused } = admit(live(chat), inc);
  for (const r of refused) refuse(chat, inc[r.i].name, inc[r.i].size, inc[r.i].mime, r.reason);
  await Promise.all(
    ok.map(async (i) => {
      const f = files[i];
      // A clipboard image has a generic name ("image.png"): give it the time it was pasted.
      const name = /^image\.(png|jpe?g|gif|webp)$/i.test(f.name) || !f.name ? `Pasted ${new Date().toTimeString().slice(0, 8).replace(/:/g, ".")}.${(f.type.split("/")[1] || "png").replace("jpeg", "jpg")}` : f.name;
      const id = nextId();
      const thumb = f.type.startsWith("image/") ? URL.createObjectURL(f) : undefined;
      useAttach.getState().put(chat, { id, name, size: f.size, mime: f.type, state: "reading", thumb });
      try {
        const att = await api().attachBytes(name, toBase64(await f.arrayBuffer()));
        useAttach.getState().patch(chat, id, { state: "ready", att, size: att.size, mime: att.mime });
      } catch (e) {
        useAttach.getState().patch(chat, id, { state: "error", error: String(e).replace(/^Error: /, "") });
      }
    }),
  );
}

/** Dropped or picked paths (the app): checked and stored by the core. */
export async function addPaths(to: number, paths: string[]) {
  const chat = standsFor.get(to) ?? to;
  const names = paths.map((p) => p.split("/").pop() || p);
  const inc: Incoming[] = names.map((n, i) => ({ name: n, size: 0, mime: "", path: paths[i] }));
  // Sizes are unknown until the core looks; count and duplicates are checked now, sizes by the core.
  const { ok, refused } = admit(live(chat).map((d) => ({ name: d.name, size: d.size, path: d.path })), inc);
  for (const r of refused) refuse(chat, names[r.i], 0, "", r.reason);
  const ids = ok.map((i) => {
    const id = nextId();
    useAttach.getState().put(chat, { id, name: names[i], size: 0, mime: "", state: "reading", path: paths[i] });
    return id;
  });
  if (!ids.length) return;
  try {
    const res = await api().attachPaths(ok.map((i) => paths[i]));
    res.forEach((r, j) => {
      const id = ids[j];
      if (r.attachment) useAttach.getState().patch(chat, id, { state: "ready", att: r.attachment, size: r.attachment.size, mime: r.attachment.mime, name: r.attachment.name });
      else useAttach.getState().patch(chat, id, { state: "error", error: r.error ?? "couldn't be added" });
    });
  } catch (e) {
    for (const id of ids) useAttach.getState().patch(chat, id, { state: "error", error: String(e).replace(/^Error: /, "") });
  }
}

/** The attach button: the system file picker (the app), or a file input (the browser demo). */
export async function pickFiles(chat: number) {
  if (isTauri) {
    const { open } = await import("@tauri-apps/plugin-dialog");
    await pickWith((o) => open({ ...o }), (paths) => addPaths(chat, paths));
    return;
  }
  const input = document.createElement("input");
  input.type = "file";
  input.multiple = true;
  input.onchange = () => input.files && void addFiles(chat, [...input.files]);
  input.click();
}

/** What a send takes: the ready ones. Refused or still-reading items stay out (the send waits for reading ones). */
export function readyAttachments(chat: number): { atts: Attachment[]; reading: boolean } {
  const ds = useAttach.getState().drafts[chat] ?? [];
  return { atts: ds.filter((d) => d.state === "ready" && d.att).map((d) => d.att!), reading: ds.some((d) => d.state === "reading") };
}

// ---------- drops in the app (Tauri gives paths) ----------

/** The chat under a point: the closest element marked `data-chat-drop`. */
/** The chat a drop at (x, y) goes to: the chat column under the pointer, else the chat whose pane it is over (its
 * header, the Changes / context / browser / device panels beside it), so a file let go anywhere in a chat's pane
 * attaches to that chat. */
function chatAt(x: number, y: number): number | null {
  const hit = document.elementFromPoint(x, y);
  const v = hit?.closest("[data-chat-drop]")?.getAttribute("data-chat-drop") ?? hit?.closest("[data-chat-pane]")?.getAttribute("data-chat-pane");
  return v ? Number(v) : null;
}

const isMac = typeof navigator !== "undefined" && /Mac/i.test(navigator.platform || navigator.userAgent);

let listening: Promise<void> | null = null;
/** Listens once for the window's file drags (Tauri) and hands drops to the chat under the pointer. */
export function listenDrops(): Promise<void> {
  if (!isTauri) return Promise.resolve();
  // A failed attempt (the import or the listen) is tried again by the next caller, not kept for the app's life.
  listening ??= startDrops().catch((e) => {
    listening = null;
    throw e;
  });
  return listening;
}

async function startDrops() {
  const { getCurrentWebview } = await import("@tauri-apps/api/webview");
  const { listen } = await import("@tauri-apps/api/event");
  let count = 0;
  // One drag at a time, from the app's own page or from a panel's page (`panel-drag`, src-tauri/src/lib.rs).
  const on = (type: string, paths: string[], pt: { x: number; y: number } | null) => {
    const set = useAttach.getState().setOver;
    if (type === "leave") {
      count = 0;
      return set(null);
    }
    const at = pt ? chatAt(pt.x, pt.y) : null;
    if (type === "enter") count = paths.length;
    if (type === "enter" || type === "over") return set(at === null ? null : { chat: at, count });
    if (type === "drop") {
      set(null);
      if (at !== null && paths.length) void addPaths(at, paths);
    }
  };
  await getCurrentWebview().onDragDropEvent((ev) => {
    const p = ev.payload;
    on(p.type, "paths" in p ? p.paths : [], "position" in p ? dropPoint(p.position, isMac, window.devicePixelRatio) : null);
  });
  // Over a panel's own page (the browser, the 3D view) the point is that panel's centre: the chat it belongs to.
  await listen<{ type: string; paths: string[]; x: number; y: number }>("panel-drag", (ev) => on(ev.payload.type, ev.payload.paths ?? [], { x: ev.payload.x, y: ev.payload.y }));
}

/** The browser demo's drops (HTML drag events with File objects; the app gets paths from Tauri instead). */
export function htmlDrop(chat: number) {
  const hasFiles = (e: React.DragEvent) => [...(e.dataTransfer?.types ?? [])].includes("Files");
  return {
    onDragEnter: (e: React.DragEvent) => {
      if (!hasFiles(e)) return;
      e.preventDefault();
      useAttach.getState().setOver({ chat, count: e.dataTransfer.items.length || 1 });
    },
    onDragOver: (e: React.DragEvent) => {
      if (hasFiles(e)) e.preventDefault();
    },
    onDragLeave: (e: React.DragEvent) => {
      if (!e.currentTarget.contains(e.relatedTarget as Node | null)) useAttach.getState().setOver(null);
    },
    onDrop: (e: React.DragEvent) => {
      if (!hasFiles(e)) return;
      e.preventDefault();
      useAttach.getState().setOver(null);
      void addFiles(chat, [...e.dataTransfer.files]);
    },
  };
}

// ---------- images in the conversation ----------

/** The images shown last, newest at the end. A few MB each as text, so not for the app's life: one dropped is read again. */
const images = new Map<string, { p: Promise<string>; size: number }>();
const IMAGES_MAX = 32 * 1024 * 1024;
/** An attachment's image as a data URL (the latest ones are kept, up to `IMAGES_MAX` characters). */
export function loadImage(key: string, provider?: Provider | null, session?: string | null): Promise<string> {
  const had = images.get(key);
  if (had) {
    images.delete(key);
    images.set(key, had);
    return had.p;
  }
  const mine = { p: api().attachImage(key, provider, session), size: 0 };
  images.set(key, mine);
  mine.p.then(
    (url) => {
      mine.size = url.length;
      let sum = 0;
      for (const v of images.values()) sum += v.size;
      for (const [k, v] of images) {
        if (sum <= IMAGES_MAX) break;
        if (v === mine || !v.size) continue;
        images.delete(k);
        sum -= v.size;
      }
    },
    () => images.delete(key),
  );
  return mine.p;
}
