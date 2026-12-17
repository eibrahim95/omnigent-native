//! Very large messages and tool output, as the official transcript bounds
//! them (D11-11): Markdown only up to 50,000 characters with no unbroken
//! run past 5,000 (`ChatMarkdown.tsx:796-855`), else a monospace plain
//! view capped at 200,000 characters and marked
//! "… [N more characters not shown]"; tool output previewed to 80 lines
//! or 12,000 characters (`getOutputPreview`, `ToolCodePanel.tsx:154-210`);
//! a prompt over 12,000 characters folded (`chatBubbleParts.tsx:141`).
//! Lengths count UTF-16 units, as the official `String.length` does.
//!
//! What a frame needs of a large text is worked out here once per text
//! ([`Shape`], [`Pieces`]); the full text opens in a bounded, virtualized
//! view ([`full_view`]) that lays out only the lines in sight.

use std::cell::{Cell, OnceCell};
use std::ops::Range;
use std::rc::Rc;

use gpui_kit::ElementId;
use gpui_kit::component::scroll::{ScrollableElement as _, ScrollbarHandle};
use gpui_kit::component::{Sizable as _, button::Button};
use gpui_kit::{
    AnyElement, App, DispatchPhase, Hsla, InteractiveElement, IntoElement, ListAlignment,
    ListState, ParentElement, Pixels, ScrollEvent, SharedString, Styled as _, TestSupportExt as _,
    canvas, div, list, prelude::FluentBuilder as _, px, uniform_list,
};
use gpui_kit::{ListHorizontalSizingBehavior, UniformListScrollHandle};
use rust_i18n::t;

use crate::sessions::lucide;
use crate::shared;

use super::code::{HighlightedLine, PANEL_HIGHLIGHT_LIMIT, highlight_lines, styled_line};

/// `MAX_MARKDOWN_TEXT_LENGTH`.
pub const MARKDOWN_MAX: usize = 50_000;
/// `MAX_UNBROKEN_TOKEN_LENGTH`.
pub const UNBROKEN_MAX: usize = 5_000;
/// `MAX_PLAINTEXT_DISPLAY_LENGTH`.
pub const PLAIN_MAX: usize = 200_000;
/// `COLLAPSE_THRESHOLD` of a prompt.
pub const PROMPT_MAX: usize = 12_000;
/// `OUTPUT_PREVIEW_LINE_LIMIT` and `OUTPUT_PREVIEW_CHAR_LIMIT`.
pub const PREVIEW_LINES: usize = 80;
pub const PREVIEW_CHARS: usize = 12_000;
/// The full view's height (`max-h-[36rem]`), and the folded preview's
/// (`max-h-80`) with its fade (`h-16`); a folded prompt (`max-h-64`) and
/// its fade (`h-12`).
pub const FULL_HEIGHT: f32 = 576.;
pub const PREVIEW_HEIGHT: f32 = 320.;
pub const PREVIEW_FADE: f32 = 64.;
pub const PROMPT_HEIGHT: f32 = 256.;
pub const PROMPT_FADE: f32 = 48.;
/// The most a folded prompt draws, in bytes. The official fold draws the
/// first 12,000 characters, but only 256 px of them show. Text this short
/// is parsed during the frame (GPUI's `MAX_SYNC_FULL_REPLACE_BYTES`), so
/// the fold has its height on its first layout and a view opened at the
/// bottom stays there. It is still many times the fold's height at any
/// width.
const FOLD_DRAWN: usize = 4 * 1024;
/// The longest piece of a line the full view lays out as one row: a
/// multi-megabyte line is cut into pieces of this many bytes, so no row
/// shapes more than this.
const PIECE: usize = 2_048;

/// The length of `text` in UTF-16 units, as `String.length` counts it.
pub fn utf16_len(text: &str) -> usize {
    text.chars().map(char::len_utf16).sum()
}

/// The byte end of `text`'s first `units` UTF-16 units, never inside a
/// character: one cut in half is left out, as `sliceByCodePoint` drops a
/// lone high surrogate.
pub fn utf16_prefix(text: &str, units: usize) -> usize {
    let mut counted = 0;
    for (at, ch) in text.char_indices() {
        counted += ch.len_utf16();
        if counted > units {
            return at;
        }
    }
    text.len()
}

/// The longest run of characters between ASCII whitespace, in UTF-16
/// units (`longestUnbrokenRun`).
pub fn longest_unbroken(text: &str) -> usize {
    let (mut longest, mut run) = (0, 0);
    for ch in text.chars() {
        if ch == ' ' || ('\t'..='\r').contains(&ch) {
            run = 0;
        } else {
            run += ch.len_utf16();
            longest = longest.max(run);
        }
    }
    longest
}

/// How a message's text shows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Shape {
    /// As Markdown.
    Markdown,
    /// As plain monospace text (`PlainTextFallback`): its first `shown`
    /// bytes, then the marker for the `hidden` UTF-16 units after them.
    Plain { shown: usize, hidden: usize },
}

impl Shape {
    /// `isPathologicalText`, then the display cap.
    pub fn of(text: &str) -> Self {
        let length = utf16_len(text);
        if length <= MARKDOWN_MAX && longest_unbroken(text) <= UNBROKEN_MAX {
            return Self::Markdown;
        }
        if length <= PLAIN_MAX {
            return Self::Plain {
                shown: text.len(),
                hidden: 0,
            };
        }
        let shown = utf16_prefix(text, PLAIN_MAX);
        Self::Plain {
            shown,
            hidden: length - utf16_len(&text[..shown]),
        }
    }
}

/// A message's text and what a frame draws of it, worked out once.
pub struct LargeText {
    /// The text whole, as the server holds it.
    pub text: SharedString,
    pub shape: Shape,
    /// What the plain view shows before its marker.
    pub shown: SharedString,
    /// A prompt that folds: its folded text, how that shows, and the
    /// prompt's length in UTF-16 units.
    pub fold: Option<(SharedString, Shape, usize)>,
    pieces: OnceCell<Rc<Pieces>>,
}

impl LargeText {
    pub fn of(text: &str) -> Self {
        let shape = Shape::of(text);
        let shown = match shape {
            Shape::Plain { shown, .. } => SharedString::from(text[..shown].to_owned()),
            Shape::Markdown => SharedString::default(),
        };
        let fold = prompt_fold(text).map(|(end, length)| {
            let folded = &text[..text.floor_char_boundary(end.min(FOLD_DRAWN))];
            (
                SharedString::from(folded.to_owned()),
                Shape::of(folded),
                length,
            )
        });
        Self {
            text: SharedString::from(text.to_owned()),
            shape,
            shown,
            fold,
            pieces: OnceCell::new(),
        }
    }

    /// The whole text cut into rows, the first time it opens.
    pub fn pieces(&self) -> Rc<Pieces> {
        self.pieces
            .get_or_init(|| Rc::new(Pieces::of(&self.text)))
            .clone()
    }
}

/// Where a prompt over [`PROMPT_MAX`] folds, in bytes, and its length in
/// UTF-16 units; `None` for a prompt that shows whole.
pub fn prompt_fold(text: &str) -> Option<(usize, usize)> {
    let length = utf16_len(text);
    (length > PROMPT_MAX).then(|| (utf16_prefix(text, PROMPT_MAX), length))
}

/// A tool output's preview (`getOutputPreview`): the first 80 lines, then
/// no more than 12,000 units of them with the end trimmed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Preview {
    /// The byte end of the preview text.
    pub end: usize,
    pub truncated: bool,
    pub lines: usize,
    pub chars: usize,
    pub shown_lines: usize,
    pub shown_chars: usize,
}

impl Preview {
    pub fn of(output: &str) -> Self {
        let count_lines = |text: &str| {
            if text.is_empty() {
                0
            } else {
                text.split('\n').count()
            }
        };
        let lines = count_lines(output);
        let chars = utf16_len(output);
        if lines <= PREVIEW_LINES && chars <= PREVIEW_CHARS {
            return Self {
                end: output.len(),
                truncated: false,
                lines,
                chars,
                shown_lines: lines,
                shown_chars: chars,
            };
        }
        let mut end = if lines > PREVIEW_LINES {
            output
                .match_indices('\n')
                .nth(PREVIEW_LINES - 1)
                .map_or(output.len(), |(at, _)| at)
        } else {
            output.len()
        };
        if utf16_len(&output[..end]) > PREVIEW_CHARS {
            end = output[..utf16_prefix(output, PREVIEW_CHARS)]
                .trim_end()
                .len();
        }
        let shown = &output[..end];
        let shown_chars = utf16_len(shown);
        Self {
            end,
            truncated: shown_chars < chars,
            lines,
            chars,
            shown_lines: count_lines(shown),
            shown_chars,
        }
    }

    pub fn hidden_lines(&self) -> usize {
        self.lines.saturating_sub(self.shown_lines)
    }

    pub fn hidden_chars(&self) -> usize {
        self.chars.saturating_sub(self.shown_chars)
    }

    /// The bar's text (`formatOutputStats`): what the preview shows and
    /// hides, or, expanded, the whole output's size.
    pub fn stats(&self, expanded: bool) -> String {
        let lines = |count: usize| counted("lines", count);
        let chars = |count: usize| counted("chars", count);
        if expanded {
            return t!(
                "transcript.large.output_full",
                lines = lines(self.lines),
                chars = chars(self.chars)
            )
            .to_string();
        }
        let mut hidden = Vec::new();
        if self.hidden_lines() > 0 {
            hidden.push(lines(self.hidden_lines()));
        }
        if self.hidden_chars() > 0 {
            hidden.push(chars(self.hidden_chars()));
        }
        let hidden: Vec<String> = hidden
            .into_iter()
            .map(|what| t!("transcript.large.hidden", what = what).to_string())
            .collect();
        t!(
            "transcript.large.output_preview",
            lines = lines(self.shown_lines),
            chars = chars(self.shown_chars),
            hidden = hidden.join(&t!("transcript.large.hidden_separator"))
        )
        .to_string()
    }
}

/// A tool output as its section shows it: whole, and the preview a frame
/// draws while it is folded, highlighted in `language` if it has one.
pub struct Output {
    pub text: SharedString,
    pub preview: Preview,
    /// The preview's text (the whole output when it fits).
    pub shown: SharedString,
    pub shown_lines: Option<Vec<HighlightedLine>>,
    language: Option<&'static str>,
    rows: OnceCell<Rows>,
}

impl Output {
    pub fn new(text: String, language: Option<&'static str>) -> Self {
        let preview = Preview::of(&text);
        let shown = &text[..preview.end];
        Self {
            shown_lines: language.map(|language| highlight_lines(language, shown)),
            shown: SharedString::from(shown.to_owned()),
            preview,
            text: SharedString::from(text),
            language,
            rows: OnceCell::new(),
        }
    }

    /// The whole output as the full view's rows, worked out the first time
    /// it opens: highlighted up to the highlighter's limit, plain beyond.
    pub fn rows(&self) -> Rows {
        self.rows
            .get_or_init(|| match self.language {
                Some(language) if self.text.len() <= PANEL_HIGHLIGHT_LIMIT => {
                    Rows::Highlighted(Rc::new(highlight_lines(language, &self.text)))
                }
                _ => Rows::Plain(self.text.clone(), Rc::new(Pieces::of(&self.text))),
            })
            .clone()
    }
}

/// `80 lines`, `1 char`, the number grouped.
fn counted(unit: &str, count: usize) -> String {
    let form = if count == 1 { "one" } else { "other" };
    t!(
        format!("transcript.large.{unit}_{form}"),
        count = number(count)
    )
    .to_string()
}

/// `count` with its thousands grouped, as `toLocaleString` writes it in
/// English. The app writes Western digits in every language.
pub fn number(count: usize) -> String {
    let digits = count.to_string();
    let mut grouped = String::with_capacity(digits.len() + digits.len() / 3);
    for (index, digit) in digits.chars().enumerate() {
        if index > 0 && (digits.len() - index).is_multiple_of(3) {
            grouped.push(',');
        }
        grouped.push(digit);
    }
    grouped
}

/// A text cut into the rows the full view draws: its lines, each long one
/// in pieces of at most [`PIECE`] bytes, and the piece the most characters
/// long (the width of the view when lines do not wrap).
#[derive(Debug)]
pub struct Pieces {
    pub ranges: Vec<Range<usize>>,
    pub widest: usize,
}

impl Pieces {
    pub fn of(text: &str) -> Self {
        let mut ranges = Vec::new();
        let mut start = 0;
        for line in text.split('\n') {
            let mut from = start;
            let end = start + line.len();
            loop {
                let mut to = (from + PIECE).min(end);
                while !text.is_char_boundary(to) {
                    to -= 1;
                }
                ranges.push(from..to);
                if to >= end {
                    break;
                }
                from = to;
            }
            start = end + 1;
        }
        let widest = ranges
            .iter()
            .enumerate()
            .max_by_key(|(_, range)| text[(*range).clone()].chars().count())
            .map_or(0, |(index, _)| index);
        Self { ranges, widest }
    }
}

/// The rows of a full view: plain text cut into [`Pieces`], or lines the
/// highlighter coloured.
#[derive(Clone)]
pub enum Rows {
    Plain(SharedString, Rc<Pieces>),
    Highlighted(Rc<Vec<HighlightedLine>>),
}

impl Rows {
    pub fn len(&self) -> usize {
        match self {
            Self::Plain(_, pieces) => pieces.ranges.len(),
            Self::Highlighted(lines) => lines.len(),
        }
    }

    fn widest(&self) -> usize {
        match self {
            Self::Plain(_, pieces) => pieces.widest,
            Self::Highlighted(lines) => lines
                .iter()
                .enumerate()
                .max_by_key(|(_, line)| line.text.chars().count())
                .map_or(0, |(index, _)| index),
        }
    }

    fn row(&self, index: usize, cx: &App) -> AnyElement {
        match self {
            Self::Plain(text, pieces) => {
                let piece = &text[pieces.ranges[index].clone()];
                SharedString::from(piece.to_owned()).into_any_element()
            }
            Self::Highlighted(lines) => styled_line(&lines[index], None, cx).into_any_element(),
        }
    }
}

/// How a full view's text looks.
pub struct Look {
    pub font: SharedString,
    pub size: Pixels,
    pub line: Pixels,
    pub color: Hsla,
    pub wrap: bool,
    /// The room at either side of the text.
    pub inset: Pixels,
    /// Lines sit at the right, as a message's do in a right-to-left
    /// language; code and output always sit at the left.
    pub right: bool,
}

/// The whole of a large text in a view [`FULL_HEIGHT`] tall that scrolls,
/// drawing only the rows in sight (`max-h-[36rem] overflow-auto`). Lines
/// wrap in a list that measures the rows it shows; unwrapped, they are
/// rows of one height that scroll sideways to the widest.
pub fn full_view(
    id: impl Into<SharedString>,
    rows: Rows,
    scroll: Scroll,
    look: Look,
) -> AnyElement {
    let id: SharedString = id.into();
    let count = rows.len();
    let line = look.line;
    let frame = div()
        .id(id.clone())
        .test_support()
        .relative()
        .w_full()
        .h(px(FULL_HEIGHT))
        .px(look.inset)
        .map(|frame| {
            if look.right {
                frame.text_right()
            } else {
                frame.text_left()
            }
        })
        .font_family(look.font)
        .text_size(look.size)
        .line_height(line)
        .text_color(look.color);
    match scroll {
        Scroll { list: state, .. } if look.wrap => {
            let shown = rows.clone();
            let id = id.clone();
            frame
                .child(
                    list(state.clone(), move |index, _, cx| {
                        div()
                            .id(SharedString::from(format!("{id}-line-{}", index + 1)))
                            .test_support()
                            .w_full()
                            .min_h(line)
                            .child(shown.row(index, cx))
                            .into_any_element()
                    })
                    .size_full(),
                )
                .vertical_scrollbar(&state)
                .map(|frame| keep_the_wheel(frame, state.clone()))
                .into_any_element()
        }
        Scroll { rows: scroll, .. } => {
            let widest = rows.widest();
            frame
                .child(
                    uniform_list(SharedString::from(format!("{id}-rows")), count, {
                        let rows = rows.clone();
                        let id = id.clone();
                        move |range, _, cx| {
                            range
                                .map(|index| {
                                    div()
                                        .id(SharedString::from(format!("{id}-line-{}", index + 1)))
                                        .test_support()
                                        .h(line)
                                        .whitespace_nowrap()
                                        .child(rows.row(index, cx))
                                })
                                .collect()
                        }
                    })
                    .with_horizontal_sizing_behavior(ListHorizontalSizingBehavior::Unconstrained)
                    .with_width_from_item(Some(widest))
                    .track_scroll(&scroll)
                    .size_full(),
                )
                .when(count > 0, |frame| frame.vertical_scrollbar(&scroll))
                .map(|frame| keep_the_wheel(frame, scroll.clone()))
                .into_any_element()
        }
    }
}

/// The wheel over `frame` scrolls only its view while that view can still
/// move that way, and passes to the transcript once it is at its end, as
/// a browser hands a wheel to the page only from the end of a box. The
/// view scrolls first (its listener runs before the frame's); whether it
/// could is read before any of them, as the event comes in.
fn keep_the_wheel<E: ParentElement + InteractiveElement>(
    frame: E,
    view: impl ScrollbarHandle + Clone,
) -> E {
    let consumed = Rc::new(Cell::new(false));
    let watch = {
        let consumed = consumed.clone();
        canvas(
            |_, _, _| {},
            move |_, (), window, _| {
                let (consumed, view) = (consumed.clone(), view.clone());
                window.on_mouse_event(move |event: &ScrollEvent, phase, _, _| {
                    if phase == DispatchPhase::Capture {
                        consumed.set(can_scroll(&view, event.delta.pixel_delta(px(1.)).y));
                    }
                });
            },
        )
        .absolute()
        .size_full()
    };
    frame.child(watch).on_scroll(move |_, _, cx| {
        if consumed.take() {
            cx.stop_propagation();
        }
    })
}

/// Whether `view` can move by `dy` (down the text for a negative one).
fn can_scroll(view: &impl ScrollbarHandle, dy: Pixels) -> bool {
    let scrolled = -view.offset().y;
    let end = view.content_size().height - view.viewport_bounds().size.height;
    if dy > px(0.) {
        scrolled > px(0.5)
    } else if dy < px(0.) {
        scrolled < end - px(0.5)
    } else {
        false
    }
}

/// The Expand or Collapse button (`size="xs" variant="outline"`, a
/// `Maximize2`/`Minimize2` icon at `size-3`).
pub fn toggle_button(id: impl Into<ElementId>, expanded: bool) -> Button {
    let (label, icon) = if expanded {
        (t!("transcript.large.collapse"), "minimize-2")
    } else {
        (t!("transcript.large.expand"), "maximize-2")
    };
    Button::new(id)
        .outline()
        .xsmall()
        .h(px(24.))
        .px(px(8.))
        .gap(px(4.))
        .text_size(px(12.))
        .icon(lucide(icon).size(px(12.)))
        .label(shared(label))
        .aria_expanded(expanded)
}

/// Where a full view of `count` rows is scrolled, kept by its page across
/// frames: as a list that measures its rows when they wrap, as rows of one
/// height when they do not. Both start at the top.
#[derive(Clone)]
pub struct Scroll {
    list: ListState,
    rows: UniformListScrollHandle,
}

impl Scroll {
    pub fn new(count: usize) -> Self {
        Self {
            list: ListState::new(count, ListAlignment::Top, px(FULL_HEIGHT)),
            rows: UniformListScrollHandle::new(),
        }
    }

    pub fn count(&self) -> usize {
        self.list.item_count()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn large_lengths_count_utf16_units() {
        assert_eq!(utf16_len("a🚀é"), 4);
        assert_eq!(utf16_prefix("ab🚀c", 3), 2);
        assert_eq!(utf16_prefix("ab🚀c", 4), 6);
        assert_eq!(utf16_prefix("ab", 10), 2);
        assert_eq!(longest_unbroken("ab cde\tf"), 3);
        assert_eq!(longest_unbroken("🚀🚀 a"), 4);
    }

    #[test]
    fn large_messages_take_markdown_up_to_the_official_limits() {
        assert_eq!(Shape::of("# hi"), Shape::Markdown);
        let words = "word ".repeat(MARKDOWN_MAX / 5);
        assert_eq!(Shape::of(&words), Shape::Markdown);
        let over = format!("{words}x");
        assert_eq!(
            Shape::of(&over),
            Shape::Plain {
                shown: over.len(),
                hidden: 0
            }
        );
        let token = "x".repeat(UNBROKEN_MAX + 1);
        assert!(matches!(Shape::of(&token), Shape::Plain { hidden: 0, .. }));
        assert_eq!(Shape::of(&"x".repeat(UNBROKEN_MAX)), Shape::Markdown);
    }

    #[test]
    fn large_plain_text_shows_200000_units_and_counts_the_rest() {
        let text = format!("{}{}", "a".repeat(PLAIN_MAX - 1), "🚀".repeat(10));
        // The rocket that would be cut in half stays hidden, whole.
        assert_eq!(
            Shape::of(&text),
            Shape::Plain {
                shown: PLAIN_MAX - 1,
                hidden: 20
            }
        );
    }

    #[test]
    fn large_the_recorded_message_hides_what_official_hides() {
        // `content/large_message.md`: 2,527,844 units, of which the official
        // marker counts 2,327,844 not shown.
        let line = "Line 000001: the quick brown fox jumps over the lazy dog — العربية 🚀 xxxxxxxxxxxxxxxxxxxx\n";
        let text = line.repeat(2_527_844 / utf16_len(line) + 1);
        let Shape::Plain { shown, hidden } = Shape::of(&text) else {
            panic!("plain");
        };
        assert_eq!(utf16_len(&text[..shown]) + hidden, utf16_len(&text));
        assert!(utf16_len(&text[..shown]) <= PLAIN_MAX);
        assert!(utf16_len(&text[..shown]) >= PLAIN_MAX - 1);
    }

    #[test]
    fn large_prompts_fold_past_12000_units() {
        assert_eq!(prompt_fold(&"a".repeat(PROMPT_MAX)), None);
        let long = "a".repeat(15_051);
        assert_eq!(prompt_fold(&long), Some((PROMPT_MAX, 15_051)));
    }

    #[test]
    fn large_output_previews_as_get_output_preview() {
        let small = Preview::of("first\nsecond");
        assert!(!small.truncated);
        assert_eq!((small.lines, small.chars), (2, 12));
        // The recorded capture: `seq` lines to 100,102 chars.
        let output: String = (1..=2382)
            .map(|n| format!("line {n:06} of the very large tool output\n"))
            .collect::<String>();
        let preview = Preview::of(&output);
        assert!(preview.truncated);
        assert_eq!(preview.shown_lines, 80);
        assert_eq!(
            &output[..preview.end],
            output
                .split_inclusive('\n')
                .take(80)
                .collect::<String>()
                .trim_end_matches('\n')
        );
        let wide = "x".repeat(20_000);
        let preview = Preview::of(&wide);
        assert_eq!((preview.shown_lines, preview.shown_chars), (1, 12_000));
        assert_eq!(preview.hidden_lines(), 0);
        assert_eq!(preview.hidden_chars(), 8_000);
    }

    #[test]
    fn large_counts_are_grouped() {
        assert_eq!(number(0), "0");
        assert_eq!(number(999), "999");
        assert_eq!(number(15_051), "15,051");
        assert_eq!(number(3_359_100), "3,359,100");
    }

    #[test]
    fn large_pieces_cut_lines_and_long_lines() {
        let text = format!("a\n{}\nb", "é".repeat(PIECE));
        let pieces = Pieces::of(&text);
        assert_eq!(pieces.ranges.len(), 4);
        assert_eq!(&text[pieces.ranges[0].clone()], "a");
        assert_eq!(&text[pieces.ranges[3].clone()], "b");
        let joined: String = pieces.ranges[1..3]
            .iter()
            .map(|range| &text[range.clone()])
            .collect();
        assert_eq!(joined, "é".repeat(PIECE));
        assert!(matches!(pieces.widest, 1 | 2));
        assert_eq!(Pieces::of("").ranges, vec![0..0]);
    }
}
