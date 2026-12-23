//! Compare files: the text differences between two open documents, a report, and the
//! differences marked as comments in the newer one.

use std::collections::HashMap;
use std::sync::Arc;

use pdfcraft_cos::ObjRef;

pub use pdfcraft_compare::{Change, Comparison, Kind, Side};
// How far Office export reads into form XObjects; `OfficeExport::truncated_pages` lists the pages
// that draw more.
pub use pdfcraft_edit::{MAX_FORM_DEPTH, MAX_FORM_VISITS};

use crate::{DocId, Edit, EditError, Markup, NewAnnotation, NoteIcon, Session, Shape};

/// Most bytes of encoded pictures one Office export prepares, counting each image object once
/// (the Word and PowerPoint writers keep at most 512 MiB of them as well).
pub const MAX_EXPORT_IMAGE_BYTES: usize = 512 << 20;

/// Acrobat's compare colours: replaced blue, inserted green, deleted red.
pub fn colour(kind: Kind) -> crate::Rgb {
    match kind {
        Kind::Replaced => [0.2, 0.45, 0.95],
        Kind::Inserted => [0.2, 0.75, 0.3],
        Kind::Deleted => [0.9, 0.25, 0.25],
    }
}

impl crate::Document {
    /// Standards ▸ Verify PDF/A: the rules the document breaks for `level`.
    pub fn pdfa_verify(&self, level: pdfcraft_preflight::Level) -> Vec<pdfcraft_preflight::Issue> {
        self.editor.as_ref().map(|e| pdfcraft_preflight::verify(&e.cos, level)).unwrap_or_default()
    }

    /// The standards the document declares (Standards panel).
    pub fn standards(&self) -> pdfcraft_preflight::Declared {
        self.editor.as_ref().map(|e| pdfcraft_preflight::declared(&e.cos)).unwrap_or_default()
    }

    /// Every word of the document in reading order, with page and box.
    pub fn words(&self) -> Vec<pdfcraft_compare::Word> {
        let config = pdfcraft_render::RenderConfig { password: self.password.as_deref().map(Arc::from), ..Default::default() };
        let mut r = pdfcraft_render::PageRenderer::new(self.bytes.clone(), config);
        let mut out = Vec::new();
        for (page, info) in self.info.pages.iter().enumerate() {
            let res = r.render(pdfcraft_render::RenderRequest { page, kind: pdfcraft_render::RequestKind::Text, scale: 1.0, ..Default::default() });
            if let Some(t) = res.text {
                out.extend(crate::js::page_words(&t, info).into_iter().map(|(text, rect)| pdfcraft_compare::Word { text, page, rect }));
            }
        }
        out
    }
}

impl Session {
    /// Compare files: the text differences from document `old` to document `new`. The result
    /// carries both documents' text, so both must allow copying it.
    pub fn compare(&self, old: DocId, new: DocId) -> Result<Comparison, EditError> {
        let a = self.get(old).ok_or(EditError::NoDocument)?;
        let b = self.get(new).ok_or(EditError::NoDocument)?;
        a.check_copying()?;
        b.check_copying()?;
        Ok(pdfcraft_compare::compare(&a.words(), &b.words()))
    }

    /// Visual compare: regions where page n of `new` looks different from page n of `old`
    /// (rendered at `dpi`), as (page, user-space box in `new`).
    pub fn compare_visual(&self, old: DocId, new: DocId, dpi: f32) -> Result<Vec<(usize, [f64; 4])>, EditError> {
        let a = self.get(old).ok_or(EditError::NoDocument)?;
        let b = self.get(new).ok_or(EditError::NoDocument)?;
        let renderer = |d: &crate::Document| {
            pdfcraft_render::PageRenderer::new(
                d.bytes.clone(),
                pdfcraft_render::RenderConfig { password: d.password.as_deref().map(Arc::from), ..Default::default() },
            )
        };
        let (mut ra, mut rb) = (renderer(a), renderer(b));
        let scale = dpi.clamp(18.0, 150.0) / 72.0;
        let mut out = Vec::new();
        for (page, info) in b.info.pages.iter().enumerate().take(a.info.pages.len()) {
            let req = pdfcraft_render::RenderRequest { page, scale, ..Default::default() };
            let (x, y) = (ra.render(req), rb.render(req));
            if x.error.is_some() || y.error.is_some() {
                continue;
            }
            let s = y.width as f32 / info.width.max(1e-3);
            for r in pdfcraft_compare::visual_regions((&y.rgba, y.width, y.height), (&x.rgba, x.width, x.height), 24) {
                let p = info.view_to_user(r[0] as f32 / s, r[1] as f32 / s);
                let q = info.view_to_user(r[2] as f32 / s, r[3] as f32 / s);
                out.push((page, [p[0].min(q[0]) as f64, p[1].min(q[1]) as f64, p[0].max(q[0]) as f64, p[1].max(q[1]) as f64]));
            }
        }
        Ok(out)
    }

    /// The compare report as a new PDF (not opened).
    pub fn compare_report(&self, old: DocId, new: DocId) -> Result<Arc<Vec<u8>>, EditError> {
        let c = self.compare(old, new)?;
        let name = |id| self.get(id).map(|d| d.name.clone()).unwrap_or_default();
        self.create_report("Compare Report", &pdfcraft_compare::report(&c, &name(old), &name(new)))
    }

    /// Mark the differences in `new` as comments: highlights over replaced and inserted text
    /// (blue, green) and a note where text was deleted (red), authored "Compare". One undoable
    /// step; returns how many comments were added.
    pub fn mark_differences(&mut self, old: DocId, new: DocId) -> Result<usize, EditError> {
        let c = self.compare(old, new)?;
        let mut edits = Vec::new();
        for ch in &c.changes {
            let color = colour(ch.kind);
            let contents = match ch.kind {
                Kind::Replaced => format!("Replaced: \"{}\" with \"{}\"", ch.old.text, ch.new.text),
                Kind::Inserted => format!("Inserted: \"{}\"", ch.new.text),
                Kind::Deleted => format!("Deleted: \"{}\"", ch.old.text),
            };
            let shape = if ch.new.rects.is_empty() {
                let Some(r) = ch.new.near else { continue };
                Shape::Note { at: [r[0], r[3]], icon: NoteIcon::Note }
            } else {
                Shape::TextMarkup {
                    kind: Markup::Highlight,
                    quads: ch.new.rects.iter().map(|r| [r[0], r[3], r[2], r[3], r[0], r[1], r[2], r[1]]).collect(),
                }
            };
            let mut style = crate::Style::default_for(&shape);
            style.color = color;
            edits.push(Edit::AddAnnotation(NewAnnotation { page: ch.new.page, shape, style, contents, author: "Compare".into() }));
        }
        let n = edits.len();
        if n > 0 {
            self.apply(new, Edit::Batch { label: "Mark differences".into(), edits })?;
        }
        Ok(n)
    }
}

/// Export a PDF ▸ Word, PowerPoint, HTML or RTF.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OfficeFormat {
    Docx,
    Pptx,
    Html,
    Rtf,
    Markdown,
}

impl OfficeFormat {
    pub fn extension(self) -> &'static str {
        match self {
            OfficeFormat::Docx => "docx",
            OfficeFormat::Pptx => "pptx",
            OfficeFormat::Html => "html",
            OfficeFormat::Rtf => "rtf",
            OfficeFormat::Markdown => "md",
        }
    }

    pub fn from_extension(ext: &str) -> Option<OfficeFormat> {
        match ext.to_ascii_lowercase().as_str() {
            "docx" => Some(OfficeFormat::Docx),
            "pptx" => Some(OfficeFormat::Pptx),
            "html" | "htm" => Some(OfficeFormat::Html),
            "rtf" => Some(OfficeFormat::Rtf),
            "md" | "markdown" => Some(OfficeFormat::Markdown),
            _ => None,
        }
    }
}

/// A Word, PowerPoint, HTML, RTF or Markdown export ([`crate::Document::export_office_checked`]).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct OfficeExport {
    /// The exported file.
    pub bytes: Vec<u8>,
    /// WHIQ (item 76): what the export left simpler than the page (a damaged page's work guards), each said once.
    pub notes: Vec<String>,
    /// Pages (0-based) that draw forms nested deeper than [`MAX_FORM_DEPTH`] or more of them
    /// than [`MAX_FORM_VISITS`], or pictures past [`MAX_EXPORT_IMAGE_BYTES`]: export stops
    /// reading there to stay bounded on hostile files, so the text and images of those forms, or
    /// those pictures, are missing from `bytes`.
    pub truncated_pages: Vec<usize>,
    /// WHIQ (item 75): searchable scans' pages (0-based) whose picture could not be rendered to find their table lines: their
    /// tables were read from the text layout.
    pub lines_unread: Vec<usize>,
    /// WHIQ (item 79): where the headings came from — "tags", "bookmarks" or "type sizes" (Word, HTML and Markdown; empty for the
    /// others).
    pub headings_from: &'static str,
    /// WHIQ (item 79): the running header and footer lines taken out of the flowing text (Word: into its header and footer).
    pub running_lines: Vec<String>,
    /// WHIQ (item 79): the pictures on the exported pages that the format leaves out (Markdown and RTF).
    pub pictures_left_out: usize,
    /// WHIQ (item 79.6): the pages (0-based) whose text is a scan's OCR layer: exported as that OCR read them.
    pub ocr_pages: Vec<usize>,
}

/// An image object prepared for Office export: its file extension and encoded bytes, or why it is
/// left out (`Err(true)`: past [`MAX_EXPORT_IMAGE_BYTES`]; `Err(false)`: it can't be encoded).
type PreparedImage = Result<(&'static str, Arc<[u8]>), bool>;

impl crate::Document {
    /// The pages as paragraphs and images (for Word, HTML and RTF export), including what
    /// form XObjects draw.
    pub fn export_pages(&self) -> Vec<pdfcraft_export::Page> {
        self.export_pages_checked(true, MAX_EXPORT_IMAGE_BYTES).0
    }

    /// [`Self::export_pages`], and the pages whose forms were left partly unread or whose
    /// pictures went past `image_budget` bytes ([`OfficeExport::truncated_pages`]). Without
    /// `images` no picture is prepared.
    pub(crate) fn export_pages_checked(&self, images: bool, image_budget: usize) -> (Vec<pdfcraft_export::Page>, Vec<usize>) {
        self.export_pages_of(0..self.info.pages.len(), images, image_budget)
    }

    /// [`Self::export_pages`] for a window of pages only (0-based indices, in the order given;
    /// indices past the end are skipped), so a reader of a 2,000-page file lays out only the pages
    /// it asks for. Without `images` no picture is prepared. Also returns the pages (of the window,
    /// 0-based document indices) whose forms were left partly unread or whose pictures went past
    /// the budget.
    pub fn export_pages_window(&self, pages: &[usize], images: bool) -> (Vec<pdfcraft_export::Page>, Vec<usize>) {
        let all = self.info.pages.len();
        self.export_pages_of(pages.iter().copied().filter(|&p| p < all), images, MAX_EXPORT_IMAGE_BYTES)
    }

    fn export_pages_of(&self, which: impl Iterator<Item = usize>, images: bool, image_budget: usize) -> (Vec<pdfcraft_export::Page>, Vec<usize>) {
        let (pages, truncated, _, _) = self.export_pages_read(which, images, image_budget, false);
        (pages, truncated)
    }

    /// [`Self::export_pages_of`]; with `scans`, a searchable scan's pages are rendered to find the table lines their picture
    /// prints (Export PDF: a read of the text does not pay for it), and the pages whose picture could not be rendered are named.
    fn export_pages_read(
        &self,
        which: impl Iterator<Item = usize>,
        images: bool,
        image_budget: usize,
        scans: bool,
    ) -> (Vec<pdfcraft_export::Page>, Vec<usize>, Vec<usize>, Vec<usize>) {
        let Some(cos) = self.editor.as_ref().map(|e| &e.cos) else { return (Vec::new(), Vec::new(), Vec::new(), Vec::new()) };
        let mut truncated = Vec::new();
        // Each image object is encoded once and shared by every place that draws it.
        let mut encoded: HashMap<ObjRef, PreparedImage> = HashMap::new();
        let mut image_bytes = image_budget;
        // WHIQ (item 75): the document rendered for its scanned pages' lines (made on the first such page), and the pages whose
        // picture could not be rendered (their tables are read from the text layout)
        let mut scan: Option<Option<pdfcraft_render::PageRenderer>> = None;
        let mut lines_unread: Vec<usize> = Vec::new();
        // WHIQ (item 79.6): the pages whose text is a scan's OCR layer (their figures are OCR's reading)
        let mut ocr_pages: Vec<usize> = Vec::new();
        // WHIQ (item 79.6): each font's typeface family, by its base font, read once for the document
        let mut families: HashMap<String, String> = HashMap::new();
        // WHIQ (item 79): the document's own headings, each page's titles and their levels: its heading tags (H1 to H6) when it is
        // tagged with them, as Acrobat's export reads a tagged PDF; otherwise its outline (bookmarks), each at its depth. A document
        // with neither has its headings judged from the type sizes.
        let which: Vec<usize> = which.collect();
        let wanted: std::collections::HashSet<usize> = which.iter().copied().collect();
        let (tagged, is_tagged) = crate::a11y::headings_where(cos, &|p| wanted.contains(&p));
        let titles: Vec<(String, u8, usize)> = if is_tagged {
            tagged.into_iter().map(|h| (h.title, h.level, h.page)).collect()
        } else {
            pdfcraft_organize::bookmarks(cos)
                .into_iter()
                // a depth past 255 counts as 255: the writers' own levels (Word's nine, HTML's and Markdown's six) are said when passed
                .filter_map(|b| Some((b.title, u8::try_from(b.path.len()).unwrap_or(u8::MAX), b.page?)))
                .collect()
        };
        let has_headings = is_tagged || !titles.is_empty();
        let headings_on = |page: usize| -> Option<Vec<(String, u8)>> {
            has_headings.then(|| titles.iter().filter(|t| t.2 == page).map(|t| (t.0.clone(), t.1)).collect())
        };
        let pages = which
            .into_iter()
            .filter_map(|i| self.info.pages.get(i).map(|info| (i, info)))
            .map(|(i, info)| {
                // Export uses the visible page in points, y up. Raw PDF coordinates include
                // CropBox offsets and precede /Rotate and /UserUnit.
                let visible_rect = |r: [f64; 4]| {
                    let a = info.user_to_view(r[0] as f32, r[1] as f32);
                    let b = info.user_to_view(r[2] as f32, r[3] as f32);
                    [a[0].min(b[0]) as f64, (info.height - a[1].max(b[1])) as f64, a[0].max(b[0]) as f64, (info.height - a[1].min(b[1])) as f64]
                };
                let crop_width = f64::from(info.crop[2] - info.crop[0]);
                let display_width = f64::from(if info.rotation % 180 == 0 { info.width } else { info.height });
                let unit = if crop_width > 0.0 && crop_width.is_finite() && display_width.is_finite() { display_width / crop_width } else { 1.0 };
                // WHIQ (item 75): the lines too, read once, for a table drawn with its borders
                let (reading, lines) = pdfcraft_edit::reading_layout(cos, i).unwrap_or_default();
                let forms_unread = reading.truncated;
                // an OCR layer over a picture (a searchable scan): its table lines are in the picture
                let ocr_layer = reading.blocks.iter().any(|b| b.invisible);
                if ocr_layer {
                    ocr_pages.push(i);
                }
                // each line's angle, as its block's (a watermark's words are turned), and whether it is an OCR layer's
                let mut turn = vec![0.0f64; lines.len()];
                let mut invisible = vec![false; lines.len()];
                for b in &reading.blocks {
                    for &l in &b.lines {
                        if let Some(t) = turn.get_mut(l) {
                            *t = turned(b.rotation - f64::from(info.rotation));
                        }
                        if let Some(v) = invisible.get_mut(l) {
                            *v = b.invisible;
                        }
                    }
                }
                if reading.blocks.iter().any(|b| !families.contains_key(&b.base_font)) {
                    for (base, family) in pdfcraft_edit::page_font_families(cos, i).unwrap_or_default() {
                        families.entry(base).or_insert(family);
                    }
                }
                let blocks = reading
                    .blocks
                    .into_iter()
                    .filter(|b| !b.text.trim().is_empty())
                    .flat_map(|b| {
                        let font = families.get(&b.base_font).cloned().unwrap_or_default();
                        let f = b.base_font.to_ascii_lowercase();
                        let (bold, italic) =
                            (f.contains("bold") || f.contains("black") || f.contains("heavy"), f.contains("italic") || f.contains("oblique"));
                        let (size, rotation) = (b.size * unit, turned(b.rotation - f64::from(info.rotation)));
                        // WHIQ (item 79.6): a paragraph ends where its writer broke a line on purpose
                        written_paragraphs(&b, &lines)
                            .into_iter()
                            .map(|(text, rect, space_around, written_break, end_lines)| pdfcraft_export::Block {
                                space_around,
                                written_break,
                                // its lines run along the page only when it is upright there
                                end_lines: end_lines.filter(|_| rotation.abs() <= 0.1).map(|[first, last]| [visible_rect(first), visible_rect(last)]),
                                text,
                                rect: visible_rect(rect),
                                size,
                                bold,
                                italic,
                                color: b.color,
                                rotation,
                                font: font.clone(),
                            })
                            .collect::<Vec<_>>()
                    })
                    .collect();
                let placed = if images { pdfcraft_edit::reading_images(cos, i).unwrap_or_default() } else { Vec::new() };
                let mut over_budget = false;
                let images = placed
                    .iter()
                    .filter_map(|im| {
                        let object = im.object?;
                        let prepared = encoded.entry(object).or_insert_with(|| {
                            let (ext, bytes) = pdfcraft_create::image_file(cos, object).map_err(|_| false)?;
                            image_bytes = image_bytes.checked_sub(bytes.len()).ok_or(true)?;
                            Ok((if ext == "jpg" { "jpg" } else { "png" }, Arc::from(bytes)))
                        });
                        over_budget |= matches!(prepared, Err(true));
                        let (ext, bytes) = prepared.clone().ok()?;
                        Some(pdfcraft_export::Image {
                            ext,
                            bytes,
                            rect: visible_rect(im.rect),
                            size: [im.matrix[0].hypot(im.matrix[1]) * unit, im.matrix[2].hypot(im.matrix[3]) * unit],
                            rotation: turned(im.matrix[1].atan2(im.matrix[0]).to_degrees() - f64::from(info.rotation)),
                        })
                    })
                    .collect();
                if forms_unread || over_budget {
                    truncated.push(i);
                }
                // The page colour (Edit a PDF ▸ Background, a producer's page fill) for formats that keep one.
                let background = pdfcraft_edit::page_background(cos, i).ok().flatten();
                // WHIQ (item 75): each line's words with their boxes (a line whose words cannot be matched to its word boxes, or
                // that reads right to left, is one word), and the page's straight drawn lines, for a table drawn with its borders
                let rtl = |s: &str| s.chars().any(|c| matches!(u32::from(c), 0x0590..=0x08FF | 0xFB1D..=0xFDFF | 0xFE70..=0xFEFC));
                let mut words = Vec::new();
                for (li, l) in lines.iter().enumerate() {
                    let parts: Vec<&str> = l.text.split_whitespace().collect();
                    if parts.is_empty() {
                        continue;
                    }
                    let f = l.base_font.to_ascii_lowercase();
                    let word = |text: &str, r: [f64; 4]| pdfcraft_export::Word {
                        text: text.to_string(),
                        rect: visible_rect(r),
                        size: l.size * unit,
                        bold: l.bold || f.contains("bold") || f.contains("black") || f.contains("heavy"),
                        italic: l.italic || f.contains("italic") || f.contains("oblique"),
                        color: l.color,
                        line: li,
                        rotation: turn.get(li).copied().unwrap_or(0.0),
                        ocr: invisible.get(li).copied().unwrap_or(false),
                        // an OCR word's letters measured in Helvetica (to part a word read across a cell's border), when each is one
                        // the standard fonts measure
                        widths: if invisible.get(li).copied().unwrap_or(false) && text.chars().all(|c| pdfcraft_fonts::win_ansi_byte(c).is_some()) {
                            let mut buf = [0u8; 4];
                            text.chars().map(|c| pdfcraft_fonts::helvetica_width(c.encode_utf8(&mut buf), 1.0)).collect()
                        } else {
                            Vec::new()
                        },
                    };
                    if parts.len() == l.ink.len() && !rtl(&l.text) {
                        words.extend(parts.iter().zip(&l.ink).map(|(t, r)| word(t, *r)));
                    } else if let Some(boxes) = (!rtl(&l.text)).then(|| word_boxes(l)).flatten().filter(|b| b.len() == parts.len()) {
                        // WHIQ (point 126): a word the PDF draws in two runs with nothing between them ("Third-" "party") is one
                        // word with one box; the line had more boxes than words and was read as one word across the cells it
                        // runs over (a table's label and its value, on one baseline)
                        words.extend(parts.iter().zip(&boxes).map(|(t, r)| word(t, *r)));
                    } else {
                        words.push(word(l.text.trim(), l.rect));
                    }
                }
                // the lines and filled boxes the page draws (a page whose drawing runs past what is read says so: rules_cut)
                let (mut rules, fills, rules_cut) = match pdfcraft_measure::snap::geometry(cos, i) {
                    Ok(g) => (
                        {
                            // WHIQ (point 126): a filled box's edge inside boxes of its own colour is not seen, and is no line
                            let mut hidden = crate::hidden_edges::hidden_edges(&g.fills);
                            // as many as the filled areas draw: a border stroked along the same edge stays
                            g.segments.iter().filter(move |[a, b]| {
                                !crate::hidden_edges::key(*a, *b).and_then(|k| hidden.get_mut(&k)).is_some_and(|n| {
                                    let hide = *n > 0;
                                    *n = n.saturating_sub(1);
                                    hide
                                })
                            })
                        }
                        .map(|[a, b]| {
                            // a segment keeps its own two ends (visible_rect would order the corners)
                            let (pa, pb) = (info.user_to_view(a[0] as f32, a[1] as f32), info.user_to_view(b[0] as f32, b[1] as f32));
                            [pa[0] as f64, (info.height - pa[1]) as f64, pb[0] as f64, (info.height - pb[1]) as f64]
                        })
                        .collect(),
                        g.fills.iter().map(|(r, colour)| (visible_rect(*r), *colour)).collect(),
                        g.truncated,
                    ),
                    Err(_) => (Vec::new(), Vec::new(), false),
                };
                // WHIQ (item 75): a searchable scan's table is printed in its picture: the lines are found in the page as OCR reads
                // it (the same picture, at the same resolution), and the words turned as the lines were if the page lies askew
                if scans && ocr_layer && !words.is_empty() {
                    match self.scan_page(&mut scan, i) {
                        Ok(Some(shot)) => {
                            let scale = shot.width as f64 / f64::from(info.width).max(1e-3);
                            let boxes: Vec<[f64; 4]> = words.iter().filter(|w| w.rotation == 0.0).map(|w| w.rect).collect();
                            let found =
                                pdfcraft_export::scan_lines(&shot.rgba, shot.width as usize, shot.height as usize, scale, info.height as f64, &boxes);
                            if found.straight.turns() {
                                for w in &mut words {
                                    w.rect = found.straight.rect(w.rect);
                                }
                            }
                            rules.extend(found.rules);
                        }
                        Ok(None) => {}
                        Err(_) => lines_unread.push(i),
                    }
                }
                pdfcraft_export::Page {
                    width: info.width as f64,
                    height: info.height as f64,
                    blocks,
                    images,
                    background,
                    words,
                    rules,
                    fills,
                    rules_cut,
                    number: i,
                    headings: headings_on(i),
                    ocr_layer,
                }
            })
            .collect();
        (pages, truncated, lines_unread, ocr_pages)
    }

    /// WHIQ (item 75): page `i` rendered as OCR reads it (its scan's own resolution, at most OCR's), for the lines its picture
    /// prints. `scan` holds the renderer, made on the first call. `Ok(None)` when there is no page `i`; an error when the page
    /// cannot be rendered (or the document written to render it).
    fn scan_page(&self, scan: &mut Option<Option<pdfcraft_render::PageRenderer>>, i: usize) -> Result<Option<pdfcraft_render::RenderedPage>, String> {
        let renderer = scan.get_or_insert_with(|| {
            let cos = &self.editor.as_ref()?.cos;
            let bytes = pdfcraft_cos::write_incremental(cos, &pdfcraft_cos::SaveOptions::default()).ok()?;
            Some(pdfcraft_render::PageRenderer::new(std::sync::Arc::new(bytes), self.config.clone()))
        });
        let Some(renderer) = renderer.as_mut() else { return Err("the document could not be written to render its pages".into()) };
        let Some(info) = self.info.pages.get(i) else { return Ok(None) };
        // as OCR reads it (the same scale): the scan's own resolution, at most OCR's; OCR's for a page with no picture (words
        // drawn as shapes). A page past the renderer's agreed 64,000,000 pixels is drawn smaller, as every render is (item 76,
        // review: this page alone was still shrunk to A4, as OCR no longer is)
        let scale = crate::ocr::read_scale(crate::ocr::native_scale(self, i), info, crate::ocr::OcrSettings::default().dpi);
        let shot = crate::guard(|| renderer.render(pdfcraft_render::RenderRequest { page: i, scale, ..Default::default() }))?;
        match shot.error {
            Some(e) => Err(e),
            None => Ok(Some(shot)),
        }
    }

    /// The document as a Word, PowerPoint, HTML or RTF file.
    pub fn export_office(&self, format: OfficeFormat) -> Vec<u8> {
        self.export_office_checked(format).bytes
    }

    /// [`Self::export_office`], and the pages whose text it had to leave out
    /// ([`OfficeExport::truncated_pages`]).
    pub fn export_office_checked(&self, format: OfficeFormat) -> OfficeExport {
        self.export_office_pages(format, None)
    }

    /// WHIQ (item 75): [`Self::export_office_checked`] of `pages` only (0-based, in the order given; `None` every page): Acrobat
    /// exports a whole file, and an agent after one table of a 300-page file would export all 300.
    pub fn export_office_pages(&self, format: OfficeFormat, pages: Option<&[usize]>) -> OfficeExport {
        // RTF and Markdown leave pictures out.
        let images = !matches!(format, OfficeFormat::Rtf | OfficeFormat::Markdown);
        let all = self.info.pages.len();
        let (pages, truncated_pages, lines_unread, ocr_pages) = match pages {
            None => self.export_pages_read(0..all, images, MAX_EXPORT_IMAGE_BYTES, true),
            Some(list) => self.export_pages_read(list.iter().copied().filter(|&p| p < all), images, MAX_EXPORT_IMAGE_BYTES, true),
        };
        let title = self.info.title.clone().unwrap_or_else(|| self.name.trim_end_matches(".pdf").to_string());
        // what the answer says: where the headings came from, the running lines taken out of the text, the pictures left out
        let flowing = matches!(format, OfficeFormat::Docx | OfficeFormat::Html | OfficeFormat::Markdown | OfficeFormat::Rtf);
        let running_lines = if flowing { pdfcraft_export::running_lines(&pages) } else { Vec::new() };
        let headings_from =
            if matches!(format, OfficeFormat::Docx | OfficeFormat::Html | OfficeFormat::Markdown) { self.headings_from() } else { "" };
        let pictures_left_out = if images { 0 } else { self.pictures_on(&pages) };
        let _ = pdfcraft_export::take_notes();
        let bytes = match format {
            OfficeFormat::Docx => pdfcraft_export::docx(&pages, &title),
            OfficeFormat::Pptx => pdfcraft_export::pptx(&pages, &title),
            OfficeFormat::Html => pdfcraft_export::html(&pages, &title).into_bytes(),
            OfficeFormat::Rtf => pdfcraft_export::rtf(&pages).into_bytes(),
            OfficeFormat::Markdown => pdfcraft_export::markdown(&pages).into_bytes(),
        };
        let notes = pdfcraft_export::take_notes();
        OfficeExport { bytes, truncated_pages, lines_unread, headings_from, running_lines, pictures_left_out, ocr_pages, notes }
    }

    /// WHIQ (item 79): where an export's headings come from: the document's heading tags, else its bookmarks, else type sizes.
    fn headings_from(&self) -> &'static str {
        let Some(cos) = self.editor.as_ref().map(|e| &e.cos) else { return "type sizes" };
        if crate::a11y::headings_where(cos, &|_| false).1 {
            "tags"
        } else if pdfcraft_organize::bookmarks(cos).iter().any(|b| b.page.is_some()) {
            "bookmarks"
        } else {
            "type sizes"
        }
    }

    /// WHIQ (item 79): the pictures the exported `pages` draw (a scanned page's own picture among them).
    fn pictures_on(&self, pages: &[pdfcraft_export::Page]) -> usize {
        let Some(cos) = self.editor.as_ref().map(|e| &e.cos) else { return 0 };
        pages.iter().map(|p| pdfcraft_edit::reading_images(cos, p.number).map_or(0, |v| v.len())).sum()
    }
}

/// WHIQ (item 79): how a workbook lays the document out (Acrobat's Excel export settings).
pub use pdfcraft_export::Sheets;

/// WHIQ (item 79): an Excel workbook export ([`crate::Document::export_workbook_pages`]).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct WorkbookExport {
    /// The workbook and what its answer says (its sheets, the decimal separator, the cells that stayed text …).
    pub workbook: pdfcraft_export::Workbook,
    /// As [`OfficeExport::truncated_pages`].
    pub truncated_pages: Vec<usize>,
    /// As [`OfficeExport::lines_unread`].
    pub lines_unread: Vec<usize>,
    /// As [`OfficeExport::running_lines`] (a worksheet for each table, or one for the document).
    pub running_lines: Vec<String>,
    /// The pictures on the exported pages: a workbook holds none.
    pub pictures_left_out: usize,
    /// WHIQ (item 79.6): the exported pages (0-based) whose text is a scan's OCR layer: their figures are OCR's reading.
    pub ocr_pages: Vec<usize>,
    /// WHIQ (item 76): as [`OfficeExport::notes`].
    pub notes: Vec<String>,
}

impl crate::Document {
    /// WHIQ (item 79): Export PDF ▸ Spreadsheet ▸ Excel Workbook of `pages` (0-based, in the order given; `None` every page), as
    /// Acrobat's: a worksheet for each table, each page or one for the document (`sheets`); `decimal` the decimal separator the
    /// figures are read with (`None`: the one the document's own figures show). Pictures are not part of a workbook.
    pub fn export_workbook_pages(&self, pages: Option<&[usize]>, sheets: pdfcraft_export::Sheets, decimal: Option<char>) -> WorkbookExport {
        let all = self.info.pages.len();
        let (pages, truncated_pages, lines_unread, ocr_pages) = match pages {
            None => self.export_pages_read(0..all, false, MAX_EXPORT_IMAGE_BYTES, true),
            Some(list) => self.export_pages_read(list.iter().copied().filter(|&p| p < all), false, MAX_EXPORT_IMAGE_BYTES, true),
        };
        let title = self.info.title.clone().unwrap_or_else(|| self.name.trim_end_matches(".pdf").to_string());
        let running_lines = if sheets == Sheets::Page { Vec::new() } else { pdfcraft_export::running_lines(&pages) };
        let pictures_left_out = self.pictures_on(&pages);
        let _ = pdfcraft_export::take_notes();
        let workbook = pdfcraft_export::xlsx(&pages, sheets, decimal, &title);
        WorkbookExport { workbook, truncated_pages, lines_unread, running_lines, pictures_left_out, ocr_pages, notes: pdfcraft_export::take_notes() }
    }
}

/// WHIQ (item 79.6): a reading block as the paragraphs its writer made — each one's text, its box (user space), whether the
/// source had a word space before and after it, and whether it ends at a line its writer broke on purpose. A row the next row's first word would have fitted on, with a word space, was broken
/// on purpose ("Prepared for: …" / "Date: …" / "Contract: …"), so a paragraph ends after it; the rows of a wrapped paragraph run on
/// (a row that ends in a hyphen always does). The block's own width is the measure: the rows' widest. Upright blocks only: a
/// turned block keeps its rows together.
fn written_paragraphs(
    b: &pdfcraft_edit::TextBlock,
    lines: &[pdfcraft_edit::TextLine],
) -> Vec<(String, [f64; 4], [bool; 2], bool, Option<[[f64; 4]; 2]>)> {
    // WHIQ (point 126): each visual row's box, and of rows `from..=to` the first's and the last's when there are several (a run
    // that goes on along the paragraph's last line starts where that line ends)
    let row_boxes: Vec<Option<[f64; 4]>> = b
        .rows
        .iter()
        .map(|r| {
            r.iter().filter_map(|&i| lines.get(i)).map(|l| l.rect).reduce(|a, c| [a[0].min(c[0]), a[1].min(c[1]), a[2].max(c[2]), a[3].max(c[3])])
        })
        .collect();
    let end_lines = |from: usize, to: usize| match (row_boxes.get(from).copied().flatten(), row_boxes.get(to).copied().flatten()) {
        (Some(first), Some(last)) if to > from => Some([first, last]),
        _ => None,
    };
    let whole = || {
        vec![(
            b.text.clone(),
            b.rect,
            [b.editor_text.starts_with(char::is_whitespace), b.editor_text.ends_with(char::is_whitespace)],
            false,
            end_lines(0, b.rows.len().saturating_sub(1)),
        )]
    };
    let texts: Vec<&str> = b.row_texts.iter().map(String::as_str).collect();
    if b.rows.len() < 2 || texts.len() != b.rows.len() || b.rotation.abs() > 0.1 {
        return whole();
    }
    let rows: Vec<Vec<&pdfcraft_edit::TextLine>> = b.rows.iter().map(|r| r.iter().filter_map(|&i| lines.get(i)).collect()).collect();
    if rows.iter().any(Vec::is_empty) {
        return whole();
    }
    let span = |r: &[&pdfcraft_edit::TextLine]| r.iter().fold([f64::INFINITY, f64::NEG_INFINITY], |s, l| [s[0].min(l.rect[0]), s[1].max(l.rect[2])]);
    let (left, right) = rows.iter().map(|r| span(r)).fold((f64::INFINITY, f64::NEG_INFINITY), |(a, z), s| (a.min(s[0]), z.max(s[1])));
    let rtl = pdfcraft_export::reads_right_to_left(texts.iter().copied());
    let mut breaks = Vec::new();
    for k in 0..rows.len() - 1 {
        if pdfcraft_export::hyphen_runs_on(texts[k].trim_end()) {
            continue;
        }
        // the next row's first word as read: its leftmost word box (its rightmost, right to left)
        let inks = rows[k + 1].iter().flat_map(|l| l.ink.iter());
        let first = if rtl { inks.max_by(|a, c| a[2].total_cmp(&c[2])) } else { inks.min_by(|a, c| a[0].total_cmp(&c[0])) };
        let Some(first) = first else { continue };
        let row = span(&rows[k]);
        let free = if rtl { row[0] - left } else { right - row[1] };
        // a word space: a quarter of the type size (most fonts' space is 0.25–0.28 em)
        let space = rows[k].iter().map(|l| l.size).fold(0.0, f64::max) * 0.25;
        if free > (first[2] - first[0]) + space {
            breaks.push(k);
        }
    }
    // the widest row is the measure itself, so nothing is free on it: it was broken on purpose too when the block is written lines
    // — every other row it holds was broken on purpose (one at least) — and its next row does not go on in lower case
    let widest = |k: usize| {
        let r = span(&rows[k]);
        if rtl { r[0] <= left } else { r[1] >= right }
    };
    let others: Vec<usize> = (0..rows.len() - 1).filter(|&k| !widest(k)).collect();
    if !others.is_empty() && others.iter().all(|k| breaks.contains(k)) {
        for k in (0..rows.len() - 1).filter(|&k| widest(k)) {
            let goes_on = texts[k + 1].trim_start().starts_with(char::is_lowercase);
            if !pdfcraft_export::hyphen_runs_on(texts[k].trim_end()) && !goes_on {
                breaks.push(k);
            }
        }
        breaks.sort_unstable();
    }
    if breaks.is_empty() {
        return whole();
    }
    let mut out = Vec::new();
    let mut start = 0;
    for end in breaks.into_iter().chain([rows.len() - 1]) {
        let mut text = String::new();
        for t in &texts[start..=end] {
            if !text.is_empty() && !pdfcraft_export::hyphen_runs_on(&text) {
                text.push(' ');
            }
            text.push_str(t);
        }
        let rect = rows[start..=end].iter().flatten().fold([f64::INFINITY, f64::INFINITY, f64::NEG_INFINITY, f64::NEG_INFINITY], |r, l| {
            [r[0].min(l.rect[0]), r[1].min(l.rect[1]), r[2].max(l.rect[2]), r[3].max(l.rect[3])]
        });
        // the source's own spaces around it: the editor text's, at the block's ends; none inside it (a row ends a line there)
        let editor = b.editor_text.as_str();
        let around = [start == 0 && editor.starts_with(char::is_whitespace), end == rows.len() - 1 && editor.ends_with(char::is_whitespace)];
        // a paragraph that ends before the block's last row ends where its writer broke the line
        out.push((text, rect, around, end < rows.len() - 1, end_lines(start, end)));
        start = end + 1;
    }
    out
}

/// WHIQ (item 75): an angle in degrees as the turn it is, in (-180, 180] (text on a page shown turned by 270° is upright at 0,
/// not at -360).
fn turned(degrees: f64) -> f64 {
    let r = degrees.rem_euclid(360.0);
    if r > 180.0 { r - 360.0 } else { r }
}

#[cfg(test)]
mod turn_tests {
    /// Text on a page shown turned by 270° is upright (its matrix's -90° less the page's 270° is -360°, a whole turn).
    #[test]
    fn a_whole_turn_is_upright() {
        assert_eq!(super::turned(-90.0 - 270.0), 0.0);
        assert_eq!(super::turned(270.0), -90.0);
        assert_eq!(super::turned(-180.0), 180.0);
        assert_eq!(super::turned(45.0 - 360.0), 45.0);
    }
}

/// WHIQ (point 126): a line's word boxes as its words read: each run's boxes, and a run that goes on from the one before with no
/// space between (the rest of a word the PDF drew in two runs) joined to that word's box. `None` when a run's own words and
/// boxes do not match, or the line's runs are not known (its text was put into another order).
fn word_boxes(l: &pdfcraft_edit::TextLine) -> Option<Vec<[f64; 4]>> {
    let mut out: Vec<[f64; 4]> = Vec::new();
    let mut ends_word = true;
    let mut any = false;
    for (text, ink, spaced) in l.runs() {
        any = true;
        let parts = text.split_whitespace().count();
        if parts != ink.len() {
            return None;
        }
        let mut ink = ink.iter().copied();
        let joined = !spaced && !ends_word && !text.starts_with(char::is_whitespace);
        if joined && let (Some(last), Some(first)) = (out.last_mut(), ink.next()) {
            *last = [last[0].min(first[0]), last[1].min(first[1]), last[2].max(first[2]), last[3].max(first[3])];
        }
        out.extend(ink);
        // a run of spaces alone ends the word before it
        if !text.is_empty() {
            ends_word = text.ends_with(char::is_whitespace);
        }
    }
    any.then_some(out)
}
