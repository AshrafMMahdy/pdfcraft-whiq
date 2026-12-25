//! The WHIQ craft-engine contract, end to end: `pdfcraft-cli mcp` driven over stdio as the White
//! Hat IQ platform's supervisor drives it (read and write roots, author, busy-after-ms). Every
//! tool is called on PDFs these tests make themselves (Markdown, HTML, images, blank pages): a
//! text PDF, a two-column page, a table-heavy PDF, an image-only scan and a 600-page file.
//!
//! `PDFCRAFT_CLI=path` runs the suite against another binary (the release workflow's).

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc;
use std::time::Duration;

use serde_json::{Value, json};

const CODES: [&str; 18] = [
    "busy",
    "cancelled",
    "disk_full",
    "evicted",
    "failed",
    "internal",
    "invalid_argument",
    "invalid_request",
    "locked",
    "no_document",
    "not_available",
    "not_found",
    "out_of_range",
    "outside_root",
    "password_required",
    "too_large",
    "unsupported",
    "wrong_password",
];

fn bin() -> PathBuf {
    std::env::var_os("PDFCRAFT_CLI").map_or_else(|| PathBuf::from(env!("CARGO_BIN_EXE_pdfcraft-cli")), PathBuf::from)
}

/// The OCR models, for the tests that need them: beside the binary, `PDFCRAFT_MODELS`, or the
/// source tree's assets/models (fetched by `cargo xtask models`).
fn models_present() -> bool {
    let beside = bin().parent().map(|d| d.join("models").join("text-recognition.onnx").exists()).unwrap_or(false);
    let env = std::env::var_os("PDFCRAFT_MODELS").is_some_and(|d| Path::new(&d).join("text-recognition.onnx").exists());
    let tree = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/models/text-recognition.onnx").exists();
    beside || env || tree
}

struct Server {
    child: Child,
    stdin: Option<ChildStdin>,
    lines: mpsc::Receiver<String>,
    next: u64,
    pub dir: tempfile::TempDir,
}

impl Server {
    fn start(extra: &[&str]) -> Server {
        Self::start_env(extra, &[])
    }

    fn start_env(extra: &[&str], env: &[(&str, &str)]) -> Server {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join("in")).unwrap();
        std::fs::create_dir_all(dir.path().join("out")).unwrap();
        let mut cmd = Command::new(bin());
        cmd.arg("mcp")
            .arg("--automation-read-root")
            .arg(dir.path().join("in"))
            .arg("--automation-write-root")
            .arg(dir.path().join("out"))
            .args(["--author", "Test Author", "--busy-after-ms", "300"])
            .args(extra)
            .current_dir(dir.path().join("out"))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        for (k, v) in env {
            cmd.env(k, v);
        }
        let mut child = cmd.spawn().expect("start pdfcraft-cli mcp");
        let stdout = child.stdout.take().unwrap();
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            for line in BufReader::new(stdout).lines().map_while(Result::ok) {
                if tx.send(line).is_err() {
                    break;
                }
            }
        });
        let stdin = child.stdin.take();
        let mut s = Server { child, stdin, lines: rx, next: 1, dir };
        let init =
            s.request("initialize", json!({"protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": {"name": "test", "version": "1"}}));
        assert_eq!(init["result"]["serverInfo"]["name"], "pdfcraft", "{init}");
        s
    }

    fn inp(&self) -> PathBuf {
        self.dir.path().join("in")
    }

    fn out(&self) -> PathBuf {
        self.dir.path().join("out")
    }

    fn send(&mut self, v: &Value) {
        let stdin = self.stdin.as_mut().unwrap();
        writeln!(stdin, "{v}").unwrap();
        stdin.flush().unwrap();
    }

    fn wait_id(&mut self, id: u64) -> Value {
        loop {
            let line = self.lines.recv_timeout(Duration::from_secs(600)).expect("an answer from the server");
            let v: Value = serde_json::from_str(&line).unwrap();
            if v.get("id") == Some(&json!(id)) {
                return v;
            }
        }
    }

    fn request(&mut self, method: &str, params: Value) -> Value {
        let id = self.next;
        self.next += 1;
        self.send(&json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params}));
        self.wait_id(id)
    }

    /// A tools/call's raw result (`content`, `structuredContent`, `isError`), waiting out jobs.
    fn raw(&mut self, name: &str, args: Value) -> Value {
        let r = self.request("tools/call", json!({"name": name, "arguments": args}));
        let res = r.get("result").cloned().unwrap_or_else(|| panic!("{name}: no result: {r}"));
        check_shape(&res);
        let sc = &res["structuredContent"];
        if sc["status"] == "running" && sc["job_id"].is_string() && name != "job_status" {
            let job = sc["job_id"].as_str().unwrap().to_string();
            loop {
                std::thread::sleep(Duration::from_millis(200));
                let st = self.raw("job_status", json!({"job_id": job}));
                let s = &st["structuredContent"];
                match s["status"].as_str() {
                    Some("running") => continue,
                    Some("done") => return json!({"content": st["content"], "structuredContent": s["result"]}),
                    _ => return json!({"isError": true, "structuredContent": {"error": s["error"]}}),
                }
            }
        }
        res
    }

    /// A successful call's structured answer.
    fn ok(&mut self, name: &str, args: Value) -> Value {
        let r = self.raw(name, args.clone());
        assert_ne!(r["isError"], json!(true), "{name} {args} failed: {}", r["structuredContent"]);
        r["structuredContent"].clone()
    }

    /// A failed call's error object.
    fn err(&mut self, name: &str, args: Value) -> Value {
        let r = self.raw(name, args.clone());
        assert_eq!(r["isError"], json!(true), "{name} {args} should fail: {}", r["structuredContent"]);
        r["structuredContent"]["error"].clone()
    }

    fn close_stdin(&mut self) {
        self.stdin.take();
    }

    fn wait_exit(&mut self) {
        for _ in 0..600 {
            if self.child.try_wait().unwrap().is_some() {
                return;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        panic!("the server did not exit after stdin closed");
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        self.stdin.take();
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// Every answer has the contract's shape; every error one of the eighteen codes with a next step.
fn check_shape(res: &Value) {
    assert!(res["content"].is_array(), "{res}");
    if res["isError"] == json!(true) {
        let e = &res["structuredContent"]["error"];
        let code = e["code"].as_str().unwrap_or_default();
        assert!(CODES.contains(&code), "unknown code {code}: {res}");
        assert!(e["reason"].is_string() && e["next_step"].as_str().is_some_and(|s| !s.is_empty()), "{res}");
        let text = res["content"][0]["text"].as_str().unwrap_or_default();
        assert!(text.starts_with(&format!("[{code}]")) && text.contains("next_step:"), "{text}");
    }
}

const REPORT_MD: &str = "# Site Progress Report\n\n\
Prepared for the **project board**. This report covers *concrete* works.\n\n\
## Summary of quantities\n\n\
| Item | Description | Unit | Qty |\n|---|---|---|---|\n| 1.1 | Slab concrete | m3 | 523 |\n| 1.2 | Column formwork | m2 | 752 |\n| 1.3 | Reinforcement steel | kg | 9100 |\n\n\
## Next steps\n\n- Pour level 3 slab\n- Inspect formwork\n\n1. First ordered\n2. Second ordered\n\n> A quoted remark.\n\n```\ncode line 1\n```\n\n\
Visit [the site](https://example.com/site) for photos.\n";

fn make_report(s: &mut Server) -> Value {
    s.ok("convert", json!({"markdown": REPORT_MD, "path": "report.pdf"}))
}

// ---- protocol and contract --------------------------------------------------------------

#[test]
fn tools_are_listed_with_annotations_and_file_arguments() {
    let mut s = Server::start(&[]);
    let r = s.request("tools/list", json!({}));
    let tools = r["result"]["tools"].as_array().unwrap();
    let names: Vec<&str> = tools.iter().map(|t| t["name"].as_str().unwrap()).collect();
    // (item 29.9) the vocabulary the craft engines share
    assert_eq!(
        names,
        [
            "server_status",
            "job_status",
            "cancel",
            "evict",
            "list_commands",
            "execute",
            "batch",
            "new",
            "open",
            "save",
            "close",
            "inspect",
            "export_markdown",
            "render",
            "convert"
        ]
    );
    assert_eq!(tools.iter().find(|t| t["name"] == "evict").unwrap()["_meta"]["whiq/audience"], "platform");
    assert!(tools.iter().filter(|t| t["name"] != "evict").all(|t| t["_meta"]["whiq/audience"].is_null()));
    let ex = tools.iter().find(|t| t["name"] == "execute").unwrap();
    assert!(ex["_meta"]["whiq/reads_when"]["command"].as_array().unwrap().iter().any(|c| c == "search"), "{ex}");
    for t in tools {
        assert!(t["annotations"]["readOnlyHint"].is_boolean() && t["annotations"]["destructiveHint"].is_boolean(), "{t}");
        assert_eq!(t["annotations"]["openWorldHint"], json!(false));
        for common in ["caller", "async"] {
            assert!(t["inputSchema"]["properties"][common].is_object(), "{} lacks {common}", t["name"]);
        }
        // WHIQ item 26: continue_from on a reading tool only (a tool that changes the document is never called again for the rest), and no
        // max_bytes anywhere (one answer size, the platform's)
        // (the control tools' answers are short: they take no continue_from; nor does open, a reader since point 144 — called again it
        // opens the file again)
        let own = ["job_status", "cancel", "server_status", "open"].contains(&t["name"].as_str().unwrap_or(""));
        assert_eq!(t["inputSchema"]["properties"]["continue_from"].is_object(), t["annotations"]["readOnlyHint"] == true && !own, "{}", t["name"]);
        assert!(t["inputSchema"]["properties"].get("max_bytes").is_none(), "{} takes max_bytes", t["name"]);
    }
    let open = tools.iter().find(|t| t["name"] == "open").unwrap();
    assert_eq!(open["_meta"]["whiq/files"], json!({"read": ["path"], "opens": true}));
    assert_eq!(open["annotations"]["readOnlyHint"], json!(true), "point 144: opening is reading");
    let batch = tools.iter().find(|t| t["name"] == "batch").unwrap();
    assert_eq!(batch["_meta"]["whiq/files"]["read"], json!(["commands[].params.file", "commands[].params.files[]"]));
    assert_eq!(ex["_meta"]["whiq/files"]["read"], json!(["params.file", "params.files[]"]));
    // no old name answers (owner 2026-11-14)
    for old in ["open_document", "read", "edit", "list_operations", "combine", "list_jobs", "render_preview", "search", "ocr", "list_content"] {
        let r = s.request("tools/call", json!({"name": old, "arguments": {}}));
        assert_eq!(r["result"]["structuredContent"]["error"]["code"], "not_found", "{old}: {r}");
    }
    let st = s.ok("server_status", json!({}));
    assert_eq!(st["limits"]["old_copies"], json!(true));
    assert_eq!(st["limits"]["busy_after_ms"], json!(300));
    assert_eq!(st["author"], json!("Test Author"));
    assert!(st["memory"]["rss_bytes"].as_u64().unwrap() > 0);
    // Protocol errors carry the error object.
    let bad = s.request("no/such", json!({}));
    assert!(CODES.contains(&bad["error"]["data"]["code"].as_str().unwrap()), "{bad}");
}

#[test]
fn errors_name_a_code_and_a_next_step() {
    let mut s = Server::start(&[]);
    let e = s.err("export_markdwn", json!({}));
    assert_eq!(e["code"], "not_found");
    assert!(e["closest"].as_array().unwrap().iter().any(|c| c == "export_markdown"), "{e}");
    assert_eq!(s.err("export_markdown", json!({}))["code"], "no_document");
    let e = s.err("open", json!({"path": "nope.pdf"}));
    assert_eq!(e["code"], "not_found");
    let e = s.err("open", json!({"path": "/etc/hostname"}));
    assert_eq!(e["code"], "outside_root", "{e}");
    make_report(&mut s);
    let e = s.err("export_markdown", json!({"pages": "40"}));
    assert_eq!(e["code"], "out_of_range");
    let e = s.err("export_markdown", json!({"pages": "x-y"}));
    assert_eq!(e["code"], "invalid_argument");
    let e = s.err("batch", json!({"commands": [{"command": "rotaet", "params": {"pages": 1, "degrees": 90}}]}));
    assert_eq!(e["code"], "not_found");
    assert!(e["closest"].as_array().unwrap().iter().any(|c| c == "rotate"), "{e}");
    let e = s.err("job_status", json!({"job_id": "job-999"}));
    assert_eq!(e["code"], "not_found");
    // Names as listed (WHIQ item 64, rule A): another spelling of a tool or an argument, an alias or an unknown argument is refused with
    // the closest names; an enum value in another case is read and said; a number as text is refused in words (item 26, rule 1)
    let e = s.err("Render", json!({"page": "1"}));
    assert_eq!(e["code"], "not_found");
    assert!(e["closest"].as_array().unwrap().iter().any(|c| c == "render"), "{e}");
    let e = s.err("render", json!({"pages": "1", "Format": "png"}));
    assert_eq!(e["code"], "invalid_argument");
    assert!(e["next_step"].as_str().unwrap().contains("format"), "{e}");
    let r = s.ok("render", json!({"pages": "1", "format": "PNG", "dpi": 40}));
    assert_eq!(r["format"], "png");
    let e = s.err("render", json!({"pages": "1", "dpi": "40"}));
    assert_eq!(e["code"], "invalid_argument");
    assert!(e["reason"].as_str().unwrap().contains("send it without quotes"), "{e}");
    assert_eq!(s.err("status", json!({}))["code"], "not_found", "an alias is refused");
    let e = s.err("server_status", json!({"bogus": 1}));
    assert!(e["reason"].as_str().unwrap().contains("`bogus` is not an argument"), "{e}");
}

/// No route runs or writes a PDF's JavaScript (WHIQ item 29.9). The platform's guard read only the names it was shown; the engine
/// refuses where every tool call is dispatched: a command in any spelling, one reached through command_run or command_batch, a
/// run_javascript step, a JavaScript action, a javascript: target however it is spelt.
#[test]
fn no_route_runs_or_writes_a_pdfs_javascript() {
    let mut s = Server::start(&[]);
    make_report(&mut s);
    s.ok("open", json!({"path": "report.pdf"}));
    let refused = |s: &mut Server, tool: &str, a: Value| {
        let e = s.err(tool, a.clone());
        assert!(e["reason"].as_str().unwrap_or_default().contains("which this server does not do"), "{tool} {a}: {e}");
    };
    let js = json!({"script": "app.alert(1)"});
    refused(&mut s, "execute", json!({"command": "js_run", "params": js}));
    // (item 64, rule A: another spelling is no command, and a key that is not an argument refuses the call: nothing runs either way)
    assert_eq!(s.err("execute", json!({"command": "\u{85}jsRun", "params": js}))["code"], "not_found");
    assert_eq!(s.err("execute", json!({"command": "rotate", "command ": "js_run", "params": js}))["code"], "invalid_argument");
    // a desktop command id is not a second way in, and the lifecycle is the tools' (blind review)
    for (cmd, p) in [
        ("command_run", json!({"id": "tools.js_console", "params": {"doc": 1, "script": "1"}})),
        ("command_batch", json!({"steps": [{"id": "tools.js_console"}]})),
        ("doc_save", json!({"path": "x.docx"})),
        ("doc_close", json!({})),
        ("doc_open", json!({"path": "report.pdf"})),
    ] {
        let e = s.err("execute", json!({"command": cmd, "params": p}));
        assert!(e["code"] == "unsupported" && e["reason"].as_str().unwrap_or_default().contains("is not run as a command here"), "{cmd}: {e}");
    }
    refused(
        &mut s,
        "execute",
        json!({"command": "form_set_script", "params": {"field": "Total", "event": "calculate", "script": "event.value = 1"}}),
    );
    assert_eq!(
        s.err("execute", json!({"command": "formSetScript", "params": {"field": "Total", "event": "calculate", "script": "x"}}))["code"],
        "not_found"
    );
    refused(&mut s, "execute", json!({"command": "js_enabled", "params": {"enabled": true}}));
    refused(&mut s, "execute", json!({"command": "js_set_document_script", "params": {"name": "x", "script": "1"}}));
    refused(
        &mut s,
        "execute",
        json!({"command": "action_run", "params": {"paths": ["report.pdf"], "folder": "o", "steps": [{"step": "run_javascript", "arg": "1"}]}}),
    );
    refused(
        &mut s,
        "execute",
        json!({"command": "form_set_actions", "params": {"field": "F", "actions": [{"trigger": "mouse_up", "javascript": "1"}]}}),
    );
    refused(
        &mut s,
        "execute",
        json!({"command": "form_set_actions", "params": {"field": "F", "actions": [{"trigger": "mouse_up", "url": " java\tscript:app.alert(1)"}]}}),
    );
    refused(&mut s, "execute", json!({"command": "link", "params": {"page": 1, "rect": [0, 0, 10, 10], "url": "JAVASCRIPT:app.alert(1)"}}));
    // nothing of them was applied, and an ordinary command still runs
    let r = s.ok("execute", json!({"command": "rotate", "params": {"pages": "1", "degrees": 90}}));
    assert_eq!(r["rotated"], 1, "{r}");
}

/// A save_to that fails undoes the call whole, so sending it again does not apply its commands twice (item 29.9, blind review).
#[test]
fn a_failed_save_to_leaves_nothing_of_the_call() {
    let mut s = Server::start(&[]);
    make_report(&mut s);
    s.ok("open", json!({"path": "report.pdf"}));
    let rotation = |s: &mut Server| s.ok("inspect", json!({}));
    let before = rotation(&mut s);
    for (tool, a) in [
        ("execute", json!({"command": "rotate", "params": {"pages": "1", "degrees": 90}, "save_to": "x.pdf.bak"})),
        ("batch", json!({"commands": [{"command": "rotate", "params": {"pages": "1", "degrees": 90}}], "save_to": "/etc/x.pdf"})),
    ] {
        let e = s.err(tool, a);
        assert!(e["reason"].as_str().unwrap_or_default().starts_with("the save failed") && e["rolled_back"] == true, "{tool}: {e}");
        assert!(e["next_step"].as_str().unwrap_or_default().ends_with("then send the call again"), "{e}");
    }
    assert_eq!(rotation(&mut s), before, "nothing of either call was kept");
}

/// An ocr stopped inside a batch: the batch puts the document back, and the answer says so (not that the text read stays).
#[test]
fn an_ocr_stopped_in_a_batch_says_nothing_was_kept() {
    if !models_present() {
        eprintln!("skipped: no OCR models (cargo xtask models)");
        return;
    }
    let mut s = Server::start_env(&[], &HOOKS);
    let r = s.ok("convert", json!({"markdown": "# One\n\nThe slab was poured.\n\n\\pagebreak\n\n# Two\n\nThe columns were struck.\n", "path": "src.pdf", "font_size": 16}));
    let shot = s.ok("render", json!({"document": r["document"], "pages": "1-2", "format": "png", "dpi": 150, "out_dir": "scan"}));
    let mut inputs = Vec::new();
    for (i, p) in shot["pages"].as_array().unwrap().iter().enumerate() {
        let name = format!("scan-{}.png", i + 1);
        std::fs::copy(p["path"].as_str().unwrap(), s.inp().join(&name)).unwrap();
        inputs.push(name);
    }
    let doc = s.ok("convert", json!({"inputs": inputs, "path": "scan.pdf"}))["document"].clone();
    let e = s.err("batch", json!({"document": doc, "commands": [{"command": "rotate", "params": {"pages": "1", "degrees": 90}}, {"command": "ocr", "params": {"__stop_after_pages": 1}}]}));
    assert_eq!(e["code"], "cancelled", "{e}");
    assert!(e["reason"].as_str().unwrap_or_default().contains("the document is as it was before this call"), "{e}");
    assert!(e.get("continue_with").is_none() && e.get("pages_done").is_none() && e["rolled_back"] == true, "{e}");
    assert!(!e["next_step"].as_str().unwrap_or_default().contains("stays"), "{e}");
}

// ---- convert -------------------------------------------------------------------------------

#[test]
fn markdown_html_images_and_text_become_pdfs() {
    let mut s = Server::start(&[]);
    let r = make_report(&mut s);
    assert_eq!(r["pages"], json!(1), "{r}");
    assert!(s.out().join("report.pdf").exists());
    let text = s.ok("export_markdown", json!({"document": r["document"]}));
    let t = text["pages"][0]["text"].as_str().unwrap();
    assert!(t.contains("# Site Progress Report"), "{t}");
    assert!(t.contains("| 1.2 | Column formwork | m2 | 752 |"), "{t}");
    assert_eq!(text["metadata"]["title"], "Site Progress Report");
    // The link is a real link annotation.
    let links = s.ok("inspect", json!({"kind": "links"}));
    assert!(links.to_string().contains("example.com/site"), "{links}");

    let html = "<html><head><title>Inspection</title></head><body><h1>Inspection Log</h1><p>All <b>clear</b>.</p>\
                <table><tr><th>Zone</th><th>Result</th></tr><tr><td>A</td><td>Pass</td></tr><tr><td>B</td><td>Fail</td></tr><tr><td>C</td><td>Pass</td></tr></table>\
                <div style=\"page-break-before: always\"></div><h2>Annex</h2><p>Second page.</p></body></html>";
    let h = s.ok("convert", json!({"html": html, "path": "log.pdf", "page_size": "Letter"}));
    assert_eq!(h["pages"], json!(2), "{h}");
    assert_eq!(h["title"], "Inspection");
    let read = s.ok("export_markdown", json!({"document": h["document"], "pages": "1-2"}));
    let t0 = read["pages"][0]["text"].as_str().unwrap();
    assert!(t0.contains("Zone") && t0.contains("| A | Pass |") && t0.contains("| C | Pass |"), "{read}");
    assert!(read["pages"][1]["text"].as_str().unwrap().contains("Annex"), "{read}");
    // An HTML file and a Markdown file as inputs, with a picture beside the Markdown.
    std::fs::write(s.inp().join("notes.html"), html).unwrap();
    let png = s.ok("render", json!({"document": r["document"], "format": "png", "dpi": 30, "out_dir": "shots"}));
    let shot = PathBuf::from(png["pages"][0]["path"].as_str().unwrap());
    std::fs::copy(&shot, s.inp().join("pic.png")).unwrap();
    std::fs::write(s.inp().join("doc.md"), "# With a picture\n\n![site photo](pic.png)\n\nAfter the picture.\n").unwrap();
    std::fs::write(s.inp().join("plain.txt"), "Plain text file\nline two\n").unwrap();
    let all = s.ok("convert", json!({"inputs": [s.inp().join("doc.md"), s.inp().join("notes.html"), s.inp().join("pic.png"), s.inp().join("plain.txt")], "path": "bundle.pdf"}));
    assert_eq!(all["pages"], json!(5), "{all}");
    let imgs = s.ok("inspect", json!({"document": all["document"], "kind": "images", "pages": "1"}));
    assert_eq!(imgs["images"].as_array().unwrap().len(), 1, "{imgs}");
    // Image → PDF alone.
    let one = s.ok("convert", json!({"inputs": ["pic.png"], "path": "pic.pdf"}));
    assert_eq!(one["pages"], json!(1));
    // (item 64) a plain-text file takes the call's page_size and font_size, as their descriptions say: A4 by default (it was
    // Letter at 11 pt whatever was asked), Letter when asked
    let size_of = |s: &mut Server, doc: &Value| -> (i64, i64) {
        let p = s.ok("inspect", json!({"document": doc, "kind": "pages"}));
        (p["pages"][0]["width"].as_f64().unwrap().round() as i64, p["pages"][0]["height"].as_f64().unwrap().round() as i64)
    };
    let a4 = s.ok("convert", json!({"inputs": [s.inp().join("plain.txt")], "path": "plain-a4.pdf"}));
    assert_eq!(size_of(&mut s, &a4["document"]), (595, 842), "{a4}");
    let letter = s.ok("convert", json!({"inputs": [s.inp().join("plain.txt")], "path": "plain-letter.pdf", "page_size": "Letter", "font_size": 14}));
    assert_eq!(size_of(&mut s, &letter["document"]), (612, 792), "{letter}");
    let land = s.ok("convert", json!({"inputs": [s.inp().join("plain.txt")], "path": "plain-land.pdf", "landscape": true}));
    assert_eq!(size_of(&mut s, &land["document"]), (842, 595), "{land}");
    // (review of item 64) the type size is honoured: the same 120 lines at 28 pt take more pages than at the default
    std::fs::write(s.inp().join("long.txt"), (1..=120).map(|i| format!("Line {i}\n")).collect::<String>()).unwrap();
    let small = s.ok("convert", json!({"inputs": [s.inp().join("long.txt")], "path": "long-default.pdf"}));
    let big = s.ok("convert", json!({"inputs": [s.inp().join("long.txt")], "path": "long-28.pdf", "font_size": 28}));
    assert!(big["pages"].as_u64().unwrap() > small["pages"].as_u64().unwrap(), "{small} {big}");
}

/// Review of item 64: the commands this layer reads itself (set_metadata, ocr) refuse a parameter they do not have, as the others do;
/// rotate's angle / rotation (another name for degrees) went.
#[test]
fn command_parameters_by_their_names() {
    let mut s = Server::start(&[]);
    make_report(&mut s);
    s.ok("open", json!({"path": "report.pdf"}));
    for (c, p, want) in [
        ("rotate", json!({"pages": "1", "angle": 90}), "unknown argument \"angle\""),
        ("set_metadata", json!({"title": "x", "colour": "red"}), "set_metadata: `colour` is not a parameter (it takes title, author"),
        ("ocr", json!({"pages": "1", "colour": "red"}), "ocr: `colour` is not a parameter (it takes pages, dpi, skip_text_pages, words)"),
    ] {
        let e = s.err("execute", json!({"command": c, "params": p}));
        assert!(e["reason"].as_str().unwrap_or_default().contains(want), "{c}: {e}");
    }
    assert_eq!(s.ok("execute", json!({"command": "rotate", "params": {"pages": "1", "degrees": 90}}))["rotated"], json!(1));
}

#[test]
fn arabic_text_is_drawn_with_the_embedded_face() {
    let mut s = Server::start(&[]);
    let st = s.ok("server_status", json!({}));
    if st["fonts"]["arabic"] != json!(true) {
        eprintln!("skipped: this build has no craft-fonts Arabic face (CRAFT_FONTS_DIR)");
        return;
    }
    let r = s.ok(
        "convert",
        json!({"markdown": "# تقرير الموقع\n\nتم صب الخرسانة للطابق الثالث.\n\n| البند | الكمية |\n|---|---|\n| خرسانة | 523 |\n", "path": "ar.pdf"}),
    );
    assert!(r["notes"].as_array().unwrap().is_empty(), "{r}");
    let t = s.ok("export_markdown", json!({"document": r["document"], "format": "text"}));
    let text = t["pages"][0]["text"].as_str().unwrap();
    assert!(text.contains("الخرسانة"), "{text}");
}

// ---- read ----------------------------------------------------------------------------------

#[test]
fn two_columns_are_read_column_by_column() {
    let mut s = Server::start(&[]);
    let d = s.ok("new", json!({"size": "A4"}));
    let left = "Left column opening paragraph about concrete works and the pour sequence of the slab.";
    let left2 = "Left column closing paragraph on curing times and inspections.";
    let right = "Right column opening paragraph about steel reinforcement deliveries.";
    let right2 = "Right column closing paragraph on the crane schedule.";
    s.ok(
        "batch",
        json!({"document": d["document"], "commands": [
            {"command": "add_text", "params": {"page": 1, "text": left, "rect": [50, 80, 280, 140], "size": 11}},
            {"command": "add_text", "params": {"page": 1, "text": right, "rect": [315, 84, 545, 144], "size": 11}},
            {"command": "add_text", "params": {"page": 1, "text": left2, "rect": [50, 200, 280, 260], "size": 11}},
            {"command": "add_text", "params": {"page": 1, "text": right2, "rect": [315, 204, 545, 264], "size": 11}},
        ]}),
    );
    let r = s.ok("export_markdown", json!({"format": "text"}));
    let t = r["pages"][0]["text"].as_str().unwrap().replace('\n', " ");
    let pos = |needle: &str| t.find(needle).unwrap_or_else(|| panic!("{needle} missing in {t}"));
    assert!(pos("Left column opening") < pos("Left column closing"), "{t}");
    assert!(pos("Left column closing") < pos("Right column opening"), "{t}");
    assert!(pos("Right column opening") < pos("Right column closing"), "{t}");
    let md = s.ok("export_markdown", json!({}));
    let m = md["pages"][0]["text"].as_str().unwrap().replace('\n', " ");
    let p = |needle: &str| m.find(needle).unwrap_or_else(|| panic!("{needle} missing in {m}"));
    assert!(p("Left column closing") < p("Right column opening"), "markdown order: {m}");
}

#[test]
fn read_answers_in_windows_with_continue_from() {
    let mut s = Server::start(&[]);
    // (item 26: chapters of about 16,000 characters each — their pages are more than one answer of 131,072 holds)
    let md: String = (1..=12).map(|i| format!("# Chapter {i}\n\n{}\n\n\\pagebreak\n\n", "Words of the chapter body. ".repeat(600))).collect();
    let r = s.ok("convert", json!({"markdown": md, "path": "chapters.pdf"}));
    let n = r["pages"].as_u64().unwrap();
    let mut calls = 0;
    let mut seen = Vec::new();
    let mut from = json!(null);
    for _ in 0..20 {
        let mut args = json!({"pages": "all"});
        if !from.is_null() {
            args["continue_from"] = from.clone();
        }
        let a = s.ok("export_markdown", args);
        calls += 1;
        assert!(serde_json::to_string(&a).unwrap().encode_utf16().count() <= 131_072, "an answer within the rule");
        assert_eq!(a["page_count"], json!(n));
        for p in a["pages"].as_array().unwrap() {
            seen.push(p["page"].as_u64().unwrap());
        }
        if a["truncated"] != json!(true) {
            break;
        }
        from = a["continue_from"].clone();
    }
    assert_eq!(seen, (1..=n).collect::<Vec<u64>>(), "every page once");
    assert!(calls > 1, "the pages took more than one answer");
}

/// A `read` cancelled after some pages answers them with continue_from (never an error that drops
/// them), at a window's start or inside one, as a direct answer or as a job's result; the next
/// call continues from it.
#[test]
fn a_cancelled_read_keeps_the_pages_read_and_continues_from_the_next() {
    let mut s = Server::start_env(&[], &HOOKS);
    let md: String = (1..=12).map(|i| format!("# Chapter {i}\n\nThe body of chapter {i}.\n\n\\pagebreak\n\n")).collect();
    let r = s.ok("convert", json!({"markdown": md, "path": "chapters.pdf"}));
    assert_eq!(r["pages"], json!(12));
    let doc = r["document"].clone();
    let pages = |a: &Value| a["pages"].as_array().unwrap().iter().map(|p| p["page"].as_u64().unwrap()).collect::<Vec<_>>();

    // Cancelled after 8 pages: the cancel is seen at the next window's start.
    let a = s.ok("export_markdown", json!({"document": doc, "__stop_after_pages": 8}));
    assert_eq!(pages(&a), (1..=8).collect::<Vec<u64>>(), "{a}");
    assert!(a["pages"][7]["text"].as_str().unwrap().contains("The body of chapter 8."), "{a}");
    assert_eq!(a["stopped"], json!("cancelled"), "{a}");
    assert_eq!(a["continue_from"], json!(8), "{a}");
    assert_eq!(a["next_page"], json!(9), "{a}");
    assert!(a["next_step"].as_str().unwrap().contains("cancelled") && a["next_step"].as_str().unwrap().contains("continue_from: 8"), "{a}");

    // Cancelled after 2 more pages, inside a window, asked as a job: a job is done and its result
    // is the pages read with continue_from (what the platform's reader reads); a job that ends
    // before the server answers comes back as that result directly.
    let r = s.request(
        "tools/call",
        json!({"name": "export_markdown", "arguments": {"document": doc, "continue_from": 8, "__stop_after_pages": 2, "async": true}}),
    );
    let a = match r["result"]["structuredContent"]["job_id"].as_str() {
        Some(job) => {
            let job = job.to_string();
            let j = loop {
                let j = s.ok("job_status", json!({"job_id": job}));
                if j["status"] != "running" {
                    break j;
                }
                std::thread::sleep(Duration::from_millis(50));
            };
            assert_eq!(j["status"], "done", "{j}");
            j["result"].clone()
        }
        None => {
            assert_ne!(r["result"]["isError"], json!(true), "{r}");
            r["result"]["structuredContent"].clone()
        }
    };
    assert_eq!(pages(&a), [9, 10], "{a}");
    assert_eq!(a["stopped"], json!("cancelled"), "{a}");
    assert_eq!(a["continue_from"], json!(10), "{a}");
    assert_eq!(a["next_page"], json!(11), "{a}");

    // The next call reads the rest.
    let a = s.ok("export_markdown", json!({"document": doc, "continue_from": 10}));
    assert_eq!(pages(&a), [11, 12], "{a}");
    assert!(a.get("continue_from").is_none() && a.get("stopped").is_none(), "{a}");
}

/// A `read` that fails after some pages (a page's text could not be read) answers the pages read
/// with continue_from, stopped "failed" and the error; with no page read it fails as before.
#[test]
fn a_read_that_fails_after_some_pages_keeps_them() {
    let mut s = Server::start_env(&[], &HOOKS);
    let md: String = (1..=12).map(|i| format!("# Chapter {i}\n\nThe body of chapter {i}.\n\n\\pagebreak\n\n")).collect();
    let doc = s.ok("convert", json!({"markdown": md, "path": "chapters.pdf"}))["document"].clone();
    let pages = |a: &Value| a["pages"].as_array().unwrap().iter().map(|p| p["page"].as_u64().unwrap()).collect::<Vec<_>>();

    let a = s.ok("export_markdown", json!({"document": doc, "__fail_after_pages": 3}));
    assert_eq!(pages(&a), [1, 2, 3], "{a}");
    assert!(a["pages"][2]["text"].as_str().unwrap().contains("The body of chapter 3."), "{a}");
    assert_eq!(a["stopped"], json!("failed"), "{a}");
    assert_eq!(a["stop_error"]["code"], json!("failed"), "{a}");
    assert_eq!(a["stop_error"]["reason"], json!("test hook: a failure in export_markdown"), "{a}");
    assert_eq!(a["continue_from"], json!(3), "{a}");
    assert_eq!(a["next_page"], json!(4), "{a}");
    let next = a["next_step"].as_str().unwrap();
    assert!(
        next.starts_with("pages 1-3 were read and are kept here; test hook: a failure in export_markdown; fix it or call export_markdown again"),
        "{a}"
    );
    assert!(next.contains("continue_from: 3"), "{a}");

    // The next call continues from it.
    let a = s.ok("export_markdown", json!({"document": doc, "continue_from": 3}));
    assert_eq!(pages(&a), (4..=12).collect::<Vec<u64>>(), "{a}");

    // Nothing read yet: the call fails as before.
    let e = s.err("export_markdown", json!({"document": doc, "__fail_after_pages": 0}));
    assert_eq!(e["code"], "failed", "{e}");
}

/// A bug (a panic) inside `read` after some pages answers the pages read with continue_from,
/// stopped "panic" and the cause; the document is then released (its state after a panic is not
/// trusted) and the next read reopens the file by path and reads the rest from it; a panic
/// before any page is the call's, as every tool's.
#[test]
fn a_read_that_panics_after_some_pages_keeps_them() {
    let mut s = Server::start_env(&[], &HOOKS);
    let md: String = (1..=12).map(|i| format!("# Chapter {i}\n\nThe body of chapter {i}.\n\n\\pagebreak\n\n")).collect();
    let doc = s.ok("convert", json!({"markdown": md, "path": "chapters.pdf"}))["document"].clone();
    let pages = |a: &Value| a["pages"].as_array().unwrap().iter().map(|p| p["page"].as_u64().unwrap()).collect::<Vec<_>>();

    let a = s.ok("export_markdown", json!({"document": doc, "__panic_after_pages": 9}));
    assert_eq!(pages(&a), (1..=9).collect::<Vec<u64>>(), "{a}");
    assert_eq!(a["stopped"], json!("panic"), "{a}");
    assert_eq!(a["stop_error"]["code"], json!("internal"), "{a}");
    assert!(a["stop_error"]["reason"].as_str().unwrap().contains("test hook: panic in read"), "{a}");
    assert_eq!(a["continue_from"], json!(9), "{a}");
    assert_eq!(a["next_page"], json!(10), "{a}");
    let next = a["next_step"].as_str().unwrap();
    assert!(next.starts_with("pages 1-9 were read and are kept here; export_markdown failed inside the engine"), "{a}");
    assert!(next.contains(&format!("{} was closed so the next read starts clean: call export_markdown with path", doc.as_str().unwrap())), "{a}");
    assert!(next.contains("continue_from: 9"), "{a}");
    assert_eq!(a["evicted"]["evicted"][0]["document"], doc, "{a}");
    let file = a["evicted"]["evicted"][0]["original_path"].as_str().unwrap().to_string();

    // The document was released: its handle answers evicted; the file reopened by path gives
    // the rest, read from a clean open.
    let e = s.err("export_markdown", json!({"document": doc, "continue_from": 9}));
    assert_eq!(e["code"], "evicted", "{e}");
    let a = s.ok("export_markdown", json!({"path": file, "continue_from": 9}));
    assert_ne!(a["document"], doc, "{a}");
    assert_eq!(pages(&a), [10, 11, 12], "{a}");
    for (k, p) in a["pages"].as_array().unwrap().iter().enumerate() {
        assert!(p["text"].as_str().unwrap().contains(&format!("The body of chapter {}.", k + 10)), "{a}");
    }
    assert!(a.get("stopped").is_none() && a.get("continue_from").is_none(), "{a}");

    let e = s.err("export_markdown", json!({"document": a["document"], "__panic_after_pages": 0}));
    assert_eq!(e["code"], "internal", "{e}");
}

/// WHIQ (item 79.7, one OCR path): a page with no text layer is not read by OCR here — the read marks it and names the platform's
/// OCR tool, Export PDF refuses a scan alone and names the scans it leaves out — and `ocr` makes a scan searchable, by its own
/// recognition or with the words another OCR engine read, after which Export PDF lays the page out (a bordered table from its
/// picture).
#[test]
fn scanned_pages_are_named_for_the_platforms_ocr_and_ocr_makes_them_searchable() {
    if !models_present() {
        eprintln!("skipped: no OCR models (cargo xtask models)");
        return;
    }
    let mut s = Server::start(&[]);
    let r = s.ok("convert", json!({"markdown": "# Concrete Pour Record\n\nThe slab on level three was poured on Monday morning.\n\nInspection passed without remarks.\n", "path": "src.pdf", "font_size": 16}));
    let shot = s.ok("render", json!({"document": r["document"], "format": "png", "dpi": 200, "out_dir": "scan"}));
    let png = PathBuf::from(shot["pages"][0]["path"].as_str().unwrap());
    std::fs::copy(&png, s.inp().join("scan.png")).unwrap();
    let scan = s.ok("convert", json!({"inputs": ["scan.png"], "path": "scan.pdf"}));
    // the read marks the page and names the tool that reads it
    let read = s.ok("export_markdown", json!({"document": scan["document"], "format": "text"}));
    assert_eq!(read["pages"][0]["no_text_layer"], json!(true), "{read}");
    assert!(read.get("ocr_pages").is_none(), "{read}");
    assert_eq!(
        read["notes"],
        json!([
            "page 1 has no text layer (a scan), so its text is not here: read it with ocr_to_markdown, the platform's OCR tool, which gives the text and the tables as Markdown"
        ]),
        "{read}"
    );
    let bad = s.err("export_markdown", json!({"document": scan["document"], "ocr": "auto"}));
    assert!(bad.to_string().contains("`ocr` is not an argument of this tool"), "{bad}");
    // Export PDF of the scan alone: refused in words, nothing written
    let e = s.err("execute", json!({"document": scan["document"], "command": "doc_export_office", "params": {"path": "scan.md"}}));
    assert!(
        e.to_string().contains(
            "page 1 has no text layer (a scan): Export PDF writes the text a page holds, so the file would hold only its picture; nothing was written"
        ),
        "{e}"
    );
    assert!(e.to_string().contains("ocr_to_markdown"), "{e}");
    assert!(!s.out().join("scan.md").exists());
    // and in a batch
    let e = s.err("batch", json!({"document": scan["document"], "commands": [{"command": "doc_export_office", "params": {"path": "scan.docx"}}]}));
    assert!(e.to_string().contains("page 1 has no text layer (a scan)"), "{e}");
    assert!(!s.out().join("scan.docx").exists());
    // a typed page and a scan: the typed page exported, the scan named (in a batch too)
    std::fs::write(s.inp().join("typed.md"), "# Typed page\n\nPoured on Monday.\n").unwrap();
    let mixed = s.ok("convert", json!({"inputs": [s.inp().join("typed.md"), "scan.png"], "path": "mixed.pdf"}));
    let ex = s.ok("execute", json!({"document": mixed["document"], "command": "doc_export_office", "params": {"path": "mixed.md"}}));
    assert_eq!(ex["no_text_pages"], json!([2]), "{ex}");
    assert!(
        ex["notes"][0]
            .as_str()
            .is_some_and(|n| n.starts_with("page 2 has no text layer (a scan), so its text is not in the export: read it with ocr_to_markdown")),
        "{ex}"
    );
    assert!(std::fs::read_to_string(s.out().join("mixed.md")).unwrap().contains("Poured on Monday."));
    let b = s.ok(
        "batch",
        json!({"document": mixed["document"], "commands": [{"command": "doc_export_office", "params": {"path": "b.xlsx", "sheets": "page"}}]}),
    );
    let step = &b["results"][0]["result"];
    assert_eq!(step["no_text_pages"], json!([2]), "{b}");
    assert!(step["notes"].to_string().contains("its text is not in the export"), "{b}");
    // a blank page is no scan: named as holding nothing, never sent to the OCR tool; alone, refused
    let blank = s.ok("convert", json!({"inputs": [s.inp().join("typed.md")], "path": "blank.pdf"}));
    s.ok("execute", json!({"document": blank["document"], "command": "insert_blank", "params": {"at": 2}}));
    let read = s.ok("export_markdown", json!({"document": blank["document"]}));
    assert_eq!(
        read["notes"],
        json!(["page 2 holds no text and no picture (blank, or drawn only as lines and shapes): there is no text on it to read"]),
        "{read}"
    );
    let ex = s.ok("execute", json!({"document": blank["document"], "command": "doc_export_office", "params": {"path": "blank.md"}}));
    assert_eq!((ex["blank_pages"].clone(), ex.get("no_text_pages").cloned()), (json!([2]), None), "{ex}");
    let e = s.err("execute", json!({"document": blank["document"], "command": "doc_export_office", "params": {"path": "b2.md", "pages": "2"}}));
    assert!(e.to_string().contains("page 2 holds no text and no picture (blank, or drawn only as lines and shapes); nothing was written"), "{e}");
    assert!(!e.to_string().contains("ocr_to_markdown"), "{e}");
    // a wrong argument is refused before anything is written
    for (params, says) in [
        (json!({"path": "x.md", "ocr": "auto"}), "`ocr` is not a parameter (it takes path, pages, sheets, decimal, overwrite, caller)"),
        (json!({"path": "x.txt"}), "does not end in a format Export PDF writes"),
        (json!({"pages": "1"}), "needs `path`"),
        (json!({"path": "/etc/x.md"}), "cannot be written"),
        // a workbook's layout (item 79)
        (json!({"path": "x.xlsx"}), "a workbook needs `sheets`"),
        (json!({"path": "x.xlsx", "sheets": "page", "decimal": "dot"}), "`decimal` takes"),
        (json!({"path": "x.md", "sheets": "page"}), "are a workbook's"),
    ] {
        let bad = s.err("execute", json!({"document": mixed["document"], "command": "doc_export_office", "params": params}));
        assert!(bad.to_string().contains(says), "{bad}");
    }
    // The command ocr makes the scan searchable; save writes the searchable PDF.
    let o = s.ok("execute", json!({"document": scan["document"], "command": "ocr"}));
    assert!(o["words"].as_u64().unwrap() > 0, "{o}");
    let text = s.ok("export_markdown", json!({"document": scan["document"], "format": "text"}))["pages"][0]["text"].as_str().unwrap().to_lowercase();
    let words = [
        "concrete",
        "pour",
        "record",
        "the",
        "slab",
        "on",
        "level",
        "three",
        "was",
        "poured",
        "monday",
        "morning",
        "inspection",
        "passed",
        "without",
        "remarks",
    ];
    let got = text.split(|c: char| !c.is_alphanumeric()).collect::<Vec<_>>();
    let hits = words.iter().filter(|w| got.contains(w)).count();
    eprintln!("OCR word accuracy {hits}/{}: {text}", words.len());
    assert!(hits * 100 >= words.len() * 85, "OCR read {hits} of {} words: {text}", words.len());
    let saved = s.ok("save", json!({"document": scan["document"], "path": "scan-searchable.pdf"}));
    assert!(saved["path"].as_str().unwrap().ends_with("scan-searchable.pdf"), "{saved}");
    let back = s.ok("open", json!({"path": s.out().join("scan-searchable.pdf")}));
    let found = s.ok("execute", json!({"document": back["document"], "command": "search", "params": {"query": "inspection passed"}}));
    assert_eq!(found["count"], json!(1), "{found}");

    // (item 75) a scanned table printed with its borders: once searchable, Export PDF reads it from the lines in the picture
    let t = s.ok(
        "convert",
        json!({"markdown": "# Pour schedule\n\n| Item | Qty | Rate |\n|---|---|---|\n| Concrete | 104 | 4850 |\n| Steel | 156 | 4200 |\n| Formwork | 286 | 680 |\n", "path": "table.pdf", "font_size": 16}),
    );
    let shot = s.ok("render", json!({"document": t["document"], "format": "png", "dpi": 200, "out_dir": "tscan"}));
    std::fs::copy(PathBuf::from(shot["pages"][0]["path"].as_str().unwrap()), s.inp().join("table.png")).unwrap();
    let rows = ["| Item | Qty | Rate |", "| Concrete | 104 | 4850 |", "| Steel | 156 | 4200 |", "| Formwork | 286 | 680 |"];
    let own = s.ok("convert", json!({"inputs": ["table.png"], "path": "table-scan.pdf"}));
    s.ok("execute", json!({"document": own["document"], "command": "ocr"}));
    s.ok("execute", json!({"document": own["document"], "command": "doc_export_office", "params": {"path": "table-scan.md"}}));
    let md = std::fs::read_to_string(s.out().join("table-scan.md")).unwrap();
    for row in rows {
        assert!(md.contains(row), "{row} in {md}");
    }
    // (item 79.6) into a workbook: its figures are OCR's reading, said with the page (not "send decimal")
    let wb = s.ok(
        "execute",
        json!({"document": own["document"], "command": "doc_export_office", "params": {"path": "table-scan.xlsx", "sheets": "table"}}),
    );
    assert_eq!(wb["ocr_pages"], json!([1]), "{wb}");
    assert!(wb["notes"].to_string().contains("6 figures on page 1 became numbers as OCR read them (the text there is a scan's OCR layer"), "{wb}");
    // (item 79.7) the same with the words another OCR engine read (here: where the typed table has them, scaled to the scan's
    // page, one point to a pixel of the picture)
    let given = s.ok("convert", json!({"inputs": ["table.png"], "path": "table-given.pdf"}));
    let width = |s: &mut Server, d: &Value| s.ok("inspect", json!({"document": d, "kind": "pages"}))["pages"][0]["width"].as_f64().unwrap();
    let k = width(&mut s, &given["document"]) / width(&mut s, &t["document"]);
    let mut words = Vec::new();
    for w in ["Pour", "schedule", "Item", "Qty", "Rate", "Concrete", "104", "4850", "Steel", "156", "4200", "Formwork", "286", "680"] {
        let f = s.ok("execute", json!({"document": t["document"], "command": "search", "params": {"query": w}}));
        let m = &f["matches"][0];
        let b: Vec<f64> = m["rects"][0].as_array().unwrap().iter().map(|v| v.as_f64().unwrap() * k).collect();
        words.push(json!({"page": m["page"], "text": w, "box": b}));
    }
    let added = s.ok("execute", json!({"document": given["document"], "command": "ocr", "params": {"words": words}}));
    assert_eq!(added["words"], json!(14), "{added}");
    assert_eq!(added["pages"], json!([{"page": 1, "words": 14, "already_on_page": 0}]), "{added}");
    s.ok("execute", json!({"document": given["document"], "command": "doc_export_office", "params": {"path": "table-given.md"}}));
    let md = std::fs::read_to_string(s.out().join("table-given.md")).unwrap();
    for row in rows {
        assert!(md.contains(row), "{row} in {md}");
    }
    // given again, every word is on the page already: none added twice
    let again = s.ok("execute", json!({"document": given["document"], "command": "ocr", "params": {"words": words}}));
    assert_eq!(again["pages"], json!([{"page": 1, "words": 0, "already_on_page": 14}]), "{again}");
    // words refused in words
    for (params, says) in [
        (json!({"words": []}), "`words` must be a list of words"),
        (json!({"words": [{"page": 9, "text": "x", "box": [0, 0, 1, 1]}]}), "words[0] names page 9 and the document has 1"),
        (json!({"words": [{"page": 1, "text": " ", "box": [0, 0, 1, 1]}]}), "words[0] has no text"),
        (json!({"words": [{"page": 1, "text": "x", "box": [0, 0, 1]}]}), "words[0] has no box of four numbers"),
        (json!({"words": [{"page": 1, "text": "x", "box": [5, 0, 1, 1]}]}), "which is empty"),
        (json!({"words": [{"page": 1, "text": "x", "box": [0, 0, 5000, 10]}]}), "which reaches outside page 1"),
        (json!({"words": [{"page": 1, "text": "x", "box": [-5, 0, 10, 10]}]}), "which reaches outside page 1"),
        (json!({"words": [{"page": 1, "text": "x", "box": [0, 0, 1, 1]}], "dpi": 300}), "`dpi` is recognition's"),
    ] {
        let bad = s.err("execute", json!({"document": given["document"], "command": "ocr", "params": params}));
        assert!(bad.to_string().contains(says), "{says}: {bad}");
    }
    // (item 79.10) a scan laid 12° askew (the same picture turned, then scanned again): Deskew turns it level, and the words, where
    // the level page has them, read as the table again: its lines and its words meet
    let askew = s.ok("convert", json!({"inputs": ["table.png"], "path": "askew-src.pdf"}));
    let turned = s.ok("execute", json!({"document": askew["document"], "command": "deskew", "params": {"degrees": 12}}));
    assert_eq!(turned["deskewed"], json!(1), "{turned}");
    let shot = s.ok("render", json!({"document": askew["document"], "format": "png", "dpi": 72, "out_dir": "askew"}));
    std::fs::copy(PathBuf::from(shot["pages"][0]["path"].as_str().unwrap()), s.inp().join("askew.png")).unwrap();
    let scan = s.ok("convert", json!({"inputs": ["askew.png"], "path": "askew.pdf"}));
    assert!((width(&mut s, &scan["document"]) - width(&mut s, &given["document"])).abs() < 1.0, "the scan keeps the page's size");
    let level = s.ok("execute", json!({"document": scan["document"], "command": "deskew", "params": {"pages": [1], "degrees": -12}}));
    assert_eq!(level["deskewed"], json!(1), "{level}");
    s.ok("execute", json!({"document": scan["document"], "command": "ocr", "params": {"words": words}}));
    s.ok("execute", json!({"document": scan["document"], "command": "doc_export_office", "params": {"path": "askew.md"}}));
    let md = std::fs::read_to_string(s.out().join("askew.md")).unwrap();
    for row in rows {
        assert!(md.contains(row), "{row} in {md}");
    }
    // the text recognised on a page goes with its old picture, said with the way to have it again
    let again = s.ok("execute", json!({"document": scan["document"], "command": "deskew", "params": {"degrees": 1}}));
    assert!(again["notes"].to_string().contains("the text on page(s) 1 went with the old picture"), "{again}");
    // refused in words: no turn, a page the document does not have, a page that is not a scan
    let bad = s.err("execute", json!({"document": scan["document"], "command": "deskew", "params": {"degrees": 0}}));
    assert!(bad.to_string().contains("cannot be 0"), "{bad}");
    let bad = s.err("execute", json!({"document": scan["document"], "command": "deskew", "params": {"pages": [4], "degrees": 3}}));
    assert!(bad.to_string().contains("page 4 does not exist"), "{bad}");
    let bad = s.err("execute", json!({"document": t["document"], "command": "deskew", "params": {"degrees": 3}}));
    assert!(bad.to_string().contains("page 1 is not a scan"), "{bad}");
    // (item 79.6) the typed table and its searchable scan in one workbook: only the scan's figures are OCR's reading
    s.ok("save", json!({"document": own["document"], "path": "own-ocr.pdf"}));
    s.ok("execute", json!({"document": t["document"], "command": "insert_file", "params": {"file": "own-ocr.pdf"}}));
    let wb = s.ok("execute", json!({"document": t["document"], "command": "doc_export_office", "params": {"path": "both.xlsx", "sheets": "page"}}));
    assert_eq!(wb["ocr_pages"], json!([2]), "{wb}");
    assert!(wb["notes"].to_string().contains("6 figures on page 2 became numbers as OCR read them"), "{wb}");
}

/// The Arabic model too: beside the binary, `PDFCRAFT_MODELS`, or the source tree's models/.
fn arabic_model_present() -> bool {
    let at = |d: &Path| d.join("arabic-recognition.onnx").exists() && d.join("arabic-recognition.txt").exists();
    let beside = bin().parent().is_some_and(|d| at(&d.join("models")));
    let env = std::env::var_os("PDFCRAFT_MODELS").is_some_and(|d| at(Path::new(&d)));
    beside || env || at(&Path::new(env!("CARGO_MANIFEST_DIR")).join("../../models"))
}

/// An Arabic scan with Latin words and numbers in it: `ocr` makes it searchable in Arabic, its text read in typed order (right to
/// left, the Latin and the numbers left to right where they stand).
#[test]
fn arabic_scans_are_made_searchable_in_typed_order() {
    if !models_present() || !arabic_model_present() {
        eprintln!("skipped: no OCR models with the Arabic model (cargo xtask models; models/)");
        return;
    }
    let mut s = Server::start(&[]);
    let st = s.ok("server_status", json!({}));
    if st["fonts"]["arabic"] != json!(true) {
        eprintln!("skipped: this build has no craft-fonts Arabic face to draw the scan with (CRAFT_FONTS_DIR)");
        return;
    }
    assert!(st["ocr"]["languages"].as_str().unwrap().contains("Arabic"), "{st}");
    let md =
        "# تقرير الموقع اليومي\n\nتم صب الخرسانة للطابق الثالث بمقاومة C30 بعد فحص الشدات.\n\nبلغت نسبة الإنجاز 47 بالمائة حسب البرنامج الزمني.\n";
    let r = s.ok("convert", json!({"markdown": md, "path": "src.pdf", "font_size": 16}));
    let shot = s.ok("render", json!({"document": r["document"], "format": "png", "dpi": 200, "out_dir": "scan"}));
    let png = PathBuf::from(shot["pages"][0]["path"].as_str().unwrap());
    std::fs::copy(&png, s.inp().join("scan.png")).unwrap();
    let scan = s.ok("convert", json!({"inputs": ["scan.png"], "path": "scan.pdf"}));
    let o = s.ok("execute", json!({"document": scan["document"], "command": "ocr"}));
    assert!(o["words"].as_u64().unwrap() >= 15, "{o}");
    let read = s.ok("export_markdown", json!({"document": scan["document"], "format": "text"}));
    let text = read["pages"][0]["text"].as_str().unwrap();
    let words = [
        "تقرير",
        "الموقع",
        "اليومي",
        "تم",
        "صب",
        "الخرسانة",
        "للطابق",
        "الثالث",
        "بمقاومة",
        "C30",
        "بعد",
        "فحص",
        "بلغت",
        "نسبة",
        "الإنجاز",
        "47",
        "حسب",
        "البرنامج",
        "الزمني",
    ];
    let got: Vec<&str> = text.split(|c: char| !c.is_alphanumeric()).collect();
    let hits = words.iter().filter(|w| got.contains(w)).count();
    eprintln!("Arabic OCR word accuracy {hits}/{}: {text}", words.len());
    assert!(hits * 100 >= words.len() * 85, "OCR read {hits} of {} words: {text}", words.len());
    // Typed order: the first words come first, the Latin and the number where they belong.
    let pos = |w: &str| text.find(w).unwrap_or_else(|| panic!("{w} missing in {text}"));
    assert!(pos("تقرير") < pos("اليومي") && pos("بمقاومة") < pos("C30") && pos("C30") < pos("فحص"), "{text}");
    assert!(pos("نسبة") < pos("47") && pos("47") < pos("البرنامج"), "{text}");
    // The searchable PDF holds the Arabic in its text layer, in typed order.
    s.ok("save", json!({"document": scan["document"], "path": "scan-searchable.pdf"}));
    let reopened = s.ok("open", json!({"path": s.out().join("scan-searchable.pdf")}));
    let found = s.ok("execute", json!({"document": reopened["document"], "command": "search", "params": {"query": "الخرسانة"}}));
    assert_eq!(found["count"], json!(1), "{found}");
    let back = s.ok("export_markdown", json!({"path": s.out().join("scan-searchable.pdf"), "format": "text"}));
    let layer = back["pages"][0]["text"].as_str().unwrap();
    assert!(layer.contains("الخرسانة") && layer.contains("C30"), "{layer}");
    let at = |w: &str| layer.find(w).unwrap_or_else(|| panic!("{w} missing in {layer}"));
    assert!(at("تم") < at("الخرسانة") && at("الخرسانة") < at("الثالث"), "{layer}");
}

// ---- search, list, preview -------------------------------------------------------------------

#[test]
fn search_finds_positions_and_redact_removes_the_matches() {
    let mut s = Server::start(&[]);
    make_report(&mut s);
    let f = s.ok("execute", json!({"command": "search", "params": {"query": "formwork"}}));
    assert_eq!(f["count"], json!(2), "{f}");
    let m = &f["matches"][0];
    assert_eq!(m["page"], json!(1));
    assert!(m.to_string().contains("rect"), "{m}");
    s.ok("batch", json!({"commands": [{"command": "redact", "params": {"find": "formwork"}}]}));
    let after = s.ok("execute", json!({"command": "search", "params": {"query": "formwork"}}));
    assert_eq!(after["count"], json!(0), "{after}");
    let saved = s.ok("save", json!({"path": "redacted.pdf"}));
    let raw = std::fs::read(saved["path"].as_str().unwrap()).unwrap();
    let reopened = s.ok("export_markdown", json!({"path": s.out().join("redacted.pdf"), "format": "text"}));
    assert!(!reopened["pages"][0]["text"].as_str().unwrap().to_lowercase().contains("formwork"));
    assert!(!raw.is_empty());
}

#[test]
fn render_gives_vector_svg_with_a_selectable_text_layer_and_pngs() {
    let mut s = Server::start(&[]);
    let md: String = (1..=6).map(|i| format!("# Page {i}\n\nBody text on page {i}.\n\n\\pagebreak\n\n")).collect();
    let r = s.ok("convert", json!({"markdown": md, "path": "six.pdf"}));
    let p = s.ok("render", json!({"document": r["document"], "pages": "2-4"}));
    assert_eq!(p["format"], "svg");
    let pages = p["pages"].as_array().unwrap();
    assert_eq!(pages.len(), 3);
    let svg = pages[0]["svg"].as_str().unwrap();
    assert!(svg.starts_with("<svg") || svg.contains("<svg"), "{}", &svg[..200.min(svg.len())]);
    assert!(svg.contains("viewBox"), "vector page");
    assert!(svg.contains("pdf-text-layer") && svg.contains(">Body text on page 2.<") || svg.contains("Body text on page 2"), "text layer");
    assert!(!svg.contains("<image"), "text pages are vector, not a picture");
    assert_eq!(pages[0]["page"], json!(2));
    // continue_from reads on from a page (item 26: one answer size; the call's max_bytes is no argument any more)
    let rest = s.ok("render", json!({"pages": "all", "continue_from": 1}));
    assert_eq!(rest["pages"][0]["page"], json!(2), "{rest}");
    // PNG as image blocks.
    let raw = s.raw("render", json!({"pages": "1", "format": "png", "dpi": 50}));
    assert_eq!(raw["content"][1]["type"], "image");
    assert_eq!(raw["content"][1]["mimeType"], "image/png");
}

#[test]
fn list_content_reads_comments_fields_bookmarks_images_links_and_pages() {
    let mut s = Server::start(&[]);
    let r = make_report(&mut s);
    let png = s.ok("render", json!({"format": "png", "dpi": 20, "out_dir": "p"}));
    std::fs::copy(png["pages"][0]["path"].as_str().unwrap(), s.inp().join("logo.png")).unwrap();
    s.ok(
        "batch",
        json!({"document": r["document"], "commands": [
            {"command": "annotate", "params": {"type": "note", "page": 1, "at": [500, 60], "contents": "Check this table"}},
            {"command": "annotate", "params": {"type": "highlight", "find": "Slab concrete"}},
            {"command": "add_field", "params": {"page": 1, "type": "text", "rect": [400, 700, 550, 720], "name": "inspector"}},
            {"command": "bookmark", "params": {"title": "Quantities", "page": 1}},
            {"command": "add_image", "params": {"page": 1, "file": "logo.png", "rect": [450, 740, 520, 780]}},
        ]}),
    );
    let c = s.ok("inspect", json!({"kind": "comments"}));
    let cs = c.to_string();
    assert!(cs.contains("Check this table") && cs.contains("Test Author"), "{c}");
    let f = s.ok("inspect", json!({"kind": "fields"}));
    assert!(f.to_string().contains("inspector"), "{f}");
    let b = s.ok("inspect", json!({"kind": "bookmarks"}));
    assert!(b.to_string().contains("Quantities"), "{b}");
    let i = s.ok("inspect", json!({"kind": "images"}));
    assert_eq!(i["images"].as_array().unwrap().len(), 1, "{i}");
    let l = s.ok("inspect", json!({"kind": "links"}));
    assert!(l.to_string().contains("example.com"), "{l}");
    let p = s.ok("inspect", json!({"kind": "pages"}));
    assert_eq!(p["pages"].as_array().unwrap().len(), 1, "{p}");
    let info = s.ok("inspect", json!({}));
    assert_eq!(info["document"]["pages"], json!(1));
}

// ---- edit ----------------------------------------------------------------------------------

#[test]
fn fifty_operations_in_one_batch_and_all_or_nothing() {
    let mut s = Server::start(&[]);
    let d = s.ok("new", json!({"pages": 10}));
    let mut ops = Vec::new();
    for p in 1..=10 {
        ops.push(
            json!({"command": "add_text", "params": {"page": p, "text": format!("Page {p} heading"), "at": [72, 72], "size": 18, "bold": true}}),
        );
        ops.push(json!({"command": "annotate", "params": {"type": "note", "page": p, "at": [500, 40], "contents": format!("note {p}")}}));
        ops.push(json!({"command": "bookmark", "params": {"title": format!("Section {p}"), "page": p}}));
    }
    for p in [2, 4, 6, 8, 10] {
        ops.push(json!({"command": "rotate", "params": {"pages": p, "degrees": 90}}));
    }
    ops.push(json!({"command": "watermark", "params": {"text": "DRAFT", "opacity": 0.2}}));
    ops.push(json!({"command": "header_footer", "params": {"footer_center": "Page <<1>> of <<n>>"}}));
    ops.push(json!({"command": "set_metadata", "params": {"title": "Batch built", "author": "Site team", "keywords": ["pour", "slab"]}}));
    ops.push(json!({"command": "insert_blank"}));
    ops.push(json!({"command": "duplicate_pages", "params": {"pages": "1"}}));
    ops.push(json!({"command": "move_pages", "params": {"pages": "12", "to": 1}}));
    ops.push(json!({"command": "label_pages", "params": {"from": 1, "to": 1, "style": "lower-roman"}}));
    ops.push(json!({"command": "crop", "params": {"pages": "3", "margins": [10, 10, 10, 10]}}));
    ops.push(json!({"command": "annotate", "params": {"type": "highlight", "find": "Page 3 heading"}}));
    ops.push(json!({"command": "add_field", "params": {"page": 2, "type": "checkbox", "rect": [72, 200, 90, 218], "name": "approved"}}));
    ops.push(json!({"command": "fill_form", "params": {"values": {"approved": true}}}));
    ops.push(json!({"command": "extract_pages", "params": {"pages": "2-3", "path": "extracted.pdf"}}));
    ops.push(json!({"command": "label_pages", "params": {"from": 2, "to": 12, "style": "decimal"}}));
    ops.push(json!({"command": "annotate", "params": {"type": "rectangle", "page": 5, "rect": [100, 300, 300, 400], "contents": "area"}}));
    ops.push(json!({"command": "link", "params": {"page": 1, "rect": [72, 72, 200, 90], "url": "https://example.com"}}));
    assert_eq!(ops.len(), 50);
    let r = s.ok("batch", json!({"document": d["document"], "commands": ops, "save_to": "batch.pdf"}));
    assert_eq!(r["applied"], json!(50), "{r}");
    assert!(r["saved"]["path"].as_str().is_some_and(|p| p.ends_with("batch.pdf")), "{r}");
    assert_eq!(r["documents_touched"]["saved"][0]["document"], d["document"], "{r}");
    assert_eq!(r["pages"], json!(12));
    assert!(s.out().join("extracted.pdf").exists());
    assert!(s.out().join("batch.pdf").exists());
    let meta = s.ok("export_markdown", json!({"path": s.out().join("batch.pdf"), "pages": "1"}));
    assert_eq!(meta["metadata"]["title"], "Batch built");
    assert_eq!(meta["metadata"]["author"], "Site team");

    // One command fails: nothing of the batch stays.
    let before = s.ok("inspect", json!({"document": r["document"], "kind": "comments"}));
    let e = s.err(
        "batch",
        json!({"document": r["document"], "commands": [
            {"command": "delete_pages", "params": {"pages": "1-3"}},
            {"command": "annotate", "params": {"type": "note", "page": 1, "at": [10, 10], "contents": "x"}},
            {"command": "rotate", "params": {"pages": "1", "degrees": 45}},
        ]}),
    );
    assert_eq!(e["failed_at"], json!(2), "{e}");
    assert_eq!(e["rolled_back"], json!(true));
    let after = s.ok("inspect", json!({"document": r["document"]}));
    assert_eq!(after["document"]["pages"], json!(12));
    assert_eq!(s.ok("inspect", json!({"document": r["document"], "kind": "comments"}))["comments"], before["comments"]);
    // keepGoing applies what works.
    let k = s.ok(
        "batch",
        json!({"document": r["document"], "keepGoing": true, "commands": [
            {"command": "rotate", "params": {"pages": "1", "degrees": 45}},
            {"command": "delete_pages", "params": {"pages": "12"}},
        ]}),
    );
    assert_eq!(k["applied"], json!(1));
    assert_eq!(k["failed"], json!(1));
    assert_eq!(k["pages"], json!(11));
}

#[test]
fn delete_pages_comments_fields_and_bookmarks() {
    let mut s = Server::start(&[]);
    let d = s.ok("new", json!({"pages": 3}));
    s.ok(
        "batch",
        json!({"document": d["document"], "commands": [
            {"command": "annotate", "params": {"type": "note", "page": 1, "at": [100, 100], "contents": "remove me"}},
            {"command": "add_field", "params": {"page": 1, "type": "text", "rect": [100, 200, 300, 220], "name": "gone"}},
            {"command": "bookmark", "params": {"title": "Old", "page": 2}},
        ]}),
    );
    let c = s.ok("inspect", json!({"kind": "comments"}));
    let id = c["comments"][0]["id"].clone();
    let mut del = json!({"command": "delete_comment", "params": {}});
    if id.is_string() {
        del["params"]["id"] = id;
    } else {
        del["params"]["page"] = json!(1);
        del["params"]["index"] = json!(1);
    }
    s.ok(
        "batch",
        json!({"commands": [del, {"command": "delete_field", "params": {"field": "gone"}}, {"command": "delete_bookmark", "params": {"path": [1]}}, {"command": "delete_pages", "params": {"pages": "3"}}]}),
    );
    assert_eq!(s.ok("inspect", json!({"kind": "comments"}))["comments"], json!([]));
    assert!(!s.ok("inspect", json!({"kind": "fields"})).to_string().contains("gone"));
    assert!(!s.ok("inspect", json!({"kind": "bookmarks"})).to_string().contains("Old"));
    assert_eq!(s.ok("inspect", json!({}))["document"]["pages"], json!(2));
}

#[test]
fn combine_split_extract_and_old_copies() {
    let mut s = Server::start(&[]);
    for (i, n) in [(1, 2), (2, 3)] {
        let md: String = (0..n).map(|k| format!("# File {i} page {}\n\n\\pagebreak\n\n", k + 1)).collect();
        s.ok("convert", json!({"markdown": md, "path": format!("f{i}.pdf")}));
        std::fs::copy(s.out().join(format!("f{i}.pdf")), s.inp().join(format!("f{i}.pdf"))).unwrap();
    }
    // (item 29.9) combine is convert: PDFs in order, a bookmark per file, each input's pages chosen
    let c = s.ok("convert", json!({"inputs": ["f1.pdf", "f2.pdf"], "path": "both.pdf"}));
    assert_eq!(c["pages"], json!(5), "{c}");
    let some = s.ok("convert", json!({"inputs": ["f1.pdf", "f2.pdf"], "pages": ["2", null], "path": "some.pdf"}));
    assert_eq!(some["pages"], json!(4), "{some}");
    let b = s.ok("inspect", json!({"document": some["document"], "kind": "bookmarks"}));
    assert_eq!(b["bookmarks"].as_array().map(Vec::len), Some(2), "{b}");
    let e = s.err("convert", json!({"inputs": ["f1.pdf", "f2.pdf"], "pages": ["2"], "path": "bad.pdf"}));
    assert!(e["reason"].as_str().unwrap().contains("pages has 1 entries for 2 inputs"), "{e}");
    let mixed = s.ok("convert", json!({"markdown": "# Cover", "inputs": ["f2.pdf"], "pages": ["1-2"], "path": "mixed.pdf"}));
    assert_eq!(mixed["pages"], json!(3), "{mixed}");
    let sp = s.ok("batch", json!({"document": c["document"], "commands": [{"command": "split", "params": {"every": 2, "out_dir": "parts"}}]}));
    assert_eq!(std::fs::read_dir(s.out().join("parts")).unwrap().count(), 3, "{sp}");
    // An existing file is renamed OLD_ before it is replaced (the customer's file is never lost).
    std::fs::write(s.out().join("keep.pdf"), b"original").unwrap();
    let saved = s.ok("save", json!({"path": "keep.pdf"}));
    assert!(saved["previous_files_renamed"].is_array(), "{saved}");
    assert_eq!(std::fs::read(s.out().join("OLD_keep.pdf")).unwrap(), b"original");
    // …but not with --automation-no-old-copies (the platform keeps the OLD_ copies).
    let mut t = Server::start(&["--automation-no-old-copies"]);
    std::fs::write(t.out().join("keep.pdf"), b"original").unwrap();
    t.ok("new", json!({}));
    t.ok("save", json!({"path": "keep.pdf"}));
    assert!(!t.out().join("OLD_keep.pdf").exists());
    assert_eq!(t.ok("server_status", json!({}))["limits"]["old_copies"], json!(false));
}

#[test]
fn list_commands_names_every_command_with_its_schema() {
    let mut s = Server::start(&[]);
    let all = s.ok("list_commands", json!({}));
    let names: Vec<&str> = all["items"].as_array().unwrap().iter().map(|o| o["command"].as_str().unwrap()).collect();
    assert_eq!(all["total"].as_u64().unwrap() as usize, names.len(), "{all}");
    for want in [
        "rotate",
        "delete_pages",
        "extract_pages",
        "split",
        "fill_form",
        "annotate",
        "redact",
        "watermark",
        "add_text",
        "add_image",
        "insert_file",
        "search",
        "ocr",
    ] {
        assert!(names.contains(&want), "{want}");
    }
    // one name for one action: the automation tool a named command runs is not a second command
    for gone in ["page_rotate", "comment_add", "text_find", "ocr_recognize", "highlight"] {
        assert!(!names.contains(&gone), "{gone}");
    }
    // (item 75) the commands that only read are listed too (Column select: text_extract with rect, a table's rows with its
    // cells split by tabs), but not those one of the server's own tools does
    for want in ["text_extract", "text_lines", "form_fields", "pdfa_verify"] {
        assert!(names.contains(&want), "{want}");
    }
    for own in ["doc_open", "doc_info", "doc_inspect", "page_render", "command_list"] {
        assert!(!names.contains(&own), "{own}");
    }
    // (item 64.3) one way in the five engines: query, offset, limit — `name` went; each entry carries its full parameters
    let one = s.ok("list_commands", json!({"query": "watermark"}));
    let w = one["items"].as_array().unwrap().iter().find(|c| c["command"] == "watermark").unwrap();
    assert!(w["params"]["opacity"].is_object() && w["params"].get("doc").is_none(), "{one}");
    let page = s.ok("list_commands", json!({"offset": 2, "limit": 3}));
    assert!(page["items"].as_array().unwrap().len() == 3 && page["offset"] == 2 && page["items"][0] == all["items"][2], "{page}");
    let e = s.err("list_commands", json!({"name": "watermark"}));
    assert!(e["reason"].as_str().unwrap().contains("`name` is not an argument"), "{e}");
    let d = s.ok("new", json!({}));
    let e = s.err("execute", json!({"document": d["document"], "command": "page_rotate", "params": {"degrees": 90}}));
    assert!(e["reason"].as_str().unwrap().contains("`page_rotate` is the command `rotate`"), "{e}");
    let e = s.err("execute", json!({"document": d["document"], "command": "doc_info"}));
    assert!(e["next_step"].as_str().unwrap().contains("the tool inspect"), "{e}");
    let col = s.ok("execute", json!({"document": d["document"], "command": "text_extract", "params": {"pages": "1", "rect": [0, 0, 100, 100]}}));
    assert!(col["pages"].is_array(), "{col}");
    let e = s.err("batch", json!({"commands": [{"op": "rotate", "degrees": 90}]}));
    assert!(e["reason"].as_str().unwrap().contains("not a command"), "{e}");
    let e = s.err("batch", json!({"commands": [{"command": "rotate", "degrees": 90}]}));
    assert!(e["reason"].as_str().unwrap().contains("`degrees` is not part of a command"), "{e}");
}

// ---- jobs, busy, cancel, eviction, recovery ---------------------------------------------------

#[test]
fn a_long_call_becomes_a_job_a_second_is_busy_and_cancel_stops_it() {
    let mut s = Server::start_env(&["--job-after-ms", "200"], &[("PDFCRAFT_MCP_TEST_HOOKS", "1")]);
    let r = s.request("tools/call", json!({"name": "__sleep", "arguments": {"ms": 1500}}));
    let sc = &r["result"]["structuredContent"];
    assert_eq!(sc["status"], "running", "{r}");
    let job = sc["job_id"].as_str().unwrap().to_string();
    let busy = s.request("tools/call", json!({"name": "new", "arguments": {}}));
    let e = &busy["result"]["structuredContent"]["error"];
    assert_eq!(e["code"], "busy", "{busy}");
    assert!(e["retry_after_ms"].as_u64().unwrap() > 0);
    assert_eq!(e["job_id"], json!(job));
    let st = s.ok("server_status", json!({}));
    assert_eq!(st["current_call"]["job_id"], json!(job));
    loop {
        let j = s.ok("job_status", json!({"job_id": job}));
        if j["status"] == "done" {
            assert_eq!(j["result"]["slept_ms"], json!(1500));
            break;
        }
        assert_eq!(j["status"], "running");
        std::thread::sleep(Duration::from_millis(100));
    }
    // cancel
    let r = s.request("tools/call", json!({"name": "__sleep", "arguments": {"ms": 60000, "async": true}}));
    let job = r["result"]["structuredContent"]["job_id"].as_str().unwrap().to_string();
    let c = s.ok("cancel", json!({"job_id": job}));
    assert_eq!(c["cancelled"], json!(true));
    for _ in 0..100 {
        let j = s.ok("job_status", json!({"job_id": job}));
        if j["status"] != "running" {
            assert_eq!(j["status"], "cancelled", "{j}");
            assert_eq!(j["error"]["code"], "cancelled");
            return;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    panic!("the cancelled job did not stop");
}

#[test]
fn evict_auto_saves_and_a_released_document_names_its_file() {
    let mut s = Server::start(&[]);
    let r = make_report(&mut s);
    s.ok("batch", json!({"commands": [{"command": "add_text", "params": {"page": 1, "text": "Unsaved line", "at": [72, 700]}}]}));
    let ev = s.ok("evict", json!({}));
    let rec = ev["evicted"][0]["recovered_path"].as_str().unwrap().to_string();
    assert!(rec.contains(".recovered-") && Path::new(&rec).exists(), "{ev}");
    let e = s.err("export_markdown", json!({"document": r["document"]}));
    assert_eq!(e["code"], "evicted");
    assert_eq!(e["recovered_path"], json!(rec));
    let back = s.ok("export_markdown", json!({"path": rec, "format": "text"}));
    assert!(back["pages"][0]["text"].as_str().unwrap().contains("Unsaved line"));
}

#[test]
fn hang_up_saves_unsaved_work_and_the_next_process_reports_it() {
    let mut s = Server::start(&[]);
    make_report(&mut s);
    s.ok("batch", json!({"commands": [{"command": "add_text", "params": {"page": 1, "text": "Typed before the hang-up", "at": [72, 700]}}]}));
    s.close_stdin();
    s.wait_exit();
    let found: Vec<_> = std::fs::read_dir(s.out()).unwrap().flatten().filter(|e| e.file_name().to_string_lossy().contains(".recovered-")).collect();
    assert_eq!(found.len(), 1);
    // A new process on the same write root names it.
    let dir = s.dir.path().to_path_buf();
    let mut child = Command::new(bin())
        .arg("mcp")
        .arg("--automation-write-root")
        .arg(dir.join("out"))
        .arg("--automation-read-root")
        .arg(dir.join("in"))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let mut stdin = child.stdin.take().unwrap();
    writeln!(stdin, "{}", json!({"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"server_status","arguments":{}}})).unwrap();
    drop(stdin);
    let mut out = String::new();
    std::io::Read::read_to_string(child.stdout.as_mut().unwrap(), &mut out).unwrap();
    let _ = child.wait();
    assert!(out.contains(".recovered-") && out.contains("\"found\""), "{out}");
}

#[test]
fn checkpoints_write_the_recovered_file_while_editing() {
    let mut s = Server::start(&["--checkpoint-edits", "2"]);
    make_report(&mut s);
    s.ok("batch", json!({"commands": [{"command": "add_text", "params": {"page": 1, "text": "one", "at": [72, 700]}}]}));
    s.ok("batch", json!({"commands": [{"command": "add_text", "params": {"page": 1, "text": "two", "at": [72, 720]}}]}));
    let st = s.ok("server_status", json!({}));
    let files = st["checkpoints"]["files"].as_array().unwrap();
    assert_eq!(files.len(), 1, "{st}");
    assert!(Path::new(files[0]["path"].as_str().unwrap()).exists());
    // Saved: the checkpoint goes.
    s.ok("save", json!({"path": "report-final.pdf"}));
    let st = s.ok("server_status", json!({}));
    assert_eq!(st["checkpoints"]["files"], json!([]));
}

const HOOKS: [(&str, &str); 1] = [("PDFCRAFT_MCP_TEST_HOOKS", "1")];

/// The recovered files in the write root.
/// Finished ones only: an atomic write's staging file (`.<name>.<tag>.pdfcraft-tmp`) is not one.
fn recovered_files(s: &Server) -> Vec<PathBuf> {
    std::fs::read_dir(s.out())
        .unwrap()
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            let name = p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            name.contains(".recovered-") && name.ends_with(".pdf") && !name.starts_with('.')
        })
        .collect()
}

/// Wait up to `ms` for a recovered file to appear.
fn wait_recovered(s: &Server, ms: u64) -> Option<PathBuf> {
    for _ in 0..ms / 50 {
        if let Some(p) = recovered_files(s).into_iter().next() {
            return Some(p);
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    None
}

/// A text-layer read of a PDF, OCR off.
fn page_texts(s: &mut Server, path: &Path) -> Vec<String> {
    let r = s.ok("export_markdown", json!({"path": path, "format": "text"}));
    r["pages"].as_array().unwrap().iter().map(|p| p["text"].as_str().unwrap_or_default().trim().to_string()).collect()
}

#[test]
fn a_panic_mid_edit_puts_the_document_back_and_releases_only_it() {
    let mut s = Server::start_env(&[], &HOOKS);
    let r = make_report(&mut s);
    let doc = r["document"].clone();
    s.ok(
        "batch",
        json!({"document": doc, "commands": [{"command": "add_text", "params": {"page": 1, "text": "Typed before the call", "at": [72, 700]}}]}),
    );
    let other = s.ok("new", json!({"name": "other.pdf"}))["document"].clone();
    s.ok("batch", json!({"document": other, "commands": [{"command": "add_text", "params": {"page": 1, "text": "Work in the other document", "at": [72, 700]}}]}));
    let e = s.err(
        "batch",
        json!({"document": doc, "commands": [{"command": "add_text", "params": {"page": 1, "text": "Half of the batch", "at": [72, 650]}}, {"command": "__panic"}]}),
    );
    assert_eq!(e["code"], "internal", "{e}");
    assert_eq!(e["applied"], json!(false), "{e}");
    assert!(e["reason"].as_str().unwrap().contains("Nothing of the call was applied"), "{e}");
    // Only the document the call worked on was released, auto-saved as it was before the call.
    let released = e["evicted"]["evicted"].as_array().unwrap();
    assert_eq!(released.len(), 1, "{e}");
    assert_eq!(released[0]["document"], doc, "{e}");
    let rec = PathBuf::from(released[0]["recovered_path"].as_str().unwrap());
    let text = page_texts(&mut s, &rec).join(" ");
    assert!(text.contains("Typed before the call") && !text.contains("Half of the batch"), "{text}");
    // The other document is still open with its unsaved work.
    let o = s.ok("export_markdown", json!({"document": other, "format": "text"}));
    assert!(o["pages"][0]["text"].as_str().unwrap().contains("Work in the other document"), "{o}");
    // Retrying once on the reopened file applies the batch once.
    let back = s.ok("open", json!({"path": rec}))["document"].clone();
    s.ok(
        "batch",
        json!({"document": back, "commands": [{"command": "add_text", "params": {"page": 1, "text": "Half of the batch", "at": [72, 650]}}]}),
    );
    let t = s.ok("export_markdown", json!({"document": back, "format": "text"}))["pages"][0]["text"].as_str().unwrap().to_string();
    assert_eq!(t.matches("Half of the batch").count(), 1, "{t}");
}

#[test]
fn the_checkpoint_timer_saves_while_a_long_call_runs() {
    let mut s = Server::start_env(&["--checkpoint-secs", "1"], &HOOKS);
    make_report(&mut s);
    s.ok("batch", json!({"commands": [{"command": "add_text", "params": {"page": 1, "text": "Typed before the long call", "at": [72, 700]}}]}));
    let r = s.request("tools/call", json!({"name": "__sleep", "arguments": {"ms": 6000, "async": true}}));
    let job = r["result"]["structuredContent"]["job_id"].as_str().unwrap().to_string();
    let rec = wait_recovered(&s, 4000).expect("a checkpoint while the call runs");
    assert_eq!(s.ok("job_status", json!({"job_id": job}))["status"], "running");
    let st = s.ok("server_status", json!({}));
    let listed = Path::new(st["checkpoints"]["files"][0]["path"].as_str().unwrap()).file_name().map(|n| n.to_owned());
    assert_eq!(listed.as_deref(), rec.file_name(), "{st}");
    // A whole PDF on disk already, while the call runs (the engine is busy: read from disk).
    let bytes = std::fs::read(&rec).unwrap();
    assert!(bytes.starts_with(b"%PDF-") && bytes.windows(5).any(|w| w == b"%%EOF"), "{} bytes", bytes.len());
    // Once the call is over, the engine reads the unsaved edit back from it.
    while s.ok("job_status", json!({"job_id": job}))["status"] == "running" {
        std::thread::sleep(Duration::from_millis(100));
    }
    let text = page_texts(&mut s, &rec).join(" ");
    assert!(text.contains("Typed before the long call"), "{text}");
}

#[cfg(unix)]
#[test]
fn sigterm_during_a_long_call_saves_unsaved_work_at_once() {
    let mut s = Server::start_env(&[], &HOOKS);
    make_report(&mut s);
    s.ok("batch", json!({"commands": [{"command": "add_text", "params": {"page": 1, "text": "Typed before SIGTERM", "at": [72, 700]}}]}));
    s.request("tools/call", json!({"name": "__sleep", "arguments": {"ms": 60000, "async": true}}));
    let pid = s.child.id().to_string();
    assert!(Command::new("kill").args(["-TERM", &pid]).status().unwrap().success());
    let mut code = None;
    for _ in 0..200 {
        if let Some(st) = s.child.try_wait().unwrap() {
            code = st.code();
            break;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    assert_eq!(code, Some(143), "the server did not stop at once on SIGTERM during a call");
    let found = recovered_files(&s);
    assert_eq!(found.len(), 1, "{found:?}");
    let mut t = Server::start(&[]);
    let back = t.inp().join("back.pdf");
    std::fs::copy(&found[0], &back).unwrap();
    let text = page_texts(&mut t, &back).join(" ");
    assert!(text.contains("Typed before SIGTERM"), "{text}");
}

#[test]
fn hang_up_during_a_long_call_saves_at_once_and_again_when_it_ends() {
    let mut s = Server::start_env(&[], &HOOKS);
    make_report(&mut s);
    s.ok("batch", json!({"commands": [{"command": "add_text", "params": {"page": 1, "text": "Typed before the hang-up", "at": [72, 700]}}]}));
    let id = s.next;
    s.next += 1;
    s.send(&json!({"jsonrpc": "2.0", "id": id, "method": "tools/call", "params": {"name": "__sleep", "arguments": {"ms": 6000}}}));
    std::thread::sleep(Duration::from_millis(300));
    s.close_stdin();
    // Saved while the call still runs, not after it.
    let rec = wait_recovered(&s, 4000).expect("auto-saved at the hang-up");
    assert!(s.child.try_wait().unwrap().is_none(), "the running call is let finish");
    s.wait_exit();
    assert_eq!(recovered_files(&s), vec![rec.clone()], "one file per document: the final save goes over it");
    let mut t = Server::start(&[]);
    let back = t.inp().join("back.pdf");
    std::fs::copy(&rec, &back).unwrap();
    let text = page_texts(&mut t, &back).join(" ");
    assert!(text.contains("Typed before the hang-up"), "{text}");
}

/// `ocr` goes page by page: progress counts pages, each page's text is added as it is read, and
/// a cancel or a panic keeps the pages done and names the ones left (`pages` reads only those).
#[test]
fn ocr_keeps_each_page_as_it_is_read_through_cancel_and_panic() {
    if !models_present() {
        eprintln!("skipped: no OCR models (cargo xtask models)");
        return;
    }
    let mut s = Server::start_env(&[], &HOOKS);
    let md = "# Alpha Concrete Record\n\nThe slab on level one was poured on Monday.\n\n\\pagebreak\n\n# Bravo Formwork Record\n\nThe columns on level two were struck on Tuesday.\n\n\\pagebreak\n\n# Charlie Steel Record\n\nThe bars on level three were fixed on Wednesday.\n";
    let r = s.ok("convert", json!({"markdown": md, "path": "src.pdf", "font_size": 16}));
    assert_eq!(r["pages"], json!(3), "{r}");
    let shot = s.ok("render", json!({"document": r["document"], "pages": "1-3", "format": "png", "dpi": 150, "out_dir": "scan"}));
    let mut inputs = Vec::new();
    for (i, p) in shot["pages"].as_array().unwrap().iter().enumerate() {
        let name = format!("scan-{}.png", i + 1);
        std::fs::copy(p["path"].as_str().unwrap(), s.inp().join(&name)).unwrap();
        inputs.push(name);
    }
    let scan = s.ok("convert", json!({"inputs": inputs, "path": "scan.pdf"}));
    let doc = scan["document"].clone();
    let has_text = |s: &mut Server, doc: &Value| -> Vec<bool> {
        let r = s.ok("export_markdown", json!({"document": doc, "format": "text"}));
        r["pages"].as_array().unwrap().iter().map(|p| !p["text"].as_str().unwrap_or_default().trim().is_empty()).collect()
    };
    assert_eq!(has_text(&mut s, &doc), [false, false, false]);

    // Cancelled after the first page: page 1 keeps its text, pages 2-3 are named as left.
    let e = s.err("execute", json!({"document": doc, "command": "ocr", "params": {"__stop_after_pages": 1}}));
    assert_eq!(e["code"], "cancelled", "{e}");
    assert_eq!(e["pages_done"], json!([1]), "{e}");
    assert_eq!(e["pages_remaining"], json!([2, 3]), "{e}");
    assert_eq!(e["continue_with"], json!({"pages": "2-3"}), "{e}");
    assert!(e["next_step"].as_str().unwrap().contains("pages: \"2-3\""), "{e}");
    assert_eq!(has_text(&mut s, &doc), [true, false, false]);

    // The rest, as a job: progress counts the pages.
    let r = s.request(
        "tools/call",
        json!({"name": "execute", "arguments": {"document": doc, "command": "ocr", "params": {"pages": "2-3"}, "async": true}}),
    );
    let job = r["result"]["structuredContent"]["job_id"].as_str().unwrap().to_string();
    let done = loop {
        let j = s.ok("job_status", json!({"job_id": job}));
        if j["status"] != "running" {
            break j;
        }
        std::thread::sleep(Duration::from_millis(50));
    };
    assert_eq!(done["status"], "done", "{done}");
    assert_eq!(done["stage"], "recognising text", "{done}");
    assert_eq!(done["steps"], json!({"done": 2, "total": 2, "unit": "pages"}), "{done}");
    assert_eq!(done["result"]["pages"].as_array().unwrap().len(), 2, "{done}");
    assert_eq!(has_text(&mut s, &doc), [true, true, true]);
    // The whole recognition is one undo step per call: undo takes back pages 2-3 only.
    s.ok("batch", json!({"document": doc, "commands": [{"command": "undo"}]}));
    assert_eq!(has_text(&mut s, &doc), [true, false, false]);

    // A panic after page 2 of the rest: what was read is in the recovered file.
    let e = s.err("execute", json!({"document": doc, "command": "ocr", "params": {"pages": "2-3", "__panic_after_pages": 1}}));
    assert_eq!(e["code"], "internal", "{e}");
    assert_eq!(e["pages_done"], json!([2]), "{e}");
    assert_eq!(e["pages_remaining"], json!([3]), "{e}");
    let rec = PathBuf::from(e["evicted"]["evicted"][0]["recovered_path"].as_str().unwrap());
    let texts = page_texts(&mut s, &rec);
    assert_eq!(texts.iter().map(|t| !t.is_empty()).collect::<Vec<_>>(), [true, true, false], "{texts:?}");
}

// ---- a large file ----------------------------------------------------------------------------

#[test]
fn a_600_page_file_is_read_and_previewed_in_windows_within_bounded_memory() {
    let mut s = Server::start(&[]);
    let md: String = (1..=600)
        .map(|i| {
            format!(
                "## Clause {i}\n\n{}\n\n| Ref | Value |\n|---|---|\n| R{i} | {} |\n| S{i} | {} |\n| T{i} | {} |\n\n\\pagebreak\n\n",
                "Specification requirement text for the clause. ".repeat(30),
                i * 3,
                i * 7,
                i * 11
            )
        })
        .collect();
    let r = s.ok("convert", json!({"markdown": md, "path": "big.pdf"}));
    assert_eq!(r["pages"], json!(600), "{r}");
    s.ok("close", json!({"document": r["document"]}));
    std::fs::copy(s.out().join("big.pdf"), s.inp().join("big.pdf")).unwrap();
    let rss_before = s.ok("server_status", json!({}))["memory"]["rss_bytes"].as_u64().unwrap();
    let w = s.ok("export_markdown", json!({"path": "big.pdf", "pages": "300-305"}));
    assert_eq!(w["page_count"], json!(600));
    assert_eq!(w["pages"].as_array().unwrap().len(), 6);
    assert!(w["pages"][0]["text"].as_str().unwrap().contains("Clause 300"), "{}", w["pages"][0]);
    assert_eq!(w["pages"][0]["tables"], json!(1));
    // (item 26: as many pages as one answer holds, then continue_from)
    let mut got = 0;
    let mut from = 0u64;
    loop {
        let p = s.ok("render", json!({"pages": "598-600", "continue_from": from}));
        got += p["pages"].as_array().unwrap().len();
        match p["continue_from"].as_u64() {
            Some(n) => from = n,
            None => break,
        }
    }
    assert_eq!(got, 3);
    let f = s.ok("execute", json!({"command": "search", "params": {"query": "Clause 599"}}));
    assert_eq!(f["matches"][0]["page"], json!(599), "{f}");
    let rss = s.ok("server_status", json!({}))["memory"]["rss_bytes"].as_u64().unwrap();
    eprintln!("600 pages: rss {} MB before, {} MB after read/preview/search", rss_before >> 20, rss >> 20);
    assert!(rss < 1024 << 20, "resident memory {} MB", rss >> 20);
}

#[test]
fn pipelined_calls_run_in_the_order_they_were_sent_and_hang_up_serves_them() {
    let mut s = Server::start(&[]);
    let calls = [
        json!({"name": "new", "arguments": {"pages": 2}}),
        json!({"name": "batch", "arguments": {"commands": [{"command": "add_text", "params": {"page": 2, "text": "Sent second", "at": [72, 72]}}]}}),
        json!({"name": "export_markdown", "arguments": {"pages": "2", "format": "text"}}),
    ];
    let first = s.next;
    for (k, c) in calls.iter().enumerate() {
        s.send(&json!({"jsonrpc": "2.0", "id": first + k as u64, "method": "tools/call", "params": c}));
    }
    s.next += calls.len() as u64;
    s.close_stdin();
    let read = s.wait_id(first + 2);
    let text = read["result"]["structuredContent"]["pages"][0]["text"].as_str().unwrap_or_default().to_string();
    assert!(text.contains("Sent second"), "{read}");
    s.wait_exit();
}

#[test]
fn a_batch_longer_than_the_undo_history_still_rolls_back_whole() {
    let mut s = Server::start(&[]);
    s.ok("new", json!({}));
    let mut ops: Vec<Value> = (0..120)
        .map(|i| json!({"command": "add_text", "params": {"page": 1, "text": format!("line {i}"), "at": [72, 40 + (i % 60) * 12]}}))
        .collect();
    ops.push(json!({"command": "rotate", "params": {"pages": "1", "degrees": 33}}));
    let e = s.err("batch", json!({"commands": ops}));
    assert_eq!(e["failed_at"], json!(120));
    assert_eq!(e["rolled_back"], json!(true));
    let r = s.ok("export_markdown", json!({"format": "text"}));
    assert_eq!(r["pages"][0]["text"], json!(""), "{r}");
    let st = s.ok("inspect", json!({}));
    // Nothing of the batch is left to undo either (a new document stays unsaved by design).
    assert_eq!(st["document"]["undo"], json!(null), "{st}");
}

/// WHIQ item 26: wrong input refused in words; an error and a long answer within the rule; pages 0 refused.
#[test]
fn item26_wrong_input_refused_and_every_answer_within_the_rule() {
    let mut s = Server::start(&[]);
    let r = s.ok("convert", json!({"markdown": "# One\n\nBody.", "path": "one.pdf"}));
    let doc = r["document"].clone();
    let raw = s.raw("render", json!({"document": doc, "dpi": "150"}));
    assert_eq!(raw["isError"], true, "{raw}");
    assert!(raw.to_string().contains("send it without quotes"), "{raw}");
    // any resolution above 0 (item 76: past 1,200 it was refused; the renderer's agreed pixel bound draws a page asked larger at less)
    let raw = s.raw("render", json!({"document": doc, "dpi": 0}));
    assert!(raw.to_string().contains("`dpi` must be more than 0"), "{raw}");
    let raw = s.raw("render", json!({"document": doc, "dpi": 5000, "format": "png"}));
    assert_ne!(raw["isError"], true, "a dpi past 1,200 is drawn");
    let raw = s.raw("new", json!({"pages": 0}));
    assert!(raw.to_string().contains("`pages` 0 makes no document") || raw.to_string().contains("must be 1 or more"), "{raw}");
    let raw = s.raw("execute", json!({"document": doc, "command": "search", "params": {"query": "x".repeat(300_000)}}));
    assert!(raw["structuredContent"].to_string().encode_utf16().count() <= 131_072, "an answer echoing a huge argument is within the rule");
}

/// WHIQ item 26, from the blind review: the command search continues by its own `next` after a cut with nothing lost; the text block and a
/// protocol error are held to the rule; an op's value out of range and a schema's minLength / item type are refused; a folder
/// output keeps OLD_ copies; a file this server wrote is replaced and said; the control tools take no continue_from.
#[test]
fn item26_review_search_text_block_ops_folders_and_control_tools() {
    let mut s = Server::start(&[]);
    let md: String = (0..3000).map(|i| format!("Clause {i:04} applies here.\n\n")).collect();
    let doc = s.ok("convert", json!({"markdown": md, "path": "clauses.pdf"}))["document"].clone();
    let mut seen = std::collections::BTreeSet::new();
    let mut args = json!({"document": doc, "command": "search", "params": {"query": "Clause", "limit": 3000}});
    for _ in 0..100 {
        let raw = s.raw("execute", args.clone());
        let r = raw["structuredContent"].clone();
        assert!(r.to_string().encode_utf16().count() <= 131_072, "a search page is within the rule");
        assert!(r.get("continue_from").is_none(), "search continues by next: {}", r["next_step"]);
        for m in r["matches"].as_array().unwrap() {
            assert!(seen.insert(format!("{}:{}", m["page"], m["rects"][0][1])), "a match came twice: {m}");
        }
        match r.get("next").filter(|n| !n.is_null()) {
            Some(n) => {
                args["params"]["start_page"] = n["start_page"].clone();
                args["params"]["skip"] = n["skip"].clone();
            }
            None => break,
        }
    }
    assert_eq!(seen.len(), 3000, "every match once, past the cut");
    // The text block is held to the rule too, and so is a protocol error that echoes its method.
    let mut many = serde_json::Map::new();
    for i in 0..3000 {
        many.insert(format!("unknown_{i}"), json!(i));
    }
    let raw = s.raw("server_status", Value::Object(many));
    assert!(raw["content"][0]["text"].as_str().unwrap().encode_utf16().count() <= 131_072, "the text block is within the rule");
    let r = s.request(&"m".repeat(300_000), json!({}));
    assert!(r.to_string().encode_utf16().count() <= 131_072 + 512, "a protocol error is within the rule");
    // Out of range in an op, an empty query, a list of the wrong items: refused in words.
    let e = s.err("batch", json!({"document": doc, "commands": [{"command": "link", "params": {"page": 1, "rect": [10, 10, 50, 50], "url": "https://example.com", "width": 9}}]}));
    assert!(e.to_string().contains("width must be from 1 to 3"), "{e}");
    let e = s.err("execute", json!({"document": doc, "command": "search", "params": {"query": ""}}));
    assert!(e.to_string().contains("search needs `query`"), "{e}");
    let e = s.err("convert", json!({"inputs": [1, 2], "path": "c.pdf"}));
    assert!(e.to_string().contains("inputs[0]"), "{e}");
    // A folder output keeps an existing file of the same name as OLD_ (it was replaced).
    let sp = s.ok("batch", json!({"document": doc, "commands": [{"command": "split", "params": {"every": 30, "out_dir": "a"}}]}));
    let first = std::fs::read_dir(s.out().join("a")).unwrap().flatten().map(|f| f.file_name()).next().unwrap();
    std::fs::create_dir_all(s.out().join("b")).unwrap();
    std::fs::write(s.out().join("b").join(&first), b"original").unwrap();
    let sp2 = s.ok("batch", json!({"document": doc, "commands": [{"command": "split", "params": {"every": 30, "out_dir": "b"}}]}));
    assert_eq!(std::fs::read(s.out().join("b").join(format!("OLD_{}", first.to_string_lossy()))).unwrap(), b"original", "{sp} {sp2}");
    assert!(!sp2.to_string().contains(".pdfcraft-writing-"), "the answer names the files where they are: {sp2}");
    // A page file this server wrote is written again in place, and the answer says so.
    s.ok("render", json!({"document": doc, "pages": "1", "out_dir": "pv"}));
    let again = s.ok("render", json!({"document": doc, "pages": "1", "out_dir": "pv"}));
    assert!(again["files_replaced"].is_array(), "{again}");
    // The control tools and search take no continue_from.
    let tools = s.request("tools/list", json!({}));
    for t in tools.pointer("/result/tools").and_then(Value::as_array).unwrap() {
        let name = t["name"].as_str().unwrap();
        if ["job_status", "cancel", "server_status"].contains(&name) {
            assert!(t["inputSchema"]["properties"].get("continue_from").is_none(), "{name} takes continue_from");
        }
    }
}

/// (item 29.9, S9) Every answer says what the call did to the open documents: opened (with its file), closed, saved, changed, and
/// the active document when it moved; a read, a search and a failed batch touch nothing.
#[test]
fn every_answer_says_what_it_did_to_the_documents() {
    let mut s = Server::start(&[]);
    let d = s.ok("new", json!({"pages": 2}));
    let h = d["document"].as_str().unwrap().to_string();
    assert_eq!(d["documents_touched"], json!({"opened": [{"document": h, "path": null}], "active": h}), "{d}");
    let r = s.ok("execute", json!({"command": "add_text", "params": {"page": 1, "text": "Hello", "at": [72, 72]}}));
    assert_eq!(r["documents_touched"], json!({"changed": [h]}), "{r}");
    assert!(s.ok("export_markdown", json!({"format": "text"})).get("documents_touched").is_none());
    assert!(s.ok("execute", json!({"command": "search", "params": {"query": "Hello"}})).get("documents_touched").is_none());
    let e = s.err("batch", json!({"commands": [{"command": "add_text", "params": {"page": 1, "text": "x", "at": [9, 9]}}, {"command": "rotate", "params": {"degrees": 45}}]}));
    assert!(e.get("documents_touched").is_none(), "a batch put back touched nothing: {e}");
    let sv = s.ok("save", json!({"path": "t.pdf"}));
    let saved = &sv["documents_touched"]["saved"];
    assert!(saved[0]["document"] == h.as_str() && saved[0]["path"].as_str().is_some_and(|p| p.ends_with("t.pdf")), "{sv}");
    let c = s.ok("convert", json!({"markdown": "# Two", "path": "two.pdf"}));
    let h2 = c["document"].as_str().unwrap().to_string();
    let t = &c["documents_touched"];
    assert!(
        t["opened"][0]["document"] == h2.as_str()
            && t["opened"][0]["path"].as_str().is_some_and(|p| p.ends_with("two.pdf"))
            && t["active"] == h2.as_str(),
        "{c}"
    );
    let cl = s.ok("close", json!({"document": h2}));
    assert_eq!(cl["documents_touched"], json!({"closed": [h2], "active": h}), "{cl}");
    let e = s.err("save", json!({"path": "t.docx"}));
    assert!(e["reason"].as_str().unwrap().contains("save writes PDF"), "{e}");
}
