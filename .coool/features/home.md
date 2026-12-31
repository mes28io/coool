---
title: Home (mission control)
paths:
  - app/src/components/{MissionControl,MissionCard,Away,AgentLanes,Ledger,ChangeLedger,CommitTrail,FanOut,AgentFill}*.tsx
  - app/src/lib/{mission,away,lanes,laneLog,gitTrail,ledger,agentFill,mockGit}*.ts
  - crates/core/src/gitlog.rs
start: http://localhost:1420/ (run `pnpm dev` in app/: the browser mock)
device: browser
---

## What it is

What every agent is doing and has done in one project at a time: sessions, changes, the commit trail and agent lanes.

## How a user gets there

Open the app with nothing open, press the Home button in the rail, or press Cmd+0.

## Steps

1. Press Home in the rail. See: project tabs with a state dot and a count, and the cards Sessions, Changes and the commit trail for the current project.
2. Click another project's tab. See: the cards change to that project and the tab is raised; the tabs keep their order.
3. Click a session row in the Sessions card. See: that session opens in a tab.
4. Go back Home and click the + at the right of the project tabs. See: the New session sheet with that project's folder chosen.
5. Narrow the window below 900px of content. See: one column in the same order, nothing cut off or overlapping.

## What usually lies

- The cards render but show another project's rows after switching tabs.
- Rows show a stale time or state while the mock keeps changing.
- "While you were away" repeats something that needs the person (it must not).
