use gpui_kit::base::{A11yDisabledExt as _, LogicalStyledExt as _, Selectable as _};
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, ElementExt as _, Icon, IconName, Sizable as _,
    button::{Button, ButtonCustomVariant, ButtonVariants as _},
    diff::{DiffFile, DiffState},
    input::{InputEvent, InputState, TextareaState},
    scroll::ScrollableElement as _,
    v_flex,
};
use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::time::{Duration, Instant};

use gpui_kit::{
    Anchor, AnyElement, App, AppContext as _, Bounds, BoxShadow, ClickEvent, ClipboardItem,
    Context, Div, Entity, EventEmitter, ExternalPaths, FocusHandle, Focusable as _, Font,
    FontWeight, Hsla, InteractiveElement as _, IntoElement, KeyDownEvent, ListAlignment,
    ListOffset, ListState, MouseButton, ParentElement as _, Pixels, Render, Role, ScrollEvent,
    SharedString, StatefulInteractiveElement as _, Styled as _, StyledImage as _, StyledText, Task,
    TestSupportExt as _, TextRun, Window, anchored, deferred, div, img, linear_color_stop,
    linear_gradient, list, point, prelude::FluentBuilder as _, px, transparent_black,
};
use rust_i18n::t;

use super::actions::{self, MessageActions};
use super::approval::{
    self, Approval, Enter, Sends, Verdict,
    view::{Act, Focus, FormFocus},
};
use super::copy::COPIED_FOR;
use super::history::{self, History};
use super::large::{self, LargeText, Shape};
use super::lightbox::{self, Lightbox, LightboxEvent};
use super::markdown::{self, Author, PROSE_WIDTH};
use super::model::{
    AssistantBubble, Attachment, Bubble, Bubbles, LineCounts, Moment, NoteKind, Part, RunCategory,
    RunSummary, ToolIcon, ToolRow, ToolState, ToolTitle, Transcript,
};
use super::recovery::{Liveness, Next, Recovery};
use super::sent_image::Sent;
use super::source::{self, Follow, Followed, Refusal, StreamEnd};
use super::startup::{Startup, stage_key};
use super::tool_body::{ToolCards, render_tool_body};
use super::work;
use crate::assets;
use crate::changes::model::{self as changes, Changes, Opened, Review, Section};
use crate::changes::view as changes_view;
use crate::changes::workspace::{self, Scope};
use crate::composer::model::{Host, SessionContext};
use crate::composer::{Composer, ComposerEvent, SendFailure};
use crate::right_panel::{self, Tab};
use crate::server::stream::SessionEvent;
use crate::server::terminal::AttachMode;
use crate::server::wire::{ItemPage, SessionRow, SessionSnapshot, StartupInput};
use crate::sessions::{LoadError, SessionSource, lucide};
use crate::settings::TranscriptView;
use crate::shared;
use crate::sign_in::SignInEnded;
use crate::sub_agents::graph;
use crate::sub_agents::model::{self as agents, MAX_DEPTH, Tree};
use crate::sub_agents::view as agents_view;
use crate::terminal::{TerminalPane, model as terminal_model};
use crate::theme::AppColors;
use crate::{l10n, menu};

/// The transcript column (`--chat-column-width: 48rem`, `chatLayout.ts:1-2`).
pub(super) const COLUMN_WIDTH: f32 = 768.;
/// The official `md` breakpoint: a narrower window gives the column 16 px
/// gutters (`px-4`); a wider one up to 28 px while its pane is not much
/// wider than the column (`md:px-[clamp(0px,calc((var(--chat-column-width)
/// +3.5rem-100cqi)*0.5),1.75rem)]`, `Transcript.tsx:495`).
pub(super) const NARROW_WINDOW: f32 = 768.;
/// A user bubble (`max-w-[640px]`, `chatBubbleParts.tsx:1316`).
pub(super) const USER_BUBBLE_WIDTH: f32 = 640.;
/// The column's padding (`pt-20 pb-6`) and the space between rows (`gap-4`).
pub(super) const COLUMN_TOP: f32 = 80.;
const COLUMN_BOTTOM: f32 = 24.;
/// How far up a sub-agent's parents the Agents tree looks for its root
/// (`MAX_ROOT_WALK_HOPS`, `hooks/useSession.ts:33`).
/// Below this panel width the Changes header folds its section names
/// (`FoldingSectionTabs`, `ChangesReview.tsx:251-265`).
const FOLD_BELOW: f32 = 440.;

const ROOT_WALK_HOPS: usize = 8;
pub(super) const ROW_GAP: f32 = 16.;
/// Message text (`text-message`, 14 px on a 1.6 line).
pub(super) const TEXT: f32 = 14.;
pub(super) const LINE: f32 = 22.4;
/// `text-sm`: 13 px on a 1.3 line.
pub(super) const SMALL: f32 = 13.;
pub(super) const SMALL_LINE: f32 = 16.9;
/// The plain view of a large message: `text-sm` on the message's 1.6 line.
const PLAIN_LINE: f32 = 20.8;
/// "Show full prompt" (`text-xs`).
const PROMPT_TOGGLE: f32 = 12.;
/// A system note's text: the column less the note's padding, icon and gap.
const SYSTEM_TEXT_WIDTH: f32 = COLUMN_WIDTH - 12. - 14. - 6.;
/// The header (`md:h-12`), its glass's opaque part and its fade below it
/// (`.session-header-glass::before`, `inset: 0 0 -12px`, mask 55% to 100%).
pub(super) const HEADER: f32 = 48.;
/// The header's start inset while the sidebar is closed, clear of the
/// shell's Open sidebar button.
const OPENER_ROOM: f32 = 52.;
/// A fold brought to the top lands below the header's fade.
pub(super) const SNAP_GAP: f32 = 12.;
/// The header's starting branch: caption text and a 14 px branch icon,
/// as the list rows show it (`text-sm`, `size-3.5`).
const BRANCH_TEXT: f32 = 13.;
const BRANCH_ICON: f32 = 14.;
const GLASS_SOLID: f32 = 33.;
const GLASS_FADE: f32 = 27.;
/// The transcript's fade into the bottom edge (`chat-scroll-fade`).
pub(super) const BOTTOM_FADE: f32 = 32.;
/// The empty state's heading (`text-2xl`, 24 px on 32 px).
const EMPTY_HEADING: f32 = 24.;
/// The failed state's heading (`text-lg`) and width (`max-w-md`).
const FAILED_HEADING: f32 = 18.;
const FAILED_WIDTH: f32 = 448.;
/// The error pill (`w-[560px] rounded-[12px] p-[8px]`, its tone at 4% over
/// the background and a 1 px border at 32%, `StatusBlocks.tsx:503-521`).
const NOTICE_WIDTH: f32 = 560.;
const NOTICE_RADIUS: f32 = 12.;
const NOTICE_PADDING: f32 = 8.;
/// The dashed rule behind the pill: 2 px dashes 4 px apart
/// (`repeating-linear-gradient(… 0 2px, transparent 2px 6px)`), across
/// the column.
const NOTICE_DASH: f32 = 2.;
const NOTICE_DASH_GAP: f32 = 4.;
const NOTICE_DASHES: usize = (COLUMN_WIDTH / (NOTICE_DASH + NOTICE_DASH_GAP)) as usize + 1;
/// The pill's headline and message line (`leading-6`).
const NOTICE_LINE: f32 = 24.;

/// How often the page takes what its stream's thread received. The thread
/// does not wake the page itself, for the reason the session list polls its
/// socket (`sessions::LIVE_POLL`): GPUI's test scheduler takes a wake from a
/// thread of its own making for non-determinism.
pub const STREAM_POLL: Duration = Duration::from_millis(50);

gpui_kit::actions!(
    omnigent_native,
    [
        /// Enter on a question prompt: the next step, or Submit once every
        /// question is answered and shown (`AskUserQuestionForm.tsx:399-426`).
        QuestionEnter,
        /// Esc on a question prompt: Cancel (`AskUserQuestionForm.tsx:428-439`).
        QuestionEscape,
        /// Toggle Chat / Terminal view (`view.mode`,
        /// `lib/shortcuts/registry.ts:597-601`).
        ToggleView
    ]
);

/// A digit key on a question prompt: picks the row it numbers, the own
/// answer after the options (`AskUserQuestionForm.tsx:441-466`).
#[derive(Clone, Debug, PartialEq, gpui_kit::Action)]
#[action(namespace = omnigent_native, no_json)]
pub struct QuestionDigit(pub usize);

/// The key context of the session pane while a question prompt waits,
/// where Enter, Esc and the digits answer it.
pub const QUESTION_CONTEXT: &str = "QuestionPrompt";
/// How long each running label shows (`ROTATE_MS`,
/// `hooks/useWorkingLabelTick.ts:20`).
pub const WORKING_ROTATION: Duration = Duration::from_secs(5);
/// How often a running call's time moves (`useElapsedDuration` ticks twice
/// a second, `ToolCard.tsx:905-927`).
const CALL_TICK: f64 = 0.5;
/// How long the snapshot waits for the stream to answer before it is read
/// anyway.
const STREAM_OPEN_WAIT: Duration = Duration::from_secs(10);
/// The most lines an own answer to a question grows to before it scrolls.
const OWN_ANSWER_ROWS: usize = 8;
/// The running indicator's labels, in the official order
/// (`WORKING_MESSAGES`, `chatBubbleParts.tsx:666-683`).
const WORKING_LABELS: [&str; 16] = [
    "working",
    "cooking",
    "crunching",
    "tinkering",
    "pondering",
    "brewing",
    "noodling",
    "wrangling",
    "conjuring",
    "assembling",
    "percolating",
    "untangling",
    "scheming",
    "finagling",
    "whirring",
    "puzzling",
];
/// Otto beside the running label (`h-4`).
const WORKING_MASCOT: f32 = 16.;
/// The follow-bottom slack (`Transcript.tsx:920-930`).
/// Where a file link's dotted underline sits, from the row's top: the
/// baseline plus `underline-offset-2`.
const LINK_UNDERLINE: f32 = 18.;
/// Dots enough for the widest title.
const LINK_DOTS: usize = (COLUMN_WIDTH / 2.) as usize;
const BOTTOM_SLACK: f32 = 2.;
/// What a page key and an arrow key scroll, as Chromium scrolls a page:
/// 87.5% of the view, and 40 px.
const PAGE_STEP: f32 = 0.875;
const LINE_STEP: f32 = 40.;
/// How far past the view rows are laid out, above and below it, so a
/// scroll does not show them appear (the official virtualizer keeps six
/// rows of overscan, `Transcript.tsx:1233`).
const OVERDRAW: f32 = 900.;
/// The height a row is taken to have until it is laid out, as the
/// official virtualizer estimates one (`estimateSize`, `Transcript.tsx:1230`).
const ROW_ESTIMATE: f32 = 280.;
/// The row that shows while an older page loads (`HistoryLoadingIndicator`,
/// `chatBubbleParts.tsx:1982-1992`): `py-2` around a 22.4 px line, its
/// loader `size-4`, 8 px before its text.
const LOADING_ROW: f32 = 8. + LINE + 8.;
const LOADING_SPINNER: f32 = 16.;
/// The key of the scroll's first entry, [`Row::Head`].
const HEAD_KEY: &str = "head";
/// The footer entry's key.
const FOOTER_KEY: &str = "footer";
/// How far an anchored row may sit from its place before it is put back:
/// layout rounding.
const HOLD_SLACK: f32 = 0.5;
/// The header's "…" button (`icon-xs`), its glyph, and its menu's least
/// width (`min-w-56`) and glyphs (`size-3.5`).
pub(super) const ACTIONS_BUTTON: f32 = 24.;
pub(super) const ACTIONS_ICON: f32 = 14.;
const MENU_MIN_WIDTH: f32 = 224.;
const MENU_ICON: f32 = 14.;

pub enum TranscriptEvent {
    /// The server no longer accepts the sign-in the snapshot was read with.
    SignInEnded(Box<SignInEnded>),
    /// The snapshot was read and the session shows, with its composer.
    Opened,
    /// The viewer picked Mark as unread in the header's menu.
    MarkUnread,
    /// The viewer picked Open in new window in the header's menu.
    OpenInNewWindow,
    /// The viewer picked Start a new chat on the error page.
    StartNewChat,
    /// The viewer opened another session from this one: a sub-agent, or
    /// the session that delegated to this one.
    OpenSession(String),
    /// The viewer selected the note that the server is unreachable.
    ServerUnreachable,
    /// The server says the session does not exist.
    Missing,
    /// The viewer picked "Copy message to new session" under a first
    /// message the server could not deliver.
    CopyToNewSession(StartupInput),
}

/// An item of the header's "…" menu (`HeaderConversationMenu.tsx:330-524`),
/// in the design's order. Open in new window and Mark as unread work so far; the others are
/// drawn disabled (decision S21-1).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum HeaderAction {
    OpenInNewWindow,
    Pin,
    MarkUnread,
    Archive,
}

impl HeaderAction {
    fn enabled(self) -> bool {
        matches!(self, Self::OpenInNewWindow | Self::MarkUnread)
    }
}

// One page holds one state; the loaded transcript is not moved about.
#[allow(clippy::large_enum_variant)]
enum State {
    Loading,
    Loaded(Box<Transcript>),
    Failed(LoadError),
}

/// The open session's transcript, read from its snapshot and kept live by
/// its stream. One page shows one session: opening another makes a new
/// page, and dropping this one stops its stream, so nothing the last one
/// was still reading can reach it.
pub struct TranscriptPage {
    source: SessionSource,
    session_id: String,
    /// The session's composer, which the shell keeps across visits.
    composer: Entity<Composer>,
    /// The newest send failure the page has shown.
    newest_failure: Option<u64>,
    /// How many sends the composer had seen taken at the last look.
    accepted: u64,
    /// The stream was opened again and the snapshot is being read once
    /// more, with the rows left in place: what the new stream sends waits
    /// for the snapshot, as on the first read.
    reloading: bool,
    state: State,
    /// The rows the transcript draws, in order, as of its last change.
    rows: Rc<Rows>,
    /// The transcript's scroll: only the rows in view and a bounded margin
    /// around them are laid out and drawn (D12-6).
    list: ListState,
    /// The scroll view's height at the last frame and whether its newest
    /// row was in view then, so a view that shrinks under a taller composer
    /// keeps following (the official `ResizeObserver`, `Transcript.tsx:1056-1072`).
    viewport: Rc<Cell<(Pixels, bool)>>,
    follow: Follow,
    /// How the stream ended for good, once it has: the page then follows
    /// nothing until it is opened again. A stream lost otherwise is opened
    /// again, with nothing shown meanwhile.
    ended: Option<StreamEnd>,
    /// The stream has gone unanswered long enough that the connection
    /// notice shows while it is tried again in the background.
    offline: bool,
    /// The window's server has been unreachable long enough to say so.
    server_unreachable: bool,
    /// The stream was opened once more after a 401 whose sign-in renewed,
    /// and has not opened since: another 401 stops it for good.
    renewed: bool,
    liveness: Liveness,
    recovery: Recovery,
    /// The connection notice: unfolded to its message, dismissed, and
    /// whether its message was just copied.
    notice: Notice,
    /// The launch failure's pill.
    sandbox_notice: Notice,
    /// The same for each recorded failure's pill, by its item id.
    failures: HashMap<String, Notice>,
    /// Whether a row shows a running call, whose time moves.
    running: bool,
    /// A sent image open at full size, and its close subscription.
    lightbox: Option<(Entity<Lightbox>, gpui_kit::Subscription)>,
    /// Which tool rows and folds are open, and how opened calls show.
    tools: ToolCards,
    /// Set when an opened `Worked for` fold came to the top: the view no
    /// longer rides the bottom until the reader scrolls again, as the
    /// official snap releases StickToBottom's lock (`escapedFromLock`).
    escaped: bool,
    /// The request an Inbox entry opened the session at, until its card is
    /// among the rows and brought into view.
    reveal: Option<String>,
    /// Stream events that came before the snapshot, applied on top of it.
    pending: Vec<(SessionEvent, Moment)>,
    /// The page's start on the executor's clock, for [`Moment::clock`].
    epoch: Instant,
    /// The header's menu: open, with its highlighted item by place, if any.
    menu: Option<Option<usize>>,
    menu_focus: FocusHandle,
    actions_focus: FocusHandle,
    /// The transcript's own focus, taken by a click in it, so the page keys
    /// scroll it as they scroll the official page.
    scroll_focus: FocusHandle,
    /// Whether the menu offers Mark as unread: not for a muted session
    /// (`canFlagUnread`, `HeaderConversationMenu.tsx:437-447`).
    mark_unread_offered: bool,
    /// When the session last started working, on [`Moment::clock`].
    working_since: Option<f64>,
    /// The running label and call time last drawn.
    ticks: (u64, u64),
    /// The approval verdicts on their way to the server.
    verdicts: Sends,
    /// When the next older page is read, and whether one is on its way.
    history: History,
    /// The row the reader was reading when an older page came, held at
    /// the same place in the view until the reader scrolls (D12-5).
    hold: Rc<RefCell<Option<Hold>>>,
    /// The height of each entry as last drawn, by its key.
    heights: Rc<RefCell<HashMap<SharedString, Pixels>>>,
    /// The scroll's bounds and how far it was scrolled at the last frame,
    /// to tell which way the scrollbar is dragged and whether the rows
    /// grew under a reader at the bottom.
    frame: Rc<Cell<Frame>>,
    _older: Option<Task<()>>,
    /// The own answer typed to each question of each question prompt still
    /// open, by elicitation id and question place, kept until the prompt is
    /// answered for good so a failed Submit brings the text back.
    own_answers: HashMap<(String, usize), OwnAnswer>,
    /// The focus of each open question prompt's card and rows.
    question_focus: HashMap<String, FormFocus>,
    /// What the session's list row says it waits for in the agent's
    /// terminal, which seeds each snapshot read.
    listed_blocked_on: Option<String>,
    /// The session's title as its list row has it now, which follows the
    /// server's renames after the snapshot was read.
    listed_title: Option<String>,
    /// Whether the session's host is connected, as the session-updates
    /// socket or the health poll last said, and whether the composer has
    /// yet to show it.
    live_host_online: Option<bool>,
    live_host_pending: bool,
    /// Whether the session's embedded terminal can be opened from here:
    /// the session is terminal-first.
    terminal_route: bool,
    /// The Terminal view while it shows; dropping it detaches.
    terminal: Option<Entity<TerminalPane>>,
    _load: Option<Task<()>>,
    _refresh: Option<Task<()>>,
    _retry: Option<Task<()>>,
    _poll: Task<()>,
    _composer: [gpui_kit::Subscription; 2],
    _model: Option<Task<()>>,
    /// The sub-agents under the session, or under its parent for a
    /// sub-agent, as the Agents panel lists them.
    agents: Tree,
    /// Whether the right panel with its Agents tab shows.
    agents_open: bool,
    /// The sub-agents whose own sub-agents the panel folds away.
    agents_collapsed: HashSet<String>,
    /// A read of the tree is on its way, and whether another is wanted
    /// after it.
    agents_reading: bool,
    agents_stale: bool,
    _agents: Option<Task<()>>,
    /// The top of a sub-agent's delegation chain, once walked to
    /// (`useRootSessionId`, `hooks/useSession.ts:115-156`), and the root's
    /// snapshot, which the graph's top node shows.
    delegation_root: Option<String>,
    root_snapshot: Option<SessionSnapshot>,
    _delegation: Option<Task<()>>,
    /// The Agents panel's List or Graph view, where the graph sits, and the
    /// graph area's size as last drawn.
    agents_mode: agents_view::Mode,
    graph_view: Option<graph::View>,
    graph_measured: agents_view::Measured,
    /// The title of the session that delegated to this one, for a
    /// sub-agent's breadcrumb.
    parent_title: Option<String>,
    parent_name: Option<String>,
    _parent: Option<Task<()>>,
    /// This page is its session window's own session, which the header's
    /// menu does not offer to open in a new window.
    own_window: bool,
    /// The sidebar is closed, so the header leaves room for Open sidebar.
    sidebar_closed: bool,
    /// The right panel's tab.
    panel_tab: Tab,
    /// The session's changed files, as the Changes tab shows them.
    changes: Changes,
    changes_search: Entity<InputState>,
    /// A read of the list is on its way, and whether another is wanted
    /// after it.
    changes_reading: bool,
    changes_stale: bool,
    /// Whether the session was working at the last look, so that it
    /// settling reads the list again.
    changes_working: bool,
    /// The open file's line diff.
    diff: Option<Entity<DiffState>>,
    _changes: Option<Task<()>>,
    _changes_due: Option<Task<()>>,
    _diff: Option<Task<()>>,
    _git: Option<Task<()>>,
    _support: Option<Task<()>>,
    _commits: Option<Task<()>>,
    _changes_search: gpui_kit::Subscription,
}

/// An error pill: the connection notice, the turn the lost stream failed,
/// or a recorded failure by its item id.
#[derive(Clone)]
enum Pill {
    Stream,
    Turn,
    Item(String),
    /// The session's managed sandbox did not launch.
    Sandbox,
}

impl Pill {
    fn id(&self) -> String {
        match self {
            Self::Stream => "transcript-stream-ended".into(),
            Self::Turn => "transcript-turn-failed".into(),
            Self::Item(id) => format!("transcript-error-{id}"),
            Self::Sandbox => "transcript-sandbox-failed".into(),
        }
    }
}

/// What a pill says.
struct PillText {
    headline: String,
    message: String,
    neutral: bool,
}

/// What the viewer did with the connection notice (`ErrorBanner`'s
/// `expanded`, `dismissed` and `copiedTarget`, `StatusBlocks.tsx:374-386`).
/// A new notice starts afresh, as the official card is mounted anew.
#[derive(Default)]
struct Notice {
    open: bool,
    dismissed: bool,
    copied: bool,
    _copied_reset: Option<Task<()>>,
}

/// The transcript's rows as of its last change: what each list entry
/// shows, keyed by what it shows so the scroll keeps its place across
/// changes. The entries are the head, the settled bubbles, the `rest`
/// (the other bubbles and the send failures, all placed after the
/// settled messages), then the footer; none while nothing is loaded.
#[derive(Default)]
struct Rows {
    loaded: bool,
    bubbles: Bubbles,
    /// Which bubble keeps its message actions shown.
    kept: Option<usize>,
    /// The first approval card still waiting, which sits a gap lower.
    first_pending: Option<usize>,
    /// Whether a user or assistant message anchors the latest turn's
    /// spacer under the last row.
    anchored: bool,
    /// The composer's send failures, by id, with the rows above each.
    failures: Vec<(u64, usize)>,
    rest: Vec<(Row, SharedString)>,
}

impl Rows {
    /// How many entries the scroll holds.
    fn count(&self) -> usize {
        if self.loaded {
            self.bubbles.settled_len() + self.rest.len() + 2
        } else {
            0
        }
    }

    fn row(&self, at: usize) -> Option<Row> {
        let settled = self.bubbles.settled_len();
        match at {
            _ if at >= self.count() => None,
            0 => Some(Row::Head),
            _ if at <= settled => Some(Row::Bubble(at - 1)),
            _ if at == self.count() - 1 => Some(Row::Footer),
            _ => Some(self.rest[at - 1 - settled].0),
        }
    }

    fn key(&self, at: usize) -> Option<SharedString> {
        let settled = self.bubbles.settled_len();
        match at {
            _ if at >= self.count() => None,
            0 => Some(SharedString::new_static(HEAD_KEY)),
            _ if at <= settled => Some(self.bubbles.settled_key(at - 1)),
            _ if at == self.count() - 1 => Some(SharedString::new_static(FOOTER_KEY)),
            _ => Some(self.rest[at - 1 - settled].1.clone()),
        }
    }

    /// Every entry's key, in order.
    fn keys(&self) -> impl Iterator<Item = SharedString> + '_ {
        (0..self.count()).filter_map(|at| self.key(at))
    }

    /// The entry of the bubble `bubble`.
    fn entry_of(&self, bubble: usize) -> Option<usize> {
        let settled = self.bubbles.settled_len();
        if bubble < settled {
            return Some(bubble + 1);
        }
        self.rest
            .iter()
            .position(|(row, _)| matches!(row, Row::Bubble(at) if *at == bubble))
            .map(|at| at + 1 + settled)
    }

    /// The rows the reader sees, to tell whether a page showed anything
    /// new: every row, and each part of the first turn, since a page of an
    /// older part of that turn joins it rather than adding a row. A folded
    /// run of work counts once however many calls it holds, as the
    /// official count of rendered rows (`rowCount`,
    /// `chatBubbleParts.tsx:2047-2058`).
    fn shown(&self) -> usize {
        let first = match self.bubbles.get(0) {
            Some(Bubble::Assistant(turn)) => turn.parts().len().saturating_sub(1),
            _ => 0,
        };
        self.bubbles.len() + first
    }
}

/// A row held at `y` from the top of the view, by its entry's key, and
/// what had the keyboard when it was held: a move of the keyboard's focus
/// lets go of the row, so the control it reaches can come into view.
#[derive(Clone, Debug)]
struct Hold {
    key: SharedString,
    y: Pixels,
    focus: Option<FocusHandle>,
}

/// The scroll as the last frame drew it.
#[derive(Clone, Copy, Default)]
struct Frame {
    bounds: Bounds<Pixels>,
    top: Pixels,
    /// The most it could be scrolled.
    max: Pixels,
    /// The list dropped the heights it knew, its width having changed.
    resized: bool,
}

/// One entry of the scroll.
#[derive(Clone, Copy)]
enum Row {
    /// The column's top padding, and the loading row while an older page
    /// is on its way, above the first row.
    Head,
    /// A send failure, by its id.
    Failure(u64),
    Bubble(usize),
    /// The connection notice and the Working row, under the last row.
    Footer,
}

impl EventEmitter<TranscriptEvent> for TranscriptPage {}

impl TranscriptPage {
    pub fn new(
        source: SessionSource,
        session_id: String,
        composer: Entity<Composer>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let changes_search = cx.new(|cx| {
            InputState::new(window, cx).placeholder(shared(t!("changes.search_placeholder")))
        });
        let searched = cx.subscribe_in(
            &changes_search,
            window,
            |_, _, event: &InputEvent, _, cx| {
                if matches!(event, InputEvent::Change) {
                    cx.notify();
                }
            },
        );
        let observed = cx.observe_in(&composer, window, |this, composer, window, cx| {
            let composer = composer.read(cx);
            let (failure, accepted) = (
                composer.failures().last().map(|f| f.id),
                composer.accepted(),
            );
            this.composer_changed(failure, accepted, window, cx);
            cx.notify();
        });
        let taken = cx.subscribe_in(
            &composer,
            window,
            |this, _, event: &ComposerEvent, window, cx| match event {
                ComposerEvent::ModelTaken(snapshot) => this.model_taken(snapshot, window, cx),
                ComposerEvent::OpenSession(id) => this.open_session(id, cx),
                _ => {}
            },
        );
        let liveness = Liveness::of(cx);
        let follow = source::follow(source.clone(), session_id.clone(), liveness.stall);
        let list = ListState::new(0, ListAlignment::Top, px(OVERDRAW));
        let page = cx.weak_entity();
        // A turn of the wheel is the reader's: it takes the view back from a
        // snapped fold.
        list.set_scroll_handler(move |_, _, cx| {
            page.update(cx, |page, _| {
                page.escaped = false;
                page.release_hold();
            })
            .ok();
        });
        let poll = cx.spawn_in(window, async move |this, cx| {
            loop {
                cx.background_executor().timer(STREAM_POLL).await;
                if this
                    .update_in(cx, |this, window, cx| this.take_events(window, cx))
                    .is_err()
                {
                    return;
                }
            }
        });
        let mut page = Self {
            source,
            session_id,
            newest_failure: composer.read(cx).failures().last().map(|f| f.id),
            accepted: composer.read(cx).accepted(),
            reloading: false,
            composer,
            state: State::Loading,
            rows: Rc::default(),
            list,
            viewport: Rc::new(Cell::new((px(0.), true))),
            follow,
            ended: None,
            offline: false,
            server_unreachable: false,
            renewed: false,
            liveness,
            recovery: Recovery::default(),
            notice: Notice::default(),
            sandbox_notice: Notice::default(),
            failures: HashMap::new(),
            running: false,
            lightbox: None,
            tools: ToolCards::default(),
            escaped: false,
            reveal: None,
            pending: Vec::new(),
            epoch: cx.background_executor().now(),
            menu: None,
            menu_focus: cx.focus_handle(),
            actions_focus: cx.focus_handle(),
            scroll_focus: cx.focus_handle(),
            mark_unread_offered: true,
            working_since: None,
            ticks: (0, 0),
            verdicts: Sends::default(),
            history: History::default(),
            hold: Rc::default(),
            heights: Rc::default(),
            frame: Rc::default(),
            _older: None,
            own_answers: HashMap::new(),
            question_focus: HashMap::new(),
            listed_blocked_on: None,
            listed_title: None,
            live_host_online: None,
            live_host_pending: false,
            terminal_route: false,
            terminal: None,
            _load: None,
            _refresh: None,
            _retry: None,
            _poll: poll,
            _composer: [observed, taken],
            _model: None,
            agents: Tree::default(),
            agents_open: false,
            agents_collapsed: HashSet::new(),
            delegation_root: None,
            root_snapshot: None,
            _delegation: None,
            agents_mode: agents_view::Mode::default(),
            graph_view: None,
            graph_measured: agents_view::Measured::default(),
            agents_reading: false,
            agents_stale: false,
            _agents: None,
            parent_title: None,
            parent_name: None,
            _parent: None,
            own_window: false,
            sidebar_closed: false,
            panel_tab: Tab::default(),
            changes: Changes::default(),
            changes_search,
            changes_reading: false,
            changes_stale: false,
            changes_working: false,
            diff: None,
            _changes: None,
            _changes_due: None,
            _diff: None,
            _git: None,
            _support: None,
            _commits: None,
            _changes_search: searched,
        };
        page.read(true, window, cx);
        page
    }

    pub fn session_id(&self) -> &str {
        &self.session_id
    }

    pub fn composer(&self) -> &Entity<Composer> {
        &self.composer
    }

    /// The session as its snapshot listed it, once read.
    pub fn session_row(&self) -> Option<SessionRow> {
        self.transcript().map(|transcript| SessionRow {
            id: self.session_id.clone(),
            title: transcript.title.clone(),
            updated_at: transcript.updated_at,
            project_id: transcript.project_id.clone(),
            labels: transcript.labels.clone(),
            status: transcript.status,
            ..SessionRow::default()
        })
    }

    /// Takes what the session's list row says it waits for in the agent's
    /// terminal: it seeds every snapshot read, and the transcript shown
    /// until the stream reports a status of its own.
    pub fn set_listed_blocked_on(&mut self, listed: Option<String>, cx: &mut Context<Self>) {
        if self.listed_blocked_on == listed {
            return;
        }
        self.listed_blocked_on = listed.clone();
        if let State::Loaded(transcript) = &mut self.state
            && transcript.seed_blocked_on(listed)
        {
            self.sync_rows(cx);
            cx.notify();
        }
    }

    /// Takes the session's title as its list row has it now: the header
    /// names the session by it, as the official header follows the
    /// conversation's display name (`shell/ChatHeader.tsx:183`).
    pub fn set_listed_title(&mut self, listed: Option<String>, cx: &mut Context<Self>) {
        let listed = listed.filter(|title| !title.trim().is_empty());
        if self.listed_title != listed {
            self.listed_title = listed;
            cx.notify();
        }
    }

    /// Takes whether the session's host is connected now, as the list's
    /// live updates have it; the composer's dot shows it at the next stream
    /// poll. The live value wins over the snapshot's, as the official badge
    /// prefers liveness to the stored record (`HostBadge.tsx:148-161`).
    pub fn set_live_host_online(&mut self, online: Option<bool>, cx: &mut Context<Self>) {
        if self.live_host_online == online {
            return;
        }
        self.live_host_online = online;
        if online.is_some() {
            self.live_host_pending = true;
            cx.notify();
        }
    }

    fn take_live_host(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (Some(online), State::Loaded(transcript)) = (self.live_host_online, &mut self.state)
        else {
            return;
        };
        self.live_host_pending = false;
        if transcript.host_online != Some(online) {
            transcript.host_online = Some(online);
            self.sync_composer(window, cx);
        }
    }

    /// Whether the header's menu offers Mark as unread.
    pub fn set_mark_unread_offered(&mut self, offered: bool, cx: &mut Context<Self>) {
        if self.mark_unread_offered != offered {
            self.mark_unread_offered = offered;
            cx.notify();
        }
    }

    fn header_actions(&self) -> Vec<HeaderAction> {
        [
            (!self.own_window).then_some(HeaderAction::OpenInNewWindow),
            Some(HeaderAction::Pin),
            self.mark_unread_offered.then_some(HeaderAction::MarkUnread),
            Some(HeaderAction::Archive),
        ]
        .into_iter()
        .flatten()
        .collect()
    }

    /// Opens the header's menu with nothing highlighted, or closes it.
    fn toggle_menu(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.menu.is_some() {
            self.close_menu(window, cx);
            return;
        }
        self.menu = Some(None);
        self.menu_focus.focus(window, cx);
        cx.notify();
    }

    /// Closes the menu and gives focus back to its button, as a Radix menu
    /// returns it to its trigger.
    fn close_menu(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.menu.take().is_some() {
            self.actions_focus.focus(window, cx);
            cx.notify();
        }
    }

    fn highlight(&mut self, at: usize, cx: &mut Context<Self>) {
        if self.menu.is_some_and(|highlighted| highlighted != Some(at)) {
            self.menu = Some(Some(at));
            cx.notify();
        }
    }

    /// The menu's keys, as Radix's menu takes them: the arrows, Home and
    /// End move the highlight over the items that work, Enter or Space
    /// picks it, Escape and Tab close.
    /// Scrolls the transcript as a browser scrolls a page for its keys:
    /// PageUp and PageDown by most of the view, Up and Down by a step,
    /// Home and End (with or without ctrl) to either end. Up, PageUp and
    /// Home ask for the older page near the top; Down, PageDown and End
    /// withdraw the request (`HISTORY_SCROLL_KEYS`, `HISTORY_LEAVE_KEYS`,
    /// `chatBubbleParts.tsx:2036-2039`).
    fn scroll_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let keystroke = &event.keystroke;
        let modifiers = keystroke.modifiers;
        if modifiers.alt || modifiers.shift || modifiers.platform || modifiers.function {
            return;
        }
        let page = self.list.viewport_bounds().size.height * PAGE_STEP;
        let (top, max) = self.scroll_top();
        let y = match (keystroke.key.as_str(), modifiers.control) {
            ("pageup", false) => top - page,
            ("pagedown", false) => top + page,
            ("up", false) => top - px(LINE_STEP),
            ("down", false) => top + px(LINE_STEP),
            ("home", _) => px(0.),
            ("end", _) => max,
            _ => return,
        }
        .clamp(px(0.), max);
        cx.stop_propagation();
        let up = matches!(keystroke.key.as_str(), "pageup" | "up" | "home");
        if y != top {
            self.escaped = false;
            self.release_hold();
            if y == px(0.) {
                self.list.scroll_to(ListOffset::default());
            } else if y == max {
                self.list.scroll_to_end();
            } else {
                self.list.scroll_by(y - top);
            }
            cx.notify();
        }
        self.scrolled(up, window, cx);
    }

    /// The reader scrolled up or down by hand: up near the top asks for the
    /// older page, down withdraws the request.
    fn scrolled(&mut self, up: bool, window: &mut Window, cx: &mut Context<Self>) {
        if up {
            let now = self.clock(cx);
            self.history.scrolled_up(now);
            self.read_older(false, window, cx);
        } else {
            self.history.scrolled_down();
        }
    }

    /// A turn of the wheel over the transcript, once the list has scrolled.
    fn wheel(&mut self, event: &ScrollEvent, window: &mut Window, cx: &mut Context<Self>) {
        let dy = event.delta.pixel_delta(px(LINE)).y;
        if dy != px(0.) {
            self.scrolled(dy > px(0.), window, cx);
        }
    }

    /// Reads the next older page if the reader asked for it near the top,
    /// or the last page showed nothing new (`landed`), and none is on its
    /// way.
    fn read_older(&mut self, landed: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(after) = self.older_cursor() else {
            return;
        };
        let (top, _) = self.scroll_top();
        let height = self.list.viewport_bounds().size.height;
        let near = history::near_top(top.as_f32(), height.as_f32());
        if !self.history.should_read(near, || self.rows.shown(), landed) {
            return;
        }
        self.fetch_older(after, window, cx);
    }

    fn older_cursor(&self) -> Option<String> {
        self.transcript()
            .and_then(|transcript| transcript.older_page())
            .map(str::to_owned)
    }

    /// While the transcript shows no row and the server has older items,
    /// reads the older page with no one asking: an empty view gives the
    /// reader nothing to scroll for it.
    fn read_older_unasked(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.rows.bubbles.is_empty() {
            return;
        }
        let Some(after) = self.older_cursor() else {
            return;
        };
        if self.history.read_unasked() {
            self.fetch_older(after, window, cx);
        }
    }

    /// Reads the page of items older than `after`. It is put above the
    /// rows only if it is still this reading's next page when it comes.
    fn fetch_older(&mut self, after: String, window: &mut Window, cx: &mut Context<Self>) {
        self.loading_changed();
        let (source, id) = (self.source.clone(), self.session_id.clone());
        let asked = after.clone();
        let read = cx.background_spawn(async move { source::older(&source, &id, &after) });
        let (id, generation) = (self.session_id.clone(), self.history.generation());
        self._older = Some(cx.spawn_in(window, async move |this, cx| {
            let result = read.await;
            this.update_in(cx, |this, window, cx| {
                if this.session_id != id {
                    return;
                }
                match result {
                    Ok(page) if this.history.landed(generation) => {
                        if this.older_cursor().as_deref() == Some(asked.as_str()) {
                            this.take_older(&page, window, cx);
                        } else {
                            this.loading_changed();
                        }
                    }
                    Err(error) if this.history.failed(generation) => {
                        this.loading_changed();
                        if let LoadError::Ended(ended) = error {
                            cx.emit(TranscriptEvent::SignInEnded(ended));
                        }
                    }
                    _ => {}
                }
                cx.notify();
            })
            .ok();
        }));
        cx.notify();
    }

    /// The head shows or hides the loading row: it is laid out again, and a
    /// reader scrolled into the head keeps what they see. At the very top
    /// the row shows, as the official one does (`Transcript.tsx:1010-1050`).
    fn loading_changed(&mut self) {
        if self.rows.count() == 0 {
            return;
        }
        let top = self.list.logical_scroll_top();
        self.list.remeasure_items(0..1);
        if top.item_ix == 0 && top.offset_in_item > px(0.) {
            let grown = px(LOADING_ROW + ROW_GAP);
            let offset = if self.history.is_loading() {
                top.offset_in_item + grown
            } else {
                (top.offset_in_item - grown).max(px(0.))
            };
            self.list.scroll_to(ListOffset {
                item_ix: 0,
                offset_in_item: offset,
            });
        }
    }

    /// Puts `page`, the older page, above the rows, keeping the row the
    /// reader reads now at the same place in the view (D12-5), or the
    /// newest row at the view's foot for a reader who follows it there. A
    /// page that showed nothing new reads on (D12-3).
    fn take_older(&mut self, page: &ItemPage, window: &mut Window, cx: &mut Context<Self>) {
        let following = self.follows_bottom() && self.scroll_top().1 > px(0.);
        let reading = self.reading();
        let before = self.message_keys();
        let State::Loaded(transcript) = &mut self.state else {
            return;
        };
        transcript.prepend_older(page);
        self.sync_rows(cx);
        self.failures_moved(&before, cx);
        self.sync_composer(window, cx);
        if following {
            self.list.scroll_to_end();
        } else {
            self.hold_first(reading, window, cx);
            // A prepend lets go of the bottom (`Transcript.tsx:1535-1538`):
            // what the stream adds does not pull a reader of history down.
            self.escaped = true;
        }
        self.read_older(true, window, cx);
        self.read_older_unasked(window, cx);
    }

    /// The key of each row that is a message, not an approval card, in
    /// order: what a send failure counts its place by.
    fn message_keys(&self) -> Vec<String> {
        self.rows
            .bubbles
            .iter()
            .filter(|bubble| !matches!(bubble, Bubble::Approval(_)))
            .map(Bubble::key)
            .collect()
    }

    /// The rows changed from `before`, the message rows' keys then: each
    /// send failure stays under the row it followed, or, that row gone,
    /// as many rows from the end as it was.
    fn failures_moved(&mut self, before: &[String], cx: &mut Context<Self>) {
        if self.rows.failures.is_empty() {
            return;
        }
        let now = self.message_keys();
        let place = move |after: usize| {
            if after == 0 {
                return 0;
            }
            before
                .get(after - 1)
                .and_then(|key| now.iter().position(|row| row == key))
                .map_or_else(
                    || (after + now.len()).saturating_sub(before.len()),
                    |row| row + 1,
                )
        };
        if self
            .rows
            .failures
            .iter()
            .all(|(_, after)| place(*after) == *after)
        {
            return;
        }
        self.composer
            .update(cx, |composer, _| composer.move_failures(place));
        self.sync_rows(cx);
    }

    /// Holds the first entry of `reading` the rows still hold, if any.
    fn hold_first(&mut self, reading: Vec<Hold>, window: &Window, cx: &App) {
        if let Some(hold) = reading
            .into_iter()
            .find(|hold| self.rows.keys().any(|key| key == hold.key))
        {
            self.hold_at(hold, window, cx);
        }
    }

    /// The entries in view now, each with how far its top is from the
    /// view's top, from the scroll's top down, past the head: one of them
    /// is held when older rows come above.
    fn reading(&self) -> Vec<Hold> {
        let top = self.list.logical_scroll_top();
        let height = self.list.viewport_bounds().size.height;
        let heights = self.heights.borrow();
        let mut y = -top.offset_in_item;
        let mut reading = Vec::new();
        for key in (top.item_ix..self.rows.count()).filter_map(|at| self.rows.key(at)) {
            if !matches!(key.as_ref(), HEAD_KEY) {
                reading.push(Hold {
                    key: key.clone(),
                    y,
                    focus: None,
                });
            }
            let Some(drawn) = heights.get(&key) else {
                break;
            };
            if y >= height {
                break;
            }
            y += *drawn;
        }
        reading
    }

    /// Scrolls so the entry `hold` names sits `hold.y` from the view's top,
    /// and keeps it there as the rows around it are laid out, until the
    /// reader scrolls.
    fn hold_at(&mut self, hold: Hold, window: &Window, cx: &App) {
        let Some(at) = self.rows.keys().position(|key| key == hold.key) else {
            return;
        };
        self.list.scroll_to(ListOffset {
            item_ix: at,
            offset_in_item: (-hold.y).max(px(0.)),
        });
        *self.hold.borrow_mut() = Some(Hold {
            focus: window.focused(cx),
            ..hold
        });
    }

    /// The session is read from its newest page without the pages read
    /// before: an older page on its way, or a failed one, belongs to the
    /// last reading (D12-7).
    fn reopened(&mut self) {
        let loading = self.history.is_loading();
        self.history.reopened();
        self._older = None;
        if loading {
            self.loading_changed();
        }
    }

    fn release_hold(&self) {
        self.hold.borrow_mut().take();
    }

    fn menu_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let Some(highlighted) = self.menu else {
            return;
        };
        let actions = self.header_actions();
        let enabled: Vec<usize> = (0..actions.len())
            .filter(|at| actions[*at].enabled())
            .collect();
        let place = highlighted.and_then(|at| enabled.iter().position(|enabled| *enabled == at));
        let last = enabled.len().wrapping_sub(1);
        let next = match event.keystroke.key.as_str() {
            "down" => place.map_or(0, |place| (place + 1) % enabled.len()),
            "up" => place.map_or(last, |place| place.checked_sub(1).unwrap_or(last)),
            "home" => 0,
            "end" => last,
            "enter" | "space" => {
                if let Some(action) = highlighted.and_then(|at| actions.get(at)) {
                    self.pick(*action, window, cx);
                }
                cx.stop_propagation();
                return;
            }
            "escape" | "tab" => {
                self.close_menu(window, cx);
                cx.stop_propagation();
                return;
            }
            _ => return,
        };
        if let Some(at) = enabled.get(next) {
            self.highlight(*at, cx);
        }
        cx.stop_propagation();
    }

    fn pick(&mut self, action: HeaderAction, window: &mut Window, cx: &mut Context<Self>) {
        if !action.enabled() {
            return;
        }
        self.close_menu(window, cx);
        match action {
            HeaderAction::MarkUnread => cx.emit(TranscriptEvent::MarkUnread),
            HeaderAction::OpenInNewWindow => cx.emit(TranscriptEvent::OpenInNewWindow),
            HeaderAction::Pin | HeaderAction::Archive => {}
        }
    }

    fn breadcrumb_shown(&self) -> bool {
        self.transcript().is_some()
    }

    pub fn transcript(&self) -> Option<&Transcript> {
        match &self.state {
            State::Loaded(transcript) => Some(transcript),
            _ => None,
        }
    }

    /// Opens the session again from the start: a new stream, then its
    /// snapshot. What the old stream still sends reaches nobody.
    pub fn load(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self._retry = None;
        self.follow_again();
        self.read(true, window, cx);
    }

    /// Opens the stream again under the rows shown, then reads the snapshot
    /// in their place, as after a message the server took once the stream
    /// had ended: the message and the turn it starts then show.
    fn reopen(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self._retry = None;
        self.recovery.reset();
        self.offline = false;
        self.follow_again();
        self.notice = Notice::default();
        self.read(false, window, cx);
    }

    /// Opens the session again, as the official Reload does: a new stream,
    /// then the snapshot, with the rows kept and a stream given up on
    /// tried afresh.
    pub fn reload(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match self.state {
            State::Loaded(_) => self.reopen(window, cx),
            _ => {
                self.recovery.reset();
                self.offline = false;
                self.notice = Notice::default();
                self.load(window, cx);
            }
        }
    }

    fn follow_again(&mut self) {
        self.follow = source::follow(
            self.source.clone(),
            self.session_id.clone(),
            self.liveness.stall,
        );
        self.ended = None;
        self.pending.clear();
    }

    /// Opens the lost stream again after `wait`, then catches the rows up
    /// from the snapshot. While the first snapshot is still on its way, that
    /// read goes on, and what the lost stream sent besides its text applies
    /// on top of it with the new stream's events (the new stream sends the
    /// turn's text so far again); a page that failed to load leaves that to
    /// its own retry.
    fn recover_after(&mut self, wait: Duration, window: &mut Window, cx: &mut Context<Self>) {
        self._retry = Some(cx.spawn_in(window, async move |this, cx| {
            if !wait.is_zero() {
                cx.background_executor().timer(wait).await;
            }
            this.update_in(cx, |this, window, cx| match this.state {
                State::Loaded(_) => {
                    this.follow_again();
                    this.read(false, window, cx);
                }
                State::Loading => {
                    let pending = std::mem::take(&mut this.pending);
                    this.follow_again();
                    this.pending = pending
                        .into_iter()
                        .filter(|(event, _)| !matches!(event, SessionEvent::TextDelta { .. }))
                        .collect();
                }
                State::Failed(_) => {}
            })
            .ok();
        }));
    }

    /// Reads the snapshot (the slim one, then the newest page of items,
    /// [`source::load`]) once the stream has answered, so it misses
    /// nothing the stream sends after it (the official order,
    /// `chatStore.ts:5812-5882`). With `loading`, the page shows the
    /// loading state meanwhile; without it, the rows stay until the
    /// snapshot replaces them, and stay if it cannot be read. Without it,
    /// a stream that did not open reads nothing: the rows stay as they are
    /// until a stream opens (`startStreamPump`, `chatStore.ts:7631-7653`).
    /// A read in place of the rows keeps the reader's place unless they
    /// followed the newest row. One that fails in a way asking again may
    /// mend opens the stream again and reads again, later each time and
    /// ten times at most; any other failure leaves the rows to the stream.
    fn read(&mut self, loading: bool, window: &mut Window, cx: &mut Context<Self>) {
        let loading = loading || !matches!(self.state, State::Loaded(_));
        if loading {
            self.state = State::Loading;
            self.sync_rows(cx);
        }
        self.reloading = !loading;
        self._refresh = None;
        if loading {
            self.reopened();
        }
        cx.notify();
        let (source, id) = (self.source.clone(), self.session_id.clone());
        let opened = self.follow.wait_opened();
        let read = cx.background_spawn(async move {
            let opened = opened(STREAM_OPEN_WAIT);
            (loading || opened).then(|| source::load(&source, &id))
        });
        let id = self.session_id.clone();
        self._load = Some(cx.spawn_in(window, async move |this, cx| {
            let result = read.await;
            this.update_in(cx, |this, window, cx| {
                if this.session_id != id {
                    return;
                }
                let reloaded = std::mem::take(&mut this.reloading);
                let Some(result) = result else {
                    return;
                };
                let at = this.moment(cx);
                match (result, &mut this.state) {
                    (Ok(mut transcript), state) => {
                        this.recovery.read();
                        if let State::Loaded(old) = state {
                            transcript = old.caught_up(transcript);
                        }
                        transcript.seed_blocked_on(this.listed_blocked_on.clone());
                        for (event, at) in std::mem::take(&mut this.pending) {
                            transcript.apply(event, at);
                        }
                        match this.ended {
                            Some(StreamEnd::Closed) => transcript.stop_following(),
                            Some(_) => transcript.stream_failed(),
                            None => {}
                        }
                        this.show(transcript, reloaded, window, cx);
                        if !reloaded {
                            cx.emit(TranscriptEvent::Opened);
                        }
                        this.renew_stream(window, cx);
                    }
                    (Err(error), State::Loaded(transcript)) if reloaded => {
                        transcript.drop_partials();
                        for (event, _) in std::mem::take(&mut this.pending) {
                            transcript.apply(event, at);
                        }
                        match error {
                            LoadError::Ended(ended) => cx.emit(TranscriptEvent::SignInEnded(ended)),
                            error if this.ended.is_none() && source::is_retryable(&error) => {
                                if let Next::Reopen(wait) = this.recovery.read_failed() {
                                    this.recover_after(wait, window, cx);
                                }
                            }
                            _ => {}
                        }
                        this.sync_rows(cx);
                        this.sync_composer(window, cx);
                    }
                    (Err(LoadError::Ended(ended)), _) => {
                        cx.emit(TranscriptEvent::SignInEnded(ended.clone()));
                        this.state = State::Failed(LoadError::Ended(ended));
                        this.sync_rows(cx);
                    }
                    (Err(error), _) => {
                        if source::is_not_found(&error) {
                            cx.emit(TranscriptEvent::Missing);
                        }
                        this.state = State::Failed(error);
                        this.sync_rows(cx);
                    }
                }
                cx.notify();
            })
            .ok();
        }));
    }

    /// Shows `transcript`, a new reading of the session, opened anew or,
    /// with `again`, read again in place of the rows shown, which it holds
    /// the older pages of ([`Transcript::caught_up`]). Read again, the
    /// rows keep their place: a reader following the newest row follows
    /// it on, any other keeps the row they read where it was, and each
    /// send failure stays under its row. The paging goes on from where it
    /// was while the reading kept its cursor, a page on its way included;
    /// otherwise what was asked or on its way follows the last reading
    /// and is dropped (D12-7; `historyGeneration`, `chatStore.ts:6080-6096`).
    fn show(
        &mut self,
        transcript: Transcript,
        again: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let following = !again || self.follows_bottom();
        let reading: Vec<Hold> = if following {
            Vec::new()
        } else {
            let held = self.hold.borrow().clone();
            held.into_iter().chain(self.reading()).collect()
        };
        let before = self.message_keys();
        if !again || self.older_cursor().as_deref() != transcript.older_page() {
            self.reopened();
        }
        let opens = !matches!(self.state, State::Loaded(_));
        self.terminal_route = terminal_model::is_terminal_first(&transcript.labels);
        self.state = State::Loaded(Box::new(transcript));
        if !self.terminal_route {
            self.terminal = None;
        } else if opens && TranscriptView::get(cx) == TranscriptView::Terminal {
            self.show_terminal(window, cx);
        }
        self.sync_rows(cx);
        self.track_working(cx);
        if again {
            self.failures_moved(&before, cx);
        }
        self.sync_composer(window, cx);
        if following {
            self.escaped = false;
            self.release_hold();
            self.list.scroll_to_end();
        } else {
            self.hold_first(reading, window, cx);
        }
        self.read_older_unasked(window, cx);
        self.read_agents(window, cx);
        self.read_parent(window, cx);
        self.read_changes(window, cx);
        self.read_git(window, cx);
        self.read_support(window, cx);
    }

    /// Reads the sub-agent tree again: under the session, or under its
    /// parent for a sub-agent, as the official rail roots it
    /// (`SubagentsPanel.tsx:71-78`). A read asked for while one is on its
    /// way follows it.
    fn read_agents(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(transcript) = self.transcript() else {
            return;
        };
        let root = match &transcript.parent_session_id {
            None => self.session_id.clone(),
            Some(parent) => {
                let parent = parent.clone();
                if self.delegation_root.is_none() && self._delegation.is_none() {
                    self.walk_to_root(parent.clone(), window, cx);
                }
                self.delegation_root.clone().unwrap_or(parent)
            }
        };
        if self.agents.root != root {
            self.agents = Tree::new(root.clone());
            self.agents_reading = false;
            self._agents = None;
        }
        if self.agents_reading {
            self.agents_stale = true;
            return;
        }
        self.agents_reading = true;
        self.agents_stale = false;
        let source = self.source.clone();
        let snapshot_of = (root != self.session_id).then(|| root.clone());
        let read = cx.background_spawn({
            let root = root.clone();
            async move {
                let snapshot = snapshot_of.and_then(|id| source.session_slim(&id).ok());
                (source.child_sessions(&root, MAX_DEPTH), snapshot)
            }
        });
        self._agents = Some(cx.spawn_in(window, async move |this, cx| {
            let (result, snapshot) = read.await;
            this.update_in(cx, |this, window, cx| {
                if this.agents.root != root {
                    return;
                }
                if snapshot.is_some() {
                    this.root_snapshot = snapshot;
                }
                this.agents_reading = false;
                let mut renamed = false;
                match result {
                    Ok(rows) => {
                        this.agents.loaded(&rows);
                        renamed = this.name_requesters();
                    }
                    Err(LoadError::Ended(ended)) => {
                        cx.emit(TranscriptEvent::SignInEnded(ended));
                        return;
                    }
                    Err(_) => this.agents.failed(),
                }
                if std::mem::take(&mut this.agents_stale) {
                    this.read_agents(window, cx);
                }
                this.sync_composer(window, cx);
                if renamed {
                    this.sync_rows(cx);
                }
                cx.notify();
            })
            .ok();
        }));
    }

    /// Walks a sub-agent's parents up to the session that started the
    /// delegation, at most [`ROOT_WALK_HOPS`] steps, and roots the Agents
    /// tree there (`useRootSessionId`, `hooks/useSession.ts:115-156`). If a
    /// step cannot be read, the tree stays under the parent.
    fn walk_to_root(&mut self, parent: String, window: &mut Window, cx: &mut Context<Self>) {
        let source = self.source.clone();
        let walk = cx.background_spawn(async move {
            let mut id = parent;
            for _ in 0..ROOT_WALK_HOPS {
                let snapshot = source.session_slim(&id).ok()?;
                match snapshot
                    .parent_session_id
                    .clone()
                    .filter(|up| !up.is_empty())
                {
                    Some(up) => id = up,
                    None => return Some((id, snapshot)),
                }
            }
            None
        });
        self._delegation = Some(cx.spawn_in(window, async move |this, cx| {
            let walked = walk.await;
            this.update_in(cx, |this, window, cx| {
                if let Some((root, snapshot)) = walked {
                    this.delegation_root = Some(root);
                    this.root_snapshot = Some(snapshot);
                    this.read_agents(window, cx);
                    cx.notify();
                }
            })
            .ok();
        }));
    }

    /// The graph's top node: the delegation root, as its own snapshot or
    /// this session's transcript says.
    fn graph_root(&self) -> Option<graph::Root> {
        let root = &self.agents.root;
        let main = || t!("sub_agents.main").to_string();
        if *root == self.session_id {
            let transcript = self.transcript()?;
            return Some(graph::Root {
                id: root.clone(),
                label: transcript.agent_name().map_or_else(main, str::to_owned),
                status: graph::root_status(transcript.status, &transcript.labels),
            });
        }
        let snapshot = self.root_snapshot.as_ref().filter(|s| s.id == *root)?;
        Some(graph::Root {
            id: root.clone(),
            label: snapshot.agent_name.clone().unwrap_or_else(main),
            status: graph::root_status(snapshot.status, &snapshot.labels),
        })
    }

    /// Reads the title of the session that delegated to this one, which
    /// the breadcrumb links back to.
    fn read_parent(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(parent) = self
            .transcript()
            .and_then(|transcript| transcript.parent_session_id.clone())
        else {
            return;
        };
        if self.parent_title.is_some() || self._parent.is_some() {
            return;
        }
        let source = self.source.clone();
        let read = cx.background_spawn(async move { source.session_slim(&parent) });
        self._parent = Some(cx.spawn_in(window, async move |this, cx| {
            let result = read.await;
            this.update(cx, |this, cx| {
                if let Ok(snapshot) = result {
                    let label = snapshot.parent_session_id.as_ref().map(|_| {
                        super::model::sub_agent_label(
                            snapshot.title.as_deref(),
                            snapshot.sub_agent_name.as_deref(),
                            snapshot.agent_name.as_deref(),
                        )
                    });
                    this.parent_name = label.clone().or(snapshot.agent_name.clone());
                    this.parent_title = Some(label.or(snapshot.title).unwrap_or_default());
                    cx.notify();
                }
            })
            .ok();
        }));
    }

    /// What a stream event says of the sub-agents: a new one is read with
    /// the tree, a partial update merges into its row, and a change that
    /// can reach deeper levels, or a mirrored prompt, reads the tree again
    /// (`chatStore.ts:10455-10525`). Says whether the panel changed.
    fn note_agents(
        &mut self,
        event: &SessionEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.transcript().is_none() {
            return false;
        }
        match event {
            SessionEvent::ChildCreated { .. } => {
                self.read_agents(window, cx);
                false
            }
            SessionEvent::ChildUpdated { child_id, fields } => {
                let changed = self
                    .agents
                    .updated(child_id, &self.session_id.clone(), fields);
                let settled = fields.get("busy") == Some(&serde_json::Value::Bool(false))
                    || fields.get("current_task_status").is_some();
                if settled {
                    self.read_agents(window, cx);
                }
                if changed {
                    self.name_requesters();
                }
                changed
            }
            SessionEvent::ElicitationRequest(request)
                if request
                    .target_session_id
                    .as_deref()
                    .is_some_and(|target| target != self.session_id) =>
            {
                self.read_agents(window, cx);
                false
            }
            SessionEvent::ElicitationResolved(_) => {
                if self
                    .transcript()
                    .is_some_and(|transcript| transcript.approvals().any_requester())
                {
                    self.read_agents(window, cx);
                }
                false
            }
            _ => false,
        }
    }

    /// Gives each mirrored approval card the name of the sub-agent that
    /// asked, as the tree knows it (`useDescendantSession`,
    /// `useChildSessions.ts:322-341`).
    fn name_requesters(&mut self) -> bool {
        let agents = &self.agents;
        let label = |id: &str| agents.find(id).map(|child| child.label());
        match &mut self.state {
            State::Loaded(transcript) if transcript.approvals().renames(label) => {
                transcript.approvals_mut().name_requesters(label)
            }
            _ => false,
        }
    }

    /// The session `id` is opened in the main pane.
    fn open_session(&mut self, id: &str, cx: &mut Context<Self>) {
        if id != self.session_id {
            cx.emit(TranscriptEvent::OpenSession(id.to_owned()));
        }
    }

    /// The right panel's tab while it shows, which the next session
    /// opened keeps.
    pub fn panel(&self) -> Option<Tab> {
        self.agents_open.then_some(self.panel_tab)
    }

    pub fn set_own_window(&mut self, own: bool) {
        self.own_window = own;
    }

    /// Whether the window says its server is unreachable, in place of the
    /// connection notice.
    pub fn set_server_unreachable(&mut self, unreachable: bool, cx: &mut Context<Self>) {
        if self.server_unreachable != unreachable {
            self.server_unreachable = unreachable;
            cx.notify();
        }
    }

    pub fn shows_server_unreachable(&self) -> bool {
        self.server_unreachable
    }

    pub fn set_sidebar_closed(&mut self, closed: bool, cx: &mut Context<Self>) {
        if self.sidebar_closed != closed {
            self.sidebar_closed = closed;
            cx.notify();
        }
    }

    /// The Agents panel's List or Graph view, which the next session's
    /// page keeps.
    pub fn agents_mode(&self) -> agents_view::Mode {
        self.agents_mode
    }

    pub fn set_agents_mode(&mut self, mode: agents_view::Mode) {
        self.agents_mode = mode;
    }

    pub fn set_panel(&mut self, panel: Option<Tab>) {
        self.agents_open = panel.is_some();
        self.panel_tab = panel.unwrap_or_default();
    }

    fn toggle_agents(&mut self, cx: &mut Context<Self>) {
        self.agents_open = !self.agents_open;
        cx.notify();
    }

    fn show_agents_mode(&mut self, mode: agents_view::Mode, cx: &mut Context<Self>) {
        if self.agents_mode != mode {
            self.agents_mode = mode;
            self.graph_view = None;
            cx.notify();
        }
    }

    /// The graph as it sits now, fitted until the viewer moves it.
    fn graph_view_now(&self) -> Option<(graph::View, f32, f32)> {
        let (width, height) = self.graph_measured.get()?;
        let view = match self.graph_view {
            Some(view) => view,
            None => graph::fit(
                &graph::layout(&self.agents, &self.graph_root()?),
                width,
                height,
            ),
        };
        Some((view, width, height))
    }

    /// Zooms the graph by `factor` about the panel's centre, or fits it
    /// again with `None`.
    fn zoom_graph(&mut self, factor: Option<f32>, cx: &mut Context<Self>) {
        self.graph_view = match factor {
            None => None,
            Some(factor) => self
                .graph_view_now()
                .map(|(view, width, height)| graph::zoomed(view, factor, width, height)),
        };
        cx.notify();
    }

    fn pan_graph(&mut self, dx: f32, dy: f32, cx: &mut Context<Self>) {
        if let Some((view, _, _)) = self.graph_view_now() {
            self.graph_view = Some(graph::View {
                x: view.x + dx,
                y: view.y + dy,
                ..view
            });
            cx.notify();
        }
    }

    fn show_tab(&mut self, tab: Tab, cx: &mut Context<Self>) {
        if tab == Tab::Changes {
            self.close_change();
        }
        self.panel_tab = tab;
        cx.notify();
    }

    /// Reads the changed files again (`useChangedFiles`). A read asked for
    /// while one is on its way follows it.
    fn read_changes(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.changes_reading {
            self.changes_stale = true;
            return;
        }
        self.changes_reading = true;
        self.changes_stale = false;
        let (source, id) = (self.source.clone(), self.session_id.clone());
        let scope = self.changes.scope.clone();
        if let Some(comparison) = scope.comparison() {
            self.read_comparison(scope, comparison, window, cx);
            return;
        }
        let read = cx.background_spawn(async move {
            source
                .changed_files(&id, changes::ENVIRONMENT)
                .map(|data| changes::changed_files(&data))
        });
        self._changes = Some(cx.spawn_in(window, async move |this, cx| {
            let result = read.await;
            this.update_in(cx, |this, window, cx| {
                this.changes_reading = false;
                if this.changes.scope != scope {
                    this.read_changes(window, cx);
                    return;
                }
                match result {
                    Ok(files) => {
                        if this.changes.listed(files) {
                            this.read_diff(false, window, cx);
                        } else if this.changes.open.is_none() {
                            this.close_change();
                        }
                    }
                    Err(LoadError::Ended(ended)) => {
                        cx.emit(TranscriptEvent::SignInEnded(ended));
                        return;
                    }
                    Err(error) if runner_unavailable(&error) => {
                        this.changes.load = changes::ListLoad::Offline;
                    }
                    Err(error) => this.changes.load = changes::ListLoad::Failed(error.message()),
                }
                if std::mem::take(&mut this.changes_stale) {
                    this.read_changes(window, cx);
                }
                cx.notify();
            })
            .ok();
        }));
    }

    /// Reads the list of a comparison through the workspace API
    /// (`ListWorkingCopyChanges`). An answer for a comparison no longer
    /// chosen is dropped, and the chosen one is read instead.
    fn read_comparison(
        &mut self,
        scope: Scope,
        comparison: serde_json::Value,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (source, id) = (self.source.clone(), self.session_id.clone());
        let read = cx.background_spawn(async move {
            source
                .workspace_call(
                    &id,
                    workspace::LIST_CHANGES,
                    &serde_json::json!({ "comparison": comparison }),
                )
                .map(|body| workspace::Listing::from_json(&body))
        });
        self._changes = Some(cx.spawn_in(window, async move |this, cx| {
            let result = read.await;
            this.update_in(cx, |this, window, cx| {
                this.changes_reading = false;
                if this.changes.scope != scope {
                    this.read_changes(window, cx);
                    return;
                }
                match result {
                    Ok(listing) => match &listing.base.unavailable {
                        Some(unavailable) => {
                            this.changes.files = None;
                            this.changes.listing = None;
                            this.close_change();
                            this.changes.load = changes::ListLoad::Unavailable(
                                workspace::problem_message(unavailable),
                            );
                        }
                        None => {
                            let files = listing.files();
                            this.changes.listing = Some(listing);
                            if this.changes.listed(files) {
                                this.read_diff(false, window, cx);
                            } else if this.changes.open.is_none() {
                                this.close_change();
                            }
                        }
                    },
                    Err(LoadError::Ended(ended)) => {
                        cx.emit(TranscriptEvent::SignInEnded(ended));
                        return;
                    }
                    Err(error) => {
                        this.changes.load =
                            changes::ListLoad::Unavailable(workspace_problem(&error, &scope));
                    }
                }
                if std::mem::take(&mut this.changes_stale) {
                    this.read_changes(window, cx);
                }
                cx.notify();
            })
            .ok();
        }));
    }

    /// Asks the server and the session's host whether they can compare more
    /// than the working copy (`workspace_api_server_access`, then
    /// `GetCapabilities`). Until they answer, and when they cannot, the list
    /// shows uncommitted changes alone.
    fn read_support(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.changes.support.is_some() || self._support.is_some() {
            return;
        }
        let (source, id) = (self.source.clone(), self.session_id.clone());
        let read = cx.background_spawn(async move {
            let served = source
                .info()
                .is_ok_and(|info| info.features.workspace_api_server_access);
            if !served {
                return (workspace::Support::default(), None);
            }
            let support = source
                .workspace_call(&id, workspace::CAPABILITIES, &serde_json::json!({}))
                .map(|body| workspace::Support::of(&body))
                .unwrap_or_default();
            let reference = support
                .branch_point
                .then(|| {
                    source
                        .workspace_call(
                            &id,
                            workspace::RESOLVE_BASE,
                            &serde_json::json!({"comparison": Scope::BranchPoint.comparison()}),
                        )
                        .ok()
                })
                .flatten()
                .map(|body| workspace::Base::from_json(body.get("base")).reference)
                .filter(|reference| !reference.is_empty());
            (support, reference)
        });
        self._support = Some(cx.spawn_in(window, async move |this, cx| {
            let (support, reference) = read.await;
            this.update(cx, |this, cx| {
                this.changes.support = Some(support);
                this.changes.reference = reference;
                cx.notify();
            })
            .ok();
        }));
    }

    /// Chooses what the list compares.
    fn compare(&mut self, scope: Scope, window: &mut Window, cx: &mut Context<Self>) {
        if self.changes.scope == scope && self.changes.section == Section::Changes {
            return;
        }
        self.close_change();
        self.changes.compare(scope);
        self.read_changes(window, cx);
        cx.notify();
    }

    /// Shows the commit list or the changes.
    fn show_section(&mut self, section: Section, window: &mut Window, cx: &mut Context<Self>) {
        self.changes.section = section;
        if section == Section::Commits {
            self.close_change();
            self.read_commits(window, cx);
        }
        cx.notify();
    }

    /// Reads the branch's commits (`ListBranchCommits`).
    fn read_commits(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.changes.commits == changes::CommitsLoad::Loading {
            return;
        }
        if !matches!(self.changes.commits, changes::CommitsLoad::Listed(_)) {
            self.changes.commits = changes::CommitsLoad::Loading;
        }
        let (source, id) = (self.source.clone(), self.session_id.clone());
        let read = cx.background_spawn(async move {
            source
                .workspace_call(&id, workspace::LIST_COMMITS, &serde_json::json!({}))
                .map(|body| workspace::Commits::from_json(&body))
        });
        self._commits = Some(cx.spawn_in(window, async move |this, cx| {
            let result = read.await;
            this.update(cx, |this, cx| {
                this.changes.commits = match result {
                    Ok(commits) => match &commits.base.unavailable {
                        Some(unavailable) => changes::CommitsLoad::Unavailable(
                            workspace::problem_message(unavailable),
                        ),
                        None => changes::CommitsLoad::Listed(commits),
                    },
                    Err(LoadError::Ended(ended)) => {
                        cx.emit(TranscriptEvent::SignInEnded(ended));
                        return;
                    }
                    Err(error) if not_served(&error) => changes::CommitsLoad::Unavailable(
                        t!("changes.commits_not_served").to_string(),
                    ),
                    Err(_) => {
                        changes::CommitsLoad::Unavailable(t!("changes.commits_failed").to_string())
                    }
                };
                cx.notify();
            })
            .ok();
        }));
    }

    /// The session said its changed files moved: the list is read again
    /// once such news has been quiet for a moment
    /// (`useChangedFilesInvalidation`).
    fn changes_invalidated(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let due = cx.background_executor().timer(changes::DEBOUNCE);
        self._changes_due = Some(cx.spawn_in(window, async move |this, cx| {
            due.await;
            this.update_in(cx, |this, window, cx| this.read_changes(window, cx))
                .ok();
        }));
    }

    /// Asks the session's machine whether its folder is a Git repository,
    /// which decides whether the list covers every change.
    fn read_git(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.changes.git.is_some() || self._git.is_some() {
            return;
        }
        let Some((host, workspace)) = self.transcript().and_then(|transcript| {
            Some((transcript.host_id.clone()?, transcript.workspace.clone()?))
        }) else {
            return;
        };
        let source = self.source.clone();
        let read = cx.background_spawn(async move { source.host_worktrees(&host, &workspace) });
        self._git = Some(cx.spawn_in(window, async move |this, cx| {
            let result = read.await;
            this.update(cx, |this, cx| {
                if let Ok(found) = result {
                    this.changes.git = Some(found.is_some());
                    cx.notify();
                }
            })
            .ok();
        }));
    }

    fn open_change(&mut self, path: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.panel_tab = Tab::Changes;
        self.changes.open = Some((path.to_owned(), Opened::Loading));
        self.read_diff(true, window, cx);
        cx.notify();
    }

    fn close_change(&mut self) {
        self.changes.open = None;
        self.diff = None;
        self._diff = None;
    }

    /// Reads the open file's diff, and works out its review off the UI
    /// thread. A fresh read shows Loading; another keeps the review shown
    /// until the new one comes. An answer for a file no longer open is
    /// dropped.
    fn read_diff(&mut self, fresh: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some((path, opened)) = self.changes.open.as_mut() else {
            return;
        };
        let path = path.clone();
        if fresh {
            *opened = Opened::Loading;
            self.diff = None;
        }
        let too_large = self
            .changes
            .files
            .iter()
            .flatten()
            .any(|file| file.path == path && file.too_large());
        if too_large {
            self.changes.open = Some((path, Opened::Review(Review::TooLarge)));
            self.diff = None;
            self._diff = None;
            return;
        }
        let (source, id) = (self.source.clone(), self.session_id.clone());
        let compared = match (&self.changes.scope, &self.changes.listing) {
            (Scope::Uncommitted, _) | (_, None) => None,
            (scope, Some(listing)) => listing
                .entry(&path)
                .map(|entry| (scope.clone(), listing.base.clone(), entry.clone())),
        };
        let read = cx.background_spawn({
            let path = path.clone();
            async move {
                let review = match compared {
                    Some((scope, base, entry)) => {
                        workspace_review(&source, &id, &scope, &base, &entry)?
                    }
                    None => {
                        let answer = source.file_diff(
                            &id,
                            changes::ENVIRONMENT,
                            &path,
                            changes::ANSWER_LIMIT,
                        )?;
                        let Some(body) = answer else {
                            return Ok((Review::TooLarge, None));
                        };
                        changes::review(&path, &changes::FileDiff::from_json(&body))
                    }
                };
                Ok(match review {
                    Review::Text(patch) => match DiffFile::parse(&patch) {
                        Ok(files) => (Review::Text(patch), Some(files)),
                        Err(_) => (Review::Unavailable, None),
                    },
                    review => (review, None),
                })
            }
        });
        self._diff = Some(cx.spawn_in(window, async move |this, cx| {
            let result: Result<(Review, Option<Vec<DiffFile>>), LoadError> = read.await;
            this.update(cx, |this, cx| {
                if this.changes.open.as_ref().map(|(open, _)| open) != Some(&path) {
                    return;
                }
                let opened = match result {
                    Ok((review, files)) => {
                        match files {
                            Some(files) => match &this.diff {
                                Some(state) => {
                                    state.update(cx, |state, cx| state.set_files(files, cx))
                                }
                                None => this.diff = Some(cx.new(|cx| DiffState::new(files, cx))),
                            },
                            None => this.diff = None,
                        }
                        Opened::Review(review)
                    }
                    Err(LoadError::Ended(ended)) => {
                        cx.emit(TranscriptEvent::SignInEnded(ended));
                        return;
                    }
                    Err(error) => Opened::Failed(error.message()),
                };
                this.changes.open = Some((path.clone(), opened));
                cx.notify();
            })
            .ok();
        }));
    }

    /// Reads the rows again after the transcript, the composer's failures
    /// or the time changed. The scroll keeps each row by its key: rows
    /// that stayed keep their place (and the reader's), and only those that
    /// draw otherwise now are laid out afresh, so a reply growing at the
    /// end lays out that reply alone. The settled rows are kept as they
    /// were while nothing they show changed (P12-3): only the rows after
    /// them are read again and compared, so a stream event costs as much
    /// with a long history read as with a short one; any other change
    /// reads and compares every row once.
    fn sync_rows(&mut self, cx: &App) {
        let clock = self.clock(cx);
        let failures = self.failure_places(cx);
        let State::Loaded(transcript) = &mut self.state else {
            if self.rows.count() != 0 {
                self.rows = Rc::default();
                self.list.reset(0);
            }
            return;
        };
        let limit = failures
            .iter()
            .map(|(_, after)| *after)
            .min()
            .unwrap_or(usize::MAX);
        let bubbles = transcript.rows(clock, &self.rows.bubbles, limit);
        self.running = transcript.runs_a_call(&bubbles);
        let kept = transcript.kept_actions_in(&bubbles);
        let last = bubbles.messages();
        let failures_after = |row: usize| {
            failures
                .iter()
                .filter(move |(_, after)| (*after).min(last) == row)
                .map(|(id, _)| {
                    (
                        Row::Failure(*id),
                        SharedString::from(format!("send-failed-{id}")),
                    )
                })
        };
        let settled = bubbles.settled_len();
        let mut messages = bubbles.settled_messages();
        let mut rest: Vec<(Row, SharedString)> = failures_after(messages).collect();
        for index in settled..bubbles.len() {
            let Some(bubble) = bubbles.get(index) else {
                break;
            };
            rest.push((Row::Bubble(index), SharedString::from(bubble.key())));
            if !matches!(bubble, Bubble::Approval(_)) {
                messages += 1;
                rest.extend(failures_after(messages));
            }
        }
        let first_pending = bubbles.iter().position(|bubble| {
            matches!(bubble, Bubble::Approval(card) if card.status() == approval::Status::Pending)
        });
        let anchored = bubbles
            .iter()
            .rev()
            .any(|bubble| matches!(bubble, Bubble::User { .. } | Bubble::Assistant(_)));
        let rows = Rows {
            loaded: true,
            bubbles,
            kept,
            first_pending,
            anchored,
            failures,
            rest,
        };
        let old = std::mem::replace(&mut self.rows, Rc::new(rows));
        self.relayout(&old);
        self.apply_reveal();
    }

    /// Brings the card of the request `id` into view, now or once the
    /// transcript holds it: the Inbox opens a session at its request.
    pub fn reveal_request(&mut self, id: String, cx: &mut Context<Self>) {
        self.reveal = Some(id);
        self.apply_reveal();
        cx.notify();
    }

    fn apply_reveal(&mut self) {
        let Some(id) = self.reveal.as_deref() else {
            return;
        };
        let Some(bubble) = self
            .rows
            .bubbles
            .iter()
            .position(|bubble| matches!(bubble, Bubble::Approval(card) if card.id() == id))
        else {
            return;
        };
        self.reveal = None;
        if bubble + 1 == self.rows.bubbles.len() {
            return;
        }
        if let Some(entry) = self.rows.entry_of(bubble) {
            self.escaped = true;
            self.list.scroll_to(ListOffset {
                item_ix: entry,
                offset_in_item: px(0.),
            });
        }
    }

    /// Tells the scroll which entries changed from `old` to the rows now:
    /// the entries spliced in or out, and the ones that stayed but draw
    /// otherwise. Entries before the first settled segment the two do not
    /// share are the same and are not compared.
    fn relayout(&self, old: &Rows) {
        let new = &*self.rows;
        if old.count() == 0 {
            self.list
                .reset_with_uniform_height(new.count(), px(ROW_ESTIMATE));
            return;
        }
        let shared = old.bubbles.shared_segments(&new.bubbles);
        let from = if shared == old.bubbles.segment_count() {
            old.bubbles.settled_len() + 1
        } else {
            0
        };
        let (was, now) = (old.count(), new.count());
        let compare = |at: usize| old.key(at) == new.key(at);
        let same = (from..was.min(now)).take_while(|at| compare(*at)).count();
        let tail = (0..(was - from - same).min(now - from - same))
            .take_while(|back| old.key(was - 1 - back) == new.key(now - 1 - back))
            .count();
        work::add(|work| work.rows_synced += was - from + now - from);
        if same + tail != was - from || was != now {
            self.list
                .splice(from + same..was - tail, now - from - same - tail);
            // New rows count as estimated until laid out, as the official
            // virtualizer counts them, so the scroll's top is not taken
            // for nearer than it is. Rows that come after the settled ones
            // are near the bottom, below the top the reader reads from:
            // they are left to the next layout (P12-4).
            if from == 0 {
                let _ = self.list.clone().with_uniform_item_height(px(ROW_ESTIMATE));
            }
        }
        // A row that stayed is laid out again only if it draws otherwise
        // now; the head, the footer and the send failures always are,
        // being few.
        let stale = |from_at: usize, to_at: usize| match (old.row(from_at), new.row(to_at)) {
            (Some(Row::Bubble(a)), Some(Row::Bubble(b))) => {
                match (old.bubbles.get(a), new.bubbles.get(b)) {
                    (Some(was), Some(now)) => {
                        !was.draws_as(now) || (old.kept == Some(a)) != (new.kept == Some(b))
                    }
                    _ => true,
                }
            }
            _ => true,
        };
        let mut stale: Vec<usize> = (from..from + same)
            .filter(|at| stale(*at, *at))
            .chain((0..tail).filter_map(|back| {
                let (from_at, to_at) = (was - tail + back, now - tail + back);
                stale(from_at, to_at).then_some(to_at)
            }))
            .collect();
        if from > 0 {
            // The head, and a kept row among the settled ones, which the
            // comparison skipped.
            stale.push(0);
            if old.kept != new.kept {
                stale.extend(
                    [old.kept, new.kept]
                        .into_iter()
                        .flatten()
                        .filter_map(|bubble| new.entry_of(bubble))
                        .filter(|at| *at < from),
                );
            }
        }
        // The card that sits a gap lower draws otherwise when another one
        // takes its place, its own bubble the same.
        if old.first_pending != new.first_pending {
            stale.extend(
                [old.first_pending, new.first_pending]
                    .into_iter()
                    .flatten()
                    .filter_map(|bubble| new.entry_of(bubble)),
            );
        }
        stale.sort_unstable();
        stale.dedup();
        for range in ranges(&stale) {
            self.list.remeasure_items(range);
        }
    }

    /// Each send failure the composer shows, by id, with the number of
    /// rows above it.
    fn failure_places(&self, cx: &App) -> Vec<(u64, usize)> {
        self.composer
            .read(cx)
            .failures()
            .iter()
            .map(|failure| (failure.id, failure.after))
            .collect()
    }

    /// Tells the composer what the session shows now. The agent counts as
    /// working only while the stream still reports on it: once the stream
    /// has ended, nothing will say when the turn stops, so Send is offered
    /// again rather than locked until the session is opened anew.
    fn sync_composer(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.sync_own_answers(window, cx);
        let Some(transcript) = self.transcript() else {
            return;
        };
        let context = SessionContext {
            workspace: transcript.workspace.clone(),
            branch: transcript.git_branch.clone(),
            model: transcript.model.clone(),
            host: transcript.host_id.clone().map(|id| Host {
                id,
                online: transcript.host_online,
            }),
            working: transcript.is_live(),
            running: transcript.is_running(),
            waiting: transcript.awaits_input(),
            asks: transcript.approvals().keyboard_question().is_some(),
            read_only: transcript.read_only(),
            rows: self.rows.bubbles.messages(),
            sub_agents: agents::Pill::of(&self.agents, &self.session_id),
            sub_agent: transcript
                .parent_session_id
                .as_ref()
                .map(|_| transcript.sub_agent_label()),
        };
        self.composer
            .update(cx, |composer, cx| composer.set_context(context, window, cx));
    }

    /// The server took a model choice: the chip shows it as pending until
    /// a turn runs on it.
    fn model_taken(
        &mut self,
        snapshot: &SessionSnapshot,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let State::Loaded(transcript) = &mut self.state else {
            return;
        };
        transcript.model.take(snapshot);
        self.sync_composer(window, cx);
    }

    /// The stream said the server's model state changed, by a list of
    /// models or another client's choice: the session is read again for it
    /// (`session.model_options`, `chatStore.ts:9765-9780`).
    fn reread_model(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let State::Loaded(transcript) = &mut self.state else {
            return;
        };
        if !std::mem::take(&mut transcript.model.stale) {
            return;
        }
        let (source, id) = (self.source.clone(), self.session_id.clone());
        let read = cx.background_spawn(async move { source.session_slim(&id) });
        self._model = Some(cx.spawn_in(window, async move |this, cx| {
            let Ok(snapshot) = read.await else {
                return;
            };
            this.update_in(cx, |this, window, cx| {
                this.model_taken(&snapshot, window, cx)
            })
            .ok();
        }));
    }

    /// The stream ended. A stream lost after it opened, or one that did not
    /// open, is opened again with nothing shown (`startStreamPump`,
    /// `chatStore.ts:7352-7690`): the rows stay as they were meanwhile. A
    /// stream the server closed on purpose leaves the final state to the
    /// snapshot, read once more (`helpers.py:10698-10700`); one it refused
    /// shows the official connection notice, or fails the turn under way.
    /// After a 401 the snapshot is read once more through the sign-in,
    /// which renews its bearer or ends; once renewed, the stream is opened
    /// once more. Once given up, nothing the stream would have sent will
    /// come, so no call runs on and the Working row hides. A stream that
    /// goes unanswered for 30 s shows the connection notice, and hides the
    /// Working row, while it is still tried.
    fn stream_ended(&mut self, end: StreamEnd, window: &mut Window, cx: &mut Context<Self>) {
        let now = cx.background_executor().now();
        if let Next::Reopen(wait) = self.recovery.after(end, now) {
            if !self.offline && self.recovery.unreachable(now) {
                self.offline = true;
                self.notice = Notice::default();
            }
            self.recover_after(wait, window, cx);
            return;
        }
        self._retry = None;
        self.offline = false;
        let closed = matches!(end, StreamEnd::Closed);
        if !closed {
            self.notice = Notice::default();
        }
        self.ended = Some(end);
        let State::Loaded(transcript) = &mut self.state else {
            return;
        };
        if closed {
            transcript.stop_following();
        } else {
            transcript.stream_failed();
        }
        self.running = false;
        if closed || end == StreamEnd::Refused(Refusal::Unauthorized) {
            self.refresh(window, cx);
        }
    }

    /// After a 401 the snapshot was read through the sign-in, which renewed
    /// its bearer: the stream is opened once more. A second 401 before it
    /// opens stops it for good.
    fn renew_stream(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.ended == Some(StreamEnd::Refused(Refusal::Unauthorized)) && !self.renewed {
            self.renewed = true;
            self.reopen(window, cx);
        }
    }

    /// Whether the page says the stream is lost: recovery gave up on it, or
    /// it has gone unanswered long enough for the connection notice.
    fn stream_lost(&self) -> bool {
        self.offline || self.ended.is_some_and(|end| end != StreamEnd::Closed)
    }

    /// Whether the Working row shows: while the last known status reads
    /// working, unless the page says the stream is lost, since nothing
    /// would then say when the turn stops. A new stream's snapshot that
    /// reads working brings it back.
    fn shows_working(&self) -> bool {
        !self.stream_lost() && self.transcript().is_some_and(Transcript::is_working)
    }

    /// Reads the snapshot again in place of the rows, without a loading
    /// state. After a deliberate close, the rows stay if it cannot be read,
    /// with the stream's end shown as a failure; after a refusal they stay
    /// as they were.
    fn refresh(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (source, id) = (self.source.clone(), self.session_id.clone());
        let read = cx.background_spawn(async move { source::load(&source, &id) });
        self._refresh = Some(cx.spawn_in(window, async move |this, cx| {
            let result = read.await;
            this.update_in(cx, |this, window, cx| {
                if !matches!(this.state, State::Loaded(_)) {
                    return;
                }
                match result {
                    Ok(mut transcript) => {
                        if let State::Loaded(old) = &this.state {
                            transcript = old.caught_up(transcript);
                        }
                        transcript.seed_blocked_on(this.listed_blocked_on.clone());
                        match this.ended {
                            Some(StreamEnd::Closed) => transcript.stop_following(),
                            _ => transcript.stream_failed(),
                        }
                        this.show(transcript, true, window, cx);
                        this.renew_stream(window, cx);
                    }
                    Err(error) => {
                        if let LoadError::Ended(ended) = error {
                            cx.emit(TranscriptEvent::SignInEnded(ended));
                        }
                        if this.ended != Some(StreamEnd::Closed) {
                            cx.notify();
                            return;
                        }
                        if let State::Loaded(transcript) = &mut this.state {
                            transcript.stream_failed();
                        }
                        this.notice = Notice::default();
                        this.ended = Some(StreamEnd::Dropped);
                        this.sync_rows(cx);
                    }
                }
                cx.notify();
            })
            .ok();
        }));
    }

    /// Changes how opened calls show: a view at the bottom stays there as
    /// the body grows or shrinks, as any other toggle's.
    pub(super) fn change_tools(
        &mut self,
        cx: &mut Context<Self>,
        change: impl FnOnce(&mut ToolCards),
    ) {
        let following = self.follows_bottom();
        self.release_hold();
        change(&mut self.tools);
        if following {
            self.list.scroll_to_end();
        }
        cx.notify();
    }

    /// Shows the tool copy button `id` as copied for 2 s.
    pub(super) fn tool_copied(&mut self, id: SharedString, cx: &mut Context<Self>) {
        let reset = cx.spawn(async move |this, cx| {
            cx.background_executor().timer(COPIED_FOR).await;
            this.update(cx, |this, cx| {
                this.tools.clear_copied();
                cx.notify();
            })
            .ok();
        });
        self.tools.copied(id, reset);
        cx.notify();
    }

    /// Opens or closes a tool row or fold. An opened `Worked for` fold
    /// comes to the top so its work reads from the start
    /// (`TurnWorkedFold`, `BlockRenderer.tsx:752-788`) and the view stops
    /// riding the bottom; otherwise a view at the bottom stays there, as
    /// the official one sticks to it, and any other keeps the clicked row
    /// where it was.
    fn toggle_fold(&mut self, fold: &str, snap: Option<&str>, cx: &mut Context<Self>) {
        let following = self.follows_bottom();
        self.release_hold();
        let open = self.tools.toggle(fold);
        match snap
            .filter(|_| open)
            .and_then(|key| self.tools.fold_row(key))
        {
            Some(row) => {
                self.escaped = true;
                // The header floats over the scroll's top: the row lands
                // clear of it.
                let top = self.list.viewport_bounds().top() + px(HEADER + SNAP_GAP);
                self.list.scroll_by(row.top() - top);
            }
            None if following => self.list.scroll_to_end(),
            None => {}
        }
        cx.notify();
    }

    fn follows_bottom(&self) -> bool {
        !self.escaped && self.at_bottom()
    }

    fn at_bottom(&self) -> bool {
        at_bottom(&self.list)
    }

    /// How far the transcript is scrolled from its top, and the most it
    /// can be.
    fn scroll_top(&self) -> (Pixels, Pixels) {
        (
            -self.list.scroll_px_offset_for_scrollbar().y,
            self.list.max_offset_for_scrollbar().y,
        )
    }

    fn moment(&self, cx: &App) -> Moment {
        Moment {
            clock: self.clock(cx),
        }
    }

    fn clock(&self, cx: &App) -> f64 {
        cx.background_executor()
            .now()
            .saturating_duration_since(self.epoch)
            .as_secs_f64()
    }

    /// Brings a send failure the composer just reported into view, as the
    /// official error card lands at the foot of the conversation, if the
    /// newest row was in view. A message the server took after the stream
    /// ended would never show, so the stream is opened again for it.
    fn composer_changed(
        &mut self,
        newest_failure: Option<u64>,
        accepted: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let following = self.follows_bottom();
        if self.failure_places(cx) != self.rows.failures {
            self.sync_rows(cx);
        }
        if newest_failure > self.newest_failure && following {
            self.list.scroll_to_end();
        }
        self.newest_failure = newest_failure;
        if accepted > self.accepted && self.ended.is_some() {
            self.reopen(window, cx);
        }
        self.accepted = accepted;
    }

    /// Takes every event the stream's thread received: before the snapshot
    /// they wait for it, after it they apply at once. Redraws when the rows
    /// changed, the running label turned or a running call's time moved,
    /// keeping the newest row in view if it was.
    fn take_events(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.live_host_pending {
            self.take_live_host(window, cx);
        }
        let woke = self
            .recovery
            .woke(cx.background_executor().now(), (self.liveness.wall)());
        if woke && self.ended.is_none() {
            self.recovery.wake();
            self.recover_after(Duration::ZERO, window, cx);
        }
        let at = self.moment(cx);
        let following = self.follows_bottom();
        let reloading = self.reloading;
        let mut changed = self.take_verdicts(cx);
        while let Some(followed) = self.follow.try_next() {
            match (followed, &mut self.state) {
                (Followed::Event(event), State::Loaded(_)) if !reloading => {
                    if matches!(&event, SessionEvent::ChangedFiles { environment_id } if environment_id == changes::ENVIRONMENT)
                    {
                        self.changes_invalidated(window, cx);
                    }
                    changed |= self.note_agents(&event, window, cx);
                    if let State::Loaded(transcript) = &mut self.state {
                        changed |= transcript.apply(event, at);
                    }
                    if changed {
                        changed |= self.name_requesters();
                    }
                }
                (Followed::Event(event), _) => self.pending.push((event, at)),
                (Followed::Opened, _) => {
                    self.recovery.opened();
                    self.renewed = false;
                    if std::mem::take(&mut self.offline) {
                        changed = true;
                    }
                }
                (Followed::Ended(end), _) => {
                    self.stream_ended(end, window, cx);
                    changed = true;
                }
            }
        }
        if changed {
            self.sync_rows(cx);
        }
        let working = self.shows_working();
        if std::mem::replace(&mut self.changes_working, working) && !working {
            self.read_changes(window, cx);
        }
        if self.track_working(cx) {
            if !changed {
                self.sync_rows(cx);
            }
            changed = true;
        }
        self.reread_model(window, cx);
        if changed {
            self.sync_composer(window, cx);
            if following {
                self.list.scroll_to_end();
            }
            cx.notify();
        }
    }

    /// The viewer chose `verdict` on the approval `id`: it shows at once,
    /// and goes to the server unless the card was already answered.
    fn choose(&mut self, id: &str, verdict: Verdict, window: &mut Window, cx: &mut Context<Self>) {
        let State::Loaded(transcript) = &mut self.state else {
            return;
        };
        if !transcript.approvals_mut().choose(id, verdict) {
            return;
        }
        let target = self.resolve_target(id);
        self.sync_composer(window, cx);
        self.verdicts
            .send(self.source.clone(), target, id.to_owned(), verdict, None);
        self.sync_rows(cx);
        cx.notify();
    }

    /// The session an answer to the approval `id` goes to: the sub-agent
    /// that asked, for a mirrored card, else this one
    /// (`targetSessionId ?? sessionId`, `chatStore.ts:4088-4091`).
    fn resolve_target(&self, id: &str) -> String {
        self.transcript()
            .and_then(|transcript| transcript.approvals().find(id))
            .and_then(Approval::requester)
            .map_or_else(|| self.session_id.clone(), str::to_owned)
    }

    /// What the viewer did on the question form of `id`. Submit shows the
    /// answers at once and sends them unless the form was already answered.
    fn act(&mut self, id: &str, act: Act, window: &mut Window, cx: &mut Context<Self>) {
        if act == Act::Cancel {
            return self.choose(id, Verdict::Decline, window, cx);
        }
        let State::Loaded(transcript) = &mut self.state else {
            return;
        };
        let approvals = transcript.approvals_mut();
        let changed = match act {
            Act::Pick(option) => approvals.pick(id, option),
            Act::PickOwn => approvals.pick_own(id),
            Act::Go(step) => approvals.go(id, step),
            Act::Submit => match approvals.submit(id) {
                Some(content) => {
                    let target = self.resolve_target(id);
                    self.sync_composer(window, cx);
                    self.verdicts.send(
                        self.source.clone(),
                        target,
                        id.to_owned(),
                        Verdict::Accept,
                        Some(content),
                    );
                    true
                }
                None => false,
            },
            Act::Cancel => false,
        };
        if act == Act::PickOwn {
            let step = self
                .transcript()
                .and_then(|transcript| transcript.approvals().find(id))
                .and_then(Approval::form)
                .map(|form| form.step());
            if let Some(own) = step.and_then(|step| self.own_answers.get(&(id.to_owned(), step))) {
                own.input.update(cx, |input, cx| input.focus(window, cx));
            }
        }
        if changed {
            if act == Act::Submit {
                self.sync_rows(cx);
            } else {
                self.card_changed(id);
            }
            cx.notify();
        }
    }

    /// The question card `id` changed within its prompt (a pick, a step,
    /// own text): its entry draws the card as it is now
    /// ([`Self::live_card`]) and is laid out again, without reading every
    /// row again for a keystroke.
    fn card_changed(&self, id: &str) {
        let entry = self
            .rows
            .bubbles
            .iter()
            .position(|bubble| matches!(bubble, Bubble::Approval(card) if card.id() == id))
            .and_then(|bubble| self.rows.entry_of(bubble));
        if let Some(entry) = entry {
            self.list.remeasure_items(entry..entry + 1);
        }
    }

    /// The approval card `card` as the transcript holds it now: the rows
    /// keep the card as of their last reading, and a question prompt
    /// changes between readings as it is answered.
    fn live_card<'a>(&'a self, card: &'a Approval) -> &'a Approval {
        self.transcript()
            .and_then(|transcript| transcript.approvals().find(card.id()))
            .unwrap_or(card)
    }

    /// Where a key for a question prompt was pressed, and the prompt it is
    /// for: the one whose card holds the focus, else the newest one waiting
    /// (`handleKey`, `AskUserQuestionForm.tsx:358-372`).
    fn question_key(&self, window: &Window, cx: &App) -> Option<(String, KeyPlace)> {
        let approvals = self.transcript()?.approvals();
        let focus_of = |card: &&Approval| self.question_focus.get(card.id());
        let inside = approvals
            .pending()
            .filter(|card| card.form().is_some())
            .find(|card| focus_of(card).is_some_and(|f| f.card.contains_focused(window, cx)));
        if let Some(card) = inside {
            let id = card.id().to_owned();
            let focus = focus_of(&card)?;
            let typing = self.own_answers.iter().any(|((of, _), own)| {
                *of == id && own.input.read(cx).focus_handle(cx).is_focused(window)
            });
            let place = if typing {
                KeyPlace::InsideText
            } else if focus.card.is_focused(window)
                || focus.rows.iter().any(|row| row.is_focused(window))
            {
                KeyPlace::Inside
            } else {
                KeyPlace::InsideButton
            };
            return Some((id, place));
        }
        let id = approvals.keyboard_question()?.id().to_owned();
        let composer = self.composer.read(cx);
        let place = if composer.is_focused(window, cx) {
            KeyPlace::Composer {
                draft: composer.has_draft(cx),
            }
        } else if self.scroll_focus.is_focused(window) {
            KeyPlace::Page
        } else {
            KeyPlace::Elsewhere
        };
        Some((id, place))
    }

    /// Enter on a question prompt, unless a button or a draft in the
    /// composer keeps it.
    fn question_enter(&mut self, _: &QuestionEnter, window: &mut Window, cx: &mut Context<Self>) {
        let Some((id, place)) = self.question_key(window, cx) else {
            return cx.propagate();
        };
        if !place.takes_enter() {
            return cx.propagate();
        }
        let enter = self
            .transcript()
            .and_then(|transcript| transcript.approvals().find(&id))
            .and_then(Approval::form)
            .and_then(approval::Form::enter);
        match enter {
            Some(Enter::Submit) => self.act(&id, Act::Submit, window, cx),
            Some(Enter::Go(step)) => self.act(&id, Act::Go(step), window, cx),
            None => {}
        }
    }

    /// Esc on a question prompt: Cancel, unless a draft in the composer or
    /// a control outside the card keeps it.
    fn question_escape(&mut self, _: &QuestionEscape, window: &mut Window, cx: &mut Context<Self>) {
        match self.question_key(window, cx) {
            Some((id, place)) if place.takes_escape() => self.act(&id, Act::Cancel, window, cx),
            _ => cx.propagate(),
        }
    }

    /// A digit on a question prompt: picks the row it numbers, the own
    /// answer after the options, unless a text box or a control outside
    /// the card keeps it.
    fn question_digit(
        &mut self,
        &QuestionDigit(digit): &QuestionDigit,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some((id, place)) = self.question_key(window, cx) else {
            return cx.propagate();
        };
        let Some(form) = self
            .transcript()
            .and_then(|transcript| transcript.approvals().find(&id))
            .and_then(Approval::form)
        else {
            return cx.propagate();
        };
        let step = form.step();
        let question = &form.questions()[step];
        let options = question.options.len();
        let own = question.own_answer && digit == options + 1;
        if !place.takes_digits() || digit == 0 || (digit > options && !own) {
            return cx.propagate();
        }
        if !own {
            return self.act(&id, Act::Pick(digit - 1), window, cx);
        }
        if !form.answer(step).own {
            return self.act(&id, Act::PickOwn, window, cx);
        }
        if let Some(own) = self.own_answers.get(&(id, step)) {
            own.input.update(cx, |input, cx| input.focus(window, cx));
        }
    }

    /// Gives each question of each open question prompt its own-answer box,
    /// once, starting with the question's default text; drops the boxes of
    /// a prompt answered for good, and empties a secret question's box when
    /// the form no longer holds its answer.
    fn sync_own_answers(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let State::Loaded(transcript) = &self.state else {
            self.own_answers.clear();
            self.question_focus.clear();
            return;
        };
        let approvals = transcript.approvals();
        let open = |id: &str| {
            approvals
                .find(id)
                .is_some_and(|card| card.form().is_some() && !card.is_final())
        };
        self.own_answers.retain(|(id, _), _| open(id));
        self.question_focus.retain(|id, _| open(id));
        for card in approvals.all().filter(|card| !card.is_final()) {
            let Some(form) = card.form() else {
                continue;
            };
            if !self.question_focus.contains_key(card.id()) {
                let rows = form
                    .questions()
                    .iter()
                    .map(|question| question.options.len() + 1)
                    .max()
                    .unwrap_or_default();
                self.question_focus.insert(
                    card.id().to_owned(),
                    FormFocus {
                        card: cx.focus_handle(),
                        rows: (0..rows).map(|_| cx.focus_handle()).collect(),
                    },
                );
            }
        }
        let mut missing = Vec::new();
        let mut reset = Vec::new();
        for card in approvals.all().filter(|card| !card.is_final()) {
            let Some(form) = card.form() else {
                continue;
            };
            for (index, question) in form.questions().iter().enumerate() {
                let key = (card.id().to_owned(), index);
                let text = form.answer(index).text.clone();
                match self.own_answers.get(&key) {
                    None => missing.push((key, text)),
                    Some(own) if question.secret && own.input.read(cx).value() != text => {
                        reset.push((own.input.clone(), text));
                    }
                    Some(_) => {}
                }
            }
        }
        for (input, text) in reset {
            input.update(cx, |input, cx| input.set_value(text, window, cx));
        }
        for (key, text) in missing {
            let input = cx.new(|cx| {
                TextareaState::new(window, cx)
                    .auto_grow(1, OWN_ANSWER_ROWS)
                    .submit_on_enter(true)
                    .placeholder(shared(t!("transcript.question.own_placeholder")))
                    .default_value(text)
            });
            let (id, index) = key.clone();
            let subscription = cx.subscribe_in(
                &input,
                window,
                move |this, input, event: &InputEvent, _, cx| {
                    if !matches!(event, InputEvent::Change) {
                        return;
                    }
                    let text = input.read(cx).value().to_string();
                    if let State::Loaded(transcript) = &mut this.state
                        && transcript.approvals_mut().type_own(&id, index, &text)
                    {
                        this.card_changed(&id);
                        cx.notify();
                    }
                },
            );
            self.own_answers.insert(
                key,
                OwnAnswer {
                    input,
                    _subscription: subscription,
                },
            );
        }
    }

    /// Takes the server's answers to the verdicts sent, and says whether a
    /// card changed.
    fn take_verdicts(&mut self, cx: &mut Context<Self>) -> bool {
        let mut changed = false;
        for (id, result) in self.verdicts.answered() {
            if let State::Loaded(transcript) = &mut self.state {
                changed |= transcript.approvals_mut().answered(&id, result.is_ok());
            }
            if let Err(LoadError::Ended(ended)) = result {
                cx.emit(TranscriptEvent::SignInEnded(ended));
            }
        }
        changed
    }

    /// Notes when the session started working, and whether the running
    /// label or a running call's time has moved since the last redraw.
    /// The label turns while the Working row shows
    /// (`useWorkingLabelTick`, `chatBubbleParts.tsx:796`); a call's time
    /// moves only while the stream still reports on it.
    fn track_working(&mut self, cx: &App) -> bool {
        let clock = self.clock(cx);
        let working = self.shows_working();
        let running = self.running && self.transcript().is_some_and(Transcript::is_live);
        if !working {
            self.working_since = None;
            return false;
        }
        let since = *self.working_since.get_or_insert(clock);
        let label = ((clock - since) / WORKING_ROTATION.as_secs_f64()).max(0.) as u64;
        let call = if running {
            (clock / CALL_TICK) as u64
        } else {
            self.ticks.1
        };
        let moved = (label, call) != self.ticks;
        self.ticks = (label, call);
        moved
    }

    /// The running indicator: Otto and a label that turns every 5 s, read
    /// to screen readers as one steady "Working…"; or, while the session
    /// waits in the agent's terminal, what it waits for, read as it is
    /// (`chatBubbleParts.tsx:841-870`).
    fn render_working(&self, transcript: &Transcript, cx: &App) -> AnyElement {
        let (label, announced) = match transcript.blocked_on() {
            Some(reason) => {
                let label = terminal_wait(reason, self.terminal_route);
                (label.clone(), label)
            }
            None => (
                working_label(self.ticks.0),
                t!("transcript.working_labels.working").to_string(),
            ),
        };
        working_row(label, announced, cx)
    }

    fn render_loading(&self, cx: &App) -> AnyElement {
        l10n::row(cx)
            .id("transcript-loading")
            .test_support()
            .role(Role::Status)
            .aria_label(shared(t!("transcript.loading")))
            .size_full()
            .items_center()
            .justify_center()
            .gap_2()
            .text_size(px(TEXT))
            .text_color(cx.theme().muted_foreground)
            .child(crate::spinner::spinner(px(16.)).text_color(cx.theme().muted_foreground))
            .child(shared(t!("transcript.loading")))
            .into_any_element()
    }

    fn render_failed(&self, error: &LoadError, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme();
        let heading = if source::is_not_found(error) {
            t!("transcript.not_found")
        } else {
            t!("transcript.load_failed")
        };
        const MARK: &str = "\u{1}";
        let detail = t!(
            "transcript.load_failed_detail",
            id = MARK,
            message = error.message()
        )
        .to_string();
        let (before, after) = detail.split_once(MARK).unwrap_or((detail.as_str(), ""));
        // A row lays its items out in the reading direction, which reorders
        // the words of a left-to-right server message in a right-to-left
        // row; there each side of the id stays one item.
        let rtl = l10n::is_rtl(cx);
        let segment = |text: &str| -> Vec<Div> {
            let pieces: Vec<&str> = if rtl {
                vec![text.trim()]
            } else {
                text.split_inclusive(' ').collect()
            };
            pieces
                .into_iter()
                .filter(|piece| !piece.trim().is_empty())
                .map(|piece| div().child(piece.to_owned()))
                .collect()
        };
        let chip = div()
            .px(px(6.))
            .py(px(2.))
            .my(px(-2.))
            .ms(px(4.), cx)
            .rounded(px(4.))
            .bg(theme.muted)
            .font_family(theme.mono_font_family.clone())
            .text_size(px(SMALL))
            .child(self.session_id.clone());
        let retryable = source::is_retryable(error);
        div()
            .id("transcript-failed")
            .test_support()
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .px_6()
            .child(
                v_flex()
                    .max_w(px(FAILED_WIDTH))
                    .items_center()
                    .gap_3()
                    .child(
                        div()
                            .id("transcript-failed-heading")
                            .test_support()
                            .role(Role::Heading)
                            .aria_label(shared(heading.clone()))
                            .text_size(px(FAILED_HEADING))
                            .line_height(px(28.))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(theme.foreground)
                            .child(shared(heading)),
                    )
                    .child(
                        l10n::row(cx)
                            .id("transcript-failed-detail")
                            .test_support()
                            .role(Role::Label)
                            .aria_label(shared(detail.replace(MARK, &self.session_id)))
                            .flex_wrap()
                            .justify_center()
                            .items_center()
                            .text_size(px(TEXT))
                            .line_height(px(LINE))
                            .text_color(theme.muted_foreground)
                            .children(segment(before.trim_end()))
                            .child(chip)
                            .children(segment(after)),
                    )
                    .child(
                        l10n::row(cx)
                            .gap_2()
                            .when(retryable, |row| {
                                row.child(
                                    Button::new("transcript-try-again")
                                        .primary()
                                        .label(shared(t!("transcript.try_again")))
                                        .on_click(
                                            cx.listener(|this, _, window, cx| {
                                                this.load(window, cx)
                                            }),
                                        ),
                                )
                            })
                            .child(
                                Button::new("transcript-start-new-chat")
                                    .outline()
                                    .label(shared(t!("transcript.start_new_chat")))
                                    .on_click(cx.listener(|_, _, _, cx| {
                                        cx.emit(TranscriptEvent::StartNewChat)
                                    })),
                            ),
                    ),
            )
            .into_any_element()
    }

    /// A stream that ended other than on purpose, as the official error
    /// pill shows it (`CONNECTION_NOTICE`, `chatStore.ts:10882-10886`).
    /// The official pill offers no retry for this notice
    /// (`RETRYABLE_ERROR_CODES` lacks `stream_unavailable`,
    /// `StatusBlocks.tsx:124-134`), so neither does this one.
    ///
    /// A stream refused (401, 403, or 404 past its retries) while a turn
    /// was under way fails that turn instead, as the official failed bubble
    /// shows its error pill under it (`failUnavailableStream`,
    /// `chatStore.ts:10925-10955`; `chatBubbleParts.tsx:1868-1872`): the
    /// turn's rows end the transcript, so the pill follows them.
    fn render_stream_ended(&self, cx: &Context<Self>) -> Option<AnyElement> {
        if self.server_unreachable {
            let page = cx.entity().downgrade();
            return Some(crate::server_unreachable::pill(
                "transcript-server-unreachable",
                move |_, _, cx| {
                    page.update(cx, |_, cx| cx.emit(TranscriptEvent::ServerUnreachable))
                        .ok();
                },
                cx,
            ));
        }
        let active = self
            .transcript()
            .and_then(Transcript::active_response)
            .is_some();
        let (pill, text) = match self.ended {
            None if !self.offline => return None,
            Some(StreamEnd::Closed) => return None,
            Some(StreamEnd::Refused(refusal)) if active => (
                Pill::Turn,
                PillText {
                    headline: t!("transcript.error_unknown").to_string(),
                    message: t!("transcript.stream_refused", status = refusal.status()).to_string(),
                    neutral: false,
                },
            ),
            _ => (
                Pill::Stream,
                PillText {
                    headline: t!("transcript.stream_unavailable").to_string(),
                    message: t!("transcript.stream_unavailable_detail").to_string(),
                    neutral: false,
                },
            ),
        };
        self.render_pill(&pill, &text, cx)
    }

    /// The official error pill for `pill`, saying `text`.
    fn render_pill(&self, pill: &Pill, text: &PillText, cx: &Context<Self>) -> Option<AnyElement> {
        let notice = self.notice_of(pill);
        if notice.is_some_and(|notice| notice.dismissed) {
            return None;
        }
        let message = text.message.clone();
        Some(error_pill(
            PillView {
                id: pill.id().into(),
                headline: shared(text.headline.clone()),
                message: shared(text.message.clone()),
                neutral: text.neutral,
                open: notice.is_some_and(|notice| notice.open),
                copied: notice.is_some_and(|notice| notice.copied),
            },
            cx.listener({
                let pill = pill.clone();
                move |this, _, _, cx| {
                    let notice = this.notice_mut(&pill);
                    notice.open = !notice.open;
                    cx.notify();
                }
            }),
            cx.listener({
                let pill = pill.clone();
                move |this, _, _, cx| {
                    this.notice_mut(&pill).dismissed = true;
                    cx.notify();
                }
            }),
            cx.listener({
                let pill = pill.clone();
                move |this, _, _, cx| this.copy_notice(&pill, message.clone(), cx)
            }),
            None::<fn(&ClickEvent, &mut Window, &mut App)>,
            cx,
        ))
    }

    /// A send that failed, as the official error card in the transcript
    /// (`makeClientErrorBlock`, `chatStore.ts:10966-10974`), whose state the
    /// composer keeps.
    fn render_send_failure(&self, failure: &SendFailure, cx: &App) -> AnyElement {
        let id = failure.id;
        let toggle = self.composer.clone();
        let dismiss = self.composer.clone();
        let copy = self.composer.clone();
        let retry = self.composer.clone();
        let retry = self.composer.read(cx).can_retry(id, cx).then_some(
            move |_: &ClickEvent, window: &mut Window, cx: &mut App| {
                retry.update(cx, |composer, cx| composer.retry(window, cx))
            },
        );
        error_pill(
            PillView {
                id: SharedString::from(format!("transcript-send-failed-{id}")),
                headline: shared(failure.headline.clone()),
                message: shared(failure.message.clone()),
                open: failure.open,
                copied: failure.copied,
                neutral: false,
            },
            move |_, _, cx| toggle.update(cx, |composer, cx| composer.toggle_failure(id, cx)),
            move |_, _, cx| dismiss.update(cx, |composer, cx| composer.dismiss_failure(id, cx)),
            move |_, _, cx| copy.update(cx, |composer, cx| composer.copy_failure(id, cx)),
            retry,
            cx,
        )
    }

    /// Copies the notice's message, and shows it copied for 2 s
    /// (`StatusBlocks.tsx:440-445`).
    fn copy_notice(&mut self, pill: &Pill, message: String, cx: &mut Context<Self>) {
        cx.write_to_clipboard(ClipboardItem::new_string(message));
        let reset = cx.spawn({
            let pill = pill.clone();
            async move |this, cx| {
                cx.background_executor().timer(COPIED_FOR).await;
                this.update(cx, |this, cx| {
                    this.notice_mut(&pill).copied = false;
                    cx.notify();
                })
                .ok();
            }
        });
        let notice = self.notice_mut(pill);
        notice.copied = true;
        notice._copied_reset = Some(reset);
        cx.notify();
    }

    fn notice_of(&self, pill: &Pill) -> Option<&Notice> {
        match pill {
            Pill::Stream | Pill::Turn => Some(&self.notice),
            Pill::Item(id) => self.failures.get(id),
            Pill::Sandbox => Some(&self.sandbox_notice),
        }
    }

    fn notice_mut(&mut self, pill: &Pill) -> &mut Notice {
        match pill {
            Pill::Stream | Pill::Turn => &mut self.notice,
            Pill::Item(id) => self.failures.entry(id.clone()).or_default(),
            Pill::Sandbox => &mut self.sandbox_notice,
        }
    }

    /// The managed sandbox's launch under the last row: the first messages
    /// the server holds, those it could not deliver with their way back to
    /// New session, then the stage the launch reached or why it failed
    /// (`RunnerStartingIndicator`, `UndeliveredMessageNotice`,
    /// `ChatIndicators.tsx:79-244`).
    fn render_startup(&self, startup: &Startup, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let mut rows: Vec<AnyElement> = startup
            .pending
            .iter()
            .map(|input| {
                let attachments = Attachment::all_in(&input.content.clone().into());
                render_user(
                    self,
                    &input.pending_id,
                    &input.text(),
                    &attachments,
                    None,
                    cx,
                )
            })
            .collect();
        for input in &startup.failed {
            let attachments = Attachment::all_in(&input.content.clone().into());
            rows.push(
                v_flex()
                    .w_full()
                    .child(render_user(
                        self,
                        &input.pending_id,
                        &input.text(),
                        &attachments,
                        None,
                        cx,
                    ))
                    .child(self.render_undelivered(input, cx))
                    .into_any_element(),
            );
        }
        if let Some(stage) = startup
            .sandbox
            .as_ref()
            .and_then(|status| stage_key(&status.stage))
        {
            let label = t!(stage).to_string();
            let muted = cx.theme().muted_foreground;
            rows.push(
                l10n::row(cx)
                    .id("transcript-sandbox-stage")
                    .test_support()
                    .role(Role::Status)
                    .aria_label(shared(label.clone()))
                    .items_center()
                    .gap(px(8.))
                    .text_size(px(TEXT))
                    .line_height(px(LINE))
                    .text_color(muted)
                    .child(crate::spinner::spinner(px(16.)).text_color(muted))
                    .child(shared(label))
                    .into_any_element(),
            );
        }
        if let Some(failure) = startup.failure() {
            let text = PillText {
                headline: t!("transcript.sandbox.failed").to_string(),
                message: failure.error.clone().unwrap_or_default(),
                neutral: false,
            };
            rows.extend(self.render_pill(&Pill::Sandbox, &text, cx));
        }
        rows
    }

    /// "Not delivered" and its "Copy message to new session", under a first
    /// message the server could not deliver.
    fn render_undelivered(&self, input: &StartupInput, cx: &mut Context<Self>) -> AnyElement {
        let danger = cx.theme().danger;
        let copy = t!("transcript.sandbox.copy_to_new").to_string();
        let message = input.clone();
        l10n::row(cx)
            .id(SharedString::from(format!(
                "transcript-undelivered-{}",
                input.pending_id
            )))
            .test_support()
            .role(Role::Status)
            .aria_label(shared(t!("transcript.sandbox.not_delivered")))
            .w_full()
            .justify_end()
            .items_center()
            .gap(px(4.))
            .pt_1()
            .text_size(px(11.))
            .line_height(px(16.))
            .text_color(danger)
            .child(
                lucide("circle-alert")
                    .size(px(12.))
                    .text_color(danger)
                    .flex_shrink_0(),
            )
            .child(shared(t!("transcript.sandbox.not_delivered")))
            .child(
                Button::new(SharedString::from(format!(
                    "transcript-copy-to-new-{}",
                    input.pending_id
                )))
                .custom(
                    ButtonCustomVariant::new(cx)
                        .color(transparent_black())
                        .foreground(danger)
                        .hover(transparent_black())
                        .active(transparent_black()),
                )
                .accessibility_label(shared(copy.clone()))
                .h(px(16.))
                .px_1()
                .child(div().text_size(px(11.)).underline().child(shared(copy)))
                .on_click(cx.listener(move |_, _, _, cx| {
                    cx.emit(TranscriptEvent::CopyToNewSession(message.clone()))
                })),
            )
            .into_any_element()
    }

    fn render_empty(&self, cx: &mut Context<Self>) -> AnyElement {
        let notice = self.render_stream_ended(cx);
        let theme = cx.theme();
        v_flex()
            .id("transcript-empty")
            .test_support()
            .size_full()
            .items_center()
            .pt(px(COLUMN_TOP))
            .child(
                v_flex()
                    .items_center()
                    .gap(px(6.))
                    .p_8()
                    .child(
                        div()
                            .id("transcript-empty-heading")
                            .test_support()
                            .role(Role::Heading)
                            .aria_label(shared(t!("transcript.empty_heading")))
                            .text_size(px(EMPTY_HEADING))
                            .line_height(px(32.))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(theme.foreground)
                            .child(shared(t!("transcript.empty_heading"))),
                    )
                    .child(
                        div()
                            .id("transcript-empty-hint")
                            .test_support()
                            .role(Role::Label)
                            .aria_label(shared(t!("transcript.empty_hint")))
                            .text_size(px(TEXT))
                            .line_height(px(LINE))
                            .text_color(theme.muted_foreground)
                            .child(shared(t!("transcript.empty_hint"))),
                    ),
            )
            .children(notice)
            .into_any_element()
    }

    /// The column's gutters for the pane's last width (see `NARROW_WINDOW`).
    fn gutter(&self, window: &Window) -> Pixels {
        column_gutter(self.list.viewport_bounds().size.width, window)
    }

    /// The rows in view and a margin around them, in the transcript's
    /// column. Only those are laid out and drawn, however many rows the
    /// transcript holds (D12-6).
    fn render_rows(&self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let (list_state, viewport) = (self.list.clone(), self.viewport.clone());
        let (frame, hold, page) = (self.frame.clone(), self.hold.clone(), cx.weak_entity());
        let gutter = self.gutter(window);
        let laid_out = self.list.viewport_bounds().size.width;
        div()
            .id("transcript-scroll")
            .track_focus(&self.scroll_focus)
            .on_key_down(cx.listener(Self::scroll_key))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, window, cx| {
                    this.release_hold();
                    if !this.scroll_focus.contains_focused(window, cx) {
                        this.scroll_focus.focus(window, cx);
                    }
                }),
            )
            .on_scroll(cx.listener(Self::wheel))
            .relative()
            .size_full()
            .on_prepaint(move |bounds, window, cx| {
                // A drag of the scrollbar is the reader's: up it asks for
                // the older page, down it withdraws the request.
                let last = frame.get();
                // A list laid out at a new width forgets every height: the
                // rows it has not laid out again count as estimated, as
                // the official virtualizer counts them, so the distance to
                // the top is not taken for shorter than it is.
                if last.resized {
                    let _ = list_state
                        .clone()
                        .with_uniform_item_height(px(ROW_ESTIMATE));
                }
                let top = -list_state.scroll_px_offset_for_scrollbar().y;
                let max = list_state.max_offset_for_scrollbar().y;
                frame.set(Frame {
                    bounds,
                    top,
                    max,
                    resized: bounds.size.width != last.bounds.size.width,
                });
                if last.resized || bounds.size.width != last.bounds.size.width {
                    window.request_animation_frame();
                }
                if list_state.is_scrollbar_dragging() && top != last.top {
                    hold.borrow_mut().take();
                    let (up, page) = (top < last.top, page.clone());
                    window.defer(cx, move |window, cx| {
                        page.update(cx, |page, cx| page.scrolled(up, window, cx))
                            .ok();
                    });
                }
                // The gutters follow the pane's width: drawn again once it
                // changed.
                if bounds.size.width != laid_out {
                    window.request_animation_frame();
                }
                let (height, followed) = viewport.get();
                let shrank = bounds.size.height < height && followed;
                // A row that grew after it was laid out (a reply's text
                // wraps anew) keeps a follower at the bottom, as the
                // official lock follows any resize of the content
                // (`use-stick-to-bottom`'s `ResizeObserver`).
                let grew = followed
                    && top == last.top
                    && max > last.max
                    && page.upgrade().is_some_and(|page| !page.read(cx).escaped);
                if shrank || grew {
                    list_state.scroll_to_end();
                }
                viewport.set((bounds.size.height, shrank || at_bottom(&list_state)));
            })
            .child(
                div()
                    .id("transcript-rows")
                    .test_support()
                    .size_full()
                    .child(
                        list(
                            self.list.clone(),
                            cx.processor(move |this, index, window, cx| {
                                this.render_row(index, gutter, window, cx)
                            }),
                        )
                        .size_full(),
                    ),
            )
            .vertical_scrollbar(&self.list)
            .into_any_element()
    }

    /// The scroll's entry `index`: a row in the column, the space above it
    /// the column's top padding for the first and the gap between rows for
    /// the others (`pt-20`, `gap-4`), the footer ending in the column's
    /// bottom padding (`pb-6`).
    fn render_row(
        &self,
        index: usize,
        gutter: Pixels,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        work::add(|work| work.rows_drawn += 1);
        let rows = self.rows.clone();
        let (Some(row), Some(key)) = (rows.row(index), rows.key(index)) else {
            return div().into_any_element();
        };
        let above = px(ROW_GAP);
        let column = v_flex()
            .id("transcript-column")
            .test_support()
            .w_full()
            .max_w(px(COLUMN_WIDTH))
            .px(gutter)
            .mx_auto();
        let column = match row {
            Row::Head if self.history.is_loading() => column
                .pt(px(COLUMN_TOP))
                .child(self.render_loading_earlier(cx)),
            Row::Head => column.pt(px(COLUMN_TOP - ROW_GAP)),
            Row::Failure(id) => {
                let composer = self.composer.read(cx);
                let failure = composer.failures().iter().find(|failure| failure.id == id);
                match failure.cloned() {
                    Some(failure) => column
                        .pt(above)
                        .child(self.render_send_failure(&failure, cx)),
                    None => column.pt(above),
                }
            }
            Row::Bubble(at) => match rows.bubbles.get(at) {
                // The first card still waiting sits one row gap further
                // down, below the transcript's list (`Transcript.tsx:543-560`).
                Some(Bubble::Approval(card)) if rows.first_pending == Some(at) && at > 0 => column
                    .pt(above + px(ROW_GAP))
                    .child(self.render_approval(self.live_card(card), Some(window), cx)),
                Some(bubble) => column.pt(above).child(match bubble {
                    Bubble::Approval(card) => {
                        self.render_approval(self.live_card(card), Some(window), cx)
                    }
                    bubble => self.render_bubble(bubble, rows.kept == Some(at), cx),
                }),
                None => column.pt(above),
            },
            Row::Footer => {
                let notice = self.render_stream_ended(cx);
                let startup = self
                    .transcript()
                    .map(|transcript| transcript.startup.clone())
                    .unwrap_or_default();
                let working = self
                    .transcript()
                    .filter(|transcript| {
                        self.shows_working() && !transcript.awaits_input() && !startup.launching()
                    })
                    .map(|transcript| self.render_working(transcript, cx));
                let launch = self.render_startup(&startup, cx);
                // The official column ends in the latest turn's spacer, an
                // empty row one gap below the last while a message anchors
                // it (`LatestTurnSpacer`, `chatBubbleParts.tsx:2343-2610`;
                // `Transcript.tsx:574-586`).
                let spacer = rows.anchored.then(|| div().flex_shrink_0());
                let shows =
                    notice.is_some() || working.is_some() || spacer.is_some() || !launch.is_empty();
                column
                    .gap(px(ROW_GAP))
                    .when(shows, |column| column.pt(above))
                    .pb(px(COLUMN_BOTTOM))
                    .children(notice)
                    .children(launch)
                    .children(working)
                    .children(spacer)
            }
        };
        let (heights, hold, frame, drawn) = (
            self.heights.clone(),
            self.hold.clone(),
            self.frame.clone(),
            key.clone(),
        );
        div()
            .id(SharedString::from(format!("transcript-entry-{key}")))
            .test_support()
            .w_full()
            .child(column)
            .on_prepaint(move |bounds, window, cx| {
                heights
                    .borrow_mut()
                    .insert(drawn.clone(), bounds.size.height);
                // The held row asks the scroll to put it back where the
                // reader had it, in this same frame, once rows above it
                // were laid out with their real heights. The keyboard
                // moving on lets go of it, so the control it reaches can
                // come into view.
                let mut held = hold.borrow_mut();
                let Some(hold) = held.as_ref().filter(|hold| hold.key == drawn) else {
                    return;
                };
                if window.focused(cx) != hold.focus {
                    held.take();
                    return;
                }
                let view = frame.get().bounds;
                if (bounds.top() - (view.top() + hold.y)).abs() > px(HOLD_SLACK) {
                    let top = bounds.top() - hold.y;
                    window.request_autoscroll(Bounds::from_corners(
                        point(bounds.left(), top),
                        point(bounds.right(), top + view.size.height),
                    ));
                }
            })
            .into_any_element()
    }

    /// The row above the first while an older page loads: a turning loader
    /// and "Loading earlier messages…", centred in the column, muted
    /// (`HistoryLoadingIndicator`, `chatBubbleParts.tsx:1982-1992`).
    fn render_loading_earlier(&self, cx: &Context<Self>) -> AnyElement {
        let muted = cx.theme().muted_foreground;
        l10n::row(cx)
            .id("transcript-loading-earlier")
            .test_support()
            .role(Role::Status)
            .aria_label(shared(t!("transcript.loading_earlier")))
            .h(px(LOADING_ROW))
            .items_center()
            .justify_center()
            .gap_2()
            .text_size(px(TEXT))
            .line_height(px(LINE))
            .text_color(muted)
            .child(crate::spinner::spinner(px(LOADING_SPINNER)).text_color(muted))
            .child(shared(t!("transcript.loading_earlier")))
            .into_any_element()
    }

    /// The header's "…" button and, while it is open, its menu under it,
    /// at its start edge (`HeaderConversationMenu.tsx:542-552`).
    fn render_actions(&self, window: &Window, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let open = self.menu.is_some();
        let rtl = l10n::is_rtl(cx);
        let theme = cx.theme();
        let (muted, muted_fg, fg) = (theme.muted, theme.muted_foreground, theme.foreground);
        let trigger = Button::new("transcript-actions")
            .custom(
                ButtonCustomVariant::new(cx)
                    .color(transparent_black())
                    .foreground(if open { fg } else { muted_fg })
                    .hover(if open {
                        transparent_black()
                    } else {
                        menu::highlight(cx)
                    })
                    .active(transparent_black()),
            )
            .size(px(ACTIONS_BUTTON))
            .rounded(px(menu::ROW_RADIUS))
            .icon(Icon::new(IconName::Ellipsis).size(px(ACTIONS_ICON)))
            .track_focus(&self.actions_focus)
            .aria_expanded(open)
            .accessibility_label(shared(t!("transcript.actions")))
            .when(!open, |this| this.tooltip(shared(t!("transcript.actions"))))
            .on_click(cx.listener(|this, _: &ClickEvent, window, cx| this.toggle_menu(window, cx)));
        div()
            .relative()
            .flex_shrink_0()
            .size(px(ACTIONS_BUTTON))
            .rounded(px(menu::ROW_RADIUS))
            .when(open, |this| this.bg(muted))
            .child(trigger)
            .when_some(self.menu, |this, highlighted| {
                this.child(
                    div()
                        .absolute()
                        .top(px(ACTIONS_BUTTON + menu::OFFSET))
                        .inset_s(px(0.), cx)
                        .size_0()
                        .child(
                            deferred(
                                anchored()
                                    .anchor(if rtl {
                                        Anchor::TopRight
                                    } else {
                                        Anchor::TopLeft
                                    })
                                    .snap_to_window_with_margin(px(4.))
                                    .child(self.render_menu(highlighted, window, cx)),
                            )
                            .with_priority(2),
                        ),
                )
            })
    }

    /// The header's menu: Open in new window, Pin, Mark as unread, a
    /// separator and Archive, as the design lists them.
    fn render_menu(
        &self,
        highlighted: Option<usize>,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let separator = 2. * menu::SEPARATOR_MARGIN + 1.;
        let mut rhythm = menu::Rhythm::default();
        let mut surface = menu::surface("transcript-menu".into(), MENU_MIN_WIDTH, cx)
            .track_focus(&self.menu_focus)
            .on_key_down(cx.listener(Self::menu_key));
        for (at, action) in self.header_actions().into_iter().enumerate() {
            if action == HeaderAction::Archive {
                rhythm.next(separator, window);
                surface = surface.child(menu::separator(
                    menu::SEPARATOR_MARGIN,
                    menu::SEPARATOR_MARGIN,
                    cx,
                ));
            }
            let height = rhythm.next(menu::ROW_HEIGHT, window);
            surface =
                surface.child(self.menu_item(at, action, highlighted == Some(at), height, cx));
        }
        surface
    }

    fn menu_item(
        &self,
        at: usize,
        action: HeaderAction,
        highlighted: bool,
        height: Pixels,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let (item, icon, label) = match action {
            HeaderAction::OpenInNewWindow => (
                "open-window",
                "app-window",
                t!("sessions.open_in_new_window"),
            ),
            HeaderAction::Pin => ("pin", "pin", t!("sessions.pin")),
            HeaderAction::MarkUnread => ("mark-unread", "mail", t!("sessions.mark_as_unread")),
            HeaderAction::Archive => ("archive", "archive", t!("sessions.archive")),
        };
        let label = shared(label);
        let enabled = action.enabled();
        let theme = cx.theme();
        let fill = menu::highlight(cx);
        l10n::row(cx)
            .id(SharedString::from(format!("transcript-menu-{item}")))
            .test_support()
            .role(Role::MenuItem)
            .aria_label(label.clone())
            .flex_shrink_0()
            .h(height)
            .items_center()
            .gap(px(menu::ICON_GAP))
            .px(px(menu::ROW_INSET))
            .rounded(px(menu::ROW_RADIUS))
            .text_size(px(menu::ROW_TEXT))
            .line_height(px(menu::ROW_LINE))
            .text_start(cx)
            .text_color(theme.popover_foreground)
            .child(
                lucide(icon)
                    .size(px(MENU_ICON))
                    .flex_shrink_0()
                    .text_color(theme.muted_foreground),
            )
            .child(label)
            .when(enabled, |this| {
                this.aria_selected(highlighted)
                    .when(highlighted, |this| this.bg(fill))
                    .on_hover(cx.listener(move |this, over: &bool, _, cx| {
                        if *over {
                            this.highlight(at, cx);
                        }
                    }))
                    .on_click(cx.listener(move |this, _, window, cx| this.pick(action, window, cx)))
            })
            .when(!enabled, |this| this.opacity(0.5))
            .a11y_disabled(!enabled)
    }

    fn render_header(&self, window: &Window, cx: &mut Context<Self>) -> impl IntoElement {
        let actions = self
            .breadcrumb_shown()
            .then(|| self.render_actions(window, cx).into_any_element());
        let crumb = self.transcript().map(|transcript| {
            if let Some(parent) = transcript.parent_session_id.clone() {
                return l10n::row(cx)
                    .min_w_0()
                    .items_center()
                    .child(self.render_child_breadcrumb(transcript, parent, cx));
            }
            let title = self
                .listed_title
                .clone()
                .or_else(|| transcript.title.clone())
                .filter(|title| !title.trim().is_empty())
                .unwrap_or_else(|| t!("sessions.untitled").to_string());
            l10n::row(cx)
                .min_w_0()
                .items_center()
                .child(breadcrumb(title, transcript.filed, actions, cx))
                .children(starting_branch(transcript.git_branch.as_deref(), cx))
        });
        let toggle = self
            .terminal_route
            .then(|| self.render_view_toggle(cx).into_any_element());
        let panel = self.transcript().map(|_| {
            let toggle: approval::view::OnClick =
                Box::new(cx.listener(|this, _: &ClickEvent, _, cx| this.toggle_agents(cx)));
            (self.agents_open, toggle)
        });
        header(crumb, toggle, panel, self.sidebar_closed, cx)
    }

    /// The right panel with its Agents tab, while it is open
    /// (`SubagentsPanel.tsx`), a third of the window wide within the
    /// official panel's span.
    fn render_agents(&self, window: &Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !self.agents_open {
            return None;
        }
        let transcript = self.transcript()?;
        let graph_root = self.graph_root();
        let root_name = if transcript.parent_session_id.is_none() {
            transcript.agent_name().map(str::to_owned)
        } else if self.delegation_root.is_some() {
            graph_root.as_ref().map(|root| root.label.clone())
        } else {
            self.parent_name.clone()
        };
        let page = cx.entity().downgrade();
        let open = move |id: &str| -> agents_view::OnClick {
            let (page, id) = (page.clone(), id.to_owned());
            Box::new(move |_, _, cx| {
                page.update(cx, |this, cx| this.open_session(&id, cx)).ok();
            })
        };
        let page = cx.entity().downgrade();
        let toggle = move |id: &str| -> agents_view::OnClick {
            let (page, id) = (page.clone(), id.to_owned());
            Box::new(move |_, _, cx| {
                cx.stop_propagation();
                page.update(cx, |this, cx| {
                    if !this.agents_collapsed.remove(&id) {
                        this.agents_collapsed.insert(id.clone());
                    }
                    cx.notify();
                })
                .ok();
            })
        };
        let viewport = window.viewport_size().width;
        let width = (viewport * PANEL_SHARE).clamp(px(PANEL_MIN), px(PANEL_MAX));
        let frame = div().flex_shrink_0().w(width).h_full();
        let frame = if viewport < px(PANEL_OVERLAY_BELOW) {
            frame
                .absolute()
                .top_0()
                .inset_e(px(0.), cx)
                .bg(cx.theme().background)
        } else {
            frame
        };
        let query = self.changes_search.read(cx).value().to_string();
        let file_name = match (self.panel_tab, &self.changes.open) {
            (Tab::Changes, Some((path, _))) => Some(path.rsplit('/').next().unwrap_or(path)),
            _ => None,
        };
        let strip = right_panel::strip(
            right_panel::Strip {
                tab: self.panel_tab,
                changed: self.changes.files.as_ref().map_or(0, Vec::len),
                file: file_name,
            },
            right_panel::StripActions {
                changes: Box::new(
                    cx.listener(|this, _: &ClickEvent, _, cx| this.show_tab(Tab::Changes, cx)),
                ),
                agents: Box::new(
                    cx.listener(|this, _: &ClickEvent, _, cx| this.show_tab(Tab::Agents, cx)),
                ),
                close: Box::new(cx.listener(|this, _: &ClickEvent, _, cx| this.toggle_agents(cx))),
            },
            cx,
        );
        let body = match self.panel_tab {
            Tab::Agents => agents_view::panel(
                agents_view::Panel {
                    tree: &self.agents,
                    viewing: &self.session_id,
                    root_name: root_name.as_deref(),
                    collapsed: &self.agents_collapsed,
                    mode: self.agents_mode,
                    root: graph_root.as_ref(),
                    view: self.graph_view,
                    measured: &self.graph_measured,
                },
                agents_view::PanelActions {
                    open: &open,
                    toggle: &toggle,
                },
                agents_view::ModeActions {
                    list: Box::new(cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.show_agents_mode(agents_view::Mode::List, cx)
                    })),
                    graph: Box::new(cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.show_agents_mode(agents_view::Mode::Graph, cx)
                    })),
                },
                agents_view::GraphActions {
                    zoom_in: Box::new(cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.zoom_graph(Some(graph::ZOOM_STEP), cx)
                    })),
                    zoom_out: Box::new(cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.zoom_graph(Some(1. / graph::ZOOM_STEP), cx)
                    })),
                    fit: Box::new(
                        cx.listener(|this, _: &ClickEvent, _, cx| this.zoom_graph(None, cx)),
                    ),
                    pan: {
                        let page = cx.entity().downgrade();
                        Box::new(move |dx, dy, _, cx| {
                            page.update(cx, |this, cx| this.pan_graph(dx, dy, cx)).ok();
                        })
                    },
                },
                cx,
            ),
            Tab::Changes => self.render_changes(&query, width < px(FOLD_BELOW), cx),
        };
        Some(
            frame
                .border_s(px(1.), cx)
                .border_color(cx.theme().border)
                .child(
                    v_flex()
                        .size_full()
                        .child(strip)
                        .child(div().w_full().flex_1().min_h_0().child(body)),
                )
                .into_any_element(),
        )
    }

    /// The Changes tab: the open file's review, or the list.
    fn render_changes(&self, query: &str, narrow: bool, cx: &mut Context<Self>) -> AnyElement {
        if let Some(place) = self.changes.place(query) {
            let (_, opened) = self
                .changes
                .open
                .as_ref()
                .expect("a place has an open file");
            let step = |path: Option<String>, cx: &mut Context<Self>| {
                path.map(|path| -> right_panel::OnClick {
                    Box::new(cx.listener(move |this, _: &ClickEvent, window, cx| {
                        this.open_change(&path, window, cx)
                    }))
                })
            };
            let actions = changes_view::FileActions {
                previous: step(place.before.clone(), cx),
                next: step(place.after.clone(), cx),
            };
            let shown = match opened {
                Opened::Loading => changes_view::Shown::Loading,
                Opened::Failed(message) => changes_view::Shown::Failed(message.clone()),
                Opened::Review(review) => changes_view::Shown::Review(review, self.diff.as_ref()),
            };
            return changes_view::file_view(
                changes_view::FileView {
                    file: place.file,
                    index: place.index,
                    count: place.count,
                    shown,
                },
                actions,
                cx,
            );
        }
        let page = cx.entity().downgrade();
        let open = move |path: &str| -> right_panel::OnClick {
            let (page, path) = (page.clone(), path.to_owned());
            Box::new(move |_, window, cx| {
                page.update(cx, |this, cx| this.open_change(&path, window, cx))
                    .ok();
            })
        };
        let toggle_group = {
            let page = cx.entity().downgrade();
            move |root: &str| -> right_panel::OnClick {
                let (page, root) = (page.clone(), root.to_owned());
                Box::new(move |_, _, cx| {
                    page.update(cx, |this, cx| {
                        if !this.changes.collapsed.remove(&root) {
                            this.changes.collapsed.insert(root.clone());
                        }
                        cx.notify();
                    })
                    .ok();
                })
            }
        };
        changes_view::list(
            changes_view::List {
                files: self.changes.files.as_deref(),
                load: &self.changes.load,
                git: self.changes.git,
                query,
                show_hidden: self.changes.show_hidden,
                visible: self.changes.visible(query),
                hidden: self.changes.hidden(query),
                sort: self.changes.sort,
                search: &self.changes_search,
                collapsed: &self.changes.collapsed,
                compare: changes_view::Compare {
                    support: self.changes.support.unwrap_or_default(),
                    scope: &self.changes.scope,
                    section: self.changes.section,
                    commits: &self.changes.commits,
                    reference: self
                        .changes
                        .listing
                        .as_ref()
                        .map(|listing| listing.base.reference.as_str())
                        .filter(|reference| !reference.is_empty())
                        .or(self.changes.reference.as_deref())
                        .or(match &self.changes.commits {
                            changes::CommitsLoad::Listed(commits) => {
                                Some(commits.base.reference.as_str())
                            }
                            _ => None,
                        })
                        .filter(|reference| !reference.is_empty()),
                    narrow,
                    now: std::time::SystemTime::now()
                        .duration_since(std::time::UNIX_EPOCH)
                        .map_or(0, |since| since.as_secs() as i64),
                },
            },
            changes_view::ListActions {
                open: &open,
                toggle_group: &toggle_group,
                refresh: Box::new(cx.listener(|this, _: &ClickEvent, window, cx| {
                    this.read_changes(window, cx);
                    cx.notify();
                })),
                retry: Box::new(cx.listener(|this, _: &ClickEvent, window, cx| {
                    if this.changes.files.is_none() {
                        this.changes.load = changes::ListLoad::Loading;
                    }
                    this.read_changes(window, cx);
                    cx.notify();
                })),
                hidden: Box::new(cx.listener(|this, _: &ClickEvent, _, cx| {
                    this.changes.show_hidden = !this.changes.show_hidden;
                    cx.notify();
                })),
                show: Box::new(cx.listener(|this, _: &ClickEvent, _, cx| {
                    this.changes.show_hidden = true;
                    cx.notify();
                })),
                sort: {
                    let page = cx.entity().downgrade();
                    Rc::new(move |sort, _, cx| {
                        page.update(cx, |this, cx| {
                            this.changes.sort = sort;
                            cx.notify();
                        })
                        .ok();
                    })
                },
                compare: changes_view::CompareActions {
                    choose: {
                        let page = cx.entity().downgrade();
                        Rc::new(move |scope, window, cx| {
                            page.update(cx, |this, cx| this.compare(scope, window, cx))
                                .ok();
                        })
                    },
                    section: {
                        let page = cx.entity().downgrade();
                        Rc::new(move |section, window, cx| {
                            page.update(cx, |this, cx| this.show_section(section, window, cx))
                                .ok();
                        })
                    },
                    retry_commits: Box::new(cx.listener(|this, _: &ClickEvent, window, cx| {
                        this.changes.commits = changes::CommitsLoad::Idle;
                        this.read_commits(window, cx);
                        cx.notify();
                    })),
                },
            },
            cx,
        )
    }

    /// A sub-agent's breadcrumb: the folder, the session that delegated to
    /// it as a link back, then a bot and the sub-agent's name in bold
    /// (`ConversationBreadcrumb.tsx:105-178`). A sub-agent is not renamed
    /// here, so its title has no menu.
    fn render_child_breadcrumb(
        &self,
        transcript: &Transcript,
        parent: String,
        cx: &Context<Self>,
    ) -> impl IntoElement + use<> {
        let theme = cx.theme();
        let muted = theme.muted_foreground;
        let parent_title = self
            .parent_title
            .clone()
            .filter(|title| !title.trim().is_empty())
            .unwrap_or_else(|| t!("sessions.untitled").to_string());
        let name = transcript
            .sub_agent_name
            .as_deref()
            .map(str::trim)
            .filter(|name| !name.is_empty())
            .map(str::to_owned)
            .or_else(|| transcript.agent_name().map(str::to_owned))
            .unwrap_or_else(|| t!("sub_agents.sub_agent").to_string());
        let (folder, folder_label) = if transcript.filed {
            (Icon::new(IconName::Folder), t!("transcript.move_session"))
        } else {
            (lucide("folder-plus"), t!("transcript.add_to_project"))
        };
        let slash = || {
            div()
                .flex_shrink_0()
                .text_color(muted.opacity(0.4))
                .child("/")
        };
        let foreground = theme.foreground;
        l10n::row(cx)
            .id("transcript-breadcrumb")
            .test_support()
            .role(Role::Navigation)
            .min_w_0()
            .items_center()
            .gap(px(6.))
            .text_size(px(TEXT))
            .child(
                Button::new("transcript-folder")
                    .ghost()
                    .small()
                    .icon(folder.size(px(16.)))
                    .text_color(muted)
                    .tooltip(shared(folder_label))
                    .disabled(true),
            )
            .child(slash())
            .child(
                div()
                    .id("transcript-parent-link")
                    .test_support()
                    .role(Role::Link)
                    .aria_label(shared(t!("sub_agents.back_to_parent")))
                    .min_w_0()
                    .truncate()
                    .cursor_pointer()
                    .text_color(muted)
                    .hover(move |link| link.text_color(foreground).underline())
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.open_session(&parent, cx)
                    }))
                    .child(parent_title),
            )
            .child(slash())
            .child(
                l10n::row(cx)
                    .min_w_0()
                    .items_center()
                    .gap(px(6.))
                    .child(
                        Icon::new(IconName::Bot)
                            .size(px(16.))
                            .text_color(muted)
                            .flex_shrink_0(),
                    )
                    .child(
                        div()
                            .id("transcript-title")
                            .test_support()
                            .role(Role::Heading)
                            .aria_label(shared(name.clone()))
                            .min_w_0()
                            .truncate()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(theme.foreground)
                            .child(name),
                    ),
            )
    }

    /// The Chat/Terminal switch (`ViewModeToggle.tsx:32-158`): two
    /// segments in a trough, the pressed one raised.
    fn render_view_toggle(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let theme = cx.theme();
        let colors = AppColors::of(cx);
        let terminal = self.terminal.is_some();
        let (foreground, muted) = (theme.foreground, theme.muted_foreground);
        let segment = |id: &'static str, icon: Icon, label: String, pressed: bool| {
            Button::new(id)
                .ghost()
                .small()
                .w(px(36.))
                .h(px(24.))
                .rounded(px(6.))
                .border_1()
                .icon(icon.size(px(16.)))
                .tooltip(shared(label))
                .toggled(pressed)
                .when(pressed, |button| {
                    button
                        .bg(colors.segmented_active)
                        .border_color(colors.segmented_active_border)
                        .text_color(foreground)
                        .shadow(vec![BoxShadow {
                            color: colors.segmented_active_shadow,
                            offset: point(px(0.), px(1.)),
                            blur_radius: px(2.),
                            spread_radius: px(0.),
                            inset: false,
                        }])
                })
                .when(!pressed, |button| {
                    button.border_color(transparent_black()).text_color(muted)
                })
        };
        l10n::row(cx)
            .id("transcript-view-toggle")
            .test_support()
            .role(Role::Group)
            .aria_label(shared(t!("transcript.view_toggle")))
            .flex_shrink_0()
            .h(px(24.))
            .w(px(74.))
            .gap(px(2.))
            .rounded(px(6.))
            .bg(colors.segmented_trough)
            .child(
                segment(
                    "transcript-view-chat",
                    lucide("messages-square"),
                    t!("transcript.chat_view").to_string(),
                    !terminal,
                )
                .on_click(cx.listener(|this, _, window, cx| this.show_chat(window, cx))),
            )
            .child(
                segment(
                    "transcript-view-terminal",
                    lucide("terminal"),
                    t!("transcript.terminal_view").to_string(),
                    terminal,
                )
                .on_click(cx.listener(|this, _, window, cx| this.show_terminal(window, cx))),
            )
    }

    /// Shows the Terminal view and attaches to the agent terminal. Only a
    /// terminal-first session has one.
    pub fn show_terminal(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.terminal.is_some() || !self.terminal_route {
            return;
        }
        let Some(transcript) = self.transcript() else {
            return;
        };
        let mode = if transcript.permission_level.is_none_or(|level| level >= 4) {
            AttachMode::Write
        } else {
            AttachMode::Read
        };
        let runner_online = transcript.runner_online;
        let source = self.source.clone();
        let id = self.session_id.clone();
        let pane = cx.new(|cx| TerminalPane::new(source, id, mode, runner_online, window, cx));
        self.terminal = Some(pane);
        self.menu = None;
        cx.notify();
    }

    /// Shows Chat again: the terminal detaches, and the agent runs on.
    pub fn show_chat(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.terminal.take().is_some() {
            self.composer
                .update(cx, |composer, cx| composer.focus(window, cx));
            cx.notify();
        }
    }

    /// The Terminal view, while it shows.
    pub fn terminal_pane(&self) -> Option<&Entity<TerminalPane>> {
        self.terminal.as_ref()
    }

    fn toggle_view(&mut self, _: &ToggleView, window: &mut Window, cx: &mut Context<Self>) {
        if self.terminal.is_some() {
            self.show_chat(window, cx);
        } else {
            self.show_terminal(window, cx);
        }
    }
}

/// The Working row under the last row: Otto and the rotating `label`,
/// announced as `announced`.
pub(super) fn working_row(label: String, announced: String, cx: &App) -> AnyElement {
    l10n::row(cx)
        .id("transcript-working")
        .test_support()
        .role(Role::Status)
        .aria_label(shared(announced))
        .items_center()
        .gap(px(6.))
        .py(px(2.))
        .child(img(assets::MASCOT).size(px(WORKING_MASCOT)).flex_shrink_0())
        .child(
            div()
                .id("transcript-working-label")
                .test_support()
                .aria_label(shared(label.clone()))
                .text_size(px(SMALL))
                .line_height(px(SMALL_LINE))
                .text_color(cx.theme().muted_foreground)
                .child(shared(label)),
        )
        .into_any_element()
}

/// The working label for rotation step `tick`.
pub(super) fn working_label(tick: u64) -> String {
    let label = WORKING_LABELS[(tick % WORKING_LABELS.len() as u64) as usize];
    t!(format!("transcript.working_labels.{label}")).to_string()
}

/// The header's start: the project button (greyed out until its spec), a
/// slash, the session's `title`, then its `actions` button.
/// The space on each side of the transcript's column in a pane `pane`
/// wide.
pub(super) fn column_gutter(pane: Pixels, window: &Window) -> Pixels {
    if window.viewport_size().width < px(NARROW_WINDOW) {
        return px(16.);
    }
    ((px(COLUMN_WIDTH + 56.) - pane) / 2.).clamp(px(0.), px(28.))
}

/// The branch the session was created on, after the title, as the server
/// recorded it; nothing at all when it recorded none. The live checkout
/// never stands in for it. The official header shows no branch (spec #29).
fn starting_branch(branch: Option<&str>, cx: &App) -> Option<impl IntoElement + use<>> {
    let branch = branch.filter(|branch| !branch.is_empty())?;
    let muted = cx.theme().muted_foreground;
    Some(
        l10n::row(cx)
            .id("transcript-branch")
            .test_support()
            .role(Role::Label)
            .aria_label(shared(t!("sessions.branch", branch = branch)))
            .min_w_0()
            .items_center()
            .gap(px(4.))
            .ms(px(2.), cx)
            .text_size(px(BRANCH_TEXT))
            .text_color(muted)
            .child(lucide("git-branch").size(px(BRANCH_ICON)).flex_shrink_0())
            .child(div().min_w_0().truncate().child(branch.to_owned())),
    )
}

pub(super) fn breadcrumb(
    title: String,
    filed: bool,
    actions: Option<AnyElement>,
    cx: &App,
) -> impl IntoElement + use<> {
    let theme = cx.theme();
    let muted = theme.muted_foreground;
    let (folder, folder_label) = if filed {
        (Icon::new(IconName::Folder), t!("transcript.move_session"))
    } else {
        (lucide("folder-plus"), t!("transcript.add_to_project"))
    };
    l10n::row(cx)
        .id("transcript-breadcrumb")
        .test_support()
        .role(Role::Navigation)
        .min_w_0()
        .gap(px(6.))
        .text_size(px(TEXT))
        .child(
            Button::new("transcript-folder")
                .ghost()
                .small()
                .icon(folder.size(px(16.)))
                .text_color(muted)
                .tooltip(shared(folder_label))
                .disabled(true),
        )
        .child(
            div()
                .flex_shrink_0()
                .text_color(muted.opacity(0.4))
                .child("/"),
        )
        .child(
            div()
                .id("transcript-title")
                .test_support()
                .role(Role::Heading)
                .aria_label(shared(title.clone()))
                .min_w_0()
                .truncate()
                .text_color(theme.foreground)
                .child(title),
        )
        .children(actions)
}

/// The switch as a session still being created draws it: greyed out,
/// Chat pressed (`ChatHeader.tsx:289-319`).
pub(super) fn disabled_view_toggle(cx: &App) -> AnyElement {
    let colors = AppColors::of(cx);
    let muted = cx.theme().muted_foreground;
    let segment = |id: &'static str, icon: Icon, label: String| {
        Button::new(id)
            .ghost()
            .small()
            .w(px(36.))
            .icon(icon.size(px(16.)))
            .text_color(muted)
            .tooltip(shared(label))
            .disabled(true)
    };
    l10n::row(cx)
        .id("transcript-view-toggle")
        .test_support()
        .role(Role::Group)
        .aria_label(shared(t!("transcript.view_toggle")))
        .flex_shrink_0()
        .h(px(24.))
        .w(px(74.))
        .gap(px(2.))
        .rounded(px(6.))
        .bg(colors.segmented_trough)
        .child(segment(
            "transcript-view-chat",
            lucide("messages-square"),
            t!("transcript.chat_view").to_string(),
        ))
        .child(segment(
            "transcript-view-terminal",
            lucide("terminal"),
            t!("transcript.terminal_view").to_string(),
        ))
        .a11y_disabled(true)
        .into_any_element()
}

/// The session header over the transcript: the glass, then `breadcrumb`
/// at the start and the agent, view toggle (`toggle`) and panel buttons at
/// the end (`ChatHeader.tsx`). The buttons are greyed out until their specs.
pub(super) fn header(
    breadcrumb: Option<impl IntoElement>,
    toggle: Option<AnyElement>,
    panel: Option<(bool, approval::view::OnClick)>,
    sidebar_closed: bool,
    cx: &App,
) -> Div {
    let theme = cx.theme();
    let colors = AppColors::of(cx);
    let muted = theme.muted_foreground;
    let icon_button = |id: &'static str, icon: Icon, size: f32, label: String| {
        Button::new(id)
            .ghost()
            .small()
            .icon(icon.size(px(size)))
            .text_color(muted)
            .tooltip(shared(label))
            .disabled(true)
    };
    div()
        .absolute()
        .top_0()
        .left_0()
        .w_full()
        .child(
            div()
                .absolute()
                .top_0()
                .left_0()
                .w_full()
                .h(px(GLASS_SOLID))
                .bg(linear_gradient(
                    if l10n::is_rtl(cx) { 225. } else { 135. },
                    linear_color_stop(colors.header_glass, 0.),
                    linear_color_stop(colors.header_glass_end, 0.6),
                )),
        )
        .child(
            div()
                .absolute()
                .top(px(GLASS_SOLID))
                .left_0()
                .w_full()
                .h(px(GLASS_FADE))
                .bg(linear_gradient(
                    180.,
                    linear_color_stop(colors.header_glass_end, 0.),
                    linear_color_stop(colors.header_glass_end.opacity(0.), 1.),
                )),
        )
        .child(
            l10n::row(cx)
                .id("transcript-header")
                .test_support()
                .relative()
                .h(px(HEADER))
                .ps(px(if sidebar_closed { OPENER_ROOM } else { 16. }), cx)
                .pe(px(16.), cx)
                .items_center()
                .justify_between()
                .child(div().min_w_0().children(breadcrumb))
                .child(
                    l10n::row(cx)
                        .flex_shrink_0()
                        .items_center()
                        .gap_2()
                        .child(icon_button(
                            "transcript-agent-info",
                            Icon::new(IconName::Info),
                            16.,
                            t!("transcript.agent_info").to_string(),
                        ))
                        .children(toggle)
                        .child(match panel {
                            Some((open, toggle)) => {
                                let label = if open {
                                    t!("transcript.collapse_panel")
                                } else {
                                    t!("transcript.expand_panel")
                                };
                                Button::new("transcript-side-panel")
                                    .ghost()
                                    .small()
                                    .selected(open)
                                    .icon(Icon::new(IconName::PanelRight).size(px(16.)))
                                    .text_color(muted)
                                    .tooltip(shared(label.clone()))
                                    .accessibility_label(shared(label))
                                    .on_click(toggle)
                            }
                            None => icon_button(
                                "transcript-side-panel",
                                Icon::new(IconName::PanelRight),
                                16.,
                                t!("transcript.expand_panel").to_string(),
                            ),
                        }),
                ),
        )
}

impl TranscriptPage {
    /// Opens `sent` at full size over the window (`useLightbox().open`).
    fn open_image(
        &mut self,
        sent: Sent,
        label: SharedString,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let lightbox = cx.new(|cx| Lightbox::new(sent, label, cx));
        let focus = lightbox.read(cx).focus_handle();
        window.focus(&focus, cx);
        let closed = cx.subscribe_in(
            &lightbox,
            window,
            |this, _, event, window, cx| match event {
                LightboxEvent::Closed => {
                    this.lightbox = None;
                    this.scroll_focus.focus(window, cx);
                    cx.notify();
                }
            },
        );
        self.lightbox = Some((lightbox, closed));
        cx.notify();
    }

    /// The zoom of the image open at full size, if one is.
    pub fn open_image_zoom(&self, cx: &App) -> Option<f32> {
        self.lightbox
            .as_ref()
            .map(|(lightbox, _)| lightbox.read(cx).zoom())
    }
}

impl Render for TranscriptPage {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        work::add(|work| work.renders += 1);
        let background: Hsla = cx.theme().background;
        let failed_sends = !self.composer.read(cx).failures().is_empty();
        let drawn = !self.rows.bubbles.is_empty();
        let shows_rows = |t: &Transcript| {
            drawn
                || t.is_working()
                || failed_sends
                || t.older_page().is_some()
                || t.startup != Startup::default()
        };
        let terminal = self.terminal.clone();
        let body = match &self.state {
            _ if terminal.is_some() => div()
                .size_full()
                .pt(px(HEADER))
                .children(terminal)
                .into_any_element(),
            State::Loading => self.render_loading(cx),
            State::Failed(error) => self.render_failed(error, cx),
            State::Loaded(transcript) if !shows_rows(transcript) => self.render_empty(cx),
            State::Loaded(_) => self.render_rows(window, cx),
        };
        let chat = self.terminal.is_none();
        let fades = chat && self.transcript().is_some_and(shows_rows);
        let composer = self
            .transcript()
            .filter(|_| chat)
            .map(|_| self.composer.clone());
        let drops = composer.is_some();
        let asks = chat
            && self
                .transcript()
                .is_some_and(|transcript| transcript.approvals().keyboard_question().is_some());
        let panel = self.render_agents(window, cx);
        let page = v_flex()
            .id("transcript")
            .test_support()
            .when(asks, |page| page.key_context(QUESTION_CONTEXT))
            .on_action(cx.listener(Self::question_enter))
            .on_action(cx.listener(Self::question_escape))
            .on_action(cx.listener(Self::question_digit))
            .on_action(cx.listener(Self::toggle_view))
            .group(DROP_GROUP)
            .relative()
            .flex_1()
            .min_w_0()
            .h_full()
            .child(self.render_body(body, fades, background, window, cx))
            .children(composer)
            .when(drops, |page| {
                page.on_drop(cx.listener(|this, paths: &ExternalPaths, _, cx| {
                    let paths = paths.paths().to_vec();
                    this.composer
                        .update(cx, |composer, cx| composer.add_paths(paths, cx));
                }))
                .child(drop_overlay(cx))
            })
            .when(self.menu.is_some(), |this| {
                this.child(menu::backdrop(
                    "transcript-menu-backdrop",
                    window,
                    cx.listener(|this, _, window, cx| this.close_menu(window, cx)),
                ))
            });
        let lightbox = self.lightbox.as_ref().map(|(lightbox, _)| lightbox.clone());
        l10n::row(cx)
            .relative()
            .size_full()
            .child(page)
            .children(panel)
            .children(lightbox)
    }
}

/// Where a key meant for a question prompt was pressed: in the card (its
/// own-answer box, a button, or anywhere else), in the composer, on the
/// transcript itself, or on another control outside the card.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum KeyPlace {
    InsideText,
    InsideButton,
    Inside,
    Composer { draft: bool },
    Page,
    Elsewhere,
}

impl KeyPlace {
    /// A button keeps Enter to press itself, and the composer keeps it
    /// for its draft (`AskUserQuestionForm.tsx:399-407`).
    fn takes_enter(self) -> bool {
        matches!(
            self,
            Self::InsideText | Self::Inside | Self::Composer { draft: false } | Self::Page
        )
    }

    /// Outside the card, Esc cancels only from the transcript or an empty
    /// composer (`AskUserQuestionForm.tsx:428-439`).
    fn takes_escape(self) -> bool {
        !matches!(self, Self::Composer { draft: true } | Self::Elsewhere)
    }

    /// Digits belong to a text box, and outside the card to the control
    /// that has the focus (`AskUserQuestionForm.tsx:441-448`).
    fn takes_digits(self) -> bool {
        matches!(self, Self::Inside | Self::InsideButton | Self::Page)
    }
}

/// The box a question's own answer is typed in, and what keeps its text
/// in the form.
struct OwnAnswer {
    input: Entity<TextareaState>,
    _subscription: gpui_kit::Subscription,
}

/// The right panel's width: its share of the window, between the narrowest
/// the transcript leaves it and the official panel's width at 1440 px.
const PANEL_SHARE: f32 = 0.36;
const PANEL_MIN: f32 = 260.;
const PANEL_MAX: f32 = 518.;
const PANEL_OVERLAY_BELOW: f32 = 1024.;

/// The hover group the drop cue shows for: the whole conversation pane.
const DROP_GROUP: &str = "transcript-drop";

/// The cue while files are dragged over the pane: a veil, a dashed ring 12 px
/// in from its edges and "Drop files here" in a pill (`FileDropOverlay`,
/// `FileDropOverlay.tsx:6-25`; the pane is the drop target, `ChatPage.tsx:4119`).
/// GPUI draws no backdrop blur, so the veil is not blurred (DESIGN.md "GPUI
/// mapping", `backdrop-filter` row).
fn drop_overlay(cx: &App) -> impl IntoElement + use<> {
    let theme = cx.theme();
    let colors = AppColors::of(cx);
    div()
        .absolute()
        .inset_0()
        .invisible()
        .group_drag_over::<ExternalPaths>(DROP_GROUP, |style| style.visible())
        .flex()
        .items_center()
        .justify_center()
        .bg(colors.drop_veil)
        .child(
            div()
                .absolute()
                .inset(px(12.))
                .rounded(px(14.4))
                .border_2()
                .border_dashed()
                .border_color(theme.ring),
        )
        .child(
            div()
                .rounded_full()
                .border_1()
                .border_color(theme.border)
                .bg(colors.drop_label)
                .px(px(16.))
                .py(px(8.))
                .text_size(px(14.))
                .line_height(px(21.))
                .font_weight(FontWeight::MEDIUM)
                .text_color(theme.ring)
                .shadow(vec![BoxShadow {
                    color: colors.drop_label_shadow,
                    offset: point(px(0.), px(6.)),
                    blur_radius: px(20.),
                    spread_radius: px(-8.),
                    inset: false,
                }])
                .child(shared(t!("composer.drop_files"))),
        )
}

impl TranscriptPage {
    /// The rows or state, under the header's glass and above the
    /// transcript's fade into the composer.
    fn render_body(
        &self,
        body: AnyElement,
        fades: bool,
        background: Hsla,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        div()
            .relative()
            .flex_1()
            .min_h_0()
            .w_full()
            .child(body)
            .when(fades, |page| {
                page.child(
                    div()
                        .absolute()
                        .bottom_0()
                        .left_0()
                        .w_full()
                        .h(px(BOTTOM_FADE))
                        .bg(linear_gradient(
                            180.,
                            linear_color_stop(background.opacity(0.), 0.),
                            linear_color_stop(background, 1.),
                        )),
                )
            })
            .child(self.render_header(window, cx))
    }
}

impl TranscriptPage {
    /// A row; `kept` shows its message actions without a pointer over it.
    fn render_bubble(&self, bubble: &Bubble, kept: bool, cx: &Context<Self>) -> AnyElement {
        match bubble {
            Bubble::User {
                id,
                text,
                attachments,
                created_at,
            } => render_user(self, id, text, attachments, *created_at, cx),
            Bubble::System {
                id,
                kind,
                label,
                has_body,
            } => render_system(id, *kind, label, *has_body, cx),
            Bubble::Assistant(assistant) => {
                self.render_assistant(&bubble.key(), assistant, kept, cx)
            }
            Bubble::Error { id, notice } => self
                .render_pill(
                    &Pill::Item(id.clone()),
                    &PillText {
                        headline: notice.headline.clone(),
                        message: notice.message.clone(),
                        neutral: notice.neutral,
                    },
                    cx,
                )
                .unwrap_or_else(|| div().into_any_element()),
            Bubble::Approval(card) => self.render_approval(card, None, cx),
        }
    }

    /// An approval card, pending or answered, standing alone in the
    /// transcript.
    fn render_approval(
        &self,
        card: &Approval,
        window: Option<&Window>,
        cx: &Context<Self>,
    ) -> AnyElement {
        let id = card.id().to_owned();
        let choose = |verdict| -> approval::view::OnClick {
            let id = id.clone();
            Box::new(cx.listener(move |this, _: &ClickEvent, window, cx| {
                this.choose(&id, verdict, window, cx)
            }))
        };
        let page = cx.entity().downgrade();
        let acted = id.clone();
        let act: approval::view::OnAct = Rc::new(move |act, window, cx| {
            page.update(cx, |this, cx| this.act(&acted, act, window, cx))
                .ok();
        });
        let own_answer = card
            .form()
            .and_then(|form| self.own_answers.get(&(id.clone(), form.step())))
            .map(|own| &own.input);
        let focus = self.question_focus.get(&id).map(|handles| Focus {
            handles,
            focused_row: window
                .and_then(|window| handles.rows.iter().position(|row| row.is_focused(window))),
        });
        approval::view::render(
            card,
            choose,
            act,
            own_answer,
            focus,
            self.open_requester(card, cx),
            cx,
        )
    }

    /// What a click on a mirrored card's sub-agent link does: opens the
    /// sub-agent that asked (`approval.open_subagent`, `ApprovalCard.tsx:262-280`).
    fn open_requester(
        &self,
        card: &Approval,
        cx: &Context<Self>,
    ) -> Option<approval::view::OnClick> {
        let requester = card.requester()?.to_owned();
        Some(Box::new(cx.listener(move |this, _: &ClickEvent, _, cx| {
            this.open_session(&requester, cx)
        })))
    }

    fn render_assistant(
        &self,
        key: &str,
        bubble: &AssistantBubble,
        kept: bool,
        cx: &Context<Self>,
    ) -> AnyElement {
        let parts = bubble.parts();
        // A reply that holds a table spans the column, its prose kept to
        // the prose width (`spansFullColumn`, `chatBubbleParts.tsx:1711`).
        let wide = parts.iter().any(holds_table);
        // A turn that ends in an answered approval spans the column for
        // the card, its other parts kept to the prose width.
        let has_card = parts.iter().any(|part| matches!(part, Part::Approval(_)));
        // Otherwise its text hangs its last space past the prose width
        // (see `markdown::hanging_space`): the turn keeps that room inside
        // the column, so a narrow column never cuts a line's end.
        let hang = markdown::hanging_space(cx);
        l10n::align_start(v_flex(), cx)
            .id(SharedString::from(format!("transcript-turn-{key}")))
            .group(actions::group(key))
            .w_full()
            .map(|turn| {
                if wide || has_card {
                    turn.max_w(px(COLUMN_WIDTH))
                } else {
                    turn.max_w(px(PROSE_WIDTH) + hang).pe(hang, cx)
                }
            })
            .gap_2()
            .child(
                l10n::align_start(v_flex(), cx)
                    .w_full()
                    .gap(px(6.))
                    .children(parts.iter().map(|part| {
                        match part {
                            Part::Approval(card) => approval::view::render_answered(
                                card,
                                self.open_requester(card, cx),
                                cx,
                            ),
                            part if has_card && !wide => l10n::align_start(v_flex(), cx)
                                .w_full()
                                .max_w(px(PROSE_WIDTH) + hang)
                                .pe(hang, cx)
                                .child(render_part(self, part, wide, cx))
                                .into_any_element(),
                            part => render_part(self, part, wide, cx),
                        }
                    }))
                    .when(bubble.is_interrupted(), |column| {
                        column.child(render_interrupted(key, cx))
                    }),
            )
            .when(bubble.has_actions(), |row| {
                row.child(MessageActions::new(
                    key,
                    actions::Author::Assistant,
                    bubble.copy_text(),
                    bubble.created_at(),
                    kept,
                ))
            })
            .into_any_element()
    }
}

/// What an error pill shows: its element id, from which its controls take
/// theirs, its headline and message, and what the viewer did with it.
struct PillView {
    id: SharedString,
    headline: SharedString,
    message: SharedString,
    /// Whether it reads in the muted tone rather than the danger one.
    neutral: bool,
    open: bool,
    copied: bool,
}

/// The official error pill (`ErrorBanner`, `StatusBlocks.tsx:503-581`,
/// `:724-790`): a dashed rule behind a pill with a disclosure, the headline
/// and a dismiss button; unfolded, its message under "Message" with a copy
/// button.
fn error_pill(
    pill: PillView,
    on_toggle: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    on_dismiss: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    on_copy: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    on_retry: Option<impl Fn(&ClickEvent, &mut Window, &mut App) + 'static>,
    cx: &App,
) -> AnyElement {
    let theme = cx.theme();
    let tone = if pill.neutral {
        theme.muted_foreground
    } else {
        theme.danger
    };
    let muted = theme.muted_foreground;
    let rule = tone.opacity(0.32);
    let fill = theme.background.blend(tone.opacity(0.04));
    let base = pill.id.clone();
    let child_id = |suffix: &str| SharedString::from(format!("{base}-{suffix}"));
    let PillView {
        id,
        headline,
        message,
        open,
        copied,
        ..
    } = pill;
    let disclosure = if open {
        IconName::ChevronDown
    } else {
        l10n::forward_icon(cx)
    };
    let header = l10n::row(cx)
        .w_full()
        .min_w_0()
        .items_start()
        .gap(px(4.))
        .child(
            Button::new(child_id("toggle"))
                .custom(ButtonCustomVariant::new(cx))
                .accessibility_label(headline.clone())
                .aria_expanded(open)
                .flex_1()
                .min_w_0()
                .h_auto()
                .p_0()
                .rounded(px(8.))
                .justify_start()
                .items_start()
                .cursor_pointer()
                .on_click(on_toggle)
                .child(
                    l10n::row(cx)
                        .flex_1()
                        .min_w_0()
                        .items_start()
                        .child(
                            div()
                                .mt(px(4.))
                                .me(px(4.), cx)
                                .size(px(18.))
                                .flex_shrink_0()
                                .flex()
                                .items_center()
                                .justify_center()
                                .child(Icon::new(disclosure).size(px(16.)).text_color(muted)),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .me(px(4.), cx)
                                .truncate()
                                .text_size(px(TEXT))
                                .line_height(px(NOTICE_LINE))
                                .text_color(tone)
                                .child(headline.clone()),
                        ),
                ),
        )
        .children(on_retry.map(|on_retry| {
            Button::new(child_id("retry"))
                .ghost()
                .xsmall()
                .label(shared(t!("composer.retry")))
                .text_color(tone)
                .on_click(on_retry)
        }))
        .child(
            Button::new(child_id("dismiss"))
                .ghost()
                .small()
                .icon(lucide("x"))
                .text_color(muted)
                .accessibility_label(shared(t!("transcript.dismiss_error")))
                .on_click(on_dismiss),
        );
    let body = open.then(|| {
        v_flex()
            .mt(px(12.))
            .min_w_0()
            .child(
                l10n::row(cx)
                    .mx(px(4.))
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .child(
                        div()
                            .text_size(px(TEXT))
                            .line_height(px(16.))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(muted)
                            .child(shared(t!("transcript.notice_message"))),
                    )
                    .child(
                        Button::new(child_id("copy"))
                            .ghost()
                            .small()
                            .icon(Icon::new(if copied {
                                IconName::Check
                            } else {
                                IconName::Copy
                            }))
                            .text_color(muted)
                            .accessibility_label(shared(if copied {
                                t!("transcript.error_copied")
                            } else {
                                t!("transcript.copy_error")
                            }))
                            .on_click(on_copy),
                    ),
            )
            .child(
                div()
                    .id(child_id("message"))
                    .test_support()
                    .role(Role::Label)
                    .aria_label(message.clone())
                    .mx(px(4.))
                    .mt(px(4.))
                    .min_w_0()
                    .font_family(theme.mono_font_family.clone())
                    .text_size(px(TEXT))
                    .line_height(px(NOTICE_LINE))
                    .text_color(theme.foreground)
                    .child(message),
            )
    });
    div()
        .relative()
        .w_full()
        .flex()
        .flex_col()
        .items_center()
        .px_4()
        .child(
            l10n::row(cx)
                .absolute()
                .top(px(NOTICE_PADDING + NOTICE_LINE / 2.))
                .left_0()
                .w_full()
                .h(px(1.))
                .overflow_hidden()
                .gap(px(NOTICE_DASH_GAP))
                .children(
                    (0..NOTICE_DASHES)
                        .map(|_| div().flex_shrink_0().w(px(NOTICE_DASH)).h(px(1.)).bg(rule)),
                ),
        )
        .child(
            v_flex()
                .id(id)
                .test_support()
                .role(Role::Status)
                .aria_label(headline)
                .w(px(NOTICE_WIDTH))
                .max_w_full()
                .p(px(NOTICE_PADDING))
                .rounded(px(NOTICE_RADIUS))
                .border_1()
                .border_color(rule)
                .bg(fill)
                .text_color(theme.foreground)
                .child(header)
                .children(body),
        )
        .into_any_element()
}

/// The viewer's message: a bubble at the end edge
/// (`components/ai-elements/message.tsx:76-95`), its images above it and
/// its files as chips inside it, above the text (`chatBubbleParts.tsx:1342-1460`).
fn render_user(
    page: &TranscriptPage,
    id: &str,
    text: &str,
    attachments: &[Attachment],
    created_at: Option<f64>,
    cx: &Context<TranscriptPage>,
) -> AnyElement {
    let theme = cx.theme();
    let large = page.tools.text(id, text);
    let images: Vec<_> = attachments
        .iter()
        .enumerate()
        .filter(|(_, attachment)| attachment.image)
        .map(|(at, attachment)| render_sent_image(page, id, at, attachment, cx))
        .collect();
    let chips: Vec<_> = attachments
        .iter()
        .enumerate()
        .filter(|(_, attachment)| !attachment.image)
        .map(|(at, attachment)| render_file_chip(id, at, attachment, cx))
        .collect();
    let bubble = (!text.is_empty() || !chips.is_empty()).then(|| {
        div()
            .id(SharedString::from(format!("transcript-row-{id}")))
            .test_support()
            .role(Role::ListItem)
            .aria_label(large.text.clone())
            .m(px(-1.))
            .rounded(px(15.4))
            .border_1()
            .border_color(theme.border.opacity(0.6))
            .child(
                v_flex()
                    .gap_2()
                    .px_3()
                    .py_2()
                    .rounded(px(14.4))
                    .bg(theme.muted)
                    .text_size(px(TEXT))
                    .line_height(px(LINE))
                    .text_color(theme.foreground)
                    .text_start(cx)
                    .when(!chips.is_empty(), |this| {
                        this.child(l10n::row(cx).flex_wrap().gap(px(6.)).children(chips))
                    })
                    .when(!text.is_empty(), |this| {
                        this.child(render_prompt(page, id, &large, cx))
                    }),
            )
    });
    l10n::row(cx)
        .group(actions::group(id))
        .w_full()
        .justify_end()
        .child(
            v_flex()
                .max_w(px(USER_BUBBLE_WIDTH))
                .min_w_0()
                .when(!images.is_empty(), |this| {
                    this.child(
                        l10n::row(cx)
                            .id(SharedString::from(format!("transcript-images-{id}")))
                            .test_support()
                            .max_w_full()
                            .when(bubble.is_some(), |this| this.mb(px(6.)))
                            .flex_wrap()
                            .justify_end()
                            .gap(px(6.))
                            .children(images),
                    )
                })
                .children(bubble)
                .child(
                    l10n::row(cx)
                        .pt_1()
                        .justify_end()
                        .child(MessageActions::new(
                            id,
                            actions::Author::User,
                            (!text.is_empty()).then(|| text.to_owned()),
                            created_at,
                            false,
                        )),
                ),
        )
        .into_any_element()
}

/// The side of a sent image's square (`USER_ATTACHMENT_BOX`, `size-20`).
const SENT_IMAGE: f32 = 80.;

/// A sent image in its square, as the official `userAttachment` variant
/// draws it: the picture contained, a spinner while it loads, and the
/// image placeholder when there is nothing to show
/// (`SessionImage.tsx:31-62`; `imagePreview`, `lib/blocks.ts:124-136`).
fn render_sent_image(
    page: &TranscriptPage,
    id: &str,
    at: usize,
    attachment: &Attachment,
    cx: &Context<TranscriptPage>,
) -> AnyElement {
    let theme = cx.theme();
    let muted = theme.muted_foreground;
    let (sent, label) = match (&attachment.file_id, &attachment.inline) {
        (Some(file), _) => (
            Some(Sent::stored(page.source.clone(), &page.session_id, file)),
            attachment.name().map(str::to_owned).unwrap_or_default(),
        ),
        (None, Some(url)) => (
            Some(Sent::inline(url)),
            attachment
                .filename
                .clone()
                .unwrap_or_else(|| t!("transcript.attached_image").to_string()),
        ),
        (None, None) => (
            None,
            attachment
                .filename
                .clone()
                .unwrap_or_else(|| t!("transcript.unavailable_image").to_string()),
        ),
    };
    let label = SharedString::from(label);
    let placeholder = {
        let label = label.clone();
        move || {
            v_flex()
                .size_full()
                .p_1()
                .gap_1()
                .items_center()
                .justify_center()
                .text_size(px(12.))
                .line_height(px(16.))
                .text_color(muted)
                .child(lucide("image").size(px(14.)).flex_shrink_0())
                .child(
                    div()
                        .w_full()
                        .min_w_0()
                        .truncate()
                        .text_center()
                        .child(label.clone()),
                )
                .into_any_element()
        }
    };
    let content = match &sent {
        Some(sent) => img(sent.source())
            .max_w(px(SENT_IMAGE))
            .max_h(px(SENT_IMAGE))
            .object_fit(gpui_kit::ObjectFit::Contain)
            .with_loading(move || {
                crate::spinner::spinner(px(16.))
                    .text_color(muted)
                    .into_any_element()
            })
            .with_fallback(placeholder)
            .into_any_element(),
        None => placeholder(),
    };
    let base = format!("transcript-image-{id}-{at}");
    let group = SharedString::from(format!("{base}-group"));
    let thumbnail = div()
        .id(SharedString::from(base.clone()))
        .test_support()
        .role(Role::Image)
        .aria_label(label.clone())
        .size(px(SENT_IMAGE))
        .flex_shrink_0()
        .flex()
        .items_center()
        .justify_center()
        .overflow_hidden()
        .rounded(px(8.))
        .bg(theme.background)
        .border_1()
        .border_color(theme.border.opacity(0.6))
        .child(content);
    let Some(sent) = sent else {
        return thumbnail.into_any_element();
    };
    let open = {
        let (sent, label) = (sent.clone(), label.clone());
        cx.listener(move |page, _: &ClickEvent, window, cx| {
            page.open_image(sent.clone(), label.clone(), window, cx)
        })
    };
    let colors = AppColors::of(cx);
    let download = Button::new(SharedString::from(format!("{base}-download")))
        .ghost()
        .xsmall()
        .icon(lucide("download"))
        .accessibility_label(shared(t!("transcript.download_image", name = label)))
        .tooltip(shared(t!("transcript.download")))
        .on_click({
            let label = label.clone();
            cx.listener(move |_, _: &ClickEvent, window, cx| {
                cx.stop_propagation();
                lightbox::save(sent.clone(), label.to_string(), window, cx, |_, _| {});
            })
        });
    div()
        .group(group.clone())
        .relative()
        .flex_shrink_0()
        .child(
            div()
                .id(SharedString::from(format!("{base}-zoom")))
                .test_support()
                .role(Role::Button)
                .aria_label(shared(t!("transcript.zoom_image", name = label)))
                .cursor_pointer()
                .on_click(open)
                .child(thumbnail),
        )
        .child(
            div()
                .absolute()
                .top(px(4.))
                .inset_e(px(4.), cx)
                .rounded_md()
                .bg(colors.lightbox_chrome)
                .border_1()
                .border_color(colors.lightbox_ring)
                .shadow_sm()
                .invisible()
                .group_hover(group, |style| style.visible())
                .child(download),
        )
        .into_any_element()
}

/// A sent file, as the official pill names it (`AttachmentChip`,
/// `chatBubbleParts.tsx:1088-1097`).
fn render_file_chip(
    id: &str,
    at: usize,
    attachment: &Attachment,
    cx: &Context<TranscriptPage>,
) -> AnyElement {
    let theme = cx.theme();
    let label = attachment
        .name()
        .map(str::to_owned)
        .unwrap_or_else(|| t!("transcript.attachment").to_string());
    l10n::row(cx)
        .id(SharedString::from(format!("transcript-file-{id}-{at}")))
        .test_support()
        .aria_label(SharedString::from(label.clone()))
        .flex_shrink_0()
        .items_center()
        .gap_1()
        .px_2()
        .py(px(2.))
        .rounded_full()
        .border_1()
        .border_color(theme.border)
        .bg(theme.muted)
        .text_size(px(TEXT))
        .line_height(px(20.))
        .text_color(theme.muted_foreground)
        .child(lucide("file-text").size(px(12.)).flex_shrink_0())
        .child(div().max_w(px(180.)).min_w_0().truncate().child(label))
        .into_any_element()
}

/// A message's text: Markdown, or, past the official limits, the plain
/// monospace view (`PlainTextFallback`, `whitespace-pre-wrap break-all
/// font-mono text-sm`) of its first 200,000 characters, then the muted
/// "… [N more characters not shown]" and an Expand that opens the whole
/// text in a full view (D11-11). `shown` is the text drawn and its shape.
fn render_text(
    page: &TranscriptPage,
    id: &str,
    large: &LargeText,
    (shown, shape): (&SharedString, &Shape),
    (author, wide): (Author, bool),
    cx: &Context<TranscriptPage>,
) -> AnyElement {
    let element = SharedString::from(format!("transcript-text-{id}"));
    let Shape::Plain { hidden, .. } = *shape else {
        return markdown::view(element, shown, author, wide, cx).into_any_element();
    };
    let theme = cx.theme();
    let fold = format!("message:{id}");
    let open = hidden > 0 && page.tools.is_open(&fold);
    let part = |name: &str| SharedString::from(format!("{element}-{name}"));
    let toggle = |open: bool| {
        let fold = fold.clone();
        large::toggle_button(part("toggle"), open).on_click(cx.listener(move |this, _, _, cx| {
            cx.stop_propagation();
            this.change_tools(cx, |cards| {
                cards.toggle(&fold);
            });
        }))
    };
    let mono = theme.mono_font_family.clone();
    let body = if open {
        let pieces = large.pieces();
        let state = page.tools.list(&fold, pieces.ranges.len());
        v_flex()
            .w_full()
            .gap(px(8.))
            .child(large::full_view(
                part("full"),
                large::Rows::Plain(large.text.clone(), pieces),
                state,
                large::Look {
                    font: mono,
                    size: px(SMALL),
                    line: px(PLAIN_LINE),
                    color: theme.foreground,
                    wrap: true,
                    inset: px(0.),
                    right: l10n::is_rtl(cx),
                },
            ))
            .child(l10n::row(cx).child(toggle(true)))
    } else {
        // A large text is the plain view's first 200,000 characters,
        // drawn with the marker after it.
        let text = if hidden > 0 { &large.shown } else { shown };
        v_flex()
            .w_full()
            .child(
                div()
                    .id(element.clone())
                    .test_support()
                    .w_full()
                    .font_family(mono)
                    .text_size(px(SMALL))
                    .line_height(px(PLAIN_LINE))
                    .child(text.clone()),
            )
            .when(hidden > 0, |body| {
                let marker = t!("transcript.large.more_not_shown", count = hidden).to_string();
                body.child(
                    l10n::row(cx)
                        .flex_wrap()
                        .items_center()
                        .gap(px(8.))
                        .child(
                            div()
                                .id(part("more"))
                                .test_support()
                                .role(Role::Label)
                                .aria_label(shared(marker.clone()))
                                .font_family(theme.mono_font_family.clone())
                                .text_size(px(SMALL))
                                .line_height(px(PLAIN_LINE))
                                .text_color(theme.muted_foreground)
                                .child(shared(marker)),
                        )
                        .child(toggle(false)),
                )
            })
    };
    body.into_any_element()
}

/// A prompt's text: past 12,000 characters folded to `max-h-64` over a
/// fade, with "Show full prompt (N chars)" / "Collapse prompt" under it
/// (`chatBubbleParts.tsx:1260-1500`). Folded, only the first 12,000
/// characters are drawn.
fn render_prompt(
    page: &TranscriptPage,
    id: &str,
    large: &LargeText,
    cx: &Context<TranscriptPage>,
) -> AnyElement {
    let Some((folded, folded_shape, length)) = &large.fold else {
        return render_text(
            page,
            id,
            large,
            (&large.text, &large.shape),
            (Author::User, false),
            cx,
        );
    };
    let theme = cx.theme();
    let fold = format!("prompt:{id}");
    let open = page.tools.is_open(&fold);
    let text = if open {
        render_text(
            page,
            id,
            large,
            (&large.text, &large.shape),
            (Author::User, false),
            cx,
        )
    } else {
        render_text(
            page,
            id,
            large,
            (folded, folded_shape),
            (Author::User, false),
            cx,
        )
    };
    let label = if open {
        t!("transcript.large.collapse_prompt")
    } else {
        t!(
            "transcript.large.show_full_prompt",
            count = large::number(*length)
        )
    };
    let muted = theme.muted;
    v_flex()
        .w_full()
        .child(div().relative().w_full().child(text).when(!open, |clip| {
            clip.max_h(px(large::PROMPT_HEIGHT))
                .overflow_hidden()
                .child(
                    div()
                        .absolute()
                        .left_0()
                        .right_0()
                        .bottom_0()
                        .h(px(large::PROMPT_FADE))
                        .bg(linear_gradient(
                            180.,
                            linear_color_stop(muted.opacity(0.), 0.),
                            linear_color_stop(muted, 1.),
                        )),
                )
        }))
        .child(
            Button::new(SharedString::from(format!("transcript-prompt-{id}-toggle")))
                .custom(
                    ButtonCustomVariant::new(cx)
                        .foreground(theme.muted_foreground)
                        .hover_foreground(theme.foreground),
                )
                .accessibility_label(shared(label.clone()))
                .aria_expanded(open)
                .w_full()
                .h_auto()
                .p_0()
                .mt(px(6.))
                .text_size(px(PROMPT_TOGGLE))
                .line_height(px(16.))
                .cursor_pointer()
                .child(shared(label))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.change_tools(cx, |cards| {
                        cards.toggle(&fold);
                    });
                })),
        )
        .into_any_element()
}

/// The icon of a `[System: …]` note's kind (`KIND_ICON`,
/// `components/blocks/SystemMessage.tsx:15-26`).
fn note_icon(kind: NoteKind) -> Icon {
    match kind {
        NoteKind::TaskCompleted => lucide("circle-check"),
        NoteKind::TaskFailed => lucide("circle-alert"),
        NoteKind::TaskCancelled | NoteKind::Interrupted => lucide("ban"),
        NoteKind::TimerFired => Icon::new(IconName::Bell),
        NoteKind::TerminalIdle => lucide("terminal"),
        NoteKind::Generic => Icon::new(IconName::Info),
    }
}

/// A `[System: …]` note: a muted centred marker
/// (`components/blocks/SystemMessage.tsx:42-89`).
fn render_system(id: &str, kind: NoteKind, label: &str, has_body: bool, cx: &App) -> AnyElement {
    let theme = cx.theme();
    let prefix = t!("transcript.system").to_string();
    let text = format!("{prefix} {label}");
    let font = gpui_kit::font(theme.font_family.clone());
    let bold = Font {
        weight: FontWeight::BOLD,
        ..font.clone()
    };
    let run = |len: usize, font: Font| TextRun {
        len,
        font,
        color: theme.muted_foreground,
        background_color: None,
        underline: None,
        strikethrough: None,
    };
    // GPUI does not wrap a line that mixes right-to-left and left-to-right
    // text, so a right-to-left prefix stands apart from the label.
    let runs = vec![
        run(prefix.len(), bold),
        run(text.len() - prefix.len(), font),
    ];
    v_flex()
        .w_full()
        .my_1()
        .child(
            l10n::row(cx)
                .id(SharedString::from(format!("transcript-row-{id}")))
                .test_support()
                .role(Role::ListItem)
                .aria_label(shared(text.clone()))
                .w_full()
                .justify_center()
                .gap(px(6.))
                .px(px(6.))
                .py(px(2.))
                .text_size(px(SMALL))
                .line_height(px(SMALL_LINE))
                .text_color(theme.muted_foreground)
                .child(note_icon(kind).size(px(14.)).flex_shrink_0())
                .map(|row| {
                    if l10n::is_rtl(cx) {
                        row.child(
                            div()
                                .flex_shrink_0()
                                .font_weight(FontWeight::BOLD)
                                .child(prefix.clone()),
                        )
                        .child(
                            div()
                                .min_w_0()
                                .max_w(px(SYSTEM_TEXT_WIDTH))
                                .text_start(cx)
                                .child(label.to_owned()),
                        )
                    } else {
                        row.child(
                            div()
                                .min_w_0()
                                .max_w(px(SYSTEM_TEXT_WIDTH))
                                .text_start(cx)
                                .child(StyledText::new(text.clone()).with_runs(runs)),
                        )
                    }
                })
                .when(has_body, |row| {
                    row.child(
                        Icon::new(l10n::forward_icon(cx))
                            .size(px(14.))
                            .flex_shrink_0(),
                    )
                }),
        )
        .into_any_element()
}

/// The muted line under a turn that ended interrupted: a 12 px cross and
/// "Interrupted" (`chatBubbleParts.tsx:1782-1790`).
fn render_interrupted(key: &str, cx: &App) -> AnyElement {
    let label = shared(t!("transcript.interrupted"));
    l10n::row(cx)
        .id(SharedString::from(format!("transcript-interrupted-{key}")))
        .test_support()
        .aria_label(label.clone())
        .items_center()
        .gap_1()
        .text_size(px(SMALL))
        .line_height(px(SMALL_LINE))
        .text_color(cx.theme().muted_foreground)
        .child(Icon::new(IconName::Close).size(px(12.)).flex_shrink_0())
        .child(label)
        .into_any_element()
}

/// Whether a part's text holds a Markdown table.
fn holds_table(part: &Part) -> bool {
    match part {
        Part::Text { text, .. } => markdown::holds_table(text),
        Part::Worked { parts, .. } => parts.iter().any(holds_table),
        Part::Tool(_) | Part::Run { .. } | Part::Approval(_) => false,
    }
}

/// A part of a reply; `wide` when the reply holds a table.
fn render_part(
    page: &TranscriptPage,
    part: &Part,
    wide: bool,
    cx: &Context<TranscriptPage>,
) -> AnyElement {
    let theme = cx.theme();
    match part {
        Part::Text { id, text } => {
            let large = page.tools.text(id, text);
            div()
                .id(SharedString::from(format!("transcript-row-{id}")))
                .test_support()
                .role(Role::ListItem)
                .aria_label(large.text.clone())
                .self_stretch()
                .when(!wide, |text| text.me(-markdown::hanging_space(cx), cx))
                .text_size(px(TEXT))
                .line_height(px(LINE))
                .text_color(theme.foreground)
                .text_start(cx)
                .child(render_text(
                    page,
                    id,
                    &large,
                    (&large.text, &large.shape),
                    (Author::Assistant, wide),
                    cx,
                ))
                .into_any_element()
        }
        Part::Worked {
            key,
            seconds,
            parts,
        } => {
            let label = match seconds {
                Some(seconds) => t!("transcript.worked_for", duration = duration(*seconds)),
                None => t!("transcript.worked"),
            };
            let fold = format!("worked:{key}");
            let open = page.tools.is_open(&fold);
            let snap = key.clone();
            let toggle = fold_toggle(
                SharedString::from(format!("transcript-row-{key}-toggle")),
                open,
                &label,
                cx,
            )
            .on_click(cx.listener(move |this, _, _, cx| this.toggle_fold(&fold, Some(&snap), cx)))
            .child(
                l10n::row(cx)
                    .w_full()
                    .gap_2()
                    .py_1()
                    .child(div().flex_shrink_0().child(shared(label.clone())))
                    .child(Icon::new(chevron(open, cx)).size(px(10.))),
            );
            let body = open.then(|| {
                l10n::align_start(v_flex(), cx)
                    .relative()
                    .self_stretch()
                    .gap_1()
                    .pt_2()
                    .ps(px(16.), cx)
                    .child(
                        div()
                            .absolute()
                            .top_2()
                            .bottom_0()
                            .inset_s(px(4.), cx)
                            .w(px(1.))
                            .bg(theme.border),
                    )
                    .children(parts.iter().map(|part| render_part(page, part, wide, cx)))
            });
            let row = l10n::align_start(v_flex(), cx)
                .id(SharedString::from(format!("transcript-row-{key}")))
                .test_support()
                .role(Role::ListItem)
                .aria_label(shared(label))
                .w_full()
                .text_size(px(TEXT))
                .line_height(px(LINE))
                .text_color(theme.muted_foreground);
            page.tools
                .track_fold_row(key, div().w_full().child(toggle))
                .map(|toggle| row.child(toggle).children(body))
                .into_any_element()
        }
        Part::Run { key, summary, rows } => {
            let label = run_label(summary);
            let fold = format!("run:{key}");
            let open = page.tools.is_open(&fold);
            let toggle = fold_toggle(
                SharedString::from(format!("transcript-row-{key}-toggle")),
                open,
                &label,
                cx,
            )
            .on_click(cx.listener(move |this, _, _, cx| this.toggle_fold(&fold, None, cx)))
            .child(
                l10n::row(cx)
                    .w_full()
                    .gap(px(6.))
                    .py(px(2.))
                    .child(label.clone())
                    .child(Icon::new(chevron(open, cx)).size(px(14.))),
            );
            let body = open.then(|| {
                v_flex()
                    .self_stretch()
                    .mt_1()
                    .ms(px(8.), cx)
                    .border_s(px(1.), cx)
                    .border_color(theme.border)
                    .ps(px(12.), cx)
                    .pt_1()
                    .gap_1()
                    .children(rows.iter().map(|row| render_tool(page, row, cx)))
            });
            l10n::align_start(v_flex(), cx)
                .id(SharedString::from(format!("transcript-row-{key}")))
                .test_support()
                .role(Role::ListItem)
                .aria_label(shared(label))
                .w_full()
                .text_size(px(TEXT))
                .line_height(px(LINE))
                .text_color(theme.muted_foreground)
                .child(toggle)
                .children(body)
                .into_any_element()
        }
        Part::Tool(row) => render_tool(page, row, cx),
        Part::Approval(card) => {
            approval::view::render_answered(card, page.open_requester(card, cx), cx)
        }
    }
}

/// The chevron of a fold: forward while closed, down while open (the
/// official one turns a quarter, `rotate-90`).
fn chevron(open: bool, cx: &App) -> IconName {
    if open {
        IconName::ChevronDown
    } else {
        l10n::forward_icon(cx)
    }
}

/// The trigger of a tool row or fold: the whole row, muted, the text
/// brightening on hover (`CollapsibleTrigger`, `hover:text-foreground`).
fn fold_toggle(id: SharedString, open: bool, label: &str, cx: &App) -> Button {
    let theme = cx.theme();
    Button::new(id)
        .custom(
            ButtonCustomVariant::new(cx)
                .foreground(theme.muted_foreground)
                .hover_foreground(theme.foreground),
        )
        .accessibility_label(shared(label))
        .aria_expanded(open)
        .w_full()
        .h_auto()
        .p_0()
        .rounded(px(4.))
        .justify_start()
        .cursor_pointer()
        .text_size(px(TEXT))
        .line_height(px(LINE))
}

/// One call (`ToolCard`, `components/blocks/ToolCard.tsx:143-202`): its
/// trigger row (`ToolTriggerRow`, `:504-565`), and once opened, its body.
fn render_tool(page: &TranscriptPage, row: &ToolRow, cx: &Context<TranscriptPage>) -> AnyElement {
    let theme = cx.theme();
    let muted = theme.muted_foreground;
    let status: AnyElement = match row.state {
        ToolState::Running => div()
            .id(SharedString::from(format!(
                "transcript-tool-{}-running",
                row.key
            )))
            .test_support()
            .flex_shrink_0()
            .child(crate::spinner::spinner(px(14.)).text_color(theme.info))
            .into_any_element(),
        ToolState::Failed => div()
            .id(SharedString::from(format!(
                "transcript-tool-{}-failed",
                row.key
            )))
            .test_support()
            .flex_shrink_0()
            .child(lucide("circle-x").size(px(14.)).text_color(theme.danger))
            .into_any_element(),
        ToolState::NoOutput => lucide("circle-slash")
            .size(px(14.))
            .flex_shrink_0()
            .into_any_element(),
        ToolState::Done => tool_icon(row.icon)
            .size(px(14.))
            .flex_shrink_0()
            .into_any_element(),
    };
    let (label, title): (String, AnyElement) = match &row.title {
        ToolTitle::Command { line, more } => {
            // Only the command truncates, so the line count stays in view.
            let more = (*more > 0).then(|| {
                let key = if *more == 1 { "one" } else { "other" };
                t!(format!("transcript.more_lines_{key}"), count = more).to_string()
            });
            (
                match &more {
                    Some(more) => format!("{line} {more}"),
                    None => line.clone(),
                },
                l10n::row(cx)
                    .min_w_0()
                    .gap(px(6.))
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .font_family(theme.mono_font_family.clone())
                            .text_size(px(SMALL))
                            .child(line.clone()),
                    )
                    .children(more.map(|more| {
                        div()
                            .flex_shrink_0()
                            .text_size(px(SMALL))
                            .opacity(0.6)
                            .child(more)
                    }))
                    .into_any_element(),
            )
        }
        ToolTitle::Named { verb, body } => (
            format!("{verb} {body}").trim_end().to_owned(),
            l10n::row(cx)
                .min_w_0()
                .gap_1()
                .child(
                    div()
                        .flex_shrink_0()
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(theme.foreground)
                        .child(verb.clone()),
                )
                .child(if row.linked {
                    file_link(&row.key, body, muted)
                } else {
                    div()
                        .min_w_0()
                        .truncate()
                        .child(body.clone())
                        .into_any_element()
                })
                .into_any_element(),
        ),
    };
    let label = match row.counts {
        Some(counts) => format!("{label} {}", counts_text(counts)),
        None => label,
    };
    let counts = row.counts.map(|counts| line_counts(&row.key, counts, cx));
    let fold = format!("tool:{}", row.key);
    let open = page.tools.is_open(&fold);
    let trigger = fold_toggle(
        SharedString::from(format!("transcript-tool-{}-toggle", row.key)),
        open,
        &label,
        cx,
    )
    .on_click(cx.listener(move |this, _, _, cx| this.toggle_fold(&fold, None, cx)))
    .child(
        l10n::row(cx)
            .w_full()
            .gap(px(6.))
            .py(px(2.))
            .child(status)
            .child(
                l10n::row(cx)
                    .flex_1()
                    .min_w_0()
                    .gap(px(6.))
                    .child(title)
                    .children(counts),
            )
            .when_some(row.duration, |row, seconds| {
                row.child(
                    div()
                        .flex_shrink_0()
                        .opacity(0.7)
                        .child(tool_duration(seconds)),
                )
            })
            .child(Icon::new(chevron(open, cx)).size(px(14.))),
    );
    v_flex()
        .id(SharedString::from(format!("transcript-tool-{}", row.key)))
        .test_support()
        .role(Role::ListItem)
        .aria_label(shared(label))
        .w_full()
        .text_size(px(TEXT))
        .line_height(px(LINE))
        .text_color(muted)
        .child(trigger)
        .when(open, |card| {
            card.child(render_tool_body(&page.tools, row, cx))
        })
        .into_any_element()
}

/// A file tool's path, underlined with dots 2 px under the text
/// (`underline decoration-dotted underline-offset-2`, `ToolCard.tsx:605`).
/// GPUI's underline is solid or wavy, so the dots are drawn under it.
fn file_link(key: &str, path: &str, color: Hsla) -> AnyElement {
    div()
        .id(SharedString::from(format!("transcript-tool-{key}-path")))
        .test_support()
        .role(Role::Link)
        .aria_label(SharedString::from(path.to_owned()))
        .relative()
        .min_w_0()
        .overflow_hidden()
        .child(div().truncate().child(path.to_owned()))
        .child(
            div()
                .absolute()
                .left_0()
                .top(px(LINK_UNDERLINE))
                .w_full()
                .h(px(1.))
                .overflow_hidden()
                .flex()
                .gap(px(1.))
                .children((0..LINK_DOTS).map(|_| div().flex_shrink_0().size(px(1.)).bg(color))),
        )
        .into_any_element()
}

/// `+4 -2` as the row reads it.
fn counts_text(counts: LineCounts) -> String {
    let mut parts = Vec::new();
    if counts.additions > 0 {
        parts.push(format!("+{}", counts.additions));
    }
    if counts.removals > 0 {
        parts.push(format!("-{}", counts.removals));
    }
    parts.join(" ")
}

/// An edit's `+4 -2` beside its title, a zero side left out, in the
/// diffstat's green and red (`ToolLineCounts`, `DIFF_TONE_CLASS`:
/// green-600/400, red-600/400).
fn line_counts(key: &str, counts: LineCounts, cx: &App) -> AnyElement {
    let dark = cx.theme().is_dark();
    let (added, removed) = if dark {
        (gpui_kit::rgb(0x05df72), gpui_kit::rgb(0xff6467))
    } else {
        (gpui_kit::rgb(0x00a63e), gpui_kit::rgb(0xe7000b))
    };
    div()
        .id(SharedString::from(format!("transcript-tool-{key}-counts")))
        .test_support()
        .role(Role::Label)
        .aria_label(SharedString::from(counts_text(counts)))
        .flex_shrink_0()
        .flex()
        .text_left()
        .when(counts.additions > 0, |row| {
            row.child(
                div()
                    .text_color(added)
                    .child(format!("+{}", counts.additions)),
            )
        })
        .when(counts.additions > 0 && counts.removals > 0, |row| {
            row.child("\u{a0}")
        })
        .when(counts.removals > 0, |row| {
            row.child(
                div()
                    .text_color(removed)
                    .child(format!("-{}", counts.removals)),
            )
        })
        .into_any_element()
}

fn tool_icon(icon: ToolIcon) -> Icon {
    match icon {
        ToolIcon::Terminal => lucide("terminal"),
        ToolIcon::File => Icon::new(IconName::FileText),
        ToolIcon::Search => Icon::new(IconName::Search),
        ToolIcon::Globe => Icon::new(IconName::Globe),
        ToolIcon::Wrench => lucide("wrench"),
    }
}

/// `Ran 1 shell command, read 2 files` (`formatToolRunLabel`,
/// `lib/toolTitle.ts:583-603`).
pub fn run_label(summary: &RunSummary) -> String {
    let plural = |count: usize| if count == 1 { "one" } else { "other" };
    if summary.counts.is_empty() {
        return t!(
            format!("transcript.called_tools_{}", plural(summary.total)),
            count = summary.total
        )
        .to_string();
    }
    let mut phrases: Vec<String> = summary
        .counts
        .iter()
        .map(|(kind, count)| {
            let kind = match kind {
                RunCategory::Shell => "shell",
                RunCategory::List => "list",
                RunCategory::Read => "read",
                RunCategory::Edit => "edit",
                RunCategory::Search => "search",
            };
            t!(
                format!("transcript.run_{kind}_{}", plural(*count)),
                count = count
            )
            .to_string()
        })
        .collect();
    if summary.other > 0 {
        phrases.push(
            t!(
                format!("transcript.called_other_{}", plural(summary.other)),
                count = summary.other
            )
            .to_string(),
        );
    }
    let label = phrases.join(&t!("transcript.run_separator"));
    let mut chars = label.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().chain(chars).collect(),
        None => label,
    }
}

/// What the session waits for in the agent's terminal, said in the
/// Working row's place (`workingIndicatorLabel`,
/// `chatBubbleParts.tsx:749-772`). The official app then points to the
/// session's Terminal view; with no `terminal_route` there is nowhere to
/// point, so only the first sentence shows.
pub fn terminal_wait(blocked_on: &str, terminal_route: bool) -> String {
    let (wait, route) = match blocked_on {
        "dialog open" => (
            t!("transcript.terminal_wait.dialog_open"),
            t!("transcript.terminal_wait.open_tab_to_respond"),
        ),
        "terminal prompt" => (
            t!("transcript.terminal_wait.terminal_prompt"),
            t!("transcript.terminal_wait.open_view_to_check"),
        ),
        "permission prompt" => (
            t!("transcript.terminal_wait.permission_prompt"),
            t!("transcript.terminal_wait.open_view_to_respond"),
        ),
        reason => (
            t!("transcript.terminal_wait.other", reason = reason),
            t!("transcript.terminal_wait.open_view_to_respond"),
        ),
    };
    if terminal_route {
        format!("{wait} {route}")
    } else {
        wait.to_string()
    }
}

/// `8s`, `1m 46s`, `1h 2m` (`formatDuration`, `lib/relativeTime.ts:25-35`).
pub fn duration(seconds: f64) -> String {
    let total = seconds.round().max(1.) as u64;
    if total < 60 {
        return t!("transcript.seconds", count = total).to_string();
    }
    let (minutes, rest) = (total / 60, total % 60);
    if minutes < 60 {
        return if rest > 0 {
            t!(
                "transcript.minutes_seconds",
                minutes = minutes,
                seconds = rest
            )
            .to_string()
        } else {
            t!("transcript.minutes", minutes = minutes).to_string()
        };
    }
    let (hours, minutes) = (minutes / 60, minutes % 60);
    if minutes > 0 {
        t!("transcript.hours_minutes", hours = hours, minutes = minutes).to_string()
    } else {
        t!("transcript.hours", hours = hours).to_string()
    }
}

/// `10ms`, `1.5s`, `12s`, `2m 5s` (`formatToolDuration`, `ToolCard.tsx:78-100`).
pub fn tool_duration(seconds: f64) -> String {
    if !seconds.is_finite() || seconds < 0. {
        return t!("transcript.milliseconds", count = 0).to_string();
    }
    if seconds < 1. {
        let ms = ((seconds * 1000.).round() as u64).max(1);
        return t!("transcript.milliseconds", count = ms).to_string();
    }
    if seconds < 10. {
        return t!("transcript.seconds", count = format!("{seconds:.1}")).to_string();
    }
    duration(seconds)
}

/// `at`, ascending indices, as runs of consecutive ones.
fn ranges(at: &[usize]) -> Vec<std::ops::Range<usize>> {
    let mut ranges: Vec<std::ops::Range<usize>> = Vec::new();
    for &index in at {
        match ranges.last_mut() {
            Some(range) if range.end == index => range.end += 1,
            _ => ranges.push(index..index + 1),
        }
    }
    ranges
}

/// Whether the scroll view shows its last row.
fn at_bottom(list: &ListState) -> bool {
    let (offset, max) = (
        list.scroll_px_offset_for_scrollbar(),
        list.max_offset_for_scrollbar(),
    );
    -offset.y >= max.y - px(BOTTOM_SLACK)
}

/// Whether the session's machine cannot answer for now
/// (`503 runner_unavailable`).
/// Whether the workspace API refused because the server or the host does
/// not serve it (`WorkspaceMethodUnavailableError`,
/// `workspaceSidebarSource.ts:31-55`).
fn not_served(error: &LoadError) -> bool {
    match error {
        LoadError::Request(crate::server::RequestError::Api(api)) => {
            matches!(api.code.as_str(), "unimplemented" | "unavailable")
                || api.status.starts_with("404 ")
                || api.status.starts_with("501 ")
        }
        LoadError::Request(crate::server::RequestError::Status(status)) => {
            status.starts_with("404 ") || status.starts_with("501 ")
        }
        _ => false,
    }
}

/// One file of a comparison, its two sides read through the workspace API
/// (`workingCopyComparison.ts:498-600`): the base from its object at the
/// base commit, the head from the commit's object or the working copy. A
/// file the listing marks binary, filtered or a submodule is not read.
fn workspace_review(
    source: &SessionSource,
    id: &str,
    scope: &Scope,
    base: &workspace::Base,
    entry: &workspace::Entry,
) -> Result<Review, LoadError> {
    match entry.refusal {
        Some(workspace::Refusal::Binary) => return Ok(Review::Binary),
        Some(_) => return Ok(Review::Unavailable),
        None => {}
    }
    let path = entry.file.path.as_str();
    let limit = changes::SIDE_LIMIT;
    let maximum = (limit + 1).to_string();
    let read =
        |method: &str, body: serde_json::Value| -> Result<Result<String, Review>, LoadError> {
            let read =
                source
                    .workspace_read(id, method, &body, limit)
                    .map_err(|error| match error {
                        LoadError::Request(crate::server::RequestError::Api(api))
                            if api.code == "failed_precondition" =>
                        {
                            LoadError::Request(crate::server::RequestError::Api(
                                crate::server::ApiError {
                                    message: t!("changes.comparison_changed").to_string(),
                                    ..api
                                },
                            ))
                        }
                        other => other,
                    })?;
            if read.truncated {
                return Ok(Err(Review::TooLarge));
            }
            Ok(String::from_utf8(read.bytes).map_err(|_| Review::Binary))
        };
    let before = match &entry.base_object {
        Some(object) => Some(read(
            workspace::READ_BASE_FILE,
            serde_json::json!({"commit": base.base, "path": path, "object": object, "maximumBytes": maximum}),
        )?),
        None => None,
    };
    let after = match scope {
        Scope::Commit(_) => match &entry.head_object {
            Some(object) => Some(read(
                workspace::READ_BASE_FILE,
                serde_json::json!({"commit": base.head, "path": path, "object": object, "maximumBytes": maximum}),
            )?),
            None => None,
        },
        _ if entry.file.status == changes::Status::Deleted => None,
        _ => Some(read(
            workspace::READ_FILE,
            serde_json::json!({"path": path, "maximumBytes": maximum}),
        )?),
    };
    let (before, after) = match (before.transpose(), after.transpose()) {
        (Err(review), _) | (_, Err(review)) => return Ok(review),
        (Ok(before), Ok(after)) => (before, after),
    };
    Ok(changes::review(
        path,
        &changes::FileDiff {
            before,
            after,
            baseline_unknown: false,
        },
    ))
}

/// What a refused comparison tells the viewer.
fn workspace_problem(error: &LoadError, scope: &Scope) -> String {
    match scope {
        Scope::Commit(_) => t!("changes.commit_unavailable").to_string(),
        _ if not_served(error) => t!("changes.not_served").to_string(),
        _ => t!("changes.problem_other").to_string(),
    }
}

fn runner_unavailable(error: &LoadError) -> bool {
    matches!(
        error,
        LoadError::Request(crate::server::RequestError::Api(api)) if api.code == "runner_unavailable"
    )
}
