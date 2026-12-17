//! Bringing the open transcript back after its stream was lost: a stream
//! that stalled, ended without `[DONE]`, did not open, or outlived a sleep
//! is opened again, and the transcript caught up from the snapshot
//! (`startStreamPump` and `reconcileOnReconnect`, `chatStore.ts:7059-7690`).

use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime};

use gpui_kit::{App, Global};

use super::source::{Refusal, StreamEnd};
use crate::sessions::{jitter, reconnect_delay};

/// How long a stream may send no bytes, heartbeats included, before it
/// counts as dropped (`SSE_STALL_TIMEOUT_MS`, `lib/sse.ts:109`). The server
/// sends a heartbeat every 15 s (`_SESSION_STREAM_HEARTBEAT_INTERVAL_S`).
pub const STALL_LIMIT: Duration = Duration::from_secs(45);

/// How far the wall clock must run ahead of the steady clock between two
/// looks for the machine to have slept: the official app recycles a stream
/// with no bytes for this long when the page shows again
/// (`SSE_STALE_RECYCLE_MS`, `chatStore.ts:7293`). The steady clock stands
/// still while the machine sleeps.
pub const WAKE_GAP: Duration = Duration::from_secs(35);

/// How many 404s in a row the stream may answer before recovery gives up:
/// a proxy answers 404 while the server restarts, so the 11th one ends it
/// (`MAX_TRANSIENT_404_RETRIES`, `chatStore.ts:2225`).
pub const NOT_FOUND_RETRIES: u32 = 10;

/// How long the stream may keep answering with something other than an
/// event stream, such as an auth proxy's sign-in page, before recovery
/// gives up (`NON_SSE_STREAM_GIVE_UP_MS`, `chatStore.ts:2228`).
pub const NOT_STREAM_LIMIT: Duration = Duration::from_secs(60);

/// How many times a snapshot that could not be read after a reopen is
/// tried again before recovery leaves the rows to the stream as they are.
pub const BACKFILL_RETRIES: u32 = 10;

/// How long the stream may fail to open in a row, the server unreachable
/// or answering 5xx, before the page shows the connection notice while it
/// goes on trying in the background.
pub const UNREACHABLE_NOTICE: Duration = Duration::from_secs(30);

/// The clocks recovery reads: the stall limit the stream thread applies,
/// and the wall clock a sleep is told by. Tests set their own as a global.
#[derive(Clone)]
pub struct Liveness {
    pub stall: Duration,
    pub wall: Arc<dyn Fn() -> SystemTime + Send + Sync>,
}

impl Default for Liveness {
    fn default() -> Self {
        Self {
            stall: STALL_LIMIT,
            wall: Arc::new(SystemTime::now),
        }
    }
}

impl Global for Liveness {}

impl Liveness {
    /// The global one, or the real clocks.
    pub fn of(cx: &App) -> Self {
        cx.try_global::<Self>().cloned().unwrap_or_default()
    }
}

/// What to do after the stream ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Next {
    /// Open it again after this wait.
    Reopen(Duration),
    /// Leave it closed.
    Stop,
}

/// The stream's recovery: how many openings failed in a row, how many of
/// them the server answered 404, since when it has answered with no event
/// stream, since when it has not opened for want of an answer, how many
/// snapshot reads after a reopen failed in a row, and the
/// two clocks at the last look, which tell a sleep.
#[derive(Default)]
pub struct Recovery {
    failed_opens: u32,
    failed_reads: u32,
    not_found: u32,
    not_stream_since: Option<Instant>,
    unopened_since: Option<Instant>,
    last_look: Option<(Instant, SystemTime)>,
}

impl Recovery {
    /// What follows `end`, at `now` on the steady clock. A stream lost
    /// after it opened is opened again at once; one that did not open waits
    /// longer each time, from 250 ms doubling to 5 s (`awaitReconnectDelay`,
    /// `lib/reconnectBackoff.ts`). A deliberate close stops it, and so does
    /// a 401 or 403 at once, the 11th 404 in a row, or 60 s of answers that
    /// are no event stream (`chatStore.ts:7521-7577`).
    pub fn after(&mut self, end: StreamEnd, now: Instant) -> Next {
        match end {
            StreamEnd::Dropped => {
                self.failed_opens = 0;
                Next::Reopen(Duration::ZERO)
            }
            StreamEnd::Unopened => {
                self.unopened_since.get_or_insert(now);
                self.failed()
            }
            StreamEnd::Refused(Refusal::NotFound) => {
                self.not_found += 1;
                if self.not_found > NOT_FOUND_RETRIES {
                    Next::Stop
                } else {
                    self.failed()
                }
            }
            StreamEnd::NotStream => {
                let since = *self.not_stream_since.get_or_insert(now);
                if now.saturating_duration_since(since) >= NOT_STREAM_LIMIT {
                    Next::Stop
                } else {
                    self.failed()
                }
            }
            StreamEnd::Closed | StreamEnd::Refused(_) => Next::Stop,
        }
    }

    /// The stream opened: only that clears the counts of 404s and of
    /// answers that were no event stream (`chatStore.ts:7584-7586`), and
    /// the time it went unanswered.
    pub fn opened(&mut self) {
        self.failed_opens = 0;
        self.not_found = 0;
        self.not_stream_since = None;
        self.unopened_since = None;
    }

    /// Whether, at `now`, the stream has gone unanswered (the server
    /// unreachable or failing) for [`UNREACHABLE_NOTICE`] or longer since
    /// it last opened.
    pub fn unreachable(&self, now: Instant) -> bool {
        self.unopened_since
            .is_some_and(|since| now.saturating_duration_since(since) >= UNREACHABLE_NOTICE)
    }

    fn failed(&mut self) -> Next {
        self.failed_opens += 1;
        Next::Reopen(reconnect_delay(self.failed_opens, jitter()))
    }

    /// The snapshot read after a reopen failed, and asking again may help:
    /// the next try waits longer each time, from 250 ms doubling to 5 s,
    /// and the 11th failure in a row leaves it. Only a snapshot read clears
    /// the count, since the stream opens fine meanwhile.
    pub fn read_failed(&mut self) -> Next {
        self.failed_reads += 1;
        if self.failed_reads > BACKFILL_RETRIES {
            Next::Stop
        } else {
            Next::Reopen(reconnect_delay(self.failed_reads, jitter()))
        }
    }

    /// The snapshot was read.
    pub fn read(&mut self) {
        self.failed_reads = 0;
    }

    /// Starts afresh, as on Reload.
    pub fn reset(&mut self) {
        self.opened();
        self.read();
    }

    /// The machine woke: the stream is opened again at once, but the
    /// counts that end recovery go on.
    pub fn wake(&mut self) {
        self.failed_opens = 0;
    }

    /// Takes a look at both clocks and says whether the machine slept since
    /// the last one.
    pub fn woke(&mut self, steady: Instant, wall: SystemTime) -> bool {
        let last = self.last_look.replace((steady, wall));
        last.is_some_and(|(last_steady, last_wall)| {
            let walked = wall.duration_since(last_wall).unwrap_or_default();
            let ran = steady.saturating_duration_since(last_steady);
            walked.saturating_sub(ran) >= WAKE_GAP
        })
    }
}
