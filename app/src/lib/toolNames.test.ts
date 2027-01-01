// The one naming function for tool calls (lib/toolNames.ts): a table of real calls -> row text.
// Tool names and inputs are taken from the self-test logs (inspo runs) and the coool-device tool list
// (app/src-tauri/src/device/{mcp,web,vm}.rs); results are the first lines those tools really return.
// Run: node --test app/src/lib/toolNames.test.ts

import assert from "node:assert/strict";
import { test } from "node:test";
import { groupOf, parseMcp, permissionWhat, readableToolNames, rowText, serverLabel, shortUrl, stepParts, toolChips, toolRow, toolRowFromText, words, type ToolCallLike } from "./toolNames.ts";

const D = (t: string) => `mcp__coool-device__${t}`;
const done = (name: string, input: unknown, output: string, ok = true): ToolCallLike => ({ name, input, output, ok });
const run = (name: string, input: unknown): ToolCallLike => ({ name, input, output: "", ok: null });

test("parseMcp: Claude and Codex spellings", () => {
  assert.deepEqual(parseMcp("mcp__coool-device__browser_navigate"), { server: "coool-device", tool: "browser_navigate" });
  assert.deepEqual(parseMcp("mcp__claude_ai_Claude_Docs__batch"), { server: "claude_ai_Claude_Docs", tool: "batch" });
  assert.deepEqual(parseMcp("coool-device.browser_batch"), { server: "coool-device", tool: "browser_batch" });
  assert.deepEqual(parseMcp("codex_apps.higgsfield.jobs_wait"), { server: "codex_apps", tool: "higgsfield.jobs_wait" });
  assert.deepEqual(parseMcp("mcp__cua_repl"), { server: "cua_repl", tool: "" });
  for (const n of ["Bash", "Read", "apply_patch", "web_search", "Task", "view_image", "update_plan"]) assert.equal(parseMcp(n), null, n);
});

const TABLE: [string, ToolCallLike, string][] = [
  // Browser, from the inspo self-test runs.
  ["navigate", done(D("browser_navigate"), { url: "https://www.affectui.com/components/" }, "opened https://www.affectui.com/components/\n(load 1100 ms)"), "Opened affectui.com/components"],
  ["navigate, running", run(D("browser_navigate"), { url: "https://www.affectui.com/components/agent-crew" }), "Opening affectui.com/components/agent-crew"],
  ["long URL is trimmed in the middle", done(D("browser_navigate"), { url: "https://docs.example.com/guides/getting-started/installation/macos/apple-silicon/troubleshooting" }, "opened …"), "Opened docs.example.com/guides/getting-…troubleshooting"],
  ["click with the result's label", done(D("browser_click"), { id: 2 }, 'clicked button "Decline" at (412,388)\n\n…'), 'Clicked "Decline"'],
  ["click while running", run(D("browser_click"), { id: 12 }), "Clicking #12"],
  ["click failed", done(D("browser_click"), { id: 99 }, "no element 99 on the page", false), "Couldn't click #99"],
  ["type, plain field", done(D("browser_type"), { id: 4, text: "ahmet@example.com" }, 'typed "ahmet@example.com" into textbox "Email" (replacing what it held)'), 'Typed into "Email" · "ahmet@example.com"'],
  ["type, hidden field stays hidden", done(D("browser_type"), { id: 7, text: "hunter2" }, 'typed 7 characters into textbox "Password" (hidden field)'), 'Typed into "Password" · 7 characters, hidden'],
  ["type while running never shows the text", run(D("browser_type"), { id: 7, text: "hunter2" }), "Typing into #7"],
  ["type into a password-named field without the hidden flag", done(D("browser_type"), { id: 3, text: "s3cret" }, 'typed "s3cret" into textbox "API key" (replacing what it held)'), 'Typed into "API key" · 6 characters'],
  ["scroll", done(D("browser_scroll"), { direction: "down" }, "scrolled down 640 px"), "Scrolled down"],
  ["scroll to the bottom", done(D("browser_scroll"), { direction: "bottom" }, "scrolled to the bottom"), "Scrolled to the bottom"],
  ["screenshot", done(D("browser_screenshot"), {}, "screenshot (120 ms)"), "Took a screenshot"],
  ["observe", done(D("browser_observe"), { all: true, text_max: 20000 }, "affectUI — https://www.affectui.com/components/agent-crew\nready · …"), "Read the page affectui.com/components/agent-crew"],
  ["wait_for text", done(D("browser_wait_for"), { text: "Saved" }, '"Saved" to appear after 420 ms'), 'Waited for "Saved"'],
  ["wait_for idle, timed out", done(D("browser_wait_for"), { idle: true }, "timed out after 5019 ms waiting for the page to settle: it keeps changing (live content or an animation); the page as it is now", false), "Waited 5 s page kept changing"],
  ["wait_for text, timed out", done(D("browser_wait_for"), { text: "Done", timeout_ms: 3000 }, 'timed out after 3002 ms waiting for "Done" to appear', false), 'Waited 3 s "Done" never showed'],
  ["batch", done(D("browser_batch"), { actions: [{ type: "a@b.c", id: 4 }, { click: 7 }, { wait_for: "Saved" }] }, "1. typed …\n2. clicked …\n3. waited …"), "Did 3 steps on the page type, click, wait"],
  ["batch stopped at a step", done(D("browser_batch"), { actions: [{ click: 1 }, { click: 2 }, { click: 3 }] }, "1. clicked …\n2. FAILED: no element 2 (stopped; later steps not run)", false), "Stopped at step 2 of 3 on the page"],
  ["press", done(D("browser_press"), { key: "Enter", id: 4 }, 'pressed Enter on textbox "Search"'), "Pressed Enter"],
  ["back", done(D("browser_back"), {}, "went back\n(load 300 ms)"), "Went back"],
  ["select", done(D("browser_select"), { id: 9, value: "Blue" }, 'selected "Blue" in combobox "Color"'), 'Chose "Blue" in "Color"'],
  ["tabs new", done(D("browser_tabs"), { action: "new", url: "https://example.com" }, "opened tab 2"), "Opened a new tab example.com"],
  // iPhone
  ["tap with its label", done(D("tap"), { target: "k3f" }, 'tapped "Settings" at (201,412)'), 'Tapped "Settings"'],
  ["tap while running", run(D("tap"), { target: "k3f" }), "Tapping #k3f"],
  ["long press", done(D("tap"), { target: "a1", hold_ms: 800 }, 'long-pressed "Photo" at (100,200)'), 'Long-pressed "Photo"'],
  ["iPhone type into a field", done(D("type"), { text: "hello", into: "q1" }, 'tapped "Search" at (200,80), typed "hello"'), 'Typed into "Search" · "hello"'],
  ["iPhone type into a passcode field stays hidden", done(D("type"), { text: "123456", into: "p" }, 'tapped "Passcode" at (200,80), typed "123456"'), 'Typed into "Passcode" · 6 characters'],
  ["iPhone type, field unknown: only the length", done(D("type"), { text: "secret words" }, 'typed "secret words"'), "Typed 12 characters"],
  ["iPhone scroll", done(D("swipe"), { scroll: "down" }, "scrolled down"), "Scrolled down"],
  ["iPhone home button", done(D("press"), { button: "home" }, "pressed the home button"), "Pressed Home"],
  ["iPhone observe", done(D("observe"), {}, "Settings · 14 elements"), "Read the screen"],
  ["iPhone open app", done(D("app"), { action: "launch", bundle_id: "com.apple.Preferences" }, "launched"), "Opened com.apple.Preferences"],
  ["iPhone batch", done(D("batch"), { actions: [{ tap: "a" }, { type: "x" }, { tap: "b" }, { wait_for: "Done" }] }, "1. …"), "Did 4 steps on the iPhone tap, type, wait"],
  // Mac
  ["mac click", done(D("mac_click"), { target: "b7" }, 'clicked "Save" at (640,512)'), 'Clicked "Save"'],
  ["mac double click", done(D("mac_click"), { target: "f2", count: 2 }, 'double-clicked "Notes.txt" at (40,90)'), 'Double-clicked "Notes.txt"'],
  ["mac app", done(D("mac_app"), { action: "launch", app: "TextEdit" }, "launched TextEdit (com.apple.TextEdit)"), "Opened TextEdit"],
  ["mac shell", done(D("mac_shell"), { command: "sw_vers -productVersion" }, "15.2"), "Ran on the Mac sw_vers -productVersion"],
  ["mac screenshot", done(D("mac_screenshot"), {}, ""), "Took a screenshot"],
  // Pilot
  ["pilot_run", run(D("pilot_run"), { goal: "Open Settings and read the iOS version", target: "iphone" }), "Pilot · iPhone Open Settings and read the iOS version"],
  // Other servers: "<server> · <tool in words>" with the telling argument.
  ["github", done("mcp__github__create_pull_request", { title: "Fix the cart crash", head: "fix/cart" }, "#412"), "github · Create pull request Fix the cart crash"],
  ["supabase", done("mcp__supabase__execute_sql", { project_id: "abc", query: "select count(*) from orders" }, "[]"), "supabase · Execute sql select count(*) from orders"],
  ["claude.ai connector name", done("mcp__claude_ai_Claude_Docs__batch", { batch: [] }, "ok"), "Claude Docs · Batch"],
  ["uuid connector", done("mcp__1a59c906-04da-521d-bda7-7f71b9f9e01c__guide", {}, "ok"), "connector · Guide"],
  ["camelCase tool", done("mcp__Claude_Browser__get_page_text", { tabId: "3" }, "…"), "Claude Browser · Get page text 3"],
  ["secrets never become the detail", done("mcp__stripe__create_customer", { api_key: "sk_live_x", email_hint: "ok" }, ""), "stripe · Create customer ok"],
  // From real transcripts (the Chrome extension's tools): the action reads, typed text never does.
  ["computer tool: the action, not the coordinates", done("mcp__claude-in-chrome__computer", { action: "left_click", coordinate: [10, 20], tabId: 3 }, ""), "claude-in-chrome · Computer left click"],
  ["computer tool typing: never the text", done("mcp__claude-in-chrome__computer", { action: "type", text: "+90 537 000 00 00", tabId: 3 }, ""), "claude-in-chrome · Computer type"],
  ["the _mcp suffix is dropped", done("mcp__claude-in-chrome__tabs_context_mcp", { createIfEmpty: true }, ""), "claude-in-chrome · Tabs context"],
  ["Codex spelling", done("coool-device.browser_navigate", { url: "https://example.com/a/" }, "opened"), "Opened example.com/a"],
  ["long server names are clipped", done("mcp__my_really_long_company_server__ping", {}, ""), "my really long… · Ping"],
  // Built-ins keep their name and the core's summary.
  ["Bash", done("Bash", { command: "pnpm test" }, "ok"), "Bash pnpm test"],
];

for (const [what, call, want] of TABLE) {
  test(`row: ${what}`, () => {
    const call2 = call.name === "Bash" ? { ...call, summary: "Bash · pnpm test" } : call;
    assert.equal(rowText(toolRow(call2)), want);
  });
}

test("a timed-out wait is neutral, not a failure to act on", () => {
  const r = toolRow(done(D("browser_wait_for"), { idle: true }, "timed out after 5019 ms waiting for the page to settle", false));
  assert.equal(r.soft, true);
  assert.equal(toolRow(done(D("browser_click"), { id: 1 }, "no element", false)).soft, undefined);
});

test("families and chips", () => {
  assert.equal(toolRow(run(D("browser_click"), { id: 1 })).family, "browser");
  assert.equal(toolRow(run(D("tap"), {})).family, "iphone");
  assert.equal(toolRow(run(D("mac_type"), { text: "x" })).family, "mac");
  assert.equal(toolRow(run("mcp__github__list_issues", {})).family, "mcp");
  assert.equal(groupOf(D("browser_screenshot")), "Browser");
  assert.equal(groupOf(D("observe")), "iPhone");
  assert.equal(groupOf(D("mac_observe")), "Mac");
  assert.equal(groupOf(D("pilot_run")), "Pilot");
  assert.equal(groupOf("Task"), "Agent");
  const tools = [...Array(13)].map(() => ({ name: D("browser_click") })).concat([...Array(4)].map(() => ({ name: D("tap") })), [{ name: D("pilot_run") }, { name: "Read" }]);
  assert.deepEqual(toolChips(tools), [["Browser", 13], ["iPhone", 4], ["Pilot", 1], ["Read", 1]]);
});

test("transcript lines: the summary's detail, never the typed text", () => {
  assert.equal(rowText(toolRowFromText(`${D("browser_navigate")} · https://www.affectui.com/components/`)), "Opened affectui.com/components");
  assert.equal(rowText(toolRowFromText(`${D("browser_type")} · hunter2`)), "Typed into a field");
  assert.equal(rowText(toolRowFromText(`${D("type")} · 123456`)), "Typed into a field");
  assert.equal(rowText(toolRowFromText(`${D("mac_type")} · my passphrase`)), "Typed into a field");
  assert.equal(rowText(toolRowFromText(D("browser_screenshot"))), "Took a screenshot");
  assert.equal(rowText(toolRowFromText(`${D("tap")} · k3f`)), "Tapped #k3f");
  assert.equal(rowText(toolRowFromText(`${D("pilot_run")} · Open Settings`)), "Pilot · iPhone Open Settings");
  assert.equal(rowText(toolRowFromText("mcp__supabase__list_tables · public")), "supabase · List tables public");
  assert.equal(rowText(toolRowFromText("Read · ~/code/app/src/a.ts")), "Read ~/code/app/src/a.ts");
  assert.deepEqual(stepParts("Bash · pnpm build"), { name: "Bash", detail: "pnpm build" });
  assert.deepEqual(stepParts(`${D("browser_click")}`), { name: "Clicked", detail: "" });
});

test("permission requests read in the base form", () => {
  assert.deepEqual(permissionWhat(D("browser_navigate"), { url: "https://affectui.com/components" }, ""), { name: "Browser", detail: "open affectui.com/components" });
  assert.deepEqual(permissionWhat(D("browser_type"), { id: 3, text: "hunter2" }, `${D("browser_type")} · hunter2`), { name: "Browser", detail: "type into #3" });
  assert.deepEqual(permissionWhat("mcp__github__create_pull_request", { title: "Fix" }, ""), { name: "github", detail: "Create pull request Fix" });
  assert.deepEqual(permissionWhat("Bash", { command: "rm -rf dist" }, "Bash · rm -rf dist"), { name: "Bash", detail: "rm -rf dist" });
});

test("helpers", () => {
  assert.equal(words("create_pull_request"), "Create pull request");
  assert.equal(words("getPageText"), "Get page text");
  assert.equal(serverLabel("claude_ai_Gmail"), "Gmail");
  assert.equal(shortUrl("https://www.example.com/"), "example.com");
  assert.equal(shortUrl("example.com/a?x=1"), "example.com/a");
});

test("ToolSearch: the names it loads read as rows do; pilot_run on the Mac says Mac", () => {
  const r = toolRow({ name: "ToolSearch", input: { query: "select:mcp__coool-device__browser_navigate,mcp__coool-device__browser_click,mcp__weather__get_forecast" }, ok: true });
  assert.equal(r.detail, "Browser navigate, Browser click, weather · Get forecast");
  assert.ok(!/mcp__/.test(toolRow({ name: "ToolSearch", summary: "ToolSearch · select:mcp__coool-device__tap", ok: true }).detail));
  assert.equal(toolRow({ name: "ToolSearch", input: { query: "slack send" }, ok: true }).detail, "slack send");
  assert.equal(toolRow({ name: "mcp__coool-device__pilot_run", input: { target: "mac", goal: "Open Calculator" }, ok: true }).label, "Pilot · Mac");
});

// The 3D panel's `davids` server (Blender driven headless): phrases, counted as "3D".
const V = (t: string) => `mcp__davids__${t}`;
const V_TABLE: [string, ToolCallLike, string][] = [
  ["python with a label, running", run(V("execute_python"), { code: "import bpy", label: "House_Walls" }), 'Building "House_Walls"'],
  ["python with a label, done", done(V("execute_python"), { code: "import bpy", label: "House_Walls" }, "ok"), 'Built "House_Walls"'],
  ["python with a label, failed", done(V("execute_python"), { code: "x", label: "House_Walls" }, "NameError", false), 'Couldn\'t build "House_Walls"'],
  ["python without a label never shows the code", run(V("execute_python"), { code: "import bpy; bpy.ops.mesh.primitive_cube_add()" }), "Running Python in Blender"],
  ["python without a label, done", done(V("execute_python"), { code: "x" }, "ok"), "Ran Python in Blender"],
  ["python without a label, failed", done(V("execute_python"), { code: "x" }, "boom", false), "Python failed in Blender"],
  ["python, scene only", done(V("execute_python"), { code: "x" }, "ok\n[coool-3d-check: scene]"), "Ran Python scene only"],
  ["python, checked", done(V("execute_python"), { code: "x" }, "ok\n[coool-3d-check: checked: downloads a texture]"), "Ran Python checked: downloads a texture"],
  ["python, blocked", done(V("execute_python"), { code: "x" }, "Blocked\n[coool-3d-check: blocked: would read ~/.ssh]", false), "Blocked would read ~/.ssh"],
  ["python, failed but scene only", done(V("execute_python"), { code: "x" }, "NameError\n[coool-3d-check: scene]", false), "Python failed in Blender scene only"],
  ["python with a label, scene only", done(V("execute_python"), { code: "x", label: "House_Walls" }, "ok\n[coool-3d-check: scene]"), 'Built "House_Walls" · scene only'],
  ["python with a label, checked", done(V("execute_python"), { code: "x", label: "House_Walls" }, "ok\n[coool-3d-check: checked: downloads a texture]"), 'Built "House_Walls" · checked: downloads a texture'],
  ["python with a label, blocked", done(V("execute_python"), { code: "x", label: "House_Walls" }, "x\n[coool-3d-check: blocked: would read ~/.ssh]", false), 'Blocked "House_Walls" · would read ~/.ssh'],
  ["python, spacing and case tolerated", done(V("execute_python"), { code: "x" }, "ok\n[Coool-3D-Check:   scene ]"), "Ran Python scene only"],
  ["python, a garbled check line is ignored", done(V("execute_python"), { code: "x" }, "ok\n[coool-3d-check: maybe]"), "Ran Python in Blender"],
  ["python, running with no output yet is unchanged", run(V("execute_python"), { code: "x" }), "Running Python in Blender"],
  ["scene_info", run(V("scene_info"), {}), "Reading the scene"],
  ["scene_info, done", done(V("scene_info"), {}, "{}"), "Read the scene"],
  ["get_view_context", run(V("get_view_context"), {}), "Reading selection and pins"],
  ["get_view_context, done", done(V("get_view_context"), {}, "{}"), "Read selection and pins"],
  ["focus on a list", done(V("focus"), { objects: ["Tree_Pine.012", "a", "b", "c"] }, "ok"), 'Showed "Tree_Pine.012" +3'],
  ["focus on names", run(V("focus"), { names: ["Door"] }), 'Showing "Door"'],
  ["focus on one name", done(V("focus"), { name: "Roof" }, "ok"), 'Showed "Roof"'],
  ["focus on one object", done(V("focus"), { object: "Roof" }, "ok"), 'Showed "Roof"'],
  ["focus with only a label", done(V("focus"), { label: "the porch" }, "ok"), 'Showed "the porch"'],
  ["focus with nothing", run(V("focus"), {}), "Showing"],
  ["Codex spelling", done("davids.focus", { objects: ["A", "B"] }, "ok"), 'Showed "A" +1'],
  ["set_view", done(V("set_view"), { view: "three_quarter_front" }, "ok"), "Moved the view to three quarter front"],
  ["look, sheet", run(V("look"), {}), "Looking at it from several angles"],
  ["look, strip", done(V("look"), { mode: "strip" }, "ok"), "Looked at the animation's frames"],
  ["generate_3d, start", done(V("generate_3d"), { image: "refs/knight.png", name: "Knight" }, "job"), 'Started a 3D draft from a picture "Knight"'],
  ["generate_3d, poll", run(V("generate_3d"), { job: "g1", wait: 120 }), "Waiting for the 3D draft"],
  ["propose_parts", done(V("propose_parts"), { object: "Knight" }, "ok"), 'Worked out the parts of "Knight"'],
  ["separate_parts", run(V("separate_parts"), { object: "Knight" }), 'Splitting into parts "Knight"'],
  ["repair_part", done(V("repair_part"), { object: "Helmet" }, "ok"), 'Repaired "Helmet"'],
  ["retopo_part", done(V("retopo_part"), { object: "Helmet" }, "ok"), 'Rebuilt the mesh of "Helmet"'],
  ["bake_from_source", run(V("bake_from_source"), { object: "Helmet" }), 'Baking colours onto "Helmet"'],
  ["propose_cut", done(V("propose_cut"), { object: "Knight" }, "ok"), 'Drew a cut line on "Knight"'],
  ["restore_version by number", run(V("restore_version"), { version: 3 }), "Restoring version 3"],
  ["restore_version by id, done", done(V("restore_version"), { id: "a1b2" }, "ok"), "Restored version a1b2"],
  ["restore_version by label", done(V("restore_version"), { label: "before roof" }, "ok"), 'Restored version "before roof"'],
  ["restore_version, failed", done(V("restore_version"), { name: "x" }, "no", false), 'Couldn\'t restore version "x"'],
  ["render a preview", run(V("render"), { kind: "preview" }), "Rendering a preview"],
  ["render the final by mode with a camera", done(V("render"), { mode: "final", camera: "Cam" }, ""), "Rendered the final Cam"],
  ["render a turntable by quality", done(V("render"), { quality: "turntable" }, ""), "Rendered a turntable"],
  ["render, unknown kind", run(V("render"), { kind: "wild" }), "Rendering"],
  ["render, no kind", done(V("render"), {}, ""), "Rendered"],
  ["get_latest_render", run(V("get_latest_render"), {}), "Looking at the latest render"],
  ["get_latest_render, done", done(V("get_latest_render"), {}, ""), "Looked at the latest render"],
  ["viewport_screenshot", run(V("viewport_screenshot"), {}), "Looking at the viewport"],
  ["viewport_screenshot, done", done(V("viewport_screenshot"), {}, ""), "Looked at the viewport"],
  ["render_preview", run(V("render_preview"), { view: "front" }), "Rendering a preview front"],
  ["render_preview by camera, done", done(V("render_preview"), { camera: "Camera.001" }, ""), "Rendered a preview Camera.001"],
  ["render_preview bare", done(V("render_preview"), {}, ""), "Rendered a preview"],
  ["undo", run(V("undo"), {}), "Undoing"],
  ["undo with a label", done(V("undo"), { label: "House_Walls" }, "ok"), 'Undid "House_Walls"'],
  ["find_assets", run(V("find_assets"), { query: "pine tree", kind: "model" }), 'Searching assets for "pine tree"'],
  ["find_assets, no query", done(V("find_assets"), {}, "[]"), "Searched assets"],
  ["finder_find_assets", done(V("finder_find_assets"), { query: "oak" }, "[]"), 'Searched assets for "oak"'],
  ["import_asset", done(V("import_asset"), { source: "polyhaven", id: "oak_01" }, "ok"), "Imported oak_01 from polyhaven"],
  ["import_asset, id only", run(V("finder_import_asset"), { id: "oak_01" }), "Importing oak_01"],
  ["import_asset, failed", done(V("import_asset"), { source: "polyhaven", id: "oak_01" }, "404", false), "Couldn't import oak_01 from polyhaven"],
  ["find_addons", done(V("find_addons"), { query: "scatter" }, "[]"), 'Searched add-ons for "scatter"'],
  ["install_addon by id", run(V("install_addon"), { id: "scatter_pro" }), "Installing add-on scatter_pro"],
  ["install_addon by url", done(V("install_addon"), { url: "https://www.example.com/a/b.zip" }, "ok"), "Installed add-on example.com/a/b.zip"],
  ["install_addon, failed", done(V("finder_install_addon"), { id: "x" }, "no", false), "Couldn't install add-on x"],
  ["find_python_library", done(V("find_python_library"), { name: "trimesh" }, "ok"), "Looked up trimesh"],
  ["install_python_library", run(V("install_python_library"), { name: "trimesh" }), "Installing trimesh"],
  ["cache_status", done(V("cache_status"), {}, "ok"), "Checked the asset cache"],
  ["clean_cache", run(V("finder_clean_cache"), {}), "Cleaning the asset cache"],
  ["clean_cache, done", done(V("clean_cache"), {}, "ok"), "Cleaned the asset cache"],
  ["critic", run(V("davids_critique"), {}), "Asking the critic"],
  ["critic, done", done(V("davids_critique"), {}, "ok"), "The critic reviewed it"],
  ["export check", done(V("davids_export_check"), {}, "ok"), "Checked the export"],
  ["add human", run(V("davids_add_human"), {}), "Adding a human"],
  ["animate from video", done(V("davids_animate_from_video"), { video: "/Users/a/clips/walk.mp4" }, "ok"), "Animated from video walk.mp4"],
  ["animate from video by path, running", run(V("davids_animate_from_video"), { path: "run.mov" }), "Animating from video run.mov"],
  ["texture from photos", done(V("davids_texture_from_photos"), {}, "ok"), "Textured from photos"],
  ["combat clip", done(V("davids_apply_combat_clip"), { clip: "sword_slash" }, "ok"), "Applied a combat clip sword_slash"],
  ["combat clip by name", run(V("davids_apply_combat_clip"), { name: "punch" }), "Applying a combat clip punch"],
  ["history", run(V("history"), { limit: 10 }), "Reading the project history"],
  ["history, done", done(V("history"), {}, "ok"), "Read the project history"],
  ["diff", done(V("diff"), { a: "3fa2c1d", b: "9e8d7c6" }, "ok"), "Compared versions"],
  ["diff, no args, running", run(V("diff"), {}), "Comparing versions"],
  ["restore with a commit", done(V("restore"), { commit: "3fa2c1d4e5f6a7b8" }, "ok"), "Restored 3fa2c1d"],
  ["restore without a commit", done(V("restore"), {}, "ok"), "Restored an earlier version"],
  ["restore_version by commit", done(V("restore_version"), { commit: "3fa2c1d4e5f6" }, "ok"), "Restored version 3fa2c1d"],
  ["branch with a name", done(V("branch"), { name: "tall-tower" }, "ok"), 'Started version "tall-tower"'],
  ["branch without a name", run(V("branch"), {}), "Starting a new version"],
  ["switch with a name", done(V("switch"), { name: "tall-tower" }, "ok"), 'Switched to "tall-tower"'],
  ["switch without a name", done(V("switch"), {}, "ok"), "Switched version"],
  ["branches", done(V("branches"), {}, "ok"), "Listed versions"],
  ["use_branch_as_main with a name", done(V("use_branch_as_main"), { name: "tall-tower" }, "ok"), 'Made "tall-tower" the main version'],
  ["use_branch_as_main without a name", done(V("use_branch_as_main"), {}, "ok"), "Made a version the main one"],
  ["learn with a rule", done(V("learn"), { rule: "I like steep roofs", why: "x", topic: "roofs" }, "ok"), 'Learned "I like steep roofs"'],
  ["learn without a rule", done(V("learn"), {}, "ok"), "Learned a preference"],
  ["forget with a rule", done(V("forget"), { rule: "I like steep roofs" }, "ok"), 'Forgot "I like steep roofs"'],
  ["forget without a rule", run(V("forget"), {}), "Forgetting a preference"],
  ["checkpoint with a summary", done(V("checkpoint"), { summary: "Steeper darker roof", done: ["a"] }, "ok"), 'Saved "Steeper darker roof"'],
  ["checkpoint without a summary", done(V("checkpoint"), {}, "ok"), "Saved the project"],
  ["checkpoint, long summary is clipped", done(V("checkpoint"), { summary: "A".repeat(80) }, "ok"), `Saved "${"A".repeat(39)}…"`],
  ["render by intent: final", done(V("render"), { intent: "final" }, ""), "Rendered the final"],
  ["render by intent: turntable", run(V("render"), { intent: "turntable" }), "Rendering a turntable"],
  ["engine server name reads 3D too", done("mcp__davids-blender__checkpoint", { summary: "Steeper darker roof" }, "ok"), 'Saved "Steeper darker roof"'],
  ["another engine operator", done(V("davids_bake_lights"), { name: "Sun" }, "ok"), "3D · Bake lights Sun"],
  ["any other tool", done(V("set_frame"), { frame: 3, name: "Cube" }, "ok"), "3D · Set frame Cube"],
];

for (const [what, call, want] of V_TABLE) {
  test(`3D row: ${what}`, () => {
    const r = toolRow(call);
    assert.equal(r.family, "view3d");
    assert.equal(r.group, "3D");
    assert.equal(r.raw, call.name);
    assert.equal(rowText(r), want);
  });
}

test("3D: davids-blender is the panel's server, davids_cloud stays ordinary", () => {
  const r = toolRow(done("mcp__davids-blender__checkpoint", { summary: "x" }, "ok"));
  assert.equal(r.family, "view3d");
  assert.equal(r.group, "3D");
  assert.equal(toolRow(run("mcp__davids-blender-cloud__x", {})).family, "mcp");
  assert.equal(toolRow(run("mcp__davids_cloud__x", {})).family, "mcp");
  assert.equal(readableToolNames("mcp__davids-blender__history"), "3D history");
});

test("3D: the code never shows, chips count 3D, only the exact server is the panel", () => {
  assert.ok(!rowText(toolRow(run(V("execute_python"), { code: "import bpy" }))).includes("bpy"));
  const tools = [...Array(6)].map((_, n) => ({ name: n % 2 ? "davids.focus" : V("scene_info") })).concat([{ name: "Bash" }]);
  assert.deepEqual(toolChips(tools), [["3D", 6], ["Bash", 1]]);
  assert.equal(groupOf(V("execute_python")), "3D");
  assert.equal(groupOf("davids.focus"), "3D");
  assert.equal(toolRow(run("mcp__davids_cloud__x", {})).family, "mcp");
  assert.equal(groupOf("mcp__davids_cloud__x"), "davids cloud");
  assert.equal(toolRow(run("mcp__my-davids__focus", {})).family, "mcp");
});

test("3D: names in a ToolSearch query read as 3D", () => {
  assert.equal(readableToolNames("select:mcp__davids__scene_info,mcp__davids__finder_find_assets"), "3D scene info, 3D finder find assets");
  assert.equal(readableToolNames("mcp__davids__scene_info"), "3D scene info");
});

test("3D transcript lines: execute_python's code is dropped, the others keep their detail", () => {
  assert.equal(rowText(toolRowFromText(`${V("execute_python")} · import bpy; bpy.ops.wm.save_mainfile()`)), "Ran Python in Blender");
  assert.equal(rowText(toolRowFromText(`${V("focus")} · Tree_Pine.012`)), 'Showed "Tree_Pine.012"');
  assert.equal(rowText(toolRowFromText(`${V("finder_find_assets")} · pine`)), 'Searched assets for "pine"');
  assert.equal(rowText(toolRowFromText(`${V("import_asset")} · oak_01`)), "Imported oak_01");
  assert.equal(rowText(toolRowFromText(V("scene_info"))), "Read the scene");
  assert.equal(rowText(toolRowFromText(`davids.davids_animate_from_video · /a/walk.mp4`)), "Animated from video walk.mp4");
});

test("3D permission requests read in the base form", () => {
  assert.deepEqual(permissionWhat(V("execute_python"), { code: "x", label: "House_Walls" }, ""), { name: "3D", detail: 'build "House_Walls"' });
  assert.deepEqual(permissionWhat(V("execute_python"), { code: "x" }, ""), { name: "3D", detail: "run Python in Blender" });
  assert.deepEqual(permissionWhat(V("focus"), { objects: ["A", "B"] }, ""), { name: "3D", detail: 'show "A" +1' });
  assert.deepEqual(permissionWhat(V("find_assets"), { query: "oak" }, ""), { name: "3D", detail: 'search assets for "oak"' });
  assert.deepEqual(permissionWhat(V("davids_critique"), {}, ""), { name: "3D", detail: "ask the critic" });
  assert.deepEqual(permissionWhat(V("restore_version"), { label: "v1" }, ""), { name: "3D", detail: 'restore version "v1"' });
  assert.deepEqual(permissionWhat(V("viewport_screenshot"), {}, ""), { name: "3D", detail: "look at the viewport" });
});

test("design tools read as design steps", () => {
  const r = toolRow({ name: "mcp__coool-device__design_apply", input: { label: "Sign-in screen", ops: [{}, {}] }, ok: true });
  assert.deepEqual([r.label, r.detail, r.group], ["Designed", "Sign-in screen", "Design"]);
  assert.equal(toolRow({ name: "mcp__coool-device__design_render", input: { node: "home" }, ok: true }).detail, "[home]");
  assert.equal(toolRow({ name: "mcp__coool-device__design_export", input: { node: "home", format: "react" }, ok: true }).detail, "[home] as react");
  assert.equal(groupOf("mcp__coool-device__design_context"), "Design");
  assert.equal(readableToolNames("select:mcp__coool-device__design_read"), "Design read");
});

test("Revana's one generate tool is named after what it makes", () => {
  const row = (input: unknown, tool = "generate_video") => {
    const r = toolRow({ name: `mcp__claude_ai_Revana__${tool}`, input, summary: `mcp__claude_ai_Revana__${tool} · A cat` });
    return [r.label, r.detail];
  };
  assert.deepEqual(row({ model: "muse-image-2.0", prompt: "A cat" }), ["Revana · Generate picture", "muse-image-2.0 · A cat"]);
  assert.equal(row({ model: "soul-2", prompt: "A cat", count: 3 })[0], "Revana · Generate 3 pictures");
  assert.equal(row({ model: "minimax-h3-image", prompt: "x" })[0], "Revana · Generate picture");
  assert.equal(row({ model: "minimax-h3", prompt: "x" })[0], "Revana · Generate video");
  assert.equal(row({ model: "suno-v6", prompt: "x" })[0], "Revana · Generate music");
  assert.equal(row({ model: "elevenlabs-v3", prompt: "x" })[0], "Revana · Generate voice");
  assert.deepEqual(row({ prompt: "A cat" }), ["Revana · Generate video", "A cat"]);
  assert.deepEqual(row({ model: "brand-new-1", prompt: "A cat" }), ["Revana · Generate", "brand-new-1 · A cat"]);
  // Only the prompt is known (an old transcript line): no guess.
  assert.deepEqual(row({}), ["Revana · Generate", "A cat"]);
  assert.equal(row({ shots: [{ model: "soul-2", prompt: "a" }, { model: "nano-banana-3", prompt: "b", count: 3 }] }, "generate_video_batch")[0], "Revana · Generate 4 pictures");
});
