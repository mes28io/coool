---
title: Approvals and Needs you
paths:
  - app/src/components/needs/**
  - app/src/components/{RiskTag,DeviceUser}.tsx
  - app/src/components/{Chat,SessionView}.tsx
  - app/src/lib/{needs,risk,questionKeys,flow,flowRules,notifyRoute}*.ts
  - crates/core/src/chat/{judge,mod}.rs
  - crates/core/src/chat/judge/**
  - crates/core/src/pyjudge.rs
  - app/src-tauri/src/notify.rs
start: http://localhost:1420/?needs=demo (the browser mock)
device: browser
---

## What it is

Permission requests, plans and questions that wait on the person, answered in the chat or on the Needs you page.

## How a user gets there

A card appears in the chat; the rail's bell opens the Needs you page.

## Steps

1. Press the bell in the rail. See: the list of everything waiting, with the same count as the badge.
2. Select an item. See: the whole request (command, diff or URL), why it is asking, and Allow once and Deny.
3. Press Allow once. See: the item leaves the list, the badge drops by one and the chat carries on.
4. Select another and press Deny. See: it is denied and the chat says so.
5. Open a chat with a request and press Cmd+Enter. See: the request is allowed once, not saved as a rule.
6. Press Esc on the Needs you page. See: back to the app as it was.

## What usually lies

- The card disappears but the chat stays in "needs you".
- Cmd+Enter answers a request hidden under a sheet or Settings.
- A long command is shown cut off, so it is approved unread.
