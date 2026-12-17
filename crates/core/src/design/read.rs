//! The document as compact text for agents (`design_read`): one line per node with its id, indented by nesting.
//!
//! ```text
//! [card] frame "Card" 24,120 354x96 fills=#FFFFFF radius=16 layout=row gap=12 pad=16 align=center
//!   [title] text "Title" 16,16 200x24 "Hello" font=system-ui/20/600 fills=@ink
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
        Kind::Boolean => p.push(format!("boolean {}", n.bool_op.as_deref().unwrap_or("union"))),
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
        if !n.runs.is_empty() { p.push(format!("runs={}", n.runs.len())); }
        if f.decoration != "none" { p.push(format!("deco={}", f.decoration)); }
        if f.case != "none" { p.push(format!("case={}", f.case)); }
        if let Some(list) = n.list.as_deref().filter(|l| *l != "none") { p.push(format!("list={list}")); }
        if f.align != "left" {
            p.push(format!("align={}", f.align));
        }
        if n.text_size() != "auto-width" {
            p.push(format!("size={}", n.text_size()));
        }
    }
    paints(p, "fills", &n.fills, |paint| paint.visible, paint);
    paints(p, "strokes", &n.strokes, |s| s.paint.visible, |s| {
        let dash = if s.dash.is_empty() { String::new() } else {
            format!(",dash {}", s.dash.iter().copied().map(num).collect::<Vec<_>>().join(" "))
        };
        format!("{}/{}/{}{dash}", num(s.width), s.align, paint(&s.paint))
    });
    if n.rotation != 0.0 { p.push(format!("rot={}", num(n.rotation))); }
    if let Some(blend) = &n.blend { p.push(format!("blend={blend}")); }
    if let Some(smooth) = n.smoothing { p.push(format!("smooth={}", num(smooth))); }
    if n.kind == Kind::Vector {
        if n.paths.len() > 1 { p.push(format!("{} paths", n.paths.len())); }
        for path in &n.paths {
            p.push(format!("{}pts{}", path.points.len(), if path.closed { " closed" } else { "" }));
        }
    }
    for (name, values) in [("variant", &n.variant), ("bind", &n.bind), ("modes", &n.modes)] {
        if !values.is_empty() {
            let pairs = values.iter().map(|(k, v)| format!("{k}={v}")).collect::<Vec<_>>();
            p.push(format!("{name} {}", pairs.join(if name == "variant" { "," } else { " " })));
        }
    }
    if !n.props.is_empty() {
        p.push("props".into());
        for (key, value) in &n.props {
            if let Some(kind) = value.get("type").and_then(|v| v.as_str()) {
                let default = &value["default"];
                let display = if kind == "instance" { default.as_str().unwrap_or("-").into() } else { default.to_string() };
                p.push(format!("{key}:{kind}={display}"));
            } else {
                p.push(format!("{key}={value}"));
            }
        }
    }
    for l in &n.links {
        let to = if l.to == "back" { l.to.clone() } else { format!("[{}]", l.to) };
        p.push(format!("link {}→{to} {} {}ms", l.trigger, l.transition, num(l.duration)));
    }
    for (axis, min, max) in [("min", n.min_w, n.max_w), ("minH", n.min_h, n.max_h)] {
        if min.is_some() || max.is_some() {
            p.push(format!("{axis} {}..{}", min.map(num).unwrap_or_default(), max.map(num).unwrap_or_default()));
        }
    }
    if let Some(style) = &n.grid_style { p.push(format!("gridStyle={style}")); }
    if n.grid_style.is_none() || !n.grids.is_empty() {
        let grids = grids(doc.grids_of(n));
        if !grids.is_empty() { p.push(format!("grids={grids}")); }
    }
    if let Some(r) = &n.radius {
        let c = r.corners();
        p.push(if c.iter().all(|x| *x == c[0]) { format!("radius={}", num(c[0])) } else { format!("radius={},{},{},{}", num(c[0]), num(c[1]), num(c[2]), num(c[3])) });
    }
    if n.opacity < 1.0 {
        p.push(format!("opacity={}", num(n.opacity)));
    }
    if let Some(style) = &n.effect_style { p.push(format!("fxStyle={style}")); }
    let fx = effects(doc.effects_of(n));
    if !fx.is_empty() { p.push(format!("fx={fx}")); }
    if let Some(l) = &n.layout {
        p.push(format!("layout={}", if l.dir == super::model::Dir::Row { "row" } else { "column" }));
        if l.wrap {
            p.push(format!("wrap gap={}/{}", num(l.gap), num(l.cross_gap.unwrap_or(l.gap))));
        } else if l.gap != 0.0 {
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

fn paints<T>(out: &mut Vec<String>, key: &str, items: &[T], visible: impl Fn(&T) -> bool, show: impl Fn(&T) -> String) {
    let shown = items.iter().filter(|x| visible(x)).map(show).collect::<Vec<_>>();
    if !shown.is_empty() { out.push(format!("{key}={}", shown.join(","))); }
    let hidden = items.len() - shown.len();
    if hidden > 0 { out.push(format!("+{hidden} hidden")); }
}

fn paint(p: &super::model::Paint) -> String {
    match p.kind.as_str() {
        "solid" => p.color.clone().unwrap_or_default(),
        "image" => format!("image({} {})", p.src.as_deref().unwrap_or(""), p.fit.as_deref().unwrap_or("fill")),
        kind => format!("{kind}({})", p.stops.iter().map(|s| s.color.as_str()).collect::<Vec<_>>().join("→")),
    }
}

fn effects(fx: &[super::model::Effect]) -> String {
    fx.iter().filter(|e| e.visible).map(|e| match e.kind.as_str() {
        "drop-shadow" | "inner-shadow" => {
            let kind = if e.kind == "drop-shadow" { "drop" } else { "inner" };
            let spread = if e.spread == 0.0 { String::new() } else { format!(",{}", num(e.spread)) };
            format!("{kind}({},{},{}{spread},{})", num(e.x), num(e.y), num(e.blur), e.color())
        }
        kind => format!("{}({})", if kind == "layer-blur" { "blur" } else { "bgblur" }, num(e.blur)),
    }).collect::<Vec<_>>().join(",")
}

fn grids(gs: &[super::model::Grid]) -> String {
    gs.iter().filter(|g| g.visible).map(|g| {
        match g.kind.as_str() {
            "grid" => format!("grid/{}", num(g.size.unwrap_or(8.0))),
            kind => format!("{}{}/{}/{}", g.count.unwrap_or(1), if kind == "columns" { "col" } else { "row" }, num(g.gutter), num(g.margin)),
        }
    }).collect::<Vec<_>>().join(",")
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
    for style in &doc.styles.effects {
        out.push_str(&format!("effect style {} {:?} {}\n", style.id, style.name, effects(&style.effects)));
    }
    for style in &doc.styles.grids {
        out.push_str(&format!("grid style {} {:?} {}\n", style.id, style.name, grids(&style.grids)));
    }
    for col in doc.variables.iter().take(12) {
        let modes = col.modes.iter().take(8).map(|m| m.id.as_str()).collect::<Vec<_>>().join(",");
        out.push_str(&format!("variables {} {:?} modes={modes}\n", col.id, col.name));
        for var in col.vars.iter().take(20) {
            let values = var.values.iter().take(8).map(|(m, v)| {
                let value = v.as_str().map(|s| quote(s, 48)).unwrap_or_else(|| v.to_string());
                format!("{m}={value}")
            }).collect::<Vec<_>>();
            out.push_str(&format!("  ${} {} {}\n", var.id, var.kind, values.join(" ")));
        }
        if col.vars.len() > 20 { out.push_str("  … more variables\n"); }
    }
    if doc.variables.len() > 12 { out.push_str("… more collections\n"); }
    out.push_str(&format!("{} comments (design_comments reads them)\n", doc.comments.len()));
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
        let start = p.start.as_ref().map(|id| format!(" start=[{id}]")).unwrap_or_default();
        out.push_str(&format!("page [{}] {:?} · {} top-level{start}\n", p.id, p.name, p.children.len()));
        for c in &p.children {
            out.push_str(&tree(doc, c, depth));
        }
    }
    out
}
