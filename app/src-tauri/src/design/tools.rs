//! The `design_*` tools of `coool-device` (APP_SPEC "Design panel"): an agent reads, edits, renders and exports the
//! chat's project's design files and reads what the person selected and pinned. Scoped to the chat's project folder;
//! changes pass the device gate as the Design panel (the first change in a chat asks once in an asking mode).

use super::{Author, Designs, export_conflicts, export_names, export_to, list, project_root, rel_of};
use crate::device::Devices;
use crate::device::gate::{Act, Dev};
use coool_core::design::{import, read};
use serde_json::{Value, json};
use std::sync::Arc;

/// Short: Claude Code cuts a server's instructions a little under 4,096 characters, and these come last in
/// coool-device's (a test keeps them whole).
pub const INSTRUCTIONS: &str = "Design tools (design_*) work on coool's Design mode: a canvas the person watches live \
and edits with you, kept as JSON in the project (design/<name>.coool-design.json). Start with design_context (what the \
person selected or pinned: \"this\", \"here\") or design_read (the tree with ids); design_comments reads their \
comments. Change it with design_apply, not by editing the JSON (that cuts their undo history), in small visible steps: \
one section or component per call, `label` first, then `file`, then `ops`. Once the file exists, say what part you \
start with design_point. For 3 or more independent screens or sections, first make the styles, components and one \
empty named frame per part, then give each part to a `claude` or `codex` helper (coool-ladder `spawn` without \
worktree, or your own sub-agents), naming the file and the frame id it owns and to leave the rest alone; each shows on \
the canvas with its own cursor. Prefer auto-layout over absolute positions, styles and variables over repeated values, \
components for repeated parts. Check with design_render (a PNG). design_export writes PNG, JPG, PDF, SVG, React+CSS or \
SwiftUI; design_import_html turns a page into frames; design_fonts lists fonts.";

/// `call`: the CLI's id of the tool call it does this with.
pub(super) fn author(d: &Devices, chat: usize, call: Option<&str>) -> Author {
    let p = d.mcp.provider(chat);
    let name = match p {
        Some("codex") => "Codex",
        Some("opencode") => "OpenCode",
        Some("antigravity") => "Antigravity",
        _ => "Claude",
    };
    Author { kind: "agent".into(), name: name.into(), chat: Some(chat), provider: p.map(String::from), call: call.map(String::from) }
}

struct Ctx<'a> {
    d: &'a Arc<Devices>,
    chat: usize,
    cwd: String,
    /// The CLI's id of this call.
    call: Option<&'a str>,
    /// A Ladder helper's lead chats in the same project folder, the nearest first ([`crate::device::mcp::Mcp::leads`]).
    leads: Vec<usize>,
}

impl Ctx<'_> {
    fn designs(&self) -> &Designs {
        &self.d.design
    }
    fn app(&self) -> Option<&tauri::AppHandle> {
        self.d.app_handle()
    }

    fn author(&self) -> Author {
        author(self.d, self.chat, self.call)
    }

    /// What the chat's panel shows of this project, else (a helper has none of its own) its nearest lead's.
    fn shown(&self) -> Option<super::View> {
        std::iter::once(&self.chat).chain(&self.leads).find_map(|c| self.designs().view(*c).filter(|v| same_dir(&v.cwd, &self.cwd)))
    }

    /// Asks the window to show `rel` where the person is: a helper's topmost lead, unless the helper's own panel is open.
    fn ask_open(&self, rel: &str) {
        let chat = if self.designs().view(self.chat).is_some() { self.chat } else { *self.leads.last().unwrap_or(&self.chat) };
        self.designs().ask_open(self.app(), chat, rel);
    }

    /// The file a call is about: `file`, else the one the person's panel shows ([`Ctx::shown`]), else the project's only
    /// (newest) one, else `design/main.coool-design.json` when `create`.
    fn file(&self, a: &Value, create: bool) -> Result<String, String> {
        self.file_in(a, create, self.shown().as_ref())
    }

    /// [`Ctx::file`] with what the person's panel shows given.
    fn file_in(&self, a: &Value, create: bool, shown: Option<&super::View>) -> Result<String, String> {
        if let Some(f) = a["file"].as_str().filter(|f| !f.trim().is_empty()) {
            return rel_of(f);
        }
        if let Some(v) = shown {
            return Ok(v.rel.clone());
        }
        let root = project_root(&self.cwd)?;
        let files = list(&root);
        match files.first() {
            Some(f) => Ok(f.0.clone()),
            None if create => Ok("design/main.coool-design.json".into()),
            None => Err("This project has no design file yet. Make one with design_apply (it creates design/main.coool-design.json), or pass `file`.".into()),
        }
    }

    /// Where a change goes: its file, and the page in view there (new top-level layers land on it). Taken together and
    /// before the person is asked: by the time they answer, the panel may show something else.
    fn place(&self, a: &Value) -> Result<(String, Option<String>), String> {
        let shown = self.shown();
        let rel = self.file_in(a, true, shown.as_ref())?;
        let page = shown.filter(|v| v.rel == rel).map(|v| v.page).filter(|p| !p.is_empty());
        Ok((rel, page))
    }

    /// The person's view of `rel` in this chat, if their panel shows it.
    fn view_of(&self, rel: &str) -> Option<super::View> {
        self.designs().view(self.chat).filter(|v| v.rel == rel && same_dir(&v.cwd, &self.cwd))
    }

    /// A change of the design file itself: what a helper's lead allowed in its chat covers it too.
    fn gate_edit(&self, what: String) -> Result<(), String> {
        self.d.gate_check(self.chat, Act::new(Dev::Design, what).led_by(self.leads.clone()))
    }
}

fn same_dir(a: &str, b: &str) -> bool {
    a == b || std::fs::canonicalize(a).ok().zip(std::fs::canonicalize(b).ok()).is_some_and(|(x, y)| x == y)
}

/// One `design_*` call for `chat`. `tool_use`: the CLI's id of it, when it says.
pub fn call(d: &Arc<Devices>, chat: usize, tool_use: Option<&str>, name: &str, a: &Value) -> Result<Vec<Value>, String> {
    // A computer-use helper's token stands for its lead's devices: the lead's designs and grant are not the helper's.
    if crate::device::gate::acting().is_some_and(|c| c != chat) {
        return Err("The design tools work only in the chat whose project it is; a computer-use helper can't read or change the lead's designs. Tell the lead what to change.".into());
    }
    let cwd = d.mcp.cwd(chat).ok_or("The design tools work on this chat's project folder, and coool doesn't know it for this chat.")?;
    let c = Ctx { d, chat, cwd, call: tool_use, leads: d.mcp.leads(chat) };
    match name {
        "design_read" => read_tool(&c, a),
        "design_apply" => apply_tool(&c, a),
        "design_render" => render_tool(&c, a),
        "design_context" => context_tool(&c, a),
        "design_export" => export_tool(&c, a),
        "design_import_html" => import_tool(&c, a),
        "design_comments" => comments_tool(&c, a),
        "design_point" => point_tool(&c, a),
        "design_fonts" => Ok(text(super::fonts::text(&super::fonts::fonts(c.app())?, a["query"].as_str(), 200))),
        _ => Err(format!("unknown tool {name}")),
    }
}

/// The comment threads of a file (the person's and agents'), oldest first.
fn comments_tool(c: &Ctx, a: &Value) -> Result<Vec<Value>, String> {
    let rel = c.file(a, false)?;
    let (doc, version) = c.designs().read(c.app(), &c.cwd, &rel)?;
    let with_resolved = a["resolved"].as_bool() == Some(true);
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
    Ok(text(comments_text(&doc, &rel, version, with_resolved, now)))
}

pub fn comments_text(doc: &coool_core::design::Doc, rel: &str, version: u64, with_resolved: bool, now: u64) -> String {
    let shown: Vec<_> = doc.comments.iter().filter(|c| with_resolved || !c.resolved).collect();
    let hidden = doc.comments.len() - shown.len();
    let mut t = format!("{rel} v{version}: {} comment thread{}{}
", shown.len(), if shown.len() == 1 { "" } else { "s" }, if hidden > 0 { format!(" ({hidden} resolved hidden; resolved: true shows them)") } else { String::new() });
    let ago = |at: u64| {
        let s = now.saturating_sub(at);
        match s {
            0..60 => "just now".to_string(),
            60..3600 => format!("{} min ago", s / 60),
            3600..86400 => format!("{} h ago", s / 3600),
            _ => format!("{} d ago", s / 86400),
        }
    };
    for cm in shown {
        let on = match cm.node.as_ref().and_then(|n| doc.nodes.get(n).map(|k| (n, k))) {
            Some((n, k)) => format!("on [{n}] {:?} at {},{} inside it", k.name, cm.x.round(), cm.y.round()),
            None => format!("on page {} at {},{}", cm.page, cm.x.round(), cm.y.round()),
        };
        t.push_str(&format!("#{} {on}{}
", cm.id, if cm.resolved { " · resolved" } else { "" }));
        for m in &cm.thread {
            t.push_str(&format!("  {} ({}): {}
", m.by, ago(m.at), m.text.replace('\n', " ")));
        }
    }
    t.push_str("Reply with design_apply {op:comment, reply:<id>, text} (resolve: true to close it); a new thread: {op:comment, node, x, y, text}.\n");
    t
}

/// Moves the agent's cursor (and selection) in the person's canvas without changing the file.
fn point_tool(c: &Ctx, a: &Value) -> Result<Vec<Value>, String> {
    let rel = c.file(a, false)?;
    let (doc, _) = c.designs().read(c.app(), &c.cwd, &rel)?;
    let mut ids: Vec<String> = Vec::new();
    for v in a["nodes"].as_array().into_iter().flatten().chain(a.get("node")) {
        if let Some(n) = v.as_str() {
            let n = n.trim_matches(['[', ']']).to_string();
            if !doc.nodes.contains_key(&n) {
                return Err(format!("no node [{n}] in {rel}"));
            }
            ids.push(n);
        }
    }
    let (x, y) = match (a["x"].as_f64(), a["y"].as_f64(), ids.first()) {
        (Some(x), Some(y), _) => (x, y),
        (_, _, Some(n)) => {
            let (ax, ay) = doc.abs(n);
            let k = &doc.nodes[n];
            (ax + k.w / 2.0, ay + k.h / 2.0)
        }
        _ => return Err("design_point needs node (or nodes), or x and y on the page".into()),
    };
    if !x.is_finite() || !y.is_finite() || x.abs() > 1e7 || y.abs() > 1e7 {
        return Err("x, y are out of range".into());
    }
    let say: Option<String> = a["say"].as_str().map(|s| s.chars().take(140).collect());
    c.ask_open(&rel);
    super::Designs::emit(c.app(), "design-presence", json!({ "chat": c.chat, "cwd": c.cwd, "rel": rel, "author": c.author(), "x": x, "y": y, "ids": ids, "say": say }));
    let what = if ids.is_empty() { format!("{},{}", x.round(), y.round()) } else { ids.iter().map(|i| format!("[{i}]")).collect::<Vec<_>>().join(" ") };
    Ok(text(format!("Your cursor points at {what} in the person's canvas{}.", say.map(|s| format!(", saying {s:?}")).unwrap_or_default())))
}

fn text(t: String) -> Vec<Value> {
    vec![json!({ "type": "text", "text": t })]
}

fn read_tool(c: &Ctx, a: &Value) -> Result<Vec<Value>, String> {
    let rel = c.file(a, false)?;
    let (doc, version) = c.designs().read(c.app(), &c.cwd, &rel)?;
    c.ask_open(&rel);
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
    let (rel, page) = c.place(a)?;
    let label = a["label"].as_str().map(|s| s.chars().take(80).collect::<String>()).unwrap_or_else(|| default_label(&ops));
    c.gate_edit(format!("{label} in {rel}"))?;
    c.ask_open(&rel);
    let s = c.designs().apply(c.app(), &c.cwd, &rel, &ops, &label, &c.author(), page.as_deref(), true)?;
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
    c.ask_open(&rel);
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
            c.ask_open(r);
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
    let format = a["format"].as_str().ok_or("design_export needs `format`: png, jpg, pdf, svg, react or swiftui")?.to_string();
    let out = a["out"].as_str();
    let overwrite = a["overwrite"].as_bool() == Some(true);
    let root = project_root(&c.cwd)?;
    // The exact files, and which of them would replace the person's own, before anything is asked or drawn.
    let names = export_names(&doc, &node, &format, out)?;
    let taken = export_conflicts(&root, &names);
    if !taken.is_empty() && !overwrite {
        return Err(format!("{} already exists and wasn't made by a design export. Export into design/exports (the default) or another folder, or pass overwrite: true to replace it (the person is asked first).", taken.join(" and ")));
    }
    let replacing = if taken.is_empty() { String::new() } else { format!(", replacing {}", taken.join(" and ")) };
    // (Files in the project: only what this chat itself was allowed.)
    c.d.gate_check(c.chat, Act::new(Dev::Design, format!("Export [{node}] as {format}: writes {}{replacing}", names.join(", "))))?;
    let png = if matches!(format.as_str(), "png" | "jpg" | "pdf") {
        let scale = a["scale"].as_f64().unwrap_or(2.0).clamp(0.1, 4.0);
        // JPG and PDF take a JPEG picture (a PDF page holds it at the layer's size).
        let pic = if format == "png" { "png" } else { "jpeg" };
        Some(c.designs().render_as(c.app(), &c.cwd, &rel, &node, scale, 4096.0, pic)?)
    } else {
        None
    };
    let files = export_to(&root, &rel, &doc, &node, &format, out, png.as_deref(), overwrite)?;
    let what = match format.as_str() {
        "react" => " A starting point: flexbox from auto-layout, absolute positions elsewhere; adapt it to the project's components and styles.",
        "swiftui" => " A starting point: stacks from auto-layout, offsets elsewhere; adapt it to the project's views and assets.",
        _ => "",
    };
    Ok(text(format!("Wrote {} (in the project).{what}", files.join(", "))))
}

fn import_tool(c: &Ctx, a: &Value) -> Result<Vec<Value>, String> {
    let url = a["url"].as_str().or(a["path"].as_str());
    let (rel, page) = c.place(a)?;
    c.gate_edit(format!("Import {} into {rel}", url.unwrap_or("the Browser panel's page")))?;
    let cap = crate::device::web::Browser::new(c.d, c.chat).capture(url)?;
    let truncated = cap["truncated"].as_bool() == Some(true);
    let cap: import::Capture = serde_json::from_value(cap).map_err(|e| format!("the page's capture didn't read: {e}"))?;
    if cap.boxes.is_empty() {
        return Err("the page showed nothing to import (no visible boxes or text)".into());
    }
    // Beside what is on the page already.
    let x = match c.designs().read(c.app(), &c.cwd, &rel) {
        Ok((doc, _)) => doc.children_of(page.as_deref().filter(|p| doc.is_page(p)).unwrap_or(&doc.pages[0].id)).iter().filter_map(|i| doc.nodes.get(i)).map(|n| n.x + n.w).fold(0.0, f64::max) + if doc.nodes.is_empty() { 0.0 } else { 200.0 },
        Err(_) => 0.0,
    };
    let id = format!("import-{}", std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() % 100_000).unwrap_or(0));
    let op = import::to_op(&cap, &id, x.round(), 0.0);
    let title = if cap.title.trim().is_empty() { cap.url.clone() } else { cap.title.clone() };
    c.ask_open(&rel);
    let s = c.designs().apply(c.app(), &c.cwd, &rel, &[op], &format!("Import {}", title.chars().take(40).collect::<String>()), &c.author(), page.as_deref(), true)?;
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
            "description": "Read a design file as compact text with ids: `[id] type \"name\" x,y wxh` + fills, strokes, effects, radius, layout (auto-layout), sizing, text and font, links, props and modes per node, indented by nesting (x,y relative to the parent), plus styles, variables and components. Instances are summarised (only overrides listed).",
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
            "description": "Change a design file with a batch of ops, all or nothing, as ONE undo step. The person watches live, even as you write the call: work in small steps (one section or component per call), `label` first, then `file`, then `ops`; once the file exists, say what you start with design_point. For 3+ independent screens or sections, first styles, components and an empty named frame per part, then a `claude` or `codex` helper per part (coool-ladder `spawn` without worktree, or your own sub-agents) that owns that frame id and leaves the rest alone. Ops: \
{op:create, type:frame|group|rect|ellipse|line|text|image|vector|slice|component|instance, id?, parent? (node or page id; default the page in view), index?, name, x, y, w, h, preset? (iphone, iphone-se, ipad, android, desktop, laptop, watch), children:[nested create specs without op], and any node field} · \
{op:update, id|ids, ...fields; layout/font/sizing/constraints/props/modes/bind/variant merge; lists replace; null removes} · {op:delete, id|ids} · {op:move, id|ids, dx,dy | x,y} · {op:reparent, id|ids, parent, index?} · {op:group, ids, name?} · {op:ungroup, id} · \
{op:boolean, ids, boolOp:union|subtract|intersect|exclude} · {op:flatten, id|ids (shape, group or boolean → one vector)} · {op:scale, id|ids, factor, origin?:[x,y]} · \
{op:component, id|ids} · {op:variants, ids (components → a variant set; names like \"Size=sm, State=hover\" become variant values)} · {op:instance, component, parent?, x, y, id?, props?, overrides?: {\"<component node id or name>\": {fields}}} · {op:swap, id, component} · {op:detach, id} · {op:reset, id} · \
{op:style, kind:color|text|effect|grid, id, name, value|font|effects|grids, delete?} · {op:variable, collection, name?, modes?:[\"Light\",\"Dark\"], var?:{id, name, type:color|number|string|boolean, values:{<mode>: value}}, delete?} · \
{op:comment, node?, x, y, text | reply:<thread id>, text | id, resolve:true | id, delete:true} · {op:page, id, name?, start?:<frame id>, guides?:[{axis:x|y, at}], delete?}. \
Node fields: fills [paint] (a paint is \"#RRGGBB\" | \"#RRGGBBAA\" | \"@colourStyle\" | \"$variable\" | {type:solid|linear|radial|angular|image, color, stops:[{at,color}], from:[x,y], to:[x,y] (fractions of the box), src (project image), fit:fill|fit|crop|tile, opacity, blend}); fill: a shorthand for one; \
strokes [{color or paint fields, width, align:inside|center|outside, dash:[on,off], cap, join}] (stroke: shorthand); effects [{type:drop-shadow|inner-shadow|layer-blur|background-blur, x, y, blur, spread, color}] or effectStyle; blend (multiply, screen, overlay, …); opacity; radius (n | [tl,tr,br,bl]); smoothing 0..1 (0.6 = iOS corners); rotation (degrees, clockwise, about the box centre; x/y/w/h stay the unturned box); clip; \
layout {dir:row|column, gap, padding (n | [v,h] | [t,r,b,l]), align:start|center|end|stretch, justify:start|center|end|between, wrap, crossGap}; sizing {w,h: fixed|hug|fill}; minW, maxW, minH, maxH; absolute; constraints {h:left|right|center|stretch|scale, v:top|bottom|center|stretch|scale}; grids [{type:columns|rows|grid, count, gutter, margin, size}] or gridStyle; \
text, font {family (design_fonts lists them), size, weight, italic, lineHeight, letterSpacing, paragraphSpacing, align, decoration:underline|strikethrough, case:upper|lower|title}, textStyle, textSize auto-width|auto-height|fixed, list bullet|number, runs [{start, end (characters), font, fills}]; \
vector paths [{points:[{x,y,in:[dx,dy],out:[dx,dy]}], closed}] in its own coordinates, winding; src, fit (image); \
variant {Prop: value} (components in a set); props (on a component or set: {name: {type:boolean|text|instance|variant, default}}; on an instance: {name: value}); bind {text|visible|component: prop} (inside a component); modes {collection: mode} (a frame's light/dark); \
links [{trigger:click|hover|drag, to:<top-level frame id>|back, transition:instant|dissolve|slide-left|slide-right|slide-up|slide-down|push-left|push-right, duration ms}]; exports [{format:png|jpg|svg|pdf, scale, suffix}]. \
Ids you give (letters, digits, -, _) work in later ops. Auto-layout positions children itself.",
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
            "description": "Export a frame or node to files in the project: png (rendered, 2x by default), jpg (on white), pdf (one page the layer's size, holding its picture), svg, react (Name.tsx + Name.css, flexbox from auto-layout) or swiftui (Name.swift, stacks from auto-layout). Code is a good-faith starting point to adapt to the project. Default folder design/exports.",
            "inputSchema": { "type": "object", "required": ["format"], "properties": {
                "file": file, "node": { "type": "string" },
                "format": { "type": "string", "enum": ["png", "jpg", "pdf", "svg", "react", "swiftui"] },
                "out": { "type": "string", "description": "A folder inside the project (default design/exports)." },
                "scale": { "type": "number", "description": "PNG, JPG or PDF picture scale (default 2)." },
                "overwrite": { "type": "boolean", "description": "Replace files that exist and weren't made by a design export (refused without it; the person sees the exact files)." }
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
        json!({
            "name": "design_comments",
            "description": "The comment threads on a design file (the person's and agents'): id, where (a node or a page point) and the messages. Reply or resolve with design_apply's comment op.",
            "inputSchema": { "type": "object", "properties": {
                "file": file,
                "resolved": { "type": "boolean", "description": "Include resolved threads." }
            } }
        }),
        json!({
            "name": "design_point",
            "description": "Point at something in the person's canvas without changing the file: your cursor moves there and the nodes get your outline; `say` shows a short bubble by the cursor (\"this spacing is off\"). Use it to show what you mean before or after a change.",
            "inputSchema": { "type": "object", "properties": {
                "file": file,
                "node": { "type": "string" },
                "nodes": { "type": "array", "items": { "type": "string" } },
                "x": { "type": "number", "description": "Page coordinates (with y), instead of a node." },
                "y": { "type": "number" },
                "say": { "type": "string", "description": "Up to 140 characters." }
            } }
        }),
        json!({
            "name": "design_fonts",
            "description": "The font families installed on the person's Mac with their styles and weights, for font.family. Pass a query to narrow it.",
            "inputSchema": { "type": "object", "properties": { "query": { "type": "string" } } }
        }),
    ]
}

