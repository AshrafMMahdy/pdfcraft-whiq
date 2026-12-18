# WHIQ changes to PdfCraft

This is the White Hat IQ fork of PdfCraft (branch `whiq`). The platform runs `pdfcraft-cli mcp`
headless as its PDF craft engine, one process per chat and document, behind its supervisor
(`craftSupervisor.ts`), with the read and write roots set to the chat's staging folders and the
author set to the caller. The server answers with the shared "no dead stops" contract of the
WordCraft, GridCraft and DeckCraft forks (their `CONTRACT-PARITY.md`): same error object and
eighteen codes, flags, `server_status`, `job_status`, `list_jobs`, `cancel`, `evict`, document
handles, `whiq/files` annotations, checkpoint and recovered-file names.

`pdfcraft-cli mcp --classic` (or the upstream-only `--compact` / `--root`) still runs upstream's
tool-table MCP server unchanged.

## 1. The server (`crates/automation/src/whiq/`)

- `mod.rs` — the runtime. One worker thread owns the automation session; the stdio loop never
  waits on it. A call arriving while another runs waits `--busy-after-ms` (300) then answers
  `busy` with `retry_after_ms`, `running`, `job_id`. A call still running after `--job-after-ms`
  (15000) answers `{job_id, status: running}` and carries on (`job_status` keeps its result and
  progress; `async: true` or a file of `--open-job-mb` (20) or more is a job at once). `cancel`
  stops a call at its next step; a cancelled `edit` leaves the document as it was. Progress
  notifications for a `_meta.progressToken`. Unsaved work is written to
  `<name>.recovered-<YYYYMMDD-HHMMSS>.pdf` in the write root on `evict`, idle
  (`--idle-evict-secs`), memory (`--max-memory-mb`, after a call, never during one), panic,
  hang-up and SIGTERM (exit 143), and every `--checkpoint-edits` (20) edits or
  `--checkpoint-secs` (60); a later process names the files it finds (`recovered_files`,
  reason `found`). A released document answers `evicted` with `recovered_path` / `original_path`.
  The checkpoint timer, SIGTERM and hang-up save from the documents the worker last published
  (`recovery.rs`: after every call, and after every page `ocr` adds), so a long call does not
  hold them up: SIGTERM exits 143 at once, hang-up saves at once and again when the running call
  ends. A panic (a bug) puts back the batch `edit` was applying (`applied: false`), and only the
  documents the call opened or changed are auto-saved and released; the others stay open.
- `ocr` goes page by page: progress `"recognising text: 3 of 10 pages done"` (steps counted in
  pages), each page's text added as it is read (one undo step per call), and a cancel, a failure
  or a panic answers `pages_done`, `pages_remaining` and `continue_with: {pages}`.
- `contract.rs` — the error object, the eighteen codes, forgiving tool and argument names
  (case, camelCase, synonyms, numbers and booleans as strings, enum values in any case), page
  selections (`"1-3,7"`, `"10-"`, `"last"`, lists), and results cut at their largest list with
  `continue_from`.
- `defs.rs` — the tools and their schemas, annotations and `_meta["whiq/files"]`.
- `engine.rs` — documents by handle (`doc-N`), paths (reads in the read root, then the write
  root; writes in the write root), `OLD_<name>` renames unless `overwrite` or
  `--automation-no-old-copies`, checkpoints and eviction.
- `read.rs` — structured, windowed reading; a page without a text layer is marked and named for the platform's OCR tool.
- `preview.rs` — the preview pane's renderer: SVG (vector, with an invisible selectable text
  layer) or PNG, windowed.
- `edit.rs` — the batch editor and `list_operations`.
- `recovery.rs` — the published documents the checkpoint timer, SIGTERM and hang-up save from.
- `convert.rs` — images, text, HTML and Markdown to PDF (a typesetter for HTML and Markdown).

Other changes, each small and additive: `pdfcraft-render` gains `svg` (`SvgRenderer`,
hayro-svg 0.7 over the same vendored hayro-interpret); `pdfcraft-engine` gains
`Document::export_pages_window` (the export model for a window of pages) and
`Session::batch_checkpoint` / `batch_restore` (all-or-nothing batches beyond the 100-step undo
limit), `Session::create_from_document`, `OcrJob::run_each` / `Session::apply_ocr_page` (OCR
kept page by page, one undo step) and `Session::recovery_snapshot` / `Document::generation`; `pdfcraft-export` gains `markdown_pages` (Markdown per
page); `pdfcraft-create` exposes `append_page` and `set_document_title`.

## 2. Tools

| Tool | What it does |
|---|---|
| `server_status`, `job_status`, `list_jobs`, `cancel`, `evict` | the shared craft-engine tools |
| `open_document`, `new_document`, `save_document`, `close_document`, `document_info` | documents by handle |
| `read` | pages as Markdown (headings, pipe tables, paragraphs) or plain text, metadata, windowed; a scanned page is marked `no_text_layer` |
| `search` | find text: page and rectangles per match |
| `list_content` | comments, fields, bookmarks, images, links, attachments, fonts, layers, pages |
| `render_preview` | SVG (vector + text layer) or PNG of a window of pages |
| `edit` | a batch of operations (named ones, or any automation tool), atomic or keep_going |
| `list_operations` | the operations and their schemas |
| `convert` | images / text / HTML / Markdown to PDF |
| `combine` | files to one PDF |
| `ocr` | a searchable PDF from a scan, by its own recognition or with the words another OCR engine read |

## 3. Tests

`cargo test -p pdfcraft-cli --test whiq` drives the binary over stdio as the supervisor does
(`PDFCRAFT_CLI=path` for another binary — the release workflow's). The OCR tests need the models
(`cargo xtask models`, plus `models/` for Arabic); the Arabic tests need craft-fonts
(`CRAFT_FONTS_DIR`).

## 4. Release

`.github/workflows/whiq-release.yml`: dispatch with a `whiq-v*` tag. `pdfcraft-cli` for Linux
x86_64 (musl, static) and Windows x86_64 (static CRT), craft-fonts at PdfCraft's own pin, the OCR
models in `models/` beside the binary (the ocrs pair fetched by SHA-256; the Arabic model and its
character list from the repository's `models/`, with `LICENSE-APACHE-2.0.txt`); the contract suite runs against the built binary on both
before anything is published. Assets `pdfcraft-cli-<tag>-linux-x86_64.tar.gz`,
`pdfcraft-cli-<tag>-windows-x86_64.zip`, `SHA256SUMS`, `engines.lock`.

## 5. Arabic OCR (`crates/ocr`)

PdfCraft's OCR reads Arabic as well as Latin, with no setting, so every scanned PDF can be read and
made searchable here, mixed Arabic and English pages included (construction documents in Egypt
and the Gulf). The platform's vision OCR can be kept for pictures.

**Decision (2026-10-31).** Scored 1–5 against the scans in §5.3 and the needs of a commercial,
static binary for Windows and Linux:

| Option | Arabic | Mixed | Licence | Size | CPU speed | Win + Linux build | Effort | Total /35 |
|---|---|---|---|---|---|---|---|---|
| **PaddleOCR Arabic recogniser (PP-OCRv5 mobile) as ONNX, run by rten on ocrs's detector** | 4 | 5 | 5 (Apache-2.0) | 4 (8 MB) | 3 | 5 (pure Rust; rten is already in the tree) | 4 | **30** |
| Tesseract 5 `ara`+`eng` (tessdata_best) through a Rust binding | 4 | 3 | 5 (Apache-2.0) | 3 (28 MB) | 4 | 1 (C++ libtesseract + leptonica, static for musl and MSVC) | 2 | 22 |
| EasyOCR Arabic (CRNN) as ONNX | 2 | 2 | 5 | 4 | 3 | 5 | 3 | 24 (estimated, not measured) |
| An Arabic model trained for ocrs (ocrs-models) | ? | ? | 5 | 5 | 3 | 5 | 1 (no Arabic in HierText; needs data and weeks of GPU time) | rejected |
| Surya; VLM OCR (Qari, Qwen-VL) | 5 | 5 | 1 (GPL or restricted weights; GBs) | 1 | 1 | 3 | 3 | excluded |

Tesseract was measured on the same scans (5.3.4, `-l ara+eng`, best data). EasyOCR and the VLMs
are scored from their published figures only. ocrs has no Arabic model; its models can be trained
(the alphabet is a parameter), but there is no Arabic training set for them.

### 5.1 How it reads

- ocrs's detector finds the words and lines as before. It finds Arabic words well.
- The Arabic model also reads every line (`models/arabic-recognition.onnx`: PaddleOCR's
  `arabic_PP-OCRv5_mobile_rec`, Apache-2.0, converted to ONNX without changing its weights; its
  character list is `models/arabic-recognition.txt`). It reads a deskewed strip cut along the line,
  48 px high. The strip has little room above and below, because more room shrinks the letters. A
  line read unsurely is read again with room for vowel marks. A line where the model reads Arabic
  letters is an Arabic line; every other line keeps ocrs's reading.
- Inside an Arabic line, the Arabic model drops or garbles Latin words and numbers. A word box is
  read again alone by both models when the line's reading of it is mostly Latin or digits, is empty,
  holds far fewer characters than its width, or is unsure. In a line mostly in Latin, its Arabic
  words are read alone too. Then an Arabic word keeps the Arabic model's reading, a Latin word takes
  ocrs's, and a number takes the Arabic model's.
- `crates/ocr/src/bidi.rs` turns the visual line (as drawn, left to right) into typed order. It
  follows UAX #9 as one line's display applies it, after `pdfcraft-edit`'s `bidi::to_logical`:
  Arabic reads right to left, Latin words and numbers left to right where they stand, brackets are
  mirrored, and `%` goes with the line. A mixed line takes its paragraph's direction: the margin it
  keeps to, else the page's majority.
- An Arabic page's lines come out in its reading order: rows top to bottom, side-by-side lines right
  to left. `read` mirrors its column cut on such pages.
- With the Arabic model loaded, two kinds of line are dropped as noise: lines of specks, and lines
  both models read unsurely as six characters or fewer.

### 5.2 Text layer and `read`

Words Helvetica (WinAnsi) can hold stay in `/PCHelv`, exactly as before. Other words (Arabic) go
in `/PCOcrU`, a glyphless Type0 font: Identity-H, one code per UTF-16 code unit, one empty glyph
1 em wide, and an identity `/ToUnicode`. The font is generated in code
(`pdfcraft_fonts::glyphless`), so no font file ships, and `pdfcraft_edit::stamp` adds it once per
document. Arabic words are drawn in visual order and each line's words left to right, so
extraction gives them back in typed order. Poppler's `pdftotext` returned the minutes page
exactly, and PdfCraft's own `read` of the layer was right on the Arabic contract page. Arabic runs
inside English lines were last checked before the final fix to word order, when both extractors
still misplaced them; the fix is covered by a unit test, not by a fresh read-back. `search` finds Arabic words. `read` with OCR returns lines in typed order.
`server_status.ocr.languages` says what is installed, and `PDFCRAFT_OCR_ARABIC=0` turns Arabic off.

### 5.3 Measured

The test scans are synthetic and contributor-original construction text: contract clauses,
specifications, meeting minutes with English terms, codes and numbers, a bilingual bill of
quantities, an English transmittal with Arabic names, a Gulf letter with Arabic-Indic digits, a
fully vowelled page, and an English specification. LibreOffice laid them out (Noto Naskh and Noto
Sans Arabic, Liberation), and they were rasterised at 300 and 200 dpi. Each page also has a noisy
copy (200 dpi, blur, grain, specks, JPEG 35) and a copy turned 3°. The work machine had no Arabic
scans, so no customer files were used.

`cargo run -p pdfcraft-ocr --release --example ocr_eval -- OUT page.png…` reproduces the readings.
CER is the character error rate in reading order. Word acc. is 1 minus the word edit distance.
Tables, whose cell order is ambiguous, are scored by word recall.

| Pages | Before (ocrs only) | Now | Tesseract 5 best `ara+eng` |
|---|---|---|---|
| Arabic, clean 300 dpi (2 pages) | CER 88 %, words 0 % | **CER 0.9 %, word acc. 98.2 %** | CER 2.8 %, 96.9 % |
| Arabic, clean 200 dpi | CER 88 %, 0 % | **CER 0.9 %, 97.3 %** | CER 0.9 %, 99.2 % |
| Arabic, noisy | 0 % | **CER 2.6 % and 12.2 %, word recall 97 %** | CER 6.7 %, 88 % |
| Arabic, turned 3° | 0 % | **CER 0.9 %, 97.6 %** | CER 3.4 %, 92.7 % |
| Mixed Arabic/English, clean 300 dpi (minutes, transmittal, Gulf letter) | CER 63 %, 26 % | **CER 3.8 %, 91.2 %** (minutes 97 %) | CER 10 %, 83 % |
| Mixed, turned 3° | CER 64 %, 23 % | **CER 4.3 %, 90.5 %** | CER 10 %, 83 % |
| Bilingual BOQ table (word recall) | about 30 % | **82–85 %** | 26–65 % |
| Fully vowelled Arabic (tashkeel), word recall | 0 % | 7–39 % (weak) | 29–61 % |
| English, clean and turned | 99.4 % (200 dpi), 91.3 % (300), 78.5 % (3°) | **byte-identical to before** | 99–100 % |
| English, noisy | word acc. −22 %, recall 90.7 % | word acc. 32 % (fewer junk lines), recall 90.7 % | 95 % |

Speed is wall-clock time on a 4-core machine shared with other builds (load 12–16), so the absolute
times are inflated. An A4 page at 300 dpi takes about 2.3 times as long as ocrs alone: Arabic pages
7.5–10 s against 3.3 s, Latin pages 11.7 s against 5.4 s, because the Arabic model reads every line
to tell the scripts apart. A noisy page takes about 20 s. Tesseract took 3–4 s a page under the
same load.

### 5.4 Limits

- Fully vowelled text: the model drops most harakat and misreads such lines. Tesseract reads it
  better. Construction documents rarely carry full tashkeel.
- Every line is read by both models, so Latin-only documents pay the extra time too.
- English through ocrs remains weaker than Tesseract's (91 % at 300 dpi on these pages). This
  change does not touch it.
- Heavy noise: most junk lines are dropped, but not all.
- Tables: cell order across a row is approximate.
- Pages turned 90° or upside down are still not straightened.
- Hebrew and other scripts are not read.

## 6. Comment text beyond Western European (`crates/annot`)

Upstream writes the text of a generated comment appearance in standard Helvetica (WinAnsiEncoding): a character it lacks came
out as `?`, kept and marked (`PCUndrawn`). An agent marking up a drawing in Greek, Cyrillic, Turkish or Vietnamese got `?` in its
callouts (the platform's own, removed `markup_pdf` drew them).

- Text with a character the standard fonts can't draw and the bundled Inter face can is written in Inter instead: a text box, a
  callout, Fill & Sign text and dates, a line's caption, a measurement label, a dynamic stamp's "By" line
  (`appearance::build_with`, `UnicodeFace`, `needs_face`). The whole text of that comment is in Inter, measured and wrapped with
  Inter's advances — also where its box is sized (`text_width_for`, `wrap_for`: `annot::modify`, `fill_sign_add`, the desktop
  app's text-box geometry).
- What the face writes (`face_text`): a letter typed with its accents apart is the one letter (NFC, in Helvetica too); a tab is a
  space and a soft hyphen a hyphen, as the standard fonts draw them; a character the face lacks, and an accent that has no letter
  of its own (no shaping), is `?` and the comment is marked and warned about, as before (`undrawn_text`, `first_undrawn`: one
  rule for the mark, the warning, the refusals and a Fill & Sign date).
- The face is embedded once per document (`draw::unicode_face`): the catalog's private entry `/PCAnnotFont` names the Type 0 font,
  and every later comment offers it to `embedding::embed`, which reuses the same embedding (program, maps, widths). A document
  made by `combine` does not carry that entry: its next such comment writes the font's dictionaries once more (about 50 KB); the
  font program stays single.
- A comment another program left without an appearance: its display copy shows such text in the face (embedded in the copy, which
  is never saved), and flattening draws it (both gave `?` / a refusal). A comment another program drew is refused a redraw only
  for a character neither font has.
- Western European text is written exactly as before (Helvetica). The warning and the tool descriptions (`annotate`,
  `fill_sign_add`, a date format) say Latin, Greek and Cyrillic letters.
- Not changed: a redaction's overlay text (drawn in the standard fonts when applied: still refused); the desktop app's own
  notice under Preferences ▸ Date format (its sentence is in 30 translation files).
- Tests: `annot` `comment_text_beyond_western_european_is_drawn_in_the_embedded_face`,
  `text_in_the_embedded_face_keeps_tabs_hyphens_and_composes_accents`, `a_display_copy_draws_text_beyond_western_european_in_the_face`;
  `edit` `flattening_draws_a_greek_comment_that_has_no_appearance`; `engine` `dates`; `automation`
  `text_the_standard_fonts_cannot_draw_is_never_silent_through_tools`.

## Item 26: no limit of ours the caller is not told about (2026-11-28)

The platform's ledger item 26 (the owner's nine rules for the limits inside the engines we own, 2026-11-28), as in GridCraft, WordCraft,
DeckCraft and CadCraft (their WHIQ-CHANGES, "Item 26"). Every row of the inventory (`docs/item26-inventory/pdfcraft.md` in the
platform) is refused in words, said in the answer, marked `AGREED LIMIT (owner, 2026-11-28)` with its reason, or removed. (Item 76, 2026-12-16, found
that two rows were not: the optimiser's D41 numbers had no mark and its 80 MP images were left as they were without a word, and G8's
system-font numbers had none; item 76's sweep, `docs/item26-inventory/pdfcraft-missed-2026-12-16.md`, treats them with the rest it found.)

- **One answer rule** (rule 2) — `crates/automation/src/whiq/answer_cap.rs`: every answer leaves through one point (`held`) within
  131,072 characters — a tool's, a job's, the status, an error — cut by structure and saved whole in the write root
  (`result_truncated`); the lists added last (warnings, recovered and renamed files) show 25 with their total and the file. `read` and
  `render_preview` page by pages within the rule (a PNG counted as sent); a reading tool pages by size with `continue_from`, which only
  reading tools take; a tool that changes the document lists 25 of a long list with the total and the file. `--max-result-bytes`,
  `--max-result-kb`, `--preview-max-bytes` and `max_bytes` are gone.
- **Wrong input refused in words** (rule 1) — arguments are checked against the schema (type, enum, minimum / maximum, required): "150"
  for a dpi, "yes" for a flag, a dpi outside 9–1,200, an OCR dpi outside 72–600, a margin or font size outside the schema's, a limit
  of 0 — each said, nothing done (they were converted, clamped or ignored). 3.0 for an integer is 3. `new_document {pages: 0}` is
  refused (it made one page).
- **Said** (rules 4, 7) — the dpi a PNG page was drawn at when the renderer held it to 8,192 px / 64 MP (the asked one was reported);
  OCR of a page larger than A4 read as if shrunk to A4 (Acrobat's rule) and headings told over windows of 8 pages, in read's
  description; a markup by text past 100,000 matches; a job forgotten after 500 newer ones.
- **Faults fixed** — page files written to `out_dir` over existing ones keep the OLD_ copy as every other write (they were replaced);
  OLD_ copies stop at no count (10,000 refused the write); a recovered file name stopped at 999; a finished job with no result answered
  an empty success (now a fault in words).
- **Marked** (rules 5, 6, 8): the runtime's timers and counts, and the inventory's reader, renderer, OCR, export, form, signature, font
  and desktop bounds (one mark each, its row's number at the end).

- **From the blind review** — the argument warnings, recovered files and the bounds hit go into an answer BEFORE its page is cut, and
  a page leaves 4,096 characters free for the job_status wrapper, so a cut page's continue_from is always true (1,121 search matches
  were skipped); the cut counts UTF-16 characters as the platform does, its own fields included. `search` continues by its own
  `next`, set to the first match not kept (following it lost 1,828 of 3,540 matches); search and the control tools take no
  continue_from. The text block is held to the rule with the structured answer (309,198 characters of warnings were in it), and so is
  a protocol error (an unknown method of 300 KB was echoed twice). `read` counts the fields around its pages as they are (a 12,000-
  character Keywords clipped every page). A page over the rule on its own comes alone, as read's and render_preview's descriptions now
  say. The dpi of a rotated page is measured on the page as displayed (247.4 was reported for 175). A folder output of an `edit` op
  (split, extracted images) is written beside the folder and moved in, an existing file renamed OLD_ first (split replaced
  `parts/untitled-part1.pdf`); a file this server wrote earlier and writes again is said (`files_replaced`). Refused in words, not held
  to the nearest: blank pages past 10,000, watermark scale and offsets, view magnification, optimise ppi and JPEG quality, image
  extraction dpi and quality, comment opacity, link width, form format values, print copies and pages per sheet, certificate years,
  page and start numbers, convert's margin and font size, redaction words of over 256 characters. The schema check adds minLength /
  maxLength, exclusive bounds, the items of a list and the common arguments (`overwrite: "yes"`); `overwrite` on a tool that writes no
  file is a warning. Said when hit (`pdfcraft_geom::limits`, as CadCraft): grids over 63 columns read as plain lines, bookmarks from
  text styles past 5,000 pages, OCR lines left out as noise (with the thresholds), images over 80 MP left by the optimiser. Marks
  rewritten whole and placed on their numbers; unmarked numbers marked (batch steps, input files, page forms, form visits, XFA script
  time, the cut's 2,048 and the page reserve).

Tests: `apps/pdfcraft-cli/tests/whiq/main.rs` `item26_wrong_input_refused_and_every_answer_within_the_rule` and
`item26_review_search_text_block_ops_folders_and_control_tools` (3,000 matches through search's next, each once; the text block and a
protocol error within the rule; op values, an empty query and wrong list items refused; a folder output's OLD_ copy; a replaced file
said; no continue_from on search and the control tools), the read and preview windows paging within the rule, the common arguments;
`contract.rs` `names_are_forgiven` (spelling read, type refused, bounds).

## Item 29.9: the vocabulary the craft engines share (owner, 2026-12-01)

The owner's tests, as item 29.8 applied them to GridCraft, WordCraft and DeckCraft (S1–S10, D1 A). 19 tools → 14 (11 an agent is
given, 3 control) and `evict`, the platform's. No old name answers (owner, 2026-11-14): a call by one is an unknown tool.

| Now | Was |
|---|---|
| `list_commands`, `execute`, `batch` | list_operations, edit — `execute` runs one command `{command, params}`, `batch` runs `commands: [...]` of them, all or nothing unless `keepGoing` (edit's `keep_going`). A command is a named one (rotate, delete_pages, redact, annotate, fill_form…, with what each adds: redact applies, annotate by `find` marks every page the text is on, insert_file at the end, extract_pages to `path`, split into the write root, set_metadata of several fields), `search` (the search tool: text_find with its own paging by `next`), `ocr` (the ocr tool: page by page, run alone it keeps the pages read when stopped; in a batch a stop puts the document back), or any other automation tool by its name. An automation tool a named command runs is that command (`page_rotate` is refused, naming `rotate`): one name for one action; `highlight` is `annotate {type: highlight}` |
| `new`, `open`, `save`, `close` | new_document, open_document, save_document (PDF only: another extension is refused, naming the commands that write other formats), close_document |
| `inspect` | document_info; with `kind`, list_content's lists |
| `export_markdown` | read |
| `render` | render_preview (the platform's preview renders with it too) |
| `convert` | convert and combine: PDFs among the inputs as they are, `pages` chooses each input's pages (in step with `inputs`; a list of another length is refused), a bookmark per file, files read one at a time as the combine pulls them |
| `server_status`, `job_status`, `cancel` | list_jobs removed (S1: job_status without job_id lists the jobs) |
| `evict` | `_meta["whiq/audience"] = "platform"` (S2) |

- **`documents_touched`** (S9): every answer, an error's too, says which documents the call opened (with its file), closed, saved
  (by `save`) and changed, and `active` when the document a call without `document` acts on moved. Worked out from the working file
  before and after the call; a batch put back holds an equal copy of the file, and equal content is no change.
- `execute` and `batch` carry `_meta["whiq/reads_when"]` (the commands that only read: search and the automation tools that only
  read), as GridCraft's do, for the platform's Plan mode.
- `save_to` (edit's and ocr's) is on `execute` and `batch`: the document saved once the commands are done, in the same call (an edit
  and its save stay one call, as they were). The instructions carry the shared facts (S4): handles, roots, OLD_ copies, jobs, the
  command door and its common commands, the answer rule.
- Tests: `apps/pdfcraft-cli/tests/whiq` updated to the new tools, with the vocabulary, the command shapes, one name per action,
  combine as convert (pages, bookmarks), and documents_touched.

- **No route runs or writes a PDF's JavaScript** (review of item 29.9): the platform's guard read the names and keys it was shown,
  and the engine reads them its own way (`jsRun`, a trailing `"command "` key, `command_run {id: "tools.js_console"}` all ran
  js_run). The agent's server now refuses it where every tool call is dispatched (`Automation::without_scripts`, set by the WHIQ
  engine): js_run, js_set_document_script, js_enabled, form_set_script, a JavaScript action item, a run_javascript step (custom or in
  a built-in action), and a javascript: target however it is spelt (tabs, line breaks, leading blanks, any case). The document's own
  scripts still run as Acrobat runs them. Answer: `unsupported`.
- **One door each**: `execute` refuses doc_open, doc_save and doc_close (the tools open, save, close — and the save count) and the
  desktop's command ids (command_run, command_batch: a second name for commands that have their own).
- **A failed save_to undoes the call**: the commands and their save are one call; when the save fails (or a stop comes before it)
  the document is put back, so the call can be sent again without applying its commands twice. An ocr run alone keeps its text (as
  when it is stopped) and says only the save is to do again.
- **An ocr stopped in a batch** says what happened: the batch put the document back, so nothing read stays (it said "the text added
  stays" and named the pages to continue with).
- `execute` and `batch` are writing tools, not destructive ones (a search through them is a read in the platform's Plan mode); a
  call with `save_to` is a write (`reads_when` names `save_to: [null]`).
- A combined file's bookmark is its name without the extension (".pdf" was added); a file combined with `pages` loses the bookmarks
  of the pages left out, as Extract does (they were kept with no page to go to).
- Messages name the tools and commands as they are now (unknown command → list_commands; out of range → inspect; unsaved → save or
  close with discard; a failed command by its command name, not the automation tool's).
- Tests: `no_route_runs_or_writes_a_pdfs_javascript`, `a_failed_save_to_leaves_nothing_of_the_call`,
  `an_ocr_stopped_in_a_batch_says_nothing_was_kept`, organize's `combining_some_pages_drops_the_bookmarks_of_the_pages_left_out`.

## Item 30: upstream fixes taken, and faults of ours fixed (2026-12-03)

- Reading (the Markdown, Word, HTML, RTF and PowerPoint exports; the platform reads PDFs as Markdown): right-to-left lines read in
  typing order (`reading_lines` lacked the `bidi::to_logical` step `text_lines` has); right-to-left ActualText written one per letter
  (LibreOffice) put into drawing order before the line is recovered; a glyph standing for several right-to-left letters (lam-alef)
  likewise (`interp.rs`, which the editor's lines share); a right-to-left row's fragments read right to left and its brackets paired
  (`grouping.rs`, reading only; `export/layout.rs`); a slanted run (synthetic italic) placed by its baseline when read, so the word
  after it continues the sentence; a ragged line whose next word would not have fitted runs on into the next (`export/flow.rs`,
  mirrored for right to left). A line or paragraph reads right to left when most of its letters are Arabic or Hebrew, and each
  run's word-space flags are taken at its text's own ends; a right-to-left list's bullet (on the right) is paired with the text
  before it (`flow::bullet_items`). Upstream's ce12a1278 (a wrapped paragraph stays one) and b98b20633 (a bulleted list is paragraphs,
  not a table) cherry-picked.
- Redaction: upstream's f2d64ca13 (a page the content parser cannot fully read is refused), b16f0c0a7 and ca56433f5 (operands read
  from the end, as the renderer does) cherry-picked; #5849, #5876 and #6750 ported by hand onto this fork's redact crate (the
  upstream code had moved on): `/Subtype` read through a reference (`crate::subtype`) for marks, annotations, forms, images and
  fonts; annotations written in place in `/Annots` judged, with their replies, pop-ups and form widgets; a stroked path removed by the
  box its stroke paints; an XObject of unknown subtype under a mark removed and counted by verification; a clip over a redacted area
  keeps no outline. The whiq `redact` command, after applying, searches again for what it marked by text (`find`, `words`,
  `pattern`) with the search's reader, reading only (`redact_still_readable`): a match counts unless it lies in a box applied now
  whose overlay text holds it (`/OverlayText`, now on each listed Redact mark as `overlay`); anything left fails the call and the op
  puts the document back from its own checkpoint, in a keepGoing batch too (`still_readable_pages`). The pop-up a removed comment
  names goes with it though it names no `/Parent`; the inline-widget sweep covers every doomed field; an XObject of unknown subtype
  with a malformed `/Matrix` or `/BBox` counts as under a mark only where there is one (Remove Hidden Information keeps it).
- Search and redaction by text (his answer A): Arabic is compared without its vowel marks and the tatweel stretch, and its
  presentation forms as the letters they show (`render/text/search.rs`, the one matcher both use), so "المقاول" finds and redacts
  "المُقَاوِلُ" and "المقـاول"; a match takes the vowel marks drawn after its last letter. Test
  `arabic_is_found_without_its_vowel_marks_and_tatweel`; arabic.pdf redacted by the bare word keeps neither spelling.
- Folder checks: upstream's f8cf35d0c and a67f5bb35 (a path followed one name at a time from the top; canonical root components
  compared exactly); the write-root read check uses the same walk.
- OCR: each found line widened before the Latin model reads it (upstream #5058, ported onto `crates/ocr/src/lib.rs`; the Arabic
  model keeps the lines as found): Latin word errors 3.8% → 0.8% on a 300 dpi scan.
- Release: the fonts come from this fork's `craft-fonts` branch (storytold/craft-fonts b076417, tree e81f324, checked at build).
- Tests: edit `reading_blocks_read_rtl_lines_in_typing_order`, `reading_blocks_read_rtl_actual_text_per_letter_in_typing_order`,
  `a_ligature_glyph_keeps_its_letters_in_typing_order_when_read`, `a_slanted_run_is_placed_by_its_baseline_when_read`; export
  `a_right_to_left_line_reads_its_runs_right_to_left`, `a_ragged_line_the_next_word_did_not_fit_on_runs_on`,
  `a_line_reads_in_the_direction_of_most_of_its_letters`, `a_right_to_left_bulleted_list_is_paragraphs` and upstream's; automation
  `a_redaction_re_check_tells_an_overlay_from_text_left_behind`; redact
  `the_pop_up_a_removed_comment_names_goes_though_it_does_not_name_it_back`,
  upstream's for each fix (`unparsed`, `operands_from_the_end`, the #5849 / #5876 / #6750 tests); ocr `a_line_is_padded_by_its_word_height`,
  `recognised_words_are_clipped_to_the_line_found`.

## Item 64 (2026-12-10): convert says what its host prints; names as listed, others refused in words

- **A4 (owner, 2026-12-10, option c)**: `convert` keeps making a PDF from HTML and Markdown, and says in its tools/list entry which of
  its inputs a host that prints web pages prints instead (as a browser's Save as PDF): `_meta["whiq/printed_by_host"] = {arguments:
  [html, markdown], inputs: {argument: inputs, extensions: [html, htm, md, markdown]}}`. The platform reads that declaration (its
  Chromium prints them) instead of the tool's name; on its own, PdfCraft typesets them as before.
- **Rule A (owner, 2026-11-28), names as listed**: a tool, a command or an argument by its exact name. The tool aliases (`status`,
  `open_pdf`, `merge`, `run`…), the ~60 other names of commands (`delete` for `delete_pages`, `comment` for `annotate`, `find` for
  `search`… — read as the command without a word), names in another case or spelling (`jsRun`), argument synonyms (`file`, `page` for
  `pages`, `md` for `markdown`…) and an unknown argument (kept out with a warning) are refused with the closest names, nothing done;
  `overwrite` on a tool that writes no file is refused saying so. An enum value in another case is read and said in `warnings`.
  A PDF's JavaScript is still refused by any route: another spelling of a script command is no command (`not_found`).
- Tests: `contract::tests::names_are_taken_exactly_and_types_refused_in_words`; `whiq` (a tool or argument in another spelling, an
  alias and an unknown argument refused; the script commands by their names, other spellings unknown).
- **Two faults found by item 64's before / after test, fixed.** A plain-text input of `convert` was laid out by Create on Letter at
  11 pt whatever `page_size`, `landscape` and `font_size` said (their descriptions name text; A4 is the default): it now takes them
  (`Session::create_from_text_on`). `margin` is HTML's and Markdown's only, and says so. A `rect` argument (add text, add an image,
  move content, links, form fields, a page's box, signatures, comments' edits, image edits) did not say it is two corners: an agent
  sending [x, y, width, height] had its box read as corners without a word. Every such `rect` now says "[x0, y0, x1, y1]: two
  opposite corners of the box (not a width and height), in points from the top-left of the displayed page", and the short command
  lines name the form. Test: `markdown_html_images_and_text_become_pdfs` (a text file on A4 by default, Letter when asked, landscape).
- **Item 64's blind review, fixed.**
  - `rotate`'s `angle` / `rotation` (other names for `degrees`) went: refused with what it takes (rule A, exact names).
  - `set_metadata` and `ocr` (the commands this layer reads itself) refuse a parameter they do not have, naming what they take (a
    `colour` was dropped without a word); the others are checked by the tool they run.
  - `convert`'s `whiq/printed_by_host` lists every extension it reads as HTML or Markdown (`xhtml`, `mdown` were missing).
  - Tests: `command_parameters_by_their_names`; the text input's `font_size` is checked (the same 120 lines at 28 pt take more pages).
  - `whiq/printed_by_host` names each argument and extension with what it is (`html` or `markdown`), so the host reads none by name.
- **Item 64.3 (owner, 2026-12-10).** list_commands takes `query`, `offset`, `limit` (and `continue_from`) and answers {items, total,
  offset}, each command with its full parameters (what `name` gave; `name` went), as the five engines now do. Test:
  `list_commands_names_every_command_with_its_schema`.

## Item 75 (2026-12-12): a PDF's content into a workbook, a report or a deck — Export PDF as Acrobat's

The agents carried a PDF's tables into other files by reading them into the conversation and typing every cell again. Export PDF
(`doc_export_office`: Word, PowerPoint, web page, RTF, Markdown) already wrote them to a file; three things kept it from being the
way:

- **A table drawn with its cell borders is read from the borders** (`crates/export/src/layout.rs`, `ruled_tables`). The table finder
  took columns only from text blocks that share a left edge, so a figure aligned right, a centred heading or a description that
  wraps fell out of its row, and text blocks joined cells that sit side by side ("2 Data Hall 2"). Each export page now carries its
  words with their boxes and angle, its straight drawn lines and its filled boxes (`Page::words`, `Page::rules`, `Page::fills`, from
  the reading lines and the measurement geometry, `crates/engine/src/compare.rs`); lines that touch make a grid (clipped to the
  page), a box with no line on a side joins its neighbour (a merged cell), each upright word goes to the box that holds its middle (a
  turned watermark or stamp stays out), and a cell's line running past the table's edge stays with the cell. A grid is left to the
  text layout when it is not a table: an inner line drawn in fewer than half its rows or columns (a header's lines over a body
  without them), every cell of a band holding several lines side by side (columns ruled, rows not), one box larger than all the
  others together (a frame round a drawing), text in fewer than two columns (a chart's gridlines), or under the agreed table size
  (D1). A single ruled row is a table only beside a drawn table with the same columns on the page before or after (the row a page
  break carried over). A cell keeps its lines in order (lines set close together are not run into one; a superscript joins its
  line; a word broken with a hyphen joins up). Word, the web page and PowerPoint keep the table's borders and each cell's fill (a
  header's white text stays on its dark fill). No new number: lines are exactly level or plumb, and the agreed column tolerance
  (`COL_TOL`) joins them; a page whose drawing runs past what the measurement reads says so (`export.table_lines`) and its tables
  are read from the text layout. Every export and the read (`export_markdown`) use it. Measured against the sources (cells found
  in their rows): a priced bill printed to one page width 60% → 100%, a lookahead report 97% → 100%, a report's tables from Word
  85% → 95%, a contract schedule 35% → 69% (the rest a borderless label/value list).
- **Pages with no text layer are read by OCR first** (`crates/automation/src/whiq/edit.rs`, `export_office`), as Acrobat's export
  recognises text if needed: their text was missing from the export without a word. The pages are those the read OCRs too (no text
  layer: a scan, or words drawn as shapes). The recognised text is added under a checkpoint (taken only when OCR runs) and taken out
  again once the file is written, so the PDF is left as it was; the answer names the pages read (`ocr_pages`) with a note to check
  their figures against the page, and the pages OCR could not read (`ocr_skipped`). `ocr: "force"` reads every page; `ocr: "off"`
  exports the text layer only and names the pages left without text (`no_text_pages`). The arguments (`path` and its format,
  `pages`, `ocr`, an unknown parameter) are checked before any page is read; a stop or a failure while pages are read says that
  nothing was exported and that the document is as it was (or, if it could not be put back, what to do); a failed `save_to` names
  the file the export wrote. In a batch the export takes the document as it stands, names the pages without text and says that
  `force` was not run.
- **A scanned table printed with its borders is read from them** (`crates/export/src/scan_lines.rs`, owner 2026-12-13: "go with A").
  On a page with an OCR layer (invisible text over a picture), the page is rendered as OCR reads it (its scan's own resolution, at
  most the resolution OCR reads at: `ocr::read_scale`) and the lines its picture prints are found and given to the bordered-table reader,
  so a scanned bill is read row by row and cell by cell like a digital one (Acrobat's export recognises tables on scans). Every
  measure is the page's own, no new number: a black top-hat over a square of the words' middle height picks out what is darker
  and thinner than text (lines, also where they cross; tinted rows and bands are taller than their text and drop out), Otsu's
  split taken twice keeps light-grey borders; a line is longer than the widest word and thinner than the middle word; on dark
  ground (a band with white letters) the light thin marks are the lines and the band's edges are lines; a page laid askew is
  straightened by the lines' middle slope, its words with it. An OCR word read across a cell's border is parted at the border by
  its letters' Helvetica advances (the standard metrics), and a border OCR read as `|` is left out; an OCR cell's lines are one
  only when each one's middle is in the other's height (OCR's boxes are tall). A page whose picture cannot be rendered says so
  (`lines_unread_pages`, a warning). Measured (cells found in their rows, exact / within OCR's letter errors): a scanned bill 19%
  → 29% / 29% → 57%, a scanned contract schedule 27% → 47% / 45% → 65%, a scanned lookahead 73% / 86%; a small bordered table
  scanned and read whole. What remains is OCR's own letters (a comma read as a dot, a dropped digit, a two-letter word missed).
- **After the second blind review and the simulator** (2026-12-13): a header whose cells all wrap is a header (the rows-without-lines
  test skips the top band); text beside a table that no cell took (a margin note starting inside its edge) stays in the
  paragraphs; a ring (a box with a hole cut by another of the same path, even-odd or turning the other way) is no fill, a fill
  must cover the whole cell, and only a DeviceGray/RGB/CMYK colour is read (a resource colour space — ICC, Separation, Indexed,
  Lab — has no known colour), a form starting with its caller's; filled boxes are no longer held to the segment cap; text on a
  page shown turned 270° is upright (angles taken as the turn they are, the export's existing upright rule of a tenth of a
  degree); a grid wider than 63 columns says so again (D1); a page whose drawing runs past what is read is named; a row carried
  over a page break is matched with the pages either side in the document (not the neighbours in a list); the scan line finder
  runs in Export PDF only (a read of a searchable scan rendered every page: 17 pages 11.9 s → 0.4 s for three reads), counts in
  integers (a few bytes a pixel), and measures a page with no picture as if shrunk to a sheet, as OCR measures a large scan (an
  A1 page: 1,034 MB → 117 MB); Export PDF checks that its `path` can be written before any OCR; the OCR notes name the pages
  where OCR found words, those where it found none, and (force) those whose text layer already held every word; a batch with
  `ocr: "off"` names its pages without text; `list_commands` leaves out every command `execute` refuses as a second name
  (`doc_save`, `doc_close`, `command_run`, `command_batch` too); `search`'s description says what a match carries.
- **Read-only commands are listed** (`list_commands`): they ran through `execute` but no listing showed them, so the agent could
  not find Column select (`text_extract` with `rect`: a marked rectangle as rows, cells split by tabs), `text_lines`,
  `form_fields`, the measurements or the checks. Those one of the server's own tools does (`doc_open`, `doc_list`, `doc_info`,
  `doc_inspect`, `page_render`, `render_preview`, `command_list`, `text_find`) are refused through `execute` with the tool to use
  (one name for one action, item 29.9) and are not listed.
- **`pages`**: only the pages asked for, in that order (`Document::export_office_pages`): Acrobat exports a whole file, and an
  agent after one table of a 300-page file exported all 300.

## Item 79 (2026-12-13): Export PDF to a workbook, and the Word export of a whole report

Agreed by the owner 2026-12-13 from item 75.8: "lets do (a) and (b) not (c)".

- **Excel workbook (`.xlsx`)** (`crates/export/src/as_xlsx.rs`, `Document::export_workbook_pages`), as Acrobat's Export PDF ▸
  Spreadsheet: `sheets` lays it out — `"table"` (a worksheet for each table; the text outside them is left out, and the answer
  says how many paragraphs), `"page"` (one for each page, its tables read with the pages either side in view) or `"document"`
  (one for the whole document, its text a line to a row in column A). `sheets` is required for a workbook and refused with another
  format (no default: which one is Acrobat's own was not established). A table's rows are rows of cells; a cell spanning columns
  is merged; a drawn table keeps its borders, fills, bold, italic, colour and alignment, its columns the PDF's widths and its text
  the PDF's type size. A cell whose text is a plain figure (digits with a thousands separator or none, a decimal part, a sign or
  brackets, a percent sign) is a number shown as the PDF shows it (its grouping, decimal places, brackets, percent); an item code
  with a leading zero and a figure longer than Excel's 15 digits stay text. The decimal separator is `decimal` when given, else the
  one the document's own unambiguous figures show ("1,234.50", "12,5", "0.125"); where they show none (or both) a figure that reads
  either way ("1,234") stays text and the answer counts them and names the first. Excel's own limits are said when hit: a text
  past 32,767 characters goes on in the cells below; a worksheet past 1,048,576 rows goes on in "… (2)". Sheet names are their own
  (a page asked twice is "Page 1 (2)"). Pictures are not part of a workbook (the description says so). No table with `"table"`:
  refused, nothing written. The arguments are checked before any page is read by OCR.
- **The Word export of a whole report** (`as_docx.rs`, `layout.rs`): the text flows over the PDF's pages as one document (Acrobat's
  "Retain Flowing Text"), a page laid out with positioned shapes keeping a section of its own; a drawn table a page break cut is one
  table — the rows carried, a header the PDF repeated (kept once, and Word repeats the rows down to it), a row the break split (its
  label on one page, its value on the next), the rows at a page foot smaller than a table (read only as the part of the table on
  the next page), a table whose title rows reach past its body's last column; a table's open edge (no line where the break cut it)
  closes its row. Headings are the document's own — its heading tags (H1–H6) when it has them, else its bookmarks at their depth;
  neither, the type sizes as before — Word's nine levels, HTML's and Markdown's six. Bulleted and numbered lines are Word lists (a
  numbered list starts at its first number and goes on across the paragraphs between its items; Word's Symbol and Wingdings bullets
  in their fonts; a dash in a line's text is a dash). A drawn table's cells keep their alignment (Word, HTML, PowerPoint); a
  right-to-left paragraph is set right to left (Word, HTML, PowerPoint). Measured on the sample report: 16 headings from its tags
  (51 guessed before), 8 pages as one section (13 before), its tables whole over the breaks, 99% of its table cells (96% before).
- **The heading-tag reader** (`a11y::headings_where`) reads only the exported pages' text, and its four bounds (10,000 headings,
  1,000,000 tree entries, 256 levels, 256-character titles) say when they stop it.
- **After the blind review** (2026-12-13): the per-page read lays each page out on its own again (a table joined over a page
  break had shifted the read's pages); the lines repeated at the same place at the top or foot of the pages (a running header or
  footer: never a table's text, its changing digits counting the pages) leave the flowing text as in Acrobat's export — Word's
  header and footer hold them (a page number as Word's PAGE field), HTML, Markdown, RTF and the workbook leave them out and the
  answer names them (`running_lines`), the per-page read and page sheets keep them — and a sentence a page break cut is one
  paragraph; tables join only over following pages, on one grid of both parts' column lines; the decimal separator is read only
  from figures valid with it (item numbers "1.1.1" and dates decide nothing); a workbook's styles always hold Normal, every cell of
  a merged range carries its look, "+5" keeps its sign, a percentage is its exact hundredth, figures over Excel's 15 digits are
  counted, a continued sheet's real names are given; "01." is Word's leading-zero numbering; heading levels past Word's nine (HTML's
  and Markdown's six) are said when hit; the answer gives `headings_from` (tags, bookmarks or type sizes) and counts the pictures a
  Markdown, RTF or workbook export leaves out; a JSON `null` is not sent; the OCR layer adds its notes to the export's.

## Item 79.7 (2026-12-14): one OCR path — a scan is read by the platform's OCR tool, PdfCraft lays it out

Agreed by the owner 2026-12-14: "ok go with the single OCR path". The simulator run of item 79 had the agent re-read 368 of 420
rows of a scanned bill that Export PDF had read by PdfCraft's own OCR; the platform's OCR tool (`ocr_to_markdown`) is the one that
reads a scan.

- **`export_markdown` reads no page by OCR.** A page with no text layer is answered `no_text_layer: true`, and `notes` names the
  pages and the tool that reads them (`ocr_to_markdown`). `ocr`, `ocr_dpi`, `ocr_pages`, `ocr_unavailable` are gone.
- **Export PDF (`doc_export_office`) reads no page by OCR.** Every page asked for a scan: refused in words, nothing written, the
  next step `ocr_to_markdown`. Some: the pages with text are exported, the scans named in `no_text_pages` and a note (the same in a
  batch). Its `ocr` parameter is gone.
- **`ocr` with `words`** (`[{page, text, box: [x0, y0, x1, y1]}]`, points from the top-left of the displayed page): the words
  another OCR engine read are added as the page's text layer, as PdfCraft's own recognition adds its words (a word the page's text
  already has is left out and counted in `already_on_page`), in one undoable step; nothing is recognised; `pages`, `dpi` and
  `skip_text_pages` (recognition's) are refused beside it. Export PDF then lays the page out — a bordered table read from the
  lines in the page picture (item 75). This is the layout step of the platform's OCR tool for an engine that gives words and their
  places, not tables (`Session::place_words`).
- **A searchable scan's line is one line of type** (`pdfcraft_ocr::even_line`, for PdfCraft's recognition and for given words):
  each line's words get one size, from their widths in Helvetica (the layer's font), and one baseline, each box taken as centred
  on its word's ink. A word set from its own box came out larger than its neighbours when the recogniser padded it ("on" 76 against
  52), and a reader of the searchable PDF took the gap beside it for none: "The slab onlevel three was poured onMondaymorning" is
  now "The slab on level three was poured on Monday morning", one line at the scan's size (43.8 against the true 44.4). A box as
  tall as the type and a box round the ink give the same line. A line with no word Helvetica draws (Arabic) is sized by its boxes'
  heights. Measured with `even_line`'s unit test (three kinds of box) and the WHIQ test of a scan read back.
- **A scanned header band's separators are found beside a taller title** (`scan_lines`). A dark header band with light separators
  and a light bottom border: the border is a step between the band and the paper that neither top-hat sees, so each separator
  breaks there, and its piece in the band was measured against the page's tallest word (a title taller than the band) and dropped
  — the header row read as one cell (found on Google Vision's words laid out on a 200 dpi scan; the 100 dpi copy read right). A
  run is now measured against the tallest word in its own rows (plumb) or the widest in its own columns (level): no letter's
  stroke is longer than its own word, so strokes are still refused; where no word lies there, the page's tallest (widest), as
  before. Test `a_dark_header_bands_light_separators_are_lines_beside_a_taller_title` (fails before the change); the scanned
  samples read the same or better (milestones 61% → 65% of cells).
- Tests: `scanned_pages_are_named_for_the_platforms_ocr_and_ocr_makes_them_searchable` (the read's note, the refusal, a typed page
  beside a scan, a batch, the arguments, `ocr` by recognition and by given words, a bordered scanned table both ways, given words
  refused in words), `arabic_scans_are_made_searchable_in_typed_order` (skips without an Arabic face, as before);
  `a_page_cut_by_the_byte_budget_is_not_ocrd_twice` went with the read's OCR.

## Items 79.6 and 79.7, the blind review (2026-12-14): fixed

- **A table laid askew keeps its row lines** (`scan_lines`): a piece of a line is measured against the tallest word in its rows (a
  letter's stroke is no longer than its word is tall), not the widest word in its columns; and where no word lies in its rows —
  between a table's text rows, where its row lines run — there is no letter, and a piece only outgrows the shortest word (an
  askew line prints as steps shorter than the page's title is tall: the reviewer's 0.8° scan found 3 of its 5 row lines before
  this item and 0 after the header-band fix; all 5 now). Whole lines keep their bar. Test
  `a_grid_laid_askew_keeps_its_row_lines_beside_a_wide_word` (fails before).
- **A bill's "Brought forward" row stays its own row** (`layout.rs`): a row the page break cut joins the row above only when no
  cell has a figure on both pages — a figure is one word, which a break does not cut ("1,340.00" and "34,595.00" were one cell, the
  amount text in the workbook). In `a_row_the_break_cut_with_text_on_both_pages_is_one_row`.
- **A page with no text and no picture is not called a scan**: the read and Export PDF name it apart ("holds no text and no picture
  (blank, or drawn only as lines and shapes)", Export PDF's `blank_pages`), never pointing to the OCR tool; Export PDF of pages
  that hold no text at all is refused, nothing written, in a batch too (a batch wrote a 1-byte .md and answered "applied"); the
  refusal for scans says the file would hold only their pictures.
- **The widest of a block's written lines ends its paragraph** (`written_paragraphs`): nothing is free on the block's widest row,
  so it was judged by width alone and always ran on; it ends a paragraph when every other row of the block was broken on purpose
  and the next row does not go on in lower case ("Prepared for: Contractor's Commercial Manager, Aurora" / "Date: …" / "Contract:
  …"). The break is carried to the flowing text (`Block::written_break`): its own line joining (`flow::join_wrapped`) joined a
  full line to the next whatever the reading had found. The test now checks the Markdown written, with a wrapped paragraph that
  runs on.
- **`ocr` with `words` refuses a box reaching outside its page**, in words naming the page's size: a box in pixels or as fractions
  taken for points was added where no reader found it, and counted as added.
- **A workbook says OCR's figures for the OCR layer's pages only** (`Workbook::ocr_numbers`, `ocr_ambiguous`): a typed table beside a
  searchable scan counted all twelve figures as OCR's; the typed pages' cells that read either way keep the `decimal` next step.
- **Every Export PDF answer names the pages read from an OCR layer** (`ocr_pages`), as the workbook's did.
- **PowerPoint: the theme's body font is the PDF's**, so the table cells (which carry no typeface of their own) are set in it.
- The family name of a font is kept whatever its length (an unmarked 128-character cap, removed); three doc comments are back on
  their functions; the server's instructions no longer say export_markdown reads scanned pages by OCR.

## Item 79.6 (2026-12-14): what the simulator of item 79 found in the exports, fixed

- **A line its writer broke on purpose ends a paragraph** (`compare.rs` `written_paragraphs`): a row the next row's first word
  would have fitted on, with a word space, was broken on purpose ("Prepared for: …" / "Date: …" / "Contract: …", read before as one
  paragraph); a wrapped paragraph's rows run on. In the read and in every export. The reading block carries each row's text
  (`TextBlock::row_texts`).
- **A line-end hyphen is kept** (`grouping.rs`, `hyphen_runs_on`): "on-" + "demand" is "on-demand" (the read dropped it:
  "ondemand"); it runs on without a space only after a letter or a digit, so a dash after a space ("HIGH -") keeps its space. One
  rule for the reading blocks, the export's paragraphs, a table cell's lines and a sentence over a page break.
- **Banded row fills are read** (`measure::snap`): a box filled as a closed path of four straight sides square to the axes
  (`m l l l h f`, as Word's PDF writer draws a table's banded rows) is a filled box as `re` draws one. The sample report's light-blue
  bands: 0 fills on its table pages before, 20 on one now; its Word file shades 153 cells.
- **The exports are set in the PDF's typefaces** (`fonts::pdf::family_within`, `edit::page_font_families`): each block's family
  — the embedded font's own name, else its descriptor's `/FontFamily`, else its PostScript name without the subset tag and style.
  Word: the document's font is the body text's (`docDefaults`) and each run carries its own; PowerPoint: each run; HTML, RTF and the
  workbook: the body text's. The sample report's Word file is set in Carlito (Word and LibreOffice used a serif before).
- **A row the page break cut with text on both pages is one row** (`layout.rs`): the next page's first row has nothing in its
  first column where every other row of the table has, so its cells' text goes on in the cut row's (the report's C-010). A table
  with rows of its own whose first column is empty (a bill's notes) keeps the row. The report's tables: 87 of 87 rows, 100% of
  cells (99% before).
- **A workbook of a scan's OCR layer** says its figures are OCR's reading (`ocr_pages`; counted, to check against the page) and
  does not point to `decimal` for them.
- **The lines OCR leaves out as scan noise are named**: each page of `ocr`'s answer lists them (`left_out_as_noise`, their text
  when the document allows copying), and the warning names the first page.
- Scores on the samples after all of it: the report 100% (99%), the fitted bill 100%, the split bill 66%, the fitted milestones
  69%, the lookahead 100% (unchanged). Tests: `exported_paragraphs_end_at_a_written_break_and_keep_a_line_end_hyphen`,
  `a_box_drawn_with_lines_is_a_filled_box`, `the_exports_are_set_in_the_pdfs_typefaces`, `a_postscript_name_gives_its_family`,
  `a_row_the_break_cut_with_text_on_both_pages_is_one_row`, `a_line_end_hyphen_runs_on_and_a_dash_does_not`,
  `specks_left_out_are_named`, and the workbook note in the WHIQ scanned-pages test.

## Item 79.10 (2026-12-14): Deskew — a scan that went through the scanner at a slant is straightened
Agreed by the owner 2026-12-14 ("tilted scans — yeah agreed"): a scan tilted 15-20° must still be read normally. Measured before:
the platform's Google Vision route read a level table perfectly, at 5° gave loose lines with no table, at 15° and 20° scattered
words. Acrobat straightens such a page with Enhance Scans ▸ Deskew, which writes a new, level picture of the page.
- **`deskew` (execute; the automation tool `page_deskew`)**: each listed page (default all), a scan, becomes its picture turned by
  `degrees` about the page's centre — clockwise as shown, counter-clockwise when negative — read at the scan's own resolution (at
  most 600 dpi), blended from the four pixels around each point (`camera::turn`); the page keeps its size, so what turns past the
  edge is cut off by it and a corner the picture leaves is white. Through Replace Pages, as Enhance ▸ Camera image (the two now
  share the page's reading and the picture's encoding: `page_picture`, `picture_pdf`) and as Acrobat's: comments, links and
  bookmarks stay where they are, not turned with the picture (on a page shown turned by /Rotate they can land off their content;
  the description says so). Each page is its own undoable step, made and applied in turn, so a long scan's pictures are never
  held at once (the blind review: all of them were, before one batch); a page that fails after others were straightened names
  them. A page that is not a scan is refused in words (turning it would make its text a picture); text recognised on a page
  before goes with its old picture, and the answer says so with the way to have it again.
- First built as a turn of the page's content (a `cm`): the renderer draws a picture without `/Interpolate` by its nearest pixel,
  as the PDF asks, so the turned lines came out as steps and the bordered-table reader lost them. A new picture, as Acrobat's, has
  none of that.
- **The bordered-table reader keeps a soft band edge** (`scan_lines`, item 75's): where a dark band (a header printed white on
  navy) meets the light, the edge is the dark pixel at the meeting AND the one before it. A scan's soft edge has a pixel between
  dark and light that falls either side of the page's split from pixel to pixel, so the meeting moved between two rows in runs
  shorter than any word, none was kept, and the band's lower edge went missing over a column or two: the first row joined the
  header ("Rate 4850"). Found straightening the platform's test page at 5°, 20° and −15° (the slant Vision's whole-pixel outlines
  give is a tenth of a degree off, as any real scan's is); a scan laid a fraction of a degree askew on the glass meets it too.
- Tests: `a_turn_goes_clockwise_about_the_centre_keeps_the_size_and_leaves_white_corners`,
  `a_table_turned_level_again_keeps_its_header_bands_edge_as_a_line`; in the WHIQ scanned-pages test, the table's scan turned 12°
  and scanned again, straightened by `deskew -12`, reads as the table (its lines and words meet), the note for a page that had
  text, and the refusals (no turn, no such page, not a scan). The platform's pdfReadingFlow section 8 runs the whole page through
  Google Vision's route at 5°, 15°, 20° and −15° (three of the four lost a row before the edge fix).

## Item 77 (2026-12-18): a result handed to the next tool as a file, not retyped

- **Column select writes its rows to a file**: `text_extract` with `rect` and `path` (.tsv or .txt) writes every page's column
  rows in turn and answers `{path, rows, bytes, pages: [{page, rows}]}` without the text (the rows do not pass through the model).
  `path` without `rect`, or another extension, is refused in words (the whole page's text is doc_export_text's).
- **The comment list as a table**: `doc_export_data` with `what: "comments"` and a .csv path — Page, Id, Type, Author, Date,
  Status, Marked, Comment, Replies (Acrobat's Comments List export, Bluebeam's markups CSV); CRLF rows, text quoted, a cell that
  starts with = + - @ prefixed with ' (a spreadsheet would run it), the replies in one cell a line each as "author (date): text",
  the dates as PdfCraft's comment list shows them ("2026-12-18 06:43", sortable), not the PDF's `D:` strings. `what: "all"` with
  .csv, and comments in another format, are refused in words.
- **A command that fails puts back what it renamed** (the blind review): an existing file at an output path is renamed OLD_
  before the command runs; a command that then failed (a refusal) left it renamed with nothing new in its place, unsaid. It goes
  back to its name now; one that cannot is named in the error (`previous_files_renamed`).
- Tests: `text_extract_with_a_rect_takes_one_column`, `comments_and_form_data_travel_as_xfdf_fdf_and_text`; the restore proven
  through `pdfcraft-cli mcp` (a refused text_extract leaves rows.csv as it was; a written one answers its OLD_ copy).
