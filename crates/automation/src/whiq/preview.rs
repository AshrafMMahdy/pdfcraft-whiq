//! `render`: a window of pages (the platform's preview pane renders with it too) — vector SVG with an
//! invisible selectable text layer (default), or PNG. Only the pages asked for are drawn.

use std::sync::Arc;

use serde_json::{Map, Value, json};

use super::contract::{WhiqError, classify, code, parse_pages};
use super::engine::{Ctx, Engine, Reply, Res, handle};
use pdfcraft_engine::DocId;
use pdfcraft_render::{RenderConfig, RenderRequest, SvgRenderer};

/// PNG resolution when none is asked for.
// AGREED LIMIT (owner, 2026-11-28): 110 dpi — `render`'s PNG resolution when none is asked; the answer gives each page's `dpi` — why:
// item 26 rule 4, a default said in the answer (classified in item 76) — arbitrary by agreement.
const DEFAULT_DPI: f64 = 110.0;

pub fn render_preview(e: &mut Engine, a: &Map<String, Value>, ctx: &Ctx) -> Res<Reply> {
    let id = e.target(a, Some("path"))?;
    let (count, name, display, config, sizes) = {
        let d = e.doc(id)?;
        let config = e
            .auto
            .session
            .render_config(d.id)
            .unwrap_or_else(|| RenderConfig { password: d.password.as_deref().map(Arc::from), ..Default::default() });
        let sizes: Vec<(f32, f32, u16)> = d.info.pages.iter().map(|p| (p.width, p.height, p.rotation)).collect();
        (d.info.pages.len(), d.name.clone(), d.display.clone(), config, sizes)
    };
    let selection = parse_pages(a.get("pages").unwrap_or(&json!(1)), count)?;
    let from = a.get("continue_from").and_then(Value::as_u64).map_or(0, |n| usize::try_from(n).unwrap_or(usize::MAX));
    if from > selection.len() {
        return Err(WhiqError::new(
            code::OUT_OF_RANGE,
            format!("continue_from {from} is past the {} page(s) asked for", selection.len()),
            "start again without continue_from",
        ));
    }
    let png = matches!(a.get("format").and_then(Value::as_str), Some("png"));
    let text_layer = a.get("text_layer").and_then(Value::as_bool).unwrap_or(true);
    // (item 76: any resolution above 0 — it was 9 to 1,200; the renderer's own agreed bound of 8,192 pixels a side and 64 million a
    // page draws a page asked larger at less, and the answer says the dpi drawn)
    let dpi = a.get("dpi").and_then(Value::as_f64).unwrap_or(DEFAULT_DPI);
    if !dpi.is_finite() || dpi <= 0.0 {
        return Err(WhiqError::new(code::INVALID_ARGUMENT, format!("dpi {dpi} is not a resolution"), "send a dpi above 0 (110 when left out)"));
    }
    // (item 26, rule 2: pages while they fit the answer rule — a PNG counted as sent, in base64 — 4,096 characters left for the rest)
    let budget = super::answer_cap::MAX_ANSWER_CHARS - super::answer_cap::PAGE_RESERVE;
    let out_dir = match a.get("out_dir").and_then(Value::as_str).filter(|s| !s.trim().is_empty()) {
        Some(d) => {
            let (dir, _) = e.resolve_output(d, true)?;
            std::fs::create_dir_all(&dir).map_err(|err| classify(&format!("{}: {err}", dir.display()), "render"))?;
            Some(dir)
        }
        None => None,
    };
    let stem = std::path::Path::new(&name).file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_else(|| "page".into());
    let rest = selection.get(from..).unwrap_or_default().to_vec();
    ctx.stage("rendering pages", rest.len() as u64);
    let mut pages: Vec<Value> = Vec::new();
    let mut images: Vec<Vec<u8>> = Vec::new();
    let overwrite = a.get("overwrite").and_then(Value::as_bool).unwrap_or(false);
    let mut renamed: Vec<Value> = Vec::new();
    // counted as sent (item 76, review: estimates of 400 and 200 characters, and SVG counted in bytes, not as the answer rule counts):
    // the answer's own fields, and the 600 characters its continuation fields may take (export_markdown's agreed figure, for the same
    // fields)
    let mut used = super::answer_cap::answer_chars(
        &json!({"document": handle(id), "name": name, "page_count": count, "format": if png { "png" } else { "svg" }, "text_layer": !png && text_layer, "pages": []}),
    ) + 600;
    let mut done = 0usize;
    for &p in &rest {
        ctx.check()?;
        let (w, h, rot) = sizes.get(p).copied().unwrap_or((0.0, 0.0, 0));
        let mut entry = json!({"page": p + 1, "width": w, "height": h, "rotation": rot});
        let (bytes, ext): (Vec<u8>, &str) = if png {
            let r = e.auto.renderer(DocId(id)).map_err(|err| classify(&err.to_string(), "render"))?;
            let shot = r.render(RenderRequest { page: p, scale: (dpi / 72.0) as f32, ..Default::default() });
            if let Some(err) = shot.error {
                entry["error"] = json!(err);
                pages.push(entry);
                done += 1;
                continue;
            }
            let data = crate::encode_png(shot.width, shot.height, &shot.rgba).map_err(|err| classify(&err.to_string(), "render"))?;
            entry["pixels"] = json!([shot.width, shot.height]);
            // (item 76, fault: the renderer's warnings were dropped here, while page_render says them)
            if !shot.warnings.is_empty() {
                entry["warnings"] = json!(shot.warnings.iter().map(|&w| crate::pages::render_warning_text(w)).collect::<Vec<_>>());
            }
            // (item 26, fault I2: the dpi drawn is said — the renderer holds a page to 8,192 px a side and 64 MP, so a large page is drawn
            // at less than asked; the asked dpi was reported)
            // (width and height are the page as displayed, its rotation applied: no swap — item 26 blind review, a page rotated 90°
            // at 600 dpi reported 247.4 dpi for a true 175)
            let across = w;
            let used = if across > 0.0 { f64::from(shot.width) * 72.0 / f64::from(across) } else { dpi };
            if used < dpi - 0.5 {
                entry["dpi"] = json!((used * 10.0).round() / 10.0);
                entry["dpi_asked"] = json!(dpi);
                entry["dpi_note"] = json!("drawn at less than asked: the renderer draws a page at most 8,192 pixels a side and 64 million pixels");
            } else {
                entry["dpi"] = json!(dpi);
            }
            (data, "png")
        } else {
            let text = if text_layer { e.auto.page_texts(DocId(id), &[p]).ok().and_then(|mut v| v.pop()) } else { None };
            let renderer = e.svg.entry(id).or_insert_with(|| SvgRenderer::new(display.clone(), config.clone()));
            if !Arc::ptr_eq(renderer.bytes(), &display) {
                *renderer = SvgRenderer::new(display.clone(), config.clone());
            }
            match renderer.page(p, text.as_deref()) {
                Ok(svg) => {
                    if !svg.warnings.is_empty() {
                        entry["warnings"] = json!(svg.warnings.iter().map(|&w| crate::pages::render_warning_text(w)).collect::<Vec<_>>());
                    }
                    (svg.svg.into_bytes(), "svg")
                }
                Err(err) => {
                    entry["error"] = json!(err);
                    pages.push(entry);
                    done += 1;
                    continue;
                }
            }
        };
        // the page's entry as it will be sent (a PNG goes beside it, counted in base64 as sent)
        let mut probe = entry.clone();
        match &out_dir {
            Some(dir) => {
                probe["path"] = json!(dir.join(format!("{stem}_p{:04}.{ext}", p + 1)).to_string_lossy());
                probe["bytes"] = json!(bytes.len());
            }
            None if png => probe["image"] = json!(images.len()),
            None => probe["svg"] = json!(String::from_utf8_lossy(&bytes)),
        }
        let n = super::answer_cap::answer_chars(&probe) + 1 + if out_dir.is_none() && png { bytes.len().div_ceil(3) * 4 } else { 0 };
        if !pages.is_empty() && used + n > budget {
            break;
        }
        used += n;
        match &out_dir {
            Some(dir) => {
                // (item 26, fault I4: a page file over an existing one keeps the OLD_ copy, as every other write; it was replaced)
                let (file, kept) = e.resolve_output(&dir.join(format!("{stem}_p{:04}.{ext}", p + 1)).to_string_lossy(), overwrite)?;
                renamed.extend(kept);
                crate::paths::write_atomic(&file, &bytes).map_err(|err| classify(&err.to_string(), "render"))?;
                e.wrote(&file);
                entry["path"] = json!(file.to_string_lossy());
                entry["bytes"] = json!(bytes.len());
            }
            None if png => {
                entry["image"] = json!(images.len());
                images.push(bytes);
            }
            None => entry = probe,
        }
        pages.push(entry);
        done += 1;
        ctx.step(done as u64);
    }
    let mut v = json!({"document": handle(id), "name": name, "page_count": count, "format": if png { "png" } else { "svg" }, "text_layer": !png && text_layer, "pages": pages});
    if !renamed.is_empty() {
        v["previous_files_renamed"] = json!(renamed);
    }
    let next = from + done;
    if next < selection.len() {
        v["truncated"] = json!(true);
        v["continue_from"] = json!(next);
        v["next_page"] = json!(selection.get(next).map(|p| p + 1));
        v["total"] = json!(selection.len());
        v["next_step"] = json!(format!(
            "{} of {} pages fit in this answer; call render again with the same arguments and continue_from: {next}",
            next,
            selection.len()
        ));
    }
    Ok(Reply { value: v, images })
}
