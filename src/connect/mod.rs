//! Connect to server: the first-launch form, entry into a local
//! single-user server, and the saved server.

mod model;
pub mod store;
mod view;

pub use model::{
    ConnectProblem, EnteredServer, Entry, Found, SavedServer, clean_server_name, enter,
    name_signed_in,
};
pub use view::{ConnectEvent, ConnectPage, DEFAULT_SERVER_URL};
