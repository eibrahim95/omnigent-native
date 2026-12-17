//! The terminal's grid: the server's bytes run through alacritty_terminal,
//! with the answers to the program's queries collected to send back, and
//! the visible screen read out as styled runs for the pane to paint.

use std::cell::RefCell;
use std::collections::HashSet;
use std::rc::Rc;

use alacritty_terminal::event::{Event, EventListener};
use alacritty_terminal::grid::{Dimensions as _, Scroll};
use alacritty_terminal::index::{Column, Line, Point, Side};
use alacritty_terminal::selection::{Selection, SelectionType};
use alacritty_terminal::term::cell::Flags;
use alacritty_terminal::term::test::TermSize;
use alacritty_terminal::term::{Config, Term, TermMode};
use alacritty_terminal::vte::ansi::{Color, CursorShape, NamedColor, Processor, Rgb};

use super::model::SCROLLBACK;

/// The colours the terminal answers OSC 4, 10, 11 and 12 queries with:
/// 256 indexed colours, then the foreground, background and cursor.
#[derive(Clone, Debug, PartialEq)]
pub struct Palette(pub Vec<Rgb>);

impl Default for Palette {
    fn default() -> Self {
        let mut colors: Vec<Rgb> = (0..256).map(indexed_default).collect();
        colors.extend([
            Rgb {
                r: 0xe4,
                g: 0xe4,
                b: 0xe7,
            },
            Rgb {
                r: 0x0a,
                g: 0x0a,
                b: 0x0a,
            },
            Rgb {
                r: 0x22,
                g: 0xd3,
                b: 0xee,
            },
        ]);
        Self(colors)
    }
}

/// xterm's colour for index 16 to 255: the 6×6×6 cube, then 24 greys.
/// Indexes below 16 come from the theme and are black here.
pub fn indexed_default(index: usize) -> Rgb {
    match index {
        16..=231 => {
            let index = index - 16;
            let level = |value: usize| {
                if value == 0 {
                    0
                } else {
                    (value * 40 + 55) as u8
                }
            };
            Rgb {
                r: level(index / 36),
                g: level(index / 6 % 6),
                b: level(index % 6),
            }
        }
        232..=255 => {
            let grey = (8 + (index - 232) * 10) as u8;
            Rgb {
                r: grey,
                g: grey,
                b: grey,
            }
        }
        _ => Rgb { r: 0, g: 0, b: 0 },
    }
}

#[derive(Clone, Default)]
struct Listener(Rc<RefCell<Vec<Event>>>);

impl EventListener for Listener {
    fn send_event(&self, event: Event) {
        if matches!(
            event,
            Event::PtyWrite(_) | Event::ColorRequest(..) | Event::TextAreaSizeRequest(_)
        ) {
            self.0.borrow_mut().push(event);
        }
    }
}

/// One run of cells that share their style, starting at `column`.
#[derive(Clone, Debug, PartialEq)]
pub struct Run {
    pub column: usize,
    /// How many cells it covers: one per character, two for a wide one.
    pub cells: usize,
    pub text: String,
    pub style: Style,
}

/// How a run draws: its colours as the program set them, before the
/// palette resolves them.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Style {
    pub foreground: Color,
    pub background: Color,
    pub bold: bool,
    pub italic: bool,
    pub dim: bool,
    pub underline: bool,
    pub strikeout: bool,
    pub inverse: bool,
    pub hidden: bool,
    /// One wide character, drawn on its own over two cells.
    pub wide: bool,
}

/// The visible screen.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Screen {
    pub columns: usize,
    pub lines: usize,
    pub rows: Vec<Vec<Run>>,
    /// The cursor's cell when it shows.
    pub cursor: Option<(usize, usize)>,
    /// The selected cells of each row, as start and end columns inclusive.
    pub selection: Vec<Option<(usize, usize)>>,
    /// How far the view is scrolled up into the history.
    pub offset: usize,
}

/// The terminal state behind the pane.
pub struct Emulator {
    term: Term<Listener>,
    parser: Processor,
    events: Listener,
    /// The queries tmux already answers, which the terminal reads without
    /// answering (`TerminalQueryReplies.ts:37-98`).
    owned: HashSet<String>,
    palette: Palette,
}

impl Emulator {
    pub fn new(columns: usize, lines: usize) -> Self {
        let events = Listener::default();
        let config = Config {
            scrolling_history: SCROLLBACK,
            ..Config::default()
        };
        let term = Term::new(config, &size(columns, lines), events.clone());
        Self {
            term,
            parser: Processor::new(),
            events,
            owned: HashSet::new(),
            palette: Palette::default(),
        }
    }

    pub fn columns(&self) -> usize {
        self.term.columns()
    }

    pub fn lines(&self) -> usize {
        self.term.screen_lines()
    }

    /// The lines of history above the screen.
    pub fn history(&self) -> usize {
        self.term.grid().history_size()
    }

    /// Sets the queries tmux answers; a later set replaces the earlier one.
    pub fn own_queries(&mut self, queries: Vec<String>) {
        self.owned = queries.into_iter().collect();
    }

    pub fn set_palette(&mut self, palette: Palette) {
        self.palette = palette;
    }

    /// Runs `bytes` through the terminal, in order, and returns what the
    /// terminal answers the program, for the server.
    pub fn feed(&mut self, bytes: &[u8]) -> Vec<u8> {
        self.parser.advance(&mut self.term, bytes);
        let events: Vec<Event> = self.events.0.borrow_mut().drain(..).collect();
        let mut answers = Vec::new();
        for event in events {
            let answer = match event {
                Event::PtyWrite(text) => {
                    let owned = query_of(&text).is_some_and(|id| self.is_owned(&id));
                    (!owned).then_some(text)
                }
                Event::ColorRequest(index, format) => {
                    let id = match index {
                        0..=255 => "osc:4",
                        256 => "osc:10",
                        257 => "osc:11",
                        _ => "osc:12",
                    };
                    let color = self.palette.0.get(index).copied();
                    match color {
                        Some(color) if !self.owned.contains(id) => Some(format(color)),
                        _ => None,
                    }
                }
                _ => None,
            };
            if let Some(answer) = answer {
                answers.extend_from_slice(answer.as_bytes());
            }
        }
        answers
    }

    fn is_owned(&self, id: &str) -> bool {
        if self.owned.contains(id) {
            return true;
        }
        match id.strip_prefix("decrqm:") {
            Some(mode) if mode.starts_with('?') => self.owned.contains("decrqm:?*"),
            Some(_) => self.owned.contains("decrqm:*"),
            None => false,
        }
    }

    /// Fits the grid to `columns` by `lines`, keeping what fits.
    pub fn resize(&mut self, columns: usize, lines: usize) {
        if columns == self.columns() && lines == self.lines() {
            return;
        }
        self.term.resize(size(columns, lines));
    }

    /// Scrolls the view `lines` into the history (positive) or back
    /// towards the screen (negative).
    pub fn scroll(&mut self, lines: i32) {
        self.term.scroll_display(Scroll::Delta(lines));
    }

    /// Shows the screen again, as typing does.
    pub fn scroll_to_bottom(&mut self) {
        self.term.scroll_display(Scroll::Bottom);
    }

    pub fn mode(&self) -> TermMode {
        *self.term.mode()
    }

    /// Starts a selection at the cell `row`, `column` of the view.
    pub fn select_start(&mut self, row: usize, column: usize, side: Side) {
        let point = self.point(row, column);
        self.term.selection = Some(Selection::new(SelectionType::Simple, point, side));
    }

    /// Moves the selection's other end to the cell `row`, `column`.
    pub fn select_to(&mut self, row: usize, column: usize, side: Side) {
        let point = self.point(row, column);
        if let Some(selection) = self.term.selection.as_mut() {
            selection.update(point, side);
        }
    }

    pub fn clear_selection(&mut self) {
        self.term.selection = None;
    }

    /// The selected text, soft-wrapped rows joined, or `None` when nothing
    /// is selected.
    pub fn selection_text(&self) -> Option<String> {
        self.term
            .selection_to_string()
            .filter(|text| !text.is_empty())
    }

    fn point(&self, row: usize, column: usize) -> Point {
        let offset = self.term.grid().display_offset() as i32;
        let row = row.min(self.lines().saturating_sub(1)) as i32;
        let column = column.min(self.columns().saturating_sub(1));
        Point::new(Line(row - offset), Column(column))
    }

    /// The visible screen as styled runs.
    pub fn screen(&self) -> Screen {
        let content = self.term.renderable_content();
        let offset = content.display_offset;
        let columns = self.columns();
        let lines = self.lines();
        let mut rows: Vec<Vec<Run>> = vec![Vec::new(); lines];
        let mut selection = vec![None; lines];
        for indexed in content.display_iter {
            let row = (indexed.point.line.0 + offset as i32) as usize;
            let column = indexed.point.column.0;
            if row >= lines {
                continue;
            }
            if content
                .selection
                .is_some_and(|range| range.contains(indexed.point))
            {
                let span: &mut Option<(usize, usize)> = &mut selection[row];
                *span = Some(match *span {
                    Some((start, _)) => (start, column),
                    None => (column, column),
                });
            }
            let cell = indexed.cell;
            if cell
                .flags
                .intersects(Flags::WIDE_CHAR_SPACER | Flags::LEADING_WIDE_CHAR_SPACER)
            {
                continue;
            }
            let wide = cell.flags.contains(Flags::WIDE_CHAR);
            let style = Style {
                foreground: cell.fg,
                background: cell.bg,
                bold: cell.flags.contains(Flags::BOLD),
                italic: cell.flags.contains(Flags::ITALIC),
                dim: cell.flags.contains(Flags::DIM),
                underline: cell.flags.intersects(Flags::ALL_UNDERLINES),
                strikeout: cell.flags.contains(Flags::STRIKEOUT),
                inverse: cell.flags.contains(Flags::INVERSE),
                hidden: cell.flags.contains(Flags::HIDDEN),
                wide,
            };
            let mut text = String::new();
            text.push(if cell.c == '\0' { ' ' } else { cell.c });
            if let Some(zerowidth) = cell.zerowidth() {
                text.extend(zerowidth);
            }
            let runs = &mut rows[row];
            match runs.last_mut() {
                Some(last)
                    if !wide
                        && !last.style.wide
                        && last.style == style
                        && last.column + last.cells == column =>
                {
                    last.text.push_str(&text);
                    last.cells += 1;
                }
                _ => runs.push(Run {
                    column,
                    cells: if wide { 2 } else { 1 },
                    text,
                    style,
                }),
            }
        }
        let cursor = (content.cursor.shape != CursorShape::Hidden)
            .then(|| {
                let line = content.cursor.point.line.0 + offset as i32;
                (line >= 0 && (line as usize) < lines)
                    .then_some((line as usize, content.cursor.point.column.0))
            })
            .flatten();
        Screen {
            columns,
            lines,
            rows,
            cursor,
            selection,
            offset,
        }
    }

    /// Whether `color` is the terminal's default foreground or background.
    pub fn is_default(color: Color) -> bool {
        matches!(
            color,
            Color::Named(NamedColor::Foreground | NamedColor::Background)
        )
    }
}

fn size(columns: usize, lines: usize) -> TermSize {
    TermSize::new(columns.max(2), lines.max(1))
}

/// The id of the query an answer belongs to, in the server's naming
/// (`query_replies.py:63-74`).
fn query_of(answer: &str) -> Option<String> {
    let body = answer.strip_prefix("\x1b[")?;
    if body.ends_with('c') {
        return Some(if body.starts_with('>') { "da2" } else { "da1" }.to_owned());
    }
    if body == "0n" {
        return Some("dsr:5".to_owned());
    }
    if body.ends_with('R') {
        return Some(
            if body.starts_with('?') {
                "dsr:?6"
            } else {
                "dsr:6"
            }
            .to_owned(),
        );
    }
    if let Some(report) = body.strip_suffix("$y") {
        let (private, report) = match report.strip_prefix('?') {
            Some(report) => (true, report),
            None => (false, report),
        };
        let mode = report.split(';').next()?;
        return Some(if private {
            format!("decrqm:?{mode}")
        } else {
            format!("decrqm:{mode}")
        });
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(screen: &Screen, row: usize) -> String {
        let mut line = String::new();
        for run in &screen.rows[row] {
            while line.chars().count() < run.column {
                line.push(' ');
            }
            line.push_str(&run.text);
        }
        line.trim_end().to_owned()
    }

    #[test]
    fn bytes_split_anywhere_draw_the_same_screen() {
        let bytes = b"\x1b[1;31mred\x1b[0m plain\r\n\x1b[38;2;1;2;3mrgb\x1b[0m";
        let mut whole = Emulator::new(20, 4);
        whole.feed(bytes);
        let mut split = Emulator::new(20, 4);
        for byte in bytes {
            split.feed(&[*byte]);
        }
        assert_eq!(whole.screen(), split.screen());
        let screen = whole.screen();
        assert_eq!(text(&screen, 0), "red plain");
        let red = &screen.rows[0][0];
        assert_eq!(red.text, "red");
        assert!(red.style.bold);
        assert_eq!(red.style.foreground, Color::Named(NamedColor::Red));
        assert_eq!(
            screen.rows[1][0].style.foreground,
            Color::Spec(Rgb { r: 1, g: 2, b: 3 })
        );
    }

    #[test]
    fn queries_tmux_answers_get_no_second_answer() {
        let mut terminal = Emulator::new(20, 4);
        assert_eq!(terminal.feed(b"\x1b[c"), b"\x1b[?6c");
        assert_eq!(terminal.feed(b"\x1b[6n"), b"\x1b[1;1R");
        terminal.own_queries(vec!["da1".into(), "dsr:6".into(), "decrqm:?*".into()]);
        assert!(terminal.feed(b"\x1b[c").is_empty());
        assert!(terminal.feed(b"\x1b[6n").is_empty());
        assert!(terminal.feed(b"\x1b[?2004$p").is_empty());
        assert!(!terminal.feed(b"\x1b[>c").is_empty());
        assert_eq!(terminal.feed(b"\x1b[5n"), b"\x1b[0n");
    }

    #[test]
    fn scrollback_keeps_history_within_its_bound() {
        let mut terminal = Emulator::new(10, 3);
        for line in 0..(SCROLLBACK + 500) {
            terminal.feed(format!("{line}\r\n").as_bytes());
        }
        assert_eq!(terminal.history(), SCROLLBACK);
        terminal.scroll(5);
        assert_eq!(terminal.screen().offset, 5);
        terminal.scroll_to_bottom();
        assert_eq!(terminal.screen().offset, 0);
    }

    #[test]
    fn a_selection_copies_its_text_with_wrapped_rows_joined() {
        let mut terminal = Emulator::new(5, 3);
        terminal.feed(b"abcdefgh");
        terminal.select_start(0, 0, Side::Left);
        terminal.select_to(1, 2, Side::Right);
        assert_eq!(terminal.selection_text().as_deref(), Some("abcdefgh"));
        assert_eq!(terminal.screen().selection[0], Some((0, 4)));
        terminal.clear_selection();
        assert_eq!(terminal.selection_text(), None);
    }

    #[test]
    fn a_wide_character_is_one_run_over_two_cells() {
        let mut terminal = Emulator::new(10, 2);
        terminal.feed("a界b".as_bytes());
        let runs = &terminal.screen().rows[0];
        assert_eq!(runs[0].text, "a");
        assert_eq!(
            (runs[1].text.as_str(), runs[1].column, runs[1].cells),
            ("界", 1, 2)
        );
        assert_eq!((runs[2].text.trim_end(), runs[2].column), ("b", 3));
    }
}
