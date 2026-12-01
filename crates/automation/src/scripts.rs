//! A host that serves the tools to an agent turns scripts off ([`Automation::without_scripts`]): no tool then runs a PDF's
//! JavaScript on request or writes one into a document (WHIQ item 1, the PDF engine's review: a script inside a customer's PDF
//! is not the agent's to execute or to plant). The check is where every tool call is dispatched, so a tool reached through
//! another (`command_run`, `command_batch`, a batch of commands) is checked as itself, with the arguments it will read.
//! The document's own scripts are untouched: form calculations still run as Acrobat runs them.

use serde_json::Value;

use super::error::{Result, ToolError};

/// Tools whose whole job is a script: running one, writing one, turning the document's scripts on or off.
const SCRIPT_TOOLS: &[&str] = &["js_run", "js_set_document_script", "js_enabled", "form_set_script"];

/// Argument names whose text is a link target, an action's URL or a submit target.
const URL_KEYS: &[&str] = &["url", "uri", "submit", "href", "target", "link"];

/// Why `tool` with `args` is refused while scripts are off; `None` when it may run.
pub(crate) fn refusal(tool: &str, args: &Value) -> Option<String> {
    let why = |what: &str| {
        format!(
            "`{tool}` {what}, which this server does not do: leave the document's scripts as they are, and say they are there if it matters to the task"
        )
    };
    if SCRIPT_TOOLS.contains(&tool) {
        return Some(why(if tool == "js_enabled" { "turns a PDF's JavaScript on or off" } else { "runs or writes a PDF's JavaScript" }));
    }
    let items = |k: &str| args.get(k).and_then(Value::as_array).map(Vec::as_slice).unwrap_or_default();
    if tool == "form_set_actions" && items("actions").iter().any(|a| a.get("javascript").is_some_and(|j| !j.is_null())) {
        return Some(why("writes a JavaScript action"));
    }
    if tool == "action_run" {
        let custom = items("steps").iter().any(|st| st.get("step").and_then(Value::as_str) == Some("run_javascript"));
        let named = args.get("action").and_then(Value::as_str).is_some_and(|name| {
            pdfcraft_engine::actions::builtin()
                .iter()
                .filter(|a| a.name.eq_ignore_ascii_case(name))
                .any(|a| a.steps.iter().any(|st| matches!(st, pdfcraft_engine::actions::Step::RunJavaScript(_))))
        });
        if custom || named {
            return Some(why("runs a PDF's JavaScript (a run_javascript step)"));
        }
    }
    if script_url(args, "") {
        return Some(why("writes a javascript: link"));
    }
    None
}

/// A `javascript:` target anywhere in `v` under a link, action or submit key.
fn script_url(v: &Value, key: &str) -> bool {
    match v {
        Value::String(s) if URL_KEYS.iter().any(|k| key.eq_ignore_ascii_case(k)) => {
            // As a URL is read (WHATWG): tabs and line breaks anywhere dropped, leading blanks and controls skipped.
            let s: String = s.chars().filter(|c| !matches!(c, '\t' | '\n' | '\r')).collect();
            s.trim_start_matches(|c: char| c <= ' ' || c.is_whitespace()).get(..11).is_some_and(|p| p.eq_ignore_ascii_case("javascript:"))
        }
        Value::Array(a) => a.iter().any(|x| script_url(x, key)),
        Value::Object(o) => o.iter().any(|(k, x)| script_url(x, k)),
        _ => false,
    }
}

/// The refusal as the tools' error.
pub(crate) fn check(on: bool, tool: &str, args: &Value) -> Result<()> {
    match (on, refusal(tool, args)) {
        (false, Some(why)) => Err(ToolError::Failed(why)),
        _ => Ok(()),
    }
}
