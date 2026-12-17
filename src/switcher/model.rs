//! The visit order and one switching gesture, without GPUI.

/// The most visits a server keeps.
pub const KEPT_VISITS: usize = 50;

/// The sessions opened on one server, most recently visited first. Only an
/// open moves a session; activity never does.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Visits(Vec<String>);

impl Visits {
    pub fn new(order: Vec<String>) -> Self {
        let mut visits = Self(Vec::new());
        for id in order.into_iter().rev() {
            visits.visit(&id);
        }
        visits
    }

    /// The session `id` was opened: it moves to the front.
    pub fn visit(&mut self, id: &str) {
        self.0.retain(|known| known != id);
        self.0.insert(0, id.to_owned());
        self.0.truncate(KEPT_VISITS);
    }

    pub fn order(&self) -> &[String] {
        &self.0
    }
}

/// One Ctrl+Tab gesture: the order frozen when it opened, the session open
/// then, and the highlighted row.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Gesture {
    order: Vec<String>,
    current: Option<String>,
    highlighted: usize,
}

impl Gesture {
    /// Opens on the visits that `eligible` still allows, the open session
    /// first, highlighting the most recent other one (or the last one when
    /// it opened backwards). With none eligible it does not open.
    pub fn open(
        visits: &Visits,
        current: Option<&str>,
        forward: bool,
        eligible: impl Fn(&str) -> bool,
    ) -> Option<Self> {
        let mut order: Vec<String> = Vec::new();
        if let Some(current) = current.filter(|id| eligible(id)) {
            order.push(current.to_owned());
        }
        order.extend(
            visits
                .order()
                .iter()
                .filter(|id| Some(id.as_str()) != current && eligible(id))
                .cloned(),
        );
        if order.is_empty() {
            return None;
        }
        let mut gesture = Self {
            order,
            current: current.map(str::to_owned),
            highlighted: 0,
        };
        if gesture.has_alternative() {
            gesture.highlighted = if gesture.current_at().is_some() {
                if forward { 1 } else { gesture.order.len() - 1 }
            } else if forward {
                0
            } else {
                gesture.order.len() - 1
            };
        }
        Some(gesture)
    }

    fn current_at(&self) -> Option<usize> {
        let current = self.current.as_deref()?;
        self.order.iter().position(|id| id == current)
    }

    /// Whether any row is not the open session.
    pub fn has_alternative(&self) -> bool {
        self.order
            .iter()
            .any(|id| Some(id.as_str()) != self.current.as_deref())
    }

    pub fn rows(&self) -> &[String] {
        &self.order
    }

    pub fn highlighted(&self) -> Option<&str> {
        self.order.get(self.highlighted).map(String::as_str)
    }

    pub fn is_current(&self, id: &str) -> bool {
        self.current.as_deref() == Some(id)
    }

    /// Drops the rows `eligible` no longer allows, keeping the highlight on
    /// its row, or on the next one when its row went. Says whether any row
    /// remains.
    pub fn prune(&mut self, eligible: impl Fn(&str) -> bool) -> bool {
        let highlighted = self.highlighted().map(str::to_owned);
        let before = self.highlighted;
        self.order.retain(|id| eligible(id));
        if self.order.is_empty() {
            return false;
        }
        self.highlighted = match highlighted
            .as_deref()
            .and_then(|id| self.order.iter().position(|row| row == id))
        {
            Some(at) => at,
            None => before % self.order.len(),
        };
        true
    }

    /// Moves the highlight one row on, or back, wrapping.
    pub fn step(&mut self, forward: bool) {
        let len = self.order.len();
        if len == 0 {
            return;
        }
        self.highlighted = if forward {
            (self.highlighted + 1) % len
        } else {
            (self.highlighted + len - 1) % len
        };
    }

    /// Highlights the row `id`.
    pub fn point(&mut self, id: &str) {
        if let Some(at) = self.order.iter().position(|row| row == id) {
            self.highlighted = at;
        }
    }

    /// The session releasing Control opens: the highlighted row when it is
    /// still eligible and not the open session.
    pub fn commit(&self, eligible: impl Fn(&str) -> bool) -> Option<String> {
        self.highlighted()
            .filter(|id| !self.is_current(id) && eligible(id))
            .map(str::to_owned)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn visits(ids: &[&str]) -> Visits {
        Visits::new(ids.iter().map(|id| id.to_string()).collect())
    }

    #[test]
    fn a_visit_moves_the_session_to_the_front() {
        let mut order = visits(&["c", "b", "a"]);
        order.visit("a");
        assert_eq!(order.order(), ["a", "c", "b"]);
        order.visit("d");
        assert_eq!(order.order(), ["d", "a", "c", "b"]);
    }

    #[test]
    fn the_first_press_highlights_the_most_recent_other_session() {
        let gesture = Gesture::open(&visits(&["c", "b", "a"]), Some("c"), true, |_| true).unwrap();
        assert_eq!(gesture.rows(), ["c", "b", "a"]);
        assert_eq!(gesture.highlighted(), Some("b"));
        let back = Gesture::open(&visits(&["c", "b", "a"]), Some("c"), false, |_| true).unwrap();
        assert_eq!(back.highlighted(), Some("a"));
    }

    #[test]
    fn steps_wrap_and_the_order_holds() {
        let mut gesture =
            Gesture::open(&visits(&["c", "b", "a"]), Some("c"), true, |_| true).unwrap();
        gesture.step(true);
        assert_eq!(gesture.highlighted(), Some("a"));
        gesture.step(true);
        assert_eq!(gesture.highlighted(), Some("c"));
        assert_eq!(gesture.commit(|_| true), None, "the open session");
        gesture.step(false);
        assert_eq!(gesture.commit(|_| true).as_deref(), Some("a"));
        assert_eq!(gesture.rows(), ["c", "b", "a"]);
    }

    #[test]
    fn ineligible_sessions_are_skipped_and_never_opened() {
        let gesture =
            Gesture::open(&visits(&["c", "b", "a"]), Some("c"), true, |id| id != "b").unwrap();
        assert_eq!(gesture.rows(), ["c", "a"]);
        assert_eq!(gesture.commit(|id| id != "a"), None);
        let mut pruned =
            Gesture::open(&visits(&["c", "b", "a"]), Some("c"), true, |_| true).unwrap();
        assert!(pruned.prune(|id| id != "b"));
        assert_eq!(pruned.highlighted(), Some("a"));
        assert!(!pruned.prune(|_| false));
    }

    #[test]
    fn one_session_shows_alone_and_none_does_not_open() {
        let one = Gesture::open(&visits(&["c"]), Some("c"), true, |_| true).unwrap();
        assert!(!one.has_alternative());
        assert_eq!(one.highlighted(), Some("c"));
        assert_eq!(one.commit(|_| true), None);
        assert!(Gesture::open(&visits(&[]), None, true, |_| true).is_none());
    }

    #[test]
    fn with_no_session_open_the_most_recent_one_is_highlighted() {
        let gesture = Gesture::open(&visits(&["c", "b"]), None, true, |_| true).unwrap();
        assert_eq!(gesture.highlighted(), Some("c"));
        assert_eq!(gesture.commit(|_| true).as_deref(), Some("c"));
    }
}
