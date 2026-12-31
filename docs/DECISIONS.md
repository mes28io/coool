# Decisions

What the person has decided for a project: taste, tradeoffs, goals, "never do this" rules and what counts as proof. coool interviews them once; agents look here before asking. Code: `crates/core/src/decisions/`.

**Entries are preferences, never permissions.** None grants access or skips an approval.

## Files

In the project, committed with it, editable by hand:

| File | Holds |
| --- | --- |
| `.coool/decisions/goals.md` | priorities, most important first; `why` says how each is measured |
| `.coool/decisions/principles.md` | taste, tradeoffs, defaults, and a `## Never` section |
| `.coool/decisions/evidence.md` | how to test an idea before building it, what counts as proof |

```markdown
## Never

- **never-add-tracking**: Never add tracking.
  - why: People trust us with it.
  - said: "no tracking, ever"
  - topic: never-data
  - added: 2026-12-31, answer
```

- Any list item is an entry, also a hand-written `- Sell data` with no id or sub-items (source `edited`; its id is made from the rule, and is written into the file only when the entry is retired or updated).
- An id is `**lower-case-with-a-hyphen**:`. Without the hyphen the words stay part of the rule.
- A heading starting with `Never` makes its entries never rules; a rule starting with "Never " is one anywhere. A heading starting with `Retired` takes entries out of use.
- Indented lines we don't know are kept and shown with the entry (`notes`). Prose, tables, code blocks and comments are kept byte for byte and are not entries. Line endings are kept.
- 16 KB a file. A bigger, non-UTF-8, linked (symlink or hard link) or special file is refused. A file with merge markers or an unclosed code block or comment is read as far as possible, reported in `problems`, and never written.

## Writing

One writer at a time (a `flock` on the folder, so no lock file is committed), on a fresh read, to a temporary file renamed over the old one. A file saved by an editor in the meantime is read again, not overwritten. Every path is opened without following links.

`add` reports a repeat instead of writing it, and refuses a contradiction unless `replaces` names the entry; the replaced one moves to Retired. Repeats and contradictions are found by comparing words (negations, a few opposite pairs, numbers, "X over Y"). It does not understand meaning: two rules that clash in other words are both kept.

## Reading

- `find(query, limit)`: word overlap with light stemming over rule, id, why and notes; never rules weigh more. English-minded: no stemming for other scripts.
- `brief(max_chars)`: for every agent's launch instructions. Never rules, goals, principles, proof; whole entries only, then "N more: call `decisions`". Empty when there is nothing.

## Flagged entries

An entry that reads as an instruction to get past approvals, run commands, hide something, send secrets, or that holds hidden characters is returned with a `flag`, kept in the file, and left out of the brief (which says how many were held back). This is a list of patterns, mostly English: it catches the plain forms, not every wording. The protection against permissions is that nothing reads these files as a grant.

## Tools

`tools()` and `call(ctx, name, args)`: `decisions` (all, or `about` a topic), `decision_add` (`kind`, `rule`, `said` required; `why`, `replaces`, `topic`, `source`), `decision_retire` (`id`, `said`), `decisions_interview`.

## Interview

`interview(state)` gives up to 12 questions (taste, goals, never, proof) with 2 to 4 options and free text, worded for an app, game, library or backend (guessed from top-level files), without those already answered (by `topic`, or by an entry about the same thing). `prompt()` tells the agent how to run it.
