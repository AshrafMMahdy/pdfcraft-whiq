//! Scan & OCR ▸ Enhance ▸ Camera image: straighten a photographed document. Four corners on the
//! page (PDF user space) are warped to a rectangle, and the page's content becomes that picture
//! (one undoable step, through Replace Pages, so the page's comments, links and bookmarks stay).

use std::sync::Arc;

use pdfcraft_geom::perspective::{Homography, Point, order_quad};
use pdfcraft_render::{RenderConfig, RenderRequest};

use crate::{DocId, Edit, EditError, ImageResolution, Session};

/// The densest the page is read at: 600 dpi, OCR's own agreed most (automation's a11y/ocr.rs), as the page is straightened to be read.
const MAX_SCALE: f32 = 600.0 / 72.0;
/// The resolution a page without a picture is read at.
const DEFAULT_SCALE: f32 = 300.0 / 72.0;
/// The most pixels the page is rendered with, and the straightened picture has: the renderer's own agreed most (64 million pixels a
/// page; it was 40 million here, a second figure for one fact).
const MAX_PIXELS: f64 = pdfcraft_render::MAX_PIXELS as f64;
/// JPEG quality of the straightened picture.
// AGREED LIMIT (owner, 2026-11-28): JPEG quality 90 for a straightened photographed page — why: item 26 rule 4, a default (classified in
// item 76) — arbitrary by agreement.
const QUALITY: u8 = 90;

/// A straightened picture: RGB8, row-major.
#[derive(Clone, Debug, PartialEq)]
pub struct Warped {
    pub width: u32,
    pub height: u32,
    pub rgb: Vec<u8>,
}

/// Warp the quadrilateral `quad` (raster pixels, any corner order) of a premultiplied RGBA
/// raster to an upright rectangle as large as the quadrilateral's longer sides, composited over
/// white. Errors say what was wrong with the corners or the raster.
pub fn warp(rgba: &[u8], width: u32, height: u32, quad: [Point; 4]) -> Result<Warped, String> {
    let (w, h) = (width as usize, height as usize);
    if w == 0 || h == 0 || w.checked_mul(h).and_then(|n| n.checked_mul(4)) != Some(rgba.len()) {
        return Err("the page could not be read as a picture".into());
    }
    let [tl, tr, br, bl] = order_quad(quad).ok_or("the four corners must enclose an area (a convex quadrilateral)")?;
    let dist = |a: Point, b: Point| (a[0] - b[0]).hypot(a[1] - b[1]);
    let mut ow = dist(tl, tr).max(dist(bl, br));
    let mut oh = dist(tl, bl).max(dist(tr, br));
    let k = (MAX_PIXELS / (ow * oh).max(1.0)).sqrt().min(1.0);
    if !(ow.is_finite() && oh.is_finite()) {
        return Err("the corners are out of range".into());
    }
    if k < 1.0 {
        // (said: item 76, review — the picture was made smaller without a word)
        let (w0, h0) = (ow, oh);
        pdfcraft_geom::limits::hit("camera.straightened_pixels", || {
            format!(
                "the straightened page would be {w0:.0} × {h0:.0} pixels, past the renderer's {} million a page: it was made at {:.0} × {:.0}",
                MAX_PIXELS / 1e6,
                (w0 * k).floor().max(1.0),
                (h0 * k).floor().max(1.0)
            )
        });
    }
    ow = (ow * k).floor().max(1.0);
    oh = (oh * k).floor().max(1.0);
    // Both are at least 1 and their product is at most MAX_PIXELS, so the casts are exact.
    let (ow, oh) = (ow as u32, oh as u32);
    pdfcraft_cos::memory::fits(
        u64::from(ow) * u64::from(oh) * 3,
        "the straightened page",
        "choose corners closer together, or raise the memory budget",
    )?;
    let rect = [[0.0, 0.0], [ow as f64, 0.0], [ow as f64, oh as f64], [0.0, oh as f64]];
    let to_src = Homography::from_points(rect, [tl, tr, br, bl]).ok_or("the four corners must not be in a line")?;

    let mut rgb = Vec::with_capacity(ow as usize * oh as usize * 3);
    for y in 0..oh {
        for x in 0..ow {
            // Sample at the pixel's centre; outside the page is white.
            let c = to_src.apply([x as f64 + 0.5, y as f64 + 0.5]).map_or([0.0; 4], |[sx, sy]| sample(rgba, w, h, sx, sy));
            over_white(&mut rgb, c);
        }
    }
    Ok(Warped { width: ow, height: oh, rgb })
}

/// The premultiplied RGBA raster `rgba` (`w` × `h`) at the point (`sx`, `sy`) in pixels, blended from the four pixels around it;
/// outside the raster nothing (transparent).
fn sample(rgba: &[u8], w: usize, h: usize, sx: f64, sy: f64) -> [f64; 4] {
    let px = |x: usize, y: usize| -> [f64; 4] {
        let i = (y * w + x) * 4;
        match rgba.get(i..i + 4) {
            Some(p) => [p[0] as f64, p[1] as f64, p[2] as f64, p[3] as f64],
            None => [0.0; 4],
        }
    };
    let mut c = [0.0f64; 4];
    let (fx, fy) = (sx - 0.5, sy - 0.5);
    if fx > -1.0 && fy > -1.0 && fx < w as f64 && fy < h as f64 {
        let (x0, y0) = (fx.floor(), fy.floor());
        let (ax, ay) = (fx - x0, fy - y0);
        // Clamped to the raster, so every index below is in range.
        let clamp = |v: f64, n: usize| v.clamp(0.0, (n - 1) as f64) as usize;
        let (xa, xb) = (clamp(x0, w), clamp(x0 + 1.0, w));
        let (ya, yb) = (clamp(y0, h), clamp(y0 + 1.0, h));
        let (p00, p10, p01, p11) = (px(xa, ya), px(xb, ya), px(xa, yb), px(xb, yb));
        for (i, v) in c.iter_mut().enumerate() {
            let top = p00[i] * (1.0 - ax) + p10[i] * ax;
            let bottom = p01[i] * (1.0 - ax) + p11[i] * ax;
            *v = top * (1.0 - ay) + bottom * ay;
        }
    }
    c
}

/// One sampled pixel, premultiplied, put over white: colour + (1 - alpha) × white.
fn over_white(rgb: &mut Vec<u8>, c: [f64; 4]) {
    for v in &c[..3] {
        rgb.push((v + 255.0 - c[3]).round().clamp(0.0, 255.0) as u8);
    }
}

/// A premultiplied RGBA raster turned by `degrees` about its centre, clockwise (negative: counter-clockwise), the same size, over
/// white: what turns past an edge is cut off by it, and a corner the picture leaves is white (Enhance Scans ▸ Deskew).
pub fn turn(rgba: &[u8], width: u32, height: u32, degrees: f64) -> Result<Warped, String> {
    let (w, h) = (width as usize, height as usize);
    if w == 0 || h == 0 || w.checked_mul(h).and_then(|n| n.checked_mul(4)) != Some(rgba.len()) {
        return Err("the page could not be read as a picture".into());
    }
    let (s, c) = degrees.to_radians().sin_cos();
    let (cx, cy) = (w as f64 / 2.0, h as f64 / 2.0);
    let mut rgb = Vec::with_capacity(w * h * 3);
    for y in 0..h {
        for x in 0..w {
            // where this pixel's centre was before the turn (y down: clockwise is the turn by +degrees, undone)
            let (dx, dy) = (x as f64 + 0.5 - cx, y as f64 + 0.5 - cy);
            over_white(&mut rgb, sample(rgba, w, h, cx + dx * c + dy * s, cy - dx * s + dy * c));
        }
    }
    Ok(Warped { width, height, rgb })
}

/// The long side, in pixels, a page is rendered at to look for the document's edges.
const DETECT_SIDE: f32 = 1200.0;

impl Session {
    /// Enhance ▸ Camera image: the corners of the photographed document on page `page`
    /// (0-based) of document `id`, in PDF user space (top-left, top-right, bottom-right,
    /// bottom-left as displayed), or `None` when its edges can't be found with confidence.
    pub fn detect_camera_corners(&self, id: DocId, page: usize) -> Option<[Point; 4]> {
        let doc = self.get(id)?;
        let info = doc.info.pages.get(page)?;
        let scale = (DETECT_SIDE / info.width.max(info.height).max(1.0)).clamp(0.05, MAX_SCALE);
        let config = RenderConfig { password: doc.password.as_deref().map(Arc::from), ..Default::default() };
        let shot = pdfcraft_render::PageRenderer::new(doc.bytes.clone(), config).render(RenderRequest { page, scale, ..Default::default() });
        if shot.error.is_some() {
            return None;
        }
        let quad = crate::camera_edges::detect_document(&shot.rgba, shot.width, shot.height)?;
        let k = shot.width as f64 / (info.width as f64).max(1e-3);
        Some(quad.map(|[x, y]| {
            let [u, v] = info.view_to_user((x / k) as f32, (y / k) as f32);
            [u as f64, v as f64]
        }))
    }

    /// Enhance ▸ Camera image: replace page `page` (0-based) of document `id` with the part of it
    /// inside `corners` (PDF user space, any order), straightened to a rectangle. The page is
    /// read at its picture's own resolution (at most 600 dpi) and keeps that physical size.
    pub fn enhance_camera_page(&mut self, id: DocId, page: usize, corners: [Point; 4]) -> Result<(), EditError> {
        self.enhance_camera_page_at(id, page, corners, crate::camera_clean::Look::Original, 0)
    }

    /// [`Session::enhance_camera_page`], then give the straightened photo a `look` at `level`
    /// (0 = as photographed … 100 = white paper, strong contrast, no specks; for black and white
    /// the threshold; see [`crate::camera_clean`]). Still one undoable step.
    pub fn enhance_camera_page_at(
        &mut self,
        id: DocId,
        page: usize,
        corners: [Point; 4],
        look: crate::camera_clean::Look,
        level: u8,
    ) -> Result<(), EditError> {
        let (shot, k, info) = self.page_picture(id, page)?;
        let quad = corners.map(|[x, y]| {
            let [vx, vy] = info.user_to_view(x as f32, y as f32);
            [vx as f64 * k, vy as f64 * k]
        });
        let out = warp(&shot.rgba, shot.width, shot.height, quad).map_err(EditError::Invalid)?;
        let pixels = crate::camera_clean::apply(&out.rgb, out.width, out.height, look, level)
            .ok_or_else(|| EditError::Invalid("the straightened page could not be cleaned up".into()))?;
        let bytes = self.picture_pdf(&pixels, look, out.width, out.height, k)?;
        let replace = Edit::ReplacePages { pages: vec![page], name: "camera.pdf".into(), bytes, src_pages: vec![0] };
        self.apply(id, Edit::Batch { label: "Enhance camera image".into(), edits: vec![replace] })
    }

    /// Enhance Scans ▸ Deskew (Acrobat): each of `pages` (0-based) of document `id`, a scan, becomes its picture turned by
    /// `degrees` about the page's centre — clockwise as the page is shown, counter-clockwise when negative — read at the scan's
    /// own resolution (at most 600 dpi), the page keeping its size: what turns past the edge is cut off by it, and a corner the
    /// picture leaves is white. Through Replace Pages, as Acrobat's: the pages' comments, links and bookmarks stay where they
    /// are, not turned with the picture; a text layer recognised on a page before goes with its old picture. A page that is not
    /// a scan (pictures cover less than half of it) is refused: turning it would make its text a picture. Every page is checked
    /// before any is changed; then each page is one undoable step, made and applied in turn (a whole long scan's pictures are
    /// never held at once). A page that fails after others were straightened says which were.
    pub fn deskew_pages(&mut self, id: DocId, pages: &[usize], degrees: f64) -> Result<(), EditError> {
        if !degrees.is_finite() || degrees == 0.0 {
            return Err(EditError::Invalid(format!(
                "degrees is the turn to give the pages, clockwise (negative: counter-clockwise), and cannot be {degrees}"
            )));
        }
        let doc = self.get(id).ok_or(EditError::NoDocument)?;
        for &p in pages {
            let info = doc.info.pages.get(p).ok_or_else(|| EditError::Invalid(format!("there is no page {}", p.saturating_add(1))))?;
            if !crate::scan_fields::is_scan(doc, p, info) {
                return Err(EditError::Invalid(format!(
                    "page {} is not a scan (pictures cover less than half of it), so it is not straightened: turning it would make its text a picture",
                    p + 1
                )));
            }
        }
        for (done, &p) in pages.iter().enumerate() {
            self.deskew_page(id, p, degrees).map_err(|e| match done {
                0 => e,
                _ => EditError::Invalid(format!(
                    "page {} could not be straightened ({e}); the pages before it ({}) were, each its own undoable step",
                    p + 1,
                    pages[..done].iter().map(|q| (q + 1).to_string()).collect::<Vec<_>>().join(", ")
                )),
            })?;
        }
        Ok(())
    }

    /// One page of [`Session::deskew_pages`], checked already: its picture turned, encoded and put in its place.
    fn deskew_page(&mut self, id: DocId, page: usize, degrees: f64) -> Result<(), EditError> {
        let (shot, k, _) = self.page_picture(id, page)?;
        let out = turn(&shot.rgba, shot.width, shot.height, degrees).map_err(EditError::Invalid)?;
        drop(shot);
        let grey = out.rgb.as_chunks::<3>().0.iter().all(|[r, g, b]| r == g && g == b);
        let pixels = if grey {
            crate::camera_clean::Pixels::Grey(out.rgb.as_chunks::<3>().0.iter().map(|[r, ..]| *r).collect())
        } else {
            crate::camera_clean::Pixels::Rgb(out.rgb)
        };
        let bytes = self.picture_pdf(&pixels, crate::camera_clean::Look::Original, out.width, out.height, k)?;
        let replace = Edit::ReplacePages { pages: vec![page], name: "deskew.pdf".into(), bytes, src_pages: vec![0] };
        self.apply(id, Edit::Batch { label: "Deskew page".into(), edits: vec![replace] })
    }

    /// Page `page` of document `id` rendered as Enhance reads it: at its picture's own resolution (at most 600 dpi; 300 dpi for
    /// a page with no picture), within the pixel budget. With the pixels per point (`k`) and the page's facts.
    fn page_picture(&self, id: DocId, page: usize) -> Result<(pdfcraft_render::RenderedPage, f64, pdfcraft_render::PageInfo), EditError> {
        let doc = self.get(id).ok_or(EditError::NoDocument)?;
        if let Some(why) = &doc.read_only_reason {
            return Err(EditError::ReadOnly(why.clone()));
        }
        let info = doc.info.pages.get(page).ok_or_else(|| EditError::Invalid(format!("there is no page {}", page.saturating_add(1))))?;
        let native = doc
            .page_images(page)
            .iter()
            .filter(|i| i.width > 1 && i.height > 1)
            .map(|i| {
                let m = i.matrix;
                let (w, h) = (m[0].hypot(m[1]), m[2].hypot(m[3]));
                (i.width as f64 / w.max(1e-6)).max(i.height as f64 / h.max(1e-6)) as f32
            })
            .filter(|s| s.is_finite())
            .reduce(f32::max);
        let area = (info.width.max(1.0) as f64) * (info.height.max(1.0) as f64);
        let cap = (MAX_PIXELS / area).sqrt() as f32;
        let scale = native.unwrap_or(DEFAULT_SCALE).clamp(1.0, MAX_SCALE).min(cap).max(0.01);

        let config = RenderConfig { password: doc.password.as_deref().map(Arc::from), ..Default::default() };
        let mut r = pdfcraft_render::PageRenderer::new(doc.bytes.clone(), config);
        let shot = r.render(RenderRequest { page, scale, ..Default::default() });
        if let Some(e) = shot.error {
            return Err(EditError::Invalid(format!("page {} could not be rendered: {e}", page + 1)));
        }
        let k = shot.width as f64 / (info.width as f64).max(1e-3);
        Ok((shot, k, info.clone()))
    }

    /// A one-page PDF of `pixels` (`width` × `height`) at `k` pixels a point, so the page keeps its physical size. Black and white
    /// is lossless (PNG): JPEG would smear grey around every letter.
    fn picture_pdf(
        &self,
        pixels: &crate::camera_clean::Pixels,
        look: crate::camera_clean::Look,
        width: u32,
        height: u32,
        k: f64,
    ) -> Result<Arc<Vec<u8>>, EditError> {
        let mut encoded = Vec::new();
        let (name, written) = match pixels {
            crate::camera_clean::Pixels::Rgb(rgb) => (
                "camera.jpg",
                image::ImageEncoder::write_image(
                    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut encoded, QUALITY),
                    rgb,
                    width,
                    height,
                    image::ExtendedColorType::Rgb8,
                ),
            ),
            crate::camera_clean::Pixels::Grey(grey) if look == crate::camera_clean::Look::BlackWhite => (
                "camera.png",
                image::ImageEncoder::write_image(
                    image::codecs::png::PngEncoder::new(&mut encoded),
                    grey,
                    width,
                    height,
                    image::ExtendedColorType::L8,
                ),
            ),
            crate::camera_clean::Pixels::Grey(grey) => (
                "camera.jpg",
                image::ImageEncoder::write_image(
                    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut encoded, QUALITY),
                    grey,
                    width,
                    height,
                    image::ExtendedColorType::L8,
                ),
            ),
        };
        written.map_err(|e| EditError::Invalid(format!("the straightened page could not be encoded: {e}")))?;
        // One device pixel per `k` points keeps the page's physical size.
        let dpi = (k * 72.0).clamp(1.0, 1200.0);
        self.create_from_images_with_resolution(&[(name.into(), encoded)], ImageResolution::Dpi(dpi))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An opaque premultiplied raster filled by `f(x, y) -> [r, g, b]`.
    fn raster(w: u32, h: u32, f: impl Fn(u32, u32) -> [u8; 3]) -> Vec<u8> {
        (0..h)
            .flat_map(|y| (0..w).map(move |x| (x, y)))
            .flat_map(|(x, y)| {
                let [r, g, b] = f(x, y);
                [r, g, b, 255]
            })
            .collect()
    }

    #[test]
    fn a_tilted_quad_comes_out_upright() {
        // A dark quadrilateral on white; warping exactly its corners leaves a dark picture.
        let quad = [[20.0, 30.0], [170.0, 10.0], [180.0, 150.0], [10.0, 160.0]];
        let inside = |x: f64, y: f64| {
            let q = order_quad(quad).unwrap();
            (0..4).all(|i| {
                let (a, b) = (q[i], q[(i + 1) % 4]);
                (b[0] - a[0]) * (y - a[1]) - (b[1] - a[1]) * (x - a[0]) >= 0.0
            })
        };
        let src = raster(200, 180, |x, y| if inside(x as f64 + 0.5, y as f64 + 0.5) { [20, 20, 20] } else { [255, 255, 255] });
        let out = warp(&src, 200, 180, quad).unwrap();
        // The longer of each pair of opposite sides: 170 × 140.
        assert_eq!((out.width, out.height), (170, 140));
        // Away from the anti-aliased edges, everything is the dark fill.
        let at = |x: u32, y: u32| out.rgb[((y * out.width + x) * 3) as usize];
        for (x, y) in [(5, 5), (85, 70), (164, 134), (5, 134), (164, 5)] {
            assert!(at(x, y) < 60, "({x}, {y}) = {}", at(x, y));
        }
    }

    #[test]
    fn a_turn_goes_clockwise_about_the_centre_keeps_the_size_and_leaves_white_corners() {
        // a dark block near the top-left of a 100 × 100 raster: turned 90° clockwise it lies near the top-right
        let src = raster(100, 100, |x, y| if (10..30).contains(&x) && (10..20).contains(&y) { [10, 10, 10] } else { [255, 255, 255] });
        let out = turn(&src, 100, 100, 90.0).unwrap();
        assert_eq!((out.width, out.height), (100, 100));
        let at = |o: &Warped, x: u32, y: u32| o.rgb[((y * o.width + x) * 3) as usize];
        assert!(at(&out, 85, 20) < 60 && at(&out, 20, 15) > 200, "{} {}", at(&out, 85, 20), at(&out, 20, 15));
        // counter-clockwise when negative: the block goes to the bottom-left
        let back = turn(&src, 100, 100, -90.0).unwrap();
        assert!(at(&back, 15, 80) < 60, "{}", at(&back, 15, 80));
        // a dark page turned 45°: the middle stays dark, the corners it leaves are white
        let dark = raster(100, 100, |_, _| [0, 0, 0]);
        let o = turn(&dark, 100, 100, 45.0).unwrap();
        assert!(at(&o, 50, 50) < 10 && at(&o, 1, 1) > 245 && at(&o, 98, 98) > 245);
        assert!(turn(&dark, 100, 99, 5.0).is_err(), "a raster of the wrong size is refused");
    }

    #[test]
    fn a_table_turned_level_again_keeps_its_header_bands_edge_as_a_line() {
        // (item 79.10) a ruled table under a dark header band, turned 5° (a scan at a slant) and back by what its words measure
        // (4.87°: Vision gives whole pixels): its edges soft and a fraction of a degree off level, as a straightened scan's. The
        // band's lower edge stays a line across the table (else its first row joins the header); the platform's reading check
        // (pdfReadingFlow, section 8) runs the same through a whole page at four slants
        let (w, h) = (1000u32, 700u32);
        let src = raster(w, h, |x, y| {
            let (x, y) = (i64::from(x), i64::from(y));
            if !((100..900).contains(&x) && (100..500).contains(&y)) {
                return [255, 255, 255];
            }
            if (100..180).contains(&y) {
                return [16, 46, 80];
            }
            let ruled = [180, 260, 340, 420, 499].contains(&y) || [100, 400, 650, 899].contains(&x);
            if ruled { [221, 221, 221] } else { [255, 255, 255] }
        });
        let rgba = |o: Warped| o.rgb.chunks_exact(3).flat_map(|p| [p[0], p[1], p[2], 255]).collect::<Vec<u8>>();
        let slanted = rgba(turn(&src, w, h, 5.0).unwrap());
        let level = rgba(turn(&slanted, w, h, -4.87).unwrap());
        // words 20 px tall, in the header and the rows (visible points, y up: the page is 700 tall, one pixel a point)
        let words: Vec<[f64; 4]> = [130.0, 210.0, 290.0, 370.0, 450.0]
            .iter()
            .flat_map(|&top| [[120.0, 680.0 - top, 220.0, 700.0 - top], [420.0, 680.0 - top, 500.0, 700.0 - top]])
            .collect();
        let found = pdfcraft_export::scan_lines(&level, w as usize, h as usize, 1.0, f64::from(h), &words);
        let edge = found.rules.iter().any(|r| r[1] == r[3] && (r[1] - 520.0).abs() <= 3.0 && r[0] <= 110.0 && r[2] >= 890.0);
        assert!(edge, "{:?}", found.rules);
    }

    #[test]
    fn the_corner_order_does_not_matter() {
        let src = raster(64, 48, |x, y| [(x * 4) as u8, (y * 5) as u8, 128]);
        let q = [[4.0, 3.0], [60.0, 6.0], [58.0, 44.0], [2.0, 40.0]];
        let a = warp(&src, 64, 48, q).unwrap();
        let b = warp(&src, 64, 48, [q[2], q[0], q[3], q[1]]).unwrap();
        assert_eq!(a, b);
        // Left to right the red channel grows, top to bottom the green one does.
        let px = |x: u32, y: u32| &a.rgb[((y * a.width + x) * 3) as usize..][..3];
        assert!(px(a.width - 3, 10)[0] > px(2, 10)[0] + 100);
        assert!(px(10, a.height - 3)[1] > px(10, 2)[1] + 100);
    }

    #[test]
    fn transparency_becomes_white() {
        let src = vec![0u8; 8 * 8 * 4];
        let out = warp(&src, 8, 8, [[0.0, 0.0], [8.0, 0.0], [8.0, 8.0], [0.0, 8.0]]).unwrap();
        assert!(out.rgb.iter().all(|&v| v == 255));
    }

    #[test]
    fn bad_corners_and_rasters_are_errors_not_panics() {
        let src = raster(10, 10, |_, _| [0, 0, 0]);
        let line = [[0.0, 0.0], [5.0, 5.0], [10.0, 10.0], [2.0, 2.0]];
        assert!(warp(&src, 10, 10, line).is_err());
        assert!(warp(&src, 10, 10, [[f64::NAN, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]]).is_err());
        let ok = [[0.0, 0.0], [10.0, 0.0], [10.0, 10.0], [0.0, 10.0]];
        assert!(warp(&src, 11, 10, ok).is_err(), "size doesn't match the buffer");
        assert!(warp(&[], 0, 0, ok).is_err());
        // Corners far outside the raster: a capped, white picture, not a huge allocation.
        let far = [[-1e9, -1e9], [1e9, -1e9], [1e9, 1e9], [-1e9, 1e9]];
        let out = warp(&src, 10, 10, far).unwrap();
        assert!((out.width as f64) * (out.height as f64) <= MAX_PIXELS);
    }
}
