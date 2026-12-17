//! The session's model as the composer shows it: the model the last turn
//! ran on, the override the server took that no turn has run on yet, and
//! the models the harness offers (`SessionHarnessPicker`,
//! `ComposerControls.tsx:414-507`; `useSessionModelLabel.ts:24-36`).

use crate::server::wire::{ModelOption, SessionSnapshot};

/// The override that hands the choice back to the harness
/// (`ComposerControls.tsx:470-476`).
const DEFAULT: &str = "default";

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ModelState {
    /// The model the last turn ran on.
    pub current: Option<String>,
    /// The override the server took that no turn has run on yet.
    pub requested: Option<String>,
    /// The models the harness offers, in the server's order; none when it
    /// offers no choice.
    pub options: Vec<ModelOption>,
    /// The stream said the server's model state changed: it is read again.
    pub stale: bool,
}

impl ModelState {
    pub fn from_snapshot(snapshot: &SessionSnapshot) -> Self {
        let mut state = Self::default();
        state.take(snapshot);
        state
    }

    /// Takes the model state of a session the server answered with.
    pub fn take(&mut self, snapshot: &SessionSnapshot) {
        self.current = snapshot.llm_model.clone().filter(|model| !model.is_empty());
        self.options = snapshot.model_options.clone();
        self.requested = snapshot
            .model_override
            .clone()
            .filter(|id| !id.is_empty() && id != DEFAULT && !self.runs(id));
    }

    /// A turn reported the model it runs on (`session.model`), which
    /// settles any override; says whether anything shown changed.
    pub fn confirmed(&mut self, model: String) -> bool {
        let changed = self.current.as_ref() != Some(&model) || self.requested.is_some();
        self.current = Some(model);
        self.requested = None;
        changed
    }

    /// Whether the option `id` names the model the last turn ran on.
    fn runs(&self, id: &str) -> bool {
        let Some(current) = self.current.as_deref() else {
            return false;
        };
        current == id
            || self
                .option(id)
                .and_then(|option| option.model.as_deref())
                .is_some_and(|model| model == current)
    }

    fn option(&self, id: &str) -> Option<&ModelOption> {
        self.options.iter().find(|option| option.id == id)
    }

    /// Whether the viewer may choose a model: only from the server's list.
    pub fn choosable(&self) -> bool {
        !self.options.is_empty()
    }

    /// Whether the chip shows a choice no turn has run on yet.
    pub fn pending(&self) -> bool {
        self.requested.is_some()
    }

    /// The option the menu checks: the override waiting for its turn, else
    /// the one the last turn ran on.
    pub fn selected(&self) -> Option<&str> {
        if let Some(requested) = self.requested.as_deref() {
            return Some(requested);
        }
        self.options
            .iter()
            .find(|option| self.runs(&option.id))
            .map(|option| option.id.as_str())
    }

    /// The model the chip names: the override waiting for its turn, else
    /// the one the last turn ran on, by its option's name when listed.
    pub fn label(&self) -> Option<String> {
        let id = self.requested.as_deref().or(self.current.as_deref())?;
        let named = self
            .options
            .iter()
            .find(|option| option.id == id || option.model.as_deref() == Some(id));
        Some(named.map_or(id, ModelOption::label).to_owned())
    }

    /// The model the last turn ran on when the list does not offer it, which
    /// the menu shows as current without offering it
    /// (`ComposerControls.tsx:486-494`).
    pub fn unlisted_current(&self) -> Option<&str> {
        let current = self.current.as_deref()?;
        (!self.options.iter().any(|option| self.runs(&option.id))).then_some(current)
    }
}

/// Whether the message `data` is the note the server keeps when a model
/// override is taken (`[System: model changed to …]`).
pub fn is_model_note(data: &serde_json::Value) -> bool {
    data["content"].as_array().is_some_and(|blocks| {
        blocks.iter().any(|block| {
            block["text"]
                .as_str()
                .is_some_and(|text| text.starts_with("[System: model "))
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn snapshot(current: Option<&str>, requested: Option<&str>) -> SessionSnapshot {
        SessionSnapshot {
            llm_model: current.map(str::to_owned),
            model_override: requested.map(str::to_owned),
            model_options: vec![
                ModelOption::new("sonnet", Some("Sonnet")),
                ModelOption::new("opus", Some("Opus")),
            ],
            ..SessionSnapshot::default()
        }
    }

    #[test]
    fn an_override_no_turn_ran_on_is_pending_and_named() {
        let state = ModelState::from_snapshot(&snapshot(Some("sonnet"), Some("opus")));
        assert!(state.pending());
        assert_eq!(state.label().as_deref(), Some("Opus"));
        assert_eq!(state.selected(), Some("opus"));
    }

    #[test]
    fn an_override_the_last_turn_ran_on_is_not_pending() {
        let state = ModelState::from_snapshot(&snapshot(Some("opus"), Some("opus")));
        assert!(!state.pending());
        assert_eq!(state.selected(), Some("opus"));
        let reset = ModelState::from_snapshot(&snapshot(Some("opus"), Some("default")));
        assert!(!reset.pending());
    }

    #[test]
    fn the_turns_model_settles_the_override() {
        let mut state = ModelState::from_snapshot(&snapshot(Some("sonnet"), Some("opus")));
        assert!(state.confirmed("opus".into()));
        assert!(!state.pending());
        assert_eq!(state.label().as_deref(), Some("Opus"));
        assert!(!state.confirmed("opus".into()));
    }

    #[test]
    fn a_current_model_the_list_lacks_shows_as_it_is() {
        let state = ModelState::from_snapshot(&snapshot(Some("haiku"), None));
        assert_eq!(state.label().as_deref(), Some("haiku"));
        assert_eq!(state.unlisted_current(), Some("haiku"));
        assert_eq!(state.selected(), None);
    }

    #[test]
    fn the_model_note_is_recognised() {
        let note = serde_json::json!({"role": "user", "content": [
            {"type": "input_text", "text": "[System: model changed to gpt-4o]"}]});
        assert!(is_model_note(&note));
        let prompt = serde_json::json!({"role": "user", "content": [
            {"type": "input_text", "text": "hello"}]});
        assert!(!is_model_note(&prompt));
    }
}
