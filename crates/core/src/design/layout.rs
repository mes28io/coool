//! Laying a document out after every change: auto-layout (row / column, gap, padding, align, justify, hug and fill),
//! constraints when a parent without auto-layout is resized, groups fitted to their children, and an estimate of a
//! text's box (the panel measures with the real font and corrects it).

use super::model::{Dir, Doc, Kind, Node};

/// Rough text box in Rust: 0.55 em per character, the line height per line, wrapped at `width` when given.
pub fn estimate_text(doc: &Doc, n: &Node, width: Option<f64>) -> (f64, f64) {
    let f = doc.font(n);
    let cw = f.size * 0.55 + f.letter_spacing;
    let text = n.text.as_deref().unwrap_or("");
    let mut lines = 0usize;
    let mut widest: f64 = 0.0;
    for para in text.split('\n') {
        let chars = para.chars().count() as f64;
        match width {
            Some(w) if w > cw => {
                // Greedy word wrap on character counts.
                let per = (w / cw).floor().max(1.0) as usize;
                let mut line = 0usize;
                let mut count = 1usize;
                for word in para.split(' ') {
                    let l = word.chars().count();
                    if line == 0 {
                        line = l;
                    } else if line + 1 + l <= per {
                        line += 1 + l;
                    } else {
                        count += 1;
                        line = l;
                    }
                    while line > per {
                        count += 1;
                        line -= per;
                    }
                }
                lines += count;
                widest = w;
            }
            _ => {
                lines += 1;
                widest = widest.max(chars * cw);
            }
        }
    }
    (widest.ceil().max(1.0), (lines.max(1) as f64 * f.line_height).ceil())
}

/// Refits an auto-sized text node after its text or font changed.
pub fn fit_text(doc: &mut Doc, id: &str) {
    let Some(n) = doc.nodes.get(id) else { return };
    if n.kind != Kind::Text {
        return;
    }
    let (w, h) = match n.text_size() {
        "fixed" => return,
        "auto-height" => estimate_text(doc, n, Some(n.w)),
        _ => estimate_text(doc, n, None),
    };
    let n = doc.nodes.get_mut(id).unwrap();
    if n.text_size() == "auto-height" {
        n.h = h;
    } else {
        n.w = w;
        n.h = h;
    }
}

/// Moves and resizes `id`'s children by their constraints after `id` went from `old` (w, h) to its current size.
pub fn constrain(doc: &mut Doc, id: &str, old: (f64, f64)) {
    let Some(n) = doc.nodes.get(id) else { return };
    if n.layout.is_some() && n.kind.framelike() {
        return; // auto-layout places them
    }
    if matches!(n.kind, Kind::Group | Kind::Boolean) {
        return; // a group's box follows its children, never the other way
    }
    let (nw, nh) = (n.w, n.h);
    let (ow, oh) = old;
    if (ow - nw).abs() < 1e-9 && (oh - nh).abs() < 1e-9 {
        return;
    }
    let kids = n.children.clone();
    for c in kids {
        let Some(cn) = doc.nodes.get(&c) else { continue };
        let (ch, cv) = cn.constraints.as_ref().map(|k| (k.h.clone(), k.v.clone())).unwrap_or(("left".into(), "top".into()));
        let before = (cn.w, cn.h);
        let (x, w) = axis(&ch, cn.x, cn.w, ow, nw);
        let (y, h) = axis(&cv, cn.y, cn.h, oh, nh);
        let cn = doc.nodes.get_mut(&c).unwrap();
        cn.x = x;
        cn.y = y;
        cn.w = w;
        cn.h = h;
        if cn.kind.container() {
            constrain(doc, &c, before);
        }
    }
}

fn axis(rule: &str, pos: f64, size: f64, old: f64, new: f64) -> (f64, f64) {
    match rule {
        "right" | "bottom" => (pos + (new - old), size),
        "center" => (pos + (new - old) / 2.0, size),
        "stretch" | "left-right" | "top-bottom" => (pos, (size + (new - old)).max(0.0)),
        "scale" if old > 0.0 => (pos * new / old, size * new / old),
        _ => (pos, size),
    }
}

/// Lays out every page from its top-level nodes down.
pub fn relayout(doc: &mut Doc) {
    let roots: Vec<String> = doc.pages.iter().flat_map(|p| p.children.clone()).collect();
    for r in roots {
        layout_node(doc, &r, 0);
    }
}

/// Lays out `id`'s subtree: children first (their hug sizes), then `id`'s own auto-layout, then fill children again.
pub fn layout_node(doc: &mut Doc, id: &str, depth: usize) {
    if depth > 64 {
        return;
    }
    let Some(n) = doc.nodes.get(id) else { return };
    let kids = n.children.clone();
    for c in &kids {
        if doc.nodes.get(c).is_some_and(|k| k.kind.container() && !k.children.is_empty()) {
            layout_node(doc, c, depth + 1);
        }
    }
    let n = doc.nodes.get(id).unwrap();
    if matches!(n.kind, Kind::Group | Kind::Boolean) {
        fit_group(doc, id);
        return;
    }
    if !(n.kind.framelike() && n.layout.is_some()) {
        return;
    }
    let refill = auto_layout(doc, id);
    for c in refill {
        layout_node(doc, &c, depth + 1);
    }
}

/// A group's box becomes its visible children's union; the children keep their place on the canvas.
pub fn fit_group(doc: &mut Doc, id: &str) {
    let Some(g) = doc.nodes.get(id) else { return };
    let kids = g.children.clone();
    if kids.is_empty() {
        return;
    }
    let (mut x0, mut y0, mut x1, mut y1) = (f64::MAX, f64::MAX, f64::MIN, f64::MIN);
    for c in &kids {
        if let Some(k) = doc.nodes.get(c) {
            x0 = x0.min(k.x);
            y0 = y0.min(k.y);
            x1 = x1.max(k.x + k.w);
            y1 = y1.max(k.y + k.h);
        }
    }
    if x0 == f64::MAX {
        return;
    }
    for c in &kids {
        if let Some(k) = doc.nodes.get_mut(c) {
            k.x -= x0;
            k.y -= y0;
        }
    }
    let g = doc.nodes.get_mut(id).unwrap();
    g.x += x0;
    g.y += y0;
    g.w = x1 - x0;
    g.h = y1 - y0;
}

/// Whether `id`'s width and height are set by its parent's auto-layout (fill, or stretch on the cross axis).
pub fn filled_axes(doc: &Doc, id: &str) -> (bool, bool) {
    let Some(n) = doc.nodes.get(id) else { return (false, false) };
    let Some(l) = doc.nodes.get(&n.parent).filter(|p| p.kind.framelike()).and_then(|p| p.layout.as_ref()) else { return (false, false) };
    if n.absolute {
        return (false, false);
    }
    let stretch = l.align == "stretch";
    match l.dir {
        Dir::Row => (n.sizing_w() == "fill", stretch || n.sizing_h() == "fill"),
        Dir::Column => (stretch || n.sizing_w() == "fill", n.sizing_h() == "fill"),
    }
}

/// One auto-layout pass on `id`; returns the containers whose size it changed (to lay out again).
fn auto_layout(doc: &mut Doc, id: &str) -> Vec<String> {
    let n = doc.nodes.get(id).unwrap();
    let l = n.layout.clone().unwrap();
    let row = l.dir == Dir::Row;
    // Out-of-range spacing never reaches the math (check refuses it; this keeps a pass finite regardless).
    let sp = |v: f64| if v.is_finite() { v.clamp(-super::model::MAX_SPACING, super::model::MAX_SPACING) } else { 0.0 };
    let [pt, pr, pb, pl] = l.padding.map(sp);
    let l = super::model::Layout { gap: sp(l.gap), ..l };
    let (main_pad, cross_pad) = if row { (pl + pr, pt + pb) } else { (pt + pb, pl + pr) };
    // Hugging gives way where the node's own parent stretches or fills it.
    let (fw, fh) = filled_axes(doc, id);
    let hug_w = n.sizing_w() == "hug" && !fw;
    let hug_h = n.sizing_h() == "hug" && !fh;
    let hug_main = if row { hug_w } else { hug_h };
    let hug_cross = if row { hug_h } else { hug_w };
    let flow: Vec<String> = n.children.iter().filter(|c| doc.nodes.get(*c).is_some_and(|k| k.visible && !k.absolute)).cloned().collect();
    let main_of = |k: &Node| if row { k.w } else { k.h };
    let cross_of = |k: &Node| if row { k.h } else { k.w };
    let fills_main = |k: &Node| if row { k.sizing_w() == "fill" } else { k.sizing_h() == "fill" };
    let fills_cross = |k: &Node| l.align == "stretch" || if row { k.sizing_h() == "fill" } else { k.sizing_w() == "fill" };
    let gaps = l.gap * (flow.len().saturating_sub(1)) as f64;
    let fixed_main: f64 = flow.iter().filter_map(|c| doc.nodes.get(c)).filter(|k| !fills_main(k)).map(main_of).sum();
    let fill_count = flow.iter().filter_map(|c| doc.nodes.get(c)).filter(|k| fills_main(k)).count();
    let max_cross = flow.iter().filter_map(|c| doc.nodes.get(c)).filter(|k| !fills_cross(k)).map(cross_of).fold(0.0, f64::max);
    // The container's own size.
    let (mut w, mut h) = (n.w, n.h);
    if hug_main {
        let m = fixed_main + gaps + main_pad;
        if row { w = m } else { h = m }
    }
    if hug_cross {
        let c = max_cross + cross_pad;
        if row { h = c } else { w = c }
    }
    let (main_size, cross_size) = if row { (w, h) } else { (h, w) };
    let inner_cross = (cross_size - cross_pad).max(0.0);
    let fill_each = if fill_count > 0 { ((main_size - main_pad - gaps - fixed_main) / fill_count as f64).max(0.0) } else { 0.0 };
    let used = fixed_main + fill_each * fill_count as f64 + gaps;
    let free = (main_size - main_pad - used).max(0.0);
    let (mut at, between) = match l.justify.as_str() {
        "center" => (free / 2.0, 0.0),
        "end" => (free, 0.0),
        "between" | "space-between" if flow.len() > 1 => (0.0, free / (flow.len() - 1) as f64),
        _ => (0.0, 0.0),
    };
    at += if row { pl } else { pt };
    let cross_start = if row { pt } else { pl };
    let mut resized = Vec::new();
    let mut texts = Vec::new();
    for c in &flow {
        let k = doc.nodes.get(c).unwrap();
        let (fm, fc) = (fills_main(k), fills_cross(k));
        let before = (k.w, k.h);
        let m = if fm { fill_each } else { main_of(k) };
        let cs = if fc { inner_cross } else { cross_of(k) };
        let off = match l.align.as_str() {
            "center" => (inner_cross - cs) / 2.0,
            "end" => inner_cross - cs,
            _ => 0.0,
        };
        let k = doc.nodes.get_mut(c).unwrap();
        if row {
            k.x = at;
            k.y = cross_start + off;
            k.w = m;
            k.h = cs;
        } else {
            k.y = at;
            k.x = cross_start + off;
            k.h = m;
            k.w = cs;
        }
        // A text that now has a set width wraps to it.
        if k.kind == Kind::Text && (fm || fc) && k.text_size() == "auto-width" {
            k.text_size = Some("auto-height".into());
        }
        let after = (k.w, k.h);
        if before != after && k.kind.container() {
            resized.push((c.clone(), before));
        }
        if k.kind == Kind::Text && k.text_size() == "auto-height" && (before.0 - after.0).abs() > 0.5 {
            texts.push(c.clone());
        }
        at += m + l.gap + between;
    }
    let n = doc.nodes.get_mut(id).unwrap();
    n.w = w;
    n.h = h;
    // A wrapped text's new height (its width came from the layout); the next pass places it.
    for t in texts {
        fit_text(doc, &t);
    }
    let mut again = Vec::new();
    for (c, before) in resized {
        constrain(doc, &c, before);
        again.push(c);
    }
    again
}
