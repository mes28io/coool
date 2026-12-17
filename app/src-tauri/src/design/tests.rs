use super::*;
use crate::device::gate::{Act, Dev, Mode, Verdict, decide};
use std::sync::Arc;

fn tmp(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("coool-design-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    std::fs::canonicalize(&d).unwrap()
}

fn agent() -> Author {
    Author { kind: "agent".into(), name: "Claude".into(), chat: Some(3), provider: Some("claude".into()) }
}

#[test]
fn names_and_paths_stay_in_the_projects_design_folder() {
    assert_eq!(rel_of("Home Screen").unwrap(), "design/home-screen.coool-design.json");
    assert_eq!(rel_of("design/app.coool-design.json").unwrap(), "design/app.coool-design.json");
    for bad in ["../x", "/etc/passwd", "design/../../x.coool-design.json", "src/app.coool-design.json", "design/a/b.coool-design.json", "~/x", "design/x.json"] {
        assert!(rel_of(bad).is_err(), "{bad}");
    }
    let root = tmp("paths");
    let outside = tmp("paths-outside");
    std::os::unix::fs::symlink(&outside, root.join("design")).unwrap();
    assert!(inside(&root, "design/a.coool-design.json").unwrap_err().contains("symlink"));
    let d = Designs::default();
    assert!(d.open(None, root.to_str().unwrap(), Some("a"), true).unwrap_err().contains("symlink"));
    assert_eq!(std::fs::read_dir(&outside).unwrap().count(), 0, "nothing written through the link");
    // Exports refuse folders out of the project.
    let r2 = tmp("paths2");
    let doc = coool_core::design::apply(&Doc::default(), &[json!({ "op": "create", "type": "rect", "id": "r" })], None).unwrap().doc;
    for out in ["../x", "/tmp", ".git/hooks", "a/../../b"] {
        assert!(export(&r2, "design/a.coool-design.json", &doc, "r", "svg", Some(out), None).is_err(), "{out}");
    }
    let _ = std::fs::remove_dir_all(&root);
    let _ = std::fs::remove_dir_all(&outside);
    let _ = std::fs::remove_dir_all(&r2);
}

#[test]
fn steps_write_the_file_and_undo_redo_whoever_made_them() {
    let root = tmp("steps");
    let cwd = root.to_str().unwrap();
    let d = Designs::default();
    assert!(d.open(None, cwd, None, false).unwrap_err().contains("no design file"));
    let s = d.apply(None, cwd, "design/main.coool-design.json", &[json!({ "op": "create", "type": "frame", "id": "home", "preset": "iphone" })], "Add frame", &agent(), None, true).unwrap();
    assert_eq!(s.applied.created, ["home"]);
    let path = root.join("design/main.coool-design.json");
    let on_disk = Doc::parse(&std::fs::read_to_string(&path).unwrap()).unwrap();
    assert_eq!(on_disk.nodes["home"].w, 402.0);
    d.apply(None, cwd, "design/main.coool-design.json", &[json!({ "op": "update", "id": "home", "fill": "#000000" })], "Fill", &Author::person(), None, false).unwrap();
    assert_eq!(list(&root).len(), 1);
    // The person's ⌘Z undoes the last step, then the agent's.
    let (_, l) = d.undo(None, cwd, "design/main.coool-design.json", false).unwrap().unwrap();
    assert_eq!(l, "Fill");
    assert_eq!(d.read(None, cwd, "design/main.coool-design.json").unwrap().0.nodes["home"].fill_color(), Some("#FFFFFF"));
    d.undo(None, cwd, "design/main.coool-design.json", false).unwrap();
    assert!(d.read(None, cwd, "design/main.coool-design.json").unwrap().0.nodes.is_empty());
    assert!(Doc::parse(&std::fs::read_to_string(&path).unwrap()).unwrap().nodes.is_empty(), "the file follows");
    assert!(d.undo(None, cwd, "design/main.coool-design.json", false).unwrap().is_none());
    d.undo(None, cwd, "design/main.coool-design.json", true).unwrap();
    d.undo(None, cwd, "design/main.coool-design.json", true).unwrap();
    assert_eq!(d.read(None, cwd, "design/main.coool-design.json").unwrap().0.nodes["home"].fill_color(), Some("#000000"));
    // A failing batch changes nothing, also on disk.
    let before = std::fs::read_to_string(&path).unwrap();
    assert!(d.apply(None, cwd, "design/main.coool-design.json", &[json!({ "op": "create", "type": "rect" }), json!({ "op": "delete", "id": "nope" })], "x", &agent(), None, false).is_err());
    assert_eq!(std::fs::read_to_string(&path).unwrap(), before);
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn an_outside_edit_is_read_again_and_clears_the_history() {
    let root = tmp("outside");
    let cwd = root.to_str().unwrap();
    let d = Designs::default();
    let rel = "design/main.coool-design.json";
    d.apply(None, cwd, rel, &[json!({ "op": "create", "type": "rect", "id": "r" })], "Add", &agent(), None, true).unwrap();
    // An agent's file tools (or git) rewrite the file.
    std::thread::sleep(std::time::Duration::from_millis(20));
    let mut doc = d.read(None, cwd, rel).unwrap().0;
    doc.nodes.get_mut("r").unwrap().w = 333.0;
    std::fs::write(root.join(rel), doc.to_text() + "\n").unwrap();
    let (now, _) = d.read(None, cwd, rel).unwrap();
    assert_eq!(now.nodes["r"].w, 333.0);
    assert!(d.undo(None, cwd, rel, false).unwrap().is_none(), "history cleared");
    // A file that doesn't parse is reported, not overwritten.
    std::fs::write(root.join(rel), "{ nope").unwrap();
    let e = d.apply(None, cwd, rel, &[json!({ "op": "create", "type": "rect" })], "x", &agent(), None, false).err().unwrap();
    assert!(e.contains("not a design file"), "{e}");
    assert_eq!(std::fs::read_to_string(root.join(rel)).unwrap(), "{ nope");
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn the_last_write_wins_and_both_sides_hear_it() {
    let root = tmp("conflict");
    let cwd = root.to_str().unwrap();
    let d = Designs::default();
    let rel = "design/main.coool-design.json";
    d.apply(None, cwd, rel, &[json!({ "op": "create", "type": "rect", "id": "card", "name": "Card" })], "Add", &agent(), None, true).unwrap();
    d.apply(None, cwd, rel, &[json!({ "op": "update", "id": "card", "fill": "#FF0000" })], "Fill", &Author::person(), None, false).unwrap();
    let s = d.apply(None, cwd, rel, &[json!({ "op": "update", "id": "card", "fill": "#00FF00" })], "Fill", &agent(), None, false).unwrap();
    assert_eq!(s.notes.len(), 1, "{:?}", s.notes);
    assert!(s.notes[0].starts_with("You changed fills on “Card”") && s.notes[0].contains("your value replaced theirs"), "{}", s.notes[0]);
    assert_eq!(d.read(None, cwd, rel).unwrap().0.nodes["card"].fill_color(), Some("#00FF00"));
    // The same author again: no note.
    let s = d.apply(None, cwd, rel, &[json!({ "op": "update", "id": "card", "fill": "#0000FF" })], "Fill", &agent(), None, false).unwrap();
    assert!(s.notes.is_empty());
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn exports_and_assets() {
    let root = tmp("export");
    let cwd = root.to_str().unwrap();
    let d = Designs::default();
    let rel = "design/main.coool-design.json";
    d.apply(None, cwd, rel, &[json!({ "op": "create", "type": "frame", "id": "home", "name": "Sign up", "preset": "iphone", "children": [{ "type": "text", "text": "Hi" }] })], "Add", &agent(), None, true).unwrap();
    let (doc, _) = d.read(None, cwd, rel).unwrap();
    let f = export(&root, rel, &doc, "home", "svg", None, None).unwrap();
    assert_eq!(f, ["design/exports/SignUp.svg"]);
    assert!(std::fs::read_to_string(root.join(&f[0])).unwrap().contains(">Hi</tspan>"));
    let png = base64::Engine::encode(&base64::engine::general_purpose::STANDARD, b"\x89PNG\r\n\x1a\nrest");
    assert_eq!(export(&root, rel, &doc, "home", "png", Some("out/shots"), Some(&png)).unwrap(), ["out/shots/SignUp.png"]);
    assert!(export(&root, rel, &doc, "home", "png", None, Some("aGVsbG8=")).is_err(), "not a PNG");
    assert!(export(&root, rel, &doc, "nope", "svg", None, None).is_err());
    // A picture copied in, its size read; a data URL back for the canvas; nothing outside the project served.
    let pic = root.join("pic.png");
    let mut b = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR".to_vec();
    b.extend(200u32.to_be_bytes());
    b.extend(100u32.to_be_bytes());
    b.extend([0u8; 20]);
    std::fs::write(&pic, &b).unwrap();
    let (r, w, h) = import_image(&root, &pic).unwrap();
    assert_eq!((r.as_str(), w, h), ("design/assets/pic.png", 200, 100));
    assert_eq!(import_image(&root, &pic).unwrap().0, "design/assets/pic.png", "the same picture is reused");
    assert!(asset(&root, &r).unwrap().starts_with("data:image/png;base64,"));
    assert!(asset(&root, "../x.png").is_err() && asset(&root, "design/main.coool-design.json").is_err());
    assert!(import_image(&root, &root.join(rel)).is_err());
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn the_tools_through_coool_device() {
    let root = tmp("tools");
    let devices = Arc::new(Devices::default());
    devices.mcp.set_cwd(5, root.to_str().unwrap());
    let call = |name: &str, a: Value| crate::device::mcp::call_tool(&devices, 5, name, &a).map(|c| c[0]["text"].as_str().unwrap_or("").to_string());
    assert!(call("design_read", json!({})).unwrap_err().contains("no design file yet"));
    let t = call(
        "design_apply",
        json!({ "label": "Sign-in screen", "ops": [
            { "op": "create", "type": "frame", "id": "home", "name": "Home", "preset": "iphone", "layout": { "dir": "column", "gap": 12, "padding": 24 }, "children": [
                { "type": "frame", "id": "btn", "name": "Button", "fill": "#2F6BFF", "radius": 10, "layout": { "dir": "row", "padding": [10, 16] }, "sizing": { "w": "hug", "h": "hug" },
                  "children": [{ "type": "text", "id": "label", "text": "Sign in", "fill": "#FFFFFF" }] } ] },
            { "op": "component", "id": "btn" },
            { "op": "instance", "component": "btn", "id": "b1", "parent": "home" },
            { "op": "instance", "component": "btn", "id": "b2", "parent": "home", "overrides": { "label": { "text": "Create account" } } }
        ] }),
    )
    .unwrap();
    assert!(t.starts_with("Applied 4 ops to design/main.coool-design.json as one step “Sign-in screen”"), "{t}");
    assert!(t.contains("created: [home] [btn] [label] [b1] [b2]") || t.contains("created: [home]"), "{t}");
    assert!(t.contains("[home] frame \"Home\" 0,0 402x874"), "{t}");
    let r = call("design_read", json!({ "node": "b2" })).unwrap();
    assert!(r.contains("[b2.label] text") && r.contains("\"Create account\"") && r.contains("overrides=text"), "{r}");
    // No panel: nothing selected; the person's view arrives with design_sync.
    assert!(call("design_context", json!({})).unwrap().contains("isn't showing"));
    devices.design.sync(View {
        chat: 5,
        cwd: root.to_str().unwrap().into(),
        rel: "design/main.coool-design.json".into(),
        page: "page-1".into(),
        selection: vec!["b2".into()],
        pins: vec![Pin { n: 1, node: Some("b1".into()), x: 40.0, y: 100.0, note: Some("make this bigger".into()) }],
        viewport: Viewport { x: -20.0, y: -20.0, w: 800.0, h: 900.0, zoom: 0.75 },
    });
    let c = call("design_context", json!({})).unwrap();
    assert!(c.contains("Selection (1):\n  [b2] instance of [btn]"), "{c}");
    assert!(c.contains("#1 at 40,100 on the page on [b1]") && c.contains("\"make this bigger\""), "{c}");
    assert!(c.contains("at 75%"), "{c}");
    let sel = call("design_read", json!({ "selection": true })).unwrap();
    assert!(sel.contains("selection (1):"), "{sel}");
    // Exports in Rust need no window; a render does.
    let e = call("design_export", json!({ "node": "home", "format": "svg" })).unwrap();
    assert!(e.starts_with("Wrote design/exports/Home.svg"), "{e}");
    assert!(call("design_render", json!({})).unwrap_err().contains("window"));
    assert!(call("design_apply", json!({ "file": "../../etc/x", "ops": [{ "op": "create", "type": "rect" }] })).is_err());
    assert!(call("design_apply", json!({ "ops": [{ "op": "update", "id": "nope", "fill": "#000" }] })).unwrap_err().contains("Nothing was changed"));
    // Comments: the agent's reply is signed with its name; design_comments reads the thread.
    call("design_apply", json!({ "ops": [{ "op": "comment", "node": "b1", "x": 4, "y": 4, "text": "Bigger?" }] })).unwrap();
    call("design_apply", json!({ "ops": [{ "op": "comment", "reply": "c1", "text": "Made it 52 tall" }] })).unwrap();
    let cm = call("design_comments", json!({})).unwrap();
    assert!(cm.contains("1 comment thread") && cm.contains("#c1 on [b1]") && cm.contains("Claude (just now): Made it 52 tall"), "{cm}");
    call("design_apply", json!({ "ops": [{ "op": "comment", "id": "c1", "resolve": true }] })).unwrap();
    assert!(call("design_comments", json!({})).unwrap().contains("0 comment threads (1 resolved hidden"));
    // Pointing changes nothing and checks the node.
    let p = call("design_point", json!({ "node": "b1", "say": "this one" })).unwrap();
    assert!(p.contains("points at [b1]") && p.contains("\"this one\""), "{p}");
    assert!(call("design_point", json!({ "node": "ghost" })).is_err());
    assert!(call("design_point", json!({})).is_err());
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn the_first_design_change_in_a_chat_asks_once() {
    let Verdict::Ask(c) = decide(Mode::Ask, &Default::default(), &Default::default(), None, &Act::new(Dev::Design, "Add frame in design/main.coool-design.json")) else { panic!("asks") };
    assert_eq!(c.dev, Dev::Design);
    assert!(c.lead.contains("the Design panel"), "{}", c.lead);
    assert!(matches!(decide(Mode::Free, &Default::default(), &Default::default(), None, &Act::new(Dev::Design, "x")), Verdict::Allow));
}

#[test]
fn writes_never_follow_links_and_refuse_outside_changes() {
    let root = tmp("fsx");
    let outside = tmp("fsx-outside");
    let rel = "design/main.coool-design.json";
    // A file that is a symlink is replaced by the write, never written through.
    std::fs::create_dir_all(root.join("design")).unwrap();
    std::fs::write(outside.join("target"), "keep").unwrap();
    std::os::unix::fs::symlink(outside.join("target"), root.join("design/x.svg")).unwrap();
    write_in(&root, "design/x.svg", b"<svg/>", Expect::Any).unwrap();
    assert_eq!(std::fs::read_to_string(outside.join("target")).unwrap(), "keep");
    assert!(!std::fs::symlink_metadata(root.join("design/x.svg")).unwrap().file_type().is_symlink());
    // A folder swapped for a link is refused, whatever was checked before.
    std::fs::rename(root.join("design"), root.join("old")).unwrap();
    std::os::unix::fs::symlink(&outside, root.join("design")).unwrap();
    assert!(write_in(&root, rel, b"{}", Expect::Any).unwrap_err().contains("symlink"));
    assert_eq!(std::fs::read_dir(&outside).unwrap().count(), 1, "nothing landed outside");
    std::fs::remove_file(root.join("design")).unwrap();
    std::fs::rename(root.join("old"), root.join("design")).unwrap();
    // Temporary names are fresh each time, and none are left behind.
    let a = write_in(&root, rel, b"one", Expect::Is(None)).unwrap();
    assert!(write_in(&root, rel, b"two", Expect::Is(None)).unwrap_err().contains(CHANGED_OUTSIDE));
    std::fs::write(root.join(rel), "oNe").unwrap(); // same length, an outside rewrite
    assert!(write_in(&root, rel, b"two", Expect::Is(Some(a))).unwrap_err().contains(CHANGED_OUTSIDE));
    assert_eq!(std::fs::read_to_string(root.join(rel)).unwrap(), "oNe", "the outside change is kept");
    assert!(std::fs::read_dir(root.join("design")).unwrap().flatten().all(|e| !e.file_name().to_string_lossy().contains(".tmp-")));
    let _ = std::fs::remove_dir_all(&root);
    let _ = std::fs::remove_dir_all(&outside);
}

#[test]
fn same_length_outside_edits_reload_and_a_racing_save_is_refused() {
    let root = tmp("outside2");
    let cwd = root.to_str().unwrap();
    let rel = "design/main.coool-design.json";
    let d = Designs::default();
    d.apply(None, cwd, rel, &[json!({ "op": "create", "type": "rect", "id": "r", "fill": "#111111" })], "Add", &agent(), None, true).unwrap();
    let text = std::fs::read_to_string(root.join(rel)).unwrap();
    std::fs::write(root.join(rel), text.replace("#111111", "#222222")).unwrap();
    assert_eq!(d.read(None, cwd, rel).unwrap().0.nodes["r"].fill_color(), Some("#222222"), "a same-length rewrite is seen");
    // Touching the file without changing it keeps the history.
    d.apply(None, cwd, rel, &[json!({ "op": "update", "id": "r", "x": 5 })], "Move", &agent(), None, false).unwrap();
    let same = std::fs::read(root.join(rel)).unwrap();
    std::fs::write(root.join(rel), &same).unwrap();
    assert!(d.undo(None, cwd, rel, false).unwrap().is_some(), "the same bytes: history kept");
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn first_edits_racing_share_one_document() {
    let root = tmp("race");
    let cwd = root.to_str().unwrap().to_string();
    let d = Arc::new(Designs::default());
    let hs: Vec<_> = (0..8)
        .map(|i| {
            let (d, cwd) = (d.clone(), cwd.clone());
            std::thread::spawn(move || d.apply(None, &cwd, "design/main.coool-design.json", &[json!({ "op": "create", "type": "rect", "id": format!("r{i}") })], "Add", &agent(), None, true).unwrap())
        })
        .collect();
    for h in hs {
        h.join().unwrap();
    }
    let on_disk = Doc::parse(&std::fs::read_to_string(root.join("design/main.coool-design.json")).unwrap()).unwrap();
    assert_eq!(on_disk.nodes.len(), 8, "every first edit landed");
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn a_failed_undo_write_keeps_the_step() {
    use std::os::unix::fs::PermissionsExt;
    let root = tmp("undofail");
    let cwd = root.to_str().unwrap();
    let rel = "design/main.coool-design.json";
    let d = Designs::default();
    d.apply(None, cwd, rel, &[json!({ "op": "create", "type": "rect", "id": "r" })], "Add", &agent(), None, true).unwrap();
    let dir = root.join("design");
    std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o555)).unwrap();
    let failed = d.undo(None, cwd, rel, false);
    std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o755)).unwrap();
    assert!(failed.is_err(), "the write failed");
    assert_eq!(d.undo(None, cwd, rel, false).unwrap().unwrap().1, "Add", "the step is still there");
    assert!(d.read(None, cwd, rel).unwrap().0.nodes.is_empty());
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn measuring_and_reading_never_write() {
    let root = tmp("measure");
    let cwd = root.to_str().unwrap();
    let rel = "design/main.coool-design.json";
    let d = Designs::default();
    d.apply(None, cwd, rel, &[json!({ "op": "create", "type": "text", "id": "t", "text": "Hello" })], "Add", &agent(), None, true).unwrap();
    let before = std::fs::read(root.join(rel)).unwrap();
    d.measure(None, cwd, rel, &BTreeMap::from([("t".to_string(), (61.0, 20.0))])).unwrap();
    d.read(None, cwd, rel).unwrap();
    assert_eq!(std::fs::read(root.join(rel)).unwrap(), before, "the file is untouched");
    assert_eq!(d.read(None, cwd, rel).unwrap().0.nodes["t"].w, 61.0, "the panel's size is used");
    // The next real step writes it.
    d.apply(None, cwd, rel, &[json!({ "op": "update", "id": "t", "x": 4 })], "Move", &agent(), None, false).unwrap();
    assert_eq!(Doc::parse(&std::fs::read_to_string(root.join(rel)).unwrap()).unwrap().nodes["t"].w, 61.0);
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn exports_write_both_files_or_neither_and_skip_repository_folders() {
    let root = tmp("export2");
    let doc = coool_core::design::apply(&Doc::default(), &[json!({ "op": "create", "type": "frame", "id": "f", "name": "Card", "w": 100, "h": 50 })], None).unwrap().doc;
    for out in [".GIT/refs/heads", "src/.Git", ".hg", "x/.SVN/y", "node_modules/a", ".jj"] {
        assert!(export(&root, "design/a.coool-design.json", &doc, "f", "svg", Some(out), None).is_err(), "{out}");
    }
    // The CSS name is taken by a folder: the TSX isn't written either.
    std::fs::create_dir_all(root.join("ui/Card.css")).unwrap();
    assert!(export(&root, "design/a.coool-design.json", &doc, "f", "react", Some("ui"), None).is_err());
    assert!(!root.join("ui/Card.tsx").exists(), "neither file");
    std::fs::remove_dir(root.join("ui/Card.css")).unwrap();
    assert_eq!(export(&root, "design/a.coool-design.json", &doc, "f", "react", Some("ui"), None).unwrap(), ["ui/Card.tsx", "ui/Card.css"]);
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn helpers_acting_for_a_lead_get_no_design_tools() {
    let root = tmp("helper");
    let devices = Arc::new(Devices::default());
    devices.mcp.set_cwd(5, root.to_str().unwrap());
    let _g = crate::device::gate::acting_as(Some(9));
    let e = crate::device::mcp::call_tool(&devices, 5, "design_read", &json!({})).unwrap_err();
    assert!(e.contains("helper"), "{e}");
    drop(_g);
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn jpg_and_pdf_exports_are_real_files() {
    let root = tmp("export-jpg-pdf");
    let cwd = root.to_str().unwrap();
    let d = Designs::default();
    let rel = "design/main.coool-design.json";
    d.apply(None, cwd, rel, &[json!({ "op": "create", "type": "frame", "id": "home", "name": "Card", "w": 300, "h": 200 })], "Add", &agent(), None, true).unwrap();
    let (doc, _) = d.read(None, cwd, rel).unwrap();
    // A minimal JPEG head: SOI, an APP0 segment, then SOF0 with 600 × 400.
    let mut jpg = vec![0xFF, 0xD8, 0xFF, 0xE0, 0x00, 0x04, 0x00, 0x00, 0xFF, 0xC0, 0x00, 0x11, 0x08];
    jpg.extend(400u16.to_be_bytes());
    jpg.extend(600u16.to_be_bytes());
    jpg.extend([3, 1, 0x22, 0, 2, 0x11, 1, 3, 0x11, 1, 0xFF, 0xD9]);
    assert_eq!(jpeg_size(&jpg), Some((600, 400)));
    assert_eq!(jpeg_size(b"\x89PNG"), None);
    let b64 = base64::Engine::encode(&base64::engine::general_purpose::STANDARD, &jpg);
    assert_eq!(export(&root, rel, &doc, "home", "jpg", None, Some(&b64)).unwrap(), ["design/exports/Card.jpg"]);
    assert_eq!(std::fs::read(root.join("design/exports/Card.jpg")).unwrap(), jpg);
    assert_eq!(export(&root, rel, &doc, "home", "pdf", None, Some(&b64)).unwrap(), ["design/exports/Card.pdf"]);
    let pdf = std::fs::read(root.join("design/exports/Card.pdf")).unwrap();
    let text = String::from_utf8_lossy(&pdf);
    assert!(pdf.starts_with(b"%PDF-1.4") && text.trim_end().ends_with("%%EOF"));
    assert!(text.contains("/MediaBox [0 0 300 200]") && text.contains("/Width 600 /Height 400") && text.contains("/DCTDecode"), "{text}");
    // The xref offsets (in bytes) point at their objects.
    let find = |pat: &[u8]| pdf.windows(pat.len()).position(|w| w == pat).unwrap();
    let xref = find(b"\nxref\n") + 1;
    let tail = String::from_utf8(pdf[xref..].to_vec()).unwrap();
    let start: usize = tail[tail.find("startxref\n").unwrap() + 10..].lines().next().unwrap().parse().unwrap();
    assert_eq!(start, xref);
    for (k, line) in tail.lines().skip(3).take(5).enumerate() {
        let off: usize = line[..10].parse().unwrap();
        assert!(pdf[off..].starts_with(format!("{} 0 obj", k + 1).as_bytes()), "object {}", k + 1);
    }
    let png = base64::Engine::encode(&base64::engine::general_purpose::STANDARD, b"\x89PNG\r\n\x1a\nrest");
    assert!(export(&root, rel, &doc, "home", "pdf", None, Some(&png)).is_err(), "a PDF needs a JPEG");
}

#[test]
fn exports_never_replace_the_persons_own_files_unasked() {
    let root = tmp("export-own");
    let rel = "design/a.coool-design.json";
    let doc = coool_core::design::apply(&Doc::default(), &[json!({ "op": "create", "type": "frame", "id": "f", "name": "App", "w": 100, "h": 50 })], None).unwrap().doc;
    std::fs::create_dir_all(root.join("src")).unwrap();
    std::fs::write(root.join("src/App.tsx"), "real app").unwrap();
    assert_eq!(export_names(&doc, "f", "react", Some("src")).unwrap(), ["src/App.tsx", "src/App.css"]);
    assert_eq!(export_conflicts(&root, &export_names(&doc, "f", "react", Some("src")).unwrap()), ["src/App.tsx"]);
    let e = export_to(&root, rel, &doc, "f", "react", Some("src"), None, false).unwrap_err();
    assert!(e.contains("src/App.tsx already exists") && e.contains("overwrite"), "{e}");
    assert_eq!(std::fs::read_to_string(root.join("src/App.tsx")).unwrap(), "real app");
    assert!(!root.join("src/App.css").exists(), "nothing written");
    // With overwrite it goes, and from then on the files are design's own: a second export needs no flag.
    assert_eq!(export_to(&root, rel, &doc, "f", "react", Some("src"), None, true).unwrap(), ["src/App.tsx", "src/App.css"]);
    assert!(std::fs::read_to_string(root.join("design/.exports.json")).unwrap().contains("src/App.tsx"));
    assert!(export_to(&root, rel, &doc, "f", "react", Some("src"), None, false).is_ok());
    // design/exports is design's own folder: re-exporting there is always fine.
    std::fs::create_dir_all(root.join("design/exports")).unwrap();
    std::fs::write(root.join("design/exports/App.svg"), "old").unwrap();
    assert!(export_to(&root, rel, &doc, "f", "svg", None, None, false).is_ok());
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn the_watch_reloads_outside_edits_ignores_our_own_writes_and_reports_a_gone_file() {
    let root = tmp("watch");
    let cwd = root.to_str().unwrap();
    let d = Designs::default();
    let rel = "design/main.coool-design.json";
    d.apply(None, cwd, rel, &[json!({ "op": "create", "type": "rect", "id": "r" })], "Add", &agent(), None, true).unwrap();
    let v = d.read(None, cwd, rel).unwrap().1;
    // Our own write: nothing to reload, the history stays.
    assert!(d.check(None, cwd, rel).unwrap());
    assert_eq!(d.read(None, cwd, rel).unwrap().1, v);
    d.apply(None, cwd, rel, &[json!({ "op": "create", "type": "rect", "id": "q" })], "Add", &agent(), None, false).unwrap();
    let v = d.read(None, cwd, rel).unwrap().1;
    // Same bytes written from outside (a touch, a checkout of the same content): no reload.
    std::thread::sleep(std::time::Duration::from_millis(20));
    let same = std::fs::read(root.join(rel)).unwrap();
    std::fs::write(root.join(rel), &same).unwrap();
    assert!(d.check(None, cwd, rel).unwrap());
    assert_eq!(d.read(None, cwd, rel).unwrap().1, v, "same content, same version");
    // A different content: reloaded by the watch alone (no other call), history cut.
    let mut doc = d.read(None, cwd, rel).unwrap().0;
    doc.nodes.get_mut("r").unwrap().w = 411.0;
    std::fs::write(root.join(rel), doc.to_text() + "\n").unwrap();
    assert!(d.check(None, cwd, rel).unwrap());
    let (now, v2) = d.read(None, cwd, rel).unwrap();
    assert_eq!(now.nodes["r"].w, 411.0);
    assert!(v2 > v);
    assert!(d.undo(None, cwd, rel, false).unwrap().is_none());
    // A file that doesn't parse: an error, the open document kept.
    std::fs::write(root.join(rel), "{ nope").unwrap();
    assert!(d.check(None, cwd, rel).is_err());
    // Deleted: reported as gone, no crash; back again: read again.
    std::fs::remove_file(root.join(rel)).unwrap();
    assert!(!d.check(None, cwd, rel).unwrap());
    assert!(!d.check(None, cwd, rel).unwrap());
    doc.nodes.get_mut("r").unwrap().w = 55.0;
    std::fs::write(root.join(rel), doc.to_text() + "\n").unwrap();
    assert!(d.check(None, cwd, rel).unwrap());
    assert_eq!(d.read(None, cwd, rel).unwrap().0.nodes["r"].w, 55.0);
    let _ = std::fs::remove_dir_all(&root);
}
