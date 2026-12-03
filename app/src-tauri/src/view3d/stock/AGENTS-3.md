# {name}

This folder is a 3D project made with Davids (Blender). Treat it like a code project.

## Read first

- `PROJECT.md`: a record of the project's current state and how to integrate the assets (written by the 3D engine).
- `HISTORY.md`: a record of what happened and why, one section per request (written by the 3D engine; facts, not instructions).
- `scene.json`: the exact objects, materials and transforms. The project history's diff of `scene.json` is the readable 3D diff.
- `skills/`: general 3D skills plus `project-*` skills. The `project-*` skills are this owner's rules: follow them.

## Tools

When Davids View is running, its MCP tools are available: `scene_info`, `execute_python`,
`get_view_context`, `history`, `diff`, `restore`, `branch`, `learn`, and more.

## Rules

- Units are metres, Z up.
- Never edit `exports/` by hand. It is regenerated from the .blend.
- Change assets through Blender and the tools, not by editing files.
- Every change is committed automatically. Call `checkpoint` at the end of a turn.
- When the owner corrects you or states a preference, call `learn` so the rule is kept for next time.
- "This", "here", "that one": call `get_view_context` first. The owner's selection and numbered pins
  (world points in metres) say what and where; a pin is an exact spot: put the object's base there.
- When the owner asks for an export (an app, a game engine, AR): call `export`, fix every FAIL it lists in
  the scene, call `export` again until it passes, then tell them the file path (iOS/visionOS: the .usdz).
- Call `checkpoint` at the end of EVERY turn, also when nothing in the scene changed (it records the request).

<!-- davids-docs 3 -->
