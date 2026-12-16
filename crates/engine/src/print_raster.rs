//! Print as image (Acrobat's Advanced Print Setup ▸ Print As Image): every page
//! sent to the printer as a picture at a chosen resolution, for printers that skip text,
//! shading or transparency. The pages are rendered the way the viewer shows them (reading
//! colours off, the print's own colours) with only what the print's content choice keeps, made
//! into an image-only document, and that document is imposed on the paper like any other. The
//! print is no longer searchable text.

use pdfcraft_cos::{SaveOptions, write_incremental};
use pdfcraft_print::{Content, Raster};
use pdfcraft_render::{PRINT_TAG, PageRenderer, RenderRequest};

use crate::export::encode_png;
use crate::{Document, guard};

/// `doc`'s pages `pages` (0-based, each once, in the order given) as an image-only PDF, one
/// page per entry, the size of the source page as displayed, drawing what `content` prints.
/// Pages too large for the renderer at `raster.dpi` render at the largest resolution it allows, and the answer says so.
pub fn rasterize(doc: &Document, pages: &[usize], raster: &Raster, content: Content) -> Result<Vec<u8>, String> {
    let dpi = raster.dpi;
    let src = doc.export_source();
    let mut config = src.config.clone();
    // The copy below holds only what prints, so the viewer's own comment hiding plays no part.
    config.hide_comments = false;
    let printed = guard(|| -> Result<Vec<u8>, String> {
        let mut cos = pdfcraft_cos::Document::open_with_password(src.bytes.clone(), config.password.as_deref()).map_err(|e| e.to_string())?;
        pdfcraft_print::keep_printed(&mut cos, content);
        write_incremental(&cos, &SaveOptions::default()).map_err(|e| e.to_string())
    })??;
    let mut renderer = PageRenderer::new(std::sync::Arc::new(printed), config);
    let mut images: Vec<(String, Vec<u8>)> = Vec::with_capacity(pages.len());
    // the pages drawn at less than `dpi` (past the renderer's agreed pixel bound), and the lowest resolution one was drawn at
    let (mut lowered, mut lowest) = (0usize, dpi);
    for &page in pages {
        let (w, h) = src.sizes.get(page).copied().ok_or_else(|| format!("page {} does not exist", page + 1))?;
        let scale = pdfcraft_render::effective_scale(w, h, (dpi / 72.0) as f32);
        let page_dpi = f64::from(scale) * 72.0;
        // each page at its own best resolution: the pictures fill their source pages' sizes, so they need not share one
        if page_dpi < dpi - 0.5 {
            lowered += 1;
            lowest = lowest.min(page_dpi);
        }
        let r = renderer.render(RenderRequest { page, scale, tag: PRINT_TAG, ..Default::default() });
        if let Some(e) = r.error {
            return Err(format!("page {}: {e}", page + 1));
        }
        let mut rgba = r.rgba.to_vec();
        over_white(&mut rgba, raster.grayscale);
        images.push((format!("page-{}.png", page + 1), encode_png(r.width, r.height, &rgba)?));
    }
    if lowered > 0 {
        // said (item 76, review: the print never said a page was drawn at less than asked)
        pdfcraft_geom::limits::hit("print.as_image_dpi", || {
            format!(
                "{lowered} page(s) too large for the renderer's {} million pixels at {dpi} dpi were printed as images at less, the lowest at {:.0} dpi",
                pdfcraft_render::MAX_PIXELS / 1e6,
                lowest.floor()
            )
        });
    }
    // each picture fills its source page's size (a picture's pixels, rounded up, would make a page drawn at a low resolution larger)
    let sizes: Vec<(f64, f64)> = pages.iter().map(|p| src.sizes.get(*p).map_or((0.0, 0.0), |&(w, h)| (f64::from(w), f64::from(h)))).collect();
    let doc = pdfcraft_create::from_images_sized(&images, &sizes).map_err(|e| e.to_string())?;
    pdfcraft_cos::write_full(&doc, &pdfcraft_cos::SaveOptions::default()).map_err(|e| e.to_string())
}

/// Premultiplied RGBA composed over white paper (opaque), in grey when asked (Rec. 601 luma).
fn over_white(rgba: &mut [u8], grayscale: bool) {
    for px in rgba.as_chunks_mut::<4>().0 {
        let gap = 255 - u32::from(px[3]);
        let (r, g, b) = ((u32::from(px[0]) + gap).min(255), (u32::from(px[1]) + gap).min(255), (u32::from(px[2]) + gap).min(255));
        let (r, g, b) = if grayscale {
            let y = ((299 * r + 587 * g + 114 * b) / 1000).min(255);
            (y, y, y)
        } else {
            (r, g, b)
        };
        px[0] = r as u8;
        px[1] = g as u8;
        px[2] = b as u8;
        px[3] = 255;
    }
}
