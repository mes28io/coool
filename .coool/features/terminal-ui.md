---
title: Terminal interface
paths:
  - crates/tui/**
start: cargo run -p coool-tui
device: none
---

## What it is

The second front end: the same sessions as the app, listed and driven from a terminal.

## How a user gets there

Run coool's terminal program in a shell.

## Steps

1. Start it. See: the list of sessions with their states.
2. Press j and k. See: the selection moves and the detail follows it.
3. Press ?. See: the list of keys.
4. Press q and confirm if asked. See: the shell back, with no broken characters.

## What usually lies

- The list draws once and never updates.
- The terminal is left in raw mode after quitting.
