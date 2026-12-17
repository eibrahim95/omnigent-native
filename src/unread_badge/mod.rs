//! One unread count for the whole app on the dock or taskbar icon: each
//! session that waits on the viewer, once per server, across every
//! window (`updateBadge`, `electron/src/main.js:1558-1583`). A desktop
//! without badges shows nothing and the app works as before.

#[cfg(target_os = "linux")]
mod launcher;
pub mod model;

use std::sync::{Arc, Mutex};

use gpui_kit::{AnyWindowHandle, App, Global, Subscription, WeakEntity};

use crate::app::AppShell;

/// Where the count goes.
pub trait Badge: Send + Sync {
    /// Shows `count` on the app's icon, or no badge at zero.
    fn show(&self, count: usize);
}

pub type SharedBadge = Arc<dyn Badge>;

/// The desktop's badge: the Unity launcher API on Linux, nothing
/// elsewhere yet.
pub fn platform(app_id: &str) -> SharedBadge {
    #[cfg(target_os = "linux")]
    {
        Arc::new(launcher::Launcher::new(app_id))
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = app_id;
        Arc::new(NoBadge)
    }
}

/// A desktop without badges.
pub struct NoBadge;

impl Badge for NoBadge {
    fn show(&self, _count: usize) {}
}

/// A badge that keeps every count it was given, for tests.
#[derive(Default)]
pub struct RecordingBadge(Mutex<Vec<usize>>);

impl RecordingBadge {
    pub fn shared() -> Arc<Self> {
        Arc::new(Self::default())
    }

    /// The counts shown so far, oldest first.
    pub fn shown(&self) -> Vec<usize> {
        self.0.lock().map(|shown| shown.clone()).unwrap_or_default()
    }

    /// The count on the icon now.
    pub fn current(&self) -> Option<usize> {
        self.shown().last().copied()
    }
}

impl Badge for RecordingBadge {
    fn show(&self, count: usize) {
        if let Ok(mut shown) = self.0.lock() {
            shown.push(count);
        }
    }
}

struct UnreadBadge {
    badge: SharedBadge,
    shells: Vec<(AnyWindowHandle, WeakEntity<AppShell>)>,
    shown: Option<usize>,
    pending: bool,
    _subscriptions: Vec<Subscription>,
}

impl Global for UnreadBadge {}

/// Starts keeping `badge` up to date.
pub fn init(badge: SharedBadge, cx: &mut App) {
    let closed = cx.on_window_closed(|cx, _| changed(cx));
    cx.set_global(UnreadBadge {
        badge,
        shells: Vec::new(),
        shown: None,
        pending: false,
        _subscriptions: vec![closed],
    });
    changed(cx);
}

/// Counts `shell`, the window `handle`'s, while that window is open.
pub fn track(handle: AnyWindowHandle, shell: WeakEntity<AppShell>, cx: &mut App) {
    if cx.has_global::<UnreadBadge>() {
        cx.global_mut::<UnreadBadge>().shells.push((handle, shell));
        changed(cx);
    }
}

/// Something the count reads changed: it is counted again once the
/// current update ends.
pub fn changed(cx: &mut App) {
    let Some(badge) = cx.try_global::<UnreadBadge>() else {
        return;
    };
    if badge.pending {
        return;
    }
    cx.global_mut::<UnreadBadge>().pending = true;
    cx.defer(recount);
}

fn recount(cx: &mut App) {
    let open: Vec<AnyWindowHandle> = cx.windows();
    let shells: Vec<WeakEntity<AppShell>> = {
        let badge = cx.global_mut::<UnreadBadge>();
        badge.pending = false;
        badge.shells.retain(|(handle, shell)| {
            open.iter()
                .any(|open| open.window_id() == handle.window_id())
                && shell.upgrade().is_some()
        });
        badge
            .shells
            .iter()
            .map(|(_, shell)| shell.clone())
            .collect()
    };
    let windows = shells
        .iter()
        .filter_map(WeakEntity::upgrade)
        .filter_map(|shell| shell.read(cx).unread_sessions(cx))
        .collect::<Vec<_>>();
    let count = model::total(windows);
    let badge = cx.global_mut::<UnreadBadge>();
    if badge.shown == Some(count) {
        return;
    }
    badge.shown = Some(count);
    badge.badge.show(count);
}
