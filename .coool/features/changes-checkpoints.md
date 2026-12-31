---
title: Changes, review and checkpoints
paths:
  - app/src/components/{ChangesPanel,ReviewNotes,Checkpoints,Rewind,PrShip,DiffView,CommitTrail}*.tsx
  - app/src/lib/{changes,changesRules,changeNotes,projectChanges,reviewNotes,reviewRules,rewind,rewindRules,rewindTone,checkpoints,pr,prRules,patch,mockChanges,mockCheckpoints,mockPr,mockRewind}*.ts
  - crates/core/src/{changes/**,checkpoints/**,pr/**,chat/codex.rs}
  - app/src-tauri/src/{changes,rewind,pr}.rs
start: http://localhost:1420/?changes=demo (the browser mock)
device: browser
---

## What it is

What a chat changed, with Keep, Undo, review notes, commit, and rewinding to before a turn.

## How a user gets there

Press the Changes button in a chat's header.

## Steps

1. Open Changes. See: the changed files with their diffs and added and removed counts.
2. Keep one hunk. See: it is marked reviewed and the others are untouched.
3. Undo one file. See: the file leaves the list and only that file.
4. Hover a line, press +, write a note and press Cmd+Enter. See: the note reaches the chat with the right file and line.
5. Rewind to before a turn and then undo the rewind. See: the files go back and then return, and the chat says what was rewound.

## What usually lies

- Undo reports success but the file is unchanged.
- Changes made by a shell command are missing.
- Line numbers of a note point at the old file.
