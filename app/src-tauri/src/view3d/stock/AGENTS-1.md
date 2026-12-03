# {name}

This folder is a 3D project made with Davids (Blender). Treat it like a code project.

## Read first

- `PROJECT.md`: current state of the project and how to integrate the assets.
- `HISTORY.md`: what happened and why, one section per request.
- `scene.json`: the exact objects, materials and transforms. `git log -p scene.json` is the readable 3D diff.
- `skills/`: general 3D skills plus `project-*` skills. The `project-*` skills are this owner's rules: follow them.

## Tools

When Davids View is running, the `davids-blender` MCP tools are available: `scene_info`,
`execute_python`, `get_view_context`, `history`, `diff`, `restore`, `branch`, `learn`, and more.

## Rules

- Units are metres, Z up.
- Never edit `exports/` by hand. It is regenerated from the .blend.
- Change assets through Blender and the tools, not by editing files.
- Every change is committed automatically. Call `checkpoint` at the end of a turn.
- When the owner corrects you or states a preference, call `learn` so the rule is kept for next time.
