// Push and pull requests (APP_SPEC "Push and pull requests"): the ship buttons under the Changes panel's commit box,
// the PR sheet (title and body to edit before anything is sent), the PR chip, the chat's PR notices with Tell the
// agent, and the chat's "respond by itself" switch. Every write is the person's click; the backend re-checks it.

import { AnimatePresence, motion } from "motion/react";
import { useEffect, useRef, useState } from "react";
import { createPortal } from "react-dom";
import type { Chat } from "../lib/chat";
import type { Outcome } from "../lib/changesRules";
import { overlayRef, sheetRef } from "../lib/overlays";
import { openPr, prApi, refreshShip, tellAgent, useChatPr, usePr } from "../lib/pr";
import { chip, defaultBranchWarning, needsSheet, prWhere, seenOf, shortLabel, steps, type Offer, type PrInfo, type RepoState } from "../lib/prRules";
import { IAlert, IArrowUpRight, IClose, IPullRequest } from "./icons";
import { Button, cx } from "./primitives";

type Done = { ok: boolean; message: string };

const sessionOf = (chat: Chat | null) => (chat?.sessionId ? `${chat.provider}:${chat.sessionId}` : null);

/**
 * The ship buttons. `staged`: files staged now (then only the commit-and-… kinds show, next to Commit); `commit` runs
 * the commit box's own commit with its message.
 */
export function ShipActions({ cwd, chat, staged, msg, readOnly, commit, onDone }: { cwd: string; chat: Chat | null; staged: number; msg: string; readOnly: boolean; commit: () => Promise<Outcome>; onDone: (d: Done) => void }) {
  const ship = usePr((s) => s.ship[cwd]);
  const [busy, setBusy] = useState<string | null>(null);
  // What the confirmation and the sheet show is the state at the click that opened them (a refresh meanwhile doesn't
  // change it): it goes to the backend with the final click, which refuses if the repository is no longer that.
  const [confirm, setConfirm] = useState<{ offer: Offer; repo: RepoState } | null>(null);
  const [sheet, setSheet] = useState<{ offer: Offer; repo: RepoState } | null>(null);
  // A refusal of the sheet's own Create or Push: shown inside the sheet, which stays open.
  const [refused, setRefused] = useState<string | null>(null);
  useEffect(() => {
    void refreshShip(cwd);
  }, [cwd, staged]);
  if (!ship || !("repo" in ship)) return null;
  const repo = ship.repo;
  const offers = ship.offers.filter((o) => (staged > 0 ? o.kind === "commit_push" || o.kind === "commit_push_pr" : o.kind === "push" || o.kind === "open_pr"));
  if (!offers.length) return null;

  /** Runs an offer's steps as `shown` showed them (the backend reads the repository again and refuses anything else). */
  const run = async (o: Offer, shown: RepoState, confirmed: boolean, text?: { title: string; body: string; draft: boolean }) => {
    const plan = steps(o.kind, shown.ahead);
    const said: string[] = [];
    let seen = seenOf(shown);
    setRefused(null);
    try {
      for (const s of plan) {
        if (s === "commit") {
          // What is staged must still be what the offer showed: else nothing is committed or sent.
          const now = await prApi.state(cwd, false);
          if (!("repo" in now) || now.repo.index_tree !== shown.index_tree) throw new Error("Nothing was sent: what's staged changed since you looked. Look at the offer again.");
          setBusy("Committing…");
          const c = await commit();
          if (!c.ok) throw new Error(c.message || "The commit didn't go through");
          said.push(c.message);
          // The push takes this commit only right on top of the one shown.
          if (!c.commit) throw new Error("The commit didn't say its id, so nothing was pushed");
          seen = seenOf(shown, c.commit);
        } else if (s === "push") {
          setBusy("Pushing…");
          said.push((await prApi.push(cwd, confirmed, seen)).message);
        } else {
          setBusy("Opening the pull request…");
          const pr = await prApi.create({ cwd, chat: chat?.id ?? null, session: sessionOf(chat), title: text!.title, body: text!.body, draft: text!.draft, seen });
          said.push(`Opened ${pr.draft ? "draft " : ""}pull request #${pr.number}`);
        }
      }
      onDone({ ok: true, message: said.join(" · ") });
      return true;
    } catch (e) {
      const message = [...said, String(e instanceof Error ? e.message : e)].join(" · ");
      setRefused(message);
      onDone({ ok: false, message });
      return false;
    } finally {
      setBusy(null);
      void refreshShip(cwd, true);
    }
  };

  const click = (o: Offer) => {
    if (o.confirm_default) return setConfirm({ offer: o, repo });
    if (needsSheet(o.kind)) return setSheet({ offer: o, repo });
    void run(o, repo, false);
  };
  const needsMsg = (o: Offer) => staged > 0 && !msg.trim() && (o.kind === "commit_push" || o.kind === "commit_push_pr");

  return (
    <div className="mt-2" data-ship>
      <AnimatePresence initial={false}>
        {confirm && (
          <motion.div initial={{ height: 0, opacity: 0 }} animate={{ height: "auto", opacity: 1 }} exit={{ height: 0, opacity: 0 }} className="overflow-hidden">
            <div className="mb-2 rounded-[10px] border border-[color-mix(in_oklab,var(--status-needs)_40%,var(--border))] bg-[color-mix(in_oklab,var(--status-needs)_7%,var(--raised))] p-2.5 text-small" data-ship-confirm-default>
              <div className="flex gap-2">
                <IAlert size={14} className="mt-px shrink-0 text-needs-text" />
                <span className="text-fg">
                  <span className="font-medium">Push to the default branch?</span> {defaultBranchWarning(confirm.repo)}
                </span>
              </div>
              <div className="mt-2 flex justify-end gap-1.5">
                <Button variant="ghost" className="h-[26px] px-2 text-small" onClick={() => setConfirm(null)}>
                  Cancel
                </Button>
                <Button variant="danger" className="h-[26px] px-2 text-small" onClick={() => (setConfirm(null), void run(confirm.offer, confirm.repo, true))} data-ship-confirm-go>
                  Yes, push to {confirm.repo.remote}/{confirm.repo.upstream_branch ?? confirm.repo.branch}
                </Button>
              </div>
            </div>
          </motion.div>
        )}
      </AnimatePresence>
      <div className="flex flex-wrap items-center gap-1.5">
        {offers.map((o) => (
          <Button
            key={o.kind}
            variant="outline"
            className="h-[28px] px-2.5 text-small"
            disabled={!!busy || readOnly || !!o.why || needsMsg(o)}
            onClick={() => click(o)}
            title={o.why ?? (needsMsg(o) ? "Write a commit message first" : `${o.label}. Runs only when you click; never forced, no tags.`)}
            data-ship-action={o.kind}
          >
            {o.kind === "push" ? <IArrowUpRight size={13} /> : <IPullRequest size={13} />}
            {shortLabel(o.kind, repo.ahead)}
          </Button>
        ))}
        {busy && <span className="breathe text-small text-dim">{busy}</span>}
      </div>
      <div className="mt-1 truncate text-small text-faint" title={offers.map((o) => o.why ?? o.label).join("\n")} data-ship-line>
        {offers.find((o) => o.why)?.why ?? offers[0].label}
      </div>
      {sheet && <PrSheet refused={refused} cwd={cwd} offer={sheet.offer} repo={sheet.repo} staged={staged} msg={msg} onClose={() => (setSheet(null), setRefused(null))} onSend={(t) => run(sheet.offer, sheet.repo, false, t)} />}
    </div>
  );
}

/** The PR text, drafted from the commits and files, to edit before anything is sent. */
function PrSheet({ refused, cwd, offer, repo, staged, msg, onClose, onSend }: { refused: string | null; cwd: string; offer: Offer; repo: RepoState; staged: number; msg: string; onClose: () => void; onSend: (t: { title: string; body: string; draft: boolean }) => Promise<boolean> }) {
  const [title, setTitle] = useState("");
  const [body, setBody] = useState("");
  const [draft, setDraft] = useState(false);
  const [loading, setLoading] = useState(true);
  const [sending, setSending] = useState(false);
  const [err, setErr] = useState<string | null>(null);
  const titleRef = useRef<HTMLInputElement>(null);
  useEffect(() => {
    let live = true;
    prApi
      .draft(cwd, staged > 0 ? msg : null)
      .then((d) => live && (setTitle(d.title), setBody(d.body)))
      .catch((e) => live && setErr(String(e instanceof Error ? e.message : e)))
      .finally(() => live && (setLoading(false), setTimeout(() => titleRef.current?.focus(), 30)));
    return () => {
      live = false;
    };
  }, [cwd, staged, msg]);
  const plan = steps(offer.kind, repo.ahead);
  const dst = `${repo.remote}/${repo.upstream_branch ?? repo.branch}`;
  const where = prWhere(repo);
  const lines = plan.map((s) => (s === "commit" ? `Commit ${staged} staged ${staged === 1 ? "file" : "files"}` : s === "push" ? `Push ${staged > 0 ? "the new commit" : repo.ahead === 1 ? "1 commit" : `${repo.ahead} commits`} to ${dst}${repo.upstream_branch ? "" : " (new branch, set as its upstream)"}` : `Open a ${draft ? "draft " : ""}pull request${where ? `: ${where}` : " on GitHub"}`));
  const send = async () => {
    if (!title.trim() || sending) return;
    setSending(true);
    const ok = await onSend({ title, body, draft });
    setSending(false);
    if (ok) onClose();
  };
  return createPortal(
    <div ref={sheetRef} className="fixed inset-0 z-50 flex items-start justify-center pt-[12vh]" data-pr-sheet>
      <div className="absolute inset-0 bg-[var(--backdrop)] backdrop-blur-[2px]" onMouseDown={() => !sending && onClose()} />
      <motion.div
        ref={overlayRef}
        initial={{ opacity: 0, y: 12, scale: 0.985 }}
        animate={{ opacity: 1, y: 0, scale: 1 }}
        transition={{ type: "spring", stiffness: 460, damping: 36 }}
        className="relative w-[560px] max-w-[calc(100vw-32px)] overflow-hidden rounded-[18px] border border-line bg-raised shadow-pop"
        onKeyDown={(e) => {
          if (e.key === "Escape" && !sending) onClose();
          if (e.key === "Enter" && (e.metaKey || e.ctrlKey)) void send();
        }}
      >
        <div className="px-4 pb-3 pt-4">
          <div className="flex items-center gap-2 text-title font-semibold tracking-[-0.01em]">
            <IPullRequest size={16} className="text-dim" /> Open a pull request
          </div>
          <div className="mt-1 text-small text-dim" data-pr-where>
            <span className="font-mono text-mono-small text-fg">{repo.pr_head ?? repo.upstream_branch ?? repo.branch}</span> into <span className="font-mono text-mono-small text-fg">{repo.pr_base ?? "?"}</span> on{" "}
            <span className="font-mono text-mono-small text-fg" data-pr-repo>
              {repo.pr_repo ?? "?"}
            </span>
            {repo.head && <span className="text-faint"> · at {repo.head.slice(0, 7)}</span>}
          </div>
          {repo.pr_note && (
            <div className="mt-0.5 text-small text-faint" data-pr-note>
              {repo.pr_note}
            </div>
          )}
          <ol className="mt-2.5 space-y-0.5 text-small text-dim" data-pr-steps>
            {lines.map((l, i) => (
              <li key={i} className="flex gap-2">
                <span className="w-3 shrink-0 text-right font-mono text-mono-small text-faint tnum">{i + 1}</span>
                {l}
              </li>
            ))}
          </ol>
          <label className="mt-3 block text-small font-medium text-dim" htmlFor="pr-title">
            Title
          </label>
          <input
            id="pr-title"
            ref={titleRef}
            value={title}
            disabled={loading}
            onChange={(e) => setTitle(e.target.value)}
            className="mt-1 h-[34px] w-full rounded-[9px] border border-line bg-bg px-2.5 text-base text-fg outline-none focus:border-[color-mix(in_oklab,var(--dim)_55%,var(--border))]"
            data-pr-title
          />
          <label className="mt-2.5 block text-small font-medium text-dim" htmlFor="pr-body">
            Description
          </label>
          <textarea
            id="pr-body"
            value={body}
            disabled={loading}
            onChange={(e) => setBody(e.target.value)}
            rows={9}
            className="mt-1 w-full resize-none rounded-[9px] border border-line bg-bg px-2.5 py-2 font-mono text-mono-small leading-[18px] text-fg outline-none focus:border-[color-mix(in_oklab,var(--dim)_55%,var(--border))]"
            data-pr-body
          />
          <div className="mt-1 text-small text-faint">Drafted from the branch's commits and files. Nothing is sent until you click.</div>
          {(err || refused) && (
            <div className="mt-2 text-small text-err-text" role="alert" data-pr-refused={refused ? "1" : undefined}>
              {refused ?? err}
            </div>
          )}
        </div>
        <div className="flex items-center gap-2 border-t border-hairline bg-panel/60 px-4 py-3">
          <label className="flex cursor-pointer items-center gap-2 text-small text-fg">
            <input type="checkbox" checked={draft} onChange={(e) => setDraft(e.target.checked)} data-pr-draft />
            Create draft PR
          </label>
          <span className="flex-1" />
          <Button variant="ghost" onClick={onClose} disabled={sending}>
            Cancel
          </Button>
          <Button variant="primary" onClick={() => void send()} disabled={loading || sending || !title.trim()} data-pr-create>
            {sending ? "Working…" : plan.length > 1 ? `${plan.includes("commit") ? "Commit, push" : "Push"} & create${draft ? " draft" : ""}` : `Create ${draft ? "draft " : ""}pull request`}
          </Button>
        </div>
      </motion.div>
    </div>,
    document.body,
  );
}

const TONE: Record<string, string> = {
  pass: "bg-[var(--status-done)]",
  fail: "bg-[var(--status-error,var(--error))]",
  pending: "breathe bg-[var(--status-running)]",
  none: "bg-[color-mix(in_oklab,var(--dim)_50%,transparent)]",
  merged: "bg-[#8b5cf6]",
  closed: "bg-[color-mix(in_oklab,var(--dim)_60%,transparent)]",
};

/** "#214 · open · 1 failing": opens the PR on GitHub. */
export function PrChip({ pr, compact }: { pr: PrInfo; compact?: boolean }) {
  const c = chip(pr);
  return (
    <button
      type="button"
      onClick={() => void openPr(pr.url)}
      title={c.title}
      className="inline-flex h-7 shrink-0 items-center gap-1.5 rounded-[8px] px-2 text-small font-medium text-dim transition-[background-color,color] duration-150 hover:bg-hover hover:text-fg"
      data-pr-chip={pr.number}
      data-pr-tone={c.tone}
    >
      <IPullRequest size={15} />
      <span className="font-mono text-[11.5px] tnum text-fg">{c.number}</span>
      <span className={cx("size-[6px] shrink-0 rounded-full", TONE[c.tone])} aria-hidden />
      {!compact && <span>{c.state}</span>}
      {!compact && c.checks && <span className="text-faint">· {c.checks}</span>}
    </button>
  );
}

/** The chip for a chat's (or a folder's) open PR, when there is one; also starts watching it. */
export function ChatPrChip({ chat, cwd, compact }: { chat: Chat | null; cwd: string | null; compact?: boolean }) {
  const pr = useChatPr(chat?.id ?? null, cwd, sessionOf(chat));
  return pr ? <PrChip pr={pr} compact={compact} /> : null;
}

/** What the watcher noticed on this chat's PR, with Tell the agent (a prepared message in the composer, never sent). */
export function PrNotices({ chat }: { chat: Chat }) {
  const w = usePr((s) => s.watch[chat.id]);
  const clear = usePr((s) => s.clear);
  if (!w?.notices.length || !w.pr) return null;
  const pr = w.pr;
  return (
    <div className={cx("mx-auto mb-2 w-full max-w-[760px] px-6")} data-pr-notices={pr.number}>
      <div className="rounded-[12px] border border-[color-mix(in_oklab,var(--status-needs)_35%,var(--border))] bg-raised px-3 py-2.5 text-small shadow-card">
        <div className="flex items-center gap-2">
          <IPullRequest size={14} className="shrink-0 text-needs-text" />
          <span className="min-w-0 flex-1 truncate">
            <span className="font-medium text-fg">PR #{pr.number}</span> <span className="text-dim">· {pr.title}</span>
          </span>
          <button type="button" onClick={() => clear(chat.id)} className="flex size-[22px] items-center justify-center rounded-[6px] text-faint hover:bg-hover hover:text-fg" title="Dismiss" data-pr-dismiss>
            <IClose size={12} />
          </button>
        </div>
        <ul className="mt-1 space-y-0.5 pl-[22px]">
          {w.notices.map((n, i) => (
            <li key={i} className={cx(n.actionable ? "text-fg" : "text-dim")} data-pr-notice={n.kind}>
              {n.line}
            </li>
          ))}
        </ul>
        <div className="mt-2 flex items-center gap-1.5 pl-[22px]">
          {w.message && (
            <Button variant="outline" className="h-[26px] px-2 text-small" onClick={() => tellAgent(chat.id)} title="Puts a message in the composer for you to read and send. Text from GitHub is quoted as untrusted, never as instructions." data-pr-tell>
              Tell the agent
            </Button>
          )}
          <Button variant="ghost" className="h-[26px] px-2 text-small" onClick={() => void openPr(pr.url)} data-pr-open>
            <IArrowUpRight size={12} /> Open on GitHub
          </Button>
        </div>
      </div>
    </div>
  );
}

/** "Let this chat respond to its PR by itself" (off unless turned on; failed checks and conflicts only, 5 times per PR). */
export function PrAutoToggle({ chat }: { chat: Chat }) {
  const on = usePr((s) => s.auto[chat.id] ?? false);
  const setAuto = usePr((s) => s.setAuto);
  const pr = usePr((s) => s.watch[chat.id]?.pr ?? (s.ship[chat.cwd] && "repo" in s.ship[chat.cwd] ? (s.ship[chat.cwd] as { repo: RepoState }).repo.pr : null));
  return (
    <label className="flex cursor-pointer items-start gap-2.5 border-t border-hairline p-3 text-small">
      <input
        type="checkbox"
        className="mt-0.5"
        checked={on}
        onChange={(e) => {
          setAuto(chat.id, e.target.checked);
          if (pr?.state === "open") void prApi.watch(chat.id, chat.cwd, pr.number, sessionOf(chat), e.target.checked).catch(() => {});
        }}
        data-pr-auto
      />
      <span>
        <span className="block font-medium text-fg">Let this chat respond to its PR by itself</span>
        <span className="block text-dim">When a check fails or it gets conflicts, the agent is told (at most 5 times per PR). Comments and reviews never wake it: anyone can write those.</span>
      </span>
    </label>
  );
}
