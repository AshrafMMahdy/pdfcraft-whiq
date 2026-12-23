use super::Zip;
use super::as_html::esc;
use super::layout::{Align, COL_TOL, Furniture, Image, Item, Page, Run, Table, body_size, items_without, running};

/// A colour's 8-bit sRGB components (NaN and out-of-range values clamp; NaN reads as 0).
pub(crate) fn rgb8(c: [f64; 3]) -> [u8; 3] {
    // The value is clamped to 0..=255 before the cast, so it cannot truncate.
    c.map(|v| if v.is_finite() { (v.clamp(0.0, 1.0) * 255.0).round() as u8 } else { 0 })
}

/// The colour as `RRGGBB`, or `None` for black (the default every format already uses).
pub(crate) fn hex(c: [f64; 3]) -> Option<String> {
    let [r, g, b] = rgb8(c);
    (r | g | b != 0).then(|| format!("{r:02X}{g:02X}{b:02X}"))
}

/// A formatted text run (shared by paragraphs and table cells); `font` its typeface family, set on the run when there is one (WHIQ
/// item 79.6: a run with none takes the document's, its body text's).
fn run_xml(text: &str, size: f64, bold: bool, italic: bool, color: [f64; 3], font: &str) -> String {
    let mut rpr = String::new();
    if !font.is_empty() {
        let f = esc(font);
        rpr.push_str(&format!("<w:rFonts w:ascii=\"{f}\" w:hAnsi=\"{f}\" w:cs=\"{f}\" w:eastAsia=\"{f}\"/>"));
    }
    if bold {
        rpr.push_str("<w:b/>");
    }
    if italic {
        rpr.push_str("<w:i/>");
    }
    if let Some(h) = hex(color) {
        rpr.push_str(&format!("<w:color w:val=\"{h}\"/>"));
    }
    let half_points = if size.is_finite() { (size * 2.0).round().clamp(2.0, 3276.0) as i64 } else { 24 };
    rpr.push_str(&format!("<w:sz w:val=\"{half_points}\"/>"));
    format!("<w:r><w:rPr>{rpr}</w:rPr><w:t xml:space=\"preserve\">{}</w:t></w:r>", esc(text))
}

/// One Word table: explicit absent borders (alignment alone cannot prove PDF rules), a grid sized
/// from the detected column edges, `gridSpan` for spanning cells, empty cells for holes. WHIQ (item 75): a table read from
/// its drawn borders keeps single borders, and each cell its fill.
pub(crate) fn docx_table(t: &Table) -> String {
    let mut edges = t.cols.clone();
    edges.push(t.rect[2]);
    let widths: Vec<i64> = edges.windows(2).map(|w| ((w[1] - w[0]).max(20.0) * 20.0).round().clamp(60.0, 31680.0) as i64).collect();
    let mut s = String::from("<w:tbl><w:tblPr><w:tblW w:w=\"0\" w:type=\"auto\"/><w:tblBorders>");
    for edge in ["top", "left", "bottom", "right", "insideH", "insideV"] {
        if t.ruled {
            s.push_str(&format!("<w:{edge} w:val=\"single\" w:sz=\"4\" w:space=\"0\" w:color=\"auto\"/>"));
        } else {
            s.push_str(&format!("<w:{edge} w:val=\"nil\"/>"));
        }
    }
    s.push_str("</w:tblBorders></w:tblPr><w:tblGrid>");
    for w in &widths {
        s.push_str(&format!("<w:gridCol w:w=\"{w}\"/>"));
    }
    s.push_str("</w:tblGrid>");
    for (ri, row) in t.rows.iter().enumerate() {
        // WHIQ (item 79): a header the PDF repeated on each page the table runs onto repeats in Word (Word repeats the rows from
        // the table's top down to it)
        s.push_str(if ri < t.header_rows { "<w:tr><w:trPr><w:tblHeader/></w:trPr>" } else { "<w:tr>" });
        let mut column = 0usize;
        for c in row {
            let span = if c.span > 1 { format!("<w:gridSpan w:val=\"{}\"/>", c.span) } else { String::new() };
            let w: i64 = widths.iter().skip(column).take(c.span).sum();
            let shade = c.fill.map_or(String::new(), |f| {
                let [red, green, blue] = rgb8(f);
                format!("<w:shd w:val=\"clear\" w:color=\"auto\" w:fill=\"{red:02X}{green:02X}{blue:02X}\"/>")
            });
            // WHIQ (item 79): the cell's text set as in the PDF
            let jc = match c.align {
                Align::Left => "",
                Align::Center => "<w:pPr><w:jc w:val=\"center\"/></w:pPr>",
                Align::Right => "<w:pPr><w:jc w:val=\"right\"/></w:pPr>",
            };
            // WHIQ (point 126): each of the cell's paragraphs a paragraph of its own
            let paras: String =
                c.text.split('\n').map(|t| format!("<w:p>{jc}{}</w:p>", run_xml(t, c.size, c.bold, c.italic, c.color, ""))).collect();
            s.push_str(&format!("<w:tc><w:tcPr><w:tcW w:w=\"{w}\" w:type=\"dxa\"/>{span}{shade}</w:tcPr>{paras}</w:tc>"));
            column = column.saturating_add(c.span);
        }
        // Pad the grid so every row covers all columns (Word rejects short rows).
        for _ in column..t.cols.len() {
            s.push_str("<w:tc><w:tcPr><w:tcW w:w=\"0\" w:type=\"auto\"/></w:tcPr><w:p/></w:tc>");
        }
        s.push_str("</w:tr>");
    }
    s.push_str("</w:tbl>");
    s
}

/// Pages with rotated text, or text that actually overlaps an image or an oversized
/// (watermark-like) text block, cannot be put in paragraph flow without changing their layout.
/// Keep those pages as editable, absolutely positioned text boxes. Every other page, including
/// one with a logo or a big title that sits clear of the text, flows as paragraphs and tables.
fn positioned(page: &Page) -> bool {
    if page.blocks.iter().any(|b| !super::layout::upright(b.rotation)) {
        return true;
    }
    let body = body_size(std::slice::from_ref(page)).max(1.0);
    let overlays = page
        .images
        .iter()
        .map(|im| (im.rect, None))
        .chain(page.blocks.iter().enumerate().filter(|(_, b)| b.size >= 2.0 * body).map(|(i, b)| (b.rect, Some(i))));
    // Bound the pairwise test on hostile pages (many overlays times many blocks): past the
    // budget, keep the default flowing layout (the figure agreed with the bullet tests: `flow::BULLET_BUDGET`'s mark names both).
    let mut budget: usize = crate::flow::BULLET_BUDGET;
    for (r, own) in overlays {
        for (i, b) in page.blocks.iter().enumerate() {
            if budget == 0 {
                crate::note(format!(
                    "page {} has more overlapping pictures and blocks than are tested (1,000,000 tests a page): it flows as paragraphs instead of keeping its layout",
                    page.number + 1
                ));
                return false;
            }
            budget -= 1;
            if Some(i) != own && overlaps(r, b.rect) {
                return true;
            }
        }
    }
    false
}

/// Whether two [x0, y0, x1, y1] boxes share more than a hairline (0.5 pt each way); boxes that
/// only touch, or hostile non-finite coordinates, do not count.
fn overlaps(a: [f64; 4], b: [f64; 4]) -> bool {
    let w = a[2].min(b[2]) - a[0].max(b[0]);
    let h = a[3].min(b[3]) - a[1].max(b[1]);
    w.is_finite() && h.is_finite() && w > 0.5 && h > 0.5
}

/// Bound every value written into a shape's style, including hostile PDF coordinates.
fn layout_number(n: f64) -> f64 {
    if n.is_finite() { n.clamp(-1584.0, 1584.0) } else { 0.0 }
}

/// Most images a Word export embeds, and most image bytes (the zip writer has 32-bit sizes and
/// a 16-bit entry count; a hostile PDF must not be able to overflow them).
pub(crate) const MAX_MEDIA: usize = 1000;

const MAX_MEDIA_BYTES: usize = 512 << 20;

/// Whether `im` can still be embedded: it has data, and the package stays within its limits.
fn room_for(media: &[(String, &Image)], im: &Image) -> bool {
    !im.bytes.is_empty()
        && media.len() < MAX_MEDIA
        && media.iter().map(|(_, m)| m.bytes.len()).fold(im.bytes.len(), usize::saturating_add) <= MAX_MEDIA_BYTES
}

/// Points as EMU (12700 per point); non-finite values are 0.
fn emu(pt: f64) -> i64 {
    if pt.is_finite() { (pt * 12700.0).round() as i64 } else { 0 }
}

/// The `a:graphic` of one picture (DrawingML), rotated by `rotation` degrees when given.
fn picture_xml(n: usize, name: &str, (cx, cy): (i64, i64), rotation: Option<f64>) -> String {
    let rot = rotation.map_or(String::new(), |r| format!(" rot=\"{}\"", (r * 60000.0).round() as i64));
    format!(
        "<wp:docPr id=\"{n}\" name=\"Picture {n}\"/><wp:cNvGraphicFramePr/>\
<a:graphic xmlns:a=\"http://schemas.openxmlformats.org/drawingml/2006/main\"><a:graphicData uri=\"http://schemas.openxmlformats.org/drawingml/2006/picture\">\
<pic:pic xmlns:pic=\"http://schemas.openxmlformats.org/drawingml/2006/picture\"><pic:nvPicPr><pic:cNvPr id=\"{n}\" name=\"{name}\"/><pic:cNvPicPr/></pic:nvPicPr>\
<pic:blipFill><a:blip r:embed=\"rIdImg{n}\"/><a:stretch><a:fillRect/></a:stretch></pic:blipFill>\
<pic:spPr><a:xfrm{rot}><a:off x=\"0\" y=\"0\"/><a:ext cx=\"{cx}\" cy=\"{cy}\"/></a:xfrm><a:prstGeom prst=\"rect\"><a:avLst/></a:prstGeom></pic:spPr></pic:pic>\
</a:graphicData></a:graphic>"
    )
}

fn positioned_page<'a>(page: &'a Page, media: &mut Vec<(String, &'a Image)>, shape_id: &mut usize) -> String {
    // One 1 pt paragraph anchors the whole page. Shapes never reserve body space, so even a
    // page-sized watermark cannot push the invoice footer onto another page.
    let mut s = String::from("<w:p><w:pPr><w:spacing w:before=\"0\" w:after=\"0\" w:line=\"20\" w:lineRule=\"exact\"/></w:pPr>");
    let body = body_size(std::slice::from_ref(page)).max(1.0);
    for b in &page.blocks {
        *shape_id = shape_id.saturating_add(1);
        let rotation = layout_number(-b.rotation).rem_euclid(360.0);
        let (sin, cos) = rotation.to_radians().sin_cos();
        let (bw, bh) = (layout_number(b.rect[2] - b.rect[0]).max(1.0), layout_number(b.rect[3] - b.rect[1]).max(1.0));
        let h = if b.rotation.abs() > 0.1 { layout_number(b.size).max(1.0) } else { bh };
        // Recover the unrotated width from the axis-aligned box. Use the larger axis so
        // quarter turns and 45-degree watermarks do not divide by (nearly) zero.
        let w = if b.rotation.abs() <= 0.1 {
            bw
        } else if cos.abs() >= sin.abs() {
            (bw - h * sin.abs()) / cos.abs()
        } else {
            (bh - h * cos.abs()) / sin.abs()
        };
        let w = layout_number(w).max(1.0);
        let (x, y) = (layout_number(b.rect[0] + (bw - w) / 2.0), layout_number(page.height - b.rect[3] + (bh - h) / 2.0));
        let z = if b.size >= 2.0 * body { -2 } else { 1 };
        let style = format!(
            "position:absolute;margin-left:{x:.3}pt;margin-top:{y:.3}pt;width:{w:.3}pt;height:{h:.3}pt;rotation:{rotation:.3};z-index:{z};mso-position-horizontal-relative:page;mso-position-vertical-relative:page"
        );
        s.push_str(&format!(
            "<w:r><w:pict><v:rect id=\"Text{}\" style=\"{style}\" filled=\"f\" stroked=\"f\"><v:textbox inset=\"0,0,0,0\" style=\"mso-fit-shape-to-text:t\"><w:txbxContent><w:p><w:pPr><w:spacing w:before=\"0\" w:after=\"0\"/></w:pPr>{}</w:p></w:txbxContent></v:textbox><w10:wrap type=\"none\"/></v:rect></w:pict></w:r>",
            shape_id, run_xml(&b.text, b.size, b.bold, b.italic, b.color, &b.font)
        ));
    }
    for im in &page.images {
        if !room_for(media, im) {
            continue;
        }
        *shape_id = shape_id.saturating_add(1);
        let n = media.len().saturating_add(1);
        let (w, h) = (layout_number(im.size[0]).max(1.0), layout_number(im.size[1]).max(1.0));
        let (x, y) = (layout_number((im.rect[0] + im.rect[2] - w) / 2.0), layout_number(page.height - (im.rect[1] + im.rect[3] + h) / 2.0));
        let rotation = layout_number(-im.rotation).rem_euclid(360.0);
        let name = format!("image{n}.{}", im.ext);
        let pic = picture_xml(n, &name, (emu(w), emu(h)), Some(rotation));
        // A DrawingML anchor, the way Word itself stores a picture placed behind text: a VML
        // rectangle with an image does not show the picture.
        s.push_str(&format!(
            "<w:r><w:drawing><wp:anchor distT=\"0\" distB=\"0\" distL=\"0\" distR=\"0\" simplePos=\"0\" relativeHeight=\"{}\" behindDoc=\"1\" locked=\"0\" layoutInCell=\"1\" allowOverlap=\"1\">\
<wp:simplePos x=\"0\" y=\"0\"/><wp:positionH relativeFrom=\"page\"><wp:posOffset>{}</wp:posOffset></wp:positionH><wp:positionV relativeFrom=\"page\"><wp:posOffset>{}</wp:posOffset></wp:positionV>\
<wp:extent cx=\"{}\" cy=\"{}\"/><wp:effectExtent l=\"0\" t=\"0\" r=\"0\" b=\"0\"/><wp:wrapNone/>",
            n.saturating_add(1),
            emu(x),
            emu(y),
            emu(w),
            emu(h),
        ));
        s.push_str(&pic);
        s.push_str("</wp:anchor></w:drawing></w:r>");
        media.push((name, im));
    }
    s.push_str("</w:p>");
    s
}

fn word_page_size(page: &Page) -> (i64, i64) {
    let twips = |pt: f64| if pt.is_finite() { (pt * 20.0).round().clamp(144.0, 31680.0) as i64 } else { 12240 };
    (twips(page.width), twips(page.height))
}

fn section(page: &Page, refs: &str) -> String {
    let (pw, ph) = word_page_size(page);
    let (mx, my) = ((pw / 8).min(1440), (ph / 8).min(1440));
    format!(
        "<w:sectPr>{refs}<w:type w:val=\"nextPage\"/><w:pgSz w:w=\"{pw}\" w:h=\"{ph}\"/><w:pgMar w:top=\"{my}\" w:right=\"{mx}\" w:bottom=\"{my}\" w:left=\"{mx}\" w:header=\"{}\" w:footer=\"{}\" w:gutter=\"0\"/></w:sectPr>",
        my / 2,
        my / 2
    )
}

/// The page colour of a Word document: Word has one background for the whole document, so it
/// is written only when every page has the same, non-white background (#2992).
fn word_background(pages: &[Page]) -> Option<String> {
    let first = rgb8(pages.first()?.background?);
    let same = pages.iter().all(|p| p.background.map(rgb8) == Some(first));
    (same && first != [255, 255, 255]).then(|| format!("{:02X}{:02X}{:02X}", first[0], first[1], first[2]))
}

/// A Word document (.docx, Office Open XML). Ordinary pages flow as paragraphs and tables;
/// pages with rotated text, or text that overlaps artwork, use floating shapes to retain their layout.
pub fn docx(pages: &[Page], title: &str) -> Vec<u8> {
    let mut body = String::new();
    let mut media: Vec<(String, &Image)> = Vec::new();
    let mut shape_id = 0usize;
    // WHIQ (item 79): the document's Word lists (numbering.xml): one for each bullet character, and one for each numbered list
    let mut lists: Vec<List> = Vec::new();
    // the numbered list the last numbered paragraph was in, and its number: the next number goes on with it
    let mut numbered: Option<(usize, u64)> = None;
    // WHIQ (item 79): the document flows, as Acrobat's export with "Retain Flowing Text": the pages that flow are laid out
    // together (a table a page break cut is one table) with no break between them, a section for each run of pages of one size;
    // a page laid out with positioned shapes (turned text, text over artwork) keeps a page of its own.
    // WHIQ (item 79): the running header and footer lines, out of the text and into Word's header and footer (Acrobat's way);
    // each section's from its first page that has them, a section without them an empty one (Word would show the last's)
    let marks = running(pages);
    let mut furniture: Vec<(String, bool)> = Vec::new(); // (part's content, header)
    let refs_of = |from: &[Page], marks: &[Vec<Option<Furniture>>], furniture: &mut Vec<(String, bool)>| -> String {
        let mut refs = String::new();
        for header in [true, false] {
            let content = from.iter().zip(marks).find_map(|(p, m)| furniture_paragraphs(p, m, header)).unwrap_or_else(|| "<w:p/>".into());
            let part = (content, header);
            let n = furniture.iter().position(|f| *f == part).unwrap_or_else(|| {
                furniture.push(part);
                furniture.len() - 1
            });
            let kind = if header { "header" } else { "footer" };
            refs.push_str(&format!("<w:{kind}Reference w:type=\"default\" r:id=\"rIdHf{}\"/>", n + 1));
        }
        refs
    };
    let any_running = marks.iter().flatten().any(Option::is_some);
    let mut i = 0usize;
    while i < pages.len() {
        let page = &pages[i];
        let (run_end, last_page) = if positioned(page) {
            body.push_str(&positioned_page(page, &mut media, &mut shape_id));
            (i + 1, page)
        } else {
            // the pages that flow on together: up to a positioned page, or a page of another size (a landscape page in a portrait
            // report keeps its size, a section of its own, as the old export kept each page's)
            let size = word_page_size(page);
            let j = (i..pages.len()).find(|&k| positioned(&pages[k]) || word_page_size(&pages[k]) != size).unwrap_or(pages.len());
            let run = &pages[i..j];
            let (pw, _) = word_page_size(page);
            let text_w = (pw - 2 * (pw / 8).min(1440)) as f64 / 20.0;
            // Word needs a paragraph between adjacent tables and after the last one in the body.
            let mut after_table = false;
            let mut any = false;
            for it in items_without(run, &marks[i..j]) {
                match &it {
                    Item::Para(runs, lvl) => {
                        // Word's nine heading levels
                        if *lvl > 9 {
                            pdfcraft_geom::limits::hit("export.word_heading_levels", || {
                                "headings deeper than Word's nine levels are Heading 9 in the Word file".into()
                            });
                        }
                        let heading = (*lvl > 0).then(|| format!("<w:pStyle w:val=\"Heading{}\"/>", (*lvl).min(9)));
                        // a bulleted or numbered line is an item of a Word list (the bullet or the number is the list's, not typed)
                        let marker = if *lvl == 0 { list_marker(runs) } else { None };
                        let num = marker.map(|(kind, _)| {
                            let id = match kind {
                                List::Bullet(c) => lists.iter().position(|l| *l == List::Bullet(c)),
                                // the next number of the list before goes on with it; any other starts a list at its number
                                List::Numbered(n, delim, zero) => numbered
                                    .filter(|&(id, last)| {
                                        last.checked_add(1) == Some(n) && matches!(lists[id], List::Numbered(_, d, z) if d == delim && z == zero)
                                    })
                                    .map(|(id, _)| id),
                            }
                            .unwrap_or_else(|| {
                                lists.push(kind);
                                lists.len() - 1
                            });
                            if let List::Numbered(n, _, _) = kind {
                                numbered = Some((id, n));
                            }
                            format!("<w:numPr><w:ilvl w:val=\"0\"/><w:numId w:val=\"{}\"/></w:numPr>", id + 1)
                        });
                        // a paragraph that reads right to left is set right to left, its bullet on its right
                        let bidi = crate::layout::reads_right_to_left(runs.iter().map(|r| r.text.as_str())).then_some("<w:bidi/>");
                        body.push_str("<w:p>");
                        if heading.is_some() || num.is_some() || bidi.is_some() {
                            body.push_str(&format!(
                                "<w:pPr>{}{}{}</w:pPr>",
                                heading.unwrap_or_default(),
                                num.unwrap_or_default(),
                                bidi.unwrap_or_default()
                            ));
                        }
                        let skip = marker.map_or(0, |(_, k)| k);
                        for (k, r) in runs.iter().enumerate().skip(skip) {
                            // the list's bullet or number is Word's: the typed one and the space after it are dropped
                            let text = match marker {
                                Some((_, 0)) if k == 0 => strip_marker(&r.text),
                                Some(_) if k == skip => r.text.trim_start(),
                                _ => r.text.as_str(),
                            };
                            body.push_str(&run_xml(text, r.block.size, r.block.bold, r.block.italic, r.block.color, &r.block.font));
                        }
                        body.push_str("</w:p>");
                    }
                    Item::Table(t) => {
                        if after_table {
                            body.push_str("<w:p/>");
                        }
                        body.push_str(&docx_table(t));
                    }
                    Item::Img(im) => {
                        if room_for(&media, im) {
                            let n = media.len() + 1;
                            let name = format!("image{n}.{}", im.ext);
                            // Size on the page, at most the text width.
                            let (w, h) = ((im.rect[2] - im.rect[0]).max(1.0), (im.rect[3] - im.rect[1]).max(1.0));
                            let k = (text_w / w).min(1.0);
                            let (cx, cy) = (emu(w * k), emu(h * k));
                            body.push_str(&format!("<w:p><w:r><w:drawing><wp:inline><wp:extent cx=\"{cx}\" cy=\"{cy}\"/>"));
                            body.push_str(&picture_xml(n, &name, (cx, cy), None));
                            body.push_str("</wp:inline></w:drawing></w:r></w:p>");
                            media.push((name, im));
                        }
                    }
                    // the text flows on: no break where a PDF page ended
                    Item::PageBreak => continue,
                }
                after_table = matches!(it, Item::Table(_));
                any = true;
            }
            if after_table || !any {
                body.push_str("<w:p><w:pPr><w:spacing w:after=\"0\" w:line=\"20\" w:lineRule=\"exact\"/></w:pPr></w:p>");
            }
            (j, page)
        };
        // A section carries its first page's size; the last section must be a direct child of the body (OOXML 17.6.17). A
        // positioned page draws its own header and footer lines: its section's are empty.
        let refs = if !any_running {
            String::new()
        } else if positioned(page) {
            refs_of(&[], &[], &mut furniture)
        } else {
            refs_of(&pages[i..run_end], &marks[i..run_end], &mut furniture)
        };
        if run_end < pages.len() {
            body.push_str(&format!(
                "<w:p><w:pPr><w:spacing w:before=\"0\" w:after=\"0\" w:line=\"20\" w:lineRule=\"exact\"/>{}</w:pPr></w:p>",
                section(last_page, &refs)
            ));
        } else {
            body.push_str(&section(last_page, &refs));
        }
        i = run_end;
    }
    // Word shows a document background only when its settings say so (`settings.xml` below).
    let page_colour = word_background(pages);
    let background = page_colour.as_deref().map(|c| format!("<w:background w:color=\"{c}\"/>")).unwrap_or_default();
    let doc = format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n\
<w:document xmlns:w=\"http://schemas.openxmlformats.org/wordprocessingml/2006/main\" xmlns:r=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships\" \
xmlns:wp=\"http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing\" xmlns:v=\"urn:schemas-microsoft-com:vml\" xmlns:w10=\"urn:schemas-microsoft-com:office:word\">{background}<w:body>{body}\
</w:body></w:document>"
    );
    let mut types = String::from(
        "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n<Types xmlns=\"http://schemas.openxmlformats.org/package/2006/content-types\">\
<Default Extension=\"rels\" ContentType=\"application/vnd.openxmlformats-package.relationships+xml\"/><Default Extension=\"xml\" ContentType=\"application/xml\"/>\
<Default Extension=\"png\" ContentType=\"image/png\"/><Default Extension=\"jpg\" ContentType=\"image/jpeg\"/>\
<Override PartName=\"/word/document.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml\"/>\
<Override PartName=\"/word/styles.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.wordprocessingml.styles+xml\"/>\
<Override PartName=\"/docProps/core.xml\" ContentType=\"application/vnd.openxmlformats-package.core-properties+xml\"/>",
    );
    for (n, (_, header)) in furniture.iter().enumerate() {
        let kind = if *header { "header" } else { "footer" };
        types.push_str(&format!(
            "<Override PartName=\"/word/hf{}.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.wordprocessingml.{kind}+xml\"/>",
            n + 1
        ));
    }
    if !lists.is_empty() {
        types.push_str("<Override PartName=\"/word/numbering.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.wordprocessingml.numbering+xml\"/>");
    }
    if page_colour.is_some() {
        types.push_str(
            "<Override PartName=\"/word/settings.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.wordprocessingml.settings+xml\"/>",
        );
    }
    types.push_str("</Types>");
    let rels = "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n<Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\">\
<Relationship Id=\"rId1\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument\" Target=\"word/document.xml\"/>\
<Relationship Id=\"rId2\" Type=\"http://schemas.openxmlformats.org/package/2006/relationships/metadata/core-properties\" Target=\"docProps/core.xml\"/></Relationships>";
    let mut doc_rels = String::from(
        "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n<Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\">\
<Relationship Id=\"rIdStyles\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/styles\" Target=\"styles.xml\"/>",
    );
    for (i, (name, _)) in media.iter().enumerate() {
        doc_rels.push_str(&format!(
            "<Relationship Id=\"rIdImg{}\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/image\" Target=\"media/{name}\"/>",
            i + 1
        ));
    }
    if page_colour.is_some() {
        doc_rels.push_str("<Relationship Id=\"rIdSettings\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/settings\" Target=\"settings.xml\"/>");
    }
    for (n, (_, header)) in furniture.iter().enumerate() {
        let kind = if *header { "header" } else { "footer" };
        doc_rels.push_str(&format!(
            "<Relationship Id=\"rIdHf{0}\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/{kind}\" Target=\"hf{0}.xml\"/>",
            n + 1
        ));
    }
    if !lists.is_empty() {
        doc_rels.push_str("<Relationship Id=\"rIdNumbering\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/numbering\" Target=\"numbering.xml\"/>");
    }
    doc_rels.push_str("</Relationships>");
    let styles = "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n<w:styles xmlns:w=\"http://schemas.openxmlformats.org/wordprocessingml/2006/main\">[defaults]\
<w:style w:type=\"paragraph\" w:default=\"1\" w:styleId=\"Normal\"><w:name w:val=\"Normal\"/><w:pPr><w:spacing w:after=\"120\"/></w:pPr></w:style>\
<w:style w:type=\"paragraph\" w:styleId=\"Heading1\"><w:name w:val=\"heading 1\"/><w:basedOn w:val=\"Normal\"/><w:next w:val=\"Normal\"/><w:pPr><w:keepNext/><w:spacing w:before=\"240\"/><w:outlineLvl w:val=\"0\"/></w:pPr><w:rPr><w:b/></w:rPr></w:style>\
<w:style w:type=\"paragraph\" w:styleId=\"Heading2\"><w:name w:val=\"heading 2\"/><w:basedOn w:val=\"Normal\"/><w:next w:val=\"Normal\"/><w:pPr><w:keepNext/><w:spacing w:before=\"200\"/><w:outlineLvl w:val=\"1\"/></w:pPr><w:rPr><w:b/></w:rPr></w:style>{}\
</w:styles>";
    // WHIQ (item 79): Word's headings 3 to 9, for a document whose headings go that deep, spaced as Heading 2
    let deeper: String = (3..=9)
        .map(|l| format!("<w:style w:type=\"paragraph\" w:styleId=\"Heading{l}\"><w:name w:val=\"heading {l}\"/><w:basedOn w:val=\"Normal\"/><w:next w:val=\"Normal\"/><w:pPr><w:keepNext/><w:spacing w:before=\"200\"/><w:outlineLvl w:val=\"{}\"/></w:pPr><w:rPr><w:b/></w:rPr></w:style>", l - 1))
        .collect();
    let styles = styles.replace("{}", &deeper);
    // WHIQ (item 79.6): the document's font is its body text's (a table's cells and every run with no font of its own take it)
    let body_font = super::layout::body_font(pages);
    let defaults = if body_font.is_empty() {
        String::new()
    } else {
        let f = esc(&body_font);
        format!(
            "<w:docDefaults><w:rPrDefault><w:rPr><w:rFonts w:ascii=\"{f}\" w:hAnsi=\"{f}\" w:cs=\"{f}\" w:eastAsia=\"{f}\"/></w:rPr></w:rPrDefault></w:docDefaults>"
        )
    };
    let styles = styles.replace("[defaults]", &defaults);
    let core = format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n<cp:coreProperties xmlns:cp=\"http://schemas.openxmlformats.org/package/2006/metadata/core-properties\" xmlns:dc=\"http://purl.org/dc/elements/1.1/\"><dc:title>{}</dc:title></cp:coreProperties>",
        esc(title)
    );
    let mut z = Zip::default();
    z.add("[Content_Types].xml", types.as_bytes(), true);
    z.add("_rels/.rels", rels.as_bytes(), true);
    z.add("docProps/core.xml", core.as_bytes(), true);
    z.add("word/document.xml", doc.as_bytes(), true);
    z.add("word/styles.xml", styles.as_bytes(), true);
    z.add("word/_rels/document.xml.rels", doc_rels.as_bytes(), true);
    if !lists.is_empty() {
        z.add("word/numbering.xml", numbering(&lists).as_bytes(), true);
    }
    for (n, (content, header)) in furniture.iter().enumerate() {
        let tag = if *header { "hdr" } else { "ftr" };
        let part = format!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n<w:{tag} xmlns:w=\"http://schemas.openxmlformats.org/wordprocessingml/2006/main\" xmlns:r=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships\">{content}</w:{tag}>"
        );
        z.add(&format!("word/hf{}.xml", n + 1), part.as_bytes(), true);
    }
    if page_colour.is_some() {
        z.add("word/settings.xml", b"<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n<w:settings xmlns:w=\"http://schemas.openxmlformats.org/wordprocessingml/2006/main\"><w:displayBackgroundShape/></w:settings>", true);
    }
    for (name, im) in &media {
        z.add(&format!("word/media/{name}"), &im.bytes, false);
    }
    z.finish()
}

/// WHIQ (item 79): a Word list: bulleted with a character, or numbered from a number with "." or ")" after it.
#[derive(Clone, Copy, Debug, PartialEq)]
enum List {
    Bullet(char),
    /// Its first number, the mark after it, and whether its numbers are written with a leading zero ("01.", Word's decimalZero).
    Numbered(u64, char, bool),
}

/// WHIQ (item 79): a paragraph that is an item of a list — its first run a bullet or a dash, or a number and "." or ")", alone or
/// (not a dash) with a space after it — the list it is an item of, and how many runs the marker takes (1 when it is a run of its
/// own, 0 when it starts the first run's text).
fn list_marker(runs: &[Run]) -> Option<(List, usize)> {
    let t = runs.first()?.text.trim_start();
    let (kind, rest) = match t.chars().next() {
        Some(c) if crate::flow::is_bullet_char(c) => (List::Bullet(c), &t[c.len_utf8()..]),
        Some(c) if c.is_ascii_digit() => {
            let digits = t.len() - t.trim_start_matches(|c: char| c.is_ascii_digit()).len();
            let delim = t[digits..].chars().next().filter(|d| matches!(d, '.' | ')'))?;
            // a number Word cannot start a list at (above 32767, the largest its "Set Numbering Value" takes) stays typed text
            let n: u64 = t[..digits].parse().ok().filter(|n| *n <= 32767)?;
            // "01." is Word's numbering with a leading zero; a longer one ("001.") Word has no numbering for: typed text
            let zero = digits > 1 && t.starts_with('0');
            if zero && digits > 2 {
                return None;
            }
            (List::Numbered(n, delim, zero), &t[digits + 1..])
        }
        _ => return None,
    };
    if rest.trim().is_empty() {
        // the marker is a run of its own: the text follows in the next run
        (runs.len() > 1).then_some((kind, 1))
    } else {
        // a dash that opens a line's text is a dash ("— End of Report —"); a list draws its dash apart, as a run of its own
        let dash = matches!(kind, List::Bullet(c) if crate::flow::is_dash_char(c));
        (!dash && rest.starts_with(char::is_whitespace)).then_some((kind, 0))
    }
}

/// A run's text without its list marker (a bullet, or a number and its "." or ")") and the spaces after it.
fn strip_marker(text: &str) -> &str {
    let t = text.trim_start();
    let t = match t.chars().next() {
        Some(c) if c.is_ascii_digit() => &t.trim_start_matches(|c: char| c.is_ascii_digit())[1..],
        Some(c) => &t[c.len_utf8()..],
        None => t,
    };
    t.trim_start()
}

/// WHIQ (item 79): the document's Word lists, with Word's own indents for a list. The Symbol and Wingdings bullets Word writes
/// (U+F0B7, U+F0A7) are set in their fonts, as Word's own bulleted list sets them; a numbered list starts at its first number.
fn numbering(lists: &[List]) -> String {
    let mut s = String::from(
        "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n<w:numbering xmlns:w=\"http://schemas.openxmlformats.org/wordprocessingml/2006/main\">",
    );
    for (i, list) in lists.iter().enumerate() {
        let (start, format, text, font) = match *list {
            List::Bullet(c) => (
                1,
                "bullet",
                esc(&c.to_string()),
                match c {
                    '\u{F0B7}' => "<w:rPr><w:rFonts w:ascii=\"Symbol\" w:hAnsi=\"Symbol\" w:hint=\"default\"/></w:rPr>",
                    '\u{F0A7}' => "<w:rPr><w:rFonts w:ascii=\"Wingdings\" w:hAnsi=\"Wingdings\" w:hint=\"default\"/></w:rPr>",
                    _ => "",
                },
            ),
            List::Numbered(n, delim, zero) => (n, if zero { "decimalZero" } else { "decimal" }, format!("%1{delim}"), ""),
        };
        s.push_str(&format!(
            "<w:abstractNum w:abstractNumId=\"{i}\"><w:multiLevelType w:val=\"singleLevel\"/><w:lvl w:ilvl=\"0\"><w:start w:val=\"{start}\"/><w:numFmt w:val=\"{format}\"/><w:lvlText w:val=\"{text}\"/><w:lvlJc w:val=\"left\"/><w:pPr><w:ind w:left=\"720\" w:hanging=\"360\"/></w:pPr>{font}</w:lvl></w:abstractNum>"
        ));
    }
    for i in 0..lists.len() {
        s.push_str(&format!("<w:num w:numId=\"{}\"><w:abstractNumId w:val=\"{i}\"/></w:num>", i + 1));
    }
    s.push_str("</w:numbering>");
    s
}

/// WHIQ (item 79): a page's running header (`header`) or footer lines as Word's header or footer paragraphs: a paragraph a line, its
/// texts at the left, the middle or the right (Word's centre and right tab stops of the text width), a page number (a digit run
/// that differs from page to page) as Word's PAGE field. `None` when the page has none.
fn furniture_paragraphs(page: &Page, marks: &[Option<Furniture>], header: bool) -> Option<String> {
    let mut lines: Vec<Vec<(&crate::layout::Block, &Furniture)>> = Vec::new();
    let mut mine: Vec<(&crate::layout::Block, &Furniture)> =
        page.blocks.iter().zip(marks).filter_map(|(b, m)| m.as_ref().filter(|f| f.header == header).map(|f| (b, f))).collect();
    if mine.is_empty() {
        return None;
    }
    mine.sort_by(|a, b| b.0.rect[1].total_cmp(&a.0.rect[1]).then(a.0.rect[0].total_cmp(&b.0.rect[0])));
    for m in mine {
        match lines.last_mut() {
            Some(l) if (l[0].0.rect[1] - m.0.rect[1]).abs() <= COL_TOL => l.push(m),
            _ => lines.push(vec![m]),
        }
    }
    let (pw, _) = word_page_size(page);
    let text_w = pw - 2 * (pw / 8).min(1440);
    let middle = page.width / 2.0;
    let mut out = String::new();
    for mut line in lines {
        line.sort_by(|a, b| a.0.rect[0].total_cmp(&b.0.rect[0]));
        out.push_str(&format!(
            "<w:p><w:pPr><w:tabs><w:tab w:val=\"center\" w:pos=\"{}\"/><w:tab w:val=\"right\" w:pos=\"{text_w}\"/></w:tabs><w:spacing w:after=\"0\"/></w:pPr>",
            text_w / 2
        ));
        // 0 left, 1 middle, 2 right
        let mut at = 0u8;
        let mut last: Option<u8> = None;
        for (b, f) in line {
            let place = if ((b.rect[0] + b.rect[2]) / 2.0 - middle).abs() <= COL_TOL {
                1
            } else if b.rect[0] > middle {
                2
            } else {
                0
            };
            while at < place {
                out.push_str("<w:r><w:tab/></w:r>");
                at += 1;
            }
            // two texts at one place: a word space between them
            if last == Some(place) {
                out.push_str(&run_xml(" ", b.size, b.bold, b.italic, b.color, &b.font));
            }
            last = Some(place);
            // the text, its page number Word's own
            let text = b.text.split_whitespace().collect::<Vec<_>>().join(" ");
            let mut rest = text.as_str();
            let mut n = 0usize;
            while !rest.is_empty() {
                let start = rest.find(|c: char| c.is_ascii_digit()).unwrap_or(rest.len());
                if start > 0 {
                    out.push_str(&run_xml(&rest[..start], b.size, b.bold, b.italic, b.color, &b.font));
                }
                rest = &rest[start..];
                if rest.is_empty() {
                    break;
                }
                let end = rest.find(|c: char| !c.is_ascii_digit()).unwrap_or(rest.len());
                let digits = &rest[..end];
                let run = run_xml(digits, b.size, b.bold, b.italic, b.color, &b.font);
                if f.varies.get(n).copied().unwrap_or(false) {
                    out.push_str(&format!("<w:fldSimple w:instr=\" PAGE \">{run}</w:fldSimple>"));
                } else {
                    out.push_str(&run);
                }
                n += 1;
                rest = &rest[end..];
            }
        }
        out.push_str("</w:p>");
    }
    Some(out)
}
