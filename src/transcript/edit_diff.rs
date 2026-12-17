//! The change a file-edit or write call made, as a unified diff with its
//! added and removed line counts (`lib/toolEditDiff.ts`), and whether its
//! output says it applied (`editApplied`, `lib/toolResultSummary.ts:56-72`).

use serde_json::{Map, Value};

use super::tool_call::{Parsed, parse_tool_output, strip_ansi, tool_error_message};

/// One file's part of an edit.
#[derive(Clone, Debug, PartialEq)]
pub struct FileDiff {
    pub path: String,
    pub kind: FileDiffKind,
    /// Diff lines (`+`, `-`, ` `, with `@@` between hunks); a `Write` is
    /// the plain content.
    pub text: String,
    pub additions: usize,
    pub removals: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FileDiffKind {
    Update,
    /// A write that created its file: every line added.
    Add,
    /// A whole file written over one whose content is not recorded.
    Write,
}

#[derive(Clone, Debug, PartialEq)]
pub struct EditDiff {
    pub file: FileDiff,
    /// A lone replace-all edit is diffed once, so its counts are per match.
    pub per_match: bool,
    /// The counts do not measure the change (a batch's replace-all edit,
    /// or a change too large to compare).
    pub inexact: bool,
}

/// Claude `Edit`/`MultiEdit`, Omnigent `sys_os_edit`, Pi and OpenCode `edit`.
const EDIT_PAIR_TOOLS: [&str; 4] = ["Edit", "MultiEdit", "sys_os_edit", "edit"];
/// Claude `Write`, Omnigent `sys_os_write`, Pi and OpenCode `write`.
const WRITE_TOOLS: [&str; 3] = ["Write", "sys_os_write", "write"];
const CONTEXT_LINES: usize = 2;
const MAX_LINE_DIFF_CELLS: usize = 250_000;
/// First lines of each harness's successful edit or write
/// (`EDIT_APPLIED_RE`, `lib/toolResultSummary.ts:37-38`).
const APPLIED_PREFIXES: [&str; 10] = [
    "Edit applied successfully",
    "Created new file: ",
    "File created successfully at: ",
    "Wrote file successfully",
    "Created file successfully: ",
    "Successfully replaced ",
    "Applied ",
    "Replaced ",
    "Successfully wrote ",
    "The file",
];

fn bare(name: &str) -> &str {
    name.strip_prefix("mcp__omnigent__").unwrap_or(name)
}

/// Whether the call is one whose change the card shows as a diff.
pub fn is_file_edit(name: &str) -> bool {
    let tool = bare(name);
    EDIT_PAIR_TOOLS.contains(&tool) || WRITE_TOOLS.contains(&tool)
}

/// The diff a call describes, or `None` when its arguments carry no change
/// (`getFileEditDiff`).
pub fn file_edit_diff(name: &str, arguments: &Value, output: Option<&str>) -> Option<EditDiff> {
    let tool = bare(name);
    let args = arguments.as_object()?;
    if EDIT_PAIR_TOOLS.contains(&tool) {
        return pairs_diff(&edit_pairs(args), edit_path(args));
    }
    if WRITE_TOOLS.contains(&tool) {
        let created = output.is_some_and(|output| write_created_file(tool, output));
        return write_diff(args, created);
    }
    None
}

/// The failure an edit's output reports (`editErrorMessage`,
/// `lib/toolValue.ts:156-163`).
pub fn edit_error(output: &str) -> Option<String> {
    let parsed = parse_tool_output(output);
    if let Parsed::Text(text) = &parsed {
        let text = strip_ansi(text);
        let text = text.trim();
        if let Some(rest) = text.strip_prefix("[error]")
            && (rest.is_empty() || rest.starts_with(char::is_whitespace))
        {
            let rest = rest.trim();
            return Some(if rest.is_empty() {
                "The tool reported an error.".to_owned()
            } else {
                rest.to_owned()
            });
        }
    }
    tool_error_message(&parsed)
}

/// Whether an edit's output says the change applied.
pub fn edit_applied(name: &str, output: &str) -> bool {
    let parsed = parse_tool_output(output);
    let record = match &parsed {
        Parsed::Json(Value::Object(record)) => Some(record),
        _ => None,
    };
    match bare(name) {
        "sys_os_edit" => record
            .and_then(|record| record.get("replacements"))
            .and_then(Value::as_f64)
            .is_some_and(|count| count > 0.),
        "sys_os_write" => record
            .and_then(|record| record.get("bytes_written"))
            .is_some_and(Value::is_number),
        _ => {
            let text = match &parsed {
                Parsed::Json(value) => envelope_text(value).unwrap_or_else(|| value.to_string()),
                Parsed::Text(text) => text.clone(),
            };
            let text = strip_ansi(&text);
            let text = text.trim();
            APPLIED_PREFIXES
                .iter()
                .any(|prefix| text.starts_with(prefix))
                && applied_shape(text)
        }
    }
}

/// The prefixes that need more than a start to match the official pattern.
fn applied_shape(text: &str) -> bool {
    let digits_then = |rest: &str, then: &[&str]| {
        let tail = rest.trim_start_matches(|c: char| c.is_ascii_digit());
        tail.len() < rest.len() && then.iter().any(|word| tail.starts_with(word))
    };
    if let Some(rest) = text.strip_prefix("Applied ") {
        return digits_then(rest, &[" edit to ", " edits to "]);
    }
    if let Some(rest) = text.strip_prefix("Replaced ") {
        return digits_then(rest, &[" occurrence"]);
    }
    if let Some(rest) = text.strip_prefix("Successfully wrote ") {
        return digits_then(rest, &[" bytes to "]);
    }
    if let Some(rest) = text.strip_prefix("The file") {
        let rest = rest.strip_prefix(':').unwrap_or(rest);
        return rest.starts_with(' ') && rest.contains(" has been updated");
    }
    true
}

/// The text of an MCP content envelope (`contentEnvelopeText`).
fn envelope_text(value: &Value) -> Option<String> {
    if value["isError"] == true {
        return None;
    }
    let blocks = value.get("content")?.as_array()?;
    let text: Vec<&str> = blocks
        .iter()
        .filter(|block| block["type"] == "text")
        .filter_map(|block| block["text"].as_str())
        .collect();
    (!text.is_empty()).then(|| text.join("\n"))
}

fn write_created_file(tool: &str, output: &str) -> bool {
    let parsed = parse_tool_output(output);
    if tool == "sys_os_write" {
        return matches!(&parsed, Parsed::Json(Value::Object(record)) if record.get("created") == Some(&Value::Bool(true)));
    }
    let text = match &parsed {
        Parsed::Json(value) => value.to_string(),
        Parsed::Text(text) => text.clone(),
    };
    let first = strip_ansi(&text)
        .lines()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .unwrap_or_default()
        .to_owned();
    first.starts_with("File created successfully at: ")
        || first.starts_with("Created file successfully: ")
}

fn write_diff(args: &Map<String, Value>, created: bool) -> Option<EditDiff> {
    let content = args.get("content")?.as_str()?;
    let lines = split_lines(content);
    let file = if created {
        FileDiff {
            path: edit_path(args),
            kind: FileDiffKind::Add,
            text: lines
                .iter()
                .map(|line| format!("+{line}"))
                .collect::<Vec<_>>()
                .join("\n"),
            additions: lines.len(),
            removals: 0,
        }
    } else {
        FileDiff {
            path: edit_path(args),
            kind: FileDiffKind::Write,
            text: lines.join("\n"),
            additions: 0,
            removals: 0,
        }
    };
    Some(EditDiff {
        file,
        per_match: false,
        inexact: false,
    })
}

struct EditPair {
    old: String,
    new: String,
    replace_all: bool,
}

fn as_pair(value: &Value) -> Option<EditPair> {
    let record = value.as_object()?;
    let text = |keys: [&str; 3]| {
        keys.iter()
            .find_map(|key| record.get(*key).filter(|value| !value.is_null()))
            .and_then(Value::as_str)
            .map(str::to_owned)
    };
    let old = text(["old_string", "oldText", "oldString"])?;
    let new = text(["new_string", "newText", "newString"])?;
    if old == new {
        return None;
    }
    let replace_all = record.get("replace_all") == Some(&Value::Bool(true))
        || record.get("replaceAll") == Some(&Value::Bool(true));
    Some(EditPair {
        old,
        new,
        replace_all,
    })
}

fn edit_path(args: &Map<String, Value>) -> String {
    ["file_path", "path", "filePath"]
        .iter()
        .find_map(|key| args.get(*key).filter(|value| !value.is_null()))
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_owned()
}

fn edit_pairs(args: &Map<String, Value>) -> Vec<EditPair> {
    if let Some(Value::Array(edits)) = args.get("edits") {
        return edits.iter().filter_map(as_pair).collect();
    }
    as_pair(&Value::Object(args.clone())).into_iter().collect()
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum LineKind {
    Context,
    Added,
    Removed,
    Gap,
}

#[derive(Clone)]
struct DiffLine {
    kind: LineKind,
    text: String,
}

const GAP: DiffLine = DiffLine {
    kind: LineKind::Gap,
    text: String::new(),
};

fn pairs_diff(pairs: &[EditPair], path: String) -> Option<EditDiff> {
    let mut budget = Budget {
        cells: MAX_LINE_DIFF_CELLS,
        exceeded: false,
    };
    let hunks: Vec<Vec<DiffLine>> = pairs
        .iter()
        .map(|pair| {
            let (old, new) = pair_lines(pair);
            line_diff(&old, &new, &mut budget)
        })
        .collect();
    let changed: Vec<&Vec<DiffLine>> = hunks
        .iter()
        .filter(|hunk| hunk.iter().any(|line| line.kind != LineKind::Context))
        .collect();
    if changed.is_empty() {
        return None;
    }
    let many = changed.len() > 1;
    let lines: Vec<DiffLine> = changed
        .iter()
        .flat_map(|hunk| many.then_some(GAP).into_iter().chain(hunk.iter().cloned()))
        .collect();
    let count = |kind| lines.iter().filter(|line| line.kind == kind).count();
    let additions = count(LineKind::Added);
    let removals = count(LineKind::Removed);
    let text = lines.iter().map(format_line).collect::<Vec<_>>().join("\n");
    let per_match = pairs.len() == 1 && pairs[0].replace_all;
    Some(EditDiff {
        file: FileDiff {
            path,
            kind: FileDiffKind::Update,
            text,
            additions,
            removals,
        },
        per_match,
        inexact: budget.exceeded || (!per_match && pairs.iter().any(|pair| pair.replace_all)),
    })
}

fn split_lines(text: &str) -> Vec<String> {
    if text.is_empty() {
        return Vec::new();
    }
    let mut lines: Vec<String> = text.split('\n').map(str::to_owned).collect();
    if lines.last().is_some_and(String::is_empty) {
        lines.pop();
    }
    lines
}

fn pair_lines(pair: &EditPair) -> (Vec<String>, Vec<String>) {
    let mut old = split_lines(&pair.old);
    let mut new = split_lines(&pair.new);
    // Only a final newline changed: show it as an added or removed blank line.
    if old == new {
        if pair.old.ends_with('\n') {
            old.push(String::new());
        } else {
            new.push(String::new());
        }
    }
    (old, new)
}

struct Budget {
    cells: usize,
    exceeded: bool,
}

fn context(lines: &[String]) -> impl Iterator<Item = DiffLine> + '_ {
    lines.iter().map(|text| DiffLine {
        kind: LineKind::Context,
        text: text.clone(),
    })
}

fn line_diff(old: &[String], new: &[String], budget: &mut Budget) -> Vec<DiffLine> {
    let mut start = 0;
    while start < old.len() && start < new.len() && old[start] == new[start] {
        start += 1;
    }
    let (mut old_end, mut new_end) = (old.len(), new.len());
    while old_end > start && new_end > start && old[old_end - 1] == new[new_end - 1] {
        old_end -= 1;
        new_end -= 1;
    }
    let middle = middle_diff(&old[start..old_end], &new[start..new_end], budget);
    context(&old[start.saturating_sub(CONTEXT_LINES)..start])
        .chain(trim_inner_context(middle))
        .chain(context(
            &old[old_end..(old_end + CONTEXT_LINES).min(old.len())],
        ))
        .collect()
}

fn middle_diff(old: &[String], new: &[String], budget: &mut Budget) -> Vec<DiffLine> {
    let line = |kind, text: &String| DiffLine {
        kind,
        text: text.clone(),
    };
    let cells = old.len() * new.len();
    if cells > budget.cells {
        budget.exceeded = true;
        return old
            .iter()
            .map(|text| line(LineKind::Removed, text))
            .chain(new.iter().map(|text| line(LineKind::Added, text)))
            .collect();
    }
    budget.cells -= cells;
    let width = new.len() + 1;
    let mut common = vec![0u32; (old.len() + 1) * width];
    for i in (0..old.len()).rev() {
        for j in (0..new.len()).rev() {
            common[i * width + j] = if old[i] == new[j] {
                common[(i + 1) * width + j + 1] + 1
            } else {
                common[(i + 1) * width + j].max(common[i * width + j + 1])
            };
        }
    }
    let mut lines = Vec::new();
    let (mut i, mut j) = (0, 0);
    while i < old.len() || j < new.len() {
        if i < old.len() && j < new.len() && old[i] == new[j] {
            lines.push(line(LineKind::Context, &old[i]));
            i += 1;
            j += 1;
        } else if j >= new.len()
            || (i < old.len() && common[(i + 1) * width + j] >= common[i * width + j + 1])
        {
            lines.push(line(LineKind::Removed, &old[i]));
            i += 1;
        } else {
            lines.push(line(LineKind::Added, &new[j]));
            j += 1;
        }
    }
    lines
}

fn trim_inner_context(lines: Vec<DiffLine>) -> Vec<DiffLine> {
    let mut result = Vec::new();
    let mut run: Vec<DiffLine> = Vec::new();
    for line in lines {
        if line.kind == LineKind::Context {
            run.push(line);
            continue;
        }
        if run.len() > CONTEXT_LINES * 2 + 1 {
            let tail = run.split_off(run.len() - CONTEXT_LINES);
            run.truncate(CONTEXT_LINES);
            result.append(&mut run);
            result.push(GAP);
            result.extend(tail);
        } else {
            result.append(&mut run);
        }
        result.push(line);
    }
    result.extend(run);
    result
}

fn format_line(line: &DiffLine) -> String {
    match line.kind {
        LineKind::Added => format!("+{}", line.text),
        LineKind::Removed => format!("-{}", line.text),
        LineKind::Gap => "@@".to_owned(),
        LineKind::Context => format!(" {}", line.text),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_created_write_is_all_added_lines() {
        let diff = file_edit_diff(
            "sys_os_write",
            &json!({"path": "notes.md", "content": "# Notes\n\n- a\n- b\n"}),
            Some(r#"{"path": "/w/notes.md", "bytes_written": 18, "created": true}"#),
        )
        .unwrap();
        assert_eq!(diff.file.kind, FileDiffKind::Add);
        assert_eq!(diff.file.text, "+# Notes\n+\n+- a\n+- b");
        assert_eq!((diff.file.additions, diff.file.removals), (4, 0));
    }

    #[test]
    fn a_write_over_a_file_is_its_content() {
        let diff = file_edit_diff(
            "sys_os_write",
            &json!({"path": "a", "content": "x\n"}),
            Some(r#"{"bytes_written": 2, "created": false}"#),
        )
        .unwrap();
        assert_eq!(diff.file.kind, FileDiffKind::Write);
        assert_eq!(diff.file.text, "x");
    }

    #[test]
    fn an_edit_diffs_its_lines_with_two_lines_of_context() {
        let old = "a\nb\nc\nd\ne\nf\ng\n";
        let new = "a\nb\nc\nD\ne\nf\ng\n";
        let diff = file_edit_diff(
            "mcp__omnigent__sys_os_edit",
            &json!({"path": "x.py", "old_string": old, "new_string": new}),
            None,
        )
        .unwrap();
        assert_eq!(diff.file.text, " b\n c\n-d\n+D\n e\n f");
        assert_eq!((diff.file.additions, diff.file.removals), (1, 1));
    }

    #[test]
    fn several_edits_are_hunks_apart() {
        let diff = file_edit_diff(
            "sys_os_edit",
            &json!({"path": "a.py", "edits": [
                {"oldText": "x", "newText": "y"},
                {"oldText": "p\nq", "newText": "p\nr\nq"},
            ]}),
            None,
        )
        .unwrap();
        assert_eq!(diff.file.text, "@@\n-x\n+y\n@@\n p\n+r\n q");
    }

    #[test]
    fn an_edit_applied_by_its_output() {
        assert!(edit_applied(
            "sys_os_edit",
            r#"{"path": "a", "replacements": 1}"#
        ));
        assert!(!edit_applied(
            "sys_os_edit",
            r#"{"path": "a", "replacements": 0}"#
        ));
        assert!(edit_applied("sys_os_write", r#"{"bytes_written": 3}"#));
        assert!(edit_applied(
            "Edit",
            "The file /a.py has been updated. Here's the result"
        ));
        assert!(edit_applied("Edit", "Applied 2 edits to /a.py"));
        assert!(!edit_applied("Edit", "Applied edits to /a.py"));
        assert_eq!(
            edit_error("[error] old_string not found"),
            Some("old_string not found".into())
        );
    }
}
