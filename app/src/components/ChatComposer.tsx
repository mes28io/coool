// Composer for chat sessions: Enter sends, Shift+Enter newline, "/" opens the
// command menu (fuzzy, keyboard driven), up-arrow recalls earlier prompts,
// model and permission-mode chips open pickers, Stop interrupts the turn.
// /model, /clear, /context, /status, /cost, /usage and /restart are handled here,
// natively, and never sent to the CLI (CHAT_SPEC "Slash commands").

import { AnimatePresence, motion } from "motion/react";
import { useEffect, useLayoutEffect, useMemo, useRef, useState } from "react";
import { askRestart, chatCall, newChat } from "../lib/actions";
import { parseRestart } from "../lib/restartRules";
import { api } from "../lib/backend";
import { type Chat, useChats } from "../lib/chat";
import { effortChip } from "../lib/effort";
import { score } from "../lib/fuzzy";
import { fmtTokens } from "../lib/format";
import { modelLabel, newestModels, tokTotal } from "../lib/models";
import type { Session, CommandKind, Provider } from "../lib/types";
import { IArrowUp, IBolt, ICaret, ICheck, IList, IPencil, IShield, ITerminal } from "./icons";
import { EffortBars, EffortMenu } from "./EffortMenu";
import { InfoPanel, type InfoTab } from "./InfoPanel";
import { useInfoRequest } from "../lib/infoRequest";
import { keepInPlace, onItsWay } from "../lib/keep";
import { flushLocal, steer } from "../lib/steer";
import { draftOf, offerDraft, onFillDraft, restoreDraft, setDraft } from "../lib/drafts";
import { useDraftSync } from "../lib/useDraftSync";
import { fitTextarea } from "../lib/fitTextarea";
import { SteerStrip } from "./SteerStrip";
import { LidAskBanner } from "./LidAskBanner";
import { asksBeforeActing } from "../lib/lid";
import { Chip, ContextRing, ProviderMark, cx, ease, Kbd, Popover } from "./primitives";
import { noteSent } from "../lib/voice/controller";
import { FixCount, FixLayer, FixOffer, fixKey } from "./voice/FixLayer";
import { VoiceButton } from "./voice/VoiceButton";
import { useVoiceField } from "./voice/VoiceHost";
import { VoiceStrip } from "./voice/VoiceStrip";
import { AttachButton, AttachTray } from "./Attachments";
import { View3dChips } from "./View3dChips";
import { clearPick, useView3dPicks } from "../lib/view3d";
import { EMPTY_PICK, withContext } from "../lib/view3dRules";
import { useLadderStatus } from "../lib/ladder";
import { useSeenModels } from "../lib/prefs";
import { chatModels, moveTargets } from "../lib/providers";
import { standInChat, type Reopen, type ReopenPick } from "../lib/reopen";
import { useStore } from "../store";
import { withCodeHeader } from "../lib/design/chatContext";
import { chatPanelKey } from "../lib/browserAgent";
import { addFiles, listenDrops, readyAttachments, useAttach, useDrafts } from "../lib/attach";
import { clearNotes, reviewNotesOf, useReviewNotes, useReviewSend } from "../lib/reviewNotes";
import { withReviewNotes } from "../lib/reviewRules";
import { ReviewChips } from "./ReviewNotes";
import { goNextAfterSend } from "../lib/flow";
import { PROVIDER_NAME, PROVIDER_SHORT } from "../lib/providers";
import { PERMISSION_MODES } from "../lib/startModes";
import { goTo, moveChat, nextMode, useGoingTo } from "../lib/switchModel";
import { FAMILY } from "../lib/threadRules";
import { moveReady, sourceOfChat, sourceOfSession } from "../lib/carryOn";
import { standInId } from "../lib/standIn";

type Native = "model" | "effort" | "clear" | "context" | "status" | "usage" | "mode" | "changes" | "restart";
/** Handled here and never sent (CHAT_SPEC "Slash commands"). `only`: for one provider. */
const NATIVE: Record<string, { native: Native; description: string; only?: "claude" | "codex" }> = {
  model: { native: "model", description: "Choose the model for this chat" },
  effort: { native: "effort", description: "Choose how hard the model thinks in this chat" },
  clear: { native: "clear", description: "Start a fresh chat in the same folder" },
  new: { native: "clear", description: "Start a fresh chat in the same folder", only: "codex" },
  context: { native: "context", description: "Context window usage" },
  status: { native: "status", description: "Session, model, mode and process status" },
  cost: { native: "usage", description: "Tokens used, by model and subagent" },
  usage: { native: "usage", description: "Tokens used, by model and subagent" },
  changes: { native: "changes", description: "Files and commands the agent changed in this chat" },
  approvals: { native: "mode", description: "Choose what runs without asking", only: "codex" },
  // CHAT_SPEC "Restart": `/restart continue` sends "continue" once the CLI is back.
  restart: { native: "restart", description: "Restart the CLI on this conversation (it reads its settings, MCP and instructions again); add a message to send after" },
};
const nativeFor = (name: string, { provider, effort }: Pick<Chat, "provider" | "effort">) => {
  const n = NATIVE[name];
  // Without levels to show there is no effort menu: the CLI answers `/effort` itself.
  if (n?.native === "effort" && !effortChip(effort)) return undefined;
  return n && (!n.only || n.only === provider) ? n : undefined;
};

// Permission modes per provider: in lib/startModes.ts (pure, so a node test reads them); here for the components.
export { PERMISSION_MODES };

/**
 * Codex also takes a sandbox mode through the same call (CHAT_SPEC; the core
 * tells the two apart by name). It applies from the next turn on.
 */
export const SANDBOX_MODES: Record<string, { id: string; label: string; description: string }[]> = {
  codex: [
    { id: "read-only", label: "Read only", description: "Commands can read, not write" },
    { id: "workspace-write", label: "Workspace write", description: "Write inside this folder only" },
    { id: "danger-full-access", label: "Full access", description: "No sandbox. Only if you trust it" },
  ],
};

type Group = "app" | CommandKind;
const GROUPS: { id: Group; label: string }[] = [
  { id: "app", label: "In coool" },
  { id: "command", label: "Commands" },
  { id: "skill", label: "Skills" },
  { id: "terminal", label: "Terminal only" },
];
const GROUP_RANK: Record<Group, number> = { app: 0, command: 1, skill: 2, terminal: 3 };

interface MenuItem {
  name: string;
  description: string;
  native?: Native;
  group: Group;
  hint: string;
  aliases: string[];
  /** Lowercased name + aliases, for matching. */
  keys: string[];
}

function rankItem(it: MenuItem, q: string): number {
  let best = 0;
  for (const k of it.keys) {
    const s = score(q, k);
    if (!s) continue;
    // Prefix and exact matches beat scattered subsequences; the real name beats an alias.
    const v = s * 2 + (k === q ? 40 : k.startsWith(q) ? 20 : 0) + (k === it.keys[0] ? 1 : 0);
    if (v > best) best = v;
  }
  if (best) return best;
  // Descriptions only match as a word start, so "co" doesn't pull in "/help … commands".
  return q.length >= 3 && new RegExp(`\\b${q.replace(/[.*+?^${}()|[\]\\]/g, "\\$&")}`, "i").test(it.description) ? 0.5 : 0;
}

/** What works before an ended chat is open again; the rest of coool's own commands need it running. */
const BEFORE_OPEN: Native[] = ["model", "mode", "clear"];

interface BoxProps {
  chat: Chat;
  compact?: boolean;
  focused?: boolean;
  /** The chat has ended (lib/reopen.ts). The box works all the same, and the first message opens the chat again. */
  reopen?: Reopen;
  /** The pane it is in: a chat that moves to the other provider's model stays there. */
  leaf?: string;
}

/**
 * The chat's message box. The model menu also lists the other providers' models (CHAT_SPEC "Moving a chat between
 * models"): picking one draws the box as that provider's, and the next message moves the chat there (lib/switchModel.ts).
 */
export function ChatComposer({ chat, compact, focused, reopen, leaf }: BoxProps) {
  const key = reopen?.key ?? chat.id;
  const going = useGoingTo(key);
  const env = useStore((s) => s.env);
  const targets = useMemo(() => moveTargets(chat.provider, env), [chat.provider, env]);
  const there = going?.provider;
  const readOnly = useStore((s) => !!s.chatInfos[chat.id]?.read_only);
  const from = useRef(chat);
  from.current = chat;
  // The box of the chat as it will be: one per chat, so what is attached stays with it.
  const standIn = useMemo<Chat | null>(() => {
    if (!there) return null;
    const c = standInChat({ provider: there, id: `move:${key}`, model: going?.model ?? "", tokens: NO_TOKENS }, chat.cwd);
    return { ...c, permissionMode: nextMode({ provider: chat.provider, sessionId: chat.sessionId, permissionMode: chat.permissionMode, chat }, there) };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [there, key, !!going, going?.model, chat.cwd, chat.permissionMode, chat.sessionId, readOnly]);
  const [model, setModel] = useState<string>();
  if (chat.openFailed) return <Box chat={chat} compact={compact} focused={focused} reopen={reopen} />;
  // What is attached goes along from box to box: back to the chat's own first.
  const pick = (provider: Provider, model: string) => {
    if (standIn) goTo(key, null, standIn.id, chat.id);
    goTo(key, { provider, model }, chat.id, standInId(provider, `move:${key}`));
  };
  const source = () => {
    const c = from.current;
    if (c.id >= 0) return sourceOfChat(c.id);
    const s = useStore.getState().sessions.find((x) => x.provider === c.provider && x.id === c.sessionId);
    return s ? sourceOfSession(s) : null;
  };
  if (going && standIn)
    return (
      <Box
        key={`moving:${going.provider}`}
        of={chat.id}
        chat={standIn}
        compact={compact}
        focused
        reopen={{
          key,
          placeholder: `Message ${FAMILY[going.provider]}… (it gets this whole chat)`,
          open: async (pick) => {
            const src = source();
            const id = src ? await moveChat(src, going.provider, { ...pick, model: pick.model ?? going.model }, leaf) : undefined;
            if (id !== undefined) goTo(key, null, chat.id, chat.id);
            return id;
          },
        }}
        others={[
          {
            provider: chat.provider,
            stay: true,
            onPick: (m) => {
              goTo(key, null, standIn.id, chat.id);
              if (!m || m === chat.model) return;
              if (reopen) setModel(m);
              else void chatCall(chat.id, () => api().chatSetModel(chat.id, m));
            },
          },
          ...targets.filter((p) => p !== going.provider).map((provider) => ({ provider, onPick: (m: string) => pick(provider, m) })),
        ]}
      />
    );
  return <Box key="here" chat={chat} compact={compact} focused={focused} reopen={reopen} startModel={model} others={targets.map((provider) => ({ provider, onPick: (m: string) => pick(provider, m) }))} />;
}

const NO_TOKENS = { context: 0 } as Session["tokens"];

/** Another provider's models in the menu. `stay`: they are this chat's own (a move was picked, not made yet). */
interface OtherModels {
  provider: Provider;
  stay?: boolean;
  onPick: (model: string) => void;
}

/** `of`: the chat a box stands for while it is drawn as another (its 3D picks and side panel are that one's). */
function Box({ chat, compact, focused, reopen, others, startModel, of = chat.id }: Omit<BoxProps, "leaf"> & { others?: OtherModels[]; startModel?: string; of?: number }) {
  const key = reopen?.key ?? chat.id;
  const [picked, setPicked] = useState<ReopenPick>(startModel ? { model: startModel } : {});
  const [opening, setOpening] = useState(false);
  // Starts with what was typed here before and not sent (kept across project and chat switches: lib/drafts.ts).
  const [text, setText] = useState(() => draftOf(key));
  const ta = useRef<HTMLTextAreaElement>(null);
  useDraftSync(key, text, setText, ta);
  // A message offered for this chat (lib/drafts.ts `offerDraft`: the PR notice's Tell the agent) lands in the box.
  useEffect(() => {
    const on = (e: Event) => (e as CustomEvent<{ chat: number }>).detail?.chat === chat.id && setText(draftOf(chat.id));
    window.addEventListener("coool-draft", on);
    return () => window.removeEventListener("coool-draft", on);
  }, [chat.id]);
  // A rewind hands back the rewound turn's prompt (lib/rewind.ts).
  useEffect(() => onFillDraft((c, t) => c === chat.id && setText(t)), [chat.id]);
  const [sel, setSel] = useState(0);
  const [menuHidden, setMenuHidden] = useState(false);
  const [pop, setPop] = useState<null | "model" | "effort" | "mode" | "info">(null);
  const [infoTab, setInfoTab] = useState<InfoTab>("context");
  const [infoTurn, setInfoTurn] = useState<string | null>(null);
  // "N files" on a checkpoint row asks this chat's panel to open on its Changes tab.
  const req = useInfoRequest();
  useEffect(() => {
    if (req.seq === 0 || req.chat !== chat.id) return;
    setInfoTab("changes");
    setInfoTurn(req.turn);
    setPop("info");
  }, [req.seq]); // eslint-disable-line react-hooks/exhaustive-deps
  const [pendingModel, setPendingModel] = useState<string | null>(null);
  const hist = useRef<{ i: number | null; draft: string }>({ i: null, draft: "" });
  const list = useRef<HTMLDivElement>(null);
  const failed = chat.openFailed;
  const working = chat.running && chat.state !== "idle" && !failed;
  const disabled = !!failed || (reopen ? opening : !chat.running);
  // Why the chips can't be used (their tooltip): the conversation never opened, or the chat ended.
  const off = failed ? `This chat couldn't ${failed.resumed ? "be opened" : "start"}, so there's nothing to change here` : !chat.running && !reopen ? "This chat has ended" : null;
  // Voice (APP_SPEC "Voice"): this textarea is a dictation target; "send when I release" sends through `send`.
  const sendRef = useRef<() => void>(() => {});
  // Attachments (paste, drop, the attach button): lib/attach.ts.
  const drafts = useDrafts(chat.id);
  const readyN = drafts.filter((d) => d.state === "ready").length;
  const readingN = drafts.filter((d) => d.state === "reading").length;
  useEffect(() => void listenDrops().catch(() => {}), []);
  const voiceId = useVoiceField(ta, { inline: true, send: () => sendRef.current() });

  // Fits its text without moving the timeline above (lib/fitTextarea.ts).
  useLayoutEffect(() => {
    if (ta.current) fitTextarea(ta.current, 200);
  }, [text]);
  useEffect(() => {
    if (focused && !disabled) ta.current?.focus({ preventScroll: true });
  }, [focused, disabled]);
  useEffect(() => {
    if (pendingModel && chat.model === pendingModel) setPendingModel(null);
  }, [chat.model, pendingModel]);

  // ---- slash menu ----
  const menuQuery = /^\/(\S*)$/.exec(text)?.[1] ?? null;
  const menuOpen = menuQuery !== null && !menuHidden && !disabled;
  // The CLI's own list (rich `commands` when the backend sends it), with the
  // commands coool answers natively taking over their names and aliases.
  const items = useMemo<MenuItem[]>(() => {
    const src = chat.commands.length
      ? chat.commands
      : chat.slashCommands.map((c) => ({ name: c.name, description: c.description, argument_hint: "", aliases: [] as string[], kind: "command" as CommandKind }));
    const by = new Map<string, MenuItem>();
    for (const c of src) {
      const n = nativeFor(c.name, chat) ?? c.aliases.map((a) => nativeFor(a, chat)).find(Boolean);
      const aliases = c.aliases.filter((a) => !a.includes(":") || c.kind === "skill");
      by.set(c.name, {
        name: c.name,
        description: n ? n.description : c.description,
        native: n?.native,
        group: n ? "app" : c.kind,
        hint: n ? "" : c.argument_hint,
        aliases,
        keys: [c.name.toLowerCase(), ...aliases.map((a) => a.toLowerCase())],
      });
    }
    // Native ones always exist, even before `ready` lists them (unless an alias already covers them).
    const covered = new Set([...by.values()].flatMap((i) => i.keys));
    for (const [name, n] of Object.entries(NATIVE)) {
      if (!nativeFor(name, chat) || covered.has(name)) continue;
      by.set(name, { name, description: n.description, native: n.native, group: "app", hint: "", aliases: [], keys: [name] });
    }
    return [...by.values()].filter((i) => !reopen || !i.native || BEFORE_OPEN.includes(i.native)).sort((a, b) => GROUP_RANK[a.group] - GROUP_RANK[b.group] || a.name.localeCompare(b.name));
  }, [chat.commands, chat.slashCommands, chat.provider, chat.effort, !!reopen]);
  const matches = useMemo(() => {
    if (menuQuery === null) return [];
    if (!menuQuery) return items;
    const q = menuQuery.toLowerCase();
    const out: { it: MenuItem; s: number }[] = [];
    for (const it of items) {
      const s = rankItem(it, q);
      if (s > 0) out.push({ it, s });
    }
    return out.sort((a, b) => b.s - a.s || GROUP_RANK[a.it.group] - GROUP_RANK[b.it.group] || a.it.name.localeCompare(b.it.name)).map((x) => x.it);
  }, [items, menuQuery]);
  // Typed name -> native action (aliases included: /reset, /cost…).
  const nativeByKey = useMemo(() => {
    const m = new Map<string, Native>();
    for (const it of items) if (it.native) for (const k of it.keys) m.set(k, it.native);
    return m;
  }, [items]);
  useEffect(() => setSel(0), [menuQuery]);
  useEffect(() => {
    list.current?.querySelector(`[data-i="${sel}"]`)?.scrollIntoView({ block: "nearest" });
  }, [sel]);

  const openPop = (v: null | "model" | "effort" | "mode" | "info") => {
    setMenuHidden(true);
    setPop(v);
  };
  const runNative = (n: Native) => {
    setText("");
    if (n === "model") setPop("model");
    else if (n === "effort") setPop("effort");
    else if (n === "mode") setPop("mode");
    else if (n === "clear") void newChat({ provider: chat.provider, cwd: chat.cwd, model: chat.model });
    else if (n === "restart") askRestart(chat.id);
    else {
      setInfoTab(n === "usage" ? "usage" : n);
      setInfoTurn(null);
      setPop("info");
    }
  };

  const send = (raw?: string, now = false) => {
    const t = (raw ?? text).trim();
    const { atts, reading } = raw === undefined ? readyAttachments(chat.id) : { atts: [], reading: false };
    // Review notes on diff lines (ReviewNotes.tsx) go after the message, not with a slash command; alone if nothing is typed.
    const notes = raw === undefined && !t.startsWith("/") ? reviewNotesOf(key) : [];
    if ((!t && !atts.length && !notes.length) || disabled || reading) return;
    // `/restart [message]`: coool's own, also while a turn runs (asked first then).
    const restart = atts.length ? null : parseRestart(t);
    if (restart && !reopen) {
      hist.current = { i: null, draft: "" };
      // Its message stays in the box until the restart took it (lib/actions.ts `restartChat`).
      if (!restart.message) setText("");
      askRestart(chat.id, restart.message);
      return;
    }
    const m = /^\/(\S+)\s*$/.exec(t);
    const native = m && !atts.length ? nativeByKey.get(m[1].toLowerCase()) : undefined;
    if (native) return runNative(native);
    // What the person picked in the 3D panel goes with this message (not with a slash command), then the chips clear.
    const pick = t.startsWith("/") ? undefined : useView3dPicks.getState().byChat[of];
    const said = withReviewNotes(t, notes);
    const out = withCodeHeader(withContext(said, pick ?? EMPTY_PICK), useStore.getState().rightPanel[chatPanelKey(of)]);
    // The chips clear once the message went (a refused or failed send keeps them), unless the pick changed meanwhile.
    const sentOk = () => {
      if (pick && out !== said && useView3dPicks.getState().byChat[of] === pick) clearPick(of);
      if (notes.length) clearNotes(key, notes.map((n) => n.id));
    };
    if (reopen) {
      // Everything stays in the box until the chat is open and has taken the message.
      const files = useAttach.getState().drafts[chat.id] ?? [];
      setOpening(true);
      keepInPlace(key);
      void reopen
        .open(picked)
        .then(async (id) => {
          if (id === undefined) return;
          // `/restart` on an ended chat is only this: open it again, and say what follows it.
          const first = restart ? (restart.message ?? "") : out;
          const there = first || atts.length ? onItsWay(id, restart ? first : t, atts) : null;
          noteSent(voiceId, t);
          setText("");
          setDraft(key, "");
          useAttach.getState().clear(chat.id);
          if (!first && !atts.length) return;
          if (await chatCall(id, () => api().chatSend(id, first, atts))) {
            there?.();
            return sentOk();
          }
          // Not sent: it waits in the box of the chat that is open now.
          offerDraft(id, t);
          for (const d of files) useAttach.getState().put(id, d);
          there?.();
        })
        .finally(() => setOpening(false));
      return;
    }
    if (atts.length) {
      // While a turn runs, they go with a steering note (both CLIs take images mid-turn); else a message of their own.
      if (working && (chat.pendingPermission || chat.pendingQuestion)) return;
      hist.current = { i: null, draft: "" };
      noteSent(voiceId, t);
      const there = onItsWay(chat.id, t, atts, { clear: true });
      setText("");
      const kept = useAttach.getState().drafts[chat.id] ?? [];
      useAttach.getState().clear(chat.id);
      const sent = working ? steer(chat, out, now, atts) : chatCall(chat.id, () => api().chatSend(chat.id, out, atts));
      void sent.then((ok) => {
        if (ok) sentOk();
        else {
          // Not sent: the text (if nothing else was typed meanwhile) and the attachments come back to the composer.
          restoreDraft(chat.id, t);
          for (const d of kept) useAttach.getState().put(chat.id, d);
        }
        there();
      });
      return;
    }
    hist.current = { i: null, draft: "" };
    // While a turn runs, plain text steers it (a slash command still goes to the CLI as before).
    if (working && !t.startsWith("/")) {
      if (chat.pendingPermission || chat.pendingQuestion) return;
      noteSent(voiceId, t);
      const there = onItsWay(chat.id, t, [], { clear: true });
      setText("");
      void steer(chat, out, now).then((ok) => {
        if (ok) sentOk();
        else restoreDraft(chat.id, t);
        there();
      });
      return;
    }
    noteSent(voiceId, t);
    const there = onItsWay(chat.id, t, [], { clear: true });
    setText("");
    void chatCall(chat.id, () => api().chatSend(chat.id, out)).then((ok) => {
      if (ok) sentOk();
      else restoreDraft(chat.id, t);
      there();
    });
  };
  sendRef.current = () => send();
  // ⌘↵ in a review note's field sends from here: what is typed, and every note.
  useReviewSend(key, () => sendRef.current());
  const noteN = useReviewNotes(key).length;

  const pick = (it: MenuItem, run: boolean) => {
    // Tab completes `/restart ` so a message can follow it; Enter restarts.
    if (it.native === "restart" && !run) return setText("/restart ");
    if (it.native) return runNative(it.native);
    // Commands that need arguments get completed, not run.
    if (run && !/^</.test(it.hint)) send(`/${it.name}`);
    else setText(`/${it.name} `);
  };

  const interrupt = () => void chatCall(chat.id, () => api().chatInterrupt(chat.id));

  const onKey = (e: React.KeyboardEvent<HTMLTextAreaElement>) => {
    if (e.nativeEvent.isComposing) return;
    const el = e.currentTarget;
    // Tab accepts the fixer's suggestion at (or after) the caret, when there is one and the slash menu is closed.
    if (!menuOpen && fixKey(e, voiceId)) return;
    if (menuOpen && matches.length) {
      if (e.key === "ArrowDown") return e.preventDefault(), setSel((v) => (v + 1) % matches.length);
      if (e.key === "ArrowUp") return e.preventDefault(), setSel((v) => (v - 1 + matches.length) % matches.length);
      if (e.key === "Tab") return e.preventDefault(), pick(matches[sel], false);
      if (e.key === "Enter" && !e.shiftKey) return e.preventDefault(), pick(matches[sel], true);
      if (e.key === "Escape") return e.preventDefault(), e.stopPropagation(), setMenuHidden(true);
    }
    // ⇧⌘↵ sends, then opens the next chat that wants the person (lib/flow.ts); a slash command just runs here.
    if (e.key === "Enter" && e.shiftKey && (e.metaKey || e.ctrlKey)) {
      e.preventDefault();
      if (!can) return;
      const cmd = text.trim().startsWith("/");
      send();
      if (!cmd && !reopen) goNextAfterSend(chat.id);
      return;
    }
    if (e.key === "Enter" && !e.shiftKey) {
      e.preventDefault();
      return send(undefined, e.metaKey || e.ctrlKey);
    }
    if (e.key === "Escape" && working && !text) {
      e.preventDefault();
      return interrupt();
    }
    // Prompt history: up at the first line, down at the last.
    const prompts = chat.prompts;
    if (e.key === "ArrowUp" && prompts.length && !el.value.slice(0, el.selectionStart).includes("\n")) {
      const h = hist.current;
      const i = h.i === null ? prompts.length - 1 : Math.max(0, h.i - 1);
      if (h.i === null) h.draft = text;
      if (h.i === 0) return;
      e.preventDefault();
      h.i = i;
      setText(prompts[i]);
      setMenuHidden(true);
      requestAnimationFrame(() => ta.current?.setSelectionRange(0, 0));
    } else if (e.key === "ArrowDown" && hist.current.i !== null && !el.value.slice(el.selectionEnd).includes("\n")) {
      e.preventDefault();
      const h = hist.current;
      const i = h.i! + 1;
      if (i >= prompts.length) {
        h.i = null;
        setText(h.draft);
      } else {
        h.i = i;
        setText(prompts[i]);
      }
      setMenuHidden(true);
    }
  };

  const can = (!!text.trim() || readyN > 0 || noteN > 0) && readingN === 0 && !disabled && !(working && (chat.pendingPermission || chat.pendingQuestion) && !text.trim().startsWith("/"));
  // Fallback (no chat_steer in the backend): held notes go out as one prompt when the turn ends.
  useEffect(() => {
    if (!working) flushLocal(chat);
  }, [working]); // eslint-disable-line react-hooks/exhaustive-deps
  const model = picked.model ?? pendingModel ?? chat.model;
  const permissionMode = picked.permissionMode ?? chat.permissionMode;
  const modes = PERMISSION_MODES[chat.provider] ?? [];
  const mode = modes.find((m) => m.id === permissionMode);
  // "Keep working with the lid closed" is on (Settings > General): the mode menu says which modes pause such a run.
  const [lidOn, setLidOn] = useState(false);
  useEffect(() => {
    if (pop !== "mode") return;
    void api()
      .lidStatus()
      .then((l) => setLidOn(!!l?.enabled))
      .catch(() => setLidOn(false));
  }, [pop]);
  const seenMode = useRef<string | null>(null);
  useEffect(() => {
    if (seenMode.current === null) seenMode.current = chat.permissionMode;
  }, [chat.permissionMode]);
  const placeholder = failed
    ? "This chat can't take messages"
    : reopen
      ? opening
        ? "Reopening the chat…"
        : reopen.placeholder
    : disabled
      ? "This chat has ended"
      : chat.pendingPermission || chat.pendingQuestion
        ? "Answer the request above first"
        : working
          ? "Tell the agent more while it works…"
          : `Message ${PROVIDER_SHORT[chat.provider]}…  (/ for commands)`;

  return (
    <div className={cx("composer-dock flex min-h-0 shrink flex-col pb-3", compact ? "px-3" : "px-6")} data-ended-composer={reopen ? "" : undefined}>
      <div className="relative mx-auto flex min-h-0 w-full max-w-[700px] flex-col">
        {/* slash menu */}
        <AnimatePresence>
          {menuOpen && (
            <motion.div
              key="menu"
              initial={{ opacity: 0, y: 6, scale: 0.99 }}
              animate={{ opacity: 1, y: 0, scale: 1 }}
              exit={{ opacity: 0, y: 4, transition: { duration: 0.12 } }}
              transition={{ type: "spring", stiffness: 620, damping: 42 }}
              style={{ transformOrigin: "bottom left" }}
              className="composer-pop absolute inset-x-0 bottom-full z-30 overflow-hidden"
            >
              <div className="@container flex items-center justify-between px-4 pb-1 pt-2.5 text-small text-faint">
                <span className="font-medium">Commands</span>
                <span className="hidden items-center gap-1 @[400px]:flex">
                  <Kbd>↑</Kbd>
                  <Kbd>↓</Kbd> move <Kbd>↵</Kbd> run <Kbd>tab</Kbd> complete
                </span>
              </div>
              <div ref={list} className="scroll max-h-[min(340px,44vh)] p-1.5" data-slash-count={matches.length}>
                {matches.length === 0 && <div className="px-3 py-3 text-base text-dim">No command matches “/{menuQuery}”. Enter sends it as typed.</div>}
                {matches.map((it, i) => {
                  const head = !menuQuery && (i === 0 || matches[i - 1].group !== it.group) ? GROUPS.find((g) => g.id === it.group) : undefined;
                  const alias = menuQuery ? it.aliases.find((a) => a.toLowerCase().startsWith(menuQuery.toLowerCase()) && !it.name.startsWith(menuQuery.toLowerCase())) : undefined;
                  return (
                    <div key={it.name}>
                      {head && (
                        <div className="flex items-center gap-2 px-2.5 pb-1 pt-2 text-small font-medium text-faint first:pt-1">
                          {head.label}
                          <span className=" font-normal normal-case tracking-normal tnum">{items.filter((x) => x.group === it.group).length}</span>
                        </div>
                      )}
                      <button
                        type="button"
                        data-i={i}
                        data-cmd={it.name}
                        data-group={it.group}
                        onMouseMove={() => sel !== i && setSel(i)}
                        onMouseDown={(e) => e.preventDefault()}
                        onClick={() => pick(it, true)}
                        className="relative flex h-[38px] w-full items-center gap-3 rounded-[10px] px-2.5 text-left"
                      >
                        {i === sel && <motion.span layoutId={`slash-sel-${chat.id}`} transition={{ type: "spring", stiffness: 700, damping: 45 }} className="absolute inset-0 rounded-[12px] bg-hover" />}
                        <span className={cx("relative w-[176px] shrink-0 truncate font-mono text-mono-base", it.group === "terminal" ? "text-dim" : "text-fg")} title={`/${it.name}`}>
                          <span className="text-faint">/</span>
                          <Hi text={it.name} q={menuQuery ?? ""} />
                          {alias && <span className="text-faint"> · {alias}</span>}
                        </span>
                        <span className="relative min-w-0 flex-1 truncate text-base text-dim">
                          {it.hint && <span className="mr-1.5 font-mono text-mono-small text-faint">{it.hint}</span>}
                          {it.description}
                        </span>
                        <KindTag group={it.group} />
                      </button>
                    </div>
                  );
                })}
              </div>
            </motion.div>
          )}
        </AnimatePresence>

        <LidAskBanner chat={chat} modes={modes} onModes={() => openPop("mode")} />
        <div
          data-composer-card
          className={cx(
            "composer-card flex min-h-0 flex-col rounded-[26px]",
            (chat.pendingPermission || chat.pendingQuestion) && "composer-needs",
            disabled && "opacity-60",
          )}
        >
          <SteerStrip chat={chat} />
          <VoiceStrip target={voiceId} compact={compact} />
          <AttachTray chat={chat.id} />
          <View3dChips chat={of} />
          <ReviewChips k={key} empty={!text.trim()} canSend={can && !text.trim().startsWith("/")} onSend={() => send()} />
          <div className="relative">
          <FixLayer target={voiceId} ta={ta} text={text} />
          <textarea
            ref={ta}
            data-chat-composer={reopen ? undefined : ""}
            rows={1}
            value={text}
            disabled={disabled}
            placeholder={placeholder}
            onChange={(e) => {
              setText(e.target.value);
              setMenuHidden(false);
              if (hist.current.i !== null && e.target.value !== chat.prompts[hist.current.i]) hist.current.i = null;
            }}
            onKeyDown={onKey}
            onPaste={(e) => {
              // Pasted images and files (a screenshot, files copied in Finder) are attached, not typed.
              const files = [...(e.clipboardData?.files ?? [])];
              if (!files.length || disabled) return;
              e.preventDefault();
              void addFiles(chat.id, files);
            }}
            className={cx("selectable relative block max-h-[200px] min-h-[56px] w-full resize-none bg-transparent px-5 pb-1.5 pt-4 text-prose outline-none placeholder:text-faint", !text && "overflow-hidden whitespace-nowrap text-ellipsis")}
          />
          </div>
          {/* One line at every width: as the composer gets narrower (a wide side panel beside the chat) the chips drop what
              can be told without words. Under 470px the numbers and the effort's name, under 340px the mode's name and the
              context ring (the header has it), under 290px the model's logo, under 245px the effort (/effort); last, a long model name is cut. A container:
              it is the composer's own width that counts, not the window's. */}
          <div className="@container flex items-end gap-1.5 px-2.5 pb-2.5" data-composer-row>
            <div className="flex min-w-0 flex-1 items-center gap-0.5" data-composer-chips>
            <AttachButton chat={chat.id} disabled={off} provider={chat.provider} />
            {/* permission mode */}
            {modes.length > 0 && (
              <div className="relative">
                <Chip className="cchip" active={pop === "mode"} onClick={() => openPop(pop === "mode" ? null : "mode")} title={off ?? `What it may do: ${mode?.label ?? (permissionMode || "its own mode")}`} disabled={!!off}>
                  <ModeGlyph id={permissionMode} chip />
                  {/* A mode switched from elsewhere (an approval's "Allow all edits") flashes in, so it's noticed. */}
                  <motion.span
                    key={chat.permissionMode ?? ""}
                    data-mode-chip={permissionMode ?? ""}
                    className={cx("hidden @[340px]:inline", seenMode.current !== null && seenMode.current !== chat.permissionMode && "mode-flash")}
                    initial={seenMode.current === null || seenMode.current === chat.permissionMode ? false : { opacity: 0, y: 4 }}
                    animate={{ opacity: 1, y: 0 }}
                    transition={{ duration: 0.35, ease }}
                    onAnimationComplete={() => (seenMode.current = chat.permissionMode)}
                  >
                    {mode?.label ?? (permissionMode || "Mode")}
                  </motion.span>
                </Chip>
                <Popover open={pop === "mode"} onClose={() => setPop(null)} side="top" width={320} className="composer-pop">
                  <ModeMenu
                    provider={chat.provider}
                    current={permissionMode}
                    lidOn={lidOn}
                    onPick={(m) => {
                      setPop(null);
                      if (reopen) return setPicked((p) => ({ ...p, permissionMode: m }));
                      void chatCall(chat.id, () => api().chatSetPermissionMode(chat.id, m));
                    }}
                    onSandbox={reopen ? undefined : (m) => {
                      setPop(null);
                      void chatCall(chat.id, () => api().chatSetPermissionMode(chat.id, m.id)).then(
                        (ok) => ok && useChats.getState().local(chat.id, { level: "info", text: `Sandbox: ${m.label.toLowerCase()} from the next turn on.` }),
                      );
                    }}
                  />
                </Popover>
              </div>
            )}
            <div className="ml-auto flex min-w-0 items-center gap-0.5">
            {/* info panel (context / status / usage); a stand-in has no chat to ask yet, the header shows its context */}
            {chat.id >= 0 && <div className={cx("relative", pop !== "info" && "hidden @[340px]:block")}>
              <Chip
                className="cchip"
                active={pop === "info"}
                onClick={() => openPop(pop === "info" ? null : "info")}
                title={failed ? "This chat couldn't be opened: nothing used, nothing to show" : "Context, status and usage (/context, /status, /usage)"}
                disabled={!!failed}
              >
                <ContextRing context={chat.context} model={chat.model} window={chat.contextWindow} />
                {!failed && <span className="hidden tnum @[470px]:inline">{fmtTokens(chat.context)}</span>}
              </Chip>
              <Popover open={pop === "info"} onClose={() => setPop(null)} side="top" align="end" width={400} className="composer-pop">
                <InfoPanel chat={chat} tab={infoTab} onTab={setInfoTab} turn={infoTurn} onTurn={setInfoTurn} />
              </Popover>
            </div>}
            {/* model */}
            <div className="relative min-w-0">
              <Chip className="cchip cchip-model" active={pop === "model"} onClick={() => openPop(pop === "model" ? null : "model")} title={off ?? "Model (/model)"} disabled={!!off || (!!reopen && opening)}>
                <span className={cx("hidden shrink-0 @[290px]:flex", off && "opacity-50")}>
                  <ProviderMark provider={chat.provider} size={14} />
                </span>
                <span data-model-chip={model ?? ""} className="min-w-0 truncate">{model ? modelLabel(model) : chat.ready ? "Default model" : "Model"}</span>
                {pendingModel && <span className="spin size-[9px] rounded-full border border-current border-t-transparent" />}
              </Chip>
              <Popover open={pop === "model"} onClose={() => setPop(null)} side="top" align="end" width={280} className="composer-pop">
                <ModelPicker
                  chat={chat}
                  current={model}
                  others={others?.map((o) => ({ ...o, onPick: (m) => (setPop(null), o.onPick(m)) }))}
                  onPick={(m) => {
                    setPop(null);
                    if (reopen) return setPicked((p) => ({ ...p, model: m }));
                    if (m === chat.model) return;
                    setPendingModel(m);
                    void chatCall(chat.id, () => api().chatSetModel(chat.id, m)).then((ok) => !ok && setPendingModel(null));
                  }}
                />
              </Popover>
            </div>
            {/* effort: only where the CLI says what the model can do */}
            {!reopen && chat.effort && effortChip(chat.effort) && (
              <div className={cx("relative", pop !== "effort" && "hidden @[245px]:block")}>
                <Chip className="cchip" active={pop === "effort"} onClick={() => openPop(pop === "effort" ? null : "effort")} title={off ?? "Effort (/effort)"} disabled={!!off}>
                  <EffortBars effort={chat.effort} />
                  <span data-effort-chip={chat.effort.level ?? ""} className="hidden @[470px]:inline">{effortChip(chat.effort)}</span>
                </Chip>
                <Popover open={pop === "effort"} onClose={() => setPop(null)} side="top" align="end" width={340} className="composer-pop">
                  <EffortMenu
                    effort={chat.effort}
                    onPick={(e, close) => {
                      if (close) setPop(null);
                      void chatCall(chat.id, () => api().chatSetEffort(chat.id, e));
                    }}
                  />
                </Popover>
              </div>
            )}
            <VoiceButton target={voiceId} disabled={disabled} />
            <FixCount target={voiceId} ta={ta} />
            </div>
            </div>
            <div className="flex h-[34px] shrink-0 items-center gap-1.5" data-composer-actions>
            <AnimatePresence initial={false} mode="popLayout">
              {working && (
                <motion.button
                  key="stop"
                  type="button"
                  initial={{ opacity: 0, scale: 0.8 }}
                  animate={{ opacity: 1, scale: 1 }}
                  exit={{ opacity: 0, scale: 0.8 }}
                  transition={{ duration: 0.16, ease }}
                  onClick={interrupt}
                  data-stop
                  title={"Stop the agent now (Esc).\nTo add something without stopping it, type below and press Enter."}
                  aria-label="Stop"
                  whileTap={{ scale: 0.92 }}
                  className="group relative flex size-[34px] shrink-0 items-center justify-center rounded-full bg-[color-mix(in_oklab,var(--text)_9%,transparent)] text-fg transition-colors duration-150 hover:bg-[color-mix(in_oklab,var(--error)_16%,transparent)] hover:text-err-text"
                >
                  {/* A ring that turns while the agent works; the square in it stops it. */}
                  <svg viewBox="0 0 32 32" className="absolute inset-0 size-full animate-[spin_1.6s_linear_infinite] [.reduce-motion_&]:animate-none" aria-hidden="true">
                    <circle cx="16" cy="16" r="14.75" fill="none" stroke="currentColor" strokeOpacity="0.16" strokeWidth="1.5" />
                    <circle cx="16" cy="16" r="14.75" fill="none" stroke="currentColor" strokeWidth="1.5" strokeLinecap="round" strokeDasharray="24 70" />
                  </svg>
                  <span className="size-[10px] rounded-[2.5px] bg-current transition-transform duration-150 group-hover:scale-110" />
                </motion.button>
              )}
              {(!working || can) && (
                <motion.button
                  key="send"
                  type="button"
                  initial={{ opacity: 0, scale: 0.8 }}
                  animate={{ opacity: 1, scale: 1 }}
                  exit={{ opacity: 0, scale: 0.8 }}
                  transition={{ duration: 0.16, ease }}
                  onClick={() => send()}
                  disabled={!can}
                  whileTap={can ? { scale: 0.92 } : undefined}
                  className={cx(
                    "flex size-[34px] shrink-0 items-center justify-center rounded-full transition-[background-color,color] duration-150",
                    can ? "bg-fg text-bg" : "bg-[color-mix(in_oklab,var(--dim)_14%,transparent)] text-faint",
                  )}
                  data-send
                  title={
                    working
                      ? "Send to the agent while it works.\nEnter: it reads this when it finishes its current step.\n⌘Enter: it stops that step and reads this now."
                      : failed
                        ? "This chat can't take messages"
                        : readingN > 0
                          ? "Wait for the attachments to be read"
                          : "Send (Enter)"
                  }
                >
                  <IArrowUp size={17} strokeWidth={1.9} />
                </motion.button>
              )}
            </AnimatePresence>
            </div>
          </div>
        </div>
        <FixOffer target={voiceId} />
      </div>
    </div>
  );
}

function KindTag({ group }: { group: Group }) {
  if (group === "app") return <span className="relative shrink-0 rounded-[4px] bg-[color-mix(in_oklab,var(--dim)_14%,transparent)] px-1.5 text-small font-semibold text-dim" title="Handled by coool, never sent">in app</span>;
  if (group === "skill")
    return (
      <span className="relative shrink-0 rounded-[4px] bg-[color-mix(in_oklab,var(--accent-2)_14%,transparent)] px-1.5 text-small font-semibold text-dim" title="A skill: sent to the model">
        skill
      </span>
    );
  if (group === "terminal")
    return (
      <span className="relative flex shrink-0 items-center gap-1 rounded-[4px] bg-[color-mix(in_oklab,var(--dim)_12%,transparent)] px-1.5 text-small font-semibold text-dim" title="Only works in the CLI's terminal UI">
        <ITerminal size={12} />
        terminal
      </span>
    );
  return null;
}

export function Caret() {
  return (
<ICaret size={9} strokeWidth={1.75} className="opacity-60" aria-hidden />
  );
}

/**
 * The permission mode menu (the composer's chip, and the New session sheet's before the chat starts). `onSandbox`:
 * Codex's sandbox modes too (a running chat only); `def`: a "CLI's default" row (the sheet).
 */
export function ModeMenu({ provider, current, lidOn, onPick, onSandbox, def }: { provider: Provider; current: string | null; lidOn: boolean; onPick: (id: string) => void; onSandbox?: (m: { id: string; label: string }) => void; def?: { label: string; description: string; onPick: () => void } }) {
  const modes = PERMISSION_MODES[provider] ?? [];
  return (
    <div className="p-1.5">
      <div className="px-3 pb-1.5 pt-2 text-small font-medium text-faint">What it may do</div>
      {lidOn && asksBeforeActing(current) && (
        <div className="mx-1.5 mb-1 rounded-[8px] bg-[color-mix(in_oklab,var(--busy)_12%,transparent)] px-2 py-1.5 text-small leading-[17px] text-busy-text" data-lid-mode-hint>
          Lid closed: this mode stops to ask, and the Mac sleeps soon after a prompt nobody answers. For an unattended run, pick a mode that doesn’t ask{provider === "claude" ? " (in Claude, only Bypass: use it only where you trust the task)" : ""}.
        </div>
      )}
      {def && (
        <button type="button" data-mode-option="" onClick={def.onPick} className={cx(ROW, current === null && "bg-hover")}>
          <span className="mt-[3px]">
            <ModeGlyph id={null} />
          </span>
          <span className="min-w-0 flex-1">
            <span className="block text-base font-medium text-fg">{def.label}</span>
            <span className="block text-small text-dim">{def.description}</span>
          </span>
          {current === null && <ICheck size={15} className="mt-[3px] shrink-0 text-fg" />}
        </button>
      )}
      {modes.map((m) => (
        <button key={m.id} type="button" data-mode-option={m.id} onClick={() => onPick(m.id)} className={cx(ROW, m.id === current && "bg-hover")}>
          <span className="mt-[3px]">
            <ModeGlyph id={m.id} />
          </span>
          <span className="min-w-0 flex-1">
            <span className="block text-base font-medium text-fg">{m.label}</span>
            <span className="block text-small text-dim">{m.description}</span>
          </span>
          {m.id === current && <ICheck size={15} className="mt-[3px] shrink-0 text-fg" />}
        </button>
      ))}
      {onSandbox && (SANDBOX_MODES[provider] ?? []).length > 0 && (
        <>
          <div className="mx-2.5 mt-1 border-t border-hairline px-0.5 pb-1 pt-2.5 text-small font-medium text-faint">Sandbox · from the next turn</div>
          {SANDBOX_MODES[provider].map((m) => (
            <button key={m.id} type="button" onClick={() => onSandbox(m)} className={ROW}>
              <span className="mt-[3px]">
                <ModeGlyph id={m.id === "danger-full-access" ? "never" : m.id === "read-only" ? "plan" : "on-failure"} />
              </span>
              <span className="min-w-0 flex-1">
                <span className="block text-base font-medium text-fg">{m.label}</span>
                <span className="block text-small text-dim">{m.description}</span>
              </span>
            </button>
          ))}
        </>
      )}
    </div>
  );
}

/** A row of the composer's menus. */
const ROW = "flex w-full items-start gap-3 rounded-[14px] px-3 py-2 text-left transition-colors duration-150 hover:bg-hover";

function Hi({ text, q }: { text: string; q: string }) {
  if (!q) return <>{text}</>;
  const i = text.toLowerCase().indexOf(q.toLowerCase());
  if (i < 0) return <>{text}</>;
  return (
    <>
      {text.slice(0, i)}
      <span className="text-accent-text">{text.slice(i, i + q.length)}</span>
      {text.slice(i + q.length)}
    </>
  );
}

/** What the mode lets the agent do, as a picture: ask first, edit, only plan, or go without asking. `chip`: quiet, only the
 * one that never asks keeps its colour. */
export function ModeGlyph({ id, chip }: { id: string | null; chip?: boolean }) {
  const free = id === "bypassPermissions" || id === "never";
  const edits = id === "acceptEdits" || id === "on-failure" || id === "build";
  const Icon = free ? IBolt : edits ? IPencil : id === "plan" ? IList : IShield;
  return <Icon size={15} aria-hidden className={cx("shrink-0", free ? "text-err-text" : !chip && "text-dim")} />;
}

function ModelPicker({ chat, current, onPick, others }: { chat: Chat; current: string | null; onPick: (m: string) => void; others?: OtherModels[] }) {
  const seen = useSeenModels()[chat.provider];
  const status = useLadderStatus();
  // A chat that isn't open yet: the models this CLI reported before.
  const listed = chat.modelOptions.length || chat.id >= 0 ? chat.modelOptions : chatModels(chat.provider, seen, status);
  return <ModelMenu provider={chat.provider} listed={listed} used={chat.models} ready={chat.ready} current={current} onPick={onPick} title={others?.length ? FAMILY[chat.provider] : undefined} after={others?.map((o) => <OtherGroup key={o.provider} other={o} busy={chat.running && chat.state !== "idle"} />)} />;
}

/** Another provider: one row, its models under it once opened. */
function OtherGroup({ other, busy }: { other: OtherModels; busy: boolean }) {
  const [open, setOpen] = useState(false);
  const status = useLadderStatus();
  const seen = useSeenModels()[other.provider];
  const usage = useStore((s) => s.usage);
  const name = FAMILY[other.provider];
  const can = other.stay ? { ok: true, why: "" } : moveReady(other.provider, status, usage);
  const why = busy && !other.stay ? "once this answer is done" : can.ok ? null : can.why;
  const listed = chatModels(other.provider, seen, status);
  return (
    <div data-other-models={other.provider}>
      <button type="button" disabled={!!why} aria-expanded={open} data-other-provider={other.provider} title={why ?? (other.stay ? "Stay with it" : "This chat goes on here, with everything in it")} onClick={() => setOpen(!open)} className={ITEM}>
        <ProviderMark provider={other.provider} size={15} />
        <span className="shrink-0 text-base font-medium text-fg">{name}</span>
        <span className="min-w-0 flex-1 truncate text-right text-small text-faint">{why ?? ""}</span>
        {!why && <ICaret size={12} className={cx("shrink-0 text-faint transition-transform duration-150", open && "rotate-180")} />}
      </button>
      {open && !why && (
        <ModelRows list={listed.length ? listed : [{ id: "", label: `${name}’s default` }]} current={null} row={(o) => (
          <button key={o.id} type="button" data-other-model={o.id} title={o.id} onClick={() => other.onPick(o.id)} className={cx(ITEM, "pl-[37px]")}>
            <span className="min-w-0 truncate text-base text-fg">{o.label}</span>
          </button>
        )} />
      )}
    </div>
  );
}

const ITEM = "flex h-[36px] w-full items-center gap-2.5 rounded-[12px] px-3 text-left transition-colors duration-150 hover:bg-hover disabled:pointer-events-none disabled:opacity-45";

/** The newest of each line of models; the older ones (and `more`) behind a row. */
function ModelRows({ list, current, row, more }: { list: { id: string; label: string }[]; current: string | null; row: (m: { id: string; label: string }) => React.ReactNode; more?: React.ReactNode }) {
  const [all, setAll] = useState(false);
  const { shown, older } = newestModels(list, current);
  return (
    <>
      {shown.map(row)}
      {(older.length > 0 || more) && (
        <button type="button" aria-expanded={all} data-older-models onClick={() => setAll(!all)} className={cx(ITEM, "text-small text-faint")}>
          <span className="flex-1">{older.length ? "More models" : "Another model"}</span>
          <ICaret size={12} className={cx("shrink-0 transition-transform duration-150", all && "rotate-180")} />
        </button>
      )}
      {all && older.map(row)}
      {all && more}
    </>
  );
}

/** The model menu (the composer's chip, and the New session sheet before a chat exists: `ready` false, `listed` the models this CLI reported before). */
export function ModelMenu({ provider, listed, used = {}, ready, current, onPick, before, title = "Model", after }: { provider: Provider; listed: { id: string; label: string }[]; used?: Chat["models"]; ready: boolean; current: string | null; onPick: (m: string) => void; before?: React.ReactNode; title?: string; after?: React.ReactNode }) {
  const [custom, setCustom] = useState("");
  const chat = { provider, ready, modelOptions: listed };
  const options = listed.length ? listed : current ? [{ id: current, label: modelLabel(current) }] : [];
  const total = Object.values(used).reduce((n, u) => n + tokTotal(u), 0);
  const byId = (
    <form
      onSubmit={(e) => {
        e.preventDefault();
        if (custom.trim()) onPick(custom.trim());
      }}
      className="mt-1.5"
    >
      <input
        value={custom}
        onChange={(e) => setCustom(e.target.value)}
        placeholder="Other model id…"
        spellCheck={false}
        className="h-[38px] w-full rounded-[14px] bg-hover px-3 font-mono text-mono-small outline-none transition-colors duration-150 placeholder:font-sans placeholder:text-faint focus:bg-press"
      />
    </form>
  );
  return (
    <div className="p-1.5">
      <div className="px-3 pb-1.5 pt-2 text-small font-medium text-faint">{title}</div>
      {before}
      <ModelRows
        list={options}
        current={current}
        more={chat.modelOptions.length ? byId : undefined}
        row={(o) => {
          const u = used[o.id];
          return (
            <button key={o.id} type="button" data-model-option={o.id} title={o.id} onClick={() => onPick(o.id)} className={cx(ITEM, o.id === current && "bg-hover")}>
              <span className="shrink-0 text-base font-medium text-fg">{o.label}</span>
              {/* The id only where two share a name. */}
              <span className="min-w-0 flex-1 truncate font-mono text-mono-small text-faint">{options.some((x) => x !== o && x.label === o.label) ? o.id : ""}</span>
              {u && total > 0 && <span className="shrink-0 text-small text-faint tnum">{Math.round((tokTotal(u) / total) * 100)}% of this chat</span>}
              {o.id === current && <ICheck size={15} className="shrink-0 text-fg" />}
            </button>
          );
        }}
      />
      {!chat.modelOptions.length && (
        <div className="px-2.5 py-1.5 text-small leading-[17px] text-dim" data-model-list-unknown>
          {!chat.ready
            ? "The list of models comes once the chat has started. You can type a model id below meanwhile."
            : `${PROVIDER_NAME[chat.provider]} didn’t list its models${current ? "" : " or say which one this chat uses"}. Type a model id below to switch.`}
        </div>
      )}
      {!chat.modelOptions.length && byId}
      {after && <div className="mt-1.5 border-t border-hairline pt-1.5">{after}</div>}
    </div>
  );
}
