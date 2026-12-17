//! How a server's discovery answer compares with the Omnigent v0.24.0
//! baseline this app is built for. No GPUI: the server client fills it in.

use serde_json::Value;

/// The Omnigent server release this app is built and tested against.
pub const SUPPORTED_VERSION: &str = "0.24.0";

/// The `GET /v1/info` capabilities every v0.24.0 server reports as `true`,
/// whatever its deployment: the literal `True` entries of `get_server_info`
/// (`omnigent/server/app.py:4250-4270`, `:4323-4326`) and the
/// `ServerInfoResponse` fields that default to `True` and that the handler
/// never sets (`app.py:352-405`). Login mode, identity, sharing, sandboxes,
/// feature flags and every other per-deployment value are left out.
const BASELINE_CAPABILITIES: [&str; 33] = [
    "scheduled_task_worktrees",
    "archive_worktree_cleanup",
    "session_search_scope",
    "session_mute",
    "project_mute",
    "session_list_scoped_archives",
    "session_nest_moves",
    "request_managed_sandbox_host_id",
    "session_fork_workspaces",
    "session_bundle_model_override",
    "move_to_managed_sandbox",
    "agent_detail",
    "session_claude_sdk_clear",
    "codex_nonblocking_decline",
    "session_rewind",
    "session_move_source_checks",
    "session_organize_source_checks",
    "session_archive_runner_checks",
    "sibling_other_project_standalone",
    "scheduled_task_session_modes",
    "scheduled_task_default_timezone",
    "scheduled_task_source_sessions",
    "scheduled_task_mcp_services",
    "scheduled_task_workflow_id",
    "scheduled_task_subhour",
    "scheduled_task_subhour_new_sandbox",
    "scheduled_task_trigger_headers",
    "scheduled_task_harness_settings",
    "session_create_permission_modes",
    "session_create_workflow_id",
    "scheduled_task_approval_skipping_modes",
    "scheduled_task_sandbox_workspaces",
    "session_bundle_workspaces",
];

/// The session event types a v0.24.0 server reports
/// (`sorted(CLIENT_SESSION_EVENT_TYPES)`, `app.py:4267`), sorted.
const BASELINE_EVENT_TYPES: [&str; 19] = [
    "approval",
    "clear",
    "compact",
    "compaction",
    "error",
    "external_btw_dismiss",
    "function_call",
    "function_call_output",
    "interrupt",
    "mcp_elicitation",
    "message",
    "native_tool",
    "reasoning",
    "resource_event",
    "retry_session",
    "routing_decision",
    "slash_command",
    "stop_session",
    "terminal_command",
];

/// What a server's discovery answer proves about it against the baseline.
/// Only a usable value that differs counts: a missing, malformed or
/// unknown one proves nothing either way.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Compatibility {
    /// The version the server reports, when it is usable and not
    /// [`SUPPORTED_VERSION`].
    version: Option<String>,
    /// The baseline capabilities the server reports differently, by name.
    capabilities: Vec<&'static str>,
}

impl Compatibility {
    /// Compares the body of `GET /v1/info` with the baseline.
    pub fn of(info: &Value) -> Self {
        let version = info
            .get("server_version")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|version| usable_version(version) && *version != SUPPORTED_VERSION)
            .map(str::to_owned);
        let mut capabilities: Vec<&'static str> = BASELINE_CAPABILITIES
            .into_iter()
            .filter(|name| info.get(*name).and_then(Value::as_bool) == Some(false))
            .collect();
        if event_types(info).is_some_and(|types| types != BASELINE_EVENT_TYPES) {
            capabilities.push("session_event_types");
        }
        Self {
            version,
            capabilities,
        }
    }

    /// Whether the answer proves any difference from the baseline.
    pub fn differs(&self) -> bool {
        self.version.is_some() || !self.capabilities.is_empty()
    }

    /// The reported version, when it is the one that differs.
    pub fn version(&self) -> Option<&str> {
        self.version.as_deref()
    }

    /// The baseline capabilities reported differently.
    pub fn capabilities(&self) -> &[&'static str] {
        &self.capabilities
    }
}

/// A release number as a Python package reports it: starts with a digit and
/// holds only letters, digits, `.`, `+`, `-` and `_` (`0.25.0`, `0.24.1rc1`).
fn usable_version(version: &str) -> bool {
    version.len() <= 64
        && version.starts_with(|c: char| c.is_ascii_digit())
        && version
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '+' | '-' | '_'))
}

/// `session_event_types`, sorted and deduplicated, when it is a list of
/// strings.
fn event_types(info: &Value) -> Option<Vec<&str>> {
    let mut types = info
        .get("session_event_types")?
        .as_array()?
        .iter()
        .map(Value::as_str)
        .collect::<Option<Vec<_>>>()?;
    types.sort_unstable();
    types.dedup();
    Some(types)
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn baseline() -> Value {
        let mut info = json!({
            "server_version": SUPPORTED_VERSION,
            "session_event_types": BASELINE_EVENT_TYPES,
        });
        for name in BASELINE_CAPABILITIES {
            info[name] = Value::Bool(true);
        }
        info
    }

    #[test]
    fn the_baseline_matches() {
        assert!(!Compatibility::of(&baseline()).differs());
    }

    #[test]
    fn another_release_differs_by_version_only() {
        let mut info = baseline();
        info["server_version"] = json!("0.25.0");
        let compatibility = Compatibility::of(&info);
        assert_eq!(compatibility.version(), Some("0.25.0"));
        assert!(compatibility.capabilities().is_empty());
    }

    #[test]
    fn an_unusable_version_proves_nothing() {
        for version in [
            json!(null),
            json!(25),
            json!(""),
            json!("dev build"),
            json!("v0.25"),
        ] {
            let mut info = baseline();
            info["server_version"] = version.clone();
            assert!(!Compatibility::of(&info).differs(), "{version}");
        }
        let mut info = baseline();
        info.as_object_mut().unwrap().remove("server_version");
        assert!(!Compatibility::of(&info).differs());
    }

    #[test]
    fn a_capability_reported_false_differs() {
        let mut info = baseline();
        info["session_mute"] = json!(false);
        assert_eq!(Compatibility::of(&info).capabilities(), ["session_mute"]);
    }

    #[test]
    fn a_missing_or_malformed_capability_proves_nothing() {
        let mut info = baseline();
        info.as_object_mut().unwrap().remove("session_rewind");
        info["project_mute"] = json!("yes");
        info["session_event_types"] = json!("message");
        info["a_new_capability"] = json!(false);
        assert!(!Compatibility::of(&info).differs());
    }

    #[test]
    fn other_event_types_differ_in_any_order() {
        let mut info = baseline();
        let mut types: Vec<&str> = BASELINE_EVENT_TYPES.to_vec();
        types.reverse();
        info["session_event_types"] = json!(types);
        assert!(!Compatibility::of(&info).differs());
        types.push("timer");
        info["session_event_types"] = json!(types);
        assert_eq!(
            Compatibility::of(&info).capabilities(),
            ["session_event_types"]
        );
    }

    #[test]
    fn an_unknown_field_does_not_hide_a_proven_difference() {
        let mut info = baseline();
        info["server_version"] = json!({"major": 0});
        info["session_rewind"] = json!(false);
        assert_eq!(Compatibility::of(&info).capabilities(), ["session_rewind"]);
    }
}
