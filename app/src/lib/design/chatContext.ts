import { splitCarried } from "../carried.ts";

// What the floating chat (components/design/FloatingChat.tsx) tells the agent about the canvas: one compact line in
// front of the person's text, so "make this bigger" needs no explanation. Pure, so node can test it.

export interface CtxNode {
  id: string;
  name: string;
  /** What the layer is ("frame", "text"...) and its box in design units; with these the message carries a details block. */
  type?: string;
  x?: number;
  y?: number;
  w?: number;
  h?: number;
  /** A text layer's words. */
  text?: string;
  /** How many layers are directly inside. */
  children?: number;
}
export interface CtxPin {
  n: number;
  node?: string | null;
  x: number;
  y: number;
  note?: string;
}
export interface CtxInput {
  /** The open design file (project-relative); null: no file, no preamble. */
  rel: string | null;
  /** The page's name, only when it isn't the first (the agent reads the first by default). */
  page?: string | null;
  selection: CtxNode[];
  pins: CtxPin[];
  /** A picture of the selection goes with the message as an image. */
  snapshot?: boolean;
}

const MAX_NODES = 8;
const MAX_PINS = 6;
const clean = (s: string, max: number) => {
  const t = s.replace(/\s+/g, " ").replace(/"/g, "'").trim();
  return t.length > max ? `${t.slice(0, max - 1)}…` : t;
};

/** `[card] "Card", [title] "Title"`, at most eight, then "+3 more". */
export function selectionText(nodes: CtxNode[]): string {
  const shown = nodes.slice(0, MAX_NODES).map((n) => (n.name.trim() ? `[${n.id}] "${clean(n.name, 40)}"` : `[${n.id}]`));
  return shown.join(", ") + (nodes.length > MAX_NODES ? `, +${nodes.length - MAX_NODES} more` : "");
}

/** `#1 on [card] "make this bigger"` or `#2 at 40,12`. */
export function pinText(p: CtxPin): string {
  const where = p.node ? `on [${p.node}]` : `at ${Math.round(p.x)},${Math.round(p.y)}`;
  const note = p.note?.trim() ? ` "${clean(p.note, 120)}"` : "";
  return `#${p.n} ${where}${note}`;
}

/** The line before the person's text, or "" when there is no design file to speak of. */
export function buildPreamble(c: CtxInput): string {
  if (!c.rel) return "";
  const parts = ["Design mode", c.rel];
  if (c.page?.trim()) parts.push(`page: "${clean(c.page, 40)}"`);
  if (c.selection.length) parts.push(`selected: ${selectionText(c.selection)}`);
  if (c.snapshot && c.selection.length) parts.push("snapshot of the selection attached");
  if (c.pins.length) parts.push(`pins: ${c.pins.slice(0, MAX_PINS).map(pinText).join("; ")}${c.pins.length > MAX_PINS ? `; +${c.pins.length - MAX_PINS} more` : ""}`);
  return `[${parts.join(" · ")}]`;
}

const num = (n: number) => String(Math.round(n * 10) / 10);

/** One readable line per selected layer: `- [card] "Card" frame 320×200 at 40,12, 3 layers inside`. */
export function nodeLine(n: CtxNode): string {
  const bits = [`[${n.id}]`];
  if (n.name.trim()) bits.push(`"${clean(n.name, 40)}"`);
  if (n.type) bits.push(n.type);
  if (n.w !== undefined && n.h !== undefined) bits.push(`${num(n.w)}×${num(n.h)}`);
  if (n.x !== undefined && n.y !== undefined) bits.push(`at ${num(n.x)},${num(n.y)}`);
  let line = `- ${bits.join(" ")}`;
  if (n.children) line += `, ${n.children} ${n.children === 1 ? "layer" : "layers"} inside`;
  if (n.text?.trim()) line += `, text "${clean(n.text, 80)}"`;
  return line;
}

/** The block under the preamble: "Selection:" and a line per layer (empty when no layer has details). */
export function selectionDetails(nodes: CtxNode[]): string {
  if (!nodes.some((n) => n.type)) return "";
  const shown = nodes.slice(0, MAX_NODES).map(nodeLine);
  if (nodes.length > MAX_NODES) shown.push(`- +${nodes.length - MAX_NODES} more`);
  return `Selection:\n${shown.join("\n")}`;
}

/** The message as sent: the preamble, the selection's details, a blank line, the person's text. */
export function withDesignContext(text: string, c: CtxInput): string {
  const t = text.trim();
  const pre = buildPreamble(c);
  if (!pre) return t;
  const det = selectionDetails(c.selection);
  return `${pre}\n\n${det ? `${det}\n\n` : ""}${t}`;
}

/** Longest side (design units, so px at 1x) for which a picture of the selection goes along by default. */
export const SNAPSHOT_MAX = 2048;

/** The one layer a snapshot can show: exactly one selected, with a size, within SNAPSHOT_MAX; else null. */
export function snapshotTarget(nodes: CtxNode[]): CtxNode | null {
  if (nodes.length !== 1) return null;
  const n = nodes[0];
  if (!(n.w! > 0) || !(n.h! > 0) || Math.max(n.w!, n.h!) > SNAPSHOT_MAX) return null;
  return n;
}

/** The snapshot's file name: "Snapshot - Card.png". */
export const snapshotName = (n: CtxNode) => `Snapshot - ${clean(n.name || n.id, 30).replace(/[\\/:]/g, "-")}.png`;

/** A removable chip's label for a file: long names are cut in the middle, keeping the extension. */
export function fileChip(name: string, max = 18): string {
  if (name.length <= max) return name;
  const dot = name.lastIndexOf(".");
  const ext = dot > 0 && name.length - dot <= 6 ? name.slice(dot) : "";
  return `${name.slice(0, Math.max(1, max - ext.length - 1))}…${ext}`;
}

/** The count on the chip row: files that are reading or ready (refused ones don't count), plus the snapshot when it goes. */
export const attachmentCount = (drafts: { state: string }[], snapshot: boolean) => drafts.filter((d) => d.state !== "error").length + (snapshot ? 1 : 0);

/** The attachments a send takes, in order: the person's files, then the snapshot. */
export function sendList<T>(ready: T[], snapshot: T | null): T[] {
  return snapshot ? [...ready, snapshot] : ready;
}

/** The chips' labels: "3 layers", "1 layer", "2 pins". */
export const layerChip = (n: number) => `${n} ${n === 1 ? "layer" : "layers"}`;
export const pinChip = (n: number) => `${n} ${n === 1 ? "pin" : "pins"}`;

/** The side panels worth naming to the agent, by the store's panel kind. */
const PANEL_NAMES: Record<string, string> = { browser: "Browser", device: "iPhone", mac: "Mac", view3d: "3D" };

/** The Code-mode header: "[Code mode]", plus the open side panel when it is Browser, iPhone, Mac or 3D. */
export function codeHeader(panel?: string): string {
  const name = panel ? PANEL_NAMES[panel] : undefined;
  return name ? `[Code mode · ${name} panel open]` : "[Code mode]";
}

/** A Code-mode message as sent: the header, a blank line, the text. Slash commands and empty text go as they are. */
export function withCodeHeader(text: string, panel?: string): string {
  if (!text.trim() || text.startsWith("/")) return text;
  return `${codeHeader(panel)}\n\n${text}`;
}

const CODE_TAG = String.raw`\[Code mode(?: · (?:Browser|iPhone|Mac|3D) panel open)?\]`;
const PREAMBLE = new RegExp(String.raw`^(?:\[From iPhone\]\n\n|${CODE_TAG}\n\n|\[Design mode · [^\n]*\]\n\n(?:Selection:\n(?:- [^\n]*\n)+\n)?)`);
const TITLE = new RegExp(String.raw`^(?:\[From iPhone\]|${CODE_TAG})(?:\s+|$)`);

/**
 * A prompt as the person sees it: without the tag coool added (Code or Design mode; "[From iPhone]", which the Mac's
 * side of Remote puts before a message from the phone, crates/core/src/tags.rs). Only one of those tags, at the very start: coool
 * writes one, so a tag after it is the person's own words.
 */
export const stripPreamble = (t: string) => splitCarried(t).text.replace(PREAMBLE, "");

/** Before a message coool itself sends the agent (crates/core/src/tags.rs): the chat shows it as sent by coool. */
export const FROM_COOOL = "[From coool]\n\n";
export const withoutCoool = (t: string) => (t.startsWith(FROM_COOOL) ? t.slice(FROM_COOOL.length) : t);

/** A title without the tag: a CLI that names a chat after its first message joins the lines. */
export const stripTitleTag = (t: string) => {
  const s = splitCarried(t).text;
  const m = stripPreamble(s);
  return m === s ? s.replace(TITLE, "") : m;
};
