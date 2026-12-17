//! The windows open when the app quits come back at the next launch, each
//! on its server, with its session and where it sat. A window closed while
//! others stay open is forgotten; the last one closed quits the app and is
//! kept (`window-all-closed`, `electron/src/main.js:7332-7335`).

pub mod model;
pub mod store;

use std::time::Duration;

use gpui_kit::{
    AnyWindowHandle, App, AppContext as _, Bounds, Global, Pixels, Subscription, Task, WeakEntity,
    WindowBounds, WindowId, point, px, size,
};

pub use model::{Kind, Placement, Rect, SavedWindow};

use crate::app::AppShell;
use crate::db::Db;

/// How long window changes gather before they are written, as a drag or
/// a resize sends many (`SAVE_BOUNDS_DEBOUNCE_MS`, `main.js:2491`).
pub const SAVE_DELAY: Duration = Duration::from_millis(500);

struct Entry {
    window: WindowId,
    handle: AnyWindowHandle,
    shell: WeakEntity<AppShell>,
    last: Option<SavedWindow>,
}

/// The open windows, in the order they opened, and the last record of
/// each.
pub struct OpenWindows {
    db: Db,
    entries: Vec<Entry>,
    _write: Option<Task<()>>,
    _subscriptions: Vec<Subscription>,
}

impl Global for OpenWindows {}

/// Starts keeping the open windows in `db`.
pub fn init(db: Db, cx: &mut App) {
    let closed = cx.on_window_closed(|cx, window| closed(window, cx));
    let quit = cx.on_app_quit(|cx| {
        refresh(cx);
        write(cx)
    });
    cx.set_global(OpenWindows {
        db,
        entries: Vec::new(),
        _write: None,
        _subscriptions: vec![closed, quit],
    });
}

/// Keeps `shell`, the window `handle`'s, from now on.
pub fn track(handle: AnyWindowHandle, shell: WeakEntity<AppShell>, cx: &mut App) {
    let Some(open) = cx.try_global::<OpenWindows>() else {
        return;
    };
    if open
        .entries
        .iter()
        .any(|entry| entry.window == handle.window_id())
    {
        return;
    }
    cx.global_mut::<OpenWindows>().entries.push(Entry {
        window: handle.window_id(),
        handle,
        shell,
        last: None,
    });
    changed(cx);
}

/// A window changed what it shows or where it sits: its record is taken
/// once the current update ends, and written after [`SAVE_DELAY`].
pub fn changed(cx: &mut App) {
    if !cx.has_global::<OpenWindows>() {
        return;
    }
    cx.defer(|cx| {
        refresh(cx);
        let timer = cx.background_executor().timer(SAVE_DELAY);
        let task = cx.spawn(async move |cx| {
            timer.await;
            cx.update(write).await;
        });
        cx.global_mut::<OpenWindows>()._write = Some(task);
    });
}

/// Takes each open window's record as it is now.
fn refresh(cx: &mut App) {
    let Some(open) = cx.try_global::<OpenWindows>() else {
        return;
    };
    let windows: Vec<(WindowId, AnyWindowHandle, WeakEntity<AppShell>)> = open
        .entries
        .iter()
        .map(|entry| (entry.window, entry.handle, entry.shell.clone()))
        .collect();
    for (id, handle, shell) in windows {
        let Some(shell) = shell.upgrade() else {
            continue;
        };
        let record = handle
            .update(cx, |_, window, cx| shell.read(cx).saved_window(window, cx))
            .ok();
        if let Some(record) = record
            && let Some(entry) = cx
                .global_mut::<OpenWindows>()
                .entries
                .iter_mut()
                .find(|entry| entry.window == id)
        {
            entry.last = Some(record);
        }
    }
}

/// Writes the last record of every window.
fn write(cx: &mut App) -> Task<()> {
    let Some(open) = cx.try_global::<OpenWindows>() else {
        return Task::ready(());
    };
    let db = open.db.clone();
    let records: Vec<SavedWindow> = open
        .entries
        .iter()
        .filter_map(|entry| entry.last.clone())
        .collect();
    cx.background_spawn(async move {
        if let Err(error) = store::save(&db, &records) {
            eprintln!("omnigent: the open windows could not be saved: {error:#}");
        }
    })
}

/// The window `id` closed. With others open it is forgotten; as the last
/// one it is kept, since the app quits with it.
fn closed(id: WindowId, cx: &mut App) {
    if !cx.has_global::<OpenWindows>() || cx.windows().is_empty() {
        return;
    }
    cx.global_mut::<OpenWindows>()
        .entries
        .retain(|entry| entry.window != id);
    write(cx).detach();
}

/// The saved windows, written now, for a caller that cannot wait for the
/// delay or the quit.
pub fn flush(cx: &mut App) -> Task<()> {
    refresh(cx);
    write(cx)
}

/// Where a window sits, as a record keeps it.
pub fn placement_of(bounds: WindowBounds) -> Placement {
    let (rect, maximized) = match bounds {
        WindowBounds::Windowed(rect) => (rect, false),
        WindowBounds::Maximized(rect) | WindowBounds::Fullscreen(rect) => (rect, true),
    };
    Placement {
        rect: Rect {
            x: f32::from(rect.origin.x),
            y: f32::from(rect.origin.y),
            width: f32::from(rect.size.width),
            height: f32::from(rect.size.height),
        },
        maximized,
    }
}

/// The window bounds a usable `placement` asks for.
pub fn window_bounds(placement: Placement) -> WindowBounds {
    let rect: Bounds<Pixels> = Bounds {
        origin: point(px(placement.rect.x), px(placement.rect.y)),
        size: size(px(placement.rect.width), px(placement.rect.height)),
    };
    if placement.maximized {
        WindowBounds::Maximized(rect)
    } else {
        WindowBounds::Windowed(rect)
    }
}

/// The displays connected now, as rectangles.
pub fn displays(cx: &App) -> Vec<Rect> {
    cx.displays()
        .iter()
        .map(|display| {
            let bounds = display.bounds();
            Rect {
                x: f32::from(bounds.origin.x),
                y: f32::from(bounds.origin.y),
                width: f32::from(bounds.size.width),
                height: f32::from(bounds.size.height),
            }
        })
        .collect()
}
