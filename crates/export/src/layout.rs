use std::collections::HashMap;

/// A paragraph of a page.
#[derive(Clone, Debug, PartialEq)]
pub struct Block {
    pub text: String,
    /// [x0, y0, x1, y1] on the displayed page in points (y up).
    pub rect: [f64; 4],
    /// Font size in points.
    pub size: f64,
    pub bold: bool,
    pub italic: bool,
    /// Text fill colour as sRGB components in 0..=1 (black when unknown).
    pub color: [f64; 3],
    /// Counterclockwise baseline angle in user space (degrees).
    pub rotation: f64,
    /// Whether the source had a word space just before (`[0]`) and just after (`[1]`) `text`,
    /// which `text` leaves out. A block that continues this one on its line is a run of the same
    /// paragraph, and these say whether a space separates them (#4158).
    pub space_around: [bool; 2],
    /// WHIQ (item 79.6): the typeface's family as the PDF names it ("Carlito" for "ABCDEF+Carlito-Bold": the subset prefix and
    /// the style dropped); empty when the PDF names none. The writers that set a typeface set this one.
    pub font: String,
    /// WHIQ (item 79.6): the paragraph ends here because its writer broke the line on purpose (the reading found the next line's
    /// first word would have fitted on it): the flowing text never joins the next line to it.
    pub written_break: bool,
    /// WHIQ (point 126): the boxes of its first and its last line, when it holds more than one (`None`: one line, which `rect`
    /// is). A run that goes on along its last line starts where that line ends, not where its widest line does; a paragraph
    /// this one goes on from ends where its first line starts.
    pub end_lines: Option<[[f64; 4]; 2]>,
}

impl Block {
    /// The box of its first line.
    pub(crate) fn first_line(&self) -> [f64; 4] {
        self.end_lines.map_or(self.rect, |l| l[0])
    }

    /// The box of its last line.
    pub(crate) fn last_line(&self) -> [f64; 4] {
        self.end_lines.map_or(self.rect, |l| l[1])
    }
}

/// An image of a page.
#[derive(Clone, Debug, PartialEq)]
pub struct Image {
    /// "png" or "jpg".
    pub ext: &'static str,
    /// Shared: a picture drawn in many places is held once.
    pub bytes: std::sync::Arc<[u8]>,
    pub rect: [f64; 4],
    /// Width and height before rotation, in points.
    pub size: [f64; 2],
    /// Counterclockwise rotation in user space (degrees).
    pub rotation: f64,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Page {
    pub width: f64,
    pub height: f64,
    pub blocks: Vec<Block>,
    pub images: Vec<Image>,
    /// The colour the whole page is painted before its content (a page background), as sRGB
    /// components in 0..=1; `None` for a page with no background of its own.
    pub background: Option<[f64; 3]>,
    /// WHIQ (item 75): the page's words and its straight drawn lines (`[x0, y0, x1, y1]`, y up). A
    /// table drawn with its cell borders is read from them, each word in the cell whose borders
    /// hold it: the text blocks alone join cells that sit side by side ("2 Data Hall 2") and split
    /// a cell whose text wraps or a figure aligned right.
    pub words: Vec<Word>,
    pub rules: Vec<[f64; 4]>,
    /// WHIQ (item 75): the boxes the page fills (`[x0, y0, x1, y1]`, y up) and their colour (sRGB, 0..=1): a drawn table's
    /// cells keep their fill (a header's white text stays on its dark fill).
    pub fills: Vec<([f64; 4], [f64; 3])>,
    /// WHIQ (item 75): the page draws more lines than are read (the measurement geometry's bounds): its tables are read from the
    /// text layout, not from lines that are only partly known.
    pub rules_cut: bool,
    /// WHIQ (item 75): the page's place in its document (0-based): a drawn table's row carried over a page break is matched with
    /// the tables of the pages either side of it.
    pub number: usize,
    /// WHIQ (item 79): the document's own headings on this page, from its outline (bookmarks): each title and its level (1 for a
    /// top-level bookmark). `None` when the document has no outline: its headings are then judged from their type sizes.
    pub headings: Option<Vec<(String, u8)>>,
    /// WHIQ (item 79.6): the page's text is a scan's OCR layer: its figures are OCR's reading.
    pub ocr_layer: bool,
}

/// The export's rule for upright text (as a page's turned text is told apart for the layout): within a tenth of a degree of level.
// AGREED LIMIT (owner, 2026-12-14): 0.1° — text within it of level is upright; text turned further stays out of tables and makes
// the Word export lay its page out as fixed text boxes — why: a line between level text and text turned on purpose (a watermark,
// a stamp); the platform straightens every scan it reads before its words are laid out (item 79.10), so the rule meets turned
// text and text layers other tools wrote slightly tilted — arbitrary by agreement ("keep 0.1° and mark it agreed").
pub(crate) fn upright(rotation: f64) -> bool {
    rotation.abs() <= 0.1
}

/// WHIQ (item 75): a word of a page and its box, for a table read from its drawn cell borders.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Word {
    pub text: String,
    /// [x0, y0, x1, y1] on the displayed page in points (y up).
    pub rect: [f64; 4],
    pub size: f64,
    pub bold: bool,
    pub italic: bool,
    /// Text fill colour as sRGB components in 0..=1.
    pub color: [f64; 3],
    /// The text line it comes from (a cell's text that runs past the table's edge stays with its line's cell).
    pub line: usize,
    /// Counterclockwise baseline angle in degrees, as [`Block::rotation`]: a turned word (a watermark, a stamp) is not a cell's.
    pub rotation: f64,
    /// An OCR layer's word (invisible text over a scan): its box is what recognition found, taller than its letters, and two
    /// cells' text set close either side of a thin border can come as one word.
    pub ocr: bool,
    /// For an OCR word, each letter's advance in Helvetica (the standard metrics; Arial shares them), to part a word read
    /// across a border where the border is; empty when a letter is not one the standard fonts measure.
    pub widths: Vec<f64>,
}

/// One cell of a detected table. `span` is how many grid columns the cell covers (a header
/// row that stretches over sub-columns).
#[derive(Clone, Debug, PartialEq)]
pub struct Cell {
    pub text: String,
    pub size: f64,
    pub bold: bool,
    pub italic: bool,
    /// Text fill colour as sRGB components in 0..=1.
    pub color: [f64; 3],
    pub span: usize,
    /// WHIQ (item 75): the cell's fill (sRGB, 0..=1), for a table read from its drawn borders; `None` for none (or white).
    pub fill: Option<[f64; 3]>,
    /// WHIQ (item 79): how its text sits across the cell (a table read from its drawn borders; left otherwise).
    pub align: Align,
}

/// WHIQ (item 79): a cell's text set to its left, across its middle or to its right.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Align {
    #[default]
    Left,
    Center,
    Right,
}

/// A table detected from the page's text layout: rows of cells, and the left edge of each
/// grid column (user space, y up) so the writers can size the columns.
#[derive(Clone, Debug, PartialEq)]
pub struct Table {
    pub rect: [f64; 4],
    pub cols: Vec<f64>,
    pub rows: Vec<Vec<Cell>>,
    /// WHIQ (item 75): read from its drawn cell borders (the writers give it borders; a table read from the text layout has none).
    pub ruled: bool,
    /// WHIQ (item 79): how many of its rows, from the top, repeat at the top of each page it runs onto in Word (Word's repeat
    /// header rows): down to the header the PDF repeated on its pages (kept once); 0 when it repeats none.
    pub header_rows: usize,
}

/// What goes into the output, in order.
pub(crate) enum Item<'a> {
    /// A paragraph's runs (at least one) and its heading level.
    Para(Vec<Run<'a>>, u8),
    /// Owned: tables are detected per page inside [`items`], so they cannot borrow.
    Table(Table),
    Img(&'a Image),
    PageBreak,
}

#[cfg(test)]
thread_local! {
    /// Entries read to find a font size's or a colour's slot, for the tests that keep it constant.
    pub(crate) static LOOKUP_STEPS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Counts `n` entries read by a lookup (tests only).
#[inline]
pub(crate) fn count_lookup_steps(_n: usize) {
    #[cfg(test)]
    LOOKUP_STEPS.with(|c| c.set(c.get().saturating_add(_n)));
}

/// WHIQ (item 79.6): the typeface family most of the pages' text is set in (by characters; the first seen of equals), the body
/// text's; empty when no block names one.
pub(crate) fn body_font(pages: &[Page]) -> String {
    let mut by: Vec<(&str, usize)> = Vec::new();
    for b in pages.iter().flat_map(|p| &p.blocks).filter(|b| !b.font.is_empty()) {
        match by.iter_mut().find(|e| e.0 == b.font) {
            Some(e) => e.1 = e.1.saturating_add(b.text.len()),
            None => by.push((&b.font, b.text.len())),
        }
    }
    let most = by.iter().map(|e| e.1).max().unwrap_or(0);
    by.into_iter().find(|e| e.1 == most).map(|e| e.0.to_string()).unwrap_or_default()
}

/// The body text size: the size most of the document's characters are set in.
pub(crate) fn body_size(pages: &[Page]) -> f64 {
    // Sizes in first-seen order (which breaks ties), and where each one is in it.
    let mut by: Vec<(i64, usize)> = Vec::new();
    let mut slot: HashMap<i64, usize> = HashMap::new();
    for b in pages.iter().flat_map(|p| &p.blocks) {
        let k = (b.size * 2.0).round() as i64;
        count_lookup_steps(1);
        let i = *slot.entry(k).or_insert_with(|| {
            by.push((k, 0));
            by.len() - 1
        });
        if let Some(e) = by.get_mut(i) {
            e.1 = e.1.saturating_add(b.text.len());
        }
    }
    by.into_iter().max_by_key(|e| e.1).map_or(11.0, |e| e.0 as f64 / 2.0)
}

/// Heading level for a block: 1 for ≥ 1.6× the body size, 2 for ≥ 1.25×, 0 for body text.
fn level(b: &Block, body: f64) -> u8 {
    let short = b.text.len() < 200;
    if short && b.size >= body * 1.6 {
        1
    } else if short && (b.size >= body * 1.25 || (b.bold && b.size >= body && b.text.len() < 80 && !b.text.ends_with('.'))) {
        2
    } else {
        0
    }
}

/// How far two cell left edges may drift (points) and still be the same grid column.
// AGREED LIMIT (owner, 2026-11-28): COL_TOL = 4.0 pt; INLINE_GAP = 0.5; CONTINUATION_PROBE = 64; WORD_GAP = 0.12; MIN_GUTTER = 4.0; MAX_CUT_DEPTH = 48 — reading order and table/column detection — why: item 26 rule 5, "Timers, memory, and safety - agreed" — arbitrary by agreement. [D2]
pub const COL_TOL: f64 = 4.0;

/// More grid columns than this isn't a table. It is Word's limit: a .docx whose table has 64 or
/// more columns doesn't open. It also bounds a table's size: every row is materialized to all
/// its columns, so a hostile page laid out as a staircase of blocks would otherwise make
/// (blocks / 2)² cells.
// AGREED LIMIT (owner, 2026-11-28): MAX_COLS: usize = 63; (ncols >= 3 || (ncols == 2 && run.len() >= 3)) && ncols <= MAX_COLS — export_markdown's Markdown makes a pipe table only of 3+ columns (or 2 columns of 3+ rows) and at most 63 columns; wider grids (a BOQ with many columns) come as plain lines; said in the answer's warnings when it is hit — why: item 26 rule 5, "Timers, memory, and safety - agreed" — arbitrary by agreement. [D1]
pub(crate) const MAX_COLS: usize = 63;

/// Two blocks in a row this close (as a fraction of their font size) are one line of running
/// text that changed font or colour, such as a link inside a sentence, not two table cells.
const INLINE_GAP: f64 = 0.5;

/// How many blocks ending near a block's start are looked at to find the one it continues; a
/// page laid out so that many end at the same place stays quick.
const CONTINUATION_PROBE: usize = 64;

/// How far (as a fraction of the font size) the block before may end past where a block starts
/// and still be the one it continues: a slanted italic's box leans into the next word by about a
/// quarter of its size.
const OVERHANG: f64 = 0.3;

/// [`OVERHANG`] in points for a block of `size`: at least a point (rounding), at most six.
fn overhang(size: f64) -> f64 {
    if size.is_finite() { (OVERHANG * size).clamp(1.0, 6.0) } else { 1.0 }
}

/// Per block, whether it continues another on the same line: it starts where that one ends (up to
/// [`INLINE_GAP`] later, or up to [`overhang`] earlier, as a slanted italic leans into the word
/// after it), so it is the same line of text running on (a link inside a sentence, a
/// superscript), not a cell of its own.
fn continuations(blocks: &[Block]) -> Vec<bool> {
    continued_from(blocks).into_iter().map(|from| from.is_some()).collect()
}

/// Per block, the block it continues on the same line (see [`continuations`]): of those it could
/// continue, the one that ends nearest to where it starts. A list item's text continues its
/// bullet, a tab stop before it (`flow::bullet_items`).
fn continued_from(blocks: &[Block]) -> Vec<Option<usize>> {
    // WHIQ (point 126): a paragraph of several lines is gone on from along its last line, where that line ends, and goes on from
    // another along its first line (Word drew "NCA-AT-TR-002." as five text objects after the paragraph's last line)
    let mut by_end: Vec<(f64, usize)> = blocks.iter().enumerate().map(|(i, b)| (b.last_line()[2], i)).collect();
    by_end.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut from: Vec<Option<usize>> = blocks
        .iter()
        .enumerate()
        .map(|(bi, b)| {
            let line = b.first_line();
            let k = by_end.partition_point(|(end, _)| *end < line[0] - INLINE_GAP * b.size);
            by_end
                .get(k..)
                .unwrap_or_default()
                .iter()
                .take_while(|(end, _)| *end <= line[0] + overhang(b.size))
                .take(CONTINUATION_PROBE)
                .filter_map(|(_, ai)| blocks.get(*ai).filter(|_| *ai != bi).map(|a| (*ai, a.last_line())))
                .filter(|(_, a)| a[3].min(line[3]) - a[1].max(line[1]) > 0.5 * (a[3] - a[1]).min(line[3] - line[1]))
                .min_by(|(_, a), (_, c)| (a[2] - line[0]).abs().total_cmp(&(c[2] - line[0]).abs()))
                .map(|(ai, _)| ai)
        })
        .collect();
    for (bullet, text) in super::flow::bullet_items(blocks) {
        // A right-to-left item's text is left of its bullet: the bullet runs on from it.
        let (later, earlier) = match (blocks.get(bullet), blocks.get(text)) {
            (Some(b), Some(t)) if t.rect[0] < b.rect[0] => (bullet, text),
            _ => (text, bullet),
        };
        if let Some(slot @ None) = from.get_mut(later) {
            *slot = Some(earlier);
        }
    }
    from
}

/// A gap between two runs wider than this (as a fraction of the font size) is a word space the
/// text left out. It is the gap the reading-block grouping uses for the same purpose.
const WORD_GAP: f64 = 0.12;

/// One run of a paragraph: a block, and the text it contributes (its own, plus the word space
/// before the next run when the source had one there or the page shows a gap, but the text has
/// none).
pub(crate) struct Run<'a> {
    pub(crate) block: &'a Block,
    pub(crate) text: String,
}

/// A page's paragraphs, each a list of runs from left to right along its line. A block that
/// continues another on the same line ([`continued_from`]: an italic case name, a link, a
/// superscript) is a run in its own style inside that block's paragraph, not a paragraph of its
/// own (#4158). Blocks marked in `skip` (table cells, a slide title) are left out and join
/// nothing. Paragraphs come in the order of their first runs in `blocks`.
pub(crate) fn paragraphs<'a>(blocks: &'a [Block], skip: &[bool]) -> Vec<Vec<Run<'a>>> {
    let skipped = |i: usize| skip.get(i).copied().unwrap_or(false);
    let from = continued_from(blocks);
    // Left to right, by where each block's first line starts. A block joins only one that starts strictly further left (in
    // `total_cmp`'s order, NaN included), so that one is visited first and has its paragraph already, and the
    // links cannot form a cycle.
    let mut order: Vec<(f64, usize)> = blocks.iter().enumerate().filter(|(i, _)| !skipped(*i)).map(|(i, b)| (b.first_line()[0], i)).collect();
    order.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
    // Each block's paragraph, named by its first block, and each paragraph's blocks in order.
    let mut head: Vec<usize> = (0..blocks.len()).collect();
    let mut members: Vec<Vec<usize>> = vec![Vec::new(); blocks.len()];
    for &(x0, bi) in &order {
        let Some(b) = blocks.get(bi) else { continue };
        let joined = from
            .get(bi)
            .copied()
            .flatten()
            .filter(|ai| !skipped(*ai))
            .filter(|ai| blocks.get(*ai).is_some_and(|a| a.first_line()[0].total_cmp(&x0).is_lt() && (a.rotation - b.rotation).abs() <= 0.1))
            .and_then(|ai| head.get(ai).copied());
        let h = joined.unwrap_or(bi);
        if let Some(slot) = head.get_mut(bi) {
            *slot = h;
        }
        if let Some(m) = members.get_mut(h) {
            m.push(bi);
        }
    }
    members
        .into_iter()
        .filter(|m| !m.is_empty())
        .map(|mut m| {
            // A right-to-left line reads from its right end: its runs, each already in typing
            // order, go right to left (WHIQ item 30: an Arabic line split at a style change or a
            // ligature came out in pieces reversed).
            let rtl = reads_right_to_left(m.iter().filter_map(|bi| blocks.get(*bi)).map(|b| b.text.as_str()));
            if rtl {
                m.reverse();
            }
            // A block's word-space flags are for its text's own ends, and a right-to-left text
            // starts at its right end.
            let left_end = |x: &Block| if reads_right_to_left([x.text.as_str()]) { x.space_around[1] } else { x.space_around[0] };
            let right_end = |x: &Block| if reads_right_to_left([x.text.as_str()]) { x.space_around[0] } else { x.space_around[1] };
            let mut runs: Vec<Run<'a>> = Vec::with_capacity(m.len());
            for b in m.into_iter().filter_map(|bi| blocks.get(bi)) {
                let gap = if rtl {
                    runs.last().map_or(0.0, |prev| prev.block.rect[0] - b.rect[2])
                } else {
                    runs.last().map_or(0.0, |prev| b.first_line()[0] - prev.block.last_line()[2])
                };
                if let Some(prev) = runs.last_mut()
                    && !prev.text.ends_with(char::is_whitespace)
                    && !b.text.starts_with(char::is_whitespace)
                    && (if rtl { left_end(prev.block) || right_end(b) } else { right_end(prev.block) || left_end(b) } || gap > b.size * WORD_GAP)
                {
                    prev.text.push(' ');
                }
                runs.push(Run { block: b, text: b.text.clone() });
            }
            // A bracket drawn in a right-to-left run that the producer mapped to the character it
            // stands for reads turned the other way once the line is read in typing order: when
            // the paragraph's brackets pair only turned, turn them (as one line's reading does).
            if rtl {
                let mirror = |c: char| match c {
                    '(' => ')',
                    ')' => '(',
                    '[' => ']',
                    ']' => '[',
                    '{' => '}',
                    '}' => '{',
                    c => c,
                };
                let paired = |t: &str| {
                    let mut open = Vec::new();
                    for c in t.chars() {
                        match c {
                            '(' | '[' | '{' => open.push(c),
                            ')' | ']' | '}' if open.pop() != Some(mirror(c)) => return false,
                            _ => {}
                        }
                    }
                    open.is_empty()
                };
                let all: String = runs.iter().map(|r| r.text.as_str()).collect();
                let turned: String = all.chars().map(mirror).collect();
                if !paired(&all) && paired(&turned) {
                    for r in &mut runs {
                        r.text = r.text.chars().map(mirror).collect();
                    }
                }
            }
            runs
        })
        .collect()
}

/// A letter of a right-to-left script: Hebrew, Arabic (with Syriac, Thaana, N'Ko and their
/// presentation forms).
fn right_to_left(c: char) -> bool {
    matches!(c, '\u{0590}'..='\u{08FF}' | '\u{FB1D}'..='\u{FDFF}' | '\u{FE70}'..='\u{FEFF}')
}

/// Whether a line that ends `text` runs on into the next without a space: it ends in a hyphen after a letter or a digit
/// ("on-" "demand" is "on-demand"); a dash after a space ("HIGH -") is a word of its own, and a space follows it.
pub fn hyphen_runs_on(text: &str) -> bool {
    let mut cs = text.chars().rev();
    cs.next() == Some('-') && cs.next().is_some_and(char::is_alphanumeric)
}

/// Whether text reads right to left: more of its letters Arabic or Hebrew than not, as the
/// reading of a row judges it, so an English line that opens with an Arabic name, or an Arabic
/// line that ends in "PDF", keeps its direction.
pub fn reads_right_to_left<'s>(texts: impl IntoIterator<Item = &'s str>) -> bool {
    let (rtl, other) = texts
        .into_iter()
        .flat_map(str::chars)
        .filter(|c| c.is_alphabetic())
        .fold((0usize, 0usize), |(r, o), c| if right_to_left(c) { (r + 1, o) } else { (r, o + 1) });
    rtl > other
}

/// [`paragraphs`] as the flowing writers lay them out, top to bottom: a paragraph that wraps onto
/// the next line is joined to it (`flow::join_wrapped`). `body` is the body text size.
pub(crate) fn flowing_paragraphs<'a>(blocks: &'a [Block], skip: &[bool], body: f64) -> Vec<Vec<Run<'a>>> {
    super::flow::join_wrapped(paragraphs(blocks, skip), |runs| para_level(runs, body))
}

/// A paragraph's heading level: the lowest of its runs', so body text that runs on after a bold
/// lead-in on the same line keeps the paragraph body text. A marker set smaller than the first run
/// (a footnote number, "st" in "1st") does not count, so a heading keeps its footnote marker.
fn para_level(runs: &[Run], body: f64) -> u8 {
    let Some(first) = runs.first() else { return 0 };
    let marker = |r: &Run| r.block.size < first.block.size * 0.9 && r.block.text.trim().chars().count() <= 3;
    runs.iter().filter(|r| !marker(r)).map(|r| level(r.block, body)).min().unwrap_or(0)
}

/// A cell is short: taller blocks are body text (or a multi-column layout), not table cells.
fn is_cell_like(b: &Block) -> bool {
    // WHIQ (point 126.5): a block that shows nothing (a control or zero-width character a writer left, Word's U+0007) is no cell
    (b.rect[3] - b.rect[1]) <= b.size * 5.0
        && b.text
            .chars()
            .any(|c| !c.is_whitespace() && !c.is_control() && !matches!(c, '\u{200B}'..='\u{200F}' | '\u{2060}' | '\u{FEFF}' | '\u{00AD}'))
}

/// Detect tables in a page's blocks from their text layout: columns are left edges shared by
/// several short blocks, rows are blocks whose vertical spans overlap. Returns the tables and,
/// per block, whether a table consumed it (so `items` can drop it from the paragraph flow).
#[cfg(test)]
pub(crate) fn tables(blocks: &[Block]) -> (Vec<Table>, Vec<bool>) {
    tables_in(blocks, &[])
}

/// [`tables`], with the page's plumb lines [x, y0, y1]: a header set across a column whose sides are drawn is that column's.
pub(crate) fn tables_in(blocks: &[Block], plumb: &[[f64; 3]]) -> (Vec<Table>, Vec<bool>) {
    let mut consumed = vec![false; blocks.len()];
    // A list's bullets are not cells: beside their items' text they read as a two-column table.
    let mut bullet = vec![false; blocks.len()];
    for (i, _) in super::flow::bullet_items(blocks) {
        if let Some(b) = bullet.get_mut(i) {
            *b = true;
        }
    }
    let cell_like = |i: usize, b: &Block| is_cell_like(b) && !bullet.get(i).copied().unwrap_or(false);
    // Candidate columns: cluster the left edges of cell-like blocks.
    let mut xs: Vec<(f64, usize)> = blocks.iter().enumerate().filter(|(i, b)| cell_like(*i, b)).map(|(i, b)| (b.rect[0], i)).collect();
    xs.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut cols: Vec<(f64, Vec<usize>)> = Vec::new(); // (left edge, member block indices)
    for (x, i) in xs {
        match cols.last_mut() {
            Some((e, m)) if (x - *e).abs() <= COL_TOL => {
                *e = (*e * m.len() as f64 + x) / (m.len() + 1) as f64;
                m.push(i);
            }
            _ => cols.push((x, vec![i])),
        }
    }
    let mut cols: Vec<(f64, Vec<usize>)> = cols.into_iter().filter(|(_, m)| m.len() >= 2).collect();
    // WHIQ (point 126.5): a column is not only text that starts together. Figures set right (an amount column: 7,800.00 beside
    // 15,000.00) end together and start where their width puts them, and a header set across its column starts where its own
    // width puts it. Only a block that sits in a row beside another column's text is looked at, so a paragraph's last line or a
    // heading on its own never becomes a cell.
    // Only figures (amounts, quantities, rates: the platform's one reading of a figure) are set right in a table's column; prose
    // that ends where a figure ends is never moved by these rules.
    let figure = |i: usize| crate::as_xlsx::figure_core(&blocks[i].text).is_some();
    // A right-set column: two or more of its figures, and at least half of them, end at one place (its end).
    let ends_at = |m: &[usize], x: f64| m.iter().filter(|&&i| figure(i) && (blocks[i].rect[2] - x).abs() <= COL_TOL).count();
    let set_end = |m: &[usize]| -> Option<f64> {
        let m: Vec<usize> = m.iter().copied().filter(|&i| figure(i)).collect();
        let mut rs: Vec<f64> = m.iter().map(|&i| blocks[i].rect[2]).collect();
        rs.sort_by(f64::total_cmp);
        let (mut best, mut at, mut lo) = (1usize, None, 0usize);
        for hi in 0..rs.len() {
            while rs[hi] - rs[lo] > COL_TOL {
                lo += 1;
            }
            if hi + 1 - lo > best {
                best = hi + 1 - lo;
                at = Some(rs[lo]);
            }
        }
        at.filter(|_| 2 * best >= m.len())
    };
    // A right-set column whose figures come in a few widths is a few groups of starts (12.50 and 31.00 at one, 9.75 and 8.20 at
    // another): a group at least half of whose blocks are figures ending where a right-set column ends is part of that column.
    let merge_right_set = |cols: &mut Vec<(f64, Vec<usize>)>| loop {
        let found = (0..cols.len()).find_map(|a| {
            (0..cols.len())
                .filter(|&b| b != a)
                .find(|&b| set_end(&cols[b].1).is_some_and(|x| 2 * ends_at(&cols[a].1, x) >= cols[a].1.len()))
                .map(|b| (a, b))
        });
        let Some((a, b)) = found else { break };
        let moved = std::mem::take(&mut cols[a].1);
        cols[b].0 = cols[b].0.min(cols[a].0);
        cols[b].1.extend(moved);
        cols.remove(a);
    };
    merge_right_set(&mut cols);
    // Whether a block sits in a row beside the text of a column other than `own`: a block of it overlaps this one's height by
    // more than half the smaller (the rule rows are made by). The columns' blocks by their bottom, to find those quickly.
    let mut placed: Vec<(f64, usize, usize)> =
        cols.iter().enumerate().flat_map(|(c, (_, m))| m.iter().map(move |&i| (blocks[i].rect[1], i, c))).collect();
    placed.sort_by(|a, b| a.0.total_cmp(&b.0));
    let tallest = placed.iter().map(|&(_, i, _)| blocks[i].rect[3] - blocks[i].rect[1]).fold(0.0, f64::max);
    // the columns whose text sits in a block's row
    let beside = |i: usize| -> Vec<usize> {
        let b = &blocks[i];
        let lo = placed.partition_point(|p| p.0 < b.rect[1] - tallest);
        let mut cs: Vec<usize> = placed[lo..]
            .iter()
            .take_while(|p| p.0 < b.rect[3])
            .filter(|&&(_, j, _)| {
                let o = &blocks[j];
                j != i && o.rect[3].min(b.rect[3]) - o.rect[1].max(b.rect[1]) > 0.5 * (o.rect[3] - o.rect[1]).min(b.rect[3] - b.rect[1])
            })
            .map(|&(_, _, c)| c)
            .collect();
        cs.sort_unstable();
        cs.dedup();
        cs
    };
    let mut taken = vec![false; blocks.len()];
    for (_, m) in &cols {
        for &i in m {
            taken[i] = true;
        }
    }
    let free: Vec<usize> = blocks.iter().enumerate().filter(|(i, b)| cell_like(*i, b) && !taken[*i] && figure(*i)).map(|(i, _)| i).collect();
    // (1) a figure that ends where a right-set column ends, in a row with a column the column's own blocks sit beside, is in it
    let mut rest = Vec::new();
    for i in free {
        let at: Vec<usize> = (0..cols.len()).filter(|&c| set_end(&cols[c].1).is_some_and(|x| (blocks[i].rect[2] - x).abs() <= COL_TOL)).collect();
        let fits = |c: usize| beside(i).iter().any(|o| *o != c && cols[c].1.iter().any(|&m| beside(m).contains(o)));
        match at.as_slice() {
            [c] if fits(*c) => cols[*c].1.push(i),
            _ => rest.push(i),
        }
    }
    // (2) figures left that end together, every one in a row with one same column (a bill's amounts each beside its item), are a
    // right-set column of their own (its edge their leftmost start)
    rest.sort_by(|a, b| blocks[*a].rect[2].total_cmp(&blocks[*b].rect[2]));
    let mut by_end: Vec<(f64, Vec<usize>)> = Vec::new();
    for i in rest.into_iter().filter(|&i| !beside(i).is_empty()) {
        let x = blocks[i].rect[2];
        match by_end.last_mut() {
            Some((e, m)) if (x - *e).abs() <= COL_TOL => {
                *e = (*e * m.len() as f64 + x) / (m.len() + 1) as f64;
                m.push(i);
            }
            _ => by_end.push((x, vec![i])),
        }
    }
    for (_, m) in by_end {
        let shared = m.first().map(|&f| beside(f)).unwrap_or_default().into_iter().any(|c| m.iter().all(|&i| beside(i).contains(&c)));
        if m.len() >= 2 && shared {
            cols.push((m.iter().map(|&i| blocks[i].rect[0]).fold(f64::INFINITY, f64::min), m));
        }
    }
    merge_right_set(&mut cols);
    cols.sort_by(|a, b| a.0.total_cmp(&b.0));
    if cols.len() < 2 {
        return (Vec::new(), consumed);
    }
    // (3) a block no column took (a header set across its column) that sits wholly between the text of the columns either side of
    // one column, over that column, and between lines drawn on its either side (a ruled column: without the lines a running
    // footer's piece sits in a column's gap as well), is in it: each column's text runs from its leftmost start to the furthest end
    // of its blocks that stay short of the next column. The lines are the evidence, so it need not sit beside another column's text
    // (a header row whose every header is set across).
    let starts: Vec<f64> = cols.iter().map(|(_, m)| m.iter().map(|&i| blocks[i].rect[0]).fold(f64::INFINITY, f64::min)).collect();
    let ends: Vec<f64> = (0..cols.len())
        .map(|c| {
            let next = starts.get(c + 1).copied().unwrap_or(f64::INFINITY);
            cols[c].1.iter().map(|&i| blocks[i].rect[2]).filter(|e| *e <= next + COL_TOL).fold(starts[c], f64::max)
        })
        .collect();
    let mut held = vec![false; blocks.len()];
    for (_, m) in &cols {
        for &i in m {
            held[i] = true;
        }
    }
    let unheld: Vec<usize> =
        if plumb.is_empty() { Vec::new() } else { (0..blocks.len()).filter(|&i| cell_like(i, &blocks[i]) && !held[i]).collect() };
    for i in unheld {
        let b = &blocks[i];
        let inside: Vec<usize> = (0..cols.len())
            .filter(|&c| {
                let after = c.checked_sub(1).map_or(f64::NEG_INFINITY, |p| ends[p]);
                let before = starts.get(c + 1).copied().unwrap_or(f64::INFINITY);
                let y = (b.rect[1] + b.rect[3]) / 2.0;
                let drawn = |lo: f64, hi: f64| plumb.iter().any(|v| v[0] >= lo && v[0] <= hi && v[1] <= y && v[2] >= y);
                // the lines are the column's own sides: between it and the column either side, or for the table's outer columns no
                // further out than its columns stand apart (a page's border is no column's side)
                let gap = |l: usize, r: usize| starts.get(r).zip(ends.get(l)).map_or(0.0, |(s, e)| (s - e).max(0.0));
                let outer_l = if c == 0 { starts[0] - gap(0, 1) } else { ends[c - 1] - COL_TOL };
                let last = cols.len() - 1;
                let outer_r = if c == last { ends[last] + gap(last.saturating_sub(1), last) } else { starts[c + 1] + COL_TOL };
                b.rect[0] >= after
                    && b.rect[2] <= before
                    && b.rect[0] < ends[c]
                    && b.rect[2] > starts[c]
                    && drawn(outer_l, b.rect[0].min(starts[c]) + COL_TOL)
                    && drawn(b.rect[2].max(ends[c]) - COL_TOL, outer_r)
            })
            .collect();
        if let [c] = inside.as_slice() {
            cols[*c].1.push(i);
        }
    }
    // The column whose edge is within tolerance of `x` (edges are in ascending order).
    let column_at = |x: f64| -> Option<usize> {
        let k = cols.partition_point(|(e, _)| *e < x - COL_TOL);
        cols.get(k).filter(|(e, _)| (*e - x).abs() <= COL_TOL).map(|_| k)
    };
    // Each block's column (an index into `cols`), so lookups stay linear on pages with many blocks.
    let mut col_of: Vec<Option<usize>> = vec![None; blocks.len()];
    for (ci, (_, members)) in cols.iter().enumerate() {
        for &i in members {
            if let Some(c) = col_of.get_mut(i) {
                *c = Some(ci);
            }
        }
    }
    // Assign every cell-like block to its nearest column (within tolerance).
    let mut rows: Vec<Vec<(usize, usize)>> = Vec::new(); // (column index, block index), top to bottom
    let mut order: Vec<usize> = (0..blocks.len()).collect();
    order.sort_by(|a, b| blocks[*b].rect[3].total_cmp(&blocks[*a].rect[3]).then(blocks[*a].rect[0].total_cmp(&blocks[*b].rect[0])));
    for &bi in &order {
        let b = &blocks[bi];
        if !cell_like(bi, b) {
            continue;
        }
        // its column: the one whose edge it starts at (within the agreed tolerance), else the one the rules above put it in
        let Some(ci) = column_at(b.rect[0]).or_else(|| col_of.get(bi).copied().flatten()) else { continue };
        let joins = rows
            .last()
            .and_then(|row| row.first())
            .map(|(_, fi)| {
                let rb = &blocks[*fi];
                let overlap = rb.rect[3].min(b.rect[3]) - rb.rect[1].max(b.rect[1]);
                overlap > 0.5 * (rb.rect[3] - rb.rect[1]).min(b.rect[3] - b.rect[1])
            })
            .unwrap_or(false);
        if joins {
            if let Some(row) = rows.last_mut() {
                row.push((ci, bi));
            }
        } else {
            rows.push(vec![(ci, bi)]);
        }
    }
    // Runs of consecutive rows that have two or more distinct columns are tables.
    let mut out = Vec::new();
    let flush = |run: &mut Vec<Vec<(usize, usize)>>, out: &mut Vec<Table>, consumed: &mut Vec<bool>| {
        if run.len() < 2 {
            run.clear();
            return;
        }
        let mut used: Vec<usize> = run.iter().flatten().map(|(_, i)| *i).collect();
        used.sort_unstable();
        used.dedup();
        let mut edges: Vec<f64> = used.iter().filter_map(|&i| col_of.get(i).copied().flatten()).filter_map(|ci| cols.get(ci)).map(|c| c.0).collect();
        edges.sort_by(f64::total_cmp);
        edges.dedup_by(|a, b| (*a - *b).abs() <= COL_TOL);
        let ncols = edges.len();
        if ncols > MAX_COLS {
            pdfcraft_geom::limits::hit("export.table_cols", || {
                "grids wider than 63 columns (Word's most) were read as plain lines, not as a Markdown table".into()
            });
        }
        let ok = (ncols >= 3 || (ncols == 2 && run.len() >= 3)) && ncols <= MAX_COLS;
        if !ok {
            run.clear();
            return;
        }
        let right = used.iter().map(|&i| blocks[i].rect[2]).fold(f64::MIN, f64::max) + COL_TOL;
        let mut rows_out = Vec::new();
        let mut slots: Vec<Option<(Cell, Vec<usize>)>> = vec![None; ncols];
        for mut row in run.drain(..) {
            for slot in slots.iter_mut() {
                *slot = None;
            }
            // WHIQ (point 126.5): a row's blocks share its line, so a cell's pieces read left to right (a superscript stands taller
            // than its word, and came before it in the row's top-down order: "® Microsoft")
            row.sort_by(|a, b| blocks[a.1].rect[0].total_cmp(&blocks[b.1].rect[0]));
            for (ci, bi) in row {
                let b = &blocks[bi];
                // its column's slot (a right-set figure or a header set across starts past its column's edge)
                let Some(edge) = cols.get(ci).map(|c| c.0) else { continue };
                let Some(slot) = edges.iter().position(|e| (*e - edge).abs() <= COL_TOL) else { continue };
                let span = edges[slot + 1..].iter().filter(|e| **e > b.rect[0].max(edge) + COL_TOL && **e < b.rect[2] - COL_TOL).count() + 1;
                let cell = Cell {
                    text: b.text.trim().to_string(),
                    size: b.size,
                    bold: b.bold,
                    italic: b.italic,
                    color: b.color,
                    span,
                    fill: None,
                    align: Align::Left,
                };
                match slots.get_mut(slot) {
                    Some(Some((c, sources))) => {
                        c.text.push(' ');
                        c.text.push_str(&cell.text);
                        sources.push(bi);
                    }
                    Some(empty @ None) => *empty = Some((cell, vec![bi])),
                    None => continue,
                }
            }
            let mut materialized = Vec::with_capacity(ncols);
            let mut column = 0;
            while column < ncols {
                match slots.get_mut(column).and_then(Option::take) {
                    Some((mut cell, sources)) => {
                        // A spanning cell can skip later slots. Only consume source blocks
                        // when their text is emitted, leaving covered text in paragraph flow.
                        for bi in sources {
                            if let Some(taken) = consumed.get_mut(bi) {
                                *taken = true;
                            }
                        }
                        cell.span = cell.span.min(ncols - column).max(1);
                        column += cell.span;
                        materialized.push(cell);
                    }
                    None => {
                        column += 1;
                        materialized.push(Cell {
                            text: String::new(),
                            size: 11.0,
                            bold: false,
                            italic: false,
                            color: [0.0; 3],
                            span: 1,
                            fill: None,
                            align: Align::Left,
                        });
                    }
                }
            }
            while materialized.last().is_some_and(|cell| cell.text.is_empty()) && materialized.iter().any(|cell| cell.span > 1) {
                materialized.pop();
            }
            rows_out.push(materialized);
        }
        let rect = [
            edges[0],
            used.iter().map(|&i| blocks[i].rect[1]).fold(f64::MAX, f64::min),
            right,
            used.iter().map(|&i| blocks[i].rect[3]).fold(f64::MIN, f64::max),
        ];
        out.push(Table { rect, cols: edges, rows: rows_out, ruled: false, header_rows: 0 });
    };
    // Runs of consecutive multi-column rows are tables. Rows on either side of a run that
    // hold a single cell wide enough to span two columns (a header band, a totals row) join
    // the table; other single-column rows (captions, following text) stay paragraphs.
    let spans_run = |edges: &[f64], bi: usize| -> bool {
        let b = &blocks[bi];
        edges.iter().any(|e| (*e - b.rect[0]).abs() <= COL_TOL) && edges.iter().any(|e| *e > b.rect[0] + COL_TOL && *e < b.rect[2] - COL_TOL)
    };
    let run_edges = |run: &[Vec<(usize, usize)>]| -> Vec<f64> {
        let mut es: Vec<f64> =
            run.iter().flatten().filter_map(|(_, i)| col_of.get(*i).copied().flatten()).filter_map(|ci| cols.get(ci)).map(|c| c.0).collect();
        es.sort_by(f64::total_cmp);
        es.dedup_by(|a, b| (*a - *b).abs() <= COL_TOL);
        es
    };
    let cont = continuations(blocks);
    let qual: Vec<bool> = rows
        .iter()
        .map(|row| {
            // A block that continues another adds no column of its own, and the cells of a table row
            // sit side by side: blocks that overlap are a paragraph's lines, not cells (#2806).
            let cells: Vec<(usize, usize)> = row.iter().copied().filter(|(_, bi)| !cont.get(*bi).copied().unwrap_or(false)).collect();
            let mut spans: Vec<[f64; 2]> = cells.iter().filter_map(|(_, bi)| blocks.get(*bi)).map(|b| [b.rect[0], b.rect[2]]).collect();
            spans.sort_by(|a, b| a[0].total_cmp(&b[0]));
            let apart = spans.windows(2).all(|w| w[1][0] >= w[0][1] - COL_TOL);
            let mut cs: Vec<usize> = cells.iter().map(|(c, _)| *c).collect();
            cs.sort_unstable();
            cs.dedup();
            apart && cs.len() >= 2
        })
        .collect();
    let mut i = 0;
    while i < rows.len() {
        if !qual[i] {
            i += 1;
            continue;
        }
        let start = i;
        while i < rows.len() && qual[i] {
            i += 1;
        }
        let end = i; // run = rows[start..end]
        let mut pieces: Vec<Vec<(usize, usize)>> = Vec::new();
        if start > 0 && rows[start - 1].len() == 1 && spans_run(&run_edges(&rows[start..end]), rows[start - 1][0].1) {
            pieces.push(rows[start - 1].clone());
        }
        pieces.extend(rows[start..end].iter().cloned());
        if end < rows.len() && rows[end].len() == 1 && spans_run(&run_edges(&rows[start..end]), rows[end][0].1) {
            pieces.push(rows[end].clone());
        }
        flush(&mut pieces, &mut out, &mut consumed);
    }
    (out, consumed)
}

/// WHIQ (item 75): the tables of each page — those drawn with their cell borders read from the borders ([`ruled_tables`]), the
/// rest from the text layout ([`tables`]) — and, per block, whether a table took it. A part of a drawn table smaller than a table
/// (the rows a page break carried over, item 79) is read as rows when its columns are those of a drawn table on the page before
/// or after.
pub(crate) fn pages_tables(pages: &[Page]) -> Vec<(Vec<Table>, Vec<bool>)> {
    let found: Vec<Vec<Ruled>> = pages.iter().map(ruled_tables).collect();
    // the pages either side in the document (a list of pages out of order, or a window, has them or not)
    let at: HashMap<usize, usize> = pages.iter().enumerate().map(|(i, p)| (p.number, i)).collect();
    let cols_near = |i: usize| -> Vec<&Table> {
        let n = pages[i].number;
        [n.checked_sub(1), n.checked_add(1)]
            .into_iter()
            .flatten()
            .filter_map(|m| at.get(&m))
            .filter_map(|&j| found.get(j))
            .flatten()
            .filter(|r| !r.part)
            .map(|r| &r.table)
            .collect()
    };
    // a part's columns are a table's where the part lies across it: the table's column lines within the part's width are the
    // part's (a title row over the table may reach further)
    let same = |table: &Table, part: &Table| {
        let lines = |t: &Table| t.cols.iter().copied().chain([t.rect[2]]).collect::<Vec<f64>>();
        let (outer, mine) = (lines(table), lines(part));
        let (left, right) = (mine[0], mine[mine.len() - 1]);
        let within: Vec<f64> = outer.into_iter().filter(|x| *x >= left - COL_TOL && *x <= right + COL_TOL).collect();
        within.len() == mine.len() && within.iter().zip(&mine).all(|(x, y)| (x - y).abs() <= COL_TOL)
    };
    pages
        .iter()
        .enumerate()
        .map(|(i, p)| {
            let near = cols_near(i);
            let kept: Vec<&Ruled> = found[i].iter().filter(|r| !r.part || near.iter().any(|t| same(t, &r.table))).collect();
            let strays: Vec<[f64; 4]> = kept.iter().flat_map(|r| r.strays.iter().copied()).collect();
            with_text_tables(p, kept.into_iter().map(|r| r.table.clone()).collect(), &strays)
        })
        .collect()
}

/// The text-layout tables of `p` beside its drawn ones (`ruled`), and the blocks they took. A block is a drawn table's when its
/// middle is in the table's height and it reaches into the table's width (a cell's line running past the table's edge is the
/// cell's); a turned block (a watermark, a stamp) is not.
fn with_text_tables(p: &Page, ruled: Vec<Table>, strays: &[[f64; 4]]) -> (Vec<Table>, Vec<bool>) {
    let inside = |b: &Block| {
        let (x, y) = ((b.rect[0] + b.rect[2]) / 2.0, (b.rect[1] + b.rect[3]) / 2.0);
        // a block reaching out of the table is the table's only when no word of it was left out of the cells
        let holds_stray = strays.iter().any(|w| {
            let (wx, wy) = ((w[0] + w[2]) / 2.0, (w[1] + w[3]) / 2.0);
            wx >= b.rect[0] && wx <= b.rect[2] && wy >= b.rect[1] && wy <= b.rect[3]
        });
        upright(b.rotation)
            && ruled.iter().any(|t| {
                y >= t.rect[1]
                    && y <= t.rect[3]
                    && b.rect[2] > t.rect[0]
                    && b.rect[0] < t.rect[2]
                    && ((x >= t.rect[0] && x <= t.rect[2]) || !holds_stray)
            })
    };
    let mut consumed: Vec<bool> = p.blocks.iter().map(|b| !ruled.is_empty() && inside(b)).collect();
    let rest: Vec<usize> = (0..p.blocks.len()).filter(|&i| !consumed[i]).collect();
    let others: Vec<Block> = rest.iter().map(|&i| p.blocks[i].clone()).collect();
    let plumb = if p.rules_cut { Vec::new() } else { joined(page_lines(p).1) };
    let (more, taken) = tables_in(&others, &plumb);
    for (k, &i) in rest.iter().enumerate() {
        if taken.get(k).copied().unwrap_or(false) {
            consumed[i] = true;
        }
    }
    let mut out = ruled;
    out.extend(more);
    (out, consumed)
}

/// Horizontal (`[y, x0, x1]`) or vertical (`[x, y0, y1]`) lines that continue one another or lie on
/// one another (a border drawn as a thin filled box has two edges) joined into one: positions within
/// [`COL_TOL`] are one line position, and spans that touch or overlap are one line.
fn joined(mut lines: Vec<[f64; 3]>) -> Vec<[f64; 3]> {
    lines.sort_by(|a, b| a[0].total_cmp(&b[0]));
    let mut groups: Vec<Vec<[f64; 3]>> = Vec::new();
    for l in lines {
        match groups.last_mut() {
            Some(g) if (l[0] - g[0][0]).abs() <= COL_TOL => g.push(l),
            _ => groups.push(vec![l]),
        }
    }
    let mut out = Vec::new();
    for mut g in groups {
        let pos = g.iter().map(|l| l[0]).sum::<f64>() / g.len() as f64;
        g.sort_by(|a, b| a[1].total_cmp(&b[1]));
        let mut cur: Option<[f64; 3]> = None;
        for l in g {
            cur = match cur {
                Some(c) if l[1] <= c[2] + COL_TOL => Some([pos, c[1], c[2].max(l[2])]),
                Some(c) => {
                    out.push(c);
                    Some([pos, l[1], l[2]])
                }
                None => Some([pos, l[1], l[2]]),
            };
        }
        out.extend(cur);
    }
    out
}

/// Positions within [`COL_TOL`] of each other as one, ascending.
fn clustered(mut v: Vec<f64>) -> Vec<f64> {
    v.sort_by(f64::total_cmp);
    let mut out: Vec<Vec<f64>> = Vec::new();
    for x in v {
        match out.last_mut() {
            Some(g) if (x - g[0]).abs() <= COL_TOL => g.push(x),
            _ => out.push(vec![x]),
        }
    }
    out.into_iter().map(|g| g.iter().sum::<f64>() / g.len() as f64).collect()
}

fn find(parent: &mut [usize], mut i: usize) -> usize {
    while parent[i] != i {
        parent[i] = parent[parent[i]];
        i = parent[i];
    }
    i
}

/// A table read from its drawn borders; `part`: it is smaller than the agreed size of a table (one row, or two columns of two
/// rows) and is read only as the part of a drawn table on the page before or after that a page break cut off ([`pages_tables`]).
#[derive(Clone, Debug)]
pub(crate) struct Ruled {
    pub(crate) table: Table,
    pub(crate) part: bool,
    /// The boxes of the words beside the table that no cell took (a note in the margin that starts inside the table's edge):
    /// the text block that holds one stays in the paragraphs.
    pub(crate) strays: Vec<[f64; 4]>,
}

/// WHIQ (item 75): the tables a page draws with their cell borders. The borders are the page's straight lines that are exactly
/// level or plumb and lie on the page; lines that touch make one grid; a box with no line on one
/// side joins its neighbour (a merged cell), and each word goes to the box that holds its middle. A grid is read as a table only
/// where its lines draw it: when its body has no lines between its rows (two cells side by side each hold lines at the same
/// heights) or no lines between its columns (an inner line missing from more of the grid than it is drawn in), or one of its boxes
/// is larger than all the others together, wraps round them or runs across the whole grid, and is most of the page (a frame
/// round the page: a drawing's border and title block), it is left to the text layout, as before. A tall cell of a table (one row's long answer)
/// is a box of its own and the table stays. A table keeps to the agreed size of a table ([`MAX_COLS`], D1). A page whose drawing has more lines than
/// are read ([`Page::rules_cut`]) is left to the text layout, and the answer's warnings say so.
/// Level and upright lines tested for touching on one page, to find a table's grid.
// AGREED LIMIT (owner, 2026-11-28): 1,000,000 line pairs tested a page for a table's grid — past them the page's tables are read from the
// text layout, and the answer says so — why: item 26 rule 5 (classified in item 76), the figure of the export's other pairwise tests
// (bullets, overlays) — necessary because each level line is tested against every upright one across it, so a dense drawing costs their
// product (it was bounded by the 20,000 lines a page's geometry held until item 76).
const GRID_TESTS: usize = 1_000_000;

pub(crate) fn ruled_tables(p: &Page) -> Vec<Ruled> {
    if p.words.is_empty() {
        return Vec::new();
    }
    if p.rules_cut {
        pdfcraft_geom::limits::hit("export.table_lines", || {
            format!("page {} draws more lines than are read, so its tables were read from the text layout, not from their borders", p.number + 1)
        });
        return Vec::new();
    }
    let (hs, vs) = page_lines(p);
    let (hs, vs) = (joined(hs), joined(vs));
    if hs.len() < 2 || vs.len() < 3 {
        return Vec::new();
    }
    ruled_from(p, hs, vs)
}

/// The page's level lines [y, x0, x1] and plumb lines [x, y0, y1], as far as the page shows them.
fn page_lines(p: &Page) -> (Vec<[f64; 3]>, Vec<[f64; 3]>) {
    // exactly level or plumb: a page's lines turned by a quarter turn stay exact; a line a matrix leaves off the axes is no border
    let level = |a: f64, b: f64| a == b;
    let (mut hs, mut vs) = (Vec::new(), Vec::new());
    for r in &p.rules {
        let [x0, y0, x1, y1] = *r;
        if !r.iter().all(|v| v.is_finite()) {
            continue;
        }
        // only what the page shows: a table printed in strips across pages draws its lines past the page's edge
        if level(y0, y1) && (0.0..=p.height).contains(&y0) {
            let (a, b) = (x0.min(x1).max(0.0), x0.max(x1).min(p.width));
            if b - a >= COL_TOL {
                hs.push([y0, a, b]);
            }
        } else if level(x0, x1) && (0.0..=p.width).contains(&x0) {
            let (a, b) = (y0.min(y1).max(0.0), y0.max(y1).min(p.height));
            if b - a >= COL_TOL {
                vs.push([x0, a, b]);
            }
        }
    }
    (hs, vs)
}

/// [`ruled_tables`] once the page's lines are read and joined.
fn ruled_from(p: &Page, hs: Vec<[f64; 3]>, vs: Vec<[f64; 3]>) -> Vec<Ruled> {
    // lines that touch are one grid
    let n = hs.len() + vs.len();
    let mut parent: Vec<usize> = (0..n).collect();
    let mut by_x: Vec<usize> = (0..vs.len()).collect();
    by_x.sort_by(|a, b| vs[*a][0].total_cmp(&vs[*b][0]));
    let mut tests = 0usize;
    for (hi, h) in hs.iter().enumerate() {
        let from = by_x.partition_point(|&v| vs[v][0] < h[1] - COL_TOL);
        for &vi in by_x.get(from..).unwrap_or_default() {
            let v = vs[vi];
            if v[0] > h[2] + COL_TOL {
                break;
            }
            tests += 1;
            if tests > GRID_TESTS {
                pdfcraft_geom::limits::hit("export.table_crossings", || {
                    format!(
                        "page {} draws more crossing lines than are tested ({GRID_TESTS} a page), so its tables were read from the text \
                         layout, not from their borders",
                        p.number + 1
                    )
                });
                return Vec::new();
            }
            if h[0] >= v[1] - COL_TOL && h[0] <= v[2] + COL_TOL {
                let (a, b) = (find(&mut parent, hi), find(&mut parent, hs.len() + vi));
                parent[a] = b;
            }
        }
    }
    let mut groups: HashMap<usize, (Vec<[f64; 3]>, Vec<[f64; 3]>)> = HashMap::new();
    for i in 0..n {
        let g = groups.entry(find(&mut parent, i)).or_default();
        if i < hs.len() { g.0.push(hs[i]) } else { g.1.push(vs[i - hs.len()]) }
    }
    let mut groups: Vec<(Vec<[f64; 3]>, Vec<[f64; 3]>)> = groups.into_values().collect();
    groups.sort_by(|a, b| b.0.iter().map(|h| h[0]).fold(f64::MIN, f64::max).total_cmp(&a.0.iter().map(|h| h[0]).fold(f64::MIN, f64::max)));
    groups.into_iter().filter_map(|(h, v)| grid_table(p, &h, &v)).collect()
}

/// A cell's words as text: its visual lines top to bottom (source lines whose heights overlap are one line: a raised "2" after
/// "m"), each line's words left to right, joined with a space unless they touch; a line that ends in a hyphen after a letter or a
/// digit runs on into the next without one ("28-" "day" is "28-day"). WHIQ (point 126): a line that ends its paragraph — the next
/// line's first word, and a space, would have fitted at its end inside the cell (`bounds`, its left and right; its padding the
/// room before its text, the same on the right) — ends with a line break (`\n`), so the cell keeps its paragraphs; a line that
/// wrapped runs on with a space.
fn cell_text(words: &[Word], ws: &[usize], bounds: (f64, f64)) -> String {
    // a visual line: the words of one text line, joined by a shorter line whose middle is in its height (a superscript, a run set
    // apart); a line's height is its own, so lines set close together (their boxes touching) are not run into one
    let mut groups: Vec<(f64, f64, Vec<usize>)> = Vec::new(); // (top, bottom, words)
    for &w in ws {
        let r = words[w].rect;
        match groups.iter_mut().find(|g| g.2.iter().any(|&o| words[o].line == words[w].line)) {
            Some(g) => {
                g.0 = g.0.max(r[3]);
                g.1 = g.1.min(r[1]);
                g.2.push(w);
            }
            None => groups.push((r[3], r[1], vec![w])),
        }
    }
    groups.sort_by(|a, b| (b.0 - b.1).total_cmp(&(a.0 - a.1)));
    let mut lines: Vec<(f64, f64, Vec<usize>)> = Vec::new();
    for g in groups {
        let mid = (g.0 + g.1) / 2.0;
        // OCR boxes are taller than their letters: two of its lines are one only when each one's middle is in the other's
        // height (a line below whose box reaches up into this one's stays a line of its own)
        let ocr = g.2.iter().all(|&w| words[w].ocr);
        match lines.iter_mut().find(|l| mid <= l.0 && mid >= l.1 && (!ocr || ((l.0 + l.1) / 2.0 <= g.0 && (l.0 + l.1) / 2.0 >= g.1))) {
            Some(l) => l.2.extend(g.2),
            None => lines.push(g),
        }
    }
    lines.sort_by(|a, b| b.0.total_cmp(&a.0));
    // the cell's padding: the room before its text (its lines' first word furthest left)
    let mut ordered: Vec<Vec<usize>> = Vec::new();
    for (_, _, mut l) in lines {
        l.retain(|&w| !words[w].text.trim().is_empty());
        l.sort_by(|a, b| words[*a].rect[0].total_cmp(&words[*b].rect[0]));
        if !l.is_empty() {
            ordered.push(l);
        }
    }
    let pad = ordered.iter().map(|l| words[l[0]].rect[0] - bounds.0).fold(f64::MAX, f64::min).max(0.0);
    let mut out = String::new();
    for (k, l) in ordered.iter().enumerate() {
        let mut line = String::new();
        let mut prev: Option<[f64; 4]> = None;
        for &w in l {
            let word = &words[w];
            if prev.is_some_and(|r| word.rect[0] > r[2]) {
                line.push(' ');
            }
            line.push_str(word.text.trim());
            prev = Some(word.rect);
        }
        if k > 0 && !hyphen_runs_on(&out) {
            // the line before ended its paragraph when this line's first word (and a space, as wide as one of its letters) had
            // room at its end
            let before = &ordered[k - 1];
            let end = before.iter().map(|&w| words[w].rect[2]).fold(f64::MIN, f64::max);
            let first = &words[l[0]];
            let width = first.rect[2] - first.rect[0];
            let letter = width / first.text.trim().chars().count().max(1) as f64;
            out.push(if end + letter + width <= bounds.1 - pad { '\n' } else { ' ' });
        }
        out.push_str(&line);
    }
    out
}

/// `w` parted at the grid's lines that cross it (`lines`, x positions): each part's letters are those whose advances end
/// nearest the line, and its box the share of the word's box they take; a `|` the line passes through is the line itself, read
/// as a letter, and is left out. `w` whole when no line crosses it or its letters are not measured.
fn parted(w: &Word, lines: &[f64]) -> Vec<Word> {
    let chars: Vec<char> = w.text.chars().collect();
    if lines.is_empty() || w.widths.len() != chars.len() {
        return vec![w.clone()];
    }
    let total: f64 = w.widths.iter().sum();
    let span = w.rect[2] - w.rect[0];
    if !(total > 0.0) || !(span > 0.0) {
        return vec![w.clone()];
    }
    let mut ends: Vec<f64> = vec![0.0];
    for v in &w.widths {
        ends.push(ends.last().copied().unwrap_or(0.0) + v);
    }
    let mut keep = vec![true; chars.len()];
    let mut at: Vec<usize> = Vec::new();
    for c in lines {
        let target = (c - w.rect[0]) / span * total;
        // the letter nearest the line: a `|` there is the line
        let nearest = (0..chars.len())
            .min_by(|&a, &b| ((ends[a] + ends[a + 1]) / 2.0 - target).abs().total_cmp(&((ends[b] + ends[b + 1]) / 2.0 - target).abs()));
        if let Some(k) = nearest.filter(|&k| chars[k] == '|') {
            keep[k] = false;
            at.extend([k, k + 1]);
        } else if target > 0.0 && target < total {
            at.push((0..ends.len()).min_by(|&a, &b| (ends[a] - target).abs().total_cmp(&(ends[b] - target).abs())).unwrap_or(0));
        }
    }
    if at.is_empty() {
        return vec![w.clone()];
    }
    at.push(chars.len());
    at.sort_unstable();
    at.dedup();
    let mut out = Vec::new();
    let mut from = 0usize;
    for to in at {
        if to <= from {
            continue;
        }
        let text: String = (from..to).filter(|&k| keep[k]).map(|k| chars[k]).collect();
        if !text.trim().is_empty() {
            let (x0, x1) = (w.rect[0] + ends[from] / total * span, w.rect[0] + ends[to] / total * span);
            out.push(Word { text: text.trim().to_string(), rect: [x0, w.rect[1], x1, w.rect[3]], widths: Vec::new(), ..w.clone() });
        }
        from = to;
    }
    out
}

/// The table one grid of lines draws, if it is one (see [`ruled_tables`]).
fn grid_table(p: &Page, hs: &[[f64; 3]], vs: &[[f64; 3]]) -> Option<Ruled> {
    let xs = clustered(vs.iter().map(|v| v[0]).collect());
    let mut ys = clustered(hs.iter().map(|h| h[0]).collect());
    ys.reverse(); // top to bottom
    // a table broken by a page break draws no line on its open edge: where both outer column lines run on past the first (last)
    // row line, the band they close is a row (its top or bottom is where the shorter of them ends)
    if let (Some(&left), Some(&right), Some(&top), Some(&bottom)) = (xs.first(), xs.last(), ys.first(), ys.last()) {
        let reach = |x: f64| vs.iter().filter(|v| (v[0] - x).abs() <= COL_TOL).fold([f64::MAX, f64::MIN], |a, v| [a[0].min(v[1]), a[1].max(v[2])]);
        let (l, r) = (reach(left), reach(right));
        let up = l[1].min(r[1]);
        if up > top + COL_TOL {
            ys.insert(0, up);
        }
        let down = l[0].max(r[0]);
        if down < bottom - COL_TOL {
            ys.push(down);
        }
    }
    if xs.len() < 3 || ys.len() < 2 {
        return None;
    }
    // the agreed size of a table (D1): wider than Word's 63 columns it is read as lines, and said
    if xs.len() - 1 > MAX_COLS {
        pdfcraft_geom::limits::hit("export.table_cols", || {
            "grids wider than 63 columns (Word's most) were read as plain lines, not as a Markdown table".into()
        });
        return None;
    }
    let (nr, nc) = (ys.len() - 1, xs.len() - 1);
    // a line along a cell's side: covering its middle
    let has_v = |x: f64, top: f64, bottom: f64| {
        let mid = (top + bottom) / 2.0;
        vs.iter().any(|v| (v[0] - x).abs() <= COL_TOL && v[1] <= mid && v[2] >= mid)
    };
    let has_h = |y: f64, left: f64, right: f64| {
        let mid = (left + right) / 2.0;
        hs.iter().any(|h| (h[0] - y).abs() <= COL_TOL && h[1] <= mid && h[2] >= mid)
    };
    // a column line drawn in the top band only (a header's lines over a body without them): the grid does not draw that column,
    // and its body is left to the text layout (a line missing from some rows is a merged cell, as in a grouped header)
    if nr > 1 {
        for k in 1..nc {
            if has_v(xs[k], ys[0], ys[1]) && !(1..nr).any(|r| has_v(xs[k], ys[r], ys[r + 1])) {
                return None;
            }
        }
    }
    let at = |r: usize, c: usize| r * nc + c;
    let mut parent: Vec<usize> = (0..nr * nc).collect();
    for r in 0..nr {
        for c in 0..nc {
            if c + 1 < nc && !has_v(xs[c + 1], ys[r], ys[r + 1]) {
                let (a, b) = (find(&mut parent, at(r, c)), find(&mut parent, at(r, c + 1)));
                parent[b.max(a)] = b.min(a);
            }
            if r + 1 < nr && !has_h(ys[r + 1], xs[c], xs[c + 1]) {
                let (a, b) = (find(&mut parent, at(r, c)), find(&mut parent, at(r + 1, c)));
                parent[b.max(a)] = b.min(a);
            }
        }
    }
    let region: Vec<usize> = (0..nr * nc).map(|i| find(&mut parent, i)).collect();
    // a frame round the page: one box larger than all the others together, and most of the page (a drawing's area inside its
    // border, beside its title block, zone marks or notes); a tall cell inside a table (one row's long answer) or a table's heading
    // row over one row of items (a bill's group at a page's foot, the two rows as tall) is not most of the page: the table stays
    let mut area: HashMap<usize, f64> = HashMap::new();
    for r in 0..nr {
        for c in 0..nc {
            *area.entry(region[at(r, c)]).or_default() += (xs[c + 1] - xs[c]) * (ys[r] - ys[r + 1]);
        }
    }
    let total: f64 = area.values().sum();
    if nr * nc > 1 && area.values().any(|a| *a > total - a && *a > p.width * p.height / 2.0) {
        return None;
    }
    // an OCR word read across a cell's border (two cells' text set close either side of a thin border) is parted where the
    // border is, by its letters' advances; a border read as a `|` is left out
    let mut all: Vec<Word> = Vec::with_capacity(p.words.len());
    for w in &p.words {
        let y = (w.rect[1] + w.rect[3]) / 2.0;
        let cuts: Vec<f64> = if w.ocr && upright(w.rotation) && y <= ys[0] && y >= ys[nr] {
            let r = ys.partition_point(|e| *e > y).saturating_sub(1).min(nr - 1);
            xs.iter().copied().filter(|&x| x > w.rect[0] - COL_TOL && x < w.rect[2] + COL_TOL && has_v(x, ys[r], ys[r + 1])).collect()
        } else {
            Vec::new()
        };
        all.extend(parted(w, &cuts));
    }
    // each upright word in the box that holds its middle (a turned one, a watermark or a stamp, stays in the paragraphs)
    let turned: std::collections::HashSet<usize> = all.iter().filter(|w| !upright(w.rotation)).map(|w| w.line).collect();
    let mut words: HashMap<usize, Vec<usize>> = HashMap::new();
    let mut placed: Vec<Option<usize>> = vec![None; all.len()];
    let mut past: Vec<usize> = Vec::new();
    let mut strays: Vec<[f64; 4]> = Vec::new();
    for (wi, w) in all.iter().enumerate() {
        if turned.contains(&w.line) {
            continue;
        }
        let (x, y) = ((w.rect[0] + w.rect[2]) / 2.0, (w.rect[1] + w.rect[3]) / 2.0);
        if y > ys[0] || y < ys[nr] {
            continue;
        }
        if x < xs[0] || x > xs[nc] {
            past.push(wi);
            continue;
        }
        let c = xs.partition_point(|e| *e < x).saturating_sub(1).min(nc - 1);
        let r = ys.partition_point(|e| *e > y).saturating_sub(1).min(nr - 1);
        words.entry(region[at(r, c)]).or_default().push(wi);
        placed[wi] = Some(region[at(r, c)]);
    }
    if words.is_empty() {
        return None;
    }
    // a cell's text that runs past the table's edge (the PDF clips it; its text layer keeps it) stays with the cell its line is in
    for wi in past {
        let w = &all[wi];
        let near = (0..all.len())
            .filter(|&o| placed[o].is_some() && all[o].line == w.line)
            .min_by(|&a, &b| (all[a].rect[0] - w.rect[0]).abs().total_cmp(&(all[b].rect[0] - w.rect[0]).abs()));
        match near.and_then(|o| placed[o]) {
            Some(reg) => words.entry(reg).or_default().push(wi),
            None => strays.push(w.rect),
        }
    }
    // rows without lines between them (columns ruled, rows not): every cell of a band below the top one holds more than one line,
    // side by side at the same heights. A real row has a cell of one line (its item, its quantity) beside the cells that wrap; the
    // top band is a header, whose cells may all wrap ("Item / No." beside "Amount / (EUR)"). "More than one" is what wrapping is.
    // WHIQ (point 126): a band whose first cell's text plainly wraps — a line's next word would not have fitted at its end, inside
    // the cell's padding (the room before its furthest-left line, the same on the right) — is one row whose cells all wrap
    // ("Professional / indemnity" beside a two-line cover), not rows without lines: unruled rows hold separate short keys in their
    // first column, each short of the edge
    let wraps = |reg: usize, c0: usize, c1: usize| -> bool {
        let Some(ws) = words.get(&reg) else { return false };
        let mids = clustered(ws.iter().map(|&w| (all[w].rect[1] + all[w].rect[3]) / 2.0).collect());
        let mut lines: Vec<Vec<usize>> = vec![Vec::new(); mids.len()];
        for &w in ws {
            let m = (all[w].rect[1] + all[w].rect[3]) / 2.0;
            if let Some(k) = (0..mids.len()).min_by(|&a, &b| (mids[a] - m).abs().total_cmp(&(mids[b] - m).abs())) {
                lines[k].push(w);
            }
        }
        lines.retain(|l| !l.is_empty());
        lines.sort_by(|a, b| all[b[0]].rect[1].total_cmp(&all[a[0]].rect[1]));
        let pad = ws.iter().map(|&w| all[w].rect[0] - xs[c0]).fold(f64::MAX, f64::min).max(0.0);
        lines.windows(2).any(|pair| {
            let right = pair[0].iter().map(|&w| all[w].rect[2]).fold(f64::MIN, f64::max);
            let next = pair[1].iter().copied().min_by(|&a, &b| all[a].rect[0].total_cmp(&all[b].rect[0]));
            next.is_some_and(|n| right + (all[n].rect[2] - all[n].rect[0]) > xs[c1] - pad)
        })
    };
    for r in 1..nr {
        let mids: Vec<Vec<f64>> = (0..nc)
            .filter(|&c| c == 0 || region[at(r, c)] != region[at(r, c - 1)])
            .filter_map(|c| words.get(&region[at(r, c)]))
            .map(|ws| clustered(ws.iter().map(|&w| (all[w].rect[1] + all[w].rect[3]) / 2.0).collect()))
            .collect();
        let shared = |a: &Vec<f64>, b: &Vec<f64>| a.iter().filter(|y| b.iter().any(|z| (*y - *z).abs() <= COL_TOL)).count() > 1;
        // a cell holding a figure on each of its lines (a quantity column) is rows, however its first cell reads
        let figures =
            (0..nc).filter(|&c| c == 0 || region[at(r, c)] != region[at(r, c - 1)]).filter_map(|c| words.get(&region[at(r, c)])).any(|ws| {
                let mids = clustered(ws.iter().map(|&w| (all[w].rect[1] + all[w].rect[3]) / 2.0).collect());
                mids.len() > 1
                    && mids.iter().all(|m| {
                        let line: Vec<&str> = ws
                            .iter()
                            .filter(|&&w| ((all[w].rect[1] + all[w].rect[3]) / 2.0 - m).abs() <= COL_TOL)
                            .map(|&w| all[w].text.trim())
                            .collect();
                        line.len() == 1 && crate::as_xlsx::figure_core(line[0]).is_some()
                    })
            });
        let wrapped = !figures && {
            let reg = region[at(r, 0)];
            let end = (0..nc).take_while(|&k| region[at(r, k)] == reg).last().unwrap_or(0) + 1;
            wraps(reg, 0, end)
        };
        if mids.len() > 1 && mids.iter().all(|m| m.len() > 1) && mids.windows(2).all(|w| shared(&w[0], &w[1])) && !wrapped {
            return None;
        }
    }
    // the fill a cell shows: the smallest filled box that covers its first box (the agreed column tolerance at its edges), no
    // larger than the table (a page's background is not a cell's); white is none
    let grid_area = (xs[nc] - xs[0]) * (ys[0] - ys[nr]);
    let fill_of = |reg: usize| -> Option<[f64; 3]> {
        let k = (0..nr * nc).find(|&k| region[k] == reg)?;
        let (r, c) = (k / nc, k % nc);
        let cell = [xs[c], ys[r + 1], xs[c + 1], ys[r]];
        p.fills
            .iter()
            .filter(|(b, _)| {
                b[0] <= cell[0] + COL_TOL
                    && b[1] <= cell[1] + COL_TOL
                    && b[2] >= cell[2] - COL_TOL
                    && b[3] >= cell[3] - COL_TOL
                    && (b[2] - b[0]) * (b[3] - b[1]) <= grid_area
            })
            .min_by(|a, b| ((a.0[2] - a.0[0]) * (a.0[3] - a.0[1])).total_cmp(&((b.0[2] - b.0[0]) * (b.0[3] - b.0[1]))))
            .map(|(_, colour)| *colour)
            .filter(|colour| colour.iter().any(|v| *v < 1.0))
    };
    // how a cell's text sits across it: each text line's room to its left and right (the agreed column tolerance tells them
    // apart): right when every line has less room on its right and the lines end together, across the middle when every line
    // has the same room both sides (and some), left otherwise
    let align_of = |reg: usize, span: usize, ws: &[usize]| -> Align {
        let Some(k) = (0..nr * nc).find(|&k| region[k] == reg) else { return Align::Left };
        let c = k % nc;
        let (x0, x1) = (xs[c], xs[(c + span).min(nc)]);
        let mut lines: HashMap<usize, [f64; 2]> = HashMap::new();
        for &w in ws {
            let r = all[w].rect;
            let e = lines.entry(all[w].line).or_insert([f64::MAX, f64::MIN]);
            *e = [e[0].min(r[0]), e[1].max(r[2])];
        }
        let room: Vec<[f64; 2]> = lines.values().map(|l| [l[0] - x0, x1 - l[1]]).collect();
        if room.is_empty() || room.iter().any(|r| r[1] < 0.0) {
            return Align::Left;
        }
        let ends: Vec<f64> = lines.values().map(|l| l[1]).collect();
        let together = ends.iter().all(|e| (e - ends[0]).abs() <= COL_TOL);
        if together && room.iter().all(|r| r[1] + COL_TOL < r[0]) {
            Align::Right
        } else if room.iter().all(|r| (r[0] - r[1]).abs() <= COL_TOL && r[0] > COL_TOL) {
            Align::Center
        } else {
            Align::Left
        }
    };
    let cell_of = |reg: usize, span: usize| -> Cell {
        let ws: Vec<usize> = words.get(&reg).cloned().unwrap_or_default();
        let first = ws.iter().copied().max_by(|a, b| all[*a].rect[3].total_cmp(&all[*b].rect[3])).map(|w| &all[w]);
        let c = (0..nr * nc).find(|&k| region[k] == reg).map_or(0, |k| k % nc);
        Cell {
            text: cell_text(&all, &ws, (xs[c], xs[(c + span).min(nc)])),
            size: first.map_or(11.0, |w| w.size),
            bold: first.is_some_and(|w| w.bold),
            italic: first.is_some_and(|w| w.italic),
            color: first.map_or([0.0; 3], |w| w.color),
            span,
            fill: fill_of(reg),
            align: align_of(reg, span, &ws),
        }
    };
    let mut rows: Vec<Vec<Cell>> = Vec::new();
    for r in 0..nr {
        let mut row = Vec::new();
        let mut c = 0;
        while c < nc {
            let reg = region[at(r, c)];
            let mut span = 1;
            while c + span < nc && region[at(r, c + span)] == reg {
                span += 1;
            }
            // a merged box's text is in its first row; the rows it covers below hold an empty cell
            let starts_here = r == 0 || region[at(r - 1, c)] != reg;
            row.push(if starts_here {
                cell_of(reg, span)
            } else {
                Cell { text: String::new(), size: 11.0, bold: false, italic: false, color: [0.0; 3], span, fill: fill_of(reg), align: Align::Left }
            });
            c += span;
        }
        // a band with no text (a spacer row, a ruled gap) is not a row
        if row.iter().any(|cell| !cell.text.is_empty()) {
            rows.push(row);
        }
    }
    // the agreed size of a table (D1, MAX_COLS): three columns or more, or two of three rows or more; two columns holding text
    let filled_cols = (0..nc)
        .filter(|&c| {
            rows.iter().any(|row| {
                let mut at_c = 0;
                row.iter().any(|cell| {
                    let hit = at_c == c && !cell.text.is_empty();
                    at_c += cell.span;
                    hit
                })
            })
        })
        .count();
    if rows.is_empty() || filled_cols < 2 {
        return None;
    }
    // smaller than a table: read only as the part a page break cut off a table on the page before or after (item 79)
    let part = rows.len() == 1 || !(nc >= 3 || rows.len() >= 3);
    Some(Ruled { table: Table { rect: [xs[0], ys[nr], xs[nc], ys[0]], cols: xs[..nc].to_vec(), rows, ruled: true, header_rows: 0 }, part, strays })
}

/// The paragraphs, tables and pictures of `pages`, in reading order, page after page: a table a page break cut is one table (no
/// break between its parts), and a page break between the pages elsewhere.
pub(crate) fn items(pages: &[Page]) -> Vec<Item<'_>> {
    let found = pages_tables(pages);
    let marks = running_in(pages, &found);
    items_from(pages, found, &marks)
}

/// WHIQ (item 79): [`items`] with the running header and footer lines `running` found (on these pages or a longer run of them)
/// left out of the text, as Acrobat's export takes them out of the flowing text.
pub(crate) fn items_without<'a>(pages: &'a [Page], running: &[Vec<Option<Furniture>>]) -> Vec<Item<'a>> {
    items_from(pages, pages_tables(pages), running)
}

/// [`items_without`] with the pages' tables found.
fn items_from<'a>(pages: &'a [Page], mut found: Vec<(Vec<Table>, Vec<bool>)>, running: &[Vec<Option<Furniture>>]) -> Vec<Item<'a>> {
    // a running line is held by no table (those are found first): taken out, the tables stay as they are
    for ((_, consumed), marks) in found.iter_mut().zip(running) {
        for (c, m) in consumed.iter_mut().zip(marks) {
            *c |= m.is_some();
        }
    }
    let mut out = Vec::new();
    for (i, mut page_items) in layout_pages(pages, found).into_iter().enumerate() {
        if i > 0 {
            // only the page that follows in the document goes on with a table (a list of pages "1,7" joins nothing)
            let follows = pages[i - 1].number.checked_add(1) == Some(pages[i].number);
            // WHIQ (item 79): a drawn table the page break cut — the page before ends with it and this one starts with the rest,
            // with the same columns — is one table; a header row the PDF repeats at the top of the new page is kept once, and a
            // row the break split is one row
            let joins = follows && matches!((out.last(), page_items.first()), (Some(Item::Table(a)), Some(Item::Table(b))) if continues(a, b));
            if joins && let (Some(Item::Table(table)), Item::Table(mut rest)) = (out.last_mut(), page_items.remove(0)) {
                // one grid of columns for both parts: every column line of either (a title row over the first part can reach
                // past the body's last column, a total row on the next split a column), each row's cells spanning the columns
                // they cover in it
                let edges = |t: &Table| t.cols.iter().copied().chain([t.rect[2]]).collect::<Vec<f64>>();
                let mut lines: Vec<f64> = edges(table).into_iter().chain(edges(&rest)).collect();
                lines.sort_by(f64::total_cmp);
                lines.dedup_by(|b, a| (*b - *a).abs() <= COL_TOL);
                regrid(table, &lines);
                regrid(&mut rest, &lines);
                let mut rows = rest.rows.into_iter().peekable();
                // the header: the first row of the table above built as this page's first row (its cells and spans, an empty
                // band beside it aside; a title row over it is not), with its text
                let trimmed = |r: &[Cell]| -> usize { r.iter().rposition(|c| !c.text.trim().is_empty()).map_or(0, |k| k + 1) };
                let spans = |r: &[Cell]| r[..trimmed(r)].iter().map(|c| c.span).collect::<Vec<_>>();
                let texts = |r: &[Cell]| r[..trimmed(r)].iter().map(|c| c.text.clone()).collect::<Vec<_>>();
                // (the first row built as it is: a table joined from boxes on its page holds other rows built alike); a header
                // found below an empty row (a gap between a page's boxes) is a later box's, repeated: it is left out, and the
                // rows above it do not repeat
                if let Some(first) = rows.peek()
                    && let Some(k) = table.rows.iter().position(|r| spans(r) == spans(first) && texts(r) == texts(first))
                {
                    rows.next();
                    if !table.rows[..k].iter().any(|r| r.iter().all(|c| c.text.trim().is_empty())) {
                        table.header_rows = k + 1;
                    }
                }
                // a row the break split (as Word lets a row break across pages): the page before has its text in some cells, this
                // page in the others, and no cell has text on both — one row
                let halves = |a: &[Cell], b: &[Cell]| {
                    a.len() == b.len()
                        && a.iter().zip(b).all(|(x, y)| x.span == y.span && (x.text.is_empty() || y.text.is_empty()))
                        && a.iter().any(|x| !x.text.is_empty())
                        && b.iter().any(|y| !y.text.is_empty())
                };
                let mut rows: Vec<Vec<Cell>> = rows.collect();
                // WHIQ (item 79.6): a row the break cut with text on both pages (a cell's lines go on over the page): this page's
                // first row has no text in its first column, where every other row of the table has — its text goes on in the
                // cut row's cells ("10% on-demand guarantee (€3.98M) +" / "2% warranty guarantee"). A figure is one word, which
                // a break does not cut: a cell with text on both pages where either is a figure is two rows' cells (a bill's
                // "Brought forward" row under its last item, each with its amount)
                let keyed = |r: &[Cell]| r.first().is_some_and(|c| !c.text.trim().is_empty());
                let filled = |c: &Cell| !c.text.trim().is_empty();
                let figure = |c: &Cell| crate::as_xlsx::figure_core(&c.text).is_some();
                let goes_on = |a: &[Cell], b: &[Cell]| {
                    a.len() == b.len()
                        && a.iter().zip(b).all(|(x, y)| x.span == y.span && !(filled(x) && filled(y) && (figure(x) || figure(y))))
                        && keyed(a)
                        && !keyed(b)
                        && b.iter().any(filled)
                };
                // (an empty row, a gap between a page's boxes, has no key and asks for none)
                let blank = |r: &[Cell]| r.iter().all(|c| c.text.trim().is_empty());
                let body_keyed =
                    table.rows.iter().skip(table.header_rows).all(|r| keyed(r) || blank(r)) && rows.iter().skip(1).all(|r| keyed(r) || blank(r));
                if let Some(last) = table.rows.last_mut()
                    && let Some(first) = rows.first()
                {
                    if halves(last, first) {
                        for (cell, other) in last.iter_mut().zip(rows.remove(0)) {
                            if cell.text.is_empty() {
                                *cell = Cell { fill: cell.fill.or(other.fill), ..other };
                            }
                        }
                    } else if body_keyed && goes_on(last, first) {
                        for (cell, other) in last.iter_mut().zip(rows.remove(0)) {
                            match (cell.text.trim().is_empty(), other.text.trim().is_empty()) {
                                (_, true) => {}
                                (true, false) => *cell = Cell { fill: cell.fill.or(other.fill), ..other },
                                (false, false) => {
                                    // as a cell's lines run on: with a space, or straight on after a line-end hyphen
                                    if !hyphen_runs_on(&cell.text) && !cell.text.ends_with(char::is_whitespace) {
                                        cell.text.push(' ');
                                    }
                                    cell.text.push_str(other.text.trim_start());
                                }
                            }
                        }
                    }
                }
                table.rows.extend(rows);
            } else if follows
                && matches!((out.last(), page_items.first()), (Some(Item::Para(a, 0)), Some(Item::Para(b, 0))) if runs_on(a, b))
                && let (Some(Item::Para(a, _)), Item::Para(b, _)) = (out.last_mut(), page_items.remove(0))
            {
                // WHIQ (item 79): a sentence the page break cut is one paragraph, as in the flowing text of Acrobat's export: the
                // page ends inside a sentence and the next page goes on in lower case
                let hyphen = a.last().is_some_and(|r| hyphen_runs_on(r.text.trim_end()));
                if let Some(last) = a.last_mut()
                    && !hyphen
                    && !last.text.ends_with(char::is_whitespace)
                {
                    last.text.push(' ');
                }
                a.extend(b);
            } else {
                out.push(Item::PageBreak);
            }
        }
        out.extend(page_items);
    }
    out
}

/// WHIQ (item 79): whether paragraph `b`, at the top of a page, goes on with `a`, at the foot of the page before: `a` ends inside
/// a sentence (not after ".", "!", "?", ":" or ";") and `b` starts with a lower-case letter.
fn runs_on(a: &[Run], b: &[Run]) -> bool {
    let end = a.iter().rev().map(|r| r.text.trim_end()).find(|t| !t.is_empty()).and_then(|t| t.chars().last());
    let start = b.iter().map(|r| r.text.trim_start()).find(|t| !t.is_empty()).and_then(|t| t.chars().next());
    end.is_some_and(|c| !matches!(c, '.' | '!' | '?' | ':' | ';')) && start.is_some_and(char::is_lowercase)
}

/// WHIQ (item 79): [`items`] without joining the pages: each page's own (an export with a sheet for each page). Its tables are
/// read with the pages either side in view (the rows a page break carried are rows).
pub(crate) fn page_items(pages: &[Page]) -> Vec<Vec<Item<'_>>> {
    layout_pages(pages, pages_tables(pages))
}

/// Each page's items, with its tables and the blocks they (or a running line) took.
fn layout_pages(pages: &[Page], found: Vec<(Vec<Table>, Vec<bool>)>) -> Vec<Vec<Item<'_>>> {
    let body = body_size(pages);
    let mut by_page = Vec::new();
    let mut found = found.into_iter();
    for p in pages {
        let (tables, consumed) = found.next().unwrap_or_default();
        // Blocks and images by their top edge, top to bottom.
        // A paragraph sits where its first run does: its other runs follow along its line and the
        // lines it wraps onto. WHIQ (item 79): a document with an outline has its headings from it (a paragraph that is a
        // bookmark's title, at the bookmark's level); without one they are judged from their type sizes.
        let mut parts: Vec<(f64, f64, Item)> = flowing_paragraphs(&p.blocks, &consumed, body)
            .into_iter()
            .filter_map(|runs| {
                let first = runs.first()?.block;
                let lvl = match &p.headings {
                    Some(titles) => outline_level(&runs, titles),
                    None => para_level(&runs, body),
                };
                Some((first.rect[3], first.rect[0], Item::Para(runs, lvl)))
            })
            .collect();
        parts.extend(tables.into_iter().map(|t| (t.rect[3], t.rect[0], Item::Table(t))));
        parts.extend(p.images.iter().map(|im| (im.rect[3], im.rect[0], Item::Img(im))));
        // Reading order: columns one after another (a recursive XY cut), top to bottom in each.
        let rects: Vec<[f64; 4]> = parts.iter().map(|(_, _, it)| item_rect(it)).collect();
        let order = reading_order(&rects);
        let mut slots: Vec<Option<Item>> = parts.into_iter().map(|x| Some(x.2)).collect();
        by_page.push(stacked(order.into_iter().filter_map(|i| slots.get_mut(i).and_then(Option::take)).collect()));
    }
    by_page
}

/// WHIQ (item 79): a running header or footer line: which, and which of its digit runs ("Page 3 of 8": the 3) differ from
/// page to page (a page number).
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Furniture {
    pub(crate) header: bool,
    pub(crate) varies: Vec<bool>,
}

/// A line's text as its repeats are matched: its spaces collapsed, its digits as "#".
fn running_key(t: &str) -> String {
    t.split_whitespace().collect::<Vec<_>>().join(" ").chars().map(|c| if c.is_ascii_digit() { '#' } else { c }).collect()
}

/// A text's digit runs, in order.
fn digit_runs(t: &str) -> Vec<&str> {
    t.split(|c: char| !c.is_ascii_digit()).filter(|d| !d.is_empty()).collect()
}

/// WHIQ (item 79): the running header and footer lines of `pages`, per page and block, as Acrobat's export finds them to take
/// them out of the flowing text: a line of text another page of these repeats at the same place (the same height and the same
/// left, right or middle, within the agreed column tolerance; its digits aside, "Page 3 of 8"), above everything else on its page
/// (a header) or below it (a footer). A page whose text all repeats (two copies of one page) has none: its text is its body.
pub(crate) fn running(pages: &[Page]) -> Vec<Vec<Option<Furniture>>> {
    running_in(pages, &pages_tables(pages))
}

/// [`running`] with the pages' tables found: a block a table holds is the table's, never a running line.
fn running_in(pages: &[Page], found: &[(Vec<Table>, Vec<bool>)]) -> Vec<Vec<Option<Furniture>>> {
    let key = |b: &Block| running_key(&b.text);
    let taken = |i: usize, k: usize| found.get(i).and_then(|f| f.1.get(k)).copied().unwrap_or(false);
    let mut by_key: HashMap<String, Vec<(usize, usize)>> = HashMap::new();
    for (i, p) in pages.iter().enumerate() {
        for (k, b) in p.blocks.iter().enumerate() {
            if upright(b.rotation) && !b.text.trim().is_empty() && !taken(i, k) {
                by_key.entry(key(b)).or_default().push((i, k));
            }
        }
    }
    let same_place = |a: &Block, b: &Block| {
        let near = |x: f64, y: f64| (x - y).abs() <= COL_TOL;
        near(a.rect[1], b.rect[1]) && (near(a.rect[0], b.rect[0]) || near(a.rect[2], b.rect[2]) || near(a.rect[0] + a.rect[2], b.rect[0] + b.rect[2]))
    };
    // each block repeated elsewhere, and which of its digit runs differ from a repeat's
    let mut repeated: Vec<Vec<Option<Vec<bool>>>> = pages.iter().map(|p| vec![None; p.blocks.len()]).collect();
    for spots in by_key.values_mut().filter(|v| v.iter().any(|s| s.0 != v[0].0)) {
        // by height: only the spots at one height are compared (a figure's shape, "#,###", recurs thousands of times in a bill)
        spots.sort_by(|a, b| pages[a.0].blocks[a.1].rect[1].total_cmp(&pages[b.0].blocks[b.1].rect[1]));
        for (n, &(i, k)) in spots.iter().enumerate() {
            let b = &pages[i].blocks[k];
            let y = b.rect[1];
            let from = spots[..n].iter().rposition(|s| pages[s.0].blocks[s.1].rect[1] < y - COL_TOL).map_or(0, |q| q + 1);
            let near = spots[from..].iter().take_while(|s| pages[s.0].blocks[s.1].rect[1] <= y + COL_TOL);
            for &(j, m) in near.filter(|s| s.0 != i) {
                let o = &pages[j].blocks[m];
                // a repeat: each digit run the same, or a page number (it goes up as the pages do: a carried-forward total at a
                // page's foot is the page's own text)
                let (mine, theirs) = (digit_runs(&b.text), digit_runs(&o.text));
                let step = i64::try_from(pages[i].number).ok().zip(i64::try_from(pages[j].number).ok()).map(|(a, b)| a - b);
                let counts = |x: &str, y: &str| x.parse::<i64>().ok().zip(y.parse::<i64>().ok()).zip(step).is_some_and(|((x, y), s)| x - y == s);
                if same_place(b, o) && mine.len() == theirs.len() && mine.iter().zip(&theirs).all(|(x, y)| x == y || counts(x, y)) {
                    let varies = repeated[i][k].get_or_insert_with(|| vec![false; mine.len()]);
                    for (n, (x, y)) in mine.iter().zip(&theirs).enumerate() {
                        if x != y {
                            varies[n] = true;
                        }
                    }
                }
            }
        }
    }
    pages
        .iter()
        .zip(repeated)
        .map(|(p, rep)| {
            let body: Vec<&Block> =
                p.blocks.iter().zip(&rep).filter(|(b, r)| r.is_none() && upright(b.rotation) && !b.text.trim().is_empty()).map(|(b, _)| b).collect();
            if body.is_empty() {
                return vec![None; p.blocks.len()];
            }
            let top = body.iter().map(|b| b.rect[3]).fold(f64::MIN, f64::max);
            let bottom = body.iter().map(|b| b.rect[1]).fold(f64::MAX, f64::min);
            p.blocks
                .iter()
                .zip(rep)
                .map(|(b, r)| {
                    let varies = r?;
                    if b.rect[1] >= top {
                        Some(Furniture { header: true, varies })
                    } else if b.rect[3] <= bottom {
                        Some(Furniture { header: false, varies })
                    } else {
                        None
                    }
                })
                .collect()
        })
        .collect()
}

/// WHIQ (item 79): the distinct texts of the running header and footer lines (as their first page prints them).
pub fn running_lines(pages: &[Page]) -> Vec<String> {
    let mut seen: Vec<String> = Vec::new();
    for (p, r) in pages.iter().zip(running(pages)) {
        for (b, f) in p.blocks.iter().zip(r) {
            if f.is_some() && !seen.iter().any(|t| running_key(t) == running_key(&b.text)) {
                seen.push(b.text.split_whitespace().collect::<Vec<_>>().join(" "));
            }
        }
    }
    seen
}

/// WHIQ (item 79): `t` on the column lines `lines` (each of its own among them, within the agreed column tolerance): each cell
/// spans the columns of `lines` between its own edges.
fn regrid(t: &mut Table, lines: &[f64]) {
    let own: Vec<f64> = t.cols.iter().copied().chain([t.rect[2]]).collect();
    let at = |x: f64| lines.iter().position(|l| (l - x).abs() <= COL_TOL).unwrap_or(lines.len() - 1);
    for row in &mut t.rows {
        let mut col = 0usize;
        for c in row.iter_mut() {
            let end = (col + c.span.max(1)).min(own.len() - 1);
            c.span = at(own[end]).saturating_sub(at(own[col])).max(1);
            col = end;
        }
    }
    t.cols = lines[..lines.len() - 1].to_vec();
    t.rect[0] = lines[0];
    t.rect[2] = lines[lines.len() - 1];
}

/// WHIQ (item 79): whether `b`, at the top of a page, goes on with `a`, at the foot of the page before: both read from their drawn
/// borders, and where they meet — `a`'s last row and `b`'s first — their cells' column lines are the same (the agreed column
/// tolerance) as far as the narrower reaches; the wider one's cells past it are empty (a title row over a bill reaching past its
/// last column leaves an empty band beside the body).
fn continues(a: &Table, b: &Table) -> bool {
    // a row's cells: (left, right, holds text)
    let cells = |t: &Table, row: &[Cell]| -> Vec<(f64, f64, bool)> {
        let mut at = 0usize;
        row.iter()
            .map(|c| {
                let left = t.cols.get(at).copied().unwrap_or(t.rect[2]);
                at += c.span.max(1);
                (left, t.cols.get(at).copied().unwrap_or(t.rect[2]), !c.text.trim().is_empty())
            })
            .collect()
    };
    let (Some(last), Some(first)) = (a.rows.last(), b.rows.first()) else { return false };
    let (x, y) = (cells(a, last), cells(b, first));
    let (Some(xr), Some(yr)) = (x.last().map(|c| c.1), y.last().map(|c| c.1)) else { return false };
    let right = xr.min(yr);
    let inside = |v: &[(f64, f64, bool)]| -> (Vec<(f64, f64, bool)>, bool) {
        (v.iter().copied().filter(|c| c.0 < right - COL_TOL).collect(), v.iter().any(|c| c.0 >= right - COL_TOL && c.2))
    };
    let ((x, x_past), (y, y_past)) = (inside(&x), inside(&y));
    a.ruled
        && b.ruled
        && !x_past
        && !y_past
        && x.len() == y.len()
        && x.iter().zip(&y).all(|(p, q)| (p.0 - q.0).abs() <= COL_TOL && (p.1.min(right) - q.1.min(right)).abs() <= COL_TOL)
}

/// WHIQ (point 126): drawn tables one under another on a page with the same columns and nothing between them but space are one
/// table: a sheet printed with an empty row between its groups (Excel draws no border round an empty row, so each group is a box
/// of its own) is one table, as it was one sheet; a gap a row high or more (within the column tolerance) is an empty row. A caption, a heading or any text
/// between them keeps them apart, and so does a second table that opens with a header of its own (the same words, a first row
/// shaded as the first table's, or bold words in more than one cell).
fn stacked(items: Vec<Item<'_>>) -> Vec<Item<'_>> {
    let edges = |t: &Table| t.cols.iter().copied().chain([t.rect[2]]).collect::<Vec<f64>>();
    let texts = |r: &[Cell]| r.iter().map(|c| c.text.trim().to_string()).collect::<Vec<_>>();
    let fills = |r: &[Cell]| r.iter().map(|c| c.fill.map(crate::as_docx::rgb8)).collect::<Vec<_>>();
    // a header of its own: the first table's header again, a first row shaded as the first table's, or a first row of bold
    // words in more than one cell (a group's heading is one cell across)
    let own_header = |a: &Table, b: &Table| match (a.rows.first(), b.rows.first()) {
        (Some(x), Some(y)) => {
            let filled: Vec<&Cell> = y.iter().filter(|c| !c.text.trim().is_empty()).collect();
            texts(x) == texts(y)
                || (fills(x) == fills(y) && fills(x).iter().any(Option::is_some))
                || (filled.len() > 1 && filled.iter().all(|c| c.bold))
        }
        _ => false,
    };
    let row_height = |t: &Table| (t.rect[3] - t.rect[1]) / t.rows.len().max(1) as f64;
    let mut out: Vec<Item<'_>> = Vec::with_capacity(items.len());
    for it in items {
        if let (Some(Item::Table(a)), Item::Table(b)) = (out.last_mut(), &it) {
            let (ea, eb) = (edges(a), edges(b));
            if a.ruled
                && b.ruled
                && ea.len() == eb.len()
                && ea.iter().zip(&eb).all(|(x, y)| (x - y).abs() <= COL_TOL)
                && a.rect[1] >= b.rect[3] - COL_TOL
                && !own_header(a, b)
            {
                let Item::Table(b) = it else { unreachable!() };
                if a.rect[1] - b.rect[3] + COL_TOL >= row_height(a).min(row_height(&b)) {
                    let size = a.rows.last().and_then(|r| r.first()).map_or(11.0, |c| c.size);
                    let gap = (0..a.cols.len())
                        .map(|_| Cell {
                            text: String::new(),
                            size,
                            bold: false,
                            italic: false,
                            color: [0.0; 3],
                            span: 1,
                            fill: None,
                            align: Align::Left,
                        })
                        .collect();
                    a.rows.push(gap);
                }
                a.rows.extend(b.rows);
                a.rect = [a.rect[0].min(b.rect[0]), b.rect[1].min(a.rect[1]), a.rect[2].max(b.rect[2]), a.rect[3].max(b.rect[3])];
                continue;
            }
        }
        out.push(it);
    }
    out
}

/// WHIQ (item 79): a paragraph's heading level from the document's own headings (its heading tags or its outline): the level of
/// the heading whose title it is (the text compared without its spaces and its case), 0 when it is none.
fn outline_level(runs: &[Run], titles: &[(String, u8)]) -> u8 {
    // without its spaces: a heading tag's text and the page's text break their words in their own places ("Contract &Price")
    let norm = |t: &str| t.chars().filter(|c| !c.is_whitespace()).flat_map(char::to_lowercase).collect::<String>();
    let text = norm(&runs.iter().map(|r| r.text.as_str()).collect::<String>());
    titles.iter().find(|(t, _)| norm(t) == text).map_or(0, |(_, l)| *l)
}

/// The box an item covers, [x0, y0, x1, y1] (y up).
fn item_rect(it: &Item<'_>) -> [f64; 4] {
    match it {
        Item::Para(runs, _) => runs
            .iter()
            .map(|r| r.block.rect)
            .fold([f64::MAX, f64::MAX, f64::MIN, f64::MIN], |a, b| [a[0].min(b[0]), a[1].min(b[1]), a[2].max(b[2]), a[3].max(b[3])]),
        Item::Table(t) => t.rect,
        Item::Img(im) => im.rect,
        Item::PageBreak => [0.0; 4],
    }
}

/// The narrowest vertical gutter between two columns, in points.
const MIN_GUTTER: f64 = 4.0;
/// How deep the cuts go before the rest is read top to bottom (bounded recursion).
const MAX_CUT_DEPTH: usize = 48;

/// The reading order of boxes [x0, y0, x1, y1] (y up) on one page: a recursive XY cut. Where a
/// vertical gutter that nothing crosses splits the boxes, the left side is read before the right
/// (two columns are read column by column); otherwise the widest horizontal gap splits them into
/// what is above and what is below (a title across both columns comes first). A split whose two
/// sides sit on the same lines (labels and their values, a form's rows) is not a column split.
/// What no cut splits is read top to bottom, left to right. Non-finite coordinates count as 0.
pub fn reading_order(rects: &[[f64; 4]]) -> Vec<usize> {
    let clean: Vec<[f64; 4]> = rects.iter().map(|r| r.map(|v| if v.is_finite() { v } else { 0.0 })).collect();
    let mut out = Vec::with_capacity(clean.len());
    cut(&clean, (0..clean.len()).collect(), 0, &mut out);
    out
}

fn by_position(rects: &[[f64; 4]], idx: &mut [usize]) {
    let at = |i: usize| rects.get(i).copied().unwrap_or([0.0; 4]);
    idx.sort_by(|&a, &b| at(b)[3].total_cmp(&at(a)[3]).then(at(a)[0].total_cmp(&at(b)[0])));
}

fn cut(rects: &[[f64; 4]], mut idx: Vec<usize>, depth: usize, out: &mut Vec<usize>) {
    if idx.len() <= 1 || depth >= MAX_CUT_DEPTH {
        by_position(rects, &mut idx);
        out.extend(idx);
        return;
    }
    let at = |i: usize| rects.get(i).copied().unwrap_or([0.0; 4]);
    // A vertical gutter: sorted by left edge, a box starting right of everything before it.
    idx.sort_by(|&a, &b| at(a)[0].total_cmp(&at(b)[0]));
    let mut best: Option<(f64, usize)> = None;
    let mut right = f64::MIN;
    for (k, &i) in idx.iter().enumerate() {
        let r = at(i);
        if k > 0 && r[0] - right >= MIN_GUTTER && best.is_none_or(|b| r[0] - right > b.0) {
            best = Some((r[0] - right, k));
        }
        right = right.max(r[2]);
    }
    if let Some((_, k)) = best {
        let (l, r) = idx.split_at(k);
        if !same_lines(rects, l, r) {
            let (l, r) = (l.to_vec(), r.to_vec());
            cut(rects, l, depth + 1, out);
            cut(rects, r, depth + 1, out);
            return;
        }
    }
    // A horizontal gap: sorted by top edge, a box starting below everything above it.
    idx.sort_by(|&a, &b| at(b)[3].total_cmp(&at(a)[3]));
    let mut best: Option<(f64, usize)> = None;
    let mut bottom = f64::MAX;
    for (k, &i) in idx.iter().enumerate() {
        let r = at(i);
        if k > 0 && bottom - r[3] > 0.5 && best.is_none_or(|b| bottom - r[3] > b.0) {
            best = Some((bottom - r[3], k));
        }
        bottom = bottom.min(r[1]);
    }
    if let Some((_, k)) = best {
        let (u, d) = idx.split_at(k);
        let (u, d) = (u.to_vec(), d.to_vec());
        cut(rects, u, depth + 1, out);
        cut(rects, d, depth + 1, out);
        return;
    }
    by_position(rects, &mut idx);
    out.extend(idx);
}

/// Whether the two sides are rows of labels and values rather than two columns of text: one
/// side much narrower than the other (under 40% of its width) and most boxes of the smaller side
/// with a box on the other side starting on the same line (tops within 2 points). Columns of
/// similar width are columns even when their lines line up (a scan's lines, side by side).
fn same_lines(rects: &[[f64; 4]], a: &[usize], b: &[usize]) -> bool {
    let top = |i: &usize| rects.get(*i).map_or(0.0, |r| r[3]);
    let span = |side: &[usize]| {
        let (l, r) = side.iter().filter_map(|i| rects.get(*i)).fold((f64::MAX, f64::MIN), |(l, r), x| (l.min(x[0]), r.max(x[2])));
        (r - l).max(0.0)
    };
    let (wa, wb) = (span(a), span(b));
    if wa.min(wb) >= 0.4 * wa.max(wb) {
        return false;
    }
    let (small, big) = if a.len() <= b.len() { (a, b) } else { (b, a) };
    if small.is_empty() {
        return false;
    }
    let paired = small.iter().filter(|s| big.iter().any(|g| (top(s) - top(g)).abs() < 2.0)).count();
    paired * 2 > small.len()
}
