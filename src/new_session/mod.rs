//! New session: the landing page where the viewer picks an agent, one of
//! their hosts and a workspace on it, and writes the first message.

mod folder;
pub mod launch;
pub mod model;
pub mod sandbox;
pub mod setup;
pub mod store;
mod view;
mod worktree;

pub use folder::{FolderPicker, FolderPickerEvent};
pub use launch::{Creating, Launch, TEMP_PREFIX};
pub(crate) use view::age_label;
pub use view::{NewSessionEvent, NewSessionPage};
pub(crate) use worktree::age as worktree_age;
