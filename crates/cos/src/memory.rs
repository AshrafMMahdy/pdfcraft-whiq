//! WHIQ (item 76): the process's memory budget, which every in-memory limit of the engine is a share of — the same rule as the other
//! craft engines (WordCraft's `wordcraft_doc::memory`, GridCraft's `gridcraft_core::memory`).
//!
//! The owner's rule: no tool is limited by file size. What has to sit in memory (a page's pixels, a font, a document's text) is
//! bounded by the machine's memory, never by a fixed number, and a limit that is reached is said, never a silent cut. The budget is
//! the `--max-memory-mb` the host gave (the platform sizes it from the machine); without one, half the machine's memory where it can
//! be read, else 4 GiB.

use std::sync::atomic::{AtomicU64, Ordering};

static BUDGET: AtomicU64 = AtomicU64::new(0);

/// The memory budget in bytes.
// AGREED LIMIT (owner, 2026-11-28): without --max-memory-mb, half the machine's memory (4 GiB where the system does not tell it), at
// least 256 MiB — every in-memory limit is a share of it; server_status says which — why: item 26 rule 5, "Timers, memory, and safety -
// agreed" (as WordCraft's and GridCraft's; classified in item 76) — necessary because the work must stop before the machine runs out.
pub fn budget() -> u64 {
    match BUDGET.load(Ordering::Relaxed) {
        0 => machine_memory().map(|m| m / 2).unwrap_or(4 << 30).max(256 << 20),
        b => b,
    }
}

/// [`budget`] as a `usize` (the whole address space where it is smaller).
pub fn budget_bytes() -> usize {
    usize::try_from(budget()).unwrap_or(usize::MAX)
}

/// Where the budget comes from, for server_status and the refusals.
pub fn budget_source() -> &'static str {
    if BUDGET.load(Ordering::Relaxed) != 0 {
        "--max-memory-mb"
    } else if machine_memory().is_some() {
        "half the machine's memory"
    } else {
        "4 GiB (the system does not tell its memory)"
    }
}

/// Set the memory budget (bytes; 0 goes back to the machine's default).
pub fn set_budget(bytes: u64) {
    BUDGET.store(bytes, Ordering::Relaxed);
}

/// Physical memory of the machine, where the platform tells it without native calls (Linux).
pub fn machine_memory() -> Option<u64> {
    // Read once: the size of the machine does not change while the process runs, and the budget is asked for per image.
    static MACHINE: std::sync::OnceLock<Option<u64>> = std::sync::OnceLock::new();
    *MACHINE.get_or_init(read_machine_memory)
}

fn read_machine_memory() -> Option<u64> {
    let text = std::fs::read_to_string("/proc/meminfo").ok()?;
    let line = text.lines().find(|l| l.starts_with("MemTotal:"))?;
    let kb: u64 = line.split_whitespace().nth(1)?.parse().ok()?;
    kb.checked_mul(1024)
}

/// `bytes` in MB, rounded up ("16 MB", "16.1 MB"), so a size just past a limit never reads as the limit itself.
pub fn mb(bytes: u64) -> String {
    // (MiB, 1,048,576 bytes: the unit the figure is in)
    if bytes.is_multiple_of(1 << 20) {
        format!("{} MiB", bytes >> 20)
    } else {
        let tenths = bytes.saturating_mul(10).div_ceil(1 << 20);
        format!("{}.{} MiB", tenths / 10, tenths % 10)
    }
}

/// `Err` in words when `bytes` (what `what` would hold in memory) is past the budget: the size, the budget, where it comes from, and
/// `instead`, the way to ask for less. Nothing was done.
pub fn fits(bytes: u64, what: &str, instead: &str) -> Result<(), String> {
    let b = budget();
    if bytes <= b {
        return Ok(());
    }
    // (two sizes that round to the same figure are given in bytes, so the refusal never reads "7960.7 MiB, past 7960.7 MiB")
    let (need, have) = if mb(bytes) == mb(b) { (format!("{bytes} bytes"), format!("{b}-byte")) } else { (mb(bytes), mb(b)) };
    Err(format!("{what} would hold {need} in memory, past this process's {have} memory budget ({}). Nothing was done: {instead}", budget_source()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_budget_is_the_flag_or_the_machine_and_refuses_in_words() {
        set_budget(64 << 20);
        assert_eq!(budget(), 64 << 20);
        assert!(fits(64 << 20, "x", "y").is_ok());
        let e = fits((64 << 20) + 1, "rendering page 1 at 600 dpi", "ask for a lower dpi").unwrap_err();
        assert!(e.contains("64.1 MiB") && e.contains("64 MiB memory budget") && e.contains("--max-memory-mb") && e.contains("lower dpi"), "{e}");
        set_budget(0);
        assert!(budget() >= 256 << 20);
    }
}
