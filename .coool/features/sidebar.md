---
title: Sidebar, rail and tabs
paths:
  - app/src/components/{Sidebar,SidebarRecent,Rail,Workspace,TitleEdit,HoverCard,AgentMark,AgentsButton,Tooltips,Palette}*.tsx
  - app/src/{App,main}.tsx
  - app/src/store.ts
  - app/src/lib/{sidebar,sessionsMerge,tabStripRules,triage,titles,fuzzy,shortcuts,contextMenu,layout}*
  - app/src/lib/menus/*.ts
  - crates/core/src/{hub,model,claude,codex,titles,origin,lifecycle,watch,tail,project}.rs
start: http://localhost:1420/ (run `pnpm dev` in app/: the browser mock)
device: browser
---

## What it is

Sessions grouped by project with status dots, the rail of global buttons, the tab strip with splits, and the command palette.

## How a user gets there

Always visible in Code mode. Cmd+B shows or hides the sidebar, Cmd+K opens the palette.

## Steps

1. Click a session in the sidebar. See: it opens in a tab and its row is selected.
2. Double-click the session's title, type a new name and press Enter. See: the new title in the sidebar, the tab and the header.
3. Open two more sessions and press Cmd+\. See: two sessions side by side, each with its own content.
4. Press Cmd+W. See: the focused pane or tab closes and the others stay.
5. Press Cmd+K, type part of a project name and press Enter. See: the matching session opens.
6. Open many tabs. See: tabs shrink, never scroll, and the extras fold into a +N button whose menu brings one back.
7. Hover a button in the rail. See: coool's own tooltip, not the system's.

## What usually lies

- A status dot stays green after the chat was opened.
- A tab of a closed session stays in the strip.
- The sidebar works with 3 sessions and stutters with 50.
