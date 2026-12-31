// The project book in the browser mock: one full project, the rest new. Changes stay for the page's life.
import type { Decision, LandEntry, ProjectBook } from "./projectBook";

const wait = (ms: number) => new Promise((r) => setTimeout(r, ms));
const e = (branch: string, summary: string): LandEntry => ({ branch, commit: branch.padEnd(40, "0"), summary, chat_id: "1" });
const full = (project: string): ProjectBook => {
  const q = [e("coool/rate-limits", "Rate limits follow the plan"), e("coool/search-filters", "Search remembers its filters"), e("coool/empty-states", "Empty lists say what to do")];
  const now = Date.now();
  return {
    root: project,
    problems: [],
    decisions: [
      { id: "no-popups", kind: "never", rule: "Never interrupt someone with a pop-up", why: "It's the thing I hate most in other apps", said: "no popups, ever. I close the app when I see one", date: "2026-12-31", source: "interview" },
      { id: "no-data-off-device", kind: "never", rule: "Never send personal information off the device", said: "nothing about people leaves their computer", date: "2026-12-31", source: "interview" },
      { id: "people-use-it", kind: "goal", rule: "People actually use it", why: "They come back on their own within a week", date: "2026-12-31", source: "interview" },
      { id: "never-breaks", kind: "goal", rule: "It never breaks", why: "Fewer than one problem report a week", date: "2026-12-31", source: "interview" },
      { id: "polish-first-look", kind: "principle", rule: "Polish for what people see first, speed elsewhere", said: "the first screen has to feel perfect, the rest can catch up", date: "2026-12-31", source: "interview" },
      { id: "keep-it-simple", kind: "principle", rule: "A feature only a few would use stays out", date: "2026-12-30", source: "answer" },
      { id: "try-it-myself", kind: "evidence", rule: "It works when I tried it myself", date: "2026-12-31", source: "interview" },
    ],
    landing: {
      branch: "main",
      checks: ["pnpm test", "pnpm exec tsc --noEmit"],
      approved: true,
      error: null,
      queue: q,
      current: { step: "checking", entries: q.slice(0, 2), commit: "9f3c2ab".padEnd(40, "0") },
      results: [
        { step: "landed", entries: [e("coool/dark-mode", "Dark mode for the invoice page")], commit: "4b1d9ce".padEnd(40, "0"), flaky: false, at_ms: now - 3 * 3600_000 },
        { step: "sent_back", entry: e("coool/export-csv", "Export as a spreadsheet"), reason: "A check failed: `pnpm test` exited 1", files: [], at_ms: now - 52 * 60_000 },
        { step: "landed", entries: [e("coool/webhooks", "Webhooks try again after a failure"), e("coool/dates", "Dates in the person's own format")], commit: "77e0a1f".padEnd(40, "0"), flaky: true, at_ms: now - 14 * 60_000 },
      ],
    },
    areas: [
      { area: "sign-in", title: "Sign in and sign up", device: "browser", steps: 6, state: "checked" },
      { area: "search", title: "Search", device: "browser", steps: 5, state: "stale" },
      { area: "invoices", title: "Invoices", device: "browser", steps: 8, state: "failed" },
      { area: "settings", title: "Settings", device: "browser", steps: 7, state: "checked" },
      { area: "phone", title: "The phone app", device: "iphone", steps: 9, state: "never" },
    ],
    rules: [
      { id: "no-hex-colours", rule: "Colours come from the theme, never written by hand", why: "Dark mode broke twice" },
      { id: "no-console-log", rule: "No console.log left in the app", why: "It leaked an address into a bug report" },
      { id: "dates-through-format", rule: "Dates go through formatDate", why: "Two screens showed different days" },
    ],
    broken: [],
  };
};
const books = new Map<string, ProjectBook>();

export function mockBook() {
  const get = (p: string) => {
    if (!books.has(p)) books.set(p, /atlas/.test(p) ? full(p) : { root: p, decisions: [], problems: [], landing: { branch: "main", checks: [], approved: false, error: null, queue: [], current: { step: "idle" }, results: [] }, areas: [], rules: [], broken: [] });
    return books.get(p)!;
  };
  const set = async (p: string, f: (b: ProjectBook) => Partial<ProjectBook>) => {
    await wait(120);
    const b = { ...get(p), ...f(get(p)) };
    books.set(p, b);
    return b;
  };
  return {
    async projectBook(project: string) {
      await wait(80);
      return get(project);
    },
    decisionSave: (project: string, d: { id: string | null; kind: Decision["kind"]; rule: string; why: string | null }) =>
      set(project, (b) => {
        const next: Decision = { id: d.id ?? d.rule.toLowerCase().replace(/\W+/g, "-").slice(0, 40), kind: d.kind, rule: d.rule, why: d.why ?? undefined, source: "edited" };
        return { decisions: d.id ? b.decisions.map((x) => (x.id === d.id ? { ...x, ...next } : x)) : [...b.decisions, next] };
      }),
    decisionRetire: (project: string, id: string) => set(project, (b) => ({ decisions: b.decisions.filter((d) => d.id !== id) })),
    landNow: (project: string) => set(project, () => ({})),
    landRemove: (project: string, branch: string) => set(project, (b) => (b.landing ? { landing: { ...b.landing, queue: b.landing.queue.filter((x) => x.branch !== branch) } } : {})),
    ruleRetire: (project: string, id: string) => set(project, (b) => ({ rules: b.rules.filter((r) => r.id !== id), broken: b.broken.filter((r) => r.id !== id) })),
  };
}
