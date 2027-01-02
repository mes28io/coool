// One interface, two implementations: the Tauri shell, or a built-in mock
// when running in a plain browser (`pnpm dev`). See docs/APP_SPEC.md.

import { type DeltaWire, type FullWire, SessionsMerge, type Trace } from "./sessionsMerge";
import type { ExplainReply, ExplainRequest } from "./explain";
import { sendCarrying } from "./carried";
import type { ChatEvent, ChatOptions, ContextMap, Environment, GitTrail, InsightsStatus, PlatformStatus, Provider, ResetOutcome, Snapshot } from "./types";
import type { MotionHints } from "./motion";
import type { SettingsBackend } from "./settingsTypes";
import { countIpc } from "./perfCount";
import type { UpdateStatus, UpdateWelcome } from "./updateView";
import type { CutChat, LifeStatus } from "./lifeRules";
import type { AttachAdded, AttachPreview, Attachment } from "./attachRules";
import type { MediaKind } from "./mediaRules";

/** `media_grant`: one path's URL, or why it isn't served. */
export interface MediaGrant {
  path: string;
  name: string;
  url?: string;
  thumb?: string;
  kind?: MediaKind;
  mime?: string;
  size: number;
  /** The file on disk (symlinks resolved). */
  real?: string;
  error?: string;
}
import type { ChangesWire, FileChange, Outcome } from "./changesRules";
import type { HistoryBackend } from "./history";
import type { InvokeArgs, InvokeOptions } from "@tauri-apps/api/core";

/** Which session's changes, and which part (crates/core/src/changes; `changes_load` and the rest). */
export interface ChangesReq {
  provider: Provider;
  sessionId: string;
  agents: string[];
  cwd: string;
  scope: string;
  external: boolean;
}
import type { CtxCreate, CtxFile, CtxOverview, CtxSaveReply, CtxStamp, CtxTarget } from "./chatContext";
import type { CheckpointsState, RewindApplied, RewindPlan } from "./rewindRules";

/** The chat a rewind is about (its session, folder and, when open in coool, its live chat id). */
export interface RewindTarget {
  provider: Provider;
  sessionId: string;
  cwd: string;
  agents: string[];
  chat: number | null;
}
import type { FoldersBackend } from "./folders";
import type { DesignChanged, DesignFile, DesignNote, DesignOpenAsk, DesignOpened, DesignPresence, DesignPreview, DesignRenderAsk, DesignView, FontFamily, Op } from "./design/types";

export interface PtyChunk {
  id: number;
  bytes: Uint8Array;
  /** Absolute end offset of this chunk in the PTY byte stream. */
  offset: number;
}

type Unlisten = () => void;

/** A command the current backend build does not have yet (wiring lands later). */
export class NotAvailable extends Error {
  constructor(public command: string) {
    super(`${command.replace(/_/g, " ")} is not available in this build of coool yet`);
    this.name = "NotAvailable";
  }
}
export const isNotAvailable = (e: unknown): e is NotAvailable => e instanceof NotAvailable;

export interface ChatBatch {
  id: number;
  events: ChatEvent[];
}

/** The Settings page's calls are in settingsTypes.ts. */
/** What a quit or an update's restart stops, and the working chats the chat host keeps running across it. */
export interface QuitCounts {
  stop: number;
  keep: number;
}

/** Plan pages coool may open in the person's browser (also in src-tauri/capabilities/default.json). */
export const PLAN_PAGES = ["https://opencode.ai/console/go"];

export interface Backend extends SettingsBackend, FoldersBackend, HistoryBackend {
  kind: "tauri" | "mock";
  listSessions(): Promise<Snapshot>;
  spawnSession(a: { provider: Provider; cwd: string; args?: string[]; rows: number; cols: number }): Promise<number>;
  resumeSession(a: { provider: Provider; sessionId: string; cwd: string; rows: number; cols: number }): Promise<number>;
  ptyWrite(id: number, data: string): Promise<void>;
  ptyResize(id: number, rows: number, cols: number): Promise<void>;
  ptyReplay(id: number): Promise<{ bytes: Uint8Array; offset: number }>;
  sendPrompt(id: number, text: string): Promise<void>;
  stopSession(a: { managed?: number | null; pid?: number | null }): Promise<void>;
  /** Stop a background shell (only a pid listed in some live session's `shells`). */
  stopShell(pid: number): Promise<void>;
  /** CHAT_SPEC "Session titles": name a session in coool (pinned), or `null` / blank to go back to its automatic title. */
  renameSession(provider: Provider, id: string, name: string | null): Promise<void>;
  /** The session ids on screen: only their shells get output tails. */
  shellsFocus(ids: string[]): Promise<void>;
  pickFolder(): Promise<string | null>;
  environment(): Promise<Environment>;
  /** A project's recent git history for Mission control's commit trail (read-only; crates/core/src/gitlog.rs). Rejects when `path` is not in a repository. */
  gitTrail(path: string): Promise<GitTrail>;
  /** What fills a session's (or one of its subagents') context window, for the open Models panel only (crates/core/src/context.rs). */
  contextMap(a: { provider: Provider; sessionId: string; agentId?: string | null; cwd?: string }): Promise<ContextMap>;
  // ---- the Changes view (crates/core/src/changes, app/src-tauri/src/changes.rs) ----
  /** `since`: the revision the page has (0: all); `summary`: counts and turns only. */
  changesLoad(t: ChangesReq, since?: number, summary?: boolean): Promise<ChangesWire>;
  /** Undo a hunk, a file, or (file null) every file of the scope. `force`: the person said "anyway". */
  changesUndo(t: ChangesReq, file: string | null, hunk: string | null, force: boolean): Promise<Outcome>;
  /** Keep (mark reviewed) a hunk, a file or every file of the scope; `stage` also runs `git add`; `unkeep` takes it back. */
  changesKeep(t: ChangesReq, file: string | null, hunk: string | null, stage: boolean, unkeep: boolean): Promise<Outcome>;
  /** The notes about files edited again after an undo were sent. */
  changesTold(t: ChangesReq, paths: string[]): Promise<void>;
  /** `git commit` of what is staged in the folder's repository (never pushes). */
  changesCommit(cwd: string, message: string): Promise<Outcome>;
  /** A pending edit (a permission request) as the diff it would make on the file now. */
  changesPreview(cwd: string, tool: string, input: unknown): Promise<FileChange[]>;
  /** Open a file of the folder at a line in the editor from Settings. */
  changesOpen(cwd: string, path: string, line: number): Promise<void>;
  // ---- checkpoints and rewind (crates/core/src/checkpoints, app/src-tauri/src/rewind.rs) ----
  /** Whether the chat's folder gets checkpoints (and why not), and the chat's rewinds. */
  checkpointsState(t: RewindTarget): Promise<CheckpointsState>;
  /** What rewinding to before the turn sent at `at` would do. */
  rewindPlan(t: RewindTarget, at: number): Promise<RewindPlan>;
  /** Rewind (files and conversation), or `filesOnly`: only the plan the person confirmed (`token`, from the plan).
   *  If the files changed since, nothing is done and `changed` holds the plan now. */
  rewindApply(t: RewindTarget, at: number, filesOnly: boolean, token?: string): Promise<RewindApplied>;
  /** The files the latest rewind not undone yet changed, back as they were before it (`to`: that rewind's time). */
  rewindUndo(t: RewindTarget, to?: number): Promise<RewindApplied>;
  // ---- the Context panel (crates/core/src/chatctx: the lookup and the allow-list are there) ----
  /** What the chat's agent starts with: folder, instructions, memory, skills, what coool adds. */
  chatContext(target: CtxTarget): Promise<CtxOverview>;
  /** One file of it (refused unless the allow-list has it). */
  chatContextRead(target: CtxTarget, path: string): Promise<CtxFile>;
  /** Saves an edit atomically; "changed" (nothing written) when the file changed on disk since `stamp`. */
  chatContextSave(target: CtxTarget, path: string, text: string, stamp: CtxStamp | null): Promise<CtxSaveReply>;
  /** A new memory file / skill / instruction file: its path. */
  chatContextCreate(target: CtxTarget, create: CtxCreate): Promise<string>;
  /** To the Trash (a skill: its folder): what went. */
  chatContextTrash(target: CtxTarget, path: string): Promise<string>;
  chatContextReveal(target: CtxTarget, path: string): Promise<void>;
  quit(): Promise<void>;
  /** What quitting (or an update's restart) would stop, and the working chats that keep running in the chat host. */
  quitCounts(): Promise<QuitCounts>;
  /** "Stop all chats": every chat and terminal session coool runs, hosted ones too, without quitting. */
  stopAllChats(): Promise<void>;
  // ---- the updater (app/src-tauri/src/update/, lib/update.ts) ----
  /** What the updater knows (no network); null when this backend has no updater. */
  updateStatus(): Promise<UpdateStatus | null>;
  /** Checks coool, Claude Code and Codex now; installs what the switches allow, in the background. */
  updateCheck(): Promise<UpdateStatus | null>;
  /** Settings: keep coool (app) / the CLIs (cli) up to date. */
  updateSetAuto(o: { app?: boolean; cli?: boolean }): Promise<void>;
  /** Downloads and installs coool's newer version beside the running app (automatic updates off). */
  updateInstall(): Promise<void>;
  /** Updates one CLI now (it waits while its sessions run). */
  updateCliNow(provider: Provider): Promise<void>;
  /** Restarts into the installed update (stops what coool runs, as Quit does). */
  updateRestart(): Promise<void>;
  /** "Start coool now" on the launch update screen: the app starts, the download carries on. False once too late. */
  updateLaunchSkip(): Promise<boolean>;
  /** "Updated to": what the restart into this version came from, once per launch (null after, or on a normal launch). */
  updateWelcome(): Promise<UpdateWelcome | null>;
  /** How the last run ended, the notice to show once, a safe start (app/src-tauri/src/life.rs). Null: no record. */
  lifeStatus(): Promise<LifeStatus | null>;
  /** Chats the last quit cut off in the middle of a turn (answered once per launch, a few seconds after it). */
  chatsCut(): Promise<CutChat[]>;
  /** "Copy details": the record of the last unexpected close (redacted, local only). */
  lifeDetails(): Promise<string>;
  lifeDismiss(): Promise<void>;
  /** "Start normally" after a safe start: what it held back starts now. */
  lifeStartNormally(): Promise<void>;
  /** The page's heartbeat (the watchdog reloads a page that stops beating while in front). */
  lifeBeat(): Promise<void>;
  /** Self-test only (the `relaunch` scenario). */
  lifeSelftestInfo(): Promise<Record<string, unknown> | null>;
  onUpdateState(cb: (s: UpdateStatus) => void): Unlisten;
  onSessions(cb: (s: Snapshot) => void): Unlisten;
  onPtyOutput(cb: (c: PtyChunk) => void): Unlisten;
  onPtyExit(cb: (id: number) => void): Unlisten;
  onConfirmQuit(cb: () => void): Unlisten;
  /** The Edit menu's Undo (⌘Z): the page undoes a settle or snooze itself, or hands it back with `editUndo`. */
  onMenuUndo?(cb: () => void): Unlisten;
  /** The native undo (`undo:` up the responder chain), as the Edit menu's predefined Undo does it. */
  editUndo?(): Promise<void>;
  /** The Edit menu's Redo (⇧⌘Z): the page redoes itself (Design mode) or hands it back with `editRedo`. */
  onMenuRedo?(cb: () => void): Unlisten;
  /** The native redo (`redo:` up the responder chain). */
  editRedo?(): Promise<void>;
  /** Ask for a plan-usage reading now; the result arrives with a later `sessions` payload. */
  usageRefresh(provider: Provider): Promise<void>;
  /**
   * Spend one Codex rate-limit reset credit (only after the person confirms), then re-probe Codex usage.
   * `idempotencyKey` is one per attempt: reuse it when retrying that attempt so a retry never spends a second credit.
   */
  usageResetCodex(idempotencyKey: string): Promise<ResetOutcome>;

  // ---- chat sessions (CHAT_SPEC "Tauri contract additions") ----
  startChat(opts: ChatOptions): Promise<number>;
  /** A prompt; `attachments` (already added with `attachPaths` / `attachBytes`) go with it (crates/core/src/attach.rs). */
  chatSend(id: number, text: string, attachments?: Attachment[]): Promise<void>;
  /** Dropped or picked files: each one's attachment, or why it can't be added. */
  attachPaths(paths: string[]): Promise<AttachAdded[]>;
  /** Pasted content (base64) without a path of its own. */
  attachBytes(name: string, data: string): Promise<Attachment>;
  /** An attached image as a `data:` URL, by key: coool's store, else that session's transcript. */
  attachImage(key: string, provider?: Provider | null, session?: string | null): Promise<string>;
  /** A preview of a file the person clicked; `imagesOnly` for paths an agent wrote. */
  attachPreview(path: string, imagesOnly?: boolean, root?: string | null): Promise<AttachPreview>;
  /** Shows a file in Finder. */
  attachReveal(path: string): Promise<void>;
  /** URLs (`coool-media://`) for a chat's media files; each path checked against what the chat references (CHAT_SPEC "Media"). */
  mediaGrant(scope: { chat?: number | null; session?: string | null }, paths: string[]): Promise<MediaGrant[]>;
  /** Reveal / copy (to the pasteboard, as files) a granted file, by its token. */
  mediaReveal(token: string): Promise<void>;
  mediaCopy(tokens: string[]): Promise<void>;
  chatInterrupt(id: number): Promise<void>;
  /** A choice on a chat's usage-limit notice (CHAT_SPEC "Usage limits"). Optional: a backend without it shows no buttons. */
  chatLimit?(id: number, action: import("./limitRules").LimitAction): Promise<void>;
  /** Steer a running turn: `now: false` delivers at the next step boundary, `now: true` interrupts the current step. Returns the note id. */
  chatSteer(id: number, text: string, now: boolean, attachments?: Attachment[]): Promise<string>;
  chatSteerCancel(id: number, noteId: string): Promise<void>;
  chatSetModel(id: number, model: string): Promise<void>;
  /** CHAT_SPEC "Effort": for this chat only; what is left out stays as it is. */
  chatSetEffort(id: number, e: { level?: string; ultracode?: boolean }): Promise<void>;
  chatSetPermissionMode(id: number, mode: string): Promise<void>;
  /** `remember`: a `permission_request.remember` option id to apply (allows). */
  chatRespondPermission(id: number, requestId: string, allow: boolean, always: boolean, remember?: string | null): Promise<void>;
  /** Answers to a `question` event: per question, in order, the picked labels and/or typed text. */
  chatRespondQuestion(id: number, requestId: string, answers: string[][]): Promise<void>;
  chatStop(id: number): Promise<void>;
  /** Restart the chat's CLI on the same conversation, in the same chat (CHAT_SPEC "Restart"); `message` is sent once it is back.
   *  `ladder`: the chat's Ladder rebuilt from today's Settings and CLIs (APP_SPEC "Ladder 3.1"); the backend applies it
   *  only to a chat whose Ladder is on. */
  chatRestart(id: number, message?: string | null, ladder?: import("./ladderTiers").LadderOptions | null): Promise<void>;
  chatReplay(id: number): Promise<{ events: ChatEvent[]; seq: number }>;
  /** Opens the chat's session in a PTY via resume; returns the PTY id. */
  openInTerminal(id: number): Promise<number>;
  onChatEvent(cb: (b: ChatBatch) => void): Unlisten;

  // ---- Claude Platform (APP_SPEC "Claude Platform") ----
  platformStatus(): Promise<PlatformStatus>;
  /** Stores the key in the Keychain; only its name and last four come back. */
  platformAddKey(name: string, key: string): Promise<{ id: string; name: string; last4: string }>;
  platformRenameKey(id: string, name: string): Promise<void>;
  platformRemoveKey(id: string): Promise<void>;
  /** `account`: a key's id, or null to have the folder use the subscription. */
  platformSetFolder(folder: string, account: string | null): Promise<void>;
  /** The account a chat started in `cwd` (resuming `resume`) gets with no choice made; null: the subscription. */
  platformDefault(cwd: string, resume?: string | null): Promise<string | null>;

  // ---- AI insights (CHAT_SPEC "AI insights") ----
  insightsStatus(): Promise<InsightsStatus>;
  insightsSetKey(key: string): Promise<void>;
  insightsClearKey(): Promise<void>;
  insightsSetEnabled(enabled: boolean): Promise<void>;
  /** The AI read of one permission request (CHAT_SPEC "What this does and why"; cached by request id in the backend). */
  explainRequest(req: ExplainRequest): Promise<ExplainReply>;

  /** Settings: "Show runs started by agents or other tools" (persisted; echoed in `Snapshot.show_automation`). */
  setShowAutomation(enabled: boolean): Promise<void>;

  /** Settings: the device pilot's decision log, kept locally for training (APP_SPEC "Device pilot"). */
  pilotLogStatus(): Promise<PilotLogStatus>;
  pilotLogSetEnabled(enabled: boolean): Promise<PilotLogStatus>;
  /** Shows the log's folder in Finder. */
  pilotLogReveal(): Promise<void>;
  /** Deletes the decision logs (the muscle memory stays). */
  pilotLogDelete(): Promise<PilotLogStatus>;

  /** Device hints for "Reduce motion: Auto" (null when the build can't tell); pushed again when they change. */
  motionHints(): Promise<MotionHints | null>;
  /** Ladder: the CLIs (installed, version, logged in), Codex's image tool and model list (APP_SPEC "Ladder"). */
  ladderStatus(): Promise<import("./ladder").LadderStatus | null>;
  /** Whether coool's own Antigravity sign-in is there (its file's presence; APP_SPEC "Ladder 3.15"). */
  agySignedIn(): Promise<boolean>;
  /** "Sign in to Antigravity for coool": opens a Terminal window running agy's own sign-in inside coool's wall. */
  agySignIn(): Promise<void>;
  /** A usage view's refresh button: reads that helper-only CLI again now (ignored within a few seconds of its last read). */
  ladderRefresh(cli: "opencode" | "antigravity"): Promise<import("./ladder").LadderStatus>;
  /** A usage view opened: the backend reads OpenCode's and Antigravity's usage again if it is stale (answer: `onLadderStatus`). */
  ladderUsageOpened?(): Promise<void>;
  /** The status after a background read of OpenCode's or Antigravity's usage. */
  onLadderStatus?(cb: (s: import("./ladder").LadderStatus) => void): Unlisten;
  /** Ladder's lane helpers (`spawn` on OpenCode or Antigravity; lib/laneHelpers.ts). Optional: an older build has none. */
  laneHelpers?(): Promise<import("./laneHelpers").LaneHelperRow[]>;
  /** A lane helper's transcript from byte offset `from`. */
  laneHelperLog?(id: number, from: number): Promise<import("./laneHelpers").LaneLogChunk>;
  /** Stops a lane helper (its whole process); false when it had already ended. */
  laneHelperStop?(id: number): Promise<boolean>;
  onMotionHints(cb: (h: MotionHints) => void): Unlisten;
  /** Ladder's capability profiles: the book (probed / listed / default / set facts) and the last probe runs. */
  ladderCaps(): Promise<import("./ladderCaps").CapsView>;
  /** Changes a default fact (key `<cli>/<model>` or `<cli>`); value null resets it. */
  ladderCapsSet(key: string, field: string, value: unknown): Promise<import("./ladderCaps").CapsView>;
  /** Runs the real probes now (one CLI, or every ready one): minutes. */
  ladderCapsTest(cli?: import("./ladderCaps").CapCli): Promise<import("./ladderCaps").CapsView>;

  /** Whether each artifact's local page is still on disk (by claude.ai URL). */
  artifactStatus(urls: string[]): Promise<Record<string, boolean>>;
  /** Opens the artifact's local copy in its preview window (or focuses the one showing it); false when the local copy is gone. */
  artifactWindow(url: string): Promise<boolean>;
  /** Open a claude.ai artifact link in the default browser (the opener plugin, scoped to https://claude.ai/*). */
  openArtifact(url: string): Promise<void>;
  /** Open a plan's own usage page in the default browser (only the pages in `PLAN_PAGES`; the opener plugin is scoped to them). */
  openPlanPage(url: string): Promise<void>;

  // ---- In-app browser (APP_SPEC "Browser panel"; app/src-tauri/src/browser.rs) ----
  /** Whether web pages show in a native child webview (Tauri); the browser mock frames them instead. */
  nativeBrowser: boolean;
  /** Opens an http(s) page in a new child webview at `bounds` (CSS px of the window); returns its id. */
  browserOpen(url: string, bounds: BrowserBounds): Promise<string>;
  browserBounds(id: string, bounds: BrowserBounds): Promise<void>;
  browserNavigate(id: string, url: string): Promise<void>;
  browserGo(id: string, action: "back" | "forward" | "reload" | "stop"): Promise<void>;
  /** Asks for a `browser-state` now (in-page navigations announce nothing). */
  browserPoll(id: string): Promise<void>;
  browserClose(id: string): Promise<void>;
  /** "Open in default browser": the page that webview shows, validated in Rust. */
  browserOpenExternal(id: string): Promise<void>;
  onBrowserState(cb: (s: BrowserState) => void): Unlisten;
  /** A webview the backend closed itself (too many alive). */
  onBrowserClosed(cb: (id: string) => void): Unlisten;
  /** A page asked for a new window that opens as a tab (`target=_blank`, `window.open` without a size); `id` is its panel webview. */
  onBrowserNewTab(cb: (t: { id: string; url: string }) => void): Unlisten;
  /** A chat's browser tabs, for its agent's `browser_*` tools (device/web.rs): they act on the active tab. */
  browserAgentSync(chat: number, tabs: BrowserAgentTab[], active: number | null): Promise<void>;
  /** The agent's tools asking the panel to open / show / switch / close a tab (lib/browserAgent.ts answers). */
  onBrowserAgent(cb: (r: BrowserAgentRequest) => void): Unlisten;
  /** A chat's agent acted on its browser panel (the panel shows it). */
  onBrowserActivity(cb: (a: BrowserActivity) => void): Unlisten;
  /** The chat's turn ended: its cursors in the Browser panel's page rest, then fade (device/web.rs). */
  browserPresenceEnd(chat: number): Promise<void>;
  /** coool's Reduce motion, for what the backend draws itself (the page cursors). */
  presenceMotion(reduce: boolean): Promise<void>;
  /** A `pilot_run` of a chat's agent, after each step and at its end (device/pilot). */
  onPilotProgress(cb: (p: PilotProgress) => void): Unlisten;

  // ---- iPhone: the iOS Simulator in the right panel (components/DevicePanel.tsx) ----
  /** The simulators (coool's own first); `available: false` with a reason when there is no Xcode / not macOS. */
  simDevices(): Promise<SimList>;
  /** Makes coool's own simulator ("coool iPhone") if there is none; returns its udid. */
  simEnsureDevice(): Promise<string>;
  /** Resolves once the device is booted. */
  simBoot(udid: string): Promise<void>;
  simShutdown(udid: string): Promise<void>;
  /** Streams the device's screen as JPEG frames to `onFrame` until `simDetach`; `w`/`h` in points. */
  simAttach(udid: string, onFrame: (jpeg: ArrayBuffer) => void): Promise<{ w: number; h: number; scale: number; stream: number }>;
  simDetach(udid: string, stream: number): Promise<void>;
  simInput(udid: string, input: SimInput): Promise<void>;
  /** The device a chat's agent tools act on (the one its panel shows); null unbinds. */
  simBind(chat: number, udid: string | null): Promise<void>;
  onSimActivity(cb: (a: SimActivity) => void): Unlisten;
  onSimState(cb: (s: { udid: string; state: string }) => void): Unlisten;

  // ---- Mac: a sandboxed macOS VM in the right panel (components/MacPanel.tsx) ----
  /** The VM's status; `available: false` with a reason when this Mac can't run it, `state: "absent"` before install. */
  macStatus(): Promise<MacStatus>;
  /** Downloads and installs macOS (~16 GB, 20+ min); progress arrives as `mac-state`. Resolves when done. */
  macInstall(): Promise<void>;
  /** Resolves once the Mac is up and ready (the first boot also runs setup; `mac-state.step` says what it is doing). */
  /** Shuts the Mac down if it runs, then deletes its disk, files and any cached download; the status goes back to "absent". Resolves with the bytes freed. */
  macDelete(): Promise<{ freed: number }>;
  /** Cancel on the download prompt an agent's `mac_install` opened (Install is `macInstall`). */
  macDeclineInstall(): Promise<void>;
  macBoot(): Promise<void>;
  macShutdown(): Promise<void>;
  /** Streams the guest screen as JPEG frames to `onFrame` (on change, plus one every ~2 s) until `macDetach`; `w`/`h` in guest pixels. */
  macAttach(onFrame: (jpeg: ArrayBuffer) => void): Promise<{ w: number; h: number; stream: number }>;
  macDetach(stream: number): Promise<void>;
  /** The person's input into the Mac panel, applied in this order (one call at a time keeps the order: see MacScreen). */
  macInput(inputs: MacInput[]): Promise<void>;
  /** The Mac panel shows for this chat (`on`), or was closed: the chat's agent tools act on the Mac while bound. */
  macBind(chat: number, on: boolean): Promise<void>;
  /** Every key goes to the Mac (`on`): coool's own menu key equivalents (Cmd+Q, Cmd+C, Cmd+H...) step aside until off. */
  macCapture(on: boolean): Promise<void>;
  /** The Mac's network switch: reads it, or sets it (`on`, `local`, `off`); applies now when it can, else at next boot. */
  macNetwork(mode?: MacNetworkMode): Promise<MacNetwork>;
  /** A partial status (state, progress, step, error) to merge into the last `macStatus`. */
  onMacState(cb: (s: Partial<MacStatus>) => void): Unlisten;
  /** An agent (chat) called `mac_install`: its Mac panel should open on the download prompt. */
  onMacInstallAsk(cb: (a: { chat: number }) => void): Unlisten;

  // ---- 3D panel (APP_SPEC "3D panel (Davids View)"; app/src-tauri/src/view3d/) ----
  /** Whether the 3D page shows in a native child webview (Tauri); the browser mock frames a stand-in page instead. */
  nativeView3d: boolean;
  /** Panel `key` shows the 3D engine of `project` (for `chat`'s agent): it starts unless it runs. */
  view3dOpen(key: string, project: string, chat: number | null): Promise<View3dOpened>;
  /** Panel `key` closed: its project's engine stops a few minutes after its last panel. */
  view3dClose(key: string): Promise<void>;
  view3dRestart(project: string): Promise<View3dState>;
  view3dStop(project: string): Promise<void>;
  view3dReveal(project: string): Promise<void>;
  view3dOpenBlender(project: string): Promise<void>;
  /** An engine's state changed (`project`: the real folder, as `view3dOpen` returned it). */
  onView3dState(cb: (s: View3dOpened) => void): Unlisten;
  /** The 3D safety judge blocked something or the person denied it (APP_SPEC "3D safety"). */
  onView3dJudge(cb: (e: View3dJudgeEvent) => void): Unlisten;
  /** A chat's agent called a davids tool while its 3D panel was closed: open it (the engine is already starting). */
  onView3dOpenAsk(cb: (a: { chat: number; project: string }) => void): Unlisten;
  view3dViewOpen(url: string, theme: "dark" | "light", bounds: BrowserBounds): Promise<string>;
  view3dViewBounds(id: string, bounds: BrowserBounds): Promise<void>;
  view3dViewNavigate(id: string, url: string, theme: "dark" | "light"): Promise<void>;
  view3dViewClose(id: string): Promise<void>;
  /** What the page posted since the last read (`selection`, `pins`, `stats`, `ready`). */
  view3dViewMessages(id: string): Promise<View3dMessage[]>;

  // ---- Design panel (APP_SPEC "Design panel"; app/src-tauri/src/design/, crates/core/src/design/) ----
  /** The project's design files (`design/*.coool-design.json`), newest first. */
  designList(cwd: string): Promise<DesignFile[]>;
  /** Opens (or with `create`, makes) a design file of the project; `rel` null: the project's only / newest file. */
  designOpen(cwd: string, rel: string | null, create?: boolean): Promise<DesignOpened>;
  /** Applies the person's ops as one undo step (the answer and a `design-changed` event follow). `label`: the step's name ("Move 2 layers"). */
  designApply(cwd: string, rel: string, ops: Op[], label: string): Promise<{ version: number }>;
  /** Where a step's layers would land, without changing the file (a step an agent is still writing). */
  designPreview(cwd: string, rel: string, ops: Record<string, unknown>[], page: string | null): Promise<DesignPreview>;
  designUndo(cwd: string, rel: string): Promise<{ version: number; label?: string } | null>;
  designRedo(cwd: string, rel: string): Promise<{ version: number; label?: string } | null>;
  /** The panel's measured text boxes (real font): corrects the stored boxes, no undo step. */
  designMeasure(cwd: string, rel: string, sizes: Record<string, [number, number]>): Promise<void>;
  /** Watches an open design file: reloads it when something outside coool changed it (design-changed, kind reload); false when it is gone. */
  designCheck(cwd: string, rel: string): Promise<boolean>;
  /** The person's selection, pins and view, for the agent's `design_context` (debounced by the panel). */
  designSync(view: DesignView): Promise<void>;
  /** The panel closed for `chat`: the agent's tools keep working on the file. */
  designUnsync(chat: number): Promise<void>;
  /** A project image as a data URL for the canvas (`rel`: project-relative). */
  designAsset(cwd: string, rel: string): Promise<string>;
  /** Copies a picture the person picked into `design/assets/`; answers its project-relative path and size. */
  designImportImage(cwd: string, from: string): Promise<{ rel: string; w: number; h: number }>;
  /** Writes an export the person asked for: `png` (base64 from the renderer) or `svg` / `react` / `swiftui` (made in Rust). Answers the files written (project-relative). */
  designExport(cwd: string, rel: string, node: string, format: "png" | "jpg" | "pdf" | "svg" | "react" | "swiftui", png?: string): Promise<string[]>;
  /** The renderer's answer to a `design-render` ask. */
  designRenderDone(req: number, png: string | null, error: string | null): Promise<void>;
  /** Shows a file in Finder. */
  designReveal(cwd: string, rel: string): Promise<void>;
  onDesignChanged(cb: (e: DesignChanged) => void): Unlisten;
  onDesignNote(cb: (e: DesignNote) => void): Unlisten;
  onDesignRender(cb: (e: DesignRenderAsk) => void): Unlisten;
  onDesignOpenAsk(cb: (e: DesignOpenAsk) => void): Unlisten;
  /** The system's font families with their styles (the text inspector's list; cached by the backend). */
  designFonts(): Promise<FontFamily[]>;
  /** `design-presence`: an agent points at something (`design_point`). */
  onDesignPresence(cb: (e: DesignPresence) => void): Unlisten;

  /** What projects allowed the agents' device tools to do without asking ("Always in this project"; APP_SPEC "Device permissions"). */
  deviceGrants(): Promise<DeviceGrant[]>;
  /** Revokes a device, a site, or (neither) everything a project allowed. */
  deviceGrantsRevoke(project: string, device?: DeviceKind | null, site?: string | null): Promise<DeviceGrant[]>;
}

export type DeviceKind = "browser" | "iphone" | "mac" | "design";

/** A 3D engine's state (view3d/mod.rs `EngineState`). */
export type View3dState =
  | { state: "starting" }
  | { state: "live"; url: string; version: string; pid: number; blender_pid: number | null }
  | { state: "stopped" }
  | { state: "error"; code: string; message: string; detail: string | null };
/** `view3d-judge`: what the toast says, for the chat's first block. */
export interface View3dJudgeEvent {
  chat: number;
  /** `blocked` (an error toast), `rule_saved` / `rule_removed` (the owner's 3D rules, an info toast). */
  kind: "blocked" | "rule_saved" | "rule_removed";
  text: string;
}
export type View3dOpened = View3dState & { project: string };
/** A message the 3D page posted: `{ type: "selection", objects }`, `{ type: "pins", pins }`, `{ type: "stats", … }`, `{ type: "ready" }`. */
export type View3dMessage = { type: string } & Record<string, unknown>;
export interface DeviceGrant {
  project: string;
  devices: DeviceKind[];
  sites: string[];
}
/** on: the internet and this computer (NAT); local: this computer only (host-only); off: no network device. */
export type MacNetworkMode = "on" | "local" | "off";
export interface MacNetwork {
  network: MacNetworkMode;
  /** What the running Mac has attached now (absent while it is off). */
  networkNow?: MacNetworkMode | null;
  /** When a change takes effect. */
  applies?: "now" | "next boot";
  /** One line of plain truth about what the Mac can reach. */
  truth: string;
}

/** The one line of plain truth about each network setting (the backend's `Network::truth`, for the mock and the panel). */
export const MAC_NETWORK_TRUTH: Record<MacNetworkMode, string> = {
  on: "The Mac reaches the internet and this computer's network services. Anything in its shared folder can leave this computer.",
  local: "The Mac reaches only this computer (a dev server here, for example), not the internet. coool's own tools work.",
  off: "The Mac has no network at all: nothing in it, or in its shared folder, can leave through it. coool's own tools still work.",
};

export type MacState = "absent" | "downloading" | "installing" | "stopped" | "starting" | "setting-up" | "running" | "stopping";
export interface MacStatus {
  available: boolean;
  reason?: string;
  state: MacState;
  installed: boolean;
  provisioned: boolean;
  /** e.g. "macOS 27.0" */
  os?: string;
  cpus?: number;
  memoryMB?: number;
  /** Guest display size in pixels (1x). */
  w: number;
  h: number;
  /** Disk the VM's disk image uses on this Mac. */
  diskBytes?: number;
  /** Everything in the VM's folder takes on this Mac (what deleting the Mac frees). */
  vmBytes?: number;
  /** An agent asked for the Mac to be downloaded and waits for the person's answer. */
  agentAsk?: boolean;
  /** Free space on the volume the VM lives on. */
  free?: number;
  /** Host folder shared into the guest (shows there as "/Volumes/My Shared Files"). */
  sharedDir?: string;
  progress?: { phase: string; fraction?: number; done?: number; total?: number };
  step?: string;
  error?: string;
  /** The network setting (next boot), and what the running Mac has now. */
  network?: MacNetworkMode;
  networkNow?: MacNetworkMode | null;
}
/** Input to the guest, in guest display pixels (top-left origin). `code`: a macOS virtual key code (lib/macKeys.ts). */
export type MacInput =
  | { kind: "pointer"; x: number; y: number; buttons: number }
  | { kind: "scroll"; x: number; y: number; dx: number; dy: number }
  | { kind: "keyDown"; code: number }
  | { kind: "keyUp"; code: number }
  | { kind: "text"; text: string }
  /** Cmd+V with this Mac's clipboard text (the backend puts it on the Mac's pasteboard, then presses Cmd+V there). */
  | { kind: "paste" }
  /** The Mac's copied text to this Mac's clipboard (after Cmd+C / Cmd+X in the Mac). */
  | { kind: "copyBack" };

export interface SimDevice {
  udid: string;
  name: string;
  /** "Booted" | "Shutdown" | "Booting" | "Shutting Down" */
  state: string;
  /** e.g. "iOS 27.0" */
  runtime: string;
  /** e.g. "iPhone 18 Pro" */
  deviceType: string;
  /** One of coool's own devices (named "coool …"). */
  coool: boolean;
}
export interface SimList {
  available: boolean;
  reason?: string;
  devices: SimDevice[];
  /** Before coool's own device exists: the iOS runtime setting it up would use ("iOS 27.0"), or why there is none. */
  runtime?: string;
  noRuntime?: string;
}
export type SimInput =
  | { kind: "touch"; phase: "down" | "move" | "up"; x: number; y: number }
  | { kind: "button"; name: "home" | "lock" | "siri" | "volumeUp" | "volumeDown" }
  | { kind: "key"; name: string; modifiers?: ("shift" | "control" | "option" | "command")[] }
  | { kind: "text"; text: string };
/** Who acted on a device panel (APP_SPEC "Agent presence"; device/presence.rs). */
export interface PresenceActor {
  /** One cursor per actor: a chat's MCP connection, or one of its `pilot_run`s. */
  actor?: string;
  /** `pilot` for a `pilot_run` step, else `agent`. */
  by?: "agent" | "pilot";
  /** A pilot step's decider: `memory` or `haiku`. */
  decider?: string | null;
  /** The chat's provider, when coool started it. */
  provider?: Provider | null;
}
export interface SimActivity extends PresenceActor {
  udid: string;
  /** The coool chat whose agent acted (null: none / the user). */
  chat: number | null;
  source: "agent" | "user";
  /** Sent just before the action starts. `think`: a pilot's decider is choosing; `end`: the actor's run is over. */
  kind: "tap" | "swipe" | "scroll" | "back" | "type" | "press" | "app" | "observe" | "device" | "think" | "end";
  /** Points, like `simInput`'s touches; a swipe goes from (x, y) to (x2, y2). */
  x?: number;
  y?: number;
  x2?: number;
  y2?: number;
  /** What it acts on (an element's name; `press`: the key; `scroll`: the direction; `app`: the action). */
  label?: string;
  /** `type`: the text (dots for a secret field). */
  text?: string;
}

/** One step of a device pilot run (device/pilot/mod.rs `Step`). */
export interface PilotStep {
  n: number;
  /** `memory` (muscle memory), `haiku` (Claude Haiku) or another decider. */
  decider: string;
  action: string;
  verb: string;
  perceive_ms: number;
  decide_ms: number;
  act_ms: number;
  settle_ms: number;
  note?: string;
}
/** A pilot run's state (device/pilot/mod.rs `Outcome`): `status` is final once `end` is set. */
export interface PilotOutcome {
  status: "done" | "stuck" | "surprised" | "out_of_budget";
  verified: boolean;
  reason: string;
  goal: string;
  target: "iphone" | "browser";
  steps: PilotStep[];
  wall_ms: number;
  start_ms: number;
  deciders: Record<string, number>;
  decide_ms: number;
  haiku: string;
  haiku_usd: number;
  checks: [string, boolean][];
}
/** The device pilot's decision log (Settings: "Save pilot decisions for training"). */
export interface PilotLogStatus {
  enabled: boolean;
  /** Its folder (muscle memory and decision logs); null without a data folder. */
  dir: string | null;
  bytes: number;
  files: number;
}
export interface PilotProgress {
  chat: number;
  run: number;
  /** Epoch ms the run started. */
  started: number;
  end: boolean;
  outcome: PilotOutcome;
}

export interface BrowserBounds {
  x: number;
  y: number;
  w: number;
  h: number;
  visible: boolean;
}
export interface BrowserState {
  id: string;
  url: string;
  title: string;
  loading: boolean;
  can_back: boolean;
  can_forward: boolean;
}

export interface BrowserAgentTab {
  tab: number;
  kind: "web" | "start";
  /** Its webview, once there is one. */
  id: string | null;
  url: string;
  title: string;
}
export type BrowserAgentRequest =
  | { chat: number; op: "open" | "new"; url: string }
  | { chat: number; op: "ensure" | "switch" | "close"; tab: number };
export interface BrowserActivity extends PresenceActor {
  chat: number;
  /** The tab it acted on (null: one it is opening). */
  tab: number | null;
  kind: string;
  label?: string | null;
  text?: string | null;
  /** The actor's place among the chat's recent actors: its tint (the page's cursor uses the same). */
  slot?: number;
}

export const isTauri = typeof window !== "undefined" && "__TAURI_INTERNALS__" in window;
export const isMac = typeof navigator !== "undefined" && /Mac/.test(navigator.platform || navigator.userAgent);

export function b64ToBytes(b64: string): Uint8Array {
  const bin = atob(b64);
  const out = new Uint8Array(bin.length);
  for (let i = 0; i < bin.length; i++) out[i] = bin.charCodeAt(i);
  return out;
}

/**
 * How long a call that starts or drives a chat may take before the page gives up on it, in ms. A start waits for the
 * launch's update step and an update of its CLI that is under way (both bounded, update/mod.rs), the chat host to start
 * (10 s) and to answer (30 s); a chat's call waits for its host (30 s).
 */
const START_LIMIT = 6 * 60_000;
const CALL_LIMIT = 45_000;
const CALL_LIMITS: Record<string, number> = {
  start_chat: START_LIMIT,
  resume_session: START_LIMIT,
  spawn_session: START_LIMIT,
  chat_send: CALL_LIMIT,
  chat_steer: CALL_LIMIT,
  chat_steer_cancel: CALL_LIMIT,
  chat_interrupt: CALL_LIMIT,
  chat_stop: CALL_LIMIT,
  chat_set_model: CALL_LIMIT,
  chat_set_effort: CALL_LIMIT,
  chat_set_permission_mode: CALL_LIMIT,
  chat_respond_permission: CALL_LIMIT,
  chat_respond_question: CALL_LIMIT,
  quit_counts: CALL_LIMIT,
  running_count: CALL_LIMIT,
};
const CALL_WHAT: Record<string, string> = { start_chat: "starting the chat", resume_session: "reopening the session", spawn_session: "starting the session", chat_send: "sending the message" };

async function tauriBackend(): Promise<Backend> {
  const core = await import("@tauri-apps/api/core");
  const { Channel } = core;
  // Counted for the self-test's perf scenarios (lib/perfCount.ts).
  const invoke = <T,>(cmd: string, args?: InvokeArgs, opts?: InvokeOptions): Promise<T> => {
    countIpc(cmd);
    const p = core.invoke<T>(cmd, args, opts);
    const ms = CALL_LIMITS[cmd];
    if (!ms) return p;
    // A chat's start and calls go to its CLI (through the chat host when it runs there): an answer that never comes
    // ends as a clear error instead of a box that waits for ever.
    return new Promise<T>((resolve, reject) => {
      const h = setTimeout(() => reject(new Error(`coool didn't answer in ${Math.round(ms / 1000)} s (${CALL_WHAT[cmd] ?? cmd}). Try again; if it keeps happening, quit and reopen coool.`)), ms);
      p.then(
        (v) => (clearTimeout(h), resolve(v)),
        (e) => (clearTimeout(h), reject(e)),
      );
    });
  };
  const { listen } = await import("@tauri-apps/api/event");

  // Tauri's listen() is async; hand back a sync unlisten that also works if
  // called before registration finished.
  const sub = <T>(name: string, cb: (p: T) => void): Unlisten => {
    let off: (() => void) | null = null;
    let dead = false;
    listen<T>(name, (e) => cb(e.payload)).then((u) => (dead ? u() : (off = u)));
    return () => {
      dead = true;
      off?.();
    };
  };

  // Commands added by CHAT_SPEC may not exist in the running backend yet:
  // Tauri rejects those with "Command <name> not found". Turn that into a
  // typed NotAvailable so the UI can fall back instead of crashing.
  const soft = async <T>(cmd: string, args?: Record<string, unknown>): Promise<T> => {
    try {
      return await invoke<T>(cmd, args);
    } catch (e) {
      const msg = String(e);
      if (/not found|unknown command|not allowed|isn't registered|not registered/i.test(msg) && msg.includes(cmd)) throw new NotAvailable(cmd);
      throw e instanceof Error ? e : new Error(msg);
    }
  };

  // ---- sessions: one full payload, then deltas (see SessionsMerge) ----
  const merge = new SessionsMerge();
  const sessionCbs = new Set<(s: Snapshot) => void>();
  let resyncing = false;
  const deliver = (snap: Snapshot, trace?: Trace, kind?: string) => {
    const t0 = performance.now();
    for (const cb of sessionCbs) cb(snap);
    if (!trace) return;
    const recv = Date.now();
    const apply = performance.now() - t0;
    // Roughly when the result is on screen: after the next frame.
    requestAnimationFrame(() =>
      setTimeout(() => {
        const line = `seq=${trace.seq} at=${trace.at} recv=${recv - Math.round(apply)} kind=${kind} lag_ms=${recv - Math.round(apply) - trace.at} apply_ms=${apply.toFixed(2)} paint_ms=${(performance.now() - t0).toFixed(2)}`;
        invoke("trace_sessions", { line }).catch(() => {});
      }, 0),
    );
  };
  const resync = () => {
    if (resyncing) return;
    resyncing = true;
    invoke<FullWire>("list_sessions")
      .then((w) => {
        const snap = merge.full(w);
        if (snap) deliver(snap);
      })
      .catch(() => {})
      .finally(() => (resyncing = false));
  };
  let sessionsSubs: Unlisten[] = [];
  const onSessions = (cb: (s: Snapshot) => void): Unlisten => {
    sessionCbs.add(cb);
    if (sessionCbs.size === 1) {
      sessionsSubs = [
        sub<FullWire>("sessions", (w) => {
          const snap = merge.full(w);
          if (snap) deliver(snap, w.trace, "full");
        }),
        sub<DeltaWire>("sessions-delta", (w) => {
          const r = merge.delta(w);
          if (r === "gap") resync();
          else if (r !== "stale") deliver(r, w.trace, "delta");
        }),
      ];
    }
    return () => {
      sessionCbs.delete(cb);
      if (sessionCbs.size === 0) {
        sessionsSubs.forEach((u) => u());
        sessionsSubs = [];
      }
    };
  };

  return {
    kind: "tauri",
    startChat: (o) =>
      soft("start_chat", {
        opts: { provider: o.provider, cwd: o.cwd, resume: o.resume ?? null, model: o.model ?? null, permission_mode: o.permission_mode ?? null, ladder: o.ladder ?? null, context: o.context ?? null, account: o.account ?? null, fork: o.fork ?? null },
      }),
    chatSend: (id, text, attachments) => soft("chat_send", { id, text, attachments: attachments?.length ? attachments : null }),
    attachPaths: (paths) => invoke("attach_paths", { paths }),
    attachBytes: (name, data) => invoke("attach_bytes", { name, data }),
    attachImage: (key, provider, session) => invoke("attach_image", { key, provider: provider ?? null, session: session ?? null }),
    attachPreview: (path, imagesOnly, root) => invoke("attach_preview", { path, imagesOnly: imagesOnly ?? null, root: root ?? null }),
    attachReveal: (path) => invoke("attach_reveal", { path }),
    mediaGrant: (scope, paths) => invoke("media_grant", { chat: scope.chat ?? null, session: scope.session ?? null, paths }),
    mediaReveal: (token) => invoke("media_reveal", { token }),
    mediaCopy: (tokens) => invoke("media_copy", { tokens }),
    chatInterrupt: (id) => soft("chat_interrupt", { id }),
    chatLimit: (id, action) => soft("chat_limit", { id, action }),
    chatSteer: (id, text, now, attachments) => soft("chat_steer", { id, text, now, attachments: attachments?.length ? attachments : null }),
    chatSteerCancel: (id, noteId) => soft("chat_steer_cancel", { id, noteId }),
    chatSetModel: (id, model) => soft("chat_set_model", { id, model }),
    chatSetEffort: (id, e) => soft("chat_set_effort", { id, level: e.level ?? null, ultracode: e.ultracode ?? null }),
    chatSetPermissionMode: (id, mode) => soft("chat_set_permission_mode", { id, mode }),
    chatRespondPermission: (id, requestId, allow, always, remember) => soft("chat_respond_permission", { id, requestId, allow, always, remember: remember ?? null }),
    chatRespondQuestion: (id, requestId, answers) => soft("chat_respond_question", { id, requestId, answers }),
    chatStop: (id) => soft("chat_stop", { id }),
    chatRestart: (id, message, ladder) => soft("chat_restart", { id, message: message?.trim() || null, ladder: ladder ?? null }),
    chatReplay: (id) => soft("chat_replay", { id }),
    openInTerminal: (id) => soft("open_in_terminal", { id }),
    onChatEvent: (cb) => sub<ChatBatch>("chat-event", cb),
    platformStatus: async () => {
      try {
        return await soft<PlatformStatus>("platform_status");
      } catch (e) {
        if (isNotAvailable(e)) return { keys: [], folders: {} };
        throw e;
      }
    },
    platformAddKey: (name, key) => soft("platform_add_key", { name, key }),
    platformRenameKey: (id, name) => soft("platform_rename_key", { id, name }),
    platformRemoveKey: (id) => soft("platform_remove_key", { id }),
    platformSetFolder: (folder, account) => soft("platform_set_folder", { folder, account }),
    platformDefault: async (cwd, resume) => {
      try {
        return await soft<string | null>("platform_default", { cwd, resume: resume ?? null });
      } catch (e) {
        if (isNotAvailable(e)) return null;
        throw e;
      }
    },
    insightsStatus: async () => {
      try {
        return { ...(await soft<InsightsStatus>("insights_status")), available: true };
      } catch (e) {
        if (isNotAvailable(e)) return { enabled: false, has_key: false, available: false };
        throw e;
      }
    },
    insightsSetKey: (key) => soft("insights_set_key", { key }),
    insightsClearKey: () => soft("insights_clear_key"),
    insightsSetEnabled: (enabled) => soft("insights_set_enabled", { enabled }),
    explainRequest: async (req) => {
      try {
        return await soft<ExplainReply>("explain_request", { req });
      } catch (e) {
        if (isNotAvailable(e)) return { status: "off", has_key: false };
        throw e;
      }
    },
    setShowAutomation: (enabled) => soft("set_show_automation", { enabled }),
    pilotLogStatus: () => soft("pilot_log_status"),
    pilotLogSetEnabled: (enabled) => soft("pilot_log_set_enabled", { enabled }),
    pilotLogReveal: () => soft("pilot_log_reveal"),
    pilotLogDelete: () => soft("pilot_log_delete"),
    prefsGet: () => soft("prefs_get"),
    prefsSet: (prefs) => soft("prefs_set", { prefs }),
    powerStatus: () => soft("power_status"),
    lidStatus: () => soft("lid_status"),
    lidInstall: () => soft("lid_install"),
    lidRemove: () => soft("lid_remove"),
    lidRestore: () => soft("lid_restore"),
    notifyPermission: () => soft("notify_permission"),
    notifyRequest: () => soft("notify_request"),
    notifyTest: () => soft("notify_test"),
    notifySounds: () => soft("notify_sounds"),
    notifySoundPreview: (id: string) => soft("notify_sound_preview", { id }),
    loginStatus: () => soft("login_status"),
    loginSet: (enabled) => soft("login_set", { enabled }),
    appsInstalled: () => soft("apps_installed"),
    openPath: (path) => soft("open_path", { path }),
    openSystemSettings: (pane) => soft("open_system_settings", { pane }),
    onboardingSeen: () => soft("onboarding_seen"),
    onboardingSetSeen: (seen) => soft("onboarding_set_seen", { seen }),
    cliStatus: () => soft("cli_status"),
    connections: (project) => soft("connections", { project }),
    openConfigFile: (path, project) => soft("open_config_file", { path, project }),
    projectBook: (project) => soft("project_book", { project }),
    decisionSave: (project, d) => soft("project_decision_save", { project, id: d.id, kind: d.kind, rule: d.rule, why: d.why }),
    decisionRetire: (project, id) => soft("project_decision_retire", { project, id }),
    landNow: (project) => soft("project_land_now", { project }),
    landRemove: (project, branch) => soft("project_land_remove", { project, branch }),
    ruleRetire: (project, id) => soft("project_rule_retire", { project, id }),
    worktreesList: (project) => soft("worktrees_list", { project }),
    worktreeRemove: (project, path) => soft("worktree_remove", { project, path }),
    projectFileStatus: (project) => soft("project_file_status", { project }),
    projectFileApprove: (project, key) => soft("project_file_approve", { project, key }),
    projectFileRevoke: (project) => soft("project_file_revoke", { project }),
    worktreePrepare: (path) => soft("worktree_prepare", { path }),
    worktreeClean: (project, path) => soft("worktree_clean", { project, path }),
    storageStatus: () => soft("storage_status"),
    storageClear: (id) => soft("storage_clear", { id }),
    // History (lib/history.ts, app/src-tauri/src/history.rs).
    historyQuery: (query) => soft("history_query", { query }),
    historyStatus: () => soft("history_status"),
    historyOpen: (provider, id) => soft("history_open", { provider, id }),
    historyEarlier: (a) => soft("history_earlier", { provider: a.provider, sessionId: a.sessionId, keep: a.keep, before: a.before ?? null, first: a.first ?? null, limit: a.limit }),
    threadList: () => soft("thread_list"),
    threadAdd: (from, to) => soft("thread_add", { from, to }),
    threadNotes: (cwd) => soft("thread_notes", { cwd }),
    threadWords: (key, sinceMove) => soft("thread_words", { key, sinceMove }),
    historyFolder: (cwd) => soft("history_folder", { cwd }),
    historyMakeFolder: (cwd) => soft("history_make_folder", { cwd }),
    simErase: (udid) => soft("sim_erase", { udid }),
    listSessions: async () => merge.full(await invoke<FullWire>("list_sessions")) ?? merge.snapshot(),
    spawnSession: (req) => invoke("spawn_session", { req }),
    resumeSession: (req) => invoke("resume_session", { req }),
    ptyWrite: (id, data) => invoke("pty_write", { id, data }),
    ptyResize: (id, rows, cols) => invoke("pty_resize", { id, rows, cols }),
    ptyReplay: async (id) => {
      const r = await invoke<{ data: string; offset: number }>("pty_replay", { id });
      return { bytes: b64ToBytes(r.data), offset: r.offset };
    },
    sendPrompt: (id, text) => invoke("send_prompt", { id, text }),
    stopSession: ({ managed, pid }) => invoke("stop_session", { managed: managed ?? null, pid: pid ?? null }),
    stopShell: (pid) => soft("stop_shell", { pid }),
    renameSession: (provider, id, name) => soft("rename_session", { provider, id, name }),
    shellsFocus: (ids) => soft<void>("shells_focus", { ids }).catch(() => {}),
    pickFolder: () => invoke("pick_folder"),
    foldersIndex: (extra, refresh) => soft("folders_index", { extra, refresh }),
    foldersList: (path, hidden, allow) => soft("folders_list", { path, hidden, allow }),
    foldersComplete: (input, allow) => soft("folders_complete", { input, allow }),
    foldersSummary: (path, provider, allow) => soft("folders_summary", { path, provider, allow }),
    foldersCreate: (parent, name, git) => soft("folders_create", { parent, name, git }),
    worktreeCreate: (project, name) => soft("worktree_create", { project, name }),
    environment: () => invoke("environment"),
    gitTrail: (path) => invoke("git_trail", { path }),
    contextMap: ({ provider, sessionId, agentId, cwd }) => soft("context_map", { provider, sessionId, agentId: agentId ?? null, cwd: cwd ?? null }),
    changesLoad: (target, since = 0, summary = false) => soft("changes_load", { target, since, summary }),
    changesUndo: (target, file, hunk, force) => soft("changes_undo", { target, file, hunk, force }),
    changesKeep: (target, file, hunk, stage, unkeep) => soft("changes_keep", { target, file, hunk, stage, unkeep }),
    changesTold: (target, paths) => soft("changes_told", { target, paths }),
    changesCommit: (cwd, message) => soft("changes_commit", { cwd, message }),
    changesPreview: (cwd, tool, input) => soft("changes_preview", { cwd, tool, input }),
    changesOpen: (cwd, path, line) => soft("changes_open", { cwd, path, line }),
    checkpointsState: (target) => soft("checkpoints_state", { target }),
    rewindPlan: (target, at) => soft("rewind_plan", { target, at }),
    rewindApply: (target, at, filesOnly, token) => soft("rewind_apply", { target, at, filesOnly, token: token ?? null }),
    rewindUndo: (target, to) => soft("rewind_undo", { target, to: to ?? null }),
    chatContext: (target) => soft("chat_context", { target }),
    chatContextRead: (target, path) => soft("chat_context_read", { target, path }),
    chatContextSave: (target, path, text, stamp) => soft("chat_context_save", { target, path, text, stamp }),
    chatContextCreate: (target, create) => soft("chat_context_create", { target, create }),
    chatContextTrash: (target, path) => soft("chat_context_trash", { target, path }),
    chatContextReveal: (target, path) => soft("chat_context_reveal", { target, path }),
    quit: () => invoke("quit_app"),
    quitCounts: () => soft<QuitCounts>("quit_counts").catch(() => ({ stop: 0, keep: 0 })),
    stopAllChats: () => soft("stop_all_chats"),
    updateStatus: () => soft<UpdateStatus>("update_status").catch(() => null),
    updateCheck: () => soft<UpdateStatus>("update_check").catch(() => null),
    updateSetAuto: ({ app, cli }) => soft("update_set_auto", { app: app ?? null, cli: cli ?? null }),
    updateInstall: () => soft("update_install"),
    updateCliNow: (provider) => soft("update_cli_now", { provider }),
    updateRestart: () => soft("update_restart"),
    updateLaunchSkip: () => soft<boolean>("update_launch_skip").catch(() => false),
    updateWelcome: () => soft<UpdateWelcome | null>("update_welcome").catch(() => null),
    lifeStatus: () => soft<LifeStatus | null>("life_status").catch(() => null),
    chatsCut: () => soft<CutChat[]>("chats_cut").catch(() => []),
    lifeDetails: () => soft<string>("life_details").catch(() => ""),
    lifeDismiss: () => soft<void>("life_dismiss").catch(() => {}),
    lifeStartNormally: () => soft<void>("life_start_normally"),
    lifeBeat: () => soft<void>("life_beat").catch(() => {}),
    lifeSelftestInfo: () => soft<Record<string, unknown> | null>("life_selftest_info").catch(() => null),
    onUpdateState: (cb) => sub<UpdateStatus>("update-state", cb),
    usageRefresh: (provider) => invoke("usage_refresh", { provider }),
    usageResetCodex: (idempotencyKey) => invoke("usage_reset_codex", { idempotencyKey }),
    onSessions,
    onPtyOutput: (cb) =>
      sub<{ id: number; data: string; offset: number }>("pty-output", (p) =>
        cb({ id: p.id, bytes: b64ToBytes(p.data), offset: p.offset }),
      ),
    onPtyExit: (cb) => sub<{ id: number }>("pty-exit", (p) => cb(p.id)),
    onConfirmQuit: (cb) => sub<null>("confirm-quit", () => cb()),
    onMenuUndo: (cb) => sub<null>("menu-undo", () => cb()),
    editUndo: () => soft<void>("edit_undo"),
    onMenuRedo: (cb) => sub<null>("menu-redo", () => cb()),
    editRedo: () => soft<void>("edit_redo"),
    motionHints: () => soft<MotionHints>("motion_hints").catch(() => null),
    ladderStatus: () => soft<import("./ladder").LadderStatus>("ladder_status").catch(() => null),
    ladderUsageOpened: () => soft<void>("ladder_usage_opened"),
    onLadderStatus: (cb) => sub<import("./ladder").LadderStatus>("ladder-status", cb),
    ladderRefresh: (cli) => soft<import("./ladder").LadderStatus>("ladder_refresh", { cli }),
    agySignedIn: () => soft<boolean>("agy_signed_in"),
    agySignIn: () => soft<void>("agy_sign_in"),
    laneHelpers: () => soft<import("./laneHelpers").LaneHelperRow[]>("lane_helpers"),
    laneHelperLog: (id, from) => soft<import("./laneHelpers").LaneLogChunk>("lane_helper_log", { id, from }),
    laneHelperStop: (id) => soft<boolean>("lane_helper_stop", { id }),
    ladderCaps: () => soft<import("./ladderCaps").CapsView>("ladder_caps"),
    ladderCapsSet: (key, field, value) => soft<import("./ladderCaps").CapsView>("ladder_caps_set", { key, field, value }),
    ladderCapsTest: (cli) => soft<import("./ladderCaps").CapsView>("ladder_caps_test", { cli }),
    onMotionHints: (cb) => sub<MotionHints>("motion-hints", cb),
    artifactStatus: (urls) => invoke("artifact_status", { urls }),
    artifactWindow: (url) => invoke("artifact_window", { url }),
    openArtifact: async (url) => {
      if (!url.startsWith("https://claude.ai/")) return;
      const { openUrl } = await import("@tauri-apps/plugin-opener");
      await openUrl(url);
    },
    openPlanPage: async (url) => {
      if (!PLAN_PAGES.includes(url)) return;
      const { openUrl } = await import("@tauri-apps/plugin-opener");
      await openUrl(url);
    },
    nativeBrowser: true,
    browserOpen: (url, bounds) => invoke("browser_open", { url, bounds }),
    browserBounds: (id, bounds) => invoke("browser_bounds", { id, bounds }),
    browserNavigate: (id, url) => invoke("browser_navigate", { id, url }),
    browserGo: (id, action) => invoke("browser_go", { id, action }),
    browserPoll: (id) => invoke("browser_poll", { id }),
    browserClose: (id) => invoke("browser_close", { id }),
    browserOpenExternal: (id) => invoke("browser_open_external", { id }),
    onBrowserState: (cb) => sub<BrowserState>("browser-state", cb),
    onBrowserClosed: (cb) => sub<string>("browser-closed", cb),
    onBrowserNewTab: (cb) => sub<{ id: string; url: string }>("browser-new-tab", cb),
    browserAgentSync: (chat, tabs, active) => invoke("browser_agent_sync", { chat, tabs, active }),
    browserPresenceEnd: (chat) => soft("browser_presence_end", { chat }),
    presenceMotion: (reduce) => soft("presence_motion", { reduce }),
    onBrowserAgent: (cb) => sub<BrowserAgentRequest>("browser-agent", cb),
    onBrowserActivity: (cb) => sub<BrowserActivity>("browser-activity", cb),
    onPilotProgress: (cb) => sub<PilotProgress>("pilot-progress", cb),
    simDevices: async () => {
      try {
        return await soft<SimList>("sim_devices");
      } catch (e) {
        if (isNotAvailable(e)) return { available: false, reason: "This build of coool can't show an iPhone yet.", devices: [] };
        throw e;
      }
    },
    simEnsureDevice: () => soft("sim_ensure_device"),
    simBoot: (udid) => soft("sim_boot", { udid }),
    simShutdown: (udid) => soft("sim_shutdown", { udid }),
    simAttach: (udid, onFrame) => {
      // A raw channel body arrives as an ArrayBuffer; a JSON-encoded one as an array of bytes.
      const frames = new Channel<ArrayBuffer | number[]>((m) => onFrame(m instanceof ArrayBuffer ? m : new Uint8Array(m).buffer));
      return soft("sim_attach", { udid, frames });
    },
    simDetach: (udid, stream) => soft("sim_detach", { udid, stream }),
    simInput: (udid, input) => soft("sim_input", { udid, input }),
    simBind: (chat, udid) => soft("sim_bind", { chat, udid }),
    onSimActivity: (cb) => sub<SimActivity>("sim-activity", cb),
    onSimState: (cb) => sub<{ udid: string; state: string }>("sim-state", cb),
    macStatus: async () => {
      try {
        return await soft<MacStatus>("mac_status");
      } catch (e) {
        if (isNotAvailable(e)) return { available: false, reason: "This build of coool can't run a Mac yet.", state: "absent", installed: false, provisioned: false, w: 1280, h: 800 };
        throw e;
      }
    },
    macInstall: () => soft("mac_install"),
    macDelete: () => soft("mac_delete"),
    macDeclineInstall: () => soft("mac_install_decline"),
    macBoot: () => soft("mac_boot"),
    macShutdown: () => soft("mac_shutdown"),
    macAttach: (onFrame) => {
      const frames = new Channel<ArrayBuffer | number[]>((m) => onFrame(m instanceof ArrayBuffer ? m : new Uint8Array(m).buffer));
      return soft("mac_attach", { frames });
    },
    macDetach: (stream) => soft("mac_detach", { stream }),
    macInput: (inputs) => soft("mac_input", { input: inputs }),
    macBind: (chat, on) => soft("mac_bind", { chat, on }),
    macCapture: (on) => soft("mac_capture", { on }),
    macNetwork: (mode) => soft("mac_network", { mode: mode ?? null }),
    onMacState: (cb) => sub<Partial<MacStatus>>("mac-state", cb),
    onMacInstallAsk: (cb) => sub<{ chat: number }>("mac-install-ask", cb),
    nativeView3d: true,
    view3dOpen: (key, project, chat) => invoke("view3d_open", { key, project, chat }),
    view3dClose: (key) => soft("view3d_close", { key }),
    view3dRestart: (project) => invoke("view3d_restart", { project }),
    view3dStop: (project) => invoke("view3d_stop", { project }),
    view3dReveal: (project) => invoke("view3d_reveal", { project }),
    view3dOpenBlender: (project) => invoke("view3d_open_blender", { project }),
    onView3dState: (cb) => sub<View3dOpened>("view3d-state", cb),
    onView3dJudge: (cb) => sub<View3dJudgeEvent>("view3d-judge", cb),
    onView3dOpenAsk: (cb) => sub<{ chat: number; project: string }>("view3d-open", cb),
    view3dViewOpen: (url, theme, bounds) => invoke("view3d_view_open", { url, theme, bounds }),
    view3dViewBounds: (id, bounds) => invoke("view3d_view_bounds", { id, bounds }),
    view3dViewNavigate: (id, url, theme) => invoke("view3d_view_navigate", { id, url, theme }),
    view3dViewClose: (id) => invoke("view3d_view_close", { id }),
    view3dViewMessages: (id) => invoke("view3d_view_messages", { id }),
    designList: (cwd) => invoke("design_list", { cwd }),
    designOpen: (cwd, rel, create) => invoke("design_open", { cwd, rel, create: !!create }),
    designApply: (cwd, rel, ops, label) => invoke("design_apply", { cwd, rel, ops, label }),
    designPreview: (cwd, rel, ops, page) => invoke("design_preview", { cwd, rel, ops, page }),
    designUndo: (cwd, rel) => invoke("design_undo", { cwd, rel }),
    designRedo: (cwd, rel) => invoke("design_redo", { cwd, rel }),
    designMeasure: (cwd, rel, sizes) => soft("design_measure", { cwd, rel, sizes }),
    designCheck: (cwd, rel) => invoke("design_check", { cwd, rel }),
    designSync: (view) => soft("design_sync", { view }),
    designUnsync: (chat) => soft("design_unsync", { chat }),
    designAsset: (cwd, rel) => invoke("design_asset", { cwd, rel }),
    designImportImage: (cwd, from) => invoke("design_import_image", { cwd, from }),
    designExport: (cwd, rel, node, format, png) => invoke("design_export", { cwd, rel, node, format, png: png ?? null }),
    designRenderDone: (req, png, error) => soft("design_render_done", { req, png, error }),
    designReveal: (cwd, rel) => soft("design_reveal", { cwd, rel }),
    onDesignChanged: (cb) => sub<DesignChanged>("design-changed", cb),
    onDesignNote: (cb) => sub<DesignNote>("design-note", cb),
    onDesignRender: (cb) => sub<DesignRenderAsk>("design-render", cb),
    onDesignOpenAsk: (cb) => sub<DesignOpenAsk>("design-open", cb),
    designFonts: () => invoke("design_fonts"),
    onDesignPresence: (cb) => sub<DesignPresence>("design-presence", cb),
    deviceGrants: () => soft("device_grants"),
    deviceGrantsRevoke: (project, device, site) => soft("device_grants_revoke", { project, device: device ?? null, site: site ?? null }),
  };
}

let backend: Backend;
let starting: Promise<Backend> | null = null;

/** The backend, made once (callers that ask at the same time share the one being made). */
export function initBackend(): Promise<Backend> {
  starting ??= (async () => {
    backend = isTauri ? await tauriBackend() : (await import("./mock")).mockBackend();
    // What a model taking a chat over is told goes with the first message, wherever that is sent from.
    const send = backend.chatSend;
    backend.chatSend = (id, text, attachments) => sendCarrying(id, text, (t) => send(id, t, attachments));
    return backend;
  })();
  return starting;
}

export function api(): Backend {
  return backend;
}
