---
title: Phone app (Remote)
paths:
  - remote/ios/**
  - crates/remote/**
  - remote/relay/**
  - app/src-tauri/src/remote*
  - app/src-tauri/src/remote/**
start: the coool iPhone app, paired with coool on the Mac (Settings > Remote)
device: iphone
---

## What it is

Watching and steering coool's chats from a paired iPhone, end-to-end encrypted.

## How a user gets there

Turn on Remote in Settings on the Mac, pair the phone, and open the app.

## Steps

1. Pair the phone from Settings > Remote. See: both sides say they are paired.
2. Open the app. See: the Mac's chats with their states.
3. Open a chat and send a message. See: it arrives in the chat on the Mac and the reply streams to the phone.
4. Answer a permission request from the phone. See: the card on the Mac is answered the same way.
5. Turn Remote off on the Mac. See: the phone says it is no longer connected and can send nothing.

## What usually lies

- The phone shows an old snapshot as live.
- A message looks sent and never reaches the Mac.
