//! A managed sandbox's launch as the session shows it: the stage the
//! launch reached, the first messages the server holds until the sandbox
//! is ready, and those it could not deliver (`sandboxStatus`,
//! `startupPending` and `failedInputs`, `chatStore.ts:1223-1243`).

use crate::server::wire::{SandboxStatus, SessionSnapshot, StartupInput};

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Startup {
    /// The launch's stage while it runs or once it failed; `None` once
    /// ready, or for a session that never had one.
    pub sandbox: Option<SandboxStatus>,
    pub pending: Vec<StartupInput>,
    pub failed: Vec<StartupInput>,
}

impl Startup {
    pub fn from_snapshot(snapshot: &SessionSnapshot) -> Self {
        Self {
            sandbox: snapshot
                .sandbox_status
                .clone()
                .filter(|status| status.stage != READY),
            pending: snapshot.pending_inputs.clone(),
            failed: snapshot.failed_inputs.clone(),
        }
    }

    /// Whether the launch is still under way.
    pub fn launching(&self) -> bool {
        self.sandbox.as_ref().is_some_and(|status| !status.failed())
    }

    /// The launch that failed, with its reason.
    pub fn failure(&self) -> Option<&SandboxStatus> {
        self.sandbox.as_ref().filter(|status| status.failed())
    }

    /// A `session.sandbox_status` event: `ready` ends the launch, `failed`
    /// leaves the held messages undelivered (`startup_inputs.py:800-823`),
    /// any other stage is where the launch stands now. Says whether
    /// anything shown changed.
    pub fn reached(&mut self, status: SandboxStatus) -> bool {
        if status.stage == READY {
            return self.sandbox.take().is_some();
        }
        if status.failed() {
            self.failed.append(&mut self.pending);
        }
        if self.sandbox.as_ref() == Some(&status) {
            return false;
        }
        self.sandbox = Some(status);
        true
    }

    /// The session took a message of the viewer's: the oldest held one,
    /// which the transcript now shows as sent.
    pub fn consumed(&mut self) -> bool {
        if self.pending.is_empty() {
            return false;
        }
        self.pending.remove(0);
        true
    }
}

const READY: &str = "ready";

/// The label of an in-flight launch stage, in pipeline order; `None` for
/// `ready`, `failed` and stages this client does not know
/// (`SANDBOX_STAGE_LABELS`, `lib/sandboxStatus.ts:12-19`).
pub fn stage_key(stage: &str) -> Option<&'static str> {
    Some(match stage {
        "provisioning" | "action_required" => "transcript.sandbox.provisioning",
        "cloning" => "transcript.sandbox.cloning",
        "starting" => "transcript.sandbox.starting",
        "connecting" => "transcript.sandbox.connecting",
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn status(stage: &str) -> SandboxStatus {
        SandboxStatus::new(stage, (stage == "failed").then_some("clone failed"))
    }

    fn held() -> Startup {
        Startup {
            sandbox: Some(status("provisioning")),
            pending: vec![StartupInput::new("p1", "Hello", &["notes.txt"])],
            failed: Vec::new(),
        }
    }

    #[test]
    fn stages_follow_the_stream_until_ready() {
        let mut startup = held();
        assert!(startup.launching());
        assert!(startup.reached(status("cloning")));
        assert!(!startup.reached(status("cloning")));
        assert_eq!(startup.sandbox.as_ref().unwrap().stage, "cloning");
        assert!(startup.reached(status("ready")));
        assert!(!startup.launching());
        assert_eq!(startup.sandbox, None);
        assert_eq!(startup.pending.len(), 1);
        assert!(startup.consumed());
        assert!(startup.pending.is_empty());
    }

    #[test]
    fn a_failed_launch_leaves_its_messages_undelivered() {
        let mut startup = held();
        assert!(startup.reached(status("failed")));
        assert!(!startup.launching());
        assert_eq!(
            startup.failure().and_then(|f| f.error.clone()),
            Some("clone failed".to_owned())
        );
        assert!(startup.pending.is_empty());
        assert_eq!(startup.failed[0].text(), "Hello");
        assert_eq!(startup.failed[0].files(), vec!["notes.txt".to_owned()]);
    }

    #[test]
    fn only_in_flight_stages_have_a_label() {
        assert_eq!(stage_key("cloning"), Some("transcript.sandbox.cloning"));
        assert_eq!(
            stage_key("action_required"),
            Some("transcript.sandbox.provisioning")
        );
        assert_eq!(stage_key("ready"), None);
        assert_eq!(stage_key("failed"), None);
    }
}
