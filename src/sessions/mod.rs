//! The session list: the official sidebar's Pinned, Projects and Sessions
//! sections, read from the server's list endpoints, with the open project
//! folders remembered per server.

mod live;
pub mod model;
mod mute;
mod palette;
pub mod read_state;
mod source;
pub mod store;
mod view;

pub use view::{BASELINE_SHIFT, SwitchRow, icon_box, lucide, row_frame, status_badge_as, toast};

pub use mute::GRACE as MUTE_GRACE;

pub use live::{
    HEALTHY_CONNECTION, LiveEvent, LiveOrigin, LiveUpdates, RECONNECT_BASE, RECONNECT_MAX, Tagged,
    jitter, reconnect_delay,
};
pub use palette::{DEBOUNCE, PALETTE_WIDTH, SearchPalette, SearchPaletteEvent};
pub use source::{FirstLoad, LoadError, SessionSource};
pub use view::{
    HEALTH_POLL, HEALTH_POLL_MAX, LIVE_POLL, REFILL_DEBOUNCE, REFILL_GAP, SessionSidebar,
    SessionSidebarEvent, WATCHDOG,
};
