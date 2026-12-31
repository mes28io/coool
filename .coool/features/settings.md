---
title: Settings and first run
paths:
  - app/src/components/SettingsPage.tsx
  - app/src/components/settings/**
  - app/src/components/onboarding/**
  - app/src/components/{LidAskBanner,LifeNotice,UpdatePanel,UpdateScreen,AgySignIn,Platform,Backdrop,MenuBarDemo,Demos,Wordmark,primitives,icons}*.tsx
  - app/src/lib/{prefs,settingsTypes,onboarding,lid,lidLive,life,lifeRules,update,updateView,remote,remoteNotes,platform,systemPerms,glass,glassHoles,motion,animPause,animRules,wallRules,perfCount,fullscreen,mockSettings,mockLife,mockRemote,mockUpdate,boot}*.ts
  - app/src/styles.css
  - app/src-tauri/src/{apps,glass,life,motion,power,remote,lib,main}*
  - app/src-tauri/src/{lid,update,remote,menubar,prefs}/**
  - crates/remote/**
  - crates/core/src/{insights,platform,hublock,cache,loader,util}.rs
start: http://localhost:1420/ (run `pnpm dev` in app/: the browser mock)
device: browser
---

## What it is

Every preference, in one full-screen page with search, and the steps a first run walks through.

## How a user gets there

Press Cmd+, or the Settings button in the rail.

## Steps

1. Press Cmd+,. See: the Settings page with its categories; the app behind stays as it was.
2. Type in Search settings. See: matching rows from every category, or "Nothing matches".
3. Change the theme under Appearance. See: the app repaints at once.
4. Change a switch, leave Settings and come back. See: the switch is still as you left it.
5. Press Esc. See: back to the same tabs, scroll and sidebar.

## What usually lies

- A switch flips but nothing reads it.
- A setting is lost after a restart.
- A row is unreachable by search.
