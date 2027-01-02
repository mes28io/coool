// The chat providers: their order, names and what each can do. Mirrors crates/core/src/model.rs (`Provider`,
// `ProviderCaps`); sites that branch on provider for a feature check PROVIDER_CAPS instead of matching one by one.

import type { Environment, PlanUsage, PlanUsages, Provider } from "./types";

/** Every provider, in the order pickers show them. */
export const PROVIDERS: readonly Provider[] = ["claude", "codex", "opencode", "antigravity"];

/** The two providers every build has chats on, and the only ones with CLI paths, plan usage and start modes. */
export type LegacyProvider = "claude" | "codex";

export const isLegacyProvider = (p: Provider): p is LegacyProvider => p === "claude" || p === "codex";

/**
 * The mark beside a model in the header chip and the Models panel's rows: an OpenCode or Antigravity chat's own (its
 * model names say nothing about the CLI that ran them, APP_SPEC "Ladder 3.12"); else the model's vendor by its id.
 */
export function modelMark(model: string, chat?: Provider | null): Provider {
  if (chat === "opencode" || chat === "antigravity") return chat;
  return /gpt|codex|openai|^o\d/i.test(model) ? "codex" : "claude";
}

export const PROVIDER_NAME: Record<Provider, string> = {
  claude: "Claude Code",
  codex: "Codex",
  opencode: "OpenCode",
  antigravity: "Antigravity",
};

/** The short form for running text ("Claude", not "Claude Code"). */
export const PROVIDER_SHORT: Record<Provider, string> = { ...PROVIDER_NAME, claude: "Claude" };

export interface ProviderCaps {
  chat: boolean;
  terminal: boolean;
  history: boolean;
  resume: boolean;
  steer: boolean;
  fork: boolean;
  rewindConversation: boolean;
  /** The project's files can go back to before a turn (coool's checkpoints); ACP chats: the turns in coool's own record
   *  of the chat, a reopened one's earlier turns included. */
  rewindFiles: boolean;
  handoff: boolean;
  limits: boolean;
  ladderLead: boolean;
}

const FULL: ProviderCaps = { chat: true, terminal: true, history: true, resume: true, steer: true, fork: true, rewindConversation: true, rewindFiles: true, handoff: true, limits: true, ladderLead: true };
const ACP: ProviderCaps = { chat: true, terminal: false, history: false, resume: true, steer: false, fork: false, rewindConversation: false, rewindFiles: true, handoff: false, limits: false, ladderLead: false };

export const PROVIDER_CAPS: Record<Provider, ProviderCaps> = {
  claude: FULL,
  codex: FULL,
  opencode: { ...ACP, limits: true },
  antigravity: ACP,
};

/**
 * Whether a reopened chat on `p` shows its earlier turns from coool's own record of it (APP_SPEC "Ladder 3.9"): the
 * ACP chats, whose CLI's session store coool never reads. The backend puts those turns first in the chat's own
 * events, so a resume adds no "Earlier" timeline of its own (it would show every turn twice).
 */
export function reopensFromOwnRecord(p: Provider): boolean {
  return PROVIDER_CAPS[p].resume && !PROVIDER_CAPS[p].history;
}

/** Whether a chat on `p` offers "Rewind to here": its conversation and files, or (ACP chats) its files only. */
export function canRewind(p: Provider): boolean {
  return PROVIDER_CAPS[p].rewindConversation || PROVIDER_CAPS[p].rewindFiles;
}

/** The providers a new chat may be started on now: the backend's list (older backends: Claude and Codex), in picker order. */
export function chatProviders(env: Environment | null | undefined): Provider[] {
  const on = env?.chat_providers;
  if (!on) return ["claude", "codex"];
  return PROVIDERS.filter((p) => on.includes(p));
}

/** The providers a chat on `p` can move to (CHAT_SPEC "Moving a chat between models"): every other one chats are on for. */
export function moveTargets(p: Provider, env: Environment | null | undefined): Provider[] {
  return chatProviders(env).filter((x) => x !== p);
}

/** The CLI's path from the environment; null for a provider without one in it (the new ones) or one not installed. */
export function cliPath(env: Pick<Environment, "claude" | "codex"> | null | undefined, p: Provider): string | null {
  return env && isLegacyProvider(p) ? env[p] : null;
}

/**
 * Whether a picker may offer the provider: Claude and Codex need their CLI found (everything is offered until the
 * environment is known). The environment has no path for the new ones; the backend only lists them in
 * `chat_providers` when they can start a chat, so being listed is what counts.
 */
export function cliFound(env: Pick<Environment, "claude" | "codex"> | null | undefined, p: Provider): boolean {
  if (!env || !isLegacyProvider(p)) return true;
  return !!env[p];
}

/** What the Ladder's status lists for the providers it reads models of (`opencode models opencode-go`, `agy models`). */
export interface ListedModels {
  opencode_models?: { id: string; label: string }[];
  antigravity_models?: { id: string; label: string }[];
}

/**
 * The models a new chat on `p` can pick before it runs: what its chats reported (`ready.models`), else, for OpenCode
 * and Antigravity, what the Ladder's status listed.
 */
export function chatModels(p: Provider, seen: { id: string; label: string }[] | undefined, st: ListedModels | null | undefined): { id: string; label: string }[] {
  if (seen?.length) return seen;
  if (p === "opencode") return named(st?.opencode_models ?? []);
  if (p === "antigravity") return named(st?.antigravity_models ?? []);
  return seen ?? [];
}

/** A listed model without a label is named by its id, less the provider prefix ("opencode-go/glm-5.3" → "glm-5.3"). */
const named = (list: { id: string; label: string }[]) => (list.some((m) => !m.label) ? list.map((m) => (m.label ? m : { id: m.id, label: m.id.replace(/^[^/]+\//, "") })) : list);

/** A provider's plan usage; null for one coool reads none for here (the new ones) or while it is unknown. */
export function planUsage(u: PlanUsages | null | undefined, p: Provider): PlanUsage | null {
  return u && isLegacyProvider(p) ? u[p] : null;
}
