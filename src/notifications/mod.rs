//! Native notifications for sessions that need the viewer: a live request
//! for input at once, a live turn end once the session has stayed idle for
//! [`model::SETTLE`]. One notifier serves every window: it keeps each
//! session's notice to one until the viewer looks at the session, and a
//! click opens the session in a window on its own server
//! (`useIdleNotifications.ts`, `omnigent:notify` in `electron/src/main.js`).

pub mod model;

use std::collections::{HashMap, HashSet};

use gpui_kit::{
    AnyWindowHandle, App, AppContext as _, Entity, Global, SharedString, SystemNotification, Task,
    WeakEntity,
};
use rust_i18n::t;

pub use model::{Baselines, Transition};

use crate::app::AppShell;
use crate::server::ServerUrl;
use crate::server::wire::SessionStatus;
use crate::sessions::{SessionSidebar, SessionSource};

/// A session on a server: two servers may use the same session id.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Key {
    pub server: ServerUrl,
    pub session: String,
}

impl Key {
    pub fn new(server: ServerUrl, session: impl Into<String>) -> Self {
        Self {
            server,
            session: session.into(),
        }
    }

    fn tag(&self) -> SharedString {
        format!("omnigent:session:{}#{}", self.server, self.session).into()
    }
}

/// What a window's session list knows of a session, as a notice weighs it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Facts {
    /// The session's name, `None` for the untitled label.
    pub title: Option<String>,
    /// Muted on its own or with its project.
    pub muted: bool,
    pub archived: bool,
    /// The server says the session's runner is offline.
    pub runner_offline: bool,
    pub status: Option<SessionStatus>,
}

impl Facts {
    /// Whether a notice for the session may go out: not muted, archived or
    /// on an offline runner (`useIdleNotifications.ts:338-401`).
    fn eligible(&self) -> bool {
        !self.muted && !self.archived && !self.runner_offline
    }
}

/// Why a notice goes out.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Reason {
    Input,
    Finished,
}

/// A turn end waiting out [`model::SETTLE`].
struct Settling {
    epoch: u64,
    _timer: Task<()>,
}

/// The notices of every window.
#[derive(Default)]
pub struct Notifier {
    shells: Vec<(AnyWindowHandle, WeakEntity<AppShell>)>,
    /// Sessions told about and not looked at since.
    notified: HashSet<Key>,
    settling: HashMap<Key, Settling>,
    /// Bumped by every live change that ends a settle, so a preview read
    /// after the settle can tell the session moved meanwhile.
    changes: HashMap<Key, u64>,
    epochs: u64,
    /// The session of each notice shown, by its tag.
    shown: HashMap<SharedString, Key>,
    responding: bool,
    _previews: HashMap<Key, Task<()>>,
}

impl Global for Notifier {}

impl Notifier {
    /// Lets the notifier route clicks to `shell`, the window `handle`'s.
    pub fn register(handle: AnyWindowHandle, shell: WeakEntity<AppShell>, cx: &mut App) {
        let notifier = cx.default_global::<Notifier>();
        notifier
            .shells
            .retain(|(_, shell)| shell.upgrade().is_some());
        notifier.shells.push((handle, shell));
        if !std::mem::replace(&mut notifier.responding, true) {
            cx.on_system_notification_response(|response, cx| {
                let key = cx
                    .try_global::<Notifier>()
                    .and_then(|notifier| notifier.shown.get(&response.tag).cloned());
                if let Some(key) = key {
                    activate(&key, cx);
                }
            });
        }
    }

    /// Takes `transition`, seen live on session `key`.
    pub fn transition(key: Key, transition: Transition, cx: &mut App) {
        match transition {
            Transition::AsksForInput => {
                Self::interrupt(&key, cx);
                let Some(facts) = facts(&key, cx) else {
                    return;
                };
                if facts.eligible() && !viewing(&key, cx) && Self::claim(&key, cx) {
                    deliver(&key, &facts, Reason::Input, None, cx);
                }
            }
            Transition::TurnEnded => {
                Self::interrupt(&key, cx);
                let Some(facts) = facts(&key, cx) else {
                    return;
                };
                if !facts.eligible() || viewing(&key, cx) || Self::told(&key, cx) {
                    return;
                }
                Self::settle(key, cx);
            }
            Transition::Resumed => Self::interrupt(&key, cx),
        }
    }

    /// The viewer looks at session `key` in a focused window: a pending turn
    /// end is dropped, and a later live change may notify again.
    pub fn viewed(key: Key, cx: &mut App) {
        let Some(notifier) = cx.try_global::<Notifier>() else {
            return;
        };
        if !notifier.notified.contains(&key) && !notifier.settling.contains_key(&key) {
            return;
        }
        let notifier = cx.global_mut::<Notifier>();
        notifier.notified.remove(&key);
        notifier.settling.remove(&key);
        notifier._previews.remove(&key);
    }

    fn told(key: &Key, cx: &App) -> bool {
        cx.try_global::<Notifier>()
            .is_some_and(|notifier| notifier.notified.contains(key))
    }

    /// Marks `key` told, unless it was already.
    fn claim(key: &Key, cx: &mut App) -> bool {
        cx.default_global::<Notifier>().notified.insert(key.clone())
    }

    /// Ends any settle of `key` and any preview being read for it.
    fn interrupt(key: &Key, cx: &mut App) {
        let notifier = cx.default_global::<Notifier>();
        *notifier.changes.entry(key.clone()).or_default() += 1;
        notifier.settling.remove(key);
        if notifier._previews.remove(key).is_some() {
            notifier.notified.remove(key);
        }
    }

    fn change(key: &Key, cx: &App) -> u64 {
        cx.try_global::<Notifier>()
            .and_then(|notifier| notifier.changes.get(key).copied())
            .unwrap_or(0)
    }

    fn settle(key: Key, cx: &mut App) {
        let notifier = cx.default_global::<Notifier>();
        notifier.epochs += 1;
        let epoch = notifier.epochs;
        let settled = key.clone();
        let timer = cx.spawn(async move |cx| {
            cx.background_executor().timer(model::SETTLE).await;
            cx.update(|cx| Self::settled(settled, epoch, cx));
        });
        cx.global_mut::<Notifier>().settling.insert(
            key,
            Settling {
                epoch,
                _timer: timer,
            },
        );
    }

    /// The settle `epoch` of `key` ran out: the turn end goes out if the
    /// session may still be told, with the start of its last reply.
    fn settled(key: Key, epoch: u64, cx: &mut App) {
        let notifier = cx.default_global::<Notifier>();
        if notifier
            .settling
            .get(&key)
            .is_none_or(|settling| settling.epoch != epoch)
        {
            return;
        }
        notifier.settling.remove(&key);
        let Some((facts, source)) = facts(&key, cx).zip(source(&key, cx)) else {
            return;
        };
        if !facts.eligible()
            || !model::finished(facts.status)
            || viewing(&key, cx)
            || !Self::claim(&key, cx)
        {
            return;
        }
        let change = Self::change(&key, cx);
        let session = key.session.clone();
        let read = cx.background_spawn(async move {
            source
                .call(|client| {
                    client.session_items(&session, crate::inbox::model::PREVIEW_SCAN_ITEMS, None)
                })
                .ok()
                .and_then(|page| {
                    crate::inbox::model::last_reply(&page.data, model::REPLY_MAX_CHARS)
                })
        });
        let told = key.clone();
        let task = cx.spawn(async move |cx| {
            let reply = read.await;
            cx.update(|cx| Self::previewed(told, change, reply, cx));
        });
        cx.global_mut::<Notifier>()._previews.insert(key, task);
    }

    /// The last reply of `key` was read: the notice goes out if nothing
    /// changed since the settle ran out and the session may still be told.
    fn previewed(key: Key, change: u64, reply: Option<String>, cx: &mut App) {
        if cx.global_mut::<Notifier>()._previews.remove(&key).is_none() {
            return;
        }
        let current = facts(&key, cx)
            .filter(|facts| facts.eligible() && model::finished(facts.status))
            .filter(|_| Self::change(&key, cx) == change && !viewing(&key, cx));
        match current {
            Some(facts) => deliver(&key, &facts, Reason::Finished, reply, cx),
            None => {
                cx.global_mut::<Notifier>().notified.remove(&key);
            }
        }
    }
}

/// The windows still open whose shells are on `server`.
fn shells_on(server: &ServerUrl, cx: &App) -> Vec<(AnyWindowHandle, Entity<AppShell>)> {
    let Some(notifier) = cx.try_global::<Notifier>() else {
        return Vec::new();
    };
    notifier
        .shells
        .iter()
        .filter_map(|(handle, shell)| Some((*handle, shell.upgrade()?)))
        .filter(|(_, shell)| {
            shell
                .read(cx)
                .entered_server()
                .is_some_and(|entered| entered.url() == server)
        })
        .collect()
}

fn sidebars_on(server: &ServerUrl, cx: &App) -> Vec<Entity<SessionSidebar>> {
    shells_on(server, cx)
        .into_iter()
        .filter_map(|(_, shell)| shell.read(cx).sessions().cloned())
        .collect()
}

/// What the windows on `key`'s server know of it; `None` when none holds it.
fn facts(key: &Key, cx: &App) -> Option<Facts> {
    let all: Vec<Facts> = sidebars_on(&key.server, cx)
        .iter()
        .filter_map(|sidebar| sidebar.read(cx).notice_facts(&key.session))
        .collect();
    let first = all.first()?.clone();
    Some(Facts {
        muted: all.iter().any(|facts| facts.muted),
        archived: all.iter().any(|facts| facts.archived),
        runner_offline: all.iter().any(|facts| facts.runner_offline),
        ..first
    })
}

fn source(key: &Key, cx: &App) -> Option<SessionSource> {
    sidebars_on(&key.server, cx)
        .first()
        .map(|sidebar| sidebar.read(cx).source().clone())
}

/// Whether a focused window shows session `key`.
fn viewing(key: &Key, cx: &App) -> bool {
    sidebars_on(&key.server, cx)
        .iter()
        .any(|sidebar| sidebar.read(cx).viewing() == Some(key.session.as_str()))
}

/// The server's name as the notice's title shows it, when windows show
/// more than one server (`multipleServersActive`, `main.js:1586-1597`).
fn server_label(key: &Key, cx: &App) -> Option<String> {
    let notifier = cx.try_global::<Notifier>()?;
    let mut servers = HashSet::new();
    let mut label = None;
    for (_, shell) in &notifier.shells {
        let Some(shell) = shell.upgrade() else {
            continue;
        };
        let Some(entered) = shell.read(cx).entered_server() else {
            continue;
        };
        servers.insert(entered.url().clone());
        if entered.url() == &key.server {
            label = Some(server_display_name(entered.url(), entered.server_name()));
        }
    }
    label.filter(|_| servers.len() > 1)
}

/// The server's own name beside its host, or the host alone
/// (`serverDisplayName`, `main.js:2451-2460`).
pub fn server_display_name(url: &ServerUrl, name: Option<&str>) -> String {
    let host = url.authority();
    match name.filter(|name| *name != host) {
        Some(name) => t!("connect.named_server", name = name, host = host).to_string(),
        None => host,
    }
}

fn deliver(key: &Key, facts: &Facts, reason: Reason, reply: Option<String>, cx: &mut App) {
    let session = facts
        .title
        .clone()
        .unwrap_or_else(|| t!("sessions.untitled").to_string());
    let title = model::title(&session, server_label(key, cx).as_deref());
    let body = match reason {
        Reason::Input => t!("notifications.asks_for_input").to_string(),
        Reason::Finished => reply.unwrap_or_else(|| t!("notifications.finished").to_string()),
    };
    let tag = key.tag();
    cx.global_mut::<Notifier>()
        .shown
        .insert(tag.clone(), key.clone());
    cx.show_system_notification(SystemNotification {
        tag,
        title: title.into(),
        body: body.into(),
        actions: Vec::new(),
    });
    if let Some((handle, _)) = target(key, cx) {
        handle
            .update(cx, |_, window, _| {
                if !window.is_window_active() {
                    window.request_attention();
                }
            })
            .ok();
    }
}

/// The window a click on the notice of `key` opens the session in: the
/// one on its server that shows it, else one with a sidebar, else any on
/// that server.
fn target(key: &Key, cx: &App) -> Option<(AnyWindowHandle, Entity<AppShell>)> {
    let shells = shells_on(&key.server, cx);
    shells
        .iter()
        .find(|(_, shell)| shell.read(cx).shows_session(&key.session, cx))
        .or_else(|| {
            shells
                .iter()
                .find(|(_, shell)| !shell.read(cx).is_session_window())
        })
        .or_else(|| shells.first())
        .cloned()
}

/// A click on the notice of `key`: its [`target`] window comes forward
/// with the session open. A session on a server no window shows opens
/// nowhere.
fn activate(key: &Key, cx: &mut App) {
    let Some((handle, shell)) = target(key, cx) else {
        return;
    };
    let session = key.session.clone();
    handle
        .update(cx, |_, window, cx| {
            window.activate_window();
            shell.update(cx, |shell, cx| shell.open_notified(session, window, cx));
        })
        .ok();
}
