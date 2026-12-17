//! The Inbox: the pending requests and unread sessions of the entered
//! server, with one attention count for the sidebar and the page.

pub mod model;
pub mod store;
mod view;

pub use model::Candidate;
pub use view::{InboxEvent, InboxPage};
