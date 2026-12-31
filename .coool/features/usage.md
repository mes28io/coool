---
title: Usage
paths:
  - app/src/components/Usage.tsx
  - app/src/lib/{limitRules,ladder}*.ts
  - crates/core/src/{usage,usage_sched,opencode_go,polish}.rs
  - crates/core/src/usage_*/**
start: http://localhost:1420/?usage=high (the browser mock)
device: browser
---

## What it is

How much of each plan's limits is used and when they reset.

## How a user gets there

Press Usage at the bottom of the rail, or "Show usage" in the palette.

## Steps

1. Press Usage in the rail. See: one block per provider with a row per limit window, a percent and its reset time.
2. Hover a reset time. See: the exact date and time.
3. Press Use a reset where offered, then cancel. See: it asked first and nothing changed.
4. Press the same rail button again. See: back to the app.

## What usually lies

- A provider that is signed out shows 0% as if unused.
- "Resets in" counts down past zero.
- Old numbers shown as current.
