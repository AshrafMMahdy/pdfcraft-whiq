use super::{Args, Automation, Result, ToolError, Value, child, failed, json, unused, write_atomic};

impl Automation {
    pub(crate) fn doc_export_office(&self, a: &Args) -> Result<Value> {
        let path = self.resolve(a.str("path")?, true)?;
        let ext = path.extension().map(|e| e.to_string_lossy().into_owned()).unwrap_or_default();
        // WHIQ (item 79): a workbook takes how its worksheets are laid out, and may take the decimal separator
        if let Some((layout, decimal)) = workbook_args(&ext, a.opt_str("sheets")?, a.opt_str("decimal")?)? {
            return self.doc_export_workbook(a, &path, layout, decimal);
        }
        let format = pdfcraft_engine::compare::OfficeFormat::from_extension(&ext)
            .ok_or_else(|| ToolError::InvalidArgs(format!("unsupported extension {ext:?} (docx, pptx, xlsx, html, rtf or md)")))?;
        // WHIQ (item 75): only the pages asked for
        let pages = if a.get("pages").is_some_and(|v| !v.is_null()) { Some(self.pages(a, "pages")?) } else { None };
        let export = self.doc_to_copy(a)?.export_office_pages(format, pages.as_deref());
        write_atomic(&path, &export.bytes)?;
        // Text left out to keep a hostile page bounded is said, not silent (#3120).
        let truncated: Vec<usize> = export.truncated_pages.iter().map(|p| p.saturating_add(1)).collect();
        let mut out = json!({ "path": path.to_string_lossy(), "bytes": export.bytes.len(), "format": format.extension(),
            "truncated": !truncated.is_empty(), "truncated_pages": truncated });
        // WHIQ (item 79): where the headings came from; the running lines out of the text; the pictures the format leaves out
        if !export.headings_from.is_empty() {
            out["headings_from"] = json!(export.headings_from);
        }
        // WHIQ (item 79.6): the pages whose text is a scan's OCR layer, exported as that OCR read them
        if !export.ocr_pages.is_empty() {
            out["ocr_pages"] = json!(export.ocr_pages.iter().map(|p| p.saturating_add(1)).collect::<Vec<_>>());
        }
        let mut notes = running_and_pictures(
            &export.running_lines,
            format == pdfcraft_engine::compare::OfficeFormat::Docx,
            export.pictures_left_out,
            if format == pdfcraft_engine::compare::OfficeFormat::Rtf { "an RTF file" } else { "a Markdown file" },
        );
        if !export.running_lines.is_empty() {
            out["running_lines"] = json!(export.running_lines);
        }
        if !notes.is_empty() {
            out["notes"] = json!(std::mem::take(&mut notes));
        }
        if !export.truncated_pages.is_empty() {
            use pdfcraft_engine::compare::{MAX_FORM_DEPTH, MAX_FORM_VISITS};
            out["warnings"] = json!([format!(
                "forms nested more than {MAX_FORM_DEPTH} deep, or past the first {MAX_FORM_VISITS} forms of a page (forms the page draws itself count too), were left out on the pages in truncated_pages: their text and images are missing from the export, although the viewer may still show them"
            )]);
        }
        // WHIQ (item 76): what the export left simpler than a damaged page (its work guards), said
        if !export.notes.is_empty() {
            let mut w = out.get("warnings").and_then(Value::as_array).cloned().unwrap_or_default();
            w.extend(export.notes.iter().map(|n| json!(n)));
            out["warnings"] = json!(w);
        }
        // WHIQ (item 75): a searchable scan whose picture could not be rendered: its tables come from the text layout, said
        if !export.lines_unread.is_empty() {
            let pages: Vec<usize> = export.lines_unread.iter().map(|p| p.saturating_add(1)).collect();
            out["lines_unread_pages"] = json!(pages);
            let mut w = out.get("warnings").and_then(Value::as_array).cloned().unwrap_or_default();
            w.push(json!(format!(
                "the picture of page(s) {} (scanned, with a text layer) could not be rendered, so the table lines it prints were not read: their tables were laid out from the text alone; check them against the page (render it)",
                pages.iter().map(usize::to_string).collect::<Vec<_>>().join(", ")
            )));
            out["warnings"] = json!(w);
        }
        Ok(out)
    }

    /// WHIQ (item 79): Export PDF ▸ Spreadsheet ▸ Excel Workbook, as Acrobat's.
    fn doc_export_workbook(
        &self,
        a: &Args,
        path: &std::path::Path,
        layout: pdfcraft_engine::compare::Sheets,
        decimal: Option<char>,
    ) -> Result<Value> {
        let pages = if a.get("pages").is_some_and(|v| !v.is_null()) { Some(self.pages(a, "pages")?) } else { None };
        let export = self.doc_to_copy(a)?.export_workbook_pages(pages.as_deref(), layout, decimal);
        let w = &export.workbook;
        if w.sheets.is_empty() {
            return Err(ToolError::InvalidArgs(
                "the pages hold no table, so with sheets \"table\" the workbook would have no worksheet and nothing was written: send sheets \"page\" or \"document\" to put the pages' text lines in it".into(),
            ));
        }
        write_atomic(path, &w.bytes)?;
        let truncated: Vec<usize> = export.truncated_pages.iter().map(|p| p.saturating_add(1)).collect();
        let mut out = json!({ "path": path.to_string_lossy(), "bytes": w.bytes.len(), "format": "xlsx", "sheets": w.sheets,
            "truncated": !truncated.is_empty(), "truncated_pages": truncated });
        if let Some(d) = w.decimal {
            out["decimal"] = json!(d.to_string());
        }
        let mut notes: Vec<String> = Vec::new();
        if !export.running_lines.is_empty() {
            out["running_lines"] = json!(export.running_lines);
        }
        notes.extend(running_and_pictures(&export.running_lines, false, export.pictures_left_out, "a workbook"));
        // WHIQ (item 79.6): a scan's OCR text layer: its figures are OCR's reading, and OCR mixes the separators up, so the
        // decimal separator is no cure there — the page is
        let ocr: Vec<usize> = export.ocr_pages.iter().map(|p| p.saturating_add(1)).collect();
        let (ocr_n, ocr_spec) = (if ocr.len() == 1 { "page" } else { "pages" }, ocr.iter().map(usize::to_string).collect::<Vec<_>>().join(", "));
        if !ocr.is_empty() {
            out["ocr_pages"] = json!(ocr);
        }
        if w.ocr_numbers > 0 {
            notes.push(format!(
                "{} {} on {ocr_n} {ocr_spec} became numbers as OCR read {} (the text there is a scan's OCR layer: a digit or a separator may be misread): check them against the page (a total against its items catches most)",
                w.ocr_numbers,
                if w.ocr_numbers == 1 { "figure" } else { "figures" },
                if w.ocr_numbers == 1 { "it" } else { "them" },
            ));
        }
        if w.ambiguous > 0 {
            // the cells of a scan's OCR layer are checked against the page (decimal reads every such figure one way); the others
            // are read as numbers with decimal
            let typed = w.ambiguous.saturating_sub(w.ocr_ambiguous);
            let next = match (typed, w.ocr_ambiguous) {
                (_, 0) => "send decimal \".\" or \",\" to read them as numbers".to_string(),
                (0, _) => format!(
                    "the text of {ocr_n} {ocr_spec} is a scan's OCR layer, where a separator may be misread, so check them against the page (decimal reads every such figure one way)"
                ),
                (t, o) => format!(
                    "{o} of them on {ocr_n} {ocr_spec}, a scan's OCR layer where a separator may be misread: check those against the page; for the other {t}, send decimal \".\" or \",\" to read them as numbers"
                ),
            };
            notes.push(format!(
                "{} {} (such as {:?}) stayed text: the document's figures do not show whether \",\" or \".\" is its decimal separator, and {} reads either way; {next}",
                w.ambiguous,
                if w.ambiguous == 1 { "cell" } else { "cells" },
                w.ambiguous_first.as_deref().unwrap_or(""),
                if w.ambiguous == 1 { "it" } else { "each" }
            ));
        }
        if w.text_left_out > 0 {
            notes.push(format!(
                "{} {} of text outside the tables {} not in the workbook (sheets \"table\" holds the tables only); send sheets \"page\" or \"document\" to have {} too",
                w.text_left_out,
                if w.text_left_out == 1 { "paragraph" } else { "paragraphs" },
                if w.text_left_out == 1 { "is" } else { "are" },
                if w.text_left_out == 1 { "it" } else { "them" }
            ));
        }
        if w.long_cells > 0 {
            notes.push(format!(
                "{} {} longer than a cell holds (Excel's 32,767 characters): the rest of each goes on in the cells below it",
                w.long_cells,
                if w.long_cells == 1 { "text was" } else { "texts were" }
            ));
        }
        if w.long_figures > 0 {
            notes.push(format!(
                "{} {} more digits than Excel keeps (15) and stayed text, so that no digit is lost (a reference or account number)",
                w.long_figures,
                if w.long_figures == 1 { "figure has" } else { "figures have" }
            ));
        }
        for (name, more) in &w.continued {
            let more: Vec<String> = more.iter().map(|m| format!("{m:?}")).collect();
            notes.push(format!("worksheet {name:?} is longer than a worksheet holds (Excel's 1,048,576 rows): it goes on in {}", more.join(", ")));
        }
        if !notes.is_empty() {
            out["notes"] = json!(notes);
        }
        if !export.truncated_pages.is_empty() {
            use pdfcraft_engine::compare::{MAX_FORM_DEPTH, MAX_FORM_VISITS};
            out["warnings"] = json!([format!(
                "forms nested more than {MAX_FORM_DEPTH} deep, or past the first {MAX_FORM_VISITS} forms of a page (forms the page draws itself count too), were left out on the pages in truncated_pages: their text is missing from the export, although the viewer may still show them"
            )]);
        }
        if !export.notes.is_empty() {
            let mut w = out.get("warnings").and_then(Value::as_array).cloned().unwrap_or_default();
            w.extend(export.notes.iter().map(|n| json!(n)));
            out["warnings"] = json!(w);
        }
        if !export.lines_unread.is_empty() {
            let pages: Vec<usize> = export.lines_unread.iter().map(|p| p.saturating_add(1)).collect();
            out["lines_unread_pages"] = json!(pages);
            let mut w = out.get("warnings").and_then(Value::as_array).cloned().unwrap_or_default();
            w.push(json!(format!(
                "the picture of page(s) {} (scanned, with a text layer) could not be rendered, so the table lines it prints were not read: their tables were laid out from the text alone; check them against the page (render it)",
                pages.iter().map(usize::to_string).collect::<Vec<_>>().join(", ")
            )));
            out["warnings"] = json!(w);
        }
        Ok(out)
    }

    fn pdfa_level(&self, a: &Args) -> Result<pdfcraft_engine::pdfa::Level> {
        let l = a.opt_str("level")?.unwrap_or("2b");
        pdfcraft_engine::pdfa::Level::from_id(l).ok_or_else(|| ToolError::InvalidArgs(format!("unknown PDF/A level {l:?} (2b or 3b)")))
    }

    pub(crate) fn pdfa_verify(&self, a: &Args) -> Result<Value> {
        let level = self.pdfa_level(a)?;
        let doc = self.doc(a)?;
        let issues: Vec<Value> = doc
            .pdfa_verify(level)
            .iter()
            .map(|i| json!({ "clause": i.clause, "message": i.message, "page": i.page.map(|p| p + 1), "fixable": i.fixable }))
            .collect();
        let d = doc.standards();
        Ok(json!({
            "level": level.label(),
            "compliant": issues.is_empty(),
            "issues": issues,
            "declared": { "pdfa": d.pdfa.map(|(p, c)| format!("PDF/A-{p}{}", c.to_lowercase())), "pdfua": d.pdfua, "output_intents": d.output_intents },
        }))
    }

    pub(crate) fn print_readiness(&self, a: &Args) -> Result<Value> {
        let report = self.doc(a)?.print_readiness();
        let findings: Vec<Value> =
            report.findings.iter().map(|f| json!({ "id": f.id, "severity": f.severity, "message": f.message, "page": f.page })).collect();
        let pages: Vec<Value> = report
            .pages
            .iter()
            .map(|p| {
                json!({
                    "page": p.page,
                    "media_mm": p.media_mm,
                    "crop_mm": p.crop_mm,
                    "trim_mm": p.trim_mm,
                    "bleed_mm": p.bleed_mm,
                    "trim_set": p.trim_set,
                    "bleed_set": p.bleed_set,
                    "bleed_margin_mm": p.bleed_margin_mm,
                })
            })
            .collect();
        let images: Vec<Value> = report
            .images
            .iter()
            .map(|image| {
                json!({
                    "page": image.page,
                    "name": image.name,
                    "ppi": image.ppi,
                    "pixels": image.pixels,
                    "size_mm": image.size_mm,
                })
            })
            .collect();
        let pdfa: Vec<Value> = report
            .pdfa_issues
            .iter()
            .map(|issue| json!({ "clause": issue.clause, "message": issue.message, "page": issue.page.map(|p| p + 1) }))
            .collect();
        Ok(json!({
            "text": report.text(),
            "findings": findings,
            "pages": pages,
            "images": images,
            "output_intents": report.output_intents,
            "fonts_not_embedded": report.fonts_not_embedded,
            "pdfa_issues": pdfa,
            "resolution_unknown": report.resolution_unknown,
        }))
    }

    pub(crate) fn pdfa_convert(&mut self, a: &Args) -> Result<Value> {
        let level = self.pdfa_level(a)?;
        let id = self.doc(a)?.id;
        self.session.apply(id, pdfcraft_engine::Edit::ConvertPdfA { level }).map_err(failed)?;
        self.pdfa_verify(a)
    }

    pub(crate) fn action_list(&self) -> Result<Value> {
        use pdfcraft_engine::actions::{Step, builtin};
        let step_json = |s: &Step| json!({ "step": s.id(), "arg": s.arg() });
        let actions: Vec<Value> = builtin()
            .iter()
            .map(|a| json!({ "name": a.name, "description": a.description, "steps": a.steps.iter().map(step_json).collect::<Vec<_>>() }))
            .collect();
        let steps: Vec<Value> = Step::all().iter().map(|s| json!({ "step": s.id(), "label": s.label(), "takes_arg": s.arg().is_some() })).collect();
        Ok(json!({ "actions": actions, "steps": steps }))
    }

    pub(crate) fn action_run(&mut self, a: &Args) -> Result<Value> {
        use pdfcraft_engine::actions::{Action, Step, builtin, run_on};
        let action = if let Some(name) = a.opt_str("action")? {
            builtin()
                .into_iter()
                .find(|x| x.name.eq_ignore_ascii_case(name))
                .ok_or_else(|| ToolError::InvalidArgs(format!("no built-in action {name:?}")))?
        } else {
            let items = a.get("steps").and_then(Value::as_array).ok_or_else(|| ToolError::InvalidArgs("give action or steps".into()))?;
            let steps = items
                .iter()
                .map(|it| {
                    let id = it["step"].as_str().unwrap_or("");
                    Step::from_id(id, it["arg"].as_str().unwrap_or("")).ok_or_else(|| ToolError::InvalidArgs(format!("unknown step {id:?}")))
                })
                .collect::<Result<Vec<_>>>()?;
            Action { name: "Custom".into(), description: String::new(), steps, builtin: false }
        };
        let folder = self.resolve(a.str("folder")?, true)?;
        std::fs::create_dir_all(&folder).map_err(|e| failed(e.to_string()))?;
        let mut out = Vec::new();
        for p in a.strs("paths")? {
            let name = std::path::Path::new(p).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| "document.pdf".into());
            let result = self
                .resolve(p, false)
                .map_err(|e| e.to_string())
                .and_then(|src| crate::read_input_bytes(&src).map_err(|e| e.to_string()))
                .and_then(|bytes| run_on(&action, &name, std::sync::Arc::new(bytes), |_, _| {}));
            out.push(match result {
                Ok(r) => {
                    let target = child(&folder, &name);
                    let target = if target.exists() {
                        let stem =
                            std::path::Path::new(&name).file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_else(|| "document".into());
                        unused(&folder, &stem)
                    } else {
                        target
                    };
                    if target.exists() {
                        return Err(failed(format!("{}: no unused output name available", target.display())));
                    }
                    write_atomic(&target, &r.bytes)?;
                    json!({ "path": p, "output": target.to_string_lossy(), "log": r.log })
                }
                Err(e) => json!({ "path": p, "error": e }),
            });
        }
        Ok(json!({ "action": action.name, "files": out }))
    }

    fn compare_ids(&self, a: &Args) -> Result<(pdfcraft_engine::DocId, pdfcraft_engine::DocId)> {
        let new = self.doc(a)?.id;
        let other = a.int("other")?;
        let old = u64::try_from(other)
            .ok()
            .and_then(|o| self.session.get(pdfcraft_engine::DocId(o)))
            .map(|d| d.id)
            .ok_or_else(|| ToolError::InvalidArgs(format!("no open document {other}")))?;
        Ok((old, new))
    }

    pub(crate) fn doc_compare(&self, a: &Args) -> Result<Value> {
        use pdfcraft_engine::compare::Kind;
        let (old, new) = self.compare_ids(a)?;
        let c = self.session.compare(old, new).map_err(failed)?;
        let limit = a.opt_int("limit")?.unwrap_or(500).max(1) as usize;
        let r2 = |r: &[f64; 4]| r.map(|v| (v * 100.0).round() / 100.0);
        let side =
            |s: &pdfcraft_engine::compare::Side| json!({ "text": s.text, "page": s.page + 1, "rects": s.rects.iter().map(r2).collect::<Vec<_>>() });
        let list: Vec<Value> = c
            .changes
            .iter()
            .take(limit)
            .map(|ch| json!({ "kind": ch.kind.label().to_lowercase(), "old": side(&ch.old), "new": side(&ch.new) }))
            .collect();
        let visual: Vec<Value> = if a.opt_bool("visual")?.unwrap_or(false) {
            self.session.compare_visual(old, new, 72.0).map_err(failed)?.iter().map(|(p, r)| json!({ "page": p + 1, "rect": r2(r) })).collect()
        } else {
            Vec::new()
        };
        Ok(json!({
            "visual": visual,
            "identical": c.identical(),
            "replaced": c.count(Kind::Replaced),
            "inserted": c.count(Kind::Inserted),
            "deleted": c.count(Kind::Deleted),
            "old_words": c.old_words,
            "new_words": c.new_words,
            "changes": list,
        }))
    }

    pub(crate) fn doc_compare_report(&self, a: &Args) -> Result<Value> {
        let (old, new) = self.compare_ids(a)?;
        let bytes = self.session.compare_report(old, new).map_err(failed)?;
        let path = self.resolve(a.str("path")?, true)?;
        write_atomic(&path, &bytes)?;
        Ok(json!({ "path": path.to_string_lossy(), "bytes": bytes.len() }))
    }

    pub(crate) fn doc_compare_mark(&mut self, a: &Args) -> Result<Value> {
        let (old, new) = self.compare_ids(a)?;
        let n = self.session.mark_differences(old, new).map_err(failed)?;
        Ok(json!({ "comments": n }))
    }
}

/// WHIQ (item 79): for a path ending in `ext`, a workbook's `sheets` (required: how its worksheets are laid out) and `decimal`
/// (optional: the decimal separator its figures are read with), checked — `None` for another format, which takes neither. The WHIQ
/// layer checks them with this before the pages are read.
pub(crate) fn workbook_args(
    ext: &str,
    sheets: Option<&str>,
    decimal: Option<&str>,
) -> Result<Option<(pdfcraft_engine::compare::Sheets, Option<char>)>> {
    use pdfcraft_engine::compare::Sheets;
    if !ext.eq_ignore_ascii_case("xlsx") {
        if sheets.is_some() || decimal.is_some() {
            return Err(ToolError::InvalidArgs(format!(
                "`sheets` and `decimal` are a workbook's (a path ending in .xlsx); this export is .{ext}, so nothing was exported: send them only with a .xlsx path"
            )));
        }
        return Ok(None);
    }
    let layout = match sheets {
        Some("table") => Sheets::Table,
        Some("page") => Sheets::Page,
        Some("document") => Sheets::Document,
        Some(other) => {
            return Err(ToolError::InvalidArgs(format!(
                "`sheets` takes \"table\", \"page\" or \"document\"; it was sent as {other:?}, so nothing was exported"
            )));
        }
        None => {
            return Err(ToolError::InvalidArgs(
                "a workbook needs `sheets`, how its worksheets are laid out, so nothing was exported: \"table\" (a worksheet for each table, the text outside them left out), \"page\" (one for each page) or \"document\" (one for the whole document)".into(),
            ));
        }
    };
    let decimal = match decimal {
        None => None,
        Some(".") => Some('.'),
        Some(",") => Some(','),
        Some(other) => {
            return Err(ToolError::InvalidArgs(format!(
                "`decimal` takes \".\" or \",\", the document's decimal separator; it was sent as {other:?}, so nothing was exported (leave it out to read it from the document's own figures)"
            )));
        }
    };
    Ok(Some((layout, decimal)))
}

/// WHIQ (item 79): the notes on the running header and footer lines taken out of the text (`word`: into Word's header and footer)
/// and on the pictures the format (`holder`: "a workbook" …) leaves out.
fn running_and_pictures(running: &[String], word: bool, pictures: usize, holder: &str) -> Vec<String> {
    let mut notes = Vec::new();
    if !running.is_empty() {
        let n = running.len();
        let (lines, are) = if n == 1 { ("line", "is") } else { ("lines", "are") };
        notes.push(if word {
            format!("{n} {lines} repeated at the top or foot of the pages (running_lines) {are} Word's header and footer, not part of the text")
        } else {
            format!("{n} {lines} repeated at the top or foot of the pages (running_lines) {are} left out of the text")
        });
    }
    if pictures > 0 {
        let (p, are) = if pictures == 1 { ("picture", "is") } else { ("pictures", "are") };
        notes.push(format!(
            "{pictures} {p} on these pages (a scanned page's own picture among them) {are} not in {holder}: export to .docx or .html to keep them"
        ));
    }
    notes
}
