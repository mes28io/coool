//! Operations on a design document (APP_SPEC "Design panel"): the same for the person and for agents. A batch is
//! applied to a copy; only when every op succeeded does it replace the document, laid out and with every instance
//! synced to its component, as one undo step ([`Step`]).

use super::layout;
use super::model::{self, Collection, ColorStyle, Comment, Doc, EffectStyle, GridStyle, Kind, Message, Node, Page, Paint, Styles, TextStyle};
use super::vector;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use std::collections::{BTreeMap, BTreeSet};

/// What a step changed, as whole values: a node (None: absent), the pages, the styles. Applying `before` undoes a
/// step and `after` redoes it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Default)]
pub struct Change {
    pub nodes: BTreeMap<String, Option<Node>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pages: Option<Vec<Page>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub styles: Option<Styles>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub variables: Option<Vec<Collection>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub comments: Option<Vec<Comment>>,
}

impl Change {
    pub fn is_empty(&self) -> bool {
        self.nodes.is_empty() && self.pages.is_none() && self.styles.is_none() && self.variables.is_none() && self.comments.is_none()
    }
    pub fn apply(&self, doc: &mut Doc) {
        for (id, n) in &self.nodes {
            match n {
                Some(n) => {
                    doc.nodes.insert(id.clone(), n.clone());
                }
                None => {
                    doc.nodes.remove(id);
                }
            }
        }
        if let Some(p) = &self.pages {
            doc.pages = p.clone();
        }
        if let Some(s) = &self.styles {
            doc.styles = s.clone();
        }
        if let Some(v) = &self.variables {
            doc.variables = v.clone();
        }
        if let Some(c) = &self.comments {
            doc.comments = c.clone();
        }
    }
}

/// The difference between two documents: (before, after).
pub fn diff(a: &Doc, b: &Doc) -> (Change, Change) {
    let mut before = Change::default();
    let mut after = Change::default();
    let ids: BTreeSet<&String> = a.nodes.keys().chain(b.nodes.keys()).collect();
    for id in ids {
        let (x, y) = (a.nodes.get(id), b.nodes.get(id));
        if x != y {
            before.nodes.insert(id.clone(), x.cloned());
            after.nodes.insert(id.clone(), y.cloned());
        }
    }
    if a.pages != b.pages {
        before.pages = Some(a.pages.clone());
        after.pages = Some(b.pages.clone());
    }
    if a.styles != b.styles {
        before.styles = Some(a.styles.clone());
        after.styles = Some(b.styles.clone());
    }
    if a.variables != b.variables {
        before.variables = Some(a.variables.clone());
        after.variables = Some(b.variables.clone());
    }
    if a.comments != b.comments {
        before.comments = Some(a.comments.clone());
        after.comments = Some(b.comments.clone());
    }
    (before, after)
}

/// The result of a batch.
#[derive(Clone, Debug, Default)]
pub struct Applied {
    pub doc: Doc,
    pub before: Change,
    pub after: Change,
    /// Nodes the batch created, in order (instance children not listed).
    pub created: Vec<String>,
    /// Nodes it removed.
    pub deleted: Vec<String>,
    /// (node, property) pairs the ops wrote, for "who changed what".
    pub writes: Vec<(String, String)>,
}

impl Applied {
    /// Ids that changed but weren't created or deleted.
    pub fn updated(&self) -> Vec<String> {
        self.after.nodes.iter().filter(|(id, n)| n.is_some() && !self.created.contains(id) && self.before.nodes.get(*id).is_some_and(|b| b.is_some())).map(|(id, _)| id.clone()).collect()
    }
}

/// Fields an op may set on a node with `create` / `update`.
const PROPS: &[&str] = &[
    "name", "x", "y", "w", "h", "visible", "locked", "opacity", "blend", "fills", "strokes", "radius", "smoothing", "effects", "effectStyle", "clip", "constraints", "sizing", "minW",
    "maxW", "minH", "maxH", "absolute", "layout", "grids", "gridStyle", "text", "font", "textStyle", "textSize", "list", "runs", "src", "fit", "flip", "paths", "winding", "boolOp",
    "preset", "variant", "props", "bind", "modes", "links", "exports", "rotation",
];
/// v1 names ops still take: each replaces its whole v2 list.
const SHORTHANDS: &[(&str, &str)] = &[("fill", "fills"), ("stroke", "strokes"), ("shadow", "effects")];
/// An instance's own fields: never overrides, never taken from its component.
const INSTANCE_OWN: &[&str] = &["name", "x", "y", "rotation", "visible", "locked", "constraints", "absolute", "sizing", "minW", "maxW", "minH", "maxH", "props", "modes", "links", "exports"];
/// What decides a text's box.
const TEXT_KEYS: &[&str] = &["text", "font", "textStyle", "textSize"];
/// Merged rather than replaced by `update`.
const OBJECTS: &[&str] = &["constraints", "sizing", "layout", "font", "variant", "props", "bind", "modes"];

/// Applies `ops` to a copy of `doc`. `page`: where top-level creations go when an op names no parent.
pub fn apply(doc: &Doc, ops: &[Value], page: Option<&str>) -> Result<Applied, String> {
    apply_by(doc, ops, page, "You")
}

/// [`apply`] by a named author (comments are signed with it).
pub fn apply_by(doc: &Doc, ops: &[Value], page: Option<&str>, by: &str) -> Result<Applied, String> {
    if ops.is_empty() {
        return Err("no ops given".into());
    }
    if ops.len() > 5000 {
        return Err("at most 5000 ops in one batch".into());
    }
    let mut w = Work { doc: doc.clone(), created: Vec::new(), deleted: Vec::new(), writes: Vec::new(), page: page.filter(|p| doc.is_page(p)).map(String::from), by: by.to_string(), draft: false };
    for (i, op) in ops.iter().enumerate() {
        w.op(op).map_err(|e| format!("op {} ({}) failed: {e}. Nothing was changed.", i + 1, op["op"].as_str().unwrap_or("?")))?;
    }
    finish(&mut w.doc);
    w.doc.check().map_err(|e| format!("the result would be broken ({e}). Nothing was changed."))?;
    // Links go to top-level frames (or back).
    for (id, n) in &w.doc.nodes {
        if doc.nodes.get(id).is_some_and(|o| o.links == n.links) {
            continue;
        }
        for l in &n.links {
            if l.to != "back" && !w.doc.nodes.get(&l.to).is_some_and(|t| w.doc.is_page(&t.parent)) {
                return Err(format!("[{id}] links to [{}], which isn't a top-level frame (or \"back\"). Nothing was changed.", l.to));
            }
        }
    }
    let (before, after) = diff(doc, &w.doc);
    let deleted = w.deleted.into_iter().filter(|d| !w.doc.nodes.contains_key(d)).collect();
    let created = w.created.into_iter().filter(|c| w.doc.nodes.contains_key(c)).collect();
    Ok(Applied { doc: w.doc, before, after, created, deleted, writes: w.writes })
}

/// A batch that is still being written, for [`super::preview`]: the document as the ops so far leave it, laid out, and
/// how many of them it has: those up to the first that doesn't apply (the last one may be half-written: what is whole
/// of it counts, see [`Work::draft`]). Never a step: links to frames that come later in the batch aren't checked.
pub(super) fn draft(doc: &Doc, ops: &[Value], page: Option<&str>) -> (Doc, usize) {
    // The first `n` ops; Err: the op that failed, or None when they applied to a broken document.
    let run = |n: usize| -> Result<Doc, Option<usize>> {
        let mut w = Work { doc: doc.clone(), created: Vec::new(), deleted: Vec::new(), writes: Vec::new(), page: page.filter(|p| doc.is_page(p)).map(String::from), by: String::new(), draft: true };
        for (i, op) in ops[..n].iter().enumerate() {
            w.op(op).map_err(|_| Some(i))?;
        }
        finish(&mut w.doc);
        w.doc.check().map_err(|_| None)?;
        Ok(w.doc)
    };
    // Usually one pass, or two (all, then up to the one that failed); a broken result is searched by halves.
    let (mut good, mut bad, mut best) = (0, ops.len() + 1, None);
    let mut n = ops.len();
    while good + 1 < bad {
        match run(n) {
            Ok(d) => {
                (good, best) = (n, Some(d));
                n = (good + bad) / 2;
            }
            Err(Some(at)) => {
                bad = at + 1;
                n = at;
            }
            Err(None) => {
                bad = n;
                n = (good + bad) / 2;
            }
        }
    }
    (best.unwrap_or_else(|| doc.clone()), good)
}

/// Sets measured text sizes (the panel's real font): no undo step, no author.
pub fn measure(doc: &Doc, sizes: &BTreeMap<String, (f64, f64)>) -> Option<Applied> {
    let mut d = doc.clone();
    let mut any = false;
    for (id, (w, h)) in sizes {
        let Some(n) = d.nodes.get_mut(id) else { continue };
        if n.kind != Kind::Text || !w.is_finite() || !h.is_finite() {
            continue;
        }
        let (w, h) = ((w * 100.0).round() / 100.0, (h * 100.0).round() / 100.0);
        match n.text_size() {
            "fixed" => continue,
            "auto-height" => {
                if (n.h - h).abs() > 0.5 {
                    n.h = h;
                    any = true;
                }
            }
            _ => {
                if (n.w - w).abs() > 0.5 || (n.h - h).abs() > 0.5 {
                    n.w = w;
                    n.h = h;
                    any = true;
                }
            }
        }
    }
    if !any {
        return None;
    }
    // Instances copy their component's text boxes: a component text's new size reaches them.
    finish(&mut d);
    let (before, after) = diff(doc, &d);
    Some(Applied { doc: d, before, after, ..Default::default() })
}

/// After ops: instances synced, then laid out (twice: wrapped text and hug sizes settle).
fn finish(doc: &mut Doc) {
    sync_all(doc);
    layout::relayout(doc);
    layout::relayout(doc);
}

struct Work {
    doc: Doc,
    created: Vec<String>,
    deleted: Vec<String>,
    writes: Vec<(String, String)>,
    page: Option<String>,
    by: String,
    /// The batch is still being written ([`draft`]): a layer or field that isn't whole yet is left out instead of
    /// failing its op.
    draft: bool,
}

fn s<'a>(v: &'a Value, k: &str) -> Option<&'a str> {
    v.get(k).and_then(|x| x.as_str())
}

fn f(v: &Value, k: &str) -> Option<f64> {
    v.get(k).and_then(|x| x.as_f64()).filter(|x| x.is_finite())
}

impl Work {
    fn default_page(&self) -> String {
        self.page.clone().unwrap_or_else(|| self.doc.pages[0].id.clone())
    }

    fn node(&self, id: &str) -> Result<&Node, String> {
        self.doc.nodes.get(id).ok_or_else(|| format!("no node [{id}]; design_read lists the ids"))
    }

    fn op(&mut self, op: &Value) -> Result<(), String> {
        let kind = s(op, "op").ok_or("each op needs \"op\": create, update, delete, move, reparent, group, ungroup, component, instance, detach, reset, swap, variants, boolean, flatten, scale, style, variable, comment or page")?;
        match kind {
            "create" => {
                let parent = s(op, "parent").map(String::from).unwrap_or_else(|| self.default_page());
                let index = op.get("index").and_then(|i| i.as_u64()).map(|i| i as usize);
                self.create(op, &parent, index).map(|_| ())
            }
            "update" => {
                let ids = ids_of(op)?;
                for id in ids {
                    self.update(&id, op)?;
                }
                Ok(())
            }
            "delete" => {
                for id in ids_of(op)? {
                    self.delete(&id)?;
                }
                Ok(())
            }
            "move" => {
                for id in ids_of(op)? {
                    let n = self.node(&id)?;
                    let (x, y) = match (f(op, "dx"), f(op, "dy"), f(op, "x"), f(op, "y")) {
                        (dx, dy, None, None) if dx.is_some() || dy.is_some() => (n.x + dx.unwrap_or(0.0), n.y + dy.unwrap_or(0.0)),
                        (_, _, x, y) if x.is_some() || y.is_some() => (x.unwrap_or(n.x), y.unwrap_or(n.y)),
                        _ => return Err("move needs dx/dy or x/y".into()),
                    };
                    self.update(&id, &json!({ "x": x, "y": y }))?;
                }
                Ok(())
            }
            "reparent" => {
                let parent = s(op, "parent").ok_or("reparent needs \"parent\" (a node or page id)")?.to_string();
                let index = op.get("index").and_then(|i| i.as_u64()).map(|i| i as usize);
                let ids = ids_of(op)?;
                for (k, id) in ids.iter().enumerate() {
                    self.reparent(id, &parent, index.map(|i| i + k))?;
                }
                Ok(())
            }
            "group" => self.group(op),
            "ungroup" => {
                for id in ids_of(op)? {
                    self.ungroup(&id)?;
                }
                Ok(())
            }
            "component" => {
                for id in ids_of(op)? {
                    self.componentize(&id, s(op, "name"))?;
                }
                Ok(())
            }
            "instance" => self.instance(op).map(|_| ()),
            "detach" => {
                for id in ids_of(op)? {
                    self.detach(&id)?;
                }
                Ok(())
            }
            "reset" => {
                for id in ids_of(op)? {
                    self.reset(&id)?;
                }
                Ok(())
            }
            "style" => self.style(op),
            "page" => self.page_op(op),
            "boolean" => self.boolean(op),
            "flatten" => {
                for id in ids_of(op)? {
                    self.flatten(&id)?;
                }
                Ok(())
            }
            "scale" => {
                let factor = f(op, "factor").filter(|x| *x > 0.0 && *x <= 100.0).ok_or("scale needs \"factor\" (above 0, at most 100)")?;
                for id in ids_of(op)? {
                    self.scale(&id, factor, op.get("origin"))?;
                }
                Ok(())
            }
            "variants" => self.variants(op),
            "swap" => {
                let id = ids_of(op)?.remove(0);
                let comp = s(op, "component").ok_or("swap needs \"component\"")?.to_string();
                self.swap(&id, &comp)
            }
            "variable" => self.variable(op),
            "comment" => self.comment(op),
            other => Err(format!("unknown op {other:?}")),
        }
    }

    fn new_id(&self, kind: Kind) -> String {
        let base = kind.name();
        let mut i = self.doc.nodes.len() + 1;
        loop {
            let id = format!("{base}-{i}");
            if !self.doc.nodes.contains_key(&id) && !self.doc.is_page(&id) {
                return id;
            }
            i += 1;
        }
    }

    fn check_parent(&self, parent: &str) -> Result<(), String> {
        if self.doc.is_page(parent) {
            return Ok(());
        }
        let p = self.doc.nodes.get(parent).ok_or_else(|| format!("no parent [{parent}] (a node or page id)"))?;
        if !p.kind.container() {
            return Err(format!("[{parent}] is a {} and can't hold children; use a frame or group", p.kind.name()));
        }
        if p.kind == Kind::Instance || p.master.is_some() {
            return Err(format!("[{parent}] is part of an instance; add to its component instead, or detach it"));
        }
        Ok(())
    }

    /// `n` with `set` merged in. A draft's fields that aren't whole yet (a colour cut short) are left out of `set`, so a
    /// layer already shown doesn't come and go while it is written.
    fn merged(&self, n: &Node, set: &mut Map<String, Value>) -> Result<Node, String> {
        let r = merge(n, &Value::Object(set.clone()));
        if r.is_ok() || !self.draft {
            return r;
        }
        set.retain(|k, v| merge(n, &Value::Object(Map::from_iter([(k.clone(), v.clone())]))).is_ok());
        merge(n, &Value::Object(set.clone()))
    }

    /// The size of the preset `spec` names, if any (a draft's name cut short: none yet).
    fn preset_size(&self, spec: Option<&Value>) -> Result<Option<(f64, f64)>, String> {
        let Some(p) = spec.and_then(|p| p.as_str()) else { return Ok(None) };
        match model::preset(p) {
            None if !self.draft => Err(format!("unknown preset {p:?}; one of {}", model::PRESETS.iter().map(|p| p.0).collect::<Vec<_>>().join(", "))),
            size => Ok(size),
        }
    }

    fn insert_child(&mut self, parent: &str, id: &str, index: Option<usize>) {
        let list = if let Some(p) = self.doc.nodes.get_mut(parent) {
            &mut p.children
        } else {
            &mut self.doc.pages.iter_mut().find(|p| p.id == parent).unwrap().children
        };
        list.retain(|c| c != id);
        let i = index.unwrap_or(list.len()).min(list.len());
        list.insert(i, id.to_string());
    }

    fn remove_child(&mut self, parent: &str, id: &str) {
        if let Some(p) = self.doc.nodes.get_mut(parent) {
            p.children.retain(|c| c != id);
        } else if let Some(p) = self.doc.pages.iter_mut().find(|p| p.id == parent) {
            p.children.retain(|c| c != id);
        }
    }

    fn create(&mut self, spec: &Value, parent: &str, index: Option<usize>) -> Result<String, String> {
        let t = s(spec, "type").ok_or("create needs \"type\": frame, group, rect, ellipse, line, text, image, component or instance")?;
        let kind = Kind::parse(t).ok_or_else(|| format!("unknown type {t:?}"))?;
        if kind == Kind::Instance {
            let mut o = spec.clone();
            o["parent"] = json!(parent);
            if let Some(i) = index {
                o["index"] = json!(i);
            }
            return self.instance(&o);
        }
        self.check_parent(parent)?;
        let id = match s(spec, "id") {
            Some(id) => {
                if !model::valid_id(id) || id.contains('.') {
                    return Err(format!("id {id:?}: use letters, digits, - and _ (up to 64)"));
                }
                if self.doc.nodes.contains_key(id) || self.doc.is_page(id) {
                    return Err(format!("id [{id}] is taken"));
                }
                id.to_string()
            }
            None => self.new_id(kind),
        };
        let mut n = Node::new(kind, parent);
        // Sensible defaults, so a bare create is visible.
        match kind {
            Kind::Frame | Kind::Component => {
                n.w = 100.0;
                n.h = 100.0;
                n.fills = vec![Paint::solid("#FFFFFF")];
            }
            Kind::Rect | Kind::Ellipse => {
                n.w = 100.0;
                n.h = 100.0;
                n.fills = vec![Paint::solid("#D9D9D9")];
            }
            Kind::Line => {
                n.w = 100.0;
                n.strokes = vec![model::Stroke { align: "center".into(), ..model::Stroke::solid("#000000", 1.0) }];
            }
            Kind::Text => {
                n.fills = vec![Paint::solid("#111111")];
                n.text = Some("Text".into());
            }
            Kind::Image | Kind::Slice | Kind::Variants => {
                n.w = 100.0;
                n.h = 100.0;
            }
            Kind::Vector => {
                n.strokes = vec![model::Stroke { align: "center".into(), ..model::Stroke::solid("#000000", 1.0) }];
            }
            // A boolean made whole (a paste or a duplicate): its operands come as children.
            Kind::Boolean => {
                n.fills = vec![Paint::solid("#D9D9D9")];
                n.bool_op = Some("union".into());
            }
            _ => {}
        }
        n.name = default_name(kind, spec);
        let mut props = Map::new();
        if let Some(o) = spec.as_object() {
            for (k, v) in o {
                let (k, v) = canon(k, v);
                if PROPS.contains(&k.as_str()) {
                    props.insert(k, v);
                }
            }
        }
        // A vector given paths and no size takes their bounds.
        if kind == Kind::Vector
            && spec.get("w").is_none()
            && spec.get("h").is_none()
            && let Some(b) = props.get("paths").and_then(|p| serde_json::from_value::<Vec<model::SubPath>>(p.clone()).ok()).and_then(|p| vector::bounds(&p))
        {
            props.insert("w".into(), json!(b.0 + b.2));
            props.insert("h".into(), json!(b.1 + b.3));
        }
        if let Some((pw, ph)) = self.preset_size(spec.get("preset"))? {
            props.entry("w").or_insert(json!(pw));
            props.entry("h").or_insert(json!(ph));
        }
        let n = self.merged(&n, &mut props)?;
        self.doc.nodes.insert(id.clone(), n);
        self.insert_child(parent, &id, index);
        self.created.push(id.clone());
        if kind == Kind::Text {
            // A text given a width wraps at it; without one it grows with its text.
            if spec.get("w").is_some() && spec.get("textSize").is_none() {
                self.doc.nodes.get_mut(&id).unwrap().text_size = Some("auto-height".into());
            }
            layout::fit_text(&mut self.doc, &id);
        }
        if let Some(kids) = spec.get("children").and_then(|c| c.as_array()) {
            if !kind.container() {
                return Err(format!("a {} can't have children", kind.name()));
            }
            for k in kids {
                let made = self.created.len();
                if let Err(e) = self.create(k, &id, None) {
                    if !self.draft {
                        return Err(e);
                    }
                    // A draft ends at the layer being written: what was made of it goes.
                    for c in self.created.split_off(made) {
                        for x in self.doc.subtree(&c) {
                            self.doc.nodes.remove(&x);
                        }
                        self.remove_child(&id, &c);
                    }
                    break;
                }
            }
            if kind == Kind::Group {
                layout::fit_group(&mut self.doc, &id);
            }
        }
        if kind == Kind::Group && self.doc.nodes[&id].children.is_empty() {
            return Err("a group needs children (or use a frame)".into());
        }
        if kind == Kind::Boolean {
            if self.doc.nodes[&id].children.len() < 2 {
                return Err("a boolean needs two or more shapes as children (or use the boolean op on existing ones)".into());
            }
            layout::fit_group(&mut self.doc, &id);
        }
        Ok(id)
    }

    fn update(&mut self, id: &str, props: &Value) -> Result<(), String> {
        let n = self.node(id)?.clone();
        let o = props.as_object().ok_or("update needs fields")?;
        let mut set = Map::new();
        for (k, v) in o {
            let (k, v) = canon(k, v);
            let v = &v;
            match k.as_str() {
                "op" | "id" | "ids" => {}
                "type" => return Err("a node's type can't change (delete and create, or use component / detach)".into()),
                "parent" | "index" => return Err("use reparent to move a node to another parent".into()),
                "children" => return Err("children change with create, delete and reparent".into()),
                "component" | "master" | "overrides" => return Err(format!("{k} is kept by coool (use instance, detach or reset)")),
                k if PROPS.contains(&k) => {
                    set.insert(k.to_string(), v.clone());
                }
                _ if self.draft => {}
                k => return Err(format!("unknown field {k:?}; fields: {} (and fill, stroke, shadow as shorthands)", PROPS.join(", "))),
            }
        }
        if set.is_empty() {
            return Ok(());
        }
        if let Some((pw, ph)) = self.preset_size(set.get("preset"))? {
            set.entry("w").or_insert(json!(pw));
            set.entry("h").or_insert(json!(ph));
        }
        let mut m = self.merged(&n, &mut set)?;
        // Overrides: an instance child keeps what is set on it; an instance's own fields aren't overrides.
        let in_instance = n.master.is_some() || n.kind == Kind::Instance;
        if in_instance {
            for k in set.keys() {
                let own = n.kind == Kind::Instance && n.master.is_none() && INSTANCE_OWN.contains(&k.as_str());
                if !own && k != "preset" && !m.overrides.contains(k) {
                    m.overrides.push(k.clone());
                }
            }
        }
        let old = (n.w, n.h);
        // A resized vector's points follow its box.
        if m.kind == Kind::Vector && !set.contains_key("paths") && old.0 > 0.0 && old.1 > 0.0 && (m.w != old.0 || m.h != old.1) {
            m.paths = vector::scale(&m.paths, m.w / old.0, m.h / old.1);
        }
        let props_changed = set.contains_key("props") && n.kind == Kind::Instance && n.master.is_none();
        self.doc.nodes.insert(id.to_string(), m);
        for k in set.keys() {
            self.writes.push((id.to_string(), k.clone()));
        }
        if set.contains_key("w") || set.contains_key("h") {
            layout::constrain(&mut self.doc, id, old);
            // A text given a width wraps.
            let n = self.doc.nodes.get_mut(id).unwrap();
            if n.kind == Kind::Text && set.contains_key("w") && n.text_size() == "auto-width" && !set.contains_key("textSize") {
                n.text_size = Some("auto-height".into());
            }
        }
        if ["text", "font", "textStyle", "textSize", "w", "runs", "list"].iter().any(|k| set.contains_key(*k)) {
            layout::fit_text(&mut self.doc, id);
        }
        // A variant property's new value switches the instance to the set's matching component.
        if props_changed {
            self.pick_variant(id)?;
        }
        Ok(())
    }

    fn delete(&mut self, id: &str) -> Result<(), String> {
        let n = self.node(id)?.clone();
        if n.master.is_some() {
            return Err(format!("[{id}] is part of an instance; hide it (visible: false), or delete it in the component"));
        }
        // Instances of a deleted component become plain frames.
        for c in self.doc.subtree(id) {
            if self.doc.nodes.get(&c).is_some_and(|k| k.kind == Kind::Component) {
                let users: Vec<String> = self.doc.nodes.iter().filter(|(_, k)| k.component.as_deref() == Some(&c) && k.master.is_none()).map(|(i, _)| i.clone()).collect();
                for u in users {
                    if !self.doc.within(&u, id) {
                        self.detach(&u)?;
                    }
                }
            }
        }
        let gone = self.doc.subtree(id);
        // Comments on the deleted nodes stay where they were on the page; links and starts to them go.
        let (ax, ay) = self.doc.abs(id);
        let page = self.doc.page_of(id).map(|p| p.id.clone());
        let abs: BTreeMap<String, (f64, f64)> = gone.iter().map(|g| (g.clone(), self.doc.abs(g))).collect();
        for cm in &mut self.doc.comments {
            if let Some(nid) = cm.node.clone().filter(|nid| gone.contains(nid)) {
                let (nx, ny) = abs.get(&nid).copied().unwrap_or((ax, ay));
                cm.x += nx;
                cm.y += ny;
                cm.node = None;
                if let Some(p) = &page {
                    cm.page = p.clone();
                }
            }
        }
        for other in self.doc.nodes.values_mut() {
            other.links.retain(|l| !gone.contains(&l.to));
        }
        for p in &mut self.doc.pages {
            if p.start.as_ref().is_some_and(|s| gone.contains(s)) {
                p.start = None;
            }
        }
        for c in gone {
            self.doc.nodes.remove(&c);
            self.deleted.push(c);
        }
        self.remove_child(&n.parent, id);
        // An emptied group goes too.
        if let Some(p) = self.doc.nodes.get(&n.parent)
            && p.kind == Kind::Group
            && p.children.is_empty()
        {
            let pid = n.parent.clone();
            self.delete(&pid)?;
        }
        Ok(())
    }

    fn reparent(&mut self, id: &str, parent: &str, index: Option<usize>) -> Result<(), String> {
        let n = self.node(id)?.clone();
        if n.master.is_some() {
            return Err(format!("[{id}] is part of an instance and stays in it"));
        }
        self.check_parent(parent)?;
        if self.doc.within(parent, id) {
            return Err(format!("[{parent}] is inside [{id}]"));
        }
        if let Some(c) = self.doc.component_of(parent)
            && self.doc.subtree(id).iter().any(|k| self.doc.nodes.get(k).and_then(|k| k.component.as_deref()) == Some(&c))
        {
            return Err(format!("an instance of [{c}] can't go inside [{c}] itself"));
        }
        let (ax, ay) = self.doc.abs(id);
        let (px, py) = if self.doc.is_page(parent) { (0.0, 0.0) } else { self.doc.abs(parent) };
        let old_parent = n.parent.clone();
        self.remove_child(&old_parent, id);
        {
            let m = self.doc.nodes.get_mut(id).unwrap();
            m.parent = parent.to_string();
            m.x = ax - px;
            m.y = ay - py;
        }
        self.insert_child(parent, id, index);
        self.writes.push((id.to_string(), "parent".into()));
        if let Some(p) = self.doc.nodes.get(&old_parent)
            && p.kind == Kind::Group
            && p.children.is_empty()
        {
            self.delete(&old_parent)?;
        }
        Ok(())
    }

    fn group(&mut self, op: &Value) -> Result<(), String> {
        let ids = ids_of(op)?;
        let parent = self.node(&ids[0])?.parent.clone();
        for i in &ids {
            let n = self.node(i)?;
            if n.parent != parent {
                return Err("group needs nodes with the same parent".into());
            }
            if n.master.is_some() {
                return Err(format!("[{i}] is part of an instance"));
            }
        }
        let siblings = self.doc.children_of(&parent).to_vec();
        let mut ordered: Vec<String> = siblings.iter().filter(|c| ids.contains(c)).cloned().collect();
        let at = siblings.iter().position(|c| Some(c) == ordered.last()).map(|i| i + 1 - ordered.len());
        let gid = match s(op, "id") {
            Some(g) if model::valid_id(g) && !g.contains('.') && !self.doc.nodes.contains_key(g) => g.to_string(),
            Some(g) => return Err(format!("id [{g}] is taken or not valid")),
            None => self.new_id(Kind::Group),
        };
        let mut g = Node::new(Kind::Group, &parent);
        g.name = s(op, "name").unwrap_or("Group").to_string();
        g.children = ordered.clone();
        for c in &ordered {
            self.remove_child(&parent, c);
            self.doc.nodes.get_mut(c).unwrap().parent = gid.clone();
        }
        self.doc.nodes.insert(gid.clone(), g);
        self.insert_child(&parent, &gid, at);
        layout::fit_group(&mut self.doc, &gid);
        self.created.push(gid);
        ordered.clear();
        Ok(())
    }

    fn ungroup(&mut self, id: &str) -> Result<(), String> {
        let g = self.node(id)?.clone();
        if g.kind != Kind::Group {
            return Err(format!("[{id}] is a {}, not a group", g.kind.name()));
        }
        if g.master.is_some() {
            return Err(format!("[{id}] is part of an instance"));
        }
        let at = self.doc.children_of(&g.parent).iter().position(|c| c == id);
        self.remove_child(&g.parent, id);
        for (k, c) in g.children.iter().enumerate() {
            let n = self.doc.nodes.get_mut(c).unwrap();
            n.parent = g.parent.clone();
            if g.rotation == 0.0 {
                n.x += g.x;
                n.y += g.y;
            } else {
                // The child keeps where it shows: its centre turned with the group, and the group's turn added to its own.
                let (sn, cs) = g.rotation.to_radians().sin_cos();
                let (ux, uy) = (n.x + n.w / 2.0 - g.w / 2.0, n.y + n.h / 2.0 - g.h / 2.0);
                n.x = g.x + g.w / 2.0 + ux * cs - uy * sn - n.w / 2.0;
                n.y = g.y + g.h / 2.0 + ux * sn + uy * cs - n.h / 2.0;
                n.rotation = model::norm_angle(n.rotation + g.rotation);
            }
            self.insert_child(&g.parent, c, at.map(|a| a + k));
        }
        self.doc.nodes.remove(id);
        self.deleted.push(id.to_string());
        Ok(())
    }

    fn componentize(&mut self, id: &str, name: Option<&str>) -> Result<(), String> {
        let n = self.node(id)?.clone();
        if n.master.is_some() || self.doc.nodes.get(&n.parent).is_some_and(|p| p.master.is_some()) {
            return Err(format!("[{id}] is part of an instance; detach it first"));
        }
        match n.kind {
            Kind::Component => return Ok(()),
            Kind::Frame | Kind::Group => {}
            k => return Err(format!("[{id}] is a {}; components are made from frames and groups (group it first)", k.name())),
        }
        if let Some(c) = self.doc.component_of(&n.parent) {
            return Err(format!("[{id}] is inside component [{c}]; components can't nest (make an instance of one inside the other)"));
        }
        let m = self.doc.nodes.get_mut(id).unwrap();
        if m.kind == Kind::Group {
            m.clip = Some(false);
        }
        m.kind = Kind::Component;
        if let Some(nm) = name {
            m.name = nm.to_string();
        }
        self.writes.push((id.to_string(), "type".into()));
        Ok(())
    }

    fn instance(&mut self, op: &Value) -> Result<String, String> {
        let comp = s(op, "component").or_else(|| s(op, "of")).ok_or("instance needs \"component\": the component's id")?.to_string();
        let c = self.node(&comp)?.clone();
        if c.kind != Kind::Component {
            return Err(format!("[{comp}] is a {}, not a component (make one with the component op)", c.kind.name()));
        }
        let parent = s(op, "parent").map(String::from).unwrap_or_else(|| self.default_page());
        self.check_parent(&parent)?;
        if self.doc.within(&parent, &comp) {
            return Err(format!("an instance of [{comp}] can't go inside [{comp}] itself"));
        }
        let id = match s(op, "id") {
            Some(i) if model::valid_id(i) && !i.contains('.') && !self.doc.nodes.contains_key(i) && !self.doc.is_page(i) => i.to_string(),
            Some(i) => return Err(format!("id [{i}] is taken or not valid")),
            None => self.new_id(Kind::Instance),
        };
        let mut n = c.clone();
        n.kind = Kind::Instance;
        n.component = Some(comp.clone());
        n.parent = parent.clone();
        n.children = vec![];
        n.x = f(op, "x").unwrap_or(0.0);
        n.y = f(op, "y").unwrap_or(0.0);
        n.master = None;
        n.overrides = vec![];
        if let Some(nm) = s(op, "name") {
            n.name = nm.into();
        }
        self.doc.nodes.insert(id.clone(), n);
        let index = op.get("index").and_then(|i| i.as_u64()).map(|i| i as usize);
        self.insert_child(&parent, &id, index);
        self.created.push(id.clone());
        sync(&mut self.doc, &id);
        // Own fields given with the op (beyond x / y / name) are set like an update: size and the like are overrides.
        let mut own = Map::new();
        if let Some(o) = op.as_object() {
            for (k, v) in o {
                if PROPS.contains(&k.as_str()) && !["x", "y", "name"].contains(&k.as_str()) {
                    own.insert(k.clone(), v.clone());
                }
            }
        }
        if !own.is_empty() {
            self.update(&id, &Value::Object(own))?;
        }
        if let Some(ov) = op.get("overrides").and_then(|o| o.as_object()) {
            for (key, props) in ov {
                let target = match self.instance_child(&id, &comp, key) {
                    Err(_) if self.draft => continue,
                    t => t?,
                };
                self.update(&target, props)?;
            }
        }
        Ok(id)
    }

    /// An instance's child by its component node's id or name.
    fn instance_child(&self, inst: &str, comp: &str, key: &str) -> Result<String, String> {
        let direct = format!("{inst}.{key}");
        if self.doc.nodes.contains_key(&direct) {
            return Ok(direct);
        }
        if self.doc.nodes.get(key).is_some_and(|n| n.parent.starts_with(inst)) {
            return Ok(key.to_string());
        }
        let by_name: Vec<String> = self.doc.subtree(comp).into_iter().skip(1).filter(|m| self.doc.nodes[m].name == key).collect();
        match by_name.as_slice() {
            [one] => Ok(format!("{inst}.{one}")),
            [] => Err(format!("component [{comp}] has no node {key:?} (give its id or name)")),
            _ => Err(format!("component [{comp}] has several nodes named {key:?}; use the id")),
        }
    }

    fn detach(&mut self, id: &str) -> Result<(), String> {
        let n = self.node(id)?.clone();
        if n.kind != Kind::Instance {
            return Err(format!("[{id}] is a {}, not an instance", n.kind.name()));
        }
        if n.master.is_some() {
            return Err(format!("[{id}] is part of another instance; detach that one"));
        }
        let sub = self.doc.subtree(id);
        // One level down: what each mirror's main itself mirrors (a nested instance's children), else nothing.
        let next: Vec<(String, Option<String>)> = sub.iter().skip(1).map(|k| (k.clone(), self.doc.nodes[k].master.as_ref().and_then(|m| self.doc.nodes.get(m)).and_then(|m| m.master.clone()))).collect();
        for (k, m) in next {
            let node = self.doc.nodes.get_mut(&k).unwrap();
            if m.is_none() {
                node.overrides.clear();
            }
            node.master = m;
        }
        let r = self.doc.nodes.get_mut(id).unwrap();
        r.kind = Kind::Frame;
        r.component = None;
        r.overrides.clear();
        self.writes.push((id.to_string(), "type".into()));
        Ok(())
    }

    fn reset(&mut self, id: &str) -> Result<(), String> {
        let n = self.node(id)?;
        if n.master.is_none() && n.kind != Kind::Instance {
            return Err(format!("[{id}] isn't part of an instance"));
        }
        for k in self.doc.subtree(id) {
            self.doc.nodes.get_mut(&k).unwrap().overrides.clear();
            self.writes.push((k, "overrides".into()));
        }
        Ok(())
    }

    fn style(&mut self, op: &Value) -> Result<(), String> {
        let kind = s(op, "kind").unwrap_or(if op.get("font").is_some() { "text" } else { "color" });
        let id = s(op, "id").ok_or("style needs \"id\"")?;
        if !model::valid_id(id) || id.contains('.') {
            return Err(format!("style id {id:?}: letters, digits, - and _"));
        }
        let delete = op.get("delete").and_then(|d| d.as_bool()) == Some(true);
        match kind {
            "color" | "colour" => {
                if delete {
                    let v = self.doc.styles.colors.iter().find(|c| c.id == id).map(|c| c.value.clone()).ok_or_else(|| format!("no colour style {id}"))?;
                    let r = format!("@{id}");
                    for n in self.doc.nodes.values_mut() {
                        n.colors_mut(&mut |c| {
                            if *c == r {
                                *c = v.clone();
                            }
                        });
                    }
                    self.doc.styles.colors.retain(|c| c.id != id);
                    return Ok(());
                }
                let existing = self.doc.styles.colors.iter().position(|c| c.id == id);
                let value = s(op, "value").map(String::from).or_else(|| existing.map(|i| self.doc.styles.colors[i].value.clone())).ok_or("a colour style needs \"value\" (#RRGGBB or #RRGGBBAA)")?;
                if !model::valid_paint(&value) || value.starts_with('@') {
                    return Err(format!("{value:?} isn't a colour (#RRGGBB or #RRGGBBAA)"));
                }
                let name = s(op, "name").map(String::from).or_else(|| existing.map(|i| self.doc.styles.colors[i].name.clone())).unwrap_or_else(|| id.to_string());
                let st = ColorStyle { id: id.into(), name, value };
                match existing {
                    Some(i) => self.doc.styles.colors[i] = st,
                    None => self.doc.styles.colors.push(st),
                }
                Ok(())
            }
            "text" => {
                if delete {
                    let font = self.doc.styles.text.iter().find(|c| c.id == id).map(|c| c.font.clone()).ok_or_else(|| format!("no text style {id}"))?;
                    for n in self.doc.nodes.values_mut() {
                        if n.text_style.as_deref() == Some(id) {
                            n.font = Some(n.font.clone().unwrap_or_default().over(&font));
                            n.text_style = None;
                        }
                    }
                    self.doc.styles.text.retain(|c| c.id != id);
                    return Ok(());
                }
                let existing = self.doc.styles.text.iter().position(|c| c.id == id);
                let mut font = existing.map(|i| self.doc.styles.text[i].font.clone()).unwrap_or_default();
                if let Some(fv) = op.get("font") {
                    let given: model::Font = serde_json::from_value(fv.clone()).map_err(|e| format!("font: {e}"))?;
                    font = given.over(&font);
                }
                let name = s(op, "name").map(String::from).or_else(|| existing.map(|i| self.doc.styles.text[i].name.clone())).unwrap_or_else(|| id.to_string());
                let st = TextStyle { id: id.into(), name, font };
                match existing {
                    Some(i) => self.doc.styles.text[i] = st,
                    None => self.doc.styles.text.push(st),
                }
                // Texts using it get their new size.
                let users: Vec<String> = self.doc.nodes.iter().filter(|(_, n)| n.text_style.as_deref() == Some(id)).map(|(k, _)| k.clone()).collect();
                for u in users {
                    layout::fit_text(&mut self.doc, &u);
                }
                Ok(())
            }
            "effect" | "effects" => {
                if delete {
                    let fx = self.doc.styles.effects.iter().find(|c| c.id == id).map(|c| c.effects.clone()).ok_or_else(|| format!("no effect style {id}"))?;
                    for n in self.doc.nodes.values_mut() {
                        if n.effect_style.as_deref() == Some(id) {
                            if n.effects.is_empty() {
                                n.effects = fx.clone();
                            }
                            n.effect_style = None;
                        }
                    }
                    self.doc.styles.effects.retain(|c| c.id != id);
                    return Ok(());
                }
                let existing = self.doc.styles.effects.iter().position(|c| c.id == id);
                let effects = match op.get("effects") {
                    Some(v) => serde_json::from_value(list_of(v)).map_err(|e| format!("effects: {e}"))?,
                    None => existing.map(|i| self.doc.styles.effects[i].effects.clone()).ok_or("an effect style needs \"effects\"")?,
                };
                let name = s(op, "name").map(String::from).or_else(|| existing.map(|i| self.doc.styles.effects[i].name.clone())).unwrap_or_else(|| id.to_string());
                let st = EffectStyle { id: id.into(), name, effects };
                check_effects(&st.effects)?;
                match existing {
                    Some(i) => self.doc.styles.effects[i] = st,
                    None => self.doc.styles.effects.push(st),
                }
                Ok(())
            }
            "grid" | "grids" => {
                if delete {
                    let g = self.doc.styles.grids.iter().find(|c| c.id == id).map(|c| c.grids.clone()).ok_or_else(|| format!("no grid style {id}"))?;
                    for n in self.doc.nodes.values_mut() {
                        if n.grid_style.as_deref() == Some(id) {
                            if n.grids.is_empty() {
                                n.grids = g.clone();
                            }
                            n.grid_style = None;
                        }
                    }
                    self.doc.styles.grids.retain(|c| c.id != id);
                    return Ok(());
                }
                let existing = self.doc.styles.grids.iter().position(|c| c.id == id);
                let grids = match op.get("grids") {
                    Some(v) => serde_json::from_value(list_of(v)).map_err(|e| format!("grids: {e}"))?,
                    None => existing.map(|i| self.doc.styles.grids[i].grids.clone()).ok_or("a grid style needs \"grids\"")?,
                };
                let name = s(op, "name").map(String::from).or_else(|| existing.map(|i| self.doc.styles.grids[i].name.clone())).unwrap_or_else(|| id.to_string());
                let st = GridStyle { id: id.into(), name, grids };
                check_grids(&st.grids)?;
                match existing {
                    Some(i) => self.doc.styles.grids[i] = st,
                    None => self.doc.styles.grids.push(st),
                }
                Ok(())
            }
            k => Err(format!("style kind is color, text, effect or grid, not {k:?}")),
        }
    }

    fn page_op(&mut self, op: &Value) -> Result<(), String> {
        let id = s(op, "id").ok_or("page needs \"id\"")?;
        if op.get("delete").and_then(|d| d.as_bool()) == Some(true) {
            if self.doc.pages.len() == 1 {
                return Err("a design file keeps at least one page".into());
            }
            let p = self.doc.pages.iter().find(|p| p.id == id).ok_or_else(|| format!("no page {id}"))?.clone();
            for c in p.children {
                self.delete(&c)?;
            }
            self.doc.pages.retain(|p| p.id != id);
            if self.page.as_deref() == Some(id) {
                self.page = None;
            }
            return Ok(());
        }
        if !model::valid_id(id) || id.contains('.') {
            return Err(format!("page id {id:?}: letters, digits, - and _"));
        }
        if self.doc.nodes.contains_key(id) {
            return Err(format!("[{id}] is a node's id"));
        }
        let name = s(op, "name");
        if !self.doc.pages.iter().any(|p| p.id == id) {
            self.doc.pages.push(Page { id: id.into(), name: name.unwrap_or(id).into(), ..Default::default() });
        }
        let start = match op.get("start") {
            Some(Value::Null) => Some(None),
            Some(v) => {
                let st = v.as_str().ok_or("page start is a top-level frame's id (or null)")?;
                if self.doc.nodes.get(st).is_none_or(|n| n.parent != id) {
                    return Err(format!("page start [{st}] isn't a top-level node of page {id}"));
                }
                Some(Some(st.to_string()))
            }
            None => None,
        };
        let guides: Option<Vec<model::Guide>> = match op.get("guides") {
            Some(v) => Some(serde_json::from_value(list_of(v)).map_err(|e| format!("guides: {e}"))?),
            None => None,
        };
        for g in guides.iter().flatten() {
            one_of("guides.axis", &g.axis, &["x", "y"])?;
            if !g.at.is_finite() || g.at.abs() > model::MAX_COORD {
                return Err("guides.at is out of range".into());
            }
        }
        let background = match op.get("background") {
            Some(Value::Null) => Some(None),
            Some(v) => {
                let c = v.as_str().ok_or("page background is a colour like #F5F5F5 (or null)")?;
                if !c.starts_with('#') || !model::valid_paint(c) {
                    return Err(format!("page background {c:?}: #RRGGBB"));
                }
                Some(Some(c.to_string()))
            }
            None => None,
        };
        let p = self.doc.pages.iter_mut().find(|p| p.id == id).unwrap();
        if let Some(n) = name {
            p.name = n.into();
        }
        if let Some(b) = background {
            p.background = b;
        }
        if let Some(st) = start {
            p.start = st;
        }
        if let Some(g) = guides {
            p.guides = g;
        }
        Ok(())
    }
}

impl Work {
    fn fresh_id(&self, op: &Value, kind: Kind) -> Result<String, String> {
        match s(op, "id") {
            Some(g) if model::valid_id(g) && !g.contains('.') && !self.doc.nodes.contains_key(g) && !self.doc.is_page(g) => Ok(g.to_string()),
            Some(g) => Err(format!("id [{g}] is taken or not valid")),
            None => Ok(self.new_id(kind)),
        }
    }

    /// Wraps siblings in a new container of `kind` (a group, boolean or variant set), in the place of the top one.
    fn wrap_in(&mut self, ids: &[String], kind: Kind, gid: String, name: &str) -> Result<String, String> {
        let parent = self.node(&ids[0])?.parent.clone();
        for i in ids {
            let n = self.node(i)?;
            if n.parent != parent {
                return Err(format!("{} needs nodes with the same parent", kind.name()));
            }
            if n.master.is_some() {
                return Err(format!("[{i}] is part of an instance"));
            }
        }
        let siblings = self.doc.children_of(&parent).to_vec();
        let ordered: Vec<String> = siblings.iter().filter(|c| ids.contains(c)).cloned().collect();
        let at = siblings.iter().position(|c| Some(c) == ordered.last()).map(|i| i + 1 - ordered.len());
        let mut g = Node::new(kind, &parent);
        g.name = name.to_string();
        g.children = ordered.clone();
        for c in &ordered {
            self.remove_child(&parent, c);
            self.doc.nodes.get_mut(c).unwrap().parent = gid.clone();
        }
        self.doc.nodes.insert(gid.clone(), g);
        self.insert_child(&parent, &gid, at);
        layout::fit_group(&mut self.doc, &gid);
        self.created.push(gid.clone());
        Ok(gid)
    }

    fn boolean(&mut self, op: &Value) -> Result<(), String> {
        let ids = ids_of(op)?;
        let mode = s(op, "boolOp").or_else(|| s(op, "mode")).unwrap_or("union");
        one_of("boolOp", mode, BOOL_OPS)?;
        if ids.len() < 2 && self.doc.nodes.get(&ids[0]).is_none_or(|n| n.kind != Kind::Boolean) {
            return Err("boolean needs two or more shapes (ids)".into());
        }
        // An existing boolean given alone: change its operation.
        if ids.len() == 1 {
            return self.update(&ids[0], &json!({ "boolOp": mode }));
        }
        for i in &ids {
            let k = self.node(i)?.kind;
            if matches!(k, Kind::Text | Kind::Slice | Kind::Image) {
                return Err(format!("[{i}] is a {}; booleans combine shapes, vectors, groups and frames", k.name()));
            }
        }
        let gid = self.fresh_id(op, Kind::Boolean)?;
        let label = s(op, "name").map(String::from).unwrap_or_else(|| {
            let mut c = mode.chars();
            c.next().map(|f| f.to_ascii_uppercase().to_string() + c.as_str()).unwrap_or_default()
        });
        // The bottom operand's look becomes the result's.
        let bottom = self.doc.children_of(&self.node(&ids[0])?.parent).iter().find(|c| ids.contains(c)).cloned().unwrap();
        let look = self.node(&bottom)?.clone();
        let gid = self.wrap_in(&ids, Kind::Boolean, gid, &label)?;
        let g = self.doc.nodes.get_mut(&gid).unwrap();
        g.bool_op = Some(mode.to_string());
        g.fills = if look.fills.is_empty() { vec![Paint::solid("#D9D9D9")] } else { look.fills };
        g.strokes = look.strokes;
        g.effects = look.effects;
        // Too deep or too many edges to combine: the batch fails rather than the canvas hanging on it.
        vector::try_outline(&self.doc, &gid).map_err(|e| format!("can't combine these shapes: {e}"))?;
        Ok(())
    }

    /// Turns a shape, group or boolean into one vector with the same look.
    fn flatten(&mut self, id: &str) -> Result<(), String> {
        let n = self.node(id)?.clone();
        if n.master.is_some() || n.kind == Kind::Instance {
            return Err(format!("[{id}] is part of an instance; detach it first"));
        }
        if matches!(n.kind, Kind::Text | Kind::Slice | Kind::Image) {
            return Err(format!("[{id}] is a {}; flatten works on shapes, vectors, groups and booleans", n.kind.name()));
        }
        if matches!(n.kind, Kind::Component | Kind::Variants) {
            return Err(format!("[{id}] is a component; flatten one of its shapes, or detach an instance"));
        }
        // Everything flatten deletes must be in the outline: a frame's children, text, pictures and the like aren't.
        if n.kind.framelike() && !n.children.is_empty() {
            return Err(format!("[{id}] is a frame with layers inside; flatten its shapes (or a group or boolean of them) instead"));
        }
        for k in self.doc.subtree(id).into_iter().filter(|k| k != id) {
            let Some(d) = self.doc.nodes.get(&k) else { continue };
            if matches!(d.kind, Kind::Text | Kind::Image | Kind::Slice | Kind::Instance | Kind::Component | Kind::Variants) || (d.kind.framelike() && !d.children.is_empty()) {
                return Err(format!("[{id}] holds {} [{k}], which has no outline; flatten only shapes, vectors, groups and booleans of them", d.kind.name()));
            }
        }
        let paths = vector::try_outline(&self.doc, id).map_err(|e| format!("[{id}] can't be flattened: {e}"))?;
        let Some((bx, by, bw, bh)) = vector::bounds(&paths) else { return Err(format!("[{id}] has no outline to flatten")) };
        // A group takes its first child's look.
        let look = if n.kind == Kind::Group { n.children.first().and_then(|c| self.doc.nodes.get(c)).cloned().unwrap_or_else(|| n.clone()) } else { n.clone() };
        for c in n.children.clone() {
            for k in self.doc.subtree(&c) {
                self.doc.nodes.remove(&k);
                self.deleted.push(k);
            }
        }
        let m = self.doc.nodes.get_mut(id).unwrap();
        m.kind = Kind::Vector;
        m.paths = vector::translate(&paths, -bx, -by);
        (m.x, m.y) = model::reframe_turned(m.x, m.y, m.w, m.h, bx, by, bw, bh, m.rotation);
        m.w = bw;
        m.h = bh;
        m.children.clear();
        m.bool_op = None;
        m.layout = None;
        m.grids.clear();
        m.clip = None;
        m.radius = None;
        m.preset = None;
        m.fills = look.fills;
        m.strokes = look.strokes;
        m.effects = look.effects;
        if m.winding.is_none() && paths.len() > 1 {
            m.winding = Some("nonzero".into());
        }
        self.writes.push((id.to_string(), "type".into()));
        Ok(())
    }

    /// Scales a node and everything inside it (sizes, strokes, radii, effects, fonts, spacing), about `origin`
    /// (page coordinates; default its top-left).
    fn scale(&mut self, id: &str, k: f64, origin: Option<&Value>) -> Result<(), String> {
        let n = self.node(id)?.clone();
        if n.master.is_some() {
            return Err(format!("[{id}] is part of an instance"));
        }
        let (ax, ay) = self.doc.abs(id);
        let (ox, oy) = match origin.and_then(|o| o.as_array()) {
            Some(a) if a.len() == 2 => (a[0].as_f64().unwrap_or(ax), a[1].as_f64().unwrap_or(ay)),
            _ => (ax, ay),
        };
        for (i, c) in self.doc.subtree(id).into_iter().enumerate() {
            let m = self.doc.nodes.get_mut(&c).unwrap();
            if i == 0 {
                m.x += (ax - ox) * k - (ax - ox);
                m.y += (ay - oy) * k - (ay - oy);
            } else {
                m.x *= k;
                m.y *= k;
            }
            m.w *= k;
            m.h *= k;
            for st in &mut m.strokes {
                st.width *= k;
                for d in &mut st.dash {
                    *d *= k;
                }
            }
            if let Some(r) = &m.radius {
                m.radius = Some(model::Radius::Corners(r.corners().map(|v| v * k)));
            }
            for e in &mut m.effects {
                e.x *= k;
                e.y *= k;
                e.blur *= k;
                e.spread *= k;
            }
            for v in [&mut m.min_w, &mut m.max_w, &mut m.min_h, &mut m.max_h].into_iter().flatten() {
                *v *= k;
            }
            if let Some(l) = &mut m.layout {
                l.gap *= k;
                l.padding = l.padding.map(|p| p * k);
                if let Some(cg) = &mut l.cross_gap {
                    *cg *= k;
                }
            }
            let scale_font = |f: &mut model::Font| {
                for v in [&mut f.size, &mut f.line_height, &mut f.letter_spacing, &mut f.paragraph_spacing].into_iter().flatten() {
                    *v *= k;
                }
            };
            if m.kind == Kind::Text {
                let mut f = m.font.clone().unwrap_or_default();
                if f.size.is_none() {
                    f.size = Some(16.0);
                }
                scale_font(&mut f);
                m.font = Some(f);
            }
            for r in &mut m.runs {
                if let Some(f) = &mut r.font {
                    scale_font(f);
                }
            }
            m.paths = vector::scale(&m.paths, k, k);
            model::numbers_ok(m).map_err(|e| format!("[{c}]: {e}"))?;
            self.writes.push((c, "w".into()));
        }
        Ok(())
    }

    /// Combines components (same parent) into a variant set.
    fn variants(&mut self, op: &Value) -> Result<(), String> {
        let ids = ids_of(op)?;
        for i in &ids {
            let n = self.node(i)?;
            if n.kind != Kind::Component {
                return Err(format!("[{i}] is a {}; a variant set holds components (make it one first)", n.kind.name()));
            }
        }
        let gid = self.fresh_id(op, Kind::Variants)?;
        let name = s(op, "name").unwrap_or("Variants").to_string();
        let gid = self.wrap_in(&ids, Kind::Variants, gid, &name)?;
        // Names like "Size=sm, State=hover" become their variant values; others get Variant=<name>.
        for i in &ids {
            let m = self.doc.nodes.get_mut(i).unwrap();
            if m.variant.is_empty() {
                let parsed: BTreeMap<String, String> = m.name.split(',').filter_map(|kv| kv.split_once('=')).map(|(k, v)| (k.trim().to_string(), v.trim().to_string())).filter(|(k, v)| !k.is_empty() && !v.is_empty()).collect();
                m.variant = if parsed.is_empty() { BTreeMap::from([("Variant".to_string(), m.name.clone())]) } else { parsed };
            }
        }
        let g = self.doc.nodes.get_mut(&gid).unwrap();
        g.clip = Some(false);
        g.strokes = vec![model::Stroke { dash: vec![4.0, 3.0], ..model::Stroke::solid("#8B5CF6", 1.0) }];
        g.radius = Some(model::Radius::All(6.0));
        // Room around the members.
        let pad = 20.0;
        for c in g.children.clone() {
            let k = self.doc.nodes.get_mut(&c).unwrap();
            k.x += pad;
            k.y += pad;
        }
        let g = self.doc.nodes.get_mut(&gid).unwrap();
        g.x -= pad;
        g.y -= pad;
        g.w += pad * 2.0;
        g.h += pad * 2.0;
        Ok(())
    }

    /// Points an instance at another component, keeping the overrides whose nodes (by name) still exist.
    fn swap(&mut self, id: &str, comp: &str) -> Result<(), String> {
        let n = self.node(id)?.clone();
        if n.kind != Kind::Instance || n.master.is_some() {
            return Err(format!("[{id}] isn't an instance (swap works on an instance; nested ones swap through an instance property)"));
        }
        let c = self.node(comp)?;
        if c.kind != Kind::Component {
            return Err(format!("[{comp}] is a {}, not a component", c.kind.name()));
        }
        if self.doc.within(id, comp) {
            return Err(format!("an instance of [{comp}] can't go inside [{comp}] itself"));
        }
        if n.component.as_deref() == Some(comp) {
            return Ok(());
        }
        // Overrides by the main node's name.
        let mut kept: BTreeMap<String, Node> = BTreeMap::new();
        for k in self.doc.subtree(id).into_iter().skip(1) {
            let kn = &self.doc.nodes[&k];
            if kn.overrides.is_empty() {
                continue;
            }
            if let Some(mn) = kn.master.as_ref().and_then(|m| self.doc.nodes.get(m)) {
                kept.entry(mn.name.clone()).or_insert_with(|| kn.clone());
            }
        }
        let m = self.doc.nodes.get_mut(id).unwrap();
        m.component = Some(comp.to_string());
        // The old component's look overrides don't carry: size comes from the new one unless set on the instance.
        m.overrides.retain(|o| o == "w" || o == "h");
        sync(&mut self.doc, id);
        for k in self.doc.subtree(id).into_iter().skip(1) {
            let name = self.doc.nodes[&k].master.as_ref().and_then(|m| self.doc.nodes.get(m)).map(|m| m.name.clone());
            if let Some(old) = name.and_then(|nm| kept.get(&nm)).cloned() {
                let cur = self.doc.nodes[&k].clone();
                if cur.kind != old.kind {
                    continue;
                }
                let mut nn = keep(cur, &old, &old.overrides);
                nn.overrides = old.overrides.clone();
                self.doc.nodes.insert(k.clone(), nn);
            }
        }
        self.writes.push((id.to_string(), "component".into()));
        Ok(())
    }

    /// After an instance's props changed: a variant value switches it to the set's matching member.
    fn pick_variant(&mut self, id: &str) -> Result<(), String> {
        let n = self.node(id)?.clone();
        let Some(comp) = n.component.clone() else { return Ok(()) };
        let Some(c) = self.doc.nodes.get(&comp).cloned() else { return Ok(()) };
        let Some(set) = self.doc.nodes.get(&c.parent).filter(|p| p.kind == Kind::Variants).cloned() else { return Ok(()) };
        let mut want = c.variant.clone();
        let mut asked = false;
        for (k, v) in &n.props {
            if want.contains_key(k) {
                let v = v.as_str().map(String::from).unwrap_or_else(|| v.to_string());
                if want[k] != v {
                    asked = true;
                }
                want.insert(k.clone(), v);
            }
        }
        if !asked {
            return Ok(());
        }
        let hit = set.children.iter().find(|m| self.doc.nodes.get(*m).is_some_and(|mn| mn.kind == Kind::Component && mn.variant == want)).cloned();
        match hit {
            Some(m) => self.swap(id, &m),
            None => Err(format!("variant set [{}] has no member with {}", c.parent, want.iter().map(|(k, v)| format!("{k}={v}")).collect::<Vec<_>>().join(", "))),
        }
    }

    fn variable(&mut self, op: &Value) -> Result<(), String> {
        let cid = s(op, "collection").ok_or("variable needs \"collection\" (an id; created if new)")?;
        if !model::valid_id(cid) || cid.contains('.') {
            return Err(format!("collection id {cid:?}: letters, digits, - and _"));
        }
        if op.get("delete").and_then(|d| d.as_bool()) == Some(true) && op.get("var").is_none() {
            let col = self.doc.variables.iter().find(|c| c.id == cid).cloned().ok_or_else(|| format!("no variable collection {cid}"))?;
            for v in &col.vars {
                self.bake_var(&v.id);
            }
            self.doc.variables.retain(|c| c.id != cid);
            for n in self.doc.nodes.values_mut() {
                n.modes.remove(cid);
            }
            return Ok(());
        }
        if !self.doc.variables.iter().any(|c| c.id == cid) {
            self.doc.variables.push(Collection { id: cid.into(), name: s(op, "name").unwrap_or(cid).into(), modes: vec![model::Mode { id: "default".into(), name: "Default".into() }], vars: vec![] });
        }
        let ci = self.doc.variables.iter().position(|c| c.id == cid).unwrap();
        if let Some(nm) = s(op, "name") {
            self.doc.variables[ci].name = nm.into();
        }
        if let Some(ms) = op.get("modes").and_then(|m| m.as_array()) {
            let mut modes = Vec::new();
            for m in ms {
                let (id, name) = match m {
                    Value::String(n) => (n.to_lowercase().replace(' ', "-"), n.clone()),
                    Value::Object(o) => {
                        let id = o.get("id").and_then(|v| v.as_str()).ok_or("each mode needs an id")?.to_string();
                        let name = o.get("name").and_then(|v| v.as_str()).unwrap_or(&id).to_string();
                        (id, name)
                    }
                    _ => return Err("modes are names or {id, name}".into()),
                };
                if !model::valid_id(&id) {
                    return Err(format!("mode id {id:?}: letters, digits, - and _"));
                }
                modes.push(model::Mode { id, name });
            }
            if modes.is_empty() {
                return Err("a collection keeps at least one mode".into());
            }
            self.doc.variables[ci].modes = modes;
        }
        if let Some(v) = op.get("var") {
            let vid = v.get("id").and_then(|x| x.as_str()).ok_or("var needs \"id\"")?;
            if !model::valid_id(vid) || vid.contains('.') {
                return Err(format!("variable id {vid:?}: letters, digits, - and _"));
            }
            if v.get("delete").and_then(|d| d.as_bool()) == Some(true) || op.get("delete").and_then(|d| d.as_bool()) == Some(true) {
                self.bake_var(vid);
                self.doc.variables[ci].vars.retain(|x| x.id != vid);
                return Ok(());
            }
            if self.doc.variables.iter().enumerate().any(|(i, c)| i != ci && c.vars.iter().any(|x| x.id == vid)) {
                return Err(format!("variable {vid} is in another collection"));
            }
            let col = &mut self.doc.variables[ci];
            let pos = col.vars.iter().position(|x| x.id == vid);
            let mut var = pos.map(|i| col.vars[i].clone()).unwrap_or(model::Var { id: vid.into(), name: vid.into(), kind: "color".into(), values: BTreeMap::new() });
            if let Some(nm) = v.get("name").and_then(|x| x.as_str()) {
                var.name = nm.into();
            }
            if let Some(t) = v.get("type").and_then(|x| x.as_str()) {
                one_of("var.type", t, &["color", "number", "string", "boolean"])?;
                var.kind = t.into();
            }
            if let Some(vals) = v.get("values").and_then(|x| x.as_object()) {
                for (mode, val) in vals {
                    let mid = col.modes.iter().find(|m| m.id == *mode || m.name == *mode).map(|m| m.id.clone()).ok_or_else(|| format!("collection {cid} has no mode {mode:?}"))?;
                    if var.kind == "color" && !val.as_str().is_some_and(model::valid_paint) {
                        return Err(format!("{vid} is a colour variable: {val} isn't #RRGGBB, #RRGGBBAA, @style or $variable"));
                    }
                    var.values.insert(mid, val.clone());
                }
            }
            match pos {
                Some(i) => col.vars[i] = var,
                None => col.vars.push(var),
            }
            if let Some(v) = self.doc.var_cycle() {
                return Err(format!("variable {v} refers back to itself through its aliases"));
            }
        }
        Ok(())
    }

    /// A variable's value baked into every paint that used it, each node getting the value for the mode its frame
    /// chose; other variables aliasing it get its value for the same mode (else its first).
    fn bake_var(&mut self, vid: &str) {
        let r = format!("${vid}");
        let mut baked: Vec<(String, String)> = Vec::new();
        for (id, n) in &self.doc.nodes {
            let mut uses = false;
            n.clone().colors_mut(&mut |c| uses |= *c == r);
            if uses {
                baked.push((id.clone(), self.doc.color_at(Some(id), &r).unwrap_or_else(|| "#000000".into())));
            }
        }
        for (id, val) in baked {
            if let Some(n) = self.doc.nodes.get_mut(&id) {
                n.colors_mut(&mut |c| {
                    if *c == r {
                        *c = val.clone();
                    }
                });
            }
        }
        let Some((own, var)) = self.doc.variables.iter().find_map(|c| c.vars.iter().find(|v| v.id == vid).map(|v| (c.id.clone(), v.clone()))) else { return };
        let first = var.values.values().next().cloned();
        for c in &mut self.doc.variables {
            let same = c.id == own;
            for v in &mut c.vars {
                for (mode, val) in v.values.iter_mut() {
                    if val.as_str() == Some(r.as_str()) {
                        let by_mode = if same { var.values.get(mode).cloned() } else { None };
                        *val = by_mode.or_else(|| first.clone()).unwrap_or_else(|| Value::from("#000000"));
                    }
                }
            }
        }
    }

    fn comment(&mut self, op: &Value) -> Result<(), String> {
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
        let text = s(op, "text").map(|t| t.trim().to_string()).filter(|t| !t.is_empty());
        if let Some(t) = &text
            && t.chars().count() > 4000
        {
            return Err("a comment is at most 4,000 characters".into());
        }
        if let Some(rid) = s(op, "reply") {
            let t = text.ok_or("a reply needs \"text\"")?;
            let c = self.doc.comments.iter_mut().find(|c| c.id == rid).ok_or_else(|| format!("no comment thread {rid}; design_comments lists them"))?;
            c.thread.push(Message { by: self.by.clone(), text: t, at: now });
            if op.get("resolve").and_then(|r| r.as_bool()) == Some(true) {
                c.resolved = true;
            }
            return Ok(());
        }
        if let Some(id) = s(op, "id")
            && self.doc.comments.iter().any(|c| c.id == id)
        {
            if op.get("delete").and_then(|d| d.as_bool()) == Some(true) {
                self.doc.comments.retain(|c| c.id != id);
                return Ok(());
            }
            let c = self.doc.comments.iter_mut().find(|c| c.id == id).unwrap();
            if let Some(r) = op.get("resolve").and_then(|r| r.as_bool()) {
                c.resolved = r;
            }
            if let Some(t) = text {
                c.thread.push(Message { by: self.by.clone(), text: t, at: now });
            }
            return Ok(());
        }
        // A new thread.
        let t = text.ok_or("a new comment needs \"text\" (and node or x, y); reply with {reply: <thread id>, text}")?;
        let node = s(op, "node").map(|n| n.trim_matches(['[', ']']).to_string());
        if let Some(n) = &node {
            self.node(n)?;
        }
        let page = match (&node, s(op, "page")) {
            (Some(n), _) => self.doc.page_of(n).map(|p| p.id.clone()).ok_or("that node isn't on a page")?,
            (None, Some(p)) if self.doc.is_page(p) => p.to_string(),
            (None, Some(p)) => return Err(format!("no page {p}")),
            (None, None) => self.default_page(),
        };
        let (x, y) = (f(op, "x").unwrap_or(0.0), f(op, "y").unwrap_or(0.0));
        if x.abs() > model::MAX_COORD || y.abs() > model::MAX_COORD {
            return Err("comment x, y out of range".into());
        }
        let id = match s(op, "id") {
            Some(i) if model::valid_id(i) => i.to_string(),
            Some(i) => return Err(format!("comment id {i:?}: letters, digits, - and _")),
            None => {
                let mut k = self.doc.comments.len() + 1;
                while self.doc.comments.iter().any(|c| c.id == format!("c{k}")) {
                    k += 1;
                }
                format!("c{k}")
            }
        };
        self.doc.comments.push(Comment { id, page, node, x, y, resolved: false, thread: vec![Message { by: self.by.clone(), text: t, at: now }] });
        Ok(())
    }
}

const BOOL_OPS: &[&str] = &["union", "subtract", "intersect", "exclude"];
const BLENDS: &[&str] = &[
    "normal", "pass-through", "multiply", "screen", "overlay", "darken", "lighten", "color-dodge", "color-burn", "hard-light", "soft-light", "difference", "exclusion", "hue", "saturation",
    "color", "luminosity",
];

/// A v1 shorthand as its v2 field: `fill: "#fff"` → `fills: ["#fff"]`, `stroke` → `strokes`, `shadow` → `effects`.
fn canon(k: &str, v: &Value) -> (String, Value) {
    let Some((_, to)) = SHORTHANDS.iter().find(|(from, _)| *from == k) else { return (k.to_string(), v.clone()) };
    let v = match (k, v) {
        (_, Value::Null) => Value::Null,
        (_, Value::Array(a)) => Value::Array(a.clone()),
        ("shadow", Value::Object(o)) => {
            let mut o = o.clone();
            o.insert("type".into(), json!("drop-shadow"));
            o.entry("color").or_insert(json!("#00000033"));
            json!([o])
        }
        (_, v) => json!([v]),
    };
    (to.to_string(), v)
}

/// One item or a list, as a list.
fn list_of(v: &Value) -> Value {
    match v {
        Value::Array(_) => v.clone(),
        Value::Null => json!([]),
        v => json!([v]),
    }
}

fn check_paint(what: &str, p: &Paint) -> Result<(), String> {
    one_of(&format!("{what}.type"), &p.kind, &["solid", "linear", "radial", "angular", "image"])?;
    for c in p.colors() {
        if !model::valid_paint(c) {
            return Err(format!("{what} colour {c:?}: #RRGGBB / #RRGGBBAA, @style or $variable"));
        }
    }
    match p.kind.as_str() {
        "solid" if p.color.is_none() => return Err(format!("{what}: a solid paint needs \"color\"")),
        "linear" | "radial" | "angular" if p.stops.len() < 2 => return Err(format!("{what}: a gradient needs two or more stops [{{at, color}}]")),
        "image" if p.src.is_none() => return Err(format!("{what}: an image paint needs \"src\" (a project image)")),
        _ => {}
    }
    if let Some(src) = &p.src
        && !model::safe_src(src)
    {
        return Err(format!("{what}.src {src:?}: a path inside the project, like design/assets/photo.png"));
    }
    if let Some(fit) = &p.fit {
        one_of(&format!("{what}.fit"), fit, &["fill", "fit", "crop", "tile"])?;
    }
    if let Some(b) = &p.blend {
        one_of(&format!("{what}.blend"), b, BLENDS)?;
    }
    if !(0.0..=1.0).contains(&p.opacity) {
        return Err(format!("{what}.opacity is between 0 and 1"));
    }
    Ok(())
}

fn check_effects(fx: &[model::Effect]) -> Result<(), String> {
    for e in fx {
        one_of("effects.type", &e.kind, &["drop-shadow", "inner-shadow", "layer-blur", "background-blur"])?;
        if let Some(c) = &e.color
            && !model::valid_paint(c)
        {
            return Err(format!("effects.color {c:?}: #RRGGBB / #RRGGBBAA, @style or $variable"));
        }
        if e.blur < 0.0 {
            return Err("effects.blur can't be negative".into());
        }
    }
    Ok(())
}

fn check_grids(gs: &[model::Grid]) -> Result<(), String> {
    for g in gs {
        one_of("grids.type", &g.kind, &["columns", "rows", "grid"])?;
        if let Some(a) = &g.align {
            one_of("grids.align", a, &["stretch", "start", "center", "end"])?;
        }
    }
    model::grids_ok(gs)
}

fn ids_of(op: &Value) -> Result<Vec<String>, String> {
    if let Some(a) = op.get("ids").and_then(|i| i.as_array()) {
        let v: Vec<String> = a.iter().filter_map(|x| x.as_str().map(|s| s.trim_matches(['[', ']']).to_string())).collect();
        if v.is_empty() {
            return Err("\"ids\" is empty".into());
        }
        return Ok(v);
    }
    s(op, "id").map(|i| vec![i.trim_matches(['[', ']']).to_string()]).ok_or_else(|| "this op needs \"id\" (or \"ids\")".into())
}

fn default_name(kind: Kind, spec: &Value) -> String {
    if let Some(n) = s(spec, "name") {
        return n.to_string();
    }
    match kind {
        Kind::Text => s(spec, "text").map(|t| t.lines().next().unwrap_or("").chars().take(40).collect::<String>()).filter(|t| !t.trim().is_empty()).unwrap_or_else(|| "Text".into()),
        Kind::Frame => s(spec, "preset").and_then(|p| model::PRESETS.iter().find(|x| x.0 == p)).map(|p| p.1.to_string()).unwrap_or_else(|| "Frame".into()),
        Kind::Rect => "Rectangle".into(),
        Kind::Ellipse => "Ellipse".into(),
        Kind::Line => "Line".into(),
        Kind::Image => "Image".into(),
        Kind::Group => "Group".into(),
        Kind::Component => "Component".into(),
        Kind::Instance => "Instance".into(),
        Kind::Vector => "Vector".into(),
        Kind::Boolean => "Boolean".into(),
        Kind::Slice => "Slice".into(),
        Kind::Variants => "Variants".into(),
    }
}

/// `n` with `props` merged in (objects merge field by field, `null` removes), checked.
pub fn merge(n: &Node, props: &Value) -> Result<Node, String> {
    let mut v = serde_json::to_value(n).map_err(|e| e.to_string())?;
    let o = v.as_object_mut().unwrap();
    for (k, val) in props.as_object().into_iter().flatten() {
        if val.is_null() {
            o.remove(k);
            continue;
        }
        let val = normalize(k, val)?;
        match (OBJECTS.contains(&k.as_str()), o.get_mut(k), &val) {
            (true, Some(Value::Object(cur)), Value::Object(new)) => {
                for (kk, vv) in new {
                    if vv.is_null() {
                        cur.remove(kk);
                    } else {
                        cur.insert(kk.clone(), vv.clone());
                    }
                }
            }
            _ => {
                o.insert(k.clone(), val);
            }
        }
    }
    let m: Node = serde_json::from_value(v).map_err(|e| format!("{e}"))?;
    validate(&m)?;
    Ok(m)
}

/// Friendly input forms: a stroke as a colour, padding as a number, sizing as one word.
fn normalize(k: &str, v: &Value) -> Result<Value, String> {
    Ok(match (k, v) {
        ("fills" | "strokes" | "effects" | "grids" | "runs" | "links" | "exports" | "paths", v) if !v.is_array() => list_of(v),
        ("sizing", Value::String(w)) => json!({ "w": w, "h": w }),
        ("rotation", Value::Number(a)) => json!(model::norm_angle(a.as_f64().unwrap_or(0.0))),
        ("layout", Value::String(d)) => json!({ "dir": d }),
        ("layout", Value::Object(o)) => {
            let mut o = o.clone();
            if let Some(p) = o.get("padding") {
                let p = model::padding_of(p).ok_or("layout.padding is a number, [v, h] or [top, right, bottom, left]")?;
                o.insert("padding".into(), json!(p));
            }
            if let Some(d) = o.get("dir").and_then(|d| d.as_str()) {
                let d = match d {
                    "horizontal" | "row" | "h" => "row",
                    "vertical" | "column" | "col" | "v" => "column",
                    d => return Err(format!("layout.dir is row or column, not {d:?}")),
                };
                o.insert("dir".into(), json!(d));
            }
            Value::Object(o)
        }
        ("font", Value::String(fam)) => json!({ "family": fam }),
        _ => v.clone(),
    })
}

fn one_of(what: &str, v: &str, allowed: &[&str]) -> Result<(), String> {
    if allowed.contains(&v) { Ok(()) } else { Err(format!("{what} is one of {}, not {v:?}", allowed.join(", "))) }
}

fn validate(n: &Node) -> Result<(), String> {
    for (what, v) in [("x", n.x), ("y", n.y), ("w", n.w), ("h", n.h), ("opacity", n.opacity)] {
        if !v.is_finite() || v.abs() > 1e7 {
            return Err(format!("{what} must be a number"));
        }
    }
    if n.w < 0.0 || n.h < 0.0 {
        return Err("w and h can't be negative (use flip for a line going up)".into());
    }
    if !(0.0..=1.0).contains(&n.opacity) {
        return Err("opacity is between 0 and 1".into());
    }
    for p in &n.fills {
        check_paint("fills", p)?;
    }
    for st in &n.strokes {
        check_paint("strokes", &st.paint)?;
        one_of("strokes.align", &st.align, &["inside", "center", "outside"])?;
        if let Some(c) = &st.cap {
            one_of("strokes.cap", c, &["butt", "round", "square"])?;
        }
        if let Some(j) = &st.join {
            one_of("strokes.join", j, &["miter", "round", "bevel"])?;
        }
        if st.width < 0.0 || st.dash.iter().any(|d| *d < 0.0) {
            return Err("strokes width and dash can't be negative".into());
        }
    }
    check_effects(&n.effects)?;
    check_grids(&n.grids)?;
    if let Some(b) = &n.blend {
        one_of("blend", b, BLENDS)?;
    }
    if n.smoothing.is_some_and(|s| !(0.0..=1.0).contains(&s)) {
        return Err("smoothing is between 0 and 1".into());
    }
    for (a, b, what) in [(n.min_w, n.max_w, "minW/maxW"), (n.min_h, n.max_h, "minH/maxH")] {
        if a.is_some_and(|v| v < 0.0) || b.is_some_and(|v| v < 0.0) {
            return Err(format!("{what} can't be negative"));
        }
        if let (Some(a), Some(b)) = (a, b)
            && a > b
        {
            return Err(format!("{what}: the minimum is above the maximum"));
        }
    }
    if let Some(w) = &n.winding {
        one_of("winding", w, &["nonzero", "evenodd"])?;
    }
    if let Some(b) = &n.bool_op {
        if n.kind != Kind::Boolean {
            return Err("boolOp is for boolean nodes (make one with the boolean op)".into());
        }
        one_of("boolOp", b, BOOL_OPS)?;
    }
    if !n.paths.is_empty() && n.kind != Kind::Vector {
        return Err(format!("paths are for vector nodes, not a {}", n.kind.name()));
    }
    if let Some(l) = &n.list {
        one_of("list", l, &["none", "bullet", "number"])?;
    }
    if let Some(f) = &n.font {
        if let Some(d) = &f.decoration {
            one_of("font.decoration", d, &["none", "underline", "strikethrough"])?;
        }
        if let Some(c) = &f.case {
            one_of("font.case", c, &["none", "upper", "lower", "title"])?;
        }
    }
    if !n.runs.is_empty() {
        if n.kind != Kind::Text {
            return Err("runs are for text nodes".into());
        }
        let len = n.text.as_deref().map(|t| t.chars().count()).unwrap_or(0);
        for r in &n.runs {
            if r.start >= r.end || r.end > len {
                return Err(format!("runs: {}..{} isn't a range inside the text ({len} characters)", r.start, r.end));
            }
            for p in r.fills.iter().flatten() {
                check_paint("runs.fills", p)?;
            }
        }
    }
    for l in &n.links {
        one_of("links.trigger", &l.trigger, &["click", "hover", "drag"])?;
        one_of("links.transition", &l.transition, &["instant", "dissolve", "slide-left", "slide-right", "slide-up", "slide-down", "push-left", "push-right"])?;
        if let Some(e) = &l.easing {
            one_of("links.easing", e, &["ease-out", "ease-in", "ease-in-out", "linear", "spring"])?;
        }
        if l.duration < 0.0 {
            return Err("links.duration can't be negative".into());
        }
    }
    for e in &n.exports {
        one_of("exports.format", &e.format, &["png", "jpg", "svg", "pdf"])?;
        if !(0.1..=8.0).contains(&e.scale) {
            return Err("exports.scale is 0.1 to 8".into());
        }
    }
    for k in n.bind.keys() {
        one_of("bind", k, &["text", "visible", "component"])?;
    }
    if let Some(l) = &n.layout {
        if !n.kind.framelike() {
            return Err(format!("auto-layout is for frames, components and instances, not a {}", n.kind.name()));
        }
        one_of("layout.align", &l.align, &["start", "center", "end", "stretch"])?;
        one_of("layout.justify", &l.justify, &["start", "center", "end", "between", "space-between"])?;
    }
    if let Some(sz) = &n.sizing {
        one_of("sizing.w", &sz.w, &["fixed", "hug", "fill"])?;
        one_of("sizing.h", &sz.h, &["fixed", "hug", "fill"])?;
    }
    if let Some(c) = &n.constraints {
        one_of("constraints.h", &c.h, &["left", "right", "center", "stretch", "scale", "left-right"])?;
        one_of("constraints.v", &c.v, &["top", "bottom", "center", "stretch", "scale", "top-bottom"])?;
    }
    if let Some(t) = &n.text_size {
        one_of("textSize", t, &["auto-width", "auto-height", "fixed"])?;
    }
    if let Some(t) = &n.fit {
        one_of("fit", t, &["cover", "contain", "stretch"])?;
    }
    if let Some(a) = n.font.as_ref().and_then(|f| f.align.as_deref()) {
        one_of("font.align", a, &["left", "center", "right", "justify"])?;
    }
    if let Some(src) = &n.src
        && !model::safe_src(src)
    {
        return Err(format!("src {src:?}: a path inside the project, like design/assets/photo.png"));
    }
    if n.text.is_some() && n.kind != Kind::Text {
        return Err(format!("text is for text nodes, not a {}", n.kind.name()));
    }
    Ok(())
}

// ---- instances ----

/// Re-syncs every instance with its component until nothing changes (nested instances take a pass per level).
pub fn sync_all(doc: &mut Doc) {
    for _ in 0..6 {
        let before = doc.nodes.clone();
        let roots: Vec<String> = doc.nodes.iter().filter(|(_, n)| n.kind == Kind::Instance && n.master.is_none()).map(|(k, _)| k.clone()).collect();
        for r in roots {
            sync(doc, &r);
        }
        if doc.nodes == before {
            break;
        }
    }
}

fn prop(n: &Node, k: &str) -> Value {
    serde_json::to_value(n).ok().and_then(|v| v.get(k).cloned()).unwrap_or(Value::Null)
}

/// `to` with the listed fields taken from `from`.
fn keep(to: Node, from: &Node, keys: &[String]) -> Node {
    if keys.is_empty() {
        return to;
    }
    let mut v = serde_json::to_value(&to).unwrap();
    let o = v.as_object_mut().unwrap();
    for k in keys {
        match prop(from, k) {
            Value::Null => {
                o.remove(k);
            }
            x => {
                o.insert(k.clone(), x);
            }
        }
    }
    serde_json::from_value(v).unwrap_or(to)
}

/// Makes instance `id`'s children a copy of its component's, keeping what is overridden.
pub fn sync(doc: &mut Doc, id: &str) {
    let Some(inst) = doc.nodes.get(id).cloned() else { return };
    let Some(comp_id) = inst.component.clone() else { return };
    let Some(comp) = doc.nodes.get(&comp_id).cloned() else { return };
    if comp.kind != Kind::Component || doc.within(id, &comp_id) {
        return;
    }
    let mirror = |m: &str| format!("{id}.{m}");
    let mut want: BTreeMap<String, Node> = BTreeMap::new();
    // The root: the component's look, the instance's own place and what it overrides.
    let mut root = comp.clone();
    root.kind = Kind::Instance;
    root.component = Some(comp_id.clone());
    root.master = None;
    root.children = comp.children.iter().map(|c| mirror(c)).collect();
    root.overrides = inst.overrides.clone();
    let own: Vec<String> = INSTANCE_OWN.iter().map(|s| s.to_string()).chain(["parent".to_string()]).collect();
    let mut root = keep(root, &inst, &own);
    if inst.name.is_empty() {
        root.name = comp.name.clone();
    }
    root = keep(root, &inst, &inst.overrides);
    want.insert(id.to_string(), root);
    for m in doc.subtree(&comp_id).into_iter().skip(1) {
        let mn = &doc.nodes[&m];
        let mid = mirror(&m);
        let mut n = mn.clone();
        n.parent = if mn.parent == comp_id { id.to_string() } else { mirror(&mn.parent) };
        n.children = mn.children.iter().map(|c| mirror(c)).collect();
        n.master = Some(m.clone());
        n.overrides = vec![];
        if let Some(cur) = doc.nodes.get(&mid) {
            n.overrides = cur.overrides.clone();
            let mut keys = cur.overrides.clone();
            // A text whose words or font are its own keeps its own box (estimated, then measured by the panel).
            if cur.kind == Kind::Text && keys.iter().any(|k| TEXT_KEYS.contains(&k.as_str())) {
                keys.extend(["w".to_string(), "h".to_string(), "textSize".to_string()]);
            }
            n = keep(n, cur, &keys);
        }
        want.insert(mid, n);
    }
    // Component properties: the instance's values (else the defaults) drive the bound nodes.
    let defs = prop_defs(doc, &comp_id);
    let value = |name: &str| -> Option<Value> { inst.props.get(name).cloned().or_else(|| defs.get(name).and_then(|d| d.get("default").cloned())) };
    let mut bound_texts = Vec::new();
    let mut swaps: Vec<(String, String)> = Vec::new();
    for (mid, n) in want.iter_mut() {
        if n.bind.is_empty() || mid == id {
            continue;
        }
        if let Some(v) = n.bind.get("text").and_then(|p| value(p)).filter(|_| !n.overrides.iter().any(|o| o == "text")) {
            let t = v.as_str().map(String::from).unwrap_or_else(|| v.to_string());
            if n.kind == Kind::Text && n.text.as_deref() != Some(&t) {
                n.text = Some(t);
                n.runs.clear();
                bound_texts.push(mid.clone());
            }
        }
        if let Some(v) = n.bind.get("visible").and_then(|p| value(p)).filter(|_| !n.overrides.iter().any(|o| o == "visible")) {
            n.visible = v.as_bool().unwrap_or(v.as_str() != Some("false"));
        }
        if let Some(c) = n.bind.get("component").and_then(|p| value(p)).and_then(|v| v.as_str().map(String::from))
            && n.kind == Kind::Instance
            && n.component.as_deref() != Some(&c)
            && doc.nodes.get(&c).is_some_and(|k| k.kind == Kind::Component)
            && !doc.within(&c, &comp_id)
        {
            swaps.push((mid.clone(), c));
        }
    }
    // An instance-swap property: the nested instance mirrors the chosen component instead.
    for (mid, c) in swaps {
        let prefix = format!("{mid}.");
        want.retain(|k, _| !k.starts_with(&prefix));
        let src = doc.nodes[&c].clone();
        let nested = want.get_mut(&mid).unwrap();
        let (keep_x, keep_y, keep_w, keep_h) = (nested.x, nested.y, nested.w, nested.h);
        let mut look = src.clone();
        look.kind = Kind::Instance;
        look.component = Some(c.clone());
        look.parent = nested.parent.clone();
        look.master = nested.master.clone();
        look.overrides = nested.overrides.clone();
        look.bind = nested.bind.clone();
        look.name = nested.name.clone();
        look.visible = nested.visible;
        look.opacity = nested.opacity;
        look.variant.clear();
        look.props.clear();
        look.children = src.children.iter().map(|k| format!("{mid}.{k}")).collect();
        (look.x, look.y) = (keep_x, keep_y);
        if nested.overrides.iter().any(|o| o == "w" || o == "h") {
            (look.w, look.h) = (keep_w, keep_h);
        }
        *nested = look;
        for k in doc.subtree(&c).into_iter().skip(1) {
            let kn = &doc.nodes[&k];
            let kid = format!("{mid}.{k}");
            let mut m = kn.clone();
            m.parent = if kn.parent == c { mid.clone() } else { format!("{mid}.{}", kn.parent) };
            m.children = kn.children.iter().map(|x| format!("{mid}.{x}")).collect();
            m.master = Some(k.clone());
            m.overrides = vec![];
            if let Some(cur) = doc.nodes.get(&kid).filter(|cur| cur.master.as_deref() == Some(&k)) {
                m.overrides = cur.overrides.clone();
                m = keep(m, cur, &cur.overrides);
            }
            want.insert(kid, m);
        }
    }
    let old: Vec<String> = doc.subtree(id);
    for o in old {
        if !want.contains_key(&o) {
            doc.nodes.remove(&o);
        }
    }
    for (k, n) in want {
        doc.nodes.insert(k, n);
    }
    for t in bound_texts {
        layout::fit_text(doc, &t);
    }
}

/// A component's property definitions: its own over its variant set's.
pub fn prop_defs(doc: &Doc, comp: &str) -> BTreeMap<String, Value> {
    let Some(c) = doc.nodes.get(comp) else { return BTreeMap::new() };
    let mut out = doc.nodes.get(&c.parent).filter(|p| p.kind == Kind::Variants).map(|p| p.props.clone()).unwrap_or_default();
    out.extend(c.props.clone());
    out
}

/// The components of a document: (id, name, instance count).
pub fn components(doc: &Doc) -> Vec<(String, String, usize)> {
    doc.nodes
        .iter()
        .filter(|(_, n)| n.kind == Kind::Component)
        .map(|(id, n)| (id.clone(), n.name.clone(), doc.nodes.values().filter(|k| k.master.is_none() && k.component.as_deref() == Some(id)).count()))
        .collect()
}
