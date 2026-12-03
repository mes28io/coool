//! The agent's instructions in a 3D project (`CLAUDE.md`, `AGENTS.md`, the stock `skills/`), written by coool
//! itself, outside the wall, before the engine starts (APP_SPEC "3D safety"). The engine runs with `--no-docs` and
//! the wall never lets it write them ([`super::wall::NOTES`]), so a script inside can't plant instructions.
//!
//! What coool writes is what the engine would have written (`blender/davids_bridge/headless/engine.py`
//! `write_agent_docs`): the add-on's stock text (`templates/AGENTS.md`, `{name}` = the project's `.blend` name, last
//! line `<!-- davids-docs N -->`) and its stock skills (`skills/<name>/`, copied when missing, frontmatter made sure).
//! The add-on folder is read-only inside the wall (`~/.davids/blender` is one of `Spec::code_places`).
//!
//! An existing file is replaced only while it is an unedited stock text of an older version (the engine's own earlier
//! texts, known here exactly, optionally with coool 0.6.0's read-only line at the end, which is dropped); anything a
//! person wrote or edited stays as it is. `skills/project-*` (the owner's rules) and existing skills are never
//! touched. Nothing here follows a symlink: a linked `CLAUDE.md`, `AGENTS.md`, `skills` or skill is left alone.

use std::path::{Path, PathBuf};

/// The line coool 0.6.0 added at the end of the engine's own `CLAUDE.md` / `AGENTS.md` (no longer written).
pub const OLD_MARK: &str = "<!-- coool: this file is read-only for the 3D engine -->";

/// The engine's earlier stock texts, `{name}` for the project's name (taken from the engine's source; `3` is the
/// first with a version line). A file equal to one of these (or to the current template) was never edited.
const KNOWN: &[&str] = &[include_str!("stock/AGENTS-stub.md"), include_str!("stock/AGENTS-1.md"), include_str!("stock/AGENTS-2.md"), include_str!("stock/AGENTS-3.md")];

/// The largest instruction file coool reads to compare (a stock text is ~2 KB).
const MAX_DOC: u64 = 64 * 1024;

/// The add-on folder (`…/blender/davids_bridge`) the engine at `bin` runs: a development build's (`<binary>/../blender`,
/// up to four folders up, as the engine looks), else the installed one in `~/.davids/blender`.
pub fn addon_dir(bin: &Path, home: &Path) -> PathBuf {
    let davids = home.join(".davids");
    let bin_c = std::fs::canonicalize(bin).unwrap_or_else(|_| bin.to_path_buf());
    let davids_c = std::fs::canonicalize(&davids).unwrap_or_else(|_| davids.clone());
    if !bin_c.starts_with(&davids_c) {
        let mut up = bin_c.parent().map(Path::to_path_buf);
        for _ in 0..4 {
            let Some(d) = up else { break };
            let a = d.join("blender/davids_bridge");
            if a.join("templates/AGENTS.md").is_file() {
                return a;
            }
            up = d.parent().map(Path::to_path_buf);
        }
    }
    davids.join("blender/davids_bridge")
}

/// The `.blend` name the engine gives a new project folder (`engine.py` `project_file_name`): lower case, runs of
/// anything but `a-z0-9._-` as one dash, no dashes or dots at the ends, else "scene".
pub fn project_file_name(folder_name: &str) -> String {
    let low = folder_name.trim().to_lowercase();
    let mut s = String::new();
    let mut dash = false;
    for c in low.chars() {
        if c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, '.' | '_' | '-') {
            s.push(c);
            dash = false;
        } else if !dash {
            s.push('-');
            dash = true;
        }
    }
    let t = s.trim_matches(|c| c == '-' || c == '.');
    if t.is_empty() { "scene".into() } else { t.to_string() }
}

/// The name the engine fills `{name}` with: the stem of the `.blend` it opens (`project.rs` `pick_blend`: the one
/// named like the folder, else the newest), or the name it gives a new one.
pub fn blend_name(project: &Path) -> String {
    let folder = project.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let mut blends: Vec<(std::time::SystemTime, PathBuf)> = std::fs::read_dir(project)
        .map(|rd| rd.flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|e| e == "blend")).map(|p| (std::fs::metadata(&p).and_then(|m| m.modified()).unwrap_or(std::time::UNIX_EPOCH), p)).collect())
        .unwrap_or_default();
    let want = folder.to_lowercase().replace(' ', "-");
    let stem = |p: &Path| p.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    if let Some((_, p)) = blends.iter().find(|(_, p)| stem(p).to_lowercase() == want) {
        return stem(p);
    }
    blends.sort();
    blends.pop().map(|(_, p)| stem(&p)).unwrap_or_else(|| project_file_name(&folder))
}

/// N of a text's last line `<!-- davids-docs N -->`.
pub fn docs_version(text: &str) -> Option<u32> {
    let last = text.trim_end().lines().last()?.trim();
    last.strip_prefix("<!-- davids-docs ")?.strip_suffix(" -->")?.trim().parse().ok()
}

/// `text` without coool 0.6.0's line at its end (and whether it had one).
fn strip_old_mark(text: &str) -> (String, bool) {
    let t = text.trim_end();
    match t.strip_suffix(OLD_MARK) {
        Some(rest) => (format!("{}\n", rest.trim_end_matches('\n')), true),
        None => (text.to_string(), false),
    }
}

/// What to do with an existing `CLAUDE.md` / `AGENTS.md` whose text is `cur`, given the current stock text `stock`
/// (version `n`) for project `name`: Some(new text) to replace it, None to leave it.
pub fn update_for(cur: &str, stock: &str, n: u32, name: &str) -> Option<String> {
    let (base, marked) = strip_old_mark(cur);
    if base == stock {
        // The current text, with 0.6.0's line: the line goes.
        return marked.then(|| stock.to_string());
    }
    // A stock text of an older version: the engine's earlier texts exactly (never one a person edited).
    if docs_version(&base).is_some_and(|m| m >= n) {
        return None;
    }
    KNOWN.iter().any(|k| docs_version(k).is_none_or(|m| m < n) && k.replace("{name}", name) == base).then(|| stock.to_string())
}

/// Writes `data` to `path` through a new file in the same folder and a rename (never through a link at `path`).
pub fn write_atomic(path: &Path, data: &[u8]) -> std::io::Result<()> {
    use std::io::Write;
    let dir = path.parent().ok_or_else(|| std::io::Error::other("no folder"))?;
    let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let tmp = dir.join(format!(".{name}.coool-{}-{}", std::process::id(), crate::device::mcp::random_token().chars().take(8).collect::<String>()));
    let r = (|| {
        let mut f = std::fs::OpenOptions::new().write(true).create_new(true).open(&tmp)?;
        f.write_all(data)?;
        f.sync_all()?;
        std::fs::rename(&tmp, path)
    })();
    if r.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    r
}

/// What [`prepare`] did, one short phrase each.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Report {
    pub wrote: Vec<String>,
    pub left: Vec<String>,
}

/// The stock instructions for `project` (canonical) from the add-on at `addon`: `CLAUDE.md` / `AGENTS.md` made or
/// updated, missing stock skills copied. Never fails the engine's start: what can't be done is in the report.
pub fn prepare(project: &Path, addon: &Path) -> Report {
    let mut r = Report::default();
    match std::fs::read_to_string(addon.join("templates/AGENTS.md")) {
        Ok(tpl) => match docs_version(&tpl) {
            Some(n) => {
                let stock = tpl.replace("{name}", &blend_name(project));
                for f in ["CLAUDE.md", "AGENTS.md"] {
                    let p = project.join(f);
                    match std::fs::symlink_metadata(&p) {
                        Err(e) if e.kind() == std::io::ErrorKind::NotFound => match write_atomic(&p, stock.as_bytes()) {
                            Ok(()) => r.wrote.push(format!("{f} (new)")),
                            Err(e) => r.left.push(format!("{f}: {e}")),
                        },
                        Err(e) => r.left.push(format!("{f}: {e}")),
                        Ok(m) if m.file_type().is_symlink() => r.left.push(format!("{f}: a symlink, not followed")),
                        Ok(m) if !m.is_file() || m.len() > MAX_DOC => r.left.push(format!("{f}: not a stock text")),
                        Ok(_) => {
                            let Ok(cur) = std::fs::read_to_string(&p) else {
                                r.left.push(format!("{f}: not text"));
                                continue;
                            };
                            match update_for(&cur, &stock, n, &blend_name(project)) {
                                Some(t) => match write_atomic(&p, t.as_bytes()) {
                                    Ok(()) => r.wrote.push(format!("{f} (updated to stock text {n})")),
                                    Err(e) => r.left.push(format!("{f}: {e}")),
                                },
                                None if cur == stock => {}
                                None => r.left.push(format!("{f}: the person's own text, kept")),
                            }
                        }
                    }
                }
            }
            None => r.left.push("the add-on's stock text has no version line".into()),
        },
        Err(e) => r.left.push(format!("no stock text in {} ({e})", addon.display())),
    }
    copy_skills(project, &addon.join("skills"), &mut r);
    r
}

/// The add-on's skills the project lacks (`engine.py` / `history.py` `install_skills`): each folder copied whole,
/// then its frontmatter made sure. Existing skills and `project-*` are never touched.
fn copy_skills(project: &Path, src: &Path, r: &mut Report) {
    let Ok(rd) = std::fs::read_dir(src) else { return };
    let mut names: Vec<String> = rd
        .flatten()
        .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()))
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|n| !n.starts_with('.') && n != "__pycache__" && !n.starts_with("project-"))
        .collect();
    names.sort();
    if names.is_empty() {
        return;
    }
    let dst_root = project.join("skills");
    match std::fs::symlink_metadata(&dst_root) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            if let Err(e) = std::fs::create_dir(&dst_root) {
                r.left.push(format!("skills/: {e}"));
                return;
            }
        }
        Ok(m) if m.is_dir() => {}
        Ok(_) => {
            r.left.push("skills: not a folder (or a symlink), not followed".into());
            return;
        }
        Err(e) => {
            r.left.push(format!("skills/: {e}"));
            return;
        }
    }
    for n in names {
        let dst = dst_root.join(&n);
        if std::fs::symlink_metadata(&dst).is_ok() {
            continue;
        }
        // Copied beside it under a temporary name, then renamed in: a skill is there whole or not at all.
        let tmp = dst_root.join(format!(".{n}.coool-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        let res = copy_tree(&src.join(&n), &tmp).and_then(|_| ensure_frontmatter(&tmp, &n)).and_then(|_| std::fs::rename(&tmp, &dst));
        match res {
            Ok(()) => r.wrote.push(format!("skills/{n}")),
            Err(e) => {
                let _ = std::fs::remove_dir_all(&tmp);
                r.left.push(format!("skills/{n}: {e}"));
            }
        }
    }
}

/// Copies the folder `src` to the new folder `dst`: files and folders only (no links), without `__pycache__` and
/// `.DS_Store`.
fn copy_tree(src: &Path, dst: &Path) -> std::io::Result<()> {
    std::fs::create_dir(dst)?;
    for e in std::fs::read_dir(src)?.flatten() {
        let name = e.file_name();
        if name == "__pycache__" || name == ".DS_Store" {
            continue;
        }
        let t = e.file_type()?;
        if t.is_dir() {
            copy_tree(&e.path(), &dst.join(&name))?;
        } else if t.is_file() {
            std::fs::copy(e.path(), dst.join(&name))?;
        }
    }
    Ok(())
}

/// `(simple key: value pairs, body)` of a text with YAML frontmatter (`history.py` `_frontmatter`).
fn frontmatter(text: &str) -> (Option<Vec<(String, String)>>, String) {
    if !text.starts_with("---") {
        return (None, text.to_string());
    }
    let Some(end) = text[3..].find("\n---").map(|i| i + 3) else { return (None, text.to_string()) };
    let meta = text[3..end].trim_matches('\n').lines().filter_map(|l| l.split_once(':')).map(|(k, v)| (k.trim().to_string(), v.trim().to_string())).collect();
    let body = text[end + 1..].find('\n').map(|i| text[end + 1 + i + 1..].to_string()).unwrap_or_default();
    (Some(meta), body)
}

/// A skill's `SKILL.md` gets `name` / `description` frontmatter when it lacks them (`history.py` `_ensure_frontmatter`).
fn ensure_frontmatter(dir: &Path, folder: &str) -> std::io::Result<()> {
    let p = dir.join("SKILL.md");
    let Ok(text) = std::fs::read_to_string(&p) else { return Ok(()) };
    let (meta, body) = frontmatter(&text);
    let get = |k: &str| meta.as_ref().and_then(|m| m.iter().find(|(a, _)| a == k).map(|(_, v)| v.clone())).filter(|v| !v.is_empty());
    if get("name").is_some() && get("description").is_some() {
        return Ok(());
    }
    let name = get("name").unwrap_or_else(|| folder.to_string());
    let desc = get("description").unwrap_or_else(|| body.lines().map(str::trim).find(|s| !s.is_empty() && !s.starts_with('#') && !s.starts_with("<!--")).map(String::from).unwrap_or_else(|| name.clone()));
    let body = if meta.is_none() { body.trim_start_matches('\n').to_string() } else { body };
    std::fs::write(&p, format!("---\nname: {name}\ndescription: {desc}\n---\n{body}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp(n: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("coool-docs-{n}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        std::fs::canonicalize(&d).unwrap()
    }

    /// An add-on folder like the engine's: the stock text at version `n` and two skills (one without frontmatter).
    fn addon(base: &Path, n: u32) -> PathBuf {
        let a = base.join("addon/blender/davids_bridge");
        std::fs::create_dir_all(a.join("templates")).unwrap();
        let v3 = include_str!("stock/AGENTS-3.md");
        let text = if n == 3 { v3.to_string() } else { v3.replace("<!-- davids-docs 3 -->", &format!("Rule {n}.\n\n<!-- davids-docs {n} -->")) };
        std::fs::write(a.join("templates/AGENTS.md"), text).unwrap();
        std::fs::create_dir_all(a.join("skills/blender-modelling/refs")).unwrap();
        std::fs::write(a.join("skills/blender-modelling/SKILL.md"), "---\nname: blender-modelling\ndescription: Use when modelling.\n---\n# Modelling\n").unwrap();
        std::fs::write(a.join("skills/blender-modelling/refs/a.md"), "ref").unwrap();
        std::fs::create_dir_all(a.join("skills/plain")).unwrap();
        std::fs::write(a.join("skills/plain/SKILL.md"), "# Plain\n\nDo plain things.\n").unwrap();
        std::fs::create_dir_all(a.join("skills/__pycache__")).unwrap();
        std::fs::write(a.join("skills/README.md"), "not a skill").unwrap();
        a
    }

    #[test]
    fn names_as_the_engine_gives_them() {
        assert_eq!(project_file_name("Garden Shed"), "garden-shed");
        assert_eq!(project_file_name("  My  House!! "), "my-house");
        assert_eq!(project_file_name("..x.."), "x");
        assert_eq!(project_file_name("家"), "scene");
        assert_eq!(project_file_name("a.b_c-d"), "a.b_c-d");
        let d = tmp("name");
        let p = d.join("Garden Shed");
        std::fs::create_dir_all(&p).unwrap();
        assert_eq!(blend_name(&p), "garden-shed");
        std::fs::write(p.join("other.blend"), "x").unwrap();
        assert_eq!(blend_name(&p), "other");
        std::thread::sleep(std::time::Duration::from_millis(20));
        std::fs::write(p.join("newer.blend"), "x").unwrap();
        std::fs::write(p.join("newest.BLEND"), "x").unwrap();
        assert_eq!(blend_name(&p), "newer", "the newest .blend (extension in lower case, as the engine reads it)");
        std::thread::sleep(std::time::Duration::from_millis(20));
        std::fs::write(p.join("Garden-Shed.blend"), "x").unwrap();
        std::thread::sleep(std::time::Duration::from_millis(20));
        std::fs::write(p.join("z.blend"), "x").unwrap();
        assert_eq!(blend_name(&p), "Garden-Shed", "the one named like the folder wins");
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn a_new_project_gets_the_stock_text_and_skills() {
        let d = tmp("new");
        let a = addon(&d, 3);
        let p = d.join("House");
        std::fs::create_dir_all(&p).unwrap();
        let r = prepare(&p, &a);
        let stock = include_str!("stock/AGENTS-3.md").replace("{name}", "house");
        assert_eq!(std::fs::read_to_string(p.join("CLAUDE.md")).unwrap(), stock);
        assert_eq!(std::fs::read_to_string(p.join("AGENTS.md")).unwrap(), stock);
        assert!(stock.starts_with("# house\n"));
        assert_eq!(std::fs::read_to_string(p.join("skills/blender-modelling/refs/a.md")).unwrap(), "ref");
        assert!(std::fs::read_to_string(p.join("skills/plain/SKILL.md")).unwrap().starts_with("---\nname: plain\ndescription: Do plain things.\n---\n# Plain"));
        assert!(!p.join("skills/__pycache__").exists() && !p.join("skills/README.md").exists());
        assert_eq!(r.wrote.len(), 4, "{r:?}");
        // No temporary names left behind.
        assert!(std::fs::read_dir(&p).unwrap().chain(std::fs::read_dir(p.join("skills")).unwrap()).flatten().all(|e| !e.file_name().to_string_lossy().contains("coool")));
        // A second run changes nothing.
        let r2 = prepare(&p, &a);
        assert!(r2.wrote.is_empty() && r2.left.is_empty(), "{r2:?}");
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn an_old_stock_text_is_updated_an_edited_one_is_not() {
        let d = tmp("old");
        let a = addon(&d, 4);
        let new = std::fs::read_to_string(a.join("templates/AGENTS.md")).unwrap().replace("{name}", "house");
        let p = d.join("house");
        std::fs::create_dir_all(&p).unwrap();
        let v3 = include_str!("stock/AGENTS-3.md").replace("{name}", "house");
        let v2 = include_str!("stock/AGENTS-2.md").replace("{name}", "house");
        // Version 3 with 0.6.0's line at the end, and version 2 (no version line): both stock, both updated.
        std::fs::write(p.join("CLAUDE.md"), format!("{}\n\n{OLD_MARK}\n", v3.trim_end())).unwrap();
        std::fs::write(p.join("AGENTS.md"), &v2).unwrap();
        // The owner's rules and a stock skill someone changed: never touched.
        std::fs::create_dir_all(p.join("skills/project-doors")).unwrap();
        std::fs::write(p.join("skills/project-doors/SKILL.md"), "mine").unwrap();
        std::fs::create_dir_all(p.join("skills/blender-modelling")).unwrap();
        std::fs::write(p.join("skills/blender-modelling/SKILL.md"), "edited").unwrap();
        let r = prepare(&p, &a);
        assert_eq!(std::fs::read_to_string(p.join("CLAUDE.md")).unwrap(), new, "{r:?}");
        assert_eq!(std::fs::read_to_string(p.join("AGENTS.md")).unwrap(), new);
        assert_eq!(std::fs::read_to_string(p.join("skills/project-doors/SKILL.md")).unwrap(), "mine");
        assert_eq!(std::fs::read_to_string(p.join("skills/blender-modelling/SKILL.md")).unwrap(), "edited");
        assert!(p.join("skills/plain/SKILL.md").is_file(), "a missing stock skill is copied");
        // Edited stock texts: a line added, a word changed, an unknown older version, a newer one: kept as they are.
        for edited in [format!("{v3}\nMy own rule.\n"), v3.replace("metres", "meters"), v3.replace("davids-docs 3", "davids-docs 2"), v3.replace("davids-docs 3", "davids-docs 9"), format!("{}\n\nmine\n\n{OLD_MARK}\n", v3.trim_end()), "My own notes.\n".into()] {
            std::fs::write(p.join("CLAUDE.md"), &edited).unwrap();
            prepare(&p, &a);
            assert_eq!(std::fs::read_to_string(p.join("CLAUDE.md")).unwrap(), edited);
        }
        // The current text with 0.6.0's line: the line is dropped.
        std::fs::write(p.join("CLAUDE.md"), format!("{}\n\n{OLD_MARK}\n", new.trim_end())).unwrap();
        prepare(&p, &a);
        assert_eq!(std::fs::read_to_string(p.join("CLAUDE.md")).unwrap(), new);
        // A stock text for another name is not this project's (its .blend was renamed): kept.
        std::fs::write(p.join("CLAUDE.md"), include_str!("stock/AGENTS-1.md").replace("{name}", "shed")).unwrap();
        prepare(&p, &a);
        assert!(std::fs::read_to_string(p.join("CLAUDE.md")).unwrap().starts_with("# shed"));
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn symlinks_are_never_followed() {
        let d = tmp("link");
        let a = addon(&d, 4);
        let outside = d.join("outside");
        std::fs::create_dir_all(&outside).unwrap();
        let v3 = include_str!("stock/AGENTS-3.md").replace("{name}", "house");
        std::fs::write(outside.join("target.md"), &v3).unwrap();
        let p = d.join("house");
        std::fs::create_dir_all(&p).unwrap();
        std::os::unix::fs::symlink(outside.join("target.md"), p.join("CLAUDE.md")).unwrap();
        std::os::unix::fs::symlink(outside.join("missing.md"), p.join("AGENTS.md")).unwrap();
        std::os::unix::fs::symlink(&outside, p.join("skills")).unwrap();
        let r = prepare(&p, &a);
        assert!(r.wrote.is_empty(), "{r:?}");
        assert_eq!(r.left.len(), 3, "{r:?}");
        assert_eq!(std::fs::read_to_string(outside.join("target.md")).unwrap(), v3, "written through a link");
        assert!(!outside.join("missing.md").exists() && !outside.join("plain").exists());
        assert!(std::fs::symlink_metadata(p.join("CLAUDE.md")).unwrap().file_type().is_symlink());
        // A skill that is a link inside a real skills/: left as it is, the rest copied.
        std::fs::remove_file(p.join("skills")).unwrap();
        std::fs::create_dir(p.join("skills")).unwrap();
        std::os::unix::fs::symlink(&outside, p.join("skills/plain")).unwrap();
        prepare(&p, &a);
        assert!(std::fs::symlink_metadata(p.join("skills/plain")).unwrap().file_type().is_symlink() && !outside.join("SKILL.md").exists());
        assert!(p.join("skills/blender-modelling/SKILL.md").is_file());
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn no_addon_no_change() {
        let d = tmp("none");
        let r = prepare(&d, &d.join("nowhere"));
        assert!(r.wrote.is_empty() && r.left.len() == 1, "{r:?}");
        assert!(!d.join("CLAUDE.md").exists() && !d.join("skills").exists());
        // The add-on next to a development build is found; else ~/.davids.
        let a = addon(&d, 3);
        std::fs::create_dir_all(d.join("addon/target/release")).unwrap();
        std::fs::write(d.join("addon/target/release/davids"), "").unwrap();
        assert_eq!(addon_dir(&d.join("addon/target/release/davids"), Path::new("/Users/nobody")), a);
        assert_eq!(addon_dir(Path::new("/Users/nobody/.davids/bin/davids"), Path::new("/Users/nobody")), PathBuf::from("/Users/nobody/.davids/blender/davids_bridge"));
        let _ = std::fs::remove_dir_all(&d);
    }
}
