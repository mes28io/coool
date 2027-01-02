---
title: Chat and composer
paths:
  - app/src/components/{Chat,ChatComposer,SessionView,Markdown,Media,Attachments,SteerStrip,StepRail,ThinkingWord,PlanCard,TurnBreakdown,InlineDiff,DiffView,Windowed,Shimmer,Skeletons,TerminalView,InfoPanel,ContextMap,ContextPanel,Explain,MoodGlyph,EdgeGlow,WallBackdrop,ArtifactCard,LimitNotice,QuestionLater,Presence}*.tsx
  - app/src/components/voice/**
  - app/src/lib/{chat,drafts,attach,steer,turn,mdSplit,media,plan,planRows,toolNames,format,chatBlocks,chatContext,chatLinks,explain,internalRows,answerKeys,useDraftSync,context,agentContext}*.ts
  - app/src/lib/voice/**
  - crates/core/src/{chat/**,chatctx/**,context/**,tail.rs,artifact.rs,subagents.rs,tags.rs,context.rs,explain.rs,titles.rs}
  - app/src-tauri/src/{chathost,attach,artifact,chatctx}.rs
  - app/src-tauri/src/voice/**
  - crates/whisper/**
  - app/src-tauri/src/media/**
start: http://localhost:1420/ (run `pnpm dev` in app/: the browser mock)
device: browser
---

## What it is

A chat started in coool: streamed replies, step lists, subagent cards, and a composer with slash commands, models and attachments.

## How a user gets there

Open any chat from the sidebar, or start one.

## Steps

1. Open a chat that is working. See: steps appearing one by one, the active one shimmering with a running timer.
2. Type two lines with Shift+Enter, then press Enter. See: one message with both lines in the timeline and an empty composer.
3. While it works, type a note and press Enter. See: the note steers the running turn; the turn is not restarted.
4. Press Esc with an empty composer during a turn. See: the turn stops and the chat says so.
5. Type / in the composer. See: the list of slash commands, filtered as you type.
6. Switch to another chat with text left unsent and come back. See: the text is still there, and only in that chat.
7. Make the pane narrow. See: the composer's chips stay on one line and Send stays reachable.
8. In a chat that isn't working, open the model menu, open another provider's row (GPT, Claude, OpenCode or Gemini), pick a model and send a message. See: the same tab, the earlier messages still above, "Now working with GPT" before the new message, one row for the chat in the sidebar. Ask it about something from the start of the chat: it finds it.

## What usually lies

- The reply streams but the finished turn has no footer, or the spinner never stops.
- Text typed in one chat shows in another.
- Raw markdown (** or |---|) left in a reply.
