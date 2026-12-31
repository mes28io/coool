---
title: History
paths:
  - app/src/components/HistoryPage.tsx
  - app/src/lib/{history,historyRules,mockHistory,mockWhy,mockTitles,mockIdeas}*.ts
  - crates/core/src/history/**
  - app/src-tauri/src/history.rs
start: http://localhost:1420/ (run `pnpm dev` in app/: the browser mock)
device: browser
---

## What it is

Every past session on the Mac, found by its words and opened in coool.

## How a user gets there

Press Cmd+Y, or All history in the sidebar or the New session sheet.

## Steps

1. Press Cmd+Y. See: past sessions newest first, with project, agent and where each ran.
2. Search a word from a session. See: only matching sessions, with the word marked.
3. Open a result. See: its transcript opens.
4. Press Esc. See: back to where you were.

## What usually lies

- Results ignore a filter that is still shown as on.
- An opened row shows a different session.
