//! The rules' tools, as an MCP server lists and calls them.

use super::*;
use serde_json::{Value, json};

pub struct Ctx {
    pub root: PathBuf,
    /// What "new" is measured against when a call names no base (the chat's start commit).
    pub base: Option<String>,
}

pub fn tools() -> Value {
    let list = json!({ "type": "array", "items": { "type": "string" } });
    json!([
        { "name": "rules", "description": "This project's written rules, checked automatically. Read them before writing code.", "inputSchema": { "type": "object", "properties": {} } },
        { "name": "rules_check", "description": "Check files (default: the whole project) against the rules. With `base` (commit or ref), findings marked `new` are what was added since: fix those; leave old ones unless asked. Run it before saying a change is done.", "inputSchema": { "type": "object", "properties": { "files": list, "base": { "type": "string" } } } },
        { "name": "rule_add", "description": "When the person corrects you twice, or states a rule that matching text can prove, add it here instead of writing prose. `regex` is Rust regex; `kind` forbid (no line may match) or require (each file in `on` must match); `mode` line (default) or file. `bad` snippets it must catch and `good` ones it must not prove it; it is refused otherwise. No shell commands: rules only match text.", "inputSchema": { "type": "object", "properties": { "id": { "type": "string" }, "rule": { "type": "string" }, "why": { "type": "string" }, "on": list, "except": list, "kind": { "type": "string", "enum": ["forbid", "require"] }, "regex": { "type": "string" }, "mode": { "type": "string", "enum": ["line", "file"] }, "bad": list, "good": list }, "required": ["id", "rule", "why", "on", "kind", "regex", "bad", "good"] } },
        { "name": "rule_retire", "description": "Stop a rule, only when the person asks: `said` is their own words. Never retire a rule because your change breaks it.", "inputSchema": { "type": "object", "properties": { "id": { "type": "string" }, "said": { "type": "string" } }, "required": ["id", "said"] } }
    ])
}

fn to_value<T: Serialize>(v: T) -> Result<Value, String> {
    serde_json::to_value(v).map_err(|e| e.to_string())
}

pub fn call(ctx: &Ctx, name: &str, a: &Value) -> Result<Value, String> {
    match name {
        "rules" => {
            let l = load(&ctx.root)?;
            let rules: Vec<Value> = l.rules().iter().map(|r| json!({ "id": r.id, "rule": r.rule, "why": r.why, "on": r.on, "except": r.except })).collect();
            let retired: Vec<Value> = l.retired.iter().map(|r| json!({ "id": r.id, "said": r.retired.as_ref().map(|x| &x.said) })).collect();
            Ok(json!({ "rules": rules, "retired": retired, "broken": l.broken }))
        }
        "rules_check" => {
            let files = match &a["files"] {
                Value::Null => None,
                v => Some(serde_json::from_value(v.clone()).map_err(|_| "`files` must be a list of strings")?),
            };
            to_value(check(&ctx.root, &Options { files, base: a["base"].as_str().map(str::to_string).or_else(|| ctx.base.clone()), hold: false })?)
        }
        "rule_add" => {
            let rule: Rule = serde_json::from_value(a.clone()).map_err(|e| format!("rule_add: {e}"))?;
            let id = rule.id.clone();
            let r = add(&ctx.root, rule)?;
            Ok(json!({ "added": id, "found_today": r.total, "findings": r.findings.iter().take(20).collect::<Vec<_>>() }))
        }
        "rule_retire" => {
            let id = a["id"].as_str().ok_or("`id` is required")?;
            retire(&ctx.root, id, a["said"].as_str().ok_or("`said` is required: the person's own words")?)?;
            Ok(json!({ "retired": id }))
        }
        _ => Err(format!("unknown tool {name}")),
    }
}
