// The project file (coool.json, APP_SPEC "Project file"), the pure part the UI needs (node tests it:
// projectFileRules.test.ts). Parsing, validation, approval and running are in app/src-tauri/src/projectfile.rs; the
// wall every setup and cleanup command runs inside is app/src-tauri/src/setupwall.rs.

export interface ProjectLists {
  setup: string[];
  cleanup: string[];
  copy: string[];
  /** land.checks: what must pass before finished work is added to the main branch (left out when there are none). */
  checks?: string[];
  /** land.branch, when the file names it: approved together with the checks. */
  branch?: string;
}

export interface ProjectRun {
  kind: "setup" | "cleanup";
  project: string;
  worktree: string;
  state: "ok" | "failed" | "skipped" | "refused" | "none";
  summary: string;
  log: string | null;
  freed: number | null;
  at: number;
}

export interface ProjectFileStatus {
  root: string | null;
  path: string | null;
  exists: boolean;
  lists: ProjectLists | null;
  error: string | null;
  approved: boolean;
  key: string | null;
  runs: ProjectRun[];
}

/** What a setup or cleanup did (the `worktree_prepare` / `worktree_clean` answer). */
export interface ProjectOutcome {
  state: ProjectRun["state"];
  summary: string;
  log: string | null;
  freed: number | null;
  /** One line for the agent when setup didn't run or failed. */
  note: string | null;
}

export type FileState = "none" | "empty" | "refused" | "waiting" | "approved";

/** Where the project's file stands: none, nothing in it, refused (with no prompt), waiting for approval, approved. */
export function fileState(s: ProjectFileStatus | undefined | null): FileState {
  if (!s || !s.exists) return "none";
  if (s.error) return "refused";
  const l = s.lists;
  if (!l || (l.setup.length === 0 && l.cleanup.length === 0 && l.copy.length === 0 && !l.checks?.length)) return "empty";
  return s.approved ? "approved" : "waiting";
}

/**
 * What Settings' search matches for the row that holds Approve. The lists are shown inside that same row, so
 * the row (and the button) shows with every command it approves or not at all: a search can't leave Approve with a
 * list hidden. Any word of any command, copy path or the section's words finds it.
 */
export function approveRowText(l: ProjectLists | null | undefined): string {
  const words = "coool.json project file setup cleanup copy checks landing approve";
  return l ? `${words} ${[...l.setup, ...l.copy, ...l.cleanup, ...(l.checks ?? [])].join(" ")}` : words;
}

/** The chat's first message with the setup's one line above it (unchanged when there is none or no message). */
export function withSetupNote(prompt: string, note: string | null | undefined): string {
  if (!note || !prompt.trim()) return prompt;
  return `${note.replace(/\s+/g, " ").trim()}\n\n${prompt}`;
}

/** The latest run of a kind for a worktree. */
export function lastRun(runs: ProjectRun[], worktree: string, kind: ProjectRun["kind"]): ProjectRun | undefined {
  return runs.filter((r) => r.worktree === worktree && r.kind === kind).sort((a, b) => b.at - a.at)[0];
}

/** A short line for a run or an outcome: "Setup ok · 2 command(s) in 31s", "Clean freed 1.2 GB". */
export function runLine(kind: ProjectRun["kind"], r: { state: ProjectRun["state"]; summary: string; freed: number | null }, bytes: (n: number) => string): string {
  const name = kind === "setup" ? "Setup" : "Clean";
  switch (r.state) {
    case "ok":
      return kind === "cleanup" && r.freed != null ? `${name} freed ${bytes(r.freed)}` : `${name} ok · ${r.summary}`;
    case "failed":
      return `${name} failed: ${r.summary}${kind === "cleanup" && r.freed ? ` (freed ${bytes(r.freed)})` : ""}`;
    case "skipped":
      return `${name} skipped: waiting for approval`;
    case "refused":
      return `${name} refused: ${r.summary}`;
    default:
      return kind === "setup" ? "No setup in coool.json" : "No cleanup in coool.json";
  }
}
