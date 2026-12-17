//! What each open window was, kept for the next launch: its server, its
//! session and where it sat on screen.

use crate::server::ServerUrl;

/// What a window is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// A main window, with its sidebar.
    Main,
    /// A window opened for one session (Open in new window).
    Session,
    /// A window that connects for itself alone (New Window on Different
    /// Server), whose sign-in is never kept.
    Own,
}

impl Kind {
    pub fn as_str(self) -> &'static str {
        match self {
            Kind::Main => "main",
            Kind::Session => "session",
            Kind::Own => "own",
        }
    }

    pub fn parse(text: &str) -> Option<Self> {
        match text {
            "main" => Some(Kind::Main),
            "session" => Some(Kind::Session),
            "own" => Some(Kind::Own),
            _ => None,
        }
    }
}

/// A rectangle in screen points.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

impl Rect {
    fn overlaps(&self, other: &Rect) -> bool {
        self.x < other.x + other.width
            && self.x + self.width > other.x
            && self.y < other.y + other.height
            && self.y + self.height > other.y
    }

    fn is_valid(&self) -> bool {
        [self.x, self.y, self.width, self.height]
            .iter()
            .all(|value| value.is_finite())
            && self.width > 0.
            && self.height > 0.
    }
}

/// Where a window sat: its restored (not maximized) rectangle, and
/// whether it was maximized (`getNormalBounds()` and `isMaximized()`,
/// `trackWindowBounds`, `electron/src/main.js:2546-2554`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Placement {
    pub rect: Rect,
    pub maximized: bool,
}

/// One window open when the app last ran.
#[derive(Clone, Debug, PartialEq)]
pub struct SavedWindow {
    pub kind: Kind,
    /// The server the window was on; `None` on the Connect form.
    pub server: Option<ServerUrl>,
    /// The session it showed.
    pub session: Option<String>,
    pub placement: Option<Placement>,
}

/// `placement` if it can be used on `displays`: a valid rectangle that
/// overlaps one of them, no smaller than `min` (`loadSavedWindowBounds`,
/// `main.js:2506-2533`). Anything else opens at the default size,
/// centred.
pub fn usable(
    placement: Option<Placement>,
    displays: &[Rect],
    min: (f32, f32),
) -> Option<Placement> {
    let placement = placement?;
    let rect = placement.rect;
    if !rect.is_valid() || !displays.iter().any(|display| display.overlaps(&rect)) {
        return None;
    }
    Some(Placement {
        rect: Rect {
            width: rect.width.max(min.0),
            height: rect.height.max(min.1),
            ..rect
        },
        ..placement
    })
}

/// `windows` without the session windows that claim a session an earlier
/// one already claims on the same server (`findSessionWindow`,
/// `sessionWindows.js:72-88`).
pub fn without_duplicates(windows: Vec<SavedWindow>) -> Vec<SavedWindow> {
    let mut claimed: Vec<(ServerUrl, String)> = Vec::new();
    windows
        .into_iter()
        .filter(|window| {
            let (Kind::Session, Some(server), Some(session)) =
                (window.kind, &window.server, &window.session)
            else {
                return true;
            };
            let claim = (server.clone(), session.clone());
            if claimed.contains(&claim) {
                false
            } else {
                claimed.push(claim);
                true
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const SCREEN: Rect = Rect {
        x: 0.,
        y: 0.,
        width: 1920.,
        height: 1080.,
    };

    fn placed(x: f32, y: f32, width: f32, height: f32) -> Option<Placement> {
        Some(Placement {
            rect: Rect {
                x,
                y,
                width,
                height,
            },
            maximized: false,
        })
    }

    #[test]
    fn bounds_on_a_display_are_kept_and_others_fall_back() {
        let min = (720., 480.);
        assert_eq!(
            usable(placed(100., 80., 1200., 800.), &[SCREEN], min),
            placed(100., 80., 1200., 800.)
        );
        assert_eq!(
            usable(placed(2400., 80., 1200., 800.), &[SCREEN], min),
            None
        );
        assert_eq!(
            usable(placed(f32::NAN, 0., 1200., 800.), &[SCREEN], min),
            None
        );
        assert_eq!(usable(placed(0., 0., 0., 800.), &[SCREEN], min), None);
        assert_eq!(usable(None, &[SCREEN], min), None);
        assert_eq!(
            usable(placed(10., 10., 300., 200.), &[SCREEN], min),
            placed(10., 10., 720., 480.),
            "never below the minimum size"
        );
        let second = Rect { x: 1920., ..SCREEN };
        assert_eq!(
            usable(placed(2400., 80., 1200., 800.), &[SCREEN, second], min),
            placed(2400., 80., 1200., 800.)
        );
    }

    #[test]
    fn a_session_window_is_restored_once_per_server() {
        let a = ServerUrl::parse("http://localhost:6767").unwrap();
        let b = ServerUrl::parse("https://omnigent.example.test").unwrap();
        let window = |kind, server: &ServerUrl, session: &str| SavedWindow {
            kind,
            server: Some(server.clone()),
            session: Some(session.into()),
            placement: None,
        };
        let kept = without_duplicates(vec![
            window(Kind::Session, &a, "s1"),
            window(Kind::Session, &a, "s1"),
            window(Kind::Session, &b, "s1"),
            window(Kind::Main, &a, "s1"),
        ]);
        assert_eq!(
            kept,
            vec![
                window(Kind::Session, &a, "s1"),
                window(Kind::Session, &b, "s1"),
                window(Kind::Main, &a, "s1"),
            ]
        );
    }
}
