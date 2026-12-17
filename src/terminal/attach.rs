//! One attach of the agent terminal, read on a thread of its own whose
//! frames the pane takes when it polls. The thread never wakes the pane.
//! Dropping the [`Attach`] ends the thread and closes the socket; what
//! comes after a close, a redial or nothing, is the pane's to decide.

use async_channel::{Receiver, Sender, TryRecvError};

use crate::server::terminal::{
    AttachMode, AttachRefusal, TerminalClosed, TerminalFrame, TerminalSocket,
};
use crate::sessions::SessionSource;

/// How many frames wait for the pane before the thread stops reading the
/// socket, which then holds the rest back in its buffers and the
/// server's: the queue never grows past this.
pub const QUEUE: usize = 64;

/// What the attach reported.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AttachEvent {
    /// The socket opened and the grid's size went out first.
    Opened,
    Frame(TerminalFrame),
    /// The socket did not open. Nothing more comes.
    Refused(AttachRefusal),
    /// The open socket closed or broke. Nothing more comes.
    Closed(TerminalClosed),
}

enum Command {
    Input(Vec<u8>),
    Resize(u16, u16),
}

pub struct Attach {
    commands: Sender<Command>,
    events: Receiver<AttachEvent>,
}

impl Attach {
    /// Dials the session `session`'s terminal `terminal`, sending
    /// `columns` by `rows` as soon as it opens.
    pub fn start(
        source: SessionSource,
        session: String,
        terminal: String,
        mode: AttachMode,
        columns: u16,
        rows: u16,
    ) -> Self {
        let (commands, received) = async_channel::unbounded();
        let (sent, events) = async_channel::bounded(QUEUE);
        std::thread::Builder::new()
            .name("terminal-attach".into())
            .spawn(move || {
                run(
                    source,
                    session,
                    terminal,
                    mode,
                    (columns, rows),
                    received,
                    sent,
                )
            })
            .ok();
        Self { commands, events }
    }

    /// Sends keystrokes, a paste or a mouse report.
    pub fn input(&self, bytes: Vec<u8>) {
        if !bytes.is_empty() {
            self.commands.try_send(Command::Input(bytes)).ok();
        }
    }

    pub fn resize(&self, columns: u16, rows: u16) {
        self.commands.try_send(Command::Resize(columns, rows)).ok();
    }

    pub fn try_next(&self) -> Option<AttachEvent> {
        self.events.try_recv().ok()
    }

    /// How many reports wait to be taken.
    pub fn waiting(&self) -> usize {
        self.events.len()
    }
}

impl Drop for Attach {
    fn drop(&mut self) {
        self.commands.close();
        self.events.close();
    }
}

fn run(
    source: SessionSource,
    session: String,
    terminal: String,
    mode: AttachMode,
    (columns, rows): (u16, u16),
    commands: Receiver<Command>,
    events: Sender<AttachEvent>,
) {
    let mut socket = match source.attach_terminal(&session, &terminal, mode) {
        Ok(socket) => socket,
        Err(refusal) => {
            events.send_blocking(AttachEvent::Refused(refusal)).ok();
            return;
        }
    };
    if let Err(closed) = socket.resize(columns, rows) {
        events.send_blocking(AttachEvent::Closed(closed)).ok();
        return;
    }
    if events.send_blocking(AttachEvent::Opened).is_err() {
        socket.close();
        return;
    }
    let mut last = (columns, rows);
    loop {
        if let Err(stop) = drain(&commands, &mut socket, &mut last) {
            match stop {
                Some(closed) => {
                    events.send_blocking(AttachEvent::Closed(closed)).ok();
                }
                None => socket.close(),
            }
            return;
        }
        match socket.read() {
            Ok(Some(frame)) => {
                if events.send_blocking(AttachEvent::Frame(frame)).is_err() {
                    socket.close();
                    return;
                }
            }
            Ok(None) => {}
            Err(closed) => {
                events.send_blocking(AttachEvent::Closed(closed)).ok();
                return;
            }
        }
    }
}

/// Sends what the pane asked for. `Err(None)` when the pane let go of the
/// attach, `Err(Some(_))` when a send found the socket closed.
fn drain(
    commands: &Receiver<Command>,
    socket: &mut TerminalSocket,
    last: &mut (u16, u16),
) -> Result<(), Option<TerminalClosed>> {
    loop {
        let sent = match commands.try_recv() {
            Ok(Command::Input(bytes)) => socket.input(&bytes),
            Ok(Command::Resize(columns, rows)) if (columns, rows) != *last => {
                *last = (columns, rows);
                socket.resize(columns, rows)
            }
            Ok(Command::Resize(..)) => Ok(()),
            Err(TryRecvError::Empty) => return Ok(()),
            Err(TryRecvError::Closed) => return Err(None),
        };
        sent.map_err(Some)?;
    }
}
