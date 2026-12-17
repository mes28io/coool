//! Operations on a design document (APP_SPEC "Design panel"): the same for the person and for agents. A batch is
//! applied to a copy; only when every op succeeded does it replace the document, laid out and with every instance
//! synced to its component, as one undo step ([`Step`]).

use super::layout;
use super::model::{self, ColorStyle, Doc, Kind, Node, Page, Styles, TextStyle};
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
}

impl Change {
    pub fn is_empty(&self) -> bool {
        self.nodes.is_empty() && self.pages.is_none() && self.styles.is_none()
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
    "name", "x", "y", "w", "h", "visible", "locked", "opacity", "fill", "stroke", "radius", "shadow", "clip", "constraints", "sizing", "absolute", "layout", "text", "font",
    "textStyle", "textSize", "src", "fit", "flip", "preset",
];
/// An instance's own fields: never overrides, never taken from its component.
const INSTANCE_OWN: &[&str] = &["name", "x", "y", "visible", "locked", "constraints", "absolute", "sizing"];
/// What decides a text's box.
const TEXT_KEYS: &[&str] = &["text", "font", "textStyle", "textSize"];
/// Merged rather than replaced by `update`.
const OBJECTS: &[&str] = &["stroke", "shadow", "constraints", "sizing", "layout", "font"];

/// Applies `ops` to a copy of `doc`. `page`: where top-level creations go when an op names no parent.
pub fn apply(doc: &Doc, ops: &[Value], page: Option<&str>) -> Result<Applied, String> {
    if ops.is_empty() {
        return Err("no ops given".into());
    }
    if ops.len() > 5000 {
        return Err("at most 5000 ops in one batch".into());
    }
    let mut w = Work { doc: doc.clone(), created: Vec::new(), deleted: Vec::new(), writes: Vec::new(), page: page.filter(|p| doc.is_page(p)).map(String::from) };
    for (i, op) in ops.iter().enumerate() {
        w.op(op).map_err(|e| format!("op {} ({}) failed: {e}. Nothing was changed.", i + 1, op["op"].as_str().unwrap_or("?")))?;
    }
    finish(&mut w.doc);
    w.doc.check().map_err(|e| format!("the result would be broken ({e}). Nothing was changed."))?;
    let (before, after) = diff(doc, &w.doc);
    let deleted = w.deleted.into_iter().filter(|d| !w.doc.nodes.contains_key(d)).collect();
    let created = w.created.into_iter().filter(|c| w.doc.nodes.contains_key(c)).collect();
    Ok(Applied { doc: w.doc, before, after, created, deleted, writes: w.writes })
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
        let kind = s(op, "op").ok_or("each op needs \"op\": create, update, delete, move, reparent, group, ungroup, component, instance, detach, reset, style or page")?;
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
                n.fill = Some("#FFFFFF".into());
            }
            Kind::Rect | Kind::Ellipse => {
                n.w = 100.0;
                n.h = 100.0;
                n.fill = Some("#D9D9D9".into());
            }
            Kind::Line => {
                n.w = 100.0;
                n.stroke = Some(model::Stroke { color: "#000000".into(), width: 1.0 });
            }
            Kind::Text => {
                n.fill = Some("#111111".into());
                n.text = Some("Text".into());
            }
            Kind::Image => {
                n.w = 100.0;
                n.h = 100.0;
            }
            _ => {}
        }
        n.name = default_name(kind, spec);
        let mut props = Map::new();
        if let Some(o) = spec.as_object() {
            for (k, v) in o {
                if PROPS.contains(&k.as_str()) {
                    props.insert(k.clone(), v.clone());
                }
            }
        }
        if let Some(p) = s(spec, "preset") {
            let (pw, ph) = model::preset(p).ok_or_else(|| format!("unknown preset {p:?}; one of {}", model::PRESETS.iter().map(|p| p.0).collect::<Vec<_>>().join(", ")))?;
            props.entry("w").or_insert(json!(pw));
            props.entry("h").or_insert(json!(ph));
        }
        let n = merge(&n, &Value::Object(props))?;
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
                self.create(k, &id, None)?;
            }
            if kind == Kind::Group {
                layout::fit_group(&mut self.doc, &id);
            }
        }
        if kind == Kind::Group && self.doc.nodes[&id].children.is_empty() {
            return Err("a group needs children (or use a frame)".into());
        }
        Ok(id)
    }

    fn update(&mut self, id: &str, props: &Value) -> Result<(), String> {
        let n = self.node(id)?.clone();
        let o = props.as_object().ok_or("update needs fields")?;
        let mut set = Map::new();
        for (k, v) in o {
            match k.as_str() {
                "op" | "id" | "ids" => {}
                "type" => return Err("a node's type can't change (delete and create, or use component / detach)".into()),
                "parent" | "index" => return Err("use reparent to move a node to another parent".into()),
                "children" => return Err("children change with create, delete and reparent".into()),
                "component" | "master" | "overrides" => return Err(format!("{k} is kept by coool (use instance, detach or reset)")),
                k if PROPS.contains(&k) => {
                    set.insert(k.to_string(), v.clone());
                }
                k => return Err(format!("unknown field {k:?}; fields: {}", PROPS.join(", "))),
            }
        }
        if set.is_empty() {
            return Ok(());
        }
        if let Some(p) = set.get("preset").and_then(|p| p.as_str()) {
            let (pw, ph) = model::preset(p).ok_or_else(|| format!("unknown preset {p:?}"))?;
            set.entry("w").or_insert(json!(pw));
            set.entry("h").or_insert(json!(ph));
        }
        let mut m = merge(&n, &Value::Object(set.clone()))?;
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
        if ["text", "font", "textStyle", "textSize", "w"].iter().any(|k| set.contains_key(*k)) {
            layout::fit_text(&mut self.doc, id);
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
        for c in self.doc.subtree(id) {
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
            n.x += g.x;
            n.y += g.y;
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
                let target = self.instance_child(&id, &comp, key)?;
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
                        if n.fill.as_deref() == Some(&r) {
                            n.fill = Some(v.clone());
                        }
                        if let Some(st) = n.stroke.as_mut().filter(|st| st.color == r) {
                            st.color = v.clone();
                        }
                        if let Some(sh) = n.shadow.as_mut().filter(|sh| sh.color == r) {
                            sh.color = v.clone();
                        }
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
            k => Err(format!("style kind is color or text, not {k:?}")),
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
        match self.doc.pages.iter_mut().find(|p| p.id == id) {
            Some(p) => {
                if let Some(n) = name {
                    p.name = n.into();
                }
            }
            None => self.doc.pages.push(Page { id: id.into(), name: name.unwrap_or(id).into(), children: vec![] }),
        }
        Ok(())
    }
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
        ("stroke", Value::String(c)) => json!({ "color": c, "width": 1 }),
        ("sizing", Value::String(w)) => json!({ "w": w, "h": w }),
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
    for (what, p) in [("fill", n.fill.as_deref()), ("stroke.color", n.stroke.as_ref().map(|s| s.color.as_str())), ("shadow.color", n.shadow.as_ref().map(|s| s.color.as_str()))] {
        if let Some(p) = p
            && !model::valid_paint(p)
        {
            return Err(format!("{what} {p:?}: a colour #RRGGBB / #RRGGBBAA, or @style"));
        }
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
        && (src.contains("..") || src.starts_with('/') || src.contains("://"))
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
    let old: Vec<String> = doc.subtree(id);
    for o in old {
        if !want.contains_key(&o) {
            doc.nodes.remove(&o);
        }
    }
    for (k, n) in want {
        doc.nodes.insert(k, n);
    }
}

/// The components of a document: (id, name, instance count).
pub fn components(doc: &Doc) -> Vec<(String, String, usize)> {
    doc.nodes
        .iter()
        .filter(|(_, n)| n.kind == Kind::Component)
        .map(|(id, n)| (id.clone(), n.name.clone(), doc.nodes.values().filter(|k| k.master.is_none() && k.component.as_deref() == Some(id)).count()))
        .collect()
}
