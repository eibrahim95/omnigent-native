use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::task::Poll;
use std::time::Duration;

use gpui_kit::base::LogicalStyledExt as _;
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, FocusableExt as _, Icon, IconName, WindowExt as _,
    button::Button,
    h_flex,
    input::{Input, InputEvent, InputState},
    label::Label,
    scroll::ScrollableElement as _,
    v_flex,
};
use gpui_kit::{
    AnyElement, App, AppContext as _, AsyncWindowContext, ClickEvent, ClipboardItem, Context,
    ElementId, Entity, EventEmitter, FocusHandle, FontWeight, InteractiveElement as _, IntoElement,
    ParentElement as _, Render, Role, SharedString, StatefulInteractiveElement as _, Styled as _,
    Subscription, Task, TestSupportExt as _, Window, div, img, prelude::FluentBuilder as _, px,
    relative,
};
use rust_i18n::t;

use super::{ConnectProblem, EnteredServer, Entry, SavedServer, enter, name_signed_in, store};
use crate::browser_sign_in::{
    Attempt, BrowserError, CALLBACK_POLL, CALLBACK_WAIT, Failure, Outcome, SharedBrowser,
};
use crate::compatibility;
use crate::db::Db;
use crate::sign_in::{SharedKeychain, SignInRequest, SignedIn, Verified};
use crate::{assets, server::ServerUrl, shared};

/// The address the form offers on first launch, as the official app does.
pub const DEFAULT_SERVER_URL: &str = "http://localhost:6767";

pub enum ConnectEvent {
    /// A server was entered. It is already saved, unless saving failed, which
    /// the page reports in a notification.
    Entered(EnteredServer),
    /// An accounts server was signed in to again from its stored grant.
    SignedIn(Box<SignedIn>),
    /// An accounts server needs its sign-in form.
    SignIn(SignInRequest),
}

/// What the page is waiting for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Busy {
    /// The server's answer to Connect.
    Connecting,
    /// The system browser to come back from the server's sign-in.
    Authenticating,
}

/// The Connect to server form. The input keeps what the user typed: a
/// failed attempt never rewrites it and never touches the saved server.
pub struct ConnectPage {
    db: Db,
    keychain: SharedKeychain,
    browser: SharedBrowser,
    input: Entity<InputState>,
    connect_focus: FocusHandle,
    /// Whether the Connect button draws its focus ring: not when the page
    /// focused it after a pointer click, as a browser's `:focus-visible`.
    connect_ring: bool,
    busy: Option<Busy>,
    problem: Option<ConnectProblem>,
    /// The exact text the plain-HTTP warning was shown for; a Connect on
    /// the same text proceeds.
    warned_for: Option<String>,
    /// The server the latest attempt discovered, whose compatibility
    /// advisory the page shows until the address changes or Connect runs
    /// again.
    discovered: Option<ServerUrl>,
    /// Set when the page goes, so a browser sign-in being kept records
    /// nothing more.
    cancelled: Arc<AtomicBool>,
    /// The browser sign-in waiting for its callback or its exchange.
    sign_in: Option<Rc<Attempt>>,
    /// The name the manifest gave the server the browser signs in to.
    browser_server_name: Option<String>,
    /// What the attempt found, or the verified browser sign-in, is being
    /// kept; it can no longer be cancelled.
    keeping: bool,
    /// The saved servers, most recent first, listed under the form.
    recents: Vec<SavedServer>,
    /// The recent server whose URL was just copied, shown with a check.
    copied: Option<ServerUrl>,
    _copied_reset: Option<Task<()>>,
    _recents: Task<()>,
    _attempt: Option<Task<()>>,
    _subscriptions: Vec<Subscription>,
    /// The page of a window that connects for itself alone, as New Window
    /// on Different Server… opens it (`?ephemeral=1`,
    /// `electron/setup/index.html:559-570`).
    window_only: bool,
}

impl EventEmitter<ConnectEvent> for ConnectPage {}

impl Drop for ConnectPage {
    fn drop(&mut self) {
        self.cancelled.store(true, Ordering::SeqCst);
    }
}

impl ConnectPage {
    /// The form, prefilled with `saved` or the default address. A saved
    /// server whose grant is in the keychain is connected to at once, to
    /// restore the sign-in without asking; that never opens the browser.
    pub fn new(
        db: Db,
        keychain: SharedKeychain,
        browser: SharedBrowser,
        saved: Option<&SavedServer>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let value = saved.map_or(DEFAULT_SERVER_URL.to_owned(), |saved| {
            saved.url().as_str().to_owned()
        });
        let resume = saved.is_some_and(SavedServer::grant_in_keychain);
        let input = cx.new(|cx| {
            InputState::new(window, cx)
                .default_value(value)
                .placeholder(DEFAULT_SERVER_URL)
        });
        input.update(cx, |input, cx| input.focus(window, cx));
        let connect_focus = cx.focus_handle();
        let subscriptions =
            vec![
                cx.subscribe_in(&input, window, |this, _, event: &InputEvent, window, cx| {
                    match event {
                        InputEvent::PressEnter { .. } => this.connect(window, cx),
                        InputEvent::Change => this.forget_warning(cx),
                        _ => {}
                    }
                }),
                cx.on_blur(&connect_focus, window, |this, _, cx| {
                    this.connect_ring = true;
                    cx.notify();
                }),
            ];
        let recents_db = db.clone();
        let recents = cx.background_spawn(async move { store::saved(&recents_db) });
        let recents = cx.spawn(async move |this, cx| {
            if let Ok(recents) = recents.await {
                this.update(cx, |this, cx| {
                    this.recents = recents;
                    cx.notify();
                })
                .ok();
            }
        });
        let mut page = Self {
            db,
            keychain,
            browser,
            input,
            connect_focus,
            connect_ring: true,
            busy: None,
            problem: None,
            warned_for: None,
            discovered: None,
            cancelled: Arc::new(AtomicBool::new(false)),
            sign_in: None,
            browser_server_name: None,
            keeping: false,
            recents: Vec::new(),
            copied: None,
            _copied_reset: None,
            _recents: recents,
            _attempt: None,
            _subscriptions: subscriptions,
            window_only: false,
        };
        if resume {
            page.warned_for = saved.map(|saved| saved.url().as_str().to_owned());
            page.start(false, window, cx);
        }
        page
    }

    /// The form for `url` with `problem` already shown, as after a sign-in
    /// that ended.
    pub fn with_problem(mut self, problem: ConnectProblem) -> Self {
        self.problem = Some(problem);
        self
    }

    /// The page of a window that connects for itself alone: it says so,
    /// and, with no `url` to retry, starts with an empty field, since the
    /// point is a server other than the saved one (`index.html:572-586`).
    pub fn window_only(
        mut self,
        url: Option<&ServerUrl>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        self.window_only = true;
        let value = url.map_or(String::new(), |url| url.as_str().to_owned());
        self.input
            .update(cx, |input, cx| input.set_value(value, window, cx));
        self
    }

    pub fn is_window_only(&self) -> bool {
        self.window_only
    }

    /// Shows `problem` on the form as it stands.
    pub fn set_problem(&mut self, problem: ConnectProblem, cx: &mut Context<Self>) {
        self.problem = Some(problem);
        cx.notify();
    }

    /// The address in the field.
    pub fn typed(&self, cx: &App) -> String {
        self.input.read(cx).value().to_string()
    }

    pub fn is_connecting(&self) -> bool {
        self.busy.is_some()
    }

    pub fn busy(&self) -> Option<Busy> {
        self.busy
    }

    pub fn problem(&self) -> Option<&ConnectProblem> {
        self.problem.as_ref()
    }

    /// An edited address is judged on its own: the warning goes and the
    /// next Connect on plain HTTP to a remote host warns again.
    fn forget_warning(&mut self, cx: &mut Context<Self>) {
        self.warned_for = None;
        if self.discovered.take().is_some() {
            cx.notify();
        }
        if self.problem == Some(ConnectProblem::PlainHttpToRemoteHost) {
            self.problem = None;
            cx.notify();
        }
    }

    /// Connect, as the user asked for it: an OIDC server opens the browser.
    pub fn connect(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.start(true, window, cx);
    }

    /// Connects at once to the saved server the form shows, as a switch from
    /// another server does: the server was entered before, so plain HTTP to
    /// a remote host is not warned about again.
    pub fn switch(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.warned_for = Some(self.input.read(cx).value().to_string());
        self.start(true, window, cx);
    }

    pub fn recents(&self) -> &[SavedServer] {
        &self.recents
    }

    /// Fills the field with a recent server and connects to it, as the
    /// official setup page's recent row does.
    fn connect_to_recent(&mut self, url: ServerUrl, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy.is_some() {
            return;
        }
        self.input.update(cx, |input, cx| {
            input.set_value(url.as_str().to_owned(), window, cx)
        });
        self.connect(window, cx);
    }

    /// Copies a recent server's URL and shows a check for [`COPIED_FOR`],
    /// as the official setup page does once `clipboard.writeText` returns.
    /// GPUI's write reports no failure, and reading the clipboard back is
    /// no proof: on Wayland it still holds the old offer until the
    /// compositor announces the new selection.
    fn copy_recent(&mut self, url: ServerUrl, cx: &mut Context<Self>) {
        self.problem = None;
        cx.write_to_clipboard(ClipboardItem::new_string(url.as_str().to_owned()));
        self.copied = Some(url);
        self._copied_reset = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(COPIED_FOR).await;
            this.update(cx, |this, cx| {
                this.copied = None;
                cx.notify();
            })
            .ok();
        }));
        cx.notify();
    }

    /// Connects to the server in the form without a click, as a window
    /// restored from the last quit does; the plain-HTTP warning was
    /// accepted when the server was first saved.
    pub fn resume(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.warned_for = Some(self.input.read(cx).value().to_string());
        self.start(false, window, cx);
    }

    fn start(&mut self, interactive: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy.is_some() {
            return;
        }
        let raw = self.input.read(cx).value();
        self.problem = None;
        self.discovered = None;
        let url = match ServerUrl::parse(&raw) {
            Ok(url) => url,
            Err(error) => {
                self.problem = Some(error.into());
                cx.notify();
                return;
            }
        };
        if url.is_plain_http_remote() && self.warned_for.as_deref() != Some(raw.as_str()) {
            self.warned_for = Some(raw.to_string());
            self.problem = Some(ConnectProblem::PlainHttpToRemoteHost);
            cx.notify();
            return;
        }
        self.warned_for = None;
        self.busy = Some(Busy::Connecting);
        window.blur(cx);
        cx.notify();
        let db = self.db.clone();
        let keychain = self.keychain.clone();
        let discovered = url.clone();
        let found = cx.background_spawn(async move { enter(&db, keychain, url, interactive) });
        // Cancel drops this task, and both run on the foreground: once the
        // attempt is found and still current, it is kept with Cancel
        // refused, so nothing is recorded for an attempt that was cancelled.
        self._attempt = Some(cx.spawn_in(window, async move |this, cx| {
            let kept = match found.await {
                Ok(found) => {
                    let compatibility = found.compatibility().clone();
                    let Ok(db) = this.update(cx, |this, cx| {
                        compatibility::record(discovered.clone(), compatibility, cx);
                        this.discovered = Some(discovered);
                        this.keeping = true;
                        this.db.clone()
                    }) else {
                        return;
                    };
                    cx.background_spawn(async move { found.keep(&db) }).await
                }
                Err(problem) => Err(problem),
            };
            this.update_in(cx, |this, window, cx| this.end_connect(kept, window, cx))
                .ok();
        }));
    }

    fn end_connect(
        &mut self,
        kept: Result<Entry, ConnectProblem>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.busy = None;
        self.keeping = false;
        match kept {
            Ok(Entry::BrowserSignIn(url, server_name)) => {
                self.browser_server_name = server_name;
                self.sign_in_with_browser(url, window, cx)
            }
            Ok(Entry::Entered { server, not_saved }) => {
                notify_not_saved(not_saved, window, cx);
                cx.emit(ConnectEvent::Entered(server));
            }
            Ok(Entry::SignedIn(signed_in)) => {
                notify_not_saved(signed_in.not_saved.clone(), window, cx);
                cx.emit(ConnectEvent::SignedIn(signed_in));
            }
            Ok(Entry::SignIn(request)) => cx.emit(ConnectEvent::SignIn(request)),
            Err(problem) => {
                self.problem = Some(problem);
                self.input.update(cx, |input, cx| input.focus(window, cx));
            }
        }
        cx.notify();
    }

    /// Opens the system browser at the server's sign-in and waits for it to
    /// come back. The loopback listener is bound before the browser opens.
    fn sign_in_with_browser(
        &mut self,
        url: ServerUrl,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let attempt = match Attempt::start(url.clone()) {
            Ok(attempt) => Rc::new(attempt),
            Err(failure) => {
                let outcome = Outcome::Failed {
                    server: url,
                    failure,
                };
                return self.end_browser_sign_in(outcome, window, cx);
            }
        };
        self.busy = Some(Busy::Authenticating);
        self.sign_in = Some(attempt.clone());
        let run = BrowserSignIn {
            keychain: self.keychain.clone(),
            browser: self.browser.clone(),
        };
        self._attempt = Some(cx.spawn_in(window, async move |this, cx| {
            let verified = run.run(&attempt, cx).await;
            this.update_in(cx, |this, window, cx| match verified {
                Ok(verified) => this.keep_browser_sign_in(verified, window, cx),
                Err(failure) => {
                    let server = attempt.server().clone();
                    this.end_browser_sign_in(Outcome::Failed { server, failure }, window, cx)
                }
            })
            .ok();
        }));
        cx.notify();
    }

    fn keep_browser_sign_in(
        &mut self,
        verified: Verified,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.keeping = true;
        let (db, cancelled) = (self.db.clone(), self.cancelled.clone());
        let server_name = self.browser_server_name.take();
        let kept = cx.background_spawn(async move {
            verified
                .keep(&db, None, &cancelled)
                .map(|signed_in| name_signed_in(&db, signed_in.through_browser(), server_name))
        });
        self._attempt = Some(cx.spawn_in(window, async move |this, cx| {
            let outcome = match kept.await {
                Some(signed_in) => Outcome::SignedIn(Box::new(signed_in)),
                None => Outcome::Cancelled,
            };
            this.update_in(cx, |this, window, cx| {
                this.end_browser_sign_in(outcome, window, cx)
            })
            .ok();
        }));
    }

    /// Ends the attempt the page waits for, as its cancel button does,
    /// unless what it found is already being kept. While connecting, nothing
    /// it was waiting for is used: no sign-in opens, nothing is entered or
    /// saved, and the form is ready again with the typed address, no message
    /// and focus on Connect, as the official page does
    /// (setup/index.html:713-720). A browser sign-in closes its listener at
    /// once, and nothing it was waiting for, a callback, an exchange or
    /// `/v1/me`, is used.
    fn cancel(&mut self, from_keyboard: bool, window: &mut Window, cx: &mut Context<Self>) {
        match self.busy {
            Some(Busy::Connecting) if !self.keeping => {
                self._attempt = None;
                self.busy = None;
                self.problem = None;
                self.connect_ring = from_keyboard;
                window.focus(&self.connect_focus, cx);
                cx.notify();
            }
            Some(Busy::Authenticating) if !self.keeping => {
                self._attempt = None;
                self.connect_ring = from_keyboard;
                self.end_browser_sign_in(Outcome::Cancelled, window, cx);
            }
            _ => {}
        }
    }

    fn end_browser_sign_in(
        &mut self,
        outcome: Outcome,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.busy = None;
        self.keeping = false;
        if let Some(attempt) = self.sign_in.take() {
            attempt.close();
        }
        match outcome {
            Outcome::SignedIn(signed_in) => {
                notify_not_saved(signed_in.not_saved.clone(), window, cx);
                cx.emit(ConnectEvent::SignedIn(signed_in));
            }
            Outcome::Cancelled => {
                self.problem = Some(ConnectProblem::BrowserSignInCancelled);
                window.focus(&self.connect_focus, cx);
            }
            Outcome::Failed { server, failure } => {
                self.problem = Some(ConnectProblem::BrowserSignInFailed {
                    server,
                    failure: Box::new(failure),
                });
                self.input.update(cx, |input, cx| input.focus(window, cx));
            }
        }
        cx.notify();
    }

    fn render_problem(&self, cx: &Context<Self>) -> impl IntoElement {
        let line = |text: SharedString| {
            v_flex().children(text.split('\n').map(|part| {
                Label::new(SharedString::from(part.to_owned()))
                    .line_height(relative(ERROR_LINE_HEIGHT))
                    .text_color(cx.theme().danger)
            }))
        };
        let warning = self
            .discovered
            .as_ref()
            .and_then(|server| compatibility::of(server, cx))
            .and_then(compatibility::warning);
        let both = warning.is_some() && self.problem.is_some();
        div()
            .mt_3()
            .min_h(px(ERROR_MIN_HEIGHT))
            .text_size(px(ERROR_TEXT_SIZE))
            .children(warning.map(|warning| {
                div()
                    .id("connect-compatibility")
                    .role(Role::Status)
                    .test_support()
                    .aria_label(warning.clone())
                    .text_start(cx)
                    .when(both, |warning| warning.mb_2())
                    .child(line(warning))
            }))
            .children(self.problem.as_ref().map(|problem| {
                let message = problem.message();
                div()
                    .id("connect-error")
                    .role(Role::Alert)
                    .test_support()
                    .aria_label(message.clone())
                    .text_start(cx)
                    .child(line(message))
                    .children(problem.detail().map(|detail| {
                        div()
                            .id("connect-error-detail")
                            .test_support()
                            .aria_label(detail.clone())
                            .child(line(detail))
                    }))
            }))
    }

    /// The official setup page's "Recent servers" list
    /// (`electron/setup/index.html:180-236`, `:588-660`): one row per saved
    /// server, which fills the field and connects, disabled while an attempt
    /// runs, and a button that copies its URL.
    fn render_recents(&self, cx: &Context<Self>) -> Option<AnyElement> {
        if self.recents.is_empty() {
            return None;
        }
        let theme = cx.theme();
        let (background, foreground, muted) =
            (theme.background, theme.foreground, theme.muted_foreground);
        let busy = self.busy.is_some();
        let rows = self.recents.iter().map(|saved| {
            let url = saved.url().clone();
            let label = saved.label();
            let copied = self.copied.as_ref() == Some(&url);
            let (copy_title, copy_label) = if copied {
                (
                    t!("connect.copied"),
                    t!("connect.copied_recent", label = label),
                )
            } else {
                (
                    t!("connect.copy_url"),
                    t!("connect.copy_recent", label = label),
                )
            };
            let connect_url = url.clone();
            let copy_url = url.clone();
            h_flex()
                .flex_row_dir(cx)
                .w_full()
                .gap_2()
                .child(
                    Button::new(ElementId::from(SharedString::from(format!(
                        "recent-server:{url}"
                    ))))
                    .outline()
                    .flex_1()
                    .min_w_0()
                    .h(px(FIELD_HEIGHT))
                    .px_3()
                    .bg(background)
                    .text_color(foreground)
                    .disabled(busy)
                    .when(busy, |button| button.opacity(DISABLED_OPACITY))
                    .accessibility_label(shared(t!("connect.connect_to_recent", label = label)))
                    .tooltip(label.clone())
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_start(cx)
                            .whitespace_nowrap()
                            .text_ellipsis()
                            .child(label.clone()),
                    )
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.connect_to_recent(connect_url.clone(), window, cx)
                    })),
                )
                .child(
                    Button::new(ElementId::from(SharedString::from(format!(
                        "copy-recent-server:{url}"
                    ))))
                    .outline()
                    .flex_none()
                    .w(px(COPY_WIDTH))
                    .h(px(FIELD_HEIGHT))
                    .bg(background)
                    .text_color(foreground)
                    .icon(if copied {
                        Icon::new(IconName::Check)
                    } else {
                        Icon::default().path(assets::CLIPBOARD)
                    })
                    .accessibility_label(shared(copy_label))
                    .tooltip(shared(copy_title))
                    .on_click(
                        cx.listener(move |this, _, _, cx| this.copy_recent(copy_url.clone(), cx)),
                    ),
                )
        });
        Some(
            v_flex()
                .id("recent-servers")
                .test_support()
                .role(Role::Group)
                .aria_label(shared(t!("connect.recent_servers")))
                .mt_3()
                .child(
                    div()
                        .mb_2()
                        .text_start(cx)
                        .text_size(px(RECENTS_TITLE_SIZE))
                        .font_weight(FontWeight::MEDIUM)
                        .child(
                            Label::new(shared(t!("connect.recent_servers")))
                                .line_height(px(RECENTS_TITLE_LINE_HEIGHT))
                                .text_color(muted),
                        ),
                )
                .child(v_flex().gap(px(RECENT_ROW_GAP)).children(rows))
                .into_any_element(),
        )
    }

    fn render_logo(&self, cx: &Context<Self>) -> impl IntoElement {
        h_flex()
            .id("connect-logo")
            .role(Role::Image)
            .test_support()
            .aria_label(shared(t!("app.title")))
            .justify_center()
            .h(px(assets::CONNECT_LOGO_HEIGHT))
            .child(
                img(assets::connect_logo(cx.theme().mode))
                    .h(px(assets::CONNECT_LOGO_HEIGHT))
                    .w(px(assets::CONNECT_LOGO_HEIGHT * assets::CONNECT_LOGO_ASPECT)),
            )
    }
}

fn notify_not_saved(not_saved: Option<String>, window: &mut Window, cx: &mut Context<ConnectPage>) {
    if let Some(error) = not_saved {
        window.push_notification(shared(t!("connect.not_saved", error = error)), cx);
    }
}

/// What a browser sign-in needs once it runs on its own.
struct BrowserSignIn {
    keychain: SharedKeychain,
    browser: SharedBrowser,
}

impl BrowserSignIn {
    /// Opens the browser, waits up to [`CALLBACK_WAIT`] for the callback,
    /// and exchanges its code once and verifies the tokens, keeping nothing.
    /// The wait starts with the browser launch, not after it: a launcher
    /// that runs until the browser closes holds up neither the callback nor
    /// the timeout, and a launch that fails still ends the attempt.
    /// Dropping the future ends the attempt.
    async fn run(
        self,
        attempt: &Attempt,
        cx: &mut AsyncWindowContext,
    ) -> Result<Verified, Failure> {
        let deadline = cx.background_executor().now() + CALLBACK_WAIT;
        let (browser, login_url) = (self.browser, attempt.login_url());
        let (launched, launch) = async_channel::bounded(1);
        cx.background_spawn(async move { launched.try_send(browser.open(&login_url)).ok() })
            .detach();
        let mut launching = Some(launch);
        let code = loop {
            match attempt.try_callback() {
                Some(Ok(code)) => break code,
                Some(Err(failure)) => return Err(failure),
                None => {
                    let left = deadline.saturating_duration_since(cx.background_executor().now());
                    if left.is_zero() {
                        return Err(Failure::TimedOut);
                    }
                    let tick = cx.background_executor().timer(CALLBACK_POLL.min(left));
                    let Some(launch) = &launching else {
                        tick.await;
                        continue;
                    };
                    match first_of(launch.recv(), tick).await {
                        Some(Ok(Err(BrowserError(detail)))) => {
                            return Err(Failure::BrowserUnavailable(detail));
                        }
                        Some(_) => launching = None,
                        None => {}
                    }
                }
            }
        };
        let (exchange, keychain) = (attempt.exchange(code), self.keychain);
        cx.background_spawn(async move { exchange.verify(keychain) })
            .await
    }
}

/// What `first` gives if it finishes no later than `other`, else `None`.
async fn first_of<T>(first: impl Future<Output = T>, other: impl Future) -> Option<T> {
    let (mut first, mut other) = (std::pin::pin!(first), std::pin::pin!(other));
    std::future::poll_fn(|cx| {
        if let Poll::Ready(value) = first.as_mut().poll(cx) {
            return Poll::Ready(Some(value));
        }
        other.as_mut().poll(cx).map(|_| None)
    })
    .await
}

// Sizes from the official setup page (`electron/setup/index.html`), in CSS
// pixels: the logo is 80 tall, the field is 8 + 17 + 8 plus its border, the
// Connect button 9 + 17 + 9 plus its border, the error line 13 px text on a
// 1.4 line that never collapses below 18.
const SUBTITLE_LINE_HEIGHT: f32 = 1.45;
const LABEL_LINE_HEIGHT: f32 = 17.;
const FIELD_HEIGHT: f32 = 35.;
const BUTTON_HEIGHT: f32 = 37.;
/// The cancel square joined to the end of the Connect button while an
/// attempt waits.
const CANCEL_WIDTH: f32 = 40.;
const ERROR_TEXT_SIZE: f32 = 13.;
const ERROR_LINE_HEIGHT: f32 = 1.4;
const ERROR_MIN_HEIGHT: f32 = 18.;
/// The official card is centred with its "Recent servers" list under the
/// error line. Before any server is saved there is no list, and its height
/// stays reserved below the form, so the form sits where it does once the
/// list shows.
const RECENT_SERVERS_ROOM: f32 = 194.;
/// The recent list: a 13 px title 8 above the rows (the first row's 6 px
/// margin collapses into it), rows 6 apart, each copy
/// button 36 wide, a disabled row at half opacity.
const RECENTS_TITLE_SIZE: f32 = 13.;
const RECENTS_TITLE_LINE_HEIGHT: f32 = 16.;
const RECENT_ROW_GAP: f32 = 6.;
const COPY_WIDTH: f32 = 36.;
const DISABLED_OPACITY: f32 = 0.5;
/// How long a copied URL shows its check (`setup/index.html:641-645`).
const COPIED_FOR: Duration = Duration::from_millis(1500);
/// Kept clear for the window's title bar above the form and for the theme
/// and language footer below it when the window is short.
const TITLE_BAR_ROOM: f32 = 34.;
const FOOTER_ROOM: f32 = 48.;

impl Render for ConnectPage {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let label = match self.busy {
            None => t!("connect.connect"),
            Some(Busy::Connecting) => t!("connect.connecting"),
            Some(Busy::Authenticating) => t!("connect.authenticating"),
        };
        let cancel = match self.busy {
            None => None,
            Some(Busy::Connecting) => Some(("cancel-connection", t!("connect.cancel_connection"))),
            Some(Busy::Authenticating) => Some(("cancel-sign-in", t!("connect.cancel_sign_in"))),
        };
        let cancellable = cancel.is_some();
        let background = cx.theme().background;
        let muted = cx.theme().muted_foreground;
        let recents = self.render_recents(cx);
        let reserved = if recents.is_some() {
            0.
        } else {
            RECENT_SERVERS_ROOM
        };
        v_flex()
            .id("connect-page")
            .size_full()
            .items_center()
            .px_4()
            .child(div().flex_1().min_h(px(TITLE_BAR_ROOM)))
            .child(
                v_flex()
                    .flex_none()
                    .w_full()
                    .max_w_96()
                    .text_sm()
                    .child(self.render_logo(cx))
                    .child(
                        h_flex().justify_center().mt_3().child(
                            Label::new(shared(if self.window_only {
                                t!("connect.subtitle_window_only")
                            } else {
                                t!("connect.subtitle")
                            }))
                            .line_height(relative(SUBTITLE_LINE_HEIGHT))
                            .text_color(muted),
                        ),
                    )
                    .child(
                        div()
                            .mt_6()
                            .text_start(cx)
                            .font_weight(FontWeight::MEDIUM)
                            .child(
                                Label::new(shared(t!("connect.url_label")))
                                    .line_height(px(LABEL_LINE_HEIGHT)),
                            ),
                    )
                    .child(
                        Input::new(&self.input)
                            .id("server-url")
                            .aria_label(shared(t!("connect.url_label")))
                            .readonly(self.busy.is_some())
                            .focus_bordered(self.busy.is_none())
                            .mt_2()
                            .min_h(px(FIELD_HEIGHT))
                            .px_3()
                            .bg(background),
                    )
                    .child(
                        h_flex()
                            .id("connect-group")
                            .role(Role::Group)
                            .flex_row_dir(cx)
                            .w_full()
                            .mt_4()
                            .child(
                                Button::new("connect")
                                    .outline()
                                    .flex_1()
                                    .min_w_0()
                                    .h(px(BUTTON_HEIGHT))
                                    .bg(background)
                                    .font_weight(FontWeight::MEDIUM)
                                    .label(shared(label))
                                    .loading(self.busy.is_some())
                                    .loading_icon(Icon::default().path(assets::LOADER_CIRCLE))
                                    .track_focus(&self.connect_focus)
                                    .focus_ring(self.connect_ring)
                                    .when(cancellable, |button| button.rounded_e(px(0.), cx))
                                    .on_click(
                                        cx.listener(|this, _, window, cx| this.connect(window, cx)),
                                    ),
                            )
                            .when_some(cancel, |group, (id, cancel_label)| {
                                let cancel_label = shared(cancel_label);
                                group.child(
                                    Button::new(id)
                                        .outline()
                                        .flex_none()
                                        .w(px(CANCEL_WIDTH))
                                        .h(px(BUTTON_HEIGHT))
                                        .bg(background)
                                        .icon(IconName::Close)
                                        .rounded_s(px(0.), cx)
                                        .border_s(px(0.), cx)
                                        .accessibility_label(cancel_label.clone())
                                        .tooltip(cancel_label)
                                        .on_click(cx.listener(
                                            |this, event: &ClickEvent, window, cx| {
                                                this.cancel(event.is_keyboard(), window, cx)
                                            },
                                        )),
                                )
                            }),
                    )
                    .child(self.render_problem(cx))
                    .children(recents),
            )
            .child(
                div()
                    .flex_1()
                    .flex_basis(px(reserved))
                    .min_h(px(FOOTER_ROOM)),
            )
            .overflow_y_scrollbar()
    }
}
