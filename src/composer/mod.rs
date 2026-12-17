//! The open session's composer: the message box at the foot of the
//! transcript, which uploads the draft's files to that session
//! (`POST /v1/sessions/{id}/resources/files`), then sends the viewer's
//! message that names them (`POST /v1/sessions/{id}/events`), keeps the
//! draft until the server takes it, and keeps it with an error card when
//! the send fails. While the agent works, its stop button and Esc
//! interrupt the turn (`{"type": "interrupt"}` to the same endpoint), Send
//! steers it with the same message POST, and Ctrl+Enter holds the message
//! in the queued strip until the server reports the session free.

pub mod attachments;
pub mod model;
pub mod model_choice;
pub mod queue;
mod view;

pub use view::{
    Composer, ComposerEvent, Draft, Interrupt, KEY_CONTEXT, Landing, SendFailure, Slot, StartBlock,
};
