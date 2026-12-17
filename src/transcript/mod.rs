//! The open session's transcript: read from the session's slim snapshot
//! (`GET /v1/sessions/{id}?include_items=false`) and its newest page of
//! items (`GET /v1/sessions/{id}/items?order=desc`), drawn as the official
//! transcript draws its rows (only those near the view), with its loading,
//! failed and empty states, its older pages read as the reader scrolls up
//! (`GET /v1/sessions/{id}/items?order=desc&after=…`), and kept live by the
//! session's stream (`GET /v1/sessions/{id}/stream`).

mod actions;
mod approval;
mod blocks;
mod code;
mod copy;
mod edit_diff;
mod history;
mod large;
mod lightbox;
mod markdown;
pub mod model;
mod pending;
mod recovery;
mod reveal;
mod sent_image;
mod source;
pub mod startup;
mod tool_body;
mod tool_call;
mod view;
pub mod work;

pub use actions::message_time;
pub use code::CodeWrap;
pub use copy::COPIED_FOR;
pub use pending::{PendingEvent, PendingPage, PendingPrompt};
pub use recovery::{Liveness, STALL_LIMIT, UNREACHABLE_NOTICE, WAKE_GAP};
pub use source::{is_not_found, is_retryable, load};
pub use view::{
    QUESTION_CONTEXT, QuestionDigit, QuestionEnter, QuestionEscape, STREAM_POLL, ToggleView,
    TranscriptEvent, TranscriptPage, WORKING_ROTATION, duration, run_label, terminal_wait,
    tool_duration,
};
