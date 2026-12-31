// The project book (APP_SPEC "Project book"): what this project knows about the person and how finished work gets in.
// Four tiles on Home, each opening its page of the book in a sheet. The words are in lib/projectBook.ts.
import { AnimatePresence, motion } from "motion/react";
import { useEffect, useState, type ReactNode } from "react";
import { api } from "../lib/backend";
import { ago, folderName } from "../lib/format";
import { useMotion } from "../lib/motion";
import { ASKS, byNeed, GROUPS, tiles, whyBack, type AreaState, type BookTab, type Decision, type DecisionKind, type LandEntry, type Landing, type LandResult, type ProjectBook } from "../lib/projectBook";
import { putBook, useProjectBook } from "../lib/useProjectBook";
import { useStore } from "../store";
import { CellMark } from "./CellMark";
import { IBranch, ICheck, IClose, IGlobe, IList, IMac, IPencil, IPhone, IPlus, IPointer, IReturn, IStar } from "./icons";
import { Button, cx, IconButton } from "./primitives";

const ICON: Record<BookTab, typeof IStar> = { taste: IStar, landing: IBranch, features: IPointer, rules: IList };
const TONE = { plain: "text-fg", quiet: "text-dim", busy: "text-running-text", needs: "text-needs-text", bad: "text-err" } as const;

/** Home's row: how the project stands, in four short sentences. */
export function BookTiles({ project }: { project: string }) {
  const entry = useProjectBook(project);
  const setSheet = useStore((s) => s.setSheet);
  if (!entry?.book) return <div className="mb-4 h-[76px]" aria-hidden />;
  return (
    <div className="mb-4 grid grid-cols-2 gap-3 @[760px]:grid-cols-4" data-book-tiles>
      {tiles(entry.book).map((t) => {
        const I = ICON[t.tab];
        return (
          <button
            key={t.tab}
            type="button"
            data-book-tile={t.tab}
            onClick={() => setSheet({ kind: "book", project, tab: t.tab })}
            title={`${t.title}: ${t.head}, ${t.rest}`}
            className="group flex h-[76px] min-w-0 flex-col justify-center rounded-[20px] bg-[var(--well)] px-4 text-left transition-[background-color,transform] duration-200 hover:bg-hover active:scale-[0.985]"
          >
            <span className="flex items-center gap-2 text-small text-dim">
              <I size={14} className="shrink-0" />
              <span className="truncate">{t.title}</span>
            </span>
            <span className="mt-1 flex min-w-0 items-baseline gap-1.5 text-base">
              <span className={cx("shrink-0 font-medium", TONE[t.tone])}>{t.head}</span>
              <span className="min-w-0 truncate text-small text-faint">{t.rest}</span>
            </span>
          </button>
        );
      })}
    </div>
  );
}

const TITLES: Record<BookTab, { title: string; lead: string }> = {
  taste: { title: "Your taste", lead: "What agents look up here before they ask you." },
  landing: { title: "Landing", lead: "Finished work goes in one way: tested together, a few changes at a time." },
  features: { title: "What it can do", lead: "Everything a person can do in this app. Agents click through what they touched." },
  rules: { title: "House rules", lead: "Rules checked by a test after every turn, so nobody has to remember them." },
};

export function BookSheet({ project, tab: first, close }: { project: string; tab: BookTab; close: () => void }) {
  const [tab, setTab] = useState<BookTab>(first);
  const entry = useProjectBook(project);
  const reduce = useMotion().reduce;
  const book = entry?.book ?? null;
  const setSheet = useStore((s) => s.setSheet);
  const ask = (prompt: string) => setSheet({ kind: "new", cwd: project, prompt });
  const act = async (f: () => Promise<ProjectBook>) => {
    try {
      putBook(project, await f());
      return true;
    } catch (e) {
      useStore.getState().toast(String(e instanceof Error ? e.message : e), "error");
      return false;
    }
  };
  // Nothing in the sheet has the keyboard when it opens. (An open edit field takes its own Escape.)
  useEffect(() => {
    const k = (e: KeyboardEvent) => e.key === "Escape" && close();
    window.addEventListener("keydown", k);
    return () => window.removeEventListener("keydown", k);
  }, [close]);
  const byTab = book ? new Map(tiles(book).map((t) => [t.tab, t])) : null;
  return (
    <div className="flex h-full min-h-0" data-book={tab}>
      <nav className="flex w-[232px] shrink-0 flex-col gap-0.5 bg-[var(--well)] p-3" aria-label="Project book">
        <div className="mb-3 flex items-center gap-2.5 px-2 pt-2">
          <CellMark project={project} size={30} />
          <span className="min-w-0 truncate text-title font-semibold tracking-[-0.01em]">{folderName(project)}</span>
        </div>
        {(Object.keys(TITLES) as BookTab[]).map((k) => {
          const I = ICON[k];
          const t = byTab?.get(k);
          return (
            <button key={k} type="button" aria-current={tab === k || undefined} onClick={() => setTab(k)} data-book-tab={k} className={cx("flex items-start gap-2.5 rounded-[12px] px-2.5 py-2 text-left transition-colors duration-150", tab === k ? "bg-hover" : "hover:bg-hover/50")}>
              <I size={16} className={cx("mt-[2px] shrink-0", tab === k ? "text-fg" : "text-dim")} />
              <span className="min-w-0">
                <span className="block text-base font-medium">{TITLES[k].title}</span>
                <span className={cx("block truncate text-small", !t || t.tone === "plain" || t.tone === "quiet" ? "text-faint" : TONE[t.tone])}>{t?.head ?? "…"}</span>
              </span>
            </button>
          );
        })}
      </nav>
      <div className="flex min-w-0 flex-1 flex-col">
        <header className="flex items-start gap-3 px-7 pb-4 pt-6">
          <div className="min-w-0 flex-1">
            <h2 className="text-[calc(20px*var(--text-scale,1))] font-semibold leading-tight tracking-[-0.015em]">{TITLES[tab].title}</h2>
            <p className="mt-1 text-base text-dim">{TITLES[tab].lead}</p>
          </div>
          <IconButton title="Close" onClick={close}>
            <IClose size={14} />
          </IconButton>
        </header>
        <div className="min-h-0 flex-1 overflow-y-auto px-7 pb-7">
          {entry?.error && <Line tone="bad">Couldn’t read this project’s book: {entry.error}</Line>}
          {book && (
            <AnimatePresence mode="wait" initial={false}>
              <motion.div key={tab} initial={reduce ? false : { opacity: 0, y: 6 }} animate={{ opacity: 1, y: 0 }} exit={reduce ? undefined : { opacity: 0, transition: { duration: 0.08 } }} transition={{ duration: 0.2 }}>
                {tab === "taste" && <Taste book={book} project={project} act={act} ask={ask} />}
                {tab === "landing" && <LandingPage l={book.landing} project={project} act={act} ask={ask} close={close} />}
                {tab === "features" && <Features book={book} ask={ask} />}
                {tab === "rules" && <Rules book={book} project={project} act={act} ask={ask} />}
              </motion.div>
            </AnimatePresence>
          )}
        </div>
      </div>
    </div>
  );
}

type Act = (f: () => Promise<ProjectBook>) => Promise<boolean>;
type Ask = (prompt: string) => void;

function Line({ children, tone = "quiet" }: { children: ReactNode; tone?: keyof typeof TONE }) {
  return <p className={cx("mb-3 text-small leading-relaxed", TONE[tone])}>{children}</p>;
}

/** An empty page: what it is for, and the one thing to do. */
function Invite({ project, title, body, action, onAction }: { project: string; title: string; body: string; action: string; onAction: () => void }) {
  return (
    <div className="flex flex-col items-start gap-4 rounded-[20px] bg-[var(--well)] p-6" data-book-invite>
      <CellMark project={project} size={44} />
      <div>
        <div className="text-title font-semibold tracking-[-0.01em]">{title}</div>
        <p className="mt-1 max-w-[46ch] text-base leading-relaxed text-dim">{body}</p>
      </div>
      <Button variant="primary" onClick={onAction}>
        {action}
      </Button>
    </div>
  );
}

const field = "w-full rounded-[10px] bg-[var(--well)] px-3 py-2 text-base text-fg outline-none placeholder:text-faint focus-visible:ring-1 focus-visible:ring-[var(--dim)]";

function EditDecision({ d, kind, save, cancel }: { d?: Decision; kind: DecisionKind; save: (rule: string, why: string | null) => Promise<boolean>; cancel: () => void }) {
  const [rule, setRule] = useState(d?.rule ?? "");
  const [why, setWhy] = useState(d?.why ?? "");
  const [busy, setBusy] = useState(false);
  const go = async () => {
    if (!rule.trim() || busy) return;
    setBusy(true);
    if (await save(rule.trim(), why.trim() || null)) cancel();
    else setBusy(false);
  };
  return (
    <form
      className="flex flex-col gap-2 py-2"
      data-book-edit={d?.id ?? "new"}
      onSubmit={(e) => {
        e.preventDefault();
        void go();
      }}
      onKeyDown={(e) => {
        if (e.key !== "Escape") return;
        e.stopPropagation();
        cancel();
      }}
    >
      <input autoFocus className={field} value={rule} maxLength={300} placeholder={kind === "never" ? "Never …" : "One short sentence"} aria-label="The decision" onChange={(e) => setRule(e.target.value)} />
      <input className={field} value={why} maxLength={500} placeholder={kind === "goal" ? "How you will know (optional)" : "Why (optional)"} aria-label="Why" onChange={(e) => setWhy(e.target.value)} />
      <div className="flex gap-2">
        <Button type="submit" variant="primary" disabled={busy || !rule.trim()}>
          Save
        </Button>
        <Button onClick={cancel}>Cancel</Button>
      </div>
    </form>
  );
}

function Taste({ book, project, act, ask }: { book: ProjectBook; project: string; act: Act; ask: Ask }) {
  const [edit, setEdit] = useState<string | null>(null);
  const own = book.problems.filter((p) => !p.startsWith(MAP) && !p.startsWith(RULES));
  if (!book.decisions.length && edit === null)
    return (
      <>
        <Problems of={own} />
        <Invite project={project} title="Tell it once" body="An agent asks you up to twelve plain questions about what you like, what matters most and what must never happen. After that, agents look here first and ask you less." action="Interview me" onAction={() => ask(ASKS.interview)} />
        <div className="mt-3">
          <Button onClick={() => setEdit("new:principle")}>Or write one yourself</Button>
        </div>
      </>
    );
  const save = (id: string | null, kind: DecisionKind) => (rule: string, why: string | null) => act(() => api().decisionSave(project, { id, kind, rule, why }));
  return (
    <>
      <Problems of={own} />
      {GROUPS.map((g) => {
        const list = book.decisions.filter((d) => d.kind === g.kind);
        const adding = edit === `new:${g.kind}`;
        return (
          <section key={g.kind} className="mb-6" data-book-group={g.kind}>
            <div className="mb-1 flex items-center gap-2">
              <h3 className="text-base font-semibold">{g.title}</h3>
              <span className="min-w-0 truncate text-small text-faint">{g.hint}</span>
              <IconButton title={`Add to ${g.title}`} className="ml-auto" onClick={() => setEdit(`new:${g.kind}`)}>
                <IPlus size={13} />
              </IconButton>
            </div>
            {list.map((d, i) =>
              edit === d.id ? (
                <EditDecision key={d.id} d={d} kind={g.kind} save={save(d.id, g.kind)} cancel={() => setEdit(null)} />
              ) : (
                <div key={d.id} className="group -mx-2.5 flex items-start gap-3 rounded-[12px] px-2.5 py-2 transition-colors duration-150 hover:bg-hover" data-book-decision={d.id}>
                  <span className="w-[14px] shrink-0 pt-px text-small text-faint tnum">{g.kind === "goal" ? i + 1 : ""}</span>
                  <div className="min-w-0 flex-1">
                    <div className="text-base leading-snug text-fg">{d.rule}</div>
                    {d.why && <div className="mt-0.5 text-small leading-relaxed text-dim">{d.why}</div>}
                    {d.said && <div className="mt-0.5 text-small leading-relaxed text-faint">You said: “{d.said}”</div>}
                    {d.flag && <div className="mt-0.5 text-small text-needs-text">Agents don’t get this one: it {d.flag}. Reword it as something you prefer, or remove it.</div>}
                  </div>
                  <span className="flex shrink-0 opacity-0 transition-opacity duration-150 focus-within:opacity-100 group-hover:opacity-100">
                    <IconButton title="Edit" onClick={() => setEdit(d.id)}>
                      <IPencil size={13} />
                    </IconButton>
                    <IconButton title="Remove" onClick={() => void act(() => api().decisionRetire(project, d.id))}>
                      <IClose size={12} />
                    </IconButton>
                  </span>
                </div>
              ),
            )}
            {adding && <EditDecision kind={g.kind} save={save(null, g.kind)} cancel={() => setEdit(null)} />}
            {!list.length && !adding && <Line>Nothing yet.</Line>}
          </section>
        );
      })}
      <Button variant="outline" onClick={() => ask(ASKS.interview)}>
        Ask me what’s missing
      </Button>
    </>
  );
}

function QueueRow({ e, state, onRemove }: { e: LandEntry; state?: string; onRemove?: () => void }) {
  return (
    <div className="group flex min-h-[44px] items-center gap-3 py-1.5" data-land-entry={e.branch}>
      <span className={cx("size-[7px] shrink-0 rounded-full", state ? "breathe bg-[var(--status-running)]" : "bg-[var(--dim)] opacity-40")} />
      <div className="min-w-0 flex-1">
        <div className="truncate text-base text-fg">{e.summary}</div>
        <div className="truncate font-mono text-mono-small text-faint">{e.branch}</div>
      </div>
      {state ? (
        <span className="shrink-0 text-small text-running-text">{state}</span>
      ) : (
        onRemove && (
          <IconButton title="Take out of the queue" className="opacity-0 transition-opacity duration-150 focus-visible:opacity-100 group-hover:opacity-100" onClick={onRemove}>
            <IClose size={12} />
          </IconButton>
        )
      )}
    </div>
  );
}

function ResultRow({ r }: { r: LandResult }) {
  const landed = r.step === "landed";
  if (!landed && r.step !== "sent_back") return null;
  const title = landed ? r.entries.map((e) => e.summary).join(", ") : r.entry.summary;
  return (
    <div className="flex items-start gap-3 py-2" data-land-result={r.step}>
      {landed ? <ICheck size={14} className="mt-[3px] shrink-0 text-[var(--status-waiting)]" /> : <IReturn size={14} className="mt-[3px] shrink-0 text-err" />}
      <div className="min-w-0 flex-1">
        <div className="text-base leading-snug text-fg">{title}</div>
        <div className="mt-0.5 whitespace-pre-line break-words text-small leading-relaxed text-dim">
          {landed ? (r.flaky ? "Added. A check failed once and passed the second time." : "Added.") : `It didn’t go in. ${whyBack(r.reason, r.files)}`}
          {!landed && r.files.length > 0 && <span className="block font-mono text-mono-small text-faint">{r.files.slice(0, 6).join(", ")}</span>}
        </div>
      </div>
      <span className="shrink-0 text-small text-faint tnum">{ago(r.at_ms)}</span>
    </div>
  );
}

function LandingPage({ l, project, act, ask, close }: { l: Landing | null; project: string; act: Act; ask: Ask; close: () => void }) {
  if (!l) return <Line>This folder isn’t a git repository, so there is no main branch to add work to.</Line>;
  const settings = () => {
    close();
    useStore.getState().openSettings("git");
  };
  if (l.error)
    return (
      <>
        <Line tone="bad">Nothing can go in right now: {l.error}</Line>
        <Button variant="outline" onClick={() => ask(`Nothing can land in this project. coool says: ${l.error} Find out why (its settings are coool.json at the top of the project) and fix it.`)}>
          Have an agent fix it
        </Button>
      </>
    );
  if (!l.checks.length) return <Invite project={project} title="One door into the main branch" body="Agents work side by side in their own copies. When one is done, coool puts its work together with the newest main branch, runs your tests on exactly that, and adds it only if they pass. First it needs to know which tests." action="Set it up" onAction={() => ask(ASKS.landing)} />;
  const c = l.current;
  const doing = new Set(c.step === "checking" || c.step === "merging" ? c.entries.map((e) => e.branch) : []);
  const stuck = c.step === "blocked" || (c.step === "paused" && l.queue.length > 0) ? c : null;
  return (
    <>
      {!l.approved && (
        <div className="mb-5 rounded-[16px] bg-[var(--well)] p-4" data-land-approve>
          <div className="text-base font-medium text-needs-text">The checks wait for your OK</div>
          <p className="mb-3 mt-1 text-small leading-relaxed text-dim">coool runs them walled off from your files and logins. Nothing lands until you approve them.</p>
          <Button variant="primary" onClick={settings}>
            Review and approve
          </Button>
        </div>
      )}
      {stuck && (
        <div className="mb-5 rounded-[16px] bg-[var(--well)] p-4" data-land-stuck={stuck.step}>
          <div className="text-base font-medium text-needs-text">{stuck.step === "blocked" ? "Tested and ready, but your folder is in the way" : "Paused"}</div>
          <p className="mt-1 whitespace-pre-line break-words text-small leading-relaxed text-dim">{stuck.reason}</p>
          {stuck.step === "blocked" && stuck.files.length > 0 && <p className="mt-1 break-words font-mono text-mono-small text-faint">{stuck.files.slice(0, 8).join(", ")}</p>}
          <Button variant="outline" className="mt-3" onClick={() => void act(() => api().landNow(project))}>
            Try again
          </Button>
        </div>
      )}
      <h3 className="text-base font-semibold">{l.queue.length ? "In the queue" : "Nothing is waiting"}</h3>
      {l.queue.length ? (
        <div className="mb-6 mt-1">
          {l.queue.map((e) => (
            <QueueRow key={e.branch} e={e} state={doing.has(e.branch) ? (c.step === "merging" ? "Merging" : "Testing") : undefined} onRemove={() => void act(() => api().landRemove(project, e.branch))} />
          ))}
        </div>
      ) : (
        <p className="mb-6 mt-1 text-small leading-relaxed text-dim">Agents hand in their work here when it’s finished.</p>
      )}
      {l.results.length > 0 && (
        <>
          <h3 className="text-base font-semibold">Lately</h3>
          <div className="mb-6 mt-1">
            {[...l.results].reverse().map((r, i) => (
              <ResultRow key={`${r.at_ms}:${i}`} r={r} />
            ))}
          </div>
        </>
      )}
      <h3 className="text-base font-semibold">Must pass first</h3>
      <div className="mt-2 flex flex-col gap-1">
        {l.checks.map((k, i) => (
          <code key={i} className="break-words rounded-[8px] bg-[var(--well)] px-2.5 py-1.5 font-mono text-mono-small text-dim">
            {k}
          </code>
        ))}
      </div>
      <p className="mt-2 text-small text-faint">
        Into <span className="font-mono text-mono-small">{l.branch ?? "main"}</span>. coool never pushes: that stays with you.
      </p>
    </>
  );
}

const AREA: Record<AreaState, { text: string; dot: string; tone: string }> = {
  failed: { text: "Broken when last tried", dot: "bg-err", tone: "text-err" },
  stale: { text: "Changed since it was checked", dot: "bg-[var(--status-needs)]", tone: "text-dim" },
  never: { text: "Never clicked through", dot: "bg-[var(--dim)] opacity-40", tone: "text-faint" },
  checked: { text: "Checked as it is now", dot: "bg-[var(--status-waiting)]", tone: "text-dim" },
};
const DEVICE = { browser: IGlobe, iphone: IPhone, mac: IMac, none: IPointer } as const;

function Problems({ of }: { of: string[] }) {
  return of.map((p) => (
    <Line key={p} tone="bad">
      {p}
    </Line>
  ));
}
const MAP = "The map";
const RULES = "The house rules";

function Features({ book, ask }: { book: ProjectBook; ask: Ask }) {
  const unread = book.problems.filter((p) => p.startsWith(MAP));
  if (!book.areas.length && !unread.length) return <Invite project={book.root ?? ""} title="Nobody clicks through it yet" body="An agent lists everything a person can do in this app, step by step, with the ways it can look fine and still be broken. After each change, agents try the parts they touched like a person would." action="Make the map" onAction={() => ask(ASKS.map)} />;
  const open = book.areas.some((a) => a.state !== "checked");
  return (
    <>
      <Problems of={unread} />
      <div className="mb-5">
        {byNeed(book.areas).map((a) => {
          const D = DEVICE[a.device] ?? IPointer;
          const s = AREA[a.state];
          return (
            <div key={a.area} className="flex min-h-[44px] items-center gap-3" data-book-area={a.area} data-state={a.state}>
              <span className={cx("size-[7px] shrink-0 rounded-full", s.dot)} />
              <span className="min-w-0 flex-1 truncate text-base text-fg">{a.title}</span>
              <span className={cx("shrink-0 text-small", s.tone)}>{s.text}</span>
              <span className="w-[58px] shrink-0 text-right text-small text-faint tnum">{a.steps === 1 ? "1 step" : `${a.steps} steps`}</span>
              <D size={14} className="shrink-0 text-dim" />
            </div>
          );
        })}
      </div>
      {open && (
        <Button variant="outline" onClick={() => ask(ASKS.check)}>
          Have an agent click through them
        </Button>
      )}
    </>
  );
}

function Rules({ book, project, act, ask }: { book: ProjectBook; project: string; act: Act; ask: Ask }) {
  const unread = book.problems.filter((p) => p.startsWith(RULES));
  if (!book.rules.length && !book.broken.length && !unread.length) return <Invite project={project} title="Say it once, keep it for good" body="When you correct an agent twice about the same thing, it writes a small test for it here. The test runs after every turn, and an agent that breaks the rule is sent back to fix it." action="Find the rules you already have" onAction={() => ask(ASKS.rules)} />;
  const retire = (id: string) => void act(() => api().ruleRetire(project, id));
  return (
    <>
      <Problems of={unread} />
      {book.broken.map((r) => (
        <div key={r.id} className="mb-2 flex items-start gap-3 py-2" data-book-rule={r.id} data-broken>
          <span className="mt-[7px] size-[7px] shrink-0 rounded-full bg-err" />
          <div className="min-w-0 flex-1">
            <div className="font-mono text-mono-base text-fg">{r.id}</div>
            <div className="mt-0.5 break-words text-small leading-relaxed text-err">Not working: {r.why}</div>
          </div>
        </div>
      ))}
      {book.rules.map((r) => (
        <div key={r.id} className="group -mx-2.5 flex items-start gap-3 rounded-[12px] px-2.5 py-2 transition-colors duration-150 hover:bg-hover" data-book-rule={r.id}>
          <ICheck size={14} className="mt-[3px] shrink-0 text-[var(--status-waiting)]" />
          <div className="min-w-0 flex-1">
            <div className="text-base leading-snug text-fg">{r.rule}</div>
            <div className="mt-0.5 text-small leading-relaxed text-dim">{r.why}</div>
          </div>
          <IconButton title="Stop this rule" className="opacity-0 transition-opacity duration-150 focus-visible:opacity-100 group-hover:opacity-100" onClick={() => retire(r.id)}>
            <IClose size={12} />
          </IconButton>
        </div>
      ))}
    </>
  );
}
