use super::*;

/// A page of `n` one-word blocks, each in its own size and colour.
fn varied_page(n: usize) -> Page {
    let blocks = (0..n)
        .map(|i| Block {
            text: "word".into(),
            rect: [72.0, i as f64, 100.0, i as f64 + 1.0],
            size: 4.0 + i as f64 * 0.5,
            bold: false,
            italic: false,
            color: [(i % 256) as f64 / 255.0, (i / 256 % 256) as f64 / 255.0, 0.5],
            rotation: 0.0,
            space_around: [false; 2],
            font: String::new(),
            written_break: false,
            end_lines: None,
        })
        .collect();
    Page { width: 612.0, height: 792.0, blocks, images: Vec::new(), background: None, ..Default::default() }
}

fn lookup_steps(f: impl FnOnce()) -> usize {
    LOOKUP_STEPS.with(|c| c.set(0));
    f();
    LOOKUP_STEPS.with(|c| c.get())
}

#[test]
fn many_distinct_sizes_are_counted_in_constant_steps_each() {
    let pages = [varied_page(3000)];
    let steps = lookup_steps(|| {
        body_size(&pages);
    });
    assert!(steps <= 2 * 3000, "{steps} steps");
}

#[test]
fn many_distinct_colours_take_constant_steps_each() {
    let pages = [varied_page(3000)];
    let mut out = String::new();
    let steps = lookup_steps(|| out = rtf(&pages));
    assert!(steps <= 4 * 3000, "{steps} steps");
    assert!(out.contains("\\cf3000 ") || out.contains("\\cf3000\\"), "the last colour has the last slot");
}

fn page() -> Page {
    let b = |t: &str, y: f64, size: f64, bold: bool| Block {
        text: t.into(),
        rect: [72.0, y, 500.0, y + size],
        size,
        bold,
        italic: false,
        color: [0.0; 3],
        rotation: 0.0,
        space_around: [false; 2],
        font: String::new(),
        written_break: false,
        end_lines: None,
    };
    Page {
        width: 612.0,
        height: 792.0,
        blocks: vec![
            b("Body text after the picture, which is long enough to be the main text size of the page.", 400.0, 11.0, false),
            b("Annual Report", 700.0, 24.0, true),
            b("Overview", 650.0, 14.0, true),
            b("Some <body> text & more of it so that eleven points is the body size here.", 620.0, 11.0, false),
        ],
        images: vec![Image {
            ext: "png",
            bytes: b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR\0\0\0\x02\0\0\0\x03".as_slice().into(),
            rect: [72.0, 450.0, 272.0, 600.0],
            size: [200.0, 150.0],
            rotation: 0.0,
        }],
        background: None,
        ..Default::default()
    }
}

#[test]
fn html_has_headings_paragraphs_and_images_in_order() {
    let h = html(&[page(), page()], "Report");
    let order: Vec<usize> = ["<h1>Annual Report</h1>", "<h2>Overview</h2>", "<p>Some &lt;body&gt; text &amp;", "<img", "<p>Body text after"]
        .iter()
        .map(|x| h.find(x).unwrap_or_else(|| panic!("{x} missing in {h}")))
        .collect();
    assert!(order.windows(2).all(|w| w[0] < w[1]), "{order:?}");
    assert_eq!(h.matches("<hr>").count(), 1);
    assert_eq!(base64(b"Man"), "TWFu");
    assert_eq!(base64(b"Ma"), "TWE=");
}

#[test]
fn docx_is_a_word_package() {
    let d = docx(&[page()], "Report");
    assert!(d.starts_with(b"PK"));
    let names: Vec<&str> =
        ["[Content_Types].xml", "word/document.xml", "word/styles.xml", "word/_rels/document.xml.rels", "word/media/image1.png", "_rels/.rels"]
            .to_vec();
    for n in names {
        assert!(d.windows(n.len()).any(|w| w == n.as_bytes()), "{n}");
    }
}

#[test]
fn word_does_not_invent_borders_for_aligned_invoice_fields() {
    let xml = part(&docx(&[table_page()], "Invoice"), "word/document.xml");
    assert!(xml.contains("<w:tbl>"));
    assert!(!xml.contains("w:val=\"single\""), "text alignment is not evidence of a border: {xml}");
    assert!(xml.contains("<w:insideH w:val=\"nil\"/>"));
}

#[test]
fn word_table_cell_widths_follow_the_columns_they_span() {
    let cell =
        |text: &str, span| Cell { text: text.into(), size: 11.0, bold: false, italic: false, color: [0.0; 3], span, fill: None, align: Align::Left };
    let table = Table {
        ruled: false,
        header_rows: 0,
        rect: [0.0, 0.0, 300.0, 100.0],
        cols: vec![0.0, 50.0, 150.0],
        rows: vec![
            vec![cell("First", 1), cell("Second", 1), cell("Third", 1)],
            vec![cell("First", 1), cell("Last two", 2)],
            vec![cell("First two", 2), cell("Third", 1)],
            vec![cell("All", 3)],
            vec![cell("First", 1)],
        ],
    };
    let xml = docx_table(&table);
    assert!(xml.contains("<w:gridCol w:w=\"1000\"/><w:gridCol w:w=\"2000\"/><w:gridCol w:w=\"3000\"/>"), "{xml}");
    let widths: Vec<Vec<&str>> =
        xml.split("<w:tr>").skip(1).map(|row| row.split("<w:tcW w:w=\"").skip(1).map(|cell| cell.split('"').next().unwrap()).collect()).collect();
    assert_eq!(widths, vec![vec!["1000", "2000", "3000"], vec!["1000", "5000"], vec!["3000", "3000"], vec!["6000"], vec!["1000", "0", "0"]]);
}

#[test]
fn word_keeps_a_page_with_a_clear_image_and_big_title_in_flow() {
    // page() has a picture between paragraphs and a 24 pt title over 11 pt body text, but
    // nothing overlaps: it must stay flowing paragraphs with the image inline.
    let xml = part(&docx(&[page()], "Report"), "word/document.xml");
    assert!(!xml.contains("position:absolute"), "nothing overlaps, so nothing floats: {xml}");
    assert!(xml.contains("<wp:inline>"), "the picture stays inline: {xml}");
    assert!(xml.contains("<w:pStyle w:val=\"Heading1\"/>"), "the title stays a heading: {xml}");
    let (title, body) = (xml.find(">Annual Report</w:t>"), xml.find(">Body text after the picture"));
    assert!(title.is_some() && body.is_some() && title < body, "reading order kept: {xml}");
    // The same page with the picture moved over the body text floats.
    let mut over = page();
    over.images[0].rect = [72.0, 380.0, 272.0, 530.0];
    let xml = part(&docx(&[over], "Report"), "word/document.xml");
    assert!(xml.contains("position:absolute"), "an image over text floats: {xml}");
}

#[test]
fn word_overlap_does_not_consume_invoice_body_space() {
    let mut p = table_page();
    p.blocks.push(Block {
        text: "DRAFT".into(),
        rect: [100.0, 200.0, 500.0, 700.0],
        size: 100.0,
        bold: false,
        italic: false,
        color: [0.8; 3],
        rotation: 0.0,
        space_around: [false; 2],
        font: String::new(),
        written_break: false,
        end_lines: None,
    });
    p.images = page().images;
    let xml = part(&docx(&[p], "Invoice"), "word/document.xml");
    assert!(xml.contains("position:absolute"), "overlapping text must float: {xml}");
    assert!(!xml.contains("<wp:inline>"), "images must not displace invoice text");
    assert!(!xml.contains("<w:tbl>"), "the source text boxes must keep their positions");
    assert_eq!(xml.matches(">DRAFT</w:t>").count(), 1);
    assert_eq!(xml.matches("w:type=\"page\"").count(), 0);
    assert!(xml.contains("margin-left:72.000pt;margin-top:160.000pt"), "Meter field keeps its source position: {xml}");
    let watermark = xml.split(">DRAFT</w:t>").next().unwrap().rsplit("<v:rect ").next().unwrap();
    assert!(watermark.contains("z-index:-2"), "watermark is behind foreground graphics");
    // The picture is a DrawingML anchor behind the text (a VML rectangle shows no picture in Word).
    assert!(!xml.contains("<v:imagedata"), "{xml}");
    assert!(xml.contains("<wp:anchor ") && xml.contains("behindDoc=\"1\"") && xml.contains("<a:blip r:embed=\"rIdImg1\"/>"), "{xml}");
}

#[test]
fn word_rotated_pages_keep_separate_page_sizes_and_unique_shapes() {
    let mut p = table_page();
    p.blocks[0].rotation = 45.0;
    let mut second = p.clone();
    second.width = 400.0;
    second.height = 500.0;
    let xml = part(&docx(&[p, second], "Two invoices"), "word/document.xml");
    assert!(xml.contains("rotation:315.000"), "PDF y-up becomes Word y-down");
    assert_eq!(xml.matches("<w:sectPr>").count(), 2);
    assert!(xml.contains("<w:pgSz w:w=\"8000\" w:h=\"10000\"/>"));
    assert_eq!(xml.matches("id=\"Text1\"").count(), 1);
    assert_eq!(xml.matches(">Meter</w:t>").count(), 2);
}

/// #2992: pages that share a background colour get it as the Word document's page colour
/// (with the setting that makes Word show it); differing or white backgrounds don't.
#[test]
fn docx_keeps_a_shared_page_background() {
    let teal = Page { background: Some([0.0, 0.5, 0.5]), ..page() };
    let zip = docx(&[teal.clone(), teal.clone()], "Teal");
    let xml = part(&zip, "word/document.xml");
    assert!(xml.contains("<w:background w:color=\"008080\"/><w:body>"), "{xml}");
    assert!(part(&zip, "word/settings.xml").contains("<w:displayBackgroundShape/>"));
    assert!(part(&zip, "[Content_Types].xml").contains("/word/settings.xml"));
    assert!(part(&zip, "word/_rels/document.xml.rels").contains("Target=\"settings.xml\""));
    let other = Page { background: Some([1.0, 0.0, 0.0]), ..page() };
    for (pages, why) in [
        (vec![teal.clone(), other], "different colours"),
        (vec![teal.clone(), page()], "a page without one"),
        (vec![Page { background: Some([1.0; 3]), ..page() }], "white"),
        (vec![page()], "none"),
    ] {
        let zip = docx(&pages, "Plain");
        assert!(!part(&zip, "word/document.xml").contains("<w:background"), "{why}");
        assert!(!zip.windows(b"word/settings.xml".len()).any(|w| w == b"word/settings.xml"), "{why}");
    }
}

/// One part of a package written by [`Zip`], inflated.
pub(crate) fn part(zip: &[u8], name: &str) -> String {
    let at = |i: usize, n: usize| zip[i..i + n].iter().rev().fold(0usize, |v, b| v << 8 | *b as usize);
    let mut i = 0;
    while zip[i..].starts_with(b"PK\x03\x04") {
        let (size, name_len) = (at(i + 18, 4), at(i + 26, 2));
        let data = i + 30 + name_len;
        if &zip[i + 30..data] == name.as_bytes() {
            let mut s = String::new();
            std::io::Read::read_to_string(&mut flate2::read::DeflateDecoder::new(&zip[data..data + size]), &mut s).unwrap();
            return s;
        }
        i = data + size;
    }
    panic!("{name} missing")
}

#[test]
fn word_opens_text_with_control_characters_and_long_pages() {
    // #72: text extracted without a usable /ToUnicode holds C0 controls, which XML forbids;
    // Word then refused the whole file. A till receipt is also taller than Word's 22 in.
    let mut p = page();
    p.height = 2400.0;
    p.blocks.push(Block {
        text: "Total\u{0}\u{3}\u{c} 4.50\u{FFFF}\tGBP".into(),
        rect: [72.0, 100.0, 300.0, 110.0],
        size: f64::NAN,
        bold: false,
        italic: false,
        color: [0.0; 3],
        rotation: 0.0,
        space_around: [false; 2],
        font: String::new(),
        written_break: false,
        end_lines: None,
    });
    let xml = part(&docx(&[p.clone()], "Receipt\u{1}"), "word/document.xml");
    assert!(xml.contains(">Total 4.50\tGBP</w:t>"), "{xml}");
    assert!(!xml.chars().any(|c| !allowed(c)));
    assert!(xml.contains("<w:pgSz w:w=\"12240\" w:h=\"31680\"/>"), "clamped to 22 in: {xml}");
    assert!(xml.contains("<w:sz w:val=\"24\"/>"), "a non-finite size falls back to 12 pt");
    assert!(rtf(&[p]).contains("Total 4.50\tGBP"));
    // A narrow page keeps room for text: margins shrink.
    let narrow = Page { width: 100.0, height: 200.0, ..page() };
    let xml = part(&docx(&[narrow], "Narrow"), "word/document.xml");
    assert!(xml.contains("<w:pgMar w:top=\"500\" w:right=\"250\" w:bottom=\"500\" w:left=\"250\""), "{xml}");
}

#[test]
fn text_colour_survives_every_format() {
    // #526: a dark green heading (0.05 0.23 0.18 rg) came out black in Word.
    let mut p = page();
    p.blocks[1].color = [0.05, 0.23, 0.18];
    p.blocks[3].color = [f64::NAN, 2.0, -1.0];
    let xml = part(&docx(&[p.clone()], "Colour"), "word/document.xml");
    assert!(xml.contains("<w:color w:val=\"0D3B2E\"/>"), "{xml}");
    assert!(xml.contains("<w:color w:val=\"00FF00\"/>"), "out-of-range values clamp: {xml}");
    // Black text keeps Word's default colour.
    assert_eq!(xml.matches("<w:color ").count(), 2, "{xml}");
    let h = html(&[p.clone()], "Colour");
    assert!(h.contains("<h1 style=\"color:#0D3B2E\">Annual Report</h1>"), "{h}");
    assert!(h.contains("<p style=\"color:#00FF00\">"), "{h}");
    let r = rtf(&[p.clone()]);
    assert!(r.contains("{\\colortbl;\\red13\\green59\\blue46;\\red0\\green255\\blue0;}"), "{r}");
    assert!(r.contains("\\cf1 Annual Report"), "{r}");
    let ppt = pptx(&[p], "Colour");
    let pxml = part(&ppt, "ppt/slides/slide1.xml");
    assert!(pxml.contains("<a:srgbClr val=\"0D3B2E\"/>"), "{pxml}");
    assert!(pxml.contains("<a:srgbClr val=\"00FF00\"/>"), "out-of-range values clamp: {pxml}");
    // A table cell keeps its colour too.
    let mut t = table_page();
    t.blocks[0].color = [1.0, 0.0, 0.0];
    let xml = part(&docx(&[t.clone()], "Grid"), "word/document.xml");
    assert!(xml.contains("<w:color w:val=\"FF0000\"/>"), "{xml}");
    assert!(html(&[t], "Grid").contains("style=\"color:#FF0000\""));
}

#[test]
fn rtf_escapes_and_sizes() {
    let mut p = page();
    p.blocks.push(Block {
        text: "Café {x}".into(),
        rect: [72.0, 100.0, 200.0, 110.0],
        size: 10.0,
        bold: false,
        italic: true,
        color: [0.0; 3],
        rotation: 0.0,
        space_around: [false; 2],
        font: String::new(),
        written_break: false,
        end_lines: None,
    });
    let r = rtf(&[p]);
    assert!(r.starts_with("{\\rtf1") && r.ends_with('}'));
    assert!(r.contains("\\fs48\\b Annual Report"));
    assert!(r.contains("\\fs20\\i Caf\\u233? \\{x\\}"), "{r}");
}

/// A 3-column table with a spanning header row and a hole in the last row.
fn table_page() -> Page {
    let cell = |t: &str, x: f64, y: f64, w: f64| Block {
        text: t.into(),
        rect: [x, y, x + w, y + 12.0],
        size: 11.0,
        bold: false,
        italic: false,
        color: [0.0; 3],
        rotation: 0.0,
        space_around: [false; 2],
        font: String::new(),
        written_break: false,
        end_lines: None,
    };
    Page {
        width: 612.0,
        height: 792.0,
        blocks: vec![
            cell("Meter", 72.0, 620.0, 120.0),
            cell("Unit", 232.0, 620.0, 80.0),
            cell("Reading", 392.0, 620.0, 100.0),
            cell("A1", 72.0, 590.0, 120.0),
            cell("kWh", 232.0, 590.0, 80.0),
            cell("37414.00", 392.0, 590.0, 100.0),
            cell("A2", 72.0, 560.0, 120.0),
            cell("kW", 232.0, 560.0, 80.0),
            // A2's row is missing its third cell (an empty cell in the grid).
            cell("Totals", 72.0, 530.0, 240.0),
            Block {
                text: "Notes follow the table and are long enough to be the body text size of the page here.".into(),
                rect: [72.0, 460.0, 500.0, 471.0],
                size: 11.0,
                bold: false,
                italic: false,
                color: [0.0; 3],
                rotation: 0.0,
                space_around: [false; 2],
                font: String::new(),
                written_break: false,
                end_lines: None,
            },
        ],
        images: Vec::new(),
        background: None,
        ..Default::default()
    }
}

#[test]
fn grid_text_becomes_a_real_table_in_every_format() {
    let p = table_page();
    let h = html(std::slice::from_ref(&p), "Bill");
    assert!(h.contains("<table>"), "{h}");
    assert!(h.contains("<td colspan=\"2\">Totals</td>"), "spanning cell: {h}");
    assert_eq!(h.matches("<tr>").count(), 4, "{h}");
    assert!(h.contains("<td></td>"), "the hole is an empty cell: {h}");
    assert!(h.contains("<p>Notes follow"), "the paragraph after the table stays: {h}");

    let d = docx(std::slice::from_ref(&p), "Bill");
    assert!(d.starts_with(b"PK"));
    assert!(d.windows(b"word/document.xml".len()).any(|w| w == b"word/document.xml"));
    let (tables, _) = tables(&p.blocks);
    assert_eq!(tables.len(), 1);
    let table_xml = docx_table(&tables[0]);
    assert!(table_xml.contains("<w:tblGrid>"));
    assert!(table_xml.contains("<w:gridSpan w:val=\"2\"/>"), "{table_xml}");
    assert_eq!(table_xml.matches("<w:tr>").count(), 4);

    let r = rtf(std::slice::from_ref(&p));
    assert!(r.contains("\\trowd"), "{r}");
    assert_eq!(r.matches("\\row").count(), 4);
    // Boundaries precede the cells; "Totals" spans two columns, so it ends at the third edge.
    assert!(r.contains("\\trowd\\trgaph108\\cellx4640\\cellx7840\\cellx9920{"), "{r}");
    assert!(r.contains("\\trowd\\trgaph108\\cellx7840{\\intbl\\fs22 Totals}\\cell\\row"), "{r}");

    let pt = pptx(std::slice::from_ref(&p), "Bill");
    assert!(pt.starts_with(b"PK"));
    assert!(pt.windows(b"ppt/slides/slide1.xml".len()).any(|w| w == b"ppt/slides/slide1.xml"));
    let slide_xml = part(&pt, "ppt/slides/slide1.xml");
    assert!(slide_xml.contains("<a:tbl>"));
    assert!(slide_xml.contains("gridSpan=\"2\""));
    assert_eq!(slide_xml.matches("<a:tr ").count(), 4);
}

#[test]
fn a_staircase_of_blocks_is_not_a_huge_table() {
    // Row k holds blocks in columns k and k + 1: every column has two members and every row
    // two columns, so without a cap this would be one table of (n / 2)² cells.
    let n = 4000;
    let blocks: Vec<Block> = (0..n)
        .map(|i| {
            let (row, col) = (i / 2, i / 2 + i % 2);
            let (x, y) = (10.0 + col as f64 * 20.0, 10_000.0 - row as f64 * 14.0);
            Block {
                text: "x".into(),
                rect: [x, y, x + 8.0, y + 12.0],
                size: 11.0,
                bold: false,
                italic: false,
                color: [0.0; 3],
                rotation: 0.0,
                space_around: [false; 2],
                font: String::new(),
                written_break: false,
                end_lines: None,
            }
        })
        .collect();
    let started = std::time::Instant::now();
    let (tables, _) = tables(&blocks);
    assert!(tables.iter().all(|t| t.cols.len() <= MAX_COLS), "{} columns", tables.iter().map(|t| t.cols.len()).max().unwrap_or(0));
    assert!(started.elapsed() < std::time::Duration::from_secs(5), "took {:?}", started.elapsed());
}

#[test]
fn word_opens_tables_up_to_its_column_limit() {
    // Rows of short numbers on a regular grid, n columns wide.
    let grid = |n: usize| Page {
        width: 1500.0,
        height: 792.0,
        blocks: (0..3)
            .flat_map(|row| {
                (0..n).map(move |col| {
                    let (x, y) = (20.0 + col as f64 * 22.0, 700.0 - row as f64 * 14.0);
                    Block {
                        text: (col + 1).to_string(),
                        rect: [x, y, x + 8.0, y + 8.0],
                        size: 8.0,
                        bold: false,
                        italic: false,
                        color: [0.0; 3],
                        rotation: 0.0,
                        space_around: [false; 2],
                        font: String::new(),
                        written_break: false,
                        end_lines: None,
                    }
                })
            })
            .collect(),
        images: Vec::new(),
        background: None,
        ..Default::default()
    };
    let grid_cols = |p: &Page| part(&docx(std::slice::from_ref(p), "Grid"), "word/document.xml").matches("<w:gridCol ").count();
    assert_eq!(grid_cols(&grid(63)), 63, "63 columns is still a table");
    // Word refuses to open a document with a 64-column table, so that grid stays text.
    assert_eq!(grid_cols(&grid(64)), 0);
}

fn block(t: &str, x0: f64, y0: f64, x1: f64, y1: f64) -> Block {
    Block {
        text: t.into(),
        rect: [x0, y0, x1, y1],
        size: 12.0,
        bold: false,
        italic: false,
        color: [0.0; 3],
        rotation: 0.0,
        space_around: [false; 2],
        font: String::new(),
        written_break: false,
        end_lines: None,
    }
}

/// WHIQ (item 79.6): the exports are set in the PDF's typefaces — Word's and a slide's runs each in its own, the document in its body text's.
#[test]
fn the_exports_are_set_in_the_pdfs_typefaces() {
    let set = |t: &str, y: f64, font: &str| Block { font: font.into(), ..block(t, 72.0, y, 400.0, y + 12.0) };
    let p = Page {
        width: 612.0,
        height: 792.0,
        blocks: vec![
            set("The contract sum is a lump sum.", 700.0, "Carlito"),
            set("Payment is monthly, against an application.", 680.0, "Carlito"),
            set("Code 7", 660.0, "Source Code Pro"),
            set("Untitled", 640.0, ""),
        ],
        ..Default::default()
    };
    let bytes = docx(std::slice::from_ref(&p), "Fonts");
    let styles = part(&bytes, "word/styles.xml");
    assert!(styles.contains("<w:docDefaults><w:rPrDefault><w:rPr><w:rFonts w:ascii=\"Carlito\" w:hAnsi=\"Carlito\""), "{styles}");
    let doc = part(&bytes, "word/document.xml");
    assert_eq!(doc.matches("w:ascii=\"Carlito\"").count(), 2, "{doc}");
    assert_eq!(doc.matches("w:ascii=\"Source Code Pro\"").count(), 1, "{doc}");
    // the siblings: HTML's, RTF's and the workbook's text in the body typeface, a slide's runs each in its own
    let one = std::slice::from_ref(&p);
    assert!(crate::html(one, "Fonts").contains("font-family:'Carlito',sans-serif"));
    assert!(crate::rtf(one).starts_with("{\\rtf1\\ansi\\deff0{\\fonttbl{\\f0 Carlito;}}"));
    let book = crate::xlsx(one, crate::Sheets::Document, None, "Fonts");
    assert!(part(&book.bytes, "xl/styles.xml").contains("<name val=\"Carlito\"/>"));
    let slide = part(&crate::pptx(one, "Fonts"), "ppt/slides/slide1.xml");
    assert!(slide.contains("<a:latin typeface=\"Source Code Pro\"/>") && slide.contains("<a:latin typeface=\"Carlito\"/>"), "{slide}");
    // a PDF that names no font: no font is set, each format's own stays
    let none = Page { blocks: vec![set("Plain", 700.0, "")], ..p };
    assert!(!part(&docx(std::slice::from_ref(&none), "None"), "word/styles.xml").contains("docDefaults"));
    assert!(crate::rtf(std::slice::from_ref(&none)).contains("{\\f0 Helvetica;}"));
}

/// #2806: a sentence whose link is set in another colour or font runs on as separate blocks
/// on one line. They are not table columns, even when several such lines share left edges.
#[test]
fn a_link_inside_a_sentence_is_not_a_table_column() {
    let blue = |t: &str, x0: f64, y0: f64, x1: f64, y1: f64| Block { color: [0.02, 0.388, 0.757], ..block(t, x0, y0, x1, y1) };
    let p = Page {
        width: 612.0,
        height: 792.0,
        blocks: vec![
            block("6.3. 2. All content shown at", 121.7, 710.3, 272.0, 724.9),
            blue("http", 273.5, 710.3, 294.1, 724.9),
            blue("s", 294.1, 709.8, 298.8, 725.8),
            blue("://women", 298.8, 710.3, 348.0, 724.9),
            blue("g", 348.1, 709.8, 353.7, 725.8),
            blue("randprix.fide.com", 353.7, 710.3, 443.2, 724.9),
            block("shall be reviewed and approved by the Press Officer.", 164.3, 622.5, 533.1, 724.9),
            block("6.3. 3. The Organiser shall warrant that", 121.7, 601.8, 345.1, 616.5),
            blue("https://womengrandprix.fide.com", 350.2, 601.3, 519.9, 617.4),
            block("is managed in a professional way and furthermore that it is capable of", 164.3, 557.9, 533.0, 616.5),
            block("6. 3. 4. The Press Officer shall report to the FIDE Head of PR.", 121.7, 516.6, 530.3, 551.9),
            block("conducted during a WGP tournament.", 164.3, 502.0, 352.5, 516.6),
        ],
        images: Vec::new(),
        background: None,
        ..Default::default()
    };
    let h = html(std::slice::from_ref(&p), "Regulations");
    assert!(!h.contains("<table>"), "running text became a table: {h}");
    // The link is a run of its sentence, in its own colour (#4158).
    assert!(h.contains("<p>6.3. 2. All content shown at <span style=\"color:#0563C1\">http</span>"), "{h}");
    for b in &p.blocks {
        assert!(h.contains(&b.text), "{} was lost: {h}", b.text);
    }
}

/// #2806: lines that each run on into a link starting at the same place are sentences, not a
/// two-column table, even three in a row.
#[test]
fn sentences_that_run_on_into_links_are_not_a_table() {
    let blue = |t: &str, x0: f64, y0: f64, x1: f64, y1: f64| Block { color: [0.02, 0.388, 0.757], ..block(t, x0, y0, x1, y1) };
    let mut blocks = Vec::new();
    for (n, lead) in ["Rules are published at", "Pairings are posted at", "Results are listed at"].iter().enumerate() {
        let y = 700.0 - 16.0 * n as f64;
        blocks.push(block(lead, 72.0, y, 211.0, y + 12.0));
        blocks.push(blue("https://example.org/event", 212.5, y, 360.0, y + 12.0));
    }
    let p = Page { width: 612.0, height: 792.0, blocks, images: Vec::new(), background: None, ..Default::default() };
    let h = html(std::slice::from_ref(&p), "Event");
    assert!(!h.contains("<table>"), "sentences became a table: {h}");
    assert_eq!(h.matches("https://example.org/event").count(), 3, "{h}");
}

/// A continuation can drift into a grid column covered by the preceding cell's span.
/// It must remain available as paragraph text if that slot never becomes an output cell.
#[test]
fn table_spans_do_not_consume_text_they_do_not_emit() {
    let mut blocks = vec![
        Block { size: 12.0, ..block("ABCDEFGHIJK", 72.1, 697.0, 151.3, 710.8) },
        Block { size: 12.0, color: [0.0, 0.0, 1.0], ..block("LOST", 150.4, 697.0, 179.2, 710.8) },
        Block { size: 12.0, ..block("R0", 250.0, 697.0, 264.4, 710.8) },
    ];
    for row in 1..=4 {
        let y = 697.0 - f64::from(row) * 50.0;
        for (text, left, right) in [(format!("L{row}"), 72.1, 86.5), (format!("M{row}"), 146.4, 160.8), (format!("R{row}"), 250.0, 264.4)] {
            blocks.push(Block { size: 12.0, ..block(&text, left, y, right, y + 13.8) });
        }
    }
    let p = Page { width: 612.0, height: 792.0, blocks, ..Page::default() };
    let (tables, consumed) = tables(&p.blocks);
    assert_eq!(tables.len(), 1);
    assert_eq!(tables[0].rows[0][0].span, 2);
    assert!(!consumed[1], "a covered slot did not emit its text");
    assert!(consumed.iter().enumerate().all(|(index, used)| index == 1 || *used));
    let outputs = [
        html(std::slice::from_ref(&p), "Continuations"),
        part(&docx(std::slice::from_ref(&p), "Continuations"), "word/document.xml"),
        rtf(std::slice::from_ref(&p)),
        part(&pptx(std::slice::from_ref(&p), "Continuations"), "ppt/slides/slide1.xml"),
    ];
    for output in outputs {
        for b in &p.blocks {
            assert_eq!(output.matches(&b.text).count(), 1, "{} must survive exactly once", b.text);
        }
    }
}

/// #2806: a superscript right after a number ("1" "st") continues its cell; the prize table
/// around it stays a table.
#[test]
fn a_superscript_beside_a_number_keeps_its_table() {
    let mut blocks = vec![block("PLACE", 100.0, 700.0, 140.0, 712.0), block("PRIZE (euros)", 300.0, 700.0, 380.0, 712.0)];
    for (n, (row, sup)) in [("1", "st"), ("2", "nd"), ("3", "rd"), ("4", "th")].iter().enumerate() {
        let y = 680.0 - 20.0 * n as f64;
        blocks.push(block(row, 100.0, y, 106.0, y + 12.0));
        blocks.push(Block { size: 8.0, ..block(sup, 106.0, y + 5.0, 113.0, y + 13.0) });
        blocks.push(block(&format!("{},000", 30 - 5 * n), 300.0, y, 340.0, y + 12.0));
    }
    let p = Page { width: 612.0, height: 792.0, blocks, images: Vec::new(), background: None, ..Default::default() };
    let h = html(std::slice::from_ref(&p), "Prizes");
    assert!(h.contains("<table>"), "the prize table was lost: {h}");
    assert!(h.contains("30,000") && h.contains("15,000"), "{h}");
    let (tables, consumed) = tables(&p.blocks);
    assert!(consumed.iter().all(|used| *used), "ordinary table continuations stay in their cells");
    let cells: Vec<&str> = tables.iter().flat_map(|t| &t.rows).flatten().map(|c| c.text.as_str()).collect();
    assert!(["st", "nd", "rd", "th"].iter().all(|suffix| cells.contains(suffix)));
}

#[test]
fn two_column_body_text_is_not_mistaken_for_a_table() {
    let para = |t: &str, x: f64, y: f64| Block {
        text: t.into(),
        rect: [x, y, x + 200.0, y + 90.0], // nine lines tall: body text, not a cell
        size: 11.0,
        bold: false,
        italic: false,
        color: [0.0; 3],
        rotation: 0.0,
        space_around: [false; 2],
        font: String::new(),
        written_break: false,
        end_lines: None,
    };
    let p = Page {
        width: 612.0,
        height: 792.0,
        blocks: vec![
            para("Left column text of the page, long enough to be a flowing paragraph.", 72.0, 500.0),
            para("Right column text of the page, long enough to be a flowing paragraph.", 320.0, 500.0),
            para("Second left block, still a tall flowing paragraph rather than a cell.", 72.0, 400.0),
            para("Second right block, still a tall flowing paragraph rather than a cell.", 320.0, 400.0),
        ],
        images: Vec::new(),
        background: None,
        ..Default::default()
    };
    let h = html(&[p], "Paper");
    assert!(!h.contains("<table>"), "tall two-column text must stay paragraphs: {h}");
}

/// #1936: every picture Word is told to draw (`r:embed`) names a relationship whose target is a
/// file in the package, with a content type; JPEG pictures too, inline or placed.
#[test]
fn word_pictures_resolve_to_media_in_the_package() {
    let jpeg = Image { ext: "jpg", bytes: [0xFF, 0xD8, 0xFF, 0xD9].as_slice().into(), ..page().images[0].clone() };
    for placed in [false, true] {
        let mut p = page();
        p.images = vec![jpeg.clone()];
        if placed {
            p.images[0].rect = [72.0, 640.0, 272.0, 790.0];
            p.blocks[0].rect = [72.0, 700.0, 300.0, 760.0];
        }
        let zip = docx(&[p], "T");
        let xml = part(&zip, "word/document.xml");
        assert_eq!(xml.contains("<wp:anchor "), placed, "{xml}");
        let rels = part(&zip, "word/_rels/document.xml.rels");
        let embed = xml.split("r:embed=\"").nth(1).and_then(|r| r.split('"').next()).unwrap();
        let rel = rels.split(&format!("Id=\"{embed}\"")).nth(1).unwrap();
        assert!(rel.contains("relationships/image\""), "{rels}");
        let target = rel.split("Target=\"").nth(1).and_then(|t| t.split('"').next()).unwrap();
        assert_eq!(target, "media/image1.jpg");
        assert!(zip.windows(21).any(|w| w == b"word/media/image1.jpg"));
        assert!(part(&zip, "[Content_Types].xml").contains("Extension=\"jpg\" ContentType=\"image/jpeg\""));
        assert!(xml.matches("<wp:docPr ").count() == 1 && !xml.contains("<v:imagedata"));
    }
}

#[test]
fn word_export_bounds_the_number_of_pictures_and_skips_empty_ones() {
    let mut p = page();
    let one = p.images[0].clone();
    p.images = vec![Image { bytes: [].as_slice().into(), ..one.clone() }];
    p.images.extend(std::iter::repeat_n(one, MAX_MEDIA + 10));
    let zip = docx(&[p], "T");
    let rels = part(&zip, "word/_rels/document.xml.rels");
    assert_eq!(rels.matches("relationships/image\"").count(), MAX_MEDIA);
}

/// The flowing paragraphs of a Word document (table cells left out), each as its runs' text
/// and whether the run is italic.
fn word_paragraphs(xml: &str) -> Vec<Vec<(String, bool)>> {
    let body = xml.split("<w:tbl>").map(|s| s.split_once("</w:tbl>").map_or(s, |(_, after)| after)).collect::<String>();
    body.split("<w:p>")
        .skip(1)
        .map(|p| {
            let p = p.split_once("</w:p>").map_or(p, |(inside, _)| inside);
            p.split("<w:r>")
                .skip(1)
                .filter_map(|r| {
                    let text = r.split_once("<w:t xml:space=\"preserve\">")?.1.split_once("</w:t>")?.0;
                    Some((text.to_string(), r.contains("<w:i/>")))
                })
                .collect::<Vec<_>>()
        })
        .filter(|runs| !runs.is_empty())
        .collect()
}

fn runs(r: &[(&str, bool)]) -> Vec<(String, bool)> {
    r.iter().map(|(t, i)| (t.to_string(), *i)).collect()
}

/// "Before *Chevron* after." on one line: the roman text, the italic case name and the roman
/// text after it, the way reading blocks split a sentence at its style changes (#4158). The
/// italic face stands a little taller than the roman one around it.
fn italic_sentence() -> Vec<Block> {
    vec![
        block("Before", 72.0, 700.0, 110.0, 712.0),
        Block { italic: true, ..block("Chevron", 113.0, 700.0, 158.0, 712.6) },
        block("after.", 161.0, 700.0, 190.0, 712.0),
    ]
}

/// #4158: a run in another style inside a sentence stays in that sentence's paragraph, as a
/// run in its own style, in every Office format.
#[test]
fn an_italic_word_stays_in_its_sentence() {
    let mut blocks = italic_sentence();
    blocks.push(block("The next line is a paragraph of its own.", 72.0, 684.0, 300.0, 696.0));
    let p = Page { width: 612.0, height: 792.0, blocks, images: Vec::new(), background: None, ..Default::default() };
    let xml = part(&docx(std::slice::from_ref(&p), "Opinion"), "word/document.xml");
    assert_eq!(
        word_paragraphs(&xml),
        vec![runs(&[("Before ", false), ("Chevron ", true), ("after.", false)]), runs(&[("The next line is a paragraph of its own.", false)])],
        "{xml}"
    );
    let h = html(std::slice::from_ref(&p), "Opinion");
    assert!(h.contains("<p>Before <em>Chevron </em>after.</p>"), "{h}");
    let r = rtf(std::slice::from_ref(&p));
    assert!(r.contains("{\\pard\\fs24 Before {\\fs24\\b0\\i\\cf0 Chevron }{\\fs24\\b0\\i0\\cf0 after.}\\par}"), "{r}");
    // The longest line is the slide's title; the sentence is one paragraph of the body.
    let pxml = part(&pptx(std::slice::from_ref(&p), "Opinion"), "ppt/slides/slide1.xml");
    assert!(
        pxml.contains("<a:p><a:r><a:rPr sz=\"1200\"></a:rPr><a:t>Before </a:t></a:r><a:r><a:rPr sz=\"1200\" i=\"1\"></a:rPr><a:t>Chevron </a:t></a:r><a:r><a:rPr sz=\"1200\"></a:rPr><a:t>after.</a:t></a:r></a:p>"),
        "{pxml}"
    );
}

/// #4158: the runs keep their order along the line whatever order the blocks come in, and the
/// paragraph keeps its place on the page, though the italic run stands taller than the first.
#[test]
fn a_sentence_keeps_its_reading_order() {
    let mut blocks = vec![block("Then the next line.", 72.0, 684.0, 200.0, 696.0)];
    blocks.extend(italic_sentence().into_iter().rev());
    let p = Page { width: 612.0, height: 792.0, blocks, images: Vec::new(), background: None, ..Default::default() };
    let xml = part(&docx(std::slice::from_ref(&p), "Opinion"), "word/document.xml");
    assert_eq!(
        word_paragraphs(&xml),
        vec![runs(&[("Before ", false), ("Chevron ", true), ("after.", false)]), runs(&[("Then the next line.", false)])],
        "{xml}"
    );
}

/// The text of a block leaves out the spaces at its ends, and the box of a run often takes in
/// its trailing space, so runs can touch. The source's own space still separates them; runs
/// that touch with no space between them (a superscript) stay joined.
#[test]
fn runs_keep_the_spaces_the_source_had_between_them() {
    let blocks = vec![
        Block { space_around: [false, true], ..block("Before", 72.0, 700.0, 113.0, 712.0) },
        Block { italic: true, ..block("Chevron", 113.0, 700.0, 158.0, 712.0) },
        Block { space_around: [true, false], ..block("after.", 158.0, 700.0, 190.0, 712.0) },
        block("E = mc", 72.0, 660.0, 110.0, 672.0),
        Block { size: 8.0, ..block("2", 110.0, 665.0, 115.0, 673.0) },
    ];
    let p = Page { width: 612.0, height: 792.0, blocks, images: Vec::new(), background: None, ..Default::default() };
    let xml = part(&docx(std::slice::from_ref(&p), "Spaces"), "word/document.xml");
    assert_eq!(
        word_paragraphs(&xml),
        vec![runs(&[("Before ", false), ("Chevron ", true), ("after.", false)]), runs(&[("E = mc", false), ("2", false)])],
        "{xml}"
    );
}
/// Text turned another way (a label up the margin) is not a run of the line it touches.
#[test]
fn turned_text_is_not_a_run_of_the_line_beside_it() {
    let blocks = vec![block("Before", 72.0, 700.0, 110.0, 712.0), Block { rotation: 90.0, ..block("SIDE", 111.0, 690.0, 123.0, 720.0) }];
    let p = Page { width: 612.0, height: 792.0, blocks, images: Vec::new(), background: None, ..Default::default() };
    let h = html(std::slice::from_ref(&p), "Turned");
    assert!(h.contains("<p>Before</p>") && h.contains("<p>SIDE</p>"), "{h}");
}
/// A block that starts where the line above ends is the next line, not a run of it.
#[test]
fn a_block_on_the_next_line_starts_a_paragraph() {
    let blocks = vec![
        block("The first line ends here", 72.0, 700.0, 190.0, 712.0),
        Block { italic: true, ..block("and the next starts there.", 190.5, 690.0, 320.0, 702.0) },
    ];
    let p = Page { width: 612.0, height: 792.0, blocks, images: Vec::new(), background: None, ..Default::default() };
    let xml = part(&docx(std::slice::from_ref(&p), "Lines"), "word/document.xml");
    assert_eq!(word_paragraphs(&xml), vec![runs(&[("The first line ends here", false)]), runs(&[("and the next starts there.", true)])], "{xml}");
}

/// A superscript beside a table cell stays in the table: table detection consumes it before
/// paragraphs are formed, and a sentence after the table still keeps its italic run.
#[test]
fn table_cells_are_not_runs_of_a_paragraph() {
    let mut blocks = vec![block("PLACE", 100.0, 700.0, 140.0, 712.0), block("PRIZE (euros)", 300.0, 700.0, 380.0, 712.0)];
    for (n, (row, sup)) in [("1", "st"), ("2", "nd"), ("3", "rd")].iter().enumerate() {
        let y = 680.0 - 20.0 * n as f64;
        blocks.push(block(row, 100.0, y, 106.0, y + 12.0));
        blocks.push(Block { size: 8.0, ..block(sup, 106.0, y + 5.0, 113.0, y + 13.0) });
        blocks.push(block(&format!("{},000", 30 - 5 * n), 300.0, y, 340.0, y + 12.0));
    }
    blocks.extend(italic_sentence().into_iter().map(|b| Block { rect: [b.rect[0], b.rect[1] - 200.0, b.rect[2], b.rect[3] - 200.0], ..b }));
    let p = Page { width: 612.0, height: 792.0, blocks, images: Vec::new(), background: None, ..Default::default() };
    let xml = part(&docx(std::slice::from_ref(&p), "Prizes"), "word/document.xml");
    assert_eq!(xml.matches("<w:tbl>").count(), 1, "{xml}");
    for cell in ["st", "nd", "rd", "30,000"] {
        assert_eq!(xml.matches(&format!("preserve\">{cell}</w:t>")).count(), 1, "{cell}: {xml}");
    }
    // The cells are all in the table: the only flowing paragraph is the sentence.
    assert_eq!(word_paragraphs(&xml), vec![runs(&[("Before ", false), ("Chevron ", true), ("after.", false)])], "{xml}");
}

/// A bold lead-in followed by body text on its line is body text, not a heading; a heading
/// with a smaller footnote marker after it stays a heading.
#[test]
fn a_paragraph_is_a_heading_only_when_its_text_is() {
    let blocks = vec![
        Block { size: 24.0, ..block("Annual Report", 72.0, 740.0, 250.0, 764.0) },
        Block { size: 14.0, ..block("1", 251.0, 752.0, 258.0, 766.0) },
        Block { bold: true, ..block("Summary", 72.0, 700.0, 125.0, 712.0) },
        block("the year closed with more members than it opened with, and fewer debts.", 128.0, 700.0, 540.0, 712.0),
    ];
    let p = Page { width: 612.0, height: 792.0, blocks, images: Vec::new(), background: None, ..Default::default() };
    let xml = part(&docx(std::slice::from_ref(&p), "Report"), "word/document.xml");
    assert_eq!(xml.matches("<w:pStyle w:val=\"Heading1\"/>").count(), 1, "{xml}");
    assert!(!xml.contains("Heading2"), "the lead-in made its paragraph a heading: {xml}");
    assert_eq!(word_paragraphs(&xml).len(), 2, "{xml}");
}

/// #1595: Markdown gets the headings, paragraphs and a rule between pages, in reading order;
/// images are left out.
#[test]
fn markdown_has_headings_paragraphs_and_page_rules_in_order() {
    let md = markdown(&[page(), page()]);
    let order: Vec<usize> = ["# Annual Report\n\n", "## Overview\n\n", "Some \\<body\\> text \\& more", "Body text after the picture", "\n\n---\n\n"]
        .iter()
        .map(|x| md.find(x).unwrap_or_else(|| panic!("{x:?} missing in {md}")))
        .collect();
    assert!(order.windows(2).all(|w| w[0] < w[1]), "{md}");
    assert_eq!(md.matches("\n---\n").count(), 1, "one rule between two pages: {md}");
    assert_eq!(md.matches("# Annual Report").count(), 2, "{md}");
    assert!(!md.contains("PNG") && !md.contains("!["), "images are left out: {md}");
    assert!(md.ends_with(".\n") && !md.ends_with("\n\n"), "{md:?}");
}

/// #1595: text Markdown would read as markup stays text, emphasis wraps a run without its outer
/// spaces, and a detected table becomes a pipe table with its first row as the header.
#[test]
fn markdown_escapes_markup_and_keeps_emphasis_and_tables() {
    let b = |t: &str, y: f64, bold: bool, italic: bool| Block {
        text: t.into(),
        rect: [72.0, y, 500.0, y + 11.0],
        size: 11.0,
        bold,
        italic,
        color: [0.0; 3],
        rotation: 0.0,
        space_around: [false; 2],
        font: String::new(),
        written_break: false,
        end_lines: None,
    };
    let p = Page {
        width: 612.0,
        height: 792.0,
        blocks: vec![
            b("- not a list item, and long enough to make eleven points the body size here", 700.0, false, false),
            b("1. not a numbered item either", 650.0, false, false),
            b("*stars* _under_ `tick` [link](x) a|b # #tag\u{1}\nnext", 600.0, false, false),
            b("Strong words in a sentence of their own.", 550.0, true, false),
            b("slanted", 500.0, false, true),
        ],
        images: Vec::new(),
        background: None,
        ..Default::default()
    };
    let md = markdown(&[p]);
    assert!(md.contains("\\- not a list item"), "{md}");
    assert!(md.contains("1\\. not a numbered item"), "{md}");
    assert!(md.contains("\\*stars\\* \\_under\\_ \\`tick\\` \\[link\\](x) a\\|b \\# \\#tag next"), "{md}");
    assert!(md.contains("**Strong words in a sentence of their own.**"), "{md}");
    // Markdown reads no emphasis where a marker sits next to a space: the outer spaces go outside.
    assert_eq!(emphasis(" two words ", true, false, false, false), " **two words** ");
    assert_eq!(emphasis("both", true, true, true, true), "***both***");
    assert_eq!(emphasis("  ", true, true, true, true), "  ", "nothing to mark");
    // Runs in one style are one: two bold runs side by side don't meet as `****`.
    assert_eq!(paragraph(&[("hello", true, false), ("world", true, false)]), "**helloworld**");
    // Markers inside a word would stay literal in CommonMark, so a run there gets HTML tags.
    assert_eq!(paragraph(&[("foo", false, false), (".", true, false), ("bar", false, false)]), "foo<strong>.</strong>bar");
    assert_eq!(paragraph(&[("x", true, false), ("y", false, true)]), "<strong>x</strong>*y*", "two styles side by side");
    // `*` may sit inside a word, and before punctuation that follows a letter.
    assert_eq!(paragraph(&[("foo", false, false), ("bar", true, false), ("baz", false, false)]), "foo**bar**baz");
    assert_eq!(paragraph(&[("a ", false, false), ("b", true, false), (" c", false, false)]), "a **b** c");
    assert_eq!(paragraph(&[("say ", false, false), ("this", false, true), (", then", false, false)]), "say *this*, then");
    assert!(md.contains("*slanted*"), "{md}");
    assert!(!md.chars().any(|c| !allowed(c)), "{md:?}");

    let md = markdown(&[table_page()]);
    let rows: Vec<&str> = md.lines().filter(|l| l.starts_with('|')).collect();
    assert_eq!(rows.first(), Some(&"| Meter | Unit | Reading |"), "{md}");
    assert_eq!(rows.get(1), Some(&"| --- | --- | --- |"), "{md}");
    assert!(rows.contains(&"| A1 | kWh | 37414.00 |"), "{md}");
    assert!(rows.iter().all(|r| r.matches(" | ").count() == 2), "every row has the header's three cells: {md}");
}

/// A block of body text at `rect` (y up).
fn body(text: &str, rect: [f64; 4]) -> Block {
    Block {
        text: text.into(),
        rect,
        size: 10.0,
        bold: false,
        italic: false,
        color: [0.0; 3],
        rotation: 0.0,
        space_around: [false; 2],
        font: String::new(),
        written_break: false,
        end_lines: None,
    }
}

#[test]
fn two_columns_are_read_column_by_column_after_a_title_across_both() {
    let mut title = body("Report title", [50.0, 760.0, 545.0, 780.0]);
    title.size = 20.0;
    let page = Page {
        width: 595.0,
        height: 842.0,
        blocks: vec![
            title,
            body("Left one.", [50.0, 650.0, 280.0, 700.0]),
            body("Right one.", [315.0, 640.0, 545.0, 696.0]),
            body("Left two.", [50.0, 550.0, 280.0, 600.0]),
            body("Right two.", [315.0, 540.0, 545.0, 596.0]),
        ],
        images: Vec::new(),
        background: None,
        ..Default::default()
    };
    let md = markdown(&[page]);
    let at = |s: &str| md.find(s).unwrap_or_else(|| panic!("{s} missing: {md}"));
    assert!(at("Report title") < at("Left one."), "{md}");
    assert!(at("Left one.") < at("Left two."), "{md}");
    assert!(at("Left two.") < at("Right one."), "{md}");
    assert!(at("Right one.") < at("Right two."), "{md}");
}

#[test]
fn labels_and_their_values_are_read_row_by_row() {
    let mut blocks = Vec::new();
    for (k, (label, value)) in [("Name:", "Ada"), ("Site:", "Dorra yard"), ("Date:", "Monday")].iter().enumerate() {
        let y = 700.0 - k as f64 * 30.0;
        blocks.push(body(label, [50.0, y, 90.0, y + 12.0]));
        blocks.push(body(value, [200.0, y, 520.0, y + 12.0]));
    }
    let order = reading_order(&blocks.iter().map(|b| b.rect).collect::<Vec<_>>());
    assert_eq!(order, vec![0, 1, 2, 3, 4, 5]);
}

#[test]
fn reading_order_is_total_on_odd_boxes() {
    assert!(reading_order(&[]).is_empty());
    let odd = [[f64::NAN, 0.0, 1.0, 1.0], [f64::INFINITY; 4], [5.0, 5.0, 4.0, 4.0]];
    let mut o = reading_order(&odd);
    o.sort_unstable();
    assert_eq!(o, vec![0, 1, 2]);
    // Deep piles of boxes stop cutting at the depth bound and are still all read.
    let many: Vec<[f64; 4]> = (0..2000).map(|i| [0.0, -(i as f64) * 3.0, 10.0, -(i as f64) * 3.0 + 1.0]).collect();
    assert_eq!(reading_order(&many).len(), 2000);
}

#[test]
fn right_aligned_number_columns_are_joined_under_their_header() {
    let s = |v: &[&str]| v.iter().map(|x| x.to_string()).collect::<Vec<_>>();
    let grid = vec![s(&["Item", "Qty", "", "", "Rate"]), s(&["1", "", "523", "", "3.5"]), s(&["2", "", "", "27", "4.0"])];
    let out = super::as_markdown::merge_sparse_columns(grid);
    assert_eq!(out, vec![s(&["Item", "Qty", "Rate"]), s(&["1", "523", "3.5"]), s(&["2", "27", "4.0"])]);
    // A full table is left alone.
    let full = vec![s(&["a", "b"]), s(&["1", "2"])];
    assert_eq!(super::as_markdown::merge_sparse_columns(full.clone()), full);
}

/// A line of 10 pt text from `x0` to `x1` whose box starts at `y0`: 12 pt tall, so lines 14 pt
/// apart leave 2 pt between their boxes.
fn line(t: &str, x0: f64, x1: f64, y0: f64) -> Block {
    Block { size: 10.0, ..block(t, x0, y0, x1, y0 + 12.0) }
}

/// The text of each flowing paragraph Word gets for a page of `blocks`.
fn word_texts(blocks: Vec<Block>) -> Vec<String> {
    let p = Page { width: 612.0, height: 792.0, blocks, ..Page::default() };
    let file = docx(&[p], "Lines");
    let mut xml = part(&file, "word/document.xml");
    // A list item shows its list's bullet in front of its text, as Word shows it (item 79).
    if xml.contains("<w:numPr>") {
        let numbering = part(&file, "word/numbering.xml");
        let bullets: Vec<&str> = numbering.split("<w:lvlText w:val=\"").skip(1).map(|s| s.split('"').next().unwrap_or("")).collect();
        for (n, b) in bullets.iter().enumerate() {
            let b = b.replace("&amp;", "&");
            for bidi in ["", "<w:bidi/>"] {
                xml = xml.replace(
                    &format!("<w:numId w:val=\"{}\"/></w:numPr>{bidi}</w:pPr>", n + 1),
                    &format!("<w:numId w:val=\"{}\"/></w:numPr>{bidi}</w:pPr><w:r><w:t xml:space=\"preserve\">{b} </w:t></w:r>", n + 1),
                );
            }
        }
    }
    word_paragraphs(&xml).into_iter().map(|runs| runs.into_iter().map(|(t, _)| t).collect()).collect()
}

/// A sentence over three lines, as the reading blocks give it: split at each style change, a
/// bold name in the first line and a slanted name in the second whose box leans 2.5 pt into the
/// comma after it (#4158). The next paragraph follows after paragraph space.
fn wrapped_sentence() -> Vec<Block> {
    vec![
        line("The parties to this lease are the owner,", 72.0, 262.0, 700.0),
        Block { bold: true, ..line("Harbour Lane Properties", 265.0, 400.0, 700.0) },
        line(", of 4 Quay Street, and the", 400.5, 540.0, 700.0),
        line("tenant named in the schedule,", 72.0, 215.0, 686.0),
        Block { italic: true, ..line("Blue Finch Studio", 218.0, 312.0, 686.0) },
        line(", who agree as follows to rent the upper", 309.5, 538.0, 686.0),
        line("rooms for the whole of the term.", 72.0, 230.0, 672.0),
        line("Rent is paid monthly in advance.", 72.0, 230.0, 640.0),
    ]
}

/// #4158: a sentence that wraps onto the next line after a change of style is one paragraph in
/// every format, its lines joined by a word space.
#[test]
fn a_sentence_that_wraps_after_a_style_change_is_one_paragraph() {
    let sentence = "The parties to this lease are the owner, Harbour Lane Properties, of 4 Quay Street, and the tenant named in the \
schedule, Blue Finch Studio, who agree as follows to rent the upper rooms for the whole of the term.";
    assert_eq!(word_texts(wrapped_sentence()), [sentence, "Rent is paid monthly in advance."]);
    let p = Page { width: 612.0, height: 792.0, blocks: wrapped_sentence(), ..Page::default() };
    let h = html(std::slice::from_ref(&p), "Lease");
    assert_eq!(h.matches("<p>").count(), 2, "{h}");
    assert!(
        h.contains(
            "<p>The parties to this lease are the owner, <strong>Harbour Lane Properties</strong>, of 4 Quay Street, and the tenant \
named in the schedule, <em>Blue Finch Studio</em>, who agree as follows to rent the upper rooms for the whole of the term.</p>"
        ),
        "{h}"
    );
    let r = rtf(std::slice::from_ref(&p));
    assert_eq!(r.matches("{\\pard").count(), 2, "{r}");
    // On a slide the last of the paragraphs set largest is the title; the sentence is one paragraph.
    let s = part(&pptx(std::slice::from_ref(&p), "Lease"), "ppt/slides/slide1.xml");
    let slide: Vec<String> =
        s.split("<a:p>").skip(1).map(|p| p.split("<a:t>").skip(1).filter_map(|t| t.split_once("</a:t>").map(|(t, _)| t)).collect()).collect();
    assert!(slide.iter().any(|p| p == sentence), "{s}");
}

/// A slanted word's box leans into the word after it by about a quarter of its size, so that
/// word still runs on from it; text that starts further back is drawn over the text before it,
/// not after it.
#[test]
fn a_slanted_word_that_leans_into_the_next_stays_in_its_line() {
    let leaning = vec![
        line("named in the schedule,", 72.0, 180.0, 700.0),
        Block { italic: true, ..line("Blue Finch Studio", 183.0, 276.0, 700.0) },
        line(", who agree", 273.5, 330.0, 700.0),
    ];
    assert_eq!(word_texts(leaning), ["named in the schedule, Blue Finch Studio, who agree"]);
    let over = vec![line("A label", 72.0, 120.0, 700.0), line("over another", 115.0, 180.0, 700.0)];
    assert_eq!(word_texts(over), ["A label", "over another"]);
}

/// A line runs on into the next only when it reaches the right edge of the text and the next
/// starts just below at the same left edge, in the same size. A line that ends a sentence or ends
/// short, and a next line that is a heading, a list item, indented or after paragraph space, keep
/// their paragraph break. Each case is a page of its own.
#[test]
fn a_paragraph_breaks_where_its_line_does_not_run_on() {
    let full = "The tenant keeps the rooms, the stairs and the shared yard clean and in good repair";
    let next = "throughout the term of the lease";
    let first = |t: &str| line(t, 72.0, 540.0, 700.0);
    let second = |t: &str| line(t, 72.0, 240.0, 686.0);
    assert_eq!(word_texts(vec![first(full), second(next)]), [format!("{full} {next}")]);
    assert_eq!(word_texts(vec![first("Изпълнителят поддържа сървърите и мрежата на"), second("възложителя в работно състояние")]).len(), 1);
    let heading = |b: Block| Block { bold: true, ..b };
    for (why, blocks) in [
        ("a sentence ends", vec![first(&format!("{full}.")), second(next)]),
        ("a sentence ends in quotes", vec![first("Страните се договориха „за срок от една година.“"), second(next)]),
        ("the line ends short", vec![line(next, 72.0, 240.0, 700.0), line(full, 72.0, 540.0, 686.0)]),
        ("paragraph space", vec![first(full), line(next, 72.0, 240.0, 676.0)]),
        ("an indent", vec![first(full), line(next, 90.0, 258.0, 686.0)]),
        ("a larger size", vec![first(full), Block { size: 12.0, ..second(next) }]),
        ("a numbered item", vec![first(full), second("2. The tenant pays the rent")]),
        ("a lettered item", vec![first(full), second("а) поддръжка на сървърите")]),
        ("a bulleted item", vec![first(full), second("• the stairs")]),
        ("a heading below", vec![first(full), heading(second("Rent and deposit"))]),
        ("a heading above", vec![heading(first("Obligations of the tenant")), second(next)]),
    ] {
        assert_eq!(word_texts(blocks).len(), 2, "{why}");
    }
}

#[test]
fn list_items_are_told_from_text() {
    for item in ["• item", "\u{F0B7} item", "- item", "\u{2013} item", "* item", "1. Term", "12) Rent", "3.", "a) rooms", "а) стаи"] {
        assert!(list_item(item), "{item}");
    }
    for text in ["1.5 kg of", "2026. Year", "i.e. this", "т.е. така", "38 rooms", "Rent 12)", "1234) many", ""] {
        assert!(!list_item(text), "{text}");
    }
}

/// Wrapped lines join on hostile boxes and sizes without a panic, and never lose a line's text.
#[test]
fn joining_lines_survives_hostile_boxes() {
    let mut blocks = Vec::new();
    for (i, v) in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY, -1.0, 0.0, 1e300].into_iter().enumerate() {
        let y = 700.0 - 14.0 * i as f64;
        blocks.push(Block { size: v, ..line(&format!("size {i}"), 72.0, 540.0, y) });
        blocks.push(Block { rect: [v, y, 540.0, y + 12.0], ..line(&format!("left {i}"), 72.0, 540.0, y) });
        blocks.push(Block { rect: [72.0, v, v, y + 12.0], ..line(&format!("box {i}"), 72.0, 540.0, y) });
        blocks.push(Block { rotation: v, ..line(&format!("turn {i}"), 72.0, 540.0, y) });
    }
    let p = Page { width: 612.0, height: 792.0, blocks, ..Page::default() };
    let outputs = [
        html(std::slice::from_ref(&p), "Hostile"),
        rtf(std::slice::from_ref(&p)),
        part(&pptx(std::slice::from_ref(&p), "Hostile"), "ppt/slides/slide1.xml"),
        word_texts(p.blocks.clone()).concat(),
    ];
    for output in outputs {
        for b in &p.blocks {
            assert!(output.contains(&b.text), "{} was lost", b.text);
        }
    }
}

/// A bulleted list as Word and LibreOffice draw one: each bullet a block of its own in a symbol
/// font, a tab stop before its item's text, between a lead-in line and the next paragraph.
fn bulleted_list(bullet: &str) -> Vec<Block> {
    let mut blocks = vec![line("The tenant looks after:", 72.0, 180.0, 700.0)];
    for (n, (text, end)) in
        [("the stairs and the landing;", 230.0), ("the shared yard and its gate;", 240.0), ("the bins, every week.", 200.0)].into_iter().enumerate()
    {
        let y = 686.0 - 14.0 * n as f64;
        blocks.push(line(bullet, 90.0, 94.6, y));
        blocks.push(line(text, 108.0, end, y));
    }
    blocks.push(line("Rent is paid monthly in advance.", 72.0, 230.0, 630.0));
    blocks
}

/// A bulleted list whose bullets are blocks of their own is one paragraph per item, each item's
/// text after its bullet, in every format: not a two-column table of bullets and text. The
/// Symbol and Wingdings bullets Word writes count, and so does a dash that opens its line.
#[test]
fn a_bulleted_list_is_paragraphs_not_a_table() {
    for bullet in ["•", "\u{F0B7}", "\u{F0A7}", "\u{2013}"] {
        let p = Page { width: 612.0, height: 792.0, blocks: bulleted_list(bullet), ..Page::default() };
        let (found, _) = tables(&p.blocks);
        assert!(found.is_empty(), "{bullet}: {found:?}");
        let items = ["the stairs and the landing;", "the shared yard and its gate;", "the bins, every week."].map(|t| format!("{bullet} {t}"));
        let mut expected = vec!["The tenant looks after:".to_string()];
        expected.extend(items.iter().cloned());
        expected.push("Rent is paid monthly in advance.".into());
        assert_eq!(word_texts(p.blocks.clone()), expected, "{bullet}");
        let h = html(std::slice::from_ref(&p), "List");
        assert!(!h.contains("<table>") && items.iter().all(|i| h.contains(&format!("<p>{i}</p>"))), "{bullet}: {h}");
        assert!(!rtf(std::slice::from_ref(&p)).contains("\\trowd"), "{bullet}");
        let s = part(&pptx(std::slice::from_ref(&p), "List"), "ppt/slides/slide1.xml");
        assert!(!s.contains("<a:tbl>"), "{bullet}: {s}");
    }
}

/// A dash in a table row stands for "none": it is a cell like the others, not a bullet, so the
/// table keeps all its rows.
#[test]
fn a_dash_in_a_table_row_stays_a_cell() {
    let mut blocks = Vec::new();
    for (n, (name, first, second)) in [("Apples", "\u{2013}", "5"), ("Pears", "3", "4"), ("Plums", "2", "6")].into_iter().enumerate() {
        let y = 700.0 - 14.0 * n as f64;
        blocks.push(line(name, 72.0, 110.0, y));
        blocks.push(line(first, 200.0, 205.0, y));
        blocks.push(line(second, 225.0, 230.0, y));
    }
    let (found, consumed) = tables(&blocks);
    assert_eq!(found.len(), 1, "{found:?}");
    assert_eq!(found[0].rows.len(), 3, "{found:?}");
    assert!(consumed.iter().all(|used| *used), "{consumed:?}");
}

/// A bullet is never a table cell, even when its items carry a second column such as an amount:
/// every item keeps its bullet in front of its text.
#[test]
fn a_bullet_is_never_a_table_cell() {
    let mut blocks = Vec::new();
    for (n, (item, amount)) in [("apples", "5 kg"), ("pears", "4 kg"), ("plums", "2 kg")].into_iter().enumerate() {
        let y = 700.0 - 14.0 * n as f64;
        blocks.push(line("•", 90.0, 94.6, y));
        blocks.push(line(item, 108.0, 140.0, y));
        blocks.push(line(amount, 300.0, 325.0, y));
    }
    let (found, _) = tables(&blocks);
    assert!(found.iter().flat_map(|t| &t.rows).flatten().all(|cell| cell.text != "•"), "{found:?}");
    let paragraphs = word_texts(blocks);
    for item in ["• apples", "• pears", "• plums"] {
        assert!(paragraphs.iter().any(|p| p.starts_with(item)), "{item}: {paragraphs:?}");
    }
}

/// Every item of a long list keeps its bullet, though all the items' texts start at one tab stop.
#[test]
fn a_long_bulleted_list_keeps_every_bullet_with_its_item() {
    let mut blocks = Vec::new();
    for n in 0..150 {
        let y = 2200.0 - 14.0 * f64::from(n);
        blocks.push(line("\u{F0B7}", 90.0, 94.6, y));
        blocks.push(line(&format!("item {n};"), 108.0, 160.0, y));
    }
    let (found, _) = tables(&blocks);
    assert!(found.is_empty(), "{found:?}");
    let paragraphs = word_texts(blocks);
    assert_eq!(paragraphs.len(), 150, "{paragraphs:?}");
    assert!(paragraphs.iter().enumerate().all(|(n, p)| *p == format!("\u{F0B7} item {n};")), "{paragraphs:?}");
}

/// WHIQ item 30: an Arabic line split into blocks (a style change, a ligature, a number) reads
/// from its right end: its runs go right to left, and brackets the producer mapped to the
/// character they stand for pair up again.
#[test]
fn a_right_to_left_line_reads_its_runs_right_to_left() {
    let p = Page {
        width: 612.0, height: 792.0, blocks: vec![line("نص", 250.0, 295.0, 700.0), line("عربي", 300.0, 400.0, 700.0)], ..Page::default()
    };
    let md = markdown(&[p]);
    assert!(md.contains("عربي نص"), "{md}");
    let p = Page {
        width: 612.0,
        height: 792.0,
        blocks: vec![line("(، وتدفع", 200.0, 279.5, 700.0), line("13", 280.0, 298.0, 700.0), line(")البند", 300.0, 400.0, 700.0)],
        ..Page::default()
    };
    let md = markdown(&[p]);
    assert!(md.contains("(البند 13)، وتدفع"), "{md}");
}

/// WHIQ item 30: a ragged line whose next word would not have fitted at its end wrapped there: the
/// paragraph runs on ("… each variation in" / "accordance with …").
#[test]
fn a_ragged_line_the_next_word_did_not_fit_on_runs_on() {
    let p = Page {
        width: 612.0,
        height: 792.0,
        blocks: vec![
            line("The rates of the Bill of Quantities apply to every item of the works.", 57.0, 564.0, 700.0),
            line("shall determine the value of each variation in", 57.0, 500.0, 672.0),
            line("accordance with the rates.", 57.0, 300.0, 658.0),
        ],
        ..Page::default()
    };
    let md = markdown(&[p]);
    assert!(md.contains("variation in accordance with"), "{md}");
}

/// WHIQ item 30 (blind review): a line's direction is that of most of its letters, not of its
/// leftmost run: an English line that opens with an Arabic name stays in its order, an Arabic
/// line that ends in a Latin word reads from its right end.
#[test]
fn a_line_reads_in_the_direction_of_most_of_its_letters() {
    let p = Page {
        width: 612.0,
        height: 792.0,
        blocks: vec![line("أحمد", 57.0, 90.0, 700.0), line("signed the contract on behalf of the company.", 94.0, 330.0, 700.0)],
        ..Page::default()
    };
    let md = markdown(&[p]);
    assert!(md.contains("أحمد signed the contract on behalf of the company."), "{md}");
    let p = Page {
        width: 612.0,
        height: 792.0,
        blocks: vec![line("PDF", 200.0, 225.0, 700.0), line("يمكن تحويل الملف إلى", 228.0, 400.0, 700.0)],
        ..Page::default()
    };
    let md = markdown(&[p]);
    assert!(md.contains("يمكن تحويل الملف إلى PDF"), "{md}");
    // The word space drawn after "PDF" (its right, the Arabic's left) and nothing between the boxes.
    let mut latin = line("PDF", 200.0, 225.0, 700.0);
    latin.space_around = [false, true];
    let p = Page {
        width: 612.0, height: 792.0, blocks: vec![latin, line("يمكن تحويل الملف إلى", 225.0, 400.0, 700.0)], ..Page::default()
    };
    let md = markdown(&[p]);
    assert!(md.contains("يمكن تحويل الملف إلى PDF"), "{md}");
    // Two Arabic runs: each one's flags are for its text's own ends (its start on its right), so
    // a space after the second (at its far left) is not one between them.
    let mut second = line("الملف", 200.0, 240.0, 700.0);
    second.space_around = [false, true];
    let p = Page { width: 612.0, height: 792.0, blocks: vec![second, line("تحويل", 240.0, 280.0, 700.0)], ..Page::default() };
    let md = markdown(&[p]);
    assert!(md.contains("تحويلالملف"), "{md}");
}

/// WHIQ item 30 (blind review): a right-to-left list has its bullets on the right; each item is
/// one paragraph, its bullet first, as in a left-to-right list.
#[test]
fn a_right_to_left_bulleted_list_is_paragraphs() {
    let mut blocks = Vec::new();
    for (n, (text, start)) in [("السلالم والممرات", 400.0), ("الفناء المشترك وبوابته", 370.0), ("الحاويات كل أسبوع", 390.0)].into_iter().enumerate()
    {
        let y = 686.0 - 14.0 * n as f64;
        blocks.push(line("•", 517.4, 522.0, y));
        blocks.push(line(text, start, 504.0, y));
    }
    let p = Page { width: 612.0, height: 792.0, blocks, ..Page::default() };
    let (found, _) = tables(&p.blocks);
    assert!(found.is_empty(), "{found:?}");
    assert_eq!(word_texts(p.blocks.clone()), ["• السلالم والممرات", "• الفناء المشترك وبوابته", "• الحاويات كل أسبوع"].map(String::from).to_vec());
    // WHIQ (item 79): each item is a right-to-left paragraph of a Word list, its bullet on its right, in Word, HTML and PowerPoint
    let xml = part(&docx(std::slice::from_ref(&p), "List"), "word/document.xml");
    assert_eq!(xml.matches("<w:numPr><w:ilvl w:val=\"0\"/><w:numId w:val=\"1\"/></w:numPr><w:bidi/>").count(), 3, "{xml}");
    assert_eq!(html(std::slice::from_ref(&p), "List").matches("<p dir=\"rtl\">").count(), 3);
    let s = part(&pptx(std::slice::from_ref(&p), "List"), "ppt/slides/slide1.xml");
    // the slide's title is one of the items' texts (the largest line), set right to left as the others
    assert_eq!(s.matches("<a:pPr algn=\"r\" rtl=\"1\"/>").count(), 3, "{s}");
}

// WHIQ (item 75): a table drawn with its cell borders is read from the borders, each word in the cell that holds it.
fn word(t: &str, x0: f64, y0: f64, x1: f64, y1: f64, line: usize) -> Word {
    Word {
        text: t.into(),
        rect: [x0, y0, x1, y1],
        size: 10.0,
        bold: false,
        italic: false,
        color: [0.0; 3],
        line,
        rotation: 0.0,
        ocr: false,
        widths: Vec::new(),
    }
}

/// The lines of a grid: verticals at `xs`, horizontals at `ys` (top to bottom), each a segment as a PDF draws it.
fn grid_rules(xs: &[f64], ys: &[f64]) -> Vec<[f64; 4]> {
    let (top, bottom, left, right) = (ys[0], ys[ys.len() - 1], xs[0], xs[xs.len() - 1]);
    let mut r: Vec<[f64; 4]> = xs.iter().map(|&x| [x, bottom, x, top]).collect();
    r.extend(ys.iter().map(|&y| [left, y, right, y]));
    r
}

#[test]
fn a_ruled_table_is_read_from_its_borders() {
    // columns 50|100|300|360, rows 700|680|650|630 (top to bottom)
    let xs = [50.0, 100.0, 300.0, 360.0];
    let ys = [700.0, 680.0, 650.0, 630.0];
    let words = vec![
        word("Item", 52.0, 684.0, 70.0, 694.0, 0),
        word("Description", 150.0, 684.0, 200.0, 694.0, 0), // centred
        word("Qty", 330.0, 684.0, 345.0, 694.0, 0),
        word("C.01.1", 52.0, 666.0, 80.0, 676.0, 1),
        // a description that wraps onto a second line
        word("Pre-fab", 102.0, 666.0, 130.0, 676.0, 2),
        word("column,", 132.0, 666.0, 160.0, 676.0, 2),
        word("perimeter", 102.0, 653.0, 270.0, 663.0, 3), // too wide for the line above: it wrapped
        word("104", 340.0, 659.0, 358.0, 669.0, 4),       // right aligned, between the two lines
        // one text line across two cells: "2 Data Hall 2"
        word("2", 52.0, 635.0, 58.0, 645.0, 5),
        word("Data", 102.0, 635.0, 120.0, 645.0, 5),
        word("Hall", 122.0, 635.0, 138.0, 645.0, 5),
        word("2", 140.0, 635.0, 146.0, 645.0, 5),
        word("1,200.50", 320.0, 635.0, 358.0, 645.0, 6),
    ];
    let p = Page { width: 612.0, height: 792.0, words, rules: grid_rules(&xs, &ys), ..Default::default() };
    let t: Vec<Table> = layout::ruled_tables(&p).into_iter().map(|r| r.table).collect();
    assert_eq!(t.len(), 1);
    let rows: Vec<Vec<&str>> = t[0].rows.iter().map(|r| r.iter().map(|c| c.text.as_str()).collect()).collect();
    assert_eq!(rows, [vec!["Item", "Description", "Qty"], vec!["C.01.1", "Pre-fab column, perimeter", "104"], vec!["2", "Data Hall 2", "1,200.50"]]);
    assert_eq!(t[0].cols, vec![50.0, 100.0, 300.0]);
}

#[test]
fn a_ruled_table_keeps_merged_cells_and_its_blocks_leave_the_flow() {
    // a title band across the three columns (no inner lines in it), then two rows; a paragraph below the table
    let xs = [50.0, 100.0, 200.0, 300.0];
    let ys = [700.0, 680.0, 660.0, 640.0];
    let mut rules: Vec<[f64; 4]> = ys.iter().map(|&y| [50.0, y, 300.0, y]).collect();
    rules.push([50.0, 640.0, 50.0, 700.0]);
    rules.push([300.0, 640.0, 300.0, 700.0]);
    for &x in &xs[1..3] {
        rules.push([x, 640.0, x, 680.0]); // the inner verticals stop under the title band
    }
    let words = vec![
        word("Section", 140.0, 684.0, 175.0, 694.0, 0),
        word("C", 177.0, 684.0, 183.0, 694.0, 0),
        word("a", 52.0, 664.0, 58.0, 674.0, 1),
        word("b", 102.0, 664.0, 108.0, 674.0, 1),
        word("c", 202.0, 664.0, 208.0, 674.0, 1),
        word("d", 52.0, 644.0, 58.0, 654.0, 2),
        word("e", 102.0, 644.0, 108.0, 654.0, 2),
        word("f", 202.0, 644.0, 208.0, 654.0, 2),
        word("Below", 50.0, 600.0, 80.0, 610.0, 3),
    ];
    let blocks = vec![
        block("Section C", 140.0, 684.0, 183.0, 694.0),
        block("a b c", 52.0, 664.0, 208.0, 674.0),
        block("d e f", 52.0, 644.0, 208.0, 654.0),
        block("Below the table.", 50.0, 600.0, 120.0, 610.0),
    ];
    let p = Page { width: 612.0, height: 792.0, blocks, words, rules, ..Default::default() };
    let md = markdown(&[p]);
    assert!(md.contains("| Section C |"), "{md}");
    assert!(md.contains("| a | b | c |") && md.contains("| d | e | f |"), "{md}");
    assert!(md.contains("Below the table.") && !md.contains("a b c"), "the table's blocks leave the paragraphs: {md}");
}

#[test]
fn a_frame_round_the_page_is_not_a_table() {
    // a drawing's border and its title block: one box larger than all the others together
    let mut rules = grid_rules(&[20.0, 592.0], &[772.0, 20.0]);
    rules.extend(grid_rules(&[400.0, 500.0, 592.0], &[80.0, 50.0, 20.0]));
    let words =
        vec![word("PLAN", 200.0, 400.0, 230.0, 410.0, 0), word("Title", 402.0, 60.0, 430.0, 70.0, 1), word("A1", 502.0, 60.0, 520.0, 70.0, 1)];
    let p = Page { width: 612.0, height: 792.0, words, rules, ..Default::default() };
    assert!(layout::ruled_tables(&p).is_empty());
    // no words: nothing is read as a table
    let empty = Page { width: 612.0, height: 792.0, rules: grid_rules(&[50.0, 100.0, 150.0], &[700.0, 680.0, 660.0]), ..Default::default() };
    assert!(layout::ruled_tables(&empty).is_empty());
}

/// WHIQ (item 126): a table with one tall cell (a long answer over several paragraphs, larger than the rest of the table) is still
/// read as a table; a frame whose drawing area runs across the page above a title strip is not.
#[test]
fn a_tall_cell_keeps_its_table_and_a_title_strip_frame_does_not_make_one() {
    let xs = [72.0, 202.0, 507.0];
    let ys = [509.0, 495.0, 481.0, 102.0, 88.0, 74.0];
    let mut words = vec![
        word("Cover", 74.0, 498.0, 100.0, 506.0, 0),
        word("Detail", 204.0, 498.0, 230.0, 506.0, 0),
        word("Liability", 74.0, 484.0, 110.0, 492.0, 1),
        word("Yes", 204.0, 484.0, 220.0, 492.0, 1),
        word("CAR", 74.0, 410.0, 95.0, 418.0, 2),
    ];
    for (k, y) in [410.0, 350.0, 290.0, 230.0, 170.0, 110.0].iter().enumerate() {
        words.push(word(&format!("para{k}"), 204.0, *y, 240.0, y + 8.0, 3 + k));
    }
    words.push(word("Third-party", 74.0, 91.0, 120.0, 99.0, 9));
    words.push(word("Terrorism", 74.0, 77.0, 120.0, 85.0, 10));
    let p = Page { width: 612.0, height: 792.0, words, rules: grid_rules(&xs, &ys), ..Default::default() };
    let t: Vec<Table> = layout::ruled_tables(&p).into_iter().map(|r| r.table).collect();
    assert_eq!(t.len(), 1);
    let rows: Vec<Vec<&str>> = t[0].rows.iter().map(|r| r.iter().map(|c| c.text.as_str()).collect()).collect();
    assert_eq!(rows.len(), 5, "{rows:?}");
    assert_eq!(rows[2][0], "CAR");
    for k in 0..6 {
        assert!(rows[2][1].contains(&format!("para{k}")), "every paragraph of the tall cell: {rows:?}");
    }
    assert_eq!(rows[3][0], "Third-party");
    assert_eq!(rows[4][0], "Terrorism");
    // a drawing's border with its title strip across the foot: the drawing area runs the page's whole width
    let mut rules = grid_rules(&[20.0, 592.0], &[772.0, 80.0]);
    rules.extend(grid_rules(&[20.0, 300.0, 592.0], &[80.0, 50.0, 20.0]));
    let words = vec![word("PLAN", 200.0, 400.0, 230.0, 410.0, 0), word("Title", 22.0, 60.0, 50.0, 70.0, 1), word("A1", 302.0, 60.0, 320.0, 70.0, 1)];
    let p = Page { width: 612.0, height: 792.0, words, rules, ..Default::default() };
    assert!(layout::ruled_tables(&p).is_empty());
}

/// WHIQ (point 126, Excel 16's bill): a group's heading row over its first item at a page's foot (the two rows as tall, the
/// heading merged across) is a table, not a frame; groups Excel prints as boxes of their own (an empty row between them has no
/// border) are one table, the gap an empty row; a row whose every cell wraps ("Professional / indemnity" beside a two-line
/// value, Word 16's report) is one row.
#[test]
fn a_bills_groups_are_one_table_and_a_row_that_wraps_is_one_row() {
    let xs = [65.0, 116.0, 409.0, 449.0, 517.0, 584.0, 669.0];
    let mut rules = grid_rules(&[65.0, 669.0], &[300.2, 279.5]);
    rules.extend(grid_rules(&xs, &[279.5, 259.0]));
    // a group of two boxes above it, with a gap between
    let mut upper = grid_rules(&[65.0, 669.0], &[400.0, 379.5]);
    upper.extend(grid_rules(&xs, &[379.5, 359.0]));
    rules.extend(upper);
    let mut words = vec![word("C.03", 67.0, 283.0, 87.0, 294.0, 0), word("Reinforcement", 92.0, 283.0, 160.0, 294.0, 0)];
    for (k, (t, x)) in
        [("C.03.01", 67.0), ("Bars", 118.0), ("t", 427.0), ("56.10", 489.0), ("625.13", 551.0), ("35,069.79", 622.0)].iter().enumerate()
    {
        words.push(word(t, *x, 262.0, x + 30.0, 273.0, 1 + k));
    }
    words.push(word("C.02", 67.0, 383.0, 87.0, 394.0, 10));
    for (k, (t, x)) in
        [("C.02.01", 67.0), ("Blinding", 118.0), ("m3", 427.0), ("427.30", 489.0), ("129.76", 551.0), ("55,446.45", 622.0)].iter().enumerate()
    {
        words.push(word(t, *x, 362.0, x + 30.0, 373.0, 11 + k));
    }
    let p = Page { width: 737.0, height: 954.0, words, rules, ..Default::default() };
    let md = markdown(&[p]);
    assert_eq!(md.lines().filter(|l| l.starts_with("| ---")).count(), 1, "one table: {md}");
    for t in ["C.02.01", "C.03 Reinforcement", "C.03.01", "35,069.79"] {
        assert!(md.contains(t), "{t}: {md}");
    }
    assert!(md.find("C.02.01").unwrap() < md.find("C.03.01").unwrap());
    // two columns: a row whose cells both wrap (each line's next word would not have fitted) is one row of a table
    let xs = [72.0, 192.0, 532.0];
    let ys = [400.0, 375.0, 333.0, 308.0];
    let mut words = vec![word("Item", 120.0, 380.0, 140.0, 392.0, 0), word("Value", 347.0, 380.0, 375.0, 392.0, 0)];
    words.push(word("Professional", 77.6, 355.0, 141.7, 367.0, 1));
    words.push(word("EUR", 197.7, 355.0, 219.7, 367.0, 2));
    words.push(word("5,000,000 each claim; run-off of 10 years required, 6 years", 222.1, 355.0, 520.9, 367.0, 2));
    words.push(word("indemnity", 77.6, 338.0, 129.1, 350.0, 3));
    words.push(word("evidenced.", 197.7, 338.0, 254.7, 350.0, 4));
    words.push(word("Motor", 77.6, 313.0, 104.0, 325.0, 5));
    words.push(word("Statutory", 197.7, 313.0, 245.0, 325.0, 6));
    let p = Page { width: 612.0, height: 792.0, words, rules: grid_rules(&xs, &ys), ..Default::default() };
    let t: Vec<Table> = layout::ruled_tables(&p).into_iter().map(|r| r.table).collect();
    assert_eq!(t.len(), 1, "a table");
    assert_eq!(texts(&t[0])[1], ["Professional indemnity", "EUR 5,000,000 each claim; run-off of 10 years required, 6 years evidenced."]);
}

/// WHIQ (point 126): a cell's paragraphs stay paragraphs — a line the next word would have fitted on ends its paragraph — in
/// Word (a paragraph each), Markdown and HTML (a line break); a line that could not take its next word wrapped, and runs on.
#[test]
fn a_cells_paragraphs_stay_paragraphs() {
    let xs = [50.0, 100.0, 300.0, 360.0];
    let ys = [700.0, 680.0, 630.0, 610.0];
    let words = vec![
        word("Item", 52.0, 684.0, 70.0, 694.0, 0),
        word("Cover", 102.0, 684.0, 130.0, 694.0, 0),
        word("Qty", 330.0, 684.0, 345.0, 694.0, 0),
        word("CAR", 52.0, 666.0, 70.0, 676.0, 1),
        // a first paragraph that wraps (its next word would not have fitted), then a second paragraph
        word("All risks to the works, materials and plant", 102.0, 666.0, 290.0, 676.0, 2),
        word("on site.", 102.0, 653.0, 135.0, 663.0, 3),
        word("Cross-liability", 102.0, 640.0, 165.0, 650.0, 4),
        word("1", 340.0, 659.0, 346.0, 669.0, 5),
        word("Motor", 52.0, 614.0, 80.0, 624.0, 6),
        word("Statutory", 102.0, 614.0, 140.0, 624.0, 7),
        word("1", 340.0, 614.0, 346.0, 624.0, 8),
    ];
    let p = Page { width: 612.0, height: 792.0, words, rules: grid_rules(&xs, &ys), ..Default::default() };
    let t: Vec<Table> = layout::ruled_tables(&p).into_iter().map(|r| r.table).collect();
    assert_eq!(texts(&t[0])[1][1], "All risks to the works, materials and plant on site.\nCross-liability");
    let xml = docx_table(&t[0]);
    assert!(xml.contains("plant on site.</w:t></w:r></w:p><w:p><w:r>") && xml.contains("Cross-liability</w:t>"), "{xml}");
    let md = markdown(&[p]);
    assert!(md.contains("on site.<br>Cross-liability"), "{md}");
}

/// WHIQ (item 75): a table read from its drawn borders keeps them in Word, and each cell keeps its fill (a header's white text
/// stays on its dark fill); a table found by alignment alone keeps no borders.
#[test]
fn a_drawn_table_keeps_its_borders_and_cell_fills_in_word() {
    let header = Cell {
        text: "Item".into(),
        size: 11.0,
        bold: true,
        italic: false,
        color: [1.0; 3],
        span: 1,
        fill: Some([0.12, 0.22, 0.39]),
        align: Align::Left,
    };
    let plain = Cell { text: "1.1".into(), size: 11.0, bold: false, italic: false, color: [0.0; 3], span: 1, fill: None, align: Align::Left };
    let mut table = Table { ruled: true, header_rows: 0, rect: [0.0, 0.0, 100.0, 40.0], cols: vec![0.0], rows: vec![vec![header], vec![plain]] };
    let xml = docx_table(&table);
    assert!(xml.contains("<w:insideH w:val=\"single\""), "{xml}");
    assert!(xml.contains("<w:shd w:val=\"clear\" w:color=\"auto\" w:fill=\"1F3863\"/>"), "{xml}");
    assert_eq!(xml.matches("<w:shd").count(), 1, "{xml}");
    table.ruled = false;
    assert!(docx_table(&table).contains("<w:insideH w:val=\"nil\"/>"));
}

/// Three words in a row of a ruled grid, one per column (`xs`: the columns' left edges plus 2).
fn row_words(texts: [&str; 3], xs: [f64; 3], y: f64, line: usize) -> Vec<Word> {
    texts.iter().zip(xs).map(|(t, x)| word(t, x, y, x + 10.0, y + 10.0, line)).collect()
}

fn texts(t: &Table) -> Vec<Vec<String>> {
    t.rows.iter().map(|r| r.iter().map(|c| c.text.clone()).collect()).collect()
}

#[test]
fn a_grid_that_draws_only_its_columns_or_only_its_header_is_left_to_the_text_layout() {
    // columns ruled top to bottom, no lines between the rows: one box per column holds every row (not one row of three)
    let mut words = row_words(["a", "b", "c"], [52.0, 152.0, 252.0], 680.0, 0);
    words.extend(row_words(["d", "e", "f"], [52.0, 152.0, 252.0], 660.0, 1));
    words.extend(row_words(["g", "h", "i"], [52.0, 152.0, 252.0], 645.0, 2));
    let p = Page {
        width: 612.0,
        height: 792.0,
        words: words.clone(),
        rules: grid_rules(&[50.0, 150.0, 250.0, 350.0], &[700.0, 640.0]),
        ..Default::default()
    };
    // one band: a single ruled row, a table only beside a table with the same columns on the page before or after
    assert!(layout::pages_tables(std::slice::from_ref(&p))[0].0.is_empty());
    // a header line over it: the body band, every cell holding its lines side by side, is not one row
    let mut with_header = p.clone();
    with_header.rules.push([50.0, 670.0, 350.0, 670.0]);
    with_header.words.retain(|w| w.rect[1] < 670.0);
    with_header.words.extend(row_words(["Item", "Name", "Qty"], [52.0, 152.0, 252.0], 685.0, 9));
    assert!(layout::ruled_tables(&with_header).is_empty());
    // rows ruled, but the inner column lines drawn in the header band only
    let ys = [700.0, 677.0, 657.0, 642.0, 620.0];
    let mut rules: Vec<[f64; 4]> = ys.iter().map(|&y| [50.0, y, 350.0, y]).collect();
    rules.extend([[50.0, 620.0, 50.0, 700.0], [350.0, 620.0, 350.0, 700.0], [150.0, 677.0, 150.0, 700.0], [250.0, 677.0, 250.0, 700.0]]);
    words.extend(row_words(["Item", "Name", "Qty"], [52.0, 152.0, 252.0], 685.0, 3));
    let p = Page { width: 612.0, height: 792.0, words, rules, ..Default::default() };
    assert!(layout::ruled_tables(&p).is_empty());
}

#[test]
fn a_cells_overflowing_text_stays_with_it_and_a_watermark_stays_out() {
    let xs = [50.0, 100.0, 200.0, 300.0];
    let ys = [700.0, 680.0, 660.0, 640.0];
    let mut words = row_words(["Item", "Note", "Qty"], [52.0, 102.0, 202.0], 685.0, 0);
    words.extend(row_words(["1", "Pour", "4"], [52.0, 102.0, 202.0], 665.0, 1));
    words.extend(row_words(["2", "Cure", "9"], [52.0, 102.0, 202.0], 645.0, 2));
    // the last cell's line runs past the table's right edge (the PDF clips it; the text layer keeps it)
    words.push(word("tonnes", 302.0, 645.0, 330.0, 655.0, 2));
    // a turned watermark across the table
    let mut mark = word("DRAFT", 120.0, 650.0, 220.0, 690.0, 3);
    mark.rotation = 45.0;
    words.push(mark);
    let p = Page { width: 612.0, height: 792.0, words, rules: grid_rules(&xs, &ys), ..Default::default() };
    let t = layout::ruled_tables(&p);
    assert_eq!(t.len(), 1);
    assert_eq!(texts(&t[0].table), [["Item", "Note", "Qty"], ["1", "Pour", "4"], ["2", "Cure", "9 tonnes"]]);
}

#[test]
fn a_drawn_tables_row_carried_onto_the_next_page_is_read_as_a_row() {
    let xs = [50.0, 100.0, 200.0, 300.0];
    let mut words = row_words(["Item", "Note", "Qty"], [52.0, 102.0, 202.0], 685.0, 0);
    words.extend(row_words(["1", "Pour", "4"], [52.0, 102.0, 202.0], 665.0, 1));
    words.extend(row_words(["2", "Cure", "9"], [52.0, 102.0, 202.0], 645.0, 2));
    let first = Page { width: 612.0, height: 792.0, words, rules: grid_rules(&xs, &[700.0, 680.0, 660.0, 640.0]), ..Default::default() };
    let carried = Page {
        number: 1,
        width: 612.0,
        height: 792.0,
        words: row_words(["3", "Strip", "2"], [52.0, 102.0, 202.0], 735.0, 0),
        rules: grid_rules(&xs, &[750.0, 730.0]),
        ..Default::default()
    };
    let found = layout::pages_tables(&[first, carried.clone()]);
    assert_eq!(found[1].0.len(), 1);
    assert_eq!(texts(&found[1].0[0]), [["3", "Strip", "2"]]);
    // alone, one ruled row is no table (a boxed caption, a form's field)
    assert!(layout::pages_tables(&[carried])[0].0.is_empty());
}

#[test]
fn a_drawn_tables_cells_keep_their_fill_not_the_pages() {
    let xs = [50.0, 100.0, 200.0, 300.0];
    let mut words = row_words(["Item", "Note", "Qty"], [52.0, 102.0, 202.0], 685.0, 0);
    words.extend(row_words(["1", "Pour", "4"], [52.0, 102.0, 202.0], 665.0, 1));
    words.extend(row_words(["2", "Cure", "9"], [52.0, 102.0, 202.0], 645.0, 2));
    let blue = [0.12, 0.22, 0.39];
    let fills = vec![
        ([0.0, 0.0, 612.0, 792.0], [0.9, 0.9, 0.9]),     // the page's own background: larger than the table
        ([50.0, 680.0, 300.0, 700.0], blue),             // the header band
        ([100.0, 640.0, 200.0, 660.0], [1.0, 1.0, 1.0]), // white is no fill
    ];
    let p = Page { width: 612.0, height: 792.0, words, rules: grid_rules(&xs, &[700.0, 680.0, 660.0, 640.0]), fills, ..Default::default() };
    let t = &layout::ruled_tables(&p)[0].table;
    assert!(t.rows[0].iter().all(|c| c.fill == Some(blue)), "{:?}", t.rows[0]);
    assert!(t.rows[1].iter().chain(&t.rows[2]).all(|c| c.fill.is_none()), "{:?}", t.rows);
}

#[test]
fn a_grid_with_text_in_one_column_only_is_no_table() {
    // a bar chart's gridlines with its axis labels down the left
    let ys = [700.0, 680.0, 660.0, 640.0];
    let words: Vec<Word> =
        ["30", "20", "10"].iter().enumerate().map(|(i, t)| word(t, 52.0, 685.0 - 20.0 * i as f64, 62.0, 695.0 - 20.0 * i as f64, i)).collect();
    let p = Page { width: 612.0, height: 792.0, words, rules: grid_rules(&[50.0, 100.0, 150.0, 200.0, 250.0], &ys), ..Default::default() };
    assert!(layout::ruled_tables(&p).is_empty());
}

#[test]
fn a_cells_lines_set_close_together_stay_in_their_order() {
    // a header wrapped on three lines whose boxes touch: "Time for / Completion / (months)"
    let xs = [50.0, 100.0, 200.0, 300.0];
    let mut words = vec![
        word("Time", 102.0, 690.0, 115.0, 697.0, 0),
        word("for", 117.0, 690.0, 126.0, 697.0, 0),
        word("Completion", 102.0, 684.0, 175.0, 691.0, 1),
        word("(months)", 102.0, 678.0, 150.0, 685.0, 2),
        word("Item", 52.0, 684.0, 70.0, 691.0, 3),
        // a superscript set apart from its line
        word("Area", 202.0, 684.0, 220.0, 691.0, 4),
        word("m", 222.0, 684.0, 228.0, 691.0, 4),
        word("2", 228.0, 688.0, 231.0, 692.0, 5),
    ];
    words.extend(row_words(["1", "14", "250"], [52.0, 102.0, 202.0], 665.0, 6));
    words.extend(row_words(["2", "16", "300"], [52.0, 102.0, 202.0], 645.0, 7));
    let p = Page { width: 612.0, height: 792.0, words, rules: grid_rules(&xs, &[700.0, 675.0, 660.0, 640.0]), ..Default::default() };
    let t = layout::ruled_tables(&p);
    assert_eq!(texts(&t[0].table)[0], ["Item", "Time for Completion (months)", "Area m2"]);
}

#[test]
fn a_header_whose_cells_all_wrap_is_a_header() {
    // every header cell on two lines: "Item / No." | "Description / of work" | "Amount / (EUR)"
    let xs = [50.0, 100.0, 200.0, 300.0];
    let mut words = vec![
        word("Item", 52.0, 690.0, 70.0, 697.0, 0),
        word("No.", 52.0, 682.0, 80.0, 689.0, 1),
        word("Description", 102.0, 690.0, 192.0, 697.0, 0),
        word("of", 102.0, 682.0, 110.0, 689.0, 1),
        word("work", 112.0, 682.0, 130.0, 689.0, 1),
        word("Amount", 202.0, 690.0, 275.0, 697.0, 0),
        word("(EUR)", 202.0, 682.0, 230.0, 689.0, 1),
    ];
    words.extend(row_words(["1", "Pour", "400"], [52.0, 102.0, 202.0], 665.0, 2));
    words.extend(row_words(["2", "Cure", "900"], [52.0, 102.0, 202.0], 645.0, 3));
    let p = Page { width: 612.0, height: 792.0, words, rules: grid_rules(&xs, &[700.0, 678.0, 660.0, 640.0]), ..Default::default() };
    let t = layout::ruled_tables(&p);
    assert_eq!(t.len(), 1);
    assert_eq!(texts(&t[0].table), [["Item No.", "Description of work", "Amount (EUR)"], ["1", "Pour", "400"], ["2", "Cure", "900"]]);
}

#[test]
fn a_note_beside_a_table_that_starts_inside_its_edge_stays_a_paragraph() {
    let xs = [50.0, 100.0, 200.0, 300.0];
    let mut words = row_words(["Item", "Note", "Qty"], [52.0, 102.0, 202.0], 685.0, 0);
    words.extend(row_words(["1", "Pour", "4"], [52.0, 102.0, 202.0], 665.0, 1));
    words.extend(row_words(["2", "Cure", "9"], [52.0, 102.0, 202.0], 645.0, 2));
    // a margin note of its own line, from 4 pt inside the right border out into the margin
    words.push(word("Revised", 296.0, 655.0, 340.0, 663.0, 3));
    words.push(word("12/03", 342.0, 655.0, 370.0, 663.0, 3));
    let blocks = vec![
        block("Item Note Qty", 52.0, 685.0, 212.0, 695.0),
        block("1 Pour 4", 52.0, 665.0, 212.0, 675.0),
        block("2 Cure 9", 52.0, 645.0, 212.0, 655.0),
        block("Revised 12/03", 296.0, 655.0, 370.0, 663.0),
    ];
    let p = Page { width: 612.0, height: 792.0, blocks, words, rules: grid_rules(&xs, &[700.0, 680.0, 660.0, 640.0]), ..Default::default() };
    let md = markdown(&[p]);
    assert!(md.contains("| 2 | Cure | 9 |"), "{md}");
    assert!(md.contains("Revised 12/03"), "the note is kept: {md}");
}

#[test]
fn an_ocr_word_read_across_a_border_is_parted_there_and_a_border_read_as_a_bar_left_out() {
    let xs = [50.0, 100.0, 200.0, 300.0];
    // Helvetica's advances (per 1,000 em), as the engine gives an OCR word
    let advance = |c: char| match c {
        'C' | 'H' => 722.0,
        '.' => 278.0,
        'x' => 500.0,
        '|' => 260.0,
        _ => 556.0,
    };
    let ocr = |t: &str, x0: f64, x1: f64, y: f64, line: usize| {
        let mut w = word(t, x0, y, x1, y + 8.0, line);
        w.ocr = true;
        w.widths = t.chars().map(advance).collect();
        w
    };
    let mut words = row_words(["Item", "Spec", "Rate"], [52.0, 102.0, 202.0], 685.0, 0);
    // "C.01.1" in the first column and "4xH32" in the second, read as one word across the border at x = 100
    let code: f64 = "C.01.1".chars().map(advance).sum();
    let all: f64 = "C.01.14xH32".chars().map(advance).sum();
    let x0 = 100.0 - 60.0 * code / all;
    words.push(ocr("C.01.14xH32", x0, x0 + 60.0, 665.0, 1));
    words.push(ocr("2", 52.0, 58.0, 645.0, 2));
    words.push(ocr("Pour", 102.0, 130.0, 645.0, 2));
    // the border at x = 200 read as a bar before the rate
    let bar = advance('|') / "|4200".chars().map(advance).sum::<f64>() * 31.0;
    words.push(ocr("|4200", 200.0 - bar / 2.0, 231.0 - bar / 2.0, 645.0, 2));
    let p = Page { width: 612.0, height: 792.0, words, rules: grid_rules(&xs, &[700.0, 680.0, 660.0, 640.0]), ..Default::default() };
    let t = layout::ruled_tables(&p);
    let rows = texts(&t[0].table);
    assert_eq!(rows[1][..2], ["C.01.1".to_string(), "4xH32".to_string()], "{rows:?}");
    assert_eq!(rows[2], ["2", "Pour", "4200"], "{rows:?}");
}

#[test]
fn a_word_broken_by_a_hyphen_at_a_cells_line_end_joins_up() {
    let xs = [50.0, 100.0, 200.0, 300.0];
    let mut words = row_words(["Item", "Note", "Qty"], [52.0, 102.0, 202.0], 685.0, 0);
    words.push(word("1", 52.0, 670.0, 58.0, 677.0, 1));
    words.push(word("pre-", 102.0, 670.0, 120.0, 677.0, 1));
    words.push(word("stressed", 102.0, 662.0, 140.0, 669.0, 2));
    words.push(word("4", 202.0, 670.0, 208.0, 677.0, 1));
    words.extend(row_words(["2", "Cure", "9"], [52.0, 102.0, 202.0], 645.0, 3));
    let p = Page { width: 612.0, height: 792.0, words, rules: grid_rules(&xs, &[700.0, 680.0, 660.0, 640.0]), ..Default::default() };
    let t = layout::ruled_tables(&p);
    assert_eq!(texts(&t[0].table)[1], ["1", "pre-stressed", "4"]);
}

// WHIQ (item 79): Export PDF to Word as a whole report — the text flows over the PDF's pages, a table a page break cut is one table,
// headings come from the document's outline, lists are Word's lists and a cell's text sits as it does in the PDF.

/// The rows of the one table a Word file holds, each row's cell texts.
fn word_table_rows(xml: &str) -> Vec<Vec<String>> {
    let table = xml.split_once("<w:tbl>").and_then(|(_, t)| t.split_once("</w:tbl>")).map_or("", |(t, _)| t);
    table
        .split("<w:tr>")
        .skip(1)
        .map(|row| {
            row.split("<w:tc>")
                .skip(1)
                .map(|c| c.split("<w:t xml:space=\"preserve\">").skip(1).filter_map(|t| t.split_once("</w:t>")).map(|(t, _)| t).collect())
                .collect()
        })
        .collect()
}

#[test]
fn a_drawn_table_a_page_break_cut_is_one_table_with_its_header_once() {
    let xs = [50.0, 100.0, 200.0, 300.0];
    let cols = [52.0, 102.0, 202.0];
    let mut words = row_words(["Item", "Note", "Qty"], cols, 685.0, 0);
    words.extend(row_words(["1", "Pour", "4"], cols, 665.0, 1));
    words.extend(row_words(["2", "Cure", "9"], cols, 645.0, 2));
    let first = Page { width: 612.0, height: 792.0, words, rules: grid_rules(&xs, &[700.0, 680.0, 660.0, 640.0]), ..Default::default() };
    // the next page repeats the header row, then the rest
    let mut words = row_words(["Item", "Note", "Qty"], cols, 735.0, 0);
    words.extend(row_words(["3", "Strip", "2"], cols, 715.0, 1));
    let next = Page { number: 1, width: 612.0, height: 792.0, words, rules: grid_rules(&xs, &[750.0, 730.0, 710.0]), ..Default::default() };
    let pages = [first, next];
    let xml = part(&docx(&pages, "T"), "word/document.xml");
    assert_eq!(xml.matches("<w:tbl>").count(), 1, "{xml}");
    assert_eq!(
        word_table_rows(&xml),
        [["Item", "Note", "Qty"], ["1", "Pour", "4"], ["2", "Cure", "9"], ["3", "Strip", "2"]].map(|r| r.map(String::from).to_vec()).to_vec()
    );
    // the header the PDF repeated repeats in Word on each page the table runs onto
    assert_eq!(xml.matches("<w:tblHeader/>").count(), 1, "{xml}");
    // one flowing section: no break, and the page size once, as the document's
    assert!(!xml.contains("w:type=\"page\""), "{xml}");
    assert_eq!(xml.matches("<w:sectPr").count(), 1, "{xml}");
    // the other formats join it too, and keep their page rule only where the text does not run on
    let md = markdown(&pages);
    assert_eq!(md.matches("| Item |").count(), 1, "{md}");
    assert!(md.contains("| 3 | Strip | 2 |") && !md.contains("\n---\n\n"), "{md}");
    let h = html(&pages, "T");
    assert_eq!(h.matches("<table").count(), 1, "{h}");
    // a table on the next page with other columns is another table, after the page's break
    let other = Page {
        number: 1,
        width: 612.0,
        height: 792.0,
        words: row_words(["3", "Strip", "2"], [52.0, 152.0, 252.0], 735.0, 0)
            .into_iter()
            .chain(row_words(["4", "Fix", "1"], [52.0, 152.0, 252.0], 715.0, 1))
            .chain(row_words(["5", "Tie", "7"], [52.0, 152.0, 252.0], 695.0, 2))
            .collect(),
        rules: grid_rules(&[50.0, 150.0, 250.0, 300.0], &[750.0, 730.0, 710.0, 690.0]),
        ..Default::default()
    };
    let md = markdown(&[pages[0].clone(), other]);
    assert_eq!(md.matches("| --- | --- | --- |").count(), 2, "{md}");
    assert_eq!(md.matches("\n---\n").count(), 1, "{md}");
}

/// The rows a page break carried off a table at the page's foot — fewer than a table (two columns of two rows) — and a row the break
/// split, its label on one page and its value on the next, join the table the next page goes on with.
#[test]
fn a_tables_first_rows_at_a_page_foot_and_a_row_the_break_split_join_it() {
    let w2 = |a: &str, b: &str, y: f64, line: usize| {
        let mut v = Vec::new();
        if !a.is_empty() {
            v.push(word(a, 95.0, y, 140.0, y + 10.0, line));
        }
        if !b.is_empty() {
            v.push(word(b, 311.0, y, 360.0, y + 10.0, line));
        }
        v
    };
    let xs = [90.0, 306.0, 522.0];
    let mut words = w2("Insurance", "Cover", 95.0, 0);
    words.extend(w2("CAR", "", 77.0, 1));
    let foot = Page { width: 612.0, height: 792.0, words, rules: grid_rules(&xs, &[108.0, 90.0, 72.0]), ..Default::default() };
    let mut words = w2("", "Reinstatement value", 707.0, 0);
    words.extend(w2("Public liability", "5M", 677.0, 1));
    words.extend(w2("Employer", "10M", 657.0, 2));
    let top = Page { number: 1, width: 612.0, height: 792.0, words, rules: grid_rules(&xs, &[720.0, 690.0, 670.0, 650.0]), ..Default::default() };
    let xml = part(&docx(&[foot.clone(), top.clone()], "T"), "word/document.xml");
    assert_eq!(
        word_table_rows(&xml),
        [["Insurance", "Cover"], ["CAR", "Reinstatement value"], ["Public liability", "5M"], ["Employer", "10M"]]
            .map(|r| r.map(String::from).to_vec())
            .to_vec(),
        "{xml}"
    );
    // alone, the foot's rows are smaller than a table: lines of text
    assert!(!part(&docx(&[foot], "T"), "word/document.xml").contains("<w:tbl>"));
    // two rows that are not halves of one (text in the same cell on both pages) stay two rows
    let mut words = w2("", "Reinstatement value", 707.0, 0);
    words[0].text = "Reinstatement".into();
    words.extend(w2("Bonus", "", 707.0, 0));
    words.extend(w2("Public liability", "5M", 677.0, 1));
    words.extend(w2("Employer", "10M", 657.0, 2));
    let both = Page { number: 1, words, ..top };
    let mut words = w2("Insurance", "Cover", 95.0, 0);
    words.extend(w2("CAR", "Own", 77.0, 1));
    let foot = Page { width: 612.0, height: 792.0, words, rules: grid_rules(&xs, &[108.0, 90.0, 72.0]), ..Default::default() };
    let rows = word_table_rows(&part(&docx(&[foot, both], "T"), "word/document.xml"));
    assert_eq!(rows.len(), 5, "{rows:?}");
}

/// WHIQ (item 79.6): a row the page break cut with text on both pages — the next page's first row has nothing in its first column,
/// where every other row has — is one row, each cell's text going on; in a table where rows with an empty first column are rows of
/// their own (a bill's notes), it stays a row.
#[test]
fn a_row_the_break_cut_with_text_on_both_pages_is_one_row() {
    let w3 = |a: &str, b: &str, c: &str, y: f64, line: usize| {
        [(a, 95.0), (b, 195.0), (c, 395.0)]
            .into_iter()
            .filter(|(t, _)| !t.is_empty())
            .map(|(t, x)| word(t, x, y, x + 60.0, y + 10.0, line))
            .collect::<Vec<_>>()
    };
    let xs = [90.0, 190.0, 390.0, 522.0];
    let mut words = w3("Clause", "Obligation", "Impact", 113.0, 0);
    words.extend(w3("C-008", "5% held", "HIGH", 95.0, 1));
    words.extend(w3("C-010", "10% guarantee +", "HIGH -", 77.0, 2));
    let foot = Page { width: 612.0, height: 792.0, words, rules: grid_rules(&xs, &[126.0, 108.0, 90.0, 72.0]), ..Default::default() };
    let mut words = w3("", "2% warranty", "bank cost", 707.0, 0);
    words.extend(w3("C-012", "33 months", "HIGH", 687.0, 1));
    let top = Page { number: 1, width: 612.0, height: 792.0, words, rules: grid_rules(&xs, &[720.0, 700.0, 680.0]), ..Default::default() };
    let rows = |pages: &[Page]| word_table_rows(&part(&docx(pages, "T"), "word/document.xml"));
    assert_eq!(
        rows(&[foot.clone(), top.clone()]),
        [
            ["Clause", "Obligation", "Impact"],
            ["C-008", "5% held", "HIGH"],
            ["C-010", "10% guarantee + 2% warranty", "HIGH - bank cost"],
            ["C-012", "33 months", "HIGH"]
        ]
        .map(|r| r.map(String::from).to_vec())
        .to_vec()
    );
    // a table with a row of its own that has an empty first column: the next page's first row is a row too
    let mut words = w3("Clause", "Obligation", "Impact", 113.0, 0);
    words.extend(w3("", "Note: all sums excl. VAT", "", 95.0, 1));
    words.extend(w3("C-010", "10% guarantee +", "HIGH -", 77.0, 2));
    let noted = Page { words, ..foot.clone() };
    assert_eq!(rows(&[noted, top.clone()]).len(), 5);
    // a bill's "Brought forward" row under the last item of the page before: each has its amount, a figure no break cuts — two rows
    let mut words = w3("Item", "Description", "Amount", 113.0, 0);
    words.extend(w3("A.33", "Trench 33", "1,000.00", 95.0, 1));
    words.extend(w3("A.34", "Trench 34", "1,340.00", 77.0, 2));
    let foot = Page { words, ..foot };
    let mut words = w3("", "Brought forward", "34,595.00", 707.0, 0);
    words.extend(w3("A.35", "Trench 35", "900.00", 687.0, 1));
    let top = Page { words, ..top };
    assert_eq!(
        rows(&[foot, top]),
        [
            ["Item", "Description", "Amount"],
            ["A.33", "Trench 33", "1,000.00"],
            ["A.34", "Trench 34", "1,340.00"],
            ["", "Brought forward", "34,595.00"],
            ["A.35", "Trench 35", "900.00"]
        ]
        .map(|r| r.map(String::from).to_vec())
        .to_vec()
    );
}

/// A table the page break cut draws no line along its open edge: the band its column lines close is a row.
#[test]
fn a_drawn_tables_open_edge_is_a_row() {
    let xs = [50.0, 100.0, 200.0, 300.0];
    let cols = [52.0, 102.0, 202.0];
    let mut words = row_words(["3", "Strip", "2"], cols, 705.0, 0);
    words.extend(row_words(["4", "Fix", "1"], cols, 685.0, 1));
    words.extend(row_words(["5", "Tie", "7"], cols, 665.0, 2));
    // the column lines run up to 720, the first row line is at 700
    let mut rules: Vec<[f64; 4]> = xs.iter().map(|&x| [x, 660.0, x, 720.0]).collect();
    rules.extend([700.0, 680.0, 660.0].map(|y| [50.0, y, 300.0, y]));
    let p = Page { width: 612.0, height: 792.0, words, rules: rules.clone(), ..Default::default() };
    let t = layout::ruled_tables(&p);
    assert_eq!(t.len(), 1);
    assert_eq!(texts(&t[0].table), [["3", "Strip", "2"], ["4", "Fix", "1"], ["5", "Tie", "7"]]);
    // the band the column lines close with no words in it adds no row
    let words: Vec<Word> = p.words.iter().filter(|w| w.rect[1] < 700.0).cloned().collect();
    let p = Page { words, ..p };
    assert_eq!(texts(&layout::ruled_tables(&p)[0].table), [["4", "Fix", "1"], ["5", "Tie", "7"]]);
    // and at the foot: the column lines run down past the last row line
    let mut words = row_words(["1", "Pour", "4"], cols, 705.0, 0);
    words.extend(row_words(["2", "Cure", "9"], cols, 685.0, 1));
    words.extend(row_words(["3", "Strip", "2"], cols, 665.0, 2));
    let mut rules: Vec<[f64; 4]> = xs.iter().map(|&x| [x, 660.0, x, 720.0]).collect();
    rules.extend([720.0, 700.0, 680.0].map(|y| [50.0, y, 300.0, y]));
    let p = Page { width: 612.0, height: 792.0, words, rules, ..Default::default() };
    assert_eq!(texts(&layout::ruled_tables(&p)[0].table), [["1", "Pour", "4"], ["2", "Cure", "9"], ["3", "Strip", "2"]]);
}

/// A document with an outline has its headings from it, at the outline's level — Word's nine, HTML's and Markdown's six — and a
/// large line that is no bookmark's title is a paragraph.
#[test]
fn headings_come_from_the_documents_outline() {
    let p = Page {
        width: 612.0,
        height: 792.0,
        blocks: vec![
            line("1. Scope", 72.0, 140.0, 700.0),
            line("The works are the tower.", 72.0, 300.0, 680.0),
            line("1.1.1.1.1.1.1.1 Deep", 72.0, 200.0, 660.0),
            Block { size: 20.0, ..line("CONFIDENTIAL", 72.0, 300.0, 620.0) },
        ],
        headings: Some(vec![("1.  scope".into(), 3), ("1.1.1.1.1.1.1.1 Deep".into(), 8)]),
        ..Page::default()
    };
    let file = docx(std::slice::from_ref(&p), "T");
    let xml = part(&file, "word/document.xml");
    assert!(xml.contains("<w:pStyle w:val=\"Heading3\"/>") && xml.contains("<w:pStyle w:val=\"Heading8\"/>"), "{xml}");
    assert_eq!(xml.matches("<w:pStyle ").count(), 2, "{xml}");
    let styles = part(&file, "word/styles.xml");
    assert!((1..=9).all(|l| styles.contains(&format!("w:styleId=\"Heading{l}\""))), "{styles}");
    let h = html(std::slice::from_ref(&p), "T");
    assert!(h.contains("<h3>1. Scope</h3>") && h.contains("<h6>1.1.1.1.1.1.1.1 Deep</h6>") && h.contains("<p>CONFIDENTIAL</p>"), "{h}");
    let md = markdown(std::slice::from_ref(&p));
    assert!(md.contains("### 1. Scope") && md.contains("###### 1.1.1.1.1.1.1.1 Deep") && !md.contains("# CONFIDENTIAL"), "{md}");
    // without an outline, the type sizes judge the headings, as before
    let p = Page { headings: None, ..p };
    assert!(markdown(&[p]).contains("# CONFIDENTIAL"));
}

/// A cell's text sits as it does in the PDF: centred, set to the right, or (any other way) to the left.
#[test]
fn a_drawn_tables_cells_keep_their_alignment() {
    let xs = [50.0, 150.0, 250.0, 350.0];
    let words = vec![
        word("Left", 52.0, 685.0, 80.0, 695.0, 0),
        word("Middle", 180.0, 685.0, 220.0, 695.0, 0),
        word("Right", 310.0, 685.0, 348.0, 695.0, 0),
        word("a", 52.0, 665.0, 60.0, 675.0, 1),
        word("b", 196.0, 665.0, 204.0, 675.0, 1),
        word("1,200.50", 300.0, 665.0, 348.0, 675.0, 1),
        word("c", 52.0, 645.0, 60.0, 655.0, 2),
        word("d", 196.0, 645.0, 204.0, 655.0, 2),
        word("9.00", 328.0, 645.0, 348.0, 655.0, 2),
    ];
    let p = Page { width: 612.0, height: 792.0, words, rules: grid_rules(&xs, &[700.0, 680.0, 660.0, 640.0]), ..Default::default() };
    let t = &layout::ruled_tables(&p)[0].table;
    let aligns: Vec<Vec<Align>> = t.rows.iter().map(|r| r.iter().map(|c| c.align).collect()).collect();
    assert_eq!(aligns, vec![vec![Align::Left, Align::Center, Align::Right]; 3]);
    let xml = part(&docx(std::slice::from_ref(&p), "T"), "word/document.xml");
    assert_eq!((xml.matches("<w:jc w:val=\"center\"/>").count(), xml.matches("<w:jc w:val=\"right\"/>").count()), (3, 3), "{xml}");
    let h = html(std::slice::from_ref(&p), "T");
    assert_eq!((h.matches("text-align:center").count(), h.matches("text-align:right").count()), (3, 3), "{h}");
    let s = part(&pptx(std::slice::from_ref(&p), "T"), "ppt/slides/slide1.xml");
    assert_eq!((s.matches("<a:pPr algn=\"ctr\"/>").count(), s.matches("<a:pPr algn=\"r\"/>").count()), (3, 3), "{s}");
}

/// Numbered lines are a Word numbered list that starts at their first number and goes on across the paragraphs between its items;
/// a line opening with a dash in its text is a dash, not a list.
#[test]
fn numbered_lines_are_a_word_numbered_list() {
    let blocks = vec![
        line("3. Pour the slab.", 72.0, 200.0, 700.0),
        line("The slab is 300 thick.", 72.0, 200.0, 670.0),
        line("4. Cure it.", 72.0, 200.0, 640.0),
        line("— End of Report — prepared for review.", 72.0, 300.0, 610.0),
        line("1) Strip the forms.", 72.0, 200.0, 580.0),
    ];
    let p = Page { width: 612.0, height: 792.0, blocks: blocks.clone(), ..Page::default() };
    let file = docx(&[p], "T");
    let numbering = part(&file, "word/numbering.xml");
    assert!(numbering.contains("<w:start w:val=\"3\"/><w:numFmt w:val=\"decimal\"/><w:lvlText w:val=\"%1.\"/>"), "{numbering}");
    assert!(numbering.contains("<w:start w:val=\"1\"/><w:numFmt w:val=\"decimal\"/><w:lvlText w:val=\"%1)\"/>"), "{numbering}");
    assert_eq!(numbering.matches("<w:abstractNum ").count(), 2, "{numbering}");
    let xml = part(&file, "word/document.xml");
    assert_eq!(xml.matches("<w:numId w:val=\"1\"/>").count(), 2, "{xml}");
    assert_eq!(xml.matches("<w:numId w:val=\"2\"/>").count(), 1, "{xml}");
    assert_eq!(
        word_texts(blocks),
        ["%1. Pour the slab.", "The slab is 300 thick.", "%1. Cure it.", "— End of Report — prepared for review.", "%1) Strip the forms."]
    );
}

/// The text flows over the PDF's pages in one section; a page laid out with positioned shapes keeps a section (a page) of its own.
#[test]
fn word_text_flows_over_pages_and_a_positioned_page_keeps_its_own() {
    let plain = |n: usize, t: &str| Page { number: n, width: 612.0, height: 792.0, blocks: vec![line(t, 72.0, 300.0, 700.0)], ..Page::default() };
    let xml = part(&docx(&[plain(0, "First page."), plain(1, "Second page.")], "T"), "word/document.xml");
    assert_eq!((xml.matches("<w:sectPr").count(), xml.contains("w:type=\"page\"")), (1, false), "{xml}");
    let turned = Page {
        number: 1,
        width: 792.0,
        height: 612.0,
        blocks: vec![Block { rotation: 90.0, ..line("Turned", 300.0, 312.0, 100.0) }],
        ..Page::default()
    };
    let xml = part(&docx(&[plain(0, "First page."), turned, plain(2, "Third page.")], "T"), "word/document.xml");
    assert_eq!(xml.matches("<w:sectPr").count(), 3, "{xml}");
    assert_eq!(xml.matches("<w:pgSz w:w=\"15840\" w:h=\"12240\"").count(), 1, "{xml}");
    // a landscape page among portrait ones keeps its size: a section of its own, the text flowing within each size
    let wide = Page { width: 792.0, height: 612.0, ..plain(1, "Wide page.") };
    let xml = part(&docx(&[plain(0, "First page."), wide, plain(2, "Third page."), plain(3, "Fourth page.")], "T"), "word/document.xml");
    assert_eq!(xml.matches("<w:sectPr").count(), 3, "{xml}");
    assert_eq!(xml.matches("<w:pgSz w:w=\"15840\" w:h=\"12240\"").count(), 1, "{xml}");
}

// WHIQ (item 79): Export PDF ▸ Spreadsheet ▸ Excel Workbook.

/// A sheet's cells: (reference, value or inline text, style index).
fn sheet_cells(xml: &str) -> Vec<(String, String, usize)> {
    xml.split("<c r=\"")
        .skip(1)
        .map(|c| {
            let r = c.split('"').next().unwrap_or("").to_string();
            let s = c
                .split_once(" s=\"")
                .filter(|(head, _)| !head.contains('>'))
                .map_or(0, |(_, t)| t.split('"').next().unwrap_or("0").parse().unwrap_or(0));
            let v = if let Some((_, t)) = c.split_once("<t xml:space=\"preserve\">") {
                t.split("</t>").next().unwrap_or("").to_string()
            } else if let Some((_, t)) = c.split_once("<v>") {
                format!("={}", t.split("</v>").next().unwrap_or(""))
            } else {
                String::new()
            };
            (r, v, s)
        })
        .collect()
}

/// The number format of style `s` in styles.xml ("" for General).
fn style_format(styles: &str, s: usize) -> String {
    let xf = styles.split("<cellXfs").nth(1).unwrap_or("").split("<xf ").nth(s + 1).unwrap_or("");
    let id: usize = xf.split("numFmtId=\"").nth(1).and_then(|t| t.split('"').next()).and_then(|t| t.parse().ok()).unwrap_or(0);
    if id == 0 {
        return String::new();
    }
    styles.split(&format!("<numFmt numFmtId=\"{id}\" formatCode=\"")).nth(1).and_then(|t| t.split('"').next()).unwrap_or("?").replace("&quot;", "\"")
}

/// A bill over two pages: a heading, a drawn table of three columns (its header, two rows; the next page goes on with a third row
/// and a total line under it).
fn bill_pages() -> [Page; 2] {
    let xs = [50.0, 100.0, 200.0, 300.0];
    let cols = [52.0, 102.0, 202.0];
    let mut words = row_words(["Item", "Qty", "Amount"], cols, 685.0, 0);
    words.extend(row_words(["1", "1,200", "4,850.50"], cols, 665.0, 1));
    words.extend(row_words(["2", "16", "(300.00)"], cols, 645.0, 2));
    let first = Page {
        width: 612.0,
        height: 792.0,
        blocks: vec![line("Bill of quantities", 50.0, 200.0, 740.0)],
        words,
        rules: grid_rules(&xs, &[700.0, 680.0, 660.0, 640.0]),
        ..Default::default()
    };
    let next = Page {
        number: 1,
        width: 612.0,
        height: 792.0,
        blocks: vec![line("Total carried to summary", 50.0, 250.0, 600.0)],
        words: row_words(["3", "2.5", "12%"], cols, 735.0, 0),
        rules: grid_rules(&xs, &[750.0, 730.0]),
        ..Default::default()
    };
    [first, next]
}

#[test]
fn a_workbook_has_a_worksheet_for_each_table_page_or_the_document() {
    let pages = bill_pages();
    // a worksheet for each table: the table the page break cut is one, its figures numbers shown as the PDF shows them
    let w = xlsx(&pages, Sheets::Table, None, "Bill");
    assert_eq!((w.sheets.clone(), w.decimal, w.text_left_out, w.ambiguous), (vec!["Table 1".to_string()], Some('.'), 2, 0));
    let sheet = part(&w.bytes, "xl/worksheets/sheet1.xml");
    let styles = part(&w.bytes, "xl/styles.xml");
    let cells = sheet_cells(&sheet);
    let got: Vec<(&str, &str, String)> = cells.iter().map(|(r, v, s)| (r.as_str(), v.as_str(), style_format(&styles, *s))).collect();
    assert_eq!(
        got,
        [
            ("A1", "Item", String::new()),
            ("B1", "Qty", String::new()),
            ("C1", "Amount", String::new()),
            ("A2", "=1", String::new()),
            ("B2", "=1200", "#,##0".to_string()),
            ("C2", "=4850.5", "#,##0.00".to_string()),
            ("A3", "=2", String::new()),
            ("B3", "=16", String::new()),
            ("C3", "=-300", "0.00;(0.00)".to_string()),
            ("A4", "=3", String::new()),
            ("B4", "=2.5", "0.0".to_string()),
            ("C4", "=0.12", "0%".to_string()),
        ]
    );
    // the drawn borders: every cell of the table is bordered
    assert!(
        styles.contains("<left style=\"thin\">")
            && cells.iter().all(|(_, _, s)| styles.split("<cellXfs").nth(1).unwrap().split("<xf ").nth(s + 1).unwrap().contains("borderId=\"1\""))
    );
    // the column widths are the PDF's (50 and 100 points)
    assert!(sheet.contains("<col min=\"1\" max=\"1\" width=\"9.52\" customWidth=\"1\"/><col min=\"2\" max=\"2\" width=\"19.05\""), "{sheet}");
    // a worksheet for each page: the table's two parts, each with its page's text
    let w = xlsx(&pages, Sheets::Page, None, "Bill");
    assert_eq!(w.sheets, ["Page 1", "Page 2"]);
    let first = sheet_cells(&part(&w.bytes, "xl/worksheets/sheet1.xml"));
    assert_eq!((first[0].0.as_str(), first[0].1.as_str(), first.len()), ("A1", "Bill of quantities", 10));
    let second = sheet_cells(&part(&w.bytes, "xl/worksheets/sheet2.xml"));
    assert_eq!(second.iter().map(|c| c.1.as_str()).collect::<Vec<_>>(), ["=3", "=2.5", "=0.12", "Total carried to summary"]);
    // one for the document: its text a line to a row in column A, the table whole
    let w = xlsx(&pages, Sheets::Document, None, "Bill");
    let all = sheet_cells(&part(&w.bytes, "xl/worksheets/sheet1.xml"));
    assert_eq!(w.sheets, ["Sheet1"]);
    assert_eq!(
        (all.first().map(|c| c.1.as_str()), all.last().map(|c| (c.0.as_str(), c.1.as_str()))),
        (Some("Bill of quantities"), Some(("A6", "Total carried to summary")))
    );
    // the package: the workbook names its sheets, and the content types list each part
    let types = part(&w.bytes, "[Content_Types].xml");
    assert!(types.contains("/xl/worksheets/sheet1.xml") && types.contains("spreadsheetml.sheet.main+xml"), "{types}");
    assert!(part(&w.bytes, "xl/workbook.xml").contains("<sheet name=\"Sheet1\" sheetId=\"1\" r:id=\"rId1\"/>"));
    // no table: no worksheet to write
    let text_only = Page { width: 612.0, height: 792.0, blocks: vec![line("Notes only", 50.0, 200.0, 700.0)], ..Default::default() };
    let w = xlsx(&[text_only], Sheets::Table, None, "Notes");
    assert!(w.sheets.is_empty() && w.bytes.is_empty() && w.text_left_out == 1);
    // a blank page: its worksheet is there, empty
    let blank = Page { width: 612.0, height: 792.0, ..Default::default() };
    for sheets in [Sheets::Page, Sheets::Document] {
        let w = xlsx(std::slice::from_ref(&blank), sheets, None, "Blank");
        assert_eq!(w.sheets.len(), 1);
        assert!(part(&w.bytes, "xl/worksheets/sheet1.xml").contains("<sheetData></sheetData>"));
    }
}

/// A figure that reads either way ("1,234") stays text when the document's figures do not show its decimal separator, said; given
/// the separator, it is a number.
#[test]
fn a_figure_that_reads_either_way_needs_the_decimal_separator() {
    let xs = [50.0, 100.0, 200.0, 300.0];
    let cols = [52.0, 102.0, 202.0];
    let mut words = row_words(["Item", "Qty", "Amount"], cols, 685.0, 0);
    words.extend(row_words(["1", "1,234", "18,000"], cols, 665.0, 1));
    words.extend(row_words(["2", "16", "250"], cols, 645.0, 2));
    let p = Page { width: 612.0, height: 792.0, words, rules: grid_rules(&xs, &[700.0, 680.0, 660.0, 640.0]), ..Default::default() };
    let w = xlsx(std::slice::from_ref(&p), Sheets::Table, None, "T");
    assert_eq!((w.decimal, w.ambiguous, w.ambiguous_first.as_deref()), (None, 2, Some("1,234")));
    let cells = sheet_cells(&part(&w.bytes, "xl/worksheets/sheet1.xml"));
    assert!(cells.iter().any(|c| c.0 == "B2" && c.1 == "1,234") && cells.iter().any(|c| c.0 == "B3" && c.1 == "=16"), "{cells:?}");
    let w = xlsx(std::slice::from_ref(&p), Sheets::Table, Some(','), "T");
    assert_eq!((w.decimal, w.ambiguous), (Some(','), 0));
    let cells = sheet_cells(&part(&w.bytes, "xl/worksheets/sheet1.xml"));
    assert!(cells.iter().any(|c| c.0 == "B2" && c.1 == "=1.234") && cells.iter().any(|c| c.0 == "C2" && c.1 == "=18"), "{cells:?}");
}

/// A cell spanning columns is merged across them; a cell keeps its fill, its bold and its alignment.
#[test]
fn a_workbook_keeps_merged_cells_fills_and_alignment() {
    let xs = [50.0, 150.0, 250.0, 350.0];
    // the top band has no inner column lines: one cell across the three columns
    let mut rules: Vec<[f64; 4]> = [50.0, 350.0].iter().map(|&x| [x, 640.0, x, 720.0]).collect();
    rules.extend([150.0, 250.0].iter().map(|&x| [x, 640.0, x, 700.0]));
    rules.extend([720.0, 700.0, 680.0, 660.0, 640.0].iter().map(|&y| [50.0, y, 350.0, y]));
    let words = vec![
        Word { bold: true, ..word("Schedule", 180.0, 705.0, 220.0, 715.0, 0) },
        word("Left", 52.0, 685.0, 80.0, 695.0, 1),
        word("Middle", 180.0, 685.0, 220.0, 695.0, 1),
        word("Right", 310.0, 685.0, 348.0, 695.0, 1),
        word("a", 52.0, 665.0, 60.0, 675.0, 2),
        word("b", 196.0, 665.0, 204.0, 675.0, 2),
        word("1,200.50", 300.0, 665.0, 348.0, 675.0, 2),
        word("c", 52.0, 645.0, 60.0, 655.0, 3),
        word("d", 196.0, 645.0, 204.0, 655.0, 3),
        word("9.00", 328.0, 645.0, 348.0, 655.0, 3),
    ];
    let _ = xs;
    let fills = vec![([50.0, 700.0, 350.0, 720.0], [0.12, 0.22, 0.39])];
    let p = Page { width: 612.0, height: 792.0, words, rules, fills, ..Default::default() };
    let w = xlsx(std::slice::from_ref(&p), Sheets::Table, None, "T");
    let sheet = part(&w.bytes, "xl/worksheets/sheet1.xml");
    let styles = part(&w.bytes, "xl/styles.xml");
    assert!(sheet.contains("<mergeCells count=\"1\"><mergeCell ref=\"A1:C1\"/></mergeCells>"), "{sheet}");
    let xf = |r: &str| {
        let s = sheet_cells(&sheet).into_iter().find(|c| c.0 == r).unwrap().2;
        styles.split("<cellXfs").nth(1).unwrap().split("<xf ").nth(s + 1).unwrap().to_string()
    };
    let fill_of = |x: &str| x.split("fillId=\"").nth(1).and_then(|t| t.split('"').next()).unwrap().parse::<usize>().unwrap();
    assert!(fill_of(&xf("A1")) >= 2 && styles.contains("<fgColor rgb=\"FF1F3863\"/>"), "{styles}");
    let font_of = |x: &str| x.split("fontId=\"").nth(1).and_then(|t| t.split('"').next()).unwrap().parse::<usize>().unwrap();
    assert!(styles.split("<font>").nth(font_of(&xf("A1")) + 1).unwrap().starts_with("<b/>"), "{styles}");
    assert!(xf("B2").contains("horizontal=\"center\"") && xf("C2").contains("horizontal=\"right\"") && !xf("A2").contains("horizontal="));
    assert!(xf("C3").contains("horizontal=\"right\"") && xf("C3").contains("applyNumberFormat=\"1\""));
}

/// A text longer than a cell holds (Excel's 32,767 characters) goes on in the cells below, said; worksheets keep names of their own.
#[test]
fn a_long_text_goes_on_below_and_worksheet_names_are_their_own() {
    let long = "word ".repeat(8_000);
    let p = Page { width: 612.0, height: 792.0, blocks: vec![line(long.trim(), 50.0, 560.0, 700.0)], ..Default::default() };
    let w = xlsx(std::slice::from_ref(&p), Sheets::Document, None, "T");
    let cells = sheet_cells(&part(&w.bytes, "xl/worksheets/sheet1.xml"));
    assert_eq!((w.long_cells, cells.len()), (1, 2));
    assert_eq!((cells[0].1.chars().count(), cells[0].1.chars().count() + cells[1].1.chars().count()), (32_767, long.trim().chars().count()));
    // a page asked for twice: two worksheets, each its own name (Excel refuses a workbook with two of one name)
    let w = xlsx(&[p.clone(), p], Sheets::Page, None, "T");
    assert_eq!(w.sheets, ["Page 1", "Page 1 (2)"]);
}

/// A bill whose title rows reach past its last column (an empty band beside the body) goes on as one table on the next page, where
/// its body is narrower; a header row the next page repeats below the title rows is kept once, Word repeating the rows down to it.
#[test]
fn a_table_whose_title_reaches_further_goes_on_over_the_page_break() {
    let cols = [52.0, 102.0, 202.0];
    // page one: a title band from 50 to 400 over a body from 50 to 300
    let mut rules: Vec<[f64; 4]> = [50.0, 400.0].iter().map(|&x| [x, 680.0, x, 720.0]).collect();
    rules.push([50.0, 640.0, 50.0, 680.0]);
    rules.extend([100.0, 200.0, 300.0].iter().map(|&x| [x, 640.0, x, 700.0]));
    rules.extend([720.0, 700.0].iter().map(|&y| [50.0, y, 400.0, y]));
    rules.extend([680.0, 660.0, 640.0].iter().map(|&y| [50.0, y, 300.0, y]));
    let mut words = vec![word("Section C", 52.0, 705.0, 100.0, 715.0, 0)];
    words.extend(row_words(["Item", "Qty", "Amount"], cols, 685.0, 1));
    words.extend(row_words(["1", "4", "10"], cols, 665.0, 2));
    words.extend(row_words(["2", "5", "20"], cols, 645.0, 3));
    let first = Page { width: 612.0, height: 792.0, words, rules, ..Default::default() };
    let mut words = row_words(["Item", "Qty", "Amount"], cols, 735.0, 0);
    words.extend(row_words(["3", "6", "30"], cols, 715.0, 1));
    words.extend(row_words(["4", "7", "40"], cols, 695.0, 2));
    let next = Page {
        number: 1,
        width: 612.0,
        height: 792.0,
        words,
        rules: grid_rules(&[50.0, 100.0, 200.0, 300.0], &[750.0, 730.0, 710.0, 690.0]),
        ..Default::default()
    };
    let pages = [first, next];
    let xml = part(&docx(&pages, "T"), "word/document.xml");
    assert_eq!(xml.matches("<w:tbl>").count(), 1, "{xml}");
    let rows: Vec<Vec<String>> = word_table_rows(&xml).into_iter().map(|r| r.into_iter().filter(|c| !c.is_empty()).collect()).collect();
    assert_eq!(rows.iter().map(|r| r.join("|")).collect::<Vec<_>>(), ["Section C", "Item|Qty|Amount", "1|4|10", "2|5|20", "3|6|30", "4|7|40"]);
    assert_eq!(xml.matches("<w:tblHeader/>").count(), 2, "{xml}");
    let w = xlsx(&pages, Sheets::Table, None, "T");
    assert_eq!(w.sheets, ["Table 1"]);
}

/// WHIQ (item 79): RTF, as the other formats, carries a drawn table's cell alignment and a right-to-left paragraph's direction.
#[test]
fn rtf_keeps_cell_alignment_and_right_to_left_paragraphs() {
    let xs = [50.0, 150.0, 250.0, 350.0];
    let words = vec![
        word("Left", 52.0, 685.0, 80.0, 695.0, 0),
        word("Middle", 180.0, 685.0, 220.0, 695.0, 0),
        word("Right", 310.0, 685.0, 348.0, 695.0, 0),
        word("a", 52.0, 665.0, 60.0, 675.0, 1),
        word("b", 196.0, 665.0, 204.0, 675.0, 1),
        word("1,200.50", 300.0, 665.0, 348.0, 675.0, 1),
        word("c", 52.0, 645.0, 60.0, 655.0, 2),
        word("d", 196.0, 645.0, 204.0, 655.0, 2),
        word("9.00", 328.0, 645.0, 348.0, 655.0, 2),
    ];
    let p = Page {
        width: 612.0,
        height: 792.0,
        words,
        rules: grid_rules(&xs, &[700.0, 680.0, 660.0, 640.0]),
        blocks: vec![line("السلالم والممرات", 300.0, 500.0, 600.0)],
        ..Default::default()
    };
    let r = rtf(std::slice::from_ref(&p));
    assert_eq!((r.matches("\\intbl\\qc").count(), r.matches("\\intbl\\qr").count()), (3, 3), "{r}");
    assert_eq!(r.matches("\\pard\\rtlpar\\qr").count(), 1, "{r}");
}

/// WHIQ (item 79, blind review): the per-page read keeps each page its own though the export joins a table over the break; a page
/// that does not follow in the document joins nothing; parts whose column lines differ are put on one grid of columns.
#[test]
fn the_read_keeps_its_pages_and_only_following_pages_join() {
    let pages = bill_pages();
    let md = markdown_pages(&pages);
    assert_eq!(md.len(), 2, "{md:?}");
    assert!(md[0].contains("| 2 | 16 |") && !md[0].contains("| 3 |") && md[1].contains("| 3 | 2.5 | 12% |"), "{md:?}");
    // a page that is page 6 of the document: not joined (it has three rows, a table of its own)
    let [first, _] = bill_pages();
    let cols = [52.0, 102.0, 202.0];
    let mut words = row_words(["3", "2.5", "12%"], cols, 735.0, 0);
    words.extend(row_words(["4", "1", "8"], cols, 715.0, 1));
    words.extend(row_words(["5", "2", "9"], cols, 695.0, 2));
    let far = Page {
        number: 5,
        width: 612.0,
        height: 792.0,
        words,
        rules: grid_rules(&[50.0, 100.0, 200.0, 300.0], &[750.0, 730.0, 710.0, 690.0]),
        ..Default::default()
    };
    assert_eq!(xlsx(&[first.clone(), far], Sheets::Table, None, "T").sheets, ["Table 1", "Table 2"]);
    // the next page's last row splits the second column at 150: the first page's rows span it, the columns stay aligned
    let cols = [52.0, 102.0, 202.0];
    let mut words = row_words(["3", "2.5", "30"], cols, 735.0, 0);
    words.extend([
        word("Total", 52.0, 715.0, 80.0, 725.0, 1),
        word("x", 102.0, 715.0, 110.0, 725.0, 1),
        word("y", 152.0, 715.0, 160.0, 725.0, 1),
        word("99", 202.0, 715.0, 215.0, 725.0, 1),
    ]);
    let mut rules = grid_rules(&[50.0, 100.0, 200.0, 300.0], &[750.0, 730.0, 710.0]);
    rules.push([150.0, 710.0, 150.0, 730.0]);
    let next = Page { number: 1, width: 612.0, height: 792.0, words, rules, ..Default::default() };
    let w = xlsx(&[first, next], Sheets::Table, None, "T");
    assert_eq!(w.sheets, ["Table 1"]);
    let sheet = part(&w.bytes, "xl/worksheets/sheet1.xml");
    let cells = sheet_cells(&sheet);
    let at = |r: &str| cells.iter().find(|c| c.0 == r).map(|c| c.1.clone()).unwrap_or_default();
    // Amount in column D on every row (the Qty cells of the first page span B:C)
    assert_eq!((at("D2"), at("D4"), at("D5"), at("C5")), ("=4850.5".to_string(), "=30".to_string(), "=99".to_string(), "y".to_string()), "{cells:?}");
    assert!(sheet.contains("<mergeCell ref=\"B2:C2\"/>"), "{sheet}");
}

/// WHIQ (item 79, blind review): a workbook's styles hold Excel's Normal even when no cell is written; a merged range's every
/// cell carries its look (Excel draws the range's borders from them all).
#[test]
fn a_workbook_styles_every_cell_of_a_merged_range() {
    let blank = Page { width: 612.0, height: 792.0, ..Default::default() };
    let styles = part(&xlsx(std::slice::from_ref(&blank), Sheets::Page, None, "B").bytes, "xl/styles.xml");
    assert!(styles.contains("<cellXfs count=\"1\"><xf "), "{styles}");
    let mut rules: Vec<[f64; 4]> = [50.0, 350.0].iter().map(|&x| [x, 640.0, x, 720.0]).collect();
    rules.extend([150.0, 250.0].iter().map(|&x| [x, 640.0, x, 700.0]));
    rules.extend([720.0, 700.0, 680.0, 660.0, 640.0].iter().map(|&y| [50.0, y, 350.0, y]));
    let mut words = vec![word("Schedule", 180.0, 705.0, 220.0, 715.0, 0)];
    words.extend(row_words(["a", "b", "c"], [52.0, 152.0, 252.0], 685.0, 1));
    words.extend(row_words(["d", "e", "f"], [52.0, 152.0, 252.0], 665.0, 2));
    words.extend(row_words(["g", "h", "i"], [52.0, 152.0, 252.0], 645.0, 3));
    let p = Page { width: 612.0, height: 792.0, words, rules, ..Default::default() };
    let w = xlsx(std::slice::from_ref(&p), Sheets::Table, None, "T");
    let cells = sheet_cells(&part(&w.bytes, "xl/worksheets/sheet1.xml"));
    let style = |r: &str| cells.iter().find(|c| c.0 == r).map(|c| c.2);
    assert!(style("A1").is_some() && style("A1") == style("B1") && style("B1") == style("C1"), "{cells:?}");
}

/// WHIQ (item 79, blind review): a running header and footer (repeated at the same place on each page, the page number aside) are
/// out of the flowing text — in Word's header and footer, the page number Word's PAGE field — so a sentence the page break cut is
/// one paragraph and a table the break cut is one table; the per-page read keeps them.
#[test]
fn running_headers_and_footers_leave_the_flowing_text() {
    let page = |n: usize, body: Vec<Block>| {
        let mut blocks = vec![line("Project X - Specification", 72.0, 230.0, 760.0)];
        blocks.extend(body);
        blocks.push(line(&format!("Page {} of 2", n + 1), 280.0, 332.0, 40.0));
        Page { number: n, width: 612.0, height: 792.0, blocks, ..Page::default() }
    };
    let pages = [
        page(0, vec![line("The slab is poured in one go and left to cure for seven days before the", 72.0, 540.0, 700.0)]),
        page(1, vec![line("formwork is struck.", 72.0, 200.0, 740.0), line("Rent is paid monthly.", 72.0, 200.0, 700.0)]),
    ];
    assert_eq!(running_lines(&pages), ["Project X - Specification", "Page 1 of 2"]);
    let file = docx(&pages, "T");
    let xml = part(&file, "word/document.xml");
    let paras: Vec<String> = word_paragraphs(&xml).into_iter().map(|r| r.into_iter().map(|(t, _)| t).collect()).collect();
    assert_eq!(paras, ["The slab is poured in one go and left to cure for seven days before the formwork is struck.", "Rent is paid monthly."]);
    assert!(
        xml.contains("<w:sectPr><w:headerReference w:type=\"default\" r:id=\"rIdHf1\"/><w:footerReference w:type=\"default\" r:id=\"rIdHf2\"/>"),
        "{xml}"
    );
    let header = part(&file, "word/hf1.xml");
    let footer = part(&file, "word/hf2.xml");
    assert!(header.starts_with("<?xml") && header.contains("<w:hdr ") && header.contains("Project X - Specification"), "{header}");
    assert!(footer.contains("<w:ftr ") && footer.contains("<w:fldSimple w:instr=\" PAGE \">") && footer.contains(">Page </w:t>"), "{footer}");
    assert!(footer.contains(">2</w:t>") && footer.contains("<w:tab/>"), "the total stays as printed, the line in the middle: {footer}");
    let types = part(&file, "[Content_Types].xml");
    assert!(types.contains("/word/hf1.xml") && types.contains("wordprocessingml.header+xml") && types.contains("wordprocessingml.footer+xml"));
    // the other flowing formats leave them out; the per-page read keeps them
    let md = markdown(&pages);
    assert!(!md.contains("Page 1 of 2") && !md.contains("Project X") && md.contains("before the formwork is struck."), "{md}");
    let read = markdown_pages(&pages);
    assert!(read[0].contains("Page 1 of 2") && read[1].contains("Project X"), "{read:?}");
    // a table the break cut, a footer under it and a header over the next part: one table
    let [mut first, mut next] = bill_pages();
    first.blocks.push(line("Page 1 of 2", 280.0, 332.0, 40.0));
    first.blocks.push(line("Bill No. 3", 72.0, 150.0, 770.0));
    next.blocks =
        vec![line("Bill No. 3", 72.0, 150.0, 770.0), line("Page 2 of 2", 280.0, 332.0, 40.0), line("Total carried to summary", 50.0, 250.0, 600.0)];
    assert_eq!(xlsx(&[first.clone(), next.clone()], Sheets::Table, None, "T").sheets, ["Table 1"]);
    assert_eq!(part(&docx(&[first, next], "T"), "word/document.xml").matches("<w:tbl>").count(), 1);
    // a total carried forward at each page's foot is the page's text, not a footer (its digits do not count the pages); a page
    // number under it is
    let foot = |n: usize, total: &str| Page {
        number: n,
        width: 612.0,
        height: 792.0,
        blocks: vec![
            line(["The slab is poured in one go.", "The walls are cast in two lifts.", "The roof is laid last."][n], 72.0, 400.0, 700.0),
            line(&format!("Carried forward {total}"), 72.0, 250.0, 80.0),
            line(&format!("{}", n + 1), 300.0, 306.0, 40.0),
        ],
        ..Page::default()
    };
    let pages = [foot(0, "1,555,921"), foot(1, "1,643,947"), foot(2, "1,702,118")];
    assert_eq!(running_lines(&pages), ["1"]);
    let md = markdown(&pages);
    assert!(md.contains("Carried forward 1,555,921") && md.contains("Carried forward 1,702,118"), "{md}");
}

/// WHIQ (item 79.6): a line that ends in a hyphen after a letter or a digit runs on without a space; a dash after a space does not.
#[test]
fn a_line_end_hyphen_runs_on_and_a_dash_does_not() {
    for (text, runs_on) in [("on-", true), ("28-", true), ("HIGH -", false), ("—", false), ("-", false), ("end.", false), ("", false)] {
        assert_eq!(hyphen_runs_on(text), runs_on, "{text:?}");
    }
}

/// WHIQ (point 126, blind review): cases the review built, kept.

// ---- review126 scratch tests ----
#[test]
fn review126_unruled_rows_with_a_wrapping_description() {
    // columns ruled top to bottom, a header line, body rows without lines; item 1's description wraps
    let xs = [50.0, 100.0, 300.0, 360.0];
    let mut rules = grid_rules(&xs, &[700.0, 600.0]);
    rules.push([50.0, 680.0, 360.0, 680.0]);
    let mut words = row_words(["Item", "Description", "Qty"], [52.0, 102.0, 302.0], 685.0, 0);
    words.push(word("1", 52.0, 665.0, 58.0, 675.0, 1));
    words.push(word("Excavation in rock to formation level incl.", 102.0, 665.0, 296.0, 675.0, 1));
    words.push(word("10", 330.0, 665.0, 345.0, 675.0, 1));
    words.push(word("disposal", 102.0, 652.0, 140.0, 662.0, 2));
    words.push(word("2", 52.0, 635.0, 58.0, 645.0, 3));
    words.push(word("Blinding", 102.0, 635.0, 140.0, 645.0, 3));
    words.push(word("20", 330.0, 635.0, 345.0, 645.0, 3));
    words.push(word("3", 52.0, 615.0, 58.0, 625.0, 4));
    words.push(word("Formwork", 102.0, 615.0, 145.0, 625.0, 4));
    words.push(word("30", 330.0, 615.0, 345.0, 625.0, 4));
    let p = Page { width: 612.0, height: 792.0, words, rules, ..Default::default() };
    let t: Vec<Vec<Vec<String>>> = layout::ruled_tables(&p).into_iter().map(|r| texts(&r.table)).collect();
    assert!(t.is_empty(), "rows without lines and a description that wraps are left to the text layout: {t:?}");
}

#[test]
fn review126_iso_frame_with_zone_marks() {
    // outer trim border, inner frame, zone ticks between them, zone labels; a plan inside
    let mut rules = grid_rules(&[20.0, 592.0], &[772.0, 20.0]);
    rules.extend(grid_rules(&[30.0, 582.0], &[762.0, 30.0]));
    for x in [163.0, 306.0, 449.0] {
        rules.push([x, 762.0, x, 772.0]);
        rules.push([x, 20.0, x, 30.0]);
    }
    for y in [270.0, 520.0] {
        rules.push([20.0, y, 30.0, y]);
        rules.push([582.0, y, 592.0, y]);
    }
    let mut words = vec![word("PLAN", 200.0, 400.0, 230.0, 410.0, 0), word("Note", 100.0, 300.0, 130.0, 310.0, 1)];
    for (k, x) in [90.0, 230.0, 370.0, 510.0].iter().enumerate() {
        words.push(word(&format!("{}", k + 1), *x, 763.0, x + 5.0, 771.0, 2));
        words.push(word(&format!("{}", k + 1), *x, 21.0, x + 5.0, 29.0, 3));
    }
    for (k, y) in [140.0, 390.0, 640.0].iter().enumerate() {
        let l = ["C", "B", "A"][k];
        words.push(word(l, 22.0, *y, 28.0, y + 8.0, 4 + k));
        words.push(word(l, 584.0, *y, 590.0, y + 8.0, 4 + k));
    }
    let p = Page { width: 612.0, height: 792.0, words, rules, ..Default::default() };
    let t: Vec<Vec<Vec<String>>> = layout::ruled_tables(&p).into_iter().map(|r| texts(&r.table)).collect();
    assert!(t.is_empty(), "a drawing's frame with zone marks is no table: {t:?}");
}

#[test]
fn review126_title_strip_and_notes_column() {
    // a drawing's border, a title strip across the foot, a notes column on the right above it
    let mut rules = grid_rules(&[20.0, 592.0], &[772.0, 20.0]);
    rules.push([20.0, 120.0, 592.0, 120.0]);
    rules.push([480.0, 120.0, 480.0, 772.0]);
    rules.push([480.0, 500.0, 592.0, 500.0]);
    rules.push([300.0, 20.0, 300.0, 120.0]);
    let words = vec![
        word("PLAN", 200.0, 400.0, 230.0, 410.0, 0),
        word("NOTES", 490.0, 700.0, 530.0, 710.0, 1),
        word("REV", 490.0, 400.0, 520.0, 410.0, 2),
        word("Title", 40.0, 60.0, 80.0, 70.0, 3),
        word("A1", 320.0, 60.0, 340.0, 70.0, 3),
    ];
    let p = Page { width: 612.0, height: 792.0, words, rules, ..Default::default() };
    let t: Vec<Vec<Vec<String>>> = layout::ruled_tables(&p).into_iter().map(|r| texts(&r.table)).collect();
    assert!(t.is_empty(), "a drawing beside a notes column above a title strip is no table: {t:?}");
}

#[test]
fn review126_cell_paragraph_centered_and_one_word_lines() {
    // a centred header that wraps: "Rate" / "(EUR)"; a narrow column of numbers set one under another
    let xs = [50.0, 100.0, 200.0, 300.0];
    let ys = [700.0, 670.0, 640.0, 620.0];
    let words = vec![
        word("Item", 52.0, 685.0, 70.0, 695.0, 0),
        word("Rate", 140.0, 685.0, 160.0, 695.0, 0),
        word("(EUR)", 137.0, 673.0, 163.0, 683.0, 1),
        word("Qty", 202.0, 685.0, 220.0, 695.0, 0),
        word("1", 52.0, 655.0, 58.0, 665.0, 2),
        word("Pour", 102.0, 655.0, 125.0, 665.0, 2),
        word("concrete", 102.0, 643.0, 140.0, 653.0, 3),
        word("4", 202.0, 655.0, 210.0, 665.0, 2),
        word("2", 52.0, 625.0, 58.0, 635.0, 4),
        word("Cure", 102.0, 625.0, 125.0, 635.0, 4),
        word("9", 202.0, 625.0, 210.0, 635.0, 4),
    ];
    let p = Page { width: 612.0, height: 792.0, words, rules: grid_rules(&xs, &ys), ..Default::default() };
    let t: Vec<Vec<Vec<String>>> = layout::ruled_tables(&p).into_iter().map(|r| texts(&r.table)).collect();
    assert_eq!(t[0][0][1], "Rate (EUR)", "a centred header that wraps is one line: {t:?}");
}

#[test]
fn review126_two_tables_same_columns_stacked() {
    let xs = [50.0, 100.0, 200.0, 300.0];
    let mut words = row_words(["Item", "Note", "Qty"], [52.0, 102.0, 202.0], 685.0, 0);
    words.extend(row_words(["1", "Pour", "4"], [52.0, 102.0, 202.0], 665.0, 1));
    words.extend(row_words(["2", "Cure", "9"], [52.0, 102.0, 202.0], 645.0, 2));
    words.extend(row_words(["Code", "Name", "Rate"], [52.0, 102.0, 202.0], 585.0, 3));
    words.extend(row_words(["A", "Lab", "5"], [52.0, 102.0, 202.0], 565.0, 4));
    words.extend(row_words(["B", "Mat", "7"], [52.0, 102.0, 202.0], 545.0, 5));
    let mut rules = grid_rules(&xs, &[700.0, 680.0, 660.0, 640.0]);
    rules.extend(grid_rules(&xs, &[600.0, 580.0, 560.0, 540.0]));
    let p = Page { width: 612.0, height: 792.0, words, rules, ..Default::default() };
    let _ = markdown(&[p]);
}

#[test]
fn review126_stacked_groups_then_a_row_cut_by_the_break() {
    let w3 = |a: &str, b: &str, c: &str, y: f64, line: usize| {
        [(a, 95.0), (b, 195.0), (c, 395.0)]
            .into_iter()
            .filter(|(t, _)| !t.is_empty())
            .map(|(t, x)| word(t, x, y, x + 60.0, y + 10.0, line))
            .collect::<Vec<_>>()
    };
    let xs = [90.0, 190.0, 390.0, 522.0];
    // a first group higher on the page, then a gap, then the group the break cuts
    let mut words = w3("Clause", "Obligation", "Impact", 313.0, 0);
    words.extend(w3("C-001", "Insurance", "LOW", 295.0, 1));
    words.extend(w3("C-002", "Bond", "LOW", 277.0, 2));
    words.extend(w3("C-008", "5% held", "HIGH", 95.0, 3));
    words.extend(w3("C-010", "10% guarantee +", "HIGH -", 77.0, 4));
    let mut rules = grid_rules(&xs, &[326.0, 308.0, 290.0, 272.0]);
    rules.extend(grid_rules(&xs, &[108.0, 90.0, 72.0]));
    let foot = Page { width: 612.0, height: 792.0, words, rules, ..Default::default() };
    let mut words = w3("", "2% warranty", "bank cost", 707.0, 0);
    words.extend(w3("C-012", "33 months", "HIGH", 687.0, 1));
    let top = Page { number: 1, width: 612.0, height: 792.0, words, rules: grid_rules(&xs, &[720.0, 700.0, 680.0]), ..Default::default() };
    let md = markdown(&[foot, top]);
    assert!(
        md.contains("| C-010 | 10% guarantee + 2% warranty | HIGH - bank cost |"),
        "the row the break cut is one row after the joined boxes: {md}"
    );
}

#[test]
fn review126_unruled_rows_with_right_aligned_figures() {
    // columns ruled, a header line, body rows without lines; short descriptions, quantities set right
    let xs = [50.0, 100.0, 300.0, 360.0];
    let mut rules = grid_rules(&xs, &[700.0, 600.0]);
    rules.push([50.0, 680.0, 360.0, 680.0]);
    let mut words = row_words(["Item", "Description", "Qty"], [52.0, 102.0, 302.0], 685.0, 0);
    for (k, (i, d, q, qx)) in
        [("1", "Excavation", "10", 346.0), ("2", "Blinding", "205", 341.0), ("3", "Formwork", "1,300", 333.0)].iter().enumerate()
    {
        let y = 665.0 - 20.0 * k as f64;
        words.push(word(i, 52.0, y, 58.0, y + 10.0, 1 + k));
        words.push(word(d, 102.0, y, 150.0, y + 10.0, 1 + k));
        words.push(word(q, *qx, y, 358.0, y + 10.0, 1 + k));
    }
    let p = Page { width: 612.0, height: 792.0, words, rules, ..Default::default() };
    let t: Vec<Vec<Vec<String>>> = layout::ruled_tables(&p).into_iter().map(|r| texts(&r.table)).collect();
    assert!(t.is_empty(), "rows without lines beside right-set figures are left to the text layout: {t:?}");
}

/// WHIQ (point 126): a paragraph of two lines whose last line goes on in other text objects (Word drew "NCA-AT-TR-002." as five
/// after the paragraph's last line) is one paragraph: the run starts where the last line ends, not where the widest line does.
/// The other way round too: a paragraph of two lines whose first line starts mid-line goes on from the run before it.
#[test]
fn a_run_after_a_paragraphs_last_line_stays_in_it() {
    let two_lines = Block {
        end_lines: Some([[72.0, 655.0, 499.0, 669.0], [72.0, 638.0, 243.0, 652.0]]),
        ..block(
            "Prepared by Nordic Construction Advisers Oy for Pasila Development Company, 12 November 2026. Reference NCA-",
            72.0,
            638.0,
            499.0,
            669.0,
        )
    };
    let blocks = vec![
        two_lines,
        block("AT", 243.0, 638.0, 255.0, 652.0),
        block("-", 254.6, 638.0, 258.7, 652.0),
        block("TR-002.", 258.0, 638.0, 298.0, 652.0),
        block("The next paragraph.", 72.0, 600.0, 200.0, 612.0),
        block("Ref", 72.0, 560.0, 90.0, 572.0),
        Block {
            end_lines: Some([[90.0, 560.0, 499.0, 572.0], [72.0, 543.0, 150.0, 555.0]]),
            ..block("-erence goes on along this line and wraps to the next.", 72.0, 543.0, 499.0, 572.0)
        },
    ];
    let p = Page { width: 612.0, height: 792.0, blocks, images: Vec::new(), background: None, ..Default::default() };
    let xml = part(&docx(std::slice::from_ref(&p), "Report"), "word/document.xml");
    let texts: Vec<String> = word_paragraphs(&xml).into_iter().map(|r| r.into_iter().map(|(t, _)| t).collect::<String>()).collect();
    assert_eq!(
        texts,
        vec![
            "Prepared by Nordic Construction Advisers Oy for Pasila Development Company, 12 November 2026. Reference NCA-AT-TR-002.".to_string(),
            "The next paragraph.".to_string(),
            "Ref-erence goes on along this line and wraps to the next.".to_string(),
        ],
        "{xml}"
    );
}

/// WHIQ (point 126.5): a bill whose amounts are set right come in several widths (15,000.00 beside 7,800.00), and its rates in two
/// (12.50 and 31.00 against 9.75 and 8.20): each is still one column, every figure in its row. Before, a figure whose start no other
/// shared fell out of the table, and a column of two widths was two columns.
#[test]
fn figures_set_right_are_one_column_whatever_their_widths() {
    let row = |y: f64, item: &str, desc: &str, rate: (&str, f64), amount: (&str, f64)| {
        vec![
            block(item, 68.0, y, 89.0, y + 11.0),
            block(desc, 109.0, y, 250.0, y + 11.0),
            block(rate.0, rate.1, y, 455.0, y + 11.0),
            block(amount.0, amount.1, y, 528.0, y + 11.0),
        ]
    };
    let blocks: Vec<Block> = [
        row(723.0, "A.01", "Excavation to reduced level", ("12.50", 430.0), ("15,000.00", 483.5)),
        row(707.0, "A.02", "Disposal of surplus material", ("9.75", 435.3), ("7,800.00", 489.1)),
        row(691.0, "A.03", "Blinding concrete 50 mm", ("8.20", 435.3), ("3,690.00", 489.1)),
        row(675.0, "A.04", "Formwork to sides", ("31.00", 430.0), ("9,610.00", 489.1)),
        row(659.0, "A.05", "Hardcore bed", ("125.40", 424.5), ("112,860.00", 478.0)),
    ]
    .concat();
    let (found, consumed) = tables(&blocks);
    assert_eq!(found.len(), 1, "{found:?}");
    let t = &found[0];
    let texts: Vec<Vec<&str>> = t.rows.iter().map(|r| r.iter().map(|c| c.text.as_str()).collect()).collect();
    assert_eq!(
        texts,
        vec![
            vec!["A.01", "Excavation to reduced level", "12.50", "15,000.00"],
            vec!["A.02", "Disposal of surplus material", "9.75", "7,800.00"],
            vec!["A.03", "Blinding concrete 50 mm", "8.20", "3,690.00"],
            vec!["A.04", "Formwork to sides", "31.00", "9,610.00"],
            vec!["A.05", "Hardcore bed", "125.40", "112,860.00"],
        ]
    );
    assert!(consumed.iter().all(|c| *c), "every block is in the table");
}

/// WHIQ (point 126.5): a header set across its column goes to that column when lines are drawn on its either side (a web page's
/// table with only its columns ruled); without the lines, or with only a page's border, a block in a column's gap stays out (a
/// running footer's piece is not a cell), and a block that shows nothing (Word's U+0007) is no cell.
#[test]
fn a_header_set_across_a_ruled_column_is_that_columns() {
    let header = |y: f64| {
        vec![
            Block { bold: true, ..block("Item", 73.5, y, 94.1, y + 11.0) },
            Block { bold: true, ..block("Description", 188.0, y, 243.0, y + 11.0) },
            Block { bold: true, ..block("Amount", 477.0, y, 515.0, y + 11.0) },
        ]
    };
    let body = [
        [("A.01", 68.3, 88.8), ("Excavation to reduced level", 109.2, 231.4), ("15,000.00", 483.5, 528.0)],
        [("A.02", 68.3, 88.8), ("Disposal of surplus material off site", 109.2, 264.0), ("7,800.00", 489.1, 528.0)],
        [("A.03", 68.3, 88.8), ("Blinding concrete 50 mm", 109.2, 219.2), ("3,690.00", 489.1, 528.0)],
    ];
    let mut blocks = header(739.0);
    for (k, r) in body.iter().enumerate() {
        let y = 723.0 - 16.0 * k as f64;
        blocks.extend(r.iter().map(|(t, x0, x1)| block(t, *x0, y, *x1, y + 11.0)));
    }
    blocks.push(Block { bold: true, ..block("\u{7}", 100.0, 659.0, 104.0, 670.0) });
    // the columns' sides, drawn from the header's top to the table's foot
    let plumb: Vec<[f64; 3]> = [63.0, 104.5, 326.5, 534.0].iter().map(|x| [*x, 650.0, 753.0]).collect();
    let (ruled, _) = tables_in(&blocks, &plumb);
    let texts: Vec<Vec<&str>> = ruled[0].rows.iter().map(|r| r.iter().map(|c| c.text.as_str()).collect()).collect();
    assert_eq!(texts[0], vec!["Item", "Description", "Amount"], "{texts:?}");
    assert_eq!(texts[1], vec!["A.01", "Excavation to reduced level", "15,000.00"]);
    assert!(ruled[0].rows.iter().flatten().all(|c| !c.text.contains('\u{7}')));
    // a page's border (lines at its edges, far from the table) is no column's side: the headers stay text
    let border: Vec<[f64; 3]> = [20.0, 592.0].iter().map(|x| [*x, 20.0, 772.0]).collect();
    let (framed, _) = tables_in(&blocks, &border);
    assert_eq!(framed[0].rows[0].iter().map(|c| c.text.as_str()).collect::<Vec<_>>(), vec!["A.01", "Excavation to reduced level", "15,000.00"]);
    let (unruled, consumed) = tables_in(&blocks, &[]);
    let texts: Vec<Vec<&str>> = unruled[0].rows.iter().map(|r| r.iter().map(|c| c.text.as_str()).collect()).collect();
    assert_eq!(texts[0], vec!["A.01", "Excavation to reduced level", "15,000.00"], "no lines: the centred headers stay text, {texts:?}");
    assert!(!consumed[0] && !consumed[1] && !consumed[2]);
}

/// WHIQ (point 126.5): a cell's pieces read left to right: a superscript stands taller than its word and came first ("® Microsoft").
#[test]
fn a_cells_superscript_follows_its_word() {
    let blocks = vec![
        block("MS", 72.0, 700.0, 90.0, 712.0),
        block("Microsoft", 150.0, 700.0, 200.0, 712.0),
        Block { size: 7.0, ..block("®", 200.5, 705.0, 204.0, 714.0) },
        block("PDF", 72.0, 684.0, 92.0, 696.0),
        block("Portable Document Format", 150.0, 684.0, 280.0, 696.0),
        block("XLS", 72.0, 668.0, 92.0, 680.0),
        block("Excel workbook", 150.0, 668.0, 230.0, 680.0),
    ];
    // a ruled table (lines on the columns' sides), where the superscript is taken into its word's cell
    let plumb: Vec<[f64; 3]> = [66.0, 140.0, 300.0].iter().map(|x| [*x, 660.0, 720.0]).collect();
    let (found, _) = tables_in(&blocks, &plumb);
    assert_eq!(found[0].rows[0][1].text, "Microsoft ®", "{:?}", found[0].rows);
}

/// WHIQ (point 126.5): only figures are set right in a table's column: a running footer's word and a line of prose higher up that
/// happen to end at one place are no column (an AACE practice's names page read a five-column table before this was so).
#[test]
fn prose_that_ends_together_is_no_column() {
    let mut blocks = Vec::new();
    for (k, (a, b)) in
        [("Edward E. Douglas", "Joseph O. Kikiowo"), ("Rodney B. Adams", "Yingsheng Li"), ("Zia Akhtar", "Gregory N. McDowell")].iter().enumerate()
    {
        let y = 190.0 - 10.0 * k as f64;
        blocks.push(block(a, 158.4, y, 250.0, y + 9.0));
        blocks.push(block(b, 360.0, y, 440.0, y + 9.0));
    }
    // the footer: its left part in the first column, a piece far right; and a prose line higher up ending where that piece ends
    blocks.push(block("Copyright AACE", 158.4, 81.0, 210.0, 90.0));
    blocks.push(block("AACE", 426.5, 81.0, 441.8, 90.0));
    blocks.push(block("Skills & Knowledge of Cost Engineering", 320.2, 368.0, 445.3, 377.0));
    blocks.push(block("Framework", 265.3, 368.0, 302.3, 377.0));
    let (found, consumed) = tables(&blocks);
    assert_eq!(found.len(), 1);
    assert!(found[0].rows.iter().all(|r| r.len() == 2), "{:?}", found[0].rows);
    assert!(!consumed[7] && !consumed[8], "the footer's piece and the prose line stay text");
}
