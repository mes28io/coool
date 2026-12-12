// The permission modes a new chat can start in, in plain words, for the onboarding and the New session sheet's
// "Starts on" line. Only the modes that still ask somewhere: bypass / never-ask stay in the composer and Settings >
// General, with their warnings. `cli` is the CLI's own name for the mode, shown beside the words.

import type { Provider } from "./types";

/** Permission modes per provider (the composer's chip, Settings). Names are the CLI's own, passed through untouched. */
export const PERMISSION_MODES: Record<Provider, { id: string; label: string; description: string }[]> = {
  claude: [
    { id: "default", label: "Ask", description: "Ask before edits and commands" },
    { id: "acceptEdits", label: "Accept edits", description: "Edit files freely, ask before commands" },
    { id: "plan", label: "Plan", description: "Read and plan only, change nothing" },
    { id: "bypassPermissions", label: "Bypass", description: "Never ask. Only in a sandbox you trust" },
  ],
  // Codex 0.145 dropped `on-failure` (the app-server refuses it: "unknown variant"); the core maps an old saved
  // choice to `on-request` (chat/codex.rs).
  codex: [
    { id: "untrusted", label: "Untrusted", description: "Ask before anything not known to be safe" },
    { id: "on-request", label: "On request", description: "The model decides when to ask" },
    { id: "never", label: "Never ask", description: "Never ask for approval" },
  ],
  // ACP chats (crates/core/src/chat/acp.rs `Flavor::modes`): coool's policy answers their requests (edits in the
  // project yes, their own shell no). Antigravity's `auto` is never offered. OpenCode: plan is read-only (its wall too);
  // build edits the project and runs commands through coool's `run` tool, both inside coool's walls (APP_SPEC "Ladder
  // 3.8"). A chat started in plan can't switch to build (its wall is read-only): the backend refuses it by name.
  opencode: [
    { id: "build", label: "Build", description: "Edit the project and run commands, inside coool's walls; never asks you" },
    { id: "plan", label: "Plan", description: "Read and answer only; no edits or commands" },
  ],
  // Antigravity (APP_SPEC "Ladder 3.11"): its own `default` is coool's build (it asks before each edit and command and
  // coool's policy answers); `accept-edits` and `auto` are never offered (the backend refuses them).
  antigravity: [
    { id: "default", label: "Build", description: "Edit the project and run commands, inside coool's walls; never asks you" },
    { id: "plan", label: "Plan", description: "Read and answer only; no edits or commands" },
  ],
};

export interface StartMode {
  id: string;
  label: string;
  /** The CLI's own name for it. */
  cli: string;
}

export const START_MODES: Record<Provider, StartMode[]> = {
  claude: [
    { id: "default", label: "Ask me before each change", cli: "default" },
    { id: "acceptEdits", label: "Edit files freely, ask before commands", cli: "acceptEdits" },
    { id: "plan", label: "Plan first, change nothing until I say", cli: "plan" },
  ],
  codex: [
    { id: "untrusted", label: "Ask me before anything that isn’t plainly safe", cli: "untrusted" },
    { id: "on-request", label: "Work on its own, ask when it needs to", cli: "on-request" },
  ],
  // OpenCode: plan (read-only) unless build is chosen; build edits and runs commands inside coool's walls.
  opencode: [
    { id: "plan", label: "Read and answer only, change nothing", cli: "plan" },
    { id: "build", label: "Edit files and run commands inside coool's walls", cli: "build" },
  ],
  // Antigravity: the same two, by its own names (plan, default).
  antigravity: [
    { id: "plan", label: "Read and answer only, change nothing", cli: "plan" },
    { id: "default", label: "Edit files and run commands inside coool's walls", cli: "default" },
  ],
};

/**
 * The New session sheet's one honest line under an OpenCode chat's chips (APP_SPEC "Ladder 3.10"): what the mode does
 * without asking, and what its walls stop.
 */
export const OPENCODE_MODE_NOTE: Record<"plan" | "build", string> = {
  plan: "Plan reads and answers only. Its wall is read-only: nothing in the folder changes.",
  build:
    "Build edits files and runs commands in this folder without asking you. Its walls keep it out of other folders, .git, secrets like .env and agent instruction files; commands can still reach the internet.",
};

/**
 * The same line for an Antigravity chat (APP_SPEC "Ladder 3.11"): its build is its own `default`, and coool stops a
 * chat that acts without asking.
 */
export const AGY_MODE_NOTE: Record<"plan" | "default", string> = {
  plan: "Plan reads and answers only. Its wall is read-only: nothing in the folder changes.",
  default:
    "Build edits files and runs commands in this folder without asking you. Its walls keep it out of other folders, .git, secrets like .env and agent instruction files, and its own shell starts nothing; commands run through coool and can still reach the internet.",
};

/**
 * The CLI the New session sheet starts on: what the caller asked for, else the chosen default (the onboarding,
 * Settings > General), else the folder's last one, else Claude Code; one that isn't installed gives way to one that
 * is (`installed` null: not known yet).
 */
export function startProvider(asked: Provider | undefined, chosen: Provider | null, folder: Provider | undefined, installed: Record<Provider, boolean> | null): Provider {
  if (asked) return asked;
  const p = chosen ?? folder ?? "claude";
  if (!installed || installed[p]) return p;
  const other: Provider = p === "claude" ? "codex" : "claude"; // a new provider that is not installed gives way to Claude
  return installed[other] ? other : p;
}

/**
 * The mode a new chat on `p` starts in, from what was asked or saved. OpenCode takes plan or build (the backend refuses
 * anything else by name); Antigravity plan or default (its build). No choice, or any other, starts either in plan, the
 * read-only one.
 */
export function startMode(p: Provider, mode: string | null | undefined): string | null | undefined {
  if (p === "opencode") return mode === "build" ? "build" : "plan";
  if (p === "antigravity") return mode === "default" ? "default" : "plan";
  return mode;
}

/**
 * "New chat in this folder" from a chat that ended or never opened: the same provider, folder and mode (an OpenCode
 * build chat starts a new OpenCode build chat, APP_SPEC "Ladder 3.12"). A mode the provider doesn't list (none known
 * yet, or an old name) leaves the choice to Settings' default (`undefined`); OpenCode never gets more than build.
 */
export function sameKindOfChat(c: { provider: Provider; cwd: string; permissionMode: string | null }): { provider: Provider; cwd: string; permissionMode: string | undefined } {
  const listed = c.permissionMode && PERMISSION_MODES[c.provider].some((m) => m.id === c.permissionMode) ? c.permissionMode : undefined;
  return { provider: c.provider, cwd: c.cwd, permissionMode: listed };
}

/** A mode in plain words ("Ask me before each change"), or its own name for one not listed here. */
export function modeWords(p: Provider, id: string | null): string | null {
  if (!id) return null;
  return START_MODES[p].find((m) => m.id === id)?.label ?? id;
}
