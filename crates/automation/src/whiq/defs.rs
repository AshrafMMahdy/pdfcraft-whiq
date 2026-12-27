//! The tools `pdfcraft-cli mcp` lists in this fork (WHIQ item 29.9, owner 2026-12-01: the vocabulary the craft engines share):
//! the control tools (`server_status`, `job_status`, `cancel`; `evict` is the platform's), the document tools (`new`, `open`, `save`,
//! `close`, `inspect`), the reading tools (`export_markdown`, `render`), the command door (`list_commands`, `execute`, `batch`) and
//! `convert`. Every change is a command; search and ocr are commands too. No old name is kept (owner 2026-11-14).
//! Every tool takes the common arguments `caller` and `async`; a reading tool `continue_from` too (item 26).

use serde_json::{Value, json};

struct Hints {
    read_only: bool,
    destructive: bool,
    idempotent: bool,
}

const RO: Hints = Hints { read_only: true, destructive: false, idempotent: true };
const WRITE: Hints = Hints { read_only: false, destructive: false, idempotent: false };
const DESTRUCTIVE: Hints = Hints { read_only: false, destructive: true, idempotent: false };
const CONTROL: Hints = Hints { read_only: false, destructive: false, idempotent: true };

fn obj(props: Value, required: &[&str]) -> Value {
    let mut p = props;
    if let Some(o) = p.as_object_mut() {
        o.insert("caller".into(), json!({"type":"string","description":"Who asks (comments and the last modifier carry it)."}));
        o.insert(
            "async".into(),
            json!({"type":"boolean","description":"Run as a job at once: the answer is {job_id, status: running}; poll job_status."}),
        );
    }
    json!({ "type": "object", "properties": p, "required": required, "additionalProperties": false })
}

/// Reading tools continued by their own arguments, not `continue_from`: the control tools, whose answers are short (item 26 blind
/// review: they took continue_from and ignored it), and open (a reader since point 144, but called again it opens the file again).
pub const OWN_CONTINUATION: &[&str] = &["job_status", "cancel", "server_status", "open"];

fn tool(name: &str, title: &str, desc: &str, mut schema: Value, h: Hints, files: Option<Value>) -> Value {
    // WHIQ (item 26, rule 2): `continue_from` on a reading tool only — a tool that changes the document is never called again for the
    // rest of its answer (it would repeat its changes); `max_bytes` is gone (one answer size, the platform's)
    if h.read_only
        && !OWN_CONTINUATION.contains(&name)
        && let Some(o) = schema.get_mut("properties").and_then(Value::as_object_mut)
    {
        o.insert(
            "continue_from".into(),
            json!({"type":"integer","minimum":0,"description":"Resume an answer cut to the answer rule: the continue_from it gave."}),
        );
    }
    let mut t = json!({
        "name": name,
        "title": title,
        "description": desc,
        "inputSchema": schema,
        "annotations": { "title": title, "readOnlyHint": h.read_only, "destructiveHint": h.destructive, "idempotentHint": h.idempotent, "openWorldHint": false },
    });
    if let Some(f) = files {
        t["_meta"] = json!({ "whiq/files": f });
    }
    t
}

const DOCUMENT: &str = "The document handle (doc-N, or N) from open / new / convert; default the active document.";
const PAGES: &str = "Pages: \"4\", \"2-9\", \"1,3,5-9\", \"10-\" (to the end), \"all\", \"last\", or a list of numbers. 1-based.";

fn document() -> Value {
    json!({"type":["string","integer"],"description":DOCUMENT})
}
fn pages(extra: &str) -> Value {
    json!({"type":["string","integer","array"],"items":{"type":["integer","string"]},"description":format!("{PAGES} {extra}")})
}
fn read_path(what: &str) -> Value {
    json!({"type":"string","description":format!("{what} (inside the read root; a relative path resolves there, then in the write root). Opens it as the active document, or reuses it when already open.")})
}
fn out_path(what: &str) -> Value {
    json!({"type":"string","description":format!("{what} (inside the write root; relative paths resolve there). An existing file is renamed OLD_<name> unless overwrite is true or the server runs with --automation-no-old-copies.")})
}

/// Every tool definition, in `tools/list` order.
pub fn definitions() -> Vec<Value> {
    let opens = |keys: &[&str]| Some(json!({ "read": keys, "opens": true }));
    let mut defs = vec![
        tool(
            "server_status",
            "Server status",
            "The engine's state: version, memory, fonts, OCR models, roots, open documents (handle, name, path, pages, dirty, active), the running call, jobs, recovered files, evicted documents, checkpoints and limits. Answered even while a call runs.",
            obj(json!({}), &[]),
            RO,
            None,
        ),
        tool(
            "job_status",
            "Job status",
            "A job's state: {job_id, tool, status: running|done|failed|cancelled, elapsed_ms, progress 0..1, stage, steps {done,total}, retry_after_ms (running), next_step, result (done) | error (failed, cancelled)}. Without job_id: every job ({jobs}).",
            obj(json!({"job_id":{"type":["string","integer"],"description":"job-N (or N) from a running answer."}}), &[]),
            RO,
            None,
        ),
        tool(
            "cancel",
            "Cancel a call or job",
            "Stop the running call (or job job_id). A stopped batch leaves the document as it was before the call; an ocr run alone keeps the pages it read. Answers {cancelled, status, job_id, tool, next_step}.",
            obj(json!({"job_id":{"type":["string","integer"]}}), &[]),
            CONTROL,
            None,
        ),
        tool(
            "evict",
            "Release the documents",
            "Auto-save every document with unsaved changes to <name>.recovered-<stamp>.pdf in the write root, then close them all (the platform's memory release). Answers {evicted: [{document, name, recovered_path, original_path, dirty}]}.",
            obj(json!({}), &[]),
            CONTROL,
            None,
        ),
        tool(
            "list_commands",
            "List the commands",
            "The commands execute and batch run, as {items, total, offset}: each with what it does and its full parameters (query filters by words of the name or description; offset / limit page the list). With a query, the names of the matches a page leaves out are in `not_shown`.",
            obj(json!({"query":{"type":"string"},"offset":{"type":"integer","minimum":0},"limit":{"type":"integer","minimum":1}}), &[]),
            RO,
            None,
        ),
        tool(
            "execute",
            "Run a command",
            "Run one command on a document: {command, params}. The commands: rotate {pages, degrees}, delete_pages {pages}, move_pages {pages, to}, extract_pages {pages, path} (a new PDF; delete: true also removes them), split {every | before | bookmarks | max_mb, out_dir}, insert_blank {at?, width?, height?}, insert_file {file, at?, pages?}, replace_pages {pages, file, from_pages?}, duplicate_pages {pages, at?}, reverse_pages {pages?}, crop {pages?, margins | rect, box?}, fill_form {values: {field: value}}, add_field, delete_field, annotate {type: note|highlight|underline|strikeout|squiggly|rectangle|oval|line|arrow|textbox|stamp|…, page, rect | at | find (every match), contents, color}, delete_comment, redact {find | words | rect + page | pattern, apply?: true}, watermark {text | file, pages?, opacity, rotation, …}, header_footer {header_left…footer_right, pages?}, add_text {page, text, at | rect, size, bold, color, align}, add_image {page, file, rect?}, set_metadata {title?, author?, subject?, keywords?}, bookmark {title, page}, delete_bookmark, label_pages {from, to, style, prefix}, link, flatten {comments?, fields?}, protect {open_password?, permissions_password?, …}, unprotect, attach {file}, undo, search {query, limit?, start_page?, skip?} (every match with its page and rectangles in points from the top-left of the displayed page, as render draws it; pass next.start_page and next.skip back for the rest), ocr {pages?, dpi?, skip_text_pages?} (adds an invisible text layer to scanned pages, page by page: stopped, it keeps the pages read and names the rest in continue_with; with words [{page, text, box}] the words another OCR engine read are added instead, and doc_export_office then lays the pages out) — and every other PdfCraft command list_commands names. Input files are named by `file` / `files`; files written go in the write root (an existing one renamed OLD_ first unless overwrite). A command that fails leaves nothing of itself. save_to saves the document there once it is done (as save does; when that save fails, nothing of the call is applied). Answers the command's result with its `document` (and `saved`).",
            obj(
                json!({
                    "document": document(),
                    "command": {"type":"string","description":"The command (list_commands names them)."},
                    "params": {"type":"object","description":"The command's parameters."},
                    "save_to": out_path("Save the document here once the command is done"),
                    "overwrite": {"type":"boolean"}
                }),
                &["command"],
            ),
            WRITE,
            Some(json!({"read": ["params.file", "params.files[]"], "opens": false})),
        ),
        tool(
            "batch",
            "Run several commands",
            "Run many commands on one document in one call, in order: commands = [{command, params}, …], each as execute takes it. All or nothing: when one fails the document is as it was before the call (rolled_back) and the answer names it (failed_at); keepGoing: true applies what it can and reports each failure. A stop (cancel) puts the document back as it was before the call. save_to saves the document there once the commands are done (as save does; when that save fails, nothing of the call is applied). Answers {document, applied, failed, results: [{index, command, status, result | error}], pages, dirty, saved?}.",
            obj(
                json!({
                    "document": document(),
                    "commands": {"type":"array","minItems":1,"items":{"type":"object"},"description":"The commands, in order: {command, params}."},
                    "keepGoing": {"type":"boolean","description":"Apply the commands that work and report the failures (default false: all or nothing)."},
                    "save_to": out_path("Save the document here once the commands are done"),
                    "overwrite": {"type":"boolean"}
                }),
                &["commands"],
            ),
            WRITE,
            Some(json!({"read": ["commands[].params.file", "commands[].params.files[]"], "opens": false})),
        ),
        tool(
            "new",
            "New blank PDF",
            "Start a new PDF of blank pages (size A4 default, Letter, A3, A5, Legal, or [width, height] in points; landscape: true turns it) and make it the active document. Build it with commands (add_text, add_image, insert_file…) and save it with a path.",
            obj(
                json!({"pages":{"type":"integer","minimum":1,"description":"Number of pages (default 1)."},"size":{"type":["string","array"],"items":{"type":"number","exclusiveMinimum":0},"minItems":2,"maxItems":2,"description":"A4 (default), Letter, Legal, A3, A5, or [width, height] in points."},"landscape":{"type":"boolean"},"name":{"type":"string","description":"File name it is saved under by default (default untitled.pdf)."}}),
                &[],
            ),
            WRITE,
            Some(json!({"read": [], "opens": true})),
        ),
        tool(
            "open",
            "Open a PDF",
            "Open a PDF and make it the active document. Answers {document (the handle), name, path, pages, dirty, editable, encrypted, title, author}. A file of --open-job-mb or more opens as a job.",
            obj(
                json!({"path": read_path("The PDF"), "password": {"type":"string","description":"User or owner password of an encrypted PDF."}}),
                &["path"],
            ),
            // WHIQ (point 144): opening a PDF to read it changes no file — a reader, as every engine's open
            RO,
            opens(&["path"]),
        ),
        tool(
            "save",
            "Save the PDF",
            "Save a document as PDF: in place (an incremental update that keeps signatures valid) or to path (a full rewrite; the document is on that file after). The write is atomic. Answers {path, bytes, incremental, document}.",
            obj(
                json!({"document": document(), "path": out_path("Save as this file (.pdf)"), "full":{"type":"boolean","description":"Force a full rewrite (false: an incremental update)."}, "overwrite":{"type":"boolean"}}),
                &[],
            ),
            DESTRUCTIVE,
            None,
        ),
        tool(
            "close",
            "Close the PDF",
            "Close a document to free its memory. Refused while it has unsaved changes unless discard: true (the changes are then lost).",
            obj(json!({"document": document(), "discard":{"type":"boolean","description":"Drop unsaved changes."}}), &[]),
            DESTRUCTIVE,
            None,
        ),
        tool(
            "inspect",
            "Document properties and contents",
            "Without kind: metadata (title, author, subject, keywords, creator, producer, dates), PDF version, file size, page count and sizes, bookmarks, form fields, annotations, attachments, fonts, layers, security and repair notes. With kind, the full list of one kind: comments (annotations with their author, contents, page, rect, replies, status), fields (form fields with type, value, options, page, rect), bookmarks (titles, pages, nesting), images (per page: rect, pixel size, colour space), links (page, rect, target), attachments, fonts, layers, pages (size, rotation, label); pages limits comments and images to those pages. Of a document, or of path (opened for this). Long lists are cut with continue_from.",
            obj(
                json!({
                    "document": document(),
                    "path": read_path("A PDF to inspect"),
                    "kind": {"type":"string","enum":["comments","fields","bookmarks","images","links","attachments","fonts","layers","pages"]},
                    "pages": pages("kind comments and images: only these pages (default all).")
                }),
                &[],
            ),
            RO,
            opens(&["path"]),
        ),
        tool(
            "export_markdown",
            "Read a PDF as text",
            "Read pages as structured text, page by page in reading order: headings as # (told from body text by the body size over windows of 8 pages), tables as Markdown pipe tables, paragraphs (format markdown, the default), or plain lines (format text). A page with no text layer (a scan) is marked no_text_layer and named in notes: the platform's OCR tool (ocr_to_markdown) reads it. Every answer carries page_count and the metadata. Windowed: only the pages asked for are laid out; an answer over the answer rule is cut at a page with continue_from (the next page number) — call again with it; a page larger than the rule on its own comes alone, cut by the rule (result_truncated names the file that holds it whole). A stop after some pages (a cancel, a failure, a bug) keeps the pages read before it: they are answered with continue_from, stopped (cancelled, failed or panic) and stop_error {code, reason} (failed, panic); after a panic the document is released (evicted) and next_step names the file to read by path. A stop before any page fails the call. Answers {document, name, page_count, metadata, pages: [{page, text, chars, tables, no_text_layer?}], notes?, continue_from?, next_page?, stopped?, stop_error?}.",
            obj(
                json!({
                    "document": document(),
                    "path": read_path("The PDF to read"),
                    "pages": pages("Default: all, delivered in windows."),
                    "format": {"type":"string","enum":["markdown","text"],"description":"markdown (default): headings, tables and paragraphs; text: the plain reading-order lines."}
                }),
                &[],
            ),
            RO,
            opens(&["path"]),
        ),
        tool(
            "render",
            "Render pages",
            "Render a window of pages, never the whole file: format svg (default) is vector — each page one self-contained SVG in points (viewBox = the displayed page) with the page's text as an invisible, selectable and searchable text layer (text_layer, default true); format png gives PNG images at dpi (default 110) as image blocks, to look at. Answers {document, page_count, format, pages: [{page, width, height, rotation, svg? | path?}], continue_from?}; an answer over the answer rule is cut at a page with continue_from (the next page); a page larger than the rule on its own comes alone, cut by the rule (result_truncated names the file that holds the whole answer, the page's SVG whole). With out_dir the pages are written there as files (<stem>_p0001.svg / .png) and only their paths come back.",
            obj(
                json!({
                    "document": document(),
                    "path": read_path("The PDF to render"),
                    "pages": pages("Default: 1."),
                    "format": {"type":"string","enum":["svg","png"]},
                    "text_layer": {"type":"boolean","description":"SVG: add the invisible selectable text layer (default true)."},
                    "dpi": {"type":"number","exclusiveMinimum":0,"description":"PNG resolution (default 110); a page larger than 8,192 pixels a side or 64 million pixels is drawn at less, and its dpi says so."},
                    "out_dir": {"type":"string","description":"Write each page as a file in this folder of the write root instead of answering it inline."},
                    "overwrite": {"type":"boolean","description":"With out_dir: replace page files of the same name (default: an existing one is renamed OLD_ first)."}
                }),
                &[],
            ),
            RO,
            opens(&["path"]),
        ),
        tool(
            "convert",
            "Make a PDF (PDFs, images, HTML, Markdown, text)",
            "Make one PDF from files and text, in order: PDFs (as they are; pages chooses each input's pages), images (PNG, JPEG, TIFF, GIF, BMP, JPEG 2000: one page each), plain-text files, HTML (a file in inputs, or html) or Markdown (a .md file, or markdown): headings, paragraphs with bold/italic/code, lists, block quotes, code blocks, rules, tables with a ruled grid and a shaded header, images, links, page breaks (\\pagebreak or <div style=\"page-break-before:always\">). Arabic, Hebrew and Thai text is drawn with the embedded craft-fonts faces, right to left where it is. Several sources are combined in order with a bookmark per file. The PDF is written to path and opened as the active document. Answers {path, pages, bytes, document, sources, notes}.",
            obj(
                json!({
                    "inputs": {"type":"array","items":{"type":"string"},"description":"Files to convert and combine, in order (inside the read root)."},
                    "pages": {"type":"array","items":{"type":["string","null"]},"description":"Each input's pages, in step with inputs: \"1-3, 6\", or null for all."},
                    "markdown": {"type":"string","description":"Markdown text to typeset."},
                    "html": {"type":"string","description":"HTML text to typeset."},
                    "path": out_path("The PDF to write"),
                    "page_size": {"type":["string","array"],"items":{"type":"number"},"description":"A4 (default), Letter, Legal, A3, A5, or [width, height] in points (HTML/Markdown/text)."},
                    "landscape": {"type":"boolean"},
                    "margin": {"type":"number","minimum":0,"description":"Page margin in points (default 56; HTML and Markdown); it must leave room between the margins for a heading line (twice font_size at 1.32 line spacing): more is refused, naming the most that fits."},
                    "font_size": {"type":"number","exclusiveMinimum":0,"description":"Body text size in points (default 10.5; HTML, Markdown and text)."},
                    "title": {"type":"string","description":"The PDF's title (default: the first heading or the file name)."},
                    "overwrite": {"type":"boolean"}
                }),
                &["path"],
            ),
            WRITE,
            Some(json!({"read": ["inputs[]"], "opens": false})),
        ),
    ];
    // WHIQ (item 64, A4, owner 2026-12-10): convert says itself which of its inputs a host that prints web pages prints (HTML, and
    // Markdown laid out as a page) — as a browser's Save as PDF — where PdfCraft typesets them when it runs on its own: the platform
    // reads this instead of the tool's name.
    for d in &mut defs {
        if d["name"] == "convert" {
            // (review of item 64) each argument and extension with what it is, HTML or Markdown, so the host reads none of them by name
            d["_meta"]["whiq/printed_by_host"] = json!({
                "arguments": {"html": "html", "markdown": "markdown"},
                "inputs": {"argument": "inputs", "extensions": {"html": "html", "htm": "html", "xhtml": "html", "md": "markdown", "markdown": "markdown", "mdown": "markdown"}}
            });
        }
    }
    for d in &mut defs {
        let name = d["name"].as_str().unwrap_or_default().to_string();
        // (S2) the platform's: a supervisor reads this to keep it off an agent's list
        if name == "evict" {
            d["_meta"]["whiq/audience"] = json!("platform");
        }
        // (item 29.9, as 29.8) the calls that only read, for the platform's Plan mode and its read-only advisor: execute and batch are
        // writing tools (not destructive: that would refuse a search while planning), and a call with save_to writes
        let reads = super::edit::read_commands();
        if name == "execute" {
            d["_meta"]["whiq/reads_when"] = json!({"command": reads, "save_to": [null]});
        }
        if name == "batch" {
            d["_meta"]["whiq/reads_when"] = json!({"commands[].command": reads, "save_to": [null]});
        }
        // (point 162) a close without `discard` loses nothing (a PDF with unsaved changes is refused), as closing one in Acrobat that
        // was only read; `discard: true` drops the unsaved changes
        if name == "close" {
            d["_meta"]["whiq/writes_when"] = json!(["discard"]);
        }
    }
    defs
}

/// The tool names, for `closest`.
pub fn names() -> Vec<String> {
    definitions().iter().filter_map(|d| d.get("name").and_then(Value::as_str).map(str::to_string)).collect()
}

/// One tool's definition.
pub fn find(name: &str) -> Option<Value> {
    definitions().into_iter().find(|d| d.get("name").and_then(Value::as_str) == Some(name))
}

#[cfg(test)]
mod tests {
    /// WHIQ (point 144): opening a PDF is a reader (the platform reads the mark: a turn that only opens to read is not told to size up
    /// a job of making), and it takes no continue_from (called again it opens the file again); new, save and close still write.
    #[test]
    fn open_is_a_reader_without_continue_from() {
        let open = super::find("open").unwrap();
        assert_eq!(open["annotations"]["readOnlyHint"], true, "{open}");
        assert_eq!(open["annotations"]["destructiveHint"], false, "{open}");
        assert!(open["inputSchema"]["properties"].get("continue_from").is_none(), "{open}");
        for w in ["new", "save", "close"] {
            assert_eq!(super::find(w).unwrap()["annotations"]["readOnlyHint"], false, "{w}");
        }
    }

    /// WHIQ (point 162): a close reads unless it discards — the platform lets a planning chat close a PDF it only read; the other
    /// tools carry no such mark.
    #[test]
    fn a_close_writes_only_when_it_discards() {
        assert_eq!(super::find("close").unwrap()["_meta"]["whiq/writes_when"], serde_json::json!(["discard"]));
        for w in ["new", "save", "execute", "batch", "open"] {
            assert!(super::find(w).unwrap().pointer("/_meta/whiq~1writes_when").is_none(), "{w}");
        }
    }
}
