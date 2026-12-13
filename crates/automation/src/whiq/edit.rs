//! The command door (WHIQ item 29.9): `execute` runs one command on a document, `batch` many, all or nothing (or keepGoing), and
//! `list_commands` lists them.
//!
//! A command is a named one (`rotate`, `redact`, `fill_form`…, mapped to the automation tool that does it, with what it adds), `search`
//! and `ocr`, or any other automation tool by its own name, with that tool's arguments. An automation tool a named command runs is
//! that command (one name for one action). Input files are named `file` (or `files`), so the platform knows which arguments to
//! stage; output files and folders resolve in the write root.

use serde_json::{Map, Value, json};

use super::contract::{WhiqError, classify, closest, code, one_based, parse_pages};
use super::engine::{Ctx, Engine, Reply, Res, handle};
use pdfcraft_engine::DocId;

/// A named operation: its name, the automation tool it runs, and what it is for.
const NAMED: &[(&str, &str, &str)] = &[
    ("rotate", "page_rotate", "Rotate pages: pages (default all), degrees (multiple of 90, clockwise)."),
    ("delete_pages", "page_delete", "Delete pages."),
    ("move_pages", "page_move", "Move pages so the first lands at position to."),
    (
        "extract_pages",
        "page_extract",
        "Copy pages to a new PDF at path (delete: true also removes them here; separate: true one file per page into out_dir).",
    ),
    ("split", "doc_split", "Split into files in out_dir (default the write root): every N pages, before pages, at bookmarks, or max_mb."),
    ("insert_blank", "page_insert_blank", "Insert a blank page at position at (default: the end); width/height in points."),
    ("insert_file", "page_insert_file", "Insert the pages of file (pages: which) at position at (default: the end)."),
    ("replace_pages", "page_replace", "Replace pages with pages of file (from_pages)."),
    ("duplicate_pages", "page_duplicate", "Insert copies of pages at at (default: after them)."),
    ("reverse_pages", "page_reverse", "Reverse pages (default: the whole document)."),
    ("crop", "page_set_box", "Set the crop box (or box: trim/bleed/art/media): margins [left, bottom, right, top] or rect [x0, y0, x1, y1]."),
    ("fill_form", "form_fill", "Fill form fields: values {field name: value}."),
    ("add_field", "form_add_field", "Create a form field: page, type (text, checkbox, radio, combo, list, button, date, signature), rect, name."),
    ("delete_field", "form_delete_field", "Delete a form field (field; widget for one widget)."),
    (
        "annotate",
        "comment_add",
        "Add a comment: type (note, highlight, underline, strikeout, squiggly, rectangle, oval, line, arrow, textbox, stamp, cloud, callout, ink…), page, rect | at | find, contents, color.",
    ),
    ("delete_comment", "comment_delete", "Delete a comment (id, or page and index from inspect kind comments)."),
    ("redact", "redact_mark", "Redact: find | words | pattern | rect with page; apply (default true) removes the content for good."),
    ("watermark", "doc_watermark", "Watermark pages with text, or a picture from file; opacity, rotation, scale, behind."),
    ("header_footer", "doc_header_footer", "Header/footer text (header_left … footer_right, <<1>> page number tokens) on pages."),
    ("add_text", "page_add_text", "Add text to a page: page, text, at [x, y] or rect [x0, y0, x1, y1], size, bold, italic, color, align."),
    ("add_image", "page_add_image", "Add an image file to a page: page, file, rect [x0, y0, x1, y1] (optional)."),
    ("set_metadata", "doc_set_info", "Set title, author, subject, keywords, creator, producer (or custom: {name: value})."),
    ("bookmark", "bookmark_add", "Add a bookmark: title, page (parent, position)."),
    ("delete_bookmark", "bookmark_delete", "Delete a bookmark: path [2, 1] = first child of the second top-level bookmark."),
    ("label_pages", "page_number", "Page labels: from, to, style (decimal, lower-roman…), prefix, start."),
    ("link", "link_add", "Add a link: page, rect, url or page target."),
    ("flatten", "doc_flatten", "Merge comments and/or form fields into the page content."),
    ("protect", "doc_protect", "Encrypt: open_password and/or permissions_password with printing/changes/copy."),
    ("unprotect", "doc_unprotect", "Remove the document's security (needs the permissions password it was opened with)."),
    (
        "ocr",
        "ocr_recognize",
        "Recognise the text of pages (default: every page without a text layer; skip_text_pages: false reads all; dpi) and add it as an invisible text layer over the page image, page by page: stopped, it keeps the pages read and names the rest (continue_with); in a batch a stop puts the document back.",
    ),
    (
        "search",
        "text_find",
        "Find a phrase (case-insensitive, whitespace-normalised): every match in page order with its page, its text and its rectangles in points from the top-left of the displayed page. query; limit (default 500); start_page and skip from next to continue.",
    ),
    ("attach", "attachment_add", "Attach file to the document (name, description)."),
    ("undo", "edit_undo", "Undo the last change."),
];

/// Automation tools whose `path` is a file they read (everywhere else `path` is a file written).
const INPUT_PATH_TOOLS: &[&str] = &[
    "page_insert_file",
    "page_replace",
    "page_add_image",
    "attachment_add",
    "form_set_image",
    "doc_import_data",
    "text_font_import",
    "form_merge_data",
    "accessibility_review_load",
    "doc_compare",
    "sign_document",
    "stamp_custom",
];

/// Arguments that are 1-based page lists in the automation tools.
const PAGE_LISTS: &[&str] = &["pages", "before", "from_pages"];

/// The command that runs automation tool `tool` (its own name when no named command does).
pub fn command_name(tool: &str) -> &str {
    NAMED.iter().find(|(_, t, _)| *t == tool).map_or(tool, |(c, ..)| *c)
}

fn named(op: &str) -> Option<&'static str> {
    NAMED.iter().find(|(n, ..)| *n == op).map(|(_, t, _)| *t)
}

/// The commands that only read (the platform's Plan mode lets them through): `search` and the automation tools that only read.
pub fn read_commands() -> Vec<String> {
    let mut v = vec!["search".to_string()];
    v.extend(
        crate::tools::tools()
            .iter()
            .filter(|d| d.read_only && !NAMED.iter().any(|(_, t, _)| *t == d.name) && !TOOL_READS.iter().any(|(c, _)| *c == d.name))
            .map(|d| d.name.to_string()),
    );
    v
}

/// A command as given: `{command, params}` (anything else refused in words).
fn command_of(i: usize, c: &Value) -> Res<(String, Map<String, Value>)> {
    let shape =
        || WhiqError::invalid(format!("commands[{i}] is not a command"), "each command is {command: name, params: {…}}; list_commands names them");
    let o = c.as_object().ok_or_else(shape)?;
    let name = match o.get("command") {
        Some(Value::String(n)) if !n.trim().is_empty() => n.clone(),
        Some(v) if !v.is_string() => {
            return Err(WhiqError::invalid(format!("`command` takes a text, and {v} was sent"), "name the command (list_commands)"));
        }
        _ => return Err(shape()),
    };
    if let Some(k) = o.keys().find(|k| !matches!(k.as_str(), "command" | "params")) {
        return Err(WhiqError::invalid(
            format!("`{k}` is not part of a command (only command and params)"),
            "put the command's arguments in `params`",
        ));
    }
    let params = match o.get("params") {
        None | Some(Value::Null) => Map::new(),
        Some(Value::Object(p)) => p.clone(),
        Some(v) => {
            return Err(WhiqError::invalid(format!("`params` takes an object, and {v} was sent"), "send the command's parameters as {name: value}"));
        }
    };
    Ok((name, params))
}

/// `execute`: one command. Its answer is the command's own, with the document it acted on. An `ocr` run alone keeps the pages it read
/// when it is stopped (as the tool it was did); any other command that fails leaves nothing of itself.
pub fn execute(e: &mut Engine, a: &Map<String, Value>, ctx: &Ctx) -> Res<Reply> {
    let mut c = Map::new();
    for k in ["command", "params"] {
        if let Some(v) = a.get(k) {
            c.insert(k.into(), v.clone());
        }
    }
    let (raw, params) = command_of(0, &Value::Object(c))?;
    let id = e.target(a, None)?;
    if raw == "ocr" {
        only_params("ocr", &params, OCR_PARAMS, e.settings.test_hooks)?;
        let mut oa = params;
        oa.insert("document".into(), json!(handle(id)));
        let mut v = e.ocr(&oa, ctx)?.value;
        // the text ocr added stays as it does when ocr is stopped: only the save is to do again
        save_after(e, id, a, ctx, &mut v).map_err(|err| {
            let reason = format!("the text was added (it is kept, not saved) but the save failed: {}", err.reason);
            WhiqError { reason, next_step: format!("{}; then save with save (ocr need not run again)", err.next_step), ..err }.with("applied", true)
        })?;
        return Ok(v.into());
    }
    if raw == "doc_export_office" {
        return export_office(e, id, a, params, ctx);
    }
    e.batch = e.auto.session.batch_checkpoint(DocId(id)).map(|c| (id, c));
    ctx.stage("running the command", 1);
    let outcome = ctx.check().and_then(|()| run_op(e, id, &raw, params, ctx));
    let v = match outcome {
        Ok(v) => v,
        Err(err) => {
            let rolled = restore(e);
            return Err(err.with("rolled_back", rolled));
        }
    };
    let mut v = if v.is_object() { v } else { json!({"result": v}) };
    if let Some(o) = v.as_object_mut() {
        o.entry("document").or_insert(json!(handle(id)));
    }
    if let Err(err) = save_after(e, id, a, ctx, &mut v) {
        let rolled = restore(e);
        return Err(save_failed(err, rolled));
    }
    e.batch = None;
    Ok(v.into())
}

/// A save_to that failed (or a stop before it) after the commands ran: the call is undone whole, as any other failure of it, so
/// sending it again does not apply its commands twice (item 29.9, blind review).
fn save_failed(err: WhiqError, rolled: bool) -> WhiqError {
    let undone = if rolled { "; nothing of this call was applied (the document is as it was before it)" } else { "" };
    let reason = format!("the save failed: {}{undone}", err.reason);
    WhiqError { reason, next_step: format!("{}; then send the call again", err.next_step), ..err }.with("rolled_back", rolled)
}

/// An ocr in a batch that was stopped or failed: the batch puts the document back, so nothing of what it read stays — its own
/// answer ("the text added stays", continue_with) would say the opposite (item 29.9, blind review).
fn ocr_undone(i: usize, err: &WhiqError) -> WhiqError {
    let page = err.details.get("page_error").cloned();
    let text = |p: &Value, k: &str| p.get(k).and_then(Value::as_str).unwrap_or_default().to_string();
    let (reason, next) = match &page {
        Some(p) if err.code != code::CANCELLED => (
            format!("command {i} (ocr) failed: {}; the document is as it was before this call", text(p, "reason")),
            format!("{}; then send the call again", text(p, "next_step")),
        ),
        _ => (
            format!("command {i} (ocr) was stopped; the document is as it was before this call"),
            "send the call again, or run ocr alone with execute (stopped, it keeps the pages it read)".to_string(),
        ),
    };
    let out = WhiqError::new(err.code, reason, next);
    match page {
        Some(p) => out.with("page_error", p),
        None => out,
    }
}

/// `save_to`: the document saved there once the commands are done (one call for an edit and its save, as edit's save_to was).
fn save_after(e: &mut Engine, id: u64, a: &Map<String, Value>, ctx: &Ctx, v: &mut Value) -> Res<()> {
    if let Some(p) = a.get("save_to").and_then(Value::as_str).filter(|s| !s.trim().is_empty()) {
        let mut sa = Map::new();
        sa.insert("document".into(), json!(handle(id)));
        sa.insert("path".into(), json!(p));
        sa.insert("overwrite".into(), a.get("overwrite").cloned().unwrap_or(json!(false)));
        let saved = e.call("save", &sa, ctx)?;
        if !v.is_object() {
            *v = json!({"result": v.take()});
        }
        v["saved"] = saved.value;
    }
    Ok(())
}

/// `batch`: many commands on one document, all or nothing unless keepGoing.
pub fn batch(e: &mut Engine, a: &Map<String, Value>, ctx: &Ctx) -> Res<Reply> {
    let id = e.target(a, None)?;
    let commands = a.get("commands").and_then(Value::as_array).cloned().unwrap_or_default();
    if commands.is_empty() {
        return Err(WhiqError::invalid(
            "commands is empty",
            "give commands: [{command: \"rotate\", params: {pages: \"1-3\", degrees: 90}}, …]; list_commands names them",
        ));
    }
    let keep_going = a.get("keepGoing").and_then(Value::as_bool).unwrap_or(false);
    // Kept on the engine, not here, so a panic mid-batch puts the document back too.
    e.batch = e.auto.session.batch_checkpoint(DocId(id)).map(|c| (id, c));
    ctx.stage("running the commands", commands.len() as u64);
    let mut results: Vec<Value> = Vec::new();
    let mut applied = 0usize;
    let mut failed = 0usize;
    for (i, c) in commands.iter().enumerate() {
        let label = c.get("command").and_then(Value::as_str).unwrap_or("").to_string();
        if let Err(err) = ctx.check() {
            let rolled = restore(e);
            return Err(err.with("stopped_at", i).with("results", json!(results)).with("rolled_back", rolled));
        }
        let outcome = command_of(i, c).and_then(|(raw, params)| {
            if raw == "ocr" {
                only_params("ocr", &params, OCR_PARAMS, e.settings.test_hooks)?;
                let mut oa = params;
                oa.insert("document".into(), json!(handle(id)));
                e.ocr(&oa, ctx).map(|r| r.value)
            } else if raw == "doc_export_office" {
                // in a batch the export takes the document as it stands at that point (reading pages by OCR there would undo
                // the batch's changes): the pages with no text layer are named
                let (mode, pages) = export_args(e, id, &params)?;
                let mut params = params;
                params.remove("ocr");
                let bare = bare_pages(e, id, &pages)?;
                let mut v = run_op(e, id, &raw, params, ctx)?;
                // this layer's notes, then the export's own (a workbook's cells left as text …)
                let mut notes = Vec::new();
                if !bare.is_empty() {
                    let (n, have, their) = if bare.len() == 1 { ("page", "has", "its") } else { ("pages", "have", "their") };
                    notes.push(if mode == "off" {
                        format!(
                            "{n} {} {have} no text layer and ocr is off, so {their} text is not in the export: put ocr before the export in the batch, or export with execute and ocr: \"auto\"",
                            super::contract::page_spec(&one_based(&bare))
                        )
                    } else {
                        format!(
                            "{n} {} {have} no text layer and {their} text is not in the export (a batch exports the document as it stands): put ocr before the export in the batch, or export with execute, which reads them by OCR first",
                            super::contract::page_spec(&one_based(&bare))
                        )
                    });
                    v["no_text_pages"] = json!(one_based(&bare));
                }
                if mode == "force" {
                    notes.push("ocr: \"force\" was not run (a batch exports the document as it stands): put ocr {skip_text_pages: false} before the export in the batch, or export with execute".into());
                }
                notes.extend(notes_of(&v));
                if !notes.is_empty() {
                    v["notes"] = json!(notes);
                }
                Ok(v)
            } else {
                run_op(e, id, &raw, params, ctx)
            }
        });
        match outcome {
            Ok(v) => {
                applied += 1;
                results.push(json!({"index": i, "command": label, "status": "applied", "result": v}));
            }
            Err(err) if keep_going && err.code != code::CANCELLED => {
                failed += 1;
                results.push(json!({"index": i, "command": label, "status": "failed", "error": err.object()}));
            }
            Err(err) => {
                let rolled = restore(e);
                if rolled && command_of(i, c).is_ok_and(|(raw, _)| raw == "ocr") {
                    return Err(ocr_undone(i, &err).with("failed_at", i).with("results", json!(results)).with("rolled_back", rolled));
                }
                let reason = format!(
                    "command {i} ({label}) failed: {}{}",
                    err.reason,
                    if rolled { "; the document is as it was before this call" } else { "" }
                );
                let mut out = WhiqError::new(err.code, reason, err.next_step.clone());
                out.details = err.details.clone();
                return Err(out.with("failed_at", i).with("results", json!(results)).with("rolled_back", rolled));
            }
        }
        ctx.step((i + 1) as u64);
    }
    let mut v = json!({"document": handle(id), "applied": applied, "failed": failed, "results": results});
    if let Err(err) = save_after(e, id, a, ctx, &mut v) {
        let rolled = restore(e);
        return Err(save_failed(err, rolled));
    }
    // Done: nothing to put back any more.
    e.batch = None;
    let s = e.summary(id);
    v["pages"] = s.get("pages").cloned().unwrap_or(Value::Null);
    v["dirty"] = s.get("dirty").cloned().unwrap_or(Value::Null);
    v["summary"] = s;
    Ok(v.into())
}

/// WHIQ (item 75): Export PDF's `ocr` — auto (default: the pages with no text layer are read by OCR first, Acrobat's "Recognize
/// text if needed"), off, or force (every page exported).
fn export_ocr_mode(params: &Map<String, Value>) -> Res<String> {
    match params.get("ocr") {
        None | Some(Value::Null) => Ok("auto".into()),
        Some(Value::String(s)) if matches!(s.as_str(), "auto" | "off" | "force") => Ok(s.clone()),
        Some(v) => Err(WhiqError::invalid(
            format!("`ocr` takes \"auto\", \"off\" or \"force\"; it was sent as {v}, so nothing was exported"),
            "auto (the default) reads the pages with no text layer by OCR first; off exports what the pages' text layer holds; force reads every page by OCR",
        )),
    }
}

/// WHIQ (item 79): the notes an answer already carries.
fn notes_of(v: &Value) -> Vec<String> {
    v.get("notes").and_then(Value::as_array).map(|a| a.iter().filter_map(|n| n.as_str().map(String::from)).collect()).unwrap_or_default()
}

/// The parameters Export PDF takes here (`ocr` is this layer's; `overwrite` every written file's; `caller` every command's; `sheets`
/// and `decimal` a workbook's, item 79).
const EXPORT_PARAMS: &[&str] = &["path", "pages", "ocr", "sheets", "decimal", "overwrite", "caller"];

/// WHIQ (item 75): Export PDF's arguments, checked before any page is read by OCR (a wrong one found after a long OCR run cost the
/// run): its parameters, `ocr`, `path` and the format its extension names, `pages`. The OCR mode and the pages (0-based).
fn export_args(e: &mut Engine, id: u64, params: &Map<String, Value>) -> Res<(String, Vec<usize>)> {
    only_params("doc_export_office", params, EXPORT_PARAMS, e.settings.test_hooks)?;
    let mode = export_ocr_mode(params)?;
    let Some(path) = params.get("path").and_then(Value::as_str).filter(|p| !p.trim().is_empty()) else {
        return Err(WhiqError::invalid(
            "doc_export_office needs `path`, the file to write, so nothing was exported",
            "send path ending in .docx, .xlsx, .pptx, .html, .rtf or .md (the extension is the format)",
        ));
    };
    let ext = std::path::Path::new(path).extension().map(|x| x.to_string_lossy().into_owned()).unwrap_or_default();
    if pdfcraft_engine::compare::OfficeFormat::from_extension(&ext).is_none() && !ext.eq_ignore_ascii_case("xlsx") {
        return Err(WhiqError::invalid(
            format!("`path` {path:?} does not end in a format Export PDF writes, so nothing was exported"),
            "end path in .docx (Word), .xlsx (Excel), .pptx (PowerPoint), .html, .rtf or .md (Markdown)",
        ));
    }
    // a workbook's layout and decimal separator (item 79), checked now: a refusal after a long OCR run would cost the run
    // (null is not sent, as for every parameter)
    let text = |k: &str| params.get(k).filter(|v| !v.is_null()).map(|v| v.as_str().map(str::to_string).unwrap_or_else(|| v.to_string()));
    let (sheets, decimal) = (text("sheets"), text("decimal"));
    crate::a11y::workbook_args(&ext, sheets.as_deref(), decimal.as_deref()).map_err(|err| classify(&err.to_string(), "doc_export_office"))?;
    // where it will be written, checked now (a refusal after a long OCR run would cost the run): as the write does it
    let target = match (&e.settings.write_root, std::path::Path::new(path).is_absolute()) {
        (Some(root), false) => root.join(path),
        _ => std::path::PathBuf::from(path),
    };
    if let Err(err) = e.auto.resolve(&target.to_string_lossy(), true) {
        return Err(WhiqError::invalid(
            format!("`path` {path:?} cannot be written ({err}), so nothing was exported"),
            "name a file inside the folder files are written to, as a relative path (e.g. \"exports/bill.md\")",
        ));
    }
    let count = e.doc(id)?.info.pages.len();
    let pages = parse_pages(params.get("pages").unwrap_or(&Value::Null), count)?;
    Ok((mode, pages))
}

/// The pages of `pages` (0-based) with no text layer: the pages the read (export_markdown) reads by OCR too — a scan, or a page
/// whose words are drawn as shapes (a blank page is one as well; OCR finds nothing on it).
fn bare_pages(e: &mut Engine, id: u64, pages: &[usize]) -> Res<Vec<usize>> {
    let texts = e.auto.page_texts(DocId(id), pages).map_err(|err| classify(&err.to_string(), "doc_export_office"))?;
    Ok(pages.iter().zip(texts.iter()).filter(|(_, t)| !t.glyphs.iter().any(|g| !g.text.trim().is_empty())).map(|(p, _)| *p).collect())
}

/// WHIQ (item 75): Export PDF (`doc_export_office`) as Acrobat's: the pages with no text layer (scans) are read by OCR first, so
/// their words and tables are in the export (they were missing without a word). The recognised text is added under a checkpoint and
/// taken out again once the file is written: the document is left as it was (Acrobat's export does not change the PDF either).
fn export_office(e: &mut Engine, id: u64, a: &Map<String, Value>, mut params: Map<String, Value>, ctx: &Ctx) -> Res<Reply> {
    let (mode, pages) = export_args(e, id, &params)?;
    params.remove("ocr");
    let bare = bare_pages(e, id, &pages)?;
    let read: Vec<usize> = match mode.as_str() {
        "off" => Vec::new(),
        "force" => pages.clone(),
        _ => bare.clone(),
    };
    // why the pages to read were not read (their text is then not in the export)
    let mut unread: Option<String> = None;
    let mut ocr_result = Value::Null;
    if !read.is_empty() {
        if let Some(why) = e.doc(id)?.read_only_reason.clone() {
            unread = Some(format!("this document cannot take recognised text: {why}"));
        } else {
            // the recognised text is for the export only: the document is set aside first and put back once the file is written
            e.batch = e.auto.session.batch_checkpoint(DocId(id)).map(|c| (id, c));
            if e.batch.is_none() {
                unread = Some("the document could not be set aside, and reading them would have changed it".into());
            } else {
                ctx.stage("reading the pages with no text layer", read.len() as u64);
                let mut oa = Map::new();
                oa.insert("document".into(), json!(handle(id)));
                oa.insert("pages".into(), json!(one_based(&read)));
                if mode == "force" {
                    oa.insert("skip_text_pages".into(), json!(false));
                }
                // the tests' stop and panic hooks (test hooks only) are the reading's
                if e.settings.test_hooks {
                    let hooks: Vec<String> = params.keys().filter(|k| k.starts_with("__")).cloned().collect();
                    for k in hooks {
                        if let Some(v) = params.remove(&k) {
                            oa.insert(k, v);
                        }
                    }
                }
                match e.ocr(&oa, ctx) {
                    Ok(r) => ocr_result = r.value,
                    Err(err) if err.code == code::NOT_AVAILABLE => unread = Some(format!("OCR is not available here: {}", err.reason)),
                    Err(err) => {
                        let rolled = restore(e);
                        let state = if rolled {
                            "the document is as it was"
                        } else {
                            "the document could not be put back, so the text recognised so far is in it (not saved): run undo, or close it without saving"
                        };
                        if err.code == code::CANCELLED {
                            return Err(WhiqError::new(
                                code::CANCELLED,
                                format!("the export was stopped while pages were read by OCR: nothing was exported and {state}"),
                                "call the export again when wanted (ocr: \"off\" exports without reading them, their text left out)",
                            )
                            .with("rolled_back", rolled));
                        }
                        // a page that failed says why; the run's own words (text kept, run ocr again) are not this call's
                        let (why, next) = match err.details.get("page_error") {
                            Some(pe) => (
                                pe.get("reason").and_then(Value::as_str).unwrap_or_default().to_string(),
                                pe.get("next_step").and_then(Value::as_str).unwrap_or_default().to_string(),
                            ),
                            None => (err.reason.clone(), err.next_step.clone()),
                        };
                        return Err(WhiqError::new(
                            err.code,
                            format!("reading the pages with no text layer by OCR failed, so nothing was exported and {state}: {why}"),
                            format!("{next}; or export with ocr: \"off\" (those pages' text is then left out)"),
                        )
                        .with("rolled_back", rolled));
                    }
                }
            }
        }
    }
    ctx.stage("exporting", 1);
    let outcome = ctx.check().and_then(|()| run_op(e, id, "doc_export_office", params, ctx));
    // the recognised text was for the export only
    let put_back = if e.batch.is_some() { restore(e) } else { true };
    let not_put_back = "the text recognised for the export could not be taken out of the document again, so it is in it (not saved): run undo, or close it without saving";
    let mut v = match outcome {
        Ok(v) => v,
        Err(err) if put_back => return Err(err),
        Err(err) => {
            let reason = format!("{}; also, {not_put_back}", err.reason);
            return Err(WhiqError { reason, ..err }.with("rolled_back", false));
        }
    };
    if let Some(o) = v.as_object_mut() {
        o.insert("document".into(), json!(handle(id)));
    }
    // the OCR's notes, then the export's own (a workbook's cells left as text …)
    let mut notes: Vec<String> = Vec::new();
    let results: Vec<Value> = ocr_result.get("pages").and_then(Value::as_array).cloned().unwrap_or_default();
    // the pages OCR read: those where it found words, those where it found none, and (force) those whose text layer already held
    // every word it read
    let read_pages = |words: bool, already: bool| -> Vec<usize> {
        results
            .iter()
            .filter(|p| p.get("skipped").is_none_or(Value::is_null))
            .filter(|p| (p.get("words").and_then(Value::as_u64).unwrap_or(0) > 0) == words)
            .filter(|p| words || (p.get("already_on_page").and_then(Value::as_u64).unwrap_or(0) > 0) == already)
            .filter_map(|p| p.get("page").and_then(Value::as_u64))
            .map(|p| p as usize)
            .collect()
    };
    let (done, blank, known) = (read_pages(true, false), read_pages(false, false), read_pages(false, true));
    if !blank.is_empty() {
        let (n, they) = if blank.len() == 1 { ("page", "it") } else { ("pages", "them") };
        notes.push(format!(
            "OCR found no words on {n} {} (blank, or pictures only): nothing of {they} is in the export as text",
            super::contract::page_spec(&blank)
        ));
    }
    if !known.is_empty() {
        let (n, has, its) = if known.len() == 1 { ("page", "has", "its") } else { ("pages", "have", "their") };
        notes.push(format!(
            "{n} {} already {has} every word OCR read in {its} text layer: the export has that text",
            super::contract::page_spec(&known)
        ));
    }
    if !done.is_empty() {
        v["ocr_pages"] = json!(done);
        let (n, were) = if done.len() == 1 { ("page", "was") } else { ("pages", "were") };
        notes.push(format!(
            "{n} {} {were} read by OCR: check its figures against the page (render it) before relying on them; the PDF itself is unchanged",
            super::contract::page_spec(&done)
        ));
    }
    // a page OCR could not read is named with its reason
    let skipped: Vec<Value> = results.iter().filter(|p| p.get("skipped").is_some_and(|s| !s.is_null())).cloned().collect();
    if !skipped.is_empty() {
        let list: Vec<usize> = skipped.iter().filter_map(|p| p.get("page").and_then(Value::as_u64)).map(|p| p as usize).collect();
        let (n, they) = if list.len() == 1 { ("page", "its") } else { ("pages", "their") };
        notes.push(format!(
            "{n} {} could not be read by OCR (ocr_skipped says why): {they} text is not in the export; render the page to read it",
            super::contract::page_spec(&list)
        ));
        v["ocr_skipped"] = json!(skipped);
    }
    if let Some(why) = unread {
        let missing = if mode == "force" { bare.clone() } else { read.clone() };
        if !missing.is_empty() {
            v["no_text_pages"] = json!(one_based(&missing));
            let (n, have, their) = if missing.len() == 1 { ("page", "has", "its") } else { ("pages", "have", "their") };
            notes.push(format!(
                "{n} {} {have} no text layer and {} not read by OCR ({why}), so {their} text is not in the export: render the page to read it",
                super::contract::page_spec(&one_based(&missing)),
                if missing.len() == 1 { "was" } else { "were" }
            ));
        }
    } else if mode == "off" && !bare.is_empty() {
        v["no_text_pages"] = json!(one_based(&bare));
        let (n, have, their) = if bare.len() == 1 { ("page", "has", "its") } else { ("pages", "have", "their") };
        notes.push(format!(
            "{n} {} {have} no text layer and ocr is off, so {their} text is not in the export: export again with ocr: \"auto\" to read {}",
            super::contract::page_spec(&one_based(&bare)),
            if bare.len() == 1 { "it" } else { "them" }
        ));
    }
    if !put_back {
        notes.push(not_put_back.into());
        v["rolled_back"] = json!(false);
    }
    notes.extend(notes_of(&v));
    if !notes.is_empty() {
        v["notes"] = json!(notes);
    }
    // save_to, as on any execute: the document as it is (the export changed nothing in it); the file written stays written
    if let Err(err) = save_after(e, id, a, ctx, &mut v) {
        let written = v.get("path").and_then(Value::as_str).unwrap_or_default().to_string();
        let reason = format!("the export was written to {written}, but saving the document (save_to) failed: {}", err.reason);
        return Err(WhiqError { reason, next_step: format!("{}; then save with save (the export need not run again)", err.next_step), ..err }
            .with("export", v));
    }
    Ok(v.into())
}

/// Put the document back as it was before the batch; whether that happened.
fn restore(e: &mut Engine) -> bool {
    match e.batch.take() {
        Some((id, c)) => e.auto.session.batch_restore(DocId(id), c).is_ok(),
        None => false,
    }
}

/// Page selections given as text or numbers made the 1-based lists the tools take.
fn fix_pages(args: &mut Map<String, Value>, count: usize, schema_props: Option<&Map<String, Value>>) -> Res<()> {
    for key in PAGE_LISTS {
        let Some(v) = args.get(*key).cloned() else { continue };
        let wants_list = schema_props.and_then(|p| p.get(*key)).and_then(|s| s.get("type")).and_then(Value::as_str) == Some("array");
        if !wants_list {
            continue;
        }
        // `from_pages` counts pages of another file: any page number is let through to the tool.
        let n = if *key == "from_pages" { usize::MAX / 2 } else { count };
        let list = parse_pages(&v, n)?;
        args.insert((*key).to_string(), json!(one_based(&list)));
    }
    // A single `page` given as text.
    if let Some(Value::String(s)) = args.get("page")
        && let Ok(n) = s.trim().parse::<u64>()
    {
        args.insert("page".into(), json!(n));
    }
    Ok(())
}

fn run_op(e: &mut Engine, id: u64, raw: &str, params: Map<String, Value>, ctx: &Ctx) -> Res<Value> {
    // (item 64, rule A: a command by its exact name; another spelling or one of ~60 other names was read as a command without a
    // word, and is refused with the closest names)
    let name = raw.to_string();
    if name == "__panic" && e.settings.test_hooks {
        super::engine::test_hook_panic("edit");
    }
    // An automation tool a named command runs is that command: one name for one action (item 29.9).
    if let Some((cmd, ..)) = NAMED.iter().find(|(_, t, _)| *t == name) {
        return Err(WhiqError::invalid(
            format!("`{name}` is the command `{cmd}`"),
            format!("run {cmd} (list_commands with query: \"{cmd}\" gives its parameters)"),
        ));
    }
    // The tools open, save and close a document (and count its saves: documents_touched); a desktop command id is a second name for
    // a command that has its own (item 29.9, blind review).
    let own = TOOL_READS.iter().find(|(c, _)| *c == name).map(|(_, t)| *t);
    if let Some(use_instead) = own {
        return Err(WhiqError::new(code::UNSUPPORTED, format!("`{name}` is not run as a command here"), format!("use {use_instead}")));
    }
    let count = e.doc(id)?.info.pages.len();
    let mut args: Map<String, Value> = params.into_iter().filter(|(k, _)| k.as_str() != "caller").collect();
    match name.as_str() {
        "set_metadata" => return set_metadata(e, id, &args),
        "search" => {
            if args.get("query").and_then(Value::as_str).is_none_or(|q| q.is_empty()) {
                return Err(WhiqError::invalid("search needs `query`", "e.g. {command: \"search\", params: {query: \"total\"}}"));
            }
            let mut t = json!({"doc": id});
            for (k, v) in args {
                t[k] = v;
            }
            ctx.stage("searching", 1);
            let mut v = e.tool("text_find", t)?;
            if let Some(o) = v.as_object_mut() {
                o.insert("document".into(), json!(handle(id)));
            }
            return Ok(v);
        }
        "redact" => {
            // AGREED LIMIT (owner, 2026-11-28): a redact op applies (removes the content) unless apply: false, said in the description — why: item 26 rule 4,
            // "Defaults - agreed" — the reference program's own default.
            let apply = args.remove("apply").and_then(|v| v.as_bool()).unwrap_or(true);
            let again = args.clone();
            // WHIQ item 30: the op is whole or nothing, whatever runs it (a keepGoing batch
            // included): its own checkpoint, put back when the check below fails.
            let by_text = again.contains_key("find") || again.contains_key("words") || again.contains_key("pattern");
            let before = if apply && by_text { e.auto.session.batch_checkpoint(DocId(id)) } else { None };
            let mut marked = run_tool(e, id, "redact_mark", args, count, ctx)?;
            if apply {
                // The marks applied: every pending one (earlier marks and another program's too), with its overlay text.
                let boxes: Vec<(usize, Vec<[f32; 8]>, Option<String>)> = e
                    .doc(id)?
                    .info
                    .annotations
                    .iter()
                    .filter(|m| m.subtype == "Redact")
                    .map(|m| {
                        let r = m.rect;
                        let quads = if m.quads.is_empty() { vec![[r[0], r[3], r[2], r[3], r[0], r[1], r[2], r[1]]] } else { m.quads.clone() };
                        (m.page, quads, m.overlay.clone())
                    })
                    .collect();
                let applied = run_tool(e, id, "redact_apply", Map::new(), count, ctx)?;
                marked["applied"] = applied;
                // The redaction verifies itself with the interpreter that removed the content, so
                // a page it misreads passes both. Read again by the reader the search and the
                // agent's own reading use: what was searched for must be found no more, except as
                // the overlay text drawn on a box applied now.
                if by_text {
                    let mut check = again;
                    check.insert("doc".into(), json!(id));
                    let props = crate::tools::find("redact_mark").and_then(|d| d.input_schema.get("properties").and_then(Value::as_object).cloned());
                    fix_pages(&mut check, count, props.as_ref())?;
                    let check = Value::Object(check);
                    let (left, pages) =
                        e.auto.redact_still_readable(&crate::json::Args(&check), &boxes).map_err(|err| e.tool_error("redact", err))?;
                    if left > 0 {
                        let undone = before.is_some_and(|c| e.auto.session.batch_restore(DocId(id), c).is_ok());
                        return Err(WhiqError::new(
                            code::FAILED,
                            format!(
                                "the redaction was applied but {left} match(es) of what it searched for can still be read (page(s) {pages:?}){}",
                                if undone { ": it was undone, nothing was changed" } else { "" }
                            ),
                            "the text is drawn in a way the redaction cannot remove safely; redact those pages by rect, or whole_pages: true",
                        )
                        .with("still_readable_pages", json!(pages)));
                    }
                }
            }
            return Ok(marked);
        }
        _ => {}
    }
    // A text markup found by `find` without a page: every page the text is on.
    let markup = name == "annotate";
    if markup && !args.contains_key("page") && args.get("find").and_then(Value::as_str).is_some() {
        let find = args.get("find").cloned().unwrap_or(Value::Null);
        // AGREED LIMIT (owner, 2026-11-28): a markup by text marks the first 100,000 matches; the op's result says when there were more — why: item 26 rule 5 —
        // arbitrary by agreement.
        let found = e.tool("text_find", json!({"doc": id, "query": find, "limit": 100_000}))?;
        let mut pages: Vec<u64> = found
            .get("matches")
            .and_then(Value::as_array)
            .map(|m| m.iter().filter_map(|x| x.get("page").and_then(Value::as_u64)).collect())
            .unwrap_or_default();
        pages.dedup();
        if pages.is_empty() {
            return Err(WhiqError::new(
                code::NOT_FOUND,
                format!("the text {find} is not in the document"),
                "find it first (the command search) and pass the words exactly as they are on the page",
            ));
        }
        let mut done = Vec::new();
        for p in pages {
            let mut a = args.clone();
            a.insert("page".into(), json!(p));
            done.push(run_tool(e, id, "comment_add", a, count, ctx)?);
        }
        // (the 100,000 said: text_find's `complete` is false when it stopped there)
        let mut out = json!({"pages_marked": done.len(), "results": done});
        if found.get("complete").and_then(Value::as_bool) == Some(false) {
            out["note"] = json!("the text is found more than 100,000 times: the pages of the first 100,000 were marked; mark the rest by page");
        }
        return Ok(out);
    }
    match name.as_str() {
        "insert_file" | "insert_blank" => {
            args.entry("at").or_insert(json!(count + 1));
        }
        "extract_pages" => {
            if let Some(p) = args.remove("path") {
                args.insert("out".into(), p);
            }
        }
        "split" if !args.contains_key("out_dir") => {
            let dir = e.settings.write_root.as_ref().map_or_else(|| ".".to_string(), |r| r.to_string_lossy().into_owned());
            args.insert("out_dir".into(), json!(dir));
        }
        _ => {}
    }
    let tool = named(&name).map(str::to_string).unwrap_or(name);
    run_tool(e, id, &tool, args, count, ctx)
}

/// Run automation tool `tool` on document `id` with `args`: the document filled in, page lists
/// made lists, `file` turned into the input path, output files and folders put in the write root.
fn run_tool(e: &mut Engine, id: u64, tool: &str, mut args: Map<String, Value>, count: usize, ctx: &Ctx) -> Res<Value> {
    ctx.check()?;
    let Some(def) = crate::tools::find(tool) else {
        let mut names: Vec<&str> = NAMED.iter().map(|(n, ..)| *n).collect();
        names.extend(crate::tools::tools().iter().map(|d| d.name));
        return Err(WhiqError::new(code::NOT_FOUND, format!("unknown command `{tool}`"), "list_commands names every command")
            .with("closest", json!(closest(tool, names, 5))));
    };
    let props = def.input_schema.get("properties").and_then(Value::as_object).cloned();
    if props.as_ref().is_some_and(|p| p.contains_key("doc")) {
        args.insert("doc".into(), json!(id));
    }
    // Comments, measurements and stamps carry the caller (or --author) unless the op names one.
    if props.as_ref().is_some_and(|p| p.contains_key("author"))
        && !args.contains_key("author")
        && let Some(who) = e.caller.clone()
    {
        args.insert("author".into(), json!(who));
    }
    fix_pages(&mut args, count, props.as_ref())?;
    // Input files.
    if let Some(f) = args.remove("file") {
        let key = if props.as_ref().is_some_and(|p| p.contains_key("file")) { "file" } else { "path" };
        let p = f.as_str().ok_or_else(|| WhiqError::invalid("file must be a path", "name the input file"))?;
        args.insert(key.into(), json!(e.resolve_input(p)?.to_string_lossy()));
    } else if INPUT_PATH_TOOLS.contains(&tool)
        && let Some(p) = args.get("path").and_then(Value::as_str).map(str::to_string)
    {
        args.insert("path".into(), json!(e.resolve_input(&p)?.to_string_lossy()));
    }
    if let Some(Value::Array(files)) = args.remove("files") {
        let mut out = Vec::new();
        for f in files {
            if let Some(p) = f.as_str() {
                out.push(json!(e.resolve_input(p)?.to_string_lossy()));
            }
        }
        args.insert("paths".into(), json!(out));
    }
    // Output files and folders, in the write root (an existing file renamed OLD_ first).
    let overwrite = args.remove("overwrite").and_then(|v| v.as_bool()).unwrap_or(false);
    let mut renamed = Vec::new();
    let out_keys: Vec<&str> = if INPUT_PATH_TOOLS.contains(&tool) { vec!["out"] } else { vec!["out", "path"] };
    let mut written = Vec::new();
    for key in out_keys {
        if let Some(p) = args.get(key).and_then(Value::as_str).map(str::to_string)
            && props.as_ref().is_some_and(|pp| pp.contains_key(key))
        {
            let (target, r) = e.resolve_output(&p, overwrite)?;
            renamed.extend(r);
            written.push(target.clone());
            args.insert(key.into(), json!(target.to_string_lossy()));
        }
    }
    // A folder output (split, extract images…) is written into a new folder beside it, then each file is moved in, an existing file
    // of the same name renamed OLD_ first (item 26 blind review, C32 / I4: `split` replaced parts/untitled-part1.pdf with no copy).
    let mut staged: Vec<(std::path::PathBuf, std::path::PathBuf)> = Vec::new();
    for key in ["out_dir", "folder"] {
        if let Some(p) = args.get(key).and_then(Value::as_str).map(str::to_string)
            && props.as_ref().is_some_and(|pp| pp.contains_key(key))
        {
            let (target, _) = e.resolve_output(&p, true)?;
            std::fs::create_dir_all(&target).map_err(|err| classify(&format!("{}: {err}", target.display()), tool))?;
            let mut n = 1u32;
            let stage = loop {
                let cand = target.join(format!(".pdfcraft-writing-{}-{n}", std::process::id()));
                if !cand.exists() {
                    break cand;
                }
                n = n.saturating_add(1);
            };
            std::fs::create_dir_all(&stage).map_err(|err| classify(&format!("{}: {err}", stage.display()), tool))?;
            args.insert(key.into(), json!(stage.to_string_lossy()));
            staged.push((stage, target));
        }
    }
    let run = e.tool(tool, Value::Object(args));
    let mut moved: Vec<(String, String)> = Vec::new();
    for (stage, target) in &staged {
        let files: Vec<std::path::PathBuf> = std::fs::read_dir(stage).map(|d| d.flatten().map(|f| f.path()).collect()).unwrap_or_default();
        for f in files {
            let Some(name) = f.file_name() else { continue };
            let dest = target.join(name);
            if run.is_ok() {
                renamed.extend(e.keep_old(&dest, overwrite)?);
                std::fs::rename(&f, &dest).map_err(|err| classify(&format!("{}: {err}", dest.display()), tool))?;
                e.wrote(&dest);
            } else {
                let _ = std::fs::remove_file(&f);
            }
        }
        let _ = std::fs::remove_dir(stage);
        moved.push((stage.to_string_lossy().into_owned(), target.to_string_lossy().into_owned()));
    }
    let mut v = run?;
    // (the answer names the files where they are now)
    if !moved.is_empty() {
        let mut s = v.to_string();
        for (from, to) in &moved {
            s = s.replace(&json!(from).to_string().trim_matches('"').to_string(), json!(to).to_string().trim_matches('"'));
        }
        v = serde_json::from_str(&s).unwrap_or(v);
    }
    for w in &written {
        e.wrote(w);
    }
    if !renamed.is_empty()
        && let Some(o) = v.as_object_mut()
    {
        o.insert("previous_files_renamed".into(), json!(renamed));
    }
    Ok(v)
}

fn set_metadata(e: &mut Engine, id: u64, args: &Map<String, Value>) -> Res<Value> {
    // (review of item 64, rule A: a field it does not have was dropped without a word)
    only_params("set_metadata", args, &["title", "author", "subject", "keywords", "creator", "producer", "custom"], e.settings.test_hooks)?;
    let mut set = Vec::new();
    for (k, key) in
        [("title", "Title"), ("author", "Author"), ("subject", "Subject"), ("keywords", "Keywords"), ("creator", "Creator"), ("producer", "Producer")]
    {
        if let Some(v) = args.get(k) {
            let value = match v {
                Value::String(s) => s.clone(),
                Value::Array(a) => a.iter().filter_map(Value::as_str).collect::<Vec<_>>().join(", "),
                other => other.to_string(),
            };
            e.tool("doc_set_info", json!({"doc": id, "key": key, "value": value}))?;
            set.push(key.to_string());
        }
    }
    if let Some(Value::Object(custom)) = args.get("custom") {
        for (k, v) in custom {
            e.tool("doc_set_info", json!({"doc": id, "key": k, "value": v.as_str().map_or_else(|| v.to_string(), str::to_string)}))?;
            set.push(k.clone());
        }
    }
    if set.is_empty() {
        return Err(WhiqError::invalid(
            "set_metadata names no field",
            "give title, author, subject, keywords, creator, producer or custom: {name: value}",
        ));
    }
    Ok(json!({"set": set}))
}

/// `list_commands`: the named commands (with the automation tool each runs), search and ocr, and every other automation tool that
/// changes a document, each with its full parameters. WHIQ (item 64.3, owner 2026-12-10): one way in the five engines — `query`,
/// `offset`, `limit`, `continue_from` — answering {items, total, offset}; `name` went (an entry carries the full parameters it gave).
pub fn list_commands(a: &Map<String, Value>) -> Value {
    let all = crate::tools::tools();
    let covered = |tool: &str| NAMED.iter().any(|(_, t, _)| *t == tool);
    // the parameters the agent sends in `params` (the document is the call's: `doc` is not one)
    let props = |tool: &str| -> Value {
        let mut p = all
            .iter()
            .find(|d| d.name == tool)
            .and_then(|d| d.input_schema.get("properties").and_then(Value::as_object).cloned())
            .unwrap_or_default();
        p.remove("doc");
        Value::Object(p)
    };
    let params_of = |cmd: &str, tool: &str| -> Value {
        match cmd {
            "ocr" => {
                json!({"pages": {"type": ["string", "integer", "array"]}, "dpi": {"type": "number", "minimum": 72, "maximum": 600}, "skip_text_pages": {"type": "boolean"}})
            }
            "set_metadata" => {
                json!({"title": {"type": "string"}, "author": {"type": "string"}, "subject": {"type": "string"}, "keywords": {"type": ["string", "array"]}, "creator": {"type": "string"}, "producer": {"type": "string"}, "custom": {"type": "object"}})
            }
            _ => props(tool),
        }
    };
    let q = a.get("query").and_then(Value::as_str).map(str::to_lowercase);
    let hit = |name: &str, desc: &str| q.as_ref().is_none_or(|q| q.split_whitespace().all(|w| name.contains(w) || desc.to_lowercase().contains(w)));
    let mut items: Vec<Value> =
        NAMED.iter().filter(|(n, _, d)| hit(n, d)).map(|(n, t, d)| json!({"command": n, "description": d, "params": params_of(n, t)})).collect();
    items.extend(
        all.iter()
            .filter(|d| !covered(d.name) && !TOOL_READS.iter().any(|(c, _)| *c == d.name) && hit(d.name, d.description))
            .map(|d| {
                let mut params = props(d.name);
                let mut description = d.description.to_string();
                // WHIQ (item 75): Export PDF reads scanned pages by OCR first, as Acrobat's export does
                if d.name == "doc_export_office" {
                    params["ocr"] = json!({"type": "string", "enum": ["auto", "off", "force"], "description": "auto (default): the pages with no text layer (scans) are read by OCR first, as Acrobat's Recognize text if needed; off: only the text layer; force: every page read by OCR"});
                    description.push_str(" Pages with no text layer (scans) are read by OCR first (ocr: auto) and named in ocr_pages; the PDF itself is not changed.");
                }
                json!({"command": d.name, "description": description, "params": params})
            }),
    );
    let total = items.len();
    let offset = a.get("offset").or_else(|| a.get("continue_from")).and_then(Value::as_u64).unwrap_or(0) as usize;
    let limit = a.get("limit").and_then(Value::as_u64).map_or(usize::MAX, |l| l as usize);
    json!({"items": items.into_iter().skip(offset).take(limit).collect::<Vec<_>>(), "total": total, "offset": offset})
}

/// The commands one of this server's own tools does (one name for one action, item 29.9): refused through execute with the
/// tool to use, and (WHIQ item 75) not listed. The commands that only read otherwise (Column select's `text_extract` with
/// `rect`, `text_lines`, `form_fields`, the measurements, the checks…) are listed and run as any command.
const TOOL_READS: &[(&str, &str)] = &[
    ("doc_save", "the tool save (or save_to on execute and batch)"),
    ("doc_close", "the tool close"),
    ("command_run", "execute with the command's own name (list_commands names them)"),
    ("command_batch", "batch with the commands' own names (list_commands names them)"),
    ("doc_open", "the tool open"),
    ("doc_list", "the tool server_status (its open documents)"),
    ("doc_info", "the tool inspect"),
    ("doc_inspect", "the tool inspect"),
    ("page_render", "the tool render"),
    ("render_preview", "the tool render"),
    ("command_list", "the tool list_commands"),
    ("text_find", "the command search"),
];

/// The parameters of the command ocr (list_commands gives their schema).
const OCR_PARAMS: &[&str] = &["pages", "dpi", "skip_text_pages"];

/// A command whose parameters are this layer's own (set_metadata, ocr): one it does not read is refused with what it takes (review of
/// item 64, rule A — the others are checked by the tool they run).
/// (`hooks`: the contract tests' own `__` parameters pass, only when the test hooks are on — never for an agent.)
fn only_params(cmd: &str, args: &Map<String, Value>, takes: &[&str], hooks: bool) -> Res<()> {
    match args.keys().find(|k| !takes.contains(&k.as_str()) && !(hooks && k.starts_with("__"))) {
        Some(k) => Err(WhiqError::invalid(
            format!("{cmd}: `{k}` is not a parameter (it takes {})", takes.join(", ")),
            format!("list_commands with query: \"{cmd}\" gives its parameters; fix them and call again"),
        )),
        None => Ok(()),
    }
}
