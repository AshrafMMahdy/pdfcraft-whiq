//! WHIQ (item 79): Export PDF ▸ Spreadsheet ▸ Excel Workbook (.xlsx), as Acrobat's: a worksheet for each table, for each page or
//! one for the document; a table's rows into rows of cells (a cell spanning columns merged), a cell whose text is a figure into a
//! number shown as the PDF shows it, the text outside the tables (page and document sheets) a line to a row in the first column.

use std::collections::HashMap;

use super::Zip;
use super::as_docx::rgb8;
use super::as_html::esc;
use super::layout::{Align, Cell, Item, Page, Table, items, page_items};

/// How the workbook lays the document out (Acrobat's Excel export settings: "Create worksheet for each table", "for each page",
/// "single worksheet for document").
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Sheets {
    Table,
    Page,
    Document,
}

/// The workbook written, and what the answer says about it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Workbook {
    /// The .xlsx file; empty when there is no worksheet to write (`Sheets::Table` and no table).
    pub bytes: Vec<u8>,
    /// The worksheets' names, in order.
    pub sheets: Vec<String>,
    /// The decimal separator the figures were read with: the one given, or the one the document's own unambiguous figures show
    /// (`None`: they show none, or both).
    pub decimal: Option<char>,
    /// The cells that stayed text because the decimal separator is not known and their figure reads either way ("1,234"): how
    /// many, and the first of them.
    pub ambiguous: usize,
    pub ambiguous_first: Option<String>,
    /// `Sheets::Table`: the paragraphs outside the tables, not in the workbook.
    pub text_left_out: usize,
    /// Cells longer than a cell holds (Excel's 32,767 characters): their text goes on in the cells below.
    pub long_cells: usize,
    /// Figures with more digits than Excel keeps (15): text, so that no digit is lost.
    pub long_figures: usize,
    /// Worksheets longer than a worksheet holds (Excel's 1,048,576 rows): each one's name and those of the worksheets it goes
    /// on in.
    pub continued: Vec<(String, Vec<String>)>,
    /// WHIQ (item 79.6): the table cells whose figure became a number.
    pub numbers: usize,
    /// WHIQ (item 79.6): of `numbers` and `ambiguous`, those on pages whose text is a scan's OCR layer (`Page::ocr_layer`).
    pub ocr_numbers: usize,
    pub ocr_ambiguous: usize,
}

/// Excel's most characters in a cell (its specification's limit): a longer text goes on in the cells below, and the answer says so.
const CELL_CHARS: usize = 32_767;
/// Excel's most rows in a worksheet (its specification's limit): the rows past it go on in another worksheet, said.
const SHEET_ROWS: usize = 1_048_576;
/// Excel keeps 15 significant digits of a number (its specification's limit): a longer figure (an account or reference number)
/// stays text, as Excel would lose its last digits.
const DIGITS: usize = 15;

/// A cell's text read as a figure.
#[derive(Clone, Debug, PartialEq)]
enum Figure {
    /// The number and the format that shows it as the PDF does.
    Number(f64, String),
    /// A figure whose one separator reads either way ("1,234": a thousand, or one and a bit), when the decimal separator is not
    /// known.
    Either,
    /// A figure with more digits than Excel keeps (an account or reference number): text, so that no digit is lost; counted.
    Long,
    Text,
}

/// What a figure shows of the document's decimal separator: `Some(c)` when it can only be `c` ("1,234.50", "12,5", "0.125").
fn shows_decimal(text: &str) -> Option<char> {
    let core = figure_core(text)?;
    let points = core.matches('.').count();
    let commas = core.matches(',').count();
    let spaced = core.chars().any(group_only);
    match (points, commas) {
        (0, 0) => None,
        // both: the last one is the decimal separator
        (_, _) if points > 0 && commas > 0 => {
            if core.rfind('.') > core.rfind(',') {
                Some('.')
            } else {
                Some(',')
            }
        }
        // one kind, more than once: it groups thousands, the other is the decimal separator
        (p, 0) if p > 1 => Some(','),
        (0, c) if c > 1 => Some('.'),
        // one: a space or an apostrophe groups the thousands, so it is the decimal separator
        _ if spaced => Some(if points == 1 { '.' } else { ',' }),
        _ => {
            let sep = if points == 1 { '.' } else { ',' };
            let (before, after) = core.split_once(sep)?;
            // not three digits after it, or not a thousands group before it: the decimal separator
            (after.len() != 3 || before.is_empty() || before == "0" || before.len() > 3).then_some(sep)
        }
    }
}

/// A space-like character or an apostrophe: they group thousands ("1 234,50", "1'234.50"), never mark the decimals.
fn group_only(c: char) -> bool {
    matches!(c, ' ' | '\u{a0}' | '\u{202f}' | '\u{2009}' | '\'' | '\u{2019}')
}

/// The digits and separators of a figure — without its sign, brackets or percent sign — when `text` is one.
pub(crate) fn figure_core(text: &str) -> Option<&str> {
    let t = text.trim();
    let t = t.strip_prefix('(').and_then(|t| t.strip_suffix(')')).unwrap_or(t);
    let t = t.strip_suffix('%').unwrap_or(t).trim_end();
    let t = t.strip_prefix(['-', '+', '\u{2212}']).unwrap_or(t);
    (t.chars().next().is_some_and(|c| c.is_ascii_digit() || c == '.' || c == ',')
        && t.chars().last().is_some_and(|c| c.is_ascii_digit())
        && t.chars().all(|c| c.is_ascii_digit() || c == '.' || c == ',' || group_only(c)))
    .then_some(t)
}

/// `text` as a figure, with `decimal` the decimal separator (`None`: not known; a figure that reads either way is then `Either`).
fn figure(text: &str, decimal: Option<char>) -> Figure {
    let t = text.trim();
    let Some(core) = figure_core(t) else { return Figure::Text };
    let negative = t.starts_with('(') || t.starts_with('-') || t.starts_with('\u{2212}');
    let bracketed = t.starts_with('(');
    let percent = t.trim_end_matches(')').trim_end().ends_with('%');
    // the decimal separator: the one this figure itself shows, else the document's
    let dec = match (shows_decimal(core), decimal) {
        (Some(own), Some(doc)) if own != doc => {
            // a figure that reads only the other way ("12,5" in a document of "1,234.50") is not a figure of this document
            if core.contains(doc) || core.chars().filter(|c| *c == own).count() > 1 { own } else { return Figure::Text }
        }
        (Some(own), _) => own,
        (None, Some(doc)) => doc,
        (None, None) if core.contains('.') || core.contains(',') => return Figure::Either,
        (None, None) => '.',
    };
    let (int, frac) = match core.split_once(dec) {
        Some((i, f)) => (i, Some(f)),
        None => (core, None),
    };
    if frac.is_some_and(|f| f.is_empty() || !f.chars().all(|c| c.is_ascii_digit())) {
        return Figure::Text;
    }
    // the whole part: digits, or groups of three after the first one to three
    let groups: Vec<&str> = int.split(|c: char| !c.is_ascii_digit()).collect();
    let grouped = groups.len() > 1;
    if grouped && (groups[0].is_empty() || groups[0].len() > 3 || groups[1..].iter().any(|g| g.len() != 3)) {
        return Figure::Text;
    }
    let digits: String = groups.concat();
    // an item code ("007") is text
    if digits.len() > 1 && digits.starts_with('0') && !grouped && frac.is_none() {
        return Figure::Text;
    }
    if digits.trim_start_matches('0').len() + frac.map_or(0, str::len) > DIGITS {
        return Figure::Long;
    }
    let places = frac.map_or(0, str::len);
    // a percentage read as its hundredth in one step ("0.07%" is 0.0007, not 0.07 / 100 with a float's last-digit noise)
    let whole = if digits.is_empty() { "0" } else { &digits };
    let Ok(mut value) = format!("{whole}.{}e{}", frac.unwrap_or("0"), if percent { "-2" } else { "0" }).parse::<f64>() else {
        return Figure::Text;
    };
    if negative {
        value = -value;
    }
    // shown as the PDF shows it: its grouping, its decimal places, its percent sign, its brackets
    let mut shown = String::from(if grouped { "#,##0" } else { "0" });
    if places > 0 {
        shown.push('.');
        shown.push_str(&"0".repeat(places));
    }
    if percent {
        shown.push('%');
    }
    if bracketed {
        shown = format!("{shown};({shown})");
    } else if t.starts_with('+') {
        // a sign the PDF prints on a positive figure is shown
        shown = format!("+{shown};-{shown};{shown}");
    }
    let shown = if shown == "0" { String::new() } else { shown };
    Figure::Number(value, shown)
}

/// The decimal separator the document's own figures show: the one every figure that can only be read one way shows (`None` when
/// none does, or they show both).
fn document_decimal(cells: &[&str]) -> Option<char> {
    // only a figure read as one with it ("1.1.1", an item's number, and "12.05.2026", a date, show nothing)
    let mut seen = cells.iter().filter_map(|t| figure_core(t).and_then(shows_decimal).filter(|c| matches!(figure(t, Some(*c)), Figure::Number(..))));
    let first = seen.next()?;
    seen.all(|c| c == first).then_some(first)
}

/// A cell's look: its number format, font, fill, border and alignment.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct Look {
    format: String,
    /// The type size in half points (Excel's font sizes go by halves): the PDF's, so the text fits the PDF's column widths.
    half_points: u32,
    bold: bool,
    italic: bool,
    color: Option<[u8; 3]>,
    fill: Option<[u8; 3]>,
    border: bool,
    align: u8,
    wrap: bool,
}

/// The workbook's cell looks, each written once in styles.xml.
#[derive(Default)]
struct Looks {
    all: Vec<Look>,
    index: HashMap<Look, usize>,
}

impl Looks {
    /// The looks with Excel's Normal first (look 0; a workbook's styles hold it even when no cell is written).
    fn new() -> Self {
        let mut looks = Looks::default();
        let normal = Look {
            format: String::new(),
            half_points: 22,
            bold: false,
            italic: false,
            color: None,
            fill: None,
            border: false,
            align: 0,
            wrap: false,
        };
        looks.index.insert(normal.clone(), 0);
        looks.all.push(normal);
        looks
    }

    fn of(&mut self, look: Look) -> usize {
        if let Some(i) = self.index.get(&look) {
            return *i;
        }
        self.all.push(look.clone());
        self.index.insert(look, self.all.len() - 1);
        self.all.len() - 1
    }

    fn xml(&self, font: &str) -> String {
        let mut formats: Vec<&str> = Vec::new();
        let mut fonts: Vec<(u32, bool, bool, Option<[u8; 3]>)> = vec![(22, false, false, None)];
        let mut fills: Vec<Option<[u8; 3]>> = vec![None, None];
        let mut xfs = String::new();
        for l in &self.all {
            let fmt = if l.format.is_empty() {
                0
            } else {
                163 + formats.iter().position(|f| *f == l.format).unwrap_or_else(|| {
                    formats.push(&l.format);
                    formats.len() - 1
                }) + 1
            };
            let font = (l.half_points, l.bold, l.italic, l.color);
            let font_id = fonts.iter().position(|f| *f == font).unwrap_or_else(|| {
                fonts.push(font);
                fonts.len() - 1
            });
            let fill_id = match l.fill {
                None => 0,
                Some(c) => fills.iter().skip(2).position(|f| *f == Some(c)).map(|i| i + 2).unwrap_or_else(|| {
                    fills.push(Some(c));
                    fills.len() - 1
                }),
            };
            let horizontal = match l.align {
                1 => " horizontal=\"center\"",
                2 => " horizontal=\"right\"",
                _ => "",
            };
            let wrap = if l.wrap { " vertical=\"top\" wrapText=\"1\"" } else { "" };
            let aligned = !(horizontal.is_empty() && wrap.is_empty());
            xfs.push_str(&format!(
                "<xf numFmtId=\"{fmt}\" fontId=\"{font_id}\" fillId=\"{fill_id}\" borderId=\"{}\" xfId=\"0\"{}{}{}{}{}>",
                u8::from(l.border),
                if fmt > 0 { " applyNumberFormat=\"1\"" } else { "" },
                if font_id > 0 { " applyFont=\"1\"" } else { "" },
                if fill_id > 0 { " applyFill=\"1\"" } else { "" },
                if l.border { " applyBorder=\"1\"" } else { "" },
                if aligned { " applyAlignment=\"1\"" } else { "" },
            ));
            if aligned {
                xfs.push_str(&format!("<alignment{horizontal}{wrap}/>"));
            }
            xfs.push_str("</xf>");
        }
        let mut s = String::from(
            "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n<styleSheet xmlns=\"http://schemas.openxmlformats.org/spreadsheetml/2006/main\">",
        );
        if !formats.is_empty() {
            s.push_str(&format!("<numFmts count=\"{}\">", formats.len()));
            for (i, f) in formats.iter().enumerate() {
                s.push_str(&format!("<numFmt numFmtId=\"{}\" formatCode=\"{}\"/>", 164 + i, esc(f)));
            }
            s.push_str("</numFmts>");
        }
        s.push_str(&format!("<fonts count=\"{}\">", fonts.len()));
        for (half_points, bold, italic, color) in &fonts {
            s.push_str("<font>");
            if *bold {
                s.push_str("<b/>");
            }
            if *italic {
                s.push_str("<i/>");
            }
            s.push_str(&format!("<sz val=\"{}\"/>", f64::from(*half_points) / 2.0));
            if let Some([r, g, b]) = color {
                s.push_str(&format!("<color rgb=\"FF{r:02X}{g:02X}{b:02X}\"/>"));
            }
            // WHIQ (item 79.6): the PDF's body typeface; Excel's own (Calibri) when the PDF names none
            if font.is_empty() {
                s.push_str("<name val=\"Calibri\"/><family val=\"2\"/></font>");
            } else {
                s.push_str(&format!("<name val=\"{}\"/></font>", esc(font)));
            }
        }
        s.push_str("</fonts>");
        s.push_str(&format!(
            "<fills count=\"{}\"><fill><patternFill patternType=\"none\"/></fill><fill><patternFill patternType=\"gray125\"/></fill>",
            fills.len()
        ));
        for [r, g, b] in fills.iter().skip(2).flatten() {
            s.push_str(&format!(
                "<fill><patternFill patternType=\"solid\"><fgColor rgb=\"FF{r:02X}{g:02X}{b:02X}\"/><bgColor indexed=\"64\"/></patternFill></fill>"
            ));
        }
        s.push_str("</fills>");
        let thin = |side: &str| format!("<{side} style=\"thin\"><color auto=\"1\"/></{side}>");
        s.push_str(&format!(
            "<borders count=\"2\"><border><left/><right/><top/><bottom/><diagonal/></border><border>{}{}{}{}<diagonal/></border></borders>",
            thin("left"),
            thin("right"),
            thin("top"),
            thin("bottom")
        ));
        s.push_str("<cellStyleXfs count=\"1\"><xf numFmtId=\"0\" fontId=\"0\" fillId=\"0\" borderId=\"0\"/></cellStyleXfs>");
        s.push_str(&format!("<cellXfs count=\"{}\">{xfs}</cellXfs>", self.all.len()));
        s.push_str("<cellStyles count=\"1\"><cellStyle name=\"Normal\" xfId=\"0\" builtinId=\"0\"/></cellStyles></styleSheet>");
        s
    }
}

/// One cell of a worksheet: its text or number and its look.
enum Value {
    Text(String),
    Number(f64),
}

/// A worksheet as it is filled: its rows (each a list of (column, value, look)), merged ranges and column widths (points).
struct Sheet {
    name: String,
    rows: Vec<Vec<(usize, Value, usize)>>,
    merges: Vec<(usize, usize, usize)>, // (row, first column, last column)
    widths: Vec<f64>,
}

impl Sheet {
    fn new(name: String) -> Self {
        Sheet { name, rows: Vec::new(), merges: Vec::new(), widths: Vec::new() }
    }
}

/// The workbook being built: its sheets, looks, the decimal separator, and what the answer says.
struct Builder {
    sheets: Vec<Sheet>,
    looks: Looks,
    decimal: Option<char>,
    report: Workbook,
}

/// The sheet being written: the last one opened, or a first "Sheet1" when none is (the builder always opens one before writing;
/// this keeps that true without a panic, which the crate's lints forbid).
fn open_sheet(sheets: &mut Vec<Sheet>) -> &mut Sheet {
    if sheets.is_empty() {
        sheets.push(Sheet::new("Sheet1".into()));
    }
    let last = sheets.len() - 1;
    &mut sheets[last]
}

impl Builder {
    /// A text: a row of its own in the first column; a text longer than a cell goes on in the rows below.
    fn text_rows(&mut self, text: &str, look: Look) {
        let style = self.looks.of(look);
        let sheet = open_sheet(&mut self.sheets);
        let chars: Vec<char> = text.chars().collect();
        if chars.len() > CELL_CHARS {
            self.report.long_cells += 1;
        }
        for part in chars.chunks(CELL_CHARS) {
            sheet.rows.push(vec![(0, Value::Text(part.iter().collect()), style)]);
        }
    }

    /// A table: a row of cells for each of its rows, a cell spanning columns merged across them.
    fn table(&mut self, t: &Table) {
        let widths: Vec<f64> = (0..t.cols.len()).map(|i| t.cols.get(i + 1).copied().unwrap_or(t.rect[2]) - t.cols[i]).collect();
        let sheet = open_sheet(&mut self.sheets);
        for (i, w) in widths.iter().enumerate() {
            match sheet.widths.get_mut(i) {
                Some(have) => *have = have.max(*w),
                None => sheet.widths.push(*w),
            }
        }
        for row in &t.rows {
            let mut cells = Vec::new();
            let mut col = 0usize;
            let mut longest = 1usize;
            for c in row {
                let (value, format) = self.value_of(c);
                let look = Look {
                    format,
                    half_points: half_points(c.size),
                    bold: c.bold,
                    italic: c.italic,
                    color: crate::as_docx::hex(c.color).map(|_| rgb8(c.color)),
                    fill: c.fill.map(rgb8),
                    border: t.ruled,
                    align: match c.align {
                        Align::Left => 0,
                        Align::Center => 1,
                        Align::Right => 2,
                    },
                    wrap: true,
                };
                let style = self.looks.of(look);
                if let Value::Text(s) = &value {
                    longest = longest.max(s.chars().count().div_ceil(CELL_CHARS));
                }
                cells.push((col, value, style, c.span.max(1)));
                col += c.span.max(1);
            }
            // a row with fewer cells than the table has columns: the rest are empty cells, bordered as the table's
            if col < t.cols.len() {
                let style = self.looks.of(Look {
                    format: String::new(),
                    half_points: t.rows.iter().flatten().map(|c| half_points(c.size)).min().unwrap_or(22),
                    bold: false,
                    italic: false,
                    color: None,
                    fill: None,
                    border: t.ruled,
                    align: 0,
                    wrap: true,
                });
                cells.extend((col..t.cols.len()).map(|c| (c, Value::Text(String::new()), style, 1)));
            }
            // a cell longer than a cell holds goes on in the rows below, in its column
            if longest > 1 {
                self.report.long_cells += cells.iter().filter(|c| matches!(&c.1, Value::Text(s) if s.chars().count() > CELL_CHARS)).count();
            }
            let sheet = open_sheet(&mut self.sheets);
            let first = sheet.rows.len();
            for k in 0..longest {
                let mut out = Vec::new();
                for (col, value, style, span) in &cells {
                    let v = match value {
                        Value::Number(n) if k == 0 => Value::Number(*n),
                        Value::Number(_) => continue,
                        Value::Text(s) => {
                            let part: String = s.chars().skip(k * CELL_CHARS).take(CELL_CHARS).collect();
                            if part.is_empty() && k > 0 {
                                continue;
                            }
                            Value::Text(part)
                        }
                    };
                    out.push((*col, v, *style));
                    if *span > 1 && k == 0 {
                        sheet.merges.push((first, *col, col + span - 1));
                        // every cell of a merged range carries its look: Excel draws the range's borders and fill from them all
                        out.extend((col + 1..col + span).map(|c| (c, Value::Text(String::new()), *style)));
                    }
                }
                sheet.rows.push(out);
            }
        }
    }

    /// A table cell's value: a number when its text is a figure of the document, its text otherwise; and the number's format.
    fn value_of(&mut self, c: &Cell) -> (Value, String) {
        match figure(&c.text, self.decimal) {
            Figure::Number(n, format) => {
                self.report.numbers += 1;
                (Value::Number(n), format)
            }
            Figure::Either => {
                self.report.ambiguous += 1;
                self.report.ambiguous_first.get_or_insert_with(|| c.text.trim().to_string());
                (Value::Text(c.text.clone()), String::new())
            }
            Figure::Long => {
                self.report.long_figures += 1;
                (Value::Text(c.text.clone()), String::new())
            }
            Figure::Text => (Value::Text(c.text.clone()), String::new()),
        }
    }

    /// `items` into the open sheet: paragraphs a row each in the first column, tables as tables; pictures are not in a workbook.
    fn items(&mut self, items: &[Item<'_>]) {
        for it in items {
            match it {
                Item::Para(runs, lvl) => {
                    let text = runs.iter().map(|r| r.text.as_str()).collect::<String>();
                    let text = text.trim();
                    if text.is_empty() {
                        continue;
                    }
                    let first = runs[0].block;
                    let look = Look {
                        format: String::new(),
                        half_points: half_points(first.size),
                        bold: *lvl > 0 || runs.iter().all(|r| r.block.bold),
                        italic: runs.iter().all(|r| r.block.italic),
                        color: crate::as_docx::hex(first.color).map(|_| rgb8(first.color)),
                        fill: None,
                        border: false,
                        align: 0,
                        wrap: false,
                    };
                    self.text_rows(text, look);
                }
                Item::Table(t) => self.table(t),
                Item::Img(_) | Item::PageBreak => {}
            }
        }
    }
}

/// A type size (points) in Excel's half points; a cell with no type size of its own (0, NaN) keeps the Normal look's 11.
fn half_points(size: f64) -> u32 {
    if size.is_finite() && size >= 1.0 { (size * 2.0).round() as u32 } else { 22 }
}

/// The texts of the tables' cells among `items`.
fn cell_texts<'a>(items: &'a [Item<'a>]) -> Vec<&'a str> {
    items
        .iter()
        .flat_map(|it| match it {
            Item::Table(t) => t.rows.iter().flatten().map(|c| c.text.as_str()).collect::<Vec<_>>(),
            _ => Vec::new(),
        })
        .collect()
}

/// `pages` as an Excel workbook laid out by `sheets`; `decimal` the decimal separator its figures are read with (`None`: the one
/// the document's own figures show).
pub fn xlsx(pages: &[Page], sheets: Sheets, decimal: Option<char>, title: &str) -> Workbook {
    // the items page by page (a sheet for each page), or once for the whole document (a table a page break cut is one table)
    let (whole, per_page): (Vec<Item<'_>>, Vec<(usize, Vec<Item<'_>>)>) = if sheets == Sheets::Page {
        (Vec::new(), pages.iter().map(|p| p.number).zip(page_items(pages)).collect())
    } else {
        (items(pages), Vec::new())
    };
    let decimal = decimal.or_else(|| {
        let mut texts = cell_texts(&whole);
        texts.extend(per_page.iter().flat_map(|(_, its)| cell_texts(its)));
        document_decimal(&texts)
    });
    let mut b = Builder { sheets: Vec::new(), looks: Looks::new(), decimal, report: Workbook { decimal, ..Workbook::default() } };
    match sheets {
        Sheets::Table => {
            let mut n = 0;
            for it in &whole {
                match it {
                    Item::Table(t) => {
                        n += 1;
                        b.sheets.push(Sheet::new(format!("Table {n}")));
                        b.table(t);
                    }
                    Item::Para(runs, _) if runs.iter().any(|r| !r.text.trim().is_empty()) => b.report.text_left_out += 1,
                    _ => {}
                }
            }
        }
        Sheets::Page => {
            for (number, items) in &per_page {
                b.sheets.push(Sheet::new(format!("Page {}", number + 1)));
                b.items(items);
            }
        }
        Sheets::Document => {
            b.sheets.push(Sheet::new("Sheet1".into()));
            b.items(&whole);
        }
    }
    let mut report = b.report;
    // the figures of the pages whose text is a scan's OCR layer, counted on each such page laid out alone (its tables as the
    // workbook holds them)
    for p in pages.iter().filter(|p| p.ocr_layer) {
        for items in &page_items(std::slice::from_ref(p)) {
            for text in cell_texts(items) {
                match figure(text, decimal) {
                    Figure::Number(..) => report.ocr_numbers += 1,
                    Figure::Either => report.ocr_ambiguous += 1,
                    _ => {}
                }
            }
        }
    }
    if b.sheets.is_empty() {
        return report;
    }
    // a worksheet longer than Excel's rows goes on in another
    let (mut sheets_out, continued) = split_long(b.sheets, SHEET_ROWS);
    // each worksheet's name its own (a page asked for twice, a worksheet continued): Excel refuses a workbook with two of one name
    let mut used: std::collections::HashSet<String> = std::collections::HashSet::new();
    for s in &mut sheets_out {
        let base = s.name.clone();
        let mut k = 1;
        while !used.insert(s.name.clone()) {
            k += 1;
            s.name = format!("{base} ({k})");
        }
    }
    report.sheets = sheets_out.iter().map(|s| s.name.clone()).collect();
    report.continued = continued.iter().map(|&(at, parts)| (report.sheets[at].clone(), report.sheets[at + 1..at + parts].to_vec())).collect();
    report.bytes = package(&sheets_out, &b.looks, title, &crate::layout::body_font(pages));
    report
}

/// The worksheets with each one longer than `limit` rows split into worksheets of `limit` rows, named "… (2)", "… (3)" …; and, for
/// each one split, where its first part is and how many parts it has.
fn split_long(sheets: Vec<Sheet>, limit: usize) -> (Vec<Sheet>, Vec<(usize, usize)>) {
    let mut out: Vec<Sheet> = Vec::new();
    let mut continued = Vec::new();
    for mut sheet in sheets {
        let base = sheet.name.clone();
        let first = out.len();
        let mut part = 1;
        while sheet.rows.len() > limit {
            let rest = sheet.rows.split_off(limit);
            let (keep, moved): (Vec<_>, Vec<_>) = sheet.merges.into_iter().partition(|m| m.0 < limit);
            part += 1;
            let next = Sheet {
                name: format!("{base} ({part})"),
                rows: rest,
                merges: moved.into_iter().map(|(r, a, z)| (r - limit, a, z)).collect(),
                widths: sheet.widths.clone(),
            };
            sheet.merges = keep;
            out.push(sheet);
            sheet = next;
        }
        out.push(sheet);
        if part > 1 {
            continued.push((first, part));
        }
    }
    (out, continued)
}

/// Excel's name of column `c` (0-based): A … Z, AA ….
fn column(c: usize) -> String {
    let mut n = c + 1;
    let mut s = Vec::new();
    while n > 0 {
        let r = (n - 1) % 26;
        s.push(b'A' + r as u8);
        n = (n - 1) / 26;
    }
    s.reverse();
    String::from_utf8(s).unwrap_or_default()
}

fn sheet_xml(s: &Sheet) -> String {
    let mut x = String::from(
        "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n<worksheet xmlns=\"http://schemas.openxmlformats.org/spreadsheetml/2006/main\" xmlns:r=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships\">",
    );
    // column widths as the PDF's: points to Excel's width (characters of 7 pixels at 96 pixels an inch)
    let widths: Vec<String> = s
        .widths
        .iter()
        .enumerate()
        .filter(|(_, w)| **w > 0.0)
        .map(|(i, w)| format!("<col min=\"{}\" max=\"{}\" width=\"{:.2}\" customWidth=\"1\"/>", i + 1, i + 1, w * 96.0 / 72.0 / 7.0))
        .collect();
    if !widths.is_empty() {
        x.push_str(&format!("<cols>{}</cols>", widths.concat()));
    }
    x.push_str("<sheetData>");
    for (r, row) in s.rows.iter().enumerate() {
        if row.is_empty() {
            continue;
        }
        x.push_str(&format!("<row r=\"{}\">", r + 1));
        for (c, v, style) in row {
            let at = format!("{}{}", column(*c), r + 1);
            let s = if *style > 0 { format!(" s=\"{style}\"") } else { String::new() };
            match v {
                Value::Number(n) => x.push_str(&format!("<c r=\"{at}\"{s}><v>{n}</v></c>")),
                Value::Text(t) if t.is_empty() => x.push_str(&format!("<c r=\"{at}\"{s}/>")),
                Value::Text(t) => x.push_str(&format!("<c r=\"{at}\"{s} t=\"inlineStr\"><is><t xml:space=\"preserve\">{}</t></is></c>", esc(t))),
            }
        }
        x.push_str("</row>");
    }
    x.push_str("</sheetData>");
    if !s.merges.is_empty() {
        x.push_str(&format!("<mergeCells count=\"{}\">", s.merges.len()));
        for (r, a, z) in &s.merges {
            x.push_str(&format!("<mergeCell ref=\"{}{}:{}{}\"/>", column(*a), r + 1, column(*z), r + 1));
        }
        x.push_str("</mergeCells>");
    }
    x.push_str("</worksheet>");
    x
}

fn package(sheets: &[Sheet], looks: &Looks, title: &str, font: &str) -> Vec<u8> {
    let mut types = String::from(
        "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n<Types xmlns=\"http://schemas.openxmlformats.org/package/2006/content-types\">\
<Default Extension=\"rels\" ContentType=\"application/vnd.openxmlformats-package.relationships+xml\"/>\
<Default Extension=\"xml\" ContentType=\"application/xml\"/>\
<Override PartName=\"/xl/workbook.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml\"/>\
<Override PartName=\"/xl/styles.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.spreadsheetml.styles+xml\"/>\
<Override PartName=\"/docProps/core.xml\" ContentType=\"application/vnd.openxmlformats-package.core-properties+xml\"/>",
    );
    let mut book = String::from(
        "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n<workbook xmlns=\"http://schemas.openxmlformats.org/spreadsheetml/2006/main\" xmlns:r=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships\"><sheets>",
    );
    let mut book_rels = String::from(
        "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n<Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\">",
    );
    for (i, s) in sheets.iter().enumerate() {
        let n = i + 1;
        types.push_str(&format!(
            "<Override PartName=\"/xl/worksheets/sheet{n}.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml\"/>"
        ));
        book.push_str(&format!("<sheet name=\"{}\" sheetId=\"{n}\" r:id=\"rId{n}\"/>", esc(&s.name)));
        book_rels.push_str(&format!(
            "<Relationship Id=\"rId{n}\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet\" Target=\"worksheets/sheet{n}.xml\"/>"
        ));
    }
    types.push_str("</Types>");
    book.push_str("</sheets></workbook>");
    book_rels.push_str("<Relationship Id=\"rIdStyles\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/styles\" Target=\"styles.xml\"/></Relationships>");
    let rels = "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n<Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\">\
<Relationship Id=\"rId1\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument\" Target=\"xl/workbook.xml\"/>\
<Relationship Id=\"rId2\" Type=\"http://schemas.openxmlformats.org/package/2006/relationships/metadata/core-properties\" Target=\"docProps/core.xml\"/></Relationships>";
    let core = format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n<cp:coreProperties xmlns:cp=\"http://schemas.openxmlformats.org/package/2006/metadata/core-properties\" xmlns:dc=\"http://purl.org/dc/elements/1.1/\"><dc:title>{}</dc:title></cp:coreProperties>",
        esc(title)
    );
    let mut z = Zip::default();
    z.add("[Content_Types].xml", types.as_bytes(), true);
    z.add("_rels/.rels", rels.as_bytes(), true);
    z.add("docProps/core.xml", core.as_bytes(), true);
    z.add("xl/workbook.xml", book.as_bytes(), true);
    z.add("xl/_rels/workbook.xml.rels", book_rels.as_bytes(), true);
    z.add("xl/styles.xml", looks.xml(font).as_bytes(), true);
    for (i, s) in sheets.iter().enumerate() {
        z.add(&format!("xl/worksheets/sheet{}.xml", i + 1), sheet_xml(s).as_bytes(), true);
    }
    z.finish()
}

#[cfg(test)]
mod figure_tests {
    use super::{Figure, document_decimal, figure};

    fn num(t: &str, d: Option<char>) -> (f64, String) {
        match figure(t, d) {
            Figure::Number(n, f) => (n, f),
            other => panic!("{t:?} with {d:?}: {other:?}"),
        }
    }

    #[test]
    fn a_worksheet_longer_than_excel_holds_goes_on_in_another() {
        use super::{Sheet, Value, split_long};
        let rows = |n: usize| (0..n).map(|i| vec![(0, Value::Number(i as f64), 0)]).collect::<Vec<_>>();
        let long = Sheet { name: "Sheet1".into(), rows: rows(5), merges: vec![(0, 0, 1), (3, 0, 1)], widths: vec![10.0] };
        let short = Sheet { name: "Table 2".into(), rows: rows(2), merges: Vec::new(), widths: Vec::new() };
        let (out, continued) = split_long(vec![long, short], 2);
        let names: Vec<&str> = out.iter().map(|s| s.name.as_str()).collect();
        assert_eq!(names, ["Sheet1", "Sheet1 (2)", "Sheet1 (3)", "Table 2"]);
        assert_eq!(out.iter().map(|s| s.rows.len()).collect::<Vec<_>>(), [2, 2, 1, 2]);
        assert_eq!((out[0].merges.clone(), out[1].merges.clone()), (vec![(0, 0, 1)], vec![(1, 0, 1)]));
        assert_eq!(continued, [(0, 3)]);
        assert!(matches!(out[2].rows[0][0].1, Value::Number(n) if n == 4.0));
    }

    #[test]
    fn figures_are_read_with_the_documents_decimal_separator() {
        assert_eq!(num("1,234.50", None), (1234.5, "#,##0.00".into()));
        assert_eq!(num("1.234,50", None), (1234.5, "#,##0.00".into()));
        assert_eq!(num("1 234,5", None), (1234.5, "#,##0.0".into()));
        assert_eq!(num("104", None), (104.0, String::new()));
        assert_eq!(num("12,5", None), (12.5, "0.0".into()));
        assert_eq!(num("0.125", None), (0.125, "0.000".into()));
        assert_eq!(num("1,234,567", None), (1_234_567.0, "#,##0".into()));
        assert_eq!(num("(1,200.00)", None), (-1200.0, "#,##0.00;(#,##0.00)".into()));
        assert_eq!(num("-3.5", None), (-3.5, "0.0".into()));
        assert_eq!(num("12.5%", None), (0.125, "0.0%".into()));
        // one separator and three digits: either way, until the document says which
        assert_eq!(figure("1,234", None), Figure::Either);
        assert_eq!(num("1,234", Some('.')), (1234.0, "#,##0".into()));
        assert_eq!(num("1,234", Some(',')), (1.234, "0.000".into()));
        // a figure only the other way is no figure of this document
        assert_eq!(figure("12,5", Some('.')), Figure::Text);
        // text: an item code, a date, words, a currency amount, an item's number
        for t in ["007", "2027-05-02", "C.01.1", "Item 4", "€39,830,000", "1,23,4", "", "1.1.1", "12.05.2026"] {
            assert_eq!(figure(t, Some('.')), Figure::Text, "{t}");
        }
        // more digits than Excel keeps: text, counted
        assert_eq!(figure("1234567890123456", Some('.')), Figure::Long);
        // a sign on a positive figure is shown; a percentage is its exact hundredth
        assert_eq!(num("+5", None), (5.0, "+0;-0;0".into()));
        assert_eq!(num("0.07%", None), (0.0007, "0.00%".into()));
        assert_eq!(num("1.1%", None), (0.011, "0.0%".into()));
        // an item's number or a date settles nothing: with them and "12,000" alone, the separator stays unknown
        assert_eq!(document_decimal(&["1.1.1", "1.1.2", "12.05.2026", "12,000", "1,500"]), None);
        assert_eq!(document_decimal(&["1.1.1", "12,000", "4,850.50"]), Some('.'));
        assert_eq!(document_decimal(&["1,234.50", "Item", "12"]), Some('.'));
        assert_eq!(document_decimal(&["1,234", "12"]), None);
        assert_eq!(document_decimal(&["1,234.50", "1.234,50"]), None);
    }
}
