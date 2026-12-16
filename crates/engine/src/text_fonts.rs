//! Explicit document-font discovery. Interface fallbacks never enter this catalogue.
use std::path::{Path, PathBuf};

#[derive(Clone, Debug)]
pub struct FontFile {
    pub path: PathBuf,
    pub family: String,
    pub face: String,
}

/// Standard user-installed font folders; discovery is performed only on request.
pub fn installed_directories() -> Vec<PathBuf> {
    let home = std::env::var_os("HOME").map(PathBuf::from);
    if cfg!(target_os = "macos") {
        let mut dirs = vec![PathBuf::from("/Library/Fonts")];
        if let Some(home) = home {
            dirs.push(home.join("Library/Fonts"));
        }
        dirs
    } else if cfg!(windows) {
        let mut dirs = std::env::var_os("WINDIR").map(|p| PathBuf::from(p).join("Fonts")).into_iter().collect::<Vec<_>>();
        if let Some(local) = std::env::var_os("LOCALAPPDATA") {
            dirs.push(PathBuf::from(local).join("Microsoft/Windows/Fonts"));
        }
        dirs
    } else {
        let mut dirs = vec![PathBuf::from("/usr/share/fonts"), PathBuf::from("/usr/local/share/fonts")];
        if let Some(home) = home {
            dirs.extend([home.join(".local/share/fonts"), home.join(".fonts")]);
        }
        dirs
    }
}

/// Bounded, symlink-free scan. Only standalone, openly licensed, embeddable faces are listed.
/// The caller controls roots (automation resolves confinement before calling this).
pub fn discover(roots: &[PathBuf]) -> Vec<FontFile> {
    discover_said(roots).0
}

/// [`discover`], with the font files that were left out and why (WHIQ item 76: every root, entry and depth is walked and every font
/// file read, one at a time — it stopped at 16 roots, 4,096 entries, 4 folders deep, 64 MiB read and 16 MiB a file, without a word).
/// A file larger than the 16 MiB PdfCraft embeds (D46), or one that is not a usable font, is left out and named with its reason.
pub fn discover_said(roots: &[PathBuf]) -> (Vec<FontFile>, Vec<(PathBuf, String)>) {
    use std::io::Read;
    let mut pending: Vec<PathBuf> = roots.to_vec();
    let mut files = Vec::new();
    let mut left = Vec::new();
    let mut seen = std::collections::HashSet::new();
    let most = pdfcraft_fonts::pdf::MAX_SFNT as u64;
    while let Some(path) = pending.pop() {
        let Ok(meta) = std::fs::symlink_metadata(&path) else { continue };
        if meta.file_type().is_symlink() || !seen.insert(path.clone()) {
            continue;
        }
        if meta.is_dir() {
            if let Ok(children) = std::fs::read_dir(&path) {
                pending.extend(children.filter_map(Result::ok).map(|p| p.path()));
            }
        } else if meta.is_file() && font_extension(&path) {
            if meta.len() > most {
                left.push((path, pdfcraft_fonts::embedding::too_large_font(meta.len())));
                continue;
            }
            let mut bytes = Vec::new();
            // (each reason as it is: unreadable, the asset policy, the licence, not a font — never one guess for all)
            if let Err(e) = std::fs::File::open(&path).and_then(|f| f.take(most.saturating_add(1)).read_to_end(&mut bytes)) {
                left.push((path, format!("could not be read: {e}")));
                continue;
            }
            if let Err(why) = pdfcraft_fonts::embedding::validate_document_input(&bytes) {
                left.push((path, why));
                continue;
            }
            match pdfcraft_fonts::embedding::names(&bytes) {
                Ok((family, face)) => files.push(FontFile { path, family, face }),
                Err(why) => left.push((path, why)),
            }
        }
    }
    files.sort_by(|a, b| a.face.cmp(&b.face).then(a.path.cmp(&b.path)));
    (files, left)
}
fn font_extension(path: &Path) -> bool {
    path.extension().and_then(std::ffi::OsStr::to_str).is_some_and(|e| e.eq_ignore_ascii_case("ttf") || e.eq_ignore_ascii_case("otf"))
}
