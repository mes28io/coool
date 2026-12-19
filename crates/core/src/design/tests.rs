use super::model::*;
use super::ops::*;
use super::*;
use serde_json::json;
use std::collections::BTreeMap;

fn run(doc: &Doc, ops: serde_json::Value) -> Applied {
    apply(doc, ops.as_array().unwrap(), None).unwrap_or_else(|e| panic!("{e}"))
}

/// A phone frame with a column auto-layout, a title and a button component with two instances.
fn sample() -> Doc {
    let d = Doc::default();
    run(
        &d,
        json!([
            { "op": "style", "kind": "color", "id": "primary", "name": "Primary", "value": "#2F6BFF" },
            { "op": "style", "kind": "text", "id": "title", "name": "Title", "font": { "size": 28, "weight": 700 } },
            { "op": "create", "type": "frame", "id": "home", "name": "Home", "preset": "iphone", "layout": { "dir": "column", "gap": 16, "padding": 24 }, "children": [
                { "type": "text", "id": "hello", "text": "Hello", "textStyle": "title" },
                { "type": "frame", "id": "btn", "name": "Button", "w": 120, "h": 44, "fill": "@primary", "radius": 12,
                  "layout": { "dir": "row", "padding": [12, 16], "align": "center", "justify": "center" }, "sizing": { "w": "hug", "h": "hug" },
                  "children": [{ "type": "text", "id": "label", "name": "Label", "text": "Sign in", "fill": "#FFFFFF" }] }
            ] },
            { "op": "component", "id": "btn" },
            { "op": "instance", "component": "btn", "id": "b1", "parent": "home" },
            { "op": "instance", "component": "btn", "id": "b2", "parent": "home", "overrides": { "label": { "text": "Create account" } } }
        ]),
    )
    .doc
}

#[test]
fn the_file_reads_back_the_same_and_diffs_stay_small() {
    let d = sample();
    let text = d.to_text();
    let back = Doc::parse(&text).unwrap();
    assert_eq!(back, d);
    assert_eq!(back.to_text(), text, "stable output");
    // Whole numbers have no ".0"; a node opens up one field per line; small objects stay on one line.
    assert!(!text.contains(".0,") && !text.contains(".0\n"), "{text}");
    assert!(text.contains("\"padding\": [24, 24, 24, 24]"), "{text}");
    assert!(text.contains("\"w\": 402,\n"), "{text}");
    // A move changes exactly two lines of the file.
    let moved = run(&d, json!([{ "op": "move", "id": "home", "dx": 10, "dy": 5 }])).doc.to_text();
    let changed = text.lines().zip(moved.lines()).filter(|(a, b)| a != b).count();
    assert_eq!((changed, text.lines().count()), (2, moved.lines().count()), "{moved}");
}

#[test]
fn broken_files_are_refused_with_a_reason() {
    assert!(Doc::parse("{}").unwrap_err().contains("not a design file"));
    assert!(Doc::parse(r#"{"format":"other","version":1,"pages":[{"id":"p","name":"P"}]}"#).unwrap_err().contains("format"));
    assert!(Doc::parse(r#"{"format":"coool-design","version":9,"pages":[{"id":"p","name":"P"}]}"#).unwrap_err().contains("newer"));
    let orphan = r#"{"format":"coool-design","version":1,"pages":[{"id":"p","name":"P"}],"nodes":{"a":{"type":"rect","parent":"nope"}}}"#;
    assert!(Doc::parse(orphan).unwrap_err().contains("missing parent"));
}

#[test]
fn auto_layout_places_and_hugs() {
    let d = sample();
    let n = |id: &str| d.nodes[id].clone();
    // Column: padding 24, gap 16, children stacked.
    assert_eq!((n("hello").x, n("hello").y), (24.0, 24.0));
    assert_eq!(n("btn").y, 24.0 + n("hello").h + 16.0);
    assert_eq!(n("b1").y, n("btn").y + n("btn").h + 16.0);
    // The button hugs its label: padding 12/16 around it, label centred.
    let l = n("label");
    assert_eq!(n("btn").w, l.w + 32.0);
    assert_eq!(n("btn").h, l.h + 24.0);
    assert_eq!((l.x, l.y), (16.0, 12.0));
    // The text style's size reached the title.
    assert_eq!(d.font(&n("hello")).size, 28.0);
    // Stretch makes children fill the cross axis; fill sizing takes the rest of the main axis.
    let d2 = run(&d, json!([{ "op": "update", "id": "home", "layout": { "align": "stretch" } }, { "op": "update", "id": "b1", "sizing": { "h": "fill" } }])).doc;
    assert_eq!(d2.nodes["btn"].w, 402.0 - 48.0);
    let used: f64 = ["hello", "btn", "b2"].iter().map(|k| d2.nodes[*k].h).sum::<f64>() + 3.0 * 16.0 + 48.0;
    assert!((d2.nodes["b1"].h - (874.0 - used)).abs() < 0.01, "{}", d2.nodes["b1"].h);
    // justify between and center.
    let d3 = run(&d, json!([{ "op": "update", "id": "home", "layout": { "justify": "end" } }])).doc;
    let last = &d3.nodes["b2"];
    assert!((last.y + last.h - (874.0 - 24.0)).abs() < 0.01);
}

#[test]
fn instances_follow_their_component_and_keep_overrides() {
    let d = sample();
    assert_eq!(d.nodes["b1.label"].text.as_deref(), Some("Sign in"));
    assert_eq!(d.nodes["b2.label"].text.as_deref(), Some("Create account"));
    assert_eq!(d.nodes["b2.label"].overrides, ["text"]);
    assert_eq!(d.nodes["b1.label"].master.as_deref(), Some("label"));
    // The wider label made b2 wider (it hugs).
    assert!(d.nodes["b2"].w > d.nodes["b1"].w);
    // A change to the component reaches both; the override stays.
    let d2 = run(&d, json!([{ "op": "update", "id": "label", "fill": "#FFEE00", "text": "Log in" }, { "op": "update", "id": "btn", "radius": 22 }])).doc;
    assert_eq!(d2.nodes["b1.label"].text.as_deref(), Some("Log in"));
    assert_eq!(d2.nodes["b2.label"].text.as_deref(), Some("Create account"));
    assert_eq!(d2.nodes["b2.label"].fill_color(), Some("#FFEE00"));
    assert!(matches!(d2.nodes["b1"].radius, Some(Radius::All(r)) if r == 22.0));
    // A child added to the component appears in instances; removed, it goes.
    let d3 = run(&d2, json!([{ "op": "create", "type": "ellipse", "id": "dot", "parent": "btn", "w": 8, "h": 8 }])).doc;
    assert!(d3.nodes.contains_key("b1.dot") && d3.nodes.contains_key("b2.dot"));
    let d4 = run(&d3, json!([{ "op": "delete", "id": "dot" }])).doc;
    assert!(!d4.nodes.contains_key("b1.dot"));
    // Reset drops overrides; detach makes a plain frame that no longer follows.
    let d5 = run(&d4, json!([{ "op": "reset", "id": "b2" }])).doc;
    assert_eq!(d5.nodes["b2.label"].text.as_deref(), Some("Log in"));
    let d6 = run(&d5, json!([{ "op": "detach", "id": "b1" }, { "op": "update", "id": "label", "text": "Go" }])).doc;
    assert_eq!(d6.nodes["b1"].kind, Kind::Frame);
    assert_eq!(d6.nodes["b1.label"].text.as_deref(), Some("Log in"));
    assert_eq!(d6.nodes["b1.label"].master, None);
    assert_eq!(d6.nodes["b2.label"].text.as_deref(), Some("Go"));
    // Instance children can't be deleted or given children; an instance can't go into its own component.
    assert!(apply(&d, &[json!({ "op": "delete", "id": "b1.label" })], None).unwrap_err().contains("visible: false"));
    assert!(apply(&d, &[json!({ "op": "create", "type": "rect", "parent": "b1" })], None).unwrap_err().contains("instance"));
    assert!(apply(&d, &[json!({ "op": "instance", "component": "btn", "parent": "btn" })], None).unwrap_err().contains("itself"));
    // Deleting the component turns its instances into frames.
    let d7 = run(&d, json!([{ "op": "delete", "id": "btn" }])).doc;
    assert_eq!(d7.nodes["b1"].kind, Kind::Frame);
    d7.check().unwrap();
}

#[test]
fn nested_instances_sync_through_levels() {
    let d = sample();
    let d = run(
        &d,
        json!([
            { "op": "create", "type": "frame", "id": "card", "w": 300, "h": 200, "layout": { "dir": "column", "gap": 8, "padding": 12 }, "children": [{ "type": "text", "id": "ct", "text": "Card" }] },
            { "op": "instance", "component": "btn", "id": "cb", "parent": "card" },
            { "op": "component", "id": "card" },
            { "op": "instance", "component": "card", "id": "c1", "x": 600 }
        ]),
    )
    .doc;
    assert_eq!(d.nodes["c1.cb"].kind, Kind::Instance);
    assert_eq!(d.nodes["c1.cb.label"].text.as_deref(), Some("Sign in"));
    let d2 = run(&d, json!([{ "op": "update", "id": "label", "text": "Buy" }])).doc;
    assert_eq!(d2.nodes["c1.cb.label"].text.as_deref(), Some("Buy"), "the change went through two levels");
    // Detaching the outer one keeps the inner as a live instance of the button.
    let d3 = run(&d2, json!([{ "op": "detach", "id": "c1" }, { "op": "update", "id": "label", "text": "Pay" }])).doc;
    assert_eq!(d3.nodes["c1.cb"].kind, Kind::Instance);
    assert_eq!(d3.nodes["c1.cb"].master, None);
    assert_eq!(d3.nodes["c1.cb.label"].text.as_deref(), Some("Pay"));
    d3.check().unwrap();
}

#[test]
fn a_batch_is_atomic_and_one_undo_step() {
    let d = sample();
    let err = apply(&d, &[json!({ "op": "create", "type": "rect", "id": "r1" }), json!({ "op": "update", "id": "nope", "fill": "#000" })], None).unwrap_err();
    assert!(err.starts_with("op 2 (update) failed: no node [nope]") && err.ends_with("Nothing was changed."), "{err}");
    let a = run(&d, json!([{ "op": "create", "type": "rect", "id": "r1", "x": 500 }, { "op": "update", "id": "hello", "text": "Hi there" }, { "op": "delete", "id": "b1" }]));
    assert_eq!(a.created, ["r1"]);
    assert!(a.deleted.contains(&"b1".to_string()) && a.deleted.contains(&"b1.label".to_string()));
    assert!(a.updated().contains(&"hello".to_string()));
    assert!(a.writes.contains(&("hello".into(), "text".into())));
    // Undo restores exactly, redo comes back exactly.
    let mut u = a.doc.clone();
    a.before.apply(&mut u);
    assert_eq!(u, d);
    a.after.apply(&mut u);
    assert_eq!(u, a.doc);
}

#[test]
fn every_op_kind() {
    let d = sample();
    // move / reparent keep the place on the canvas
    let a = run(&d, json!([{ "op": "create", "type": "rect", "id": "r", "x": 500, "y": 40 }, { "op": "create", "type": "frame", "id": "f", "x": 450, "y": 0, "w": 300, "h": 300 }, { "op": "reparent", "id": "r", "parent": "f" }]));
    assert_eq!((a.doc.nodes["r"].x, a.doc.nodes["r"].y), (50.0, 40.0));
    assert_eq!(a.doc.abs("r"), (500.0, 40.0));
    assert!(apply(&a.doc, &[json!({ "op": "reparent", "id": "f", "parent": "r" })], None).unwrap_err().contains("can't hold children"));
    assert!(apply(&a.doc, &[json!({ "op": "reparent", "id": "f", "parent": "f" })], None).is_err());
    // group / ungroup
    let g = run(&a.doc, json!([{ "op": "create", "type": "ellipse", "id": "e", "parent": "f", "x": 200, "y": 200, "w": 20, "h": 20 }, { "op": "group", "ids": ["r", "e"], "id": "g" }]));
    let gn = &g.doc.nodes["g"];
    assert_eq!((gn.x, gn.y, gn.w, gn.h), (50.0, 40.0, 170.0, 180.0));
    assert_eq!(g.doc.abs("e"), (650.0, 200.0));
    let u = run(&g.doc, json!([{ "op": "ungroup", "ids": ["g"] }]));
    assert_eq!(u.doc.abs("e"), (650.0, 200.0));
    assert!(!u.doc.nodes.contains_key("g"));
    // moving a group's last child out removes the group
    let m = run(&g.doc, json!([{ "op": "reparent", "ids": ["r", "e"], "parent": "page-1" }]));
    assert!(!m.doc.nodes.contains_key("g"));
    // constraints: a right-pinned child follows a resized frame; stretch grows
    let c = run(&a.doc, json!([{ "op": "create", "type": "rect", "id": "pin", "parent": "f", "x": 260, "y": 10, "w": 30, "h": 30, "constraints": { "h": "right", "v": "top" } },
        { "op": "create", "type": "rect", "id": "bar", "parent": "f", "x": 10, "y": 250, "w": 280, "h": 40, "constraints": { "h": "stretch", "v": "bottom" } },
        { "op": "update", "id": "f", "w": 400, "h": 350 }]));
    assert_eq!(c.doc.nodes["pin"].x, 360.0);
    assert_eq!((c.doc.nodes["bar"].w, c.doc.nodes["bar"].y), (380.0, 300.0));
    // styles: change reaches users, delete bakes the value in
    let s = run(&d, json!([{ "op": "style", "id": "primary", "value": "#FF0000" }]));
    assert_eq!(s.doc.paint("@primary").as_deref(), Some("#FF0000"));
    let s2 = run(&s.doc, json!([{ "op": "style", "kind": "color", "id": "primary", "delete": true }, { "op": "style", "kind": "text", "id": "title", "delete": true }]));
    assert_eq!(s2.doc.nodes["btn"].fill_color(), Some("#FF0000"));
    assert_eq!(s2.doc.nodes["hello"].font.as_ref().unwrap().size, Some(28.0));
    // pages
    let p = run(&d, json!([{ "op": "page", "id": "p2", "name": "Settings" }, { "op": "create", "type": "rect", "parent": "p2" }]));
    assert_eq!(p.doc.pages[1].children.len(), 1);
    let p2 = run(&p.doc, json!([{ "op": "page", "id": "p2", "delete": true }]));
    assert_eq!(p2.doc.pages.len(), 1);
    assert!(apply(&p2.doc, &[json!({ "op": "page", "id": "page-1", "delete": true })], None).is_err());
    // generated ids are readable
    let r = run(&d, json!([{ "op": "create", "type": "rect" }]));
    assert!(r.created[0].starts_with("rect-"), "{:?}", r.created);
    // bad values say what is allowed
    for (op, want) in [
        (json!({ "op": "update", "id": "hello", "fill": "red" }), "#RRGGBB"),
        (json!({ "op": "update", "id": "home", "layout": { "align": "middle" } }), "layout.align is one of"),
        (json!({ "op": "update", "id": "hello", "parent": "x" }), "reparent"),
        (json!({ "op": "update", "id": "hello", "colour": "#fff" }), "unknown field"),
        (json!({ "op": "create", "type": "star" }), "unknown type"),
        (json!({ "op": "create", "type": "rect", "id": "home" }), "taken"),
        (json!({ "op": "update", "id": "hello", "src": "../../etc/passwd" }), "inside the project"),
        (json!({ "op": "create", "type": "frame", "preset": "fridge" }), "unknown preset"),
    ] {
        let e = apply(&d, &[op.clone()], None).unwrap_err();
        assert!(e.contains(want), "{op}: {e}");
    }
}

#[test]
fn text_boxes_are_estimated_then_measured() {
    let d = sample();
    let h = &d.nodes["hello"];
    assert!(h.w > 50.0 && h.w < 120.0 && h.h == 35.0, "{} {}", h.w, h.h);
    // The panel's measurement wins; it is no undo step and only text changes.
    let mut sizes = BTreeMap::new();
    sizes.insert("hello".to_string(), (71.5, 34.0));
    sizes.insert("home".to_string(), (1.0, 1.0));
    let m = measure(&d, &sizes).unwrap();
    assert_eq!((m.doc.nodes["hello"].w, m.doc.nodes["hello"].h), (71.5, 34.0));
    assert_eq!(m.doc.nodes["home"].w, 402.0);
    assert!(measure(&m.doc, &sizes).is_none(), "nothing new: nothing to do");
    // A text given a width wraps.
    let w = run(&d, json!([{ "op": "create", "type": "text", "id": "long", "text": "one two three four five six seven eight nine ten", "w": 100, "x": 600 }]));
    assert_eq!(w.doc.nodes["long"].text_size(), "auto-height");
    assert!(w.doc.nodes["long"].h > 60.0);
}

#[test]
fn the_compact_read_names_ids_and_what_matters() {
    let d = sample();
    let t = read::document(&d, "design/app.coool-design.json", 7, None, None);
    assert!(t.starts_with("design/app.coool-design.json · v7 · 1 page · "), "{t}");
    assert!(t.contains("colour styles: @primary \"Primary\" #2F6BFF"), "{t}");
    assert!(t.contains("components: [btn] \"Button\" (2 instances)"), "{t}");
    assert!(t.contains("[home] frame \"Home\" 0,0 402x874 preset=iphone fills=#FFFFFF layout=column gap=16 pad=24"), "{t}");
    assert!(t.contains("  [hello] text \"Hello\" 24,24 "), "{t}");
    assert!(t.contains("[b1] instance of [btn] \"Button\""), "{t}");
    assert!(t.contains("(copy of [btn], 1 nodes, nothing overridden)"), "{t}");
    assert!(t.contains("[b2.label] text \"Label\"") && t.contains("overrides=text"), "{t}");
    let shallow = read::tree(&d, "home", Some(0));
    assert!(shallow.contains("… 4 children"), "{shallow}");
}

#[test]
fn svg_export_draws_the_subtree() {
    let d = sample();
    let s = svg::export(&d, "home", &|p| format!("../{p}")).unwrap();
    assert!(s.starts_with("<svg xmlns=\"http://www.w3.org/2000/svg\"") && s.contains("width=\"402\" height=\"874\""));
    assert!(s.contains(">Hello</tspan>") && s.contains(">Create account</tspan>"));
    assert!(s.contains("fill=\"#2F6BFF\""), "the style resolved");
    assert!(s.contains("clip-path=\"url(#clip"), "the frame clips");
    assert!(s.contains("rx=\"12\""));
    let d2 = run(&d, json!([{ "op": "create", "type": "image", "parent": "page-1", "id": "img", "src": "design/assets/a b.png", "x": 900 }, { "op": "create", "type": "text", "id": "amp", "text": "A & <B>", "x": 900, "y": 200 }]));
    let s2 = svg::export(&d2.doc, "img", &|p| format!("../{p}")).unwrap();
    assert!(s2.contains("href=\"../design/assets/a b.png\""), "{s2}");
    assert!(svg::export(&d2.doc, "amp", &|p| p.into()).unwrap().contains("A &amp; &lt;B&gt;"));
}

#[test]
fn a_captured_page_becomes_a_frame() {
    let cap: import::Capture = serde_json::from_value(json!({
        "title": "Pricing", "url": "http://127.0.0.1/p", "width": 1280, "height": 900,
        "boxes": [
            { "kind": "box", "x": 0, "y": 0, "w": 1280, "h": 64, "bg": "rgb(17, 24, 39)", "name": "header" },
            { "kind": "box", "x": 10, "y": 10, "w": 10, "h": 10, "bg": "rgba(0, 0, 0, 0)" },
            { "kind": "text", "x": 24, "y": 20, "w": 120, "h": 24, "text": "Acme", "color": "rgb(255, 255, 255)", "font": { "family": "\"Inter\", sans-serif", "size": 20, "weight": 700, "lineHeight": 24 } },
            { "kind": "image", "x": 24, "y": 100, "w": 300, "h": 200, "src": "https://cdn.example.com/hero.jpg", "radius": 8 },
            { "kind": "box", "x": 400, "y": 100, "w": 200, "h": 100, "border": { "width": 1, "color": "rgb(229, 231, 235)" }, "radius": 12 }
        ]
    }))
    .unwrap();
    let op = import::to_op(&cap, "imp", 2000.0, 0.0);
    let a = run(&Doc::default(), json!([op]));
    let kids = &a.doc.nodes["imp"].children;
    assert_eq!(kids.len(), 4, "the transparent box is skipped");
    assert_eq!(a.doc.nodes["imp"].name, "Imported · Pricing");
    let k = |i: usize| &a.doc.nodes[&kids[i]];
    assert_eq!(k(0).fill_color(), Some("#111827"));
    assert_eq!((k(1).text.as_deref(), k(1).fill_color()), (Some("Acme"), Some("#FFFFFF")));
    assert_eq!(k(1).font.as_ref().unwrap().family.as_deref(), Some("system-ui"), "a web font falls back");
    assert_eq!(k(2).name, "Image · hero.jpg");
    assert_eq!(k(3).stroke().unwrap().paint.color.as_deref(), Some("#E5E7EB"));
    assert_eq!(import::css_color("rgba(255, 0, 0, 0.5)").as_deref(), Some("#FF000080"));
}

#[test]
fn two_thousand_nodes_stay_quick() {
    let mut kids = Vec::new();
    for i in 0..400 {
        kids.push(json!({ "type": "frame", "x": (i % 20) * 120, "y": (i / 20) * 120, "w": 100, "h": 100, "layout": { "dir": "column", "gap": 4, "padding": 8 }, "children": [
            { "type": "rect", "w": 80, "h": 20 }, { "type": "text", "text": format!("Item {i}") }, { "type": "ellipse", "w": 10, "h": 10 }, { "type": "rect", "w": 40, "h": 8 }
        ] }));
    }
    let t = std::time::Instant::now();
    let a = run(&Doc::default(), json!([{ "op": "create", "type": "frame", "id": "board", "w": 2400, "h": 2400, "children": kids }]));
    let made = t.elapsed();
    assert!(a.doc.nodes.len() >= 2000);
    let t = std::time::Instant::now();
    let b = run(&a.doc, json!([{ "op": "update", "id": "board", "fill": "#F5F5F5" }]));
    let step = t.elapsed();
    let t = std::time::Instant::now();
    let text = b.doc.to_text();
    let back = Doc::parse(&text).unwrap();
    let io = t.elapsed();
    assert_eq!(back.nodes.len(), b.doc.nodes.len());
    assert_eq!(b.after.nodes.len(), 1, "one changed node in the step");
    // Debug-build budgets (release is several times faster).
    assert!(made.as_millis() < 3000 && step.as_millis() < 1500 && io.as_millis() < 1500, "create {made:?} step {step:?} io {io:?}");
}

#[test]
fn huge_spacing_is_refused_and_every_file_reads_back() {
    let d = sample();
    for ops in [
        json!([{ "op": "update", "id": "home", "layout": { "gap": 1e308 } }]),
        json!([{ "op": "update", "id": "home", "layout": { "padding": [1e300, 0, 0, 0] } }]),
        json!([{ "op": "update", "id": "home", "radius": 1e300 }]),
        json!([{ "op": "update", "id": "home", "stroke": { "color": "#000000", "width": 1e300 } }]),
    ] {
        let e = apply(&d, ops.as_array().unwrap(), None).err().unwrap_or_else(|| panic!("{ops} was accepted"));
        assert!(e.contains("Nothing was changed"), "{e}");
    }
    // Large but allowed spacing lays out to finite numbers that read back.
    let big = run(&d, json!([{ "op": "update", "id": "home", "layout": { "gap": 99999, "padding": 99999 } }])).doc;
    Doc::parse(&big.to_text()).unwrap();
    // A file with out-of-range numbers is refused with a reason, not opened half-broken.
    let text = d.to_text().replacen("\"gap\": 16", "\"gap\": 1e300", 1);
    assert!(text.contains("1e300"));
    assert!(Doc::parse(&text).unwrap_err().contains("layout.gap"));
}

// ---- version 2 (APP_SPEC "Design mode") ----

fn try_run(doc: &Doc, ops: serde_json::Value) -> Result<Applied, String> {
    apply(doc, ops.as_array().unwrap(), None)
}

#[test]
fn v1_files_migrate_to_v2_and_read_back_stable() {
    let v1 = r##"{
  "format": "coool-design", "version": 1,
  "pages": [{ "id": "page-1", "name": "Page 1", "children": ["card"] }],
  "nodes": {
    "card": { "type": "frame", "name": "Card", "parent": "page-1", "x": 0, "y": 0, "w": 100, "h": 50,
              "fill": "#FFFFFF", "stroke": { "color": "#E5E5E5", "width": 2 }, "shadow": { "x": 0, "y": 4, "blur": 12, "color": "#0000001A" } }
  }
}"##;
    let d = Doc::parse(v1).unwrap();
    assert_eq!(d.version, 2);
    let n = &d.nodes["card"];
    assert_eq!(n.fills, vec![Paint::solid("#FFFFFF")]);
    assert_eq!(n.strokes[0].width, 2.0);
    assert_eq!(n.strokes[0].align, "inside");
    assert_eq!(n.effects[0].kind, "drop-shadow");
    assert_eq!(n.effects[0].blur, 12.0);
    let text = d.to_text();
    assert!(text.contains("\"fills\": [\"#FFFFFF\"]"), "{text}");
    assert!(!text.contains("\"fill\""));
    assert_eq!(Doc::parse(&text).unwrap(), d);
    assert_eq!(Doc::parse(&text).unwrap().to_text(), text);
    // Newer than this build reads: refused.
    assert!(Doc::parse(&v1.replace("\"version\": 1", "\"version\": 9")).unwrap_err().contains("newer"));
}

#[test]
fn paints_strokes_effects_and_shorthands() {
    let d = Doc::default();
    let a = run(
        &d,
        json!([{ "op": "create", "type": "rect", "id": "r", "fill": "#FF0000", "stroke": "#000000", "shadow": { "y": 2, "blur": 4 },
                 "blend": "multiply", "smoothing": 0.6, "radius": [4, 8, 12, 16] }]),
    );
    let r = &a.doc.nodes["r"];
    assert_eq!(r.fill_color(), Some("#FF0000"));
    assert_eq!(r.strokes.len(), 1);
    assert_eq!(r.effects[0].color(), "#00000033");
    let a = run(
        &a.doc,
        json!([{ "op": "update", "id": "r", "fills": [
            { "type": "linear", "stops": [{ "at": 0, "color": "#FFFFFF" }, { "at": 1, "color": "#000000" }], "from": [0, 0], "to": [1, 1] },
            { "type": "image", "src": "design/assets/p.png", "fit": "tile", "scale": 0.5, "opacity": 0.5 }
        ], "strokes": [{ "color": "#00FF00", "width": 3, "align": "outside", "dash": [4, 2], "cap": "round", "join": "bevel" }],
        "effects": [{ "type": "inner-shadow", "x": 1, "y": 1, "blur": 2, "color": "#00000080" }, { "type": "background-blur", "blur": 20 }] }]),
    );
    let r = &a.doc.nodes["r"];
    assert_eq!(r.fills.len(), 2);
    assert_eq!(r.fills[0].kind, "linear");
    assert_eq!(r.strokes[0].align, "outside");
    assert_eq!(r.effects.len(), 2);
    let text = a.doc.to_text();
    assert_eq!(Doc::parse(&text).unwrap().nodes["r"], *r);
    for bad in [
        json!({ "fills": [{ "type": "linear", "stops": [] }] }),
        json!({ "fills": [{ "type": "image", "src": "/etc/passwd" }] }),
        json!({ "strokes": [{ "color": "#000", "align": "middle" }] }),
        json!({ "effects": [{ "type": "glow" }] }),
        json!({ "blend": "dodgy" }),
        json!({ "smoothing": 2 }),
        json!({ "fill": "red" }),
    ] {
        let mut op = bad.clone();
        op["op"] = json!("update");
        op["id"] = json!("r");
        assert!(try_run(&a.doc, json!([op])).is_err(), "{bad}");
    }
    // null removes the list.
    let a = run(&a.doc, json!([{ "op": "update", "id": "r", "fill": null }]));
    assert!(a.doc.nodes["r"].fills.is_empty());
}

#[test]
fn vectors_booleans_flatten_and_scale() {
    let d = Doc::default();
    let a = run(
        &d,
        json!([
            { "op": "create", "type": "vector", "id": "v", "x": 10, "y": 10, "paths": [{ "points": [{ "x": 0, "y": 0 }, { "x": 40, "y": 0, "in": [-10, 10] }, { "x": 40, "y": 20 }], "closed": true }] },
            { "op": "create", "type": "rect", "id": "a", "x": 0, "y": 0, "w": 50, "h": 50 },
            { "op": "create", "type": "ellipse", "id": "b", "x": 25, "y": 25, "w": 50, "h": 50, "fill": "#00FF00" }
        ]),
    );
    let v = &a.doc.nodes["v"];
    assert_eq!((v.w, v.h), (40.0, 20.0), "a vector without a size takes its points' bounds");
    // Resizing scales the points.
    let a = run(&a.doc, json!([{ "op": "update", "id": "v", "w": 80 }]));
    assert_eq!(a.doc.nodes["v"].paths[0].points[1].x, 80.0);
    assert_eq!(a.doc.nodes["v"].paths[0].points[1].hin, Some([-20.0, 10.0]));
    // Boolean: a container of its operands with the bottom one's look.
    let a = run(&a.doc, json!([{ "op": "boolean", "ids": ["a", "b"], "boolOp": "subtract", "id": "bo" }]));
    let bo = &a.doc.nodes["bo"];
    assert_eq!(bo.kind, Kind::Boolean);
    assert_eq!(bo.children, vec!["a".to_string(), "b".to_string()]);
    assert_eq!((bo.x, bo.y, bo.w, bo.h), (0.0, 0.0, 75.0, 75.0));
    assert_eq!(bo.fill_color(), Some("#D9D9D9"));
    assert!(try_run(&a.doc, json!([{ "op": "boolean", "ids": ["v"], "boolOp": "union" }])).is_err());
    // A boolean comes back whole from a paste (create with its operands).
    let p = run(&a.doc, json!([{ "op": "create", "type": "boolean", "id": "bo2", "boolOp": "intersect", "x": 200, "children": [{ "type": "rect", "w": 10, "h": 10 }, { "type": "ellipse", "x": 5, "w": 10, "h": 10 }] }]));
    assert_eq!((p.doc.nodes["bo2"].w, p.doc.nodes["bo2"].bool_op.as_deref()), (15.0, Some("intersect")));
    assert!(try_run(&a.doc, json!([{ "op": "create", "type": "boolean", "children": [{ "type": "rect" }] }])).is_err());
    // Flatten: one vector, operands gone.
    let f = run(&a.doc, json!([{ "op": "flatten", "id": "bo" }]));
    let bo = &f.doc.nodes["bo"];
    assert_eq!(bo.kind, Kind::Vector);
    assert!(bo.children.is_empty() && !f.doc.nodes.contains_key("a"));
    assert!(!bo.paths.is_empty());
    // Scale: sizes, strokes, fonts and children together.
    let s = run(
        &d,
        json!([
            { "op": "create", "type": "frame", "id": "f", "w": 100, "h": 100, "stroke": { "color": "#000", "width": 2 }, "radius": 8,
              "children": [{ "type": "text", "id": "t", "x": 10, "y": 10, "text": "Hi", "font": { "size": 10 } }] },
        ]),
    );
    let s = run(&s.doc, json!([{ "op": "scale", "id": "f", "factor": 2 }]));
    let f = &s.doc.nodes["f"];
    assert_eq!((f.w, f.h, f.strokes[0].width), (200.0, 200.0, 4.0));
    assert_eq!(f.radius.as_ref().unwrap().corners()[0], 16.0);
    let t = &s.doc.nodes["t"];
    assert_eq!((t.x, t.y, t.font.as_ref().unwrap().size), (20.0, 20.0, Some(20.0)));
}

#[test]
fn variants_props_and_instance_swap() {
    let d = Doc::default();
    let a = run(
        &d,
        json!([
            { "op": "create", "type": "frame", "id": "star", "w": 16, "h": 16, "children": [{ "type": "ellipse", "id": "star-dot" }] },
            { "op": "create", "type": "frame", "id": "heart", "w": 16, "h": 16, "children": [{ "type": "rect", "id": "heart-box" }] },
            { "op": "component", "ids": ["star", "heart"] },
            { "op": "create", "type": "frame", "id": "sm", "name": "Size=sm", "w": 80, "h": 32, "children": [
                { "type": "text", "id": "sm-label", "name": "Label", "text": "Button", "bind": { "text": "Label" } },
                { "type": "instance", "id": "sm-icon", "component": "star", "name": "Icon", "bind": { "component": "Icon", "visible": "ShowIcon" } }
            ] },
            { "op": "create", "type": "frame", "id": "lg", "name": "Size=lg", "x": 100, "w": 120, "h": 48, "children": [
                { "type": "text", "id": "lg-label", "name": "Label", "text": "Button", "bind": { "text": "Label" } }
            ] },
            { "op": "component", "ids": ["sm", "lg"] },
            { "op": "variants", "ids": ["sm", "lg"], "id": "button", "name": "Button" },
            { "op": "update", "id": "button", "props": { "Label": { "type": "text", "default": "Button" }, "ShowIcon": { "type": "boolean", "default": true }, "Icon": { "type": "instance", "default": "star" } } },
            { "op": "instance", "component": "sm", "id": "b", "x": 0, "y": 200 }
        ]),
    );
    assert_eq!(a.doc.nodes["sm"].variant.get("Size").map(String::as_str), Some("sm"));
    assert_eq!(a.doc.nodes["button"].kind, Kind::Variants);
    // A text prop drives the bound text.
    let a = run(&a.doc, json!([{ "op": "update", "id": "b", "props": { "Label": "Buy now" } }]));
    assert_eq!(a.doc.nodes["b.sm-label"].text.as_deref(), Some("Buy now"));
    // A boolean prop hides the icon; an instance-swap prop changes it.
    let a = run(&a.doc, json!([{ "op": "update", "id": "b", "props": { "Icon": "heart" } }]));
    let icon = &a.doc.nodes["b.sm-icon"];
    assert_eq!(icon.component.as_deref(), Some("heart"));
    assert!(a.doc.nodes.contains_key("b.sm-icon.heart-box"), "{:?}", a.doc.nodes.keys().collect::<Vec<_>>());
    assert!(!a.doc.nodes.contains_key("b.sm-icon.star.star-dot") && !a.doc.nodes.keys().any(|k| k.starts_with("b.sm-icon.") && k.contains("star-dot")));
    let a = run(&a.doc, json!([{ "op": "update", "id": "b", "props": { "ShowIcon": false } }]));
    assert!(!a.doc.nodes["b.sm-icon"].visible);
    // A variant prop switches the member, keeping the text override by name.
    let a = run(&a.doc, json!([{ "op": "update", "id": "b.sm-label", "text": "Mine" }, { "op": "update", "id": "b", "props": { "Size": "lg" } }]));
    let b = &a.doc.nodes["b"];
    assert_eq!(b.component.as_deref(), Some("lg"));
    assert_eq!((b.w, b.h), (120.0, 48.0));
    assert_eq!(a.doc.nodes["b.lg-label"].text.as_deref(), Some("Mine"));
    assert!(try_run(&a.doc, json!([{ "op": "update", "id": "b", "props": { "Size": "xl" } }])).unwrap_err().contains("no member"));
    // Swap to a plain component, and back.
    let a = run(&a.doc, json!([{ "op": "swap", "id": "b", "component": "star" }]));
    assert_eq!(a.doc.nodes["b"].component.as_deref(), Some("star"));
    assert!(a.doc.nodes.contains_key("b.star-dot"));
}

#[test]
fn variables_follow_the_frames_mode() {
    let d = Doc::default();
    let a = run(
        &d,
        json!([
            { "op": "variable", "collection": "theme", "name": "Theme", "modes": ["Light", "Dark"] },
            { "op": "variable", "collection": "theme", "var": { "id": "bg", "name": "Background", "type": "color", "values": { "light": "#FFFFFF", "Dark": "#000000" } } },
            { "op": "create", "type": "frame", "id": "f", "fill": "$bg", "children": [{ "type": "rect", "id": "r", "fill": "$bg" }] }
        ]),
    );
    assert_eq!(a.doc.color_at(Some("r"), "$bg").as_deref(), Some("#FFFFFF"));
    let a = run(&a.doc, json!([{ "op": "update", "id": "f", "modes": { "theme": "dark" } }]));
    assert_eq!(a.doc.color_at(Some("r"), "$bg").as_deref(), Some("#000000"));
    assert!(try_run(&a.doc, json!([{ "op": "variable", "collection": "theme", "var": { "id": "bg", "values": { "sepia": "#FFF" } } }])).is_err());
    // Deleting the collection bakes in the value of the mode each frame chose (f is Dark).
    let a = run(&a.doc, json!([{ "op": "variable", "collection": "theme", "delete": true }]));
    assert_eq!(a.doc.nodes["r"].fill_color(), Some("#000000"));
    assert!(a.doc.nodes["f"].modes.is_empty());
}

#[test]
fn comments_threads_and_links() {
    let d = Doc::default();
    let a = run(
        &d,
        json!([
            { "op": "create", "type": "frame", "id": "home", "w": 400, "h": 800, "children": [{ "type": "rect", "id": "cta", "x": 10, "y": 10 }] },
            { "op": "create", "type": "frame", "id": "detail", "x": 500, "w": 400, "h": 800 },
            { "op": "update", "id": "cta", "links": [{ "to": "detail", "transition": "slide-left" }] },
            { "op": "page", "id": "page-1", "start": "home", "guides": [{ "axis": "x", "at": 200 }] }
        ]),
    );
    assert_eq!(a.doc.nodes["cta"].links[0].duration, 300.0);
    assert_eq!(a.doc.pages[0].start.as_deref(), Some("home"));
    assert!(try_run(&a.doc, json!([{ "op": "update", "id": "cta", "links": [{ "to": "cta" }] }])).unwrap_err().contains("top-level"));
    let c = apply_by(&a.doc, &[json!({ "op": "comment", "node": "cta", "x": 4, "y": 4, "text": "Bigger?" })], None, "You").unwrap();
    assert_eq!(c.doc.comments[0].id, "c1");
    let c = apply_by(&c.doc, &[json!({ "op": "comment", "reply": "c1", "text": "Done", "resolve": true })], None, "Claude").unwrap();
    assert_eq!(c.doc.comments[0].thread[1].by, "Claude");
    assert!(c.doc.comments[0].resolved);
    // Deleting the target: the link and the start go, the comment stays where it was on the page.
    let g = run(&c.doc, json!([{ "op": "delete", "id": "detail" }, { "op": "delete", "id": "cta" }]));
    assert!(g.doc.nodes["home"].links.is_empty());
    let cm = &g.doc.comments[0];
    assert_eq!((cm.node.as_deref(), cm.x, cm.y), (None, 14.0, 14.0));
    let text = g.doc.to_text();
    assert_eq!(Doc::parse(&text).unwrap(), g.doc);
}

#[test]
fn effect_and_grid_styles_text_runs_and_layout_fields() {
    let d = Doc::default();
    let a = run(
        &d,
        json!([
            { "op": "style", "kind": "effect", "id": "elev", "name": "Elevation", "effects": [{ "type": "drop-shadow", "y": 8, "blur": 24, "color": "#0000001F" }] },
            { "op": "style", "kind": "grid", "id": "cols", "name": "12 columns", "grids": { "type": "columns", "count": 12, "gutter": 16, "margin": 24 } },
            { "op": "create", "type": "frame", "id": "f", "effectStyle": "elev", "gridStyle": "cols", "minW": 100, "maxW": 600, "layout": { "dir": "row", "wrap": true, "crossGap": 8 } },
            { "op": "create", "type": "text", "id": "t", "text": "Hello world", "list": "bullet", "font": { "decoration": "underline", "case": "upper" },
              "runs": [{ "start": 0, "end": 5, "font": { "weight": 700 }, "fills": ["#FF0000"] }] }
        ]),
    );
    let f = &a.doc.nodes["f"];
    assert_eq!(a.doc.effects_of(f)[0].blur, 24.0);
    assert_eq!(a.doc.grids_of(f)[0].count, Some(12));
    assert!(f.layout.as_ref().unwrap().wrap);
    assert!(try_run(&a.doc, json!([{ "op": "update", "id": "t", "runs": [{ "start": 3, "end": 50 }] }])).is_err());
    assert!(try_run(&a.doc, json!([{ "op": "update", "id": "f", "minW": 700 }])).is_err());
    let a = run(&a.doc, json!([{ "op": "style", "kind": "effect", "id": "elev", "delete": true }]));
    assert_eq!(a.doc.nodes["f"].effects.len(), 1, "deleting a style bakes it in");
    assert_eq!(Doc::parse(&a.doc.to_text()).unwrap(), a.doc);
}

#[test]
fn wrapped_layout_hugs_lines_and_justifies_each_one() {
    let d = run(&Doc::default(), json!([
        { "op": "create", "type": "frame", "id": "row", "w": 100, "h": 100,
          "layout": { "dir": "row", "wrap": true, "gap": 8, "crossGap": 12, "align": "center", "justify": "center" },
          "sizing": { "h": "hug" }, "children": [
              { "type": "rect", "id": "a", "w": 40, "h": 20 },
              { "type": "rect", "id": "b", "w": 40, "h": 30 },
              { "type": "rect", "id": "c", "w": 40, "h": 10 },
              { "type": "rect", "id": "pin", "absolute": true, "x": 7, "y": 85, "w": 5, "h": 5,
                "constraints": { "v": "bottom" } },
              { "type": "rect", "id": "free", "absolute": true, "x": 4, "y": 6, "w": 5, "h": 5 }
          ] },
        { "op": "create", "type": "frame", "id": "column", "w": 80, "h": 60,
          "layout": { "dir": "column", "wrap": true, "gap": 7 },
          "sizing": { "w": "hug" }, "children": [
              { "type": "rect", "id": "d", "w": 20, "h": 35 },
              { "type": "rect", "id": "e", "w": 30, "h": 35 }
          ] }
    ])).doc;
    assert_eq!(d.nodes["row"].h, 52.0);
    assert_eq!((d.nodes["a"].x, d.nodes["a"].y), (6.0, 5.0));
    assert_eq!((d.nodes["b"].x, d.nodes["b"].y), (54.0, 0.0));
    assert_eq!((d.nodes["c"].x, d.nodes["c"].y), (30.0, 42.0));
    assert_eq!((d.nodes["pin"].x, d.nodes["pin"].y), (7.0, 37.0));
    assert_eq!((d.nodes["free"].x, d.nodes["free"].y), (4.0, 6.0));
    assert_eq!((d.nodes["column"].w, d.nodes["e"].x, d.nodes["e"].y), (57.0, 27.0, 0.0));
}

#[test]
fn fill_redistributes_at_bounds_and_hug_clamps() {
    let d = run(&Doc::default(), json!([
        { "op": "create", "type": "frame", "id": "row", "w": 120, "h": 50,
          "layout": { "dir": "row", "align": "stretch" }, "children": [
            { "type": "rect", "id": "limited", "maxW": 20, "maxH": 15, "sizing": { "w": "fill" } },
            { "type": "rect", "id": "minimum", "minW": 65, "sizing": { "w": "fill" } },
            { "type": "rect", "id": "remainder", "sizing": { "w": "fill" } }
          ] },
        { "op": "create", "type": "frame", "id": "hug", "minH": 30, "maxW": 50,
          "layout": { "dir": "row", "wrap": true },
          "sizing": { "w": "hug", "h": "hug" }, "children": [
            { "type": "rect", "id": "a", "w": 40, "h": 10 },
            { "type": "rect", "id": "b", "w": 40, "h": 12 }
          ] }
    ])).doc;
    assert_eq!((d.nodes["limited"].w, d.nodes["limited"].h), (20.0, 15.0));
    assert_eq!((d.nodes["minimum"].w, d.nodes["remainder"].w), (65.0, 35.0));
    assert_eq!((d.nodes["hug"].w, d.nodes["hug"].h), (50.0, 30.0));
    assert_eq!((d.nodes["b"].x, d.nodes["b"].y), (40.0, 0.0));
}

#[test]
fn v2_read_and_export_styles() {
    let stops = json!([{ "at": 0, "color": "$ink" }, { "at": 1, "color": "#FFF" }]);
    let children = json!([
            { "type": "vector", "id": "curve", "w": 30, "h": 20, "fill": "$ink", "winding": "evenodd",
              "paths": [{ "closed": true, "points": [{ "x": 0, "y": 0, "out": [5, 6] }, { "x": 30, "y": 0 }, { "x": 30, "y": 20 }] }] },
            { "type": "text", "id": "label", "text": "Hello world\nNext", "list": "bullet",
              "font": { "decoration": "underline", "case": "upper", "paragraphSpacing": 5 },
              "runs": [{ "start": 0, "end": 5, "font": { "size": 24 }, "fills": ["$ink"] }] },
            { "type": "slice", "id": "slice" }
          ]);
    let d = run(&Doc::default(), json!([
        { "op": "variable", "collection": "theme", "modes": ["Light", "Dark"] },
        { "op": "variable", "collection": "theme", "var": { "id": "ink", "name": "Ink", "type": "color",
          "values": { "light": "#000", "dark": "#123456" } } },
        { "op": "style", "kind": "grid", "id": "cols", "grids": { "type": "columns", "count": 12, "gutter": 16, "margin": 24 } },
        { "op": "style", "kind": "effect", "id": "elev", "effects": [
            { "type": "drop-shadow", "y": 4, "blur": 12, "color": "#00000033" },
            { "type": "inner-shadow", "blur": 2, "spread": 1, "color": "$ink" },
            { "type": "layer-blur", "blur": 8 }, { "type": "background-blur", "blur": 20 }] },
        { "op": "create", "type": "frame", "id": "home", "w": 150, "h": 120, "minW": 100, "maxW": 600,
          "effectStyle": "elev", "gridStyle": "cols", "blend": "multiply", "radius": [1, 2, 3, 4], "smoothing": 0.6,
          "modes": { "theme": "dark" }, "layout": { "dir": "row", "wrap": true, "gap": 8, "crossGap": 12 },
          "fills": ["#FFF", { "type": "linear", "stops": stops, "from": [0, 0], "to": [1, 0] },
            { "type": "radial", "stops": stops }, { "type": "angular", "stops": stops },
            { "type": "image", "src": "design/assets/p.png", "fit": "tile", "opacity": 0.5 },
            { "type": "solid", "color": "#000", "visible": false }],
          "strokes": [{ "color": "#E5E5E5", "width": 1, "dash": [4, 2], "cap": "round", "join": "bevel" },
            { "color": "$ink", "width": 2, "align": "outside" }, { "color": "#FFF", "width": 3, "align": "center" }],
          "children": children },
        { "op": "create", "type": "frame", "id": "detail" },
        { "op": "update", "id": "home", "links": [{ "to": "detail", "transition": "slide-left" }] },
        { "op": "page", "id": "page-1", "start": "home" }
    ])).doc;
    let read = read::document(&d, "test", 2, None, None);
    let svg = svg::export(&d, "home", &|p| p.into()).unwrap();
    let (_, tsx, css) = super::code::react(&d, "home").unwrap();
    let (_, swift) = super::code::swiftui(&d, "home").unwrap();
    for (output, expected) in [
        (&read, &["fills=#FFF,linear($ink→#FFF),radial(", "image(design/assets/p.png tile) +1 hidden",
            "strokes=1/inside/#E5E5E5,dash 4 2", "fxStyle=elev fx=drop(0,4,12,#00000033)",
            "blur(8),bgblur(20)", "blend=multiply smooth=0.6", "[curve] vector", "3pts closed",
            "slice", "modes theme=dark", "gridStyle=cols", "12col/16/24", "min 100..600",
            "wrap gap=8/12", "runs=1 deco=underline case=upper list=bullet",
            "link click→[detail] slide-left 300ms", "variables theme", "start=[home]",
            "comments (design_comments reads them)"][..]),
        (&svg, &["<linearGradient", "<radialGradient", "Angular gradient approximated", "<pattern",
            "fill-opacity=\"0.5\"", "<clipPath id=\"inside", "<mask id=\"outside",
            "stroke-dasharray=\"4 2\"", "stroke-linecap=\"round\"", "stroke-linejoin=\"bevel\"",
            "<feDropShadow", "<feMorphology", "<feGaussianBlur", "Background blur is unsupported",
            "mix-blend-mode:multiply", "Corner smoothing approximated", "fill-rule=\"evenodd\"",
            "C5 6", "#123456", "text-decoration=\"underline\"", "• ", ">HELLO</tspan>"][..]),
        (&tsx, &["<svg ", "<path d=", "data-mode=\"dark\"", "<span style={{fontSize: 24"][..]),
        (&css, &["linear-gradient(90deg", "radial-gradient(", "conic-gradient(", "url(\"design/assets/p.png\")",
            "repeat", "border-style: dashed", "outline-offset: -1.5px", "box-shadow: 0px 4px 12px",
            "inset 0px 0px 2px 1px var(--ink)", "filter: blur(8px)", "backdrop-filter: blur(20px)",
            "mix-blend-mode: multiply", "border-radius: 1px 2px 3px 4px", "flex-wrap: wrap", "row-gap: 12px",
            "min-width: 100px", "max-width: 600px", "text-decoration: underline", "text-transform: uppercase",
            "--ink: #123456", "var(--ink)"][..]),
        (&swift, &["LinearGradient(stops:", "UnitPoint(", "RadialGradient(stops:", "AngularGradient(",
            ".background {", "ZStack {", ".resizable(resizingMode: .tile)", ".strokeBorder(",
            ".inset(by: -1)", "StrokeStyle(lineWidth: 1, lineCap: .round, lineJoin: .bevel, dash: [4, 2])",
            ".shadow(color:", "Approximate the inner shadow", ".blur(radius: 8)", ".background(.ultraThinMaterial)",
            ".blendMode(.multiply)", "UnevenRoundedRectangle(", "style: .continuous", "p.addCurve(",
            "LazyVGrid(columns: [GridItem(.adaptive", ".frame(minWidth: 100, maxWidth: 600",
            ".underline()", ".textCase(.uppercase)", "+ Text(", "theme.ink", "0x123456"][..]),
    ] {
        for needle in expected {
            assert!(output.contains(needle), "missing {needle:?} in:\n{output}");
        }
    }
    assert!(!svg.contains("data-id=\"slice\""));
}

#[test]
fn compact_reads_component_metadata_and_boolean_outlines() {
    let mut d = run(&Doc::default(), json!([
        { "op": "create", "type": "component", "id": "button", "variant": { "Size": "sm", "State": "hover" },
          "props": { "Label": { "type": "text", "default": "Button" }, "Icon": { "type": "instance", "default": "star" } },
          "children": [{ "type": "text", "id": "bound", "text": "Button", "bind": { "text": "Label" } }] },
        { "op": "create", "type": "component", "id": "star" },
        { "op": "create", "type": "rect", "id": "base", "w": 50, "h": 50 },
        { "op": "create", "type": "ellipse", "id": "hole", "x": 10, "y": 10, "w": 20, "h": 20 },
        { "op": "boolean", "ids": ["base", "hole"], "id": "cut", "boolOp": "subtract" }
    ])).doc;
    let mut instance = Node::new(Kind::Instance, "page-1");
    instance.props.insert("Label".into(), json!("Buy"));
    instance.props.insert("ShowIcon".into(), json!(false));
    d.nodes.insert("copy".into(), instance);
    let mut set = Node::new(Kind::Variants, "page-1");
    set.children.push("button".into());
    d.nodes.insert("set".into(), set);
    let set_read = read::tree(&d, "set", None);
    assert!(set_read.contains("[set] variants"));
    assert!(set_read.contains("variant Size=sm,State=hover"));
    assert!(set_read.contains("props Icon:instance=star Label:text=\"Button\""));
    assert!(set_read.contains("bind text=Label"));
    assert!(read::line(&d, "copy").contains("props Label=\"Buy\" ShowIcon=false"));
    let (id, _) = d.nodes.iter().find(|(_, n)| n.kind == Kind::Boolean).unwrap();
    assert!(read::line(&d, id).contains("boolean subtract"));
    let rendered = svg::export(&d, id, &|s| s.into()).unwrap();
    assert!(rendered.contains("<path d="));
    assert!(!rendered.contains("data-id=\"base\"") && !rendered.contains("data-id=\"hole\""));
}

#[test]
fn estimates_text_with_case_runs_lists_and_paragraph_spacing() {
    let d = run(&Doc::default(), json!([
        { "op": "create", "id": "a", "type": "text", "text": "hello\nworld", "font": { "size": 20 } },
        { "op": "create", "id": "b", "type": "text", "text": "hello\nworld", "list": "number",
          "font": { "size": 20, "case": "upper", "letterSpacing": 2, "paragraphSpacing": 7 },
          "runs": [{ "start": 6, "end": 11, "font": { "size": 40 } }] }
    ])).doc;
    assert_eq!((d.nodes["a"].w, d.nodes["a"].h), (55.0, 50.0));
    assert_eq!((d.nodes["b"].w, d.nodes["b"].h), (177.0, 82.0));
}

#[test]
fn rotation_is_kept_normalised_and_exported() {
    let d = run(&Doc::default(), json!([
        { "op": "create", "type": "frame", "id": "f", "w": 400, "h": 400, "children": [
            { "type": "rect", "id": "r", "x": 100, "y": 100, "w": 100, "h": 50, "fill": "#FF0000", "rotation": 450 }
        ] }
    ])).doc;
    assert_eq!(d.nodes["r"].rotation, 90.0, "450 comes back as 90");
    let d = run(&d, json!([{ "op": "update", "id": "r", "rotation": -190 }])).doc;
    assert_eq!(d.nodes["r"].rotation, 170.0);
    let d = run(&d, json!([{ "op": "update", "id": "r", "rotation": 90 }])).doc;
    assert!(d.to_text().contains("\"rotation\": 90"));
    assert!(read::line(&d, "r").contains("rot=90"), "{}", read::line(&d, "r"));
    let svg = svg::export(&d, "f", &|p| p.to_string()).unwrap();
    assert!(svg.contains(r#"transform="rotate(90 150 125)""#), "{svg}");
    // The turned node alone: its picture is the box around its turned corners (50 × 100).
    let one = svg::export(&d, "r", &|p| p.to_string()).unwrap();
    assert!(one.contains(r#"width="50" height="100""#), "{one}");
    let (_, _, css) = code::react(&d, "f").unwrap();
    assert!(css.contains("transform: rotate(90deg)"), "{css}");
    let (_, swift) = code::swiftui(&d, "f").unwrap();
    assert!(swift.contains(".rotationEffect(.degrees(90))"), "{swift}");
    assert!(apply(&Doc::default(), &[json!({ "op": "create", "type": "rect", "rotation": "a lot" })], None).is_err());
    assert_eq!(model::norm_angle(-180.0), 180.0);
    assert_eq!(model::norm_angle(720.0), 0.0);
}

#[test]
fn turned_children_fit_groups_and_ungroup_where_they_show() {
    let d = run(&Doc::default(), json!([
        { "op": "create", "type": "rect", "id": "a", "x": 0, "y": 0, "w": 100, "h": 20, "rotation": 90 },
        { "op": "create", "type": "rect", "id": "b", "x": 200, "y": 0, "w": 20, "h": 20 },
        { "op": "group", "ids": ["a", "b"], "id": "g" }
    ])).doc;
    // a turned 90° shows 20 wide (x 40..60) and 100 tall (y -40..60).
    let g = &d.nodes["g"];
    assert_eq!((g.x, g.y, g.w, g.h), (40.0, -40.0, 180.0, 100.0));
    // Turn the group, then ungroup: each child's centre stays where it shows.
    let centre = |d: &Doc, id: &str| {
        let n = &d.nodes[id];
        (n.x + n.w / 2.0, n.y + n.h / 2.0)
    };
    let t = run(&d, json!([{ "op": "update", "id": "g", "rotation": 90 }])).doc;
    let u = run(&t, json!([{ "op": "ungroup", "ids": ["g"] }])).doc;
    // Group centre (130, 10); b's centre (210, 10) is 80 right of it, so turned 90° it shows 80 below: (130, 90).
    let (bx, by) = centre(&u, "b");
    assert!((bx - 130.0).abs() < 1e-6 && (by - 90.0).abs() < 1e-6, "{bx},{by}");
    assert_eq!(u.nodes["b"].rotation, 90.0);
    assert_eq!(u.nodes["a"].rotation, 180.0);
    let (ax, ay) = centre(&u, "a");
    assert!((ax - 130.0).abs() < 1e-6 && (ay - -70.0).abs() < 1e-6, "{ax},{ay}");
}

#[test]
fn flattening_a_turned_child_uses_its_turned_outline() {
    let d = run(&Doc::default(), json!([
        { "op": "create", "type": "boolean", "id": "u", "children": [
            { "type": "rect", "id": "a", "x": 0, "y": 0, "w": 100, "h": 20, "rotation": 90 },
            { "type": "rect", "id": "b", "x": 0, "y": 0, "w": 10, "h": 10 }
        ] },
        { "op": "flatten", "ids": ["u"] }
    ])).doc;
    let v = &d.nodes["u"];
    assert_eq!(v.kind, Kind::Vector);
    // Union of a 20 × 100 bar (x 40..60, y -40..60) and a 10 × 10 square at the origin.
    assert!((v.w - 60.0).abs() < 0.5 && (v.h - 100.0).abs() < 0.5, "{} × {}", v.w, v.h);
}

#[test]
fn v1_instance_overrides_follow_the_field_rename() {
    let d = run(&sample(), json!([{ "op": "update", "id": "b2.label", "fill": "#FF0000" }])).doc;
    assert!(d.nodes["b2.label"].overrides.contains(&"fills".to_string()));
    // The same file as v1 wrote it: `fill` on the node and in its overrides.
    let mut v: serde_json::Value = serde_json::from_str(&d.to_text()).unwrap();
    v["version"] = json!(1);
    let n = &mut v["nodes"]["b2.label"];
    n["fill"] = json!("#FF0000");
    n.as_object_mut().unwrap().remove("fills");
    for k in n["overrides"].as_array_mut().unwrap() {
        if k == "fills" {
            *k = json!("fill");
        }
    }
    let back = Doc::parse(&v.to_string()).unwrap();
    assert!(back.nodes["b2.label"].overrides.contains(&"fills".to_string()), "{:?}", back.nodes["b2.label"].overrides);
    // A sync (any change to the component) keeps the instance's red.
    let after = run(&back, json!([{ "op": "update", "id": "label", "fill": "#00FF00" }])).doc;
    assert_eq!(after.nodes["b2.label"].fill_color(), Some("#FF0000"));
    assert_eq!(after.nodes["b1.label"].fill_color(), Some("#00FF00"));
}

#[test]
fn flatten_refuses_what_it_would_lose() {
    let d = run(&Doc::default(), json!([
        { "op": "create", "type": "frame", "id": "f", "w": 200, "h": 200, "children": [{ "type": "rect", "id": "r", "w": 10, "h": 10 }] },
        { "op": "create", "type": "group", "id": "g", "children": [{ "type": "rect", "id": "a", "w": 10, "h": 10 }, { "type": "text", "id": "t", "text": "Hi" }] },
        { "op": "create", "type": "frame", "id": "empty", "w": 40, "h": 40 }
    ])).doc;
    let e = apply(&d, &[json!({ "op": "flatten", "ids": ["f"] })], None).unwrap_err();
    assert!(e.contains("frame with layers inside"), "{e}");
    let e = apply(&d, &[json!({ "op": "flatten", "ids": ["g"] })], None).unwrap_err();
    assert!(e.contains("[t]"), "{e}");
    // An empty frame is just its rectangle.
    let v = run(&d, json!([{ "op": "flatten", "ids": ["empty"] }])).doc;
    assert_eq!(v.nodes["empty"].kind, Kind::Vector);
    // Nested past the outline's depth: the op fails and nothing is deleted.
    let mut ops = vec![json!({ "op": "create", "type": "group", "id": "g0", "children": [{ "type": "rect", "id": "leaf", "w": 5, "h": 5 }] })];
    for i in 1..40 {
        ops.push(json!({ "op": "group", "ids": [format!("g{}", i - 1)], "id": format!("g{i}") }));
    }
    let deep = apply(&Doc::default(), &ops, None).map(|a| a.doc);
    if let Ok(deep) = deep {
        assert!(apply(&deep, &[json!({ "op": "flatten", "ids": ["g39"] })], None).is_err());
    }
}

#[test]
fn picture_sources_are_project_paths_or_data_uris() {
    for ok in ["design/assets/photo.png", "a b/c-d_e.png", "data:image/png;base64,iVBORw0KGgo="] {
        assert!(model::safe_src(ok), "{ok}");
    }
    for bad in [r"https:\\attacker.test/x.png", "https://x.test/a.png", "//x.test/a.png", "/etc/passwd", "../x.png", "a/../../x.png", "a//b.png", "x.png) ; background:url(y", "x\".png", "javascript:alert(1)", "data:text/html;base64,AAAA", "data:image/png;base64,a\"b", "a\\b.png"] {
        assert!(!model::safe_src(bad), "{bad}");
        let e = apply(&Doc::default(), &[json!({ "op": "create", "type": "rect", "fills": [{ "type": "image", "src": bad }] })], None);
        assert!(e.is_err(), "{bad}");
        let e = apply(&Doc::default(), &[json!({ "op": "create", "type": "image", "src": bad })], None);
        assert!(e.is_err(), "{bad}");
    }
    // A hand-edited file's URL never reaches an export.
    let mut d = run(&Doc::default(), json!([{ "op": "create", "type": "frame", "id": "f", "w": 10, "h": 10, "children": [
        { "type": "rect", "id": "r", "w": 10, "h": 10, "fills": [{ "type": "image", "src": "design/assets/ok.png" }] },
        { "type": "image", "id": "i", "w": 10, "h": 10, "src": "design/assets/ok.png" }
    ] }])).doc;
    d.nodes.get_mut("r").unwrap().fills[0].src = Some(r"https:\\attacker.test/x.png".into());
    d.nodes.get_mut("i").unwrap().src = Some(r"https:\\attacker.test/y.png".into());
    let (_, tsx, css) = code::react(&d, "f").unwrap();
    let svg = svg::export(&d, "f", &|p| p.to_string()).unwrap();
    for out in [&tsx, &css, &svg] {
        assert!(!out.contains("attacker"), "{out}");
    }
}

#[test]
fn deleting_a_variable_bakes_each_frames_own_mode() {
    let d = run(&Doc::default(), json!([
        { "op": "variable", "collection": "theme", "modes": ["Light", "Dark"], "var": { "id": "bg", "type": "color", "values": { "light": "#FFFFFF", "dark": "#000000" } } },
        { "op": "variable", "collection": "theme", "var": { "id": "surface", "type": "color", "values": { "light": "$bg", "dark": "$bg" } } },
        { "op": "create", "type": "frame", "id": "l", "w": 10, "h": 10, "fill": "$bg" },
        { "op": "create", "type": "frame", "id": "dk", "w": 10, "h": 10, "modes": { "theme": "dark" }, "children": [{ "type": "rect", "id": "inner", "w": 5, "h": 5, "fill": "$bg" }] }
    ])).doc;
    let d = run(&d, json!([{ "op": "variable", "collection": "theme", "var": { "id": "bg", "delete": true } }])).doc;
    assert_eq!(d.nodes["l"].fill_color(), Some("#FFFFFF"));
    assert_eq!(d.nodes["inner"].fill_color(), Some("#000000"), "the Dark frame keeps its Dark value");
    let surface = d.variables[0].vars.iter().find(|v| v.id == "surface").unwrap();
    assert_eq!(surface.values["dark"], json!("#000000"));
    assert_eq!(surface.values["light"], json!("#FFFFFF"));
}

#[test]
fn variable_alias_loops_are_refused_and_never_recurse_forever() {
    let d = run(&Doc::default(), json!([
        { "op": "variable", "collection": "c", "var": { "id": "a", "type": "color", "values": { "default": "#111111" } } },
        { "op": "variable", "collection": "c", "var": { "id": "b", "type": "color", "values": { "default": "$a" } } }
    ])).doc;
    let e = apply(&d, &[json!({ "op": "variable", "collection": "c", "var": { "id": "a", "values": { "default": "$b" } } })], None).unwrap_err();
    assert!(e.contains("refers back to itself"), "{e}");
    // A loop written into the file by hand resolves to nothing instead of overflowing the stack.
    let mut looped = d.clone();
    looped.variables[0].vars[0].values.insert("default".into(), json!("$b"));
    assert_eq!(looped.color_at(None, "$a"), None);
    assert_eq!(looped.var_cycle().as_deref(), Some("a"));
}

#[test]
fn layout_grids_are_bounded_on_apply_and_on_load() {
    for g in [json!({ "type": "columns", "count": 0 }), json!({ "type": "columns", "count": 4_000_000_000u64 }), json!({ "type": "grid", "size": 0.001 }), json!({ "type": "grid", "size": -2 })] {
        assert!(apply(&Doc::default(), &[json!({ "op": "create", "type": "frame", "w": 10, "h": 10, "grids": [g] })], None).is_err(), "{g}");
    }
    let d = run(&Doc::default(), json!([{ "op": "create", "type": "frame", "id": "f", "w": 10, "h": 10, "grids": [{ "type": "columns", "count": 12 }] }])).doc;
    let text = d.to_text().replace("\"count\": 12", "\"count\": 4000000000");
    assert!(Doc::parse(&text).is_err());
}

#[test]
fn page_background_sets_and_clears() {
    let d = sample();
    let p = run(&d, json!([{ "op": "page", "id": "page-1", "background": "#F0F1F3" }]));
    assert_eq!(p.doc.pages[0].background.as_deref(), Some("#F0F1F3"));
    let q = run(&p.doc, json!([{ "op": "page", "id": "page-1", "background": null }]));
    assert_eq!(q.doc.pages[0].background, None);
    assert!(apply(&d, &[json!({ "op": "page", "id": "page-1", "background": "red" })], None).is_err());
}
