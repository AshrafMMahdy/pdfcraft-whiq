//! WHIQ (item 75): the lines a scanned page prints — a table's borders in the picture — so the bordered-table reader reads a
//! scanned table as it reads a drawn one (Acrobat's export recognises tables on scans).
//!
//! Every measure is the page's own: no length, thickness, grey level or angle is fixed here.
//! - What is darker than its surroundings and thinner than the words' middle height is found with a black top-hat (the grey
//!   page closed over a square that size, less the page): lines, where they cross too, and letters show, against paper or
//!   against the tint they are printed on; tinted rows and filled bands do not, a row being taller than its text. On
//!   dark ground (a band with white letters, where the same square is darker than the page's split between ink and the rest)
//!   the dark between the letters is ground, not a line; there a line is a light thin mark (a white top-hat: a header's white
//!   separators), and the band's edge, where its dark meets the light, is a line too (the dark pixel at the meeting and the one
//!   before it: a scan's soft edge has a pixel between that falls either side of the split). Features are
//!   told from their ground by Otsu's split of the top-hat, taken twice (the second, among the lower values, keeps a light grey
//!   border beside black text).
//! - A piece of a line is a straight run longer than the tallest word in its rows (no letter's stroke is longer than its word
//!   is tall; where no word lies in its rows there is no letter, and it outgrows the shortest word), so a line set a little
//!   askew, which prints as steps, is still found as its steps. Pieces that touch row to row (column to column) are one line; a level line is longer than the widest word in
//!   its columns, a plumb one than the tallest in its rows (no word is), and both thinner than the words' middle height.
//! - The page's tilt is the middle slope of its lines; the lines are turned level by it, and [`Straight`] turns the words the
//!   same way, so words and lines meet as they were printed.

/// What the picture of a page prints: its lines, level or plumb (`[x0, y0, x1, y1]` in the page's visible points, y up), and how
/// to turn the page's words as the lines were turned.
pub struct ScanLines {
    pub rules: Vec<[f64; 4]>,
    pub straight: Straight,
}

/// The turn that levels the page's lines (none when the page is level): applied to a point in the page's visible points.
#[derive(Clone, Copy, Debug)]
pub struct Straight {
    cos: f64,
    sin: f64,
    /// The turn's centre, in visible points (y up).
    centre: [f64; 2],
}

impl Straight {
    pub fn none() -> Self {
        Straight { cos: 1.0, sin: 0.0, centre: [0.0, 0.0] }
    }

    /// Whether the page was found askew (its words are to be turned too).
    pub fn turns(&self) -> bool {
        self.sin != 0.0
    }

    /// `p` (visible points, y up) turned as the lines were.
    pub fn point(&self, p: [f64; 2]) -> [f64; 2] {
        let (dx, dy) = (p[0] - self.centre[0], p[1] - self.centre[1]);
        [self.centre[0] + dx * self.cos - dy * self.sin, self.centre[1] + dx * self.sin + dy * self.cos]
    }

    /// A word's box turned: its middle moves, its size stays.
    pub fn rect(&self, r: [f64; 4]) -> [f64; 4] {
        let [x, y] = self.point([(r[0] + r[2]) / 2.0, (r[1] + r[3]) / 2.0]);
        let (hw, hh) = ((r[2] - r[0]) / 2.0, (r[3] - r[1]) / 2.0);
        [x - hw, y - hh, x + hw, y + hh]
    }
}

/// One straight run: its row (column) and its span `[from, to)` along it.
#[derive(Clone, Copy)]
struct Piece {
    at: usize,
    from: usize,
    to: usize,
}

/// A line found: its pieces' span along it, its middle across it as a straight fit (`across = a + slope × along`), how
/// thick it is (pixels per pixel of length).
struct Found {
    from: f64,
    to: f64,
    a: f64,
    slope: f64,
    thick: f64,
}

/// The runs of `on` longer than `longer` along each of `n_lines` lines of `n_along` pixels.
fn runs(n_lines: usize, n_along: usize, longer: f64, on: impl Fn(usize, usize) -> bool) -> Vec<Piece> {
    let mut out = Vec::new();
    for line in 0..n_lines {
        let mut start: Option<usize> = None;
        for i in 0..=n_along {
            let d = i < n_along && on(line, i);
            match (d, start) {
                (true, None) => start = Some(i),
                (false, Some(s)) => {
                    if (i - s) as f64 > longer {
                        out.push(Piece { at: line, from: s, to: i });
                    }
                    start = None;
                }
                _ => {}
            }
        }
    }
    out
}

/// The lines the picture prints. `rgba`: the rendered page (premultiplied RGBA8, row-major, `width` × `height` pixels) at
/// `scale` pixels per point; `page_height`: the page's visible height in points; `words`: the page's words (visible points, y
/// up), whose sizes measure what a line is. Nothing when the page has no words or no ink to tell from paper.
pub fn scan_lines(rgba: &[u8], width: usize, height: usize, scale: f64, page_height: f64, words: &[[f64; 4]]) -> ScanLines {
    let none = ScanLines { rules: Vec::new(), straight: Straight::none() };
    if words.is_empty() || width == 0 || height == 0 || rgba.len() < width.saturating_mul(height).saturating_mul(4) || !(scale > 0.0) {
        return none;
    }
    // the words' boxes and measures, in pixels (y down)
    let boxes: Vec<[f64; 4]> =
        words.iter().map(|w| [w[0] * scale, (page_height - w[3]) * scale, w[2] * scale, (page_height - w[1]) * scale]).collect();
    let widest = boxes.iter().map(|b| b[2] - b[0]).fold(0.0, f64::max);
    let tallest = boxes.iter().map(|b| b[3] - b[1]).fold(0.0, f64::max);
    let shortest = boxes.iter().map(|b| b[3] - b[1]).fold(f64::INFINITY, f64::min);
    let mut heights: Vec<f64> = boxes.iter().map(|b| b[3] - b[1]).collect();
    heights.sort_by(f64::total_cmp);
    let middle_height = heights[heights.len() / 2];
    // what a run must outgrow: a piece, the tallest word in its rows (no letter's stroke is longer than its word is tall); a
    // line, besides, the widest word in its columns (level) or the tallest in its rows (plumb) — no word is longer — so a header
    // band's separators, longer than its words but shorter than the page's title, are lines; a line where no word lies there,
    // the page's tallest (widest) word
    let tallest_in_rows = |from: f64, to: f64| boxes.iter().filter(|b| b[1] < to && b[3] > from).map(|b| b[3] - b[1]).reduce(f64::max);
    let plumb_bar = |from: f64, to: f64| tallest_in_rows(from, to).unwrap_or(tallest);
    // a piece where no word lies in its rows is no letter's stroke: it outgrows the shortest word (a table's row line runs between
    // its text rows, and laid askew prints as steps shorter than the page's title is tall)
    let piece_bar = |from: f64, to: f64| tallest_in_rows(from, to).unwrap_or(shortest);
    let level_bar = |from: f64, to: f64| boxes.iter().filter(|b| b[0] < to && b[2] > from).map(|b| b[2] - b[0]).reduce(f64::max).unwrap_or(widest);
    // grey levels (Rec. 601 luma); ink against paper
    let grey: Vec<u8> = rgba
        .chunks_exact(4)
        .take(width * height)
        .map(|p| ((u32::from(p[0]) * 299 + u32::from(p[1]) * 587 + u32::from(p[2]) * 114) / 1000) as u8)
        .collect();
    // what is darker than its surroundings and thinner than the words' middle height (a black top-hat: the grey page closed
    // over a square that size, less the page): lines, where they cross, and letters show; tints, filled rows and bands do not,
    // a row being taller than its text (a big title's height would take a whole tinted header row for a mark)
    let half = (middle_height.ceil() as usize).div_ceil(2);
    let closed = {
        let a = sliding_2d(&grey, width, height, half, true);
        sliding_2d(&a, width, height, half, false)
    };
    let tophat: Vec<u8> = closed.iter().zip(&grey).map(|(c, g)| c.saturating_sub(*g)).collect();
    drop(closed);
    let Some(split) = feature_split(&tophat) else { return none };
    // on dark ground (a filled band with white letters) the dark between the letters is ground, not a line: a feature counts
    // where its surroundings (the same square) are on the light side of the page's split between ink and the rest
    let mut hist = [0u64; 256];
    for &g in &grey {
        hist[g as usize] += 1;
    }
    let Some(light) = otsu(&hist, 0, 256) else { return none };
    let light_ground = lighter_around(&grey, width, height, half, light);
    // on dark ground a line is a light thin mark (a white top-hat: the page less the page opened over the same square): the
    // separators of a header printed white on a dark band
    let opened = {
        let a = sliding_2d(&grey, width, height, half, false);
        sliding_2d(&a, width, height, half, true)
    };
    let white: Vec<u8> = grey.iter().zip(&opened).map(|(g, o)| g.saturating_sub(*o)).collect();
    drop(opened);
    let white_split = feature_split(&white);
    let feature: Vec<bool> =
        (0..grey.len()).map(|i| if light_ground[i] { tophat[i] >= split } else { white_split.is_some_and(|s| white[i] >= s) }).collect();
    drop((tophat, light_ground, white));
    // and where dark ground meets light, the band's edge is a line too: the dark pixel at the meeting, and the one before it
    // (a scan's soft edge has a pixel between dark and light that falls either side of the split, so the meeting moves between
    // two rows from pixel to pixel; the dark pixel before it is at the meeting either way)
    let dark = |i: usize| grey[i] < light;
    let edge_level = |x: usize, y: usize| {
        let i = y * width + x;
        dark(i) && (1..=2).any(|d| (y + d < height && !dark(i + d * width)) || (y >= d && !dark(i - d * width)))
    };
    let edge_plumb = |x: usize, y: usize| {
        let i = y * width + x;
        dark(i) && (1..=2).any(|d| (x + d < width && !dark(i + d)) || (x >= d && !dark(i - d)))
    };
    // the runs no letter's stroke could outgrow first (the shortest word there is), then each against the words in its rows (a
    // level piece's stroke would be a letter's of a word in its row: a line laid askew prints as steps, each shorter than the
    // words it runs beside, yet longer than their letters)
    let mut rows = runs(height, width, shortest, |y, x| feature[y * width + x] || edge_level(x, y));
    rows.retain(|p| (p.to - p.from) as f64 > piece_bar(p.at as f64, p.at as f64 + 1.0));
    let mut cols = runs(width, height, shortest, |x, y| feature[y * width + x] || edge_plumb(x, y));
    cols.retain(|p| (p.to - p.from) as f64 > piece_bar(p.from as f64, p.to as f64));
    let level: Vec<Found> = lines_of(&rows).into_iter().filter(|f| f.to - f.from > level_bar(f.from, f.to) && f.thick < middle_height).collect();
    let plumb: Vec<Found> = lines_of(&cols).into_iter().filter(|f| f.to - f.from > plumb_bar(f.from, f.to) && f.thick < middle_height).collect();
    if level.is_empty() && plumb.is_empty() {
        return none;
    }
    // the tilt: the middle of the lines' slopes, each weighted by its length (a level line's slope, a plumb line's the other
    // way round), as its tangent
    let mut slopes: Vec<(f64, f64)> = level.iter().map(|f| (f.slope, f.to - f.from)).chain(plumb.iter().map(|f| (-f.slope, f.to - f.from))).collect();
    slopes.sort_by(|a, b| a.0.total_cmp(&b.0));
    let half = slopes.iter().map(|s| s.1).sum::<f64>() / 2.0;
    let mut seen = 0.0;
    let tan = slopes
        .iter()
        .find(|s| {
            seen += s.1;
            seen >= half
        })
        .map_or(0.0, |s| s.0);
    // in pixels (y down) a line askew by θ climbs tan θ per pixel; turning by −θ levels it (in visible points, y up, a turn
    // by +θ)
    let (sin, cos) = tan.atan().sin_cos();
    let centre_px = [width as f64 / 2.0, height as f64 / 2.0];
    let turn_px = |x: f64, y: f64| -> [f64; 2] {
        let (dx, dy) = (x - centre_px[0], y - centre_px[1]);
        [centre_px[0] + dx * cos + dy * sin, centre_px[1] - dx * sin + dy * cos]
    };
    let to_page = |p: [f64; 2]| [p[0] / scale, page_height - p[1] / scale];
    let mut rules = Vec::new();
    for f in &level {
        let a = turn_px(f.from, f.a + f.slope * f.from);
        let b = turn_px(f.to, f.a + f.slope * f.to);
        let y = (a[1] + b[1]) / 2.0;
        let (p, q) = (to_page([a[0], y]), to_page([b[0], y]));
        rules.push([p[0], p[1], q[0], p[1]]);
    }
    for f in &plumb {
        let a = turn_px(f.a + f.slope * f.from, f.from);
        let b = turn_px(f.a + f.slope * f.to, f.to);
        let x = (a[0] + b[0]) / 2.0;
        let (p, q) = (to_page([x, a[1]]), to_page([x, b[1]]));
        rules.push([p[0], q[1], p[0], p[1]]);
    }
    let straight =
        if sin == 0.0 { Straight::none() } else { Straight { cos, sin, centre: [centre_px[0] / scale, page_height - centre_px[1] / scale] } };
    ScanLines { rules, straight }
}

/// Where a feature parts from its ground in a top-hat: Otsu's split of the values, then Otsu's split again among the lower
/// ones (the ground from faint features: a light grey border beside black text). `None` when there is no feature.
fn feature_split(values: &[u8]) -> Option<u8> {
    let mut hist = [0u64; 256];
    for &v in values {
        hist[v as usize] += 1;
    }
    let first = otsu(&hist, 0, 256)?;
    Some(otsu(&hist, 0, usize::from(first)).unwrap_or(first))
}

/// Otsu's split of the values in `[from, to)`: the first value of the upper of the two groups that best part them. `None`
/// when they are one value.
fn otsu(hist: &[u64; 256], from: usize, to: usize) -> Option<u8> {
    let at = |g: usize| if g >= from && g < to { hist[g] } else { 0 };
    let total = (0..256).map(at).sum::<u64>() as f64;
    let sum_all: f64 = (0..256).map(|g| g as f64 * at(g) as f64).sum();
    let (mut w_low, mut sum_low) = (0.0, 0.0);
    // the best split, and the last level with the same score: when no value lies between two groups every level in the gap
    // parts them alike, and the split is the middle of the gap
    let mut best: Option<(f64, usize, usize)> = None;
    for g in 0..255usize {
        let n = at(g);
        w_low += n as f64;
        sum_low += g as f64 * n as f64;
        let w_high = total - w_low;
        if w_low == 0.0 || w_high == 0.0 {
            continue;
        }
        let between = w_low * w_high * (sum_low / w_low - (sum_all - sum_low) / w_high).powi(2);
        match best {
            Some((b, first, _)) if between == b => best = Some((b, first, g + 1)),
            Some((b, ..)) if between <= b => {}
            _ => best = Some((between, g + 1, g + 1)),
        }
    }
    best.map(|(_, first, last)| ((first + last) / 2) as u8)
}

/// Whether the mean grey within `half` pixels each side of each pixel (a square window, cut at the page's edges) is `light` or
/// lighter: integer sums along rows, then down one column at a time, so a large page costs a few bytes a pixel.
fn lighter_around(grey: &[u8], width: usize, height: usize, half: usize, light: u8) -> Vec<bool> {
    let mut rows = vec![0u32; grey.len()];
    let mut prefix = vec![0u64; width.max(height) + 1];
    for y in 0..height {
        let line = &grey[y * width..(y + 1) * width];
        for x in 0..width {
            prefix[x + 1] = prefix[x] + u64::from(line[x]);
        }
        for x in 0..width {
            let (lo, hi) = (x.saturating_sub(half), (x + half + 1).min(width));
            // at most 255 × the window's width
            rows[y * width + x] = u32::try_from(prefix[hi] - prefix[lo]).unwrap_or(u32::MAX);
        }
    }
    let mut out = vec![false; grey.len()];
    for x in 0..width {
        for y in 0..height {
            prefix[y + 1] = prefix[y] + u64::from(rows[y * width + x]);
        }
        let across = ((x + half + 1).min(width) - x.saturating_sub(half)) as u64;
        for y in 0..height {
            let (lo, hi) = (y.saturating_sub(half), (y + half + 1).min(height));
            out[y * width + x] = prefix[hi] - prefix[lo] >= u64::from(light) * across * (hi - lo) as u64;
        }
    }
    out
}

/// The lightest (`lightest`) or darkest of the grey page within `half` pixels each side, along rows and down columns (a
/// square window).
fn sliding_2d(grey: &[u8], width: usize, height: usize, half: usize, lightest: bool) -> Vec<u8> {
    let mut out = vec![0u8; grey.len()];
    let mut line_out = vec![0u8; width.max(height)];
    for y in 0..height {
        sliding(&grey[y * width..(y + 1) * width], half, lightest, &mut line_out[..width]);
        out[y * width..(y + 1) * width].copy_from_slice(&line_out[..width]);
    }
    let mut col = vec![0u8; height];
    for x in 0..width {
        for y in 0..height {
            col[y] = out[y * width + x];
        }
        sliding(&col, half, lightest, &mut line_out[..height]);
        for y in 0..height {
            out[y * width + x] = line_out[y];
        }
    }
    out
}

/// The lightest (`lightest`) or darkest of `v` within `half` places each side of each place, into `out` (a sliding window,
/// kept with a queue of the candidates).
fn sliding(v: &[u8], half: usize, lightest: bool, out: &mut [u8]) {
    let better = |a: u8, b: u8| if lightest { a >= b } else { a <= b };
    let mut queue: std::collections::VecDeque<usize> = std::collections::VecDeque::new();
    let n = v.len();
    let mut next = 0usize;
    for i in 0..n {
        let hi = (i + half).min(n - 1);
        while next <= hi {
            while queue.back().is_some_and(|&b| better(v[next], v[b])) {
                queue.pop_back();
            }
            queue.push_back(next);
            next += 1;
        }
        while queue.front().is_some_and(|&f| f + half < i) {
            queue.pop_front();
        }
        out[i] = queue.front().map_or(v[i], |&f| v[f]);
    }
}

fn find(parent: &mut [usize], mut i: usize) -> usize {
    while parent[i] != i {
        parent[i] = parent[parent[i]];
        i = parent[i];
    }
    i
}

/// Joins (in `parent`) the pieces on neighbouring rows (columns) whose spans touch. `pieces` come row by row, in order along.
fn join_touching(pieces: &[Piece], parent: &mut [usize]) {
    let mut start_of_prev = 0usize;
    let mut start = 0usize;
    while start < pieces.len() {
        let at = pieces[start].at;
        let end = pieces[start..].iter().position(|p| p.at != at).map_or(pieces.len(), |k| start + k);
        if start > 0 && pieces[start - 1].at + 1 == at {
            let mut j = start_of_prev;
            for i in start..end {
                while j < start && pieces[j].to < pieces[i].from {
                    j += 1;
                }
                let mut k = j;
                while k < start && pieces[k].from <= pieces[i].to {
                    let (a, b) = (find(parent, i), find(parent, k));
                    parent[a.max(b)] = a.min(b);
                    k += 1;
                }
            }
        }
        start_of_prev = start;
        start = end;
    }
}

/// The lines the pieces make: pieces on neighbouring rows (columns) whose spans touch are one line.
fn lines_of(pieces: &[Piece]) -> Vec<Found> {
    let mut parent: Vec<usize> = (0..pieces.len()).collect();
    join_touching(pieces, &mut parent);
    let mut groups: std::collections::BTreeMap<usize, Vec<usize>> = std::collections::BTreeMap::new();
    for i in 0..pieces.len() {
        let r = find(&mut parent, i);
        groups.entry(r).or_default().push(i);
    }
    groups
        .values()
        .map(|g| {
            let from = g.iter().map(|&i| pieces[i].from).min().unwrap_or(0) as f64;
            let to = g.iter().map(|&i| pieces[i].to).max().unwrap_or(0) as f64;
            // a straight fit of the pieces' middles, each weighted by its length
            let (mut sw, mut sx, mut sy, mut sxx, mut sxy) = (0.0, 0.0, 0.0, 0.0, 0.0);
            for &i in g {
                let p = pieces[i];
                let w = (p.to - p.from) as f64;
                let x = (p.from + p.to) as f64 / 2.0;
                let y = p.at as f64 + 0.5;
                sw += w;
                sx += w * x;
                sy += w * y;
                sxx += w * x * x;
                sxy += w * x * y;
            }
            let det = sw * sxx - sx * sx;
            let slope = if det > 0.0 { (sw * sxy - sx * sy) / det } else { 0.0 };
            let a = (sy - slope * sx) / sw;
            Found { from, to, a, slope, thick: sw / (to - from).max(1.0) }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A 300 × 200 pt page at 2 px/pt, white, with a ruled grid (columns at `cols`, rows at `rows`, points from the top-left),
    /// its lines `ink` grey and 2 px thick, the whole turned by `turn` radians about the middle; `paint` draws more before the
    /// lines (tints, bands), in the unturned page's pixels.
    fn page(cols: &[f64], rows: &[f64], ink: u8, turn: f64, paint: &dyn Fn(f64, f64) -> Option<u8>) -> Vec<u8> {
        let (w, h) = (600usize, 400usize);
        let (c, s) = (turn.cos(), turn.sin());
        let mut out = vec![255u8; w * h * 4];
        for y in 0..h {
            for x in 0..w {
                // the unturned point this pixel shows
                let (dx, dy) = (x as f64 + 0.5 - 300.0, y as f64 + 0.5 - 200.0);
                let (u, v) = (300.0 + dx * c + dy * s, 200.0 - dx * s + dy * c);
                let (left, right, top, bottom) = (cols[0] * 2.0, cols[cols.len() - 1] * 2.0, rows[0] * 2.0, rows[rows.len() - 1] * 2.0);
                let inside = u >= left - 1.0 && u <= right + 1.0 && v >= top - 1.0 && v <= bottom + 1.0;
                let on_line = inside && (cols.iter().any(|k| (u - k * 2.0).abs() < 1.0) || rows.iter().any(|k| (v - k * 2.0).abs() < 1.0));
                let g = if on_line { Some(ink) } else { paint(u, v) };
                if let Some(g) = g {
                    out[(y * w + x) * 4..(y * w + x) * 4 + 3].fill(g);
                }
                out[(y * w + x) * 4 + 3] = 255;
            }
        }
        out
    }

    /// Words 30 × 8 pt (their sizes are what measure a line), somewhere on the page.
    fn words() -> Vec<[f64; 4]> {
        vec![[30.0, 150.0, 60.0, 158.0], [110.0, 150.0, 140.0, 158.0], [190.0, 120.0, 220.0, 128.0]]
    }

    const COLS: [f64; 4] = [20.0, 100.0, 180.0, 260.0];
    const ROWS: [f64; 5] = [20.0, 50.0, 80.0, 110.0, 140.0];

    fn level_ys(found: &ScanLines) -> Vec<f64> {
        let mut ys: Vec<f64> = found.rules.iter().filter(|r| r[1] == r[3] && r[2] - r[0] > 200.0).map(|r| 200.0 - r[1]).collect();
        ys.sort_by(f64::total_cmp);
        ys
    }

    fn plumb_xs(found: &ScanLines) -> Vec<f64> {
        let mut xs: Vec<f64> = found.rules.iter().filter(|r| r[0] == r[2] && r[3] - r[1] > 100.0).map(|r| r[0]).collect();
        xs.sort_by(f64::total_cmp);
        xs
    }

    fn near(got: &[f64], want: &[f64]) -> bool {
        got.len() == want.len() && got.iter().zip(want).all(|(a, b)| (a - b).abs() <= 1.0)
    }

    #[test]
    fn a_printed_grid_is_found_as_its_lines() {
        let px = page(&COLS, &ROWS, 60, 0.0, &|_, _| None);
        let found = scan_lines(&px, 600, 400, 2.0, 200.0, &words());
        assert!(near(&level_ys(&found), &ROWS), "{:?}", level_ys(&found));
        assert!(near(&plumb_xs(&found), &COLS), "{:?}", plumb_xs(&found));
        assert!(!found.straight.turns());
    }

    #[test]
    fn a_grid_laid_askew_is_found_level_and_its_words_turned_with_it() {
        let turn = 0.8f64.to_radians();
        let px = page(&COLS, &ROWS, 60, turn, &|_, _| None);
        // a word in the middle of the cell under column 2, row 2, where the askew page shows it
        let (u, v) = (140.0, 65.0);
        let (dx, dy) = (u * 2.0 - 300.0, v * 2.0 - 200.0);
        let (x, y) = ((300.0 + dx * turn.cos() - dy * turn.sin()) / 2.0, (200.0 + dx * turn.sin() + dy * turn.cos()) / 2.0);
        let mut ws = words();
        let word = [x - 15.0, 200.0 - y - 4.0, x + 15.0, 200.0 - y + 4.0];
        ws.push(word);
        let found = scan_lines(&px, 600, 400, 2.0, 200.0, &ws);
        assert!(found.straight.turns());
        assert!(near(&level_ys(&found), &ROWS), "{:?}", level_ys(&found));
        assert!(near(&plumb_xs(&found), &COLS), "{:?}", plumb_xs(&found));
        let r = found.straight.rect(word);
        let (mx, my) = ((r[0] + r[2]) / 2.0, 200.0 - (r[1] + r[3]) / 2.0);
        assert!((mx - u).abs() < 1.0 && (my - v).abs() < 1.0, "the word lands at {mx}, {my}");
    }

    #[test]
    fn a_grid_laid_askew_keeps_its_row_lines_beside_a_wide_word() {
        // a description 75 pt wide in the first column: the askew lines' steps (about 70 pt at 0.8°) are shorter than it
        let px = page(&COLS, &ROWS, 60, 0.8f64.to_radians(), &|_, _| None);
        let mut ws = words();
        ws.push([22.0, 112.0, 97.0, 120.0]);
        let found = scan_lines(&px, 600, 400, 2.0, 200.0, &ws);
        assert!(near(&level_ys(&found), &ROWS), "{:?}", level_ys(&found));
        // each row line reaches the first column
        for r in found.rules.iter().filter(|r| r[1] == r[3] && r[2] - r[0] > 200.0) {
            assert!(r[0] < 25.0, "a row line starts at {}", r[0]);
        }
    }

    #[test]
    fn a_light_grey_border_is_found_through_the_tint_it_crosses() {
        // the second row tinted very light, the borders light grey
        let px = page(&COLS, &ROWS, 200, 0.0, &|u, v| (v > 100.0 && v < 160.0 && u > 40.0 && u < 520.0).then_some(238));
        let found = scan_lines(&px, 600, 400, 2.0, 200.0, &words());
        assert!(near(&level_ys(&found), &ROWS), "{:?}", level_ys(&found));
        assert!(near(&plumb_xs(&found), &COLS), "{:?}", plumb_xs(&found));
    }

    #[test]
    fn a_dark_header_bands_light_separators_are_lines_beside_a_taller_title() {
        // the grid's first row a dark band, its borders light grey (so the band's light bottom border is a step no top-hat
        // sees, and the separators break there), the page's title 45 pt tall: taller than the 30 pt band
        let px = page(&COLS, &ROWS, 200, 0.0, &|u, v| (v >= 40.0 && v < 100.0 && u >= 40.0 && u < 520.0).then_some(40));
        let mut ws = words();
        ws.push([30.0, 5.0, 250.0, 50.0]);
        let found = scan_lines(&px, 600, 400, 2.0, 200.0, &ws);
        // every column's line runs through the band (35 pt from the top) and through the rows under it (100 pt)
        for c in COLS {
            for at in [165.0, 100.0] {
                let through = found.rules.iter().any(|r| r[0] == r[2] && (r[0] - c).abs() <= 1.0 && r[1] < at && r[3] > at);
                assert!(through, "no line at {c} through {at}: {:?}", found.rules);
            }
        }
    }

    #[test]
    fn the_dark_between_a_white_titles_letters_is_no_line() {
        // a dark band above the grid, its white letters 12 px tall, drawn as strokes 2 px wide (a quarter of the text's width)
        let band = |u: f64, v: f64| {
            if !(v >= 4.0 && v < 34.0 && u >= 40.0 && u < 520.0) {
                return None;
            }
            let letter = v >= 13.0 && v < 25.0 && u >= 60.0 && u < 500.0 && ((u - 60.0) % 8.0) < 2.0;
            Some(if letter { 255 } else { 40 })
        };
        let px = page(&COLS, &ROWS, 60, 0.0, &band);
        let found = scan_lines(&px, 600, 400, 2.0, 200.0, &words());
        // no plumb line in the band but its two sides
        for r in &found.rules {
            let in_band = r[0] == r[2] && 200.0 - r[3] < 18.0;
            assert!(!in_band || (r[0] - 20.0).abs() <= 1.0 || (r[0] - 260.0).abs() <= 1.0, "a line in the band: {r:?}");
        }
        assert!(near(&plumb_xs(&found), &COLS), "{:?}", plumb_xs(&found));
    }
}
