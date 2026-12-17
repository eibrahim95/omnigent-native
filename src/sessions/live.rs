//! The session list's live updates: one session-updates socket, read on a
//! thread of its own, whose events the list takes when it polls.

use std::collections::BTreeSet;
use std::hash::{BuildHasher as _, RandomState};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use async_channel::{Receiver, Sender, TryRecvError};

use super::source::{LoadError, SessionSource};
use crate::server::{ServerUrl, UpdateFrame, UpdatesError, UpdatesSocket};

/// The first wait before opening a socket again; it doubles with each
/// failed opening up to [`RECONNECT_MAX`] (`reconnectBackoff.ts:5-30`).
pub const RECONNECT_BASE: Duration = Duration::from_millis(250);
pub const RECONNECT_MAX: Duration = Duration::from_secs(5);
/// How long a socket must stay open for its closing to start the waits
/// from [`RECONNECT_BASE`] again (`HEALTHY_CONNECTION_MS`,
/// `sessionUpdatesSocket.ts:59-62`).
pub const HEALTHY_CONNECTION: Duration = Duration::from_secs(5);

/// The wait before the next opening after `failed` openings in a row
/// (from 1): [`RECONNECT_BASE`] doubled per failure up to
/// [`RECONNECT_MAX`], cut to `jitter` of it, a share between 0.5 and 1, so
/// clients dropped together do not all come back at once.
pub fn reconnect_delay(failed: u32, jitter: f64) -> Duration {
    let doublings = failed.saturating_sub(1).min(16);
    let base = (RECONNECT_BASE * 2u32.pow(doublings)).min(RECONNECT_MAX);
    base.mul_f64(jitter.clamp(0.5, 1.))
}

/// A share between 0.5 and 1, different on each call.
pub fn jitter() -> f64 {
    let random = RandomState::new().hash_one(std::time::Instant::now());
    0.5 + (random % 1_000_001) as f64 / 2_000_000.
}

/// The source of every [`LiveOrigin::generation`], unique in the process.
static GENERATIONS: AtomicU64 = AtomicU64::new(1);

/// Which live updates an event or a request belongs to: the server, and the
/// generation [`LiveUpdates::start`] or [`LiveUpdates::restart`] gave them.
/// Two origins are equal only for the same run against the same server.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct LiveOrigin {
    pub server: ServerUrl,
    pub generation: u64,
}

/// What the socket reported.
#[derive(Clone, Debug)]
pub enum LiveEvent {
    /// The socket opened, and the current watch, if any, was sent on it.
    Connected,
    /// A frame from the server.
    Frame(UpdateFrame),
    /// The socket did not open. Nothing more comes until
    /// [`LiveUpdates::reconnect`].
    Refused(LoadError),
    /// The open socket closed or broke. Nothing more comes until
    /// [`LiveUpdates::reconnect`].
    Closed(UpdatesError),
}

/// A [`LiveEvent`] and the live updates it came from.
#[derive(Clone, Debug)]
pub struct Tagged {
    pub origin: LiveOrigin,
    pub event: LiveEvent,
}

enum Command {
    Watch(Vec<String>),
    Reconnect,
}

/// How many openings were asked of a socket's thread, and how many it has
/// reported on.
#[derive(Default)]
struct Openings {
    asked: AtomicU64,
    reported: AtomicU64,
}

/// The session-updates socket of one server. It connects on its own
/// thread as it starts, sends the watched ids each time it connects and
/// whenever they change, and stops when dropped.
pub struct LiveUpdates {
    origin: LiveOrigin,
    commands: Sender<Command>,
    events: Receiver<Tagged>,
    watched: Option<BTreeSet<String>>,
    openings: Arc<Openings>,
}

impl LiveUpdates {
    /// Starts reading `source`'s session updates under a new generation.
    pub fn start(source: SessionSource) -> Self {
        let origin = LiveOrigin {
            server: source.server().clone(),
            generation: GENERATIONS.fetch_add(1, Ordering::Relaxed),
        };
        let (commands, received) = async_channel::unbounded();
        let (sent, events) = async_channel::unbounded();
        let openings = Arc::new(Openings {
            asked: AtomicU64::new(1),
            reported: AtomicU64::new(0),
        });
        let worker = Worker {
            source,
            origin: origin.clone(),
            commands: received,
            events: sent,
            watch: None,
            openings: openings.clone(),
            opening: false,
        };
        std::thread::Builder::new()
            .name("session-updates".into())
            .spawn(move || worker.run())
            .ok();
        Self {
            origin,
            commands,
            events,
            watched: None,
            openings,
        }
    }

    /// Stops these updates and starts reading `source` under a new
    /// generation, as for another server. Nothing from the old socket is
    /// returned by [`Self::try_next`] after this, and nothing is watched
    /// until [`Self::watch`] is called again. The owner's own timers and
    /// requests are its to drop: `SessionSidebar::restart` does both.
    pub fn restart(&mut self, source: SessionSource) {
        *self = Self::start(source);
    }

    pub fn origin(&self) -> &LiveOrigin {
        &self.origin
    }

    /// Whether `origin` is these updates' own, for telling a late answer to
    /// a request started under an older generation from a current one.
    pub fn is_current(&self, origin: &LiveOrigin) -> bool {
        origin == &self.origin
    }

    /// Watches `ids`, the sessions the list holds. Only a set that differs
    /// from the last one is sent; it is sent again on every connect.
    pub fn watch(&mut self, ids: impl IntoIterator<Item = String>) {
        let mut seen = BTreeSet::new();
        let ordered: Vec<String> = ids
            .into_iter()
            .filter(|id| seen.insert(id.clone()))
            .collect();
        if self.watched.as_ref() == Some(&seen) {
            return;
        }
        self.watched = Some(seen);
        self.commands.try_send(Command::Watch(ordered)).ok();
    }

    /// Watches `ids` even when they are the set watched already, so the
    /// server answers with a fresh snapshot of each.
    pub fn watch_afresh(&mut self, ids: impl IntoIterator<Item = String>) {
        self.watched = None;
        self.watch(ids);
    }

    /// The ids last asked for with [`Self::watch`], in no order.
    pub fn watched(&self) -> Option<&BTreeSet<String>> {
        self.watched.as_ref()
    }

    /// Closes the socket if it is open and connects again.
    pub fn reconnect(&self) {
        if self.commands.try_send(Command::Reconnect).is_ok() {
            self.openings.asked.fetch_add(1, Ordering::SeqCst);
        }
    }

    /// Whether the socket has reported on every opening asked of it, by
    /// [`Self::start`] or [`Self::reconnect`]: it opened and said
    /// [`LiveEvent::Connected`], or it was refused or closed and said so.
    /// While this is false, an opening is under way on the socket's thread.
    pub fn is_settled(&self) -> bool {
        self.openings.reported.load(Ordering::SeqCst) >= self.openings.asked.load(Ordering::SeqCst)
    }

    /// How many events came and wait for [`Self::try_next`], an older
    /// generation's included.
    pub fn waiting(&self) -> usize {
        self.events.len()
    }

    /// The next event of the current generation, if one came. The socket's
    /// thread never wakes the caller: poll.
    pub fn try_next(&self) -> Option<Tagged> {
        loop {
            let tagged = self.events.try_recv().ok()?;
            if self.is_current(&tagged.origin) {
                return Some(tagged);
            }
        }
    }
}

impl Drop for LiveUpdates {
    fn drop(&mut self) {
        self.commands.close();
        self.events.close();
    }
}

struct Worker {
    source: SessionSource,
    origin: LiveOrigin,
    commands: Receiver<Command>,
    events: Sender<Tagged>,
    watch: Option<Vec<String>>,
    openings: Arc<Openings>,
    /// Whether an opening began and has not been reported on yet.
    opening: bool,
}

/// What ends one connection.
enum Next {
    Reconnect,
    Stop,
}

impl Worker {
    fn run(mut self) {
        loop {
            self.opening = true;
            let next = match self.source.session_updates() {
                Ok(socket) => self.listen(socket),
                Err(error) => self.wait(LiveEvent::Refused(error)),
            };
            if matches!(next, Next::Stop) {
                return;
            }
        }
    }

    /// Reads frames until the socket ends or a command ends it.
    fn listen(&mut self, mut socket: UpdatesSocket) -> Next {
        if let Some(ids) = &self.watch
            && let Err(error) = socket.watch(ids)
        {
            return self.wait(LiveEvent::Closed(error));
        }
        if !self.send(LiveEvent::Connected) {
            socket.close();
            return Next::Stop;
        }
        loop {
            loop {
                match self.commands.try_recv() {
                    Ok(Command::Watch(ids)) => {
                        let sent = socket.watch(&ids);
                        self.watch = Some(ids);
                        if let Err(error) = sent {
                            return self.wait(LiveEvent::Closed(error));
                        }
                    }
                    Ok(Command::Reconnect) => {
                        socket.close();
                        return Next::Reconnect;
                    }
                    Err(TryRecvError::Empty) => break,
                    Err(TryRecvError::Closed) => {
                        socket.close();
                        return Next::Stop;
                    }
                }
            }
            match socket.read() {
                Ok(None) => {}
                Ok(Some(frame)) => {
                    if !self.send(LiveEvent::Frame(frame)) {
                        socket.close();
                        return Next::Stop;
                    }
                }
                Err(error) => return self.wait(LiveEvent::Closed(error)),
            }
        }
    }

    /// Reports `event`, then waits for a reconnect, keeping the watched ids
    /// that change meanwhile.
    fn wait(&mut self, event: LiveEvent) -> Next {
        if !self.send(event) {
            return Next::Stop;
        }
        loop {
            match self.commands.recv_blocking() {
                Ok(Command::Watch(ids)) => self.watch = Some(ids),
                Ok(Command::Reconnect) => return Next::Reconnect,
                Err(_) => return Next::Stop,
            }
        }
    }

    /// Sends `event`; the first since an opening began reports on it.
    fn send(&mut self, event: LiveEvent) -> bool {
        let sent = self
            .events
            .try_send(Tagged {
                origin: self.origin.clone(),
                event,
            })
            .is_ok();
        if sent && std::mem::take(&mut self.opening) {
            self.openings.reported.fetch_add(1, Ordering::SeqCst);
        }
        sent
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::{jitter, reconnect_delay};

    #[test]
    fn the_wait_doubles_from_250_ms_to_5_s_and_jitters_down_to_half() {
        let ms = |failed, jitter| reconnect_delay(failed, jitter).as_millis();
        let full: Vec<_> = (1..=7).map(|failed| ms(failed, 1.)).collect();
        assert_eq!(full, [250, 500, 1000, 2000, 4000, 5000, 5000]);
        assert_eq!(ms(1, 0.5), 125);
        assert_eq!(ms(40, 0.5), 2500);
        assert_eq!(reconnect_delay(u32::MAX, 1.), Duration::from_secs(5));
        for _ in 0..100 {
            let share = jitter();
            assert!((0.5..=1.).contains(&share), "{share}");
        }
    }
}
