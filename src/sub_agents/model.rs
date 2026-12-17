//! A session's sub-agents: the child sessions it delegated to, and theirs,
//! as `GET /v1/sessions/{id}/child_sessions?descendants=true` lists them
//! (`ChildSessionSummary`, `schemas.py:926-1049` at v0.24.0), kept live by
//! the parent stream's `session.child_session.updated` events, whose
//! partial rows change only the fields they carry
//! (`applyChildSessionUpdated`, `chatStore.ts:10714-10760`).

use serde_json::Value;

/// How many levels below the root the tree is read, as the official rail
/// walks it (`MAX_TREE_DEPTH`, `useChildSessions.ts:13`).
pub const MAX_DEPTH: usize = 3;

/// The error codes that mean the runner went away rather than the task
/// failing (`RUNNER_DISCONNECT_CODES`, `shell/subagentStatus.ts:32-36`).
const DISCONNECT_CODES: [&str; 3] = [
    "runner_disconnected",
    "runner_failed_to_start",
    "runner_process_crash",
];

/// The wrappers whose sub-agents are named by their type rather than their
/// title (`childPrimaryLabel`, `shell/subagentLabel.ts:23-47`).
const NATIVE_WRAPPERS: [&str; 4] = [
    "codex-native-ui-subagent",
    "opencode-native-ui-subagent",
    "antigravity-native-ui-subagent",
    "claude-code-native-ui-subagent",
];
const WRAPPER_LABEL: &str = "omnigent.wrapper";

/// One sub-agent session.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Child {
    pub id: String,
    /// The session that delegated to it.
    pub parent_id: String,
    pub title: Option<String>,
    pub task_summary: Option<String>,
    /// The agent type: the title's head.
    pub tool: Option<String>,
    /// The title's tail.
    pub session_name: Option<String>,
    pub current_task_status: Option<String>,
    pub busy: bool,
    /// The last turn's error, as its code and message.
    pub error: Option<(String, String)>,
    pub last_message_preview: Option<String>,
    pub pending: u32,
    pub wrapper: Option<String>,
}

/// What a sub-agent is doing (`AgentActivity`, `shell/subagentStatus.ts`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Activity {
    Launching,
    Working,
    /// Parked on a prompt that waits for the viewer.
    Awaiting,
    Done,
    Failed,
    /// The runner went away; the task did not fail.
    Disconnected,
    Idle,
    /// A task status this client does not name.
    Other,
}

/// A sub-agent's status: what it is doing and, for an unnamed task status,
/// the server's word for it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Status {
    pub activity: Activity,
    pub other: Option<String>,
    /// The first line of the error a failed or disconnected one ended on.
    pub details: Option<String>,
}

impl Activity {
    /// Whether the composer's pill counts it: active, parked, quiet or
    /// failed (`indicatorChild`, `SubagentTaskIndicator.tsx:40-55`).
    pub fn counted(self) -> bool {
        !matches!(self, Self::Done | Self::Idle | Self::Other)
    }

    /// Whether it is under way, which a spinner shows.
    pub fn running(self) -> bool {
        matches!(self, Self::Launching | Self::Working)
    }
}

fn text(json: &Value, key: &str) -> Option<String> {
    json[key]
        .as_str()
        .filter(|value| !value.is_empty())
        .map(str::to_owned)
}

fn error_of(json: &Value) -> Option<(String, String)> {
    let error = json
        .get("last_task_error")
        .filter(|error| error.is_object())?;
    Some((
        error["code"].as_str().unwrap_or_default().to_owned(),
        error["message"].as_str().unwrap_or_default().to_owned(),
    ))
}

/// Whether a task error code means the runner went away rather than the
/// task failing.
pub fn is_disconnect(code: &str) -> bool {
    DISCONNECT_CODES.contains(&code)
}

impl Child {
    /// Whether a native coding agent's wrapper runs it, which names it by
    /// its type (`nativeCodingAgentForSubagentWrapper`).
    pub fn is_native(&self) -> bool {
        self.wrapper
            .as_deref()
            .is_some_and(|wrapper| NATIVE_WRAPPERS.contains(&wrapper))
    }

    /// Reads one listed child; `None` without an id.
    pub fn from_json(json: &Value) -> Option<Self> {
        let id = text(json, "id")?;
        let mut child = Self {
            id,
            ..Self::default()
        };
        child.merge(json);
        Some(child)
    }

    /// Takes the fields `json` carries and keeps the others, as a partial
    /// `session.child_session.updated` row asks.
    pub fn merge(&mut self, json: &Value) {
        let Some(fields) = json.as_object() else {
            return;
        };
        for (key, value) in fields {
            let string = || value.as_str().filter(|s| !s.is_empty()).map(str::to_owned);
            match key.as_str() {
                "parent_session_id" => {
                    if let Some(parent) = string() {
                        self.parent_id = parent;
                    }
                }
                "title" => self.title = string(),
                "task_summary" => self.task_summary = string(),
                "tool" => self.tool = string(),
                "session_name" => self.session_name = string(),
                "current_task_status" => self.current_task_status = string(),
                "busy" => self.busy = value.as_bool().unwrap_or(false),
                "last_task_error" => self.error = error_of(json),
                "last_message_preview" => self.last_message_preview = string(),
                "pending_elicitations_count" => {
                    self.pending = value.as_u64().unwrap_or(0).try_into().unwrap_or(u32::MAX)
                }
                "labels" => self.wrapper = text(value, WRAPPER_LABEL),
                _ => {}
            }
        }
    }

    /// Its status, in the official order: a waiting prompt outranks
    /// everything, then launching, working, a lost runner, a failure, and
    /// the task's own status (`childStatus`, `shell/subagentStatus.ts:92-130`).
    pub fn status(&self) -> Status {
        let status = |activity| Status {
            activity,
            other: None,
            details: None,
        };
        let first_line = |message: &str| {
            message
                .lines()
                .map(str::trim)
                .find(|line| !line.is_empty())
                .unwrap_or(message)
                .to_owned()
        };
        if self.pending > 0 {
            return status(Activity::Awaiting);
        }
        let task = self.current_task_status.as_deref();
        if task == Some("launching") {
            return status(Activity::Launching);
        }
        if self.busy {
            return status(Activity::Working);
        }
        if let Some((code, message)) = &self.error {
            let activity = if DISCONNECT_CODES.contains(&code.as_str()) {
                Activity::Disconnected
            } else {
                Activity::Failed
            };
            return Status {
                activity,
                other: None,
                details: Some(first_line(message)).filter(|line| !line.is_empty()),
            };
        }
        match task {
            Some("failed") => status(Activity::Failed),
            Some("completed") => status(Activity::Done),
            Some(other) => Status {
                activity: Activity::Other,
                other: Some(other.to_owned()),
                details: None,
            },
            None => status(Activity::Idle),
        }
    }

    /// The name the Agents list and a mirrored approval card give it
    /// (`childPrimaryLabel`, `shell/subagentLabel.ts:23-47`).
    pub fn label(&self) -> String {
        let user_added = self
            .title
            .as_deref()
            .is_some_and(|title| title.starts_with("ui:"));
        let native = self
            .wrapper
            .as_deref()
            .is_some_and(|wrapper| NATIVE_WRAPPERS.contains(&wrapper));
        if native && !user_added {
            return self
                .tool
                .clone()
                .or_else(|| self.title.clone())
                .unwrap_or_else(|| self.id.clone());
        }
        let suffix = self
            .title
            .as_deref()
            .and_then(|title| title.split_once(':'))
            .map(|(_, rest)| rest)
            .filter(|rest| !rest.is_empty())
            .map(str::to_owned);
        self.task_summary
            .clone()
            .or_else(|| self.session_name.clone())
            .or(suffix)
            .or_else(|| self.title.clone())
            .or_else(|| self.tool.clone())
            .unwrap_or_else(|| self.id.clone())
    }

    /// The name the composer's pill lists it under: the task, else its
    /// name, else its title (`subagentLabel`, `SubagentTaskIndicator.tsx:30-38`).
    /// `None` leaves the caller's "Sub-agent".
    pub fn pill_label(&self) -> Option<String> {
        self.task_summary
            .as_deref()
            .map(str::trim)
            .filter(|summary| !summary.is_empty())
            .map(str::to_owned)
            .or_else(|| self.session_name.clone())
            .or_else(|| self.title.clone())
    }
}

/// Whether the tree has been read.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Load {
    #[default]
    Loading,
    Loaded,
    Failed,
}

/// The sub-agents under one root session, in the server's order: newest
/// first within each parent.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Tree {
    pub root: String,
    pub load: Load,
    children: Vec<Child>,
}

/// One row of the nested list: a sub-agent and its level, 1 for a direct
/// child of the root.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Row<'a> {
    pub child: &'a Child,
    pub depth: usize,
    /// Whether it has sub-agents of its own.
    pub parent: bool,
}

impl Tree {
    /// The tree of `root`, not yet read.
    pub fn new(root: impl Into<String>) -> Self {
        Self {
            root: root.into(),
            ..Self::default()
        }
    }

    /// The listed rows of a read. A row with no parent named is a direct
    /// child of the root. What changed since is kept: a row the read has
    /// is taken as it reads.
    pub fn loaded(&mut self, rows: &[Value]) {
        self.children = rows
            .iter()
            .filter_map(Child::from_json)
            .map(|mut child| {
                if child.parent_id.is_empty() {
                    child.parent_id.clone_from(&self.root);
                }
                child
            })
            .collect();
        self.load = Load::Loaded;
    }

    /// A read failed. Rows already read stay.
    pub fn failed(&mut self) {
        if self.children.is_empty() {
            self.load = Load::Failed;
        }
    }

    /// Every sub-agent, in the server's order.
    pub fn children(&self) -> &[Child] {
        &self.children
    }

    pub fn find(&self, id: &str) -> Option<&Child> {
        self.children.iter().find(|child| child.id == id)
    }

    /// The direct children of `id`.
    pub fn children_of<'a>(&'a self, id: &'a str) -> impl Iterator<Item = &'a Child> + 'a {
        self.children
            .iter()
            .filter(move |child| child.parent_id == id)
    }

    /// A `session.child_session.updated` row for `id`, under `parent`:
    /// merged into the one known, or added when the parent is in the tree.
    /// Says whether anything changed.
    pub fn updated(&mut self, id: &str, parent: &str, fields: &Value) -> bool {
        if let Some(child) = self.children.iter_mut().find(|child| child.id == id) {
            let before = child.clone();
            child.merge(fields);
            return *child != before;
        }
        let known_parent = parent == self.root || self.find(parent).is_some();
        if !known_parent {
            return false;
        }
        let mut child = Child {
            id: id.to_owned(),
            parent_id: parent.to_owned(),
            ..Child::default()
        };
        child.merge(fields);
        child.parent_id = parent.to_owned();
        let at = self
            .children
            .iter()
            .position(|other| other.parent_id == parent)
            .unwrap_or(self.children.len());
        self.children.insert(at, child);
        true
    }

    /// The nested list: each sub-agent under its own parent, depth first,
    /// down to [`MAX_DEPTH`] levels.
    pub fn rows(&self) -> Vec<Row<'_>> {
        let mut rows = Vec::new();
        self.walk(&self.root, 1, &mut rows);
        rows
    }

    fn walk<'a>(&'a self, parent: &str, depth: usize, rows: &mut Vec<Row<'a>>) {
        if depth > MAX_DEPTH {
            return;
        }
        for child in self
            .children
            .iter()
            .filter(|child| child.parent_id == parent)
        {
            rows.push(Row {
                child,
                depth,
                parent: depth < MAX_DEPTH && self.children_of(&child.id).next().is_some(),
            });
            self.walk(&child.id, depth + 1, rows);
        }
    }
}

/// The colour the composer's pill takes: red if any counted child failed,
/// else amber if any waits, else the plain text colour
/// (`SubagentTaskIndicator.tsx:187-193`, `:216-217`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tone {
    Plain,
    Warning,
    Danger,
}

/// The composer's sub-agent pill: the direct children that are active,
/// waiting, disconnected or failed, in the server's order.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Pill {
    pub rows: Vec<PillRow>,
}

/// One row of the pill's list.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PillRow {
    pub id: String,
    /// `None` reads "Sub-agent".
    pub label: Option<String>,
    pub activity: Activity,
    /// The agent type, shown under the name when it differs from it.
    pub tool: Option<String>,
}

/// How many counted children are in each state, for the pill's name
/// (`statusSummary`, `SubagentTaskIndicator.tsx:57-70`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Tally {
    pub active: usize,
    pub awaiting: usize,
    pub disconnected: usize,
    pub failed: usize,
}

impl Pill {
    /// The pill for the session `id` in `tree`.
    pub fn of(tree: &Tree, id: &str) -> Self {
        let rows = tree
            .children_of(id)
            .filter_map(|child| {
                let activity = child.status().activity;
                activity.counted().then(|| {
                    let label = child.pill_label();
                    let tool = child
                        .tool
                        .clone()
                        .filter(|tool| Some(tool) != label.as_ref());
                    PillRow {
                        id: child.id.clone(),
                        label,
                        activity,
                        tool,
                    }
                })
            })
            .collect();
        Self { rows }
    }

    pub fn is_empty(&self) -> bool {
        self.rows.is_empty()
    }

    pub fn tone(&self) -> Tone {
        let any = |activity| self.rows.iter().any(|row| row.activity == activity);
        if any(Activity::Failed) {
            Tone::Danger
        } else if any(Activity::Awaiting) {
            Tone::Warning
        } else {
            Tone::Plain
        }
    }

    pub fn tally(&self) -> Tally {
        let mut tally = Tally::default();
        for row in &self.rows {
            match row.activity {
                Activity::Launching | Activity::Working => tally.active += 1,
                Activity::Awaiting => tally.awaiting += 1,
                Activity::Disconnected => tally.disconnected += 1,
                Activity::Failed => tally.failed += 1,
                _ => {}
            }
        }
        tally
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn row(id: &str, parent: &str, extra: Value) -> Value {
        let mut row = json!({
            "id": id,
            "parent_session_id": parent,
            "title": format!("{id}:{id}"),
            "tool": id,
            "session_name": id,
            "busy": false,
            "current_task_status": null,
            "last_task_error": null,
            "pending_elicitations_count": 0,
        });
        for (key, value) in extra.as_object().unwrap() {
            row[key] = value.clone();
        }
        row
    }

    #[test]
    fn statuses_follow_the_official_order() {
        let status = |extra| Child::from_json(&row("a", "r", extra)).unwrap().status();
        assert_eq!(
            status(json!({"busy": true, "pending_elicitations_count": 1})).activity,
            Activity::Awaiting
        );
        assert_eq!(
            status(json!({"busy": true, "current_task_status": "launching"})).activity,
            Activity::Launching
        );
        assert_eq!(status(json!({"busy": true})).activity, Activity::Working);
        let lost = status(
            json!({"last_task_error": {"code": "runner_disconnected", "message": "\n tunnel dropped\nmore"}}),
        );
        assert_eq!(lost.activity, Activity::Disconnected);
        assert_eq!(lost.details.as_deref(), Some("tunnel dropped"));
        assert_eq!(
            status(json!({"last_task_error": {"code": "boom", "message": "x"}})).activity,
            Activity::Failed
        );
        assert_eq!(
            status(json!({"current_task_status": "failed"})).activity,
            Activity::Failed
        );
        assert_eq!(
            status(json!({"current_task_status": "completed"})).activity,
            Activity::Done
        );
        let other = status(json!({"current_task_status": "cancelled"}));
        assert_eq!(other.activity, Activity::Other);
        assert_eq!(other.other.as_deref(), Some("cancelled"));
        assert_eq!(status(json!({})).activity, Activity::Idle);
    }

    #[test]
    fn labels_follow_the_official_chains() {
        let child = |extra| Child::from_json(&row("a", "r", extra)).unwrap();
        assert_eq!(child(json!({"task_summary": "Run it"})).label(), "Run it");
        assert_eq!(
            child(json!({"session_name": null, "title": "tests:replay:x"})).label(),
            "replay:x"
        );
        assert_eq!(
            child(json!({"labels": {"omnigent.wrapper": "codex-native-ui-subagent"}, "tool": "explorer", "task_summary": "t"})).label(),
            "explorer"
        );
        assert_eq!(
            child(json!({"task_summary": "  "})).pill_label().as_deref(),
            Some("a")
        );
        assert_eq!(
            child(json!({"session_name": null, "title": null})).pill_label(),
            None
        );
    }

    #[test]
    fn partial_updates_keep_the_fields_they_leave_out() {
        let mut tree = Tree::new("r");
        tree.loaded(&[row(
            "a",
            "r",
            json!({"last_message_preview": "hello", "busy": true}),
        )]);
        assert!(tree.updated(
            "a",
            "r",
            &json!({"busy": false, "current_task_status": "completed"})
        ));
        let a = tree.find("a").unwrap();
        assert_eq!(a.last_message_preview.as_deref(), Some("hello"));
        assert_eq!(a.status().activity, Activity::Done);
        assert!(!tree.updated("a", "r", &json!({"busy": false})));
    }

    #[test]
    fn an_update_for_an_unknown_child_of_a_known_parent_adds_it() {
        let mut tree = Tree::new("r");
        tree.loaded(&[]);
        assert!(tree.updated("b", "r", &json!({"title": "b:b", "busy": true})));
        assert!(!tree.updated("c", "elsewhere", &json!({"busy": true})));
        assert_eq!(tree.children().len(), 1);
        assert_eq!(tree.find("b").unwrap().status().activity, Activity::Working);
    }

    #[test]
    fn rows_nest_under_their_own_parents() {
        let mut tree = Tree::new("r");
        tree.loaded(&[
            row("lint", "r", json!({})),
            row("tests", "r", json!({})),
            row("replay", "tests", json!({})),
            row("deep", "replay", json!({})),
            row("deeper", "deep", json!({})),
        ]);
        let rows: Vec<_> = tree
            .rows()
            .iter()
            .map(|row| (row.child.id.as_str(), row.depth, row.parent))
            .collect();
        assert_eq!(
            rows,
            [
                ("lint", 1, false),
                ("tests", 1, true),
                ("replay", 2, true),
                ("deep", 3, false),
            ]
        );
    }

    #[test]
    fn the_pill_counts_direct_children_that_are_not_settled() {
        let mut tree = Tree::new("r");
        tree.loaded(&[
            row("done", "r", json!({"current_task_status": "completed"})),
            row("busy", "r", json!({"busy": true})),
            row("asks", "r", json!({"pending_elicitations_count": 2})),
            row(
                "lost",
                "r",
                json!({"last_task_error": {"code": "runner_process_crash", "message": ""}}),
            ),
            row("grand", "busy", json!({"busy": true})),
        ]);
        let pill = Pill::of(&tree, "r");
        let ids: Vec<_> = pill.rows.iter().map(|row| row.id.as_str()).collect();
        assert_eq!(ids, ["busy", "asks", "lost"]);
        assert_eq!(pill.tone(), Tone::Warning);
        assert_eq!(
            pill.tally(),
            Tally {
                active: 1,
                awaiting: 1,
                disconnected: 1,
                failed: 0
            }
        );
        assert!(Pill::of(&tree, "done").is_empty());
    }
}
