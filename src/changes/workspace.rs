//! Changes beyond the working copy, read through the session's workspace
//! API: all branch changes since the branch point, and one commit of the
//! branch (`ChangesReview.tsx`, `ChangesReviewCommits.tsx`,
//! `workingCopyComparison.ts`, `branchCommits.ts` at v0.24.0).

use serde_json::{Value, json};

use super::model::{ChangedFile, Status};

pub const CAPABILITIES: &str = "GetCapabilities";
pub const RESOLVE_BASE: &str = "ResolveWorkingCopyBase";
pub const LIST_CHANGES: &str = "ListWorkingCopyChanges";
pub const LIST_COMMITS: &str = "ListBranchCommits";
pub const READ_FILE: &str = "ReadFile";
pub const READ_BASE_FILE: &str = "ReadBaseFile";

/// The most commits a listing holds (`MAXIMUM_BRANCH_COMMITS`,
/// `branchCommits.ts:22`).
pub const MAXIMUM_COMMITS: usize = 200;

/// Git's empty tree, the base of a commit with no parent
/// (`customComparison.ts:14-29`).
const EMPTY_TREE_SHA1: &str = "4b825dc642cb6eb9a060e54bf8d69288fbee4904";
const EMPTY_TREE_SHA256: &str = "6ef19b41225c5369f1c104d45d8d85efa9b057b53b14b4b9b939dd74decc5321";

/// What the session's host can compare, from its `GetCapabilities`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Support {
    /// All branch changes since the branch point.
    pub branch_point: bool,
    /// The branch's commits, each reviewed on its own.
    pub commits: bool,
}

impl Support {
    /// What `capabilities` (method names and features) allow
    /// (`viaWorkspaceApi`, `workspaceApi.ts:466-522`, `840-846`, `947-971`).
    pub fn of(capabilities: &Value) -> Self {
        let listed: Vec<&str> = capabilities
            .get("capabilities")
            .and_then(Value::as_array)
            .map(|names| names.iter().filter_map(Value::as_str).collect())
            .unwrap_or_default();
        let has = |name: &str| listed.contains(&name);
        let compares = has("ResolveWorkingCopyBase") && has(LIST_CHANGES) && has(READ_BASE_FILE);
        Self {
            branch_point: compares && has(READ_FILE),
            commits: compares
                && has("revision_comparison")
                && has(LIST_COMMITS)
                && has("branch_commits"),
        }
    }

    pub fn any(self) -> bool {
        self.branch_point || self.commits
    }
}

/// One commit of the session's branch (`BranchCommit`,
/// `workspace.proto:889-906`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Commit {
    /// The full object name.
    pub object: String,
    pub subject: String,
    pub author: String,
    /// When it was authored, in seconds since the epoch.
    pub time: Option<i64>,
    /// The commit has no parent.
    pub root: bool,
}

impl Commit {
    /// The first seven characters of the object name.
    pub fn short(&self) -> &str {
        &self.object[..self.object.len().min(7)]
    }

    /// The subject, or the short name when it has none.
    pub fn title(&self) -> &str {
        if self.subject.trim().is_empty() {
            self.short()
        } else {
            &self.subject
        }
    }

    /// The comparison that shows what the commit changed: its parent (or the
    /// empty tree) to it (`commitComparisons.ts`).
    pub fn comparison(&self) -> Value {
        let base = if self.root {
            if self.object.len() == 64 {
                EMPTY_TREE_SHA256.to_owned()
            } else {
                EMPTY_TREE_SHA1.to_owned()
            }
        } else {
            format!("{}~1", self.object)
        };
        json!({
            "kind": "COMPARISON_KIND_REVISIONS",
            "baseRevision": base,
            "headRevision": self.object,
        })
    }
}

/// What the Changes view compares.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Scope {
    /// The working copy against `HEAD`, through the REST API.
    #[default]
    Uncommitted,
    /// The working copy against where the branch left the default branch.
    BranchPoint,
    /// One commit against its parent.
    Commit(Commit),
}

impl Scope {
    pub fn comparison(&self) -> Option<Value> {
        match self {
            Self::Uncommitted => None,
            Self::BranchPoint => Some(json!({"kind": "COMPARISON_KIND_BRANCH_POINT"})),
            Self::Commit(commit) => Some(commit.comparison()),
        }
    }
}

/// Why the host could not make a comparison (`ComparisonProblem`,
/// `workspace.proto:631-652`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Unavailable {
    pub problem: String,
    pub reference: String,
    pub shallow: bool,
}

/// The two sides a listing compares (`WorkingCopyBase`,
/// `workspace.proto:679-698`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Base {
    pub base: String,
    pub head: String,
    /// The branch the base is on, as `origin/main`.
    pub reference: String,
    pub unavailable: Option<Unavailable>,
}

impl Base {
    pub fn from_json(body: Option<&Value>) -> Self {
        let Some(body) = body else {
            return Self::default();
        };
        let text = |value: &Value, key: &str| {
            value
                .get(key)
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_owned()
        };
        let display = text(body, "baseDisplay");
        Self {
            base: text(body, "base"),
            head: text(body, "head"),
            reference: if display.is_empty() {
                text(body, "reference")
            } else {
                display
            },
            unavailable: body.get("unavailable").map(|unavailable| Unavailable {
                problem: text(unavailable, "problem"),
                reference: text(unavailable, "reference"),
                shallow: unavailable.get("shallow").and_then(Value::as_bool) == Some(true),
            }),
        }
    }
}

/// Why one file of a listing cannot be compared as text.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refusal {
    Binary,
    /// A Git filter (such as LFS) or a missing object.
    Filtered,
    Submodule,
}

/// One file of a listing, with what reading its two sides needs.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    pub file: ChangedFile,
    /// The file's object at the base; `None` when the change added it.
    pub base_object: Option<String>,
    /// The file's object at a commit head; `None` for the working copy or
    /// a deleted file.
    pub head_object: Option<String>,
    pub refusal: Option<Refusal>,
}

/// A listing of `ListWorkingCopyChanges` (`workspace.proto:743-806`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Listing {
    pub base: Base,
    pub entries: Vec<Entry>,
}

fn number(value: Option<&Value>) -> Option<u64> {
    value.and_then(|value| match value {
        Value::String(text) => text.parse().ok(),
        other => other.as_u64(),
    })
}

impl Listing {
    pub fn from_json(body: &Value) -> Self {
        let base = Base::from_json(body.get("base"));
        let mut entries: Vec<Entry> = body
            .get("files")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(entry)
            .collect();
        entries.sort_by(|a, b| a.file.path.cmp(&b.file.path));
        Self { base, entries }
    }

    pub fn files(&self) -> Vec<ChangedFile> {
        self.entries
            .iter()
            .map(|entry| entry.file.clone())
            .collect()
    }

    pub fn entry(&self, path: &str) -> Option<&Entry> {
        self.entries.iter().find(|entry| entry.file.path == path)
    }
}

fn entry(file: &Value) -> Option<Entry> {
    let path = file.get("path")?.as_str()?.to_owned();
    let text = |key: &str| file.get(key).and_then(Value::as_str).unwrap_or_default();
    let status = match text("status") {
        "CHANGE_STATUS_ADDED" => Status::Added,
        "CHANGE_STATUS_DELETED" => Status::Deleted,
        _ => Status::Modified,
    };
    let committed = file.get("committed");
    let head_object = committed
        .and_then(|committed| committed.get("object"))
        .and_then(Value::as_str)
        .filter(|object| !object.is_empty())
        .map(str::to_owned);
    let bytes = match status {
        Status::Deleted => None,
        _ => number(committed.and_then(|committed| committed.get("size")))
            .or_else(|| number(file.pointer("/working/size")))
            .or(file.get("working").is_some().then_some(0)),
    };
    let modified =
        number(file.pointer("/working/modifiedUnixNanos")).map(|nanos| (nanos / 1_000_000) as i64);
    let refusal =
        if !text("problem").is_empty() && text("problem") != "CHANGED_FILE_PROBLEM_UNSPECIFIED" {
            Some(Refusal::Filtered)
        } else if [text("baseKind"), text("workingKind")].contains(&"GIT_ENTRY_KIND_SUBMODULE") {
            Some(Refusal::Submodule)
        } else if file.get("binary").and_then(Value::as_bool) == Some(true) {
            Some(Refusal::Binary)
        } else {
            None
        };
    Some(Entry {
        file: ChangedFile {
            path,
            status,
            bytes,
            added: number(file.get("linesAdded")),
            removed: number(file.get("linesRemoved")),
            modified,
            repository: None,
        },
        base_object: Some(text("baseObject").to_owned()).filter(|object| !object.is_empty()),
        head_object,
        refusal,
    })
}

/// A listing of `ListBranchCommits` (`workspace.proto:870-914`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Commits {
    pub base: Base,
    /// Newest first.
    pub commits: Vec<Commit>,
    /// The branch has more commits than the listing holds.
    pub truncated: bool,
}

impl Commits {
    /// The commits of an answer, leaving out any whose object name is not a
    /// full one (`branchCommits.ts:61-72`).
    pub fn from_json(body: &Value) -> Self {
        let commits = body
            .get("commits")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(|commit| {
                let object = commit.get("object")?.as_str()?;
                if !matches!(object.len(), 40 | 64)
                    || !object.bytes().all(|byte| byte.is_ascii_hexdigit())
                {
                    return None;
                }
                let text = |key: &str| {
                    commit
                        .get(key)
                        .and_then(Value::as_str)
                        .unwrap_or_default()
                        .to_owned()
                };
                Some(Commit {
                    object: object.to_owned(),
                    subject: text("subject"),
                    author: text("authorName"),
                    time: number(commit.get("authorTimeUnix"))
                        .map(|time| time as i64)
                        .filter(|time| *time > 0),
                    root: commit.get("root").and_then(Value::as_bool) == Some(true),
                })
            })
            .take(MAXIMUM_COMMITS)
            .collect();
        Self {
            base: Base::from_json(body.get("base")),
            commits,
            truncated: body.get("truncated").and_then(Value::as_bool) == Some(true),
        }
    }
}

/// How long ago `time` was, as the commit list shows it: `now`, `5m`, `3h`,
/// `2d`, `1w`, `4mo`, `1y` (`relativeTime.ts`).
pub fn ago(time: i64, now: i64) -> String {
    let seconds = (now - time).max(0);
    let minutes = seconds / 60;
    let hours = minutes / 60;
    let days = hours / 24;
    if minutes < 1 {
        rust_i18n::t!("changes.ago_now").to_string()
    } else if hours < 1 {
        rust_i18n::t!("changes.ago_minutes", count = minutes).to_string()
    } else if days < 1 {
        rust_i18n::t!("changes.ago_hours", count = hours).to_string()
    } else if days < 7 {
        rust_i18n::t!("changes.ago_days", count = days).to_string()
    } else if days < 30 {
        rust_i18n::t!("changes.ago_weeks", count = days / 7).to_string()
    } else if days < 365 {
        rust_i18n::t!("changes.ago_months", count = days / 30).to_string()
    } else {
        rust_i18n::t!("changes.ago_years", count = days / 365).to_string()
    }
}

/// What a comparison problem tells the viewer
/// (`comparisonProblemMessage`, `workingCopyComparison.ts:603-648`).
pub fn problem_message(unavailable: &Unavailable) -> String {
    let reference = if unavailable.reference.is_empty() {
        rust_i18n::t!("changes.default_branch").to_string()
    } else {
        unavailable.reference.clone()
    };
    match unavailable.problem.as_str() {
        "COMPARISON_PROBLEM_NOT_A_REPOSITORY" => rust_i18n::t!("changes.problem_not_git"),
        "COMPARISON_PROBLEM_NO_COMMITS" => rust_i18n::t!("changes.problem_no_commits"),
        "COMPARISON_PROBLEM_NO_DEFAULT_BRANCH" => {
            rust_i18n::t!("changes.problem_no_default_branch")
        }
        "COMPARISON_PROBLEM_NO_BRANCH_POINT" | "COMPARISON_PROBLEM_NO_COMMON_HISTORY"
            if unavailable.shallow =>
        {
            rust_i18n::t!(
                "changes.problem_no_branch_point_shallow",
                reference = reference
            )
        }
        "COMPARISON_PROBLEM_NO_BRANCH_POINT" | "COMPARISON_PROBLEM_NO_COMMON_HISTORY" => {
            rust_i18n::t!("changes.problem_no_branch_point", reference = reference)
        }
        "COMPARISON_PROBLEM_MULTIPLE_REPOSITORIES" => {
            rust_i18n::t!("changes.problem_multiple_repositories")
        }
        "COMPARISON_PROBLEM_PARTIAL_CLONE_NEEDS_NEWER_GIT" => {
            rust_i18n::t!("changes.problem_partial_clone")
        }
        "COMPARISON_PROBLEM_TIMEOUT" => rust_i18n::t!("changes.problem_timeout"),
        "COMPARISON_PROBLEM_MISSING_OBJECT" => rust_i18n::t!("changes.problem_missing_object"),
        "COMPARISON_PROBLEM_TOO_MANY_FILES" => rust_i18n::t!("changes.problem_too_many_files"),
        "COMPARISON_PROBLEM_LISTING_TOO_LARGE" => {
            rust_i18n::t!("changes.problem_listing_too_large")
        }
        "COMPARISON_PROBLEM_GIT_UNAVAILABLE" => rust_i18n::t!("changes.problem_git_unavailable"),
        _ => rust_i18n::t!("changes.problem_other"),
    }
    .to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn support_needs_every_method_and_feature_it_uses() {
        let all = json!({"capabilities": [
            "ReadFile", "ResolveWorkingCopyBase", "revision_comparison", "ListWorkingCopyChanges",
            "ReadBaseFile", "ListBranchCommits", "branch_commits"
        ]});
        assert_eq!(
            Support::of(&all),
            Support {
                branch_point: true,
                commits: true
            }
        );
        let no_commits = json!({"capabilities": [
            "ReadFile", "ResolveWorkingCopyBase", "ListWorkingCopyChanges", "ReadBaseFile"
        ]});
        assert_eq!(
            Support::of(&no_commits),
            Support {
                branch_point: true,
                commits: false
            }
        );
        assert!(!Support::of(&json!({"capabilities": ["ReadFile"]})).any());
        assert!(!Support::of(&json!({})).any());
    }

    #[test]
    fn a_listing_reads_statuses_sizes_and_objects() {
        let listing = Listing::from_json(&json!({
            "base": {"kind": "COMPARISON_KIND_REVISIONS", "head": "c6", "base": "cc", "reference": "c6~1"},
            "files": [
                {"path": "src/app.py", "status": "CHANGE_STATUS_MODIFIED", "baseObject": "2b",
                 "linesAdded": "3", "linesRemoved": "0", "committed": {"object": "ba", "size": "65"}},
                {"path": "NOTES.md", "status": "CHANGE_STATUS_ADDED", "working": {"size": "6", "modifiedUnixNanos": "1797383298533216804"}},
                {"path": "logo.png", "status": "CHANGE_STATUS_MODIFIED", "binary": true, "baseObject": "aa", "working": {}},
                {"path": "old.md", "status": "CHANGE_STATUS_DELETED", "baseObject": "dd", "linesRemoved": "2"}
            ]
        }));
        let paths: Vec<_> = listing.files().into_iter().map(|file| file.path).collect();
        assert_eq!(paths, ["NOTES.md", "logo.png", "old.md", "src/app.py"]);
        let app = listing.entry("src/app.py").unwrap();
        assert_eq!(app.file.bytes, Some(65));
        assert_eq!((app.file.added, app.file.removed), (Some(3), Some(0)));
        assert_eq!(app.head_object.as_deref(), Some("ba"));
        let notes = listing.entry("NOTES.md").unwrap();
        assert_eq!(notes.file.status, Status::Added);
        assert_eq!(notes.base_object, None);
        assert_eq!(notes.file.modified, Some(1797383298533));
        assert_eq!(
            listing.entry("logo.png").unwrap().refusal,
            Some(Refusal::Binary)
        );
        assert_eq!(listing.entry("old.md").unwrap().file.bytes, None);
    }

    #[test]
    fn commits_keep_full_names_and_say_when_cut() {
        let commits = Commits::from_json(&json!({
            "base": {"baseDisplay": "origin/main"},
            "commits": [
                {"object": "b1da9e0b40690e7bfd2be816d13f12c92b4d6d71", "subject": "Test it", "authorName": "Dev", "authorTimeUnix": "1797383298"},
                {"object": "abc", "subject": "short name"},
                {"object": "c650e1741850ccd3b057e89f9e58853a721d6d4e", "subject": "", "root": true}
            ],
            "truncated": true
        }));
        assert_eq!(commits.commits.len(), 2);
        assert!(commits.truncated);
        assert_eq!(commits.base.reference, "origin/main");
        assert_eq!(commits.commits[0].time, Some(1797383298));
        assert_eq!(commits.commits[1].title(), "c650e17");
        assert_eq!(
            commits.commits[0].comparison()["baseRevision"],
            "b1da9e0b40690e7bfd2be816d13f12c92b4d6d71~1"
        );
        assert_eq!(
            commits.commits[1].comparison()["baseRevision"],
            EMPTY_TREE_SHA1
        );
    }

    #[test]
    fn an_unavailable_base_keeps_its_reason() {
        let base = Base::from_json(Some(
            &json!({"unavailable": {"problem": "COMPARISON_PROBLEM_NOT_A_REPOSITORY"}}),
        ));
        assert_eq!(
            base.unavailable.map(|unavailable| unavailable.problem),
            Some("COMPARISON_PROBLEM_NOT_A_REPOSITORY".to_owned())
        );
    }
}
