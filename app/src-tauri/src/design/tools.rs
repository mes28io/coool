//! The `design_*` tools of `coool-device` (APP_SPEC "Design panel"): an agent reads, edits, renders and exports the
//! chat's project's design files and reads what the person selected and pinned. Scoped to the chat's project folder;
//! changes pass the device gate as the Design panel (the first change in a chat asks once in an asking mode).

use super::{Author, Designs, export, list, project_root, rel_of};
use crate::device::Devices;
use crate::device::gate::{Act, Dev};
use coool_core::design::{import, read};
use serde_json::{Value, json};
use std::sync::Arc;

pub const INSTRUCTIONS: &str = "Design tools (design_*) work on the Design panel beside this chat: a canvas the person \
watches and edits with you, saved as readable JSON in the project (design/<name>.coool-design.json). Start with \
design_context (what the person selected or pinned: \"this\", \"here\") or design_read (the tree with ids). Change it \
with design_apply: a batch of ops (create with nested children, update, delete, move, reparent, group, component, \
instance with overrides, style, page) applied atomically as one undo step the person sees live. Prefer auto-layout \
(layout: {dir, gap, padding, align, justify}, sizing hug/fill) over absolute positions, colour and text styles over \
repeated values, and components with instances for repeated parts. Check your work with design_render (a PNG). \
design_export writes PNG, SVG, React+CSS or SwiftUI; design_import_html turns a page into editable frames.";

fn author(d: &Devices, chat: usize) -> Author {
    let p = d.mcp.provider(chat);
    let name = match p {
        Some("codex") => "Codex",
        Some("opencode") => "OpenCode",
        Some("antigravity") => "Antigravity",
        _ => "Claude",
    };
    Author { kind: "agent".into(), name: name.into(), chat: Some(chat), provider: p.map(String::from) }
}

struct Ctx<'a> {
    d: &'a Arc<Devices>,
    chat: usize,
    cwd: String,
}

impl Ctx<'_> {
    fn designs(&self) -> &Designs {
        &self.d.design
    }
    fn app(&self) -> Option<&tauri::AppHandle> {
        self.d.app_handle()
    }

    /// The file a call is about: `file`, else the one the chat's panel shows, else the project's only (newest) one,
    /// else `design/main.coool-design.json` when `create`.
    fn file(&self, a: &Value, create: bool) -> Result<String, String> {
        if let Some(f) = a["file"].as_str().filter(|f| !f.trim().is_empty()) {
            return rel_of(f);
        }
        if let Some(v) = self.designs().view(self.chat).filter(|v| same_dir(&v.cwd, &self.cwd)) {
            return Ok(v.rel);
        }
        let root = project_root(&self.cwd)?;
        let files = list(&root);
        match files.first() {
            Some(f) => Ok(f.0.clone()),
            None if create => Ok("design/main.coool-design.json".into()),
            None => Err("This project has no design file yet. Make one with design_apply (it creates design/main.coool-design.json), or pass `file`.".into()),
        }
    }

    /// The person's view of `rel` in this chat, if their panel shows it.
    fn view_of(&self, rel: &str) -> Option<super::View> {
        self.designs().view(self.chat).filter(|v| v.rel == rel && same_dir(&v.cwd, &self.cwd))
    }

    fn gate(&self, what: String) -> Result<(), String> {
        self.d.gate_check(self.chat, Act::new(Dev::Design, what))
    }
}

fn same_dir(a: &str, b: &str) -> bool {
    a == b || std::fs::canonicalize(a).ok().zip(std::fs::canonicalize(b).ok()).is_some_and(|(x, y)| x == y)
}

/// One `design_*` call for `chat`.
pub fn call(d: &Arc<Devices>, chat: usize, name: &str, a: &Value) -> Result<Vec<Value>, String> {
    // A computer-use helper's token stands for its lead's devices: the lead's designs and grant are not the helper's.
    if crate::device::gate::acting().is_some_and(|c| c != chat) {
        return Err("The design tools work only in the chat whose project it is; a computer-use helper can't read or change the lead's designs. Tell the lead what to change.".into());
    }
    let cwd = d.mcp.cwd(chat).ok_or("The design tools work on this chat's project folder, and coool doesn't know it for this chat.")?;
    let c = Ctx { d, chat, cwd };
    match name {
        "design_read" => read_tool(&c, a),
        "design_apply" => apply_tool(&c, a),
        "design_render" => render_tool(&c, a),
        "design_context" => context_tool(&c, a),
        "design_export" => export_tool(&c, a),
        "design_import_html" => import_tool(&c, a),
        _ => Err(format!("unknown tool {name}")),
    }
}

fn text(t: String) -> Vec<Value> {
    vec![json!({ "type": "text", "text": t })]
}

fn read_tool(c: &Ctx, a: &Value) -> Result<Vec<Value>, String> {
    let rel = c.file(a, false)?;
    let (doc, version) = c.designs().read(c.app(), &c.cwd, &rel)?;
    c.designs().ask_open(c.app(), c.chat, &rel);
    let depth = a["depth"].as_u64().map(|x| x as usize);
    if a["selection"].as_bool() == Some(true) {
        let sel = c.view_of(&rel).map(|v| v.selection).unwrap_or_default();
        if sel.is_empty() {
            return Ok(text(format!("{}Nothing is selected in the Design panel.", read::header(&doc, &rel, version))));
        }
        let mut t = read::header(&doc, &rel, version);
        t.push_str(&format!("selection ({}):\n", sel.len()));
        for s in sel.iter().filter(|s| doc.nodes.contains_key(*s)) {
            t.push_str(&read::tree(&doc, s, depth.or(Some(2))));
        }
        return Ok(text(t));
    }
    if let Some(n) = a["node"].as_str() {
        let n = n.trim_matches(['[', ']']);
        if !doc.nodes.contains_key(n) {
            return Err(format!("no node [{n}] in {rel}; design_read without node lists the ids"));
        }
        let (ax, ay) = doc.abs(n);
        let mut t = read::header(&doc, &rel, version);
        t.push_str(&format!("[{n}] is at {},{} on its page\n", ax.round(), ay.round()));
        t.push_str(&read::tree(&doc, n, depth));
        return Ok(text(t));
    }
    // A big document: a few levels, with a hint, unless asked for more.
    let depth = depth.or(if doc.nodes.len() > 400 { Some(2) } else { None });
    let page = a["page"].as_str();
    Ok(text(read::document(&doc, &rel, version, page, depth)))
}

fn apply_tool(c: &Ctx, a: &Value) -> Result<Vec<Value>, String> {
    let ops = a["ops"].as_array().cloned().ok_or("design_apply needs `ops`: a list like [{\"op\":\"create\",\"type\":\"frame\",\"preset\":\"iphone\",\"name\":\"Home\"}]")?;
    if ops.is_empty() {
        return Err("`ops` is empty".into());
    }
    let rel = c.file(a, true)?;
    let label = a["label"].as_str().map(|s| s.chars().take(80).collect::<String>()).unwrap_or_else(|| default_label(&ops));
    c.gate(format!("{label} in {rel}"))?;
    c.designs().ask_open(c.app(), c.chat, &rel);
    let page = c.view_of(&rel).map(|v| v.page).filter(|p| !p.is_empty());
    let s = c.designs().apply(c.app(), &c.cwd, &rel, &ops, &label, &author(c.d, c.chat), page.as_deref(), true)?;
    let doc = &s.applied.doc;
    let mut t = format!("Applied {} op{} to {} as one step “{label}” (v{}; the person sees it live and can undo it with ⌘Z).\n", ops.len(), if ops.len() == 1 { "" } else { "s" }, s.rel, s.version);
    let ids = |v: &[String]| v.iter().take(40).map(|i| format!("[{i}]")).collect::<Vec<_>>().join(" ") + if v.len() > 40 { " …" } else { "" };
    let updated: Vec<String> = s.applied.updated().into_iter().filter(|u| !u.contains('.')).collect();
    if !s.applied.created.is_empty() {
        t.push_str(&format!("created: {}\n", ids(&s.applied.created)));
    }
    if !updated.is_empty() {
        t.push_str(&format!("updated: {}\n", ids(&updated)));
    }
    let deleted: Vec<String> = s.applied.deleted.iter().filter(|d| !d.contains('.')).cloned().collect();
    if !deleted.is_empty() {
        t.push_str(&format!("deleted: {}\n", ids(&deleted)));
    }
    for n in &s.notes {
        t.push_str(&format!("Note: {n}\n"));
    }
    // The result as laid out: the created subtrees, then the updated nodes (a few levels, capped).
    let mut shown = String::new();
    let roots: Vec<&String> = s.applied.created.iter().filter(|id| doc.nodes.get(*id).is_some_and(|n| !s.applied.created.contains(&n.parent))).collect();
    for r in roots {
        shown.push_str(&read::tree(doc, r, Some(3)));
    }
    for u in updated.iter().filter(|u| !s.applied.created.contains(u)).take(30) {
        shown.push_str(&read::line(doc, u));
        shown.push('\n');
    }
    let lines: Vec<&str> = shown.lines().collect();
    if !lines.is_empty() {
        t.push_str("\nNow:\n");
        t.push_str(&lines.iter().take(80).cloned().collect::<Vec<_>>().join("\n"));
        if lines.len() > 80 {
            t.push_str(&format!("\n… {} more lines (design_read for the rest)", lines.len() - 80));
        }
        t.push('\n');
    }
    Ok(text(t))
}

fn default_label(ops: &[Value]) -> String {
    let first = ops[0]["op"].as_str().unwrap_or("change");
    let kind = ops[0]["type"].as_str().unwrap_or("");
    let one = match first {
        "create" if !kind.is_empty() => format!("Add {kind}"),
        "instance" => "Add instance".into(),
        "component" => "Make component".into(),
        op => {
            let mut c = op.chars();
            c.next().map(|f| f.to_ascii_uppercase().to_string() + c.as_str()).unwrap_or_default()
        }
    };
    if ops.len() == 1 { one } else { format!("{one} and {} more", ops.len() - 1) }
}

/// The node a render / export is about: `node`, else the person's selection, else the first top-level frame.
fn target(c: &Ctx, rel: &str, doc: &coool_core::design::Doc, a: &Value) -> Result<String, String> {
    if let Some(n) = a["node"].as_str() {
        let n = n.trim_matches(['[', ']']).to_string();
        return if doc.nodes.contains_key(&n) { Ok(n) } else { Err(format!("no node [{n}] in {rel}")) };
    }
    if let Some(v) = c.view_of(rel)
        && let Some(s) = v.selection.iter().find(|s| doc.nodes.contains_key(*s))
    {
        return Ok(s.clone());
    }
    doc.pages.iter().flat_map(|p| p.children.iter()).find(|id| doc.nodes.get(*id).is_some_and(|n| n.kind.framelike())).or_else(|| doc.pages.iter().flat_map(|p| p.children.iter()).next()).cloned().ok_or_else(|| format!("{rel} is empty; nothing to draw"))
}

fn render_tool(c: &Ctx, a: &Value) -> Result<Vec<Value>, String> {
    let rel = c.file(a, false)?;
    let (doc, version) = c.designs().read(c.app(), &c.cwd, &rel)?;
    let node = target(c, &rel, &doc, a)?;
    c.designs().ask_open(c.app(), c.chat, &rel);
    let scale = a["scale"].as_f64().unwrap_or(1.0).clamp(0.1, 4.0);
    let max = a["max_size"].as_f64().unwrap_or(1600.0).clamp(64.0, 4096.0);
    let png = c.designs().render(c.app(), &c.cwd, &rel, &node, scale, max)?;
    let n = &doc.nodes[&node];
    Ok(vec![
        json!({ "type": "text", "text": format!("[{node}] {:?} {}x{} from {rel} v{version}, drawn by the Design panel's renderer.", n.name, n.w.round(), n.h.round()) }),
        json!({ "type": "image", "data": png, "mimeType": "image/png" }),
    ])
}

fn context_tool(c: &Ctx, a: &Value) -> Result<Vec<Value>, String> {
    let Some(v) = c.designs().view(c.chat).filter(|v| same_dir(&v.cwd, &c.cwd)) else {
        let rel = c.file(a, false).ok();
        if let Some(r) = &rel {
            c.designs().ask_open(c.app(), c.chat, r);
        }
        return Ok(text(format!(
            "The Design panel isn't showing in this chat, so nothing is selected or pinned.{}",
            rel.map(|r| format!(" The project's design file is {r}; design_read shows it.")).unwrap_or_default()
        )));
    };
    if a["file"].as_str().is_some_and(|f| rel_of(f).ok().as_deref() != Some(v.rel.as_str())) {
        return Ok(text(format!("The person's panel shows {}, not that file; nothing is selected there.", v.rel)));
    }
    let (doc, version) = c.designs().read(c.app(), &c.cwd, &v.rel)?;
    let page = doc.pages.iter().find(|p| p.id == v.page).map(|p| format!("[{}] {:?}", p.id, p.name)).unwrap_or_else(|| v.page.clone());
    let mut t = format!("{} v{version} · page {page}\n", v.rel);
    let sel: Vec<&String> = v.selection.iter().filter(|s| doc.nodes.contains_key(*s)).collect();
    if sel.is_empty() {
        t.push_str("Selection: nothing\n");
    } else {
        t.push_str(&format!("Selection ({}):\n", sel.len()));
        for s in sel.iter().take(50) {
            let (ax, ay) = doc.abs(s);
            t.push_str(&format!("  {} · on page at {},{}\n", read::line(&doc, s), ax.round(), ay.round()));
        }
    }
    if v.pins.is_empty() {
        t.push_str("Pins: none\n");
    } else {
        t.push_str("Pins (the person's \"here\"):\n");
        for p in &v.pins {
            let on = p.node.as_ref().filter(|n| doc.nodes.contains_key(*n)).map(|n| {
                let (ax, ay) = doc.abs(n);
                format!(" on [{n}] {:?} at {},{} inside it", doc.nodes[n].name, (p.x - ax).round(), (p.y - ay).round())
            });
            t.push_str(&format!("  #{} at {},{} on the page{}{}\n", p.n, p.x.round(), p.y.round(), on.unwrap_or_default(), p.note.as_ref().filter(|n| !n.trim().is_empty()).map(|n| format!(" — {:?}", n)).unwrap_or_default()));
        }
    }
    let vp = &v.viewport;
    t.push_str(&format!("Visible: {},{} {}x{} at {}%\n", vp.x.round(), vp.y.round(), vp.w.round(), vp.h.round(), (vp.zoom * 100.0).round()));
    Ok(text(t))
}

fn export_tool(c: &Ctx, a: &Value) -> Result<Vec<Value>, String> {
    let rel = c.file(a, false)?;
    let (doc, _) = c.designs().read(c.app(), &c.cwd, &rel)?;
    let node = target(c, &rel, &doc, a)?;
    let format = a["format"].as_str().ok_or("design_export needs `format`: png, svg, react or swiftui")?.to_string();
    let out = a["out"].as_str();
    c.gate(format!("Export [{node}] as {format} into {}", out.unwrap_or("design/exports")))?;
    let root = project_root(&c.cwd)?;
    let png = if format == "png" {
        let scale = a["scale"].as_f64().unwrap_or(2.0).clamp(0.1, 4.0);
        Some(c.designs().render(c.app(), &c.cwd, &rel, &node, scale, 4096.0)?)
    } else {
        None
    };
    let files = export(&root, &rel, &doc, &node, &format, out, png.as_deref())?;
    let what = match format.as_str() {
        "react" => " A starting point: flexbox from auto-layout, absolute positions elsewhere; adapt it to the project's components and styles.",
        "swiftui" => " A starting point: stacks from auto-layout, offsets elsewhere; adapt it to the project's views and assets.",
        _ => "",
    };
    Ok(text(format!("Wrote {} (in the project).{what}", files.join(", "))))
}

fn import_tool(c: &Ctx, a: &Value) -> Result<Vec<Value>, String> {
    let url = a["url"].as_str().or(a["path"].as_str());
    let rel = c.file(a, true)?;
    c.gate(format!("Import {} into {rel}", url.unwrap_or("the Browser panel's page")))?;
    let cap = crate::device::web::Browser::new(c.d, c.chat).capture(url)?;
    let truncated = cap["truncated"].as_bool() == Some(true);
    let cap: import::Capture = serde_json::from_value(cap).map_err(|e| format!("the page's capture didn't read: {e}"))?;
    if cap.boxes.is_empty() {
        return Err("the page showed nothing to import (no visible boxes or text)".into());
    }
    // Beside what is on the page already.
    let x = match c.designs().read(c.app(), &c.cwd, &rel) {
        Ok((doc, _)) => doc.pages[0].children.iter().filter_map(|i| doc.nodes.get(i)).map(|n| n.x + n.w).fold(0.0, f64::max) + if doc.nodes.is_empty() { 0.0 } else { 200.0 },
        Err(_) => 0.0,
    };
    let id = format!("import-{}", std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() % 100_000).unwrap_or(0));
    let op = import::to_op(&cap, &id, x.round(), 0.0);
    let title = if cap.title.trim().is_empty() { cap.url.clone() } else { cap.title.clone() };
    c.designs().ask_open(c.app(), c.chat, &rel);
    let s = c.designs().apply(c.app(), &c.cwd, &rel, &[op], &format!("Import {}", title.chars().take(40).collect::<String>()), &author(c.d, c.chat), None, true)?;
    let n = s.applied.doc.nodes.get(&id).map(|n| n.children.len()).unwrap_or(0);
    Ok(text(format!(
        "Imported {} into [{id}] in {} ({n} layers: boxes, texts and image placeholders at their page positions{}). Pictures are grey placeholders named after their source; web fonts became the system font. Tidy it with design_apply (auto-layout, styles, components).",
        cap.url,
        s.rel,
        if truncated { "; the page had more, the first 1,500 were taken" } else { "" }
    )))
}

/// The tools' definitions for `tools/list`.
pub fn tools() -> Vec<Value> {
    let file = json!({ "type": "string", "description": "A design file of this project: a name (\"home\") or design/<name>.coool-design.json. Default: the one the Design panel shows, else the project's newest." });
    vec![
        json!({
            "name": "design_read",
            "description": "Read a design file as compact text with ids: `[id] type \"name\" x,y wxh` + fill, stroke, radius, layout (auto-layout), sizing, text and font, per node, indented by nesting (x,y relative to the parent), plus colour / text styles and components. Instances are summarised (only overrides listed).",
            "inputSchema": { "type": "object", "properties": {
                "file": file,
                "node": { "type": "string", "description": "Only this node's subtree." },
                "selection": { "type": "boolean", "description": "Only what the person has selected in the panel." },
                "page": { "type": "string", "description": "Only this page (id)." },
                "depth": { "type": "number", "description": "Levels below each node to show (default all; 2 for big files)." }
            } }
        }),
        json!({
            "name": "design_apply",
            "description": "Change a design file with a batch of ops, applied atomically (all or nothing) as ONE undo step the person sees live in the Design panel. Ops: \
{op:create, type:frame|group|rect|ellipse|line|text|image|component|instance, id?, parent? (node or page id; default the page in view), index?, name, x, y, w, h, preset? (iphone, iphone-se, ipad, android, desktop, laptop, watch), fill (#RRGGBB, #RRGGBBAA or @colourStyle), stroke {color,width}, radius (n or [tl,tr,br,bl]), opacity, shadow {x,y,blur,color}, clip, layout {dir:row|column, gap, padding (n | [v,h] | [t,r,b,l]), align:start|center|end|stretch, justify:start|center|end|between}, sizing {w,h: fixed|hug|fill}, absolute, constraints {h:left|right|center|stretch|scale, v:top|bottom|center|stretch|scale}, text, font {family,size,weight,italic,lineHeight,letterSpacing,align}, textStyle, textSize auto-width|auto-height|fixed, src (project image path), fit, children:[nested create specs without op]} · \
{op:update, id|ids, ...fields; nested objects merge; null removes} · {op:delete, id|ids} · {op:move, id|ids, dx,dy | x,y} · {op:reparent, id|ids, parent, index?} · {op:group, ids, name?} · {op:ungroup, id} · \
{op:component, id (a frame or group becomes a component)} · {op:instance, component, parent?, x, y, id?, overrides?: {\"<component node id or name>\": {fields}}} · {op:detach, id} · {op:reset, id (drop overrides)} · \
{op:style, kind:color|text, id, name, value|font, delete?} · {op:page, id, name, delete?}. Ids you give (letters, digits, -, _) can be used by later ops in the same batch. Auto-layout positions children itself. Returns what changed and the result as compact text.",
            "inputSchema": { "type": "object", "required": ["ops"], "properties": {
                "file": file,
                "ops": { "type": "array", "items": { "type": "object" } },
                "label": { "type": "string", "description": "A short name for the step, shown to the person (\"Add sign-in screen\")." }
            } }
        }),
        json!({
            "name": "design_render",
            "description": "See a frame or node as a PNG, drawn by the Design panel's own renderer (what the person sees). Default: the person's selection, else the first frame.",
            "inputSchema": { "type": "object", "properties": {
                "file": file, "node": { "type": "string" },
                "scale": { "type": "number", "description": "1 (default) to 4." },
                "max_size": { "type": "number", "description": "Longest side in px (default 1600)." }
            } }
        }),
        json!({
            "name": "design_context",
            "description": "What the person points at in the Design panel: their selection (compact lines with ids), numbered pins with notes (their \"here\"), the page and the visible area. Call it when they say \"this\", \"here\", \"that card\".",
            "inputSchema": { "type": "object", "properties": { "file": file } }
        }),
        json!({
            "name": "design_export",
            "description": "Export a frame or node to files in the project: png (rendered, 2x by default), svg, react (Name.tsx + Name.css, flexbox from auto-layout) or swiftui (Name.swift, stacks from auto-layout). Code is a good-faith starting point to adapt to the project. Default folder design/exports.",
            "inputSchema": { "type": "object", "required": ["format"], "properties": {
                "file": file, "node": { "type": "string" },
                "format": { "type": "string", "enum": ["png", "svg", "react", "swiftui"] },
                "out": { "type": "string", "description": "A folder inside the project (default design/exports)." },
                "scale": { "type": "number", "description": "PNG scale (default 2)." }
            } }
        }),
        json!({
            "name": "design_import_html",
            "description": "Turn a web page into an editable frame: opens `url` (http/https, or a page file of this project by its path) in this chat's Browser panel (its usual rules and permission apply), reads the visible boxes, text and images at the panel's width, and adds a frame of rects, texts and image placeholders. Best effort: positions are absolute; tidy with design_apply. Without url: the page the Browser panel shows.",
            "inputSchema": { "type": "object", "properties": {
                "file": file,
                "url": { "type": "string" },
                "path": { "type": "string", "description": "A page file of this project (instead of url)." }
            } }
        }),
    ]
}

