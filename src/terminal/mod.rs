//! The session's agent terminal: the Chat/Terminal switch's Terminal view,
//! attached over the v0.24.0 attach socket and drawn by alacritty_terminal.

pub mod attach;
pub mod colors;
pub mod emulator;
pub mod keys;
pub mod model;
mod view;

pub use view::{BYTES_PER_POLL, CopyChoice, FALLBACK_GRID, Phase, TERMINAL_POLL, TerminalPane};
