use std::collections::HashMap;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use gpui_kit::base::{A11yDisabledExt as _, LogicalStyledExt as _, Selectable as _};
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, ElementExt as _, Icon, IconName, Sizable as _,
    attachment::{
        Attachment as AttachmentCard, AttachmentContent, AttachmentDescription, AttachmentMedia,
        AttachmentStatus, AttachmentTitle,
    },
    button::{Button, ButtonCustomVariant, ButtonVariants as _},
    input::{InputEvent, Textarea, TextareaState},
    v_flex,
};
use gpui_kit::{
    AnyElement, App, AppContext as _, Axis, BoxShadow, ClickEvent, ClipboardEntry, ClipboardItem,
    Context, ElementId, Entity, EventEmitter, FocusHandle, Focusable as _, FontWeight, Image,
    ImageFormat, ImageSource, InteractiveElement as _, IntoElement, KeyDownEvent,
    ParentElement as _, PathPromptOptions, Pixels, Render, Role, SharedString,
    StatefulInteractiveElement as _, Styled as _, Subscription, Task, TestSupportExt as _, Toggled,
    Window, anchored, deferred, div, point, prelude::FluentBuilder as _, px,
};
use rust_i18n::t;

use super::attachments::{Attachment, Candidate, Category, Rejection, Source, Upload};
use super::model::{Attempt, Host, RUNNER_UNAVAILABLE, SendProblem, SessionContext, is_message};
use super::queue::{Queue, Queued, should_queue};
use crate::assets;
use crate::l10n;
use crate::menu;
use crate::server::wire::{InputBlock, PostedEvent, SessionSnapshot, UploadedFile};
use crate::sessions::{LoadError, SessionSource, lucide};
use crate::shared;
use crate::sign_in::SignInEnded;
use crate::sub_agents::model::Tone;
use crate::sub_agents::view as agents_view;
use crate::theme::AppColors;
use crate::transcript::model::ReadOnly;

/// The composer's column: the transcript's (`COMPOSER_COLUMN_WIDTH`,
/// `ChatComposer.tsx:41`), inside the form's `px-6` and above its 20 px
/// bottom padding (`ChatPage.tsx:4574-4579`).
const COLUMN_WIDTH: f32 = 768.;
const FORM_PADDING: f32 = 24.;
const FORM_BOTTOM: f32 = 20.;
/// The card (`rounded-2xl`, `md:min-h-[105px]`, `ChatComposer.tsx:162-167`)
/// and its one inset line for every row (`px-3`, `:43-61`).
const CARD_RADIUS: f32 = 14.4;
const CARD_MIN_HEIGHT: f32 = 106.;
const INSET: f32 = 12.;
/// The message box (`pt-3 pb-1`, `md:min-h-[42px] max-h-[180px]`,
/// `ChatComposer.tsx:605-615`, `:665-676`), on the interface text
/// (`text-ui`, 14 px on a 1.6 line).
const INPUT_TOP: f32 = 12.;
/// The side padding GPUI Kit's extra-small text area keeps inside itself
/// (`Size::XSmall.input_px()`), taken off the box's own so the text starts
/// where the official one does.
const TEXTAREA_INSET: f32 = 4.;
/// The input area's `pb-1`, plus the 6 px the browser leaves under the
/// inline text area on its 21 px line: the official card measures 64 px from
/// its top to the attachment row (`official-composer-styles-attached-*.json`).
const INPUT_BOTTOM: f32 = 10.;
const INPUT_MIN_HEIGHT: f32 = 42.;
const INPUT_MAX_ROWS: usize = 8;
const TEXT: f32 = 14.;
const LINE: f32 = 22.4;
/// The action row (`pt-1 pb-2`, `gap-2`; groups `gap-1`) and its 28 px
/// controls (`md:size-7`, `md:h-7`).
const ACTIONS_TOP: f32 = 4.;
const ACTIONS_BOTTOM: f32 = 8.;
const CONTROL: f32 = 28.;
/// The host trigger (`w-11 pl-1 pr-2 gap-0.5`, `ComposerControls.tsx:200-232`)
/// and its status dot (`size-2`).
const HOST_WIDTH: f32 = 44.;
const DOT: f32 = 8.;
/// The workspace strip (`.composer-context-bar`, `index.css:770-781`;
/// `md:h-[37px] md:gap-2`, `ComposerControls.tsx:48-71`): 12 px in from the
/// card, its top corners 16 px round, overlapping the card's edge.
const STRIP_HEIGHT: f32 = 37.;
const STRIP_RADIUS: f32 = 16.;
const STRIP_PADDING: f32 = 8.;
/// A strip item (`h-6 px-1 gap-1`, `text-xs leading-4`, a 14 px icon,
/// `ComposerWorkspaceStatus.tsx`).
const STRIP_ITEM: f32 = 24.;
const STRIP_TEXT: f32 = 13.;
const STRIP_LINE: f32 = 16.;
/// How long a copied failure shows as copied (`StatusBlocks.tsx:440-445`).
const COPIED_FOR: Duration = Duration::from_secs(2);
/// How long a send waits to see its turn start before the queue gives up
/// on it and goes on (`SEND_CHAIN_MAX_WAIT_MS`, `chatStore.ts:1693`).
const LATCH_FOR: Duration = Duration::from_secs(180);
/// The queued strip (`QueuedMessagesStrip.tsx:327-345`): 12 px in from the
/// card, its top corners 16 px round, `px-3 pt-1.5 pb-5.5` with its last
/// 16 px tucked under the surface below (`-mb-4`), its list `gap-1` and
/// five rows tall before it scrolls (`max-h-32`).
const QUEUE_TOP: f32 = 6.;
/// The pill's list: `w-[min(25rem,calc(100vw-2rem))]`, `max-h-[24rem]`.
const AGENTS_MENU_WIDTH: f32 = 400.;
const AGENTS_MENU_MAX: f32 = 384.;
const QUEUE_BOTTOM: f32 = 22.;
const QUEUE_TUCK: f32 = 16.;
const QUEUE_MAX: f32 = 128.;
/// A queued row (`py-0.5 gap-1 text-sm`) and its 24 px buttons
/// (`size="icon-xs"`) with 14 and 16 px glyphs.
const QUEUE_BUTTON: f32 = 24.;
/// The attachment row (`ComposerChipRow`, `ChatComposer.tsx:618-637`):
/// `gap-2`, `pt-1 pb-2` pulled up by `-mt-1` so a tile's remove button is
/// not clipped, and three rows of tiles before it scrolls.
const CHIP_GAP: f32 = 8.;
const CHIP_ROW_MAX: f32 = 208.;
/// A tile (`ComposerAttachments.tsx:134-189`): a 180 by 56 file card or a
/// 56 px thumbnail, `rounded-xl`, with `p-2 gap-2` and a 36 px icon box.
const TILE_WIDTH: f32 = 180.;
const TILE_HEIGHT: f32 = 56.;
const TILE_RADIUS: f32 = 11.2;
const TILE_ICON_BOX: f32 = 36.;
const TILE_TEXT: f32 = 13.;
const TILE_LINE: f32 = 16.9;
/// The 24 px round remove button over a tile's top end corner (`-top-1
/// -right-1`).
const REMOVE: f32 = 24.;
const REMOVE_OVERHANG: f32 = 4.;
/// A failed upload's card (`w-60 px-2.5 py-2 gap-1.5 rounded-lg`,
/// `PendingAttachment.tsx:112-115`) and its link buttons, 19 px high with
/// their transparent border (`h-auto p-0`).
const FAILED_WIDTH: f32 = 240.;
const FAILED_LINK_HEIGHT: f32 = 18.9;
/// The rejection line under the tiles (`ComposerFeedbackRow`,
/// `ChatComposer.tsx:638-658`): `text-sm`, `mx-3 pb-2`.
const FEEDBACK_TEXT: f32 = 13.;
const FEEDBACK_LINE: f32 = 16.9;
/// The add menu (`.composer-add-menu`, `ComposerAddMenu.tsx:136-152`,
/// `index.css:412-437`): the card's width, 6 px above it, 16 px corners;
/// its heading `px-2 py-1 text-xs leading-4`, its rows 24 px high.
const ADD_MENU_OFFSET: f32 = 6.;
const ADD_MENU_RADIUS: f32 = 16.;
const ADD_HEADING_TEXT: f32 = 12.;
const ADD_HEADING_LINE: f32 = 16.;
const ADD_ROW: f32 = 24.;
const ADD_ROW_LINE: f32 = 20.;
/// The model menu's width (`w-[17.5rem]`, `HarnessMenuRow.tsx:4-7`).
const MODEL_MENU_WIDTH: f32 = 280.;
const MODEL_ROW_TEXT: f32 = 13.;
const MODEL_ROW_LINE: f32 = 20.;

gpui_kit::actions!(
    omnigent_native,
    [
        /// Interrupts the agent's turn: Esc in the composer, as the official
        /// one takes it (`ChatPage.tsx:4495-4499`).
        Interrupt
    ]
);

/// The composer's key context, where Esc interrupts the turn.
pub const KEY_CONTEXT: &str = "Composer";

pub enum ComposerEvent {
    /// The server no longer accepts the sign-in the message was sent with.
    SignInEnded(Box<SignInEnded>),
    /// New session's Start was pressed, or Enter typed, with nothing
    /// blocking it.
    Start,
    /// The server took a model choice: its answer names the override.
    ModelTaken(Box<SessionSnapshot>),
    /// The viewer picked a sub-agent in the pill's list.
    OpenSession(String),
}

/// Draws one of New session's controls into the composer.
pub type Slot = Rc<dyn Fn(&mut Window, &mut App) -> AnyElement>;

/// Why Start is off: `Some` with the hint its tooltip gives, or `None` when
/// it is off with nothing to say (`submitBlocker`, `NewChatDialog.tsx:5831-5921`).
pub type StartBlock = Option<Option<SharedString>>;

/// Asks what holds Start back, given whether the draft is a message.
pub type Blocker = Rc<dyn Fn(bool, &App) -> StartBlock>;

/// What New session puts into the composer: its controls in place of the
/// session's, and what holds Start back, asked with whether the draft is a
/// message.
#[derive(Clone)]
pub struct Landing {
    pub strip: Slot,
    pub host: Slot,
    pub agent: Slot,
    pub blocker: Blocker,
}

/// A send that failed, shown in the transcript as the official error card
/// (`makeClientErrorBlock`, `chatStore.ts:10966-10974`; `ErrorBanner`,
/// `StatusBlocks.tsx:503-790`). It stays until dismissed, as the official
/// card does.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SendFailure {
    pub id: u64,
    pub headline: String,
    pub message: String,
    /// The number of transcript rows above it, approval cards not counted:
    /// a pending card moves into its turn once answered.
    pub after: usize,
    /// Unfolded to its message.
    pub open: bool,
    /// The draft's own failure, which the card's Retry sends again; a
    /// queued follow-up's is retried from its row.
    pub retry: bool,
    /// Its message was just copied.
    pub copied: bool,
}

/// A draft lifted out of a composer: its text and its files.
pub struct Draft {
    pub text: String,
    attachments: Vec<Attachment>,
    pasted: HashMap<u64, Arc<Image>>,
}

impl Draft {
    /// A draft of `text` alone.
    pub fn from_text(text: String) -> Self {
        Self {
            text,
            attachments: Vec::new(),
            pasted: HashMap::new(),
        }
    }

    /// The files' names, in the order they were added.
    pub fn file_names(&self) -> Vec<String> {
        self.attachments.iter().map(|a| a.name.clone()).collect()
    }

    pub fn has_files(&self) -> bool {
        !self.attachments.is_empty()
    }

    /// Each file's name, type and where its bytes are, in order.
    pub fn files(&self) -> Vec<(String, String, Source)> {
        self.attachments
            .iter()
            .map(|a| (a.name.clone(), a.mime.clone(), a.source.clone()))
            .collect()
    }
}

/// Why an attachment did not reach the server.
enum UploadError {
    /// Its file could not be read.
    Read,
    Refused(LoadError),
}

/// The open session's composer: the official message box at the foot of the
/// transcript. It sends to its session only, keeps the draft until the
/// server has taken it, and keeps it, with an error card in the transcript,
/// when the send fails, so Send tries again. The shell keeps one per session,
/// so a draft and a send in flight outlive switching to another session
/// (`draftKey`, `ChatPage.tsx:4612`).
pub struct Composer {
    source: SessionSource,
    session_id: String,
    input: Entity<TextareaState>,
    context: SessionContext,
    /// How many sends the server has taken.
    accepted: u64,
    /// The attempt the server has not answered yet.
    sending: Option<Attempt>,
    /// The last attempt that failed, which a retry of the same text repeats.
    failed: Option<Attempt>,
    failures: Vec<SendFailure>,
    next_failure: u64,
    /// The draft's files, in the order they were added.
    attachments: Vec<Attachment>,
    next_attachment: u64,
    /// Pasted images, decoded once for their thumbnails.
    pasted: HashMap<u64, Arc<Image>>,
    /// Why the files last offered were not attached.
    rejections: Vec<Rejection>,
    /// The add menu is open; `Some(true)` with its row highlighted, as a
    /// menu opened from the keyboard starts.
    add_menu: Option<bool>,
    add_menu_focus: FocusHandle,
    /// The model menu is open.
    model_menu: bool,
    /// The sub-agent pill's list is open.
    agents_menu: bool,
    model_menu_focus: FocusHandle,
    /// The model choice the server has not answered yet.
    choosing: Option<String>,
    /// Why the server refused the last model choice.
    model_refused: Option<String>,
    _choose: Option<Task<()>>,
    card_width: Pixels,
    /// New session's controls, when this is its composer.
    landing: Option<Landing>,
    /// The composer of a session still being created: read only, its agent
    /// working, nothing to send or interrupt yet.
    pending: bool,
    _send: Option<Task<()>>,
    /// Follow-ups waiting for the session to be free.
    queue: Queue,
    /// Where the last accepted send stands: the queue waits for the turn it
    /// started to run and end, one message a turn.
    latch: Latch,
    _dispatch: Option<Task<()>>,
    _latch_timeout: Option<Task<()>>,
    /// The interrupt the server has not answered yet.
    interrupting: Option<Task<()>>,
    _pick: Option<Task<()>>,
    _copied_reset: Option<Task<()>>,
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<ComposerEvent> for Composer {}

/// Whose message an attempt sends.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Origin {
    Draft,
    Queued(u64),
}

/// The turn an accepted send started, as the queue waits on it
/// (`sendLatchedAt`, `chatStore.ts:2785-2795`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Latch {
    #[default]
    Free,
    /// Taken, its turn not seen running yet.
    Sent,
    /// Its turn runs.
    Running,
}

impl Composer {
    pub fn new(
        source: SessionSource,
        session_id: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let input = cx.new(|cx| {
            TextareaState::new(window, cx)
                .auto_grow(1, INPUT_MAX_ROWS)
                .submit_on_enter(true)
                .placeholder(shared(t!("composer.placeholder")))
        });
        let subscriptions =
            vec![
                cx.subscribe_in(&input, window, |this, _, event: &InputEvent, window, cx| {
                    match event {
                        InputEvent::PressEnter {
                            shift: false,
                            secondary: true,
                        } => this.send_queued(window, cx),
                        InputEvent::PressEnter { shift: false, .. } => this.send(window, cx),
                        InputEvent::Change => {
                            this.rejections.clear();
                            this.model_refused = None;
                            cx.notify()
                        }
                        _ => {}
                    }
                }),
            ];
        Self {
            source,
            session_id,
            input,
            context: SessionContext::default(),
            accepted: 0,
            sending: None,
            failed: None,
            failures: Vec::new(),
            next_failure: 0,
            attachments: Vec::new(),
            next_attachment: 0,
            pasted: HashMap::new(),
            rejections: Vec::new(),
            add_menu: None,
            add_menu_focus: cx.focus_handle(),
            model_menu: false,
            agents_menu: false,
            model_menu_focus: cx.focus_handle(),
            choosing: None,
            model_refused: None,
            _choose: None,
            card_width: px(COLUMN_WIDTH),
            landing: None,
            pending: false,
            _send: None,
            queue: Queue::default(),
            latch: Latch::Free,
            _dispatch: None,
            _latch_timeout: None,
            interrupting: None,
            _pick: None,
            _copied_reset: None,
            _subscriptions: subscriptions,
        }
    }

    /// New session's composer: its placeholder, its controls in place of
    /// the session's, and Start in place of Send
    /// (`NewChatDialog.tsx:8540-8563`).
    pub fn landing(
        source: SessionSource,
        landing: Landing,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let mut composer = Self::new(source, String::new(), window, cx);
        composer.input.update(cx, |input, cx| {
            input.set_placeholder(shared(t!("new_session.placeholder")), window, cx)
        });
        composer.landing = Some(landing);
        composer
    }

    /// Words the empty message box with `placeholder`, as New session does
    /// inside a project.
    /// The composer of a session that is still being created, as the
    /// official temp view shows it: the queued placeholder and the stop
    /// button of a working agent, with nothing to type, attach or stop
    /// until the server names the session (`ChatPage.tsx`, `temp:` routes).
    pub fn pending(
        source: SessionSource,
        context: SessionContext,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let mut composer = Self::new(source, String::new(), window, cx);
        composer.pending = true;
        composer.set_context(context, window, cx);
        composer
    }

    pub fn set_placeholder(
        &mut self,
        placeholder: SharedString,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.input.update(cx, |input, cx| {
            input.set_placeholder(placeholder, window, cx)
        });
    }

    /// Why Start is off now, on New session's composer.
    pub fn start_block(&self, cx: &App) -> StartBlock {
        let landing = self.landing.as_ref()?;
        (landing.blocker)(self.has_draft(cx), cx)
    }

    pub fn session_id(&self) -> &str {
        &self.session_id
    }

    /// The draft as typed.
    pub fn draft(&self, cx: &App) -> String {
        self.input.read(cx).value().to_string()
    }

    /// Lifts the draft out of the box: its text and files, leaving the box
    /// empty. New session's Start hands it to the session it creates, and
    /// gets it back if the server refuses the create.
    pub fn take_draft(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Draft {
        let text = self.draft(cx);
        self.input
            .update(cx, |input, cx| input.set_value("", window, cx));
        self.rejections.clear();
        self.add_menu = None;
        cx.notify();
        Draft {
            text,
            attachments: std::mem::take(&mut self.attachments),
            pasted: std::mem::take(&mut self.pasted),
        }
    }

    /// Puts `draft` into the box, after anything it holds.
    pub fn put_draft(&mut self, draft: Draft, window: &mut Window, cx: &mut Context<Self>) {
        let Draft {
            text,
            attachments,
            mut pasted,
        } = draft;
        let mut value = self.draft(cx);
        value.push_str(&text);
        self.input
            .update(cx, |input, cx| input.set_value(value, window, cx));
        for mut attachment in attachments {
            let key = self.next_attachment;
            self.next_attachment += 1;
            if let Some(image) = pasted.remove(&attachment.key) {
                self.pasted.insert(key, image);
            }
            attachment.key = key;
            self.attachments.push(attachment);
        }
        cx.notify();
    }

    /// A send is waiting for the server's answer.
    pub fn is_sending(&self) -> bool {
        self.sending.is_some()
    }

    /// How many sends the server has taken, so the page can tell when one
    /// more was taken.
    pub fn accepted(&self) -> u64 {
        self.accepted
    }

    pub fn failures(&self) -> &[SendFailure] {
        &self.failures
    }

    /// The transcript's rows changed under the failures: each now shows
    /// after `place` of the rows it showed after.
    pub fn move_failures(&mut self, place: impl Fn(usize) -> usize) {
        for failure in &mut self.failures {
            failure.after = place(failure.after);
        }
    }

    /// Puts the keyboard in the message box, as the official composer does
    /// when a session opens (`ChatPage.tsx:3052`).
    pub fn focus(&self, window: &mut Window, cx: &mut App) {
        self.input.update(cx, |input, cx| input.focus(window, cx));
    }

    /// What the session shows now, from its transcript. The box's
    /// placeholder follows whether the viewer may write, then whether a
    /// request waits for an answer, then whether the agent works
    /// (`ChatPage.tsx:4723-4735`).
    pub fn set_context(
        &mut self,
        context: SessionContext,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.context == context {
            return;
        }
        if context.sub_agents.is_empty() {
            self.agents_menu = false;
        }
        let shown =
            |context: &SessionContext| (context.read_only, context.waiting, context.working);
        if shown(&self.context) != shown(&context) {
            let placeholder = match shown(&context) {
                (Some(ReadOnly::Closed), _, _) => t!("composer.placeholder_closed"),
                (Some(ReadOnly::SubAgent), _, _) => t!("composer.placeholder_sub_agent"),
                (Some(ReadOnly::Viewer), _, _) => t!("composer.placeholder_read_only"),
                (None, true, _) => t!("composer.placeholder_waiting"),
                (None, false, true) => t!("composer.placeholder_working"),
                (None, false, false) => t!("composer.placeholder"),
            };
            self.input.update(cx, |input, cx| {
                input.set_placeholder(shared(placeholder), window, cx)
            });
        }
        self.context = context;
        self.latch = match (self.latch, self.context.running) {
            (Latch::Sent, true) => Latch::Running,
            (Latch::Running, false) => Latch::Free,
            (latch, _) => latch,
        };
        if self.latch == Latch::Free {
            self._latch_timeout = None;
        }
        self.flush(window, cx);
        cx.notify();
    }

    /// The draft's files, in the order they were added.
    pub fn attachments(&self) -> &[Attachment] {
        &self.attachments
    }

    /// Whether the keyboard is in the message box.
    pub fn is_focused(&self, window: &Window, cx: &App) -> bool {
        self.input
            .read(cx)
            .focus_handle(cx)
            .contains_focused(window, cx)
    }

    /// Whether the draft is a message: text, or a file (`hasDraft`,
    /// `ChatPage.tsx:3412-3413`).
    pub fn has_draft(&self, cx: &App) -> bool {
        is_message(&self.draft(cx)) || !self.attachments.is_empty()
    }

    /// Whether Send would send now: a message, no send in flight and no
    /// request waiting for its answer above. A working agent takes it as a
    /// steer, or it waits in the queue.
    fn can_send(&self, cx: &App) -> bool {
        self.sending.is_none() && !self.context.waiting && self.has_draft(cx)
    }

    /// Sends the draft to the session: every file first, one at a time in
    /// the order they were added, then the message that names them. The
    /// draft stays until the server takes it; a second press while it is on
    /// its way does nothing.
    pub fn send(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.landing.is_some() {
            if self.start_block(cx).is_none() {
                cx.emit(ComposerEvent::Start);
            }
            return;
        }
        if !self.can_send(cx) {
            return;
        }
        let queued = !self.queue.is_empty();
        if should_queue(false, self.context.running, queued) {
            self.enqueue(window, cx);
            return;
        }
        let keys: Vec<u64> = self.attachments.iter().map(|a| a.key).collect();
        let attempt = Attempt::for_draft(&self.draft(cx), &keys, self.failed.as_ref());
        self.post(attempt, Origin::Draft, window, cx);
    }

    /// Ctrl+Enter: while a turn runs, the draft waits in the queue for it
    /// to end rather than steering it (`ChatPage.tsx:4438-4452`); otherwise
    /// it sends as Send does.
    pub fn send_queued(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.landing.is_some() || !self.can_send(cx) {
            self.send(window, cx);
            return;
        }
        if should_queue(true, self.context.running, !self.queue.is_empty()) {
            self.enqueue(window, cx);
        } else {
            self.send(window, cx);
        }
    }

    /// The follow-ups waiting in the strip, head first.
    pub fn queued(&self) -> &[Queued] {
        self.queue.items()
    }

    /// Moves the draft into the queue, under the failed attempt's id when
    /// it is that message unchanged, and empties the box.
    fn enqueue(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let keys: Vec<u64> = self.attachments.iter().map(|a| a.key).collect();
        let attempt = Attempt::for_draft(&self.draft(cx), &keys, self.failed.take().as_ref());
        let files = std::mem::take(&mut self.attachments);
        self.input
            .update(cx, |input, cx| input.set_value("", window, cx));
        self.rejections.clear();
        self.add_menu = None;
        self.queue.push(attempt, files);
        self.flush(window, cx);
        cx.notify();
    }

    /// Sends the queue's head when the session is free: no turn runs, the
    /// last accepted send's turn has ended, and nothing else is on its way
    /// (`maybeFlushQueuedHead`, `chatStore.ts:2775-2805`). A failed head
    /// waits for Retry.
    fn flush(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.landing.is_some()
            || self.pending
            || self.context.running
            || self.context.read_only.is_some()
            || self.sending.is_some()
            || self.latch != Latch::Free
        {
            return;
        }
        if let Some(id) = self.queue.ready_head() {
            self.dispatch(id, window, cx);
        }
    }

    fn dispatch(&mut self, id: u64, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(attempt) = self.queue.start(id) {
            self.post(attempt, Origin::Queued(id), window, cx);
        }
    }

    /// Whether the queued `id` can go out now: nothing else is on its way.
    pub fn can_steer(&self, id: u64) -> bool {
        self.sending.is_none()
            && !self.queue.is_sending()
            && self.context.read_only.is_none()
            && self.queue.get(id).is_some()
    }

    /// The row's Send now, or Retry once it failed: sends `id` at once,
    /// into the running turn (`steerMessage`, `chatStore.ts:2681-2696`).
    pub fn steer(&mut self, id: u64, window: &mut Window, cx: &mut Context<Self>) {
        if self.can_steer(id) {
            self.dispatch(id, window, cx);
        }
    }

    /// The row's Edit: takes `id` out of the queue into the box, in place
    /// of the draft, as the official one does (`ChatPage.tsx:4612-4621`).
    pub fn edit_queued(&mut self, id: u64, window: &mut Window, cx: &mut Context<Self>) {
        if self.sending.is_some() {
            return;
        }
        let Some(item) = self.queue.remove(id) else {
            return;
        };
        for old in std::mem::take(&mut self.attachments) {
            self.pasted.remove(&old.key);
        }
        self.attachments = item.files;
        self.failed = item.failed.then_some(item.attempt.clone());
        self.input.update(cx, |input, cx| {
            input.set_value(item.attempt.text.clone(), window, cx);
            input.focus(window, cx);
        });
        self.flush(window, cx);
        cx.notify();
    }

    /// The row's Remove.
    pub fn remove_queued(&mut self, id: u64, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(item) = self.queue.remove(id) {
            for file in &item.files {
                self.pasted.remove(&file.key);
            }
        }
        self.flush(window, cx);
        cx.notify();
    }

    fn file(&self, key: u64) -> Option<&Attachment> {
        self.attachments
            .iter()
            .find(|a| a.key == key)
            .or_else(|| self.queue.file(key))
    }

    fn file_mut(&mut self, key: u64) -> Option<&mut Attachment> {
        match self.attachments.iter().position(|a| a.key == key) {
            Some(at) => self.attachments.get_mut(at),
            None => self.queue.file_mut(key),
        }
    }

    /// Whether the turn can be interrupted now: the agent works and the
    /// viewer may write to the session (`canStopResponse`,
    /// `stopResponse.ts:12-15`).
    pub fn can_interrupt(&self) -> bool {
        self.context.working && self.context.read_only.is_none()
    }

    /// Asks the server to interrupt the agent's turn, for the stop button
    /// and Esc alike. Nothing changes here when the server takes it: the
    /// turn ends when the session's stream says so. A press while an
    /// interrupt is on its way sends nothing more; a failed one shows
    /// nothing, as the official composer's (`chatStore.ts:3906-3916`).
    pub fn interrupt(&mut self, cx: &mut Context<Self>) {
        if !self.can_interrupt() || self.interrupting.is_some() || self.pending {
            return;
        }
        let (source, id) = (self.source.clone(), self.session_id.clone());
        let post = cx.background_spawn(async move { source.interrupt(&id) });
        self.interrupting = Some(cx.spawn(async move |this, cx| {
            let result = post.await;
            this.update(cx, |this, cx| {
                this.interrupting = None;
                if let Err(LoadError::Ended(ended)) = result {
                    cx.emit(ComposerEvent::SignInEnded(ended));
                }
            })
            .ok();
        }));
    }

    /// Esc: interrupts the turn, unless the add menu is open, which takes
    /// it to close, there is no turn to interrupt, or the box is empty
    /// while a question prompt waits, which takes it to cancel.
    fn interrupt_key(&mut self, _: &Interrupt, _: &mut Window, cx: &mut Context<Self>) {
        let asked = self.context.asks && !self.has_draft(cx);
        if self.add_menu.is_some() || !self.can_interrupt() || asked {
            cx.propagate();
            return;
        }
        self.interrupt(cx);
    }

    /// Whether the failure `id` offers to send its message again: it is the
    /// newest, its message was never taken, and Send would send the draft
    /// now, so there is something to send.
    pub fn can_retry(&self, id: u64, cx: &App) -> bool {
        self.failed.is_some()
            && self.can_send(cx)
            && self
                .failures
                .last()
                .is_some_and(|failure| failure.id == id && failure.retry)
    }

    /// Sends the draft again after a failure: unchanged, it goes under the
    /// same stable id, so the server stores it once however many tries
    /// reach it. Files already uploaded are not uploaded again.
    pub fn retry(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.send(window, cx);
    }

    fn post(
        &mut self,
        attempt: Attempt,
        origin: Origin,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if origin == Origin::Draft {
            self.sending = Some(attempt.clone());
            self.add_menu = None;
        }
        for key in &attempt.attachments {
            if let Some(attachment) = self.file_mut(*key)
                && matches!(attachment.upload, Upload::Failed(_))
            {
                attachment.upload = Upload::Pending;
            }
        }
        cx.notify();
        let (source, id) = (self.source.clone(), self.session_id.clone());
        let task = cx.spawn_in(window, async move |this, cx| {
            for &key in &attempt.attachments {
                let Ok(job) = this.update(cx, |this, cx| this.start_upload(key, cx)) else {
                    return;
                };
                let Some((name, mime, file)) = job else {
                    continue;
                };
                let upload = {
                    let (source, id) = (source.clone(), id.clone());
                    cx.background_spawn(async move {
                        let bytes = file.read().map_err(|_| UploadError::Read)?;
                        source
                            .upload_file(&id, &name, &mime, &bytes)
                            .map_err(UploadError::Refused)
                    })
                };
                let result = upload.await;
                let uploaded = this
                    .update(cx, |this, cx| {
                        this.finish_upload(key, &attempt, origin, result, cx)
                    })
                    .unwrap_or(false);
                if !uploaded {
                    return;
                }
            }
            let Ok(content) = this.update(cx, |this, _| this.content(&attempt)) else {
                return;
            };
            let Some(content) = content else {
                this.update(cx, |this, cx| {
                    match origin {
                        Origin::Draft => this.sending = None,
                        Origin::Queued(id) => this.queue.failed(id),
                    }
                    cx.notify();
                })
                .ok();
                return;
            };
            let post = {
                let (source, id, stable_id) =
                    (source.clone(), id.clone(), attempt.stable_id.clone());
                cx.background_spawn(async move { source.send_message(&id, &content, &stable_id) })
            };
            let result = post.await;
            this.update_in(cx, |this, window, cx| {
                this.answered(attempt, origin, result, window, cx)
            })
            .ok();
        });
        match origin {
            Origin::Draft => self._send = Some(task),
            Origin::Queued(_) => self._dispatch = Some(task),
        }
    }

    /// Marks the attachment `key` as uploading and hands back what to send,
    /// or `None` when the server already has it.
    fn start_upload(
        &mut self,
        key: u64,
        cx: &mut Context<Self>,
    ) -> Option<(String, String, Source)> {
        let attachment = self.file_mut(key)?;
        if !attachment.needs_upload() {
            return None;
        }
        attachment.upload = Upload::Uploading;
        cx.notify();
        Some((
            attachment.name.clone(),
            attachment.mime.clone(),
            attachment.source.clone(),
        ))
    }

    /// Records one upload's outcome. A failed upload ends the attempt: no
    /// message goes out, and the draft stays whole, its failed file showing
    /// why, for Send or the file's Retry to try again. As the official
    /// parked upload, it adds no error card to the transcript
    /// (`chatStore.ts:3686-3690`).
    fn finish_upload(
        &mut self,
        key: u64,
        attempt: &Attempt,
        origin: Origin,
        result: Result<UploadedFile, UploadError>,
        cx: &mut Context<Self>,
    ) -> bool {
        let problem = match result {
            Ok(file) => {
                if let Some(attachment) = self.file_mut(key) {
                    attachment.uploaded(&file);
                }
                cx.notify();
                return true;
            }
            Err(UploadError::Read) => {
                let name = self.file(key).map(|a| a.name.clone()).unwrap_or_default();
                SendProblem::Failed(t!("composer.read_failed", name = name).to_string())
            }
            Err(UploadError::Refused(error)) => {
                if let LoadError::Ended(ended) = &error {
                    cx.emit(ComposerEvent::SignInEnded(ended.clone()));
                }
                SendProblem::from_error(&error)
            }
        };
        if let Some(attachment) = self.file_mut(key) {
            attachment.upload = Upload::Failed(problem.reason());
        }
        match origin {
            Origin::Draft => {
                self.sending = None;
                self.failed = Some(attempt.clone());
            }
            Origin::Queued(id) => {
                self.queue.failed(id);
                self.add_failure(problem, false);
            }
        }
        cx.notify();
        false
    }

    /// The message's content: every file of the attempt as the server
    /// stored it, then the text when there is some (`chatStore.ts:3314-3317`).
    /// `None` if a file has no upload, so a message never goes out without
    /// one of its files.
    fn content(&self, attempt: &Attempt) -> Option<Vec<InputBlock>> {
        let mut content = attempt
            .attachments
            .iter()
            .map(|key| self.file(*key).and_then(Attachment::block))
            .collect::<Option<Vec<_>>>()?;
        if is_message(&attempt.text) {
            content.push(InputBlock::InputText {
                text: attempt.text.clone(),
            });
        }
        Some(content)
    }

    fn answered(
        &mut self,
        attempt: Attempt,
        origin: Origin,
        result: Result<PostedEvent, LoadError>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if origin == Origin::Draft {
            self.sending = None;
        }
        let problem = match result {
            Ok(posted) if !posted.denied => None,
            Ok(_) => Some(SendProblem::Denied),
            Err(error) => {
                if let LoadError::Ended(ended) = &error {
                    cx.emit(ComposerEvent::SignInEnded(ended.clone()));
                }
                Some(SendProblem::from_error(&error))
            }
        };
        let taken = problem.is_none();
        match (problem, origin) {
            (None, Origin::Draft) => {
                self.failed = None;
                if self.draft(cx) == attempt.text {
                    self.input
                        .update(cx, |input, cx| input.set_value("", window, cx));
                }
                self.attachments
                    .retain(|a| !attempt.attachments.contains(&a.key));
            }
            (None, Origin::Queued(id)) => {
                self.queue.accepted(id);
            }
            (Some(problem), Origin::Draft) => self.fail(attempt.clone(), problem, cx),
            (Some(problem), Origin::Queued(id)) => {
                self.queue.failed(id);
                self.add_failure(problem, false);
            }
        }
        if taken {
            self.accepted += 1;
            self.pasted
                .retain(|key, _| !attempt.attachments.contains(key));
            self.latch(window, cx);
        }
        self.flush(window, cx);
        cx.notify();
    }

    /// Offers the files at `paths` to the draft, as the picker, a drop or a
    /// paste names them. Those that pass the official checks join the draft;
    /// the others are named in a line under it.
    pub fn add_paths(&mut self, paths: Vec<PathBuf>, cx: &mut Context<Self>) {
        if self.sending.is_some() || self.pending || paths.is_empty() {
            return;
        }
        let read = cx.background_spawn(async move {
            paths
                .into_iter()
                .map(Candidate::from_path)
                .collect::<Vec<_>>()
        });
        cx.spawn(async move |this, cx| {
            let candidates = read.await;
            this.update(cx, |this, cx| this.add(candidates, cx)).ok();
        })
        .detach();
    }

    /// Adds what passes the checks and names what does not
    /// (`addFiles`, `useComposerAttachments.ts`).
    fn add(&mut self, candidates: Vec<Candidate>, cx: &mut Context<Self>) {
        if self.sending.is_some() {
            return;
        }
        self.rejections.clear();
        for candidate in candidates {
            match candidate.check() {
                Ok(_) => {
                    let key = self.next_attachment;
                    self.next_attachment += 1;
                    if let Source::Bytes(bytes) = &candidate.source
                        && let Some(format) = ImageFormat::from_mime_type(&candidate.mime)
                    {
                        self.pasted
                            .insert(key, Arc::new(Image::from_bytes(format, bytes.to_vec())));
                    }
                    self.attachments.push(Attachment::new(key, candidate));
                }
                Err(rejection) => self.rejections.push(rejection),
            }
        }
        cx.notify();
    }

    /// Takes a paste of images or files into the draft instead of the text
    /// box (`onPaste`, `useComposerAttachments.ts`). Text pastes as text.
    fn paste(&mut self, item: &ClipboardItem, cx: &mut Context<Self>) -> bool {
        if self.pending {
            return true;
        }
        let mut images = Vec::new();
        let mut paths = Vec::new();
        for entry in item.entries() {
            match entry {
                ClipboardEntry::Image(image) => images.push(Candidate::pasted_image(
                    image.format.mime_type(),
                    image.bytes.clone(),
                )),
                ClipboardEntry::ExternalPaths(external) => {
                    paths.extend(external.paths().iter().cloned())
                }
                _ => {}
            }
        }
        if images.is_empty() && paths.is_empty() {
            return false;
        }
        if !images.is_empty() {
            self.add(images, cx);
        }
        self.add_paths(paths, cx);
        true
    }

    /// Takes a file out of the draft, and the rejection line with it
    /// (`removeFile`, `useComposerAttachments.ts`).
    pub fn remove_attachment(&mut self, key: u64, cx: &mut Context<Self>) {
        if self.sending.is_some() {
            return;
        }
        self.attachments.retain(|a| a.key != key);
        self.pasted.remove(&key);
        self.rejections.clear();
        cx.notify();
    }

    /// Opens or closes the model menu, which offers only the models the
    /// server lists for the session's harness.
    fn toggle_model_menu(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.model_menu || !self.can_choose_model() {
            self.close_model_menu(window, cx);
            return;
        }
        self.model_menu = true;
        self.model_menu_focus.focus(window, cx);
        cx.notify();
    }

    fn close_model_menu(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if std::mem::take(&mut self.model_menu) {
            self.focus(window, cx);
        }
        cx.notify();
    }

    fn model_menu_key(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if event.keystroke.key == "escape" {
            self.close_model_menu(window, cx);
            cx.stop_propagation();
        }
    }

    fn can_choose_model(&self) -> bool {
        self.context.model.choosable()
            && self.context.read_only.is_none()
            && !self.pending
            && self.landing.is_none()
    }

    /// Asks the server to run the session's next turn on the option `id`
    /// (`PATCH /v1/sessions/{id}`, `chatStore.ts:4318-4372`). The turn under
    /// way keeps its model; the chip shows the choice as pending once the
    /// server takes it. A refusal leaves the model as it was and says why.
    fn choose_model(&mut self, id: String, window: &mut Window, cx: &mut Context<Self>) {
        self.close_model_menu(window, cx);
        if self.choosing.is_some() || self.context.model.selected() == Some(id.as_str()) {
            return;
        }
        self.model_refused = None;
        self.choosing = Some(id.clone());
        let (source, session) = (self.source.clone(), self.session_id.clone());
        let patch = cx.background_spawn(async move { source.set_model(&session, &id) });
        self._choose = Some(cx.spawn(async move |this, cx| {
            let result = patch.await;
            this.update(cx, |this, cx| {
                this.choosing = None;
                match result {
                    Ok(snapshot) => cx.emit(ComposerEvent::ModelTaken(Box::new(snapshot))),
                    Err(LoadError::Ended(ended)) => cx.emit(ComposerEvent::SignInEnded(ended)),
                    Err(error) => this.model_refused = Some(error.message()),
                }
                cx.notify();
            })
            .ok();
        }));
        cx.notify();
    }

    /// Opens or closes the add menu. The open menu takes the keyboard:
    /// Enter picks its row, the arrows highlight it, Escape closes it.
    fn toggle_add_menu(&mut self, keyboard: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.add_menu.is_some() || self.sending.is_some() {
            self.close_add_menu(window, cx);
            return;
        }
        self.add_menu = Some(keyboard);
        self.add_menu_focus.focus(window, cx);
        cx.notify();
    }

    fn close_add_menu(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.add_menu.take().is_some() {
            self.focus(window, cx);
        }
        cx.notify();
    }

    fn add_menu_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        match event.keystroke.key.as_str() {
            "enter" | "space" => self.pick_files(window, cx),
            "escape" => self.close_add_menu(window, cx),
            "up" | "down" | "home" | "end" => {
                self.add_menu = Some(true);
                cx.notify();
            }
            _ => return,
        }
        cx.stop_propagation();
    }

    /// Opens the platform's file chooser for any number of files, as
    /// "Files and images" opens the official picker. GPUI's chooser takes no
    /// type filter, so the checks run once the files are chosen.
    fn pick_files(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.context.read_only.is_some() {
            return;
        }
        self.close_add_menu(window, cx);
        let chosen = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: true,
            prompt: None,
        });
        self._pick = Some(cx.spawn(async move |this, cx| match chosen.await {
            Ok(Ok(Some(paths))) => {
                this.update(cx, |this, cx| this.add_paths(paths, cx)).ok();
            }
            Ok(Err(error)) => eprintln!("omnigent: the file chooser did not open: {error:#}"),
            _ => {}
        }));
    }

    fn fail(&mut self, attempt: Attempt, problem: SendProblem, cx: &mut Context<Self>) {
        self.failed = Some(attempt);
        self.add_failure(problem, true);
        cx.notify();
    }

    /// A send was taken: the queue waits for the turn it starts to run and
    /// end, or for `LATCH_FOR` if that is never seen.
    fn latch(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.context.running {
            self.latch = Latch::Running;
        } else if self.latch == Latch::Free {
            self.latch = Latch::Sent;
        }
        self._latch_timeout = Some(cx.spawn_in(window, async move |this, cx| {
            cx.background_executor().timer(LATCH_FOR).await;
            this.update_in(cx, |this, window, cx| {
                this.latch = Latch::Free;
                this.flush(window, cx);
            })
            .ok();
        }));
    }

    /// Adds the error card for a failed send to the transcript; `retry`
    /// when it is the draft's, whose card sends it again.
    fn add_failure(&mut self, problem: SendProblem, retry: bool) {
        let headline = match problem.code() {
            RUNNER_UNAVAILABLE => t!("composer.runner_unavailable"),
            _ => t!("composer.send_failed"),
        }
        .to_string();
        let message = problem.reason();
        self.failures.push(SendFailure {
            id: self.next_failure,
            headline,
            message,
            after: self.context.rows,
            open: false,
            retry,
            copied: false,
        });
        self.next_failure += 1;
    }

    /// Unfolds or folds the failure `id` to its message.
    pub fn toggle_failure(&mut self, id: u64, cx: &mut Context<Self>) {
        if let Some(failure) = self.failures.iter_mut().find(|f| f.id == id) {
            failure.open = !failure.open;
            cx.notify();
        }
    }

    pub fn dismiss_failure(&mut self, id: u64, cx: &mut Context<Self>) {
        self.failures.retain(|failure| failure.id != id);
        cx.notify();
    }

    /// Copies the failure's message, and shows it copied for 2 s.
    pub fn copy_failure(&mut self, id: u64, cx: &mut Context<Self>) {
        let Some(failure) = self.failures.iter_mut().find(|f| f.id == id) else {
            return;
        };
        cx.write_to_clipboard(ClipboardItem::new_string(failure.message.clone()));
        failure.copied = true;
        self._copied_reset = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(COPIED_FOR).await;
            this.update(cx, |this, cx| {
                for failure in &mut this.failures {
                    failure.copied = false;
                }
                cx.notify();
            })
            .ok();
        }));
        cx.notify();
    }

    /// The + button and, while it is open, its menu above the card
    /// (`ComposerAddMenu`, `ComposerAddMenu.tsx:180-376`). The menu holds the
    /// one entry of #14: "Files and images", greyed out for a viewer who
    /// cannot write to the session while the + stays live
    /// (`attachDisabled`, `ChatPage.tsx:4902-4906`).
    fn render_add(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let theme = cx.theme();
        let open = self.add_menu.is_some();
        Button::new("composer-add")
            .ghost()
            .disabled(self.sending.is_some())
            .accessibility_label(shared(t!("composer.add")))
            .w(px(CONTROL))
            .h(px(CONTROL))
            .rounded(px(8.))
            .map(|button| {
                if open {
                    button.bg(theme.muted).text_color(theme.foreground)
                } else {
                    button.text_color(theme.muted_foreground)
                }
            })
            .icon(Icon::new(IconName::Plus).size(px(16.)))
            .on_click(cx.listener(|this, event: &ClickEvent, window, cx| {
                this.toggle_add_menu(event.is_keyboard(), window, cx)
            }))
    }

    /// The add menu, anchored 6 px above the card's start corner at the
    /// card's width.
    fn render_add_menu(&self, window: &Window, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let theme = cx.theme();
        let colors = AppColors::of(cx);
        let muted = theme.muted_foreground;
        let hover = theme.muted;
        let label = shared(t!("composer.files_and_images"));
        let rtl = l10n::is_rtl(cx);
        let attachable = self.context.read_only.is_none() && !self.pending;
        let highlighted = attachable && self.add_menu == Some(true);
        let menu = menu::surface("composer-add-menu".into(), 0., cx)
            .track_focus(&self.add_menu_focus)
            .on_key_down(cx.listener(Self::add_menu_key))
            .aria_label(shared(t!("composer.add")))
            .w(self.card_width)
            .rounded(px(ADD_MENU_RADIUS))
            .border_color(colors.composer_menu_border)
            .bg(colors.composer_menu)
            .text_color(theme.foreground)
            .child(
                v_flex()
                    .gap(px(2.))
                    .child(
                        div()
                            .px(px(8.))
                            .py(px(4.))
                            .text_size(px(ADD_HEADING_TEXT))
                            .line_height(px(ADD_HEADING_LINE))
                            .text_color(muted)
                            .child(shared(t!("composer.add"))),
                    )
                    .child(
                        l10n::row(cx)
                            .id("composer-add-files")
                            .test_support()
                            .role(Role::MenuItem)
                            .aria_label(label.clone())
                            .min_h(px(ADD_ROW))
                            .px(px(6.))
                            .py(px(2.))
                            .gap(px(8.))
                            .items_center()
                            .rounded(px(8.))
                            .text_size(px(TEXT))
                            .line_height(px(ADD_ROW_LINE))
                            .aria_selected(highlighted)
                            .when(highlighted, |row| row.bg(hover))
                            .when(attachable, |row| {
                                row.cursor_pointer().hover(move |row| row.bg(hover))
                            })
                            .when(!attachable, |row| row.opacity(0.5))
                            .child(
                                div()
                                    .size(px(16.))
                                    .flex_shrink_0()
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .child(lucide("paperclip").size(px(14.)).text_color(muted)),
                            )
                            .child(label)
                            .on_click(
                                cx.listener(|this, _, window, cx| this.pick_files(window, cx)),
                            )
                            .a11y_disabled(!attachable),
                    ),
            );
        div()
            .absolute()
            .inset_0()
            .child(menu::backdrop(
                "composer-add-backdrop",
                window,
                cx.listener(|this, _, window, cx| this.close_add_menu(window, cx)),
            ))
            .child(
                div()
                    .absolute()
                    .top(px(-ADD_MENU_OFFSET))
                    .inset_s(px(0.), cx)
                    .size_0()
                    .child(
                        deferred(
                            anchored()
                                .anchor(if rtl {
                                    gpui_kit::Anchor::BottomRight
                                } else {
                                    gpui_kit::Anchor::BottomLeft
                                })
                                .child(menu),
                        )
                        .with_priority(2),
                    ),
            )
    }

    /// The draft's files as the official tiles, between the text and the
    /// action row (`ComposerAttachments`, `ChatComposer.tsx:618-637`).
    fn render_attachments(&self, cx: &mut Context<Self>) -> Option<impl IntoElement + use<>> {
        if self.attachments.is_empty() {
            return None;
        }
        let tiles: Vec<AnyElement> = self
            .attachments
            .iter()
            .map(|attachment| self.render_tile(attachment, cx))
            .collect();
        Some(
            l10n::row(cx)
                .id("composer-attachments")
                .test_support()
                .role(Role::List)
                .flex_wrap()
                .items_start()
                .gap(px(CHIP_GAP))
                .px(px(INSET))
                .mt(px(-REMOVE_OVERHANG))
                .pt(px(REMOVE_OVERHANG))
                .pb(px(8.))
                .max_h(px(CHIP_ROW_MAX))
                .overflow_y_scroll()
                .children(tiles),
        )
    }

    /// One tile: an image's thumbnail, or a file's card with its icon, name
    /// and `TYPE · SIZE`, and the remove button over its corner
    /// (`AttachmentTile`, `ComposerAttachments.tsx:134-189`). While the
    /// draft is on its way the tile cannot be removed, and the file being
    /// uploaded shows the busy state.
    fn render_tile(&self, attachment: &Attachment, cx: &mut Context<Self>) -> AnyElement {
        if let Upload::Failed(reason) = &attachment.upload {
            return self.render_failed_tile(attachment, reason, cx);
        }
        let theme = cx.theme();
        let muted = theme.muted_foreground;
        let key = attachment.key;
        let name = attachment.name.clone();
        let status = if attachment.upload == Upload::Uploading {
            AttachmentStatus::Uploading
        } else {
            AttachmentStatus::Complete
        };
        let thumbnail: Option<ImageSource> = attachment
            .is_image()
            .then(|| match (&attachment.source, self.pasted.get(&key)) {
                (_, Some(image)) => Some(ImageSource::from(image.clone())),
                (Source::Path(path), None) => Some(ImageSource::from(path.clone())),
                (Source::Bytes(_), None) => None,
            })
            .flatten();
        let card = match thumbnail {
            Some(source) => AttachmentCard::new()
                .status(status)
                .axis(Axis::Vertical)
                .size(px(TILE_HEIGHT))
                .rounded(px(TILE_RADIUS))
                .border_color(theme.border)
                .bg(theme.muted)
                .media(
                    AttachmentMedia::new()
                        .src(source)
                        .rounded(px(TILE_RADIUS - 1.)),
                )
                .into_any_element(),
            None => {
                let (extension, size) = attachment.meta();
                let meta = match extension {
                    Some(ext) => t!("composer.attachment_meta", ext = ext, size = size).to_string(),
                    None => size,
                };
                AttachmentCard::new()
                    .status(status)
                    .w(px(TILE_WIDTH))
                    .h(px(TILE_HEIGHT))
                    .p(px(8.))
                    .gap(px(8.))
                    .rounded(px(TILE_RADIUS))
                    .border_color(theme.border)
                    .bg(theme.background)
                    .media(
                        AttachmentMedia::new()
                            .size(px(TILE_ICON_BOX))
                            .rounded(px(8.))
                            .bg(theme.muted)
                            .child(lucide(attachment.icon()).size(px(20.)).text_color(muted)),
                    )
                    .content(
                        AttachmentContent::new()
                            .gap_0()
                            .title(
                                AttachmentTitle::new(name.clone())
                                    .text_size(px(TILE_TEXT))
                                    .line_height(px(TILE_LINE))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(theme.foreground),
                            )
                            .description(
                                AttachmentDescription::new(meta)
                                    .text_size(px(TILE_TEXT))
                                    .line_height(px(TILE_LINE))
                                    .text_color(muted),
                            ),
                    )
                    .into_any_element()
            }
        };
        let remove = self.sending.is_none().then(|| {
            div()
                .absolute()
                .top(px(-REMOVE_OVERHANG))
                .inset_e(px(-REMOVE_OVERHANG), cx)
                .child(
                    Button::new(ElementId::Name(
                        format!("composer-attachment-{key}-remove").into(),
                    ))
                    .custom(
                        ButtonCustomVariant::new(cx)
                            .color(theme.background)
                            .foreground(muted)
                            .hover(theme.background)
                            .active(theme.background),
                    )
                    .accessibility_label(shared(t!("composer.remove_attachment", name = name)))
                    .size(px(REMOVE))
                    .rounded_full()
                    .bg(theme.background)
                    .border_1()
                    .border_color(theme.border)
                    .shadow(vec![BoxShadow {
                        color: AppColors::of(cx).composer_remove_shadow,
                        offset: point(px(0.), px(4.)),
                        blur_radius: px(12.),
                        spread_radius: px(-5.),
                        inset: false,
                    }])
                    .icon(lucide("x").size(px(14.)).text_color(muted))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.remove_attachment(key, cx);
                        this.focus(window, cx);
                    })),
                )
        });
        div()
            .id(ElementId::Name(format!("composer-attachment-{key}").into()))
            .test_support()
            .role(Role::ListItem)
            .aria_label(SharedString::from(attachment.name.clone()))
            .relative()
            .flex_shrink_0()
            .child(card)
            .children(remove)
            .into_any_element()
    }

    /// A file whose upload failed, as the official failed upload
    /// (`FailedAttachment`, `PendingAttachment.tsx:97-139`): a muted card with
    /// a danger border, the file's name with Retry and Remove, and the
    /// server's reason under it. Retry sends the whole draft again; Remove
    /// takes this file out of the draft.
    fn render_failed_tile(
        &self,
        attachment: &Attachment,
        reason: &str,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = cx.theme();
        let key = attachment.key;
        let name = attachment.name.clone();
        let transparent = gpui_kit::transparent_black();
        let link = |id: String, text: SharedString, label: String| {
            Button::new(ElementId::Name(id.into()))
                .custom(
                    ButtonCustomVariant::new(cx)
                        .color(transparent)
                        .foreground(theme.primary)
                        .hover(transparent)
                        .active(transparent),
                )
                .accessibility_label(shared(label))
                .flex_shrink_0()
                .h(px(FAILED_LINK_HEIGHT))
                .p_0()
                .rounded(px(6.))
                .child(
                    div()
                        .text_size(px(TILE_TEXT))
                        .line_height(px(TILE_LINE))
                        .text_color(theme.primary)
                        .child(text),
                )
        };
        let retry = link(
            format!("composer-attachment-{key}-retry"),
            shared(t!("composer.retry")),
            t!("composer.retry_upload", name = name).to_string(),
        )
        .disabled(!self.can_send(cx))
        .on_click(cx.listener(|this, _, window, cx| this.retry(window, cx)));
        let remove = link(
            format!("composer-attachment-{key}-remove"),
            shared(t!("composer.remove")),
            t!("composer.remove_failed_upload", name = name).to_string(),
        )
        .on_click(cx.listener(move |this, _, window, cx| {
            this.remove_attachment(key, cx);
            this.focus(window, cx);
        }));
        let icon = if attachment.is_image() {
            "image"
        } else {
            "file-text"
        };
        div()
            .id(ElementId::Name(format!("composer-attachment-{key}").into()))
            .test_support()
            .role(Role::ListItem)
            .aria_label(SharedString::from(name.clone()))
            .flex_shrink_0()
            .child(
                v_flex()
                    .w(px(FAILED_WIDTH))
                    .max_w_full()
                    .gap(px(6.))
                    .px(px(10.))
                    .py(px(8.))
                    .rounded(px(8.))
                    .border_1()
                    .border_color(theme.danger.opacity(0.4))
                    .bg(theme.muted)
                    .text_size(px(TILE_TEXT))
                    .line_height(px(TILE_LINE))
                    .text_color(theme.muted_foreground)
                    .child(
                        l10n::row(cx)
                            .min_w_0()
                            .gap(px(6.))
                            .items_center()
                            .child(
                                lucide(icon)
                                    .size(px(14.))
                                    .flex_shrink_0()
                                    .text_color(theme.muted_foreground),
                            )
                            .child(div().flex_1().min_w_0().truncate().child(name))
                            .child(retry)
                            .child(remove),
                    )
                    .child(
                        div()
                            .id(ElementId::Name(
                                format!("composer-attachment-{key}-reason").into(),
                            ))
                            .test_support()
                            .role(Role::Alert)
                            .aria_label(SharedString::from(reason.to_owned()))
                            .text_color(theme.danger)
                            .text_start(cx)
                            .child(reason.to_owned()),
                    ),
            )
            .into_any_element()
    }

    /// The files just refused and why, one line each, in the danger colour
    /// under the tiles (`ComposerFeedbackRow tone="error"`).
    fn render_rejections(&self, cx: &App) -> Option<impl IntoElement + use<>> {
        if self.rejections.is_empty() {
            return None;
        }
        let text = self
            .rejections
            .iter()
            .map(|rejection| match rejection {
                Rejection::Unsupported { name } => {
                    t!("composer.unsupported_attachment", name = name).to_string()
                }
                Rejection::TooLarge {
                    name,
                    category,
                    limit_mb,
                } => {
                    let kind = match category {
                        Category::Image => t!("composer.image_files"),
                        Category::Pdf => t!("composer.pdf_files"),
                        Category::Text => t!("composer.text_files"),
                        Category::File => t!("composer.files"),
                    };
                    t!(
                        "composer.attachment_too_large",
                        name = name,
                        kind = kind,
                        limit = limit_mb
                    )
                    .to_string()
                }
            })
            .collect::<Vec<_>>()
            .join("\n");
        Some(
            div()
                .id("composer-rejected")
                .test_support()
                .role(Role::Alert)
                .aria_label(shared(text.clone()))
                .mx(px(INSET))
                .pb(px(8.))
                .text_size(px(FEEDBACK_TEXT))
                .line_height(px(FEEDBACK_LINE))
                .text_color(cx.theme().danger)
                .text_start(cx)
                .child(text),
        )
    }

    /// The working directory and worktree branch above the card
    /// (`ComposerWorkspaceStatus`), drawn only when the session has one.
    /// The queued strip over the workspace strip (`QueuedMessagesStrip`,
    /// `QueuedMessagesStrip.tsx:276-345`): one row a follow-up, head first,
    /// each with its clock, its text on one line, its files, "Send failed"
    /// once its send failed, and Edit, Send now (Retry) and Remove.
    fn render_queue(&self, cx: &mut Context<Self>) -> Option<impl IntoElement + use<>> {
        if self.queue.is_empty() {
            return None;
        }
        let theme = cx.theme();
        let colors = AppColors::of(cx);
        let muted = theme.muted_foreground;
        let rows: Vec<AnyElement> = self
            .queue
            .items()
            .iter()
            .enumerate()
            .map(|(at, item)| {
                let id = item.id;
                let steer_label = if item.failed {
                    t!("composer.queue_retry_label")
                } else {
                    t!("composer.queue_send_now_label")
                };
                let steer_tip = if item.failed {
                    t!("composer.queue_retry")
                } else {
                    t!("composer.queue_send_now")
                };
                let button = |name: String, icon: Icon, size: f32, label: String| {
                    Button::new(ElementId::Name(
                        format!("composer-queued-{at}-{name}").into(),
                    ))
                    .ghost()
                    .xsmall()
                    .w(px(QUEUE_BUTTON))
                    .h(px(QUEUE_BUTTON))
                    .accessibility_label(shared(label))
                    .icon(icon.size(px(size)).text_color(muted))
                };
                let names: Vec<String> = item.files.iter().map(|f| f.name.clone()).collect();
                let files = (!names.is_empty()).then(|| {
                    let images = item.files.iter().all(Attachment::is_image);
                    l10n::row(cx)
                        .id(ElementId::Name(
                            format!("composer-queued-{at}-files").into(),
                        ))
                        .test_support()
                        .role(Role::Label)
                        .aria_label(shared(names.join(", ")))
                        .flex_shrink_0()
                        .max_w(px(224.))
                        .min_w_0()
                        .h(px(20.))
                        .px(px(6.))
                        .gap(px(6.))
                        .items_center()
                        .rounded(px(6.))
                        .border_1()
                        .border_color(theme.border.opacity(0.6))
                        .bg(theme.background.opacity(0.5))
                        .text_size(px(12.))
                        .text_color(muted)
                        .child(
                            lucide(if images { "image" } else { "paperclip" })
                                .size(px(12.))
                                .text_color(muted)
                                .flex_shrink_0(),
                        )
                        .child(div().min_w_0().truncate().child(names[0].clone()))
                        .when(names.len() > 1, |badge| {
                            badge.child(
                                div()
                                    .flex_shrink_0()
                                    .ps(px(6.), cx)
                                    .border_s(px(1.), cx)
                                    .border_color(theme.border.opacity(0.6))
                                    .child(format!("+{}", names.len() - 1)),
                            )
                        })
                });
                let text = item.attempt.text.trim().to_owned();
                let failed = item.failed.then(|| {
                    div()
                        .id(ElementId::Name(
                            format!("composer-queued-{at}-failed").into(),
                        ))
                        .test_support()
                        .flex_shrink_0()
                        .text_size(px(12.))
                        .text_color(theme.danger)
                        .child(t!("composer.queue_failed").to_string())
                });
                let edit = button(
                    "edit".into(),
                    lucide("pencil"),
                    14.,
                    t!("composer.queue_edit").to_string(),
                )
                .disabled(item.sending || self.sending.is_some())
                .tooltip(shared(t!("composer.queue_edit")))
                .on_click(cx.listener(move |this, _, window, cx| this.edit_queued(id, window, cx)));
                let steer = button(
                    "send".into(),
                    lucide("arrow-up"),
                    16.,
                    steer_label.to_string(),
                )
                .loading(item.sending)
                .loading_icon(Icon::default().path(assets::LOADER_CIRCLE).size(px(14.)))
                .disabled(!self.can_steer(id))
                .tooltip(shared(steer_tip))
                .on_click(cx.listener(move |this, _, window, cx| this.steer(id, window, cx)));
                let remove = button(
                    "remove".into(),
                    Icon::new(IconName::Close),
                    16.,
                    t!("composer.queue_remove").to_string(),
                )
                .disabled(item.sending)
                .on_click(
                    cx.listener(move |this, _, window, cx| this.remove_queued(id, window, cx)),
                );
                l10n::row(cx)
                    .id(ElementId::Name(format!("composer-queued-{at}").into()))
                    .test_support()
                    .role(Role::ListItem)
                    .aria_label(shared(if text.is_empty() {
                        names.join(", ")
                    } else {
                        text.clone()
                    }))
                    .min_w_0()
                    .py(px(2.))
                    .gap(px(4.))
                    .items_center()
                    .text_size(px(FEEDBACK_TEXT))
                    .line_height(px(20.))
                    .text_color(theme.foreground)
                    .child(
                        lucide("clock")
                            .size(px(14.))
                            .mx(px(4.))
                            .flex_shrink_0()
                            .text_color(muted),
                    )
                    .child(
                        l10n::row(cx)
                            .flex_1()
                            .min_w_0()
                            .gap(px(8.))
                            .items_center()
                            .when(!text.is_empty(), |row| {
                                row.child(div().min_w_0().truncate().text_start(cx).child(text))
                            })
                            .children(files),
                    )
                    .children(failed)
                    .child(
                        l10n::row(cx)
                            .flex_shrink_0()
                            .items_center()
                            .child(edit)
                            .child(steer)
                            .child(remove),
                    )
                    .into_any_element()
            })
            .collect();
        Some(
            v_flex()
                .id("composer-queued")
                .test_support()
                .mx(px(INSET))
                .mb(px(-QUEUE_TUCK))
                .px(px(INSET))
                .pt(px(QUEUE_TOP))
                .pb(px(QUEUE_BOTTOM))
                .rounded_t(px(STRIP_RADIUS))
                .bg(colors.composer_strip)
                .child(
                    v_flex()
                        .id("composer-queued-list")
                        .test_support()
                        .role(Role::List)
                        .aria_label(shared(t!("composer.queue_label")))
                        .max_h(px(QUEUE_MAX))
                        .overflow_y_scroll()
                        .gap(px(4.))
                        .children(rows),
                ),
        )
    }

    fn render_strip(
        &self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<impl IntoElement + use<>> {
        let pill = self.render_agents_pill(window, cx);
        let named = self.context.workspace_name().map(str::to_owned);
        if named.is_none() && pill.is_none() && self.context.sub_agent.is_none() {
            return None;
        }
        let (name, label) = match named {
            Some(name) => (
                name,
                t!(
                    "composer.workspace",
                    path = self.context.workspace.clone().unwrap_or_default()
                )
                .to_string(),
            ),
            None => (
                t!("composer.no_workspace").to_string(),
                t!("composer.no_workspace_label").to_string(),
            ),
        };
        let queued = !self.queue.is_empty();
        let theme = cx.theme();
        let colors = AppColors::of(cx);
        let muted = theme.muted_foreground;
        let item = |id: &'static str, icon: Icon, text: String, label: String| {
            l10n::row(cx)
                .id(id)
                .test_support()
                .role(Role::Label)
                .aria_label(shared(label))
                .min_w_0()
                .h(px(STRIP_ITEM))
                .px(px(4.))
                .gap(px(4.))
                .items_center()
                .text_size(px(STRIP_TEXT))
                .line_height(px(STRIP_LINE))
                .text_color(muted)
                .child(icon.size(px(14.)).text_color(muted).flex_shrink_0())
                .child(div().min_w_0().truncate().child(text))
        };
        let branch = self.context.branch.clone().map(|branch| {
            item(
                "composer-branch",
                lucide("git-fork"),
                branch.clone(),
                t!("composer.worktree", branch = branch).to_string(),
            )
        });
        Some(
            l10n::row(cx)
                .id("composer-workspace")
                .test_support()
                .role(Role::Group)
                .mx(px(INSET))
                .mb(px(-1.))
                .h(px(STRIP_HEIGHT))
                .px(px(STRIP_PADDING))
                .gap(px(8.))
                .items_center()
                .relative()
                .when(queued, |strip| strip.border_t_0())
                .when(!queued, |strip| strip.rounded_t(px(STRIP_RADIUS)))
                .border_1()
                .border_b_0()
                .border_color(colors.composer_strip_border)
                .bg(colors.composer_strip)
                .when(queued, |strip| {
                    strip.child(
                        div()
                            .absolute()
                            .top_0()
                            .inset_s(px(16.), cx)
                            .inset_e(px(16.), cx)
                            .h(px(1.))
                            .bg(theme.border.opacity(0.5)),
                    )
                })
                .child(item(
                    "composer-workspace-dir",
                    Icon::new(IconName::Folder),
                    name,
                    label,
                ))
                .children(branch)
                .when_some(pill, |strip, pill| strip.child(div().flex_1()).child(pill)),
        )
    }

    /// The sub-agent pill at the strip's end: a bot and how many direct
    /// sub-agents are under way, waiting, disconnected or failed, in red
    /// when one failed and amber when one waits, opening their list above
    /// it (`SubagentTaskIndicator.tsx:147-246`).
    fn render_agents_pill(&self, window: &Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let pill = &self.context.sub_agents;
        if pill.is_empty() {
            return None;
        }
        let theme = cx.theme();
        let color = match pill.tone() {
            Tone::Danger => theme.danger,
            Tone::Warning => theme.warning,
            Tone::Plain => theme.foreground,
        };
        let summary = agents_view::pill_summary(pill);
        let button = Button::new("composer-subagents")
            .ghost()
            .xsmall()
            .h(px(STRIP_ITEM))
            .px(px(8.))
            .selected(self.agents_menu)
            .accessibility_label(shared(summary.clone()))
            .child(
                l10n::row(cx)
                    .items_center()
                    .gap(px(4.))
                    .text_size(px(STRIP_TEXT))
                    .text_color(color)
                    .child(Icon::new(IconName::Bot).size(px(14.)).text_color(color))
                    .child(pill.rows.len().to_string()),
            )
            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                this.agents_menu = !this.agents_menu;
                cx.notify();
            }));
        let menu = self.agents_menu.then(|| {
            let rtl = l10n::is_rtl(cx);
            let rows: Vec<AnyElement> = pill
                .rows
                .iter()
                .map(|row| {
                    let id = row.id.clone();
                    agents_view::pill_row(
                        row,
                        Box::new(cx.listener(move |this, _: &ClickEvent, _, cx| {
                            this.agents_menu = false;
                            cx.emit(ComposerEvent::OpenSession(id.clone()));
                            cx.notify();
                        })),
                        cx,
                    )
                })
                .collect();
            let list = menu::surface("composer-subagents-menu".into(), 0., cx)
                .aria_label(shared(summary.clone()))
                .w(px(AGENTS_MENU_WIDTH).min(window.viewport_size().width - px(32.)))
                .max_h(px(AGENTS_MENU_MAX))
                .overflow_y_scroll()
                .child(
                    v_flex()
                        .id("composer-subagents-list")
                        .test_support()
                        .role(Role::List)
                        .children(rows),
                );
            div()
                .absolute()
                .inset_0()
                .child(menu::backdrop(
                    "composer-subagents-backdrop",
                    window,
                    cx.listener(|this, _, _, cx| {
                        this.agents_menu = false;
                        cx.notify();
                    }),
                ))
                .child(
                    div()
                        .absolute()
                        .top(px(-menu::OFFSET))
                        .inset_e(px(0.), cx)
                        .size_0()
                        .child(
                            deferred(
                                anchored()
                                    .anchor(if rtl {
                                        gpui_kit::Anchor::BottomLeft
                                    } else {
                                        gpui_kit::Anchor::BottomRight
                                    })
                                    .child(list),
                            )
                            .with_priority(2),
                        ),
                )
        });
        Some(
            div()
                .relative()
                .flex_shrink_0()
                .child(button)
                .children(menu)
                .into_any_element(),
        )
    }

    /// The host's status dot and laptop (`ComposerHostTrigger`,
    /// `ComposerControls.tsx:180-232`). Its host menu belongs to a later
    /// spec, so it is a status, not a button.
    fn render_host(&self, cx: &App) -> impl IntoElement + use<> {
        let theme = cx.theme();
        let (label, dot) = match &self.context.host {
            Some(Host { id, online }) => match online {
                Some(true) => (t!("composer.host_online", host = id), Some(theme.success)),
                Some(false) => (t!("composer.host_offline", host = id), None),
                None => (t!("composer.host_unknown", host = id), None),
            },
            None => (t!("composer.no_host"), None),
        };
        let ring = self.context.host.is_some() && dot.is_none();
        l10n::row(cx)
            .id("composer-host")
            .test_support()
            .role(Role::Status)
            .aria_label(shared(label))
            .flex_shrink_0()
            .w(px(HOST_WIDTH))
            .h(px(CONTROL))
            .ps(px(4.), cx)
            .pe(px(8.), cx)
            .gap(px(2.))
            .items_center()
            .justify_center()
            .text_color(theme.muted_foreground)
            .when(self.context.host.is_some(), |row| {
                row.child(
                    div()
                        .size(px(16.))
                        .flex_shrink_0()
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(
                            div()
                                .size(px(DOT))
                                .rounded_full()
                                .when_some(dot, |dot_el, color| dot_el.bg(color))
                                .when(ring, |dot_el| {
                                    dot_el.border(px(1.5)).border_color(theme.muted_foreground)
                                }),
                        ),
                )
            })
            .child(
                lucide("laptop")
                    .size(px(16.))
                    .text_color(theme.muted_foreground),
            )
    }

    /// The model chip (`ComposerHarnessTrigger`, `ComposerControls.tsx:414-505`).
    /// It opens the model menu when the server lists models for the
    /// session's harness, and is greyed out as the official one is when it
    /// cannot (`cursor-default opacity-50`, `SessionHarnessPicker.tsx:551`).
    /// A choice no turn has run on yet shows a spinner before its name
    /// (`composer-model-pending`, `ComposerControls.tsx:455-468`).
    fn render_model(&self, window: &Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let state = &self.context.model;
        let model = match self.choosing.as_deref() {
            Some(id) => Some(
                state
                    .options
                    .iter()
                    .find(|option| option.id == id)
                    .map_or(id, |option| option.label())
                    .to_owned(),
            ),
            None => state.label(),
        }?;
        let choosable = self.can_choose_model();
        let pending = self.choosing.is_some() || state.pending();
        let theme = cx.theme();
        let muted = theme.muted_foreground;
        let chip = Button::new("composer-model")
            .ghost()
            .disabled(!choosable || self.choosing.is_some())
            .accessibility_label(shared(t!("composer.configure")))
            .h(px(CONTROL))
            .min_w_0()
            .px(px(8.))
            .gap(px(4.))
            .rounded(px(8.))
            .when(!choosable, |chip| chip.opacity(0.5))
            .text_color(muted)
            .on_click(cx.listener(|this, _, window, cx| this.toggle_model_menu(window, cx)))
            .child(
                l10n::row(cx)
                    .min_w_0()
                    .gap(px(4.))
                    .items_center()
                    .child(lucide("bot").size(px(16.)).text_color(muted))
                    .when(pending, |row| {
                        row.child(
                            div()
                                .id("composer-model-pending")
                                .test_support()
                                .role(Role::Status)
                                .aria_label(shared(t!("composer.model_pending")))
                                .flex_none()
                                .child(crate::spinner::spinner(px(16.)).text_color(muted)),
                        )
                    })
                    .child(
                        div()
                            .id("composer-model-value")
                            .test_support()
                            .aria_label(shared(model.clone()))
                            .min_w_0()
                            .truncate()
                            .text_size(px(TEXT))
                            .line_height(px(20.))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(theme.foreground)
                            .child(model),
                    )
                    .child(
                        Icon::new(IconName::ChevronDown)
                            .size(px(16.))
                            .text_color(muted.opacity(0.6)),
                    ),
            );
        let menu = self.model_menu.then(|| self.render_model_menu(window, cx));
        Some(
            div()
                .relative()
                .min_w_0()
                .flex()
                .items_center()
                .child(chip)
                .children(menu)
                .into_any_element(),
        )
    }

    /// The model menu (`composer-agent-models`, `SessionHarnessPicker.tsx:283-340`):
    /// the Models heading, then each model the server lists, in its order,
    /// the selected one checked at the end, and the current model as a
    /// greyed-out row when the list lacks it.
    fn render_model_menu(&self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let state = self.context.model.clone();
        let theme = cx.theme();
        let muted = theme.muted_foreground;
        let hover = menu::highlight(cx);
        let rtl = l10n::is_rtl(cx);
        let selected = state.selected().map(str::to_owned);
        let check = |cx: &App| {
            div()
                .absolute()
                .top_0()
                .bottom_0()
                .inset_e(px(8.), cx)
                .flex()
                .items_center()
                .child(Icon::new(IconName::Check).size(px(16.)).text_color(muted))
        };
        let row = |id: ElementId, cx: &App| {
            div()
                .id(id)
                .test_support()
                .role(Role::MenuItemCheckBox)
                .relative()
                .flex()
                .items_center()
                .min_h(px(menu::ROW_HEIGHT))
                .ps(px(menu::ROW_INSET), cx)
                .pe(px(32.), cx)
                .py(px(menu::ROW_PADDING))
                .rounded(px(menu::ROW_RADIUS))
                .text_size(px(MODEL_ROW_TEXT))
                .line_height(px(MODEL_ROW_LINE))
        };
        let mut rows: Vec<AnyElement> =
            state
                .options
                .iter()
                .enumerate()
                .map(|(at, option)| {
                    let checked = selected.as_deref() == Some(option.id.as_str());
                    let id = option.id.clone();
                    row(
                        ElementId::Name(format!("composer-model-option-{at}").into()),
                        cx,
                    )
                    .aria_label(shared(option.label().to_owned()))
                    .aria_toggled(if checked {
                        Toggled::True
                    } else {
                        Toggled::False
                    })
                    .cursor_pointer()
                    .hover(move |row| row.bg(hover))
                    .whitespace_normal()
                    .child(option.label().to_owned())
                    .when(checked, |row| row.child(check(cx)))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.choose_model(id.clone(), window, cx)
                    }))
                    .into_any_element()
                })
                .collect();
        if let Some(current) = state.unlisted_current() {
            let label = t!("composer.model_current", model = current).to_string();
            rows.push(
                row("composer-model-current".into(), cx)
                    .aria_label(shared(label.clone()))
                    .aria_toggled(if selected.is_none() {
                        Toggled::True
                    } else {
                        Toggled::False
                    })
                    .opacity(0.5)
                    .child(label)
                    .when(selected.is_none(), |row| row.child(check(cx)))
                    .a11y_disabled(true)
                    .into_any_element(),
            );
        }
        let menu = menu::surface("composer-model-menu".into(), MODEL_MENU_WIDTH, cx)
            .track_focus(&self.model_menu_focus)
            .on_key_down(cx.listener(Self::model_menu_key))
            .aria_label(shared(t!("composer.models")))
            .w(px(MODEL_MENU_WIDTH))
            .child(
                div()
                    .px(px(8.))
                    .py(px(4.))
                    .text_size(px(ADD_HEADING_TEXT))
                    .line_height(px(ADD_HEADING_LINE))
                    .text_color(muted)
                    .child(shared(t!("composer.models"))),
            )
            .children(rows);
        div()
            .absolute()
            .inset_0()
            .child(menu::backdrop(
                "composer-model-backdrop",
                window,
                cx.listener(|this, _, window, cx| this.close_model_menu(window, cx)),
            ))
            .child(
                div()
                    .absolute()
                    .top(px(-menu::OFFSET))
                    .inset_e(px(0.), cx)
                    .size_0()
                    .child(
                        deferred(
                            anchored()
                                .anchor(if rtl {
                                    gpui_kit::Anchor::BottomLeft
                                } else {
                                    gpui_kit::Anchor::BottomRight
                                })
                                .child(menu),
                        )
                        .with_priority(2),
                    ),
            )
            .into_any_element()
    }

    /// Why the server refused the last model choice, under the box
    /// (`ComposerFeedbackRow`, `ChatComposer.tsx:643-659`).
    fn render_model_refused(&self, cx: &App) -> Option<impl IntoElement + use<>> {
        let text = self.model_refused.clone()?;
        Some(
            div()
                .id("composer-model-refused")
                .test_support()
                .role(Role::Alert)
                .aria_label(shared(text.clone()))
                .mx(px(INSET))
                .pb(px(8.))
                .text_size(px(FEEDBACK_TEXT))
                .line_height(px(FEEDBACK_LINE))
                .text_color(cx.theme().muted_foreground)
                .text_start(cx)
                .child(text),
        )
    }

    /// Send, or while the agent works with no draft (no text and no file),
    /// the stop button (`ComposerSendButton`, `ChatComposer.tsx:736-768`;
    /// `showInterruptButton`, `ChatPage.tsx:3414-3419`). Send spins while its
    /// message is on the way (`busy`). The stop button interrupts the turn,
    /// as Esc does, and is greyed out only for a viewer who cannot write to
    /// the session (`ChatPage.tsx:5090-5093`). With a draft, Send shows
    /// whether the message will steer the turn or wait in the queue.
    fn render_send(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        if self.landing.is_some() {
            return self.render_start(cx).into_any_element();
        }
        let theme = cx.theme();
        if self.context.working && !self.has_draft(cx) && self.sending.is_none() {
            let danger = theme.danger;
            let (rest, hover) = if theme.is_dark() {
                (0.2, 0.3)
            } else {
                (0.1, 0.2)
            };
            let label = shared(t!("composer.interrupt"));
            let readable = self.context.read_only.is_none();
            return Button::new("composer-stop")
                .custom(
                    ButtonCustomVariant::new(cx)
                        .color(danger.opacity(rest))
                        .foreground(danger)
                        .hover(danger.opacity(if readable { hover } else { rest }))
                        .active(danger.opacity(if readable { hover } else { rest })),
                )
                .disabled(!readable)
                .accessibility_label(label.clone())
                .when(readable, |button| {
                    button.tooltip_with_action(label, &Interrupt, Some(KEY_CONTEXT))
                })
                .w(px(CONTROL))
                .h(px(CONTROL))
                .rounded(px(8.))
                .bg(danger.opacity(rest))
                .when(!readable, |button| button.opacity(0.5))
                .icon(lucide("square-filled").size(px(16.)).text_color(danger))
                .on_click(cx.listener(|this, _, _, cx| this.interrupt(cx)))
                .into_any_element();
        }
        let sending = self.sending.is_some();
        let ready = self.can_send(cx);
        let button = Button::new("composer-send")
            .primary()
            .accessibility_label(shared(t!("composer.send")))
            .w(px(CONTROL))
            .h(px(CONTROL))
            .rounded(px(8.))
            .icon(lucide("arrow-up").size(px(16.)))
            .loading(sending)
            .loading_icon(Icon::default().path(assets::LOADER_CIRCLE).size(px(16.)))
            .on_click(cx.listener(|this, _, window, cx| this.send(window, cx)));
        if ready {
            button.into_any_element()
        } else if sending {
            button
                .disabled(true)
                .bg(theme.button_primary)
                .text_color(theme.button_primary_foreground)
                .into_any_element()
        } else {
            button
                .disabled(true)
                .bg(theme.muted)
                .text_color(theme.muted_foreground)
                .into_any_element()
        }
    }
}

impl Composer {
    /// New session's Start (`ComposerSendButton` with `Start session`,
    /// `NewChatDialog.tsx:8930-8990`): greyed out while something holds it
    /// back, its tooltip saying what.
    fn render_start(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let theme = cx.theme();
        let block = self.start_block(cx);
        let label = shared(t!("new_session.start"));
        let button = Button::new("composer-start")
            .primary()
            .accessibility_label(label.clone())
            .w(px(CONTROL))
            .h(px(CONTROL))
            .rounded(px(8.))
            .icon(lucide("arrow-up").size(px(16.)))
            .on_click(cx.listener(|this, _, window, cx| this.send(window, cx)));
        match block {
            None => button.tooltip(label),
            Some(hint) => button
                .disabled(true)
                .bg(theme.muted)
                .text_color(theme.muted_foreground)
                .when_some(hint, |button, hint| button.tooltip(hint)),
        }
    }
}

impl Render for Composer {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = AppColors::of(cx);
        let (strip, host, model) = match self.landing.clone() {
            Some(landing) => (
                Some((landing.strip)(window, cx)),
                (landing.host)(window, cx),
                Some((landing.agent)(window, cx)),
            ),
            None => (
                self.render_strip(window, cx)
                    .map(IntoElement::into_any_element),
                self.render_host(cx).into_any_element(),
                self.render_model(window, cx),
            ),
        };
        let send = self.render_send(cx);
        let queue = self
            .landing
            .is_none()
            .then(|| self.render_queue(cx))
            .flatten();
        let tray = self
            .landing
            .is_none()
            .then(|| self.context.sub_agent.clone())
            .flatten()
            .map(|label| agents_view::tray(&label, INSET, QUEUE_TUCK, STRIP_RADIUS, cx));
        let add = self.render_add(cx);
        let add_menu = self
            .add_menu
            .is_some()
            .then(|| self.render_add_menu(window, cx));
        let attachments = self.render_attachments(cx);
        let rejections = self.render_rejections(cx);
        let refused = self.render_model_refused(cx);
        let paste = cx.entity().downgrade();
        let state = cx.entity().downgrade();
        let theme = cx.theme();
        let card = v_flex()
            .id("composer-card")
            .test_support()
            .relative()
            .w_full()
            .on_prepaint(move |bounds, _, cx| {
                state
                    .update(cx, |composer, _| composer.card_width = bounds.size.width)
                    .ok();
            })
            .min_h(px(CARD_MIN_HEIGHT))
            .rounded(px(CARD_RADIUS))
            .border_1()
            .border_color(colors.composer_border)
            .bg(colors.composer_surface)
            .child(
                div()
                    .id("composer-input")
                    .test_support()
                    .flex_1()
                    .min_h(px(INPUT_TOP + INPUT_MIN_HEIGHT + INPUT_BOTTOM))
                    .px(px(INSET - TEXTAREA_INSET))
                    .pt(px(INPUT_TOP))
                    .pb(px(INPUT_BOTTOM))
                    .child(
                        Textarea::new(&self.input)
                            .appearance(false)
                            .xsmall()
                            .readonly(self.sending.is_some() || self.pending)
                            .disabled(self.context.read_only.is_some())
                            .on_paste(move |item, _, cx| {
                                paste
                                    .update(cx, |composer, cx| composer.paste(item, cx))
                                    .unwrap_or(false)
                            })
                            .aria_label(shared(t!("composer.input_label")))
                            .w_full()
                            .p_0()
                            .text_size(px(TEXT))
                            .line_height(px(LINE)),
                    ),
            )
            .children(attachments)
            .children(rejections)
            .children(refused)
            .child(
                l10n::row(cx)
                    .id("composer-actions")
                    .px(px(INSET))
                    .pt(px(ACTIONS_TOP))
                    .pb(px(ACTIONS_BOTTOM))
                    .gap_2()
                    .items_center()
                    .justify_between()
                    .child(
                        l10n::row(cx)
                            .flex_none()
                            .gap(px(4.))
                            .items_center()
                            .child(add)
                            .child(host),
                    )
                    .child(
                        l10n::row(cx)
                            .min_w_0()
                            .flex_shrink(1.)
                            .gap(px(4.))
                            .items_center()
                            .children(model)
                            .child(send),
                    ),
            );
        div()
            .id("composer")
            .test_support()
            .key_context(KEY_CONTEXT)
            .on_action(cx.listener(Self::interrupt_key))
            .w_full()
            .flex_shrink_0()
            .px(px(FORM_PADDING))
            .pb(px(FORM_BOTTOM))
            .text_color(theme.foreground)
            .child(
                v_flex()
                    .w_full()
                    .max_w(px(COLUMN_WIDTH))
                    .mx_auto()
                    .children(queue)
                    .children(tray)
                    .children(strip)
                    .child(card.children(add_menu)),
            )
    }
}
