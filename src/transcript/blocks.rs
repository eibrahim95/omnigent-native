//! Markdown blocks the transcript lays out itself, so they follow the
//! reading direction and the official look where GPUI Kit's text view
//! draws them left to right or in its own style: lists and task lists,
//! tables in their card, and, right to left, paragraphs with inline code.
//! Each block's inner text is still drawn by a text view of its own.

use std::ops::Range;

use gpui_kit::base::LogicalStyledExt as _;
use gpui_kit::base::text::{
    MarkdownNode, MarkdownParseContext, TextView,
    markdown_ast::{AlignKind, Node},
};
use gpui_kit::component::{ActiveTheme as _, Icon, IconName, v_flex};
use gpui_kit::{
    AnyElement, App, FontStyle, FontWeight, InteractiveElement as _, InteractiveText, IntoElement,
    ParentElement as _, Role, SharedString, StatefulInteractiveElement as _, StrikethroughStyle,
    Styled as _, StyledText, TestSupportExt as _, TextRun, Toggled, UnderlineStyle, Window, div,
    font, prelude::FluentBuilder as _, px,
};
use rust_i18n::t;

use super::markdown::{self, Inside};
use crate::l10n;
use crate::theme::AppColors;

pub const LIST: &str = "transcript-list";
pub const TABLE: &str = "transcript-table";
pub const PARAGRAPH: &str = "transcript-paragraph";
pub const HEADING: &str = "transcript-heading";
pub const PROSE: &str = "transcript-prose";

/// Lists: `padding-inline-start: 21px` with outside markers, `li` padding
/// 0.2em above and below, markers muted; a loose item's blocks 1em apart.
const LIST_INDENT: f32 = 21.;
const MARKER_GAP: f32 = 6.3;
const ITEM_PADDING: f32 = 2.8;
const ITEM_LINE: f32 = 22.4;
const LOOSE_GAP: f32 = 16.;
/// A task's box: Chromium's disabled checkbox, 13 px with a 1 px border,
/// radius 2, centred on the line, 10 px before its label.
const TASK_BOX: f32 = 13.;
const TASK_RADIUS: f32 = 2.;
const TASK_GAP: f32 = 10.;
const TASK_CHECK: f32 = 10.;
/// A table's card (`rounded-lg border bg-sidebar p-2`).
const TABLE_RADIUS: f32 = 8.;
const TABLE_PADDING: f32 = 8.;
/// A paragraph's text (14 px on 22.4) and its links' underline at 55%.
const TEXT_SIZE: f32 = 14.;
const TEXT_LINE: f32 = 22.4;
const LINK_UNDERLINE_ALPHA: f32 = 0.55;

/// A block's own Markdown, when it reads the same on its own: not inside a
/// quote, whose markers its later lines carry.
fn own_source(node: &Node, cx: &MarkdownParseContext<'_>) -> Option<String> {
    let source = cx.node_source(node)?;
    source
        .lines()
        .all(|line| !line.trim_start().starts_with('>'))
        .then(|| source.to_owned())
}

/// A block nested in a list item, with the item's indent taken off its
/// later lines so it reads the same on its own.
fn nested_source(node: &Node, cx: &MarkdownParseContext<'_>) -> Option<String> {
    let source = cx.node_source(node)?;
    let indent = node.position()?.start.column.saturating_sub(1);
    let mut lines = source.split('\n');
    let mut out = lines.next().unwrap_or_default().to_owned();
    for line in lines {
        let strip = line
            .char_indices()
            .take_while(|(at, ch)| *at < indent && *ch == ' ')
            .count();
        out.push('\n');
        out.push_str(&line[strip..]);
    }
    Some(out)
}

struct List {
    ordered: bool,
    start: u32,
    items: Vec<Item>,
}

struct Item {
    checked: Option<bool>,
    spread: bool,
    blocks: Vec<SharedString>,
}

/// Claims a list, to lay out its markers on the reading start edge.
pub fn parse_list(node: &Node, cx: &MarkdownParseContext<'_>) -> Option<MarkdownNode> {
    let Node::List(list) = node else {
        return None;
    };
    let source = own_source(node, cx)?;
    let items = list
        .children
        .iter()
        .filter_map(|child| match child {
            Node::ListItem(item) => Some(Item {
                checked: item.checked,
                spread: item.spread,
                blocks: item
                    .children
                    .iter()
                    .filter_map(|block| nested_source(block, cx))
                    .map(SharedString::from)
                    .collect(),
            }),
            _ => None,
        })
        .collect();
    let list = List {
        ordered: list.ordered,
        start: list.start.unwrap_or(1),
        items,
    };
    Some(
        MarkdownNode::new(LIST, list)
            .text(source.clone())
            .markdown(source),
    )
}

pub fn render_list(node: &MarkdownNode, _window: &mut Window, cx: &mut App) -> AnyElement {
    let Some(list) = node.data::<List>() else {
        return div().into_any_element();
    };
    let base = format!(
        "transcript-list-{}",
        node.source_range().map_or(0, |range| range.start)
    );
    let muted = cx.theme().muted_foreground;
    let rtl = l10n::is_rtl(cx);
    let items = list.items.iter().enumerate().map(|(index, item)| {
        let id = format!("{base}-item-{index}");
        let marker = match item.checked {
            Some(_) => String::new(),
            None if list.ordered => format!("{}.", list.start as usize + index),
            None => "•".to_owned(),
        };
        let blocks = item.blocks.iter().enumerate().map(|(at, block)| {
            markdown::styled(
                TextView::markdown(SharedString::from(format!("{id}-{at}")), block.clone()),
                Inside::List,
                cx,
            )
        });
        let content = v_flex()
            .flex_1()
            .min_w_0()
            .when(item.spread, |content| content.gap(px(LOOSE_GAP)))
            .children(blocks);
        l10n::row(cx)
            .id(SharedString::from(id.clone()))
            .test_support()
            .role(Role::ListItem)
            .w_full()
            .items_start()
            .py(px(ITEM_PADDING))
            .child(
                div()
                    .id(SharedString::from(format!("{id}-marker")))
                    .test_support()
                    .aria_label(SharedString::from(marker.clone()))
                    .flex_shrink_0()
                    .w(px(LIST_INDENT))
                    .line_height(px(ITEM_LINE))
                    .text_color(muted)
                    .map(|marker| {
                        if rtl {
                            marker.pl(px(MARKER_GAP)).text_left()
                        } else {
                            marker.pr(px(MARKER_GAP)).text_right()
                        }
                    })
                    .child(marker),
            )
            .when_some(item.checked, |row, checked| {
                row.child(task_box(&format!("{id}-task"), checked, cx))
            })
            .child(content)
    });
    v_flex()
        .id(SharedString::from(base.clone()))
        .test_support()
        .role(Role::List)
        .w_full()
        .children(items)
        .into_any_element()
}

/// The read-only box of a task item, as Chromium draws a disabled one.
fn task_box(id: &str, checked: bool, cx: &App) -> impl IntoElement {
    let colors = AppColors::of(cx);
    let (fill, border) = if checked {
        (colors.task_checked, colors.task_checked_border)
    } else {
        (colors.task_box, colors.task_border)
    };
    div()
        .id(SharedString::from(id.to_owned()))
        .test_support()
        .role(Role::CheckBox)
        .aria_label(t!("transcript.task").to_string())
        .aria_toggled(if checked {
            Toggled::True
        } else {
            Toggled::False
        })
        .flex_shrink_0()
        .mt(px((ITEM_LINE - TASK_BOX) / 2.))
        .me(px(TASK_GAP), cx)
        .size(px(TASK_BOX))
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(TASK_RADIUS))
        .border_1()
        .border_color(border)
        .bg(fill)
        .when(checked, |checkbox| {
            checkbox.child(
                Icon::new(IconName::Check)
                    .size(px(TASK_CHECK))
                    .text_color(colors.task_check),
            )
        })
}

struct Table {
    align: Vec<AlignKind>,
    rows: Vec<Vec<String>>,
}

impl Table {
    /// The table as Markdown, its columns in reading order and, right to
    /// left, its cells set from the right.
    fn markdown(&self, rtl: bool) -> String {
        let order = |cells: Vec<String>| -> Vec<String> {
            if rtl {
                cells.into_iter().rev().collect()
            } else {
                cells
            }
        };
        let row = |cells: Vec<String>| format!("| {} |", order(cells).join(" | "));
        let mut lines = Vec::with_capacity(self.rows.len() + 1);
        let mut rows = self.rows.iter();
        if let Some(head) = rows.next() {
            lines.push(row(head.clone()));
            let align = self
                .align
                .iter()
                .map(|align| {
                    match (align, rtl) {
                        (AlignKind::Left, false) | (AlignKind::Right, true) => ":--",
                        (AlignKind::Right, false) | (AlignKind::Left, true) => "--:",
                        (AlignKind::Center, _) => ":-:",
                        (AlignKind::None, false) => "---",
                        (AlignKind::None, true) => "--:",
                    }
                    .to_owned()
                })
                .collect();
            lines.push(row(align));
        }
        lines.extend(rows.map(|cells| row(cells.clone())));
        lines.join("\n")
    }
}

/// Claims a table, to draw it in the official card with its columns in
/// reading order.
pub fn parse_table(node: &Node, cx: &MarkdownParseContext<'_>) -> Option<MarkdownNode> {
    let Node::Table(table) = node else {
        return None;
    };
    let source = own_source(node, cx)?;
    let rows = table
        .children
        .iter()
        .filter_map(|row| match row {
            Node::TableRow(row) => Some(
                row.children
                    .iter()
                    .map(|cell| cell_source(cell, cx))
                    .collect::<Vec<_>>(),
            ),
            _ => None,
        })
        .collect();
    let table = Table {
        align: table.align.clone(),
        rows,
    };
    Some(
        MarkdownNode::new(TABLE, table)
            .text(source.clone())
            .markdown(source),
    )
}

/// A cell's Markdown, from its first inline node to its last.
fn cell_source(cell: &Node, cx: &MarkdownParseContext<'_>) -> String {
    let Some(children) = cell.children() else {
        return String::new();
    };
    let start = children
        .first()
        .and_then(Node::position)
        .map(|at| at.start.offset);
    let end = children
        .last()
        .and_then(Node::position)
        .map(|at| at.end.offset);
    match (start, end) {
        (Some(start), Some(end)) => cx.source().get(start..end).unwrap_or_default().to_owned(),
        _ => String::new(),
    }
}

/// The table on the sidebar colour inside a bordered card. Its Copy table,
/// Download table and View fullscreen buttons are left out (D11-8).
pub fn render_table(node: &MarkdownNode, _window: &mut Window, cx: &mut App) -> AnyElement {
    let Some(table) = node.data::<Table>() else {
        return div().into_any_element();
    };
    let id = format!(
        "transcript-table-{}",
        node.source_range().map_or(0, |range| range.start)
    );
    let theme = cx.theme();
    let text = table.markdown(l10n::is_rtl(cx));
    div()
        .id(SharedString::from(id.clone()))
        .test_support()
        .role(Role::Table)
        .w_full()
        .p(px(TABLE_PADDING))
        .rounded(px(TABLE_RADIUS))
        .border_1()
        .border_color(theme.border)
        .bg(theme.sidebar)
        .child(markdown::styled(
            TextView::markdown(SharedString::from(format!("{id}-text")), text),
            Inside::Table,
            cx,
        ))
        .into_any_element()
}

#[derive(Clone, Copy, Default)]
struct Marks {
    bold: bool,
    italic: bool,
    strike: bool,
    code: bool,
}

struct Span {
    text: String,
    marks: Marks,
    link: Option<String>,
}

/// Claims a paragraph with inline code. GPUI Kit lays such a paragraph out
/// from the left edge only, so right to left the transcript draws it.
pub fn parse_paragraph(node: &Node, cx: &MarkdownParseContext<'_>) -> Option<MarkdownNode> {
    let Node::Paragraph(paragraph) = node else {
        return None;
    };
    if !paragraph.children.iter().any(has_code) {
        return None;
    }
    let source = cx.node_source(node)?.to_owned();
    let mut spans = Vec::new();
    for child in &paragraph.children {
        collect(child, Marks::default(), None, cx, &mut spans);
    }
    Some(
        MarkdownNode::new(PARAGRAPH, spans)
            .text(source.clone())
            .markdown(source),
    )
}

fn has_code(node: &Node) -> bool {
    matches!(node, Node::InlineCode(_))
        || node
            .children()
            .is_some_and(|children| children.iter().any(has_code))
}

fn collect(
    node: &Node,
    marks: Marks,
    link: Option<&str>,
    cx: &MarkdownParseContext<'_>,
    spans: &mut Vec<Span>,
) {
    let mut push = |text: String, marks: Marks| {
        spans.push(Span {
            text,
            marks,
            link: link.map(str::to_owned),
        });
    };
    match node {
        Node::Text(text) => push(soft_breaks(&text.value), marks),
        Node::InlineCode(code) => push(
            code.value.clone(),
            Marks {
                code: true,
                ..marks
            },
        ),
        Node::Break(_) => push("\n".to_owned(), marks),
        Node::Image(image) => push(
            t!("transcript.image_blocked", alt = image.alt).to_string(),
            marks,
        ),
        Node::ImageReference(image) => push(
            t!("transcript.image_blocked", alt = image.alt).to_string(),
            marks,
        ),
        Node::Html(_) => {}
        Node::Strong(strong) => {
            for child in &strong.children {
                collect(
                    child,
                    Marks {
                        bold: true,
                        ..marks
                    },
                    link,
                    cx,
                    spans,
                );
            }
        }
        Node::Emphasis(emphasis) => {
            for child in &emphasis.children {
                collect(
                    child,
                    Marks {
                        italic: true,
                        ..marks
                    },
                    link,
                    cx,
                    spans,
                );
            }
        }
        Node::Delete(delete) => {
            for child in &delete.children {
                collect(
                    child,
                    Marks {
                        strike: true,
                        ..marks
                    },
                    link,
                    cx,
                    spans,
                );
            }
        }
        Node::Link(target) => {
            let url = markdown::openable_url(&target.url).then_some(target.url.as_str());
            for child in &target.children {
                collect(child, marks, url, cx, spans);
            }
        }
        other => match other.children() {
            Some(children) => {
                for child in children {
                    collect(child, marks, link, cx, spans);
                }
            }
            None => {
                if let Some(text) = cx.node_source(other) {
                    push(text.to_owned(), marks);
                }
            }
        },
    }
}

/// Text drawn as the kit's text view draws a paragraph's text: each soft
/// break joins its lines with a space, or with nothing between two East
/// Asian wide characters (CSS Text 3 segment break transformation), and
/// each run of spaces and tabs folds to one space. Only a hard break
/// starts a new line.
fn soft_breaks(text: &str) -> String {
    let mut joined = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(end) = rest.find(['\r', '\n']) {
        let length = if rest[end..].starts_with("\r\n") {
            2
        } else {
            1
        };
        joined.push_str(&rest[..end]);
        rest = &rest[end + length..];
        let line = joined.trim_end_matches([' ', '\t']);
        let next = rest.trim_start_matches([' ', '\t']);
        if line.chars().next_back().is_some_and(is_wide) && next.chars().next().is_some_and(is_wide)
        {
            joined.truncate(line.len());
            rest = next;
        } else {
            joined.push(' ');
        }
    }
    joined.push_str(rest);
    let mut folded = String::with_capacity(joined.len());
    for ch in joined.chars() {
        if matches!(ch, ' ' | '\t') {
            if !folded.ends_with(' ') {
                folded.push(' ');
            }
        } else {
            folded.push(ch);
        }
    }
    folded
}

/// A character of a script written without spaces between words: East
/// Asian Width F, W or H in the Han, kana, Bopomofo and Yi blocks and in
/// full-width and CJK punctuation; not Hangul.
fn is_wide(ch: char) -> bool {
    matches!(
        u32::from(ch),
        0x2E80..=0x2FFF
            | 0x3000..=0x303E
            | 0x3041..=0x312F
            | 0x3190..=0x33FF
            | 0x3400..=0x4DBF
            | 0x4E00..=0xA4CF
            | 0xF900..=0xFAFF
            | 0xFE30..=0xFE4F
            | 0xFF01..=0xFF9F
            | 0xFFE0..=0xFFE6
            | 0x1AFF0..=0x1B2FF
            | 0x20000..=0x3FFFD
    )
}

pub fn render_paragraph(node: &MarkdownNode, _window: &mut Window, cx: &mut App) -> AnyElement {
    let Some(spans) = node.data::<Vec<Span>>() else {
        return div().into_any_element();
    };
    let theme = cx.theme();
    let code_background = AppColors::of(cx).code_background;
    let mut text = String::new();
    let mut runs = Vec::with_capacity(spans.len());
    let mut links: Vec<(Range<usize>, String)> = Vec::new();
    for span in spans {
        if span.text.is_empty() {
            continue;
        }
        let start = text.len();
        text.push_str(&span.text);
        let mut run_font = font(if span.marks.code {
            theme.mono_font_family.clone()
        } else {
            theme.font_family.clone()
        });
        if span.marks.bold {
            run_font.weight = FontWeight::SEMIBOLD;
        } else if span.link.is_some() {
            run_font.weight = FontWeight::MEDIUM;
        }
        if span.marks.italic {
            run_font.style = FontStyle::Italic;
        }
        let color = if span.link.is_some() {
            theme.link
        } else {
            theme.foreground
        };
        runs.push(TextRun {
            len: span.text.len(),
            font: run_font,
            color,
            background_color: span.marks.code.then_some(code_background),
            underline: span.link.as_ref().map(|_| UnderlineStyle {
                thickness: px(1.),
                color: Some(theme.link.opacity(LINK_UNDERLINE_ALPHA)),
                wavy: false,
            }),
            strikethrough: span.marks.strike.then(|| StrikethroughStyle {
                thickness: px(1.),
                color: Some(color),
            }),
        });
        if let Some(url) = &span.link {
            match links.last_mut() {
                Some((range, last)) if range.end == start && last == url => range.end = text.len(),
                _ => links.push((start..text.len(), url.clone())),
            }
        }
    }
    let id = format!(
        "transcript-paragraph-{}",
        node.source_range().map_or(0, |range| range.start)
    );
    let ranges = links.iter().map(|(range, _)| range.clone()).collect();
    let urls: Vec<String> = links.into_iter().map(|(_, url)| url).collect();
    let content = InteractiveText::new(
        SharedString::from(format!("{id}-text")),
        StyledText::new(text.clone()).with_runs(runs),
    )
    .on_click(ranges, move |index, _, cx| {
        if let Some(url) = urls.get(index) {
            cx.open_url(url);
        }
    });
    div()
        .id(SharedString::from(id))
        .test_support()
        .aria_label(SharedString::from(text))
        .w_full()
        .text_size(px(TEXT_SIZE))
        .line_height(px(TEXT_LINE))
        .map(|paragraph| {
            if l10n::is_rtl(cx) {
                paragraph.text_right()
            } else {
                paragraph.text_left()
            }
        })
        .child(content)
        .into_any_element()
}

/// Whether `node` starts its line, not inside a quote or a list item's
/// marker: only such a block is the message's own.
fn starts_line(node: &Node, cx: &MarkdownParseContext<'_>) -> bool {
    let Some(start) = node.position().map(|at| at.start.offset) else {
        return false;
    };
    let source = cx.source();
    let line = source[..start].rfind('\n').map_or(0, |at| at + 1);
    source[line..start].chars().all(|ch| ch == ' ')
}

/// What comes before a heading, for the space above it.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Before {
    Nothing,
    Heading(u8),
    Rule,
    Block,
}

/// What comes after a heading, for the space below it: nothing, a block
/// with a 16 px margin of its own (a quote, code, a table, a rule), or
/// text with none.
#[derive(Clone, Copy, Debug, PartialEq)]
enum After {
    Nothing,
    Spaced,
    Text,
}

struct Heading {
    level: u8,
    before: Before,
    after: After,
}

/// The level of an ATX heading line (`## x`).
fn atx_level(line: &str) -> Option<u8> {
    let line = line.trim_start();
    let hashes = line.chars().take_while(|ch| *ch == '#').count();
    let rest = &line[hashes..];
    ((1..=6).contains(&hashes) && (rest.is_empty() || rest.starts_with([' ', '\t'])))
        .then_some(hashes as u8)
}

/// A thematic break (`---`, `* * *`).
fn is_rule(line: &str) -> bool {
    let marks: String = line.chars().filter(|ch| !ch.is_whitespace()).collect();
    marks.len() >= 3
        && ['-', '*', '_']
            .iter()
            .any(|mark| marks.chars().all(|ch| ch == *mark))
}

fn before(source: &str) -> Before {
    let mut lines = source
        .lines()
        .rev()
        .skip_while(|line| line.trim().is_empty());
    let Some(last) = lines.next() else {
        return Before::Nothing;
    };
    let above = lines.next().filter(|line| !line.trim().is_empty());
    let trimmed = last.trim();
    if let Some(level) = atx_level(last) {
        return Before::Heading(level);
    }
    // A setext heading's underline.
    if above.is_some() && !trimmed.is_empty() && trimmed.chars().all(|ch| ch == '=') {
        return Before::Heading(1);
    }
    if above.is_some() && !trimmed.is_empty() && trimmed.chars().all(|ch| ch == '-') {
        return Before::Heading(2);
    }
    if is_rule(trimmed) {
        return Before::Rule;
    }
    Before::Block
}

fn after(source: &str) -> After {
    let Some(next) = source.lines().find(|line| !line.trim().is_empty()) else {
        return After::Nothing;
    };
    let trimmed = next.trim_start();
    let spaced = trimmed.starts_with(['>', '|'])
        || trimmed.starts_with("```")
        || trimmed.starts_with("~~~")
        || next.starts_with("    ")
        || next.starts_with('\t')
        || is_rule(trimmed);
    if spaced { After::Spaced } else { After::Text }
}

/// Claims a heading of the message's own, to give it the official space
/// around it (`margin-block: 1.6em 0.6em`, collapsing with its
/// neighbours'), which GPUI Kit's text view sets apart.
pub fn parse_heading(node: &Node, cx: &MarkdownParseContext<'_>) -> Option<MarkdownNode> {
    let Node::Heading(heading) = node else {
        return None;
    };
    if !starts_line(node, cx) {
        return None;
    }
    let position = node.position()?;
    let source = own_source(node, cx)?;
    let heading = Heading {
        level: heading.depth,
        before: before(cx.source().get(..position.start.offset)?),
        after: after(cx.source().get(position.end.offset..)?),
    };
    Some(
        MarkdownNode::new(HEADING, (heading, SharedString::from(source.clone())))
            .text(source.clone())
            .markdown(source),
    )
}

/// The official space above and below a heading of `size`, less what its
/// neighbours already leave: the text view leaves 16 px under each block
/// but the last, 22.4 px under a rule, and this heading's own text view
/// draws it with 0.6em under it.
fn heading_space(heading: &Heading, size: f32) -> (f32, f32) {
    const GAP: f32 = 16.;
    const RULE_SPACE: f32 = 22.4;
    let size_of = |level: u8| markdown::HEADINGS[(level.clamp(1, 4) - 1) as usize];
    let (above, below) = (1.6 * size, markdown::HEADING_BOTTOM * size);
    let top = match heading.before {
        Before::Nothing => 0.,
        Before::Heading(level) => above - markdown::HEADING_BOTTOM * size_of(level),
        Before::Rule => above - RULE_SPACE,
        Before::Block => above - GAP,
    }
    .max(0.);
    let (wanted, left) = match heading.after {
        After::Nothing => (0., 0.),
        After::Spaced => (below.max(GAP), GAP),
        After::Text => (below, GAP),
    };
    (top, wanted - below - left)
}

fn heading_view(node: &MarkdownNode, cx: &mut App) -> AnyElement {
    let Some((heading, source)) = node.data::<(Heading, SharedString)>() else {
        return div().into_any_element();
    };
    let size = markdown::HEADINGS[(heading.level.clamp(1, 4) - 1) as usize];
    let (top, bottom) = heading_space(heading, size);
    let at = node.source_range().map_or(0, |range| range.start);
    div()
        .w_full()
        .pt(px(top))
        .mb(px(bottom))
        .child(markdown::styled(
            TextView::markdown(
                SharedString::from(format!("transcript-heading-{at}")),
                source.clone(),
            ),
            Inside::List,
            cx,
        ))
        .into_any_element()
}

pub fn render_heading(node: &MarkdownNode, _window: &mut Window, cx: &mut App) -> AnyElement {
    heading_view(node, cx)
}

/// A block of prose in a message that holds a table: at most the prose
/// width, at the reading start edge.
fn prose(block: AnyElement, cx: &App) -> AnyElement {
    l10n::row(cx)
        .w_full()
        .child(
            div()
                .flex_1()
                .min_w_0()
                .max_w(markdown::prose_width(cx))
                .child(block),
        )
        .into_any_element()
}

pub fn render_prose_heading(node: &MarkdownNode, _window: &mut Window, cx: &mut App) -> AnyElement {
    let heading = heading_view(node, cx);
    prose(heading, cx)
}

pub fn render_prose_list(node: &MarkdownNode, window: &mut Window, cx: &mut App) -> AnyElement {
    let list = render_list(node, window, cx);
    prose(list, cx)
}

/// Claims a paragraph of a message that holds a table, to keep it to the
/// prose width while the message's cards span the column.
pub fn parse_prose(node: &Node, cx: &MarkdownParseContext<'_>) -> Option<MarkdownNode> {
    let Node::Paragraph(_) = node else {
        return None;
    };
    if !starts_line(node, cx) {
        return None;
    }
    let source = own_source(node, cx)?;
    Some(
        MarkdownNode::new(PROSE, SharedString::from(source.clone()))
            .text(source.clone())
            .markdown(source),
    )
}

pub fn render_prose(node: &MarkdownNode, _window: &mut Window, cx: &mut App) -> AnyElement {
    let Some(source) = node.data::<SharedString>() else {
        return div().into_any_element();
    };
    let at = node.source_range().map_or(0, |range| range.start);
    let text = markdown::styled(
        TextView::markdown(
            SharedString::from(format!("transcript-prose-{at}")),
            source.clone(),
        ),
        Inside::List,
        cx,
    );
    prose(text.into_any_element(), cx)
}

#[cfg(test)]
mod heading_tests {
    use super::*;

    #[test]
    fn blocks_a_heading_reads_what_is_around_it() {
        assert_eq!(before(""), Before::Nothing);
        assert_eq!(before("# Title\n\n"), Before::Heading(1));
        assert_eq!(before("text\n\n"), Before::Block);
        assert_eq!(before("text\n\n---\n\n"), Before::Rule);
        assert_eq!(before("Title\n===\n\n"), Before::Heading(1));
        assert_eq!(after("\n\n> quote"), After::Spaced);
        assert_eq!(after("\n\n```rust\nx\n```"), After::Spaced);
        assert_eq!(after("\ntext"), After::Text);
        assert_eq!(after("\n\n"), After::Nothing);
    }

    #[test]
    fn blocks_a_heading_gets_the_official_space() {
        let h2 = |before, after| {
            heading_space(
                &Heading {
                    level: 2,
                    before,
                    after,
                },
                19.6,
            )
        };
        let (top, bottom) = h2(Before::Heading(1), After::Text);
        assert!((top - (31.36 - 13.86)).abs() < 0.01, "{top}");
        assert!((bottom + 16.).abs() < 0.01, "{bottom}");
        let (top, bottom) = h2(Before::Nothing, After::Nothing);
        assert!(top == 0. && (bottom + 11.76).abs() < 0.01, "{bottom}");
        let (top, bottom) = h2(Before::Block, After::Spaced);
        assert!((top - 15.36).abs() < 0.01 && (bottom - (16. - 11.76 - 16.)).abs() < 0.01);
    }
}
