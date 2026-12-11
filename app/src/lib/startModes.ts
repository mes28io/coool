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
  // project yes, their own shell no). Antigravity's `auto` is never offered. OpenCode is read-only in phase 1 (the
  // backend refuses build); build (edits) arrives in phase 2.
  opencode: [{ id: "plan", label: "Plan", description: "Read and answer only; no edits or commands" }],
  antigravity: [
    { id: "default", label: "Ask", description: "Read freely; coool answers its edit requests" },
    { id: "accept-edits", label: "Accept edits", description: "Edit files in the project; no commands of its own" },
    { id: "plan", label: "Plan", description: "Read and plan only, change nothing" },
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
  // Phase 1: OpenCode chats are read-only (its `plan` agent); build (edits) arrives in phase 2.
  opencode: [{ id: "plan", label: "Read and answer only, change nothing", cli: "plan" }],
  // No modes to offer yet: its chats start in the CLI's own default.
  antigravity: [],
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
 * The mode a new chat on `p` starts in, from what was asked or saved. OpenCode takes only plan in phase 1 (the backend
 * refuses build), so a saved build or no choice at all starts it in plan; build arrives in phase 2.
 */
export function startMode(p: Provider, mode: string | null | undefined): string | null | undefined {
  return p === "opencode" ? "plan" : mode;
}

/** A mode in plain words ("Ask me before each change"), or its own name for one not listed here. */
export function modeWords(p: Provider, id: string | null): string | null {
  if (!id) return null;
  return START_MODES[p].find((m) => m.id === id)?.label ?? id;
}
