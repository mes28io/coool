---
title: Jobs and helpers (Ladder)
paths:
  - app/src/components/{AgentsPanel,LaneHelperRows,LaneHelperView,LadderBudget,LadderOnboarding,LadderSheetRow,LadderTally,RightPanel,ModeSwitch,Activity}*.tsx
  - app/src/lib/{agentCards,agentState,helperCards,ladder,ladderCaps,ladderTiers,ladderHelpers,ladderWait,laneHelpers,laneHelpersLive,cardFold,deviceTurn,stopped}*.ts
  - crates/core/src/{ladder/**,lanes.rs,lineage.rs,rollout/**,rollout.rs,agyhome.rs,opencode_go.rs}
  - app/src-tauri/src/ladder.rs
  - app/src-tauri/src/ladder/**
  - app/src-tauri/src/{lanewall,setupwall,wallshare}.rs
  - app/src-tauri/src/capprobe*
  - app/src-tauri/src/capprobe/**
start: http://localhost:1420/ (run `pnpm dev` in app/: the browser mock)
device: browser
---

## What it is

The Jobs panel: subagents, child jobs, background shells and Ladder helpers of a chat.

## How a user gets there

Open a chat with agents running and press the Jobs button in its header.

## Steps

1. Press the Jobs button in a chat with agents. See: one card per agent or shell with its current step, time and tokens.
2. Click a card. See: its steps unfold, or the timeline scrolls to it.
3. Stop a running one. See: its card says stopped and its timer stops.
4. Wait for one to finish. See: its card shows done with its result and the header's running count drops.

## What usually lies

- A finished background helper stays running forever.
- A card counts the launch reply as the helper's result.
- Helpers of another chat appear here.
