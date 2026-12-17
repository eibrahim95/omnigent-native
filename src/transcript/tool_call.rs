//! How an opened tool call reads its arguments and output: a shell call's
//! command, output and exit status (`lib/shellToolOutput.ts`), and any other
//! call's result as fields, inline text, a panel or a reported error
//! (`lib/toolValue.ts`, `presentToolResult` in `components/blocks/ToolCard.tsx`
//! at v0.24.0).

use serde_json::{Map, Value};

use super::model::{RunCategory, category, strip_omnigent};

/// Single-line results up to this long show inline (`INLINE_RESULT_MAX_CHARS`).
const INLINE_RESULT_MAX_CHARS: usize = 500;
/// Output past these is previewed (`OUTPUT_PREVIEW_LINE_LIMIT`,
/// `OUTPUT_PREVIEW_CHAR_LIMIT`, `ToolCodePanel.tsx`); JSON that fits shows
/// as fields.
const PREVIEW_LINES: usize = 80;
const PREVIEW_CHARS: usize = 12_000;
/// A failed call that names no message (`UNNAMED_ERROR`).
const UNNAMED_ERROR: &str = "The tool reported an error.";

/// How a shell tool reports its result (`ShellOutputFormat`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ShellFormat {
    /// `sys_os_shell`: `{stdout, stderr, exit_code, timed_out, cwd}` JSON.
    SysOsJson,
    /// Codex `shell`: `[exit code: N]` after the output when it failed.
    CodexSuffix,
    Plain,
}

/// A shell call: the command it ran and how its output is shaped.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ShellCall {
    pub command: String,
    pub format: ShellFormat,
}

/// A shell call of a shell tool with a string `command` (`shellToolCall`,
/// `lib/toolTitle.ts:528-537`); any other call is `None`.
pub fn shell_call(name: &str, arguments: &Value) -> Option<ShellCall> {
    let bare = strip_omnigent(name);
    if category(bare, &Value::Null) != Some(RunCategory::Shell) {
        return None;
    }
    let command = arguments.get("command")?.as_str()?.to_owned();
    let format = match bare {
        "sys_os_shell" => ShellFormat::SysOsJson,
        "shell" => ShellFormat::CodexSuffix,
        _ => ShellFormat::Plain,
    };
    Some(ShellCall { command, format })
}

/// What a shell call printed, and its status (`ShellToolOutput`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ShellOutput {
    /// stdout then stderr, without escapes, its trailing newlines dropped.
    pub text: String,
    pub exit_code: Option<i64>,
    pub timed_out: bool,
    /// The folder the command ran in, when the output names it.
    pub cwd: Option<String>,
}

/// `parseShellToolOutput` (`lib/shellToolOutput.ts:34-51`).
pub fn parse_shell_output(output: &str, format: ShellFormat) -> ShellOutput {
    if format == ShellFormat::SysOsJson
        && let Some(structured) = structured_output(output)
    {
        return structured;
    }
    let text = normalize(output);
    if format == ShellFormat::CodexSuffix
        && let Some((start, end, code)) = last_exit_code_line(&text)
    {
        let before = text[..start].trim_end_matches('\n');
        let after = &text[end..];
        let text = if before.is_empty() {
            after.trim_start_matches('\n').to_owned()
        } else {
            format!("{before}{after}")
        };
        return ShellOutput {
            text,
            exit_code: Some(code),
            ..Default::default()
        };
    }
    ShellOutput {
        text,
        ..Default::default()
    }
}

fn structured_output(output: &str) -> Option<ShellOutput> {
    if !output.trim_start().starts_with('{') {
        return None;
    }
    let value: Value = serde_json::from_str(output).ok()?;
    let record = value.as_object()?;
    let stdout = record.get("stdout").and_then(Value::as_str);
    let stderr = record.get("stderr").and_then(Value::as_str);
    if stdout.is_none() && stderr.is_none() {
        return None;
    }
    let mut combined = String::new();
    for part in [stdout, stderr].into_iter().flatten() {
        if part.is_empty() {
            continue;
        }
        combined.push_str(part);
        if !part.ends_with('\n') {
            combined.push('\n');
        }
    }
    Some(ShellOutput {
        text: normalize(&combined),
        exit_code: record.get("exit_code").and_then(Value::as_i64),
        timed_out: record.get("timed_out") == Some(&Value::Bool(true)),
        cwd: record
            .get("cwd")
            .and_then(Value::as_str)
            .filter(|cwd| !cwd.is_empty())
            .map(str::to_owned),
    })
}

/// The last `[exit code: N]` line that ends the text or is followed by a
/// blank line (`EXIT_CODE_LINE_RE`): its byte range and code.
fn last_exit_code_line(text: &str) -> Option<(usize, usize, i64)> {
    const OPEN: &str = "[exit code: ";
    let mut found = None;
    let mut from = 0;
    while let Some(offset) = text[from..].find(OPEN) {
        let start = from + offset;
        from = start + OPEN.len();
        if start != 0 && !text[..start].ends_with('\n') {
            continue;
        }
        let Some(close) = text[from..].find(']') else {
            break;
        };
        let digits = &text[from..from + close];
        let Ok(code) = digits.parse::<i64>() else {
            continue;
        };
        let end = from + close + 1;
        let rest = &text[end..];
        if rest.is_empty() || rest.starts_with("\n\n") {
            let start = if start == 0 { 0 } else { start - 1 };
            found = Some((start, end, code));
        }
    }
    found
}

/// Escapes dropped, line ends made `\n`, trailing newlines removed
/// (`normalizeOutputText`; colours are not drawn, so they go too).
fn normalize(text: &str) -> String {
    strip_ansi(text)
        .replace("\r\n", "\n")
        .trim_end_matches('\n')
        .to_owned()
}

/// `text` without terminal escape sequences (`stripAnsi`, `lib/ansi.ts`).
pub fn strip_ansi(text: &str) -> String {
    if !text.contains('\u{1b}') {
        return text.to_owned();
    }
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        if c != '\u{1b}' {
            out.push(c);
            continue;
        }
        match chars.next() {
            Some('[') => {
                for c in chars.by_ref() {
                    if ('@'..='~').contains(&c) {
                        break;
                    }
                }
            }
            Some(']') => {
                while let Some(c) = chars.next() {
                    if c == '\u{7}' {
                        break;
                    }
                    if c == '\u{1b}' && chars.peek() == Some(&'\\') {
                        chars.next();
                        break;
                    }
                }
            }
            _ => {}
        }
    }
    out
}

/// A tool output read as JSON when it is a JSON object or array, else as
/// text (`ParsedToolOutput`).
#[derive(Clone, Debug, PartialEq)]
pub enum Parsed {
    Json(Value),
    Text(String),
}

/// `parseToolOutput` (`lib/toolValue.ts:79-88`): wrapped text is unwrapped
/// first, MCP content blocks and Omnigent's `{"result": "..."}`.
pub fn parse_tool_output(output: &str) -> Parsed {
    let Some(json) = json_container(output) else {
        return Parsed::Text(output.to_owned());
    };
    let wrapped = content_block_text(&json).or_else(|| result_wrapper_text(&json));
    let Some(wrapped) = wrapped else {
        return Parsed::Json(json);
    };
    match json_container(&wrapped) {
        Some(inner) => Parsed::Json(inner),
        None => Parsed::Text(wrapped),
    }
}

fn json_container(text: &str) -> Option<Value> {
    let trimmed = text.trim();
    if !trimmed.starts_with('{') && !trimmed.starts_with('[') {
        return None;
    }
    serde_json::from_str(trimmed).ok()
}

fn result_wrapper_text(value: &Value) -> Option<String> {
    let record = value.as_object()?;
    (record.len() == 1)
        .then(|| record.get("result")?.as_str().map(str::to_owned))
        .flatten()
}

/// The joined text of an MCP content-block array (`contentBlockText`).
fn content_block_text(value: &Value) -> Option<String> {
    let blocks = value.as_array().filter(|blocks| !blocks.is_empty())?;
    let mut texts = Vec::new();
    for block in blocks {
        let kind = block.get("type")?.as_str()?;
        if kind == "text" {
            texts.push(block.get("text")?.as_str()?);
        }
    }
    (!texts.is_empty()).then(|| texts.join("\n\n"))
}

/// The failure a tool reported in its output (`toolErrorMessage`,
/// `lib/toolValue.ts:146-162`).
pub fn tool_error_message(parsed: &Parsed) -> Option<String> {
    let non_empty = |value: Option<&Value>| {
        value
            .and_then(Value::as_str)
            .filter(|text| !text.is_empty())
            .map(str::to_owned)
    };
    match parsed {
        Parsed::Json(value) => {
            let record = value.as_object()?;
            match record.get("error") {
                Some(Value::String(error)) if !error.is_empty() => return Some(error.clone()),
                Some(Value::Object(error)) => {
                    return Some(
                        non_empty(error.get("message")).unwrap_or_else(|| UNNAMED_ERROR.into()),
                    );
                }
                Some(Value::Bool(true)) => {
                    return Some(
                        non_empty(record.get("message")).unwrap_or_else(|| UNNAMED_ERROR.into()),
                    );
                }
                _ => {}
            }
            if record.get("isError") == Some(&Value::Bool(true)) {
                let text = record
                    .get("content")
                    .and_then(content_block_text)
                    .map(|text| text.trim().to_owned())
                    .filter(|text| !text.is_empty());
                return Some(text.unwrap_or_else(|| UNNAMED_ERROR.into()));
            }
            None
        }
        Parsed::Text(text) => {
            let text = strip_ansi(text);
            let text = text.trim();
            if let Some(inner) = text.strip_prefix("<tool_use_error>") {
                let inner = inner.trim_end();
                let inner = inner.strip_suffix("</tool_use_error>").unwrap_or(inner);
                let inner = inner.trim();
                return Some(if inner.is_empty() {
                    UNNAMED_ERROR.into()
                } else {
                    inner.to_owned()
                });
            }
            is_error_text(text).then(|| text.to_owned())
        }
    }
}

/// `ERROR_TEXT_RE`: `Error:`, `Fatal:`, `MCP error`, `Error executing …`.
fn is_error_text(text: &str) -> bool {
    let lower = text.to_lowercase();
    for word in ["error", "fatal"] {
        if let Some(rest) = lower.strip_prefix(word)
            && rest.trim_start().starts_with(':')
        {
            return true;
        }
    }
    if let Some(rest) = lower.strip_prefix("mcp error") {
        return rest
            .chars()
            .next()
            .is_none_or(|c| !c.is_alphanumeric() && c != '_');
    }
    ["error executing", "error calling", "error running"]
        .iter()
        .any(|prefix| {
            lower
                .strip_prefix(prefix)
                .is_some_and(|rest| rest.chars().next().is_none_or(|c| !c.is_alphanumeric()))
        })
}

/// How a non-shell call's output shows (`ResultPresentation`).
#[derive(Clone, Debug, PartialEq)]
pub enum ResultView {
    /// A reported failure, and the record's other fields.
    Error {
        message: String,
        fields: Option<Map<String, Value>>,
    },
    /// JSON that fits, as labelled fields.
    Fields(Value),
    /// One short line; empty reads "No output".
    Inline(String),
    /// Anything longer, in a panel.
    Panel(String),
}

/// `presentToolResult` (`ToolCard.tsx:322-338`).
pub fn present_result(output: &str) -> ResultView {
    let parsed = parse_tool_output(output);
    if let Some(message) = tool_error_message(&parsed) {
        let fields = error_context(&parsed, &message);
        return ResultView::Error { message, fields };
    }
    match parsed {
        Parsed::Json(value) => {
            let pretty = pretty_json(&value);
            if fits(&pretty) {
                ResultView::Fields(value)
            } else {
                ResultView::Panel(pretty)
            }
        }
        Parsed::Text(text) => {
            let text = strip_ansi(&text);
            let trimmed = text.trim();
            if !trimmed.contains('\n') && trimmed.chars().count() <= INLINE_RESULT_MAX_CHARS {
                ResultView::Inline(trimmed.to_owned())
            } else {
                ResultView::Panel(text)
            }
        }
    }
}

/// Whether output shows whole, with no preview (`getOutputPreview`).
fn fits(text: &str) -> bool {
    let lines = if text.is_empty() {
        0
    } else {
        text.split('\n').count()
    };
    lines <= PREVIEW_LINES && text.encode_utf16().count() <= PREVIEW_CHARS
}

/// A failed record's other fields (`errorContext`, `ToolCard.tsx:341-351`).
fn error_context(parsed: &Parsed, message: &str) -> Option<Map<String, Value>> {
    let Parsed::Json(Value::Object(record)) = parsed else {
        return None;
    };
    let mut shown = vec!["error"];
    if record.get("error") == Some(&Value::Bool(true)) {
        shown.push("message");
    }
    if record.get("isError") == Some(&Value::Bool(true)) {
        shown.push("isError");
    }
    if record
        .get("content")
        .and_then(content_block_text)
        .is_some_and(|text| text.trim() == message)
    {
        shown.push("content");
    }
    let rest: Map<String, Value> = record
        .iter()
        .filter(|(key, _)| !shown.contains(&key.as_str()))
        .map(|(key, value)| (key.clone(), value.clone()))
        .collect();
    (!rest.is_empty()).then_some(rest)
}

/// Two-space JSON, as `JSON.stringify(value, null, 2)` writes it.
pub fn pretty_json(value: &Value) -> String {
    serde_json::to_string_pretty(value).unwrap_or_else(|_| value.to_string())
}

/// `prettyPrintIfJson`: JSON text indented, anything else as it is.
pub fn pretty_if_json(text: &str) -> String {
    match serde_json::from_str::<Value>(text) {
        Ok(value) => pretty_json(&value),
        Err(_) => text.to_owned(),
    }
}

/// Words a label keeps in capitals (`ACRONYMS`, `lib/toolValue.ts:7-31`).
const ACRONYMS: [(&str, &str); 23] = [
    ("ai", "AI"),
    ("api", "API"),
    ("cli", "CLI"),
    ("csv", "CSV"),
    ("db", "DB"),
    ("html", "HTML"),
    ("http", "HTTP"),
    ("id", "ID"),
    ("ids", "IDs"),
    ("json", "JSON"),
    ("llm", "LLM"),
    ("mcp", "MCP"),
    ("os", "OS"),
    ("pdf", "PDF"),
    ("pr", "PR"),
    ("prs", "PRs"),
    ("sdk", "SDK"),
    ("sql", "SQL"),
    ("ssh", "SSH"),
    ("ui", "UI"),
    ("uri", "URI"),
    ("url", "URL"),
    ("urls", "URLs"),
];

/// A payload key as a label: `next_run_at` reads "Next run at"
/// (`humanizeKey`).
pub fn humanize_key(key: &str) -> String {
    let words = key_words(key);
    let label: Vec<String> = words
        .iter()
        .enumerate()
        .map(|(index, word)| {
            if let Some((_, acronym)) = ACRONYMS.iter().find(|(lower, _)| lower == word) {
                return (*acronym).to_owned();
            }
            if index > 0 {
                return word.clone();
            }
            let mut chars = word.chars();
            match chars.next() {
                Some(first) => first.to_uppercase().chain(chars).collect(),
                None => String::new(),
            }
        })
        .collect();
    let label = label.join(" ");
    if label.is_empty() {
        key.to_owned()
    } else {
        label
    }
}

/// `identifierWords`: snake, kebab, dotted and camel case split to
/// lowercase words.
fn key_words(identifier: &str) -> Vec<String> {
    let chars: Vec<char> = identifier.chars().collect();
    let mut words = Vec::new();
    let mut word = String::new();
    for (index, &c) in chars.iter().enumerate() {
        if c.is_whitespace() || matches!(c, '_' | '.' | '-') {
            if !word.is_empty() {
                words.push(std::mem::take(&mut word));
            }
            continue;
        }
        let previous = index.checked_sub(1).map(|i| chars[i]);
        let next = chars.get(index + 1).copied();
        let camel =
            c.is_uppercase() && previous.is_some_and(|p| p.is_lowercase() || p.is_ascii_digit());
        let acronym_end = c.is_uppercase()
            && previous.is_some_and(char::is_uppercase)
            && next.is_some_and(char::is_lowercase);
        if (camel || acronym_end) && !word.is_empty() {
            words.push(std::mem::take(&mut word));
        }
        word.extend(c.to_lowercase());
    }
    if !word.is_empty() {
        words.push(word);
    }
    words
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn sys_os_shell_output_reads_as_a_terminal() {
        let output = r#"{"stdout": "", "stderr": "ls: cannot access '/x': No such file or directory\n", "exit_code": 2, "timed_out": false, "cwd": "/work", "error": "Command exited with status 2"}"#;
        let shell = parse_shell_output(output, ShellFormat::SysOsJson);
        assert_eq!(
            shell,
            ShellOutput {
                text: "ls: cannot access '/x': No such file or directory".into(),
                exit_code: Some(2),
                timed_out: false,
                cwd: Some("/work".into()),
            }
        );
        let both = r#"{"stdout": "a\n\n", "stderr": "b", "exit_code": 0}"#;
        assert_eq!(
            parse_shell_output(both, ShellFormat::SysOsJson).text,
            "a\n\nb"
        );
    }

    #[test]
    fn codex_output_loses_its_exit_code_line() {
        let shell = parse_shell_output("oops\n[exit code: 3]", ShellFormat::CodexSuffix);
        assert_eq!(shell.text, "oops");
        assert_eq!(shell.exit_code, Some(3));
        let plain = parse_shell_output("\u{1b}[31mred\u{1b}[0m\r\n\n", ShellFormat::Plain);
        assert_eq!(plain.text, "red");
        assert_eq!(plain.exit_code, None);
    }

    #[test]
    fn only_shell_tools_with_a_command_are_shell_calls() {
        let args = json!({ "command": "ls" });
        assert_eq!(
            shell_call("mcp__omnigent__sys_os_shell", &args).map(|call| call.format),
            Some(ShellFormat::SysOsJson)
        );
        assert_eq!(shell_call("sys_os_read", &args), None);
        assert_eq!(shell_call("Bash", &json!({ "command": ["ls"] })), None);
    }

    #[test]
    fn results_show_as_the_official_rules_choose() {
        assert_eq!(
            present_result(r#"{"error": "os_env helper exception: missing"}"#),
            ResultView::Error {
                message: "os_env helper exception: missing".into(),
                fields: None,
            }
        );
        assert_eq!(
            present_result(r#"{"error": true, "message": "Nope", "code": 4}"#),
            ResultView::Error {
                message: "Nope".into(),
                fields: Some(json!({ "code": 4 }).as_object().cloned().unwrap()),
            }
        );
        assert!(matches!(
            present_result("Error: 422 Unprocessable"),
            ResultView::Error { .. }
        ));
        assert!(matches!(
            present_result("<tool_use_error>File missing</tool_use_error>"),
            ResultView::Error { message, .. } if message == "File missing"
        ));
        assert_eq!(
            present_result(r#"{"path": "a", "bytes": 3}"#),
            ResultView::Fields(json!({ "path": "a", "bytes": 3 }))
        );
        assert_eq!(
            present_result("  done  "),
            ResultView::Inline("done".into())
        );
        assert_eq!(present_result(""), ResultView::Inline(String::new()));
        assert_eq!(
            present_result("one\ntwo"),
            ResultView::Panel("one\ntwo".into())
        );
        assert_eq!(
            present_result(r#"[{"type": "text", "text": "{\"a\": 1}"}]"#),
            ResultView::Fields(json!({ "a": 1 }))
        );
        assert_eq!(
            present_result(r#"{"result": "plain words"}"#),
            ResultView::Inline("plain words".into())
        );
    }

    #[test]
    fn json_keeps_its_key_order_when_pretty_printed() {
        assert_eq!(
            pretty_if_json(r#"{"path": "notes.md", "content": "x", "bytes_written": 1}"#),
            "{\n  \"path\": \"notes.md\",\n  \"content\": \"x\",\n  \"bytes_written\": 1\n}"
        );
        assert_eq!(pretty_if_json("not json"), "not json");
    }

    #[test]
    fn keys_read_as_sentence_case_labels() {
        assert_eq!(humanize_key("returned_lines"), "Returned lines");
        assert_eq!(humanize_key("todoList"), "Todo list");
        assert_eq!(humanize_key("session_id"), "Session ID");
        assert_eq!(humanize_key("HTTPServer"), "HTTP server");
        assert_eq!(humanize_key("__"), "__");
    }
}
