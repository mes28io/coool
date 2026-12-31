---
title: Browser panel and artifacts
paths:
  - app/src/components/{BrowserPanel,ArtifactCard,RightPanel}*.tsx
  - app/src/lib/{browser,browserAgent,pilot,presence,presenceWords,frame,tipPlace}*.ts
  - app/src-tauri/src/{browser,artifact}.rs
  - app/src-tauri/src/device/web*
  - app/src-tauri/src/device/pilot/**
start: coool.app (the panel's page is a native view: the browser mock only stands in for it)
device: mac
---

## What it is

A real web page beside the chat, with tabs, that the person and the agent both drive.

## How a user gets there

Press the globe in a chat's header, or click a link in the chat.

## Steps

1. Press the globe. See: the panel with a start view and an address field.
2. Type a host and press Enter. See: the page loads over https and the tab takes its title.
3. Press + and load a second page, then switch tabs. See: each tab keeps its own page and history.
4. Ask the agent to click something on the page. See: the agent's cursor moves and the page changes.
5. Press Esc and then the globe again. See: the same tabs and pages, not reloaded.

## What usually lies

- The panel is open but the page area is blank or drawn over a menu.
- The agent reports a click that changed nothing.
- A closed tab's page keeps playing.
