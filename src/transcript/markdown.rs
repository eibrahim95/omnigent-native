//! Message text as the official transcript renders it: Markdown through
//! Streamdown (`ChatMarkdown.tsx`), with the official element styles
//! (`index.css:2455-2526`), code blocks drawn as the official code card
//! ([`super::code`]), every image blocked (`rehype-harden`,
//! `allowedImagePrefixes: []`), and raw HTML shown as far as GPUI Kit's
//! text view formats it, never run.

use std::sync::LazyLock;

use gpui_kit::base::text::{
    InlineElement, InlineRenderContext, Link, MarkdownExtensions, MarkdownNode,
    MarkdownParseContext, MarkdownPlugin, TextView, TextViewStyle, markdown_ast::Node,
};
use gpui_kit::component::ActiveTheme as _;
use gpui_kit::{
    App, ElementId, FontWeight, HighlightStyle, InteractiveElement as _, IntoElement,
    ParentElement as _, Pixels, SharedString, StatefulInteractiveElement as _, StyleRefinement,
    Styled as _, TestSupportExt as _, Window, div, px, relative, rems,
};
use rust_i18n::t;

use super::{blocks, code};
use crate::l10n;
use crate::theme::AppColors;

/// Inline code: Geist Mono at 0.875em on `--code-bg`, `2px 6px`, radius 4.
const INLINE_CODE_TEXT: f32 = 12.25;
/// Headings 1.65, 1.4 and 1.2em of the 14 px text, 1.05em below that, on a
/// 1.35 line, 0.6em above what follows.
pub const HEADINGS: [f32; 4] = [23.1, 19.6, 16.8, 14.7];
const HEADING_LINE: f32 = 1.35;
pub const HEADING_BOTTOM: f32 = 0.6;
/// The room a list item adds to its line (`li` padding 0.2em, measured
/// 28px a row). GPUI Kit's list style reaches only the marker, which
/// sets the row's height.
const LIST_ITEM_PADDING: f32 = 2.8;
const LIST_LINE: f32 = 22.4;
/// A blocked image's note (`px-3 text-sm`).
const BLOCKED_IMAGE_TEXT: f32 = 13.;
const BLOCKED_IMAGE_INSET: f32 = 12.;
/// The blockquote's rule and indent (`border-s-4 ps-4`), the rule at 30%
/// of the muted colour.
const QUOTE_RULE: f32 = 4.;
const QUOTE_INDENT: f32 = 16.;
const QUOTE_RULE_ALPHA: f32 = 0.3;

/// A table's cells (`px-4 py-2`, 14 px on an 18.2 px line), radius 8.
const TABLE_RADIUS: f32 = 8.;
const TABLE_CELL_X: f32 = 16.;
const TABLE_CELL_Y: f32 = 8.;
const TABLE_TEXT: f32 = 14.;
const TABLE_LINE: f32 = 18.2;

/// Assistant prose (`max-w-[var(--chat-prose-width)]`, 80ch of the UI face).
pub const PROSE_WIDTH: f32 = 707.;
/// Message text (`text-message`, 14 px).
const TEXT: f32 = 14.;

/// Where a text view sits: a message, a message that holds a table (its
/// cards span the column, its prose keeps the prose width), a list item,
/// or a table's card, which draws the table itself.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Inside {
    Message,
    Wide,
    List,
    Table,
}

impl Inside {
    const ALL: [Inside; 4] = [Inside::Message, Inside::Wide, Inside::List, Inside::Table];

    fn index(self) -> usize {
        Self::ALL
            .iter()
            .position(|inside| *inside == self)
            .unwrap_or(0)
    }
}

/// The Markdown extensions, made once for each reading direction and
/// each place a text view sits.
static EXTENSIONS: LazyLock<[[MarkdownExtensions; 4]; 2]> =
    LazyLock::new(|| [false, true].map(|rtl| Inside::ALL.map(|inside| extensions(rtl, inside))));

fn extensions(rtl: bool, inside: Inside) -> MarkdownExtensions {
    let wide = inside == Inside::Wide;
    let mut extensions = MarkdownExtensions::default()
        .block_parser(code::parse)
        .block_renderer(
            code::NODE,
            if wide {
                code::render_wide
            } else {
                code::render
            },
        )
        .block_parser(blocks::parse_list)
        .block_renderer(
            blocks::LIST,
            if wide {
                blocks::render_prose_list
            } else {
                blocks::render_list
            },
        )
        .plugin(BlockedImage)
        .plugin(DroppedScript);
    if inside != Inside::Table {
        extensions = extensions
            .block_parser(blocks::parse_table)
            .block_renderer(blocks::TABLE, blocks::render_table);
    }
    if matches!(inside, Inside::Message | Inside::Wide) {
        extensions = extensions
            .block_parser(blocks::parse_heading)
            .block_renderer(
                blocks::HEADING,
                if wide {
                    blocks::render_prose_heading
                } else {
                    blocks::render_heading
                },
            );
    }
    if wide {
        extensions = extensions
            .block_parser(blocks::parse_prose)
            .block_renderer(blocks::PROSE, blocks::render_prose);
    }
    if rtl {
        extensions = extensions
            .block_parser(blocks::parse_paragraph)
            .block_renderer(blocks::PARAGRAPH, blocks::render_paragraph);
    }
    extensions
}

/// Whether `text` holds a GFM table outside its code: a row of cells and,
/// under it, the row of dashes that makes it a table.
pub fn holds_table(text: &str) -> bool {
    let mut fence: Option<(char, usize)> = None;
    let mut previous: Option<&str> = None;
    for line in text.lines() {
        let trimmed = line.trim_start();
        let marker = trimmed
            .chars()
            .next()
            .filter(|ch| matches!(ch, '`' | '~'))
            .map(|ch| (ch, trimmed.chars().take_while(|c| *c == ch).count()))
            .filter(|(_, count)| *count >= 3);
        match (fence, marker) {
            (None, Some(open)) => {
                fence = Some(open);
                previous = None;
                continue;
            }
            (Some((ch, count)), Some((mark, len))) if mark == ch && len >= count => {
                fence = None;
                previous = None;
                continue;
            }
            (Some(_), _) => continue,
            _ => {}
        }
        if is_delimiter_row(trimmed)
            && previous.is_some_and(|header| header.contains('|') && !header.trim().is_empty())
        {
            return true;
        }
        previous = Some(line);
    }
    false
}

/// `|---|:--:|`, `--- | ---`: the line under a table's header.
fn is_delimiter_row(line: &str) -> bool {
    let line = line.trim();
    let inner = line.trim_start_matches('|').trim_end_matches('|');
    let cells: Vec<&str> = inner.split('|').map(str::trim).collect();
    (line.contains('|') || cells.len() > 1)
        && !inner.is_empty()
        && cells.iter().all(|cell| {
            let cell = cell.trim_start_matches(':').trim_end_matches(':');
            !cell.is_empty() && cell.chars().all(|ch| ch == '-')
        })
}

/// The width of a space in message text. A browser lets the space a line
/// wraps after hang past the line's end; GPUI counts it, so a text row is
/// that much wider than its column to wrap where the official one does.
pub fn hanging_space(cx: &App) -> Pixels {
    let text = cx.text_system();
    let font = text.resolve_font(&gpui_kit::font(cx.theme().font_family.clone()));
    text.advance(font, px(TEXT), ' ')
        .map(|size| size.width)
        .unwrap_or_default()
}

/// The widest prose runs in a message that holds a table: the prose
/// width and the space that hangs past it.
pub fn prose_width(cx: &App) -> Pixels {
    px(PROSE_WIDTH) + hanging_space(cx)
}

/// Who wrote a message: the official user bubble keeps its single line
/// breaks (`remark-breaks`, `chatBubbleParts.tsx:1115-1127`); assistant
/// text folds them to a space, as Markdown does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Author {
    User,
    Assistant,
}

/// The view of a message's text; `wide` when the message holds a table.
pub fn view(
    id: impl Into<ElementId>,
    text: &str,
    author: Author,
    wide: bool,
    cx: &App,
) -> TextView {
    let text: SharedString = match author {
        Author::Assistant => text.to_owned().into(),
        Author::User => hard_breaks(text).into(),
    };
    let inside = if wide { Inside::Wide } else { Inside::Message };
    styled(TextView::markdown(id, text), inside, cx)
}

pub fn styled(view: TextView, inside: Inside, cx: &App) -> TextView {
    let rtl = l10n::is_rtl(cx);
    let extensions = &EXTENSIONS[usize::from(rtl)][inside.index()];
    let mut quote = blockquote(cx);
    if inside == Inside::Wide {
        quote = quote.max_w(prose_width(cx));
    }
    view.style(style(cx))
        .blockquote_style(quote)
        .selectable(true)
        .markdown_extensions(extensions.clone())
        .link(|link, _| openable(link).then(|| link.clone()))
}

/// The official element styles on this theme's colours.
fn style(cx: &App) -> TextViewStyle {
    let theme = cx.theme();
    let code_background = AppColors::of(cx).code_background;
    let mono = theme.mono_font_family.clone();
    TextViewStyle::default()
        .with_foreground(theme.foreground)
        .with_muted_foreground(theme.muted_foreground)
        .with_link(theme.link)
        .with_link_hover(theme.link_hover)
        .with_selection(theme.selection)
        .with_code_background(code_background)
        .with_border(theme.border)
        .with_paragraph_gap(rems(1.))
        .with_heading(|level| {
            let size = HEADINGS[(level.clamp(1, 4) - 1) as usize];
            let mut heading = StyleRefinement::default()
                .text_size(px(size))
                .line_height(relative(HEADING_LINE))
                .font_weight(FontWeight::SEMIBOLD);
            heading.padding.bottom = Some(px(size * HEADING_BOTTOM).into());
            heading
        })
        .with_inline_code(HighlightStyle {
            background_color: Some(code_background),
            ..Default::default()
        })
        .with_inline_code_style(
            StyleRefinement::default()
                .font_family(mono)
                .text_size(px(INLINE_CODE_TEXT))
                .bg(code_background)
                .px(px(6.))
                .py(px(2.))
                .rounded(px(4.)),
        )
        .with_list_style(
            StyleRefinement::default()
                .text_color(theme.muted_foreground)
                .line_height(px(LIST_LINE))
                .pb(px(LIST_ITEM_PADDING)),
        )
        .with_table(
            StyleRefinement::default()
                .rounded(px(TABLE_RADIUS))
                .border_color(theme.border)
                .text_size(px(TABLE_TEXT)),
        )
        .with_table_head(
            StyleRefinement::default()
                .font_weight(FontWeight::SEMIBOLD)
                .whitespace_nowrap(),
        )
        .with_table_cell(
            StyleRefinement::default()
                .px(px(TABLE_CELL_X))
                .py(px(TABLE_CELL_Y))
                .line_height(px(TABLE_LINE)),
        )
        .with_dark(theme.is_dark())
}

/// Quotes: italic and muted, behind a rule at the start edge.
fn blockquote(cx: &App) -> StyleRefinement {
    let theme = cx.theme();
    let mut quote = StyleRefinement::default()
        .italic()
        .text_color(theme.muted_foreground)
        .border_color(theme.muted_foreground.opacity(QUOTE_RULE_ALPHA));
    let (rule, none) = (Some(px(QUOTE_RULE).into()), Some(px(0.).into()));
    let (indent, flush) = (Some(px(QUOTE_INDENT).into()), Some(px(0.).into()));
    if l10n::is_rtl(cx) {
        quote.border_widths.right = rule;
        quote.border_widths.left = none;
        quote.padding.right = indent;
        quote.padding.left = flush;
    } else {
        quote.border_widths.left = rule;
        quote.padding.left = indent;
    }
    quote
}

/// Links open in the browser only when they lead to a page or a mail;
/// any other scheme draws as text.
fn openable(link: &Link) -> bool {
    openable_url(&link.url)
}

pub fn openable_url(url: &str) -> bool {
    let url = url.trim().to_ascii_lowercase();
    ["http://", "https://", "mailto:"]
        .iter()
        .any(|scheme| url.starts_with(scheme))
}

/// `text` with each single line break made a hard one, outside code, as
/// `remark-breaks` reads a user's message.
fn hard_breaks(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 16);
    let mut fence: Option<(char, usize)> = None;
    let mut lines = text.split('\n').peekable();
    let mut previous_blank = true;
    let mut in_indented = false;
    while let Some(line) = lines.next() {
        let trimmed = line.trim_start();
        let marker = trimmed
            .chars()
            .next()
            .filter(|ch| matches!(ch, '`' | '~'))
            .map(|ch| (ch, trimmed.chars().take_while(|c| *c == ch).count()))
            .filter(|(_, count)| *count >= 3);
        let opens_or_closes = match (fence, marker) {
            (None, Some(open)) => {
                fence = Some(open);
                true
            }
            (Some((ch, count)), Some((mark, len))) if mark == ch && len >= count => {
                fence = None;
                true
            }
            _ => false,
        };
        let blank = line.trim().is_empty();
        let indented = line.starts_with("    ") || line.starts_with('\t');
        in_indented = indented && (in_indented || previous_blank) && fence.is_none();
        out.push_str(line);
        let next_blank = lines.peek().is_none_or(|next| next.trim().is_empty());
        let prose = fence.is_none() && !opens_or_closes && !in_indented && !blank;
        if lines.peek().is_some() {
            if prose && !next_blank && !line.ends_with("  ") && !line.ends_with('\\') {
                out.push_str("  ");
            }
            out.push('\n');
        }
        previous_blank = blank;
    }
    out
}

/// Every image shows as the official blocked-image note: no image is
/// loaded from a message (`rehype-harden`).
struct BlockedImage;

impl MarkdownPlugin for BlockedImage {
    fn name(&self) -> &str {
        "transcript-blocked-image"
    }

    fn parse(&self, node: &Node, _: &MarkdownParseContext<'_>) -> Option<MarkdownNode> {
        let alt = match node {
            Node::Image(image) => image.alt.clone(),
            Node::ImageReference(image) => image.alt.clone(),
            Node::Html(html) => html_image_alt(&html.value)?,
            _ => return None,
        };
        let note = t!("transcript.image_blocked", alt = alt).to_string();
        Some(MarkdownNode::new(self.name().to_owned(), alt).text(note))
    }

    fn render(&self, node: &MarkdownNode, _: &mut Window, _: &mut App) -> impl IntoElement {
        let alt = node.data::<String>().cloned().unwrap_or_default();
        let note = t!("transcript.image_blocked", alt = alt).to_string();
        let at = node.source_range().map_or(0, |range| range.start);
        div()
            .id(SharedString::from(format!("transcript-image-blocked-{at}")))
            .test_support()
            .aria_label(SharedString::from(note.clone()))
            .px(px(BLOCKED_IMAGE_INSET))
            .text_size(px(BLOCKED_IMAGE_TEXT))
            .child(note)
    }

    fn render_inline(
        &self,
        node: &MarkdownNode,
        _: &InlineRenderContext,
        window: &mut Window,
        cx: &mut App,
    ) -> Option<InlineElement> {
        Some(InlineElement::new(self.render(node, window, cx)))
    }
}

/// The alt text of a raw `<img>` tag, or `None` for any other tag.
fn html_image_alt(html: &str) -> Option<String> {
    let tag = html.trim();
    let rest = tag.strip_prefix('<')?;
    let name: String = rest
        .chars()
        .take_while(char::is_ascii_alphanumeric)
        .collect();
    if !name.eq_ignore_ascii_case("img") {
        return None;
    }
    let lower = rest.to_ascii_lowercase();
    let alt = lower.find("alt=").map(|at| {
        let value = &rest[at + 4..];
        match value.chars().next() {
            Some(quote @ ('"' | '\'')) => value[1..].split(quote).next().unwrap_or_default(),
            _ => value
                .split(|ch: char| ch.is_whitespace() || ch == '>' || ch == '/')
                .next()
                .unwrap_or_default(),
        }
    });
    Some(alt.unwrap_or_default().to_owned())
}

/// What a `<script>` or `<style>` tag encloses shows nothing, as the
/// official sanitiser drops those elements whole.
struct DroppedScript;

impl MarkdownPlugin for DroppedScript {
    fn name(&self) -> &str {
        "transcript-dropped-script"
    }

    fn parse(&self, node: &Node, cx: &MarkdownParseContext<'_>) -> Option<MarkdownNode> {
        let Node::Text(_) = node else {
            return None;
        };
        let position = node.position()?;
        let source = cx.source();
        let before = source.get(..position.start.offset)?.trim_end();
        let after = source.get(position.end.offset..)?.trim_start();
        let enclosed = ["script", "style"].iter().any(|tag| {
            let opened = before.rsplit_once('<').is_some_and(|(_, open)| {
                open.len() > tag.len()
                    && open
                        .get(..tag.len())
                        .is_some_and(|head| head.eq_ignore_ascii_case(tag))
                    && open.ends_with('>')
                    && !open[tag.len()..].starts_with(|ch: char| ch.is_ascii_alphanumeric())
            });
            let closed = after
                .get(..tag.len() + 3)
                .is_some_and(|close| close.eq_ignore_ascii_case(&format!("</{tag}>")));
            opened && closed
        });
        enclosed.then(|| MarkdownNode::new(self.name().to_owned(), ()).text(" "))
    }

    fn render(&self, _: &MarkdownNode, _: &mut Window, _: &mut App) -> impl IntoElement {
        div()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn markdown_user_lines_break_where_they_were_typed() {
        assert_eq!(hard_breaks("one\ntwo"), "one  \ntwo");
        assert_eq!(hard_breaks("one\n\ntwo"), "one\n\ntwo");
        assert_eq!(hard_breaks("one  \ntwo"), "one  \ntwo");
        assert_eq!(
            hard_breaks("see\n```\na\nb\n```\nafter\nmore"),
            "see  \n```\na\nb\n```\nafter  \nmore"
        );
        assert_eq!(
            hard_breaks("x\n\n    a\n    b\n\ny"),
            "x\n\n    a\n    b\n\ny"
        );
    }

    #[test]
    fn markdown_a_table_is_found_outside_code_only() {
        assert!(holds_table("text\n\n| a | b |\n|---|:-:|\n| 1 | 2 |\n"));
        assert!(holds_table("a | b\n--- | ---\n1 | 2"));
        assert!(!holds_table("```\n| a | b |\n|---|---|\n```\n"));
        assert!(!holds_table("one | two\n\n---\n"));
        assert!(!holds_table("Heading\n---\n"));
        assert!(!holds_table("plain text"));
    }

    #[test]
    fn markdown_only_page_and_mail_links_open() {
        assert!(openable(&Link::new("https://example.com")));
        assert!(openable(&Link::new("mailto:a@b.c")));
        assert!(!openable(&Link::new("javascript:alert(1)")));
        assert!(!openable(&Link::new("file:///etc/passwd")));
    }

    #[test]
    fn markdown_an_html_image_is_read_for_its_alt_text() {
        assert_eq!(
            html_image_alt(r#"<img src="https://example.com/x.png" alt="html image">"#).as_deref(),
            Some("html image")
        );
        assert_eq!(html_image_alt("<b>").as_deref(), None);
        assert_eq!(html_image_alt("<img src=x>").as_deref(), Some(""));
    }
}
