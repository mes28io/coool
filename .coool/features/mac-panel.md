---
title: Mac panel (sandbox VM)
paths:
  - app/src/components/MacPanel.tsx
  - app/src/lib/{macDelete,macKeys,mockMac}*.ts
  - app/src-tauri/src/device/vm*
start: coool.app, with the sandbox Mac installed
device: mac
---

## What it is

A macOS virtual machine in the right panel for using and testing Mac apps away from the person's own Mac.

## How a user gets there

Press the Mac button in a chat's header.

## Steps

1. Press the Mac button. See: the sandbox Mac's screen, or the offer to download it with its size.
2. Click and type in the sandbox Mac. See: the input arrives there and not in coool.
3. Press Esc or switch panel and come back. See: the same Mac, still running.

## What usually lies

- A download starts without being asked.
- The screen shows but clicks go nowhere.
