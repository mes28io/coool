// Push and pull requests (APP_SPEC "Push and pull requests"): the pure rules the page uses around the backend's
// (crates/core/src/pr decides what the buttons offer and runs git / gh; this decides the steps a click runs, the chip's
// words and how watcher events fold into a chat's notices). Unit-tested in prRules.test.ts.

export type Gh = "unknown" | "missing" | "signed_out" | "ready";
export type ActionKind = "commit_push" | "commit_push_pr" | "push" | "open_pr";

export interface Check {
  name: string;
  state: "pass" | "fail" | "pending" | "skip";
  url: string | null;
}
export interface Note {
  id: string;
  author: string;
  state: string;
  body: string;
  at: string;
}
export interface PrInfo {
  number: number;
  url: string;
  state: "open" | "closed" | "merged" | string;
  draft: boolean;
  title: string;
  head: string;
  base: string;
  mergeable: "mergeable" | "conflicting" | "unknown" | string;
  checks: Check[];
  reviews: Note[];
  comments: Note[];
}
export interface RepoState {
  root: string;
  branch: string | null;
  busy: string | null;
  staged: number;
  remotes: number;
  remote: string | null;
  /** Where a push to `remote` really goes (its push URL, insteadOf / pushInsteadOf applied; a credential as `***`). */
  remote_url: string | null;
  /** That URL in full, as a keyed id (the backend checks the offer against it). */
  remote_url_id: string | null;
  /** How many URLs a push to `remote` goes to (more than one: refused). */
  push_urls: number;
  github: boolean;
  /** The commit HEAD is on (full id). */
  head: string | null;
  /** The GitHub repository pushed to ("owner/name"). */
  repo: string | null;
  /** Where a pull request opens ("owner/name"), its head ("branch" or "owner:branch") and base; null: no PR. */
  pr_repo: string | null;
  pr_head: string | null;
  pr_base: string | null;
  /** A line for the sheet about where the PR goes. */
  pr_note: string | null;
  upstream_branch: string | null;
  upstream_known: boolean;
  /** Commits a push would send (0 when `ahead_known` is false). */
  ahead: number;
  /** `ahead` was counted; false: unknown (the push and PR buttons come disabled with why). */
  ahead_known: boolean;
  /** Commits the upstream has that the branch doesn't; null: unknown (no upstream or no copy of it here). */
  behind: number | null;
  /** The tree of what is staged (a commit from here holds exactly it). */
  index_tree: string | null;
  over_default: number;
  default_branch: string | null;
  gh: Gh;
  pr: PrInfo | null;
}
export interface Offer {
  kind: ActionKind;
  label: string;
  why: string | null;
  confirm_default: boolean;
}
export interface ShipState {
  repo: RepoState;
  offers: Offer[];
  pr_error: string | null;
}
export interface PrDraft {
  title: string;
  body: string;
  base: string;
  head: string;
  source: "template" | "ai" | string;
}
export interface NoticeView {
  kind: "checks_failed" | "changes_requested" | "comment" | "conflicted" | "merged" | "closed" | "unreadable";
  line: string;
  actionable: boolean;
}
export interface WatchEvent {
  chat: number;
  pr: PrInfo | null;
  notices: NoticeView[];
  message: string | null;
  wake: string | null;
  stopped: boolean;
  error: string | null;
}

/**
 * What the person saw when they clicked (crates/core/src/pr `Seen`), sent with `pr_push` and `pr_create`: the backend
 * does nothing unless the repository is still exactly this. `commit`: the commit this click made first (Commit & push),
 * which must sit right on `head`.
 */
export interface Seen {
  branch: string;
  head: string | null;
  commit: string | null;
  remote: string;
  url: string | null;
  url_id: string | null;
  /** What was staged when the offer was shown (a commit-and-push's commit must hold exactly it). */
  index_tree: string | null;
  dst: string;
  pr_repo: string | null;
  pr_head: string | null;
  pr_base: string | null;
}

/** The `Seen` for the state the button or sheet shows (the same as the backend's `Seen::of`). */
export function seenOf(repo: RepoState, commit: string | null = null): Seen {
  return {
    branch: repo.branch ?? "",
    head: repo.head,
    commit,
    remote: repo.remote ?? "",
    url: repo.remote_url,
    url_id: repo.remote_url_id ?? null,
    index_tree: repo.index_tree ?? null,
    dst: repo.upstream_branch ?? repo.branch ?? "",
    pr_repo: repo.pr_repo,
    pr_head: repo.pr_head,
    pr_base: repo.pr_base,
  };
}

/** The sheet's line for where the PR goes: "fix-march into main on you/invoices" (a fork's head with its owner). */
export function prWhere(repo: Pick<RepoState, "pr_repo" | "pr_head" | "pr_base">): string | null {
  if (!repo.pr_repo || !repo.pr_head || !repo.pr_base) return null;
  return `${repo.pr_head} into ${repo.pr_base} on ${repo.pr_repo}`;
}

export type Step = "commit" | "push" | "create";

/** What one click runs, in order (each step stops the rest when it fails). */
export function steps(kind: ActionKind, ahead: number): Step[] {
  switch (kind) {
    case "commit_push":
      return ["commit", "push"];
    case "commit_push_pr":
      return ["commit", "push", "create"];
    case "push":
      return ["push"];
    case "open_pr":
      return ahead > 0 ? ["push", "create"] : ["create"];
  }
}

/** The kinds that open the PR sheet first (the text is seen and edited before anything is sent). */
export const needsSheet = (kind: ActionKind) => kind === "commit_push_pr" || kind === "open_pr";

/** The short button text (the full label is its tooltip and the sheet's line). */
export function shortLabel(kind: ActionKind, ahead: number): string {
  switch (kind) {
    case "commit_push":
      return "Commit & push";
    case "commit_push_pr":
      return "Commit, push & open PR";
    case "push":
      return ahead === 1 ? "Push 1 commit" : `Push ${ahead} commits`;
    case "open_pr":
      return ahead > 0 ? "Push & open PR" : "Open PR";
  }
}

/** The second step for a push to the default branch, in plain words. */
export function defaultBranchWarning(repo: Pick<RepoState, "remote" | "upstream_branch" | "branch" | "default_branch">): string {
  const dst = repo.upstream_branch ?? repo.branch ?? "main";
  return `${repo.remote ?? "origin"}/${dst} is this repository's default branch. Pushing puts these commits on it directly, without a pull request or review.`;
}

/** Only a github.com pull request page is opened from here. */
export function isPrUrl(u: string): boolean {
  return /^https:\/\/github\.com\/[A-Za-z0-9_.-]+\/[A-Za-z0-9_.-]+\/pull\/\d+$/.test(u);
}

export type Tone = "pass" | "fail" | "pending" | "none" | "merged" | "closed";

/** "3 of 4 checks passed", with the chip's tone. */
export function checksSummary(pr: Pick<PrInfo, "checks">): { text: string; tone: Tone } {
  const cs = pr.checks.filter((c) => c.state !== "skip");
  if (!cs.length) return { text: "no checks", tone: "none" };
  const fail = cs.filter((c) => c.state === "fail").length;
  const pend = cs.filter((c) => c.state === "pending").length;
  const pass = cs.length - fail - pend;
  if (fail) return { text: `${fail} failing`, tone: "fail" };
  if (pend) return { text: `${pend} running`, tone: "pending" };
  return { text: `${pass === 1 ? "check" : `${pass} checks`} passed`, tone: "pass" };
}

/** The chip: "#12", the state word, the checks. */
export function chip(pr: PrInfo): { number: string; state: string; checks: string; tone: Tone; title: string } {
  const c = checksSummary(pr);
  const state = pr.state === "merged" ? "merged" : pr.state === "closed" ? "closed" : pr.mergeable === "conflicting" ? "conflicts" : pr.draft ? "draft" : "open";
  const tone: Tone = pr.state === "merged" ? "merged" : pr.state === "closed" ? "closed" : pr.mergeable === "conflicting" ? "fail" : c.tone;
  const changes = pr.reviews.some((r) => r.state === "CHANGES_REQUESTED");
  return {
    number: `#${pr.number}`,
    state,
    checks: pr.state === "open" ? c.text : "",
    tone,
    title: `${pr.title} · ${pr.head} → ${pr.base} · ${state}${pr.state === "open" ? ` · ${c.text}` : ""}${changes ? " · changes requested" : ""}. Opens on GitHub.`,
  };
}

/** A chat's watch as the page keeps it. */
export interface ChatWatch {
  pr: PrInfo | null;
  /** Notices not dismissed yet, newest last (at most 6). */
  notices: (NoticeView & { at: number })[];
  /** What Tell the agent puts in the composer (the latest actionable read). */
  message: string | null;
  stopped: boolean;
  error: string | null;
}

export const EMPTY_WATCH: ChatWatch = { pr: null, notices: [], message: null, stopped: false, error: null };

/** Folds one `pr-watch` event into the chat's watch. */
export function fold(w: ChatWatch | undefined, ev: WatchEvent, now: number): ChatWatch {
  const cur = w ?? EMPTY_WATCH;
  const notices = [...cur.notices, ...ev.notices.map((n) => ({ ...n, at: now }))].slice(-6);
  const actionable = ev.notices.some((n) => n.actionable);
  return {
    pr: ev.pr ?? cur.pr,
    notices,
    message: actionable && ev.message ? (cur.message && cur.notices.some((n) => n.actionable) ? `${cur.message}\n\n${ev.message.split("\n\n").slice(1).join("\n\n")}` : ev.message) : cur.message,
    stopped: ev.stopped,
    error: ev.error,
  };
}

/** After Tell the agent or a dismiss: the notices go, the PR stays. */
export const cleared = (w: ChatWatch): ChatWatch => ({ ...w, notices: [], message: null });

/** Whether the automatic path may send `wake` now (the chat is there and idle); otherwise it goes to the composer. */
export const canWake = (chat: { running: boolean; state: string } | null | undefined) => !!chat && chat.running && chat.state === "idle";
