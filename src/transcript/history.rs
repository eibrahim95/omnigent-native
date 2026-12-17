//! When the open transcript reads its next older page of items: only when
//! the reader asks for what is above by scrolling up near the top, one
//! page at a time, as the official `HistoryAutoLoader` decides it
//! (`chatBubbleParts.tsx:2047-2320`), and never again once a page failed.

/// How close to the top an upward scroll asks for the older page: 2.5
/// views, and at least 1,200 px (`HISTORY_LOAD_TOP_VIEWPORTS`,
/// `HISTORY_LOAD_TOP_MIN_PX`, `chatBubbleParts.tsx:1994-2005`).
const NEAR_TOP_VIEWS: f32 = 2.5;
const NEAR_TOP_LEAST: f32 = 1200.;
/// Upward ticks closer than this belong to one gesture
/// (`WHEEL_GESTURE_QUIET_MS`, `:2014`).
const GESTURE_QUIET: f64 = 0.3;
/// The pages one gesture may read after its first while each adds no row
/// (`SEEK_PAGES_PER_GESTURE`, `:2022`).
const PAGES_PER_GESTURE: u32 = 30;

/// Whether a reader `top` px from the top of a view `height` px tall is
/// near enough the top to ask for the older page.
pub fn near_top(top: f32, height: f32) -> bool {
    top < (height * NEAR_TOP_VIEWS).max(NEAR_TOP_LEAST)
}

/// The paging of one opened transcript. Opening it again, or a reading
/// that could not keep the pages read, starts afresh, and a page read for
/// an earlier reading is dropped.
#[derive(Debug)]
pub struct History {
    /// Which opening of the transcript this is.
    generation: u64,
    /// A page is on its way.
    loading: bool,
    /// A page failed: no other is read until the session is opened again.
    stopped: bool,
    /// The reader asked for what is above, and no page served it yet.
    asked: bool,
    /// When the last upward tick came, on the page's clock.
    last_tick: Option<f64>,
    /// The rows shown when the gesture being served began, while it may
    /// still read on by itself.
    seeking_from: Option<usize>,
    pages_left: u32,
    /// Whether the current gesture has read a page.
    fetched: bool,
}

impl Default for History {
    fn default() -> Self {
        Self {
            generation: 0,
            loading: false,
            stopped: false,
            asked: false,
            last_tick: None,
            seeking_from: None,
            pages_left: PAGES_PER_GESTURE,
            fetched: false,
        }
    }
}

impl History {
    /// The transcript was opened again, or read again without the pages
    /// read before: what was asked or on its way is for the last reading.
    pub fn reopened(&mut self) {
        *self = Self {
            generation: self.generation + 1,
            ..Self::default()
        };
    }

    pub fn generation(&self) -> u64 {
        self.generation
    }

    pub fn is_loading(&self) -> bool {
        self.loading
    }

    /// One upward tick of the wheel, a key or the scrollbar at `now`. The
    /// first after a quiet gap starts a gesture with a fresh budget.
    pub fn scrolled_up(&mut self, now: f64) {
        let fresh = self.last_tick.is_none_or(|last| now - last > GESTURE_QUIET);
        self.last_tick = Some(now);
        self.asked = true;
        if fresh {
            self.seeking_from = None;
            self.pages_left = PAGES_PER_GESTURE;
            self.fetched = false;
        }
    }

    /// Scrolling down withdraws the request: a page on its way still
    /// lands, but nothing reads on after it.
    pub fn scrolled_down(&mut self) {
        self.asked = false;
        self.seeking_from = None;
    }

    /// Whether to read the older page now, with the reader near the top
    /// or not, `rows` the rows shown (asked only then), and `landed` when
    /// a page just came. Starts the read when it says yes.
    pub fn should_read(
        &mut self,
        near_top: bool,
        rows: impl FnOnce() -> usize,
        landed: bool,
    ) -> bool {
        if self.loading || self.stopped || !near_top {
            return false;
        }
        let rows = rows();
        let read = if self.asked {
            self.asked = false;
            if self.fetched {
                if self.pages_left == 0 {
                    return false;
                }
                self.pages_left -= 1;
            }
            self.fetched = true;
            self.seeking_from.get_or_insert(rows);
            true
        } else {
            // A page that showed nothing new reads on by itself.
            match self.seeking_from {
                Some(from) if landed && rows <= from && self.pages_left > 0 => {
                    self.pages_left -= 1;
                    true
                }
                Some(_) if landed => {
                    self.seeking_from = None;
                    false
                }
                _ => false,
            }
        };
        self.loading |= read;
        read
    }

    /// Whether to read the older page with no one asking, as when the
    /// transcript shows no row at all: whenever none is on its way and
    /// paging has not stopped. Starts the read when it says yes.
    pub fn read_unasked(&mut self) -> bool {
        if self.loading || self.stopped {
            return false;
        }
        self.loading = true;
        true
    }

    /// The page read for opening `generation` came. Says whether it is
    /// still this opening's.
    pub fn landed(&mut self, generation: u64) -> bool {
        if generation != self.generation {
            return false;
        }
        self.loading = false;
        true
    }

    /// The page read for opening `generation` failed: no more pages for
    /// this opening (`loadMoreHistory`, `chatStore.ts:4566-4574`).
    pub fn failed(&mut self, generation: u64) -> bool {
        if !self.landed(generation) {
            return false;
        }
        self.stopped = true;
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_gesture_reads_on_only_while_its_pages_add_no_row() {
        let mut history = History::default();
        assert!(
            !history.should_read(true, || 10, false),
            "no input, no read"
        );
        history.scrolled_up(0.);
        assert!(
            !history.should_read(false, || 10, false),
            "far from the top"
        );
        assert!(history.should_read(true, || 10, false));
        assert!(!history.should_read(true, || 10, false), "one at a time");
        let generation = history.generation();
        assert!(history.landed(generation));
        assert!(
            history.should_read(true, || 10, true),
            "the page added no row"
        );
        assert!(history.landed(generation));
        assert!(
            !history.should_read(true, || 11, true),
            "the page added a row"
        );
        assert!(
            !history.should_read(true, || 11, true),
            "until the next tick"
        );
        history.scrolled_up(1.);
        assert!(history.should_read(true, || 11, false));
    }

    #[test]
    fn a_failed_page_stops_the_paging_and_a_late_one_is_dropped() {
        let mut history = History::default();
        history.scrolled_up(0.);
        assert!(history.should_read(true, || 1, false));
        let generation = history.generation();
        history.reopened();
        assert!(!history.landed(generation), "an earlier opening's page");
        history.scrolled_up(1.);
        assert!(history.should_read(true, || 1, false));
        assert!(history.failed(history.generation()));
        history.scrolled_up(2.);
        assert!(!history.should_read(true, || 1, false), "stopped");
    }

    #[test]
    fn near_the_top_is_two_and_a_half_views_and_at_least_1200_px() {
        assert!(near_top(1199., 300.));
        assert!(!near_top(1200., 300.));
        assert!(near_top(2249., 900.));
        assert!(!near_top(2250., 900.));
    }
}
