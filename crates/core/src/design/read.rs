//! The document as compact text for agents (`design_read`): one line per node with its id, indented by nesting.
//!
//! ```text
//! [card] frame "Card" 24,120 354x96 fill=#FFFFFF radius=16 layout=row gap=12 pad=16 align=center
//!   [title] text "Title" 16,16 200x24 "Hello" font=system-ui/20/600 fill=@ink
//! ```

use super::model::{Doc, Kind, Node};
use super::ops::components;

fn num(v: f64) -> String {
    let r = (v * 100.0).round() / 100.0;
    if r.fract() == 0.0 { format!("{}", r as i64) } else { format!("{r}") }
}

fn quote(s: &str, max: usize) -> String {
    let one: String = s.replace('\n', "⏎");
    let cut: String = one.chars().take(max).collect();
    let more = if one.chars().count() > max { "…" } else { "" };
    format!("{:?}", format!("{cut}{more}"))
}

/// One node's line (without indentation).
pub fn line(doc: &Doc, id: &str) -> String {
    let Some(n) = doc.nodes.get(id) else { return format!("[{id}] (gone)") };
    let mut p = vec![format!("[{id}]")];
    match n.kind {
        Kind::Instance => p.push(format!("instance of [{}]", n.component.as_deref().unwrap_or("?"))),
        k => p.push(k.name().to_string()),
    }
    p.push(quote(&n.name, 40));
    p.push(format!("{},{} {}x{}", num(n.x), num(n.y), num(n.w), num(n.h)));
    attrs(doc, n, &mut p);
    p.join(" ")
}

fn attrs(doc: &Doc, n: &Node, p: &mut Vec<String>) {
    if let Some(pr) = &n.preset {
        p.push(format!("preset={pr}"));
    }
    if n.kind == Kind::Text {
        p.push(quote(n.text.as_deref().unwrap_or(""), 80));
        let f = doc.font(n);
        if let Some(st) = &n.text_style {
            p.push(format!("style={st}"));
        }
        let mut fs = format!("font={}/{}/{}", f.family, num(f.size), num(f.weight));
        if f.italic {
            fs.push_str("/italic");
        }
        p.push(fs);
        if f.align != "left" {
            p.push(format!("align={}", f.align));
        }
        if n.text_size() != "auto-width" {
            p.push(format!("size={}", n.text_size()));
        }
    }
    if let Some(fl) = n.fill_color() {
        p.push(format!("fill={fl}"));
    }
    if let Some(s) = n.stroke() {
        p.push(format!("stroke={}/{}", s.paint.color.as_deref().unwrap_or("gradient"), num(s.width)));
    }
    if let Some(r) = &n.radius {
        let c = r.corners();
        p.push(if c.iter().all(|x| *x == c[0]) { format!("radius={}", num(c[0])) } else { format!("radius={},{},{},{}", num(c[0]), num(c[1]), num(c[2]), num(c[3])) });
    }
    if n.opacity < 1.0 {
        p.push(format!("opacity={}", num(n.opacity)));
    }
    if let Some(s) = n.effects.iter().find(|e| e.kind == "drop-shadow") {
        p.push(format!("shadow={},{},{} {}", num(s.x), num(s.y), num(s.blur), s.color()));
    }
    if let Some(l) = &n.layout {
        p.push(format!("layout={}", if l.dir == super::model::Dir::Row { "row" } else { "column" }));
        if l.gap != 0.0 {
            p.push(format!("gap={}", num(l.gap)));
        }
        let pd = l.padding;
        if pd.iter().any(|x| *x != 0.0) {
            p.push(if pd.iter().all(|x| *x == pd[0]) { format!("pad={}", num(pd[0])) } else { format!("pad={},{},{},{}", num(pd[0]), num(pd[1]), num(pd[2]), num(pd[3])) });
        }
        if l.align != "start" {
            p.push(format!("align={}", l.align));
        }
        if l.justify != "start" {
            p.push(format!("justify={}", l.justify));
        }
    }
    if n.sizing_w() != "fixed" || n.sizing_h() != "fixed" {
        p.push(format!("sizing={}/{}", n.sizing_w(), n.sizing_h()));
    }
    if n.absolute {
        p.push("absolute".into());
    }
    if let Some(c) = &n.constraints
        && (c.h != "left" || c.v != "top")
    {
        p.push(format!("constraints={}/{}", c.h, c.v));
    }
    if n.kind == Kind::Image {
        p.push(format!("src={}", n.src.as_deref().unwrap_or("(none)")));
    }
    if n.kind == Kind::Line && n.flip {
        p.push("flip".into());
    }
    if n.kind.framelike() && n.clip == Some(false) {
        p.push("noclip".into());
    }
    if !n.visible {
        p.push("hidden".into());
    }
    if n.locked {
        p.push("locked".into());
    }
    if !n.overrides.is_empty() {
        p.push(format!("overrides={}", n.overrides.join(",")));
    }
}

/// A subtree as indented lines. `depth`: how many levels below `id` (None: all).
pub fn tree(doc: &Doc, id: &str, depth: Option<usize>) -> String {
    let mut out = String::new();
    walk(doc, id, 0, depth, &mut out);
    out
}

fn walk(doc: &Doc, id: &str, level: usize, max: Option<usize>, out: &mut String) {
    out.push_str(&"  ".repeat(level));
    out.push_str(&line(doc, id));
    out.push('\n');
    let Some(n) = doc.nodes.get(id) else { return };
    if n.children.is_empty() {
        return;
    }
    if max.is_some_and(|m| level >= m) {
        out.push_str(&"  ".repeat(level + 1));
        out.push_str(&format!("… {} children (read [{id}] for them)\n", n.children.len()));
        return;
    }
    // An instance's copied children are summarised unless something in them is overridden.
    if n.kind == Kind::Instance && n.master.is_none() {
        let sub = doc.subtree(id);
        let changed: Vec<&String> = sub.iter().skip(1).filter(|k| !doc.nodes[*k].overrides.is_empty()).collect();
        out.push_str(&"  ".repeat(level + 1));
        out.push_str(&format!("(copy of [{}], {} nodes", n.component.as_deref().unwrap_or("?"), sub.len() - 1));
        if changed.is_empty() {
            out.push_str(", nothing overridden)\n");
        } else {
            out.push_str("; overridden below)\n");
            for k in changed {
                out.push_str(&"  ".repeat(level + 1));
                out.push_str(&line(doc, k));
                out.push('\n');
            }
        }
        return;
    }
    for c in &n.children {
        walk(doc, c, level + 1, max, out);
    }
}

/// The header: file, version, pages, counts, styles and components.
pub fn header(doc: &Doc, file: &str, version: u64) -> String {
    let mut out = format!("{file} · v{version} · {} page{} · {} nodes\n", doc.pages.len(), if doc.pages.len() == 1 { "" } else { "s" }, doc.nodes.len());
    if !doc.styles.colors.is_empty() {
        out.push_str(&format!("colour styles: {}\n", doc.styles.colors.iter().map(|c| format!("@{} {:?} {}", c.id, c.name, c.value)).collect::<Vec<_>>().join(" · ")));
    }
    if !doc.styles.text.is_empty() {
        out.push_str(&format!(
            "text styles: {}\n",
            doc.styles
                .text
                .iter()
                .map(|t| {
                    let f = t.font.resolved();
                    format!("{} {:?} {}/{}/{} lh={}", t.id, t.name, f.family, num(f.size), num(f.weight), num(f.line_height))
                })
                .collect::<Vec<_>>()
                .join(" · ")
        ));
    }
    let comps = components(doc);
    if !comps.is_empty() {
        out.push_str(&format!("components: {}\n", comps.iter().map(|(id, n, c)| format!("[{id}] {n:?} ({c} instance{})", if *c == 1 { "" } else { "s" })).collect::<Vec<_>>().join(" · ")));
    }
    out
}

/// The whole document (every page), or one page.
pub fn document(doc: &Doc, file: &str, version: u64, page: Option<&str>, depth: Option<usize>) -> String {
    let mut out = header(doc, file, version);
    for p in &doc.pages {
        if page.is_some_and(|x| x != p.id) {
            continue;
        }
        out.push_str(&format!("page [{}] {:?} · {} top-level\n", p.id, p.name, p.children.len()));
        for c in &p.children {
            out.push_str(&tree(doc, c, depth));
        }
    }
    out
}
