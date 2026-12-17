//! Warns when a server's discovery answer differs from the Omnigent v0.24.0
//! baseline (spec #40). The warning never blocks: it is shown beside the
//! normal connect, sign-in and Servers controls, for the server it is about.

mod model;
mod view;

use std::collections::HashMap;

use gpui_kit::{App, Global};

pub use model::{Compatibility, SUPPORTED_VERSION};
pub use view::{summary, warning};

use crate::server::ServerUrl;

/// What the latest discovery of each server proved, this run.
#[derive(Default)]
struct Known(HashMap<ServerUrl, Compatibility>);

impl Global for Known {}

/// Records what the latest discovery of `server` proved, replacing what an
/// earlier one did.
pub fn record(server: ServerUrl, compatibility: Compatibility, cx: &mut App) {
    cx.default_global::<Known>().0.insert(server, compatibility);
}

/// What the latest discovery of `server` proved, if it was discovered.
pub fn of<'a>(server: &ServerUrl, cx: &'a App) -> Option<&'a Compatibility> {
    cx.try_global::<Known>()?.0.get(server)
}

/// Redraws the view whenever a discovery is recorded.
pub fn observe<T: 'static>(cx: &mut gpui_kit::Context<T>) -> gpui_kit::Subscription {
    cx.observe_global::<Known>(|_, cx| cx.notify())
}
