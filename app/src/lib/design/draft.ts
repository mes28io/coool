// A design_apply call while the agent is still writing it (APP_SPEC "Design mode"): the streamed JSON, cut at any
// character, closed so the canvas can draw what is there. Pure; one pass over the text, never throws.

export interface Draft {
  label: string | null;
  file: string | null;
  ops: Record<string, unknown>[];
}

/** Strings worth showing half-written; half an id, a colour or a file name would only be wrong. */
const GROWING = new Set(["text", "name", "label"]);
/** JSON levels: 64 nested layers take two each, and their paints a few more. */
const MAX_DEPTH = 200;
const SUFFIX = ".coool-design.json";
/** A value that is dropped. */
const NONE: unique symbol = Symbol();

/** An unfinished op or child counts once it says what it is and its children have begun: before that it has no place or
 *  size yet, and would jump from a default one. */
const known = (list: string, o: Record<string, unknown>) =>
  Array.isArray(o.children) && (list === "ops" ? typeof o.op === "string" : typeof o.type === "string" || typeof o.component === "string");
const isObject = (v: unknown): v is Record<string, unknown> => !!v && typeof v === "object" && !Array.isArray(v);

/** The file a call names (`home`, `home.coool-design.json` or the whole path) as its path in the project, by the
 *  backend's rule (app/src-tauri/src/design/mod.rs `rel_of`); null for a name that refuses. */
export function draftRel(name: string): string | null {
  const t = name.trim().replace(/^(\.\/)+/, "");
  if (/^[/~]|\0/.test(t) || t.split(/[/\\]/).includes("..")) return null;
  if (t.includes("/")) return /^design\/[^/]+$/.test(t) && t.endsWith(SUFFIX) && t.length > `design/${SUFFIX}`.length ? t : null;
  const stem = (t.endsWith(SUFFIX) ? t.slice(0, -SUFFIX.length) : t).replace(/[^A-Za-z0-9_-]/gu, "-").toLowerCase().replace(/^-+|-+$/g, "");
  return stem ? `design/${stem}${SUFFIX}` : null;
}

export function draftOps(partial: string): Draft {
  const s = partial;
  const n = s.length;
  let i = 0;
  /** Set where the text ends (or stops being JSON): every open object and list closes there. */
  let cut = false;
  const stop = (): typeof NONE => {
    cut = true;
    return NONE;
  };
  /** The next character past blanks, "" at the end. */
  const peek = () => {
    while (i < n && " \t\r\n".includes(s[i])) i++;
    return i < n ? s[i] : "";
  };

  /** The string at `i`; a half-written one only when `grow`. */
  const string = (grow: boolean): string | typeof NONE => {
    const from = i++;
    /** The end of the last whole character or escape. */
    let whole = i;
    while (i < n && s[i] !== '"') {
      const len = s[i] !== "\\" ? 1 : s[i + 1] === "u" ? 6 : 2;
      if (i + len > n) break;
      whole = i += len;
    }
    const closed = s[i] === '"';
    if (closed) i++;
    else cut = true;
    if (!closed && !grow) return NONE;
    try {
      const out = JSON.parse(closed ? s.slice(from, i) : `${s.slice(from, whole)}"`) as string;
      // Half of a surrogate pair would draw as a broken character.
      return closed ? out : out.replace(/[\uD800-\uDBFF]$/, "");
    } catch {
      return stop();
    }
  };

  /** A number or keyword. A number the text ends in may still be growing. */
  const word = (): unknown => {
    const from = i;
    while (i < n && !",}] \t\r\n".includes(s[i])) i++;
    const w = s.slice(from, i);
    if (w === "true" || w === "false") return w === "true";
    if (w === "null") return null;
    if (i >= n) return stop();
    const v = Number(w);
    return w && Number.isFinite(v) ? v : stop();
  };

  /** The value at `i`, found under `key` (in a list: the list's key). */
  const value = (key: string, inList: boolean, depth: number): unknown => {
    const c = peek();
    if (c === "") return stop();
    if (c === '"') return string(!inList && GROWING.has(key));
    if (c !== "{" && c !== "[") return word();
    if (depth >= MAX_DEPTH) return stop();
    i++;
    return c === "{" ? object(depth + 1) : list(key, depth + 1);
  };

  const object = (depth: number): Record<string, unknown> => {
    const out: Record<string, unknown> = {};
    while (!cut) {
      const c = peek();
      if (c === "}") {
        i++;
        break;
      }
      if (c === ",") {
        i++;
        continue;
      }
      const k = c === '"' ? string(false) : stop();
      if (k === NONE) break;
      if (peek() !== ":") {
        cut = true;
        break;
      }
      i++;
      const v = value(k, false, depth);
      if (v !== NONE && k !== "__proto__") out[k] = v;
    }
    return out;
  };

  const list = (key: string, depth: number): unknown[] => {
    const out: unknown[] = [];
    // `cut` is set by what the loop reads.
    for (;;) {
      if (cut) break;
      const c = peek();
      if (c === "]") {
        i++;
        break;
      }
      if (c === ",") {
        i++;
        continue;
      }
      const v = value(key, true, depth);
      // Only the last item of a list can be the unfinished one.
      if (v === NONE || (cut && (key === "ops" || key === "children") && !(isObject(v) && known(key, v)))) continue;
      out.push(v);
    }
    return out;
  };

  const root = value("", false, 0);
  const top = isObject(root) ? root : {};
  return {
    label: typeof top.label === "string" ? top.label : null,
    file: typeof top.file === "string" ? top.file : null,
    ops: Array.isArray(top.ops) ? top.ops.filter(isObject) : [],
  };
}
