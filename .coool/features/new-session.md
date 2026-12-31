---
title: New session
paths:
  - app/src/components/{NewSession,Composer,CompareModels,Sheets,Models,EffortMenu,CarryOn}*.tsx
  - app/src/lib/{startModes,folders,folderRules,compare,handoff,carryOn,providers,models,effort,projectFileRules,mockFolders}*.ts
  - crates/core/src/{folders/**,pty.rs,shells.rs,platform.rs,attach.rs,media.rs,lineage.rs,gitcfg.rs,safefs.rs,safefs/**}
  - app/src-tauri/src/{folders,projectfile,login,env}.rs
  - app/src-tauri/src/prefs/**
start: http://localhost:1420/ (run `pnpm dev` in app/: the browser mock)
device: browser
---

## What it is

The sheet that picks an agent, a folder, a model, a mode and a first prompt, then starts a chat.

## How a user gets there

Press Cmd+T, the New session button, or the + on a project.

## Steps

1. Press Cmd+T. See: the sheet with agent cards, the folder chooser and recent sessions.
2. Pick the other agent. See: its models and modes in the chips.
3. Choose a folder from the list. See: the folder's name in the sheet and what is in it.
4. Type a prompt and press Cmd+Enter. See: a new chat tab with that prompt as its first message, and a reply streaming.
5. Open the sheet again and press Esc. See: the sheet closes and the app is as before.

## What usually lies

- The sheet starts a chat with the default model when another was picked.
- Start is enabled with no folder.
- The first prompt is dropped when the start is slow.
