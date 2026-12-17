//! The session's Terminal view: the agent terminal, attached while the
//! view shows and painted cell by cell from the grid, with the official
//! connection states over it and the empty states in its place.

use std::cell::Cell;
use std::rc::Rc;
use std::time::{Duration, Instant};

use alacritty_terminal::index::Side;
use alacritty_terminal::term::TermMode;
use gpui_kit::base::LogicalStyledExt as _;
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Icon, IconName, Sizable as _,
    button::{Button, ButtonVariants as _},
    checkbox::Checkbox,
    tag::Tag,
    v_flex,
};
use gpui_kit::{
    App, AppContext as _, Bounds, BoxShadow, ClipboardItem, Context, FocusHandle, Focusable,
    FontStyle, FontWeight, Hsla, InteractiveElement as _, IntoElement, KeyDownEvent, MouseButton,
    MouseDownEvent, MouseMoveEvent, MouseUpEvent, ParentElement as _, Pixels, Render, Role,
    ScrollEvent, SharedString, Size, StatefulInteractiveElement as _, StrikethroughStyle,
    Styled as _, Task, TestSupportExt as _, TextAlign, TextRun, UnderlineStyle, Window, canvas,
    div, fill, font, outline, point, prelude::FluentBuilder as _, px, size,
};
use rust_i18n::t;

use super::attach::{Attach, AttachEvent};
use super::colors;
use super::emulator::{Emulator, Run, Screen};
use super::keys;
use super::model::{self, CloseKind};
use crate::server::terminal::{AttachMode, AttachRefusal, TerminalClosed, TerminalFrame};
use crate::sessions::{LoadError, SessionSource};
use crate::settings::{CopyPreference, TerminalClipboard, TerminalTheme};
use crate::theme::{AppColors, TerminalColors};
use crate::{l10n, shared};

/// How often the pane takes what its attach read.
pub const TERMINAL_POLL: Duration = Duration::from_millis(16);

/// The most pane bytes one poll runs through the grid; the rest wait in the
/// attach's bounded queue for the next poll, so a burst never holds the
/// window.
pub const BYTES_PER_POLL: usize = 512 * 1024;

/// The grid before the pane has been laid out (`TerminalSession.ts:768-773`).
pub const FALLBACK_GRID: (u16, u16) = (80, 24);

/// The code font's size (`codeFontPreferences.ts:18-44`).
const FONT_SIZE: f32 = 13.;
/// The padding around the grid (`p-3`, `TerminalView.tsx:877-881`).
const PADDING: f32 = 12.;
/// A program's copy is honoured only this soon after the viewer typed
/// (`TERMINAL_CLIPBOARD_INPUT_WINDOW_MS`).
const COPY_WINDOW: Duration = Duration::from_secs(5);
const STATE_SPINNER: f32 = 28.;
const OVERLAY_SPINNER: f32 = 16.;
/// Where the Read-only badge sits in the pane (`tm-s01?state=read-only`).
const READ_ONLY_TOP: f32 = 56.;
const READ_ONLY_END: f32 = 18.;
const READ_ONLY_HEIGHT: f32 = 20.;

/// What the pane shows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Phase {
    /// The session's terminals are being read.
    Listing,
    /// The session has no agent terminal.
    NoTerminal,
    /// The session's runner is offline and it has no agent terminal.
    HarnessOff,
    /// The viewer may not write to the terminal, or the server could not
    /// list it.
    Unavailable,
    /// The first dial is on its way.
    Connecting,
    Live,
    /// A transport failure; the next dial waits its turn.
    Reconnecting,
    /// Closed for good, with the reason the overlay names.
    Closed(String),
    /// The server refused this viewer (`1008`, or 401/403 on the handshake).
    Denied,
}

/// Copying through the system clipboard, decided while the pane stays open
/// (`terminalClipboardPreferences.ts`; "Ask before copying").
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CopyChoice {
    #[default]
    Ask,
    Allow,
    Block,
}

/// The pane's bounds and cell size from the last paint.
type Painted = (Bounds<Pixels>, Size<Pixels>);

pub struct TerminalPane {
    source: SessionSource,
    session_id: String,
    mode: AttachMode,
    phase: Phase,
    emulator: Emulator,
    attach: Option<Attach>,
    terminal_id: Option<String>,
    /// Redials since the attach last stayed open long enough.
    attempt: usize,
    opened_at: Option<Instant>,
    grid: (u16, u16),
    /// The grid's bounds and cell size at the last paint.
    layout: Rc<Cell<Option<Painted>>>,
    focus: FocusHandle,
    selecting: bool,
    scroll_carry: f32,
    last_input: Option<Instant>,
    copy: CopyChoice,
    /// A copy waiting for the viewer's consent.
    pending_copy: Option<String>,
    /// Whether the consent card's "Remember my choice" is ticked.
    remember_copy: bool,
    toast: Option<SharedString>,
    palette_dark: Option<bool>,
    /// Why the last Resume session failed.
    resume_error: Option<String>,
    _list: Option<Task<()>>,
    _resume: Option<Task<()>>,
    _retry: Option<Task<()>>,
    _toast: Option<Task<()>>,
    _poll: Task<()>,
}

impl TerminalPane {
    /// Opens the Terminal view of the session `session_id`. The owner
    /// attaches to write; anyone else reads, sending nothing, and the server
    /// stays the authority on both.
    pub fn new(
        source: SessionSource,
        session_id: String,
        mode: AttachMode,
        runner_online: Option<bool>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let poll = cx.spawn_in(window, async move |this, cx| {
            loop {
                cx.background_executor().timer(TERMINAL_POLL).await;
                if this
                    .update_in(cx, |this, window, cx| this.poll(window, cx))
                    .is_err()
                {
                    return;
                }
            }
        });
        let (columns, rows) = FALLBACK_GRID;
        let mut pane = Self {
            source,
            session_id,
            mode,
            phase: Phase::Listing,
            emulator: Emulator::new(columns as usize, rows as usize),
            attach: None,
            terminal_id: None,
            attempt: 0,
            opened_at: None,
            grid: FALLBACK_GRID,
            layout: Rc::default(),
            focus: cx.focus_handle(),
            selecting: false,
            scroll_carry: 0.,
            last_input: None,
            copy: CopyChoice::Ask,
            pending_copy: None,
            remember_copy: true,
            toast: None,
            palette_dark: None,
            _list: None,
            _retry: None,
            resume_error: None,
            _resume: None,
            _toast: None,
            _poll: poll,
        };
        pane.list(runner_online, cx);
        pane
    }

    pub fn phase(&self) -> &Phase {
        &self.phase
    }

    /// Whether the screen draws with the dark palette, once it has drawn.
    pub fn palette_dark(&self) -> Option<bool> {
        self.palette_dark
    }

    /// The grid's size as the server was last told it.
    pub fn grid(&self) -> (u16, u16) {
        self.grid
    }

    /// The text of the visible screen, one line per row, for tests and
    /// checks.
    pub fn screen_text(&self) -> String {
        let screen = self.emulator.screen();
        screen
            .rows
            .iter()
            .map(|runs| {
                let mut line = String::new();
                for run in runs {
                    while line.chars().count() < run.column {
                        line.push(' ');
                    }
                    line.push_str(&run.text);
                }
                line.trim_end().to_owned()
            })
            .collect::<Vec<_>>()
            .join("\n")
    }

    /// Reports the attach read that wait for the pane.
    pub fn queued(&self) -> usize {
        self.attach.as_ref().map_or(0, Attach::waiting)
    }

    /// Lines of history kept above the screen.
    pub fn history(&self) -> usize {
        self.emulator.history()
    }

    /// Scrolls the view `lines` into the history (positive) or back down.
    pub fn scroll(&mut self, lines: i32, cx: &mut Context<Self>) {
        self.emulator.scroll(lines);
        cx.notify();
    }

    /// How far the view is scrolled into the history.
    pub fn scrolled(&self) -> usize {
        self.emulator.screen().offset
    }

    fn list(&mut self, runner_online: Option<bool>, cx: &mut Context<Self>) {
        self.phase = Phase::Listing;
        let source = self.source.clone();
        let session = self.session_id.clone();
        let listed = cx.background_spawn(async move { source.terminals(&session) });
        self._list = Some(cx.spawn(async move |this, cx| {
            let listed = listed.await;
            this.update(cx, |this, cx| this.listed(listed, runner_online, cx))
                .ok();
        }));
    }

    /// Starts the session's harness again (`retry_session`), then looks for
    /// its agent terminal anew.
    fn resume(&mut self, cx: &mut Context<Self>) {
        if self._resume.is_some() {
            return;
        }
        self.resume_error = None;
        let source = self.source.clone();
        let session = self.session_id.clone();
        let resumed = cx.background_spawn(async move { source.retry_session(&session) });
        self._resume = Some(cx.spawn(async move |this, cx| {
            let resumed = resumed.await;
            this.update(cx, |this, cx| {
                this._resume = None;
                match resumed {
                    Ok(()) => {
                        this.attach = None;
                        this.attempt = 0;
                        this.list(Some(true), cx);
                    }
                    Err(error) => {
                        this.resume_error = Some(
                            t!("terminal.resume_failed", message = error.message()).to_string(),
                        );
                    }
                }
                cx.notify();
            })
            .ok();
        }));
        cx.notify();
    }

    /// Resume session: filled in the harness-off state, outlined beside
    /// the overlay's reason (`TerminalView.tsx:468-504`, `:733-744`).
    fn render_resume(&self, outline: bool, cx: &Context<Self>) -> impl IntoElement + use<> {
        let resuming = self._resume.is_some();
        let label = if resuming {
            t!("terminal.resuming")
        } else {
            t!("terminal.resume")
        };
        let button = Button::new("terminal-resume")
            .small()
            .label(shared(label))
            .loading(resuming)
            .disabled(resuming)
            .on_click(cx.listener(|this, _, _, cx| this.resume(cx)));
        if outline {
            button.outline()
        } else {
            button.secondary()
        }
    }

    fn render_resume_error(&self, cx: &Context<Self>) -> Option<impl IntoElement + use<>> {
        let danger = cx.theme().danger;
        self.resume_error.clone().map(|error| {
            div()
                .id("terminal-resume-error")
                .text_size(px(12.))
                .text_color(danger)
                .child(shared(error))
        })
    }

    fn listed(
        &mut self,
        listed: Result<Vec<crate::server::terminal::TerminalRow>, LoadError>,
        runner_online: Option<bool>,
        cx: &mut Context<Self>,
    ) {
        self._list = None;
        match listed {
            Ok(rows) => match model::agent_terminal(&rows) {
                Some(row) => {
                    self.terminal_id = Some(row.id.clone());
                    self.phase = Phase::Connecting;
                    self.dial(cx);
                }
                None if runner_online == Some(false) => self.phase = Phase::HarnessOff,
                None => self.phase = Phase::NoTerminal,
            },
            Err(_) => self.phase = Phase::Unavailable,
        }
        cx.notify();
    }

    fn dial(&mut self, cx: &mut Context<Self>) {
        let Some(terminal) = self.terminal_id.clone() else {
            return;
        };
        let (columns, rows) = self.grid;
        self.attach = Some(Attach::start(
            self.source.clone(),
            self.session_id.clone(),
            terminal,
            self.mode,
            columns,
            rows,
        ));
        cx.notify();
    }

    fn poll(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let mut changed = self.fit();
        changed |= self.sync_palette(cx);
        let mut budget = BYTES_PER_POLL;
        while budget > 0 {
            let Some(event) = self.attach.as_ref().and_then(Attach::try_next) else {
                break;
            };
            changed = true;
            match event {
                AttachEvent::Opened => self.opened(window, cx),
                AttachEvent::Frame(TerminalFrame::Output(bytes)) => {
                    budget = budget.saturating_sub(bytes.len());
                    let answers = self.emulator.feed(&bytes);
                    if let Some(attach) = self.attach.as_ref().filter(|_| self.writes()) {
                        attach.input(answers);
                    }
                }
                AttachEvent::Frame(TerminalFrame::QueryReplies(queries)) => {
                    self.emulator.own_queries(queries);
                }
                AttachEvent::Frame(TerminalFrame::Clipboard(bytes)) => {
                    if self.writes() {
                        self.program_copy(bytes, cx);
                    }
                }
                AttachEvent::Frame(TerminalFrame::Other) => {}
                AttachEvent::Refused(refusal) => self.refused(refusal, cx),
                AttachEvent::Closed(closed) => self.closed(closed, cx),
            }
        }
        if changed {
            cx.notify();
        }
    }

    fn opened(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (columns, rows) = self.grid;
        let mut emulator = Emulator::new(columns as usize, rows as usize);
        let dark = terminal_is_dark(cx);
        emulator.set_palette(colors::palette(&AppColors::of_mode(dark, cx).terminal));
        self.emulator = emulator;
        self.palette_dark = Some(dark);
        self.phase = Phase::Live;
        self.opened_at = Some(cx.background_executor().now());
        window.focus(&self.focus, cx);
    }

    fn refused(&mut self, refusal: AttachRefusal, cx: &mut Context<Self>) {
        self.attach = None;
        match refusal {
            AttachRefusal::Unauthorized => self.phase = Phase::Denied,
            AttachRefusal::Status(status) => self.phase = Phase::Closed(status),
            AttachRefusal::Unreachable(_) => self.retry(None, cx),
        }
    }

    fn closed(&mut self, closed: TerminalClosed, cx: &mut Context<Self>) {
        self.attach = None;
        let (code, reason) = match closed {
            TerminalClosed::Closed(code, reason) => (code, reason),
            TerminalClosed::Broken => (None, String::new()),
        };
        if code == Some(model::DENIED) {
            self.phase = Phase::Denied;
            return;
        }
        let reason = if reason.is_empty() {
            code.map(|code| t!("terminal.closed_code", code = code).to_string())
                .unwrap_or_default()
        } else {
            reason
        };
        match CloseKind::of(code) {
            CloseKind::Retry => self.retry(Some(reason), cx),
            CloseKind::Final => self.phase = Phase::Closed(reason),
        }
    }

    /// Dials again after the next wait, or stays closed once the waits are
    /// spent. An attach that stayed open long enough starts them over.
    fn retry(&mut self, reason: Option<String>, cx: &mut Context<Self>) {
        let now = cx.background_executor().now();
        if self
            .opened_at
            .take()
            .is_some_and(|opened| now.saturating_duration_since(opened) >= model::STABLE)
        {
            self.attempt = 0;
        }
        let Some(delay) = model::retry_delay(self.attempt) else {
            self.phase = Phase::Closed(reason.unwrap_or_default());
            return;
        };
        self.attempt += 1;
        self.phase = Phase::Reconnecting;
        let timer = cx.background_executor().timer(delay);
        self._retry = Some(cx.spawn(async move |this, cx| {
            timer.await;
            this.update(cx, |this, cx| {
                this._retry = None;
                this.dial(cx);
            })
            .ok();
        }));
    }

    /// Fits the grid to the pane as last painted, and tells the server of
    /// a new size.
    fn fit(&mut self) -> bool {
        let Some((bounds, cell)) = self.layout.get() else {
            return false;
        };
        if cell.width <= px(0.) || cell.height <= px(0.) {
            return false;
        }
        let columns = (bounds.size.width / cell.width).floor().max(2.) as u16;
        let rows = (bounds.size.height / cell.height).floor().max(1.) as u16;
        if (columns, rows) == self.grid {
            return false;
        }
        self.grid = (columns, rows);
        self.emulator.resize(columns as usize, rows as usize);
        if let Some(attach) = self.attach.as_ref().filter(|_| self.writes()) {
            attach.resize(columns, rows);
        }
        true
    }

    /// Repaints the screen when the terminal's light or dark palette
    /// changed; says whether it did.
    fn sync_palette(&mut self, cx: &mut Context<Self>) -> bool {
        let dark = terminal_is_dark(cx);
        if self.palette_dark == Some(dark) {
            return false;
        }
        self.palette_dark = Some(dark);
        self.emulator
            .set_palette(colors::palette(&AppColors::of_mode(dark, cx).terminal));
        true
    }

    /// Whether this viewer may send anything: only the owner does.
    fn writes(&self) -> bool {
        self.mode == AttachMode::Write
    }

    /// The viewer only reads.
    pub fn read_only(&self) -> bool {
        !self.writes()
    }

    fn send(&mut self, bytes: Vec<u8>, cx: &mut Context<Self>) {
        if bytes.is_empty() || self.phase != Phase::Live || !self.writes() {
            return;
        }
        if let Some(attach) = &self.attach {
            attach.input(bytes);
            self.last_input = Some(cx.background_executor().now());
            self.emulator.scroll_to_bottom();
            self.emulator.clear_selection();
            cx.notify();
        }
    }

    fn key_down(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let keystroke = &event.keystroke;
        let modifiers = &keystroke.modifiers;
        let copy_chord = (modifiers.control && modifiers.shift) || modifiers.platform;
        if copy_chord && keystroke.key == "c" {
            self.copy_selection(cx);
            cx.stop_propagation();
            return;
        }
        if copy_chord && keystroke.key == "v" {
            if let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) {
                let bytes = keys::paste(&text, self.emulator.mode());
                self.send(bytes, cx);
            }
            cx.stop_propagation();
            return;
        }
        if let Some(bytes) = keys::bytes(keystroke, self.emulator.mode()) {
            self.send(bytes, cx);
            cx.stop_propagation();
        }
        let _ = window;
    }

    /// The cell under `position`, and which half of it.
    fn cell_at(&self, position: gpui_kit::Point<Pixels>) -> Option<(usize, usize, Side)> {
        let (bounds, cell) = self.layout.get()?;
        let x = (position.x - bounds.origin.x).max(px(0.));
        let y = (position.y - bounds.origin.y).max(px(0.));
        let column = (x / cell.width).floor() as usize;
        let row = (y / cell.height).floor() as usize;
        let within = x - cell.width * column as f32;
        let side = if within < cell.width / 2. {
            Side::Left
        } else {
            Side::Right
        };
        Some((row, column, side))
    }

    fn mouse_down(&mut self, event: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.focus, cx);
        if let Some((row, column, side)) = self.cell_at(event.position) {
            self.emulator.select_start(row, column, side);
            self.selecting = true;
            cx.notify();
        }
    }

    fn mouse_move(&mut self, event: &MouseMoveEvent, _: &mut Window, cx: &mut Context<Self>) {
        if !self.selecting || event.pressed_button != Some(MouseButton::Left) {
            return;
        }
        if let Some((row, column, side)) = self.cell_at(event.position) {
            self.emulator.select_to(row, column, side);
            cx.notify();
        }
    }

    fn mouse_up(&mut self, _: &MouseUpEvent, _: &mut Window, cx: &mut Context<Self>) {
        self.selecting = false;
        if self.emulator.selection_text().is_none() {
            self.emulator.clear_selection();
        }
        cx.notify();
    }

    fn wheel(&mut self, event: &ScrollEvent, _: &mut Window, cx: &mut Context<Self>) {
        let Some((_, cell)) = self.layout.get() else {
            return;
        };
        let delta = event.delta.pixel_delta(cell.height);
        self.scroll_carry += delta.y / cell.height;
        let lines = self.scroll_carry.trunc() as i32;
        if lines == 0 {
            return;
        }
        self.scroll_carry -= lines as f32;
        let mode = self.emulator.mode();
        let reports = self.writes()
            && mode.contains(TermMode::SGR_MOUSE)
            && mode.intersects(TermMode::MOUSE_MODE);
        if reports && !event.modifiers.shift {
            let (row, column, _) = self.cell_at(event.position).unwrap_or((0, 0, Side::Left));
            let mut bytes = Vec::new();
            for _ in 0..lines.unsigned_abs().min(50) {
                bytes.extend(keys::wheel_report(lines > 0, column, row));
            }
            if let Some(attach) = &self.attach {
                attach.input(bytes);
            }
        } else {
            self.emulator.scroll(lines);
        }
        cx.notify();
    }

    /// Copies the selection, once the viewer has allowed copying.
    pub fn copy_selection(&mut self, cx: &mut Context<Self>) {
        if let Some(text) = self.emulator.selection_text() {
            self.offer_copy(text, cx);
        }
    }

    /// A copy the program in the pane asked for: honoured only while the
    /// viewer typed into this terminal moments ago.
    fn program_copy(&mut self, bytes: Vec<u8>, cx: &mut Context<Self>) {
        let now = cx.background_executor().now();
        let typed = self
            .last_input
            .is_some_and(|input| now.saturating_duration_since(input) <= COPY_WINDOW);
        if !typed {
            return;
        }
        if let Ok(text) = String::from_utf8(bytes) {
            self.offer_copy(text, cx);
        }
    }

    fn offer_copy(&mut self, text: String, cx: &mut Context<Self>) {
        let choice = match self.copy {
            CopyChoice::Ask => match TerminalClipboard::get(self.source.server().as_str(), cx) {
                CopyPreference::Ask => CopyChoice::Ask,
                CopyPreference::Allow => CopyChoice::Allow,
                CopyPreference::Block => CopyChoice::Block,
            },
            choice => choice,
        };
        match choice {
            CopyChoice::Allow => self.write_copy(text, cx),
            CopyChoice::Ask => self.pending_copy = Some(text),
            CopyChoice::Block => self.show_toast(t!("terminal.copy_blocked").to_string(), cx),
        }
        cx.notify();
    }

    fn write_copy(&mut self, text: String, cx: &mut Context<Self>) {
        cx.write_to_clipboard(ClipboardItem::new_string(text));
        self.show_toast(t!("terminal.copied").to_string(), cx);
    }

    fn show_toast(&mut self, message: String, cx: &mut Context<Self>) {
        self.toast = Some(shared(message));
        let timer = cx.background_executor().timer(Duration::from_millis(1500));
        self._toast = Some(cx.spawn(async move |this, cx| {
            timer.await;
            this.update(cx, |this, cx| {
                this.toast = None;
                cx.notify();
            })
            .ok();
        }));
    }

    fn decide_copy(&mut self, choice: CopyChoice, once: bool, cx: &mut Context<Self>) {
        let pending = self.pending_copy.take();
        if !once {
            self.copy = choice;
            let remembered = match choice {
                CopyChoice::Allow => Some(CopyPreference::Allow),
                CopyChoice::Block => Some(CopyPreference::Block),
                CopyChoice::Ask => None,
            };
            if let Some(preference) = remembered.filter(|_| self.remember_copy) {
                TerminalClipboard::set(self.source.server().as_str(), preference, cx);
            }
        }
        match (choice, pending) {
            (CopyChoice::Allow, Some(text)) => self.write_copy(text, cx),
            (CopyChoice::Block, _) => self.show_toast(t!("terminal.copy_blocked").to_string(), cx),
            _ => {}
        }
        cx.notify();
    }
}

impl Focusable for TerminalPane {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for TerminalPane {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let muted = theme.muted_foreground;
        let foreground = theme.foreground;
        let colors = AppColors::of_mode(terminal_is_dark(cx), cx).terminal;
        match &self.phase {
            Phase::Listing => {
                return state(
                    "terminal-starting",
                    v_flex()
                        .items_center()
                        .gap_3()
                        .child(crate::spinner::spinner(px(STATE_SPINNER)).text_color(muted))
                        .child(
                            div()
                                .text_size(px(14.))
                                .text_color(foreground)
                                .child(shared(t!("terminal.starting_up"))),
                        )
                        .child(
                            div()
                                .text_size(px(12.))
                                .text_color(muted)
                                .child(shared(t!("terminal.connects_automatically"))),
                        ),
                )
                .into_any_element();
            }
            Phase::NoTerminal => {
                return state("terminal-none", line(t!("terminal.no_terminals"), muted))
                    .into_any_element();
            }
            Phase::Unavailable => {
                return state(
                    "terminal-unavailable",
                    line(t!("terminal.unavailable"), muted),
                )
                .into_any_element();
            }
            Phase::Denied => {
                let denied = shared(t!("terminal.denied"));
                return div()
                    .id("terminal-denied")
                    .test_support()
                    .role(Role::Alert)
                    .aria_label(denied.clone())
                    .size_full()
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(line(denied, foreground))
                    .into_any_element();
            }
            Phase::HarnessOff => {
                return state(
                    "terminal-harness-off",
                    v_flex()
                        .items_center()
                        .gap_1()
                        .child(line(t!("terminal.harness_off"), foreground))
                        .child(
                            div()
                                .text_size(px(12.))
                                .text_color(muted)
                                .child(shared(t!("terminal.resume_to_reconnect"))),
                        )
                        .children(self.render_resume_error(cx))
                        .child(div().pt_2().child(self.render_resume(false, cx))),
                )
                .into_any_element();
            }
            _ => {}
        }
        let focused = self.focus.is_focused(window);
        let screen = self.emulator.screen();
        let layout = self.layout.clone();
        let family = theme.mono_font_family.clone();
        let overlay = self.render_overlay(cx);
        let prompt = self
            .pending_copy
            .is_some()
            .then(|| self.render_copy_prompt(cx));
        let toast = self.toast.clone().map(|message| {
            div()
                .id("terminal-toast")
                .test_support()
                .role(Role::Status)
                .aria_label(message.clone())
                .absolute()
                .bottom_4()
                .inset_e(px(16.), cx)
                .px_3()
                .py_2()
                .rounded(px(8.))
                .bg(theme.popover)
                .border_1()
                .border_color(theme.border)
                .text_size(px(13.))
                .text_color(theme.popover_foreground)
                .child(message)
        });
        div()
            .id("terminal-pane")
            .test_support()
            .role(Role::Terminal)
            .aria_label(shared(t!("transcript.terminal_view")))
            .track_focus(&self.focus)
            .key_context("Terminal")
            .on_key_down(cx.listener(Self::key_down))
            .on_mouse_down(MouseButton::Left, cx.listener(Self::mouse_down))
            .on_mouse_move(cx.listener(Self::mouse_move))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::mouse_up))
            .on_scroll(cx.listener(Self::wheel))
            .relative()
            .size_full()
            .bg(colors.background)
            .p(px(PADDING))
            .child(
                canvas(
                    move |bounds, window, _| {
                        let cell = cell_size(&family, window);
                        layout.set(Some((bounds, cell)));
                        (cell, family)
                    },
                    move |bounds, (cell, family), window, cx| {
                        paint_screen(&screen, bounds, cell, &family, &colors, focused, window, cx);
                    },
                )
                .size_full(),
            )
            .when(self.read_only(), |pane| {
                pane.child(
                    div()
                        .id("terminal-read-only")
                        .test_support()
                        .role(Role::Status)
                        .aria_label(shared(t!("terminal.read_only")))
                        .absolute()
                        .top(px(READ_ONLY_TOP))
                        .inset_e(px(READ_ONLY_END), cx)
                        .child(
                            Tag::secondary()
                                .rounded_full()
                                .h(px(READ_ONLY_HEIGHT))
                                .child(shared(t!("terminal.read_only"))),
                        ),
                )
            })
            .children(overlay)
            .children(prompt)
            .children(toast)
            .into_any_element()
    }
}

impl TerminalPane {
    /// The connection state drawn over the grid
    /// (`TerminalView.tsx:898-959`): the pane under it at 15%.
    fn render_overlay(&self, cx: &Context<Self>) -> Option<gpui_kit::AnyElement> {
        let theme = cx.theme();
        let closed = matches!(self.phase, Phase::Closed(_));
        let (spinner, label) = match &self.phase {
            Phase::Connecting => (true, t!("terminal.connecting").to_string()),
            Phase::Reconnecting => (true, t!("terminal.reconnecting").to_string()),
            Phase::Closed(reason) => (
                false,
                t!("terminal.bridge_closed", reason = reason).to_string(),
            ),
            _ => return None,
        };
        let label = shared(label);
        Some(
            div()
                .id("terminal-overlay")
                .test_support()
                .role(Role::Status)
                .aria_label(label.clone())
                .absolute()
                .top_0()
                .left_0()
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .bg(theme.background.opacity(0.85))
                .child(
                    v_flex()
                        .items_center()
                        .gap_4()
                        .child(
                            l10n::row(cx)
                                .items_center()
                                .gap_2()
                                .text_size(px(14.))
                                .text_color(theme.foreground)
                                .when(spinner, |row| {
                                    row.child(
                                        crate::spinner::spinner(px(OVERLAY_SPINNER))
                                            .text_color(theme.foreground),
                                    )
                                })
                                .child(label)
                                .when(closed, |row| row.child(self.render_resume(true, cx))),
                        )
                        .children(self.render_resume_error(cx).filter(|_| closed)),
                )
                .into_any_element(),
        )
    }

    /// The consent card a copy waits on, as the official card asks it when
    /// the choice cannot be remembered (`TerminalClipboardPrompt.tsx:82-200`).
    fn render_copy_prompt(&self, cx: &Context<Self>) -> gpui_kit::AnyElement {
        let theme = cx.theme();
        let colors = AppColors::of(cx);
        let title = shared(t!("terminal.copy_title"));
        div()
            .id("terminal-copy-prompt")
            .test_support()
            .role(Role::Region)
            .aria_label(title.clone())
            .absolute()
            .bottom_4()
            .inset_e(px(16.), cx)
            .w(px(356.))
            .p_5()
            .rounded(px(12.))
            .border_2()
            .border_color(theme.primary.opacity(0.5))
            .bg(colors.card)
            .shadow(vec![BoxShadow {
                color: colors.menu_shadow,
                offset: point(px(0.), px(25.)),
                blur_radius: px(50.),
                spread_radius: px(-12.),
                inset: false,
            }])
            .text_size(px(14.))
            .text_color(theme.foreground)
            .child(
                l10n::row(cx)
                    .items_start()
                    .gap_3()
                    .pe(px(24.), cx)
                    .child(
                        div()
                            .rounded(px(8.))
                            .bg(theme.primary.opacity(0.1))
                            .p(px(10.))
                            .child(
                                Icon::new(IconName::Copy)
                                    .size(px(24.))
                                    .text_color(theme.primary),
                            ),
                    )
                    .child(
                        div()
                            .min_w_0()
                            .text_size(px(18.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(title),
                    ),
            )
            .child(
                div()
                    .mt_3()
                    .text_color(theme.muted_foreground)
                    .child(shared(t!("terminal.copy_description"))),
            )
            .child(
                div()
                    .mt_5()
                    .child(
                        Checkbox::new("terminal-copy-remember")
                            .label(shared(t!("terminal.copy_remember")))
                            .checked(self.remember_copy)
                            .on_click(cx.listener(|this, checked: &bool, _, cx| {
                                this.remember_copy = *checked;
                                cx.notify();
                            })),
                    )
                    .child(
                        div()
                            .mt_2()
                            .text_size(px(13.))
                            .text_color(theme.muted_foreground)
                            .child(shared(if self.remember_copy {
                                t!("terminal.copy_change_in_settings")
                            } else {
                                t!("terminal.copy_while_open")
                            })),
                    ),
            )
            .child(
                l10n::row(cx)
                    .mt_5()
                    .pt_4()
                    .border_t_1()
                    .border_color(theme.border)
                    .flex_wrap()
                    .gap_2()
                    .child(
                        Button::new("terminal-copy-allow")
                            .primary()
                            .label(shared(if self.remember_copy {
                                t!("terminal.copy_allow")
                            } else {
                                t!("terminal.copy_allow_session")
                            }))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.decide_copy(CopyChoice::Allow, false, cx)
                            })),
                    )
                    .child(
                        Button::new("terminal-copy-once")
                            .label(shared(t!("terminal.copy_once")))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.decide_copy(CopyChoice::Allow, true, cx)
                            })),
                    )
                    .child(
                        Button::new("terminal-copy-block")
                            .ghost()
                            .label(shared(t!("terminal.copy_block")))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.decide_copy(CopyChoice::Block, false, cx)
                            })),
                    ),
            )
            .child(
                div().absolute().top_3().inset_e(px(12.), cx).child(
                    Button::new("terminal-copy-dismiss")
                        .ghost()
                        .small()
                        .icon(Icon::new(IconName::Close).size(px(16.)))
                        .tooltip(shared(t!("terminal.copy_dismiss")))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.pending_copy = None;
                            cx.notify();
                        })),
                ),
            )
            .into_any_element()
    }
}

/// A centred state in place of the terminal.
fn state(id: &'static str, content: impl IntoElement) -> impl IntoElement {
    div()
        .id(id)
        .test_support()
        .role(Role::Status)
        .size_full()
        .flex()
        .items_center()
        .justify_center()
        .child(content)
}

fn line(text: impl Into<String>, color: Hsla) -> impl IntoElement {
    let text = shared(text.into());
    div().text_size(px(14.)).text_color(color).child(text)
}

/// The cell of the code font at its size: one advance wide and its ascent
/// and descent tall.
fn cell_size(family: &SharedString, window: &Window) -> Size<Pixels> {
    let text_system = window.text_system();
    let font_id = text_system.resolve_font(&font(family.clone()));
    let font_size = px(FONT_SIZE);
    let width = text_system
        .advance(font_id, font_size, 'm')
        .map(|advance| advance.width)
        .unwrap_or(font_size * 0.6);
    let height = (text_system.ascent(font_id, font_size)
        + text_system.descent(font_id, font_size).abs())
    .ceil()
    .max(font_size);
    size(width, height)
}

#[allow(clippy::too_many_arguments)]
fn paint_screen(
    screen: &Screen,
    bounds: Bounds<Pixels>,
    cell: Size<Pixels>,
    family: &SharedString,
    colors: &TerminalColors,
    focused: bool,
    window: &mut Window,
    cx: &mut App,
) {
    let origin = bounds.origin;
    let at = |row: usize, column: usize| {
        point(
            origin.x + cell.width * column as f32,
            origin.y + cell.height * row as f32,
        )
    };
    for (row, runs) in screen.rows.iter().enumerate() {
        for run in runs {
            let (_, background) = colors::resolve(&run.style, colors);
            if let Some(background) = background {
                window.paint_quad(fill(
                    Bounds::new(
                        at(row, run.column),
                        size(cell.width * run.cells as f32, cell.height),
                    ),
                    background,
                ));
            }
        }
        if let Some(Some((start, end))) = screen.selection.get(row) {
            window.paint_quad(fill(
                Bounds::new(
                    at(row, *start),
                    size(cell.width * (end - start + 1) as f32, cell.height),
                ),
                colors.selection,
            ));
        }
    }
    let cursor = screen
        .cursor
        .filter(|(row, column)| *row < screen.lines && *column < screen.columns);
    if let Some((row, column)) = cursor {
        let bounds = Bounds::new(at(row, column), cell);
        if focused {
            window.paint_quad(fill(bounds, colors.cursor));
        } else {
            window.paint_quad(outline(bounds, colors.cursor, Default::default()));
        }
    }
    for (row, runs) in screen.rows.iter().enumerate() {
        for run in runs {
            if run.text.trim().is_empty() && !run.style.underline && !run.style.strikeout {
                continue;
            }
            let cursor_here = focused
                && cursor.is_some_and(|(cursor_row, cursor_column)| {
                    cursor_row == row
                        && cursor_column >= run.column
                        && cursor_column < run.column + run.cells
                });
            if cursor_here && !run.style.wide {
                let (cursor_row, cursor_column) = cursor.unwrap_or_default();
                let split = cursor_column - run.column;
                let chars: Vec<char> = run.text.chars().collect();
                if chars.len() == run.cells {
                    let before: String = chars[..split].iter().collect();
                    let under: String = chars[split..=split].iter().collect();
                    let after: String = chars[split + 1..].iter().collect();
                    paint_text(
                        &before, run, run.column, row, None, at, cell, family, colors, window, cx,
                    );
                    paint_text(
                        &under,
                        run,
                        cursor_column,
                        cursor_row,
                        Some(colors.background),
                        at,
                        cell,
                        family,
                        colors,
                        window,
                        cx,
                    );
                    paint_text(
                        &after,
                        run,
                        cursor_column + 1,
                        row,
                        None,
                        at,
                        cell,
                        family,
                        colors,
                        window,
                        cx,
                    );
                    continue;
                }
            }
            let color = cursor_here.then_some(colors.background);
            paint_text(
                &run.text, run, run.column, row, color, at, cell, family, colors, window, cx,
            );
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn paint_text(
    text: &str,
    run: &Run,
    column: usize,
    row: usize,
    color: Option<Hsla>,
    at: impl Fn(usize, usize) -> gpui_kit::Point<Pixels>,
    cell: Size<Pixels>,
    family: &SharedString,
    colors: &TerminalColors,
    window: &mut Window,
    cx: &mut App,
) {
    if text.is_empty() {
        return;
    }
    let (foreground, _) = colors::resolve(&run.style, colors);
    let foreground = color.unwrap_or(foreground);
    let mut face = font(family.clone());
    if run.style.bold {
        face.weight = FontWeight::BOLD;
    }
    if run.style.italic {
        face.style = FontStyle::Italic;
    }
    let text_run = TextRun {
        len: text.len(),
        font: face,
        color: foreground,
        background_color: None,
        underline: run.style.underline.then(|| UnderlineStyle {
            thickness: px(1.),
            color: Some(foreground),
            wavy: false,
        }),
        strikethrough: run.style.strikeout.then(|| StrikethroughStyle {
            thickness: px(1.),
            color: Some(foreground),
        }),
    };
    let width = if run.style.wide {
        cell.width * 2.
    } else {
        cell.width
    };
    let shaped = window.text_system().shape_line(
        SharedString::from(text.to_owned()),
        px(FONT_SIZE),
        &[text_run],
        Some(width),
    );
    shaped
        .paint(
            at(row, column),
            cell.height,
            TextAlign::Left,
            None,
            window,
            cx,
        )
        .ok();
}

/// Whether the terminal draws dark now: the app's mode unless the
/// terminal theme pins one.
fn terminal_is_dark(cx: &App) -> bool {
    TerminalTheme::get(cx).is_dark(cx.theme().mode.is_dark())
}
