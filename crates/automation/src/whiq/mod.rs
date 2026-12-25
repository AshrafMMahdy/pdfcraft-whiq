//! The White Hat IQ craft-engine server (`pdfcraft-cli mcp` in this fork): MCP over stdio with the
//! "no dead stops" contract the platform's supervisor expects from its craft engines
//! (CONTRACT-PARITY.md in the WordCraft, GridCraft and DeckCraft forks; WHIQ-CHANGES.md here).
//!
//! - One worker thread owns the [`Automation`] session and runs one call at a time; the stdio
//!   loop reads requests on its own thread and never waits on it. `server_status`, `job_status`,
//!   and `cancel` are answered at once, even mid-call.
//! - A call arriving while another runs waits at most `--busy-after-ms` (300), then answers
//!   `busy` with `retry_after_ms`, `running` and the running job's id.
//! - A call still running after `--job-after-ms` (15000) answers `{job_id, status: "running"}` and
//!   carries on; `job_status` reports its progress and keeps its result. `async: true` on any tool,
//!   or opening a file of `--open-job-mb` (20) or more, is a job at once.
//! - Unsaved work is never lost: checkpoints every `--checkpoint-edits` edits or
//!   `--checkpoint-secs` seconds, and on `evict`, idle (`--idle-evict-secs`), memory
//!   (`--max-memory-mb`, after a call, never during one), hang-up and SIGTERM every dirty
//!   document is written to `<name>.recovered-<stamp>.pdf` in the write root. The timer, SIGTERM
//!   and hang-up save from the documents the worker last published ([`recovery`]), so a long
//!   call (OCR, a big save) does not hold them up; `ocr` publishes after every page.
//! - A panic (a bug) fails the call, puts back the batch it was applying and releases only the
//!   documents it opened or changed, auto-saved; the others stay open.
//! - Errors are results: `isError`, `structuredContent.error = {code, reason, next_step, …}` with
//!   one of eighteen codes; protocol errors carry the same object in `error.data`.

pub mod answer_cap;
pub mod contract;
mod convert;
pub mod defs;
mod edit;
mod engine;
mod preview;
mod read;
mod recovery;

use std::collections::BTreeMap;
use std::io::{BufRead, Write};
use std::path::PathBuf;
use std::sync::atomic::Ordering;
use std::sync::mpsc;
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use base64::Engine as _;
use serde_json::{Map, Value, json};

use crate::Automation;
use contract::{WhiqError, closest, code, normalize_args, trim_result};
use engine::{Ctx, Engine, Reply};
use recovery::Recovery;

/// The server's flags (`pdfcraft-cli mcp --help` names them).
#[derive(Clone, Debug)]
pub struct Settings {
    pub author: Option<String>,
    pub busy_after_ms: u64,
    pub job_after_ms: u64,
    pub open_job_bytes: u64,
    pub idle_evict_secs: Option<u64>,
    pub max_memory_mb: Option<u64>,
    pub checkpoint_edits: u32,
    pub checkpoint_secs: u64,
    pub no_old_copies: bool,
    pub read_root: Option<PathBuf>,
    pub write_root: Option<PathBuf>,
    pub test_hooks: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            author: None,
            // AGREED LIMIT (owner, 2026-11-28): 300 ms — a call arriving while another runs waits this long, then answers `busy` with a retry time — why: item
            // 26 rule 5, "Timers, memory, and safety - agreed" — arbitrary by agreement.
            busy_after_ms: 300,
            // AGREED LIMIT (owner, 2026-11-28): 15 s — a call still running then answers its job id and goes on as a job — why: item 26 rule 5 — arbitrary by
            // agreement; the answer says it is a job.
            job_after_ms: 15_000,
            // AGREED LIMIT (owner, 2026-11-28): a file of 20 MB or more opens as a job at once — why: item 26 rule 7, "agreed as long as it is visible" (the answer
            // is a job id and says why) — arbitrary by agreement.
            open_job_bytes: 20 * 1024 * 1024,
            idle_evict_secs: None,
            max_memory_mb: None,
            // AGREED LIMIT (owner, 2026-11-28): every 20 edits or 60 s of unsaved work it is written to its recovered file (server_status lists them) — why: item
            // 26 rule 5 — arbitrary by agreement.
            checkpoint_edits: 20,
            checkpoint_secs: 60,
            no_old_copies: false,
            read_root: None,
            write_root: None,
            test_hooks: std::env::var("PDFCRAFT_MCP_TEST_HOOKS").is_ok_and(|v| v == "1"),
        }
    }
}

pub const PROTOCOL_VERSIONS: &[&str] = &["2025-06-18", "2025-03-26", "2024-11-05"];

const INSTRUCTIONS: &str = "PdfCraft is the platform's PDF engine. The tools: open {path} / new / convert make a document active and \
answer its `document` handle — pass it as `document` to act on that document while others are open (default: the active one); save \
writes it as PDF (in place, or to a path the document is on after); close frees one. inspect gives its properties, or with kind the \
full list of its comments, fields, bookmarks, images, links, attachments, fonts, layers or pages; export_markdown reads its text \
(headings, Markdown tables; a scanned page is named for the platform's OCR tool); render draws pages (SVG with a selectable text layer, or PNG to look at); convert \
makes one PDF from PDFs, images, HTML, Markdown and text. Every change is a command, run with execute or many in one call with batch \
(all or nothing unless keepGoing): rotate, delete_pages, move_pages, extract_pages, split, insert_file, crop, fill_form, annotate, \
redact, watermark, header_footer, add_text, add_image, set_metadata, bookmark, label_pages, flatten, protect, attach, undo, search \
(positions of a phrase), ocr (a searchable text layer for scanned pages) — list_commands names them all with their parameters. Paths \
are inside the read and write roots (relative names are looked up there); a write never replaces an existing file silently: it \
becomes OLD_<name> (overwrite: true replaces it). Answers: a failure says what to do next (`next_step`); `busy` means retry after \
`retry_after_ms`; a long call answers with a `job_id` to poll with job_status (cancel stops it); server_status always answers. A \
long answer is paged (`continue_from`) or kept whole in a file it names. `documents_touched` in an answer says which documents the \
call opened, closed, saved or changed.";

struct Job {
    tool: String,
    started: Instant,
    finished: Option<Instant>,
    status: &'static str,
    /// The `tools/call` result of a finished call.
    result: Option<Value>,
    handed_off: bool,
    ctx: Ctx,
}

struct State {
    running: Option<u64>,
    jobs: BTreeMap<u64, Job>,
    next: u64,
    calls: u64,
    busy_replies: u64,
    last_activity: Instant,
    snapshot: Value,
    shutting_down: bool,
    /// The worker has scanned the write root and published its first status.
    ready: bool,
    /// Calls waiting for the worker, in the order they arrived: they run in that order.
    queue: std::collections::VecDeque<u64>,
    next_ticket: u64,
}

struct Shared {
    state: Mutex<State>,
    cv: Condvar,
    out: Mutex<Box<dyn Write + Send>>,
    /// Writing an answer failed (stdout closed or full): the server stops with an error.
    out_failed: std::sync::atomic::AtomicBool,
    settings: Arc<Settings>,
    started: Instant,
    /// The documents as the worker last published them, for the threads that save without it.
    recovery: Arc<Recovery>,
}

enum Work {
    Call { job: u64, name: String, args: Map<String, Value>, ctx: Ctx, warnings: Vec<String> },
    Evict(String),
    Shutdown(String),
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

impl Shared {
    fn send(&self, v: &Value) {
        let mut out = lock(&self.out);
        if writeln!(out, "{v}").and_then(|()| out.flush()).is_err() {
            self.out_failed.store(true, Ordering::SeqCst);
        }
    }

    fn reply(&self, id: &Value, result: Value) {
        self.send(&json!({"jsonrpc": "2.0", "id": id, "result": held(result, self.settings.write_root.as_deref())}));
    }

    /// A protocol error, held to the answer rule too (item 26 blind review: an unknown method of 300 KB was echoed twice, 600,283
    /// characters): `data` is cut by structure and saved whole, and the message is short when the whole would pass the rule.
    fn send_error(&self, id: &Value, rpc_code: i64, e: WhiqError) {
        let dir = self.settings.write_root.as_deref();
        let data = answer_cap::cap(e.object(), "answer", dir, "");
        let text = e.text(&[]);
        let message = if answer_cap::answer_chars(&json!(text)) + answer_cap::answer_chars(&data) <= answer_cap::MAX_ANSWER_CHARS {
            text
        } else {
            format!("[{}] the message is in `data`, held to the answer rule", e.code)
        };
        self.send(&json!({"jsonrpc": "2.0", "id": id, "error": {"code": rpc_code, "message": message, "data": data}}));
    }
}

fn job_name(n: u64) -> String {
    format!("job-{n}")
}

fn parse_job(v: &Value) -> Option<u64> {
    match v {
        Value::Number(n) => n.as_u64(),
        Value::String(s) => {
            let t = s.trim().to_ascii_lowercase();
            let t = t.strip_prefix("job").unwrap_or(&t).trim_start_matches(['-', '_', ' ']);
            t.parse().ok()
        }
        _ => None,
    }
}

fn retry_after(elapsed_ms: u64) -> u64 {
    // AGREED LIMIT (owner, 2026-11-28): a quarter of the time the call has run, from 500 ms to 5 s — the retry time a busy answer gives — why: item 26 rule 5 —
    // arbitrary by agreement.
    (elapsed_ms / 4).clamp(500, 5000)
}

fn rss_bytes() -> Option<u64> {
    memory_stats::memory_stats().map(|m| m.physical_mem as u64)
}

fn committed_bytes() -> Option<u64> {
    memory_stats::memory_stats().map(|m| m.virtual_mem as u64)
}

fn memory_source() -> &'static str {
    if cfg!(target_os = "linux") {
        "linux /proc/self"
    } else if cfg!(windows) {
        "windows GetProcessMemoryInfo"
    } else if cfg!(target_os = "macos") {
        "macos task_info"
    } else {
        "os"
    }
}

/// WHIQ (item 26, rule 2: the platform's answer rule, the same in every engine we own): every answer — a tool's, a job's, the status, an
/// error — leaves here within 131,072 characters: the lists added last (warnings, recovered files) show 25 with their total and the
/// file, and an answer over the rule is cut by structure and saved whole (`result_truncated`). Pictures are their own blocks, outside it.
fn held(mut result: Value, dir: Option<&std::path::Path>) -> Value {
    let Some(sc) = result.get_mut("structuredContent").map(Value::take) else { return result };
    let mut sc = sc;
    let first = sc.to_string();
    for k in ["warnings", "recovered_files", "previous_files_renamed"] {
        if sc.get(k).and_then(Value::as_array).is_some_and(|a| a.len() > answer_cap::LISTED)
            && let Value::Object(cut) = answer_cap::listed(json!({ k: sc[k].take() }), "answer", dir)
        {
            for (kk, vv) in cut {
                sc[kk] = vv;
            }
        }
    }
    let sc = answer_cap::cap(sc, "answer", dir, "");
    // (item 26 blind review: the text block is held too — it was rewritten only when the cut changed the structured answer, so a
    // listed warnings list left 309,198 characters of warnings in the text)
    if let Some(t) = result.pointer_mut("/content/0/text")
        && (sc.to_string() != first || t.as_str().is_some_and(|s| s.encode_utf16().count() > answer_cap::MAX_ANSWER_CHARS))
    {
        *t = json!(sc.to_string());
    }
    result["structuredContent"] = sc;
    result
}

/// A successful `tools/call` result: the JSON as text and `structuredContent`, images after it.
fn ok_result(v: &Value, images: &[Vec<u8>]) -> Value {
    let mut content = vec![json!({"type": "text", "text": v.to_string()})];
    for png in images {
        content.push(json!({"type": "image", "data": base64::engine::general_purpose::STANDARD.encode(png), "mimeType": "image/png"}));
    }
    json!({"content": content, "structuredContent": v})
}

fn progress_fields(j: &Job) -> Value {
    let p = lock(&j.ctx.progress).clone();
    let done = j.status != "running";
    let frac = if done {
        1.0
    } else if p.total > 0 {
        (p.done as f64 / p.total as f64).min(0.99)
    } else {
        0.0
    };
    let mut steps = json!({"done": p.done, "total": p.total});
    if !p.unit.is_empty() {
        steps["unit"] = json!(p.unit);
    }
    json!({"progress": frac, "stage": if p.stage.is_empty() { j.tool.clone() } else { p.stage.clone() }, "steps": steps, "stages": p.stages})
}

fn job_summary(id: u64, j: &Job) -> Value {
    let elapsed = j.finished.unwrap_or_else(Instant::now).duration_since(j.started).as_millis() as u64;
    let mut v = json!({"job_id": job_name(id), "tool": j.tool, "status": j.status, "elapsed_ms": elapsed});
    if let (Some(o), Some(p)) = (v.as_object_mut(), progress_fields(j).as_object()) {
        for (k, x) in p {
            o.insert(k.clone(), x.clone());
        }
    }
    v
}

/// Serve until `input` ends. `make` builds the automation session on the worker thread.
pub fn serve(
    make: impl FnOnce() -> Automation + Send + 'static,
    settings: Settings,
    input: impl BufRead,
    output: impl Write + Send + 'static,
) -> std::io::Result<()> {
    let settings = Arc::new(settings);
    let shared = Arc::new(Shared {
        state: Mutex::new(State {
            running: None,
            jobs: BTreeMap::new(),
            next: 1,
            calls: 0,
            busy_replies: 0,
            last_activity: Instant::now(),
            snapshot: json!({"documents": [], "checkpoints": {}, "evicted": [], "recovered_files": []}),
            shutting_down: false,
            ready: false,
            queue: std::collections::VecDeque::new(),
            next_ticket: 1,
        }),
        cv: Condvar::new(),
        out: Mutex::new(Box::new(output)),
        out_failed: std::sync::atomic::AtomicBool::new(false),
        settings: settings.clone(),
        started: Instant::now(),
        recovery: Recovery::new(),
    });
    let (tx, rx) = mpsc::channel::<Work>();
    let worker = {
        let shared = shared.clone();
        let settings = settings.clone();
        std::thread::Builder::new().name("pdfcraft-whiq-worker".into()).spawn(move || worker_loop(make(), settings, &shared, &rx))?
    };
    // Requests are read once the worker has looked for recovered files (server_status names them).
    {
        let mut st = lock(&shared.state);
        while !st.ready {
            st = shared.cv.wait_timeout(st, Duration::from_millis(50)).map_or_else(|e| e.into_inner().0, |r| r.0);
        }
    }
    // SIGTERM / SIGINT / SIGHUP (Ctrl-C, Ctrl-Break, console close on Windows): unsaved work is
    // auto-saved from the documents last published, here and now (not behind a running call),
    // then the process exits with 143.
    {
        let recovery = shared.recovery.clone();
        let _ = ctrlc::set_handler(move || {
            recovery.save_all("signal");
            std::process::exit(143);
        });
    }
    // Checkpoints by time, during a long call too: `--checkpoint-secs` after unsaved work was
    // published without reaching a recovered file.
    let timer = (settings.checkpoint_secs > 0)
        .then(|| {
            let recovery = shared.recovery.clone();
            let every = Duration::from_secs(settings.checkpoint_secs);
            std::thread::Builder::new().name("pdfcraft-whiq-checkpoint".into()).spawn(move || recovery.run_timer(every)).ok()
        })
        .flatten();
    // Idle eviction.
    if let Some(secs) = settings.idle_evict_secs.filter(|s| *s > 0) {
        let shared = shared.clone();
        let tx = tx.clone();
        let _ = std::thread::Builder::new().name("pdfcraft-whiq-idle".into()).spawn(move || {
            loop {
                std::thread::sleep(Duration::from_secs(1));
                let st = lock(&shared.state);
                if st.shutting_down {
                    return;
                }
                let has_docs = st.snapshot.get("documents").and_then(Value::as_array).is_some_and(|d| !d.is_empty());
                if st.running.is_none() && has_docs && st.last_activity.elapsed().as_secs() >= secs {
                    drop(st);
                    let _ = tx.send(Work::Evict("idle".into()));
                    let mut st = lock(&shared.state);
                    st.last_activity = Instant::now();
                }
            }
        });
    }
    let mut buf = String::new();
    let mut input = input;
    loop {
        buf.clear();
        match input.read_line(&mut buf) {
            Ok(0) => break,
            Ok(_) => {}
            Err(e) if e.kind() == std::io::ErrorKind::InvalidData => {
                shared.send_error(
                    &Value::Null,
                    -32700,
                    WhiqError::new(code::INVALID_REQUEST, "the line is not UTF-8", "send JSON-RPC 2.0 requests, one per line"),
                );
                continue;
            }
            Err(e) => return Err(e),
        }
        let line = buf.trim();
        if line.is_empty() {
            continue;
        }
        let msg: Value = match serde_json::from_str(line) {
            Ok(v) => v,
            Err(e) => {
                shared.send_error(
                    &Value::Null,
                    -32700,
                    WhiqError::new(code::INVALID_REQUEST, format!("the line is not JSON: {e}"), "send JSON-RPC 2.0 requests, one per line"),
                );
                continue;
            }
        };
        handle_message(&shared, &tx, msg);
        if shared.out_failed.load(Ordering::SeqCst) {
            break;
        }
    }
    // Hang-up: the calls that arrived before it are served, then unsaved work is auto-saved and
    // the worker stops. While a call still runs, the work published so far is auto-saved at once
    // (a kill while waiting loses nothing); the worker writes the final state over it.
    {
        let mut st = lock(&shared.state);
        if st.running.is_some() || !st.queue.is_empty() {
            drop(st);
            shared.recovery.save_all("disconnect");
            st = lock(&shared.state);
        }
        while st.running.is_some() || !st.queue.is_empty() {
            st = shared.cv.wait_timeout(st, Duration::from_millis(200)).map_or_else(|e| e.into_inner().0, |r| r.0);
        }
        st.shutting_down = true;
    }
    let _ = tx.send(Work::Shutdown("disconnect".into()));
    let _ = worker.join();
    shared.recovery.stop();
    if let Some(t) = timer {
        let _ = t.join();
    }
    if shared.out_failed.load(Ordering::SeqCst) {
        return Err(std::io::Error::other("an answer could not be written to stdout"));
    }
    Ok(())
}

fn handle_message(shared: &Arc<Shared>, tx: &mpsc::Sender<Work>, msg: Value) {
    let id = msg.get("id").cloned();
    let method = msg.get("method").and_then(Value::as_str).unwrap_or("");
    let Some(id) = id else {
        // A notification: nothing to answer. `notifications/cancelled` lets the call carry on as a
        // job (its answer kept for job_status); `cancel` is what stops work.
        return;
    };
    match method {
        "initialize" => {
            let asked = msg.pointer("/params/protocolVersion").and_then(Value::as_str).unwrap_or(PROTOCOL_VERSIONS[0]);
            let version = PROTOCOL_VERSIONS.iter().find(|v| **v == asked).copied().unwrap_or(PROTOCOL_VERSIONS[0]);
            let recovered = lock(&shared.state).snapshot.get("recovered_files").cloned().unwrap_or(json!([]));
            let mut instructions = INSTRUCTIONS.to_string();
            if recovered.as_array().is_some_and(|a| !a.is_empty()) {
                instructions.push_str(&format!(" Recovered files from an earlier process: {recovered}."));
            }
            shared.reply(
                &id,
                json!({"protocolVersion": version, "capabilities": {"tools": {"listChanged": false}}, "serverInfo": {"name": "pdfcraft", "version": env!("CARGO_PKG_VERSION")}, "instructions": instructions}),
            );
        }
        "ping" => shared.reply(&id, json!({})),
        "tools/list" => shared.reply(&id, json!({"tools": defs::definitions()})),
        "resources/list" => shared.reply(&id, json!({"resources": []})),
        "resources/templates/list" => shared.reply(&id, json!({"resourceTemplates": []})),
        "prompts/list" => shared.reply(&id, json!({"prompts": []})),
        "tools/call" => {
            let params = msg.get("params").cloned().unwrap_or(Value::Null);
            let Some(raw) = params.get("name").and_then(Value::as_str) else {
                shared.send_error(&id, -32602, WhiqError::new(code::INVALID_REQUEST, "tools/call needs a name", "send params {name, arguments}"));
                return;
            };
            let token = params.pointer("/_meta/progressToken").cloned();
            let args = match params.get("arguments") {
                None | Some(Value::Null) => Map::new(),
                Some(Value::Object(o)) => o.clone(),
                Some(other) => {
                    shared.reply(
                        &id,
                        WhiqError::invalid(format!("arguments must be an object, not {other}"), "pass arguments as a JSON object").result(&[]),
                    );
                    return;
                }
            };
            call(shared, tx, id, raw, args, token);
        }
        other => shared.send_error(
            &id,
            -32601,
            WhiqError::new(code::INVALID_REQUEST, format!("unknown method {other:?}"), "use initialize, ping, tools/list or tools/call"),
        ),
    }
}

fn call(shared: &Arc<Shared>, tx: &mpsc::Sender<Work>, id: Value, raw: &str, args: Map<String, Value>, token: Option<Value>) {
    let names = defs::names();
    // (item 64, rule A: a tool by its exact name; another spelling or a short alias was read as a tool)
    let name = if names.iter().any(|n| n == raw) || (shared.settings.test_hooks && raw == "__sleep") {
        raw.to_string()
    } else {
        let near = closest(raw, names.iter().map(String::as_str), contract::CLOSEST);
        shared.reply(
            &id,
            WhiqError::new(code::NOT_FOUND, format!("no tool named {raw:?}"), "tools/list names every tool").with("closest", json!(near)).result(&[]),
        );
        return;
    };
    // Test hooks (`__…` arguments) pass the schema only with PDFCRAFT_MCP_TEST_HOOKS=1.
    let hooks: Vec<(String, Value)> = if shared.settings.test_hooks {
        args.iter().filter(|(k, _)| k.starts_with("__")).map(|(k, v)| (k.clone(), v.clone())).collect()
    } else {
        Vec::new()
    };
    let args: Map<String, Value> = args.into_iter().filter(|(k, _)| !hooks.iter().any(|(h, _)| h == k)).collect();
    let (mut args, warnings) = match defs::find(&name) {
        Some(def) => match normalize_args(def.get("inputSchema").unwrap_or(&Value::Null), &args) {
            Ok(fit) => fit,
            Err((reason, next)) => return shared.reply(&id, WhiqError::new(code::INVALID_ARGUMENT, format!("{name}: {reason}"), next).result(&[])),
        },
        None => (args, Vec::new()),
    };
    // (item 26, rule 1: a wrong input is refused in words before anything runs)
    if let Some(def) = defs::find(&name)
        && let Err(m) = contract::check_arguments(&name, def.get("inputSchema").unwrap_or(&Value::Null), &args)
    {
        return shared.reply(
            &id,
            WhiqError::new(code::INVALID_ARGUMENT, m, "send the argument as the tool's schema (tools/list) describes it").result(&warnings),
        );
    }
    args.extend(hooks);
    lock(&shared.state).calls += 1;
    match name.as_str() {
        "server_status" => return shared.reply(&id, with_warnings(ok_result(&server_status(shared), &[]), &warnings)),
        "job_status" => return shared.reply(&id, job_status(shared, args.get("job_id"))),
        "cancel" => return shared.reply(&id, cancel(shared, args.get("job_id"))),
        _ => {}
    }
    // A ticket in arrival order: pipelined calls run in the order they were sent.
    let ticket = {
        let mut st = lock(&shared.state);
        let t = st.next_ticket;
        st.next_ticket += 1;
        st.queue.push_back(t);
        t
    };
    let shared = shared.clone();
    let tx = tx.clone();
    let spawned = {
        let shared = shared.clone();
        let id = id.clone();
        std::thread::Builder::new()
            .name("pdfcraft-whiq-call".into())
            .spawn(move || run_call(&shared, &tx, CallReq { id, ticket, name, args, warnings, token }))
    };
    if spawned.is_err() {
        lock(&shared.state).queue.retain(|t| *t != ticket);
        shared.cv.notify_all();
        shared.reply(&id, WhiqError::new(code::INTERNAL, "no thread could be started for the call", "retry the call").result(&[]));
    }
}

fn with_warnings(mut r: Value, warnings: &[String]) -> Value {
    if !warnings.is_empty() {
        if let Some(sc) = r.get_mut("structuredContent").and_then(Value::as_object_mut) {
            sc.insert("warnings".into(), json!(warnings));
        }
        if let Some(t) = r.pointer_mut("/content/0/text")
            && let Some(s) = t.as_str()
        {
            *t = json!(format!("{s}\nwarnings: {}", warnings.join("; ")));
        }
    }
    r
}

/// `p` as a path inside the read or write root, by name (no `..`, nothing looked up on disk), or
/// `None`: only such a file is measured before the worker resolves it properly.
fn resolve_inside_roots(settings: &Settings, p: &str) -> Option<PathBuf> {
    let path = std::path::Path::new(p);
    if path.components().any(|c| matches!(c, std::path::Component::ParentDir)) {
        return None;
    }
    let roots = [&settings.read_root, &settings.write_root];
    if path.is_absolute() {
        return roots.into_iter().flatten().any(|r| path.starts_with(r)).then(|| path.to_path_buf());
    }
    settings.read_root.as_ref().map(|r| r.join(path))
}

fn starts_as_job(settings: &Settings, name: &str, args: &Map<String, Value>) -> bool {
    if args.get("async").and_then(Value::as_bool) == Some(true) {
        return true;
    }
    if matches!(name, "open" | "export_markdown" | "render" | "inspect")
        && let Some(full) = args.get("path").and_then(Value::as_str).and_then(|p| resolve_inside_roots(settings, p))
        && std::fs::metadata(&full).is_ok_and(|m| m.len() >= settings.open_job_bytes)
    {
        return true;
    }
    false
}

/// A `tools/call` on its way to the worker.
struct CallReq {
    id: Value,
    ticket: u64,
    name: String,
    args: Map<String, Value>,
    warnings: Vec<String>,
    token: Option<Value>,
}

fn run_call(shared: &Arc<Shared>, tx: &mpsc::Sender<Work>, req: CallReq) {
    let CallReq { id, ticket, name, args, warnings, token } = req;
    let id = &id;
    let ctx = Ctx::new();
    let job = {
        let mut st = lock(&shared.state);
        let deadline = Instant::now() + Duration::from_millis(shared.settings.busy_after_ms);
        while st.running.is_some() || st.queue.front() != Some(&ticket) || st.shutting_down {
            let now = Instant::now();
            if now >= deadline || st.shutting_down {
                st.busy_replies += 1;
                st.queue.retain(|t| *t != ticket);
                shared.cv.notify_all();
                let running = st.running.and_then(|r| st.jobs.get(&r).map(|j| (r, j)));
                let (elapsed, detail) = running.map_or((0, Value::Null), |(r, j)| {
                    (
                        j.started.elapsed().as_millis() as u64,
                        json!({"job_id": job_name(r), "tool": j.tool, "elapsed_ms": j.started.elapsed().as_millis() as u64}),
                    )
                });
                let mut e = WhiqError::new(
                    code::BUSY,
                    if st.shutting_down {
                        "the server is shutting down".to_string()
                    } else {
                        format!("another call is running ({})", detail.get("tool").and_then(Value::as_str).unwrap_or("?"))
                    },
                    "retry the same call after retry_after_ms; job_status shows the running call",
                )
                .with("retry_after_ms", retry_after(elapsed))
                .with("running", detail.clone());
                if let Some(j) = detail.get("job_id") {
                    e = e.with("job_id", j.clone());
                }
                drop(st);
                shared.reply(id, e.result(&warnings));
                return;
            }
            st = shared.cv.wait_timeout(st, deadline - now).map_or_else(|e| e.into_inner().0, |r| r.0);
        }
        st.queue.pop_front();
        let job = st.next;
        st.next += 1;
        st.running = Some(job);
        st.last_activity = Instant::now();
        st.jobs.insert(
            job,
            Job { tool: name.clone(), started: Instant::now(), finished: None, status: "running", result: None, handed_off: false, ctx: ctx.clone() },
        );
        // Finished jobs nobody asked about are kept (job_status), but not forever.
        // AGREED LIMIT (owner, 2026-11-28): 500 jobs kept — an older finished one is forgotten, and job_status says so — why: item 26 rule 5 — arbitrary by agreement.
        while st.jobs.len() > 500 {
            let Some(oldest) = st.jobs.iter().find(|(_, j)| j.status != "running").map(|(k, _)| *k) else { break };
            st.jobs.remove(&oldest);
        }
        job
    };
    let as_job = starts_as_job(&shared.settings, &name, &args);
    if tx.send(Work::Call { job, name: name.clone(), args, ctx, warnings: warnings.clone() }).is_err() {
        let mut st = lock(&shared.state);
        st.running = None;
        st.jobs.remove(&job);
        drop(st);
        shared.cv.notify_all();
        shared.reply(
            id,
            WhiqError::new(code::INTERNAL, "the engine's worker has stopped", "the platform restarts the engine; call again").result(&warnings),
        );
        return;
    }
    let started = Instant::now();
    let job_after = Duration::from_millis(shared.settings.job_after_ms);
    let mut beats = 0u64;
    let mut st = lock(&shared.state);
    loop {
        if let Some(j) = st.jobs.get_mut(&job)
            && j.status != "running"
        {
            // (item 26, B26: a finished job with no stored result is said as a fault, never an empty success)
            let result = j.result.take().unwrap_or_else(|| {
                WhiqError::new(code::INTERNAL, "the job finished without a result", "call the tool again; this is a fault of the engine").result(&[])
            });
            st.jobs.remove(&job);
            drop(st);
            // (the warnings are in the result already: put in before the page was cut — item 26 blind review)
            shared.reply(id, result);
            return;
        }
        if as_job || started.elapsed() >= job_after {
            let Some(j) = st.jobs.get_mut(&job) else { return };
            j.handed_off = true;
            let elapsed = j.started.elapsed().as_millis() as u64;
            let mut v = json!({
                "job_id": job_name(job), "status": "running", "tool": name, "elapsed_ms": elapsed, "retry_after_ms": retry_after(elapsed),
                "next_step": format!("the call carries on as {}: call job_status with job_id {} after retry_after_ms for its progress and result", job_name(job), job_name(job)),
            });
            if let (Some(o), Some(p)) = (v.as_object_mut(), progress_fields(j).as_object()) {
                for (k, x) in p {
                    o.insert(k.clone(), x.clone());
                }
            }
            drop(st);
            shared.reply(id, with_warnings(ok_result(&v, &[]), &warnings));
            return;
        }
        let wait = Duration::from_millis(250).min(job_after.saturating_sub(started.elapsed()));
        st = shared.cv.wait_timeout(st, wait).map_or_else(|e| e.into_inner().0, |r| r.0);
        if let Some(tok) = &token
            && started.elapsed().as_secs() > beats
        {
            beats = started.elapsed().as_secs();
            if let Some(j) = st.jobs.get(&job) {
                let p = lock(&j.ctx.progress).clone();
                let progress = p.done.max(beats);
                let mut params = json!({"progressToken": tok, "progress": progress, "message": progress_message(&p, &name, beats)});
                if p.total > 0 && p.done >= beats {
                    params["total"] = json!(p.total);
                }
                shared.send(&json!({"jsonrpc": "2.0", "method": "notifications/progress", "params": params}));
            }
        }
    }
}

/// A progress notification's text: `"recognising text: 3 of 10 pages done (12 s)"` for a stage
/// that counts its steps, else `"<stage> (12 s)"`.
fn progress_message(p: &engine::Progress, tool: &str, secs: u64) -> String {
    let stage = if p.stage.is_empty() { tool } else { p.stage.as_str() };
    if p.unit.is_empty() || p.total == 0 {
        format!("{stage} ({secs} s)")
    } else {
        format!("{stage}: {} of {} {} done ({secs} s)", p.done, p.total, p.unit)
    }
}

fn job_status(shared: &Shared, id: Option<&Value>) -> Value {
    let st = lock(&shared.state);
    let Some(v) = id.filter(|v| !v.is_null()) else {
        let jobs: Vec<Value> = st.jobs.iter().map(|(k, j)| job_summary(*k, j)).collect();
        return ok_result(&json!({"jobs": jobs}), &[]);
    };
    let Some(n) = parse_job(v).filter(|n| st.jobs.contains_key(n)) else {
        let ids: Vec<String> = st.jobs.keys().map(|k| job_name(*k)).collect();
        return WhiqError::new(
            code::NOT_FOUND,
            format!("no job {v} (a finished job is forgotten once 500 newer ones have run)"),
            "job_status without job_id lists the jobs of this process",
        )
        .with("closest", json!(ids.iter().rev().take(contract::CLOSEST).collect::<Vec<_>>()))
        .result(&[]);
    };
    let Some(j) = st.jobs.get(&n) else { return ok_result(&json!({}), &[]) };
    let mut s = job_summary(n, j);
    let mut images: Vec<Vec<u8>> = Vec::new();
    match j.status {
        "running" => {
            let elapsed = j.started.elapsed().as_millis() as u64;
            s["retry_after_ms"] = json!(retry_after(elapsed));
            s["next_step"] = json!("still running: call job_status again after retry_after_ms (cancel stops it)");
        }
        status => {
            let r = j.result.clone().unwrap_or(Value::Null);
            let sc = r.get("structuredContent").cloned().unwrap_or(Value::Null);
            if r.get("isError").and_then(Value::as_bool) == Some(true) {
                s["error"] = sc.get("error").cloned().unwrap_or(sc);
                // A cancelled call says itself what was kept (an ocr keeps the pages it read).
                s["next_step"] = if status == "cancelled" { s["error"]["next_step"].clone() } else { json!("read error.next_step") };
            } else {
                s["result"] = sc;
                s["next_step"] = json!("done: the result is here");
                if let Some(content) = r.get("content").and_then(Value::as_array) {
                    for c in content.iter().filter(|c| c.get("type").and_then(Value::as_str) == Some("image")) {
                        if let Some(d) = c.get("data").and_then(Value::as_str)
                            && let Ok(png) = base64::engine::general_purpose::STANDARD.decode(d)
                        {
                            images.push(png);
                        }
                    }
                }
            }
        }
    }
    ok_result(&s, &images)
}

fn cancel(shared: &Shared, id: Option<&Value>) -> Value {
    let st = lock(&shared.state);
    let target = match id.filter(|v| !v.is_null()) {
        Some(v) => match parse_job(v).filter(|n| st.jobs.contains_key(n)) {
            Some(n) => Some(n),
            None => {
                return WhiqError::new(
                    code::NOT_FOUND,
                    format!("no job {v} (a finished job is forgotten once 500 newer ones have run)"),
                    "job_status without job_id lists the jobs of this process",
                )
                .result(&[]);
            }
        },
        None => st.running,
    };
    let Some(n) = target else {
        return ok_result(&json!({"cancelled": false, "status": "not_running", "next_step": "nothing is running"}), &[]);
    };
    let Some(j) = st.jobs.get(&n) else { return ok_result(&json!({"cancelled": false, "status": "not_running"}), &[]) };
    if j.status != "running" {
        return ok_result(
            &json!({"cancelled": false, "status": j.status, "job_id": job_name(n), "tool": j.tool, "next_step": "the job had already finished: job_status has its answer"}),
            &[],
        );
    }
    j.ctx.cancel.store(true, Ordering::SeqCst);
    ok_result(
        &json!({"cancelled": true, "status": "cancelling", "job_id": job_name(n), "tool": j.tool, "retry_after_ms": 200,
                "next_step": "the call stops at its next step (an edit batch leaves the document as it was before it; ocr keeps the pages it read; read answers the pages it read with continue_from); job_status shows when and what was kept"}),
        &[],
    )
}

fn server_status(shared: &Shared) -> Value {
    let s = &shared.settings;
    let st = lock(&shared.state);
    let current = st.running.and_then(|r| st.jobs.get(&r).map(|j| job_summary(r, j)));
    let jobs: Vec<Value> = st.jobs.iter().filter(|(_, j)| j.handed_off || j.status == "running").map(|(k, j)| job_summary(*k, j)).collect();
    let snap = st.snapshot.clone();
    let (calls, busy, idle) = (st.calls, st.busy_replies, st.last_activity.elapsed().as_millis() as u64);
    drop(st);
    let faces = pdfcraft_fonts::CRAFT_FONTS.len();
    let mut families: Vec<&str> = pdfcraft_fonts::CRAFT_FONTS.iter().map(|f| f.family).collect();
    families.dedup();
    json!({
        "server": "pdfcraft",
        "version": env!("CARGO_PKG_VERSION"),
        "protocol": PROTOCOL_VERSIONS[0],
        "pid": std::process::id(),
        "uptime_ms": shared.started.elapsed().as_millis() as u64,
        "backend": "headless",
        "author": s.author,
        "memory": {"rss_bytes": rss_bytes(), "committed_bytes": committed_bytes(), "limit_bytes": s.max_memory_mb.map(|m| m * 1024 * 1024), "measured": rss_bytes().is_some(), "source": memory_source()},
        "fonts": {"source": "craft-fonts", "faces": faces, "families": families, "default": "Helvetica (standard 14)", "arabic": pdfcraft_fonts::document_arabic_font().is_some()},
        "ocr": {"models": pdfcraft_engine::ocr::available(), "languages": pdfcraft_engine::ocr::languages_installed(), "search_dirs": pdfcraft_engine::ocr::Models::search_dirs().iter().map(|d| d.to_string_lossy().into_owned()).collect::<Vec<_>>()},
        "roots": {"read": s.read_root, "write": s.write_root},
        "documents": snap.get("documents").cloned().unwrap_or(json!([])),
        "current_call": current,
        "jobs": jobs,
        "recovered_files": snap.get("recovered_files").cloned().unwrap_or(json!([])),
        "evicted": snap.get("evicted").cloned().unwrap_or(json!([])),
        // Live: the timer writes checkpoints during a call too.
        "checkpoints": engine::checkpoints_value(&shared.recovery, s),
        "idle_ms": idle,
        "calls": calls,
        "busy_replies": busy,
        "limits": {
            "max_answer_chars": answer_cap::MAX_ANSWER_CHARS, "max_memory_mb": s.max_memory_mb,
            // the budget every in-memory limit is a share of, and where it comes from (item 76, review: only the flag was shown)
            "memory_budget_bytes": pdfcraft_cos::memory::budget(), "memory_budget_source": pdfcraft_cos::memory::budget_source(), "busy_after_ms": s.busy_after_ms,
            "job_after_ms": s.job_after_ms, "open_job_bytes": s.open_job_bytes, "idle_evict_secs": s.idle_evict_secs, "old_copies": !s.no_old_copies,
            "checkpoint_edits": s.checkpoint_edits, "checkpoint_secs": s.checkpoint_secs,
        },
    })
}

/// Tools that page their own answers (by pages); every other answer is trimmed here.
const SELF_PAGED: &[&str] = &["export_markdown", "render"];

fn skip_from(mut v: Value, from: usize) -> Value {
    if from == 0 {
        return v;
    }
    let Some(o) = v.as_object_mut() else { return v };
    let key = o.iter().filter_map(|(k, x)| x.as_array().map(|a| (k.clone(), a.len()))).max_by_key(|x| x.1).map(|x| x.0);
    if let Some(k) = key
        && let Some(Value::Array(a)) = o.get_mut(&k)
    {
        let n = from.min(a.len());
        a.drain(..n);
    }
    v
}

/// A search answer cut to the rule continues by its own `next` (item 26 blind review: `next` pointed past every match the engine
/// found, so following it after a cut lost 1,828 of 3,540 matches): `next` is set to the first match not kept — its page, and the
/// matches of that page already answered — and the cut's continue_from is taken out (search has none).
fn search_page(mut v: Value, args: &Map<String, Value>) -> Value {
    if v.get("truncated") != Some(&json!(true)) {
        return v;
    }
    let start = args.get("start_page").and_then(Value::as_u64).unwrap_or(1);
    let skip = args.get("skip").and_then(Value::as_u64).unwrap_or(0);
    let (kept, total) = (v["matches"].as_array().map_or(0, Vec::len), v["total"].as_u64().unwrap_or(0));
    let Some(last) = v["matches"].as_array().and_then(|m| m.last()).and_then(|m| m["page"].as_u64()) else { return v };
    let on_last = v["matches"].as_array().map_or(0, |m| m.iter().filter(|x| x["page"].as_u64() == Some(last)).count() as u64);
    let next_skip = on_last + if last == start { skip } else { 0 };
    if let Some(o) = v.as_object_mut() {
        o.remove("continue_from");
        o.remove("truncated");
        o.insert("complete".into(), json!(false));
        o.insert("next".into(), json!({"start_page": last, "skip": next_skip}));
        o.insert(
            "next_step".into(),
            json!(format!(
                "the answer was cut at {kept} of the {total} matches found to stay within the answer rule: run search again with start_page: {last} and skip: {next_skip} (next) for the rest"
            )),
        );
    }
    v
}

fn worker_loop(auto: Automation, settings: Arc<Settings>, shared: &Shared, rx: &mpsc::Receiver<Work>) {
    let mut engine = Engine::new(auto, settings.clone(), shared.recovery.clone());
    publish(&engine, shared);
    lock(&shared.state).ready = true;
    shared.cv.notify_all();
    while let Ok(work) = rx.recv() {
        match work {
            Work::Call { job, name, args, ctx, warnings } => {
                // (continue_from is an integer of 0 or more by the schema check, and only a reading tool takes it — item 26, B25)
                let from = args.get("continue_from").and_then(Value::as_u64).map_or(0, |n| usize::try_from(n).unwrap_or(0));
                let max = answer_cap::MAX_ANSWER_CHARS;
                // (open, a reader since point 144, is answered as before: its answer is not paged by size — calling it again reopens)
                let reads = defs::find(&name).is_some_and(|d| d["annotations"]["readOnlyHint"] == true) && name != "open";
                engine.begin_call();
                engine.replaced_unreported.clear();
                // (item 26 rule 5: what an earlier piece of work hit is not this call's)
                let _ = pdfcraft_geom::limits::take();
                // (item 29.9, S9) what the call does to the open documents, from them before and after it
                let (marks, active) = (engine.marks(), engine.active_handle());
                let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| engine.call(&name, &args, &ctx)));
                // (the marks hold the working files as they were: let them go before anything else)
                let docs_touched = engine::touched(&marks, &engine.marks(), active.as_deref(), engine.active_handle().as_deref());
                drop(marks);
                // a search run by execute pages by its own `next`, as the search tool did (item 26 blind review)
                let search = name == "execute" && args.get("command").and_then(Value::as_str).is_some_and(|c| c == "search");
                let search_args = args.get("params").and_then(Value::as_object).cloned().unwrap_or_default();
                // (item 26 rule 5: the bounds this call hit are said with its warnings, on an error too)
                let mut warnings = warnings;
                warnings.extend(pdfcraft_geom::limits::take());
                let (status, result) = match outcome {
                    Ok(Ok(Reply { mut value, images })) => {
                        // (item 26 blind review: the argument warnings and the recovered files go in BEFORE the page is cut — added after
                        // it, they took a page over the rule and the held cut left a continue_from that skipped 1,121 matches)
                        if let Some(o) = value.as_object_mut() {
                            if !warnings.is_empty() {
                                let w = answer_cap::listed(json!({"warnings": warnings}), "answer", settings.write_root.as_deref());
                                if let Value::Object(w) = w {
                                    o.extend(w);
                                }
                            }
                            if !engine.recovered_unreported.is_empty() {
                                let r = json!({"recovered_files": std::mem::take(&mut engine.recovered_unreported)});
                                if let Value::Object(r) = answer_cap::listed(r, "answer", settings.write_root.as_deref()) {
                                    o.extend(r);
                                }
                            }
                            // (item 26, B38: a file this server wrote earlier is replaced with no OLD_ copy — said)
                            if !engine.replaced_unreported.is_empty() {
                                let r = json!({"files_replaced": std::mem::take(&mut engine.replaced_unreported)});
                                if let Value::Object(r) = answer_cap::listed(r, "answer", settings.write_root.as_deref()) {
                                    o.extend(r);
                                }
                                o.insert(
                                    "files_replaced_note".into(),
                                    json!("files this server wrote earlier were written again in place (no OLD_ copy of its own output)"),
                                );
                            }
                        }
                        // (item 26, rules 2 and 3: a reading tool pages by size; any other tool lists 25 of a long list with its total and
                        // the file, and is never called again for the rest)
                        if let (Some(t), Some(o)) = (docs_touched.clone(), value.as_object_mut()) {
                            o.insert("documents_touched".into(), t);
                        }
                        if search {
                            value = search_page(trim_result(value, max, 0, "search"), &search_args);
                        } else if reads && !SELF_PAGED.contains(&name.as_str()) {
                            value = trim_result(skip_from(value, from), max, from, &name);
                        } else if !reads {
                            value = answer_cap::listed(value, &name, settings.write_root.as_deref());
                        }
                        ("done", ok_result(&value, &images))
                    }
                    // a failed call names what it did all the same (a batch with keepGoing past a failure, an ocr stopped part way)
                    Ok(Err(e)) => {
                        let e = match docs_touched.clone() {
                            Some(t) => e.with("documents_touched", t),
                            None => e,
                        };
                        (if e.code == code::CANCELLED { "cancelled" } else { "failed" }, e.result(&warnings))
                    }
                    Err(p) => {
                        // A panic is a bug: the call fails, the batch it was applying is put back,
                        // the documents it opened or changed are auto-saved and released (only
                        // those), and the server carries on.
                        let msg = p
                            .downcast_ref::<&str>()
                            .map(ToString::to_string)
                            .or_else(|| p.downcast_ref::<String>().cloned())
                            .unwrap_or_else(|| "panic".into());
                        ("failed", engine.after_panic(&name, &msg).result(&[]))
                    }
                };
                // Memory over the budget: released after the call, never during one.
                let mut note = None;
                if let (Some(limit), Some(rss)) = (settings.max_memory_mb, rss_bytes())
                    && rss > limit * 1024 * 1024
                    && !engine.open_ids().is_empty()
                {
                    note = Some(engine.evict_all("memory"));
                }
                let mut result = result;
                if let Some(n) = note
                    && let Some(sc) = result.get_mut("structuredContent").and_then(Value::as_object_mut)
                {
                    sc.insert("closed_after_this_call".into(), n);
                }
                publish(&engine, shared);
                let mut st = lock(&shared.state);
                if let Some(j) = st.jobs.get_mut(&job) {
                    j.status = status;
                    j.finished = Some(Instant::now());
                    j.result = Some(result);
                }
                st.running = None;
                st.last_activity = Instant::now();
                drop(st);
                shared.cv.notify_all();
            }
            Work::Evict(reason) => {
                if lock(&shared.state).running.is_none() {
                    let _ = engine.evict_all(&reason);
                    publish(&engine, shared);
                }
            }
            Work::Shutdown(reason) => {
                let _ = engine.evict_all(&reason);
                publish(&engine, shared);
                return;
            }
        }
    }
}

fn publish(engine: &Engine, shared: &Shared) {
    let snap = json!({
        "documents": engine.documents_value(),
        "checkpoints": engine.checkpoints_value(),
        "evicted": engine.evicted_value(),
        "recovered_files": engine.recovered_all,
    });
    lock(&shared.state).snapshot = snap;
}
