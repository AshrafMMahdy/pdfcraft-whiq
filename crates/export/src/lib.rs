//! pdfcraft-export — Export a PDF ▸ Word, HTML, RTF, Markdown (L4).
//!
//! The engine reduces each page to [`Page`]: paragraphs (text, box, size, bold/italic) and
//! images (encoded bytes and box), in reading order. The writers turn that into a flowing
//! document: headings are the paragraphs set larger than the body text; a block that
//! continues another on its line (an italic word, a link) is a run of that block's paragraph, and
//! a paragraph that wraps onto the next line runs on there. Word keeps pages with
//! rotated text, or text overlapped by artwork or watermark-sized text, as positioned, editable
//! shapes to avoid reflowing overlays; other pages flow with images inline.

#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]

mod pptx;
mod zip;

pub use pptx::pptx;
pub use zip::Zip;

mod as_docx;
mod as_html;
mod as_markdown;
mod as_rtf;
mod as_xlsx;
mod flow;
mod layout;
mod scan_lines;

pub use as_docx::docx;
pub(crate) use as_docx::hex;
#[cfg(test)]
use as_docx::{MAX_MEDIA, docx_table};
pub(crate) use as_html::esc;
pub use as_html::html;
#[cfg(test)]
use as_html::{allowed, base64};
#[cfg(test)]
use as_markdown::{emphasis, paragraph};
pub use as_markdown::{markdown, markdown_pages};
pub use as_rtf::rtf;
pub use as_xlsx::{Sheets, Workbook, xlsx};
#[cfg(test)]
use flow::list_item;
pub use layout::{Align, Block, COL_TOL, Cell, Image, Page, Table, Word, hyphen_runs_on, reading_order, reads_right_to_left, running_lines};
#[cfg(test)]
use layout::{LOOKUP_STEPS, MAX_COLS, body_size};
pub(crate) use layout::{Run, flowing_paragraphs};
#[cfg(test)]
pub(crate) use layout::{tables, tables_in};
pub use scan_lines::{ScanLines, Straight, scan_lines};

#[cfg(test)]
mod tests;

thread_local! {
    /// WHIQ (item 76): what an export left simpler than the page on this thread (said by the caller, then cleared).
    static NOTES: std::cell::RefCell<Vec<String>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// Note `what` once for the export in progress.
pub(crate) fn note(what: String) {
    NOTES.with(|n| {
        let mut n = n.borrow_mut();
        if !n.contains(&what) {
            n.push(what);
        }
    });
}

/// What the last exports on this thread left simpler than the page (each once), cleared.
pub fn take_notes() -> Vec<String> {
    NOTES.with(|n| std::mem::take(&mut *n.borrow_mut()))
}
