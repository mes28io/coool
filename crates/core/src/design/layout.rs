//! Laying a document out after every change: auto-layout (row / column, gap, padding, align, justify, hug and fill),
//! constraints when a parent without auto-layout is resized, groups fitted to their children, and an estimate of a
//! text's box (the panel measures with the real font and corrects it).

use super::model::{Dir, Doc, Kind, Node};

/// Rough text box in Rust: 0.55 em per character, the line height per line, wrapped at `width` when given.
pub fn estimate_text(doc: &Doc, n: &Node, width: Option<f64>) -> (f64, f64) {
    let f = doc.font(n);

    let text = n.text.as_deref().unwrap_or("");
    let mut height = 0.0;
    let mut offset = 0;
    let mut widest: f64 = 0.0;
    for (i, para) in text.split('\n').enumerate() {
        let end = offset + para.chars().count();
        let size = n.runs.iter().filter(|r| r.start < end && r.end > offset)
            .filter_map(|r| r.font.as_ref()?.size).fold(f.size, f64::max);
        offset = end + 1;
        let cw = (size * if f.case == "upper" { 0.594 } else { 0.55 } + f.letter_spacing).max(0.01);
        let indent = if matches!(n.list.as_deref(), Some("bullet" | "number")) { size * 1.2 } else { 0.0 };
        let line_height = f.line_height * size / f.size.max(1.0);
        if i > 0 {
            height += f.paragraph_spacing;
        }
        let chars = para.chars().count() as f64;
        match width {
            Some(w) => {
                // Greedy word wrap on character counts.
                let per = ((w - indent) / cw).floor().max(1.0) as usize;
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
                height += count as f64 * line_height;
                widest = w;
            }
            _ => {
                height += line_height;
                widest = widest.max(chars * cw + indent);
            }
        }
    }
    (widest.ceil().max(1.0), height.ceil())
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
        n.h = limit(h, n.min_h, n.max_h);
    } else {
        n.w = limit(w, n.min_w, n.max_w);
        n.h = limit(h, n.min_h, n.max_h);
    }
}

/// Moves and resizes `id`'s children by their constraints after `id` went from `old` (w, h) to its current size.
pub fn constrain(doc: &mut Doc, id: &str, old: (f64, f64)) {
    let Some(n) = doc.nodes.get_mut(id) else { return };
    n.w = limit(n.w, n.min_w, n.max_w);
    n.h = limit(n.h, n.min_h, n.max_h);
    let auto = n.layout.is_some() && n.kind.framelike();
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
        if auto && !cn.absolute { continue; }
        let (ch, cv) = cn.constraints.as_ref().map(|k| (k.h.clone(), k.v.clone())).unwrap_or(("left".into(), "top".into()));
        let before = (cn.w, cn.h);
        let (x, w) = axis(&ch, cn.x, cn.w, ow, nw);
        let (y, h) = axis(&cv, cn.y, cn.h, oh, nh);
        let cn = doc.nodes.get_mut(&c).unwrap();
        cn.x = x;
        cn.y = y;
        cn.w = limit(w, cn.min_w, cn.max_w);
        cn.h = limit(h, cn.min_h, cn.max_h);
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
    let before = (n.w, n.h);
    let n = doc.nodes.get_mut(id).unwrap();
    n.w = limit(n.w, n.min_w, n.max_w);
    n.h = limit(n.h, n.min_h, n.max_h);
    constrain(doc, id, before);
    for c in &kids {
        layout_node(doc, c, depth + 1);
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
            // A turned child counts with the box around its turned corners.
            let (a0, b0, a1, b1) = crate::design::model::turned_box(k.x, k.y, k.w, k.h, k.rotation);
            x0 = x0.min(a0);
            y0 = y0.min(b0);
            x1 = x1.max(a1);
            y1 = y1.max(b1);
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
    let (ow, oh) = (g.w, g.h);
    let nw = limit(x1 - x0, g.min_w, g.max_w);
    let nh = limit(y1 - y0, g.min_h, g.max_h);
    // A turned group keeps its children where they show.
    (g.x, g.y) = crate::design::model::reframe_turned(g.x, g.y, ow, oh, x0, y0, nw, nh, g.rotation);
    g.w = nw;
    g.h = nh;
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
    let main_limit = |k: &Node, v| if row { limit(v, k.min_w, k.max_w) } else { limit(v, k.min_h, k.max_h) };
    let cross_limit = |k: &Node, v| if row { limit(v, k.min_h, k.max_h) } else { limit(v, k.min_w, k.max_w) };
    let basis = |k: &Node| if fills_main(k) { main_limit(k, 0.0) } else { main_of(k) };
    let gap_total = |count: usize| l.gap * count.saturating_sub(1) as f64;
    let before = (n.w, n.h);
    let wrap = l.wrap && !hug_main;
    let cross_gap = sp(l.cross_gap.unwrap_or(l.gap));
    let main_size = if hug_main {
        main_limit(n, flow.iter().map(|c| basis(&doc.nodes[c])).sum::<f64>() + gap_total(flow.len()) + main_pad)
    } else { main_of(n) };
    let inner = (main_size - main_pad).max(0.0);
    let mut lines = vec![Vec::new()];
    let mut occupied = 0.0;
    for c in &flow {
        let m = basis(&doc.nodes[c]);
        let line = lines.last_mut().unwrap();
        if wrap && !line.is_empty() && occupied + l.gap + m > inner {
            lines.push(vec![c]);
            occupied = m;
        } else {
            occupied += if line.is_empty() { m } else { l.gap + m };
            line.push(c);
        }
    }

    let mut rows = Vec::new();
    let mut resized = Vec::new();
    for line in lines {
        let gaps = gap_total(line.len());
        let budget = (inner - gaps - line.iter().map(|c| &doc.nodes[*c])
            .filter(|k| !fills_main(k)).map(main_of).sum::<f64>()).max(0.0);
        let fills: Vec<_> = line.iter().map(|c| &doc.nodes[*c]).filter(|k| fills_main(k)).collect();
        let share = fill_share(&fills, budget, main_limit);
        let inner_cross = (cross_of(&doc.nodes[id]) - cross_pad).max(0.0);
        let mut sizes = Vec::new();
        let mut cross: f64 = 0.0;
        for c in line {
            let k = &doc.nodes[c];
            let old = (k.w, k.h);
            let main = if fills_main(k) { main_limit(k, share) } else { main_of(k) };
            let width = if row { main } else if fills_cross(k) && !wrap && !hug_cross {
                cross_limit(k, inner_cross)
            } else { k.w };
            let measured = k.kind == Kind::Text && width != k.w && k.text_size() != "fixed";
            let mut fitted_main = main;
            let natural = if measured {
                let (_, h) = estimate_text(doc, k, Some(width));
                if row {
                    cross_limit(k, h)
                } else {
                    if !fills_main(k) && k.sizing_h() != "fixed" { fitted_main = main_limit(k, h); }
                    cross_of(k)
                }
            } else { cross_of(k) };
            let k = doc.nodes.get_mut(c).unwrap();
            if measured {
                k.text_size = Some("auto-height".into());
            }
            if wrap || !fills_cross(k) {
                cross = cross.max(natural);
            } else {
                cross = cross.max(cross_limit(k, 0.0));
            }
            sizes.push((c, old, fitted_main, natural));
        }
        rows.push((sizes, cross, gaps));
    }
    let n = &doc.nodes[id];
    let total_cross = rows.iter().map(|(_, cross, _)| cross).sum::<f64>()
        + cross_gap * rows.len().saturating_sub(1) as f64;
    let cross_size = if hug_cross { cross_limit(n, total_cross + cross_pad) } else { cross_of(n) };
    let mut cross_at = if row { pt } else { pl };
    for (sizes, cross, gaps) in rows {
        let cross = if wrap { cross } else { (cross_size - cross_pad).max(0.0) };
        let free = (inner - gaps - sizes.iter().map(|(_, _, main, _)| main).sum::<f64>()).max(0.0);
        let (offset, between) = match l.justify.as_str() {
            "center" => (free / 2.0, 0.0),
            "end" => (free, 0.0),
            "between" | "space-between" if sizes.len() > 1 => (0.0, free / (sizes.len() - 1) as f64),
            _ => (0.0, 0.0),
        };
        let mut at = offset + if row { pl } else { pt };
        for (c, old, main, natural) in sizes {
            let k = doc.nodes.get_mut(c).unwrap();
            let cs = if fills_cross(k) { cross_limit(k, cross) } else { natural };
            let off = match l.align.as_str() {
                "center" => (cross - cs) / 2.0,
                "end" => cross - cs,
                _ => 0.0,
            };
            (k.x, k.y, k.w, k.h) = if row { (at, cross_at + off, main, cs) } else { (cross_at + off, at, cs, main) };
            if old != (k.w, k.h) && k.kind.container() {
                resized.push((c.clone(), old));
            }
            at += main + l.gap + between;
        }
        cross_at += cross + cross_gap;
    }
    let n = doc.nodes.get_mut(id).unwrap();
    (n.w, n.h) = if row { (main_size, cross_size) } else { (cross_size, main_size) };
    constrain(doc, id, before);
    for (c, old) in &resized {
        constrain(doc, c, *old);
    }
    resized.into_iter().map(|(c, _)| c).collect()
}

fn limit(value: f64, min: Option<f64>, max: Option<f64>) -> f64 {
    value.min(max.unwrap_or(f64::INFINITY)).max(min.unwrap_or(0.0))
}

/// Solves the sum of clamped shares by walking its slope changes.
fn fill_share(fills: &[&Node], budget: f64, limit: impl Fn(&Node, f64) -> f64) -> f64 {
    let mut events = Vec::new();
    let mut used = 0.0;
    for child in fills {
        let low = limit(child, 0.0);
        let high = limit(child, f64::INFINITY);
        used += low;
        if low < high {
            events.push((low, 1.0));
            if high.is_finite() { events.push((high, -1.0)); }
        }
    }
    if used >= budget { return 0.0; }
    events.sort_by(|a, b| a.0.total_cmp(&b.0));
    let (mut share, mut slope) = (0.0, 0.0);
    for (at, change) in events {
        let next = used + (at - share) * slope;
        if slope > 0.0 && next >= budget {
            return share + (budget - used) / slope;
        }
        used = next;
        share = at;
        slope += change;
    }
    if slope > 0.0 { share + (budget - used) / slope } else { share }
}
