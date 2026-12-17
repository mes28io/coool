//! Code export (`design_export` formats `react` and `swiftui`): a good-faith starting point, not a finished
//! component. Filled in by its own commit.

use super::model::Doc;

/// React + CSS for node `id`: (component name, `Name.tsx`, `Name.css`).
pub fn react(doc: &Doc, id: &str) -> Result<(String, String, String), String> {
    let _ = (doc, id);
    Err("React export isn't built yet".into())
}

/// SwiftUI for node `id`: (view name, `Name.swift`).
pub fn swiftui(doc: &Doc, id: &str) -> Result<(String, String), String> {
    let _ = (doc, id);
    Err("SwiftUI export isn't built yet".into())
}
