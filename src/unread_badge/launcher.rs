//! The Linux badge: the Unity launcher API's `Update` signal on the
//! session bus, which GNOME's Ubuntu Dock and Dash to Dock, and KDE
//! Plasma's task manager, read. Electron's `app.setBadgeCount` uses the
//! same API on Linux. A desktop with no listener ignores the signal.

use std::collections::HashMap;
use std::sync::Mutex;
use std::sync::mpsc::{self, Sender};

use zbus::zvariant::Value;

use super::Badge;

const PATH: &str = "/com/canonical/unity/launcherentry/omnigent";
const INTERFACE: &str = "com.canonical.Unity.LauncherEntry";

/// Sends counts to a thread of its own, which holds the bus connection,
/// so a slow or absent bus never holds up the app.
pub struct Launcher {
    counts: Mutex<Sender<usize>>,
}

impl Launcher {
    pub fn new(app_id: &str) -> Self {
        let (counts, received) = mpsc::channel::<usize>();
        let uri = format!("application://{app_id}.desktop");
        let spawned = std::thread::Builder::new()
            .name("unread-badge".into())
            .spawn(move || {
                let Ok(bus) = zbus::blocking::Connection::session() else {
                    return;
                };
                for count in received {
                    let mut properties: HashMap<&str, Value<'_>> = HashMap::new();
                    properties.insert("count", Value::from(count as i64));
                    properties.insert("count-visible", Value::from(count > 0));
                    let sent = bus.emit_signal(
                        None::<&str>,
                        PATH,
                        INTERFACE,
                        "Update",
                        &(uri.as_str(), properties),
                    );
                    if let Err(error) = sent {
                        eprintln!("omnigent: the unread badge could not be sent: {error}");
                    }
                }
            });
        if let Err(error) = spawned {
            eprintln!("omnigent: the unread badge is unavailable: {error}");
        }
        Self {
            counts: Mutex::new(counts),
        }
    }
}

impl Badge for Launcher {
    fn show(&self, count: usize) {
        if let Ok(counts) = self.counts.lock() {
            counts.send(count).ok();
        }
    }
}
