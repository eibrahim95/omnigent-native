//! The session's working-copy changes as the server lists them, and what
//! the Changes view shows for one file.

use std::cmp::Ordering;
use std::time::Duration;

use super::workspace::{Commits, Listing, Scope, Support};

use serde_json::Value;
use similar::TextDiff;

/// The environment whose changes the view lists: the session's primary
/// one, the only one v0.24.0 lists (`WorkspacePanel.tsx` `default`).
pub const ENVIRONMENT: &str = "default";

/// How long the view waits for a burst of change signals to end before it
/// reads the list again (`WORKSPACE_INVALIDATION_DEBOUNCE_MS`,
/// `chatStore.ts:2203`).
pub const DEBOUNCE: Duration = Duration::from_millis(750);

/// The most bytes either side of a file may hold to be compared.
pub const SIDE_LIMIT: usize = 1 << 20;

/// The most bytes of a diff answer the view reads: both sides at their
/// limit, escaped as JSON.
pub const ANSWER_LIMIT: u64 = 6 << 20;

/// How long working out one file's line diff may take.
pub const DIFF_TIMEOUT: Duration = Duration::from_secs(1);

/// The unchanged lines kept around each change (`MonacoDiffViewer.tsx`
/// `hideUnchangedRegions.contextLineCount`).
pub const CONTEXT_LINES: usize = 3;

/// A file's change against `HEAD`, or against the session's first write
/// outside Git (`filesystem_registry.py:512-555`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Status {
    Added,
    Modified,
    Deleted,
}

/// One changed file of `GET …/environments/{env}/changes`
/// (`resource_routes.py:1368-1388`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ChangedFile {
    pub path: String,
    pub status: Status,
    /// The file's size now; `None` once deleted.
    pub bytes: Option<u64>,
    /// The lines added and removed; `None` when the server has no count
    /// (a binary or untracked file, or any file outside Git).
    pub added: Option<u64>,
    pub removed: Option<u64>,
    /// When the file last changed, in milliseconds since the epoch.
    pub modified: Option<i64>,
    /// The repository folder the file is in, in a workspace of several
    /// repositories (`filesystem_registry.py:1752-1757`).
    pub repository: Option<String>,
}

impl ChangedFile {
    pub fn from_json(entry: &Value) -> Option<Self> {
        let path = entry.get("path")?.as_str()?.to_owned();
        let status = match entry.get("status")?.as_str()? {
            "created" => Status::Added,
            "deleted" => Status::Deleted,
            _ => Status::Modified,
        };
        Some(Self {
            path,
            status,
            bytes: entry.get("bytes").and_then(Value::as_u64),
            added: entry.get("lines_added").and_then(Value::as_u64),
            removed: entry.get("lines_removed").and_then(Value::as_u64),
            modified: entry
                .get("modified_at")
                .and_then(Value::as_f64)
                .map(|seconds| (seconds * 1000.) as i64),
            repository: entry
                .get("repository_root")
                .and_then(Value::as_str)
                .filter(|root| !root.is_empty())
                .map(str::to_owned),
        })
    }

    /// The last segment of the path.
    pub fn name(&self) -> &str {
        self.path
            .rsplit_once('/')
            .map_or(&self.path, |(_, name)| name)
    }

    /// The folders before the name, empty at the root.
    pub fn dir(&self) -> &str {
        self.path.rsplit_once('/').map_or("", |(dir, _)| dir)
    }

    /// The folders before the name inside the file's repository, as a
    /// grouped list shows them (`FlatFileList.tsx:111-116`).
    pub fn dir_in_repository(&self) -> &str {
        let path = self
            .repository
            .as_deref()
            .and_then(|root| self.path.strip_prefix(root)?.strip_prefix('/'))
            .unwrap_or(&self.path);
        path.rsplit_once('/').map_or("", |(dir, _)| dir)
    }

    /// Whether any segment of the path starts with a dot
    /// (`FlatFileList.tsx:319-325`).
    pub fn hidden(&self) -> bool {
        self.path.split('/').any(|segment| segment.starts_with('.'))
    }

    /// Whether the name or path holds `query`, ignoring case.
    pub fn matches(&self, query: &str) -> bool {
        let query = query.trim().to_lowercase();
        query.is_empty() || self.path.to_lowercase().contains(&query)
    }

    /// The name's extension, lower-cased; empty when it has none.
    pub fn extension(&self) -> String {
        self.name()
            .rsplit_once('.')
            .map(|(_, extension)| extension.to_lowercase())
            .unwrap_or_default()
    }

    /// Whether the file is too big to compare, by the size the list gives.
    pub fn too_large(&self) -> bool {
        self.bytes.is_some_and(|bytes| bytes > SIDE_LIMIT as u64)
    }
}

/// The changed files of a list answer, by path (`compareChangedFiles`
/// `alpha`, `FlatFileList.tsx:46-74`).
pub fn changed_files(data: &[Value]) -> Vec<ChangedFile> {
    let mut files: Vec<ChangedFile> = data.iter().filter_map(ChangedFile::from_json).collect();
    files.sort_by(|a, b| a.path.cmp(&b.path));
    files
}

/// The files of a list in a workspace of several repositories, by
/// repository: named ones by name, then the files outside any under `""`
/// (`groupChangedFiles`, `FlatFileList.tsx:76-87`). `None` when no file
/// names a repository, and the list is flat.
pub fn groups<'a>(files: &[&'a ChangedFile]) -> Option<Vec<(String, Vec<&'a ChangedFile>)>> {
    if !files.iter().any(|file| file.repository.is_some()) {
        return None;
    }
    let mut groups: Vec<(String, Vec<&'a ChangedFile>)> = Vec::new();
    for file in files {
        let root = file.repository.clone().unwrap_or_default();
        match groups.iter_mut().find(|(known, _)| *known == root) {
            Some((_, members)) => members.push(file),
            None => groups.push((root, vec![file])),
        }
    }
    groups.sort_by(|(a, _), (b, _)| group_order(a, b));
    Some(groups)
}

fn group_order(a: &str, b: &str) -> Ordering {
    match (a.is_empty(), b.is_empty()) {
        (true, false) => Ordering::Greater,
        (false, true) => Ordering::Less,
        _ => a.cmp(b),
    }
}

/// How the list orders its files (`changedSortOptions.ts:13-22`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Sort {
    #[default]
    Filename,
    LastEdited,
    Size,
    Type,
}

impl Sort {
    pub const ALL: [Sort; 4] = [Sort::Filename, Sort::LastEdited, Sort::Size, Sort::Type];
}

/// Orders `files` by `sort`, ties by path (`compareChangedFiles`,
/// `FlatFileList.tsx:46-74`): the newest and the largest first, an
/// unknown time or size last, a type by its extension.
pub fn sort(files: &mut [&ChangedFile], sort: Sort) {
    fn newest_first<T: Ord>(a: Option<T>, b: Option<T>) -> Ordering {
        match (a, b) {
            (Some(a), Some(b)) => b.cmp(&a),
            (Some(_), None) => Ordering::Less,
            (None, Some(_)) => Ordering::Greater,
            (None, None) => Ordering::Equal,
        }
    }
    files.sort_by(|a, b| {
        match sort {
            Sort::Filename => Ordering::Equal,
            Sort::LastEdited => newest_first(a.modified, b.modified),
            Sort::Size => newest_first(a.bytes, b.bytes),
            Sort::Type => a.extension().cmp(&b.extension()),
        }
        .then_with(|| a.path.cmp(&b.path))
    });
}

/// A size as the list shows it: `985 B`, `1.2 KB`, `463 KB`, `2.2 MB`
/// (`formatBytes`, `fileStatusUtils.ts:63-75`).
pub fn format_bytes(bytes: u64) -> String {
    const UNITS: [&str; 4] = ["B", "KB", "MB", "GB"];
    if bytes < 1024 {
        return format!("{bytes} B");
    }
    let mut size = bytes as f64;
    let mut unit = 0;
    while size >= 1024. && unit < UNITS.len() - 1 {
        size /= 1024.;
        unit += 1;
    }
    if size < 10. {
        format!("{size:.1} {}", UNITS[unit])
    } else {
        format!("{size:.0} {}", UNITS[unit])
    }
}

/// `GET …/environments/{env}/diff/{path}` (`resource_routes.py:1390-1487`):
/// the file at `HEAD` (or before the session first wrote it) and now.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FileDiff {
    pub before: Option<String>,
    pub after: Option<String>,
    /// The server could not say what the file held before.
    pub baseline_unknown: bool,
}

impl FileDiff {
    pub fn from_json(body: &Value) -> Self {
        let text = |key: &str| body.get(key).and_then(Value::as_str).map(str::to_owned);
        Self {
            before: text("before"),
            after: text("after"),
            baseline_unknown: body.get("baseline_state").and_then(Value::as_str) == Some("unknown"),
        }
    }
}

/// What the view shows for a selected file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Review {
    /// A unified patch of the change, with [`CONTEXT_LINES`] around each
    /// hunk.
    Text(String),
    Binary,
    TooLarge,
    /// The server could not give the file's earlier content.
    Unavailable,
}

/// The review of `path` from its diff answer: a summary instead of a diff
/// for a binary or oversized file, else the line diff.
pub fn review(path: &str, diff: &FileDiff) -> Review {
    if diff.baseline_unknown {
        return Review::Unavailable;
    }
    let sides = [diff.before.as_deref(), diff.after.as_deref()];
    if binary_path(path) || sides.iter().flatten().any(|side| binary_text(side)) {
        return Review::Binary;
    }
    if sides.iter().flatten().any(|side| side.len() > SIDE_LIMIT) {
        return Review::TooLarge;
    }
    Review::Text(patch(path, diff.before.as_deref(), diff.after.as_deref()))
}

/// Whether text decoded from a file's bytes shows them to be binary: a NUL,
/// or a byte the server could not decode as UTF-8 (`errors="replace"`).
fn binary_text(text: &str) -> bool {
    text.contains('\0') || text.contains('\u{FFFD}')
}

/// Whether the path names a kind of file that is never text
/// (`BINARY_EXTENSIONS`, `codeViewerHelpers.ts:190-229`).
fn binary_path(path: &str) -> bool {
    const BINARY: &[&str] = &[
        "png", "jpg", "jpeg", "gif", "webp", "bmp", "ico", "icns", "tiff", "pdf", "zip", "gz",
        "tgz", "bz2", "xz", "7z", "rar", "tar", "jar", "war", "exe", "dll", "so", "dylib", "a",
        "o", "obj", "class", "wasm", "bin", "dat", "db", "sqlite", "sqlite3", "mp3", "mp4", "mov",
        "avi", "mkv", "wav", "flac", "ogg", "webm", "woff", "woff2", "ttf", "otf", "eot", "psd",
        "xls", "xlsx", "doc", "docx", "ppt", "pptx", "glb", "gltf", "stl", "parquet", "pyc",
    ];
    let name = path.rsplit('/').next().unwrap_or(path);
    name.rsplit_once('.')
        .is_some_and(|(_, ext)| BINARY.contains(&ext.to_ascii_lowercase().as_str()))
}

/// The unified patch from `before` to `after`, `None` being the absent
/// side of an added or deleted file.
pub fn patch(path: &str, before: Option<&str>, after: Option<&str>) -> String {
    let old = before.unwrap_or_default();
    let new = after.unwrap_or_default();
    let diff = TextDiff::configure()
        .timeout(DIFF_TIMEOUT)
        .diff_lines(old, new);
    let from = if before.is_some() {
        format!("a/{path}")
    } else {
        "/dev/null".to_owned()
    };
    let to = if after.is_some() {
        format!("b/{path}")
    } else {
        "/dev/null".to_owned()
    };
    let hunks = diff
        .unified_diff()
        .context_radius(CONTEXT_LINES)
        .header(&from, &to)
        .to_string();
    format!("diff --git a/{path} b/{path}\n{hunks}")
}

/// How the list read last went.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ListLoad {
    Loading,
    Loaded,
    /// The session's machine cannot answer (`503 runner_unavailable`).
    Offline,
    /// The server could not be reached or refused, with its message.
    Failed(String),
    /// The host could not make the comparison, with its reason.
    Unavailable(String),
}

/// A file open in Changes, while its diff is read and once it is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Opened {
    Loading,
    Failed(String),
    Review(Review),
}

/// The Changes tab's state on a session's page.
#[derive(Debug)]
pub struct Changes {
    /// The last list the server gave, kept through a failed read.
    pub files: Option<Vec<ChangedFile>>,
    pub load: ListLoad,
    /// Whether the workspace is a Git repository, once known.
    pub git: Option<bool>,
    /// The path open, and its review.
    pub open: Option<(String, Opened)>,
    pub show_hidden: bool,
    pub sort: Sort,
    /// The repositories whose group the list folds, by folder (`""` for
    /// the files outside any).
    pub collapsed: std::collections::HashSet<String>,
    /// What the session's host can compare beyond the working copy; `None`
    /// until known, and while it is the list shows uncommitted changes.
    pub support: Option<Support>,
    pub scope: Scope,
    pub section: Section,
    /// The workspace API's listing behind `files`, for a scope other than
    /// uncommitted changes.
    pub listing: Option<Listing>,
    pub commits: CommitsLoad,
    /// The branch the branch point is on, as the host resolved it.
    pub reference: Option<String>,
}

/// The Changes view's two sections (`FoldingSectionTabs`,
/// `ChangesReview.tsx:251-265`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Section {
    Commits,
    #[default]
    Changes,
}

/// How the branch's commit list read last went.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum CommitsLoad {
    #[default]
    Idle,
    Loading,
    Listed(Commits),
    /// The list could not be read, with the reason.
    Unavailable(String),
}

impl Default for Changes {
    fn default() -> Self {
        Self {
            files: None,
            load: ListLoad::Loading,
            git: None,
            open: None,
            show_hidden: false,
            sort: Sort::default(),
            collapsed: std::collections::HashSet::new(),
            support: None,
            scope: Scope::default(),
            section: Section::default(),
            listing: None,
            commits: CommitsLoad::default(),
            reference: None,
        }
    }
}

impl Changes {
    /// The files the list shows for `query`, in its order.
    pub fn visible(&self, query: &str) -> Vec<&ChangedFile> {
        let query = query.trim();
        let mut files: Vec<&ChangedFile> = self
            .files
            .iter()
            .flatten()
            .filter(|file| self.show_hidden || !file.hidden())
            .filter(|file| file.matches(query))
            .collect();
        sort(&mut files, self.sort);
        if files.iter().any(|file| file.repository.is_some()) {
            files.sort_by(|a, b| {
                group_order(
                    a.repository.as_deref().unwrap_or_default(),
                    b.repository.as_deref().unwrap_or_default(),
                )
            });
        }
        files
    }

    /// How many files matching `query` the list hides for their dotted
    /// folders.
    pub fn hidden(&self, query: &str) -> usize {
        let query = query.trim();
        if self.show_hidden {
            return 0;
        }
        self.files
            .iter()
            .flatten()
            .filter(|file| file.hidden() && file.matches(query))
            .count()
    }

    /// The open file, where it stands among the files shown (from 1), how
    /// many are shown, and the paths before and after it.
    pub fn place(&self, query: &str) -> Option<Place<'_>> {
        let (path, _) = self.open.as_ref()?;
        let file = self
            .files
            .iter()
            .flatten()
            .find(|file| &file.path == path)?;
        let shown = self.visible(query);
        let at = shown.iter().position(|shown| shown.path == *path);
        let before = at
            .and_then(|at| at.checked_sub(1))
            .map(|at| shown[at].path.clone());
        let after = at
            .and_then(|at| shown.get(at + 1))
            .map(|file| file.path.clone());
        Some(Place {
            file,
            index: at.map_or(0, |at| at + 1),
            count: shown.len(),
            before,
            after,
        })
    }

    /// Takes a new list. The open file closes when it left the list;
    /// otherwise its diff is read again, which says so.
    pub fn listed(&mut self, files: Vec<ChangedFile>) -> bool {
        let reread = match &self.open {
            Some((path, _)) if files.iter().any(|file| &file.path == path) => true,
            Some(_) => {
                self.open = None;
                false
            }
            None => false,
        };
        self.files = Some(files);
        self.load = ListLoad::Loaded;
        reread
    }

    /// Changes what the list compares: the list is read again, and the
    /// open file closes.
    pub fn compare(&mut self, scope: Scope) {
        self.scope = scope;
        self.section = Section::Changes;
        self.files = None;
        self.listing = None;
        self.open = None;
        self.load = ListLoad::Loading;
    }
}

/// Where the open file stands in the list.
pub struct Place<'a> {
    pub file: &'a ChangedFile,
    pub index: usize,
    pub count: usize,
    pub before: Option<String>,
    pub after: Option<String>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_list_reads_paths_statuses_and_counts_sorted_by_path() {
        let files = changed_files(&[
            json!({"path": "src/b.rs", "status": "modified", "bytes": 78, "lines_added": 3, "lines_removed": 0}),
            json!({"path": "a.md", "status": "deleted", "bytes": null, "lines_added": 0, "lines_removed": 31}),
            json!({"path": "src/new.rs", "status": "created", "bytes": 418}),
        ]);
        let paths: Vec<_> = files.iter().map(|file| file.path.as_str()).collect();
        assert_eq!(paths, ["a.md", "src/b.rs", "src/new.rs"]);
        assert_eq!(files[0].status, Status::Deleted);
        assert_eq!(files[1].added, Some(3));
        assert_eq!(files[2].added, None, "an unknown count is not zero");
        assert_eq!((files[1].name(), files[1].dir()), ("b.rs", "src"));
        assert_eq!((files[0].name(), files[0].dir()), ("a.md", ""));
    }

    #[test]
    fn sizes_read_as_the_official_list_shows_them() {
        assert_eq!(format_bytes(914), "914 B");
        assert_eq!(format_bytes(1229), "1.2 KB");
        assert_eq!(format_bytes(474_000), "463 KB");
        assert_eq!(format_bytes(2_411_692), "2.3 MB");
    }

    #[test]
    fn hidden_paths_have_a_dotted_segment() {
        let file = |path: &str| ChangedFile {
            path: path.to_owned(),
            status: Status::Modified,
            bytes: None,
            added: None,
            removed: None,
            modified: None,
            repository: None,
        };
        assert!(file(".github/ci.yml").hidden());
        assert!(file("src/.env").hidden());
        assert!(!file("src/main.rs").hidden());
    }

    #[test]
    fn each_sort_orders_the_list_with_ties_by_path() {
        let files = changed_files(&[
            json!({"path": "b.rs", "status": "modified", "bytes": 10, "modified_at": 30.0}),
            json!({"path": "a.md", "status": "deleted", "bytes": null, "modified_at": null}),
            json!({"path": "c.md", "status": "created", "bytes": 900, "modified_at": 10.5}),
            json!({"path": "d.rs", "status": "created", "bytes": 10, "modified_at": 30.0}),
        ]);
        let order = |by: Sort| {
            let mut shown: Vec<&ChangedFile> = files.iter().collect();
            sort(&mut shown, by);
            shown
                .iter()
                .map(|file| file.path.clone())
                .collect::<Vec<_>>()
        };
        assert_eq!(order(Sort::Filename), ["a.md", "b.rs", "c.md", "d.rs"]);
        assert_eq!(order(Sort::LastEdited), ["b.rs", "d.rs", "c.md", "a.md"]);
        assert_eq!(order(Sort::Size), ["c.md", "b.rs", "d.rs", "a.md"]);
        assert_eq!(order(Sort::Type), ["a.md", "c.md", "b.rs", "d.rs"]);
    }

    #[test]
    fn a_text_change_is_a_patch_with_three_lines_around_it() {
        let before: String = (0..20).map(|i| format!("line {i}\n")).collect();
        let after = before.replace("line 10\n", "line ten\n");
        let diff = FileDiff {
            before: Some(before),
            after: Some(after),
            baseline_unknown: false,
        };
        let Review::Text(patch) = review("src/a.rs", &diff) else {
            panic!("a text review");
        };
        assert!(patch.contains("--- a/src/a.rs\n+++ b/src/a.rs\n"));
        assert!(patch.contains("@@ -8,7 +8,7 @@"));
        assert!(patch.contains("-line 10\n+line ten\n"));
    }

    #[test]
    fn an_added_file_is_all_added_and_a_deleted_one_all_removed() {
        let added = patch("n.rs", None, Some("a\nb\n"));
        assert!(added.contains("--- /dev/null\n+++ b/n.rs\n@@ -0,0 +1,2 @@\n+a\n+b\n"));
        let deleted = patch("o.md", Some("x\n"), None);
        assert!(deleted.contains("--- a/o.md\n+++ /dev/null\n@@ -1 +0,0 @@\n-x\n"));
    }

    #[test]
    fn binary_and_oversized_files_are_summarized() {
        let text = |before: &str, after: &str| FileDiff {
            before: Some(before.to_owned()),
            after: Some(after.to_owned()),
            baseline_unknown: false,
        };
        assert_eq!(review("a.txt", &text("a\0b", "a")), Review::Binary);
        assert_eq!(
            review("a.txt", &text("ok", "\u{FFFD}\u{FFFD}")),
            Review::Binary
        );
        assert_eq!(review("logo.png", &text("", "")), Review::Binary);
        let big = "x".repeat(SIDE_LIMIT + 1);
        assert_eq!(review("big.json", &text("", &big)), Review::TooLarge);
        let unknown = FileDiff {
            before: None,
            after: Some("a".into()),
            baseline_unknown: true,
        };
        assert_eq!(review("a.txt", &unknown), Review::Unavailable);
    }

    #[test]
    fn a_multi_repository_list_groups_by_repository_with_other_files_last() {
        let files = changed_files(&[
            json!({"path": "PLAN.md", "status": "created", "bytes": 42}),
            json!({"path": "web/src/app.ts", "status": "modified", "repository_root": "web"}),
            json!({"path": "api/src/main.rs", "status": "modified", "repository_root": "api"}),
            json!({"path": "api/src/health.rs", "status": "created", "repository_root": "api"}),
        ]);
        let changes = Changes {
            files: Some(files),
            ..Changes::default()
        };
        let visible = changes.visible("");
        let paths: Vec<&str> = visible.iter().map(|file| file.path.as_str()).collect();
        assert_eq!(
            paths,
            [
                "api/src/health.rs",
                "api/src/main.rs",
                "web/src/app.ts",
                "PLAN.md"
            ]
        );
        let groups = groups(&visible).expect("grouped");
        let roots: Vec<(&str, usize)> = groups
            .iter()
            .map(|(root, files)| (root.as_str(), files.len()))
            .collect();
        assert_eq!(roots, [("api", 2), ("web", 1), ("", 1)]);
        assert_eq!(visible[0].dir_in_repository(), "src");
        assert_eq!(visible[3].dir_in_repository(), "");
    }

    #[test]
    fn a_list_without_repositories_stays_flat() {
        let files = changed_files(&[json!({"path": "src/a.rs", "status": "modified"})]);
        let shown: Vec<&ChangedFile> = files.iter().collect();
        assert!(groups(&shown).is_none());
        assert_eq!(files[0].dir_in_repository(), "src");
    }
}
