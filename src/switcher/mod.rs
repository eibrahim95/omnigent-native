//! The Ctrl+Tab session switcher: the sessions the viewer opened on the
//! window's server, most recently visited first, cycled while Control is
//! held and opened when it is released.

pub mod model;
pub mod store;
mod view;

pub use view::{
    NextSession, PreviousSession, SWITCHER_CONTEXT, SessionSwitcher, SwitcherEvent, bind_keys,
};
