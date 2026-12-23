//! WHIQ (point 126): the edges of filled boxes that a page does not show. Word shades each paragraph of a shaded table cell with
//! a box of its own, the colour of the cell's box beneath it: the inner box's edges are drawn colour on the same colour, and are
//! no line. Read as lines, they cut a dark header into extra columns and rows, and the table was not read as a table. An edge of a
//! filled area is hidden when other boxes of its colour cover both its sides along its whole length (a box drawn across it, or
//! boxes meeting over it). A border drawn as a thin box (no wider than the export's column tolerance across) is a line, never
//! hidden: white borders over a dark table on a white page are seen. Each hidden edge is counted, so a border stroked along the
//! same edge stays.

use std::collections::HashMap;

/// An edge as the page's geometry stores it: level (`false`) at `at` from `from` to `to`, or upright (`true`) at `at`.
pub(crate) type EdgeKey = (bool, u64, u64, u64);

fn bits(v: f64) -> u64 {
    // -0.0 and 0.0 are one position
    (v + 0.0).to_bits()
}

/// The key of a straight segment (`None` when it is neither level nor upright).
pub(crate) fn key(a: [f64; 2], b: [f64; 2]) -> Option<EdgeKey> {
    if a[0] == b[0] {
        Some((true, bits(a[0]), bits(a[1].min(b[1])), bits(a[1].max(b[1]))))
    } else if a[1] == b[1] {
        Some((false, bits(a[1]), bits(a[0].min(b[0])), bits(a[0].max(b[0]))))
    } else {
        None
    }
}

/// The hidden edges of `fills` (box [x0, y0, x1, y1], colour), by [`key`], with how many filled areas draw each.
pub(crate) fn hidden_edges(fills: &[([f64; 4], [f64; 3])]) -> HashMap<EdgeKey, usize> {
    let mut out = HashMap::new();
    // one colour at a time, as a page shows them (8 bits a component: two fills a printer gives the same colour are one)
    let mut by_colour: std::collections::HashMap<[u8; 3], Vec<[f64; 4]>> = std::collections::HashMap::new();
    for (r, c) in fills {
        if r.iter().all(|v| v.is_finite()) && r[2] > r[0] && r[3] > r[1] {
            by_colour.entry(c.map(|v| (v.clamp(0.0, 1.0) * 255.0).round() as u8)).or_default().push(*r);
        }
    }
    let thin = |b: &[f64; 4]| (b[2] - b[0]).min(b[3] - b[1]) <= pdfcraft_export::COL_TOL;
    for boxes in by_colour.values().filter(|b| b.len() > 1) {
        // upright edges: across x, the boxes holding x inside them; along y, how much of the edge they cover
        for (k, x, y0, y1) in covered(boxes, |b| [b[0], b[1], b[2], b[3]]) {
            if !thin(&boxes[k]) {
                *out.entry((true, bits(x), bits(y0), bits(y1))).or_insert(0) += 1;
            }
        }
        // level edges: the same with the axes swapped
        for (k, y, x0, x1) in covered(boxes, |b| [b[1], b[0], b[3], b[2]]) {
            if !thin(&boxes[k]) {
                *out.entry((false, bits(y), bits(x0), bits(x1))).or_insert(0) += 1;
            }
        }
    }
    out
}

/// The edges of `boxes` across the first axis (each box's two, at `a0` and `a1`, running from `b0` to `b1` along the second) that
/// other boxes hold strictly inside them across the first axis and cover whole along the second. `axes` gives a box as
/// [a0, b0, a1, b1]. A sweep across the first axis with the covering counted along the second, `O(n log n)`.
fn covered(boxes: &[[f64; 4]], axes: impl Fn(&[f64; 4]) -> [f64; 4]) -> Vec<(usize, f64, f64, f64)> {
    let bx: Vec<[f64; 4]> = boxes.iter().map(&axes).collect();
    // the second axis cut at every box's ends: elementary pieces between neighbouring positions
    let mut cuts: Vec<f64> = bx.iter().flat_map(|b| [b[1], b[3]]).collect();
    cuts.sort_by(f64::total_cmp);
    cuts.dedup();
    let pieces = cuts.len().saturating_sub(1);
    if pieces == 0 {
        return Vec::new();
    }
    let idx = |v: f64| cuts.partition_point(|c| *c < v);
    // events at a position across: boxes that end there leave first, then the edges there are asked, then boxes that start
    // there come in (a box holds an edge only strictly inside it)
    enum Ev {
        Leave(usize),
        Ask(usize),
        Come(usize),
    }
    let mut ev: Vec<(f64, u8, Ev)> = Vec::with_capacity(bx.len() * 4);
    for (i, b) in bx.iter().enumerate() {
        ev.push((b[0], 2, Ev::Come(i)));
        ev.push((b[2], 0, Ev::Leave(i)));
        ev.push((b[0], 1, Ev::Ask(i * 2)));
        ev.push((b[2], 1, Ev::Ask(i * 2 + 1)));
    }
    ev.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
    let mut tree = MinAdd::new(pieces);
    let mut out = Vec::new();
    for (at, _, e) in ev {
        match e {
            Ev::Come(i) | Ev::Leave(i) => {
                let (l, r) = (idx(bx[i][1]), idx(bx[i][3]));
                if l < r {
                    tree.add(l, r, if matches!(e, Ev::Come(_)) { 1 } else { -1 });
                }
            }
            Ev::Ask(k) => {
                let b = bx[k / 2];
                let (l, r) = (idx(b[1]), idx(b[3]));
                if l < r && tree.min(l, r) > 0 {
                    out.push((k / 2, at, b[1], b[3]));
                }
            }
        }
    }
    out
}

/// Pieces `0..n` with a count each: add to a run of pieces, the least count over a run (a segment tree with lazy adds).
struct MinAdd {
    n: usize,
    min: Vec<i64>,
    add: Vec<i64>,
}

impl MinAdd {
    fn new(n: usize) -> Self {
        MinAdd { n, min: vec![0; 4 * n], add: vec![0; 4 * n] }
    }
    /// Adds `v` to pieces `l..r`.
    fn add(&mut self, l: usize, r: usize, v: i64) {
        self.add_at(1, 0, self.n, l, r, v);
    }
    fn add_at(&mut self, node: usize, lo: usize, hi: usize, l: usize, r: usize, v: i64) {
        if r <= lo || hi <= l {
            return;
        }
        if l <= lo && hi <= r {
            self.min[node] += v;
            self.add[node] += v;
            return;
        }
        let mid = (lo + hi) / 2;
        self.add_at(node * 2, lo, mid, l, r, v);
        self.add_at(node * 2 + 1, mid, hi, l, r, v);
        self.min[node] = self.add[node] + self.min[node * 2].min(self.min[node * 2 + 1]);
    }
    /// The least count over pieces `l..r`.
    fn min(&self, l: usize, r: usize) -> i64 {
        self.min_at(1, 0, self.n, l, r)
    }
    fn min_at(&self, node: usize, lo: usize, hi: usize, l: usize, r: usize) -> i64 {
        if r <= lo || hi <= l {
            return i64::MAX;
        }
        if l <= lo && hi <= r {
            return self.min[node];
        }
        let mid = (lo + hi) / 2;
        self.add[node] + self.min_at(node * 2, lo, mid, l, r).min(self.min_at(node * 2 + 1, mid, hi, l, r))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_edge_inside_a_box_of_its_colour_is_hidden_and_a_crossing_border_is_not() {
        let dark = [0.12, 0.22, 0.39];
        let black = [0.0; 3];
        let fills = vec![
            // a dark header cell, and the paragraph's shading inside it (Word)
            ([72.48, 677.58, 192.02, 719.52], dark),
            ([77.64, 694.56, 186.86, 719.52], dark),
            // a border drawn as a thin box crossing another (Excel): seen
            ([115.69, 100.0, 116.56, 400.0], black),
            ([65.81, 250.0, 669.23, 250.87], black),
            // two boxes of one colour meeting over a third's edge: it is covered whole
            ([300.0, 300.0, 400.0, 350.0], dark),
            ([300.0, 350.0, 400.0, 400.0], dark),
            ([320.0, 320.0, 380.0, 380.0], dark),
        ];
        let h = hidden_edges(&fills);
        // the paragraph box's sides and its bottom are inside the cell; its top is the cell's own top, seen
        assert!(h.contains_key(&key([77.64, 694.56], [77.64, 719.52]).unwrap()));
        assert!(h.contains_key(&key([186.86, 694.56], [186.86, 719.52]).unwrap()));
        assert!(h.contains_key(&key([77.64, 694.56], [186.86, 694.56]).unwrap()));
        assert!(!h.contains_key(&key([77.64, 719.52], [186.86, 719.52]).unwrap()));
        // the cell's own edges and the borders are seen
        assert!(!h.contains_key(&key([72.48, 677.58], [72.48, 719.52]).unwrap()));
        assert!(!h.contains_key(&key([115.69, 100.0], [115.69, 400.0]).unwrap()));
        assert!(!h.contains_key(&key([116.56, 100.0], [116.56, 400.0]).unwrap()));
        assert!(h.contains_key(&key([320.0, 320.0], [320.0, 380.0]).unwrap()), "covered by two boxes meeting at 350");
        assert!(h.contains_key(&key([320.0, 320.0], [380.0, 320.0]).unwrap()));
    }

    /// Blind review: a white border drawn as a thin box over a dark table on a white page is a line (thin boxes are lines, never
    /// hidden); each hidden edge counts once, so a border stroked along it stays.
    #[test]
    fn a_thin_border_is_never_hidden_and_hidden_edges_are_counted() {
        let white = [1.0; 3];
        let dark = [0.1, 0.1, 0.2];
        let fills = vec![
            ([0.0, 0.0, 612.0, 792.0], white),
            ([72.0, 600.0, 300.0, 700.0], dark),
            ([150.0, 600.0, 151.0, 700.0], white),
            ([0.0, 0.0, 612.0, 792.0], dark),
            ([100.0, 100.0, 200.0, 200.0], dark),
        ];
        let h = hidden_edges(&fills);
        assert!(!h.contains_key(&key([150.0, 600.0], [150.0, 700.0]).unwrap()));
        assert_eq!(h.get(&key([100.0, 100.0], [100.0, 200.0]).unwrap()), Some(&1));
    }
}
