import type { Attachment } from "./attachRules";
// Serde form of coool_core::model (crates/core/src/model.rs).

export type Provider = "claude" | "codex" | "opencode" | "antigravity";
export type Status = "busy" | "idle" | "ended";
export type ActivityKind = "prompt" | "text" | "tool" | "error" | "agent";

export interface Activity {
  ts: string; // HH:MM:SS local
  kind: ActivityKind;
  /** One line, ~400 columns. */
  text: string;
  /** The whole text with line breaks (prompts, replies, errors), when the one-line form loses anything. */
  full?: string;
  /** What is kept is not the whole message. */
  shortened?: boolean;
  /** An error that is one failed step (a tool call), not a failed turn: shown quietly. */
  step?: boolean;
  /** A step that published a page to claude.ai (Claude Code's Artifact tool). */
  artifact?: ArtifactInfo;
  /** A prompt's images and files (crates/core/src/attach.rs). */
  attachments?: Attachment[];
  /** A `show` step: the files the agent showed and its caption (crates/core/src/media.rs). */
  media?: { paths: string[]; caption?: string };
}

/** One published version of an artifact (crates/core/src/artifact.rs). Publishes with the same `url` are versions of one artifact. */
export interface ArtifactInfo {
  url: string;
  version?: number;
  /** The local page that was published. */
  file_path: string;
  /** Published path -> local file. */
  files?: Record<string, string>;
  icon?: string;
  title: string;
}

/** What fills a context window (crates/core/src/context.rs; CHAT_SPEC "Models used"). */
export type ContextKind = "system" | "tools" | "memory" | "skills" | "file" | "chat" | "thinking" | "tool" | "agent" | "image" | "summary" | "other";
/** calibrated: from the per-step usage, split by length; estimated: from length alone; remainder: what the first request held beyond everything itemised. */
export type ContextBasis = "calibrated" | "estimated" | "remainder";
export interface ContextPart {
  /** Stable across updates (tiles animate by it). */
  id: string;
  kind: ContextKind;
  label: string;
  tokens: number;
  /** Calls / items merged into it; 0 when not counted. */
  count: number;
  /** Files: the path ("Other files": up to four, one per line). */
  path?: string;
  basis: ContextBasis;
}
export interface ContextCompaction {
  before: number;
  /** 0 until known. */
  after: number;
  at: number | null;
  auto: boolean;
  before_parts: ContextPart[];
}
export interface ContextMap {
  /** Equals the session's `tokens.context`. */
  total: number;
  /** Sum to `total`, largest first. */
  parts: ContextPart[];
  compaction: ContextCompaction | null;
  /** Set when the total can't be broken down: why, in plain words. */
  note: string | null;
  chars_per_token: number | null;
}

export interface Tokens {
  input: number;
  cached: number;
  output: number;
  context: number;
  /** Output tokens of the current (or latest) turn; absent/0 when unknown. */
  turn_output?: number;
  /** Epoch ms the current (or latest) turn began, when the transcript says (a turn need not start with a prompt). */
  turn_start?: number | null;
  /** The latest response's context plus its output: Claude Code's `↓ N tokens` for a subagent. */
  total?: number;
}

/** CHAT_SPEC "Models used". Additive; the backend may not send it yet. */
export interface ModelUse {
  model: string;
  input: number;
  cached: number;
  output: number;
  messages: number;
  /** Aggregated up from a subagent (only on Session.models). */
  via_agent?: boolean;
}

/** How a subagent stands (crates/core `AgentState`); everything but "running" is `finished`. "quiet": no end on record, but no sign of life for long while nothing waits on it. */
export type AgentState = "running" | "done" | "stopped" | "failed" | "quiet";

export interface Agent {
  id: string;
  kind: string;
  description: string;
  finished: boolean;
  /** Absent from older payloads and mocks: then `finished` alone decides (done / running). */
  state?: AgentState;
  /** Newest real event of its own transcript, epoch ms. */
  last_event?: number | null;
  current: string | null;
  tokens: Tokens;
  activity: Activity[];
  model?: string;
  models?: ModelUse[];
}

/** CHAT_SPEC "AI insights". */
export interface Insight {
  headline: string;
  needs_you: string | null;
  /** The model's candidate title for the whole session (CHAT_SPEC "Session titles"); the backend decides whether it is used. */
  title?: string;
  generated_ms: number;
}

/** CHAT_SPEC "Session titles": where a shown title comes from. */
export type TitleSource = "manual" | "cli" | "ai" | "auto" | "first";

/** CHAT_SPEC "Session titles": the title the backend resolved (one rule, every surface). */
export interface SessionName {
  title: string;
  source: TitleSource;
  /** Titles it had before, newest first. */
  previous?: string[];
}

export interface Session {
  provider: Provider;
  id: string;
  title: string;
  cwd: string;
  /** Folder the session is grouped under (differs from `cwd` for scratch dirs and worktrees); may be empty. */
  project: string;
  model: string;
  pid: number | null;
  status: Status;
  current: string | null;
  last_prompt: string | null;
  tokens: Tokens;
  activity: Activity[];
  agents: Agent[];
  updated: number; // epoch ms (transcript file mtime: sorting, "ago")
  /** Epoch ms of the newest real conversation event (prompt, reply, turn end); what unread compares against. Missing/null: use `updated`. */
  last_event?: number | null;
  managed: number | null;
  /**
   * false = only the cheap facts are known yet (provider, title, cwd, status,
   * pid, updated); activity, tokens, models and agents are still empty.
   * Missing means true (older backends).
   */
  loaded?: boolean;
  /** Chat id when coool drives this session through a chat (CHAT_SPEC). */
  chat?: number | null;
  models?: ModelUse[];
  insight?: Insight | null;
  /** The title to show (CHAT_SPEC "Session titles"); missing on older backends. Read it through `displayTitle`. */
  name?: SessionName | null;
  /**
   * Who started it: the person (terminal, IDE, desktop, phone), coool (its chats
   * and terminals, remembered across restarts), or another tool / agent
   * (`claude -p`, the Agent SDK, `codex exec`, ...). Missing = "user" (older backends).
   */
  origin?: Origin;
  /** A programmatic run started from inside another session: that session's id. */
  parent?: string | null;
  /** Child runs of this session still alive. */
  live_children?: number;
  /** The CLI reports background tasks still running while it waits (a flag; no count is known). */
  background_tasks?: boolean;
  /** Background shells this live session runs (APP_SPEC "Background shells"); missing = none. */
  shells?: Shell[];
  /** The CLI's own processes (its git calls) running over a minute: not the agent's, never counted as jobs; shown as "Claude Code itself" with a Stop. */
  internal?: Shell[];
  /** The CLI reports it is blocked on the person (e.g. a permission prompt). */
  waiting_for?: string | null;
  /** A helper another session started from its shell, and how it stands. */
  lane?: LaneInfo | null;
  /** The helpers this session started from its shell. */
  lanes?: LaneInfo[];
  /** UI only: listed under its parent's row rather than on its own. */
  nested?: boolean;
  /** UI only: why a live child run of this session needs the person. */
  child_needs?: string | null;
}

export type Origin = "user" | "coool" | "automation";

/** A command a live session runs in the background (or a foreground one running for a while). */
export interface Shell {
  /** The wrapper shell's pid: what Stop signals. */
  pid: number;
  /** The command as the agent wrote it. */
  command: string;
  /** The Bash call's description, when the transcript call was matched. */
  description?: string;
  /** Process start, epoch ms. */
  started: number;
  /** CPU % of the shell and what it started. */
  cpu: number;
  /** Background output file the transcript named. */
  output?: string;
  /** Last lines of that file (only while the session is on screen). */
  tail?: string[];
  /** A sleep / until poll loop sitting at ~0% CPU for a while. */
  idle_loop?: boolean;
  /** Started with run_in_background (else a long foreground command). */
  background?: boolean;
  /** What it does for the session's helpers, in plain words ("waiting for 2 Codex helpers"); crates/core/src/lanes.rs. */
  label?: string;
  /** The helper lane it runs, read from the command (lanes.rs `shell_lane`): its CLI, model and brief. */
  lane?: ShellLane;
  /** Set on `Session.internal` entries (the CLI's own process, command already unwrapped). */
  internal?: boolean;
  /** Its folder (internal ones only). */
  cwd?: string;
}

/** A shell's lane: `count` launches (a loop counts each); `brief` may read "prompt from /tmp/brief.md". */
export interface ShellLane {
  cli: "codex" | "claude" | "opencode" | "antigravity";
  model: string | null;
  brief: string;
  cwd: string | null;
  count: number;
}

/**
 * A helper a session started from its shell (`codex exec`, `claude -p`): crates/core/src/lanes.rs `LaneInfo`. On the
 * helper's own session as `lane`, on the lead's as `lanes` (with `session` when its session file was found).
 */
export interface LaneInfo {
  parent: string;
  /** The tool call that ran it, and its place among that call's launches. */
  tool: string;
  index: number;
  provider: Provider;
  /** Which CLI ran it: a chat provider's, or a helper-only one (`opencode run`, `agy -p`). Absent from an older backend. */
  cli?: "claude" | "codex" | "opencode" | "antigravity";
  model: string | null;
  cwd: string | null;
  brief: string;
  background: boolean;
  detached: boolean;
  image: boolean;
  /** The call, then its own start and end, epoch ms. */
  at: number;
  started: number;
  ended: number | null;
  state: AgentState;
  session: string | null;
}

export interface PtyInfo {
  id: number;
  provider: Provider;
  cwd: string;
  /** Folder it is grouped under; absent from older backends and the mock. */
  project?: string;
  running: boolean;
  started: number;
}

export type ChatRunState = "idle" | "working" | "waiting_permission";

/** One row of `sessions.chats` (CHAT_SPEC "Tauri contract additions"). */
export interface ChatInfo {
  id: number;
  provider: Provider;
  cwd: string;
  /** Folder it is grouped under; absent from older backends and the mock. */
  project?: string;
  session_id: string | null;
  model: string | null;
  permission_mode?: string | null;
  state: ChatRunState;
  running: boolean;
  /** CLI process id (additive; real backend only). */
  pid?: number | null;
  /** A Ladder helper started by another chat's `spawn` (APP_SPEC "Ladder"). */
  helper?: import("./ladderHelpers").HelperInfo | null;
  /** coool's chat host runs it (APP_SPEC "Chats that outlive the app"). */
  hosted?: boolean;
  /** The person set it to read only (a Codex sandbox mode: its approval policy doesn't show it). */
  read_only?: boolean;
  /** It keeps running when coool quits (hosted, with "Keep chats running when coool quits" on). */
  kept?: boolean;
  /** Claude Platform: the id of the API key it is billed to; absent: the subscription. */
  account?: string | null;
  /** CHAT_SPEC "Usage limits": its latest usage limit and what became of it (absent: none). */
  limit?: import("./limitRules").LimitStatus | null;
}

export interface Snapshot {
  sessions: Session[];
  pending: number[];
  /** true while the backend is still parsing transcripts in the background. Missing = false. */
  loading?: boolean;
  ptys?: PtyInfo[];
  chats?: ChatInfo[];
  /** Plan usage per provider (CHAT_SPEC "Plan usage"); missing = nothing known. */
  usage?: { claude: PlanUsage | null; codex: PlanUsage | null };
  /** Settings: "Show runs started by agents or other tools". Missing = false. */
  show_automation?: boolean;
}

// ---------- plan usage ----------

export interface UsageWindow {
  id: string;
  label: string;
  kind: string;
  /** 0-100; null once the window has reset since the reading. */
  used_percent: number | null;
  resets_ms: number | null;
  window_minutes: number | null;
  model: string | null;
  /** As the CLI says it ("normal" | "warning" | "critical" | "limited" ...): free text. */
  severity: string | null;
  binding: boolean | null;
  as_of_ms: number;
  detail: string | null;
}

export interface UsageCredits {
  enabled: boolean | null;
  unlimited: boolean | null;
  balance: string | null;
  used: number | string | null;
  limit: number | string | null;
  used_percent: number | null;
  currency: string | null;
  detail: string | null;
}

export interface PlanUsage {
  provider: Provider;
  plan: string | null;
  windows: UsageWindow[];
  credits: UsageCredits | null;
  /** Codex: free full resets (5-hour + weekly) the account can redeem. */
  reset_credits: number | null;
  /** Codex: when the soonest-expiring available reset credit expires (ms); null when unknown or none expire. */
  reset_credits_expire_ms: number | null;
  fetched_ms: number;
  source: string;
  stale: boolean;
  error: string | null;
}

/** What redeeming a Codex reset credit did (`usage_reset_codex`). */
export type ResetOutcome = "reset" | "nothing_to_reset" | "no_credit" | "already_redeemed";

export type PlanUsages = { claude: PlanUsage | null; codex: PlanUsage | null };

// ---------- chat events (CHAT_SPEC "Events"), exactly as the backend serializes them ----------

export interface SlashCommand {
  name: string;
  description: string;
}
export interface ModelOption {
  id: string;
  label: string;
}
/** Where a slash command runs (the `commands` event). */
export type CommandKind = "command" | "skill" | "terminal";
export interface CommandInfo {
  name: string;
  description: string;
  argument_hint: string;
  aliases: string[];
  kind: CommandKind;
}
export interface QuestionOption {
  label: string;
  description: string;
}
/** One question the agent asks (Claude's AskUserQuestion, Codex's request_user_input). */
export interface Question {
  id: string;
  header: string;
  question: string;
  options: QuestionOption[];
  multi_select: boolean;
  allow_other: boolean;
  secret: boolean;
}
/** A "don't ask again" choice the CLI offers on a permission request. */
export interface RememberOption {
  id: string;
  /** Button text, e.g. "Allow all edits in this chat". */
  label: string;
  /** Exactly what changes and where it is kept. */
  detail: string;
  /** chat: this chat only; project / user: saved to `file`. */
  scope: "chat" | "project" | "user";
  file: string | null;
  /** Set when choosing it switches the chat's permission mode. */
  mode: string | null;
  rules: string[];
}
interface Ev {
  seq: number;
  ts: number;
}
/** Why a chat's conversation couldn't be opened (CHAT_SPEC `open_failed`): newer_cli: saved by a newer CLI than the
 * one installed; not_found: the CLI has no such saved conversation; exited: the CLI stopped first. */
export type OpenFailure = "newer_cli" | "not_found" | "exited" | "other";
export type ChatEvent = Ev &
  (
    | {
        type: "ready";
        session_id: string | null;
        model: string | null;
        cwd: string;
        permission_mode: string | null;
        slash_commands: SlashCommand[];
        models: ModelOption[];
        agents: string[];
        context_window: number | null;
      }
    | { type: "user_message"; id: string; text: string; steer?: boolean; note_id?: string | null; attachments?: Attachment[] }
    | { type: "text_delta"; message_id: string; text: string; parent_tool_id: string | null }
    | { type: "thinking_delta"; message_id: string; text: string; parent_tool_id: string | null }
    | { type: "assistant_message"; id: string; text: string; model: string | null; parent_tool_id: string | null }
    | { type: "tool_start"; id: string; name: string; summary: string; input: unknown; parent_tool_id: string | null }
    | { type: "tool_end"; id: string; ok: boolean; output: string; artifact?: ArtifactInfo }
    | { type: "permission_request"; request_id: string; tool: string; summary: string; input: unknown; remember?: RememberOption[] }
    /** CHAT_SPEC "Harmless file commands": coool's judge allowed this shell request once, in place of asking. */
    | { type: "auto_allowed"; request_id: string; tool: string; command: string; reason: string }
    | { type: "usage"; model: string | null; tokens: Tokens; context_window: number | null }
    | { type: "live_output"; tokens: number }
    /** A `design_apply` call as the agent writes it (pieces of its JSON, joined in order): lib/design/sketches.ts. */
    | { type: "tool_input"; id: string; name: string; delta: string; parent_tool_id: string | null }
    | { type: "agent_total"; tool_id: string; tokens: number }
    /** The Agent calls whose background sub-agents are still at work (their calls returned at once); also past the turn's end. */
    | { type: "agents_running"; tool_ids: string[] }
    | { type: "state"; state: ChatRunState }
    | { type: "turn_end"; duration_ms: number; ok: boolean }
    /** CHAT_SPEC "Carrying a chat on": where the turn about to end can be forked from natively (just before its turn_end). */
    | { type: "fork_point"; at: string }
    /** Claude Platform: what an API-key chat's turn cost, by the CLI's own count (APP_SPEC "Claude Platform"). */
    | { type: "cost"; usd: number }
    | { type: "compacting"; active: boolean }
    | { type: "notice"; level: "info" | "warn" | "error"; text: string; needs_terminal: boolean }
    | { type: "exited"; code: number | null }
    /** The person restarted the chat (CHAT_SPEC "Restart"): the CLI that exited runs again on the same conversation. */
    | { type: "restarted" }
    | { type: "open_failed"; error: string; reason: OpenFailure; cli_version: string | null; resumed: boolean; unsent: { id: string; text: string }[] }
    | { type: "question"; request_id: string; questions: Question[] }
    | { type: "commands"; commands: CommandInfo[] }
    /** CHAT_SPEC "Effort": what the chat runs at, its model's levels, and Claude's ultracode (null: not on offer). */
    | { type: "effort"; level: string | null; levels: string[]; ultracode: boolean | null }
    /** CHAT_SPEC "Usage limits": the turn failed on the plan's limit, and what became of it. */
    | import("./limitRules").LimitEvent
  );

export interface ChatOptions {
  provider: Provider;
  cwd: string;
  resume?: string | null;
  model?: string | null;
  permission_mode?: string | null;
  /** Ladder (APP_SPEC "Ladder"): the tier table and limits handed to the CLI at launch; null/absent: off. */
  ladder?: import("./ladderTiers").LadderOptions | null;
  /** The coool context (APP_SPEC "coool context"): `{}` on (the backend fills in what the chat has); null/absent: off. */
  context?: Record<string, never> | null;
  /** Claude Platform (APP_SPEC "Claude Platform"): a key's id, or "subscription"; null/absent: the default (a resumed
   *  session's own account, else the folder's default). */
  account?: string | null;
  /** CHAT_SPEC "Carrying a chat on": a native fork of the conversation `resume` names (`at`: a turn's fork point). */
  fork?: { at?: string | null } | null;
}

/** Claude Platform (APP_SPEC "Claude Platform"): an API key as the page may see it (never the key itself). */
export interface PlatformKey {
  id: string;
  name: string;
  /** Its last four characters; null for Assist's key (its value isn't read to list it). */
  last4: string | null;
  /** Assist's key (Settings > Assist), offered as one more choice. */
  assist: boolean;
}

export interface PlatformStatus {
  keys: PlatformKey[];
  /** Folder -> key id: chats started there run on that key unless chosen otherwise (subfolders too). */
  folders: Record<string, string>;
}

export interface InsightsStatus {
  enabled: boolean;
  has_key: boolean;
  /** Last API error (real backend only). */
  error?: string | null;
  /** UI-side: false when the backend has no insights commands yet. */
  available?: boolean;
}

export interface Environment {
  home: string;
  claude: string | null;
  codex: string | null;
  /** The providers a new chat may be started on now (absent on older backends: Claude and Codex). */
  chat_providers?: Provider[];
}

// ---------- git history (crates/core/src/gitlog.rs) ----------

export interface TrailCommit {
  sha: string;
  short: string;
  subject: string;
  author: string;
  /** Author time, epoch ms. */
  time_ms: number;
  /** Changed paths (repository-relative), at most 6. */
  files: string[];
  files_more: number;
  /** Branches and tags at this commit. */
  refs: string[];
  /** Merge commits: the side branch it brought in. */
  merge: { from: string | null; commits: TrailCommit[]; more: number } | null;
}

export interface GitTrail {
  root: string;
  /** null when HEAD is detached. */
  branch: string | null;
  head: string | null;
  /** Newest first, along the first-parent line. */
  commits: TrailCommit[];
  more: boolean;
  /** Paths with uncommitted changes, when known. */
  uncommitted: number | null;
}

export const sessionKey = (s: Pick<Session, "provider" | "id">) => `${s.provider}:${s.id}`;
