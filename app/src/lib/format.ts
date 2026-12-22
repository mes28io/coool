import { stripTitleTag } from "./design/chatContext.ts";
import type { Session } from "./types";

export function fmtTokens(n: number): string {
  if (n < 1000) return String(Math.round(n));
  if (n < 1_000_000) return `${(n / 1000).toFixed(n < 10_000 ? 1 : 0)}k`;
  const m = n / 1_000_000;
  return `${m >= 10 || Number.isInteger(+m.toFixed(2)) ? Math.round(m * 10) / 10 : m.toFixed(2).replace(/0$/, "")}M`;
}

export function ago(ms: number, now = Date.now()): string {
  const d = Math.max(0, Math.floor((now - ms) / 1000));
  if (d < 45) return "just now";
  if (d < 3600) return `${Math.max(1, Math.round(d / 60))}m ago`;
  if (d < 86400) return `${Math.floor(d / 3600)}h ago`;
  return `${Math.floor(d / 86400)}d ago`;
}

/** The folder a session is grouped under: its `project`, else its `cwd`. */
export function projectOf(s: { project?: string; cwd: string }): string {
  return s.project || s.cwd;
}

export function folderName(cwd: string): string {
  const parts = cwd.replace(/\/+$/, "").split("/");
  return parts[parts.length - 1] || cwd || "unknown";
}

let home = "";
export const setHome = (h: string) => (home = h.replace(/\/+$/, ""));
export function homeShort(p: string): string {
  if (home && p.startsWith(home)) return "~" + p.slice(home.length);
  return p.replace(/^\/Users\/[^/]+/, "~");
}

/** The CLI's placeholder name for an unnamed session: "<folder>-<n>" (e.g. "demo-project-43"). */
function generic(title: string, cwd: string): boolean {
  const f = folderName(cwd);
  return !!f && title.length > f.length + 1 && title.startsWith(f + "-") && /^[0-9a-f]{1,8}$/i.test(title.slice(f.length + 1));
}

/** "Write · a.txt" -> "a.txt" when the step already shows the name "Write". */
export function stripToolName(name: string, summary: string): string {
  return summary.startsWith(name + " · ") ? summary.slice(name.length + 3) : summary;
}

const TITLE_MAX = 56;

/**
 * A prompt -> a short title: its first sentence (or line), cut at a clause
 * break or a word boundary when still long. "Fix the login bug. Then add
 * tests for it" -> "Fix the login bug".
 */
export function shortTitle(text: string, max = TITLE_MAX): string {
  const firstLine = text.trim().split(/\n/).find((l) => l.trim()) ?? "";
  let t = firstLine.replace(/\s+/g, " ").trim();
  // First sentence: a period/!/? followed by a space (not "e.g. " or "v2.1").
  const m = /^(.{8,}?[^\s.]{2}[.!?])\s/.exec(t + " ");
  if (m) t = m[1].replace(/[.]$/, "");
  if (t.length <= max) return t;
  // A clause break in the second half of the budget reads better than a word cut.
  const head = t.slice(0, max);
  const clause = Math.max(head.lastIndexOf(", "), head.lastIndexOf("; "), head.lastIndexOf(": "), head.lastIndexOf(" - "), head.lastIndexOf(" — "));
  if (clause >= max * 0.45) return head.slice(0, clause).trimEnd() + "…";
  const word = head.lastIndexOf(" ");
  return (word >= max * 0.5 ? head.slice(0, word) : head.slice(0, max - 1)).replace(/[\s,;:.-]+$/, "") + "…";
}

/** The insight headline is already the title (so don't show it twice). */
export function headlineIsTitle(s: Pick<Session, "title" | "last_prompt" | "cwd"> & { insight?: Session["insight"]; name?: Session["name"] }): boolean {
  const h = s.insight?.headline?.trim();
  return !!h && displayTitle(s) === shortTitle(h, 72);
}

/** A name the CLI gave from the prompt itself rather than a real title. */
const promptLike = (title: string) => title.length > TITLE_MAX || title.includes("\n");

type Titled = Pick<Session, "title" | "last_prompt" | "cwd"> & { insight?: Session["insight"]; name?: Session["name"] };

/**
 * The one title every surface shows (tabs, sidebar, Mission control, Needs you, the palette,
 * notifications): the backend's resolved title (CHAT_SPEC "Session titles"), else, from an
 * older backend, the CLI's name or a short form of the prompt.
 */
export function displayTitle(s: Titled): string {
  const resolved = s.name?.title && stripTitleTag(s.name.title.trim());
  if (resolved) return resolved;
  // A title or prompt taken from the transcript keeps the "[Design mode · …]" / "[Code mode]" header coool sent: drop it.
  const title = s.title ? stripTitleTag(s.title) : s.title;
  const prompt = s.last_prompt ? stripTitleTag(s.last_prompt) : s.last_prompt;
  const real = title && !(prompt && generic(title, s.cwd)) ? title : "";
  if (real && !promptLike(real)) return real;
  // No real name yet: the AI headline when insights are on, else a short form of the prompt.
  const headline = s.insight?.headline?.trim();
  if (headline) return shortTitle(headline, 72);
  if (real) return shortTitle(real);
  if (prompt) return shortTitle(prompt);
  return folderName(s.cwd) || "untitled";
}

/** Titles the session had before, newest first (never the current one). */
export function previousTitles(s: Titled): string[] {
  const now = displayTitle(s);
  return (s.name?.previous ?? []).filter((p) => p && p !== now);
}

/** For a row's tooltip: "was: Claude Code fast mode credits". */
export function titleWas(s: Titled): string | null {
  const p = previousTitles(s);
  return p.length ? `was: ${p.slice(0, 2).join(", ")}` : null;
}

/** A name the person gave in coool (pinned until they go back to automatic). */
export const titlePinned = (s: Titled) => s.name?.source === "manual";

/**
 * Search by an earlier name: the previous title that best matches `q`, scored a
 * little below a match on the current title, when it beats `current` (the score of
 * the current label). `score` is the fuzzy matcher (lib/fuzzy.ts).
 */
export function matchPrevious(q: string, previous: string[], current: number, score: (q: string, t: string) => number): { title: string; score: number } | null {
  if (!q) return null;
  let best: { title: string; score: number } | null = null;
  for (const p of previous) {
    const sc = score(q, p) * 0.9;
    if (sc > 0 && sc > current && (!best || sc > best.score)) best = { title: p, score: sc };
  }
  return best;
}

/** "Bash · cargo test" -> { name: "Bash", detail: "cargo test" } */
export function splitTool(text: string): { name: string; detail: string } {
  const i = text.indexOf(" · ");
  if (i < 0) return { name: text, detail: "" };
  return { name: text.slice(0, i), detail: text.slice(i + 3) };
}

/** Activity `ts` is local HH:MM:SS; map it to epoch ms (today, or yesterday if that'd be in the future). */
export function tsToMs(ts: string, now = Date.now()): number | null {
  const m = /^(\d\d):(\d\d):(\d\d)$/.exec(ts);
  if (!m) return null;
  const d = new Date(now);
  d.setHours(+m[1], +m[2], +m[3], 0);
  let t = d.getTime();
  if (t > now + 60_000) t -= 86_400_000;
  return t;
}

/** Every elapsed time in the app, live or finished: 7s, 2m 23s, 5m 0s, 1h 2m 23s (no zero padding, seconds always shown). */
export function fmtElapsed(ms: number): string {
  const s = Math.max(0, Math.floor(ms / 1000));
  if (s < 60) return `${s}s`;
  const m = Math.floor(s / 60);
  if (m < 60) return `${m}m ${s % 60}s`;
  return `${Math.floor(m / 60)}h ${m % 60}m ${s % 60}s`;
}

/** For estimated durations: coarse on purpose, never seconds. */
export function fmtApprox(ms: number): string {
  const m = Math.floor(Math.max(0, ms) / 60_000);
  if (m < 1) return "<1m";
  if (m < 60) return `~${m}m`;
  return `~${Math.floor(m / 60)}h${m % 60 >= 30 ? "+" : ""}`;
}

export function clockTime(ms: number): string {
  const d = new Date(ms);
  return d.toTimeString().slice(0, 8);
}

export function isThinking(current: string | null | undefined): boolean {
  return !!current && /^thinking/i.test(current);
}

/** For tight spots: "~/code/app/src/components/Sidebar.tsx" -> "components/Sidebar.tsx". Non-paths pass through. */
export function shortDetail(detail: string): string {
  if (!/^[~/]/.test(detail) || /\s/.test(detail)) return detail;
  const parts = detail.split("/").filter(Boolean);
  return parts.length <= 2 ? detail : parts.slice(-2).join("/");
}


/**
 * A background shell's name when the agent gave it no description: the command without its leading variable
 * assignments, with long paths cut to their file name and a wait loop named for what it waits on.
 * `F=/private/tmp/x/run.log; until grep -q done "$F"; do sleep 5; done` -> "Waiting until grep -q done run.log".
 */
export function shellTitle(command: string): string {
  let c = command.trim();
  const vars = new Map<string, string>();
  for (;;) {
    const m = /^(?:export\s+)?([A-Za-z_]\w*)=("[^"]*"|'[^']*'|[^\s;&|]*)\s*(?:;|&&)?\s*/.exec(c);
    // An assignment that is the whole command, or a prefix of one word (`A=1 cmd`), is left alone.
    if (!m || m[0].length >= c.length) break;
    vars.set(m[1], m[2].replace(/^["']|["']$/g, ""));
    c = c.slice(m[0].length);
  }
  const base = (p: string) => p.replace(/\/+$/, "").split("/").pop() || p;
  c = c
    .replace(/"?\$\{?([A-Za-z_]\w*)\}?"?/g, (all, name: string) => (vars.has(name) ? base(vars.get(name)!) : all))
    .replace(/(?:~|\.{0,2})?\/(?:[^\s/"';|&]+\/){2,}([^\s/"';|&]+)/g, "$1")
    .replace(/\s+/g, " ");
  const wait = /^(until|while)\s+(.+?)\s*;\s*do\b/.exec(c);
  if (wait) return `Waiting ${wait[1]} ${wait[2].replace(/^\[\s*(.*?)\s*\]$/, "$1")}`;
  return c || command.trim();
}

/**
 * A word for "the model is thinking", in the spirit of the CLIs' own spinners. One word per
 * thinking stretch: pass something stable for that stretch (its start time, the session's
 * last update) so the word does not change while it lasts.
 */
const THINKING_WORDS = [
  "Thinking", "Pondering", "Musing", "Architecting", "Brewing", "Mulling", "Sketching", "Plotting", "Untangling", "Weighing",
  "Noodling", "Composing", "Mapping", "Distilling", "Tinkering", "Conjuring", "Scheming", "Reasoning", "Percolating", "Simmering",
  "Wrangling", "Chiselling", "Assembling", "Puzzling", "Ruminating", "Deliberating", "Charting", "Forging", "Crafting", "Deciphering",
  "Marinating", "Contemplating", "Orchestrating", "Sifting", "Calibrating", "Whittling",
];
export function thinkingWord(seed: number | string | null | undefined): string {
  const str = String(seed ?? 0);
  let h = 2166136261;
  for (let i = 0; i < str.length; i++) h = Math.imul(h ^ str.charCodeAt(i), 16777619);
  return THINKING_WORDS[(h >>> 0) % THINKING_WORDS.length];
}

/**
 * The n-th word of a thinking stretch: n = 0 is `first` (default `thinkingWord(seed)`), later ones
 * are seeded by the stretch and never repeat the one before. Deterministic, so two views of the
 * same stretch show the same word at the same moment.
 */
export function thinkingWordAt(seed: number | string | null | undefined, n: number, words: readonly string[] = THINKING_WORDS): string {
  const pick = (key: string) => {
    let h = 2166136261;
    for (let i = 0; i < key.length; i++) h = Math.imul(h ^ key.charCodeAt(i), 16777619);
    return words[(h >>> 0) % words.length];
  };
  let w = pick(String(seed ?? 0));
  if (words.length < 2) return w;
  for (let i = 1; i <= n; i++) {
    let next = pick(`${seed}:${i}`);
    for (let k = 1; next === w; k++) next = pick(`${seed}:${i}:${k}`);
    w = next;
  }
  return w;
}

/** The live-timer name for the same formatter. */
export const fmtClock = fmtElapsed;

/** How long a thinking word stays before the next one sweeps in. The one place to tune the cadence. */
export const THINKING_WORD_MS = 8000;
