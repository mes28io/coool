# Rules

A project's written rules as automatic checks. Engine: `crates/core/src/rules/`. One file per rule, `.coool/rules/<id>.json`, committed with the project.

```json
{
  "id": "no-private-api",
  "rule": "The app uses no private macOS API.",
  "why": "...",
  "on": ["app/src-tauri/Cargo.toml"],
  "except": [],
  "kind": "forbid",
  "regex": "macos-private-api",
  "mode": "line",
  "bad": ["features = [\"macos-private-api\"]"],
  "good": ["features = []"]
}
```

- `kind`: `forbid` (no match allowed) or `require` (every file in `on` must match). `mode`: `line` (default) or `file` (the regex sees the whole text; write `(?m)` for line anchors).
- A rule only matches text: there are no commands in it, so running one someone else wrote is safe.
- It counts only while it catches every `bad` sample and passes every `good` one. This is proven again on every load; a rule that fails, or has an unknown key, is reported in `broken`.
- A rule whose `on` matches no file is reported in `dead`.

## Checking

`check(files or the whole tree, base?)` returns findings (rule, file, line, excerpt, why). With a base, a finding is `new` unless the base already had the same line text for that rule in that file (or in a file since removed), so moved lines and renames are not new. `rules_changed` lists rule files edited or removed since the base. With `hold` (landing), the base's rules are used as they were there, and `lost` lists those now gone, broken or checking something else; a retired one isn't lost.

Skipped: ignored files, `.coool/`, links, binary files, over 2 MB, lockfiles, minified files, `dist` / `target` / `node_modules` / `generated` folders, and files marked `@generated` in their first three lines (skips are listed, the first 50).

An exception: `coool-allow: <id> <reason>` on the line or the one above (for a `require` rule, in the first five lines). Without a reason it does nothing. Exceptions are counted and listed.

## Tools

`rules`, `rules_check`, `rule_add`, `rule_retire` (`rules::tools()`, `rules::call(&Ctx, name, args)`). Retiring keeps the file and records the person's words. `fix_message(findings)` is the message for an agent whose turn broke a rule.
