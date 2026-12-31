---
title: iPhone panel
paths:
  - app/src/components/{DevicePanel,DeviceUser}.tsx
  - app/src/lib/{deviceTurn,mockSim}*.ts
  - app/src-tauri/src/device/{mod,mcp,sim,gate}*
  - app/src-tauri/src/device/**
  - app/src-tauri/native/**
start: coool.app, with Xcode installed
device: iphone
---

## What it is

coool's own iOS Simulator shown live in the right panel, driven by the person and the agent without taking focus.

## How a user gets there

Press the iPhone button in a chat's header.

## Steps

1. Press the iPhone button. See: the panel with the device picker, or Set up iPhone when there is none.
2. Boot the device. See: Booting, then its live screen; Simulator.app does not open and nothing takes focus.
3. Click an app icon on the screen. See: the app opens on the device.
4. Ask the agent to open Settings on the device. See: the screen changes and "Agent is driving" shows.
5. Press Home in the panel's bar. See: the home screen.

## What usually lies

- The picture is a frozen last frame.
- The screen is blurry or stretched.
- A tap lands beside where it was clicked.
