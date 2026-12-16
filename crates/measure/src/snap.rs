//! Bounded path extraction and snapping in PDF user space, including nested Form XObjects.
use crate::{Point, Result, check_points, distance, invalid};
use pdfcraft_content::{Matrix, parse};
use pdfcraft_cos::{Dict, Document, ObjRef, Object};
use serde::Serialize;
use std::collections::HashSet;

/// What one segment holds while snapping: its two ends (32 bytes) and its two snap targets (32 bytes).
const BYTES_PER_SEGMENT: usize = 64;

/// The most segments a page's geometry holds: what fits in this process's memory budget (item 76: it was 20,000, which cut snapping
/// on a dense drawing). Past it, extraction stops and the geometry says `truncated`.
fn max_segments() -> usize {
    pdfcraft_cos::memory::budget_bytes() / BYTES_PER_SEGMENT
}

/// Endpoints and midpoints together, across the whole page.
fn max_targets() -> usize {
    max_segments().saturating_mul(2)
}

/// The most content decoded for one page's geometry, in all: the memory budget (item 76: it was 16 MiB).
fn max_bytes() -> usize {
    pdfcraft_cos::memory::budget_bytes()
}
/// WHIQ (item 79.6): a subpath of straight lines (its corners in user space, as drawn) that is a box square to the axes — four
/// corners, or five with the last back on the first, each side level or upright in turn — as `[x0, y0, x1, y1]`, and the way it
/// turns (as `re`'s box is told apart from a ring's hole).
fn square_box(corners: &[Point]) -> Option<([f64; 4], bool)> {
    let c = match corners {
        [a, b, c, d, e] if a == e => [*a, *b, *c, *d],
        [a, b, c, d] => [*a, *b, *c, *d],
        _ => return None,
    };
    let level = |p: Point, q: Point| p[1] == q[1] && p[0] != q[0];
    let upright = |p: Point, q: Point| p[0] == q[0] && p[1] != q[1];
    let sides = [(c[0], c[1]), (c[1], c[2]), (c[2], c[3]), (c[3], c[0])];
    let square =
        (level(sides[0].0, sides[0].1) && upright(sides[1].0, sides[1].1) && level(sides[2].0, sides[2].1) && upright(sides[3].0, sides[3].1))
            || (upright(sides[0].0, sides[0].1) && level(sides[1].0, sides[1].1) && upright(sides[2].0, sides[2].1) && level(sides[3].0, sides[3].1));
    if !square || !c.iter().flatten().all(|v| v.is_finite()) {
        return None;
    }
    let turn = (c[1][0] - c[0][0]) * (c[2][1] - c[0][1]) - (c[1][1] - c[0][1]) * (c[2][0] - c[0][0]) > 0.0;
    Some(([c[0][0].min(c[2][0]), c[0][1].min(c[2][1]), c[0][0].max(c[2][0]), c[0][1].max(c[2][1])], turn))
}

#[derive(Clone, Debug, Default)]
pub struct Geometry {
    pub segments: Vec<[Point; 2]>,
    /// WHIQ (item 75): the rectangles the page fills (`re`, or a closed path of four straight sides square to the axes, item
    /// 79.6), as `[x0, y0, x1, y1]` in user space,
    /// with their fill colour as sRGB in 0..=1: the export gives a table's cells their fill. Only a
    /// colour set in DeviceGray, DeviceRGB or DeviceCMYK is read (a fill in another colour space is
    /// left out, its colour unknown); a rectangle turned off the axes is left out, and so is a ring
    /// (a rectangle with a hole cut by another of the same path), which fills a frame, not its inside.
    pub fills: Vec<([f64; 4], [f64; 3])>,
    pub endpoints: Vec<Point>,
    pub midpoints: Vec<Point>,
    /// A limit stopped extraction early (segments, targets, bytes, streams, nesting).
    pub truncated: bool,
    /// Content streams that couldn't be decoded and were skipped.
    pub unreadable: usize,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum SnapKind {
    Endpoint,
    Midpoint,
    Intersection,
    Path,
}
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub struct Snap {
    pub point: Point,
    pub kind: SnapKind,
    pub distance: f64,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SnapOptions {
    pub endpoints: bool,
    pub midpoints: bool,
    pub intersections: bool,
    pub paths: bool,
}
impl Default for SnapOptions {
    fn default() -> Self {
        Self { endpoints: true, midpoints: true, intersections: true, paths: true }
    }
}
fn dot(a: Point, b: Point) -> f64 {
    a[0] * b[0] + a[1] * b[1]
}
fn sub(a: Point, b: Point) -> Point {
    [a[0] - b[0], a[1] - b[1]]
}
fn cross(a: Point, b: Point) -> f64 {
    a[0] * b[1] - a[1] * b[0]
}
pub fn intersection(a: Point, b: Point, c: Point, d: Point) -> Option<Point> {
    let r = sub(b, a);
    let s = sub(d, c);
    let denominator = cross(r, s);
    if !denominator.is_finite() || denominator.abs() < 1e-12 {
        return None;
    }
    let t = cross(sub(c, a), s) / denominator;
    let u = cross(sub(c, a), r) / denominator;
    if (0.0..=1.0).contains(&t) && (0.0..=1.0).contains(&u) { Some([a[0] + t * r[0], a[1] + t * r[1]]) } else { None }
}
fn nearest(p: Point, a: Point, b: Point) -> Point {
    let v = sub(b, a);
    let length = dot(v, v);
    if length < 1e-18 {
        return a;
    }
    let t = (dot(sub(p, a), v) / length).clamp(0.0, 1.0);
    [a[0] + v[0] * t, a[1] + v[1] * t]
}
/// Save a subpath's implicit closing edge for fill operations. An unpainted or
/// stroke-only open path must not gain that edge.
fn remember_close(closures: &mut Vec<[Point; 2]>, current: Option<Point>, start: Option<Point>) -> bool {
    if let (Some(a), Some(b)) = (current, start)
        && distance(a, b) > 1e-9
    {
        if closures.len() >= max_segments() {
            return false;
        }
        closures.push([a, b]);
    }
    true
}

impl Geometry {
    /// Dense intersection searches are capped independently from path extraction.
    pub fn intersection_limited(&self, at: Point, tolerance: f64) -> bool {
        self.segments.iter().filter(|[a, b]| distance(at, nearest(at, *a, *b)) <= tolerance).take(257).count() > 256
    }
    pub fn snap(&self, at: Point, tolerance: f64, options: SnapOptions) -> Result<Option<Snap>> {
        check_points(&[at])?;
        // AGREED LIMIT (owner, 2026-11-28): a snap tolerance of 0–10,000 user units — more is refused, naming it (the tool's schema says
        // so) — why: item 26 rule 4, a figure of ours: a page side is at most 14,400 units, so a wider reach means nothing (classified in
        // item 76) — arbitrary by agreement.
        if !tolerance.is_finite() || !(0.0..=10_000.0).contains(&tolerance) {
            return Err(invalid("snap tolerance must be between 0 and 10000 user units"));
        }
        let mut best: Option<Snap> = None;
        let consider = |best: &mut Option<Snap>, p: Point, kind: SnapKind| {
            let distance = distance(at, p);
            // Discrete targets take precedence over projections at the same distance.
            if distance <= tolerance && best.is_none_or(|b| distance < b.distance - 1e-9) {
                *best = Some(Snap { point: p, kind, distance });
            }
        };
        if options.endpoints {
            for &p in &self.endpoints {
                consider(&mut best, p, SnapKind::Endpoint);
            }
        }
        if options.midpoints {
            for &p in &self.midpoints {
                consider(&mut best, p, SnapKind::Midpoint);
            }
        }
        // Only segments in the pointer's neighbourhood participate in intersection tests.
        // Cap the local quadratic work even on a malicious densely overlapping drawing.
        let local: Vec<_> = self.segments.iter().filter(|[a, b]| distance(at, nearest(at, *a, *b)) <= tolerance).take(256).collect();
        if options.intersections {
            for (i, s) in local.iter().enumerate() {
                for t in local.iter().skip(i + 1) {
                    if let Some(p) = intersection(s[0], s[1], t[0], t[1]) {
                        consider(&mut best, p, SnapKind::Intersection);
                    }
                }
            }
        }
        if options.paths && best.is_none() {
            for [a, b] in &self.segments {
                consider(&mut best, nearest(at, *a, *b), SnapKind::Path);
            }
        }
        Ok(best)
    }
    fn targets(&self) -> usize {
        self.endpoints.len().saturating_add(self.midpoints.len())
    }
    /// Whether the segment was accepted (finite, non-degenerate and within the cap).
    fn segment(&mut self, a: Point, b: Point) -> bool {
        if self.segments.len() >= max_segments() {
            self.truncated = true;
            return false;
        }
        if check_points(&[a, b]).is_ok() && distance(a, b) > 1e-9 {
            self.segments.push([a, b]);
            return true;
        }
        false
    }
    /// Snap targets are recorded only for accepted geometry, and are capped.
    fn target(&mut self, ends: [Point; 2], mid: Point) {
        if self.targets() >= max_targets() {
            self.truncated = true;
            return;
        }
        self.endpoints.extend(ends);
        self.midpoints.push(mid);
    }
    fn edge(&mut self, a: Point, b: Point) {
        if self.segment(a, b) {
            self.target([a, b], [(a[0] + b[0]) / 2.0, (a[1] + b[1]) / 2.0]);
        }
    }
    fn curve(&mut self, points: [Point; 4], depth: usize) {
        let [a, b, c, d] = points;
        if self.segments.len() >= max_segments() {
            self.truncated = true;
            return;
        }
        if depth >= 12 || distance(b, nearest(b, a, d)).max(distance(c, nearest(c, a, d))) <= 0.2 {
            self.segment(a, d);
            return;
        }
        let avg = |a: Point, b: Point| [(a[0] + b[0]) / 2.0, (a[1] + b[1]) / 2.0];
        let (ab, bc, cd) = (avg(a, b), avg(b, c), avg(c, d));
        let (abc, bcd) = (avg(ab, bc), avg(bc, cd));
        let mid = avg(abc, bcd);
        self.curve([a, ab, abc, mid], depth + 1);
        self.curve([mid, bcd, cd, d], depth + 1);
    }
}
/// Rotate a proposed vertex onto the nearest 45-degree ray from the last vertex.
pub fn constrain(last: Point, point: Point) -> Point {
    let v = sub(point, last);
    let length = v[0].hypot(v[1]);
    let angle = (v[1].atan2(v[0]) / std::f64::consts::FRAC_PI_4).round() * std::f64::consts::FRAC_PI_4;
    [last[0] + length * angle.cos(), last[1] + length * angle.sin()]
}
struct Walker<'a> {
    doc: &'a Document,
    geometry: Geometry,
    seen: HashSet<ObjRef>,
    bytes: usize,
    streams: usize,
    /// WHIQ (item 75): the fill colour and its space a form starts with (its caller's).
    fill_in: (Option<[f64; 3]>, Space),
}

/// WHIQ (item 75): the fill colour space, for reading `sc`/`scn` (a device space only).
#[derive(Clone, Copy, PartialEq)]
enum Space {
    Gray,
    Rgb,
    Cmyk,
    Other,
}
impl Walker<'_> {
    fn walk(&mut self, object: &Object, resources: &Dict, initial: Matrix, depth: usize) -> Result<()> {
        // AGREED LIMIT (owner, 2026-11-28): 32 levels of Form artwork, 4,096 content streams and 256 nested saves read for a page's
        // snap geometry, and 256 nearby segments tested for crossings at one point — past them the geometry says `truncated` (or
        // `intersection_limited`) — why: item 26 rule 5 (classified in item 76) — necessary because each level is a recursion frame, a
        // Form drawn again is read again, and crossings grow as the square of the segments tested.
        if depth >= 32 || self.streams >= 4096 || self.geometry.truncated {
            self.geometry.truncated = true;
            return Ok(());
        }
        let o = self.doc.resolve(object);
        if let Some(arr) = o.as_array() {
            // Contents arrays form one stream; q/Q and paths may span stream boundaries.
            let mut joined = Vec::new();
            for part in arr {
                let s = self.doc.resolve(part);
                if let Object::Stream(s) = s.as_ref() {
                    let remaining = max_bytes().saturating_sub(self.bytes).saturating_sub(joined.len());
                    if remaining == 0 {
                        self.geometry.truncated = true;
                        break;
                    }
                    // An undecodable part is skipped; the parts before it still snap.
                    match s.decoded_within(remaining) {
                        Ok(data) => {
                            joined.extend(data);
                            // A space, as the renderer joins pieces: a trailing comment runs on.
                            joined.push(b' ');
                        }
                        Err(_) => self.decode_failed(remaining),
                    }
                }
            }
            return self.ops(&joined, resources, initial, depth);
        }
        let Object::Stream(stream) = o.as_ref() else { return Ok(()) };
        let remaining = max_bytes().saturating_sub(self.bytes);
        if remaining == 0 {
            self.geometry.truncated = true;
            return Ok(());
        }
        match stream.decoded_within(remaining) {
            Ok(data) => self.ops(&data, resources, initial, depth),
            Err(_) => {
                self.decode_failed(remaining);
                Ok(())
            }
        }
    }
    /// A tolerant decode fails on an unsupported filter or once it has produced `remaining` bytes,
    /// so a failure uses up the byte budget: repeating a failing stream cannot repeat that work.
    fn decode_failed(&mut self, remaining: usize) {
        self.geometry.unreadable = self.geometry.unreadable.saturating_add(1);
        self.bytes = self.bytes.saturating_add(remaining);
    }
    fn ops(&mut self, data: &[u8], resources: &Dict, initial: Matrix, depth: usize) -> Result<()> {
        self.bytes = self.bytes.saturating_add(data.len());
        self.streams = self.streams.saturating_add(1);
        let mut matrix = initial;
        let mut stack = Vec::new();
        // WHIQ (item 75): the fill colour and its space (q/Q keep them with the matrix; a form starts with its caller's), and the
        // rectangles of the path being built, each with the way it turns (a ring's hole turns against its frame)
        let initial_fill = self.fill_in;
        let (mut fill, mut space) = initial_fill;
        let mut fills_stack: Vec<(Option<[f64; 3]>, Space)> = Vec::new();
        let mut boxes: Vec<([f64; 4], bool)> = Vec::new();
        // WHIQ (item 79.6): the corners of the subpath being drawn while it is straight lines only (a box drawn `m l l l h`, as
        // a report writer draws a table's banded rows, is a box as `re` draws it); none after a curve
        let mut corners: Option<Vec<Point>> = None;
        let mut start = None;
        let mut current = None;
        let mut closures = Vec::new();
        let mut path = Geometry::default();
        // Read on the first `Do` and kept: resolving a direct dictionary copies it.
        let mut xobjects = None;
        let point = |m: Matrix, x: f64, y: f64| {
            let (x, y) = m.apply(x, y);
            [x, y]
        };
        for op in parse(data).ops {
            if self.geometry.segments.len().saturating_add(path.segments.len()) >= max_segments()
                || self.geometry.targets().saturating_add(path.targets()) >= max_targets()
            {
                self.geometry.truncated = true;
                break;
            }
            match String::from_utf8_lossy(&op.op).as_ref() {
                "q" => {
                    if stack.len() < 256 {
                        fills_stack.push((fill, space));
                        stack.push(matrix);
                    } else {
                        // Later transforms can't be tracked reliably; keep what was found.
                        self.geometry.truncated = true;
                        break;
                    }
                }
                "Q" => {
                    matrix = stack.pop().unwrap_or(initial);
                    (fill, space) = fills_stack.pop().unwrap_or(initial_fill);
                }
                "cm" => {
                    if let Some(m) = Matrix::from_operands(&op.operands) {
                        matrix = m.then(&matrix);
                    }
                }
                "m" => {
                    if let Some([x, y]) = op.nums::<2>() {
                        if !remember_close(&mut closures, current, start) {
                            self.geometry.truncated = true;
                            break;
                        }
                        let p = point(matrix, x, y);
                        boxes.extend(corners.take().and_then(|c| square_box(&c)));
                        corners = Some(vec![p]);
                        current = Some(p);
                        start = Some(p);
                    }
                }
                "l" => {
                    if let (Some(a), Some([x, y])) = (current, op.nums::<2>()) {
                        let b = point(matrix, x, y);
                        path.edge(a, b);
                        if let Some(c) = corners.as_mut() {
                            c.push(b);
                        }
                        current = Some(b);
                    }
                }
                "c" | "v" | "y" => {
                    corners = None;
                    if let Some(a) = current {
                        let curve = match String::from_utf8_lossy(&op.op).as_ref() {
                            "c" => op
                                .nums::<6>()
                                .map(|[x1, y1, x2, y2, x3, y3]| [a, point(matrix, x1, y1), point(matrix, x2, y2), point(matrix, x3, y3)]),
                            "v" => op.nums::<4>().map(|[x2, y2, x3, y3]| [a, a, point(matrix, x2, y2), point(matrix, x3, y3)]),
                            _ => op.nums::<4>().map(|[x1, y1, x3, y3]| {
                                let d = point(matrix, x3, y3);
                                [a, point(matrix, x1, y1), d, d]
                            }),
                        };
                        if let Some([a, b, c, d]) = curve
                            && check_points(&[a, b, c, d]).is_ok()
                        {
                            let before = path.segments.len();
                            path.curve([a, b, c, d], 0);
                            if path.segments.len() > before {
                                path.target([a, d], [(a[0] + 3.0 * b[0] + 3.0 * c[0] + d[0]) / 8.0, (a[1] + 3.0 * b[1] + 3.0 * c[1] + d[1]) / 8.0]);
                            }
                            current = Some(d);
                        }
                    }
                }
                "h" => {
                    if let (Some(a), Some(b)) = (current, start) {
                        path.edge(a, b);
                        current = Some(b);
                    }
                }
                "g" => (fill, space) = (op.nums::<1>().map(|[v]| [v; 3]), Space::Gray),
                "rg" => (fill, space) = (op.nums::<3>(), Space::Rgb),
                "k" => {
                    (fill, space) =
                        (op.nums::<4>().map(|[c, m, y, k]| [(1.0 - c) * (1.0 - k), (1.0 - m) * (1.0 - k), (1.0 - y) * (1.0 - k)]), Space::Cmyk)
                }
                // a colour space set anew starts at its initial colour (black in the device spaces); a space named by a
                // resource (ICC, Separation, Indexed, Lab…) is not read: its fills' colour is unknown
                "cs" => {
                    space = match op.name(0) {
                        Some(b"DeviceGray") | Some(b"G") => Space::Gray,
                        Some(b"DeviceRGB") | Some(b"RGB") => Space::Rgb,
                        Some(b"DeviceCMYK") | Some(b"CMYK") => Space::Cmyk,
                        _ => Space::Other,
                    };
                    fill = (space != Space::Other).then_some([0.0; 3]);
                }
                "sc" | "scn" => {
                    let nums: Vec<f64> = op.operands.iter().filter_map(|o| o.as_f64()).collect();
                    fill = match (space, nums.as_slice()) {
                        (Space::Gray, [v]) => Some([*v; 3]),
                        (Space::Rgb, [r, g, b]) => Some([*r, *g, *b]),
                        (Space::Cmyk, [c, m, y, k]) => Some([(1.0 - c) * (1.0 - k), (1.0 - m) * (1.0 - k), (1.0 - y) * (1.0 - k)]),
                        _ => None,
                    };
                }
                "re" => {
                    boxes.extend(corners.take().and_then(|c| square_box(&c)));
                    if let Some([x, y, w, h]) = op.nums::<4>() {
                        // the box on the page, when the matrix keeps it square to the axes
                        let (a, c) = (point(matrix, x, y), point(matrix, x + w, y + h));
                        let (b, d) = (point(matrix, x + w, y), point(matrix, x, y + h));
                        let square = (a[1] == b[1] && a[0] == d[0]) || (a[0] == b[0] && a[1] == d[1]);
                        if square && [a, c].iter().flatten().all(|v| v.is_finite()) {
                            // the way it turns: the sign of its area as drawn (a → b → c → d)
                            let turn = (b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0]) > 0.0;
                            boxes.push(([a[0].min(c[0]), a[1].min(c[1]), a[0].max(c[0]), a[1].max(c[1])], turn));
                        }
                        if !remember_close(&mut closures, current, start) {
                            self.geometry.truncated = true;
                            break;
                        }
                        let a = point(matrix, x, y);
                        let b = point(matrix, x + w, y);
                        let c = point(matrix, x + w, y + h);
                        let d = point(matrix, x, y + h);
                        for (f, t) in [(a, b), (b, c), (c, d), (d, a)] {
                            path.edge(f, t);
                        }
                        current = Some(a);
                        start = Some(a);
                    }
                }
                "S" | "s" | "f" | "F" | "f*" | "B" | "B*" | "b" | "b*" => {
                    boxes.extend(corners.take().and_then(|c| square_box(&c)));
                    let paint = String::from_utf8_lossy(&op.op);
                    if paint != "S" && paint != "s" {
                        if let Some(colour) = fill.filter(|c| c.iter().all(|v| v.is_finite())) {
                            // a box holding another of the same path is a ring with it (even-odd, or turning the other way
                            // under nonzero): the frame is filled, not the inside, so neither is a fill of what lies within
                            let even_odd = paint.ends_with('*');
                            let inside = |i: &[f64; 4], o: &[f64; 4]| i != o && i[0] >= o[0] && i[1] >= o[1] && i[2] <= o[2] && i[3] <= o[3];
                            let ring: Vec<bool> = boxes
                                .iter()
                                .map(|(r, t)| boxes.iter().any(|(o, u)| (inside(r, o) || inside(o, r)) && (even_odd || t != u)))
                                .collect();
                            for ((r, _), ring) in boxes.iter().zip(ring) {
                                if !ring {
                                    self.geometry.fills.push((*r, colour.map(|v| v.clamp(0.0, 1.0))));
                                }
                            }
                        }
                    }
                    boxes.clear();
                    if matches!(paint.as_ref(), "f" | "F" | "f*" | "B" | "B*" | "b" | "b*") {
                        if !remember_close(&mut closures, current, start) {
                            self.geometry.truncated = true;
                            break;
                        }
                        // Filling implicitly closes every open subpath, not just the last one.
                        // Stroke-only S leaves its open subpaths unchanged.
                        for [a, b] in closures.drain(..) {
                            if self.geometry.segments.len().saturating_add(path.segments.len()) >= max_segments()
                                || self.geometry.targets().saturating_add(path.targets()) >= max_targets()
                            {
                                path.truncated = true;
                                break;
                            }
                            path.edge(a, b);
                        }
                    } else if paint == "s"
                        && let (Some(a), Some(b)) = (current, start)
                    {
                        path.edge(a, b);
                    }
                    self.geometry.segments.append(&mut path.segments);
                    self.geometry.endpoints.append(&mut path.endpoints);
                    self.geometry.midpoints.append(&mut path.midpoints);
                    self.geometry.truncated |= path.truncated;
                    closures.clear();
                    current = None;
                    start = None;
                }
                "n" => {
                    corners = None;
                    boxes.clear();
                    self.geometry.truncated |= path.truncated;
                    path = Geometry::default();
                    closures.clear();
                    current = None;
                    start = None;
                }
                "Do" => {
                    if let Some(name) = op.name(0) {
                        let xobjects = xobjects.get_or_insert_with(|| {
                            #[cfg(test)]
                            XOBJECT_DICT_READS.with(|n| n.set(n.get() + 1));
                            resources.get(b"XObject").map(|o| self.doc.resolve(o))
                        });
                        if let Some(o) = xobjects.as_ref().and_then(|o| o.as_dict()).and_then(|d| d.get(name)) {
                            let r = o.as_ref();
                            if r.is_some_and(|r| self.seen.contains(&r)) {
                                continue;
                            }
                            let form = self.doc.resolve(o);
                            if let Object::Stream(s) = form.as_ref()
                                && s.dict.name(b"Subtype") == Some(b"Form")
                            {
                                let m = s
                                    .dict
                                    .get(b"Matrix")
                                    .map(|m| self.doc.resolve(m))
                                    .and_then(|o| o.as_array().and_then(|a| Matrix::from_operands(a)))
                                    .unwrap_or_default()
                                    .then(&matrix);
                                let own = s.dict.get(b"Resources").map(|o| self.doc.resolve(o));
                                let res = own.as_ref().and_then(|o| o.as_dict()).unwrap_or(resources);
                                if let Some(r) = r {
                                    self.seen.insert(r);
                                }
                                let caller = std::mem::replace(&mut self.fill_in, (fill, space));
                                let walked = self.walk(o, res, m, depth + 1);
                                self.fill_in = caller;
                                walked?;
                                if let Some(r) = r {
                                    self.seen.remove(&r);
                                }
                            }
                        }
                    }
                }
                _ => {}
            }
        }
        Ok(())
    }
}
#[cfg(test)]
thread_local! {
    /// Times a content stream's `/XObject` resources were read.
    pub(crate) static XOBJECT_DICT_READS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

pub fn geometry(doc: &Document, page_index: usize) -> Result<Geometry> {
    let p = crate::page(doc, page_index)?;
    let resources = p.dict.get(b"Resources").map(|o| doc.resolve(o));
    let empty = Dict::new();
    let resources = resources.as_ref().and_then(|o| o.as_dict()).unwrap_or(&empty);
    let mut walker =
        Walker { doc, geometry: Geometry::default(), seen: HashSet::new(), bytes: 0, streams: 0, fill_in: (Some([0.0; 3]), Space::Gray) };
    // Extraction is lenient: limits and unreadable streams are reported in the geometry.
    if let Some(contents) = p.dict.get(b"Contents") {
        walker.walk(contents, resources, Matrix::IDENTITY, 0)?;
    }
    Ok(walker.geometry)
}
