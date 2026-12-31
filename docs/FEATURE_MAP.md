# Feature map

A map of everything a person can do in the project, which agents click through after each change. Engine: `crates/core/src/features/`. The files live in the project and are committed with it.

## Files

`.coool/features/<area>.md`, one per area. `INDEX.md` beside them is generated (don't edit it). Area names are lowercase letters, digits and `-`.

```
---
title: Sidebar
paths:            # globs of the source files that can affect it: * ? within a folder, ** across, {a,b}
  - app/src/components/Sidebar*.tsx
start: http://localhost:1420/     # URL, file or app
device: browser                   # browser, iphone, mac or none
---

## What it is
## How a user gets there
## Steps
1. What the user does. See: what must be seen after it.
## What usually lies
```

Any other text is yours: updates keep it byte for byte. A step may continue on indented lines.

## Checks

`validate` reports: unreadable or broken files, missing sections or steps, duplicate titles, globs that match nothing, source folders no area covers, a stale index.

## Touched areas and results

- `touched(changed_files)`: the areas whose globs match, why, their steps and a fingerprint; also the changed files no area covers. Without a file list, the tool compares the folder with a base commit (default HEAD) by blob id, without running the repository's git filters.
- The fingerprint covers the area's globs, steps and every matching file's name and content.
- `record` takes that fingerprint and is refused if the area changed since. A pass needs every step marked `pass` and evidence files that exist. A failure needs one step marked `fail`.
- Results go to a folder the caller gives, outside the project (one per project), one file per result, the newest 100 per area.
- `state(area)`: `checked` or `failed` (the newest result taken on exactly the current state), `stale` (results, none for this state), `never`.

## Tools

`features`, `features_touched`, `features_record`, `feature_write` (`features::tools()`, `features::call(&Ctx, name, args)`). `feature_write` with `step` corrects one step when the app changed on purpose.

## Limits

200 areas, 64 KB a file, 60 steps. The evidence check only proves the files exist, not what they show.
