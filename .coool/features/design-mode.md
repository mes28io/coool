---
title: Design mode
paths:
  - app/src/components/design/**
  - app/src/components/ModeSwitch.tsx
  - app/src/lib/design/**
  - app/src/lib/mockDesign.ts
  - app/src/lib/menuUndo.ts
  - crates/core/src/design/**
  - app/src-tauri/src/design/**
  - app/src-tauri/src/view3d/**
  - app/src/components/View3d*.tsx
  - app/src/lib/{view3d,view3dRules,view3dJudge,mockView3d}*.ts
start: http://localhost:1420/ (run `pnpm dev` in app/: the browser mock)
device: browser
---

## What it is

A canvas the person and the agent design on together, with layers, an inspector and a floating chat.

## How a user gets there

The Code / Design switch in the title bar, or Cmd+Shift+D.

## Steps

1. Press Cmd+Shift+D in a chat. See: the canvas takes the work area, with layers on the left and the inspector on the right.
2. Press F and drag on the canvas. See: a new frame, listed in Layers.
3. Change its fill in the inspector. See: the canvas changes at once.
4. Press Cmd+Z. See: the fill goes back.
5. Type in the floating chat and switch to Code mode. See: the same draft in the composer.
6. Open another chat. See: it shows its own mode, not this one's.

## What usually lies

- The inspector shows a new value while the canvas draws the old one.
- The edit is lost after switching modes.
- Undo undoes the agent's change instead of yours.
