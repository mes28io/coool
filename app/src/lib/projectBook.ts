// The project book (APP_SPEC "Project book"), the pure part: what a project knows about the person (decisions), the
// queue of finished work waiting for the main branch (landing), the map of what a user can do (features) and its
// checked rules. Read by app/src-tauri/src/projectbook.rs from the project's `.coool/` folder; node tests this file.

export type DecisionKind = "principle" | "never" | "goal" | "evidence";
export interface Decision {
  id: string;
  kind: DecisionKind;
  rule: string;
  why?: string;
  said?: string;
  date?: string;
  source: "interview" | "answer" | "edited";
  /** Why agents aren't given it (it reads as an instruction). */
  flag?: string;
}
export interface LandEntry {
  branch: string;
  commit: string;
  summary: string;
  chat_id: string;
}
export type LandStep =
  | { step: "idle" }
  | { step: "queued"; entry: LandEntry }
  | { step: "merging"; entries: LandEntry[] }
  | { step: "checking"; entries: LandEntry[]; commit: string }
  | { step: "landed"; entries: LandEntry[]; commit: string; flaky: boolean }
  | { step: "sent_back"; entry: LandEntry; reason: string; files: string[] }
  | { step: "blocked"; commit: string; reason: string; files: string[] }
  | { step: "paused"; reason: string };
export type LandResult = LandStep & { at_ms: number };
export interface Landing {
  branch: string | null;
  checks: string[];
  /** The person approved the checks (Settings > Git & worktrees). */
  approved: boolean;
  /** Why nothing can land: coool.json can't be used, or the queue can't be read. */
  error: string | null;
  queue: LandEntry[];
  current: LandStep;
  results: LandResult[];
}
export type AreaState = "checked" | "stale" | "failed" | "never";
export interface FeatureArea {
  area: string;
  title: string;
  device: "browser" | "iphone" | "mac" | "none";
  steps: number;
  state: AreaState;
}
export interface BookRule {
  id: string;
  rule: string;
  why: string;
}
export interface ProjectBook {
  /** The main checkout; null outside a git repository (landing needs one, the rest works). */
  root: string | null;
  decisions: Decision[];
  /** Files that couldn't be read whole, in words. */
  problems: string[];
  landing: Landing | null;
  areas: FeatureArea[];
  rules: BookRule[];
  /** Rules that no longer catch their own bad sample, or can't be read. */
  broken: { id: string; why: string }[];
}

export type BookTab = "taste" | "landing" | "features" | "rules";
/** What a tile says: a number or a word, then the rest; `tone` colours the first part. */
export interface Tile {
  tab: BookTab;
  title: string;
  head: string;
  rest: string;
  tone: "plain" | "needs" | "busy" | "bad" | "quiet";
}

const n = (count: number, one: string, many = `${one}s`) => `${count} ${count === 1 ? one : many}`;

function landingTile(l: Landing | null): Omit<Tile, "tab" | "title"> {
  if (!l) return { head: "Needs git", rest: "to add finished work for you", tone: "quiet" };
  if (l.error) return { head: "Can't start", rest: "open to see why", tone: "bad" };
  if (!l.checks.length) return { head: "Not set up", rest: "say what must pass first", tone: "quiet" };
  if (!l.approved) return { head: "Waiting for your OK", rest: "to run its checks", tone: "needs" };
  const c = l.current;
  if (c.step === "blocked") return { head: "Stuck", rest: "your folder is in the way", tone: "needs" };
  if (c.step === "paused" && l.queue.length) return { head: "Paused", rest: `${l.queue.length} waiting`, tone: "needs" };
  if (c.step === "checking") return c.entries.length ? { head: `Testing ${n(c.entries.length, "change")}`, rest: more(l, c.entries.length), tone: "busy" } : { head: `Testing ${l.branch ?? "main"} itself`, rest: `${l.queue.length} waiting`, tone: "busy" };
  if (c.step === "merging") return { head: `Merging ${n(c.entries.length, "change")}`, rest: more(l, c.entries.length), tone: "busy" };
  if (l.queue.length) return { head: `${l.queue.length} waiting`, rest: "in the queue", tone: "plain" };
  const last = l.results.at(-1);
  if (last?.step === "sent_back") return { head: "1 sent back", rest: last.entry.summary, tone: "bad" };
  if (last?.step === "landed") return { head: "All in", rest: last.entries.map((e) => e.summary).join(", "), tone: "plain" };
  return { head: "Ready", rest: "nothing is waiting", tone: "plain" };
}
const more = (l: Landing, doing: number) => (l.queue.length > doing ? `${l.queue.length - doing} more waiting` : `then into ${l.branch ?? "main"}`);

/** Why work came back, in one plain sentence (the agent gets the whole output). */
export function whyBack(reason: string, files: string[]): string {
  if (files.length) return "Its changes couldn't be combined with the other work by themselves.";
  const first = reason.split("\n")[0].replaceAll("`", "").trim();
  if (/breaks this project's rules/.test(first)) return "It breaks a house rule.";
  const m = /^(.+) exited (?:\d+|on a signal)$/.exec(first);
  return m ? `This check failed: ${m[1]}` : first;
}

/** Areas in the order they need someone: broken, changed since the last look, never looked at, fine. */
export function byNeed(areas: FeatureArea[]): FeatureArea[] {
  const rank: Record<AreaState, number> = { failed: 0, stale: 1, never: 2, checked: 3 };
  return areas.map((a, i) => [a, i] as const).sort(([a, i], [b, j]) => rank[a.state] - rank[b.state] || i - j).map(([a]) => a);
}

/** The four tiles on Home. */
export function tiles(b: ProjectBook): Tile[] {
  const never = b.decisions.filter((d) => d.kind === "never" && !d.flag).length;
  const flagged = b.decisions.filter((d) => d.flag).length;
  const taste: Omit<Tile, "tab" | "title"> = flagged
    ? { head: `${flagged} to look at`, rest: "held back from agents", tone: "needs" }
    : b.decisions.length
      ? { head: n(b.decisions.length, "decision"), rest: never ? `${never} never` : "agents check before asking", tone: "plain" }
      : { head: "Nothing yet", rest: "answer a few questions once", tone: "quiet" };
  const failed = b.areas.filter((a) => a.state === "failed").length;
  const open = b.areas.filter((a) => a.state === "stale" || a.state === "never").length;
  const unread = b.problems.filter((p) => p.startsWith("The map")).length;
  const map: Omit<Tile, "tab" | "title"> = unread
    ? { head: "Can't read it all", rest: "open to see why", tone: "bad" }
    : !b.areas.length
    ? { head: "No map yet", rest: "so nobody clicks through it", tone: "quiet" }
    : failed
      ? { head: `${failed} broken`, rest: `of ${n(b.areas.length, "area")}`, tone: "bad" }
      : open
        ? { head: `${open} to check`, rest: `of ${n(b.areas.length, "area")}`, tone: "plain" }
        : { head: "All checked", rest: n(b.areas.length, "area"), tone: "plain" };
  const rules: Omit<Tile, "tab" | "title"> = b.broken.length
    ? { head: `${b.broken.length} stopped working`, rest: `of ${n(b.rules.length + b.broken.length, "rule")}`, tone: "bad" }
    : b.rules.length
      ? { head: n(b.rules.length, "rule"), rest: "checked after every turn", tone: "plain" }
      : { head: "None yet", rest: "correct an agent twice and it adds one", tone: "quiet" };
  return [
    { tab: "taste", title: "Your taste", ...taste },
    { tab: "landing", title: "Landing", ...landingTile(b.landing) },
    { tab: "features", title: "What it can do", ...map },
    { tab: "rules", title: "House rules", ...rules },
  ];
}

export const GROUPS: { kind: DecisionKind; title: string; hint: string }[] = [
  { kind: "never", title: "Never", hint: "What must not happen, whatever the reason" },
  { kind: "goal", title: "Goals", hint: "Most important first" },
  { kind: "principle", title: "Taste", hint: "Which way to go when two good things pull apart" },
  { kind: "evidence", title: "Proof", hint: "What convinces you something works" },
];

/** What the buttons ask an agent to do, in the person's voice (the prompt of a new session, theirs to change). */
export const ASKS = {
  interview: "Interview me about how I want this project decided: my taste, my goals and what must never happen. Use decisions_interview, ask me a few questions at a time, and show me the list before you store it.",
  landing: "Set up landing for this project: find the commands that prove a change is safe (tests, type checks, a build), run them once to see that they pass, and write them as land.checks in coool.json with the main branch as land.branch. Then tell me to approve them in Settings > Git & worktrees.",
  map: "Make this project's feature map: list everything a user can do in the app, area by area, with the steps and what usually looks fine but is broken, using feature_write. Then click through each area and record what you really saw.",
  check: "Click through every area of the feature map that is not checked, as a user would, and record what you really saw with features_record. Fix what is broken.",
  rules: "Read this project's docs, comments and past corrections for rules that matching text can prove, and add the ones that are really stated with rule_add, each with a sample it must catch.",
} as const;
