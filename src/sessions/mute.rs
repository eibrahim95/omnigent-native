//! The mutes saved from this app, of sessions and of projects: one save of
//! each at a time, and for a while after it settles, its value over any
//! copy the server sends that still says otherwise (`useSetConversationMuted`,
//! `useConversations.ts:2376-2417`; `lib/sessionMute.ts`).

use std::collections::HashMap;
use std::time::Duration;

/// How long a settled save's value wins over rows read from the server,
/// which may lag behind it (`MUTE_REINDEX_GRACE_MS`, `sessionMute.ts:19`).
pub const GRACE: Duration = Duration::from_secs(60);

/// A second toggle of a session or project whose save has not answered yet.
#[derive(Debug, PartialEq, Eq)]
pub struct StillSaving;

/// The mutes saved from this app, by the session's id or the project's
/// name, until their grace ends: each holds the value it shows while it
/// saves and through its grace, if any.
#[derive(Debug)]
pub struct Saves<T> {
    saves: HashMap<String, Save<T>>,
    generation: u64,
}

/// The viewer's own session mutes, shown at once while they save.
pub type MuteSaves = Saves<bool>;

impl<T> Default for Saves<T> {
    fn default() -> Self {
        Self {
            saves: HashMap::new(),
            generation: 0,
        }
    }
}

#[derive(Debug)]
struct Save<T> {
    value: Option<T>,
    saving: bool,
    /// Whether a value read after the save settled said otherwise.
    disagreed: bool,
    generation: u64,
}

impl<T: PartialEq> Saves<T> {
    /// Starts a save of `key` showing `value` until it answers, unless a
    /// save of it has not answered yet. Returns the save's generation.
    pub fn begin(&mut self, key: &str, value: Option<T>) -> Result<u64, StillSaving> {
        if self.is_saving(key) {
            return Err(StillSaving);
        }
        self.generation += 1;
        self.saves.insert(
            key.to_owned(),
            Save {
                value,
                saving: true,
                disagreed: false,
                generation: self.generation,
            },
        );
        Ok(self.generation)
    }

    /// Whether a save of `key` has not answered yet.
    pub fn is_saving(&self, key: &str) -> bool {
        self.saves.get(key).is_some_and(|save| save.saving)
    }

    /// Records the value the save of `generation` left: what the server
    /// answered, or, when it failed, the value before it or none.
    pub fn settle(&mut self, key: &str, generation: u64, value: Option<T>) {
        if let Some(save) = self
            .saves
            .get_mut(key)
            .filter(|save| save.generation == generation)
        {
            save.value = value;
            save.saving = false;
        }
    }

    /// The value `key` shows while its save runs or its grace lasts.
    pub fn value(&self, key: &str) -> Option<&T> {
        self.saves.get(key).and_then(|save| save.value.as_ref())
    }

    /// Every value shown while its save runs or its grace lasts.
    pub fn values(&self) -> impl Iterator<Item = &T> {
        self.saves.values().filter_map(|save| save.value.as_ref())
    }

    /// Notes that the server's copy of `key`, just read, is `read`.
    pub fn read(&mut self, key: &str, read: &T) {
        if let Some(save) = self
            .saves
            .get_mut(key)
            .filter(|save| !save.saving && save.value.as_ref().is_some_and(|value| value != read))
        {
            save.disagreed = true;
        }
    }

    /// Ends the grace of the save of `generation`, and says whether a value
    /// read meanwhile disagreed with it, so the server is asked again.
    pub fn expire(&mut self, key: &str, generation: u64) -> bool {
        match self.saves.get(key) {
            Some(save) if save.generation == generation && !save.saving => {
                self.saves.remove(key).is_some_and(|save| save.disagreed)
            }
            _ => false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{MuteSaves, StillSaving};

    #[test]
    fn a_session_saves_once_at_a_time_and_others_are_free() {
        let mut saves = MuteSaves::default();
        let first = saves.begin("a", Some(true)).expect("first save");
        assert_eq!(saves.begin("a", Some(false)), Err(StillSaving));
        assert!(saves.begin("b", Some(true)).is_ok());
        assert_eq!(saves.value("a"), Some(&true));

        saves.settle("a", first, Some(false));
        assert_eq!(saves.value("a"), Some(&false), "a failed save rolls back");
        assert!(
            saves.begin("a", Some(true)).is_ok(),
            "a settled save frees it"
        );
    }

    #[test]
    fn the_grace_ends_with_its_own_save_and_reports_a_disagreeing_read() {
        let mut saves = MuteSaves::default();
        let first = saves.begin("a", Some(true)).unwrap();
        saves.read("a", &false);
        saves.settle("a", first, Some(true));
        assert!(
            !saves.expire("a", first),
            "a row read while saving is older"
        );
        assert_eq!(saves.value("a"), None);

        let second = saves.begin("a", Some(true)).unwrap();
        saves.settle("a", second, Some(true));
        saves.read("a", &false);
        let third = saves.begin("a", Some(false)).unwrap();
        assert!(!saves.expire("a", second), "a later save keeps its grace");
        saves.settle("a", third, Some(false));
        saves.read("a", &true);
        assert!(saves.expire("a", third));
        assert_eq!(saves.value("a"), None);
    }
}
