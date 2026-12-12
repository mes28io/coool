// The helper-only plans (OpenCode Go, Antigravity) beside Claude's and Codex's: whether each CLI is ready, how to set
// it up, and what coool can honestly say of its use. Shown in Settings > Usage, the chat's Usage tab, the rail's
// usage panel, Settings > Ladder and its budget lines (the menu bar builds the same rows in Rust:
// app/src-tauri/src/menubar/mod.rs `plan_rows`). Only a CLI that is installed gets a usage row, so the Claude and
// Codex blocks never move for a CLI the person doesn't have.
//
// Pure: unit-tested by planRows.test.ts.

import type { CliStatus, LadderStatus, LocalSpend } from "./ladder";
import { EXTRA_NAME, type ExtraCli } from "./ladderTiers.ts";
import type { UsageWindow } from "./types";

/** OpenCode Go's console (its plan, billing and limits on the web). */
export const OPENCODE_CONSOLE = "https://opencode.ai/console/go";

/** What the person runs to install a CLI and sign in (the same words `can` gives the lead). */
export const SETUP: Record<ExtraCli, { install: string; signIn: string; signInNote: string }> = {
  opencode: { install: "curl -fsSL https://opencode.ai/install | bash", signIn: "opencode auth login", signInNote: "choose OpenCode Go" },
  antigravity: { install: "curl -fsSL https://antigravity.google/cli/install.sh | bash", signIn: "agy", signInNote: "with Sign in to Antigravity for coool: coool uses a sign-in of its own, never your agy login" },
};

/** Antigravity's sign-in for coool (APP_SPEC "Ladder 3.15"): a button, never a command (coool keeps a sign-in of its own,
 * apart from the person's own agy login, which it never reads or uses). */
export const AGY_SIGN_IN = {
  label: "Sign in to Antigravity for coool",
  note: "Opens a Terminal window: sign in with Google in your browser. coool keeps this sign-in apart from your own agy login.",
  waiting: "Finish signing in with Google in the browser (the Terminal window says when it's done). This updates by itself.",
  expired: "coool's Antigravity sign-in has expired: sign in again.",
} as const;

/** The words for Antigravity's signed-out state: plain when coool's own sign-in has expired (never silent). */
export const agySignedOutWords = (st: LadderStatus | null): string => (st?.antigravity?.expired ? AGY_SIGN_IN.expired : "Not signed in for coool.");

/** Where each CLI signs in, as a command and the words around it (the Usage cards' warning line when it isn't signed in). */
export const SIGN_IN: Record<"claude" | "codex" | "opencode" | "antigravity", { cmd: string; before: string; after: string }> = {
  claude: { cmd: "claude auth login", before: "Run", after: "in a terminal, then refresh." },
  codex: { cmd: "codex login", before: "Run", after: "in a terminal, then refresh." },
  opencode: { cmd: "opencode auth login", before: "Run", after: "in a terminal and choose OpenCode Go, then refresh." },
  antigravity: { cmd: "Sign in to Antigravity for coool", before: "Click", after: "and sign in with Google (coool uses a sign-in of its own, never your agy login)." },
};

/** Whether a usage error line says the sign-in is missing or has run out (Claude's and Codex's readings carry no state of their own). */
export const isSignInError = (e: string | null | undefined): boolean => !!e && /not signed in|signed out|sign in|log ?in|logged in|authenticat|unauthori[sz]ed|expired/i.test(e);

export type CliState = "unchecked" | "missing" | "signed-out" | "unknown" | "ready";

/** Ready / Not installed / Not signed in, from the backend's reading (`ladder_status`). */
export function cliState(st: LadderStatus | null, cli: ExtraCli): CliState {
  if (!st) return "unchecked";
  const c: CliStatus | undefined = st[cli];
  if (!c?.installed) return "missing";
  if (c.logged_in === false) return "signed-out";
  if (c.logged_in !== true) return "unknown";
  return "ready";
}

export const STATE_WORD: Record<CliState, string> = {
  unchecked: "Not checked yet",
  missing: "Not installed",
  "signed-out": "Not signed in",
  unknown: "Sign-in unknown",
  ready: "Ready",
};

/** "$1.20 used through this Mac in the last 30 days (4 sessions)" (the same words as the backend's `LocalSpend::line`). */
export function spendLine(s: LocalSpend): string {
  if (s.sessions === 0 && s.cost_usd <= 0) return `No OpenCode use through this Mac in the last ${s.days} days`;
  return `$${s.cost_usd.toFixed(2)} used through this Mac in the last ${s.days} days (${s.sessions} session${s.sessions === 1 ? "" : "s"})`;
}

/** Windows in reading order: the shortest first; one without a known length keeps its place at the end. */
export const byLength = (ws: UsageWindow[]): UsageWindow[] =>
  [...ws].sort((a, b) => (a.window_minutes ?? Infinity) - (b.window_minutes ?? Infinity));

/** What a usage row says of a plan's use: its own limit windows when they could be read, else one honest line. */
export type PlanUse = { kind: "windows"; windows: UsageWindow[] } | { kind: "line"; text: string; link?: string };

export interface PlanRow {
  cli: ExtraCli;
  name: string;
  /** The plan as the CLI names it ("OpenCode Go"); null when it doesn't say (Antigravity's `agy` has no tier): nothing is shown, never a guess. */
  plan: string | null;
  state: CliState;
  use: PlanUse;
  /** When this CLI was last read (its own time, else the whole status's); null: not known. */
  checkedMs: number | null;
  /** Under the windows: OpenCode's local spend line and its console (OpenCode only, when its limits were read). */
  note?: { text: string; link?: string };
  /** "Couldn't read the limits: …" (OpenCode Go's reading failed; never the key). */
  limitsError?: string;
}

/** A window whose reset time has passed since it was read has no number any more (the backend's `opencode_go::current`). */
export function currentWindows(ws: UsageWindow[], now: number): UsageWindow[] {
  return ws.map((w) => (w.resets_ms !== null && w.resets_ms <= now ? { ...w, used_percent: null, severity: null, detail: null } : w));
}

/** When a helper-only CLI was last read: its own reading's time (a refresh reads one), else the whole status's. */
export function extraCheckedMs(st: LadderStatus | null, cli: ExtraCli): number | null {
  const own = cli === "opencode" ? st?.opencode_checked_ms : st?.antigravity_checked_ms;
  return own || st?.checked_ms || null;
}

/** A refresh button press this soon after the last one does nothing (the backend ignores it too: `REFRESH_GAP_MS`). */
export const REFRESH_GAP_MS = 5_000;

/** Whether a press at `now` reads the CLI again: not while a read runs, nor within the gap after the last press. */
export function refreshAllowed(lastPress: number | null, now: number, busy: boolean): boolean {
  return !busy && (lastPress === null || now - lastPress >= REFRESH_GAP_MS);
}

/**
 * The extra plans' usage rows, OpenCode then Antigravity, only for a CLI that is installed. OpenCode: OpenCode Go's
 * 5-hour, weekly and monthly limits when opencode.ai gave them, with its local spend (from `opencode stats`) and its
 * console under them; else the local spend line as before, and why the limits couldn't be read. No percentage is made
 * up. Antigravity: its windows when `agy usage` gave a shape coool recognises, else "Usage can't be read from here".
 */
export function extraPlanRows(st: LadderStatus | null, now: number = Date.now()): PlanRow[] {
  const out: PlanRow[] = [];
  for (const cli of ["opencode", "antigravity"] as ExtraCli[]) {
    const state = cliState(st, cli);
    if (state === "unchecked" || state === "missing") continue;
    const c = st?.[cli];
    const plan = c?.plan || null;
    let use: PlanUse;
    let note: PlanRow["note"];
    let limitsError: string | undefined;
    if (cli === "opencode") {
      const s = st?.opencode_spend;
      const ws = currentWindows(st?.opencode_usage ?? [], now);
      if (ws.length) {
        use = { kind: "windows", windows: byLength(ws) };
        note = { text: s ? spendLine(s) : "", link: OPENCODE_CONSOLE };
        // The last reading stays when a newer one failed; "Updated … ago" tells its age.
        if (st?.opencode_usage_error) limitsError = `Couldn't update the limits: ${st.opencode_usage_error}`;
      } else {
        use = s ? { kind: "line", text: spendLine(s), link: OPENCODE_CONSOLE } : { kind: "line", text: "Usage can't be read from here", link: OPENCODE_CONSOLE };
        if (st?.opencode_usage_error) limitsError = `Couldn't read the limits: ${st.opencode_usage_error}`;
      }
    } else {
      // Shortest window first (5-hour, then weekly), as the Claude and Codex cards read.
      const ws = byLength((st?.antigravity_usage ?? []).filter((w) => w.used_percent !== null));
      use = ws.length ? { kind: "windows", windows: ws } : { kind: "line", text: "Usage can't be read from here. agy usage in a terminal shows it." };
    }
    out.push({ cli, name: EXTRA_NAME[cli], plan, state, use, checkedMs: extraCheckedMs(st, cli), ...(note ? { note } : {}), ...(limitsError ? { limitsError } : {}) });
  }
  return out;
}

/** The short line for the budget picture: "OpenCode Go · $1.20 used through this Mac…", "not signed in", "usage unknown". */
export function budgetExtraLine(r: PlanRow): string {
  if (r.state === "signed-out") return "not signed in";
  if (r.state === "unknown") return "sign-in unknown";
  const who = r.plan ?? r.name;
  if (r.use.kind === "windows") {
    const top = r.use.windows.filter((w) => w.used_percent !== null).sort((a, b) => (b.used_percent ?? 0) - (a.used_percent ?? 0))[0];
    if (top) return `${who} · ${top.label} ${Math.round(top.used_percent ?? 0)}%`;
    return `${who} · usage unknown`;
  }
  return `${who} · usage unknown${r.cli === "opencode" && r.use.text.startsWith("$") ? ` (${r.use.text.replace(" through this Mac", " here")})` : ""}`;
}
