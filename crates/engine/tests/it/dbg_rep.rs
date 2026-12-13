// temporary: item 79 debug of a report's page-break tables
#[test]
#[ignore]
fn dbg_rep() {
    let path = std::env::var("DBG_PDF").unwrap();
    let page: usize = std::env::var("DBG_PAGE").unwrap().parse().unwrap();
    let mut s = pdfcraft_engine::Session::new();
    let id = s.open("x.pdf", None, std::sync::Arc::new(std::fs::read(&path).unwrap()), None).unwrap();
    let doc = s.get(id).unwrap();
    let (pages, _) = doc.export_pages_window(&[page], false);
    let p = &pages[0];
    eprintln!("size {}x{} words {} rules {} fills {} cut {}", p.width, p.height, p.words.len(), p.rules.len(), p.fills.len(), p.rules_cut);
    let mut hs: Vec<[f64; 4]> = p.rules.iter().copied().filter(|r| r[1] == r[3]).collect();
    hs.sort_by(|a, b| b[1].total_cmp(&a[1]));
    for r in hs.iter().filter(|r| r[1] < std::env::var("DBG_HBELOW").ok().and_then(|v| v.parse::<f64>().ok()).unwrap_or(1e9)).take(14) {
        eprintln!("H {:?}", r.map(|v| (v * 10.0).round() / 10.0));
    }
    let mut vs: Vec<[f64; 4]> = p.rules.iter().copied().filter(|r| r[0] == r[2]).collect();
    vs.sort_by(|a, b| a[0].total_cmp(&b[0]));
    for r in vs.iter().filter(|r| r[1].min(r[3]) < std::env::var("DBG_HBELOW").ok().and_then(|v| v.parse::<f64>().ok()).unwrap_or(1e9)).take(16) {
        eprintln!("V {:?}", r.map(|v| (v * 10.0).round() / 10.0));
    }
    for w in p.words.iter().take(14) {
        eprintln!("W {:?} {:?}", w.text, w.rect.map(|v| (v * 10.0).round() / 10.0));
    }
    let below: f64 = std::env::var("DBG_BELOW").ok().and_then(|v| v.parse().ok()).unwrap_or(-1.0);
    for w in p.words.iter().filter(|w| w.rect[3] < below) {
        eprintln!("BW {:?} {:?}", w.text, w.rect.map(|v| (v * 10.0).round() / 10.0));
    }
    let ws = std::env::var("DBG_WORDS").unwrap_or_default();
    for w in p.words.iter().filter(|w| ws.split(',').any(|t| t == w.text)) {
        eprintln!("FW {:?} {:?}", w.text, w.rect.map(|v| (v * 10.0).round() / 10.0));
    }
}

#[test]
#[ignore]
fn dbg_export() {
    let path = std::env::var("DBG_PDF").unwrap();
    let out = std::env::var("DBG_OUT").unwrap();
    let mut s = pdfcraft_engine::Session::new();
    let id = s.open("x.pdf", None, std::sync::Arc::new(std::fs::read(&path).unwrap()), None).unwrap();
    let doc = s.get(id).unwrap();
    for (f, ext) in [
        (pdfcraft_engine::compare::OfficeFormat::Docx, "docx"),
        (pdfcraft_engine::compare::OfficeFormat::Markdown, "md"),
        (pdfcraft_engine::compare::OfficeFormat::Html, "html"),
    ] {
        std::fs::write(format!("{out}.{ext}"), doc.export_office_checked(f).bytes).unwrap();
    }
}

#[test]
#[ignore]
fn dbg_xs() {
    let path = std::env::var("DBG_PDF").unwrap();
    let page: usize = std::env::var("DBG_PAGE").unwrap().parse().unwrap();
    let mut s = pdfcraft_engine::Session::new();
    let id = s.open("x.pdf", None, std::sync::Arc::new(std::fs::read(&path).unwrap()), None).unwrap();
    let doc = s.get(id).unwrap();
    let (pages, _) = doc.export_pages_window(&[page], false);
    let p = &pages[0];
    let mut xs: Vec<(i64, f64, f64)> = Vec::new();
    for r in p.rules.iter().filter(|r| r[0] == r[2]) {
        let x = (r[0] * 10.0).round() as i64;
        match xs.iter_mut().find(|e| e.0 == x) {
            Some(e) => {
                e.1 = e.1.min(r[1].min(r[3]));
                e.2 = e.2.max(r[1].max(r[3]));
            }
            None => xs.push((x, r[1].min(r[3]), r[1].max(r[3]))),
        }
    }
    xs.sort_by_key(|e| e.0);
    for e in xs {
        eprintln!("X {} {:.1}..{:.1}", e.0 as f64 / 10.0, e.1, e.2);
    }
    let mut ys: Vec<(i64, f64, f64)> = Vec::new();
    for r in p.rules.iter().filter(|r| r[1] == r[3]) {
        let y = (r[1] * 10.0).round() as i64;
        match ys.iter_mut().find(|e| e.0 == y) {
            Some(e) => {
                e.1 = e.1.min(r[0].min(r[2]));
                e.2 = e.2.max(r[0].max(r[2]));
            }
            None => ys.push((y, r[0].min(r[2]), r[0].max(r[2]))),
        }
    }
    ys.sort_by_key(|e| -e.0);
    for e in ys.iter().take(6) {
        eprintln!("Y {} {:.1}..{:.1}", e.0 as f64 / 10.0, e.1, e.2);
    }
    for e in ys.iter().rev().take(3) {
        eprintln!("Y {} {:.1}..{:.1}", e.0 as f64 / 10.0, e.1, e.2);
    }
}
