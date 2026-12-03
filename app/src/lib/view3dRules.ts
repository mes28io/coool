// The 3D panel's pure rules (APP_SPEC "3D panel (Davids View)"): what the page's messages mean for a chat's pick (its
// selection and pins), the composer's chips, the context line the next prompt carries, and the panel's error text.
// No React, no store: unit-tested by view3dRules.test.ts.

/** One selected object, as the page reports it. */
export interface View3dObject {
  name: string;
  type?: string;
  /** Size in metres (x, y, z). */
  dimensions?: [number, number, number];
}

/** A pin the person dropped in the viewport, in world metres. */
export interface View3dPin {
  n: number;
  position: [number, number, number];
}

/** What the person picked in a chat's 3D panel: it rides along with the next prompt. */
export interface View3dPick {
  selection: View3dObject[];
  pins: View3dPin[];
}

export const EMPTY_PICK: View3dPick = { selection: [], pins: [] };

const num = (v: unknown) => (typeof v === "number" && Number.isFinite(v) ? v : null);
const vec3 = (v: unknown): [number, number, number] | null => {
  if (!Array.isArray(v) || v.length < 3) return null;
  const [x, y, z] = v.map(num);
  return x === null || y === null || z === null ? null : [x, y, z];
};

/** The pick after one page message (`selection` / `pins`; other types change nothing). Malformed entries are dropped. */
export function applyMessage(p: View3dPick, m: { type: string } & Record<string, unknown>): View3dPick {
  if (m.type === "selection") {
    const raw = Array.isArray(m.objects) ? m.objects : Array.isArray(m.selection) ? m.selection : [];
    const selection: View3dObject[] = [];
    for (const o of raw) {
      const name = typeof o === "string" ? o : o && typeof o === "object" && typeof (o as { name?: unknown }).name === "string" ? (o as { name: string }).name : "";
      if (!name) continue;
      const obj = o as { type?: unknown; dimensions?: unknown };
      const dims = typeof o === "object" ? vec3(obj.dimensions) : null;
      selection.push({ name, ...(typeof obj?.type === "string" ? { type: obj.type } : {}), ...(dims ? { dimensions: dims } : {}) });
    }
    return { ...p, selection };
  }
  if (m.type === "pins") {
    const raw = Array.isArray(m.pins) ? m.pins : [];
    const pins: View3dPin[] = [];
    raw.forEach((x, i) => {
      const pos = vec3(x?.position ?? x?.world ?? x);
      if (!pos) return;
      pins.push({ n: num(x?.n) ?? i + 1, position: pos });
    });
    return { ...p, pins };
  }
  return p;
}

export const isEmpty = (p: View3dPick | undefined) => !p || (p.selection.length === 0 && p.pins.length === 0);

/** "−1.0": one decimal, a real minus sign (as the panel shows numbers). */
export const metres = (v: number) => {
  const r = Math.round(v * 10) / 10;
  return (r < 0 ? "−" : "") + Math.abs(r).toFixed(1);
};

const CIRCLED = "①②③④⑤⑥⑦⑧⑨⑩⑪⑫⑬⑭⑮⑯⑰⑱⑲⑳";
/** ① … ⑳, then "#21". */
export const pinMark = (n: number) => (n >= 1 && n <= 20 ? [...CIRCLED][n - 1] : `#${n}`);

/** The selection chip: "Tree_Pine.012 +3". */
export function selectionChip(sel: View3dObject[]): string {
  if (!sel.length) return "";
  return sel.length > 1 ? `${sel[0].name} +${sel.length - 1}` : sel[0].name;
}

/** A pin's chip: "① (2.4, −1.0, 0.0)". */
export const pinChip = (p: View3dPin) => `${pinMark(p.n)} (${p.position.map(metres).join(", ")})`;

/** A name from the scene is data, not a line of the prompt: control characters and line separators become spaces. */
// eslint-disable-next-line no-control-regex
const flat = (s: string) => s.replace(/[\x00-\x1f\x7f\u0085\u2028\u2029]/g, " ");
const esc = (s: string) => flat(s).replace(/&/g, "&amp;").replace(/"/g, "&quot;").replace(/</g, "&lt;").replace(/>/g, "&gt;");
const unesc = (s: string) => s.replace(/&quot;/g, '"').replace(/&lt;/g, "<").replace(/&gt;/g, ">").replace(/&amp;/g, "&");
const plain = (v: number) => (Math.round(v * 100) / 100).toString();

/**
 * The line the next prompt carries for the agent (after the person's text, before any attachment lines), e.g.
 * `<view3d selection="Tree_Pine.012 (MESH, 2 × 2 × 6.1 m), Rock.003" pins="1 at (2.4, -1, 0) m"/>`. "" for no pick.
 */
export function contextLine(p: View3dPick): string {
  if (isEmpty(p)) return "";
  const sel = p.selection.map((o) => {
    const name = flat(o.name);
    const bits = [o.type && flat(o.type), o.dimensions ? `${o.dimensions.map(plain).join(" × ")} m` : ""].filter(Boolean);
    return bits.length ? `${name} (${bits.join(", ")})` : name;
  });
  const pins = p.pins.map((x) => `${x.n} at (${x.position.map(plain).join(", ")}) m`);
  return `<view3d${sel.length ? ` selection="${esc(sel.join(", "))}"` : ""}${pins.length ? ` pins="${esc(pins.join("; "))}"` : ""}/>`;
}

/** A prompt with the pick's line added (unchanged for no pick). */
export function withContext(text: string, p: View3dPick): string {
  const line = contextLine(p);
  if (!line) return text;
  const t = text.trimEnd();
  return t ? `${t}\n\n${line}` : line;
}

const ATTACHMENT = /^<attachment [^\n]*\/>$/;
const LINE = /^<view3d( selection="([^"]*)")?( pins="([^"]*)")?\/>$/;

/** A prompt as sent back to the person's text and the chips its 3D line names (for the prompt bubble). */
export function splitContext(text: string): { text: string; chips: string[] } {
  const lines = text.split("\n");
  // Only coool's own line counts: the last matching one, the whole text or after a blank line, with nothing after it
  // but attachment marker lines. The same line typed by the person elsewhere in the text stays text.
  let i = -1;
  for (let k = lines.length - 1; k >= 0; k--) if (LINE.test(lines[k].trim())) { i = k; break; }
  if (i < 0 || (i > 0 && lines[i - 1].trim() !== "") || !lines.slice(i + 1).every((l) => !l.trim() || ATTACHMENT.test(l.trim()))) return { text, chips: [] };
  const m = LINE.exec(lines[i].trim())!;
  const chips: string[] = [];
  const sel = m[2] ? unesc(m[2]).split(/, (?![^(]*\))/).map((s) => s.replace(/ \(.*\)$/, "")) : [];
  if (sel.length) chips.push(selectionChip(sel.map((name) => ({ name }))));
  for (const p of m[4] ? unesc(m[4]).split("; ") : []) {
    const pm = /^(\d+) at \(([^)]*)\) m$/.exec(p);
    if (!pm) continue;
    const pos = pm[2].split(",").map((x) => Number(x.trim()));
    if (pos.length === 3 && pos.every(Number.isFinite)) chips.push(pinChip({ n: Number(pm[1]), position: pos as [number, number, number] }));
  }
  const rest = [...lines.slice(0, i), ...lines.slice(i + 1)].join("\n").replace(/\n{3,}/g, "\n\n").trim();
  return { text: rest, chips };
}

/** One plain line under the heading: what to do next ("" for a code with no fixed advice: the engine's own message stands alone). */
export function errorHint(code: string): string {
  switch (code) {
    case "daemon_missing":
      return "Some of the files Davids needs are missing. Reinstall Davids.";
    case "project_error":
      return "The project folder couldn't be opened or written to. Check that it exists and that you can change it.";
    case "port_in_use":
      return "Another program is using the connection Davids needs. Restart the 3D panel and it picks a free one.";
    case "engine_error":
      return "Restart the 3D panel. The details are in the log.";
    default:
      return "";
  }
}

/** The panel's plain-language heading for an engine error (the engine's own message goes under it). */
export function errorTitle(code: string): string {
  switch (code) {
    case "not_installed":
      return "Davids isn't installed";
    case "too_old":
      return "This Davids is too old";
    case "blender_missing":
      return "Blender is missing";
    case "crashed":
      return "The 3D engine crashed";
    case "timeout":
      return "The 3D engine didn't start";
    case "project_missing":
      return "The project folder is gone";
    case "daemon_missing":
      return "Davids is missing a file";
    case "project_error":
      return "The project folder can't be used";
    case "port_in_use":
      return "A connection is busy";
    case "engine_error":
      return "The 3D engine failed to start";
    default:
      return "The 3D engine couldn't start";
  }
}
