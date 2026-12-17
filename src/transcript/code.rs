//! Fenced and indented code in messages, drawn as the official code card
//! (`ChatCodeBlockPre` and Streamdown's code block,
//! `components/ai-elements/message.tsx:386-765`): a header with the fence's
//! language and the wrap, copy and download buttons, then the code with line
//! numbers, highlighted with the GitHub light and dark colours of the theme
//! (Shiki `github-light` / `github-dark`). A language the highlighter does
//! not know, and code with no language, show as plain code.

use std::ops::Range;
use std::path::PathBuf;
use std::sync::LazyLock;

use gpui_kit::base::LogicalStyledExt as _;
use gpui_kit::base::text::{MarkdownNode, MarkdownParseContext, markdown_ast::Node};
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Icon, IconName, Sizable as _, WindowExt as _,
    button::{Button, ButtonCustomVariant, ButtonVariants as _},
    h_flex, v_flex,
};
use gpui_kit::{
    AnyElement, App, AppContext as _, Global, HighlightStyle, InteractiveElement as _, IntoElement,
    ParentElement as _, Role, SharedString, StatefulInteractiveElement as _, Styled as _,
    StyledText, TestSupportExt as _, Window, div, prelude::FluentBuilder as _, px,
};
use rust_i18n::t;
use syntect::parsing::{ParseState, Scope, ScopeStack, SyntaxReference, SyntaxSet};

use super::copy::CopyButton;
use super::reveal::Revealed;
use crate::l10n;
use crate::sessions::lucide;
use crate::shared;

/// The name of the Markdown node a code block parses to.
pub const NODE: &str = "transcript-code";

/// The card (`my-4 flex flex-col gap-2 rounded-xl border bg-sidebar p-2`).
const CARD_RADIUS: f32 = 11.2;
const CARD_PADDING: f32 = 8.;
const CARD_GAP: f32 = 8.;
/// The header row and its label (`h-8`, `text-[13px]`, `ml-1 font-mono`).
const HEADER: f32 = 32.;
const HEADER_TEXT: f32 = 13.;
const LABEL_INSET: f32 = 4.;
/// The header buttons (`size-6`, icons 14 px, `gap-0.5`).
const BUTTON_ICON: f32 = 14.;
const BUTTON_GAP: f32 = 2.;
/// The buttons sit in the official overlay's slot, short of the header's end.
const BUTTONS_INSET: f32 = 6.;
/// The card takes the prose width (`--chat-prose-width`), not the text's
/// extra room for a hanging space.
pub const CARD_WIDTH: f32 = 707.;
/// The code's box (`rounded-md border bg-background p-4`).
const BODY_RADIUS: f32 = 6.;
const BODY_PADDING: f32 = 16.;
/// Code at 0.875em of the message text, on the block's 1.3 line of 13 px.
const CODE_TEXT: f32 = 12.25;
const CODE_LINE: f32 = 16.9;
/// The line numbers: 24 px wide, 16 px before the code, end-aligned, at
/// half the muted colour (`index.css:2354-2371`).
const GUTTER: f32 = 24.;
const GUTTER_GAP: f32 = 16.;
const GUTTER_ALPHA: f32 = 0.5;
/// Tabs show as the browser draws them in the official block.
const TAB_WIDTH: usize = 4;
/// Longer code shows plain: highlighting it would hold up the parse.
const HIGHLIGHT_LIMIT: usize = 64 * 1024;
/// A tool panel is highlighted on the UI thread as it opens, not in the
/// Markdown parse's background task, so its cap is lower: past it the
/// panel shows plain and no frame waits on the highlighter (#68).
pub(super) const PANEL_HIGHLIGHT_LIMIT: usize = 16 * 1024;

/// Whether code blocks wrap their long lines: one choice for every block,
/// on until turned off (`lib/codeWrapPreferences.ts`). The app stores it
/// whenever it changes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CodeWrap(pub bool);

impl Global for CodeWrap {}

impl CodeWrap {
    pub fn get(cx: &App) -> bool {
        cx.try_global::<Self>().is_none_or(|wrap| wrap.0)
    }
}

/// A code block of a message, as written.
#[derive(Debug)]
pub struct Code {
    /// The fence's language as written, or `None` for an unlabelled fence
    /// and for indented code.
    language: Option<String>,
    /// The code between the fences, without them.
    code: String,
    lines: Vec<Line>,
}

#[derive(Debug)]
struct Line {
    /// The line as drawn: tabs set out to their stops.
    text: String,
    /// Highlight names over byte ranges of `text`.
    spans: Vec<(Range<usize>, &'static str)>,
}

impl Code {
    pub fn new(language: Option<String>, code: String) -> Self {
        let language = language.filter(|language| !language.trim().is_empty());
        let highlights = language
            .as_deref()
            .filter(|_| code.len() <= HIGHLIGHT_LIMIT)
            .and_then(syntax)
            .map(|syntax| highlight(syntax, &code));
        let mut highlights = highlights.unwrap_or_default().into_iter();
        let lines = code
            .split('\n')
            .map(|raw| expand_tabs(raw, highlights.next().unwrap_or_default()))
            .collect();
        Self {
            language,
            code,
            lines,
        }
    }

    /// The language as the header shows it.
    pub fn label(&self) -> String {
        self.language.as_deref().unwrap_or_default().to_lowercase()
    }

    /// What the block's copy writes: its code and a closing newline, as the
    /// official copy writes it.
    pub fn copy_text(&self) -> String {
        format!("{}\n", self.code)
    }

    /// The download's file name (`file.<ext>`, Streamdown's
    /// `CodeBlockDownloadButton`).
    pub fn file_name(&self) -> String {
        let language = self.label();
        let extension = EXTENSIONS
            .binary_search_by(|(name, _)| (*name).cmp(language.as_str()))
            .map_or("txt", |index| EXTENSIONS[index].1);
        format!("file.{extension}")
    }

    /// Whether the block is a shell script the official app offers to run in
    /// a new shell.
    fn is_shell(&self) -> bool {
        matches!(
            self.label().as_str(),
            "bash" | "sh" | "zsh" | "fish" | "shell"
        )
    }
}

/// Claims every code block of a message.
pub fn parse(node: &Node, cx: &MarkdownParseContext<'_>) -> Option<MarkdownNode> {
    let Node::Code(block) = node else {
        return None;
    };
    let code = Code::new(block.lang.clone(), block.value.clone());
    Some(
        MarkdownNode::new(NODE, code)
            .text(block.value.clone())
            .markdown(cx.node_source(node).unwrap_or_default().to_owned()),
    )
}

/// `code` split into lines, each with its highlight names, in `language`'s
/// grammar and the GitHub colours the code cards use; plain lines when the
/// highlighter does not know the language or the code is too long.
pub(super) fn highlight_lines(language: &str, code: &str) -> Vec<HighlightedLine> {
    let highlights = (code.len() <= PANEL_HIGHLIGHT_LIMIT)
        .then(|| syntax(language))
        .flatten()
        .map(|syntax| highlight(syntax, code));
    let mut highlights = highlights.unwrap_or_default().into_iter();
    code.split('\n')
        .map(|raw| {
            let line = expand_tabs(raw, highlights.next().unwrap_or_default());
            HighlightedLine {
                text: line.text,
                spans: line.spans,
            }
        })
        .collect()
}

/// A highlighted line: its text and highlight names over byte ranges.
#[derive(Clone, Debug)]
pub(super) struct HighlightedLine {
    pub text: String,
    pub spans: Vec<(Range<usize>, &'static str)>,
}

/// `line` in the theme's highlight colours, `lead` drawn before it in
/// `lead_style`.
pub(super) fn styled_line(
    line: &HighlightedLine,
    lead: Option<(&str, HighlightStyle)>,
    cx: &App,
) -> StyledText {
    let shift = lead.map_or(0, |(lead, _)| lead.len());
    let mut highlights: Vec<(Range<usize>, HighlightStyle)> = Vec::new();
    if let Some((lead, style)) = lead {
        highlights.push((0..lead.len(), style));
    }
    highlights.extend(line.spans.iter().filter_map(|(range, name)| {
        highlight_style(name, cx).map(|style| (range.start + shift..range.end + shift, style))
    }));
    let text = match lead {
        Some((lead, _)) => format!("{lead}{}", line.text),
        None => line.text.clone(),
    };
    StyledText::new(text).with_highlights(highlights)
}

/// The style for a highlight name: the theme's, or for a diff's lines the
/// GitHub themes' colours, which the kit's highlight theme has no names
/// for (`markup.inserted`, `markup.deleted`, `meta.diff.range`,
/// `meta.diff.header` in Shiki's `github-light` and `github-dark`).
pub(super) fn highlight_style(name: &str, cx: &App) -> Option<HighlightStyle> {
    let Some(diff) = name.strip_prefix("diff.") else {
        return cx.theme().highlight_theme.style.syntax.style(name);
    };
    let dark = cx.theme().is_dark();
    let pick = |light: u32, dark_value: u32| {
        gpui_kit::Hsla::from(gpui_kit::rgb(if dark { dark_value } else { light }))
    };
    Some(match diff {
        "inserted" => HighlightStyle {
            color: Some(pick(0x22863a, 0x85e89d)),
            background_color: Some(pick(0xf0fff4, 0x144620)),
            ..Default::default()
        },
        "deleted" => HighlightStyle {
            color: Some(pick(0xb31d28, 0xfdaeb7)),
            background_color: Some(pick(0xffeef0, 0x86181d)),
            ..Default::default()
        },
        "range" => HighlightStyle {
            color: Some(pick(0x6f42c1, 0xb392f0)),
            font_weight: Some(gpui_kit::FontWeight::BOLD),
            ..Default::default()
        },
        "header" => HighlightStyle {
            color: Some(pick(0x005cc5, 0x79b8ff)),
            ..Default::default()
        },
        _ => return None,
    })
}

/// The syntax for a fence's language, or `None` when it has none to
/// highlight with.
fn syntax(language: &str) -> Option<&'static SyntaxReference> {
    let language = language.trim().to_lowercase();
    let token = match language.as_str() {
        "text" | "txt" | "plaintext" | "plain" => return None,
        "shell" | "zsh" | "console" | "shellscript" => "bash",
        "golang" => "go",
        "c++" => "cpp",
        "c#" | "csharp" => "cs",
        "jsonc" | "json5" => "json",
        other => other,
    };
    syntaxes()
        .find_syntax_by_token(token)
        .filter(|syntax| syntax.name != "Plain Text")
}

/// Highlight names for each line of `code`.
fn highlight(syntax: &SyntaxReference, code: &str) -> Vec<Vec<(Range<usize>, &'static str)>> {
    let syntaxes = syntaxes();
    let rust = syntax.name == "Rust";
    let mut parser = ParseState::new(syntax);
    let mut scopes = ScopeStack::new();
    let mut names = std::collections::HashMap::<Scope, Option<&'static str>>::new();
    let mut lines = Vec::new();
    for raw in code.split('\n') {
        let line = format!("{raw}\n");
        let mut spans: Vec<(Range<usize>, &'static str)> = Vec::new();
        let mut add = |range: Range<usize>, name: &'static str| match spans.last_mut() {
            Some((last, last_name)) if last.end == range.start && *last_name == name => {
                last.end = range.end;
            }
            _ => spans.push((range, name)),
        };
        let mut push = |range: Range<usize>, scopes: &ScopeStack| {
            let range = range.start.min(raw.len())..range.end.min(raw.len());
            if range.is_empty() {
                return;
            }
            let name = scopes
                .scopes
                .iter()
                .rev()
                .find_map(|scope| *names.entry(*scope).or_insert_with(|| github_name(*scope)));
            match name {
                Some(name) => add(range, name),
                None if rust => {
                    for (token, name) in rust_tokens(raw, range) {
                        add(token, name);
                    }
                }
                None => {}
            }
        };
        if let Ok(operations) = parser.parse_line(&line, syntaxes) {
            let mut cursor = 0;
            for (index, operation) in operations {
                push(cursor..index, &scopes);
                let _ = scopes.apply(&operation);
                cursor = index;
            }
            push(cursor..line.len(), &scopes);
        }
        lines.push(spans);
    }
    lines
}

/// Names for the Rust text bat's grammar leaves unmarked, as Shiki's
/// grammar marks it: `self` as the language's variable, capitalised names
/// as types (all capitals as constants), a name before `(` as a function,
/// and `:`, `::`, `->` and `.` as operators.
fn rust_tokens(raw: &str, range: Range<usize>) -> Vec<(Range<usize>, &'static str)> {
    let text = &raw[range.clone()];
    let mut tokens = Vec::new();
    let mut chars = text.char_indices().peekable();
    while let Some((start, ch)) = chars.next() {
        let word = ch == '_' || ch.is_alphanumeric();
        let mut end = start + ch.len_utf8();
        while let Some(&(next, following)) = chars.peek() {
            let same = if word {
                following == '_' || following.is_alphanumeric()
            } else {
                matches!((ch, following), (':', ':') | ('-', '>')) && next == start + ch.len_utf8()
            };
            if !same {
                break;
            }
            end = next + following.len_utf8();
            chars.next();
        }
        let token = &text[start..end];
        let after = raw[range.start + end..].trim_start();
        let name = if word {
            let first = token.chars().next().unwrap_or_default();
            if token == "self" {
                Some("constant")
            } else if first.is_uppercase() {
                Some(if token.chars().any(char::is_lowercase) {
                    "type"
                } else {
                    "constant"
                })
            } else if after.starts_with('(') && !first.is_ascii_digit() {
                Some("function")
            } else {
                None
            }
        } else {
            matches!(token, ":" | "::" | "->" | ".").then_some("operator")
        };
        if let Some(name) = name {
            tokens.push((range.start + start..range.start + end, name));
        }
    }
    tokens
}

/// bat's syntaxes, read once on the first highlight.
fn syntaxes() -> &'static SyntaxSet {
    static SYNTAXES: LazyLock<SyntaxSet> = LazyLock::new(two_face::syntax::extra_newlines);
    &SYNTAXES
}

/// The theme's highlight name for a TextMate scope, following the GitHub
/// themes' rules (comment; string; constant, `variable.language` and
/// `support`; keyword and storage; entity; tag), or `None` to let the
/// enclosing scope decide. A library call (`support.function`) is a
/// function, as Shiki's grammars mark it.
fn github_name(scope: Scope) -> Option<&'static str> {
    let scope = scope.build_string();
    let is = |prefix: &str| {
        scope == prefix
            || scope
                .strip_prefix(prefix)
                .is_some_and(|rest| rest.starts_with('.'))
    };
    Some(
        if is("markup.deleted")
            || is("meta.diff.header.from-file")
            || is("punctuation.definition.deleted")
        {
            "diff.deleted"
        } else if is("markup.inserted")
            || is("meta.diff.header.to-file")
            || is("punctuation.definition.inserted")
        {
            "diff.inserted"
        } else if is("meta.diff.range") {
            "diff.range"
        } else if is("meta.diff.header") {
            "diff.header"
        } else if scope.ends_with(".shell") && is("support.function") {
            // Shiki's shell grammar marks a builtin (`printf`) as
            // `support.function.builtin`, which the GitHub themes colour as
            // `support`.
            "constant"
        } else if is("variable.parameter.option.shell") {
            // `constant.other.option` in Shiki's shell grammar.
            "constant"
        } else if is("meta.function-call.arguments.shell") {
            // A command's plain arguments: `string.unquoted.argument.shell`
            // in Shiki's shell grammar.
            "string"
        } else if is("comment") {
            "comment"
        } else if is("string.regexp") {
            "string.regex"
        } else if is("string") {
            "string"
        } else if is("constant.character.escape") {
            "string.escape"
        } else if is("constant.numeric") {
            "number"
        } else if is("support.function") {
            "function"
        } else if is("constant")
            || is("variable.other.constant")
            || is("variable.language")
            || is("support")
            || is("meta.property-name")
        {
            "constant"
        } else if is("keyword.operator") {
            "operator"
        } else if is("keyword") || is("storage") {
            "keyword"
        } else if is("entity.name.tag") {
            "tag"
        } else if is("entity.name.function") || is("variable.function") {
            "function"
        } else if is("entity") {
            "type"
        } else {
            return None;
        },
    )
}

/// `raw` with its tabs set out to the next stop, and `spans` moved with it.
fn expand_tabs(raw: &str, spans: Vec<(Range<usize>, &'static str)>) -> Line {
    if !raw.contains('\t') {
        return Line {
            text: raw.to_owned(),
            spans,
        };
    }
    let mut text = String::with_capacity(raw.len() + TAB_WIDTH);
    let mut moved = vec![0; raw.len() + 1];
    let mut column = 0;
    for (index, ch) in raw.char_indices() {
        moved[index] = text.len();
        if ch == '\t' {
            let width = TAB_WIDTH - column % TAB_WIDTH;
            text.extend(std::iter::repeat_n(' ', width));
            column += width;
        } else {
            text.push(ch);
            column += 1;
        }
    }
    moved[raw.len()] = text.len();
    let spans = spans
        .into_iter()
        .map(|(range, name)| (moved[range.start]..moved[range.end], name))
        .collect();
    Line { text, spans }
}

/// The card of the code block `node`.
pub fn render(node: &MarkdownNode, _window: &mut Window, cx: &mut App) -> AnyElement {
    card(node, false, cx)
}

/// The card in a message that holds a table, where it spans the column.
pub fn render_wide(node: &MarkdownNode, _window: &mut Window, cx: &mut App) -> AnyElement {
    card(node, true, cx)
}

fn card(node: &MarkdownNode, wide: bool, cx: &mut App) -> AnyElement {
    let Some(code) = node.data::<Code>() else {
        return div().into_any_element();
    };
    let base = format!(
        "transcript-code-{}",
        node.source_range().map_or(0, |range| range.start)
    );
    let id = |part: &str| SharedString::from(format!("{base}-{part}"));
    let theme = cx.theme();
    let muted = theme.muted_foreground;
    let wrap = CodeWrap::get(cx);
    let label = code.label();
    let button = |name: &str, icon: Icon, tooltip: String| {
        Button::new(id(name))
            .custom(
                ButtonCustomVariant::new(cx)
                    .color(theme.sidebar.opacity(0.8))
                    .hover(theme.sidebar.opacity(0.8))
                    .active(theme.sidebar.opacity(0.8))
                    .foreground(muted)
                    .hover_foreground(theme.foreground)
                    .shadow(false),
            )
            .small()
            .rounded(px(BODY_RADIUS))
            .icon(icon.size(px(BUTTON_ICON)))
            .accessibility_label(shared(tooltip.clone()))
            .tooltip(shared(tooltip))
    };
    let wrap_button = button(
        "wrap",
        lucide("text-wrap"),
        if wrap {
            t!("transcript.wrap_disable")
        } else {
            t!("transcript.wrap_enable")
        }
        .to_string(),
    )
    .accessibility_label(shared(t!("transcript.wrap_toggle")))
    .toggled(wrap)
    .on_click(move |_, window, cx| {
        cx.set_global(CodeWrap(!wrap));
        window.refresh();
    });
    let shell_button = code.is_shell().then(|| {
        button(
            "shell",
            Icon::new(IconName::Play),
            t!("transcript.open_in_shell").to_string(),
        )
        .disabled(true)
    });
    // The block's code as written, never the lines drawn: tabs and
    // trailing spaces stay, and wrapping changes nothing.
    let copy_button = CopyButton::new(
        id("copy"),
        button(
            "copy",
            Icon::new(IconName::Copy),
            t!("transcript.copy_code").to_string(),
        ),
        code.copy_text(),
        shared(t!("transcript.copied")),
    );
    let (file_name, contents) = (code.file_name(), code.copy_text());
    let download_button = button(
        "download",
        lucide("download"),
        t!("transcript.download_file").to_string(),
    )
    .on_click(move |_, window, cx| download(file_name.clone(), contents.clone(), window, cx));
    let header = l10n::row(cx)
        .h(px(HEADER))
        .items_center()
        .justify_between()
        .text_size(px(HEADER_TEXT))
        .text_color(muted)
        .child(
            div()
                .id(id("language"))
                .test_support()
                .aria_label(shared(label.clone()))
                .min_w_0()
                .truncate()
                .ms(px(LABEL_INSET), cx)
                .font_family(theme.mono_font_family.clone())
                .child(label.clone()),
        )
        .child(
            l10n::row(cx)
                .flex_shrink_0()
                .items_center()
                .gap(px(BUTTON_GAP))
                .pe(px(BUTTONS_INSET), cx)
                .child(Revealed::new(id("wrap"), wrap_button))
                .children(shell_button)
                .child(copy_button)
                .child(Revealed::new(id("download"), download_button)),
        );
    let text = code_text_color(cx);
    let number_color = muted.opacity(GUTTER_ALPHA);
    let lines = code.lines.iter().enumerate().map(|(index, line)| {
        let number = index + 1;
        let highlights: Vec<(Range<usize>, HighlightStyle)> = line
            .spans
            .iter()
            .filter_map(|(range, name)| {
                highlight_style(name, cx).map(|style| (range.clone(), style))
            })
            .collect();
        let content = StyledText::new(line.text.clone()).with_highlights(highlights);
        // The code reads left to right in either direction, its numbers
        // before it (D11-1).
        h_flex()
            .w_full()
            .items_start()
            .min_h(px(CODE_LINE))
            .child(
                div()
                    .id(id(&format!("number-{number}")))
                    .test_support()
                    .aria_label(shared(number.to_string()))
                    .flex_shrink_0()
                    .w(px(GUTTER))
                    .mr(px(GUTTER_GAP))
                    .text_size(px(HEADER_TEXT))
                    .text_color(number_color)
                    .text_right()
                    .child(number.to_string()),
            )
            .child(
                div()
                    .id(id(&format!("line-{number}")))
                    .test_support()
                    .aria_label(shared(line.text.clone()))
                    .text_left()
                    .map(|line| {
                        if wrap {
                            line.flex_1().min_w_0()
                        } else {
                            line.flex_shrink_0().whitespace_nowrap()
                        }
                    })
                    .child(content),
            )
    });
    let body = v_flex()
        .id(id("lines"))
        .test_support()
        .w_full()
        .when(!wrap, |lines| lines.overflow_x_scroll())
        .font_family(theme.mono_font_family.clone())
        .text_size(px(CODE_TEXT))
        .line_height(px(CODE_LINE))
        .text_color(text)
        .children(lines);
    v_flex()
        .id(SharedString::from(base.clone()))
        .test_support()
        .role(Role::Group)
        .aria_label(shared(if label.is_empty() {
            t!("transcript.code").to_string()
        } else {
            label
        }))
        .map(|card| {
            if wide {
                card.w_full()
            } else {
                card.w(px(CARD_WIDTH)).max_w_full()
            }
        })
        .gap(px(CARD_GAP))
        .p(px(CARD_PADDING))
        .rounded(px(CARD_RADIUS))
        .border_1()
        .border_color(theme.border)
        .bg(theme.sidebar)
        .child(header)
        .child(
            div()
                .w_full()
                .p(px(BODY_PADDING))
                .rounded(px(BODY_RADIUS))
                .border_1()
                .border_color(theme.border)
                .bg(theme.background)
                .child(body),
        )
        .into_any_element()
}

/// The code's own colour where no highlight colours it.
fn code_text_color(cx: &App) -> gpui_kit::Hsla {
    crate::theme::AppColors::of(cx).code_foreground
}

/// Saves `contents` where the viewer picks, under `file_name` unless they
/// change it (Streamdown's "Download file").
fn download(file_name: String, contents: String, window: &mut Window, cx: &mut App) {
    let directory = directories::UserDirs::new()
        .and_then(|dirs| dirs.download_dir().map(PathBuf::from))
        .or_else(|| directories::BaseDirs::new().map(|dirs| dirs.home_dir().to_owned()))
        .unwrap_or_default();
    let picked = cx.prompt_for_new_path(&directory, Some(&file_name));
    window
        .spawn(cx, async move |cx| {
            let Ok(Ok(Some(path))) = picked.await else {
                return;
            };
            let written = cx
                .background_spawn(async move { std::fs::write(&path, contents) })
                .await;
            if let Err(error) = written {
                cx.update(|window, cx| {
                    window.push_notification(
                        shared(t!("transcript.download_failed", error = error.to_string())),
                        cx,
                    )
                })
                .ok();
            }
        })
        .detach();
}

/// The file extension Streamdown names a download with, by language
/// (`languageExtensionMap`, streamdown 2.5.0), sorted by language.
const EXTENSIONS: &[(&str, &str)] = &include!("code_extensions.rs");

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_shell_command_reads_as_shikis_shell_grammar_colours_it() {
        let names = |code: &str| -> Vec<(String, &'static str)> {
            highlight_lines("bash", code)
                .into_iter()
                .flat_map(|line| {
                    line.spans
                        .into_iter()
                        .map(move |(range, name)| (line.text[range].trim().to_owned(), name))
                })
                .filter(|(text, _)| !text.is_empty())
                .collect()
        };
        let cat = names("cat notes.md");
        assert!(cat.contains(&("cat".into(), "function")), "{cat:?}");
        assert!(cat.contains(&("notes.md".into(), "string")), "{cat:?}");
        let printf = names("printf x");
        assert!(
            printf.contains(&("printf".into(), "constant")),
            "{printf:?}"
        );
        let option = names("cargo test -p sse");
        assert!(option.contains(&("-p".into(), "constant")), "{option:?}");
    }

    #[test]
    fn a_diff_reads_in_the_github_diff_colours() {
        let lines = highlight_lines("diff", "@@\n-old\n+new");
        assert!(
            lines[1]
                .spans
                .iter()
                .any(|(_, name)| *name == "diff.deleted")
        );
        assert!(
            lines[2]
                .spans
                .iter()
                .any(|(_, name)| *name == "diff.inserted")
        );
    }

    fn names(code: &Code, line: usize) -> Vec<(&str, &'static str)> {
        code.lines[line]
            .spans
            .iter()
            .map(|(range, name)| (&code.lines[line].text[range.clone()], *name))
            .collect()
    }

    #[test]
    fn code_rust_takes_the_github_token_families() {
        let code = Code::new(
            Some("rust".into()),
            "pub const LIMIT: u64 = 45; // seconds\nlet s = \"x\";".into(),
        );
        let first = names(&code, 0);
        assert!(first.contains(&("pub", "keyword")), "{first:?}");
        assert!(first.contains(&("45", "number")), "{first:?}");
        assert!(
            first
                .iter()
                .any(|(text, name)| text.contains("seconds") && *name == "comment"),
            "{first:?}"
        );
        assert!(
            names(&code, 1)
                .iter()
                .any(|(text, name)| text.contains('x') && *name == "string"),
            "{:?}",
            names(&code, 1)
        );
    }

    #[test]
    fn code_the_designs_rust_block_takes_shikis_token_colours() {
        let code = Code::new(
            Some("rust".into()),
            [
                "pub const SSE_STALL_TIMEOUT: Duration = Duration::from_secs(45);",
                "pub fn on_bytes(&mut self, now: Instant) {",
                "    self.last_bytes = now; // any frame",
                "pub fn is_stalled(&self, now: Instant) -> bool {",
                "    now.duration_since(self.last_bytes) >= SSE_STALL_TIMEOUT",
            ]
            .join("\n"),
        );
        let (k, o, c, t, f) = ("keyword", "operator", "constant", "type", "function");
        let expected: [&[(&str, &str)]; 5] = [
            &[
                ("pub", k),
                ("const", k),
                ("SSE_STALL_TIMEOUT", c),
                (":", o),
                ("Duration", t),
                ("=", o),
                ("Duration", t),
                ("::", o),
                ("from_secs", f),
                ("45", "number"),
            ],
            &[
                ("pub", k),
                ("fn", k),
                ("on_bytes", f),
                ("&", o),
                ("mut", k),
                ("self", c),
                (":", o),
                ("Instant", t),
            ],
            &[("self", c), (".", o), ("=", o), ("// any frame", "comment")],
            &[
                ("pub", k),
                ("fn", k),
                ("is_stalled", f),
                ("&", o),
                ("self", c),
                (":", o),
                ("Instant", t),
                ("->", o),
                ("bool", k),
            ],
            &[
                (".", o),
                ("duration_since", f),
                ("self", c),
                (".", o),
                (">=", o),
                ("SSE_STALL_TIMEOUT", c),
            ],
        ];
        for (index, expected) in expected.iter().enumerate() {
            let found: Vec<(&str, &str)> = names(&code, index)
                .into_iter()
                .map(|(text, name)| (text.trim(), name))
                .collect();
            assert_eq!(found, *expected, "line {}", index + 1);
        }
    }

    #[test]
    fn code_unknown_unlabelled_and_text_stay_plain() {
        for language in [Some("frobnicate"), None, Some("text"), Some("")] {
            let code = Code::new(language.map(Into::into), "frob x := 1 -> y".into());
            assert!(code.lines.iter().all(|line| line.spans.is_empty()));
            assert_eq!(code.lines[0].text, "frob x := 1 -> y");
        }
    }

    #[test]
    fn code_tabs_are_set_out_and_spans_follow_them() {
        let code = Code::new(Some("python".into()), "def f():\n\treturn 1".into());
        assert_eq!(code.lines[1].text, "    return 1");
        assert!(names(&code, 1).contains(&("return", "keyword")));
        assert_eq!(code.code, "def f():\n\treturn 1");
        assert_eq!(code.copy_text(), "def f():\n\treturn 1\n");
    }

    #[test]
    fn code_download_names_follow_streamdown() {
        let name =
            |language: Option<&str>| Code::new(language.map(Into::into), String::new()).file_name();
        assert_eq!(name(Some("rust")), "file.rs");
        assert_eq!(name(Some("Python")), "file.py");
        assert_eq!(name(Some("bash")), "file.sh");
        assert_eq!(name(Some("frobnicate")), "file.txt");
        assert_eq!(name(None), "file.txt");
        assert!(EXTENSIONS.windows(2).all(|pair| pair[0].0 < pair[1].0));
    }
}
