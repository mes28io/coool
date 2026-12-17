// What the floating chat (components/design/FloatingChat.tsx) tells the agent about the canvas: one compact line in
// front of the person's text, so "make this bigger" needs no explanation. Pure, so node can test it.

export interface CtxNode {
  id: string;
  name: string;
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
  if (c.pins.length) parts.push(`pins: ${c.pins.slice(0, MAX_PINS).map(pinText).join("; ")}${c.pins.length > MAX_PINS ? `; +${c.pins.length - MAX_PINS} more` : ""}`);
  return `[${parts.join(" · ")}]`;
}

/** The message as sent: the preamble, a blank line, the person's text. */
export function withDesignContext(text: string, c: CtxInput): string {
  const t = text.trim();
  const pre = buildPreamble(c);
  return pre ? `${pre}\n\n${t}` : t;
}

/** The chips' labels: "3 layers", "1 layer", "2 pins". */
export const layerChip = (n: number) => `${n} ${n === 1 ? "layer" : "layers"}`;
export const pinChip = (n: number) => `${n} ${n === 1 ? "pin" : "pins"}`;

/** A prompt as the person sees it: without the preamble coool added (the floating chat's own turns read as typed). */
export const stripPreamble = (t: string) => t.replace(/^\[Design mode · [^\n]*\]\n\n/, "");
