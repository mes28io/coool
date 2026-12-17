//! The system's font families and their styles (APP_SPEC "Design mode": the text inspector lists real fonts, agents
//! read them with `design_fonts`). From AppKit's font manager on the main thread, once; fonts installed while coool
//! runs show after a restart.

use serde::Serialize;
use std::sync::{OnceLock, mpsc};
use std::time::Duration;
use tauri::AppHandle;

#[derive(Clone, Debug, Serialize, PartialEq)]
pub struct Style {
    /// "Semibold Italic"
    pub name: String,
    pub postscript: String,
    /// CSS weight 100–900.
    pub weight: u32,
    pub italic: bool,
}

#[derive(Clone, Debug, Serialize, PartialEq)]
pub struct Family {
    pub family: String,
    pub styles: Vec<Style>,
}

static FONTS: OnceLock<Vec<Family>> = OnceLock::new();

/// A CSS weight from a style's name, else from AppKit's 0–15 weight.
pub fn css_weight(style: &str, appkit: i64) -> u32 {
    let s = style.to_lowercase().replace([' ', '-'], "");
    for (k, w) in [
        ("hairline", 100),
        ("thin", 100),
        ("extralight", 200),
        ("ultralight", 200),
        ("light", 300),
        ("book", 400),
        ("regular", 400),
        ("medium", 500),
        ("semibold", 600),
        ("demibold", 600),
        ("extrabold", 800),
        ("ultrabold", 800),
        ("heavy", 800),
        ("black", 900),
        ("bold", 700),
    ] {
        if s.contains(k) {
            return w;
        }
    }
    match appkit {
        ..=1 => 100,
        2 => 200,
        3 => 300,
        4 | 5 => 400,
        6 => 500,
        7 | 8 => 600,
        9 => 700,
        10 | 11 => 800,
        _ => 900,
    }
}

#[cfg(target_os = "macos")]
fn read_main(mtm: objc2::MainThreadMarker) -> Vec<Family> {
    use objc2_app_kit::NSFontManager;
    use objc2_foundation::{NSArray, NSNumber, NSString};
    let fm = NSFontManager::sharedFontManager(mtm);
    let mut out = Vec::new();
    for fam in fm.availableFontFamilies().iter() {
        let family = fam.to_string();
        // Hidden system families (".SF NS …") aren't for picking.
        if family.starts_with('.') {
            continue;
        }
        let mut styles = Vec::new();
        if let Some(members) = fm.availableMembersOfFontFamily(&fam) {
            for m in members.iter() {
                let Ok(m) = m.downcast::<NSArray>() else { continue };
                let get = |i: usize| if i < m.count() { Some(m.objectAtIndex(i)) } else { None };
                let s = |i: usize| get(i).and_then(|o| o.downcast::<NSString>().ok()).map(|s| s.to_string()).unwrap_or_default();
                let n = |i: usize| get(i).and_then(|o| o.downcast::<NSNumber>().ok()).map(|n| n.as_i64()).unwrap_or(5);
                let (postscript, name, weight, traits) = (s(0), s(1), n(2), n(3));
                styles.push(Style { weight: css_weight(&name, weight), italic: traits & 1 == 1 || name.to_lowercase().contains("italic") || name.to_lowercase().contains("oblique"), name, postscript });
            }
        }
        styles.sort_by_key(|s| (s.weight, s.italic));
        out.push(Family { family, styles });
    }
    out.sort_by_key(|f| f.family.to_lowercase());
    out
}

/// The families (cached after the first read). Off the main thread it asks the main thread and waits up to 5 s.
pub fn fonts(app: Option<&AppHandle>) -> Result<Vec<Family>, String> {
    if let Some(f) = FONTS.get() {
        return Ok(f.clone());
    }
    #[cfg(target_os = "macos")]
    {
        let list = match objc2::MainThreadMarker::new() {
            Some(mtm) => read_main(mtm),
            None => {
                let app = app.ok_or("reading the system's fonts needs coool's window")?;
                let (tx, rx) = mpsc::channel();
                app.run_on_main_thread(move || {
                    let _ = tx.send(read_main(objc2::MainThreadMarker::new().expect("main thread")));
                })
                .map_err(|e| e.to_string())?;
                rx.recv_timeout(Duration::from_secs(5)).map_err(|_| "the system's font list didn't come back in 5 s".to_string())?
            }
        };
        let _ = FONTS.set(list);
        Ok(FONTS.get().cloned().unwrap_or_default())
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = (app, mpsc::channel::<()>, Duration::ZERO);
        Ok(vec![])
    }
}

/// Families matching `query` (case-insensitive, in the family or a style name) as compact text for agents.
pub fn text(list: &[Family], query: Option<&str>, cap: usize) -> String {
    let q = query.map(|q| q.trim().to_lowercase()).filter(|q| !q.is_empty());
    let hits: Vec<&Family> = list.iter().filter(|f| q.as_ref().is_none_or(|q| f.family.to_lowercase().contains(q.as_str()))).collect();
    let mut t = format!("{} font famil{}{}:\n", hits.len(), if hits.len() == 1 { "y" } else { "ies" }, q.as_ref().map(|q| format!(" matching {q:?}")).unwrap_or_default());
    for f in hits.iter().take(cap) {
        let styles: Vec<String> = f.styles.iter().map(|s| format!("{} {}{}", s.name, s.weight, if s.italic { "i" } else { "" })).collect();
        t.push_str(&format!("{}: {}\n", f.family, styles.join(", ")));
    }
    if hits.len() > cap {
        t.push_str(&format!("… {} more (pass a query to narrow it)\n", hits.len() - cap));
    }
    t.push_str("Use a family by its name in font.family (\"system-ui\" is the system font) and a weight it has.\n");
    t
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn weights_come_from_names_then_appkit() {
        assert_eq!(css_weight("Semibold Italic", 8), 600);
        assert_eq!(css_weight("ExtraBold", 10), 800);
        assert_eq!(css_weight("Bold", 9), 700);
        assert_eq!(css_weight("Regular", 5), 400);
        assert_eq!(css_weight("W3", 3), 300);
        assert_eq!(css_weight("Italic", 5), 400);
    }

    #[test]
    fn text_filters_and_caps() {
        let f = |n: &str| Family { family: n.into(), styles: vec![Style { name: "Regular".into(), postscript: n.into(), weight: 400, italic: false }, Style { name: "Bold Italic".into(), postscript: n.into(), weight: 700, italic: true }] };
        let list = vec![f("Avenir"), f("Helvetica Neue"), f("Inter")];
        let t = text(&list, Some("helv"), 50);
        assert!(t.starts_with("1 font family matching \"helv\""), "{t}");
        assert!(t.contains("Helvetica Neue: Regular 400, Bold Italic 700i"));
        assert!(text(&list, None, 2).contains("… 1 more"));
    }
}
