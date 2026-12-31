//! The feature map's tools, as an MCP server lists and calls them.

use super::*;
use serde_json::{Value, json};

/// Who is asking, and where.
pub struct Ctx {
    pub root: PathBuf,
    /// Where results are kept: a folder of this project's own, outside it.
    pub store: PathBuf,
    pub chat: String,
    /// What "changed" is measured against when a call names no base (the chat's start commit; else HEAD).
    pub base: Option<String>,
}

pub fn tools() -> Value {
    let step = json!({ "type": "object", "properties": { "action": { "type": "string" }, "see": { "type": "string", "description": "what must be seen after it" } }, "required": ["action", "see"] });
    json!([
        { "name": "features", "description": "The project's feature map: everything a user can do, by area, with where each stands (checked, stale, failed, never). Give `area` for its steps.", "inputSchema": { "type": "object", "properties": { "area": { "type": "string" } } } },
        { "name": "features_touched", "description": "Call this after every change. Returns the areas your change can affect, why, their steps and a `fingerprint`. Click through each area on its device, as a user would (browser, iPhone or Mac tools), watching for what `what_usually_lies` names; then call features_record. Fix what fails. Code that builds is not a feature that works.", "inputSchema": { "type": "object", "properties": { "files": { "type": "array", "items": { "type": "string" }, "description": "changed files (default: everything changed against `base`)" }, "base": { "type": "string", "description": "commit or ref" } } } },
        { "name": "features_record", "description": "Record one area's click-through, honestly. A pass needs every step done and marked `pass`, plus evidence files (screenshots, logs) you really took. A step that didn't work is `fail` with what you saw; never mark a step you didn't do. `fingerprint` is the one features_touched gave you before you started.", "inputSchema": { "type": "object", "properties": { "area": { "type": "string" }, "fingerprint": { "type": "string" }, "steps": { "type": "array", "items": { "type": "object", "properties": { "n": { "type": "integer" }, "result": { "type": "string", "enum": ["pass", "fail", "skipped"] }, "note": { "type": "string" } }, "required": ["n", "result"] } }, "evidence": { "type": "array", "items": { "type": "string" } } }, "required": ["area", "fingerprint", "steps"] } },
        { "name": "feature_write", "description": "Create or update an area of the feature map (add one for every new thing a user can do). If a step no longer matches the app because the app changed on purpose, correct it with `step: {n, action, see}`; never rewrite a step to hide a bug. Creating needs title, paths (globs of the source files that can affect it), start, device, what, how, steps and lies (ways it looks fine but is broken).", "inputSchema": { "type": "object", "properties": { "area": { "type": "string" }, "title": { "type": "string" }, "paths": { "type": "array", "items": { "type": "string" } }, "start": { "type": "string", "description": "URL, file or app" }, "device": { "type": "string", "enum": DEVICES }, "what": { "type": "string" }, "how": { "type": "string" }, "steps": { "type": "array", "items": step }, "step": { "type": "object", "properties": { "n": { "type": "integer" }, "action": { "type": "string" }, "see": { "type": "string" } }, "required": ["n", "action", "see"] }, "lies": { "type": "string" } }, "required": ["area"] } }
    ])
}

fn strings(v: &Value) -> Result<Vec<String>, String> {
    v.as_array().ok_or("expected a list of strings")?.iter().map(|x| x.as_str().map(str::to_string).ok_or_else(|| "expected a list of strings".to_string())).collect()
}

fn to_value<T: Serialize>(v: T) -> Result<Value, String> {
    serde_json::to_value(v).map_err(|e| e.to_string())
}

pub fn call(ctx: &Ctx, name: &str, a: &Value) -> Result<Value, String> {
    let root = fsx::root_of(&ctx.root)?;
    match name {
        "features" => {
            let files = fsx::list_files(&root)?;
            let stand = |x: &Area| store_area(&root, &ctx.store, &x.area).map(|d| state_of(&root, &d, x, &files));
            if let Some(area) = a["area"].as_str().filter(|s| !s.is_empty()) {
                let x = find(&root, area)?;
                let mut v = to_value(&x)?;
                v["state"] = to_value(stand(&x)?)?;
                v["fingerprint"] = json!(fingerprint(&root, &x, &files));
                return Ok(v);
            }
            let map = load(&root)?;
            let areas = map.areas.iter().map(|x| Ok(json!({ "area": x.area, "title": x.title, "device": x.device, "start": x.start, "steps": x.steps.len(), "state": stand(x)? }))).collect::<Result<Vec<Value>, String>>()?;
            Ok(json!({ "areas": areas, "problems": validate(&root)? }))
        }
        "features_touched" => {
            let files = match &a["files"] {
                Value::Null => {
                    let base = a["base"].as_str().or(ctx.base.as_deref());
                    let changed = match base {
                        // A repository with no commit yet: everything is new.
                        None if fsx::commit_of(&root, "HEAD").is_err() => fsx::list_files(&root)?,
                        _ => fsx::changed_since(&root, base.unwrap_or("HEAD"))?,
                    };
                    // One oddly named file in the tree must not stop the rest.
                    changed.into_iter().filter(|f| fsx::rel(&root, f).is_ok()).collect()
                }
                v => strings(v)?,
            };
            to_value(touched(&root, &files)?)
        }
        "features_record" => {
            let input = Input {
                area: a["area"].as_str().ok_or("`area` is required")?.to_string(),
                steps: serde_json::from_value(a["steps"].clone()).map_err(|e| format!("`steps`: {e}"))?,
                evidence: match &a["evidence"] {
                    Value::Null => Vec::new(),
                    v => strings(v)?,
                },
                fingerprint: a["fingerprint"].as_str().ok_or("`fingerprint` is required (from features_touched)")?.to_string(),
                chat: ctx.chat.clone(),
            };
            let r = record(&root, &ctx.store, input)?;
            Ok(json!({ "area": r.area, "passed": r.passed }))
        }
        "feature_write" => {
            let w: Write = serde_json::from_value(a.clone()).map_err(|e| format!("feature_write: {e}"))?;
            to_value(write(&root, w)?)
        }
        _ => Err(format!("unknown tool {name}")),
    }
}
