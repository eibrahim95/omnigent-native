//! Counts of the transcript's work on the thread that does it, so a test
//! can tell that a frame or a stream event costs as much with five
//! thousand rows read as with fifty (the spec's "rendering should scale
//! with the viewport", P12-5). Counting is a thread-local add: free next
//! to the work counted.

use std::cell::Cell;

/// What the transcript did since the counts were last taken.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Work {
    /// Times the page was drawn anew rather than reused.
    pub renders: usize,
    /// Rows the scroll drew or measured.
    pub rows_drawn: usize,
    /// Bubbles built from the transcript's items.
    pub bubbles_built: usize,
    /// Rows read again when the transcript changed: keyed, compared with
    /// how they were, and their items cloned or looked up.
    pub rows_synced: usize,
}

thread_local! {
    static WORK: Cell<Work> = Cell::new(Work::default());
}

/// Takes the counts, starting them afresh.
pub fn take() -> Work {
    WORK.with(|work| work.take())
}

pub(super) fn add(count: impl FnOnce(&mut Work)) {
    WORK.with(|work| {
        let mut now = work.get();
        count(&mut now);
        work.set(now);
    });
}
